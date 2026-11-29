//! # Stackshot mod ABI (version 2)
//!
//! Shared between the engine (host) and WASM mods (guests). Everything is a
//! plain `repr(C)` little-endian record, so mods can be written in any language
//! that compiles to `wasm32` (Rust, C, Zig, AssemblyScript, WAT).
//!
//! ## Guest exports
//! | export | signature | meaning |
//! |---|---|---|
//! | `memory` | memory | the module's linear memory |
//! | `ss_api_version` | `() -> i32` | must return [`ABI_VERSION`] |
//! | `ss_io` | `() -> i32` | address of a [`IO_BYTES`]-byte, 16-aligned I/O buffer |
//! | `ss_run` | `() -> i32` | process the calls in the buffer; returns commands written (>= 0) or an error (< 0) |
//!
//! ## Host imports (module `"stackshot"`)
//! | import | signature | meaning |
//! |---|---|---|
//! | `rng` | `() -> i32` | deterministic random u32 (seeded per tick and mod) |
//! | `log` | `(ptr: i32, len: i32)` | UTF-8 debug log line (rate-limited, dev builds) |
//!
//! There is deliberately no clock, filesystem or network: mod logic runs
//! inside the deterministic simulation (rollback netcode re-runs it).
//!
//! ## One call
//! The host writes a [`WorldView`] at offset 0 and `n_calls` [`CallRecord`]s
//! right after it, then calls `ss_run`. The guest writes up to
//! `max_commands` [`Command`]s at [`OUT_OFFSET`] and returns how many. Calls are
//! batched: one `ss_run` per mod per tick at most. Commands go through the same
//! budgets as built-in cards (spawn caps, depth limit, damage pipeline).
//!
//! ## Versions
//! * **2** (current): [`WorldView`] carries [`MAX_PLAYERS`] (16) players, so it is
//!   [`WORLD_BYTES`] (800) long and the calls start at offset 800.
//! * **1**: the 4-player view (224 bytes, calls at offset 224). The host still runs
//!   v1 modules: it writes the first [`V1_PLAYERS`] players and clamps `n_players`
//!   to 4 (see [`world_bytes`]). Rebuild against this crate to see every player.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

use bytemuck::{Pod, Zeroable};

/// Binary ABI version (the record layouts and exports above).
pub const ABI_VERSION: i32 = 2;
/// Oldest ABI version the host still runs.
pub const MIN_ABI_VERSION: i32 = 1;
/// Semver of the mod API; mods declare `api = "^1.0"` in `mod.toml`. 1.1 widened the
/// world view to 16 players (binary ABI 2); 1.2 added card `category`/`tags` and the
/// `Recoil` action. 1.0 modules keep working unchanged.
pub const API_SEMVER: &str = "1.2.0";
/// I/O buffer size.
pub const IO_BYTES: usize = 64 * 1024;
/// Where the guest writes commands.
pub const OUT_OFFSET: usize = 32 * 1024;
/// Players in a [`WorldView`] (ABI 2). Matches the engine's player cap.
pub const MAX_PLAYERS: usize = 16;
/// Players an ABI 1 module sees.
pub const V1_PLAYERS: usize = 4;

/// FNV-1a hash of a name (never 0). Cards reference scripts and effects by
/// `"modid:name"`; the engine and the guest compare these hashes.
pub const fn name_hash(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut h: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < b.len() {
        h ^= b[i] as u32;
        h = h.wrapping_mul(0x0100_0193);
        i += 1;
    }
    if h == 0 { 1 } else { h }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct PlayerView {
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    pub aim: [f32; 2],
    pub hp: f32,
    pub max_hp: f32,
    pub alive: u32,
    pub score: u32,
    pub index: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct WorldView {
    pub tick: u32,
    pub n_players: u32,
    pub map_w: f32,
    pub map_h: f32,
    pub n_calls: u32,
    pub max_commands: u32,
    pub _pad: [u32; 2],
    pub players: [PlayerView; MAX_PLAYERS],
}

/// One `Script(...)` card action that fired this tick.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct CallRecord {
    /// `name_hash("modid:script")`.
    pub script: u32,
    /// Triggering event, see [`event`].
    pub event: u32,
    /// Player whose card fired (the command owner).
    pub actor: u32,
    /// Event target player (or `u32::MAX`).
    pub target: u32,
    /// Effect generation (commands run at depth + 1).
    pub depth: u32,
    /// `name_hash("modid")`: which mod's module receives this call.
    pub ns: u32,
    pub pos: [f32; 2],
    /// Projectile velocity / aim at the event.
    pub dir: [f32; 2],
    /// Event damage (Hit/Bounce/Expire/Fire/Parry), overkill (Kill).
    pub value: f32,
    /// The card's `param`.
    pub param: f32,
}

/// A request from a mod. Invalid values (NaN, out-of-range players) are dropped.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct Command {
    /// See [`op`].
    pub op: u32,
    pub player: u32,
    pub count: u32,
    /// Effect name hash (VFX) or status kind.
    pub effect: u32,
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    pub f: [f32; 4],
}

