//! Player looks: characters built in the main menu's character creator from
//! original procedural parts (eyes, brows, mouths, face details, headwear) that
//! the player drags, scales, rotates and recolours on their blob.
//!
//! Purely cosmetic. A [`Look`] never reaches the sim: it is drawn on top of the
//! player body by its own instanced pipeline (one draw call for every part of
//! every player), and online it travels in the lobby handshake as an opaque
//! byte blob ([`Look::encode`]) outside the deterministic state and checksum.
//!
//! Every shape is a signed-distance function in `shaders/avatar.wgsl`; nothing
//! is a texture or sprite sheet. Part ids are stable (saved files and the wire
//! format store them), so new parts get new ids and old ids are never reused.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::color::{Style, hex};
use crate::visuals::PlayerAnim;

/// Parts per character (also the wire cap).
pub const MAX_PARTS: usize = 16;
/// Half size of a part's quad at scale 1, in body radii.
pub const PART_UNIT: f32 = 0.3;
/// Player body radius at rest (world units); matches the player shader.
pub const BODY_RADIUS: f32 = 0.45;
/// How far the body rides above the player position (mirrors `BODY_LIFT` in scene.wgsl).
pub const BODY_LIFT: f32 = 0.13;
/// Scale limits (editor and decoder).
pub const MIN_SCALE: f32 = 0.3;
pub const MAX_SCALE: f32 = 4.0;
/// Parts may sit this far from the body centre (body radii).
pub const MAX_OFFSET: f32 = 2.2;
/// Longest character name.
pub const MAX_NAME: usize = 16;

/// Where a part goes; the creator groups its palette by slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Eyes,
    Brows,
    Mouth,
    /// Face details (glasses, moustache, blush...): follow the aim like the face.
    Face,
    /// Headwear and horns: stay put on the body.
    Head,
}

impl Slot {
    pub const ALL: [Slot; 5] = [Slot::Eyes, Slot::Brows, Slot::Mouth, Slot::Face, Slot::Head];

    pub fn label(self) -> &'static str {
        match self {
            Slot::Eyes => "EYES",
            Slot::Brows => "BROWS",
            Slot::Mouth => "MOUTHS",
            Slot::Face => "FACE",
            Slot::Head => "HEAD",
        }
    }

    /// Face slots slide with the aim (the blob "looks" where it shoots).
    pub fn follows_aim(self) -> bool {
        !matches!(self, Slot::Head)
    }
}

/// One entry of the part catalog.
#[derive(Clone, Copy, Debug)]
pub struct PartDef {
    /// Stable id (shader style id, save files, wire format).
    pub id: u8,
    pub label: &'static str,
    pub slot: Slot,
    /// Default position (body radii, y up). Pairs use `x` and `-x`.
    pub pos: [f32; 2],
    pub scale: f32,
    /// Default colour (index into [`COLORS`]).
    pub color: u8,
    /// Added as a mirrored pair (eyes, brows, horns, ears).
    pub pair: bool,
}

const fn def(id: u8, label: &'static str, slot: Slot, pos: [f32; 2], scale: f32, color: u8, pair: bool) -> PartDef {
    PartDef { id, label, slot, pos, scale, color, pair }
}

use Slot::*;

