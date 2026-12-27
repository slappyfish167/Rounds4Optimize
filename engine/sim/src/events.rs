//! Bounded event queues.
//!
//! * [`EventQueue`]: gameplay events (Hit, Bounce, Kill, ...). Card triggers
//!   (M4) will consume these iteratively with a depth counter, never via
//!   recursion. Capacity is fixed; overflow is counted, never allocated.
//! * [`VisualEvent`]s: one-way sim -> VFX stream. Purely cosmetic; the
//!   renderer drains them. Dropping them can never affect gameplay.

use glam::Vec2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EventKind {
    Fire,
    Hit,
    Bounce,
    Kill,
    Block,
    Expire,
    Ability,
    Parry,
    Guard,
    RoundStart,
    Hurt,
    Reload,
    Jump,
    /// Once a second per living player with a pulse card (`source` = pulse number this round).
    Pulse,
    Still,
    Empty,
}

#[derive(Clone, Copy, Debug)]
pub struct SimEvent {
    pub kind: EventKind,
    /// Effect generation (0 = caused directly by a player action).
    pub depth: u8,
    /// Usually the projectile id or player index.
    pub source: u32,
    /// Usually the target player index (u32::MAX if none).
    pub target: u32,
    pub pos: Vec2,
    /// Damage for Hit/Bounce/Expire/Fire, overkill for Kill.
    pub value: f32,
    /// Player whose card triggers react to this event (projectile owner, or the
    /// blocker for Block). `u8::MAX` = nobody.
    pub actor: u8,
    /// Archetype of the projectile involved (`u16::MAX` = none).
    pub arch: u16,
    /// Velocity of the projectile involved (direction + speed), or aim.
    pub dir: Vec2,
}

impl SimEvent {
    /// Bit matching `cards::On::bit` (the enums share their order).
    #[inline]
    pub const fn bit(&self) -> u16 {
        1 << self.kind as u16
    }
}

pub struct EventQueue {
    events: Vec<SimEvent>,
    cap: usize,
    pub overflow: u64,
}

impl EventQueue {
    pub fn with_capacity(cap: usize) -> Self {
        Self { events: Vec::with_capacity(cap), cap, overflow: 0 }
    }

    #[inline]
    pub fn push(&mut self, e: SimEvent) -> bool {
        if self.events.len() < self.cap {
            self.events.push(e);
            true
        } else {
            self.overflow += 1;
            false
        }
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn as_slice(&self) -> &[SimEvent] {
        &self.events
    }

    #[inline]
    pub fn get(&self, i: usize) -> SimEvent {
        self.events[i]
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VisualKind {
    Muzzle,
    /// Projectile hit map geometry.
    Impact,
    /// Projectile hit a player.
    Hit,
    Block,
    Kill,
    Land,
    Jump,
    /// Projectile ran out of bounces / lifetime.
    Fizzle,
    /// Card explosion: `magnitude` = radius (m).
    Explode,
    /// Card zap from `pos` along `dir` (dir length = distance).
    Zap,
    /// Heal on a player.
    Heal,
    /// Status applied: `magnitude` 0 = slow, 1 = burn, 2 = freeze.
    Status,
    /// Projectile parried (reflected) by `owner`.
    Parry,
    /// Phase Dash start (`dir` = dash direction).
    Dash,
    /// Gravity / Nullify pulse: `magnitude` = radius.
    Pulse,
    /// Deployable placed (decoy, turret, anchor, field).
    Deploy,
    /// Deployable or prop destroyed.
    Shatter,
    /// Phase Anchor rewind (`pos` = anchor, `dir` = from where).
    Rewind,
    /// Mod effect: `VisualEvent::effect` holds `name_hash("modid:effect")`.
    Custom,
}

#[derive(Clone, Copy, Debug)]
pub struct VisualEvent {
    pub kind: VisualKind,
    /// Owner/player colour index.
    pub owner: u8,
    pub pos: Vec2,
    pub dir: Vec2,
    pub magnitude: f32,
    /// Sim tick + sequence; lets the renderer dedupe re-simulated rollback ticks (M6).
    pub id: u64,
    /// Effect name hash for `VisualKind::Custom` (0 otherwise).
    pub effect: u32,
}

pub struct VisualQueue {
    events: Vec<VisualEvent>,
    cap: usize,
    /// Sequence within `seq_tick`: restarts every tick so re-simulating a tick
    /// after a rollback produces the same ids.
    seq: u64,
    seq_tick: u64,
    pub dropped: u64,
}

/// Event id: tick, per-tick sequence and a hash of what happened. A re-simulated
/// tick that produces the same event gets the same id (so VFX dedupe skips it);
/// if the rollback changed the outcome, the id differs and the new effect plays.
fn event_id(tick: u64, seq: u64, kind: VisualKind, owner: u8, pos: Vec2) -> u64 {
    let q = |v: f32| (v * 8.0).round() as i32 as u32 as u64;
    let mut h = (kind as u64) << 8 | owner as u64;
    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ q(pos.x);
    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ q(pos.y).rotate_left(17);
    h ^= h >> 29;
    (tick << 24) | ((seq & 0xFFF) << 12) | (h & 0xFFF)
}

impl VisualQueue {
    pub fn with_capacity(cap: usize) -> Self {
        Self { events: Vec::with_capacity(cap), cap, seq: 0, seq_tick: 0, dropped: 0 }
    }

    #[inline]
    pub fn push(&mut self, tick: u64, kind: VisualKind, owner: u8, pos: Vec2, dir: Vec2, magnitude: f32) {
        if tick != self.seq_tick {
            self.seq_tick = tick;
            self.seq = 0;
        }
        self.seq += 1;
        if self.events.len() < self.cap {
            self.events.push(VisualEvent { kind, owner, pos, dir, magnitude, id: event_id(tick, self.seq, kind, owner, pos), effect: 0 });
        } else {
            self.dropped += 1;
        }
    }

    /// Push a mod effect by name hash.
    #[allow(clippy::too_many_arguments)]
    pub fn push_custom(&mut self, tick: u64, effect: u32, owner: u8, pos: Vec2, dir: Vec2, magnitude: f32) {
        self.push(tick, VisualKind::Custom, owner, pos, dir, magnitude);
        if let Some(e) = self.events.last_mut()
            && e.kind == VisualKind::Custom
            && e.effect == 0
        {
            e.effect = effect;
        }
    }

    pub fn as_slice(&self) -> &[VisualEvent] {
        &self.events
    }

    /// Called by the consumer (renderer) after it has read the events.
    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}
