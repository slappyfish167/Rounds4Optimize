//! Cards: data-driven upgrades (RON) compiled into a per-player [`Loadout`].
//!
//! A card is pure data: a kind (generic / base ability / ability modifier),
//! stat modifiers, triggers (event -> actions) and visual traits. No card needs
//! code. Stacking is order-independent:
//! `final = (base + sum(adds)) * product(muls)`, then clamped (and soft-capped
//! for size/area) so no combination can produce NaN, infinities, a zero fire
//! interval or a screen-filling bullet.

use serde::Deserialize;

use crate::abilities::{AbilityKind, AbilityTag};
use crate::laws::LawMods;
use crate::player::{Gun, MoveTuning};
use crate::projectile::{FieldKind, ProjectileArchetype};

/// Stats a card can modify. Units are noted per variant.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stat {
    /// Damage per bullet.
    Damage,
    /// Muzzle speed (m/s).
    BulletSpeed,
    /// Bullet radius (m). Soft-capped.
    BulletSize,
    /// Wall bounces before a bullet fizzles.
    Bounces,
    BulletsPerShot,
    /// Total fan angle in degrees.
    Spread,
    /// Shots per second.
    FireRate,
    Ammo,
    /// Seconds.
    ReloadTime,
    /// Steering rate toward enemies (1/s).
    Homing,
    /// Multiplier of world gravity on bullets.
    BulletGravity,
    /// Seconds.
    Lifetime,
    Knockback,
    /// Linear drag per second.
    Drag,
    MaxHp,
    RunSpeed,
    JumpPower,
    AirJumps,
    /// Seconds (hold-block / parry cooldown base).
    BlockCooldown,
    /// Cosmetic: trail length (seconds of travel).
    Trail,
    /// Cosmetic: bullet glow.
    Glow,
    /// Seconds between ability charges.
    AbilityCooldown,
    /// Stored ability uses.
    AbilityCharges,
    /// Ability area-of-effect size multiplier.
    AbilityAoe,
    /// Ability knockback multiplier.
    AbilityKnockback,
    /// Decoy / turret HP multiplier.
    DeployableHp,
    /// Extra decoy / turret lifetime (s).
    DeployableDuration,
    /// > 0: destroyed deployables explode.
    DeployableExplode,
    /// Parry window (s).
    ParryWindow,
    /// Speed multiplier on parried (reflected) projectiles.
    ReflectSpeed,
    /// Damage multiplier on parried projectiles.
    ReflectDamage,
    /// Largest single hit you can take, as a fraction of Max HP.
    DamageCap,
    /// Targets each bullet passes through before it stops (API 1.5).
    Pierce,
    /// Bullets gain this fraction of their base size and damage per second of
    /// flight, up to [`crate::projectile::GROWTH_MAX`] times (API 1.5).
    BulletGrowth,
    /// Body scale: hitbox and look, 1 = normal. The movement box stays the same,
    /// so no size can get a player stuck in a map (API 1.5).
    PlayerSize,
    /// HP regenerated per second (API 1.5).
    Regen,
    /// Fraction (0..0.9) of each hit that is taken over the next seconds instead of at once (API 1.5).
    DelayedDamage,
    /// Extra lives per round (per life in respawn modes): revive instead of dying (API 1.5).
    Revives,
    /// > 0: full-auto gun (hold to keep firing). Guns are semi-auto by default (API 1.6).
    FullAuto,
    /// Bullets gain this fraction of their damage on every bounce, up to
    /// [`BOUNCE_DAMAGE_MAX`] times the gun's damage (API 1.7).
    BounceDamage,
    /// > 0: a bouncing bullet heads for the nearest opponent it has a clear line to (API 1.7).
    BounceSeek,
    /// Metres of wall a bullet can tunnel through; it then never bounces (API 1.7).
    Drill,
    /// Bullets keep turning toward where the holder aims, at this rate (1/s) (API 1.7).
    Steer,
    /// > 0: bullets slide along floors instead of bouncing off them (API 1.7).
    Skim,
    /// Chance (0..1) that a shot deals double damage (API 1.7).
    CritChance,
    /// Fraction less damage taken while at 90% HP or more (API 1.7).
    HealthyArmor,
    /// Extra run speed (0.5 = +50%) while moving toward the nearest opponent (API 1.7).
    ChaseSpeed,
}

pub const STAT_COUNT: usize = Stat::ChaseSpeed as usize + 1;

impl Stat {
    /// Human label for card text.
    pub fn label(self) -> &'static str {
        match self {
            Stat::Damage => "Damage",
            Stat::BulletSpeed => "Bullet speed",
            Stat::BulletSize => "Bullet size",
            Stat::Bounces => "Bounces",
            Stat::BulletsPerShot => "Bullets",
            Stat::Spread => "Spread",
            Stat::FireRate => "Fire rate",
            Stat::Ammo => "Ammo",
            Stat::ReloadTime => "Reload time",
            Stat::Homing => "Homing",
            Stat::BulletGravity => "Bullet gravity",
            Stat::Lifetime => "Range",
            Stat::Knockback => "Knockback",
            Stat::Drag => "Drag",
            Stat::MaxHp => "Max HP",
            Stat::RunSpeed => "Move speed",
            Stat::JumpPower => "Jump",
            Stat::AirJumps => "Air jumps",
            Stat::BlockCooldown => "Block cooldown",
            Stat::Trail => "Trail",
            Stat::Glow => "Glow",
            Stat::AbilityCooldown => "Ability cooldown",
            Stat::AbilityCharges => "Ability charge",
            Stat::AbilityAoe => "Ability AoE size",
            Stat::AbilityKnockback => "Ability knockback",
            Stat::DeployableHp => "Decoy/Turret HP",
            Stat::DeployableDuration => "s Decoy/Turret time",
            Stat::DeployableExplode => "Deployables explode",
            Stat::ParryWindow => "Parry window",
            Stat::ReflectSpeed => "Reflect speed",
            Stat::ReflectDamage => "Reflect damage",
            Stat::DamageCap => "Max single hit",
            Stat::Pierce => "Pierce",
            Stat::BulletGrowth => "Bullet growth/s",
            Stat::PlayerSize => "Body size",
            Stat::Regen => "HP/s regen",
            Stat::DelayedDamage => "damage delayed",
            Stat::Revives => "Revive",
            Stat::FullAuto => "Full auto",
            Stat::BounceDamage => "Damage per bounce",
            Stat::BounceSeek => "Bounces seek foes",
            Stat::Drill => "m wall drilling",
            Stat::Steer => "Shots follow your aim",
            Stat::Skim => "Shots hug the floor",
            Stat::CritChance => "Crit chance",
            Stat::HealthyArmor => "Armor above 90% HP",
            Stat::ChaseSpeed => "Speed toward foes",
        }
    }

    /// +1 if a higher value helps the holder, -1 if it hurts, 0 if neutral.
    pub fn polarity(self) -> i8 {
        match self {
            Stat::ReloadTime | Stat::BlockCooldown | Stat::Drag | Stat::AbilityCooldown | Stat::DamageCap => -1,
            Stat::Spread | Stat::BulletGravity | Stat::Trail | Stat::Glow | Stat::PlayerSize => 0,
            _ => 1,
        }
    }
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Modifier {
    Add(Stat, f32),
    Mul(Stat, f32),
}

impl Modifier {
    pub fn stat(self) -> Stat {
        match self {
            Modifier::Add(s, _) | Modifier::Mul(s, _) => s,
        }
    }
}

/// Events a trigger can listen to. Same order as `events::EventKind`.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    /// The holder fires a shot.
    Fire,
    /// A holder's bullet damages an enemy (effect damage does not re-trigger this).
    Hit,
    /// A holder's bullet bounces off the map.
    Bounce,
    /// The holder kills an enemy.
    Kill,
    /// The holder blocks something.
    Block,
    /// A holder's bullet runs out of range or bounces.
    Expire,
    /// The holder activates their ability.
    Ability,
    /// The holder parries a projectile.
    Parry,
    /// The holder starts a held block.
    Guard,
    /// A new round starts.
    RoundStart,
    /// The holder takes damage (not burn or ring ticks). The event's target is the
    /// attacker, so `Slow`, `Burn` and `Freeze` hit back; `value` is the damage taken.
    Hurt,
    /// The holder's magazine refills after a reload.
    Reload,
    /// The holder jumps (ground, air or wall jump).
    Jump,
    /// Once a second while the holder lives (`every` / `phase` on the trigger slow it down) (API 1.7).
    Pulse,
    /// Once a second while the holder has stood still for [`STILL_SECS`] or longer (API 1.7).
    Still,
    /// The holder fires the last bullet in the magazine (API 1.7).
    Empty,
}

impl On {
    pub const fn bit(self) -> u16 {
        1 << self as u16
    }

    pub fn label(self) -> &'static str {
        match self {
            On::Fire => "On fire",
            On::Hit => "On hit",
            On::Bounce => "On bounce",
            On::Kill => "On kill",
            On::Block => "On block",
            On::Expire => "On fizzle",
            On::Ability => "On ability",
            On::Parry => "On parry",
            On::Guard => "On guard",
            On::RoundStart => "Round start",
            On::Hurt => "When hit",
            On::Reload => "On reload",
            On::Jump => "On jump",
            On::Pulse => "Every second",
            On::Still => "Standing still",
            On::Empty => "On last bullet",
        }
    }
}

/// Field shapes a card can place.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardField {
    SlowBullets,
    SlowPlayers,
    Attract,
    Erase,
    /// Hurts opponents inside: `strength` damage per second (API 1.7).
    Harm,
    /// Heals the holder and teammates inside: `strength` HP per second (API 1.7).
    Mend,
}

impl CardField {
    pub fn kind(self) -> FieldKind {
        match self {
            CardField::SlowBullets => FieldKind::SlowBullets,
            CardField::SlowPlayers => FieldKind::SlowPlayers,
            CardField::Attract => FieldKind::Attract,
            CardField::Erase => FieldKind::Erase,
            CardField::Harm => FieldKind::Harm,
            CardField::Mend => FieldKind::Mend,
        }
    }
}

