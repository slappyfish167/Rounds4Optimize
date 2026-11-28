//! Arena Laws: voted global modifiers that change the rules for everyone.
//!
//! By default, every 2 rounds (or when someone reaches match point) players vote
//! between 3 random laws. The winner is active for the next 2 rounds and replaces
//! the previous law. Ties go to the trailing player's vote. The ruleset can change
//! the cadence, duration, allowed laws, or pick laws at random / fix one / turn
//! them off (`ruleset::LawMode`).

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Law {
    /// -40% player and projectile gravity.
    LowGravity,
    /// Every projectile gains +2 bounces and +15% speed per bounce.
    RicochetArena,
    /// All projectiles travel 35% slower.
    BulletTime,
    /// -50% max HP, +50% reload speed.
    GlassWorld,
    /// Block, parry and ability cooldowns recover 50% faster.
    HyperCooldowns,
    /// After 10 s a damaging boundary shrinks toward the centre.
    ClosingRing,
    /// The leader glows and takes +15% damage; trailing players move 15% faster.
    BountyOnLeader,
    /// Destructible cover and explosive barrels spawn each round.
    VolatileMap,
}

impl Law {
    pub const ALL: [Law; 8] = [
        Law::LowGravity,
        Law::RicochetArena,
        Law::BulletTime,
        Law::GlassWorld,
        Law::HyperCooldowns,
        Law::ClosingRing,
        Law::BountyOnLeader,
        Law::VolatileMap,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Law::LowGravity => "Low-Gravity Chaos",
            Law::RicochetArena => "Ricochet Arena",
            Law::BulletTime => "Bullet Time",
            Law::GlassWorld => "Glass World",
            Law::HyperCooldowns => "Hyper-Cooldowns",
            Law::ClosingRing => "Closing Ring",
            Law::BountyOnLeader => "Bounty on the Leader",
            Law::VolatileMap => "Volatile Map",
        }
    }

    pub fn lines(self) -> &'static [&'static str] {
        match self {
            Law::LowGravity => &["-40% gravity for players", "and projectiles"],
            Law::RicochetArena => &["+2 bounces on every shot", "+15% speed per bounce"],
            Law::BulletTime => &["All projectiles 35% slower"],
            Law::GlassWorld => &["-50% Max HP", "+50% reload speed"],
            Law::HyperCooldowns => &["Block, parry and ability", "cooldowns 50% faster"],
            Law::ClosingRing => &["After 10s a damaging ring", "closes on the centre"],
            Law::BountyOnLeader => &["Leader takes +15% damage", "Trailing: +15% move speed"],
            Law::VolatileMap => &["Destructible cover and", "explosive barrels spawn"],
        }
    }

    pub fn index(self) -> u8 {
        Self::ALL.iter().position(|&l| l == self).unwrap_or(0) as u8
    }
}

/// Numeric effects of the active law on one player's compiled stats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LawMods {
    pub gravity: f32,
    pub extra_bounces: f32,
    pub bounce_speed: f32,
    pub bullet_speed: f32,
    pub max_hp: f32,
    pub reload_time: f32,
    pub cooldowns: f32,
    pub move_speed: f32,
    pub damage_taken: f32,
}

impl Default for LawMods {
    fn default() -> Self {
        Self {
            gravity: 1.0,
            extra_bounces: 0.0,
            bounce_speed: 1.0,
            bullet_speed: 1.0,
            max_hp: 1.0,
            reload_time: 1.0,
            cooldowns: 1.0,
            move_speed: 1.0,
            damage_taken: 1.0,
        }
    }
}

impl LawMods {
    /// `leader` / `trailing`: this player's standing (for Bounty on the Leader).
    pub fn for_player(law: Option<Law>, leader: bool, trailing: bool) -> Self {
        let mut m = Self::default();
        match law {
            Some(Law::LowGravity) => m.gravity = 0.6,
            Some(Law::RicochetArena) => {
                m.extra_bounces = 2.0;
                m.bounce_speed = 1.15;
            }
            Some(Law::BulletTime) => m.bullet_speed = 0.65,
            Some(Law::GlassWorld) => {
                m.max_hp = 0.5;
                m.reload_time = 1.0 / 1.5;
            }
            Some(Law::HyperCooldowns) => m.cooldowns = 1.0 / 1.5,
            Some(Law::BountyOnLeader) => {
                if leader {
                    m.damage_taken = 1.15;
                }
                if trailing {
                    m.move_speed = 1.15;
                }
            }
            Some(Law::ClosingRing) | Some(Law::VolatileMap) | None => {}
        }
        m
    }
}

// Closing Ring tuning.
pub const RING_DELAY: f32 = 10.0;
pub const RING_START: f32 = 26.0;
pub const RING_END: f32 = 5.0;
pub const RING_SHRINK: f32 = 30.0;
pub const RING_DPS: f32 = 14.0;

/// Ring radius `t` seconds into the round (None before it appears).
pub fn ring_radius(t: f32) -> Option<f32> {
    if t < RING_DELAY {
        return None;
    }
    let k = ((t - RING_DELAY) / RING_SHRINK).min(1.0);
    Some(RING_START + (RING_END - RING_START) * k)
}