/// Every part. Ids are stable; append new parts with new ids.
pub const CATALOG: &[PartDef] = &[
    // Eyes.
    def(0, "DOT", Eyes, [0.38, 0.15], 1.0, C_INK, true),
    def(1, "ROUND", Eyes, [0.38, 0.15], 1.0, C_INK, true),
    def(2, "SLEEPY", Eyes, [0.38, 0.12], 1.0, C_PLAYER, true),
    def(3, "GRUMPY", Eyes, [0.38, 0.12], 1.0, C_INK, true),
    def(4, "STAR", Eyes, [0.38, 0.15], 1.0, C_YELLOW, true),
    def(5, "SPIRAL", Eyes, [0.38, 0.15], 1.0, C_INK, true),
    def(6, "CROSS", Eyes, [0.38, 0.15], 0.9, C_INK, true),
    def(7, "BIG EYE", Eyes, [0.0, 0.18], 1.9, C_TEAL, false),
    def(8, "HAPPY", Eyes, [0.38, 0.15], 1.0, C_INK, true),
    def(9, "PIXEL", Eyes, [0.38, 0.15], 1.0, C_INK, true),
    def(10, "SHINY", Eyes, [0.38, 0.15], 1.05, C_BLUE, true),
    def(11, "HEART", Eyes, [0.38, 0.15], 1.0, C_PINK, true),
    // Brows.
    def(20, "BAR", Brows, [0.38, 0.55], 1.0, C_INK, true),
    def(21, "ARCH", Brows, [0.38, 0.55], 1.0, C_INK, true),
    def(22, "THICK", Brows, [0.38, 0.52], 1.0, C_INK, true),
    def(23, "DOT", Brows, [0.34, 0.55], 0.8, C_INK, true),
    def(24, "SLANT", Brows, [0.36, 0.5], 1.0, C_INK, true),
    // Mouths.
    def(40, "LINE", Mouth, [0.0, -0.3], 1.0, C_INK, false),
    def(41, "SMILE", Mouth, [0.0, -0.3], 1.0, C_INK, false),
    def(42, "GRIN", Mouth, [0.0, -0.32], 1.0, C_WHITE, false),
    def(43, "OH", Mouth, [0.0, -0.32], 0.8, C_INK, false),
    def(44, "FROWN", Mouth, [0.0, -0.36], 1.0, C_INK, false),
    def(45, "ZIGZAG", Mouth, [0.0, -0.32], 1.0, C_INK, false),
    def(46, "FANGS", Mouth, [0.0, -0.3], 1.0, C_WHITE, false),
    def(47, "TONGUE", Mouth, [0.0, -0.3], 1.0, C_PINK, false),
    def(48, "CAT", Mouth, [0.0, -0.3], 1.0, C_INK, false),
    def(49, "CLENCHED", Mouth, [0.0, -0.32], 1.0, C_WHITE, false),
    def(50, "SMIRK", Mouth, [0.05, -0.3], 1.0, C_INK, false),
    // Face details.
    def(60, "SPECS", Face, [0.0, 0.15], 2.6, C_INK, false),
    def(61, "SHADES", Face, [0.0, 0.17], 2.6, C_INK, false),
    def(62, "MONOCLE", Face, [0.38, 0.15], 1.1, C_GOLD, false),
    def(63, "MOUSTACHE", Face, [0.0, -0.17], 1.4, C_BROWN, false),
    def(64, "BEARD", Face, [0.0, -0.55], 2.0, C_BROWN, false),
    def(65, "BLUSH", Face, [0.55, -0.12], 0.8, C_PINK, true),
    def(66, "FRECKLES", Face, [0.5, -0.08], 0.8, C_BROWN, true),
    def(67, "SCAR", Face, [-0.42, 0.25], 1.0, C_RED, false),
    def(68, "PLASTER", Face, [0.48, 0.42], 0.8, C_PEACH, false),
    def(69, "BANDANA", Face, [0.0, -0.45], 2.4, C_RED, false),
    def(70, "VISOR", Face, [0.0, 0.17], 2.7, C_TEAL, false),
    // Headwear.
    def(80, "TOP HAT", Head, [0.0, 1.05], 1.9, C_INK, false),
    def(81, "BEANIE", Head, [0.0, 0.88], 2.2, C_RED, false),
    def(82, "PARTY HAT", Head, [0.1, 1.08], 1.7, C_PURPLE, false),
    def(83, "HORN", Head, [0.5, 0.85], 1.0, C_WHITE, true),
    def(84, "ANTENNA", Head, [0.0, 1.15], 1.5, C_GREY, false),
    def(85, "HALO", Head, [0.0, 1.22], 2.0, C_GOLD, false),
    def(86, "EAR", Head, [0.55, 0.8], 1.1, C_PLAYER, true),
    def(87, "SPROUT", Head, [0.0, 1.1], 1.3, C_GREEN, false),
    def(88, "BOW", Head, [0.45, 0.85], 1.2, C_PINK, false),
    def(89, "HEADBAND", Head, [0.0, 0.62], 2.6, C_RED, false),
    def(90, "CAP", Head, [0.05, 0.86], 2.2, C_BLUE, false),
    def(91, "MOHAWK", Head, [0.0, 1.0], 1.6, C_ORANGE, false),
    def(92, "TIARA", Head, [0.0, 1.0], 1.5, C_GOLD, false),
];