/// Effect primitives. Every action goes through the sim's budgets.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Spawn `count` child bullets fanned over `spread_deg` around the source
    /// bullet's direction. Children carry `damage_mul` x the source damage.
    Split { count: u16, spread_deg: f32, damage_mul: f32, speed_mul: f32 },
    /// Spawn `count` bullets in a full ring around the event position.
    Ring { count: u16, damage_mul: f32, speed_mul: f32 },
    /// Area damage to enemies within `radius` metres (soft-capped).
    Explode { radius: f32, damage: f32, knockback: f32 },
    /// Instant damage to the nearest enemy within `range` metres.
    Zap { range: f32, damage: f32 },
    /// Heal the holder: `fraction` of the event's damage + `flat` + `max_hp_frac` of Max HP.
    Heal {
        #[serde(default)]
        fraction: f32,
        #[serde(default)]
        flat: f32,
        #[serde(default)]
        max_hp_frac: f32,
    },
    /// Slow the hit enemy's movement by `amount` (0..1) for `seconds`.
    Slow { amount: f32, seconds: f32 },
    /// Burn the hit enemy for `dps` damage per second for `seconds`.
    Burn { dps: f32, seconds: f32 },
    /// Fire a free bolt toward the cursor: `damage_frac` of base weapon damage.
    Bolt { damage_frac: f32, speed: f32 },
    /// Put bullets back in the magazine (0 = refill).
    Reload { bullets: u16 },
    /// Cut cooldowns: block/parry by a fraction (1 = reset), ability by a fraction and/or seconds.
    ReduceCooldown {
        #[serde(default)]
        block_frac: f32,
        #[serde(default)]
        ability_frac: f32,
        #[serde(default)]
        ability_secs: f32,
    },
    /// Delayed explosion at the event position.
    Fuse { delay: f32, radius: f32, damage: f32 },
    /// Place an effect field at the event position. `follow: true` (API 1.7) makes it
    /// move with the holder; a holder has at most one following field of each kind.
    Field {
        field: CardField,
        radius: f32,
        seconds: f32,
        strength: f32,
        #[serde(default)]
        follow: bool,
    },
    /// Lock the shooter of the parried projectile in place.
    Freeze { seconds: f32 },
    /// Destroy every enemy projectile and field on screen.
    ClearEnemyProjectiles,
    /// Unblockable instant laser back along the parried bullet's path.
    Laser { damage_frac: f32 },
    /// Empower the holder's next shot.
    ChargeShot { damage_mul: f32, size_mul: f32 },
    /// Immunity to explosions and area hazards.
    AoeImmunity { seconds: f32 },
    /// Disable the strongest card of the leading opponent for `seconds`.
    Equalize { seconds: f32 },
    /// Push the holder away from where they aim by `speed` m/s (added to their
    /// velocity; the result is capped at [`MAX_RECOIL_SPEED`]). Aim down and fire
    /// to hop. Only moves the holder, so it can't be used to shove others.
    Recoil { speed: f32 },
    /// Speed the holder up by `amount` (0.5 = +50% run speed) for `seconds`. The
    /// strongest active haste applies; refreshing extends it.
    Haste { amount: f32, seconds: f32 },
    /// Freeze every opponent within `radius` metres of the event for `seconds` (API 1.5).
    FreezeArea { radius: f32, seconds: f32 },
    /// Teleport the holder up to `distance` metres toward where they aim, stopping
    /// short of walls (no phasing through them). Capped at [`MAX_BLINK`] (API 1.5).
    Blink { distance: f32 },
    /// Turn the holder invisible for `seconds` (capped at [`MAX_CLOAK`]): homing
    /// bullets, zaps and bots lose track of them. Firing breaks it (API 1.5).
    Cloak { seconds: f32 },
    /// Drag every opponent within `radius` metres toward the event at `speed` m/s (API 1.7).
    Pull { radius: f32, speed: f32 },
    /// Opponents within `radius` metres (0 = the event's target) can't block, parry or
    /// use abilities for `seconds`, at most [`MAX_SILENCE`] (API 1.7).
    Silence {
        #[serde(default)]
        radius: f32,
        seconds: f32,
    },
    /// Slow every opponent within `radius` metres by `amount` for `seconds` (API 1.7).
    SlowArea { radius: f32, amount: f32, seconds: f32 },
    /// Damage every opponent within `radius` metres by `damage` + `max_hp_frac` of the
    /// holder's Max HP, and heal the holder for `heal` x the damage dealt (API 1.7).
    Drain {
        radius: f32,
        #[serde(default)]
        damage: f32,
        #[serde(default)]
        max_hp_frac: f32,
        #[serde(default)]
        heal: f32,
    },
    /// Temporary HP that soaks damage first and runs out after `seconds` (API 1.7).
    Shield { amount: f32, seconds: f32 },
    /// A free block after `delay` seconds, lasting `seconds`. It counts as a guard, so
    /// `Guard` triggers fire again (once: an effect can't chain blocks forever) (API 1.7).
    AutoBlock {
        #[serde(default)]
        delay: f32,
        seconds: f32,
    },
    /// The holder loses `hp` HP, never the last one (API 1.7).
    HurtSelf { hp: f32 },
    /// Run a mod's WASM script: `name` is `"modid:script"`. Batched once per tick per mod.
    Script {
        #[serde(deserialize_with = "de_script")]
        name: ScriptRef,
        #[serde(default)]
        param: f32,
    },
    /// Cosmetic: play a (mod) VFX effect by name at the event.
    Vfx {
        #[serde(deserialize_with = "de_name_hash")]
        name: u32,
        #[serde(default = "one")]
        magnitude: f32,
    },
}

/// A script reference: namespace (mod id) hash + full-name hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptRef {
    pub ns: u32,
    pub name: u32,
}

fn one() -> f32 {
    1.0
}

fn one_u8() -> u8 {
    1
}

/// `category: Chaos` (written bare, not `Some(Chaos)`).
fn de_category<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Category>, D::Error> {
    Category::deserialize(d).map(Some)
}

fn de_name_hash<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let s = String::deserialize(d)?;
    Ok(ss_mod_api::name_hash(&s))
}

fn de_script<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ScriptRef, D::Error> {
    let s = String::deserialize(d)?;
    let Some((ns, rest)) = s.split_once(':') else {
        return Err(serde::de::Error::custom(format!("script name {s:?} must be \"modid:name\"")));
    };
    if ns.is_empty() || rest.is_empty() {
        return Err(serde::de::Error::custom(format!("script name {s:?} must be \"modid:name\"")));
    }
    Ok(ScriptRef { ns: ss_mod_api::name_hash(ns), name: ss_mod_api::name_hash(&s) })
}

impl Action {
    /// A few words for the card face ("explode", "split x3"); `None` = cosmetic.
    pub fn short(&self) -> Option<String> {
        Some(match *self {
            Action::Split { count, .. } => format!("split x{count}"),
            Action::Ring { count, .. } => format!("{count}-bullet nova"),
            Action::Explode { .. } => "explode".to_string(),
            Action::Zap { .. } => "zap a foe".to_string(),
            Action::Heal { .. } => "heal".to_string(),
            Action::Slow { .. } => "slow them".to_string(),
            Action::Burn { .. } => "set ablaze".to_string(),
            Action::Bolt { .. } => "free bolt".to_string(),
            Action::Reload { bullets: 0 } => "full reload".to_string(),
            Action::Reload { bullets } => format!("+{bullets} ammo"),
            Action::ReduceCooldown { block_frac, .. } if block_frac >= 1.0 => "reset block".to_string(),
            Action::ReduceCooldown { .. } => "cut cooldowns".to_string(),
            Action::Fuse { .. } => "leave a bomb".to_string(),
            Action::Field { field, .. } => match field {
                CardField::SlowBullets => "slow-time field",
                CardField::SlowPlayers => "slow zone",
                CardField::Attract => "gravity well",
                CardField::Erase => "null field",
                CardField::Harm => "harmful zone",
                CardField::Mend => "healing zone",
            }
            .to_string(),
            Action::Freeze { .. } => "freeze them".to_string(),
            Action::FreezeArea { .. } => "freeze nearby".to_string(),
            Action::Blink { .. } => "teleport".to_string(),
            Action::Cloak { .. } => "go invisible".to_string(),
            Action::ClearEnemyProjectiles => "wipe enemy shots".to_string(),
            Action::Laser { .. } => "counter-laser".to_string(),
            Action::ChargeShot { .. } => "charge next shot".to_string(),
            Action::AoeImmunity { .. } => "blast immunity".to_string(),
            Action::Equalize { .. } => "jam the leader".to_string(),
            Action::Recoil { .. } => "recoil hop".to_string(),
            Action::Haste { .. } => "speed burst".to_string(),
            Action::Pull { .. } => "pull foes in".to_string(),
            Action::Silence { .. } => "silence".to_string(),
            Action::SlowArea { .. } => "slow nearby".to_string(),
            Action::Drain { heal, .. } if heal > 0.0 => "drain nearby".to_string(),
            Action::Drain { .. } => "hurt nearby".to_string(),
            Action::Shield { .. } => "bonus HP".to_string(),
            Action::AutoBlock { delay, .. } if delay > 0.0 => "block again".to_string(),
            Action::AutoBlock { .. } => "free block".to_string(),
            Action::HurtSelf { .. } => "costs HP".to_string(),
            Action::Script { .. } => "special effect".to_string(),
            Action::Vfx { .. } => return None,
        })
    }

