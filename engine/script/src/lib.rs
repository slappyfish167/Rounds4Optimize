//! wasmtime host for mod scripts (ABI: `ss_mod_api`).
//!
//! Sandbox and determinism rules:
//! * **No WASI.** The only imports are `stackshot.rng` (seeded per tick + mod)
//!   and `stackshot.log`. No clock, filesystem or network.
//! * **Fuel**, not wall-clock time, bounds each run (fuel is deterministic, so
//!   every peer disables a runaway mod on the same tick).
//! * Memory capped per mod; NaNs canonicalised; relaxed SIMD off (threads are not compiled in).
//! * **Stateless**: every `ss_run` happens in a *fresh instance* (memory, globals
//!   and tables start from the module's initial image). A script is therefore a
//!   pure function of (world view, calls, rng), which is what makes rollback
//!   netcode safe: re-simulating a tick can never see state left by a discarded
//!   prediction. State a mod needs must come from the world view.
//! * Any trap, fuel exhaustion, bad export or malformed output **disables that
//!   mod** with a message. The game keeps running.

use ss_core::rng::Pcg32;
use ss_mod_api::{
    ABI_VERSION, CALL_BYTES, COMMAND_BYTES, CallRecord, Command, IO_BYTES, MAX_COMMANDS, MIN_ABI_VERSION, OUT_OFFSET, WorldView,
    view_players, world_bytes,
};
use ss_sim::script::ScriptHost;
use wasmtime::{Caller, Config, Engine, InstancePre, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, Trap, TypedFunc};

/// Fuel (roughly: wasm instructions) per mod per tick.
pub const FUEL_PER_RUN: u64 = 5_000_000;
/// Linear memory cap per mod.
pub const MEMORY_LIMIT: usize = 16 << 20;
/// Log lines kept per mod (dev aid; logs never affect the sim).
const MAX_LOGS: usize = 64;

struct HostState {
    rng: Pcg32,
    limits: StoreLimits,
    logs: Vec<String>,
}

struct ModRt {
    id: String,
    ns: u32,
    engine: Engine,
    pre: InstancePre<HostState>,
    io: usize,
    /// The module's `ss_api_version` (decides the world-view layout it reads).
    abi: i32,
    logs: Vec<String>,
    disabled: bool,
}

fn new_store(engine: &Engine, seed_rng: Pcg32, fuel: u64) -> Result<Store<HostState>, String> {
    let limits = StoreLimitsBuilder::new().memory_size(MEMORY_LIMIT).instances(1).tables(4).memories(1).build();
    let mut store = Store::new(engine, HostState { rng: seed_rng, limits, logs: Vec::new() });
    store.limiter(|s| &mut s.limits);
    store.set_fuel(fuel).map_err(|e| e.to_string())?;
    Ok(store)
}

pub struct WasmHost {
    mods: Vec<ModRt>,
    errors: Vec<String>,
    scratch: Vec<u8>,
    pub fuel_per_run: u64,
    /// A failing mod stays disabled (default). Rollback netplay turns this off:
    /// whether a call fails can depend on predicted inputs, so a failure must only
    /// void that one call or peers could disagree about which mods are enabled.
    pub sticky_disable: bool,
}

fn new_engine() -> Result<Engine, String> {
    let mut c = Config::new();
    c.consume_fuel(true);
    c.cranelift_nan_canonicalization(true);
    c.wasm_relaxed_simd(false);
    c.max_wasm_stack(512 * 1024);
    Engine::new(&c).map_err(|e| format!("wasmtime engine: {e}"))
}

/// One engine for the whole process: every host uses the same configuration, and
/// compiled modules are only reusable within the engine that compiled them.
fn engine() -> Result<Engine, String> {
    static ENGINE: std::sync::OnceLock<Result<Engine, String>> = std::sync::OnceLock::new();
    ENGINE.get_or_init(new_engine).clone()
}

/// Compiled modules kept across hosts, keyed by the wasm bytes. Cranelift takes tens
/// of milliseconds per script and every match start builds a new host, so without
/// this each match recompiled the same scripts. Bounded so dev hot-reload can't grow it.
const MODULE_CACHE: usize = 32;

