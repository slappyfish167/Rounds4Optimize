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
    ABI_VERSION, CALL_BYTES, COMMAND_BYTES, CallRecord, Command, IO_BYTES, MAX_CALLS, MAX_COMMANDS, OUT_OFFSET, WORLD_BYTES, WorldView,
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

fn engine() -> Result<Engine, String> {
    let mut c = Config::new();
    c.consume_fuel(true);
    c.cranelift_nan_canonicalization(true);
    c.wasm_relaxed_simd(false);
    c.max_wasm_stack(512 * 1024);
    Engine::new(&c).map_err(|e| format!("wasmtime engine: {e}"))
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
        let module = Module::new(engine, bytes).map_err(|e| format!("compile: {e}"))?;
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
        if v != ABI_VERSION {
            return Err(format!("ABI version {v}, engine supports {ABI_VERSION}"));
        }
        let io = io_fn.call(&mut store, ()).map_err(|e| format!("ss_io trapped: {e}"))? as u32 as usize;
        if !io.is_multiple_of(4) || io + IO_BYTES > memory.data_size(&store) {
            return Err(format!("ss_io() = {io:#x} is not a valid {IO_BYTES}-byte buffer"));
        }
        Ok(ModRt { id: id.to_string(), ns: ss_mod_api::name_hash(id), engine: engine.clone(), pre, io, logs: Vec::new(), disabled: false })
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
        let n_calls = calls.len().min(MAX_CALLS);
        // Serialise into the scratch buffer, then copy once into guest memory.
        let mut w = *world;
        w.n_calls = n_calls as u32;
        w.max_commands = MAX_COMMANDS as u32;
        self.scratch[..WORLD_BYTES].copy_from_slice(bytemuck::bytes_of(&w));
        let call_bytes: &[u8] = bytemuck::cast_slice(&calls[..n_calls]);
        self.scratch[WORLD_BYTES..WORLD_BYTES + call_bytes.len()].copy_from_slice(call_bytes);
        let input_len = WORLD_BYTES + n_calls * CALL_BYTES;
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
        out.extend(self.scratch[..bytes].chunks_exact(COMMAND_BYTES).map(bytemuck::pod_read_unaligned::<Command>));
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
        let v2 = r#"(module (memory (export "memory") 2) (func (export "ss_api_version") (result i32) i32.const 2)
                     (func (export "ss_io") (result i32) i32.const 0) (func (export "ss_run") (result i32) i32.const 0))"#;
        let h = WasmHost::new(&[("v2".to_string(), wat::parse_str(v2).unwrap())]);
        assert!(h.errors()[0].contains("ABI version"), "{:?}", h.errors());
        let garbage = WasmHost::new(&[("junk".to_string(), vec![0, 1, 2, 3])]);
        assert!(!garbage.errors().is_empty());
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
