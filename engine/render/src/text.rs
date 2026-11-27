//! Minimal bitmap text for the perf overlay and HUD (font8x8, public domain).

use bytemuck::{Pod, Zeroable};

pub const ATLAS_W: u32 = 128;
pub const ATLAS_H: u32 = 64;

/// 16 x 8 grid of 8x8 glyphs (ASCII 0..128), one byte per texel.
pub fn build_atlas() -> Vec<u8> {
    let mut px = vec![0u8; (ATLAS_W * ATLAS_H) as usize];
    for (g, rows) in font8x8::legacy::BASIC_LEGACY.iter().enumerate() {
        let gx = (g % 16) as u32 * 8;
        let gy = (g / 16) as u32 * 8;
        for (y, row) in rows.iter().enumerate() {
            for x in 0..8u32 {
                if row & (1 << x) != 0 {
                    px[((gy + y as u32) * ATLAS_W + gx + x) as usize] = 255;
                }
            }
        }
    }
    px
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GlyphInst {
    a: [f32; 4],
    color: [f32; 4],
}

/// Reusable glyph instance list. Clear and refill each frame (no allocation
/// once warmed up).
pub struct TextBatch {
    glyphs: Vec<GlyphInst>,
    cap: usize,
}

impl TextBatch {
    pub fn with_capacity(cap: usize) -> Self {
        Self { glyphs: Vec::with_capacity(cap), cap }
    }

    pub fn clear(&mut self) {
        self.glyphs.clear();
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    pub fn instances(&self) -> &[GlyphInst] {
        &self.glyphs
    }

    /// Draw `s` at pixel position (x, y) with a 1-texel drop shadow.
    /// `color` is linear RGB + alpha. Newlines advance one line.
    pub fn draw(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], s: &str) {
        let adv = 8.0 * scale;
        let (mut cx, mut cy) = (x, y);
        for ch in s.chars() {
            if ch == '\n' {
                cx = x;
                cy += adv + 2.0 * scale;
                continue;
            }
            let g = if (ch as u32) < 128 { ch as u32 } else { b'?' as u32 };
            if g != b' ' as u32 && self.glyphs.len() + 2 <= self.cap {
                self.glyphs.push(GlyphInst { a: [cx + scale, cy + scale, g as f32, scale], color: [0.0, 0.0, 0.0, color[3] * 0.85] });
                self.glyphs.push(GlyphInst { a: [cx, cy, g as f32, scale], color });
            }
            cx += adv;
        }
    }

    /// Pixel width of a single line.
    pub fn width(s: &str, scale: f32) -> f32 {
        s.chars().count() as f32 * 8.0 * scale
    }
}
