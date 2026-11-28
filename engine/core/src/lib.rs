//! Engine core: deterministic math, RNG, fixed timestep and checksums.
//!
//! Everything in this crate is usable from the deterministic simulation.
//! Rules (see ARCHITECTURE.md §7): only IEEE basic ops + `sqrt` on `f32`,
//! transcendentals go through [`dmath`] (pure-Rust `libm`), never `std`.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod checksum;
pub mod dedupe;
pub mod dmath;
pub mod profile;
pub mod rng;
pub mod time;

pub use glam::Vec2;

/// Scalar type used by the simulation. Kept as an alias so the sim could be
/// moved to fixed-point if the desync detector ever proves `f32` unsafe.
pub type Real = f32;
