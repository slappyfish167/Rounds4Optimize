//! GPU particles, decals, lights, distortion and "juice" for Stackshot.
//!
//! Everything in this crate is cosmetic and sits outside the deterministic
//! sim. The only input from the sim is the one-way [`ss_sim::events::VisualEvent`]
//! stream; nothing here writes back. See ARCHITECTURE.md section 6.
//!
//! * [`Vfx`] (CPU): event -> spawn requests / decals / lights / shockwaves,
//!   dedupe ring, budget scaler, quality presets, juice (shake, hit-stop, punch).
//! * [`VfxGpu`] (GPU): compute spawn/update/compact into GPU storage buffers,
//!   indirect particle draw, decal accumulation texture, light and shockwave
//!   passes. No CPU readback anywhere.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod budget;
/// Moved to `ss_core` (audio shares it); re-exported so existing paths keep working.
pub mod dedupe {
    pub use ss_core::dedupe::*;
}
pub mod effects;
pub mod gpu;
pub mod juice;
pub mod quality;
pub mod vfx;
pub mod vfx_file;

pub use budget::VfxBudget;
pub use dedupe::EventDedupe;
pub use gpu::{FrameParams, VfxGpu};
pub use juice::{CameraFx, Juice};
pub use quality::{Quality, QualityParams, Reduced, Sliders};
pub use vfx::{SliderKind, Vfx, VfxStats};