/// Style id the editor uses to draw a body (never in a saved look).
pub const BODY_STYLE: u8 = 255;
/// Editor handle styles.
pub const HANDLE_SCALE: u8 = 253;
pub const HANDLE_ROTATE: u8 = 254;

pub fn part_def(id: u8) -> Option<&'static PartDef> {
    CATALOG.iter().find(|d| d.id == id)
}

pub fn parts_in(slot: Slot) -> impl Iterator<Item = &'static PartDef> {
    CATALOG.iter().filter(move |d| d.slot == slot)
}

// Colour indices.
pub const C_INK: u8 = 0;
pub const C_WHITE: u8 = 1;
/// The player's own (owner / team) colour.
pub const C_PLAYER: u8 = 2;
pub const C_RED: u8 = 3;
pub const C_ORANGE: u8 = 4;
pub const C_YELLOW: u8 = 5;
pub const C_GREEN: u8 = 6;
pub const C_TEAL: u8 = 7;
pub const C_BLUE: u8 = 8;
pub const C_PURPLE: u8 = 9;
pub const C_PINK: u8 = 10;
pub const C_BROWN: u8 = 11;
pub const C_GREY: u8 = 12;
pub const C_GOLD: u8 = 13;
pub const C_PEACH: u8 = 14;

/// Part colours (sRGB hex). `C_INK` and `C_PLAYER` are resolved per player / theme.
pub const COLORS: [u32; 15] = [
    Style::INK,
    0xF4F1EA,
    0xFFFFFF,
    0xE5484D,
    0xF2994A,
    0xF6D04D,
    0x5BC46A,
    0x3CC7B8,
    0x4A7CF0,
    0x9B6AF0,
    0xF27BB5,
    0x8A5A3B,
    0x9097A6,
    0xE8B84A,
    0xF1C7A5,
];

/// One placed part.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    /// Catalog id ([`PartDef::id`]).
    pub style: u8,
    /// Centre in body radii (y up; 0,0 is the body centre).
    pub pos: [f32; 2],
    pub scale: f32,
    /// Radians, counter-clockwise.
    pub rot: f32,
    /// Index into [`COLORS`].
    pub color: u8,
    /// Mirrored left-right.
    pub flip: bool,
}

impl Default for Part {
    fn default() -> Self {
        Self { style: 0, pos: [0.0; 2], scale: 1.0, rot: 0.0, color: C_INK, flip: false }
    }
}

impl Part {
    pub fn new(d: &PartDef, side: f32) -> Self {
        Self { style: d.id, pos: [d.pos[0] * side, d.pos[1]], scale: d.scale, rot: 0.0, color: d.color, flip: side < 0.0 }
    }

    pub fn slot(&self) -> Slot {
        part_def(self.style).map_or(Slot::Face, |d| d.slot)
    }

    /// Clamp into the editor's ranges (also applied to loaded and received looks).
    pub fn sanitized(mut self) -> Self {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.pos = [fin(self.pos[0], 0.0).clamp(-MAX_OFFSET, MAX_OFFSET), fin(self.pos[1], 0.0).clamp(-MAX_OFFSET, MAX_OFFSET)];
        self.scale = fin(self.scale, 1.0).clamp(MIN_SCALE, MAX_SCALE);
        self.rot = wrap_angle(fin(self.rot, 0.0));
        if self.color as usize >= COLORS.len() {
            self.color = C_INK;
        }
        self
    }
}

