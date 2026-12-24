//! Data-driven effect definitions.
//!
//! Plain Rust structs on purpose: M5 loads the same structs from RON, so
//! nothing here borrows from code. Two layers:
//!
//! * [`EmitterDef`]: how one *burst* of particles looks and moves (lifetime,
//!   speed, spread, curves for size / alpha / colour over lifetime). Packed
//!   into a small GPU table ([`EmitterGpu`]); particles only carry an index.
//! * [`EffectDef`]: what one sim `VisualEvent` kind triggers: emitter bursts
//!   plus decals, a light, a shockwave and juice (trauma, hit-stop, punch).
//!
//! Look target: explosions are clusters of soft overlapping round **blobs**
//! (white-hot -> yellow -> orange / owner colour) plus thin velocity-aligned
//! **streak** sparks, not glowy additive fuzz.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

pub const MAX_EMITTERS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// Soft filled circle.
    Blob,
    /// Elongated, velocity-aligned spark that stretches with speed.
    Streak,
}

#[derive(Clone, Debug)]
pub struct EmitterDef {
    pub name: String,
    /// Lifetime range (seconds).
    pub life: [f32; 2],
    /// Initial speed range (m/s).
    pub speed: [f32; 2],
    /// Half-angle of the emission cone in radians (PI = full circle).
    pub spread: f32,
    /// Exponential drag (1/s).
    pub drag: f32,
    /// Downward acceleration (m/s^2).
    pub gravity: f32,
    /// Radius range (blob) or half-width basis (streak), metres.
    pub size: [f32; 2],
    pub shape: Shape,
    /// Streak: extra half-length per m/s of speed.
    pub stretch: f32,
    /// Streak: half-width as a fraction of `size`.
    pub width: f32,
    /// Size multiplier at life = 0, 1/3, 2/3, 1 (piecewise linear). Pop, then shrink.
    pub size_curve: [f32; 4],
    /// Opacity at the same four points.
    pub alpha_curve: [f32; 4],
    /// Colour stops (linear RGB) at `color_t` positions.
    pub colors: [[f32; 3]; 4],
    /// How much of the owner's colour replaces each stop (0..1).
    pub owner_mix: [f32; 4],
    pub color_t: [f32; 4],
    /// HDR brightness multiplier (feeds bloom).
    pub intensity: f32,
    /// 0 = opaque-ish alpha blend (solid blobs), 1 = fully additive.
    pub additive: f32,
}

/// GPU layout of an emitter (11 x vec4 = 176 bytes).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct EmitterGpu {
    pub life_speed: [f32; 4],
    /// spread, drag, gravity, shape (0 blob / 1 streak)
    pub motion: [f32; 4],
    /// size min, size max, stretch, width
    pub size: [f32; 4],
    pub size_curve: [f32; 4],
    pub alpha_curve: [f32; 4],
    /// rgb + owner_mix
    pub col: [[f32; 4]; 4],
    pub col_t: [f32; 4],
    /// intensity, additive, 0, 0
    pub misc: [f32; 4],
}

impl EmitterDef {
    pub fn pack(&self) -> EmitterGpu {
        let c = |i: usize| [self.colors[i][0], self.colors[i][1], self.colors[i][2], self.owner_mix[i]];
        EmitterGpu {
            life_speed: [self.life[0], self.life[1], self.speed[0], self.speed[1]],
            motion: [self.spread, self.drag, self.gravity, if self.shape == Shape::Streak { 1.0 } else { 0.0 }],
            size: [self.size[0], self.size[1], self.stretch, self.width],
            size_curve: self.size_curve,
            alpha_curve: self.alpha_curve,
            col: [c(0), c(1), c(2), c(3)],
            col_t: self.color_t,
            misc: [self.intensity, self.additive, 0.0, 0.0],
        }
    }
}

/// Indices into the default emitter table.
pub mod em {
    pub const MUZZLE_SPARK: u8 = 0;
    pub const MUZZLE_PUFF: u8 = 1;
    pub const IMPACT_SPARK: u8 = 2;
    pub const IMPACT_PUFF: u8 = 3;
    pub const HIT_BLOB: u8 = 4;
    pub const HIT_SPARK: u8 = 5;
    pub const BLOCK_SPARK: u8 = 6;
    pub const BLOCK_BLOB: u8 = 7;
    pub const KILL_CORE: u8 = 8;
    pub const KILL_FIRE: u8 = 9;
    pub const KILL_EMBER: u8 = 10;
    pub const INK_DROPS: u8 = 11;
    pub const DUST: u8 = 12;
    pub const FIZZLE: u8 = 13;
    pub const KILL_SPARK: u8 = 14;
    pub const SOAK: u8 = 15;
}

