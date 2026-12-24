//! wgpu renderer: HDR scene, bloom, composite/tonemap, overlay.
//!
//! Everything here is cosmetic and reads the sim; nothing writes back to it.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod avatar;
pub mod capture;
pub mod color;
pub mod gpu;
pub mod mod_shaders;
pub mod renderer;
pub mod text;
pub mod timer;
pub mod ui;
pub mod visuals;

pub use gpu::{Gpu, WindowSurface};
pub use renderer::{PostSettings, Renderer};
pub use visuals::Visuals;