pub fn wrap_angle(a: f32) -> f32 {
    if (-std::f32::consts::PI..=std::f32::consts::PI).contains(&a) {
        return a;
    }
    let t = std::f32::consts::TAU;
    let r = (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI;
    if r.is_finite() { r } else { 0.0 }
}

/// A character: a name and its parts, drawn in order (later parts on top).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub name: String,
    pub parts: Vec<Part>,
}

impl Default for Look {
    fn default() -> Self {
        Self::classic()
    }
}

/// Wire format version (first byte of [`Look::encode`]).
const WIRE_VERSION: u8 = 1;
/// Bytes per part on the wire.
const WIRE_PART: usize = 9;
/// Largest encoded look.
pub const MAX_WIRE: usize = 2 + MAX_PARTS * WIRE_PART;

impl Look {
    /// The stock face: two dot eyes and a flat mouth.
    pub fn classic() -> Self {
        Self::from_ids("CLASSIC", &[(0, 0.0)], &[40])
    }

    fn from_ids(name: &str, pairs: &[(u8, f32)], singles: &[u8]) -> Self {
        let mut parts = Vec::new();
        for &(id, rot) in pairs {
            if let Some(d) = part_def(id) {
                let mut a = Part::new(d, 1.0);
                let mut b = Part::new(d, -1.0);
                a.rot = rot;
                b.rot = -rot;
                parts.push(b);
                parts.push(a);
            }
        }
        for &id in singles {
            if let Some(d) = part_def(id) {
                parts.push(Part::new(d, 1.0));
            }
        }
        Self { name: name.into(), parts }
    }

    /// Built-in characters (templates in the creator; bots wear them).
    pub fn presets() -> Vec<Look> {
        let mut v = vec![
            Self::classic(),
            Self::from_ids("GRUMP", &[(3, 0.0), (24, 0.0)], &[44]),
            Self::from_ids("SPARKLE", &[(4, 0.0), (65, 0.0)], &[42, 88]),
            Self::from_ids("PROFESSOR", &[(1, 0.0)], &[60, 63, 80]),
            Self::from_ids("ROBO", &[(9, 0.0)], &[49, 84]),
            Self::from_ids("IMP", &[(3, 0.0), (83, -0.35)], &[46]),
            Self::from_ids("SNOOZE", &[(2, 0.0)], &[43, 81]),
            Self::from_ids("PARTY", &[(8, 0.0)], &[47, 82]),
            Self::from_ids("CYCLOPS", &[], &[7, 48, 87]),
            Self::from_ids("ROOKIE", &[(10, 0.0), (21, 0.0)], &[41, 90]),
            Self::from_ids("OUTLAW", &[(0, 0.0), (22, 0.0)], &[69, 67, 89]),
            Self::from_ids("ANGEL", &[(8, 0.0)], &[50, 85, 65]),
        ];
        // Small hand-tuned touches.
        for l in &mut v {
            for p in &mut l.parts {
                match p.style {
                    43 => p.scale = 0.6,
                    65 => p.pos = [p.pos[0] * 1.05, -0.15],
                    _ => {}
                }
            }
        }
        v
    }

    /// Clamp everything into range, drop unknown parts and parts past the cap.
    pub fn sanitized(mut self) -> Self {
        self.parts.retain(|p| part_def(p.style).is_some());
        self.parts.truncate(MAX_PARTS);
        for p in &mut self.parts {
            *p = p.sanitized();
        }
        self.name = clean_name(&self.name);
        self
    }

