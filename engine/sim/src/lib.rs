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
pub mod script;
pub mod spatial;
pub mod world;

pub use card_filter::CardFilter;
pub use player::{PlayerInput, button};
pub use world::{SimConfig, StressConfig, World};
