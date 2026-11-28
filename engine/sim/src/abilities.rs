//! The active Ability Slot: base abilities, their tags and tuning.
//!
//! Players start a match with an empty slot. Drafting a `BaseAbility` card fills
//! it (and removes other base abilities from that player's draft pool); only
//! then do `AbilityModifier` cards become eligible.

use serde::Deserialize;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbilityKind {
    /// Dash toward the movement direction; intangible for 0.25 s; passes through thin walls.
    PhaseDash,
    /// Tether toward the cursor: terrain pulls you in, an opponent yanks you both together.
    Grapple,
    /// Stationary hologram that mimics your aim and absorbs one projectile.
    HoloDecoy,
    /// Radial pulse: curves nearby bullets inward and shoves nearby players away.
    GravityPulse,
    /// Hovering drone for 4 s that harasses the nearest enemy.
    MiniTurret,
    /// 2.5 s dome that erases enemy bullets, explosions and fields inside it.
    NullifyPulse,
    /// Drop a recall anchor: lethal damage within 4 s rewinds you to it at 40% HP (once per round).
    PhaseAnchor,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbilityTag {
    Movement,
    Deployable,
    Control,
}

impl AbilityKind {
    pub const ALL: [AbilityKind; 7] = [
        AbilityKind::PhaseDash,
        AbilityKind::Grapple,
        AbilityKind::HoloDecoy,
        AbilityKind::GravityPulse,
        AbilityKind::MiniTurret,
        AbilityKind::NullifyPulse,
        AbilityKind::PhaseAnchor,
    ];

    /// Base cooldown in seconds.
    pub fn cooldown(self) -> f32 {
        match self {
            AbilityKind::PhaseDash => 7.0,
            AbilityKind::Grapple => 8.0,
            AbilityKind::HoloDecoy => 9.0,
            AbilityKind::GravityPulse => 7.5,
            AbilityKind::MiniTurret => 10.0,
            AbilityKind::NullifyPulse => 9.0,
            AbilityKind::PhaseAnchor => 10.0,
        }
    }

    pub fn tag(self) -> AbilityTag {
        match self {
            AbilityKind::PhaseDash | AbilityKind::Grapple | AbilityKind::PhaseAnchor => AbilityTag::Movement,
            AbilityKind::HoloDecoy | AbilityKind::MiniTurret => AbilityTag::Deployable,
            AbilityKind::GravityPulse | AbilityKind::NullifyPulse => AbilityTag::Control,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            AbilityKind::PhaseDash => "Phase Dash",
            AbilityKind::Grapple => "Grapple Hook",
            AbilityKind::HoloDecoy => "Holo-Decoy",
            AbilityKind::GravityPulse => "Gravity Pulse",
            AbilityKind::MiniTurret => "Mini-Turret",
            AbilityKind::NullifyPulse => "Nullify Pulse",
            AbilityKind::PhaseAnchor => "Phase Anchor",
        }
    }
}

// Tuning constants (seconds / metres / m/s).
pub const DASH_SPEED: f32 = 34.0;
pub const DASH_TIME: f32 = 0.2;
pub const DASH_INTANGIBLE: f32 = 0.25;
/// Walls thinner than this (along the dash) can be phased through. The arena shell is 1 m.
pub const DASH_MAX_WALL: f32 = 0.75;
pub const GRAPPLE_RANGE: f32 = 20.0;
pub const GRAPPLE_PULL: f32 = 70.0;
pub const GRAPPLE_TIME: f32 = 0.9;
pub const GRAPPLE_YANK: f32 = 18.0;
pub const DECOY_TIME: f32 = 8.0;
pub const DECOY_HITS: f32 = 1.0;
pub const PULSE_RADIUS: f32 = 4.5;
pub const PULSE_TIME: f32 = 0.6;
pub const PULSE_STRENGTH: f32 = 60.0;
pub const PULSE_SHOVE: f32 = 16.0;
pub const TURRET_TIME: f32 = 4.0;
pub const TURRET_HP: f32 = 30.0;
pub const TURRET_FIRE: f32 = 0.45;
pub const TURRET_RANGE: f32 = 22.0;
pub const NULLIFY_RADIUS: f32 = 3.5;
pub const NULLIFY_TIME: f32 = 2.5;
pub const ANCHOR_WINDOW: f32 = 4.0;
pub const ANCHOR_HP: f32 = 0.4;
