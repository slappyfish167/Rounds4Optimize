//! The sim's side of mod scripting.
//!
//! `Script("modid:name")` card actions queue a [`CallRecord`]; after the trigger
//! loop drains, calls are batched per mod and handed to a [`ScriptHost`] (the
//! wasmtime host lives in `ss_script`, so the sim doesn't depend on it). The
//! returned [`Command`]s are applied through the normal budgets and damage
//! pipeline, so a script can never do more than a built-in card could.

pub use ss_mod_api::{CallRecord, Command, WorldView};

/// Runs mod scripts. Must be deterministic: same inputs + seed => same commands.
pub trait ScriptHost: Send {
    /// Run every call in `calls` (all for mod namespace `ns`) and append commands to `out`.
    /// An `Err` means the mod was disabled (trap, fuel exhausted, bad output); the sim
    /// carries on without it.
    fn run(&mut self, ns: u32, seed: u64, world: &WorldView, calls: &[CallRecord], out: &mut Vec<Command>) -> Result<(), String>;

    /// Human-readable problems so far (for the HUD / console).
    fn errors(&self) -> &[String];

    /// Netplay: a failing call must only void that call, never permanently disable the
    /// mod (whether a call fails can depend on predicted inputs, which differ per peer).
    fn set_sticky_disable(&mut self, _sticky: bool) {}
}

/// Max script calls queued per tick (overflow is counted, never allocated).
pub const MAX_SCRIPT_CALLS: usize = 1024;
/// Rounds of "drain triggers -> run scripts -> drain the events they caused" per tick.
pub const MAX_SCRIPT_ROUNDS: u32 = 4;