    /// Compact bytes for the lobby handshake (no name). At most [`MAX_WIRE`] bytes.
    pub fn encode(&self) -> Vec<u8> {
        let n = self.parts.len().min(MAX_PARTS);
        let mut out = Vec::with_capacity(2 + n * WIRE_PART);
        out.push(WIRE_VERSION);
        out.push(n as u8);
        for p in self.parts.iter().take(n) {
            let p = p.sanitized();
            let q = |v: f32| ((v * 1024.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16).to_le_bytes();
            out.push(p.style);
            out.push(p.color);
            out.push(p.flip as u8);
            out.extend_from_slice(&q(p.pos[0]));
            out.extend_from_slice(&q(p.pos[1]));
            out.push(((p.scale - MIN_SCALE) / (MAX_SCALE - MIN_SCALE) * 255.0).round().clamp(0.0, 255.0) as u8);
            out.push(((p.rot / std::f32::consts::PI) * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
        }
        out
    }

    /// Inverse of [`Look::encode`]; `None` for anything malformed. Unknown part ids
    /// (a newer build's parts) are skipped rather than refusing the whole look.
    pub fn decode(b: &[u8]) -> Option<Look> {
        if b.len() < 2 || b[0] != WIRE_VERSION {
            return None;
        }
        let n = b[1] as usize;
        if n > MAX_PARTS || b.len() < 2 + n * WIRE_PART {
            return None;
        }
        let mut parts = Vec::with_capacity(n);
        for k in 0..n {
            let s = &b[2 + k * WIRE_PART..2 + (k + 1) * WIRE_PART];
            let i16_at = |o: usize| i16::from_le_bytes([s[o], s[o + 1]]) as f32 / 1024.0;
            let p = Part {
                style: s[0],
                color: s[1],
                flip: s[2] & 1 != 0,
                pos: [i16_at(3), i16_at(5)],
                scale: MIN_SCALE + s[7] as f32 / 255.0 * (MAX_SCALE - MIN_SCALE),
                rot: s[8] as i8 as f32 / 127.0 * std::f32::consts::PI,
            };
            if part_def(p.style).is_some() {
                parts.push(p.sanitized());
            }
        }
        Some(Look { name: String::new(), parts })
    }
}

/// Upper-case letters, digits, spaces and a few symbols, at most [`MAX_NAME`].
pub fn clean_name(s: &str) -> String {
    let n: String = s
        .trim_start()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '!'))
        .map(|c| c.to_ascii_uppercase())
        .take(MAX_NAME)
        .collect();
    let t = n.trim();
    if t.is_empty() { "PLAYER".into() } else { t.into() }
}

// ------------------------------------------------------------------ drawing

/// One part on screen or in the world (5 x vec4, like the player instances).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct PartInst {
    /// centre.xy, half size, rotation (rad, CCW)
    pub a: [f32; 4],
    /// colour (linear rgb), visibility
    pub b: [f32; 4],
    /// style id, flip (+1 / -1), blink 0..1, outline width (quad units)
    pub c: [f32; 4],
    /// look.xy (pupil direction, part frame), selected highlight, use theme ink (1/0)
    pub d: [f32; 4],
    /// body colour (linear rgb; used by the editor body and "player" parts), time seed
    pub e: [f32; 4],
}

const STRIDE: u64 = std::mem::size_of::<PartInst>() as u64;
const WORLD_CAP: usize = MAX_PARTS * ss_sim::MAX_PLAYERS;
const UI_CAP: usize = 512;

/// Resolve a part colour to linear RGB. `ink` = use the theme's outline colour.
pub fn part_rgb(color: u8, player: [f32; 4]) -> ([f32; 3], bool) {
    match color {
        C_INK => ([0.0; 3], true),
        C_PLAYER => ([player[0], player[1], player[2]], false),
        c => {
            let h = hex(COLORS.get(c as usize).copied().unwrap_or(Style::INK));
            ([h[0], h[1], h[2]], false)
        }
    }
}

