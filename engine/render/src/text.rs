//! Text for the HUD and menus: Fredoka SemiBold (SIL OFL 1.1, see
//! `assets/FONT_LICENSE.txt`) baked into a signed-distance atlas by
//! `tools/font/gen_atlas.py`, so it stays crisp at every size.

use std::sync::LazyLock;

use bytemuck::{Pod, Zeroable};
use glam::Vec2;

pub const ATLAS_W: u32 = 1024;
pub const ATLAS_H: u32 = 512;

/// 16 x 8 grid of glyph distance fields (ASCII 0..128), one byte per texel.
pub fn build_atlas() -> Vec<u8> {
    let bytes: &[u8] = include_bytes!("../assets/font_sdf.png");
    let mut reader = png::Decoder::new(bytes).read_info().expect("built-in font atlas");
    let mut px = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut px).expect("built-in font atlas");
    assert_eq!(px.len(), (ATLAS_W * ATLAS_H) as usize, "font atlas size");
    px
}

/// Widest advance of any glyph (units at scale 1). Layout code reserves this much
/// per character, so real lines always fit.
pub const MAX_ADVANCE: f32 = 8.0;

/// Advance of each ASCII glyph, in units at scale 1.
static ADVANCE: LazyLock<[f32; 128]> = LazyLock::new(|| {
    let mut a = [0.0; 128];
    for (slot, line) in a.iter_mut().zip(include_str!("../assets/font_advance.txt").lines()) {
        *slot = line.trim().parse().expect("built-in font advances");
    }
    a
});

fn glyph(ch: char) -> usize {
    if ch.is_ascii() && !ch.is_ascii_control() { ch as usize } else { b'?' as usize }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GlyphInst {
    a: [f32; 4],
    color: [f32; 4],
    /// Cosine and sine of the tilt.
    rot: [f32; 2],
}

/// Reusable glyph instance list. Clear and refill each frame (no allocation
/// once warmed up).
pub struct TextBatch {
    glyphs: Vec<GlyphInst>,
    cap: usize,
    /// While set, text is turned about a pivot (pixels) by an angle (radians,
    /// clockwise). Cleared by [`TextBatch::clear`].
    pub tilt: Option<(Vec2, f32)>,
}

impl TextBatch {
    pub fn with_capacity(cap: usize) -> Self {
        Self { glyphs: Vec::with_capacity(cap), cap, tilt: None }
    }

    pub fn clear(&mut self) {
        self.glyphs.clear();
        self.tilt = None;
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

    /// Draw `s` at pixel position (x, y) with a drop shadow.
    /// `color` is linear RGB + alpha. Newlines advance one line.
    pub fn draw(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], s: &str) {
        let line = MAX_ADVANCE * scale;
        let (mut cx, mut cy) = (x, y);
        let (pivot, angle) = self.tilt.unwrap_or_default();
        let rot = Vec2::from_angle(angle);
        let place = |x: f32, y: f32| pivot + rot.rotate(Vec2::new(x, y) - pivot);
        let rot = rot.to_array();
        for ch in s.chars() {
            if ch == '\n' {
                cx = x;
                cy += line + 2.0 * scale;
                continue;
            }
            let g = glyph(ch);
            if ch != ' ' && self.glyphs.len() + 2 <= self.cap {
                let (p, s) = (place(cx, cy), place(cx + scale, cy + scale));
                self.glyphs.push(GlyphInst { a: [s.x, s.y, g as f32, scale], color: [0.0, 0.0, 0.0, color[3] * 0.85], rot });
                self.glyphs.push(GlyphInst { a: [p.x, p.y, g as f32, scale], color, rot });
            }
            cx += ADVANCE[g] * scale;
        }
    }

    /// Pixel width of a single line.
    pub fn width(s: &str, scale: f32) -> f32 {
        s.chars().map(|c| ADVANCE[glyph(c)]).sum::<f32>() * scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_and_advances_are_complete() {
        let px = build_atlas();
        for g in 33..127usize {
            assert!(ADVANCE[g] > 1.0 && ADVANCE[g] <= MAX_ADVANCE, "glyph {g}: advance {}", ADVANCE[g]);
            let (x0, y0) = (g % 16 * 64, g / 16 * 64);
            let ink = (0..64 * 64).any(|i| px[(y0 + i / 64) * ATLAS_W as usize + x0 + i % 64] > 140);
            assert!(ink, "glyph {g} is empty");
        }
        assert!(('0'..='9').all(|c| ADVANCE[c as usize] == ADVANCE['0' as usize]), "digits share a width");
    }

    #[test]
    fn tilted_text_turns_about_the_pivot() {
        let mut t = TextBatch::with_capacity(8);
        t.tilt = Some((Vec2::new(10.0, 10.0), std::f32::consts::FRAC_PI_2));
        t.draw(30.0, 10.0, 1.0, [1.0; 4], "A");
        let g = t.instances().last().unwrap();
        // A quarter turn clockwise: right of the pivot becomes below it.
        assert!((g.a[0] - 10.0).abs() < 1e-3 && (g.a[1] - 30.0).abs() < 1e-3, "{:?}", g.a);
        t.clear();
        assert!(t.tilt.is_none());
    }

    #[test]
    fn width_matches_what_draw_advances() {
        let mut t = TextBatch::with_capacity(64);
        t.draw(10.0, 0.0, 2.0, [1.0; 4], "ROUND 12|");
        let last = t.instances().last().unwrap().a[0];
        assert!((last - 10.0 - TextBatch::width("ROUND 12", 2.0)).abs() < 1e-3);
    }
}
