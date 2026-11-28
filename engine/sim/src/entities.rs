//! Small, capped world entities: deployables (decoys, turrets), delayed
//! explosions (fuses) and destructible props (Volatile Map). All live in
//! preallocated `Vec`s; dead ones are flagged and swept once per tick.

use glam::Vec2;

use crate::map::Rect;

pub const MAX_DEPLOYABLES: usize = 4;
pub const MAX_FIELDS: usize = 32;
pub const MAX_FUSES: usize = 64;
pub const MAX_PROPS: usize = 16;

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
}

pub const CRATE_HP: f32 = 60.0;
pub const BARREL_HP: f32 = 25.0;
pub const BARREL_RADIUS: f32 = 3.2;
pub const BARREL_DAMAGE: f32 = 35.0;
