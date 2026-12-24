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
    /// Player / owner colours, one per player slot (`ss_sim::MAX_PLAYERS`). The first
    /// four are the original hot pink, cyan, lime and amber; the rest alternate hue
    /// families and lightness so neighbouring slots never look alike, and all of them
    /// stay bright on the dark navy backdrop (tested below).
    pub const OWNERS: [u32; OWNER_COLORS] = [
        0xFF3D7F, 0x3DF5FF, 0xB6FF3D, 0xFFB23D, // pink, cyan, lime, amber
        0xA66BFF, 0xFF5A36, 0x2BFFB0, 0xFFF35C, // violet, red, mint, yellow
        0x4D7DFF, 0xFF5CF0, 0xE8E8F2, 0xFF9EC8, // blue, magenta, white, rose
        0xC98A4B, 0x9DB8FF, 0x2DB84D, 0xFFCFA0, // bronze, periwinkle, green, peach
    ];
    /// Colourblind-safe owner colours. The first four follow the Okabe-Ito set
    /// (orange, sky blue, yellow, reddish purple), brightened for a dark backdrop;
    /// they differ in lightness as well as hue, so they stay apart under protan,
    /// deutan and tritan vision and in greyscale. Slots 5..16 were picked greedily to
    /// stay apart from every earlier slot under normal, protan, deutan and tritan
    /// vision (simulated, tested below). Sixteen colours can't be as far apart as
    /// four, so the HUD's numbered player tags carry identity too.
    pub const OWNERS_COLORBLIND: [u32; OWNER_COLORS] = [
        0xFF8A1F, 0x4DB8FF, 0xF6EE5A, 0xD77FC6, // orange, sky blue, yellow, purple
        0x8844FF, 0xDD0044, 0xCCFFDD, 0xAA9988, // violet, crimson, pale mint, taupe
        0x5566CC, 0x66FF99, 0xAA6600, 0xCC3388, // slate blue, spring green, ochre, plum
        0xFFBBEE, 0x88BB66, 0x008855, 0xBBDD66, // pale pink, sage, teal green, pear
    ];
    /// Short names for the default colours (win banners, lobby lists).
    pub const OWNER_NAMES: [&'static str; OWNER_COLORS] = [
        "PINK",
        "CYAN",
        "LIME",
        "AMBER",
        "VIOLET",
        "RED",
        "MINT",
        "YELLOW",
        "BLUE",
        "MAGENTA",
        "WHITE",
        "ROSE",
        "BRONZE",
        "PERIWINKLE",
        "GREEN",
        "PEACH",
    ];

    /// The active owner palette (see [`Style::set_colorblind`]).
    pub fn owners() -> [u32; OWNER_COLORS] {
        if COLORBLIND.load(std::sync::atomic::Ordering::Relaxed) { Self::OWNERS_COLORBLIND } else { Self::OWNERS }
    }

    /// The active colour of owner `i` (non-player owners wrap around).
    pub fn owner(i: usize) -> u32 {
        Self::owners()[i % OWNER_COLORS]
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

/// One colour per player slot.
pub const OWNER_COLORS: usize = ss_sim::MAX_PLAYERS;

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
    /// 1 = layered-shapes backdrop: big drifting shapes in several shades whose
    /// colours keep shifting. 0 = the classic gradient with light shafts.
    pub shapes: f32,
    /// Per-map colour families, cycled by map (a new one every fight):
    /// `[backdrop dark, mid, light, block dark, mid, light]`. Empty = the fixed colours above.
    pub palettes: &'static [[u32; 6]],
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
        shapes: 0.0,
        palettes: &[],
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
        shapes: 0.0,
        palettes: &[],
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
        shapes: 0.0,
        palettes: &[],
    };
    /// The default: blocks filled with layered shapes (circles, rounded squares,
    /// triangles) that drift, turn and keep sliding between three bright shades,
    /// over a near-black backdrop of the same shapes in a contrasting colour. Every
    /// map gets its own pair of colour families.
    pub const SHAPES: Theme = Theme {
        name: "shapes",
        bg_center: Self::SHAPE_PALETTES[0][1],
        bg_edge: Self::SHAPE_PALETTES[0][0],
        shaft: Self::SHAPE_PALETTES[0][2],
        block: Self::SHAPE_PALETTES[0][4],
        block_top: Self::SHAPE_PALETTES[0][5],
        block_streak: Self::SHAPE_PALETTES[0][3],
        streaks: 0.0,
        shaft_strength: 0.0,
        shadow_strength: 0.62,
        shapes: 1.0,
        palettes: &Self::SHAPE_PALETTES,
    };
    /// `[backdrop dark, mid, light, block dark, mid, light]`: ember, reef, blossom, ice,
    /// gold, coral and violet. Block shades run across neighbouring hues, not just
    /// brightness. Backdrops stay near black so blocks, players and bullets carry the
    /// picture (tested below).
    pub const SHAPE_PALETTES: [[u32; 6]; 7] = [
        [0x07101E, 0x10203A, 0x24415E, 0xB23A24, 0xE8702A, 0xFFB84A],
        [0x050A22, 0x0A1C38, 0x124458, 0x0AA5B0, 0x2FC277, 0xA8E85A],
        [0x050E1C, 0x0A2030, 0x12404C, 0xB44E96, 0xEE7A9E, 0xFFA97C],
        [0x050A22, 0x0A2038, 0x144A5C, 0x6FAED0, 0xBFDFEC, 0xF4FBFF],
        [0x08160F, 0x12301F, 0x20503A, 0xB4521A, 0xE79A22, 0xFFE06A],
        [0x0D0B26, 0x1B1850, 0x2A2670, 0xB0306A, 0xEE5F6E, 0xFFB08A],
        [0x0B1018, 0x182433, 0x2A4259, 0x4C50D8, 0x8A6CF2, 0xE09CF6],
    ];

    pub const ALL: [Theme; 4] = [Self::SHAPES, Self::SLATE_PINK, Self::ICE, Self::SAND];
    pub const NAMES: [&'static str; 4] = [Self::SHAPES.name, Self::SLATE_PINK.name, Self::ICE.name, Self::SAND.name];
    pub const DEFAULT: Theme = Self::SHAPES;

    /// `[backdrop dark, mid, light, block dark, mid, light]` for the map at `map_index`.
    pub fn colors_for(&self, map_index: u16) -> [u32; 6] {
        if self.palettes.is_empty() {
            return [self.bg_edge, self.bg_center, self.shaft, self.block_streak, self.block, self.block_top];
        }
        self.palettes[map_index as usize % self.palettes.len()]
    }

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

    fn luminance(rgb: u32) -> f32 {
        let c = hex(rgb);
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    /// CIE L*a*b* (D65) of an sRGB hex colour, optionally seen through a colour
    /// vision deficiency (Machado et al. 2009, severity 1, on linear RGB).
    fn lab_cvd(rgb: u32, cvd: Option<&[[f32; 3]; 3]>) -> [f32; 3] {
        let mut c = hex(rgb);
        if let Some(m) = cvd {
            let s = c;
            for i in 0..3 {
                c[i] = (m[i][0] * s[0] + m[i][1] * s[1] + m[i][2] * s[2]).clamp(0.0, 1.0);
            }
        }
        let x = (0.4124 * c[0] + 0.3576 * c[1] + 0.1805 * c[2]) / 0.9505;
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let z = (0.0193 * c[0] + 0.1192 * c[1] + 0.9505 * c[2]) / 1.089;
        let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
        let (fx, fy, fz) = (f(x), f(y), f(z));
        [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
    }

    fn lab(rgb: u32) -> [f32; 3] {
        lab_cvd(rgb, None)
    }

    fn de(a: [f32; 3], b: [f32; 3]) -> f32 {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }

    const PROTAN: [[f32; 3]; 3] = [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]];
    const DEUTAN: [[f32; 3]; 3] = [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]];
    const TRITAN: [[f32; 3]; 3] = [[1.255528, -0.076749, -0.178779], [-0.078411, 0.930809, 0.147602], [0.004733, 0.691367, 0.303900]];

    #[test]
    fn colourblind_palette_stays_apart_under_simulated_cvd() {
        for (name, m) in [("protan", &PROTAN), ("deutan", &DEUTAN), ("tritan", &TRITAN)] {
            let pal = Style::OWNERS_COLORBLIND;
            for (i, &a) in pal.iter().enumerate() {
                for (j, &b) in pal.iter().enumerate().skip(i + 1) {
                    let d = de(lab_cvd(a, Some(m)), lab_cvd(b, Some(m)));
                    assert!(d >= 15.0, "{name}: colourblind colours {i} ({a:06x}) and {j} ({b:06x}) look alike: dE {d:.1}");
                }
            }
        }
    }

    #[test]
    fn sixteen_owner_colours_are_distinct_and_readable() {
        // Classic themes: plain dark backdrops, so luminance contrast carries it.
        let bg = luminance(Theme::SLATE_PINK.bg_center).max(luminance(Theme::ICE.bg_center)).max(luminance(Theme::SAND.bg_center));
        for (name, pal, min_de) in [("default", Style::OWNERS, 25.0), ("colourblind", Style::OWNERS_COLORBLIND, 20.0)] {
            for (i, &a) in pal.iter().enumerate() {
                // WCAG contrast against the brightest backdrop centre.
                let contrast = (luminance(a) + 0.05) / (bg + 0.05);
                assert!(contrast >= 3.0, "{name} colour {i} ({a:06x}) contrast {contrast:.2}");
                for (j, &b) in pal.iter().enumerate().skip(i + 1) {
                    let de = de(lab(a), lab(b));
                    assert!(de >= min_de, "{name} colours {i} ({a:06x}) and {j} ({b:06x}) too close: dE {de:.1}");
                }
            }
            let mut uniq = pal.to_vec();
            uniq.sort_unstable();
            uniq.dedup();
            assert_eq!(uniq.len(), OWNER_COLORS, "{name} palette has duplicates");
        }
    }

    /// Players fight in front of the backdrop: every owner colour must stand apart
    /// from all of its shades, and the blocks must stand out from it too. On a block
    /// of a similar hue a player is carried by the ink outline, so that needs contrast.
    #[test]
    fn owner_colours_read_on_every_shape_palette() {
        for pal in &Theme::SHAPE_PALETTES {
            for &bg in &pal[..3] {
                for &o in Style::OWNERS.iter().chain(Style::OWNERS_COLORBLIND.iter()) {
                    let d = de(lab(o), lab(bg));
                    assert!(d >= 25.0, "owner {o:06x} on shade {bg:06x}: dE {d:.1}");
                }
            }
            for &block in &pal[4..] {
                let ink = (luminance(block) + 0.05) / (luminance(Style::INK) + 0.05);
                assert!(ink >= 2.5, "block shade {block:06x}: ink contrast {ink:.2}");
                let blocks = (luminance(block) + 0.05) / (luminance(pal[1]) + 0.05);
                assert!(blocks >= 2.5, "block {block:06x} on {:06x}: contrast {blocks:.2}", pal[1]);
            }
        }
        assert_ne!(Theme::SHAPES.colors_for(0), Theme::SHAPES.colors_for(1), "each map gets its own colours");
        assert_eq!(Theme::SLATE_PINK.colors_for(3)[1], Theme::SLATE_PINK.bg_center);
    }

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