/// Command opcodes. Field use per op:
pub mod op {
    /// Spawn `count` bullets of `player`'s archetype at `pos` with velocity `vel`;
    /// `f[0]` damage each, `f[1]` total fan spread (radians).
    pub const SPAWN: u32 = 1;
    /// Damage `player`: `f[0]` amount; `vel` knockback.
    pub const DAMAGE: u32 = 2;
    /// Heal `player`: `f[0]` amount.
    pub const HEAL: u32 = 3;
    /// Status on `player`: `effect` = [`super::status`] kind, `f[0]` amount, `f[1]` seconds.
    pub const STATUS: u32 = 4;
    /// Explosion at `pos`: `f[0]` radius, `f[1]` damage, `f[2]` knockback.
    pub const EXPLODE: u32 = 5;
    /// Cosmetic effect `effect` (name hash) at `pos` along `vel`, magnitude `f[0]`.
    pub const VFX: u32 = 6;
    /// Add `vel` to `player`'s velocity.
    pub const IMPULSE: u32 = 7;
}

pub mod status {
    pub const SLOW: u32 = 0;
    pub const BURN: u32 = 1;
    pub const FREEZE: u32 = 2;
}

/// `CallRecord::event` values (same order as the engine's trigger events).
pub mod event {
    pub const FIRE: u32 = 0;
    pub const HIT: u32 = 1;
    pub const BOUNCE: u32 = 2;
    pub const KILL: u32 = 3;
    pub const BLOCK: u32 = 4;
    pub const EXPIRE: u32 = 5;
    pub const ABILITY: u32 = 6;
    pub const PARRY: u32 = 7;
    pub const GUARD: u32 = 8;
    pub const ROUND_START: u32 = 9;
}

pub const WORLD_BYTES: usize = core::mem::size_of::<WorldView>();
/// Bytes of the world-view header before the player array.
pub const WORLD_HEADER_BYTES: usize = 32;

/// World-view bytes a module built for `abi` reads (calls follow right after).
pub const fn world_bytes(abi: i32) -> usize {
    if abi <= 1 { WORLD_HEADER_BYTES + V1_PLAYERS * core::mem::size_of::<PlayerView>() } else { WORLD_BYTES }
}

/// Players a module built for `abi` sees.
pub const fn view_players(abi: i32) -> usize {
    if abi <= 1 { V1_PLAYERS } else { MAX_PLAYERS }
}
pub const CALL_BYTES: usize = core::mem::size_of::<CallRecord>();
pub const COMMAND_BYTES: usize = core::mem::size_of::<Command>();
/// Most calls one `ss_run` can receive.
pub const MAX_CALLS: usize = (OUT_OFFSET - WORLD_BYTES) / CALL_BYTES;
/// Most commands one `ss_run` can return.
pub const MAX_COMMANDS: usize = (IO_BYTES - OUT_OFFSET) / COMMAND_BYTES;

const _: () = assert!(core::mem::size_of::<PlayerView>() == 48);
const _: () = assert!(WORLD_BYTES == 800);
const _: () = assert!(world_bytes(1) == 224);
const _: () = assert!(core::mem::offset_of!(WorldView, players) == WORLD_HEADER_BYTES);
const _: () = assert!(CALL_BYTES == 48);
const _: () = assert!(COMMAND_BYTES == 48);

#[cfg(feature = "guest")]
pub mod guest {
    //! Guest-side SDK. Use [`crate::export_mod!`] to define a mod:
    //!
    //! ```ignore
    //! use ss_mod_api::{guest::Ctx, name_hash};
    //! const SNIPER: u32 = name_hash("my_mod:sniper");
    //! fn run(ctx: &mut Ctx) {
    //!     for call in ctx.calls() { if call.script == SNIPER { /* push commands */ } }
    //! }
    //! ss_mod_api::export_mod!(run);
    //! ```
    use core::cell::UnsafeCell;