const WHITE_HOT: [f32; 3] = [1.0, 0.96, 0.86];
const YELLOW: [f32; 3] = [1.0, 0.78, 0.2];
const ORANGE: [f32; 3] = [1.0, 0.4, 0.07];
const ASH: [f32; 3] = [0.55, 0.57, 0.64];

pub(crate) fn base(name: &str) -> EmitterDef {
    EmitterDef {
        name: name.to_string(),
        life: [0.3, 0.6],
        speed: [2.0, 8.0],
        spread: std::f32::consts::PI,
        drag: 2.0,
        gravity: 0.0,
        size: [0.1, 0.2],
        shape: Shape::Blob,
        stretch: 0.0,
        width: 0.3,
        size_curve: [0.35, 1.0, 0.75, 0.0],
        alpha_curve: [1.0, 1.0, 0.9, 0.0],
        colors: [WHITE_HOT, YELLOW, ORANGE, ORANGE],
        owner_mix: [0.0, 0.0, 0.3, 0.8],
        color_t: [0.0, 0.18, 0.5, 1.0],
        intensity: 1.4,
        additive: 0.0,
    }
}

pub(crate) fn spark(name: &str) -> EmitterDef {
    EmitterDef {
        shape: Shape::Streak,
        life: [0.18, 0.4],
        speed: [8.0, 20.0],
        drag: 1.6,
        gravity: 10.0,
        size: [0.05, 0.08],
        stretch: 0.03,
        width: 0.5,
        size_curve: [1.0, 1.0, 0.8, 0.0],
        alpha_curve: [1.0, 1.0, 0.8, 0.0],
        colors: [WHITE_HOT, WHITE_HOT, YELLOW, ORANGE],
        owner_mix: [0.0, 0.35, 0.75, 1.0],
        color_t: [0.0, 0.2, 0.55, 1.0],
        intensity: 2.2,
        additive: 0.6,
        ..base(name)
    }
}

