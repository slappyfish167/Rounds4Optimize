//! Small, capped world entities: deployables (decoys, turrets), delayed
//! explosions (fuses) and destructible props (Volatile Map). All live in
//! preallocated `Vec`s; dead ones are flagged and swept once per tick.

use glam::Vec2;

use crate::map::Rect;

pub const MAX_DEPLOYABLES: usize = 4;
pub const MAX_FIELDS: usize = 32;
pub const MAX_FUSES: usize = 64;
/// Map boxes (`map::MAX_MAP_BOXES`) plus the 8 Volatile Map props.
pub const MAX_PROPS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeployKind {
    Decoy,
    Turret,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deployable {
    pub kind: DeployKind,
    pub owner: u8,
    pub pos: Vec2,
    /// Decoy: hits it can absorb. Turret: hit points.
    pub hp: f32,
    pub max_hp: f32,
    /// Seconds left.
    pub timer: f32,
    pub fire_cd: f32,
    pub aim: Vec2,
    /// Explodes when destroyed (Reinforced Frame).
    pub explode: bool,
    pub alive: bool,
}

impl Deployable {
    pub fn radius(&self) -> f32 {
        match self.kind {
            DeployKind::Decoy => 0.5,
            DeployKind::Turret => 0.38,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fuse {
    pub pos: Vec2,
    pub owner: u8,
    pub timer: f32,
    pub radius: f32,
    pub damage: f32,
    pub depth: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prop {
    pub rect: Rect,
    pub hp: f32,
    pub max_hp: f32,
    /// Explosive barrel (true) or destructible crate (false).
    pub barrel: bool,
    pub alive: bool,
    /// Map physics box: falls, gets pushed, shoved by shots and blasts.
    /// Volatile Map props are static (`false`).
    pub dynamic: bool,
    /// Steel block: heavy, and never breaks.
    pub steel: bool,
    /// Velocity (dynamic props only).
    pub vel: Vec2,
    /// Who last shoved it (kill credit for crushes), `u8::MAX` = nobody.
    pub last_by: u8,
}

impl Prop {
    /// A static Volatile Map prop.
    pub fn fixed(rect: Rect, barrel: bool) -> Self {
        let hp = if barrel { BARREL_HP } else { CRATE_HP };
        Self { rect, hp, max_hp: hp, barrel, alive: true, dynamic: false, steel: false, vel: Vec2::ZERO, last_by: u8::MAX }
    }

    /// A map physics box.
    pub fn physics(b: &crate::map::MapBox) -> Self {
        use crate::map::BoxKind;
        let (hp, barrel, steel) = match b.kind {
            BoxKind::Crate => (BOX_CRATE_HP, false, false),
            BoxKind::Steel => (STEEL_HP, false, true),
            BoxKind::Barrel => (BARREL_HP, true, false),
        };
        Self { rect: b.rect(), hp, max_hp: hp, barrel, alive: true, dynamic: true, steel, vel: Vec2::ZERO, last_by: u8::MAX }
    }

    /// Mass in "crate units" (1 m² wooden crate = 1): scales how hard shots,
    /// blasts and saws shove it.
    pub fn mass(&self) -> f32 {
        let s = self.rect.max - self.rect.min;
        (s.x * s.y).max(0.25) * if self.steel { 4.0 } else { 1.0 }
    }
}

pub const CRATE_HP: f32 = 60.0;
pub const BARREL_HP: f32 = 25.0;
pub const BARREL_RADIUS: f32 = 3.2;
pub const BARREL_DAMAGE: f32 = 35.0;
/// Map crates are sturdier than Volatile Map ones: they are cover you can move.
pub const BOX_CRATE_HP: f32 = 90.0;
/// Steel never breaks; this is only for the HP bar's sake.
pub const STEEL_HP: f32 = 1.0;
