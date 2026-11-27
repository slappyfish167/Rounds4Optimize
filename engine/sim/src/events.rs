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
    pub value: f32,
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
}

pub struct VisualQueue {
    events: Vec<VisualEvent>,
    cap: usize,
    seq: u64,
    pub dropped: u64,
}

impl VisualQueue {
    pub fn with_capacity(cap: usize) -> Self {
        Self { events: Vec::with_capacity(cap), cap, seq: 0, dropped: 0 }
    }

    #[inline]
    pub fn push(&mut self, tick: u64, kind: VisualKind, owner: u8, pos: Vec2, dir: Vec2, magnitude: f32) {
        self.seq = self.seq.wrapping_add(1);
        if self.events.len() < self.cap {
            self.events.push(VisualEvent { kind, owner, pos, dir, magnitude, id: (tick << 24) ^ self.seq });
        } else {
            self.dropped += 1;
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
