//! Neon Ink palette. Colours are authored in sRGB hex and converted to the
//! linear HDR space the renderer works in.

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn hex(rgb: u32) -> [f32; 4] {
    let r = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb & 0xFF) as f32 / 255.0;
    [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), 1.0]
}

pub fn scale(c: [f32; 4], k: f32) -> [f32; 4] {
    [c[0] * k, c[1] * k, c[2] * k, c[3]]
}

/// Neon Ink art direction (ARCHITECTURE.md §9, option A).
pub struct NeonInk;

impl NeonInk {
    pub const BG_CENTER: u32 = 0x1B1E27;
    pub const BG_EDGE: u32 = 0x0C0D12;
    pub const MAP_FILL: u32 = 0x313745;
    pub const MAP_RIM: u32 = 0x7C89A6;
    pub const OUTLINE: u32 = 0x0B0C10;
    /// Player / owner colours: hot pink, cyan, lime, amber.
    pub const OWNERS: [u32; 4] = [0xFF3D7F, 0x3DF5FF, 0xB6FF3D, 0xFFB23D];
}