/// Screen-space instance for a part centred at `center` px, `half` px.
#[allow(clippy::too_many_arguments)]
pub fn screen_inst(p: &Part, center: Vec2, half: f32, player: [f32; 4], look: Vec2, blink: f32, selected: f32, t: f32) -> PartInst {
    let (rgb, ink) = part_rgb(p.color, player);
    let flip = if p.flip { -1.0 } else { 1.0 };
    let l = rot(look, -p.rot);
    PartInst {
        a: [center.x, center.y, half, p.rot],
        b: [rgb[0], rgb[1], rgb[2], 1.0],
        c: [p.style as f32, flip, blink, (1.6 / half.max(1.0)).min(0.2)],
        d: [l.x * flip, l.y, selected, ink as u32 as f32],
        e: [player[0], player[1], player[2], t],
    }
}

/// The editor's body blob (screen space): radius `r` px.
pub fn body_inst(center: Vec2, r: f32, player: [f32; 4], t: f32) -> PartInst {
    PartInst {
        a: [center.x, center.y, r * 1.08, 0.0],
        b: [player[0], player[1], player[2], 1.0],
        c: [BODY_STYLE as f32, 1.0, 0.0, (2.2 / r.max(1.0)).min(0.2)],
        d: [0.0, 0.0, 0.0, 1.0],
        e: [player[0], player[1], player[2], t],
    }
}

/// An editor handle (screen space): `style` is [`HANDLE_SCALE`] or [`HANDLE_ROTATE`].
pub fn handle_inst(style: u8, center: Vec2, r: f32, hot: bool) -> PartInst {
    let k = if hot { 1.15 } else { 1.0 };
    PartInst {
        a: [center.x, center.y, r * k, 0.0],
        b: [1.0, 1.0, 1.0, 1.0],
        c: [style as f32, 1.0, 0.0, (1.6 / r.max(1.0)).min(0.25)],
        d: [0.0; 4],
        e: [0.0; 4],
    }
}

fn rot(v: Vec2, a: f32) -> Vec2 {
    let (s, c) = a.sin_cos();
    Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// Per-player world state the part transform needs (mirrors the player instance).
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub pos: Vec2,
    /// Squash & stretch times body size.
    pub scale: Vec2,
    pub aim: Vec2,
    pub spawn_scale: f32,
    pub vis: f32,
    pub color: [f32; 4],
}

impl Pose {
    pub fn new(pos: Vec2, scale: Vec2, aim: Vec2, anim: &PlayerAnim, vis: f32, color: [f32; 4]) -> Self {
        Self { pos, scale, aim, spawn_scale: anim.spawn_scale(), vis, color }
    }
}

/// GPU side: world parts (drawn over players in the LDR overlay) and editor UI parts.
pub struct AvatarDraw {
    p_world: wgpu::RenderPipeline,
    p_ui: wgpu::RenderPipeline,
    world_buf: wgpu::Buffer,
    ui_buf: wgpu::Buffer,
    world: Vec<PartInst>,
    /// Screen-space parts for the creator (cleared after every frame's upload).
    pub ui: Vec<PartInst>,
    n_world: u32,
    n_ui: u32,
    /// Each sim player's look (`None` = the stock face drawn by the player shader).
    pub looks: [Option<Look>; ss_sim::MAX_PLAYERS],
}

pub const SHADER: &str = include_str!("shaders/avatar.wgsl");