/// The built-in emitter table (indices in [`em`]).
pub fn default_emitters() -> Vec<EmitterDef> {
    let mut v: Vec<EmitterDef> = Vec::with_capacity(MAX_EMITTERS);
    // 0 MUZZLE_SPARK
    v.push(EmitterDef {
        spread: 0.38,
        life: [0.1, 0.22],
        speed: [12.0, 26.0],
        gravity: 4.0,
        size: [0.04, 0.06],
        stretch: 0.025,
        ..spark("muzzle_spark")
    });
    // 1 MUZZLE_PUFF
    v.push(EmitterDef {
        spread: 0.5,
        life: [0.06, 0.12],
        speed: [3.0, 7.0],
        size: [0.1, 0.17],
        drag: 6.0,
        intensity: 1.8,
        colors: [WHITE_HOT, WHITE_HOT, YELLOW, ORANGE],
        owner_mix: [0.0, 0.2, 0.7, 1.0],
        ..base("muzzle_puff")
    });
    // 2 IMPACT_SPARK
    v.push(EmitterDef { spread: 0.95, life: [0.12, 0.34], speed: [5.0, 15.0], size: [0.04, 0.065], ..spark("impact_spark") });
    // 3 IMPACT_PUFF
    v.push(EmitterDef {
        spread: 1.2,
        life: [0.1, 0.2],
        speed: [1.0, 4.0],
        size: [0.07, 0.13],
        drag: 5.0,
        intensity: 1.2,
        owner_mix: [0.0, 0.3, 0.8, 1.0],
        ..base("impact_puff")
    });
    // 4 HIT_BLOB: round blobs bursting out of the victim, owner coloured.
    v.push(EmitterDef {
        spread: 1.35,
        life: [0.2, 0.45],
        speed: [3.0, 10.0],
        size: [0.1, 0.22],
        drag: 4.5,
        intensity: 1.5,
        owner_mix: [0.0, 0.35, 0.8, 1.0],
        ..base("hit_blob")
    });
    // 5 HIT_SPARK
    v.push(EmitterDef { spread: 0.9, speed: [7.0, 18.0], life: [0.15, 0.4], ..spark("hit_spark") });
    // 6 BLOCK_SPARK: radial ring of streaks.
    v.push(EmitterDef {
        spread: std::f32::consts::PI,
        speed: [9.0, 16.0],
        life: [0.18, 0.36],
        gravity: 2.0,
        drag: 2.2,
        colors: [WHITE_HOT, [0.75, 0.95, 1.0], [0.5, 0.85, 1.0], [0.4, 0.7, 1.0]],
        owner_mix: [0.0, 0.2, 0.6, 1.0],
        ..spark("block_spark")
    });
    // 7 BLOCK_BLOB
    v.push(EmitterDef {
        life: [0.14, 0.26],
        speed: [2.0, 6.0],
        size: [0.12, 0.2],
        drag: 6.0,
        colors: [WHITE_HOT, [0.8, 0.95, 1.0], [0.5, 0.8, 1.0], [0.4, 0.7, 1.0]],
        owner_mix: [0.0, 0.25, 0.7, 1.0],
        ..base("block_blob")
    });
    // 8 KILL_CORE: a few big white-hot blobs that pop and shrink fast.
    v.push(EmitterDef {
        life: [0.22, 0.42],
        speed: [0.5, 4.0],
        size: [0.55, 0.95],
        drag: 3.5,
        size_curve: [0.45, 1.0, 0.7, 0.0],
        intensity: 1.7,
        colors: [WHITE_HOT, WHITE_HOT, YELLOW, ORANGE],
        owner_mix: [0.0, 0.0, 0.3, 0.8],
        color_t: [0.0, 0.2, 0.5, 1.0],
        ..base("kill_core")
    });
    // 9 KILL_FIRE: cluster of overlapping round blobs, white-hot -> yellow -> orange -> owner.
    v.push(EmitterDef {
        life: [0.35, 0.8],
        speed: [2.0, 13.0],
        size: [0.22, 0.55],
        drag: 2.6,
        gravity: -1.5,
        intensity: 1.2,
        colors: [WHITE_HOT, YELLOW, ORANGE, [0.7, 0.2, 0.2]],
        owner_mix: [0.0, 0.0, 0.4, 0.9],
        color_t: [0.0, 0.14, 0.42, 1.0],
        ..base("kill_fire")
    });
    // 10 KILL_EMBER: long thin streak sparks that arc under gravity.
    v.push(EmitterDef {
        life: [0.45, 1.2],
        speed: [8.0, 28.0],
        gravity: 12.0,
        drag: 0.9,
        size: [0.045, 0.075],
        stretch: 0.028,
        intensity: 2.6,
        ..spark("kill_ember")
    });
    // 11 INK_DROPS: heavy, solid ink droplets in the owner colour (paint splatter).
    v.push(EmitterDef {
        life: [0.5, 1.0],
        speed: [3.0, 12.0],
        size: [0.07, 0.17],
        drag: 1.2,
        gravity: 20.0,
        size_curve: [0.8, 1.0, 0.9, 0.2],
        alpha_curve: [1.0, 1.0, 1.0, 0.0],
        intensity: 1.0,
        colors: [[1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 1.0]],
        owner_mix: [0.85, 1.0, 1.0, 1.0],
        ..base("ink_drops")
    });
    // 12 DUST: soft, low-key puffs (landing / jump).
    v.push(EmitterDef {
        spread: 0.55,
        life: [0.22, 0.5],
        speed: [1.5, 5.0],
        size: [0.1, 0.22],
        drag: 4.0,
        gravity: -0.5,
        size_curve: [0.4, 1.0, 1.15, 1.2],
        alpha_curve: [0.0, 0.45, 0.3, 0.0],
        intensity: 0.7,
        colors: [ASH, ASH, ASH, ASH],
        owner_mix: [0.0; 4],
        ..base("dust")
    });
    // 13 FIZZLE
    v.push(EmitterDef {
        life: [0.1, 0.2],
        speed: [1.0, 4.0],
        size: [0.06, 0.12],
        drag: 5.0,
        intensity: 1.2,
        owner_mix: [0.0, 0.4, 0.9, 1.0],
        ..base("fizzle")
    });
    // 14 KILL_SPARK: fast radial streaks right at the kill moment.
    v.push(EmitterDef {
        spread: std::f32::consts::PI,
        life: [0.25, 0.6],
        speed: [14.0, 34.0],
        gravity: 6.0,
        drag: 1.4,
        stretch: 0.03,
        intensity: 2.8,
        ..spark("kill_spark")
    });
    // 15 SOAK: long-lived specks for the particle soak test (`--particles N`).
    v.push(EmitterDef {
        life: [6.0, 10.0],
        speed: [0.5, 5.0],
        size: [0.03, 0.05],
        drag: 0.35,
        gravity: 0.0,
        size_curve: [1.0, 1.0, 1.0, 0.6],
        alpha_curve: [0.0, 0.7, 0.7, 0.0],
        intensity: 0.9,
        colors: [WHITE_HOT, YELLOW, ORANGE, ORANGE],
        owner_mix: [0.4, 0.6, 0.8, 1.0],
        ..base("soak")
    });
    debug_assert!(v.len() <= MAX_EMITTERS);
    v
}

