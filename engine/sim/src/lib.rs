//! Deterministic gameplay simulation.
//!
//! No rendering, no wall-clock time, no `HashMap` iteration. Given the same
//! seed and inputs, [`World::step`] produces bit-identical state on every run
//! (checked by `World::checksum` in the replay tests).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod abilities;
pub mod bot;
pub mod card_filter;
pub mod cards;
pub mod entities;
pub mod events;
pub mod laws;
pub mod map;
pub mod player;
pub mod projectile;
pub mod ruleset;
pub mod script;
pub mod spatial;
pub mod world;

/// Most players in one match (local, bot or online). Every per-player array in the
/// sim is sized by this; online lobbies may cap lower (see `ss_net::lobby`).
pub const MAX_PLAYERS: usize = 16;

pub use card_filter::CardFilter;
pub use player::{PlayerInput, button};
pub use ruleset::Ruleset;
pub use world::{SimConfig, StressConfig, World};