fn compile(engine: &Engine, bytes: &[u8]) -> Result<Module, String> {
    use std::hash::{Hash, Hasher};
    static CACHE: std::sync::Mutex<Vec<(u64, Vec<u8>, Module)>> = std::sync::Mutex::new(Vec::new());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    let key = h.finish();
    let hit = |c: &[(u64, Vec<u8>, Module)]| c.iter().find(|(k, b, _)| *k == key && b.as_slice() == bytes).map(|(_, _, m)| m.clone());
    if let Some(m) = hit(&CACHE.lock().unwrap_or_else(|e| e.into_inner())) {
        return Ok(m);
    }
    // Compile outside the lock (hosts on other threads are not blocked by a slow compile).
    let module = Module::new(engine, bytes).map_err(|e| format!("compile: {e}"))?;
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if hit(&cache).is_none() {
        if cache.len() >= MODULE_CACHE {
            cache.remove(0);
        }
        cache.push((key, bytes.to_vec(), module.clone()));
    }
    Ok(module)
}

impl WasmHost {
    /// Compile and instantiate each `(mod_id, wasm bytes)`. Broken modules are
    /// reported in `errors()` and skipped.
    pub fn new(scripts: &[(String, Vec<u8>)]) -> Self {
        let mut host =
            Self { mods: Vec::new(), errors: Vec::new(), scratch: vec![0; IO_BYTES], fuel_per_run: FUEL_PER_RUN, sticky_disable: true };
        let engine = match engine() {
            Ok(e) => e,
            Err(e) => {
                host.errors.push(e);
                return host;
            }
        };
        for (id, bytes) in scripts {
            match Self::instantiate(&engine, id, bytes) {
                Ok(m) => host.mods.push(m),
                Err(e) => host.errors.push(format!("{id}: script not loaded: {e}")),
            }
        }
        host
    }

    fn instantiate(engine: &Engine, id: &str, bytes: &[u8]) -> Result<ModRt, String> {
        let module = compile(engine, bytes)?;
        for imp in module.imports() {
            if imp.module() != "stackshot" || !matches!(imp.name(), "rng" | "log") {
                return Err(format!("forbidden import {}.{} (only stackshot.rng / stackshot.log)", imp.module(), imp.name()));
            }
        }
        let mut store = new_store(engine, Pcg32::new(0, 1), FUEL_PER_RUN)?;
        let mut linker: Linker<HostState> = Linker::new(engine);
        linker
            .func_wrap("stackshot", "rng", |mut c: Caller<'_, HostState>| -> i32 { c.data_mut().rng.next_u32() as i32 })
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap("stackshot", "log", |mut c: Caller<'_, HostState>, ptr: i32, len: i32| {
                let Some(mem) = c.get_export("memory").and_then(|e| e.into_memory()) else { return };
                let (ptr, len) = (ptr as u32 as usize, (len as u32 as usize).min(256));
                let mut buf = vec![0u8; len];
                if mem.read(&c, ptr, &mut buf).is_ok() && c.data().logs.len() < MAX_LOGS {
                    let line = String::from_utf8_lossy(&buf).to_string();
                    c.data_mut().logs.push(line);
                }
            })
            .map_err(|e| e.to_string())?;
        let pre = linker.instantiate_pre(&module).map_err(|e| format!("link: {e}"))?;
        let instance = pre.instantiate(&mut store).map_err(|e| format!("instantiate: {e}"))?;
        let memory = instance.get_memory(&mut store, "memory").ok_or("missing export `memory`")?;
        let version: TypedFunc<(), i32> =
            instance.get_typed_func(&mut store, "ss_api_version").map_err(|e| format!("ss_api_version: {e}"))?;
        let io_fn: TypedFunc<(), i32> = instance.get_typed_func(&mut store, "ss_io").map_err(|e| format!("ss_io: {e}"))?;
        let _: TypedFunc<(), i32> = instance.get_typed_func(&mut store, "ss_run").map_err(|e| format!("ss_run: {e}"))?;
        let v = version.call(&mut store, ()).map_err(|e| format!("ss_api_version trapped: {e}"))?;
        if !(MIN_ABI_VERSION..=ABI_VERSION).contains(&v) {
            return Err(format!("ABI version {v}, engine supports {MIN_ABI_VERSION}..={ABI_VERSION}"));
        }
        let io = io_fn.call(&mut store, ()).map_err(|e| format!("ss_io trapped: {e}"))? as u32 as usize;
        if !io.is_multiple_of(4) || io + IO_BYTES > memory.data_size(&store) {
            return Err(format!("ss_io() = {io:#x} is not a valid {IO_BYTES}-byte buffer"));
        }
        Ok(ModRt {
            id: id.to_string(),
            ns: ss_mod_api::name_hash(id),
            engine: engine.clone(),
            pre,
            io,
            abi: v,
            logs: Vec::new(),
            disabled: false,
        })
    }
}