/// Base direction of a burst relative to the event direction.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum DirMode {
    Along,
    Against,
    Up,
    /// Two half-bursts to the left and right, slightly upward (dust).
    Sides,
}

#[derive(Clone, Copy, Debug)]
pub struct EmitRef {
    pub emitter: u8,
    pub count: f32,
    /// Extra particles per unit of normalised magnitude.
    pub per_mag: f32,
    pub dir: DirMode,
    /// How strongly normalised magnitude scales speed (0 = not at all).
    pub speed_per_mag: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecalKind {
    Ink,
    Scorch,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct DecalDef {
    pub kind: DecalKind,
    pub radius: f32,
    pub per_mag: f32,
    /// Extra stamps scattered around the event (paint droplets).
    pub satellites: u8,
    pub scatter: f32,
    pub alpha: f32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LightDef {
    pub radius: f32,
    pub intensity: f32,
    pub life: f32,
    pub per_mag: f32,
    /// 0 = owner colour, 1 = white.
    pub white: f32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ShockDef {
    pub radius: f32,
    pub strength: f32,
    pub life: f32,
    pub per_mag: f32,
    /// Skipped below this normalised magnitude.
    pub min_mag: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Priority {
    /// Always spawned (kills, hits, blocks).
    High,
    Normal,
    /// Sampled away first when the frame budget is tight (wall impacts, fizzles).
    Low,
}

#[derive(Clone, Debug)]
pub struct EffectDef {
    pub emits: Vec<EmitRef>,
    /// Magnitude that counts as 1.0.
    pub mag_ref: f32,
    pub mag_clamp: [f32; 2],
    pub decals: Vec<DecalDef>,
    pub light: Option<LightDef>,
    pub shock: Option<ShockDef>,
    pub trauma: f32,
    /// Highest trauma this effect may raise the camera to (floods of small
    /// events must not pin it at maximum shake). Scaled by density in dense scenes.
    pub trauma_cap: f32,
    /// Hit-stop seconds (0 = none). Kills pass `force`.
    pub hitstop: f32,
    pub hitstop_force: bool,
    pub punch: f32,
    pub pulse: f32,
    /// Camera kick along the event direction (metres; negative = against it).
    pub kick: f32,
    pub priority: Priority,
}

impl EffectDef {
    pub fn empty() -> Self {
        Self {
            emits: Vec::new(),
            mag_ref: 1.0,
            mag_clamp: [0.0, 4.0],
            decals: Vec::new(),
            light: None,
            shock: None,
            trauma: 0.0,
            trauma_cap: 1.0,
            hitstop: 0.0,
            hitstop_force: false,
            punch: 0.0,
            pulse: 0.0,
            kick: 0.0,
            priority: Priority::Normal,
        }
    }
}

fn e(emitter: u8, count: f32, per_mag: f32, dir: DirMode) -> EmitRef {
    EmitRef { emitter, count, per_mag, dir, speed_per_mag: 0.0 }
}

/// Default effect per `VisualKind` (indexed by `kind as usize`).
#[allow(clippy::vec_init_then_push)]
pub fn default_effects() -> Vec<EffectDef> {
    use DirMode::*;
    let mut v = Vec::with_capacity(8);
    // Muzzle: mag = bullets in the shot.
    v.push(EffectDef {
        emits: vec![e(em::MUZZLE_SPARK, 2.5, 1.5, Along), e(em::MUZZLE_PUFF, 1.0, 0.8, Along)],
        mag_clamp: [1.0, 5.0],
        light: Some(LightDef { radius: 3.4, intensity: 1.0, life: 0.09, per_mag: 0.0, white: 0.5 }),
        trauma: 0.10,
        trauma_cap: 0.28,
        kick: -0.12,
        ..EffectDef::empty()
    });
    // Impact: bullet hit the map. Sampled under load.
    v.push(EffectDef {
        emits: vec![e(em::IMPACT_SPARK, 4.0, 0.0, Along), e(em::IMPACT_PUFF, 1.0, 0.0, Along)],
        decals: vec![
            DecalDef { kind: DecalKind::Scorch, radius: 0.17, per_mag: 0.0, satellites: 0, scatter: 0.0, alpha: 0.7 },
            DecalDef { kind: DecalKind::Ink, radius: 0.13, per_mag: 0.0, satellites: 0, scatter: 0.0, alpha: 0.9 },
        ],
        light: Some(LightDef { radius: 1.8, intensity: 0.6, life: 0.12, per_mag: 0.0, white: 0.4 }),
        priority: Priority::Low,
        ..EffectDef::empty()
    });
    // Hit: bullet hit a player. mag = damage.
    v.push(EffectDef {
        emits: vec![
            e(em::HIT_BLOB, 6.0, 5.0, Along),
            e(em::HIT_SPARK, 6.0, 4.0, Along),
            e(em::INK_DROPS, 4.0, 3.0, Along),
            e(em::HIT_SPARK, 3.0, 0.0, Against),
        ],
        mag_ref: 34.0,
        mag_clamp: [0.3, 3.0],
        decals: vec![DecalDef { kind: DecalKind::Ink, radius: 0.4, per_mag: 0.15, satellites: 3, scatter: 0.9, alpha: 0.95 }],
        light: Some(LightDef { radius: 3.4, intensity: 1.4, life: 0.16, per_mag: 0.0, white: 0.5 }),
        shock: Some(ShockDef { radius: 2.2, strength: 0.1, life: 0.3, per_mag: 0.05, min_mag: 0.6 }),
        trauma: 0.42,
        trauma_cap: 0.65,
        hitstop: 0.05,
        pulse: 0.5,
        punch: 0.3,
        kick: 0.3,
        priority: Priority::High,
        ..EffectDef::empty()
    });
    // Block: bullet hit a shield. mag = damage blocked.
    v.push(EffectDef {
        emits: vec![e(em::BLOCK_SPARK, 14.0, 6.0, Along), e(em::BLOCK_BLOB, 5.0, 2.0, Along)],
        mag_ref: 34.0,
        mag_clamp: [0.3, 3.0],
        light: Some(LightDef { radius: 3.6, intensity: 1.2, life: 0.2, per_mag: 0.0, white: 0.2 }),
        shock: Some(ShockDef { radius: 3.2, strength: 0.2, life: 0.35, per_mag: 0.08, min_mag: 0.0 }),
        trauma: 0.15,
        trauma_cap: 0.35,
        hitstop: 0.02,
        pulse: 0.2,
        priority: Priority::High,
        ..EffectDef::empty()
    });
    // Kill: mag = damage of the killing tick (overkill scales the explosion).
    v.push(EffectDef {
        emits: vec![
            EmitRef { speed_per_mag: 0.25, ..e(em::KILL_CORE, 8.0, 4.0, Up) },
            EmitRef { speed_per_mag: 0.3, ..e(em::KILL_FIRE, 34.0, 16.0, Up) },
            EmitRef { speed_per_mag: 0.35, ..e(em::KILL_EMBER, 40.0, 28.0, Up) },
            EmitRef { speed_per_mag: 0.35, ..e(em::KILL_SPARK, 20.0, 12.0, Up) },
            EmitRef { speed_per_mag: 0.2, ..e(em::INK_DROPS, 16.0, 8.0, Up) },
        ],
        mag_ref: 34.0,
        mag_clamp: [1.0, 4.0],
        decals: vec![
            DecalDef { kind: DecalKind::Scorch, radius: 1.0, per_mag: 0.25, satellites: 0, scatter: 0.0, alpha: 0.8 },
            DecalDef { kind: DecalKind::Ink, radius: 0.9, per_mag: 0.3, satellites: 6, scatter: 1.8, alpha: 1.0 },
        ],
        light: Some(LightDef { radius: 7.5, intensity: 3.2, life: 0.6, per_mag: 0.4, white: 0.45 }),
        shock: Some(ShockDef { radius: 8.0, strength: 0.5, life: 0.6, per_mag: 0.15, min_mag: 0.0 }),
        trauma: 1.0,
        trauma_cap: 1.0,
        hitstop: 0.13,
        hitstop_force: true,
        punch: 1.4,
        pulse: 1.0,
        kick: 0.55,
        priority: Priority::High,
    });
    // Land: mag = impact speed.
    v.push(EffectDef {
        emits: vec![e(em::DUST, 3.0, 2.0, Sides)],
        mag_ref: 12.0,
        mag_clamp: [0.4, 2.5],
        trauma: 0.05,
        trauma_cap: 0.25,
        priority: Priority::Normal,
        ..EffectDef::empty()
    });
    // Jump.
    v.push(EffectDef { emits: vec![e(em::DUST, 2.0, 0.0, Sides)], ..EffectDef::empty() });
    // Fizzle: bullet ran out. Sampled under load.
    v.push(EffectDef { emits: vec![e(em::FIZZLE, 3.0, 0.0, Along)], priority: Priority::Low, ..EffectDef::empty() });
    // Explode (card blasts, barrels): mag = radius (m).
    v.push(EffectDef {
        emits: vec![
            EmitRef { speed_per_mag: 0.3, ..e(em::KILL_FIRE, 14.0, 8.0, Up) },
            EmitRef { speed_per_mag: 0.3, ..e(em::KILL_SPARK, 10.0, 6.0, Up) },
        ],
        mag_ref: 2.5,
        mag_clamp: [0.4, 2.8],
        decals: vec![DecalDef { kind: DecalKind::Scorch, radius: 0.8, per_mag: 0.4, satellites: 0, scatter: 0.0, alpha: 0.75 }],
        light: Some(LightDef { radius: 5.0, intensity: 2.2, life: 0.35, per_mag: 0.6, white: 0.4 }),
        shock: Some(ShockDef { radius: 4.0, strength: 0.3, life: 0.4, per_mag: 0.1, min_mag: 0.0 }),
        trauma: 0.35,
        trauma_cap: 0.7,
        hitstop: 0.03,
        pulse: 0.4,
        priority: Priority::High,
        ..EffectDef::empty()
    });
    // Zap / laser: sparks at the source.
    v.push(EffectDef {
        emits: vec![e(em::HIT_SPARK, 6.0, 0.0, Along)],
        light: Some(LightDef { radius: 2.5, intensity: 1.2, life: 0.12, per_mag: 0.0, white: 0.7 }),
        priority: Priority::Normal,
        ..EffectDef::empty()
    });
    // Heal.
    v.push(EffectDef { emits: vec![e(em::BLOCK_BLOB, 5.0, 0.0, Up)], priority: Priority::Normal, ..EffectDef::empty() });
    // Status (slow / burn / freeze / equalize).
    v.push(EffectDef { emits: vec![e(em::DUST, 4.0, 0.0, Up)], priority: Priority::Low, ..EffectDef::empty() });
    // Parry: a bright crack of sparks and a shockwave.
    v.push(EffectDef {
        emits: vec![e(em::BLOCK_SPARK, 16.0, 0.0, Along), e(em::HIT_SPARK, 6.0, 0.0, Along)],
        light: Some(LightDef { radius: 4.0, intensity: 1.8, life: 0.2, per_mag: 0.0, white: 0.8 }),
        shock: Some(ShockDef { radius: 3.0, strength: 0.25, life: 0.3, per_mag: 0.0, min_mag: 0.0 }),
        trauma: 0.2,
        trauma_cap: 0.4,
        hitstop: 0.05,
        hitstop_force: true,
        pulse: 0.25,
        priority: Priority::High,
        ..EffectDef::empty()
    });
    // Dash: a smear of sparks behind the player.
    v.push(EffectDef {
        emits: vec![e(em::MUZZLE_SPARK, 8.0, 0.0, Against), e(em::DUST, 3.0, 0.0, Sides)],
        priority: Priority::Normal,
        ..EffectDef::empty()
    });
    // Pulse (gravity / nullify / shockwave clear): mag = radius.
    v.push(EffectDef {
        emits: vec![e(em::BLOCK_BLOB, 6.0, 2.0, Sides)],
        mag_ref: 4.0,
        mag_clamp: [0.3, 4.0],
        shock: Some(ShockDef { radius: 4.5, strength: 0.35, life: 0.5, per_mag: 0.2, min_mag: 0.0 }),
        trauma: 0.2,
        trauma_cap: 0.4,
        priority: Priority::High,
        ..EffectDef::empty()
    });
    // Deploy (decoy, turret, anchor, field): mag = size; 0 = UI-only event, no particles.
    v.push(EffectDef { emits: vec![e(em::DUST, 0.0, 4.0, Up)], mag_clamp: [0.0, 3.0], priority: Priority::Normal, ..EffectDef::empty() });
    // Shatter (deployable / prop destroyed): mag 1 = small, 2 = barrel.
    v.push(EffectDef {
        emits: vec![e(em::KILL_EMBER, 6.0, 6.0, Up), e(em::INK_DROPS, 4.0, 2.0, Up)],
        mag_clamp: [0.5, 2.0],
        trauma: 0.15,
        trauma_cap: 0.3,
        priority: Priority::Normal,
        ..EffectDef::empty()
    });
    // Rewind (Phase Anchor saves a life).
    v.push(EffectDef {
        emits: vec![e(em::BLOCK_BLOB, 10.0, 0.0, Up), e(em::BLOCK_SPARK, 10.0, 0.0, Up)],
        light: Some(LightDef { radius: 4.0, intensity: 1.6, life: 0.4, per_mag: 0.0, white: 0.5 }),
        shock: Some(ShockDef { radius: 3.5, strength: 0.3, life: 0.45, per_mag: 0.0, min_mag: 0.0 }),
        trauma: 0.3,
        trauma_cap: 0.5,
        hitstop: 0.06,
        hitstop_force: true,
        priority: Priority::High,
        ..EffectDef::empty()
    });
    v
}

/// Player (re)spawn pop: a ring of owner-colour blobs, sparks rising, a light
/// and a small shockwave. Not a sim event (spawns are inferred render-side), so
/// it lives outside the per-`VisualKind` table.
pub fn spawn_effect() -> EffectDef {
    EffectDef {
        emits: vec![
            e(em::BLOCK_BLOB, 14.0, 0.0, DirMode::Sides),
            e(em::BLOCK_SPARK, 12.0, 0.0, DirMode::Up),
            e(em::DUST, 5.0, 0.0, DirMode::Sides),
        ],
        light: Some(LightDef { radius: 4.5, intensity: 1.4, life: 0.35, per_mag: 0.0, white: 0.6 }),
        shock: Some(ShockDef { radius: 3.0, strength: 0.25, life: 0.4, per_mag: 0.0, min_mag: 0.0 }),
        trauma: 0.08,
        trauma_cap: 0.2,
        priority: Priority::High,
        ..EffectDef::empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss_sim::events::VisualKind;

    #[test]
    fn emitter_gpu_layout_is_176_bytes() {
        assert_eq!(std::mem::size_of::<EmitterGpu>(), 176);
    }

    #[test]
    fn tables_are_consistent() {
        let em_t = default_emitters();
        assert!(em_t.len() <= MAX_EMITTERS);
        let fx = default_effects();
        assert_eq!(fx.len(), VisualKind::Rewind as usize + 1);
        for f in &fx {
            for r in &f.emits {
                assert!((r.emitter as usize) < em_t.len());
            }
        }
        for d in &em_t {
            assert!(d.life[0] > 0.0 && d.life[0] <= d.life[1], "{}", d.name);
            assert!(d.speed[0] <= d.speed[1] && d.size[0] <= d.size[1], "{}", d.name);
            assert!(d.color_t.windows(2).all(|w| w[0] <= w[1]), "{}", d.name);
        }
    }

    #[test]
    fn kill_is_the_biggest_effect() {
        let fx = default_effects();
        let total = |k: VisualKind| fx[k as usize].emits.iter().map(|r| r.count).sum::<f32>();
        assert!(total(VisualKind::Kill) > total(VisualKind::Hit));
        assert!(total(VisualKind::Hit) > total(VisualKind::Impact));
        assert!(fx[VisualKind::Kill as usize].hitstop_force);
    }
}