impl AvatarDraw {
    pub fn new(device: &wgpu::Device, layout: &wgpu::PipelineLayout, output: wgpu::TextureFormat) -> Self {
        let src = format!("{}{}", include_str!("shaders/common.wgsl"), SHADER);
        let module = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("avatar"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4];
        let buffers =
            [Some(wgpu::VertexBufferLayout { array_stride: STRIDE, step_mode: wgpu::VertexStepMode::Instance, attributes: &attrs })];
        let pipe = |label: &str, vs: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_part"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: output,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let buf = |label: &str, n: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: STRIDE * n as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            p_world: pipe("avatar_world", "vs_world"),
            p_ui: pipe("avatar_ui", "vs_screen"),
            world_buf: buf("avatar_world", WORLD_CAP),
            ui_buf: buf("avatar_ui", UI_CAP),
            world: Vec::with_capacity(WORLD_CAP),
            ui: Vec::with_capacity(UI_CAP),
            n_world: 0,
            n_ui: 0,
            looks: Default::default(),
        }
    }

    pub fn has_look(&self, player: usize) -> bool {
        self.looks.get(player).is_some_and(|l| l.is_some())
    }

    /// Where the player's HP bar sits (local units above the body centre): the stock
    /// 0.95, raised over tall hats so it stays readable.
    /// `stretch`: the body's current y scale (squash & stretch times size).
    pub fn bar_height(&self, player: usize, stretch: f32) -> f32 {
        let Some(Some(look)) = self.looks.get(player) else { return 0.95 };
        let top = look.parts.iter().map(|p| p.pos[1] + PART_UNIT * p.scale * 0.85).fold(0.0f32, f32::max) * BODY_RADIUS;
        (BODY_LIFT + (stretch - 1.0) * 0.5 + top * stretch + 0.14).clamp(0.95, 1.5)
    }

    /// Queue `player`'s parts in world space.
    pub fn push_player(&mut self, player: usize, pose: &Pose, lean: f32, blink: f32, t: f32) {
        let Some(Some(look)) = self.looks.get(player) else { return };
        let sc = pose.scale;
        let s = pose.spawn_scale.max(0.0);
        let body_c = Vec2::new(0.0, BODY_LIFT + (sc.y - 1.0) * 0.5);
        let shift = pose.aim * Vec2::new(0.12, 0.085) * sc;
        let avg = (sc.x + sc.y) * 0.5;
        for p in look.parts.iter().take(MAX_PARTS) {
            if self.world.len() >= WORLD_CAP {
                break;
            }
            let follows = p.slot().follows_aim();
            let mut local = body_c + Vec2::from(p.pos) * BODY_RADIUS * sc;
            if follows {
                local += shift;
            }
            let c = pose.pos + rot(local, lean) * s;
            let half = PART_UNIT * BODY_RADIUS * p.scale * avg * s;
            let (rgb, ink) = part_rgb(p.color, pose.color);
            let flip = if p.flip { -1.0 } else { 1.0 };
            let angle = p.rot + lean;
            let l = rot(pose.aim, -angle);
            self.world.push(PartInst {
                a: [c.x, c.y, half, angle],
                b: [rgb[0], rgb[1], rgb[2], pose.vis],
                c: [p.style as f32, flip, blink, (0.045 / half.max(1e-3)).min(0.25)],
                d: [l.x * flip, l.y, 0.0, ink as u32 as f32],
                e: [pose.color[0], pose.color[1], pose.color[2], t + player as f32 * 1.7],
            });
        }
    }

    pub fn clear_world(&mut self) {
        self.world.clear();
    }

    pub fn upload(&mut self, queue: &wgpu::Queue) {
        self.n_world = self.world.len().min(WORLD_CAP) as u32;
        if self.n_world > 0 {
            queue.write_buffer(&self.world_buf, 0, bytemuck::cast_slice(&self.world[..self.n_world as usize]));
        }
        self.n_ui = self.ui.len().min(UI_CAP) as u32;
        if self.n_ui > 0 {
            queue.write_buffer(&self.ui_buf, 0, bytemuck::cast_slice(&self.ui[..self.n_ui as usize]));
        }
        self.ui.clear();
    }

    /// World parts (composite pass, after the LDR players). Returns draw calls.
    pub fn draw_world(&self, rp: &mut wgpu::RenderPass<'_>) -> u32 {
        if self.n_world == 0 {
            return 0;
        }
        rp.set_pipeline(&self.p_world);
        rp.set_vertex_buffer(0, self.world_buf.slice(..self.n_world as u64 * STRIDE));
        rp.draw(0..6, 0..self.n_world);
        1
    }

    /// Editor parts (composite pass, after the UI panels, under the text).
    pub fn draw_ui(&self, rp: &mut wgpu::RenderPass<'_>) -> u32 {
        if self.n_ui == 0 {
            return 0;
        }
        rp.set_pipeline(&self.p_ui);
        rp.set_vertex_buffer(0, self.ui_buf.slice(..self.n_ui as u64 * STRIDE));
        rp.draw(0..6, 0..self.n_ui);
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_ids_are_unique_and_fit_the_wire() {
        let mut ids: Vec<u8> = CATALOG.iter().map(|d| d.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate part ids");
        assert!(ids.iter().all(|&i| i < HANDLE_SCALE));
        for d in CATALOG {
            assert!((d.color as usize) < COLORS.len(), "{}", d.label);
            assert!((MIN_SCALE..=MAX_SCALE).contains(&d.scale), "{}", d.label);
        }
        for s in Slot::ALL {
            assert!(parts_in(s).count() >= 5, "{s:?} has too few parts");
        }
    }

    #[test]
    fn looks_round_trip_through_the_wire() {
        for l in Look::presets() {
            let b = l.encode();
            assert!(b.len() <= MAX_WIRE);
            let back = Look::decode(&b).expect("decodes");
            assert_eq!(back.parts.len(), l.parts.len(), "{}", l.name);
            for (a, b) in l.parts.iter().zip(&back.parts) {
                assert_eq!((a.style, a.color, a.flip), (b.style, b.color, b.flip));
                assert!((a.pos[0] - b.pos[0]).abs() < 1e-3 && (a.pos[1] - b.pos[1]).abs() < 1e-3);
                assert!((a.scale - b.scale).abs() < 0.02, "{} vs {}", a.scale, b.scale);
                assert!((a.rot - b.rot).abs() < 0.03);
            }
        }
    }

    #[test]
    fn decode_rejects_garbage_and_skips_unknown_parts() {
        assert!(Look::decode(&[]).is_none());
        assert!(Look::decode(&[9, 0]).is_none());
        assert!(Look::decode(&[1, 3, 0]).is_none(), "truncated");
        assert!(Look::decode(&[1, 200]).is_none(), "too many parts");
        let mut b = Look::classic().encode();
        b[2] = 254; // unknown style on the first part
        let l = Look::decode(&b).unwrap();
        assert_eq!(l.parts.len(), Look::classic().parts.len() - 1);
        // Random bytes never panic and always land in range.
        let mut x = 0x1234_5678u32;
        for _ in 0..2000 {
            let mut v = vec![1u8, (x % 17) as u8];
            for _ in 0..(x % 200) {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                v.push(x as u8);
            }
            if let Some(l) = Look::decode(&v) {
                for p in &l.parts {
                    assert!(p.scale >= MIN_SCALE && p.scale <= MAX_SCALE && p.pos[0].abs() <= MAX_OFFSET);
                }
            }
            x = x.wrapping_mul(2654435761).wrapping_add(1);
        }
    }

    #[test]
    fn sanitize_clamps_and_cleans() {
        let mut l = Look { name: "  my guy!! ~~ with a long name ".into(), parts: vec![Part::default(); MAX_PARTS + 5] };
        l.parts[0].scale = f32::NAN;
        l.parts[1].pos = [99.0, -99.0];
        l.parts[2].color = 200;
        l.parts[3].style = 250;
        let l = l.sanitized();
        assert_eq!(l.parts.len(), MAX_PARTS);
        assert_eq!(l.name, "MY GUY!!  WITH A");
        assert_eq!(l.parts[0].scale, 1.0);
        assert_eq!(l.parts[1].pos, [MAX_OFFSET, -MAX_OFFSET]);
        assert_eq!(l.parts[2].color, C_INK);
    }

    #[test]
    fn avatar_shader_validates() {
        let src = format!("{}{}", include_str!("shaders/common.wgsl"), SHADER);
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("valid");
    }
}