impl ScriptHost for WasmHost {
    fn run(&mut self, ns: u32, seed: u64, world: &WorldView, calls: &[CallRecord], out: &mut Vec<Command>) -> Result<(), String> {
        let fuel = self.fuel_per_run;
        let Some(m) = self.mods.iter_mut().find(|m| m.ns == ns) else {
            return Err("no script module for this namespace".into());
        };
        if m.disabled {
            return Err(format!("{} is disabled", m.id));
        }
        // The view this module's ABI reads (v1: header + the first 4 players).
        let wb = world_bytes(m.abi);
        let n_calls = calls.len().min((OUT_OFFSET - wb) / CALL_BYTES);
        // Serialise into the scratch buffer, then copy once into guest memory.
        let mut w = *world;
        w.n_calls = n_calls as u32;
        w.max_commands = MAX_COMMANDS as u32;
        w.n_players = w.n_players.min(view_players(m.abi) as u32);
        self.scratch[..wb].copy_from_slice(&bytemuck::bytes_of(&w)[..wb]);
        let call_bytes: &[u8] = bytemuck::cast_slice(&calls[..n_calls]);
        self.scratch[wb..wb + call_bytes.len()].copy_from_slice(call_bytes);
        let input_len = wb + n_calls * CALL_BYTES;
        let sticky = self.sticky_disable;
        let fail = |m: &mut ModRt, errors: &mut Vec<String>, msg: String| {
            m.disabled |= sticky;
            let msg = format!("{}: {}: {msg}", m.id, if sticky { "disabled" } else { "call failed" });
            if errors.len() < 32 {
                errors.push(msg.clone());
            }
            Err(msg)
        };
        // Fresh instance per run (stateless scripts, see the module docs).
        let mut store = match new_store(&m.engine, Pcg32::new(seed, ns as u64), fuel) {
            Ok(st) => st,
            Err(e) => return fail(m, &mut self.errors, e),
        };
        let instance = match m.pre.instantiate(&mut store) {
            Ok(i) => i,
            Err(e) => return fail(m, &mut self.errors, format!("instantiate: {e}")),
        };
        let (Some(memory), Ok(run)) = (instance.get_memory(&mut store, "memory"), instance.get_typed_func::<(), i32>(&mut store, "ss_run"))
        else {
            return fail(m, &mut self.errors, "missing exports".into());
        };
        if let Err(e) = memory.write(&mut store, m.io, &self.scratch[..input_len]) {
            return fail(m, &mut self.errors, format!("write I/O buffer: {e}"));
        }
        let n = match run.call(&mut store, ()) {
            Ok(n) => n,
            Err(e) => {
                let why = match e.downcast_ref::<Trap>() {
                    Some(Trap::OutOfFuel) => "exceeded its per-tick fuel budget".to_string(),
                    Some(t) => format!("trapped: {t}"),
                    None => format!("error: {e}"),
                };
                return fail(m, &mut self.errors, why);
            }
        };
        if n < 0 || n as usize > MAX_COMMANDS {
            return fail(m, &mut self.errors, format!("ss_run returned {n}"));
        }
        // One read of the whole command block, then unaligned decode.
        let bytes = n as usize * COMMAND_BYTES;
        if let Err(e) = memory.read(&store, m.io + OUT_OFFSET, &mut self.scratch[..bytes]) {
            return fail(m, &mut self.errors, format!("read commands: {e}"));
        }
        m.logs.append(&mut store.data_mut().logs);
        out.extend(self.scratch[..bytes].as_chunks::<COMMAND_BYTES>().0.iter().map(|c| bytemuck::pod_read_unaligned::<Command>(c)));
        Ok(())
    }

    fn errors(&self) -> &[String] {
        &self.errors
    }