    pub fn describe(&self) -> String {
        match *self {
            Action::Split { count, .. } => format!("split into {count}"),
            Action::Ring { count, .. } => format!("burst of {count} bullets"),
            Action::Explode { radius, damage, .. } => format!("explode {damage:.0} dmg, {radius:.1}m"),
            Action::Zap { range, damage } => format!("zap {damage:.0} dmg, {range:.0}m"),
            Action::Heal { fraction, flat, max_hp_frac } => {
                let mut parts = Vec::new();
                if fraction > 0.0 {
                    parts.push(format!("{:.0}% of dmg", fraction * 100.0));
                }
                if flat > 0.0 {
                    parts.push(format!("{flat:.0}"));
                }
                if max_hp_frac > 0.0 {
                    parts.push(format!("{:.0}% Max HP", max_hp_frac * 100.0));
                }
                format!("heal {}", parts.join(" + "))
            }
            Action::Slow { amount, seconds } => format!("slow {:.0}% {seconds:.1}s", amount * 100.0),
            Action::Burn { dps, seconds } => format!("burn {dps:.0}/s {seconds:.0}s"),
            Action::Bolt { damage_frac, .. } => format!("free bolt ({:.0}% dmg)", damage_frac * 100.0),
            Action::Reload { bullets: 0 } => "refill magazine".to_string(),
            Action::Reload { bullets } => format!("reload {bullets}"),
            Action::ReduceCooldown { block_frac, ability_frac, ability_secs } => {
                let mut parts = Vec::new();
                if block_frac >= 1.0 {
                    parts.push("reset block".to_string());
                } else if block_frac > 0.0 {
                    parts.push(format!("-{:.0}% block CD", block_frac * 100.0));
                }
                if ability_frac > 0.0 {
                    parts.push(format!("-{:.0}% ability CD", ability_frac * 100.0));
                }
                if ability_secs > 0.0 {
                    parts.push(format!("-{ability_secs:.0}s ability CD"));
                }
                parts.join(", ")
            }
            Action::Fuse { delay, damage, .. } => format!("{delay:.1}s fuse, {damage:.0} dmg"),
            Action::Haste { amount, seconds } => format!("+{:.0}% speed {seconds:.1}s", amount * 100.0),
            Action::Field { field, seconds, strength, follow, .. } => {
                let what = match field {
                    CardField::SlowBullets => "bullet-slow field",
                    CardField::SlowPlayers => "slow zone",
                    CardField::Attract => "gravity well",
                    CardField::Erase => "null field",
                    CardField::Harm => "harmful zone",
                    CardField::Mend => "healing zone",
                };
                let rate = match field {
                    CardField::Harm => format!(" {strength:.0} dmg/s"),
                    CardField::Mend => format!(" {strength:.0} HP/s"),
                    _ => String::new(),
                };
                format!("{what}{rate}{} {seconds:.1}s", if follow { " around you" } else { "" })
            }
            Action::Freeze { seconds } => format!("freeze {seconds:.1}s"),
            Action::FreezeArea { radius, seconds } => format!("freeze foes within {radius:.0}m {seconds:.1}s"),
            Action::Blink { distance } => format!("teleport {distance:.0}m"),
            Action::Cloak { seconds } => format!("invisible {seconds:.1}s"),
            Action::ClearEnemyProjectiles => "clear all enemy shots".to_string(),
            Action::Laser { damage_frac } => format!("counter-laser {:.0}%", damage_frac * 100.0),
            Action::ChargeShot { damage_mul, .. } => format!("next shot +{:.0}%", (damage_mul - 1.0) * 100.0),
            Action::AoeImmunity { seconds } => format!("{seconds:.1}s blast immunity"),
            Action::Equalize { seconds } => format!("disable leader's best card {seconds:.0}s"),
            Action::Recoil { speed } => format!("recoil {speed:.0} m/s"),
            Action::Pull { radius, .. } => format!("pull in foes within {radius:.0}m"),
            Action::Silence { radius, seconds } if radius > 0.0 => format!("no blocks or abilities within {radius:.0}m {seconds:.1}s"),
            Action::Silence { seconds, .. } => format!("no blocks or abilities {seconds:.1}s"),
            Action::SlowArea { radius, amount, seconds } => {
                format!("slow foes within {radius:.0}m {:.0}% {seconds:.1}s", amount * 100.0)
            }
            Action::Drain { radius, damage, max_hp_frac, heal } => {
                let mut dmg = Vec::new();
                if damage > 0.0 {
                    dmg.push(format!("{damage:.0}"));
                }
                if max_hp_frac > 0.0 {
                    dmg.push(format!("{:.0}% of your Max HP", max_hp_frac * 100.0));
                }
                let back = if heal > 0.0 { format!(", heal {:.0}% of it", heal * 100.0) } else { String::new() };
                format!("{} dmg within {radius:.0}m{back}", dmg.join(" + "))
            }
            Action::Shield { amount, seconds } => format!("+{amount:.0} temporary HP {seconds:.1}s"),
            Action::AutoBlock { delay, seconds } if delay > 0.0 => format!("block again after {delay:.1}s for {seconds:.1}s"),
            Action::AutoBlock { seconds, .. } => format!("free block {seconds:.1}s"),
            Action::HurtSelf { hp } => format!("lose {hp:.0} HP"),
            Action::Script { .. } => "scripted effect".to_string(),
            Action::Vfx { .. } => String::new(),
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Trigger {
    pub on: On,
    /// `Pulse` only: fire on every n-th pulse (1..=[`MAX_EVERY`], default 1 = each second) (API 1.7).
    #[serde(default = "one_u8")]
    pub every: u8,
    /// `Pulse` only: which of the `every` pulses (0..every) (API 1.7).
    #[serde(default)]
    pub phase: u8,
    pub actions: Vec<Action>,
}

impl Trigger {
    /// "On hit", "Every 4s", ...
    pub fn label(&self) -> String {
        if self.on == On::Pulse && self.every > 1 { format!("Every {}s", self.every) } else { self.on.label().to_string() }
    }
}

/// One compiled (event, action) pair of a [`Loadout`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bound {
    pub on: On,
    pub every: u8,
    pub phase: u8,
    pub act: Action,
}

impl Bound {
    /// Does this pair react to an event of kind `bit`? For pulses `source` is the pulse number.
    #[inline]
    pub fn reacts(&self, bit: u16, source: u32) -> bool {
        self.on.bit() == bit && (self.on != On::Pulse || source % self.every.max(1) as u32 == self.phase as u32)
    }
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rarity {
    #[default]
    Common,
    Uncommon,
    Rare,
}

impl Rarity {
    pub fn weight(self) -> u32 {
        match self {
            Rarity::Common => 6,
            Rarity::Uncommon => 3,
            Rarity::Rare => 1,
        }
    }
}

/// What a card is, for draft gating.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardKind {
    /// Always eligible.
    #[default]
    Generic,
    /// Fills the empty Ability Slot. Eligible only while the slot is empty.
    BaseAbility(AbilityKind),
    /// Eligible only once the player holds an ability (with this tag, if given).
    AbilityModifier(Option<AbilityTag>),
}

/// A card's primary category: what it is mostly *for*. Used by the draft
/// filter (hosts can switch whole categories off) and the card-pool menu.
/// The set is fixed; the declaration order is the bit order of
/// the legacy category bitmask, so **append only**. Categories are display tags
/// now; the draft filter works on classes ([`crate::card_filter::CardGroup`]).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    /// Raw damage, fire rate and kill pressure.
    Offense,
    /// HP, blocking, parrying and sustain.
    Defense,
    /// Movement: speed, jumps, repositioning.
    Mobility,
    /// Changes how bullets fly: bounces, homing, splits, gravity, range.
    Projectile,
    /// Ammo, reloads, status effects, control and economy.
    Utility,
    /// Wild, swingy, board-flooding effects.
    Chaos,
    /// Base abilities and ability modifiers (the Ability Slot).
    Ability,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Category::Offense,
        Category::Defense,
        Category::Mobility,
        Category::Projectile,
        Category::Utility,
        Category::Chaos,
        Category::Ability,
    ];
    /// Bitmask with every category set.
    pub const MASK_ALL: u16 = (1 << Self::ALL.len()) - 1;

    pub const fn bit(self) -> u16 {
        1 << self as u16
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Offense => "Offense",
            Category::Defense => "Defense",
            Category::Mobility => "Mobility",
            Category::Projectile => "Projectile",
            Category::Utility => "Utility",
            Category::Chaos => "Chaos",
            Category::Ability => "Ability",
        }
    }

    /// The category a card gets when its file doesn't declare one: the Ability
    /// Slot kinds are `Ability`, everything else `Utility`.
    pub fn default_for(kind: CardKind) -> Category {
        match kind {
            CardKind::Generic => Category::Utility,
            CardKind::BaseAbility(_) | CardKind::AbilityModifier(_) => Category::Ability,
        }
    }
}

/// Most secondary tags a card may carry.
pub const MAX_TAGS: usize = 3;

/// A card class (ROUNDS class-mod style). A class's **entry card** puts a player
/// in the class; its other cards are only offered to players in it, and higher
/// tiers need several cards of the class first ([`Card::requires`]). A player can
/// be in at most [`MAX_CLASSES`] classes. Declaration order is the bit order of
/// [`crate::card_filter::CardFilter`] groups, so **append only**.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CardClass {
    /// Fire rate, reload tricks and precision.
    Gunslinger,
    /// Huge HP, heavy hits, punishes whoever hits them.
    Juggernaut,
    /// Heals, lifesteal and staying power.
    Medic,
    /// Burns and blasts.
    Pyromancer,
    /// Slows, freezes and control fields.
    Cryomancer,
    /// Bounces, splits and impossible angles.
    Trickshot,
    /// Fuses, mines and big explosions.
    Demolitionist,
    /// Parries, reflects and counter-lasers.
    Duelist,
    /// Chain zaps and free bolts.
    Stormcaller,
    /// Speed, jumps and hit-and-run.
    Phantom,
}

/// Classes a single player can be in at once.
pub const MAX_CLASSES: usize = 2;

impl CardClass {
    pub const ALL: [CardClass; 10] = [
        CardClass::Gunslinger,
        CardClass::Juggernaut,
        CardClass::Medic,
        CardClass::Pyromancer,
        CardClass::Cryomancer,
        CardClass::Trickshot,
        CardClass::Demolitionist,
        CardClass::Duelist,
        CardClass::Stormcaller,
        CardClass::Phantom,
    ];
    pub const COUNT: usize = Self::ALL.len();

    pub fn label(self) -> &'static str {
        match self {
            CardClass::Gunslinger => "Gunslinger",
            CardClass::Juggernaut => "Juggernaut",
            CardClass::Medic => "Medic",
            CardClass::Pyromancer => "Pyromancer",
            CardClass::Cryomancer => "Cryomancer",
            CardClass::Trickshot => "Trickshot",
            CardClass::Demolitionist => "Demolitionist",
            CardClass::Duelist => "Duelist",
            CardClass::Stormcaller => "Stormcaller",
            CardClass::Phantom => "Phantom",
        }
    }

    /// The class colour, "#RRGGBB" (card frames, menus, HUD).
    pub fn color(self) -> &'static str {
        match self {
            CardClass::Gunslinger => "#FFC94D",
            CardClass::Juggernaut => "#B8C2D6",
            CardClass::Medic => "#5DFFA0",
            CardClass::Pyromancer => "#FF6A2A",
            CardClass::Cryomancer => "#7FE3FF",
            CardClass::Trickshot => "#3DF5FF",
            CardClass::Demolitionist => "#FF3D5A",
            CardClass::Duelist => "#E46BFF",
            CardClass::Stormcaller => "#9F8CFF",
            CardClass::Phantom => "#C9D1FF",
        }
    }
}

