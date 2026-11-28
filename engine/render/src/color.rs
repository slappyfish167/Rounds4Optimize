//! Stackshot art style: "Neon Ink, blob pass". Colours are authored in sRGB hex
//! and converted to the linear HDR space the renderer works in.
//!
//! The look in one line: neon-saturated owner colours (players, bullets, bursts)
//! on a calm world of flat chunky blocks over a dark navy backdrop.
//! The world is re-skinnable by data: a [`Theme`] is a bundle of hex colours
//! and a few strengths, uploaded into the shader palette.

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

/// Colours that do not change with the map theme.
pub struct Style;

impl Style {
    /// Ink used for the thin player outline, eyes and mouths.
    pub const INK: u32 = 0x0A0D1A;
    /// Player / owner colours: hot pink, cyan, lime, amber.
    pub const OWNERS: [u32; 4] = [0xFF3D7F, 0x3DF5FF, 0xB6FF3D, 0xFFB23D];
    /// Colourblind-safe owner colours, after the Okabe-Ito set (orange, sky blue,
    /// yellow, reddish purple), brightened for a dark backdrop. They differ in
    /// lightness as well as hue, so they stay apart under protan, deutan and tritan
    /// vision and in greyscale.
    pub const OWNERS_COLORBLIND: [u32; 4] = [0xFF8A1F, 0x4DB8FF, 0xF6EE5A, 0xD77FC6];

    /// The active owner palette (see [`Style::set_colorblind`]).
    pub fn owners() -> [u32; 4] {
        if COLORBLIND.load(std::sync::atomic::Ordering::Relaxed) { Self::OWNERS_COLORBLIND } else { Self::OWNERS }
    }

    /// Switch the owner palette. Cosmetic only; the renderer must refresh its
    /// palette afterwards (`Renderer::refresh_owner_colors`).
    pub fn set_colorblind(on: bool) {
        COLORBLIND.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn colorblind() -> bool {
        COLORBLIND.load(std::sync::atomic::Ordering::Relaxed)
    }
}

static COLORBLIND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Pre-blob-pass name, kept so older call sites keep compiling.
pub type NeonInk = Style;

/// A map skin: one flat block colour with a lighter top face over a dark navy
/// backdrop with soft light shafts. All values are sRGB hex or plain strengths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub name: &'static str,
    /// Backdrop gradient: centre and edge.
    pub bg_center: u32,
    pub bg_edge: u32,
    /// Colour of the diagonal light shafts.
    pub shaft: u32,
    /// Block body colour, its lighter top face and the crack / ice-streak colour.
    pub block: u32,
    pub block_top: u32,
    pub block_streak: u32,
    /// 0 = perfectly flat blocks, 1 = lots of streaks.
    pub streaks: f32,
    /// Light shaft brightness and how dark the block shadows are (0..1).
    pub shaft_strength: f32,
    pub shadow_strength: f32,
}

impl Theme {
    /// Dusty slate pink blocks on navy (the default, closest to the references).
    pub const SLATE_PINK: Theme = Theme {
        name: "slate-pink",
        bg_center: 0x15233F,
        bg_edge: 0x070B18,
        shaft: 0x5F86C8,
        block: 0x9C6286,
        block_top: 0xD08FB0,
        block_streak: 0xB67A9C,
        streaks: 0.25,
        shaft_strength: 1.0,
        shadow_strength: 0.55,
    };
    /// Pale ice blocks with faint blue streaks.
    pub const ICE: Theme = Theme {
        name: "ice",
        bg_center: 0x10253F,
        bg_edge: 0x050C18,
        shaft: 0x4FA3D8,
        block: 0xC4DCF0,
        block_top: 0xF2FAFF,
        block_streak: 0x7DB4E4,
        streaks: 1.0,
        shaft_strength: 1.15,
        shadow_strength: 0.6,
    };
    /// Warm sand blocks on a deep indigo backdrop.
    pub const SAND: Theme = Theme {
        name: "sand",
        bg_center: 0x1D1D3B,
        bg_edge: 0x0A0A18,
        shaft: 0x8A78C8,
        block: 0xB59563,
        block_top: 0xE3CC96,
        block_streak: 0x94764A,
        streaks: 0.5,
        shaft_strength: 0.9,
        shadow_strength: 0.5,
    };

    pub const ALL: [Theme; 3] = [Self::SLATE_PINK, Self::ICE, Self::SAND];
    pub const NAMES: [&'static str; 3] = [Self::SLATE_PINK.name, Self::ICE.name, Self::SAND.name];
    pub const DEFAULT: Theme = Self::SLATE_PINK;

    pub fn by_name(name: &str) -> Option<Theme> {
        Self::ALL.into_iter().find(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// The theme after this one (for a cycle-theme key).
    pub fn next(&self) -> Theme {
        let i = Self::ALL.iter().position(|t| t.name == self.name).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_resolve_by_name_and_cycle() {
        assert_eq!(Theme::by_name("ICE"), Some(Theme::ICE));
        assert_eq!(Theme::by_name("nope"), None);
        let mut t = Theme::DEFAULT;
        for _ in 0..Theme::ALL.len() {
            t = t.next();
        }
        assert_eq!(t, Theme::DEFAULT);
    }
}