    fn set_sticky_disable(&mut self, sticky: bool) {
        self.sticky_disable = sticky;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAT guest: echoes each call as one VFX command; `param < 0` loops forever.
    const ECHO: &str = r#"
    (module
      (import "stackshot" "rng" (func $rng (result i32)))
      (memory (export "memory") 2)
      (func (export "ss_api_version") (result i32) i32.const 1)
      (func (export "ss_io") (result i32) i32.const 0)
      (func (export "ss_run") (result i32)
        (local $n i32) (local $i i32) (local $call i32) (local $out i32)
        ;; n_calls at offset 16
        (local.set $n (i32.load offset=16 (i32.const 0)))
        (block $done
          (loop $each
            (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
            (local.set $call (i32.add (i32.const 224) (i32.mul (local.get $i) (i32.const 48))))
            ;; param < 0: spin forever (fuel test)
            (if (f32.lt (f32.load offset=44 (local.get $call)) (f32.const 0))
              (then (loop $spin (br $spin))))
            (local.set $out (i32.add (i32.const 32768) (i32.mul (local.get $i) (i32.const 48))))
            (i32.store (local.get $out) (i32.const 6))                                  ;; op = VFX
            (i32.store offset=4 (local.get $out) (i32.load offset=8 (local.get $call))) ;; player = actor
            (i32.store offset=12 (local.get $out) (call $rng))                          ;; effect = rng
            (f32.store offset=32 (local.get $out) (f32.load offset=44 (local.get $call)));; f0 = param
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br $each)))
        (local.get $n)))
    "#;

    fn host() -> WasmHost {
        let bytes = wat::parse_str(ECHO).unwrap();
        let h = WasmHost::new(&[("echo".to_string(), bytes)]);
        assert!(h.errors().is_empty(), "{:?}", h.errors());
        h
    }

    fn call(param: f32) -> CallRecord {
        CallRecord { script: 7, actor: 1, ns: ss_mod_api::name_hash("echo"), param, ..Default::default() }
    }

    #[test]
    fn runs_and_is_deterministic() {
        let ns = ss_mod_api::name_hash("echo");
        let mut a = host();
        let mut b = host();
        let (mut oa, mut ob) = (Vec::with_capacity(64), Vec::with_capacity(64));
        a.run(ns, 42, &WorldView::default(), &[call(1.5), call(2.5)], &mut oa).unwrap();
        b.run(ns, 42, &WorldView::default(), &[call(1.5), call(2.5)], &mut ob).unwrap();
        assert_eq!(oa.len(), 2);
        assert_eq!(oa, ob, "same seed, same output");
        assert_eq!(oa[1].f[0], 2.5);
        assert_eq!(oa[0].player, 1);
    }

    #[test]
    fn infinite_loop_is_stopped_by_fuel_and_disables_the_mod() {
        let ns = ss_mod_api::name_hash("echo");
        let mut h = host();
        let mut out = Vec::with_capacity(8);
        let err = h.run(ns, 1, &WorldView::default(), &[call(-1.0)], &mut out).unwrap_err();
        assert!(err.contains("fuel"), "{err}");
        assert!(h.run(ns, 1, &WorldView::default(), &[call(1.0)], &mut out).is_err(), "stays disabled");
    }

    #[test]
    fn rejects_forbidden_imports_and_bad_versions() {
        let wasi = r#"(module (import "wasi_snapshot_preview1" "clock_time_get" (func (param i32 i64 i32) (result i32))) (memory (export "memory") 1))"#;
        let h = WasmHost::new(&[("bad".to_string(), wat::parse_str(wasi).unwrap())]);
        assert!(h.errors()[0].contains("forbidden import"), "{:?}", h.errors());
        let v4 = r#"(module (memory (export "memory") 2) (func (export "ss_api_version") (result i32) i32.const 4)
                     (func (export "ss_io") (result i32) i32.const 0) (func (export "ss_run") (result i32) i32.const 0))"#;
        let h = WasmHost::new(&[("v4".to_string(), wat::parse_str(v4).unwrap())]);
        assert!(h.errors()[0].contains("ABI version"), "{:?}", h.errors());
        let garbage = WasmHost::new(&[("junk".to_string(), vec![0, 1, 2, 3])]);
        assert!(!garbage.errors().is_empty());
    }

    /// ABI 3 guest: one VFX command whose `count` = the mode view's `round` (offset
    /// 800 + 36) and f0 = the first call's param (calls start at offset 1040).
    const V3: &str = r#"
    (module
      (memory (export "memory") 2)
      (func (export "ss_api_version") (result i32) i32.const 3)
      (func (export "ss_io") (result i32) i32.const 0)
      (func (export "ss_run") (result i32)
        (i32.store (i32.const 32768) (i32.const 6))
        (i32.store offset=8 (i32.const 32768) (i32.load offset=836 (i32.const 0)))
        (f32.store offset=32 (i32.const 32768) (f32.load offset=1084 (i32.const 0)))
        (i32.const 1)))
    "#;