/// Class cards held per class (entry included), for draft gating.
pub type ClassCounts = [u8; CardClass::COUNT];

/// Procedural card icons (drawn by the renderer; no texture assets needed).
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Icon {
    #[default]
    Bullets,
    Bounce,
    Burst,
    Bolt,
    Heart,
    Snow,
    Flame,
    Shield,
    Arrow,
    Clock,
    Target,
    Weight,
    Ring,
    Spray,
    Dash,
    Hook,
    Ghost,
    Drone,
    Dome,
    Anchor,
    Mirror,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct CardVisuals {
    /// Card art colour, "#RRGGBB".
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub icon: Icon,
    /// Mod bullet shader style, `"modid:style"` (a `shaders/style.wgsl` snippet).
    #[serde(default)]
    pub bullet_style: Option<String>,
    /// Animated card art. Optional: when missing, [`Card::anim`] picks one from
    /// the card's effects, stats, icon and category, so every card animates.
    #[serde(default)]
    pub anim: Option<CardAnim>,
    /// One-line effect shown on the card face (keep it under ~22 characters).
    /// Optional: when missing, [`Card::headline`] writes one from the effects.
    #[serde(default)]
    pub summary: Option<String>,
}

/// Animated card-art motifs, drawn procedurally by the renderer. Display only:
/// the simulation never reads them. Declaration order is the shader's motif id,
/// so **append only**.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CardAnim {
    /// A bullet ricocheting around the frame.
    Ricochet,
    /// A fan of bullets fired in waves.
    Volley,
    /// A heavy slug slamming in with a shockwave.
    Impact,
    /// Missiles curving onto a target.
    Seeker,
    /// A bullet forking into children.
    Split,
    /// A ring of bullets bursting outward.
    Nova,
    /// A pulsing explosion.
    Blast,
    /// Crackling lightning arcs.
    Arc,
    /// Rising flames and embers.
    Fire,
    /// Drifting snow and growing frost.
    Frost,
    /// A heartbeat line and rising crosses.
    Heal,
    /// A hex shield rippling under hits.
    Shield,
    /// Streaking speed lines.
    Speed,
    /// Spinning gears and a sweeping hand.
    Gears,
    /// A ghost fading in and out.
    Ghost,
    /// Little drones orbiting.
    Drones,
    /// A swirling gravity vortex.
    Vortex,
    /// A sweeping laser beam.
    Beam,
    /// Glitchy colour noise.
    Chaos,
    /// A swinging chain and hook.
    Hook,
    /// A bullet swelling up.
    Grow,
    /// Energy gathering into a point.
    Charge,
}

impl CardAnim {
    pub const ALL: [CardAnim; 22] = [
        CardAnim::Ricochet,
        CardAnim::Volley,
        CardAnim::Impact,
        CardAnim::Seeker,
        CardAnim::Split,
        CardAnim::Nova,
        CardAnim::Blast,
        CardAnim::Arc,
        CardAnim::Fire,
        CardAnim::Frost,
        CardAnim::Heal,
        CardAnim::Shield,
        CardAnim::Speed,
        CardAnim::Gears,
        CardAnim::Ghost,
        CardAnim::Drones,
        CardAnim::Vortex,
        CardAnim::Beam,
        CardAnim::Chaos,
        CardAnim::Hook,
        CardAnim::Grow,
        CardAnim::Charge,
    ];

    /// The motif an effect action suggests (`None` = no strong look).
    pub fn for_action(a: &Action) -> Option<CardAnim> {
        Some(match a {
            Action::Split { .. } => CardAnim::Split,
            Action::Ring { .. } => CardAnim::Nova,
            Action::Explode { .. } | Action::Fuse { .. } => CardAnim::Blast,
            Action::Zap { .. } | Action::Bolt { .. } => CardAnim::Arc,
            Action::Heal { .. } => CardAnim::Heal,
            Action::Slow { .. } | Action::Freeze { .. } | Action::FreezeArea { .. } => CardAnim::Frost,
            Action::Burn { .. } => CardAnim::Fire,
            Action::Reload { .. } | Action::ReduceCooldown { .. } => CardAnim::Gears,
            Action::Field { field: CardField::Attract, .. } | Action::Pull { .. } => CardAnim::Vortex,
            Action::Field { field: CardField::Harm, .. } => CardAnim::Nova,
            Action::Field { field: CardField::Mend, .. } => CardAnim::Heal,
            Action::Silence { .. } => CardAnim::Chaos,
            Action::SlowArea { .. } => CardAnim::Frost,
            Action::Drain { .. } => CardAnim::Nova,
            Action::Shield { .. } | Action::AutoBlock { .. } => CardAnim::Shield,
            Action::HurtSelf { .. } => return None,
            Action::Field { field: CardField::SlowBullets | CardField::SlowPlayers, .. } => CardAnim::Frost,
            Action::Field { field: CardField::Erase, .. } | Action::ClearEnemyProjectiles | Action::AoeImmunity { .. } => CardAnim::Shield,
            Action::Laser { .. } => CardAnim::Beam,
            Action::ChargeShot { .. } => CardAnim::Charge,
            Action::Equalize { .. } | Action::Script { .. } => CardAnim::Chaos,
            Action::Recoil { .. } | Action::Haste { .. } | Action::Blink { .. } => CardAnim::Speed,
            Action::Cloak { .. } => CardAnim::Ghost,
            Action::Vfx { .. } => return None,
        })
    }

    /// The motif a stat suggests (`None` = cosmetic / no strong look).
    pub fn for_stat(s: Stat) -> Option<CardAnim> {
        Some(match s {
            Stat::Damage | Stat::Knockback | Stat::DamageCap | Stat::Pierce | Stat::CritChance => CardAnim::Impact,
            Stat::BulletSize | Stat::BulletGrowth | Stat::PlayerSize => CardAnim::Grow,
            Stat::Bounces | Stat::BounceDamage => CardAnim::Ricochet,
            Stat::BulletsPerShot | Stat::Spread => CardAnim::Volley,
            Stat::FireRate | Stat::FullAuto | Stat::Ammo | Stat::ReloadTime | Stat::AbilityCooldown | Stat::AbilityCharges => {
                CardAnim::Gears
            }
            Stat::Homing | Stat::BounceSeek | Stat::Steer => CardAnim::Seeker,
            Stat::BulletGravity | Stat::AbilityAoe | Stat::AbilityKnockback => CardAnim::Vortex,
            Stat::BulletSpeed | Stat::Lifetime | Stat::Drag | Stat::Drill | Stat::Skim => CardAnim::Beam,
            Stat::MaxHp | Stat::Regen | Stat::Revives | Stat::DelayedDamage => CardAnim::Heal,
            Stat::RunSpeed | Stat::JumpPower | Stat::AirJumps | Stat::ChaseSpeed => CardAnim::Speed,
            Stat::BlockCooldown | Stat::ParryWindow | Stat::ReflectSpeed | Stat::ReflectDamage | Stat::HealthyArmor => CardAnim::Shield,
            Stat::DeployableHp | Stat::DeployableDuration | Stat::DeployableExplode => CardAnim::Drones,
            Stat::Trail | Stat::Glow => return None,
        })
    }

    /// The motif an icon suggests.
    pub fn for_icon(i: Icon) -> CardAnim {
        match i {
            Icon::Bullets => CardAnim::Volley,
            Icon::Bounce => CardAnim::Ricochet,
            Icon::Burst => CardAnim::Blast,
            Icon::Bolt => CardAnim::Arc,
            Icon::Heart => CardAnim::Heal,
            Icon::Snow => CardAnim::Frost,
            Icon::Flame => CardAnim::Fire,
            Icon::Shield | Icon::Dome | Icon::Mirror => CardAnim::Shield,
            Icon::Arrow | Icon::Dash => CardAnim::Speed,
            Icon::Clock => CardAnim::Gears,
            Icon::Target => CardAnim::Seeker,
            Icon::Weight => CardAnim::Impact,
            Icon::Ring => CardAnim::Nova,
            Icon::Spray => CardAnim::Volley,
            Icon::Hook | Icon::Anchor => CardAnim::Hook,
            Icon::Ghost => CardAnim::Ghost,
            Icon::Drone => CardAnim::Drones,
        }
    }