    use super::*;

    #[repr(C, align(16))]
    pub struct IoBuffer(pub UnsafeCell<[u8; IO_BYTES]>);
    // SAFETY: WASM guests are single-threaded; the host only touches the buffer between calls.
    unsafe impl Sync for IoBuffer {}

    pub static IO: IoBuffer = IoBuffer(UnsafeCell::new([0; IO_BYTES]));

    #[link(wasm_import_module = "stackshot")]
    unsafe extern "C" {
        #[link_name = "rng"]
        fn host_rng() -> u32;
        #[link_name = "log"]
        fn host_log(ptr: *const u8, len: usize);
    }

    /// Deterministic random u32 from the host.
    pub fn rng() -> u32 {
        // SAFETY: plain host import without pointer arguments.
        unsafe { host_rng() }
    }

    /// Uniform float in [0, 1).
    pub fn rand01() -> f32 {
        (rng() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    pub fn log(s: &str) {
        // SAFETY: pointer/len of a valid UTF-8 slice in our own memory.
        unsafe { host_log(s.as_ptr(), s.len()) }
    }

    /// One batch: the world snapshot, the calls, and room for commands.
    pub struct Ctx {
        world: WorldView,
        n_calls: usize,
        n_out: usize,
        max_out: usize,
    }

    impl Ctx {
        /// # Safety
        /// Only called by `export_mod!` while the host is not touching the buffer.
        pub unsafe fn new() -> Self {
            let base = IO.0.get() as *const u8;
            // SAFETY: the buffer is 16-aligned and at least WORLD_BYTES long.
            let world: WorldView = unsafe { core::ptr::read(base as *const WorldView) };
            let n_calls = (world.n_calls as usize).min(MAX_CALLS);
            let max_out = (world.max_commands as usize).min(MAX_COMMANDS);
            Self { world, n_calls, n_out: 0, max_out }
        }

        pub fn world(&self) -> &WorldView {
            &self.world
        }

        pub fn calls(&self) -> &[CallRecord] {
            let base = IO.0.get() as *const u8;
            // SAFETY: n_calls records follow the WorldView, within OUT_OFFSET; alignment is 16 (records are 4-aligned).
            unsafe { core::slice::from_raw_parts(base.add(WORLD_BYTES) as *const CallRecord, self.n_calls) }
        }

        /// Queue a command; returns false when the batch is full.
        pub fn push(&mut self, cmd: Command) -> bool {
            if self.n_out >= self.max_out {
                return false;
            }
            let base = IO.0.get() as *mut u8;
            // SAFETY: slot n_out is inside [OUT_OFFSET, IO_BYTES).
            unsafe { core::ptr::write(base.add(OUT_OFFSET + self.n_out * COMMAND_BYTES) as *mut Command, cmd) };
            self.n_out += 1;
            true
        }

        pub fn written(&self) -> usize {
            self.n_out
        }
    }

    /// Define the exports for a mod whose logic is `fn(&mut Ctx)`.
    #[macro_export]
    macro_rules! export_mod {
        ($handler:path) => {
            #[unsafe(no_mangle)]
            pub extern "C" fn ss_api_version() -> i32 {
                $crate::ABI_VERSION
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn ss_io() -> i32 {
                $crate::guest::IO.0.get() as i32
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn ss_run() -> i32 {
                // SAFETY: the host calls ss_run only after filling the buffer.
                let mut ctx = unsafe { $crate::guest::Ctx::new() };
                $handler(&mut ctx);
                ctx.written() as i32
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_stable_and_nonzero() {
        assert_eq!(name_hash("a"), 0xe40c292c);
        assert_ne!(name_hash(""), 0);
        assert_ne!(name_hash("neon_pack:sniper"), name_hash("neon_pack:snipe"));
    }

    #[test]
    fn v1_layout_is_a_prefix_of_v2() {
        // A v1 guest reads the first 224 bytes: header + players 0..4 at the same offsets.
        assert_eq!(world_bytes(1), 224);
        assert_eq!(world_bytes(ABI_VERSION), WORLD_BYTES);
        assert_eq!(view_players(1), 4);
        assert_eq!(view_players(2), 16);
    }

    #[test]
    fn capacity() {
        const { assert!(MAX_CALLS >= 600) };
        const { assert!(MAX_COMMANDS >= 600) };
    }
}