    #[test]
    fn abi3_modules_read_the_mode_view_and_calls_after_it() {
        let ns = ss_mod_api::name_hash("v3");
        let mut h = WasmHost::new(&[("v3".to_string(), wat::parse_str(V3).unwrap())]);
        assert!(h.errors().is_empty(), "{:?}", h.errors());
        let mut w = WorldView::default();
        w.mode.round = 7;
        let mut out = Vec::new();
        let c = CallRecord { ns, param: 2.5, ..Default::default() };
        h.run(ns, 1, &w, &[c], &mut out).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].count, 7, "mode view at offset 800");
        assert_eq!(out[0].f[0], 2.5, "calls at offset 1040");
    }

    /// ABI 2 guest: one VFX command whose `count` = n_players, `effect` = player 15's
    /// index field and f0 = the first call's param (calls start at offset 800).
    const V2: &str = r#"
    (module
      (memory (export "memory") 2)
      (func (export "ss_api_version") (result i32) i32.const 2)
      (func (export "ss_io") (result i32) i32.const 0)
      (func (export "ss_run") (result i32)
        (i32.store (i32.const 32768) (i32.const 6))
        (i32.store offset=8 (i32.const 32768) (i32.load offset=4 (i32.const 0)))
        ;; players[15].index: 32 + 15 * 48 + 40
        (i32.store offset=12 (i32.const 32768) (i32.load (i32.const 792)))
        (f32.store offset=32 (i32.const 32768) (f32.load offset=44 (i32.const 800)))
        (i32.const 1)))
    "#;

    fn sixteen_players() -> WorldView {
        let mut w = WorldView { n_players: 16, ..Default::default() };
        for (i, p) in w.players.iter_mut().enumerate() {
            p.index = i as u32;
        }
        w
    }

    #[test]
    fn abi2_sees_sixteen_players_and_abi1_sees_four() {
        let mut h = WasmHost::new(&[("v2".to_string(), wat::parse_str(V2).unwrap()), ("echo".to_string(), wat::parse_str(ECHO).unwrap())]);
        assert!(h.errors().is_empty(), "{:?}", h.errors());
        let w = sixteen_players();
        let ns = ss_mod_api::name_hash("v2");
        let mut out = Vec::with_capacity(4);
        h.run(ns, 1, &w, &[CallRecord { ns, param: 7.5, ..Default::default() }], &mut out).unwrap();
        assert_eq!((out[0].count, out[0].effect, out[0].f[0]), (16, 15, 7.5));
        // The v1 echo guest still finds its calls at offset 224 (players 4.. are cut off).
        let ns = ss_mod_api::name_hash("echo");
        let mut out = Vec::with_capacity(4);
        h.run(ns, 1, &w, &[call(2.5)], &mut out).unwrap();
        assert_eq!((out.len(), out[0].f[0], out[0].player), (1, 2.5, 1));
    }

    /// Counts its own calls in linear memory and a mutable global; both must reset.
    const COUNTER: &str = r#"
    (module
      (memory (export "memory") 2)
      (global $g (mut i32) (i32.const 0))
      (func (export "ss_api_version") (result i32) i32.const 1)
      (func (export "ss_io") (result i32) i32.const 0)
      (func (export "ss_run") (result i32)
        ;; counter in memory at 60000 and in the global; report the sum as effect of command 0
        (i32.store (i32.const 60000) (i32.add (i32.load (i32.const 60000)) (i32.const 1)))
        (global.set $g (i32.add (global.get $g) (i32.const 1)))
        (i32.store (i32.const 32768) (i32.const 6))
        (i32.store offset=12 (i32.const 32768) (i32.add (i32.load (i32.const 60000)) (global.get $g)))
        (i32.const 1)))
    "#;

    #[test]
    fn scripts_are_stateless_across_calls() {
        let mut h = WasmHost::new(&[("ctr".to_string(), wat::parse_str(COUNTER).unwrap())]);
        assert!(h.errors().is_empty(), "{:?}", h.errors());
        let ns = ss_mod_api::name_hash("ctr");
        let mut seen = Vec::new();
        for _ in 0..5 {
            let mut out = Vec::with_capacity(4);
            h.run(ns, 1, &WorldView::default(), &[CallRecord { ns, ..Default::default() }], &mut out).unwrap();
            seen.push(out[0].effect);
        }
        assert_eq!(seen, vec![2; 5], "memory/globals must start fresh every run");
    }
}