    /// Fallback motif for a category.
    pub fn for_category(c: Category) -> CardAnim {
        match c {
            Category::Offense => CardAnim::Impact,
            Category::Defense => CardAnim::Shield,
            Category::Mobility => CardAnim::Speed,
            Category::Projectile => CardAnim::Ricochet,
            Category::Utility => CardAnim::Gears,
            Category::Chaos => CardAnim::Chaos,
            Category::Ability => CardAnim::Charge,
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Card {
    /// Namespaced id, e.g. "core:rubber_rounds".
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: CardKind,
    #[serde(default)]
    pub rarity: Rarity,
    /// Primary category. Optional in RON for backwards compatibility: when it
    /// is missing, [`Category::default_for`] the card's kind applies. Read it
    /// through [`Card::category`].
    #[serde(default, deserialize_with = "de_category")]
    pub category: Option<Category>,
    /// Secondary categories (display only).
    #[serde(default)]
    pub tags: Vec<Category>,
    /// The class this card belongs to (None = universal: anyone can draft it).
    #[serde(default)]
    pub class: Option<CardClass>,
    /// This is the class's entry card: picking it puts the player in the class.
    #[serde(default)]
    pub class_entry: bool,
    /// Class cards: how many cards of the class (entry included) a player needs
    /// before this one is offered. Default 1 (just the entry); 0 for entries.
    #[serde(default)]
    pub requires: Option<u8>,
    /// Offered only while the player doesn't hold it (capstones).
    #[serde(default)]
    pub unique: bool,
    /// Drafting this card also hands the player this many random other cards, at most
    /// [`MAX_GRANTS`] (API 1.7).
    #[serde(default)]
    pub grants: u8,
    /// Flavour line shown under the stats.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub stats: Vec<Modifier>,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    #[serde(default)]
    pub visuals: CardVisuals,
}

impl Card {
    /// The primary category (declared, or the deterministic default for its kind).
    pub fn category(&self) -> Category {
        self.category.unwrap_or_else(|| Category::default_for(self.kind))
    }

    /// Class cards a player must already hold for this card to be offered.
    pub fn requires(&self) -> u8 {
        match (self.class, self.class_entry) {
            (None, _) | (_, true) => 0,
            (Some(_), false) => self.requires.unwrap_or(1),
        }
    }

    /// The card's tier within its class: 0 = entry (and universal cards), 1 = needs
    /// the entry, 2 = needs 2-4 class cards, 3 = needs 5 or more (the capstones).
    pub fn tier(&self) -> u8 {
        match self.requires() {
            0 => 0,
            1 => 1,
            2..=4 => 2,
            _ => 3,
        }
    }

    /// The card's animated-art motif (display only). An explicit `visuals.anim`
    /// wins; otherwise the first trigger action with a strong look, then the
    /// base ability, then the first upgraded stat with one, then the icon (when
    /// the card file set one), then the category. Every card gets one.
    pub fn anim(&self) -> CardAnim {
        if let Some(a) = self.visuals.anim {
            return a;
        }
        if let Some(a) = self.triggers.iter().flat_map(|t| &t.actions).find_map(CardAnim::for_action) {
            return a;
        }
        if let CardKind::BaseAbility(k) = self.kind {
            use crate::abilities::AbilityKind as K;
            return match k {
                K::PhaseDash => CardAnim::Speed,
                K::Grapple | K::PhaseAnchor => CardAnim::Hook,
                K::HoloDecoy => CardAnim::Ghost,
                K::GravityPulse => CardAnim::Vortex,
                K::MiniTurret => CardAnim::Drones,
                K::NullifyPulse => CardAnim::Shield,
            };
        }
        // The first stat the card improves (authors list the headline stat first).
        let good = self.stats.iter().find(|m| stat_line(**m).1 > 0).or(self.stats.first());
        if let Some(a) = good.and_then(|m| CardAnim::for_stat(m.stat())) {
            return a;
        }
        if self.visuals.icon != Icon::default() || self.category() == Category::Offense {
            return CardAnim::for_icon(self.visuals.icon);
        }
        CardAnim::for_category(self.category())
    }

    /// The one-line effect on the card face plus an optional downside, both short.
    /// `visuals.summary` wins; otherwise the base ability, the first trigger, or
    /// the first upgraded stat. The downside is the first stat that hurts.
    pub fn headline(&self) -> (String, Option<String>) {
        let down = self.stats.iter().map(|m| stat_line(*m)).find(|l| l.1 < 0).map(|l| l.0);
        if let Some(s) = &self.visuals.summary {
            return (s.clone(), down);
        }
        if let CardKind::BaseAbility(k) = self.kind {
            let what = match k {
                AbilityKind::PhaseDash => "Dash through walls",
                AbilityKind::Grapple => "Hook walls and foes",
                AbilityKind::HoloDecoy => "Decoy eats a shot",
                AbilityKind::GravityPulse => "Pull shots, push foes",
                AbilityKind::MiniTurret => "Drone hunts foes",
                AbilityKind::NullifyPulse => "Dome erases shots",
                AbilityKind::PhaseAnchor => "Rewind a lethal hit",
            };
            return (what.to_string(), down);
        }
        if self.grants > 0 {
            return (format!("+{} random card{}", self.grants, if self.grants == 1 { "" } else { "s" }), down);
        }
        let trig = self.triggers.iter().find_map(|t| {
            let a = t.actions.iter().find_map(|a| a.short())?;
            Some(format!("{}: {a}", t.label()))
        });
        let stat = self.stats.iter().map(|m| stat_line(*m)).find(|l| l.1 > 0).map(|l| l.0);
        match (trig, stat) {
            (Some(t), _) => (t, down),
            (None, Some(s)) => (s, down),
            (None, None) => match self.stats.first() {
                Some(m) => (stat_line(*m).0, None),
                None => (self.lines().into_iter().next().map(|l| l.0).unwrap_or_default(), None),
            },
        }
    }

    /// One line per trigger, with the exact numbers.
    pub fn trigger_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for t in &self.triggers {
            let acts: Vec<String> = t.actions.iter().map(|a| a.describe()).filter(|d| !d.is_empty()).collect();
            if !acts.is_empty() {
                out.push(format!("{}: {}", t.label(), acts.join(", ")));
            }
        }
        out
    }

    /// One line per modifier / trigger, with a polarity for colouring:
    /// +1 good, -1 bad, 0 neutral/info.
    pub fn lines(&self) -> Vec<(String, i8)> {
        let mut out = Vec::new();
        match self.kind {
            CardKind::BaseAbility(a) => out.push((format!("ABILITY: {:.0}s cooldown", a.cooldown()), 0)),
            CardKind::AbilityModifier(Some(t)) => out.push((format!("Needs a {t:?} ability"), 0)),
            CardKind::AbilityModifier(None) => out.push(("Ability upgrade".to_string(), 0)),
            CardKind::Generic => {}
        }
        if let Some(cl) = self.class {
            let r = self.requires();
            let txt = if self.class_entry {
                format!("Join the {} class", cl.label())
            } else if r > 1 {
                format!("{} class: needs {r} {} cards", cl.label(), cl.label())
            } else {
                format!("{} class", cl.label())
            };
            out.push((txt, 0));
        }
        if self.grants > 0 {
            out.push((format!("Draft {} random extra card{}", self.grants, if self.grants == 1 { "" } else { "s" }), 1));
        }
        for m in &self.stats {
            out.push(stat_line(*m));
        }
        out.extend(self.trigger_lines().into_iter().map(|l| (l, 0)));
        out
    }
}

/// One modifier as a card line, with polarity (+1 good, -1 bad, 0 neutral).
pub fn stat_line(m: Modifier) -> (String, i8) {
    let (s, v, mul) = match m {
        Modifier::Add(s, v) => (s, v, false),
        Modifier::Mul(s, v) => (s, v, true),
    };
    let frac_add = !mul
        && matches!(
            s,
            Stat::DelayedDamage | Stat::BulletGrowth | Stat::BounceDamage | Stat::CritChance | Stat::HealthyArmor | Stat::ChaseSpeed
        );
    let txt = if matches!(s, Stat::DeployableExplode | Stat::FullAuto | Stat::BounceSeek | Stat::Steer | Stat::Skim) {
        s.label().to_string()
    } else if frac_add {
        format!("{}{:.0}% {}", if v >= 0.0 { "+" } else { "" }, v * 100.0, s.label())
    } else if mul {
        let pct = (v - 1.0) * 100.0;
        format!("{}{:.0}% {}", if pct >= 0.0 { "+" } else { "" }, pct, s.label())
    } else if s == Stat::Spread {
        format!("{}{:.0} deg {}", if v >= 0.0 { "+" } else { "" }, v, s.label())
    } else if v.fract() == 0.0 {
        format!("{}{:.0} {}", if v >= 0.0 { "+" } else { "" }, v, s.label())
    } else {
        format!("{}{:.2} {}", if v >= 0.0 { "+" } else { "" }, v, s.label())
    };
    let up = if mul { v >= 1.0 } else { v >= 0.0 };
    let pol = match s.polarity() {
        0 => 0,
        p => {
            if up == (p > 0) {
                1
            } else {
                -1
            }
        }
    };
    (txt, pol)
}

#[derive(Deserialize, Clone, Debug, Default)]
struct CardFile {
    cards: Vec<Card>,
}

/// Parse a card file (`(cards: [...])`) without adding it to a pool.
pub fn parse_cards(src: &str) -> Result<Vec<Card>, CardError> {
    // Optional fields may leave out `Some(..)` (`class: Medic`, `requires: 3`).
    let opts = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let file: CardFile = opts.from_str(src).map_err(|e| CardError(format!("card RON: {e}")))?;
    for c in &file.cards {
        validate(c)?;
    }
    Ok(file.cards)
}

#[derive(Debug, Clone)]
pub struct CardError(pub String);

impl std::fmt::Display for CardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CardError {}

/// The set of cards a match draws from. Sorted by id so every peer that
/// loads the same files ends up with identical indices (determinism).
#[derive(Clone, Debug, Default)]
pub struct CardPool {
    pub cards: Vec<Card>,
    /// The draft filter applied to this pool (see [`CardPool::set_filter`]).
    filter: crate::card_filter::CardFilter,
    /// Per card index: switched off by `filter` (empty = nothing is off).
    off: Vec<bool>,
}

pub const CORE_CARDS_RON: &str = include_str!("../../../assets/cards/core.ron");

/// The class card sets (`assets/cards/classes/*.ron`), one file per class.
pub const CLASS_CARDS_RON: [&str; CardClass::COUNT] = [
    include_str!("../../../assets/cards/classes/gunslinger.ron"),
    include_str!("../../../assets/cards/classes/juggernaut.ron"),
    include_str!("../../../assets/cards/classes/medic.ron"),
    include_str!("../../../assets/cards/classes/pyromancer.ron"),
    include_str!("../../../assets/cards/classes/cryomancer.ron"),
    include_str!("../../../assets/cards/classes/trickshot.ron"),
    include_str!("../../../assets/cards/classes/demolitionist.ron"),
    include_str!("../../../assets/cards/classes/duelist.ron"),
    include_str!("../../../assets/cards/classes/stormcaller.ron"),
    include_str!("../../../assets/cards/classes/phantom.ron"),
];

impl CardPool {
    /// The built-in card set (`assets/cards/core.ron` plus the class files,
    /// embedded at compile time).
    pub fn builtin() -> Self {
        let mut pool = Self::from_ron(CORE_CARDS_RON).expect("built-in cards are valid");
        for src in CLASS_CARDS_RON {
            pool.extend(parse_cards(src).expect("built-in class cards are valid")).expect("class card ids are unique");
        }
        pool
    }

    pub fn from_ron(src: &str) -> Result<Self, CardError> {
        let mut pool = Self::default();
        pool.extend(parse_cards(src)?)?;
        Ok(pool)
    }

    /// Add cards (e.g. from mods). Ids must be unique.
    pub fn extend(&mut self, cards: Vec<Card>) -> Result<(), CardError> {
        for c in cards {
            validate(&c)?;
            if self.cards.iter().any(|o| o.id == c.id) {
                return Err(CardError(format!("duplicate card id {}", c.id)));
            }
            self.cards.push(c);
        }
        self.cards.sort_by(|a, b| a.id.cmp(&b.id));
        if self.cards.len() > u16::MAX as usize {
            return Err(CardError("too many cards".into()));
        }
        // Indices moved: resolve the filter again.
        let f = std::mem::take(&mut self.filter);
        self.set_filter(f);
        Ok(())
    }

    /// Apply a draft filter: resolves its card ids to indices of this pool.
    /// Ids that aren't in the pool are ignored (on every peer alike, since they
    /// all load the same pool). Normalises the filter first.
    pub fn set_filter(&mut self, mut filter: crate::card_filter::CardFilter) {
        filter.normalize();
        self.off.clear();
        if !filter.is_empty() {
            self.off.extend(self.cards.iter().map(|c| filter.disables(c)));
        }
        self.filter = filter;
    }

    /// The filter this pool drafts under.
    pub fn filter(&self) -> &crate::card_filter::CardFilter {
        &self.filter
    }

    /// Is card `i` switched off by the filter?
    pub fn is_filtered(&self, i: u16) -> bool {
        self.off.get(i as usize).copied().unwrap_or(false)
    }

    /// Cards the filter leaves on.
    pub fn enabled_count(&self) -> usize {
        self.cards.len() - self.off.iter().filter(|o| **o).count()
    }

    /// Digest of the resolved filter (part of the world checksum, so peers with a
    /// different filter refuse the match at the initial-state check).
    pub fn filter_digest(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ self.filter.disabled_groups as u64;
        for (i, &off) in self.off.iter().enumerate() {
            if off {
                h = (h ^ (i as u64 + 1)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        h
    }

    pub fn index_of(&self, id: &str) -> Option<u16> {
        self.cards.iter().position(|c| c.id == id).map(|i| i as u16)
    }

    pub fn get(&self, i: u16) -> Option<&Card> {
        self.cards.get(i as usize)
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// Class cards held per class.
    pub fn class_counts(&self, held: &[u16]) -> ClassCounts {
        let mut n = [0u8; CardClass::COUNT];
        for &c in held {
            if let Some(cl) = self.cards.get(c as usize).and_then(|c| c.class) {
                n[cl as usize] = n[cl as usize].saturating_add(1);
            }
        }
        n
    }

    /// Draft gating (see the design doc): may a player with `ability` who holds
    /// `held` be offered card `i`? Cards switched off by the filter are never
    /// eligible. Classes: an entry only while the player isn't in that class and
    /// is in fewer than [`MAX_CLASSES`]; other class cards once the player holds
    /// [`Card::requires`] cards of the class; unique cards only once.
    pub fn eligible(&self, i: u16, ability: Option<AbilityKind>, held: &[u16]) -> bool {
        if self.is_filtered(i) {
            return false;
        }
        let card = &self.cards[i as usize];
        let kind_ok = match card.kind {
            CardKind::Generic => true,
            CardKind::BaseAbility(_) => ability.is_none(),
            CardKind::AbilityModifier(None) => ability.is_some(),
            CardKind::AbilityModifier(Some(tag)) => ability.is_some_and(|a| a.tag() == tag),
        };
        if !kind_ok || (card.unique && held.contains(&i)) {
            return false;
        }
        let Some(cl) = card.class else { return true };
        let counts = self.class_counts(held);
        if card.class_entry {
            let joined = counts.iter().filter(|&&n| n > 0).count();
            counts[cl as usize] == 0 && joined < MAX_CLASSES
        } else {
            counts[cl as usize] >= card.requires()
        }
    }
}

fn validate(c: &Card) -> Result<(), CardError> {
    let bad = |m: &str| Err(CardError(format!("card {}: {m}", c.id)));
    if c.id.is_empty() || c.name.is_empty() {
        return bad("empty id or name");
    }
    if c.tags.len() > MAX_TAGS {
        return bad(&format!("at most {MAX_TAGS} tags"));
    }
    match (c.class, c.class_entry, c.requires) {
        (None, true, _) => return bad("class_entry needs a class"),
        (None, _, Some(_)) => return bad("requires needs a class"),
        (Some(_), true, Some(r)) if r != 0 => return bad("an entry card can't require class cards"),
        (Some(_), false, Some(r)) if !(1..=8).contains(&r) => return bad("requires must be 1..=8"),
        _ => {}
    }
    for (k, t) in c.tags.iter().enumerate() {
        if *t == c.category() {
            return bad(&format!("tag {t:?} repeats the primary category"));
        }
        if c.tags[..k].contains(t) {
            return bad(&format!("duplicate tag {t:?}"));
        }
    }
    for m in &c.stats {
        let v = match *m {
            Modifier::Add(_, v) | Modifier::Mul(_, v) => v,
        };
        if !v.is_finite() {
            return bad("non-finite modifier");
        }
        if let Modifier::Mul(_, v) = *m
            && v < 0.0
        {
            return bad("negative multiplier");
        }
    }
    if c.grants > MAX_GRANTS {
        return bad(&format!("grants at most {MAX_GRANTS} cards"));
    }
    for t in &c.triggers {
        if !(1..=MAX_EVERY).contains(&t.every) || t.phase >= t.every {
            return bad(&format!("every must be 1..={MAX_EVERY} and phase below it"));
        }
        if t.every > 1 && t.on != On::Pulse {
            return bad("every / phase only work on Pulse");
        }
        for a in &t.actions {
            let nums: &[f32] = match a {
                Action::Split { spread_deg, damage_mul, speed_mul, .. } => &[*spread_deg, *damage_mul, *speed_mul],
                Action::Ring { damage_mul, speed_mul, .. } => &[*damage_mul, *speed_mul],
                Action::Explode { radius, damage, knockback } => &[*radius, *damage, *knockback],
                Action::Zap { range, damage } => &[*range, *damage],
                Action::Heal { fraction, flat, max_hp_frac } => &[*fraction, *flat, *max_hp_frac],
                Action::Slow { amount, seconds } => &[*amount, *seconds],
                Action::Burn { dps, seconds } => &[*dps, *seconds],
                Action::Bolt { damage_frac, speed } => &[*damage_frac, *speed],
                Action::ReduceCooldown { block_frac, ability_frac, ability_secs } => &[*block_frac, *ability_frac, *ability_secs],
                Action::Fuse { delay, radius, damage } => &[*delay, *radius, *damage],
                Action::Field { radius, seconds, strength, .. } => &[*radius, *seconds, *strength],
                Action::FreezeArea { radius, seconds } => &[*radius, *seconds],
                Action::Blink { distance } => std::slice::from_ref(distance),
                Action::Pull { radius, speed } => &[*radius, *speed],
                Action::Silence { radius, seconds } => &[*radius, *seconds],
                Action::SlowArea { radius, amount, seconds } => &[*radius, *amount, *seconds],
                Action::Drain { radius, damage, max_hp_frac, heal } => &[*radius, *damage, *max_hp_frac, *heal],
                Action::Shield { amount, seconds } => &[*amount, *seconds],
                Action::AutoBlock { delay, seconds } => &[*delay, *seconds],
                Action::HurtSelf { hp } => std::slice::from_ref(hp),
                Action::Freeze { seconds } | Action::AoeImmunity { seconds } | Action::Equalize { seconds } | Action::Cloak { seconds } => {
                    std::slice::from_ref(seconds)
                }
                Action::Laser { damage_frac } => std::slice::from_ref(damage_frac),
                Action::Recoil { speed } => std::slice::from_ref(speed),
                Action::Haste { amount, seconds } => &[*amount, *seconds],
                Action::ChargeShot { damage_mul, size_mul } => &[*damage_mul, *size_mul],
                Action::Reload { .. } | Action::ClearEnemyProjectiles => &[],
                Action::Script { param, .. } => {
                    if !param.is_finite() {
                        return bad("non-finite script param");
                    }
                    &[]
                }
                Action::Vfx { magnitude, .. } => std::slice::from_ref(magnitude),
            };
            if nums.iter().any(|v| !v.is_finite() || *v < 0.0) {
                return bad("action parameters must be finite and non-negative");
            }
        }
    }
    Ok(())
}

/// Smooth diminishing returns above `knee`, approaching `max`: `x <= knee` is unchanged.
pub fn soft_cap(x: f32, knee: f32, max: f32) -> f32 {
    if x <= knee || max <= knee {
        return x.min(max.max(knee));
    }
    let span = max - knee;
    knee + span * (1.0 - (-(x - knee) / span).exp())
}

/// Bullet radius: shots can never cover the arena.
pub const SIZE_KNEE: f32 = 0.5;
pub const SIZE_MAX: f32 = 1.2;
/// Explosion radius.
pub const AOE_KNEE: f32 = 3.0;
pub const AOE_MAX: f32 = 7.0;

/// Largest speed (m/s) a [`Action::Recoil`] can leave its holder with.
pub const MAX_RECOIL_SPEED: f32 = 32.0;

/// Longest [`Action::Blink`] (m).
pub const MAX_BLINK: f32 = 14.0;
/// Longest [`Action::Cloak`] (s).
pub const MAX_CLOAK: f32 = 8.0;
/// Most [`Stat::Revives`] a stack can reach.
pub const MAX_REVIVES: f32 = 3.0;
/// Longest [`Action::Silence`] (s).
pub const MAX_SILENCE: f32 = 4.0;
/// Most temporary HP [`Action::Shield`] can stack to, and its longest duration (s).
pub const MAX_TEMP_HP: f32 = 300.0;
pub const MAX_TEMP_HP_SECS: f32 = 15.0;
/// Longest free block and longest delay before it ([`Action::AutoBlock`], s).
pub const MAX_AUTO_BLOCK: f32 = 1.5;
pub const MAX_AUTO_BLOCK_DELAY: f32 = 5.0;
/// Fastest [`Action::Pull`] (m/s).
pub const MAX_PULL: f32 = 24.0;
/// Bounce damage stops growing at this many times the gun's damage ([`Stat::BounceDamage`]).
pub const BOUNCE_DAMAGE_MAX: f32 = 6.0;
/// Damage multiplier of a critical shot ([`Stat::CritChance`]).
pub const CRIT_MUL: f32 = 2.0;
/// Seconds of standing still before [`On::Still`] starts firing.
pub const STILL_SECS: f32 = 2.0;
/// Slowest pulse trigger ([`Trigger::every`]).
pub const MAX_EVERY: u8 = 30;
/// Most cards one card can hand out ([`Card::grants`]).
pub const MAX_GRANTS: u8 = 3;

/// Max triggers per player (bounded so trigger dispatch is O(1)-ish per event).
pub const MAX_TRIGGERS: usize = 64;

/// A player's compiled card stack.
#[derive(Clone, Debug, PartialEq)]
pub struct Loadout {
    pub gun: Gun,
    pub tuning: MoveTuning,
    pub max_hp: f32,
    pub arch: ProjectileArchetype,
    /// Flattened (event, action) pairs in pick order.
    pub triggers: Vec<Bound>,
    /// Bit per `On` with at least one trigger: cheap early-out per event.
    pub mask: u16,
    pub ability: Option<AbilityKind>,
    pub ability_cooldown: f32,
    pub ability_charges: u8,
    pub ability_aoe: f32,
    pub ability_knockback: f32,
    pub deploy_hp: f32,
    pub deploy_extra_time: f32,
    pub deploy_explode: bool,
    pub parry_window: f32,
    pub reflect_speed: f32,
    pub reflect_damage: f32,
    /// Largest single instance of damage, as a fraction of Max HP.
    pub damage_cap: f32,
    /// Incoming damage multiplier (Bounty on the Leader).
    pub damage_taken: f32,
    /// Body scale (hitbox and look).
    pub size: f32,
    /// HP per second.
    pub regen: f32,
    /// Fraction of each hit taken over time.
    pub delayed: f32,
    /// Extra lives per round.
    pub revives: u8,
    /// Chance of a critical shot.
    pub crit: f32,
    /// Fraction less damage taken near full HP.
    pub healthy_armor: f32,
    /// Extra run speed toward the nearest opponent.
    pub chase: f32,
}

pub const BASE_PARRY_WINDOW: f32 = 0.18;

impl Loadout {
    /// Compile a stack of cards on top of the base stats, under the active law.
    pub fn compile(
        cards: &[&Card],
        base_gun: &Gun,
        base_tuning: &MoveTuning,
        base_hp: f32,
        base_arch: &ProjectileArchetype,
        law: &LawMods,
    ) -> Self {
        let mut add = [0.0f32; STAT_COUNT];
        let mut mul = [1.0f32; STAT_COUNT];
        let mut triggers = Vec::new();
        let mut ability = None;
        let mut style = base_arch.style;
        for c in cards {
            if let Some(st) = &c.visuals.bullet_style {
                style = ss_mod_api::name_hash(st);
            }
            if let CardKind::BaseAbility(a) = c.kind
                && ability.is_none()
            {
                ability = Some(a);
            }
            for t in &c.triggers {
                for a in &t.actions {
                    if triggers.len() < MAX_TRIGGERS {
                        triggers.push(Bound { on: t.on, every: t.every, phase: t.phase, act: *a });
                    }
                }
            }
        }
        // Fold stat modifiers in card-id order: float sums/products depend on
        // order, and stacking must be exactly order-independent.
        let mut by_id: Vec<&Card> = cards.to_vec();
        by_id.sort_by(|a, b| a.id.cmp(&b.id));
        for c in &by_id {
            for m in &c.stats {
                match *m {
                    Modifier::Add(s, v) => add[s as usize] += v,
                    Modifier::Mul(s, v) => mul[s as usize] *= v,
                }
            }
        }
        let f = |s: Stat, base: f32, lo: f32, hi: f32| {
            let v = (base + add[s as usize]) * mul[s as usize];
            if v.is_finite() { v.clamp(lo, hi) } else { lo }
        };

        let mut arch = base_arch.clone();
        arch.name = "player";
        arch.damage = f(Stat::Damage, base_arch.damage, 0.5, 100_000.0);
        arch.speed = f(Stat::BulletSpeed, base_arch.speed, 2.0, 200.0) * law.bullet_speed;
        arch.radius = soft_cap(f(Stat::BulletSize, base_arch.radius, 0.04, 100.0), SIZE_KNEE, SIZE_MAX);
        arch.bounces = (f(Stat::Bounces, base_arch.bounces as f32, 0.0, 1000.0) + law.extra_bounces).round() as u16;
        arch.bounce_speed = law.bounce_speed;
        arch.homing = f(Stat::Homing, base_arch.homing, 0.0, 30.0);
        arch.gravity = f(Stat::BulletGravity, base_arch.gravity, -2.0, 10.0);
        arch.lifetime = f(Stat::Lifetime, base_arch.lifetime, 0.2, 30.0);
        arch.knockback = f(Stat::Knockback, base_arch.knockback, 0.0, 200.0);
        arch.drag = f(Stat::Drag, base_arch.drag, 0.0, 20.0);
        arch.trail = f(Stat::Trail, base_arch.trail, 0.0, 0.5);
        arch.glow = f(Stat::Glow, base_arch.glow, 0.1, 5.0);
        arch.style = style;
        arch.pierce = f(Stat::Pierce, base_arch.pierce as f32, 0.0, 8.0).round() as u8;
        arch.growth = f(Stat::BulletGrowth, base_arch.growth, 0.0, 4.0);
        arch.bounce_damage = f(Stat::BounceDamage, base_arch.bounce_damage, 0.0, 4.0);
        arch.bounce_seek = f(Stat::BounceSeek, 0.0, 0.0, 1.0) > 0.0;
        arch.drill = f(Stat::Drill, base_arch.drill, 0.0, 40.0);
        arch.steer = f(Stat::Steer, base_arch.steer, 0.0, 20.0);
        arch.skim = f(Stat::Skim, 0.0, 0.0, 1.0) > 0.0;

        let mut gun = *base_gun;
        gun.bullets_per_shot = f(Stat::BulletsPerShot, base_gun.bullets_per_shot as f32, 1.0, 10_000.0).round() as u16;
        gun.spread = f(Stat::Spread, base_gun.spread.to_degrees(), 0.0, 360.0).to_radians();
        let rate = f(Stat::FireRate, 1.0 / base_gun.fire_interval.max(1e-3), 0.1, 60.0);
        gun.fire_interval = 1.0 / rate;
        gun.auto = base_gun.auto || f(Stat::FullAuto, 0.0, 0.0, 1.0) > 0.0;
        gun.ammo_max = f(Stat::Ammo, base_gun.ammo_max as f32, 1.0, 1000.0).round() as u16;
        gun.reload_time = (f(Stat::ReloadTime, base_gun.reload_time, 0.05, 10.0) * law.reload_time).max(0.05);

        let mut tuning = *base_tuning;
        tuning.run_speed = f(Stat::RunSpeed, base_tuning.run_speed, 2.0, 30.0) * law.move_speed;
        tuning.jump_speed = f(Stat::JumpPower, base_tuning.jump_speed, 4.0, 40.0);
        tuning.air_jumps = f(Stat::AirJumps, base_tuning.air_jumps as f32, 0.0, 10.0).round() as u8;
        tuning.block_cooldown = f(Stat::BlockCooldown, base_tuning.block_cooldown, 0.2, 20.0) * law.cooldowns;

        let max_hp = (f(Stat::MaxHp, base_hp, 10.0, 5000.0) * law.max_hp).max(5.0);
        let mask = triggers.iter().fold(0u16, |m, b| m | b.on.bit());
        let base_cd = ability.map_or(8.0, |a| a.cooldown());
        Self {
            gun,
            tuning,
            max_hp,
            arch,
            triggers,
            mask,
            ability,
            ability_cooldown: f(Stat::AbilityCooldown, base_cd, 0.5, 60.0) * law.cooldowns,
            ability_charges: f(Stat::AbilityCharges, 1.0, 1.0, 5.0).round() as u8,
            ability_aoe: soft_cap(f(Stat::AbilityAoe, 1.0, 0.25, 10.0), 1.6, 2.5),
            ability_knockback: f(Stat::AbilityKnockback, 1.0, 0.0, 5.0),
            deploy_hp: f(Stat::DeployableHp, 1.0, 0.25, 10.0),
            deploy_extra_time: f(Stat::DeployableDuration, 0.0, 0.0, 20.0),
            deploy_explode: f(Stat::DeployableExplode, 0.0, 0.0, 1.0) > 0.0,
            parry_window: f(Stat::ParryWindow, BASE_PARRY_WINDOW, 0.05, 0.6),
            reflect_speed: f(Stat::ReflectSpeed, 1.0, 0.2, 5.0),
            reflect_damage: f(Stat::ReflectDamage, 1.0, 0.0, 10.0),
            damage_cap: f(Stat::DamageCap, 1.0, 0.2, 1.0),
            damage_taken: law.damage_taken,
            size: f(Stat::PlayerSize, 1.0, 0.6, 1.8),
            regen: f(Stat::Regen, 0.0, 0.0, 200.0),
            delayed: f(Stat::DelayedDamage, 0.0, 0.0, 0.9),
            revives: f(Stat::Revives, 0.0, 0.0, MAX_REVIVES).round() as u8,
            crit: f(Stat::CritChance, 0.0, 0.0, 1.0),
            healthy_armor: f(Stat::HealthyArmor, 0.0, 0.0, 0.75),
            chase: f(Stat::ChaseSpeed, 0.0, 0.0, 1.5),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(cards: &[&Card]) -> Loadout {
        Loadout::compile(cards, &Gun::default(), &MoveTuning::default(), 100.0, &ProjectileArchetype::basic(), &LawMods::default())
    }

    #[test]
    fn builtin_pool_parses_and_is_sorted() {
        let p = CardPool::builtin();
        assert!(p.len() >= 20, "only {} cards", p.len());
        assert!(p.cards.windows(2).all(|w| w[0].id < w[1].id));
        for c in &p.cards {
            assert!(!c.lines().is_empty() || !c.text.is_empty(), "{} has no description", c.id);
        }
    }

    #[test]
    fn stacking_is_order_independent() {
        let p = CardPool::builtin();
        let cards: Vec<&Card> = p.cards.iter().filter(|c| matches!(c.kind, CardKind::Generic)).collect();
        let mut rev = cards.clone();
        rev.reverse();
        let x = compile(&cards);
        let y = compile(&rev);
        assert_eq!(x.gun, y.gun);
        assert_eq!(x.arch, y.arch);
        assert_eq!(x.max_hp, y.max_hp);
    }

    #[test]
    fn absurd_stacks_stay_finite_and_clamped() {
        let p = CardPool::builtin();
        let mut cards = Vec::new();
        for _ in 0..20 {
            cards.extend(p.cards.iter());
        }
        let l = compile(&cards);
        assert!(l.gun.fire_interval >= 1.0 / 60.0 - 1e-6);
        assert!(l.arch.damage.is_finite() && l.arch.speed.is_finite());
        assert!(l.arch.radius <= SIZE_MAX);
        assert!(l.gun.bullets_per_shot <= 10_000);
        assert!(l.triggers.len() <= MAX_TRIGGERS);
        assert!(l.damage_cap >= 0.2);
    }

    #[test]
    fn soft_cap_is_monotonic_and_bounded() {
        let mut last = 0.0;
        for i in 0..1000 {
            let x = i as f32 * 0.05;
            let y = soft_cap(x, SIZE_KNEE, SIZE_MAX);
            assert!(y >= last - 1e-6 && y <= SIZE_MAX + 1e-6);
            last = y;
        }
        assert_eq!(soft_cap(0.3, SIZE_KNEE, SIZE_MAX), 0.3);
    }

    #[test]
    fn draft_gating() {
        let p = CardPool::builtin();
        let base = p.cards.iter().position(|c| matches!(c.kind, CardKind::BaseAbility(_))).unwrap() as u16;
        let any_mod = p.cards.iter().position(|c| c.kind == CardKind::AbilityModifier(None)).unwrap() as u16;
        let movement_mod = p.cards.iter().position(|c| c.kind == CardKind::AbilityModifier(Some(AbilityTag::Movement))).unwrap() as u16;
        assert!(p.eligible(base, None, &[]));
        assert!(!p.eligible(base, Some(AbilityKind::PhaseDash), &[]));
        assert!(!p.eligible(any_mod, None, &[]));
        assert!(p.eligible(any_mod, Some(AbilityKind::MiniTurret), &[]));
        assert!(p.eligible(movement_mod, Some(AbilityKind::Grapple), &[]));
        assert!(!p.eligible(movement_mod, Some(AbilityKind::MiniTurret), &[]));
    }

    #[test]
    fn rejects_bad_cards() {
        let bad = r#"(cards: [(id: "x:y", name: "Y", stats: [Mul(Damage, -2.0)])])"#;
        assert!(CardPool::from_ron(bad).is_err());
        let dup = r#"(cards: [(id: "x:y", name: "Y"), (id: "x:y", name: "Z")])"#;
        assert!(CardPool::from_ron(dup).is_err());
        let nan = r#"(cards: [(id: "x:y", name: "Y", stats: [Add(Damage, inf)])])"#;
        assert!(CardPool::from_ron(nan).is_err());
    }

    #[test]
    fn every_core_card_declares_a_category() {
        let p = CardPool::builtin();
        for c in &p.cards {
            assert!(c.category.is_some(), "{} has no category", c.id);
            let abil = matches!(c.kind, CardKind::BaseAbility(_) | CardKind::AbilityModifier(_));
            assert_eq!(abil, c.category() == Category::Ability, "{}: Ability category iff ability kind", c.id);
        }
        // No category is empty in the core set.
        for cat in Category::ALL {
            assert!(p.cards.iter().filter(|c| c.category() == cat).count() >= 4, "{cat:?} is thin");
        }
    }

    #[test]
    fn category_defaults_and_validation() {
        let c: Card = ron::from_str(r#"(id: "a:b", name: "B")"#).unwrap();
        assert_eq!(c.category(), Category::Utility);
        let c: Card = ron::from_str(r#"(id: "a:b", name: "B", kind: AbilityModifier(None))"#).unwrap();
        assert_eq!(c.category(), Category::Ability);
        let ok = r#"(cards: [(id: "x:y", name: "Y", category: Chaos, tags: [Offense, Mobility])])"#;
        assert_eq!(parse_cards(ok).unwrap()[0].category(), Category::Chaos);
        for bad in [
            r#"(cards: [(id: "x:y", name: "Y", category: Spicy)])"#,
            r#"(cards: [(id: "x:y", name: "Y", category: Chaos, tags: [Chaos])])"#,
            r#"(cards: [(id: "x:y", name: "Y", category: Chaos, tags: [Offense, Offense])])"#,
            r#"(cards: [(id: "x:y", name: "Y", tags: [Offense, Defense, Mobility, Projectile])])"#,
        ] {
            assert!(parse_cards(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn class_gating_entries_tiers_limit_and_unique() {
        let p = CardPool::builtin();
        let id = |s: &str| p.index_of(s).unwrap_or_else(|| panic!("{s}"));
        let (entry, t1, t2, cap) = (id("class:kindling"), id("class:napalm_rounds"), id("class:inferno"), id("class:sun_eater"));
        // Nothing held: only the entry is offered.
        assert!(p.eligible(entry, None, &[]));
        assert!(!p.eligible(t1, None, &[]) && !p.eligible(t2, None, &[]) && !p.eligible(cap, None, &[]));
        // In the class: tier 1 opens; the entry isn't offered again.
        let mut held = vec![entry];
        assert!(!p.eligible(entry, None, &held) && p.eligible(t1, None, &held) && !p.eligible(t2, None, &held));
        // Three class cards open tier 2; five open the capstone, once.
        held.extend([t1, t1]);
        assert!(p.eligible(t2, None, &held) && !p.eligible(cap, None, &held));
        held.extend([t2, t1]);
        assert!(p.eligible(cap, None, &held));
        held.push(cap);
        assert!(!p.eligible(cap, None, &held), "unique");
        // Universal cards don't count; a second class is fine, a third is not.
        let (medic, juggernaut) = (id("class:field_medic"), id("class:iron_hide"));
        assert!(p.eligible(medic, None, &held));
        held.push(medic);
        assert!(!p.eligible(juggernaut, None, &held), "at most {MAX_CLASSES} classes");
        assert!(p.eligible(id("class:vital_signs"), None, &held));
        // Every class has exactly one entry, 15 cards and two unique capstones.
        for cl in CardClass::ALL {
            let cards: Vec<&Card> = p.cards.iter().filter(|c| c.class == Some(cl)).collect();
            assert_eq!(cards.len(), 15, "{cl:?}");
            assert_eq!(cards.iter().filter(|c| c.class_entry).count(), 1, "{cl:?}");
            assert_eq!(cards.iter().filter(|c| c.unique && c.requires() == 5).count(), 2, "{cl:?}");
            assert!(cards.iter().all(|c| c.id.starts_with("class:") && c.category.is_some()));
        }
        // Names are unique across the whole built-in pool (ids already must be).
        let mut names: Vec<String> = p.cards.iter().map(|c| c.name.to_lowercase()).collect();
        names.sort();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "two built-in cards share a name");
        // Validation.
        assert!(parse_cards(r#"(cards: [(id: "a:x", name: "X", class_entry: true)])"#).is_err());
        assert!(parse_cards(r#"(cards: [(id: "a:x", name: "X", requires: 2)])"#).is_err());
        assert!(parse_cards(r#"(cards: [(id: "a:x", name: "X", class: Medic, requires: 0)])"#).is_err());
        assert!(parse_cards(r#"(cards: [(id: "a:x", name: "X", class: Medic, class_entry: true, requires: 2)])"#).is_err());
        assert!(
            parse_cards(r#"(cards: [(id: "a:x", name: "X", class: Some(Medic), requires: Some(2))])"#).is_ok(),
            "explicit Some still parses"
        );
    }

    #[test]
    fn filter_gates_eligibility() {
        use crate::card_filter::CardFilter;
        let mut p = CardPool::builtin();
        let n = p.len();
        let berserk = p.index_of("core:berserker").unwrap();
        let dash = p.index_of("ability:phase_dash").unwrap();
        assert!(p.eligible(berserk, None, &[]) && p.eligible(dash, None, &[]));
        let mut f = CardFilter::default();
        f.set_card("core:berserker", false);
        f.set_group(crate::card_filter::CardGroup::Universal, false);
        p.set_filter(f.clone());
        assert!(!p.eligible(berserk, None, &[]) && !p.eligible(dash, None, &[]));
        let universal = p.cards.iter().filter(|c| c.class.is_none()).count();
        assert_eq!(p.enabled_count(), n - universal);
        // Adding cards re-resolves the filter against the new indices.
        p.extend(
            parse_cards(r#"(cards: [(id: "aaa:first", name: "First", category: Offense, class: Medic, class_entry: true)])"#).unwrap(),
        )
        .unwrap();
        assert!(!p.eligible(p.index_of("core:berserker").unwrap(), None, &[]));
        assert!(p.eligible(p.index_of("aaa:first").unwrap(), None, &[]));
        p.set_filter(CardFilter::default());
        assert_eq!(p.enabled_count(), p.len());
    }

    #[test]
    fn recoil_validates() {
        assert!(parse_cards(r#"(cards: [(id: "x:y", name: "Y", triggers: [(on: Fire, actions: [Recoil(speed: -1.0)])])])"#).is_err());
        let c = &parse_cards(r#"(cards: [(id: "x:y", name: "Y", triggers: [(on: Fire, actions: [Recoil(speed: 9.0)])])])"#).unwrap()[0];
        assert_eq!(c.lines()[0].0, "On fire: recoil 9 m/s");
    }

    #[test]
    fn card_text_polarity() {
        let c: Card = ron::from_str(r#"(id: "a:b", name: "B", stats: [Mul(Damage, 1.5), Add(ReloadTime, 0.5), Mul(MaxHp, 0.5)])"#).unwrap();
        let l = c.lines();
        assert_eq!(l[0], ("+50% Damage".to_string(), 1));
        assert_eq!(l[1].1, -1);
        assert_eq!(l[2].1, -1);
    }
}
