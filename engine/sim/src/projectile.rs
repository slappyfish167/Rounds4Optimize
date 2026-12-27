//! Projectiles as pure data: a structure-of-arrays pool with fixed capacity.
//!
//! * No per-bullet allocation: every column is allocated once at startup.
//! * Behaviour lives in a shared [`ProjectileArchetype`] table (compiled from a
//!   player's card stack); each bullet only stores a 16-bit index into it.
//! * Integration, map/prop collision, effect fields and hit tests against
//!   players and deployables run in one parallel pass. Every projectile is
//!   independent there, so results don't depend on thread scheduling.

use glam::Vec2;
use rayon::prelude::*;
use ss_core::time::DT;

use crate::map::{MAX_SUBSTEP_TRAVEL, Map, Rect, push_circle_out};

/// Per-tick flags (column `flags`).
pub mod flag {
    pub const BOUNCED: u16 = 1;
    pub const DEAD: u16 = 2;
    /// Died by hitting a wall with no bounces left.
    pub const FIZZLED: u16 = 4;
    pub const EXPIRED: u16 = 8;
    /// Touched a dynamic prop (crate/barrel) this tick.
    pub const PROP: u16 = 16;
    /// Erased by an enemy Nullify dome.
    pub const ERASED: u16 = 32;
    /// Bits 8..16: `1 + i` when the bullet hit target `i` (0 = no hit). A bullet hits at
    /// most one target per tick, so an index (not a bitmask) fits `MAX_TARGETS` <= 255.
    pub const HIT_SHIFT: u32 = 8;
    pub const HIT_MASK: u16 = 0xFF00;

    /// Flag bits for "hit target `ti`".
    #[inline]
    pub const fn hit(ti: usize) -> u16 {
        ((ti as u16 + 1) << HIT_SHIFT) & HIT_MASK
    }

    /// The target index a flag word names, if it records a hit.
    #[inline]
    pub const fn hit_target(f: u16) -> Option<usize> {
        let v = (f & HIT_MASK) >> HIT_SHIFT;
        if v == 0 { None } else { Some(v as usize - 1) }
    }
}

/// Shared behaviour/visual description for a family of projectiles.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectileArchetype {
    pub name: &'static str,
    pub speed: f32,
    pub radius: f32,
    pub damage: f32,
    /// Multiplier on world gravity.
    pub gravity: f32,
    /// Linear drag per second.
    pub drag: f32,
    /// Steering rate toward the nearest enemy (1/s). 0 = no homing.
    pub homing: f32,
    pub bounces: u16,
    pub lifetime: f32,
    /// Velocity kept along the normal on bounce (1 = perfectly elastic).
    pub restitution: f32,
    /// Speed multiplier applied on every bounce (Ricochet Arena law).
    pub bounce_speed: f32,
    pub knockback: f32,
    // --- visual traits (cosmetic, read by the renderer) ---
    /// Seconds of travel shown as a trail.
    pub trail: f32,
    /// Glow multiplier (HDR intensity).
    pub glow: f32,
    /// Mod bullet-shader style (`name_hash("modid:style")`, 0 = built-in look).
    pub style: u32,
    /// Targets a bullet passes through before it stops.
    pub pierce: u8,
    /// Fraction of base size and damage gained per second of flight (0 = none).
    pub growth: f32,
    /// Fraction of damage gained per bounce (applied by the world).
    pub bounce_damage: f32,
    /// Bounces turn toward the nearest opponent in sight (applied by the world).
    pub bounce_seek: bool,
    /// Metres of wall a bullet can pass through (0 = none).
    pub drill: f32,
    /// Turn rate toward the owner's aim (1/s, 0 = none).
    pub steer: f32,
    /// Slides along floors instead of bouncing.
    pub skim: bool,
}

/// Largest size/damage factor [`ProjectileArchetype::growth`] can reach.
pub const GROWTH_MAX: f32 = 3.0;

impl ProjectileArchetype {
    /// Size/damage factor of a growing bullet with `life` seconds left (1 when not growing).
    #[inline]
    pub fn growth_factor(&self, life: f32) -> f32 {
        if self.growth <= 0.0 { 1.0 } else { (1.0 + self.growth * (self.lifetime - life).max(0.0)).min(GROWTH_MAX) }
    }
}

/// Column `pierce`: low byte = pierces left, high byte = 1 + the target last pierced
/// (0 = none), so a bullet doesn't hit the body it is still passing through again.
pub mod pierce {
    #[inline]
    pub const fn left(v: u16) -> u8 {
        v as u8
    }
    #[inline]
    pub const fn last(v: u16) -> u8 {
        (v >> 8) as u8
    }
    #[inline]
    pub const fn pack(left: u8, last: u8) -> u16 {
        left as u16 | (last as u16) << 8
    }
}

impl ProjectileArchetype {
    pub fn basic() -> Self {
        Self {
            name: "basic",
            speed: 24.0,
            radius: 0.14,
            damage: 34.0,
            gravity: 0.35,
            drag: 0.0,
            homing: 0.0,
            bounces: 1,
            lifetime: 3.0,
            restitution: 0.9,
            bounce_speed: 1.0,
            knockback: 10.0,
            trail: 0.06,
            glow: 1.0,
            style: 0,
            pierce: 0,
            growth: 0.0,
            bounce_damage: 0.0,
            bounce_seek: false,
            drill: 0.0,
            steer: 0.0,
            skim: false,
        }
    }

    /// The stress-test archetype: bounce + homing.
    pub fn chaos() -> Self {
        Self {
            name: "chaos",
            speed: 22.0,
            radius: 0.08,
            damage: 1.0,
            gravity: 0.15,
            drag: 0.0,
            homing: 0.9,
            bounces: 24,
            lifetime: 8.0,
            restitution: 1.0,
            bounce_speed: 1.0,
            knockback: 0.2,
            trail: 0.05,
            glow: 0.8,
            style: 0,
            pierce: 0,
            growth: 0.0,
            bounce_damage: 0.0,
            bounce_seek: false,
            drill: 0.0,
            steer: 0.0,
            skim: false,
        }
    }

    /// Mini-turret harassment shots: small, quick, weak, no card triggers.
    pub fn turret() -> Self {
        Self {
            name: "turret",
            speed: 34.0,
            radius: 0.09,
            damage: 6.0,
            gravity: 0.1,
            drag: 0.0,
            homing: 0.0,
            bounces: 0,
            lifetime: 1.6,
            restitution: 0.9,
            bounce_speed: 1.0,
            knockback: 1.5,
            trail: 0.04,
            glow: 0.9,
            style: 0,
            pierce: 0,
            growth: 0.0,
            bounce_damage: 0.0,
            bounce_seek: false,
            drill: 0.0,
            steer: 0.0,
            skim: false,
        }
    }
}

/// Packed per-projectile metadata: archetype (16) | owner (8) | depth (8).
#[inline]
pub const fn pack_meta(arch: u16, owner: u8, depth: u8) -> u32 {
    arch as u32 | (owner as u32) << 16 | (depth as u32) << 24
}
#[inline]
pub const fn meta_arch(m: u32) -> u16 {
    m as u16
}
#[inline]
pub const fn meta_owner(m: u32) -> u8 {
    (m >> 16) as u8
}
#[inline]
pub const fn meta_depth(m: u32) -> u8 {
    (m >> 24) as u8
}

/// Something bullets can hit: players first, then deployables (decoys, turrets).
/// Its index in the slice is the hit-bit index.
#[derive(Clone, Copy, Debug, Default)]
pub struct Target {
    pub pos: Vec2,
    pub owner: u8,
    /// The owner's team (free-for-all: the owner itself).
    pub team: u8,
    /// False for dead or intangible (dashing) targets.
    pub alive: bool,
    pub radius: f32,
    /// Invisible (cloaked): still hittable, but homing bullets don't steer at it.
    pub hidden: bool,
}

/// Effect fields that act on bullets inside them (owner's own bullets are unaffected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// Gravity Pulse: curve nearby bullets inward.
    Attract,
    /// Nullify dome: erase enemy bullets inside.
    Erase,
    /// Afterimage: slow enemy bullets passing through.
    SlowBullets,
    /// Ghost ping: slow enemy players inside (no effect on bullets).
    SlowPlayers,
    /// Hurt enemy players inside, `strength` damage per second (no effect on bullets).
    Harm,
    /// Heal the owner's side inside, `strength` HP per second (no effect on bullets).
    Mend,
}

impl FieldKind {
    /// Does this field act on bullets at all?
    #[inline]
    pub const fn on_bullets(self) -> bool {
        matches!(self, FieldKind::Attract | FieldKind::Erase | FieldKind::SlowBullets)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub kind: FieldKind,
    pub owner: u8,
    pub pos: Vec2,
    pub radius: f32,
    pub strength: f32,
    /// Seconds remaining.
    pub timer: f32,
    /// Seconds at creation (for visuals).
    pub duration: f32,
    /// Moves with its owner (and ends when they die).
    pub follow: bool,
}

/// Player body radius used for bullet hits.
pub const HIT_RADIUS: f32 = 0.5;
/// A bullet closer than this and heading at a player counts as a "threat" (bot blocking).
pub const THREAT_RADIUS: f32 = 2.0;
/// Homing steering runs every `HOMING_PERIOD` ticks per bullet (staggered by index), at a
/// proportionally higher rate. At 120 Hz this is imperceptible and halves the cost.
pub const HOMING_PERIOD: u32 = 2;
/// Players plus deployables.
pub const MAX_TARGETS: usize = crate::MAX_PLAYERS + crate::entities::MAX_DEPLOYABLES;
const _: () = assert!(MAX_TARGETS < 255, "target index + 1 must fit the hit flag byte");
/// Owner slots for per-owner enemy lists: one per player plus a shared slot for every
/// non-player owner (hazards, the stress emitter beyond the roster), which treats
/// every target as an enemy.
pub const MAX_OWNERS: usize = crate::MAX_PLAYERS + 1;
/// Fields the per-owner field lists can index (`World` caps fields at `MAX_FIELDS`).
const MAX_FIELD_REFS: usize = crate::entities::MAX_FIELDS;
/// Owner slot of a bullet owner id.
#[inline]
pub const fn owner_slot(owner: u8) -> usize {
    let o = owner as usize;
    if o < crate::MAX_PLAYERS { o } else { crate::MAX_PLAYERS }
}
/// Hard speed cap (keeps Ricochet Arena stacks finite and sub-stepping bounded).
pub const MAX_SPEED: f32 = 200.0;
const CHUNK: usize = 2048;

/// Everything integration reads from the world.
pub struct StepWorld<'a> {
    pub archetypes: &'a [ProjectileArchetype],
    pub map: &'a Map,
    pub targets: &'a [Target],
    /// Team of each bullet owner id (ids past the roster get a team of their own).
    pub owner_team: [u8; MAX_OWNERS],
    /// Aim of each bullet owner (steered bullets; zero = nobody to steer them).
    pub owner_aim: [Vec2; MAX_OWNERS],
    /// Friendly fire for bullets: teammates are hit (never homed on).
    pub friendly_fire: bool,
    pub fields: &'a [Field],
    pub props: &'a [Rect],
    pub gravity: f32,
    pub tick: u32,
}

pub struct ProjectilePool {
    cap: usize,
    next_id: u32,
    // hot
    pub pos: Vec<Vec2>,
    pub vel: Vec<Vec2>,
    pub prev: Vec<Vec2>,
    pub anchor: Vec<Vec2>,
    // warm
    pub radius: Vec<f32>,
    pub damage: Vec<f32>,
    pub life: Vec<f32>,
    pub bounces: Vec<u16>,
    pub merged: Vec<u16>,
    pub flags: Vec<u16>,
    /// See [`pierce`].
    pub pierce: Vec<u16>,
    // cold
    pub meta: Vec<u32>,
    pub id: Vec<u32>,
    /// Per-chunk threat counters, preallocated so integrate never allocates.
    chunk_threats: Vec<[u32; MAX_TARGETS]>,
    /// Scratch for `remove_flagged` (preallocated to capacity).
    tail: Vec<u32>,
}

macro_rules! for_each_column {
    ($self:ident, $m:ident $(, $arg:expr)*) => {{
        $self.pos.$m($($arg),*);
        $self.vel.$m($($arg),*);
        $self.prev.$m($($arg),*);
        $self.anchor.$m($($arg),*);
        $self.radius.$m($($arg),*);
        $self.damage.$m($($arg),*);
        $self.life.$m($($arg),*);
        $self.bounces.$m($($arg),*);
        $self.merged.$m($($arg),*);
        $self.flags.$m($($arg),*);
        $self.pierce.$m($($arg),*);
        $self.meta.$m($($arg),*);
        $self.id.$m($($arg),*);
    }};
}

impl ProjectilePool {
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            cap,
            next_id: 1,
            pos: Vec::with_capacity(cap),
            vel: Vec::with_capacity(cap),
            prev: Vec::with_capacity(cap),
            anchor: Vec::with_capacity(cap),
            radius: Vec::with_capacity(cap),
            damage: Vec::with_capacity(cap),
            life: Vec::with_capacity(cap),
            bounces: Vec::with_capacity(cap),
            merged: Vec::with_capacity(cap),
            flags: Vec::with_capacity(cap),
            pierce: Vec::with_capacity(cap),
            meta: Vec::with_capacity(cap),
            id: Vec::with_capacity(cap),
            chunk_threats: Vec::with_capacity(cap / CHUNK + 2),
            tail: Vec::with_capacity(cap),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.pos.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.cap
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        self.len() >= self.cap
    }

    /// Spawn a projectile. Returns `false` (and spawns nothing) if the pool is
    /// full; the caller applies degradation. Never reallocates.
    #[inline]
    pub fn spawn(&mut self, a: &ProjectileArchetype, arch: u16, owner: u8, depth: u8, pos: Vec2, vel: Vec2) -> bool {
        if self.is_full() {
            return false;
        }
        self.pos.push(pos);
        self.vel.push(vel);
        self.prev.push(pos);
        self.anchor.push(pos);
        self.radius.push(a.radius);
        self.damage.push(a.damage);
        self.life.push(a.lifetime);
        self.bounces.push(a.bounces);
        self.merged.push(1);
        self.flags.push(0);
        self.pierce.push(a.pierce as u16);
        self.meta.push(pack_meta(arch, owner, depth));
        self.id.push(self.next_id);
        self.next_id = self.next_id.wrapping_add(1).max(1);
        true
    }

    pub fn clear(&mut self) {
        for_each_column!(self, clear);
    }

    /// An empty pool used as a rollback snapshot target (grows to what it stores).
    pub fn snapshot_target() -> Self {
        Self::with_capacity(0)
    }

    /// Copy all live projectiles (and the id counter) from `o`, reusing this
    /// pool's buffers. No allocation once the buffers have grown to the working size.
    pub fn copy_state_from(&mut self, o: &ProjectilePool) {
        self.next_id = o.next_id;
        for_each_column!(self, clear);
        self.pos.extend_from_slice(&o.pos);
        self.vel.extend_from_slice(&o.vel);
        self.prev.extend_from_slice(&o.prev);
        self.anchor.extend_from_slice(&o.anchor);
        self.radius.extend_from_slice(&o.radius);
        self.damage.extend_from_slice(&o.damage);
        self.life.extend_from_slice(&o.life);
        self.bounces.extend_from_slice(&o.bounces);
        self.merged.extend_from_slice(&o.merged);
        self.flags.extend_from_slice(&o.flags);
        self.pierce.extend_from_slice(&o.pierce);
        self.meta.extend_from_slice(&o.meta);
        self.id.extend_from_slice(&o.id);
    }

    /// Remove index `i` by swapping in the last element. O(1), deterministic.
    #[inline]
    pub fn swap_remove(&mut self, i: usize) {
        for_each_column!(self, swap_remove, i);
    }

    /// Remove every bullet with `gone[i] != 0`; returns how many were removed.
    ///
    /// Leaves exactly the pool a descending `swap_remove` loop would (same order, so
    /// checksums are unchanged), but without touching every column per removal: the
    /// swaps are replayed on an index array for the tail (positions >= the new
    /// length), then only the holes below the new length copy a column set, and the
    /// columns are truncated.
    pub fn remove_flagged(&mut self, gone: &[u8]) -> u32 {
        let n = self.len();
        debug_assert_eq!(gone.len(), n);
        let removed = gone.iter().filter(|&&g| g != 0).count();
        let new_len = n - removed;
        // tail[p - new_len] = original index of the bullet now at position p.
        self.tail.clear();
        self.tail.extend(new_len as u32..n as u32); // within capacity: no allocation
        let mut len = n;
        for i in (0..n).rev() {
            if gone[i] == 0 {
                continue;
            }
            if i >= new_len {
                if i != len - 1 {
                    self.tail[i - new_len] = self.tail[len - 1 - new_len];
                }
            } else {
                // A hole below the final length: it takes whatever is last right now.
                let src = self.tail[len - 1 - new_len] as usize;
                self.pos[i] = self.pos[src];
                self.vel[i] = self.vel[src];
                self.prev[i] = self.prev[src];
                self.anchor[i] = self.anchor[src];
                self.radius[i] = self.radius[src];
                self.damage[i] = self.damage[src];
                self.life[i] = self.life[src];
                self.bounces[i] = self.bounces[src];
                self.merged[i] = self.merged[src];
                self.flags[i] = self.flags[src];
                self.pierce[i] = self.pierce[src];
                self.meta[i] = self.meta[src];
                self.id[i] = self.id[src];
            }
            len -= 1;
        }
        debug_assert_eq!(len, new_len);
        for_each_column!(self, truncate, new_len);
        removed as u32
    }

    /// Integrate motion, steer homing bullets, apply effect fields, collide/bounce
    /// against the map and props, and test against targets: one parallel pass.
    ///
    /// Also records `prev` (render interpolation) and rewrites `flags`.
    /// Returns, per target, how many enemy bullets are within `THREAT_RADIUS`
    /// and heading toward it (integer counts: deterministic under any schedule).
    pub fn integrate(&mut self, w: &StepWorld) -> [u32; MAX_TARGETS] {
        let n = self.len();
        let targets = &w.targets[..w.targets.len().min(MAX_TARGETS)];
        // Per owner: living enemy target indices, ascending (homing), and the targets
        // its bullets can hit (enemies, plus teammates under friendly fire). Built once
        // per tick so the per-bullet loops need no `alive` / `owner` / team branches.
        // Free-for-all: every team is its owner, so both lists are "everyone else".
        let mut enemy_idx = [[0u8; MAX_TARGETS]; MAX_OWNERS];
        let mut enemy_n = [0u8; MAX_OWNERS];
        let mut hit_idx = [[0u8; MAX_TARGETS]; MAX_OWNERS];
        let mut hit_n = [0u8; MAX_OWNERS];
        for o in 0..MAX_OWNERS {
            for (ti, t) in targets.iter().enumerate() {
                if !t.alive || owner_slot(t.owner) == o {
                    continue;
                }
                let enemy = t.team != w.owner_team[o];
                if enemy && !t.hidden {
                    enemy_idx[o][enemy_n[o] as usize] = ti as u8;
                    enemy_n[o] += 1;
                }
                if enemy || w.friendly_fire {
                    hit_idx[o][hit_n[o] as usize] = ti as u8;
                    hit_n[o] += 1;
                }
            }
        }
        // Per owner: the fields (in storage order) that can act on its bullets. Fields
        // never act on their own team's bullets, and SlowPlayers fields never act on
        // bullets at all (ghost pings pile up in big matches). Order is kept, so the
        // per-bullet loop applies the same fields in the same order as before.
        let fields = &w.fields[..w.fields.len().min(MAX_FIELD_REFS)];
        debug_assert_eq!(fields.len(), w.fields.len(), "more fields than MAX_FIELD_REFS");
        let mut field_idx = [[0u8; MAX_FIELD_REFS]; MAX_OWNERS];
        let mut field_n = [0u8; MAX_OWNERS];
        for o in 0..MAX_OWNERS {
            let team = w.owner_team[o];
            for (fi, fl) in fields.iter().enumerate() {
                let own = o < crate::MAX_PLAYERS && fl.owner as usize == o;
                if !fl.kind.on_bullets() || own || w.owner_team[owner_slot(fl.owner)] == team {
                    continue;
                }
                field_idx[o][field_n[o] as usize] = fi as u8;
                field_n[o] += 1;
            }
        }
        let ctx = StepCtx {
            archetypes: w.archetypes,
            map: w.map,
            targets,
            fields,
            field_idx,
            field_n,
            props: w.props,
            enemy_idx,
            enemy_n,
            hit_idx,
            hit_n,
            owner_aim: w.owner_aim,
            gravity: w.gravity,
            bounds: w.map.size,
            tick: w.tick,
        };
        let nchunks = n.div_ceil(CHUNK);
        self.chunk_threats.clear();
        self.chunk_threats.resize(nchunks, [0; MAX_TARGETS]); // within capacity: no allocation
        if nchunks <= 2 {
            for (c, th) in self.chunk_threats.iter_mut().enumerate() {
                let r = c * CHUNK..((c + 1) * CHUNK).min(n);
                *th = step_slice(
                    &ctx,
                    r.start,
                    &mut self.pos[r.clone()],
                    &mut self.prev[r.clone()],
                    &mut self.vel[r.clone()],
                    &mut self.anchor[r.clone()],
                    &mut self.life[r.clone()],
                    &mut self.bounces[r.clone()],
                    &mut self.flags[r.clone()],
                    &mut self.radius[r.clone()],
                    &mut self.pierce[r.clone()],
                    &self.meta[r],
                );
            }
        } else {
            self.pos
                .par_chunks_mut(CHUNK)
                .zip(self.prev.par_chunks_mut(CHUNK))
                .zip(self.vel.par_chunks_mut(CHUNK))
                .zip(self.anchor.par_chunks_mut(CHUNK))
                .zip(self.life.par_chunks_mut(CHUNK))
                .zip(self.bounces.par_chunks_mut(CHUNK))
                .zip(self.flags.par_chunks_mut(CHUNK))
                .zip(self.radius.par_chunks_mut(CHUNK))
                .zip(self.pierce.par_chunks_mut(CHUNK))
                .zip(self.meta.par_chunks(CHUNK))
                .zip(self.chunk_threats.par_iter_mut())
                .enumerate()
                .for_each(|(c, ((((((((((p, pr), v), a), l), b), f), r), pc), m), th))| {
                    ss_core::zone!("sim: integrate chunk");
                    *th = step_slice(&ctx, c * CHUNK, p, pr, v, a, l, b, f, r, pc, m);
                });
        }
        // Fixed-order reduction of integer counts.
        let mut total = [0u32; MAX_TARGETS];
        for th in &self.chunk_threats {
            for k in 0..MAX_TARGETS {
                total[k] += th[k];
            }
        }
        total
    }
}

struct StepCtx<'a> {
    archetypes: &'a [ProjectileArchetype],
    map: &'a Map,
    targets: &'a [Target],
    fields: &'a [Field],
    field_idx: [[u8; MAX_FIELD_REFS]; MAX_OWNERS],
    field_n: [u8; MAX_OWNERS],
    props: &'a [Rect],
    enemy_idx: [[u8; MAX_TARGETS]; MAX_OWNERS],
    enemy_n: [u8; MAX_OWNERS],
    hit_idx: [[u8; MAX_TARGETS]; MAX_OWNERS],
    hit_n: [u8; MAX_OWNERS],
    owner_aim: [Vec2; MAX_OWNERS],
    gravity: f32,
    bounds: Vec2,
    tick: u32,
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn step_slice(
    ctx: &StepCtx,
    base: usize,
    pos: &mut [Vec2],
    prev: &mut [Vec2],
    vel: &mut [Vec2],
    anchor: &mut [Vec2],
    life: &mut [f32],
    bounces: &mut [u16],
    flags: &mut [u16],
    radius: &mut [f32],
    pierce: &mut [u16],
    meta: &[u32],
) -> [u32; MAX_TARGETS] {
    // Equal-length reslices let LLVM drop the per-element bounds checks below.
    let n = pos.len();
    let (prev, vel, anchor, life, bounces, flags, radius, pierce, meta) = (
        &mut prev[..n],
        &mut vel[..n],
        &mut anchor[..n],
        &mut life[..n],
        &mut bounces[..n],
        &mut flags[..n],
        &mut radius[..n],
        &mut pierce[..n],
        &meta[..n],
    );
    let dt = DT;
    let sub_limit2 = MAX_SUBSTEP_TRAVEL * MAX_SUBSTEP_TRAVEL;
    let mut threats = [0u32; MAX_TARGETS];
    for i in 0..n {
        let m = meta[i];
        let a = &ctx.archetypes[meta_arch(m) as usize];
        let mut p = pos[i];
        prev[i] = p;
        let mut v = vel[i];
        let mut r = radius[i];
        let mut f = 0u16;

        let l = life[i] - dt;
        life[i] = l;
        if l <= 0.0 {
            flags[i] = flag::DEAD | flag::EXPIRED;
            continue;
        }
        if a.growth > 0.0 {
            // Grow by the factor gained this tick (keeps charge-shot / merge sizes).
            let (g0, g1) = (a.growth_factor(l + dt), a.growth_factor(l));
            if g1 > g0 {
                r = (r * (g1 / g0)).min(crate::cards::SIZE_MAX);
                radius[i] = r;
            }
        }

        // Forces.
        v.y -= ctx.gravity * a.gravity * dt;
        if a.drag > 0.0 {
            v *= 1.0 - a.drag * dt;
        }
        let owner = meta_owner(m);
        let o = owner_slot(owner);
        let enemies = &ctx.enemy_idx[o][..ctx.enemy_n[o] as usize];
        let hittable = &ctx.hit_idx[o][..ctx.hit_n[o] as usize];
        if a.homing > 0.0 && ((base + i) as u32).wrapping_add(ctx.tick).is_multiple_of(HOMING_PERIOD) {
            // Nearest living enemy by squared distance (no sqrt).
            let mut best = f32::INFINITY;
            let mut dv = Vec2::ZERO;
            for &ti in enemies {
                let d = ctx.targets[ti as usize].pos - p;
                let d2 = d.x * d.x + d.y * d.y;
                if d2 < best {
                    best = d2;
                    dv = d;
                }
            }
            if best.is_finite() && best > 1e-6 {
                // desired = dv * (speed / |dv|): one sqrt, one div.
                let s = ((v.x * v.x + v.y * v.y) / best).sqrt();
                let k = (a.homing * dt * HOMING_PERIOD as f32).min(1.0);
                v += (dv * s - v) * k;
            }
        }

        if a.steer > 0.0 && ctx.owner_aim[o] != Vec2::ZERO {
            // Turn toward the owner's aim, keeping the speed.
            let s2 = v.x * v.x + v.y * v.y;
            let s = s2.sqrt();
            let w = v + (ctx.owner_aim[o] * s - v) * (a.steer * dt).min(1.0);
            let w2 = w.x * w.x + w.y * w.y;
            if w2 > 1e-4 {
                v = w * (s2 / w2).sqrt();
            }
        }

        // Effect fields that act on this owner's bullets (other teams', see `integrate`).
        for &fi in &ctx.field_idx[o][..ctx.field_n[o] as usize] {
            let fl = &ctx.fields[fi as usize];
            // Non-player owners share one slot: their own fields still skip them.
            if fl.owner == owner {
                continue;
            }
            let d = fl.pos - p;
            let d2 = d.x * d.x + d.y * d.y;
            if d2 >= fl.radius * fl.radius {
                continue;
            }
            match fl.kind {
                FieldKind::Attract => {
                    if d2 > 1e-4 {
                        v += d * (fl.strength * dt / d2.sqrt());
                    }
                }
                FieldKind::Erase => f |= flag::DEAD | flag::ERASED,
                FieldKind::SlowBullets => v *= (1.0 - fl.strength * dt).max(0.0),
                FieldKind::SlowPlayers | FieldKind::Harm | FieldKind::Mend => {}
            }
        }
        if f & flag::ERASED != 0 {
            pos[i] = p;
            vel[i] = v;
            flags[i] = f;
            continue;
        }

        // Sub-stepped motion so bullets can't tunnel through MIN_THICKNESS walls.
        let travel2 = (v.x * v.x + v.y * v.y) * (dt * dt);
        let steps = if travel2 <= sub_limit2 { 1 } else { ((travel2.sqrt() / MAX_SUBSTEP_TRAVEL) as u32 + 1).min(16) };
        let sub = if steps == 1 { dt } else { dt / steps as f32 };
        let mut b = bounces[i];
        for _ in 0..steps {
            p += v * sub;
            let mut normal = if a.drill > 0.0 {
                // Tunnel: walls don't stop it, they use up its flight time (`drill` metres = all of it).
                if ctx.map.resolve_circle(&mut p.clone(), r).is_some() {
                    life[i] -= a.lifetime * (v.x * v.x + v.y * v.y).sqrt() * sub / a.drill;
                }
                None
            } else {
                ctx.map.resolve_circle(&mut p, r)
            };
            for pr in ctx.props {
                if let Some(nrm) = push_circle_out(pr, &mut p, r) {
                    normal = Some(nrm);
                    f |= flag::PROP;
                }
            }
            if let Some(nrm) = normal {
                let vn = v.x * nrm.x + v.y * nrm.y;
                if vn < 0.0 {
                    if a.skim && nrm.y > 0.7 {
                        v -= nrm * vn;
                        continue;
                    }
                    if b == 0 {
                        f |= flag::DEAD | flag::FIZZLED;
                        break;
                    }
                    b -= 1;
                    v -= nrm * ((1.0 + a.restitution) * vn);
                    if a.bounce_speed != 1.0 {
                        v *= a.bounce_speed;
                        let s2 = v.x * v.x + v.y * v.y;
                        if s2 > MAX_SPEED * MAX_SPEED {
                            v *= MAX_SPEED / s2.sqrt();
                        }
                    }
                    anchor[i] = p;
                    f |= flag::BOUNCED;
                }
            }
        }
        bounces[i] = b;

        if p.x < -1.0 || p.y < -1.0 || p.x > ctx.bounds.x + 1.0 || p.y > ctx.bounds.y + 1.0 {
            f |= flag::DEAD;
        }

        // Target hits and threat counting, fused here so no spatial structure is needed.
        // First matching target (ascending index: players before deployables) consumes it.
        if f & flag::DEAD == 0 {
            let pc = pierce[i];
            for &tiu in hittable {
                let ti = tiu as usize;
                let t = &ctx.targets[ti];
                let d = p - t.pos;
                let d2 = d.x * d.x + d.y * d.y;
                let rr = t.radius + r;
                if d2 < rr * rr {
                    if pc != 0 {
                        // Piercing: still inside the body it last went through? Not a new hit.
                        if pierce::last(pc) == tiu + 1 {
                            continue;
                        }
                        if pierce::left(pc) > 0 {
                            pierce[i] = pierce::pack(pierce::left(pc) - 1, tiu + 1);
                            f |= flag::hit(ti);
                            break;
                        }
                    }
                    f |= flag::DEAD | flag::hit(ti);
                    break;
                } else if d2 < THREAT_RADIUS * THREAT_RADIUS && d.x * v.x + d.y * v.y < 0.0 {
                    threats[ti] += 1;
                }
            }
        }
        pos[i] = p;
        vel[i] = v;
        flags[i] = f;
    }
    threats
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world<'a>(archs: &'a [ProjectileArchetype], map: &'a Map, targets: &'a [Target], fields: &'a [Field]) -> StepWorld<'a> {
        StepWorld {
            archetypes: archs,
            map,
            targets,
            owner_team: core::array::from_fn(|o| o as u8),
            owner_aim: [Vec2::ZERO; MAX_OWNERS],
            friendly_fire: false,
            fields,
            props: &[],
            gravity: 38.0,
            tick: 0,
        }
    }

    /// `remove_flagged` must leave exactly the pool a descending `swap_remove` loop does.
    #[test]
    fn remove_flagged_matches_descending_swap_remove() {
        let a = ProjectileArchetype::basic();
        let mut rng = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for trial in 0..400 {
            let n = (next() % 70) as usize;
            // Mix of densities, including none, all, and mostly-tail / mostly-head.
            let density = [0u64, 1, 5, 50, 95, 99, 100][trial % 7];
            let mut a_pool = ProjectilePool::with_capacity(80);
            for k in 0..n {
                a_pool.spawn(&a, (k % 5) as u16, (k % 3) as u8, 0, Vec2::new(k as f32, 1.0), Vec2::new(0.0, k as f32));
                a_pool.damage[k] = k as f32 + 0.5;
            }
            let gone: Vec<u8> = (0..n)
                .map(|i| {
                    let tail_bias = trial % 3 == 1 && i >= n / 2;
                    (next() % 100 < density || (tail_bias && next() % 100 < 90)) as u8
                })
                .collect();
            let mut b_pool = ProjectilePool::with_capacity(80);
            for k in 0..n {
                b_pool.spawn(&a, (k % 5) as u16, (k % 3) as u8, 0, Vec2::new(k as f32, 1.0), Vec2::new(0.0, k as f32));
                b_pool.damage[k] = k as f32 + 0.5;
            }
            for i in (0..n).rev() {
                if gone[i] != 0 {
                    b_pool.swap_remove(i);
                }
            }
            let removed = a_pool.remove_flagged(&gone);
            assert_eq!(removed as usize, gone.iter().filter(|&&g| g != 0).count());
            assert_eq!(a_pool.len(), b_pool.len(), "trial {trial}");
            assert_eq!(a_pool.pos, b_pool.pos, "trial {trial} pos");
            assert_eq!(a_pool.vel, b_pool.vel);
            assert_eq!(a_pool.damage, b_pool.damage);
            assert_eq!(a_pool.meta, b_pool.meta);
            assert_eq!(a_pool.id, b_pool.id);
            assert_eq!(a_pool.merged, b_pool.merged);
        }
    }

    #[test]
    fn meta_packing() {
        let m = pack_meta(513, 3, 7);
        assert_eq!(meta_arch(m), 513);
        assert_eq!(meta_owner(m), 3);
        assert_eq!(meta_depth(m), 7);
    }

    #[test]
    fn spawn_respects_capacity() {
        let a = ProjectileArchetype::basic();
        let mut p = ProjectilePool::with_capacity(4);
        for _ in 0..4 {
            assert!(p.spawn(&a, 0, 0, 0, Vec2::ZERO, Vec2::X));
        }
        assert!(!p.spawn(&a, 0, 0, 0, Vec2::ZERO, Vec2::X));
        assert_eq!(p.pos.capacity(), 4);
    }

    #[test]
    fn fast_bullet_never_tunnels() {
        // 300 m/s straight down at the 1 m floor, many offsets.
        let map = Map::foundry();
        let mut a = ProjectileArchetype::basic();
        a.gravity = 0.0;
        a.bounces = 0;
        let archs = [a.clone()];
        for k in 0..200 {
            let mut pool = ProjectilePool::with_capacity(1);
            let x = 2.0 + k as f32 * 0.17;
            pool.spawn(&a, 0, 0, 0, Vec2::new(x, 4.0 + (k as f32 * 0.013)), Vec2::new(0.0, -300.0));
            for _ in 0..10 {
                pool.integrate(&world(&archs, &map, &[], &[]));
                if pool.flags[0] & flag::DEAD != 0 {
                    break;
                }
            }
            assert!(pool.flags[0] & flag::FIZZLED != 0, "bullet {k} missed the floor");
            assert!(pool.pos[0].y >= 1.0, "bullet {k} tunnelled: {:?}", pool.pos[0]);
        }
    }

    #[test]
    fn bounce_reflects() {
        let map = Map::foundry();
        let mut a = ProjectileArchetype::basic();
        a.gravity = 0.0;
        a.bounces = 3;
        let archs = [a.clone()];
        let mut pool = ProjectilePool::with_capacity(1);
        pool.spawn(&a, 0, 0, 0, Vec2::new(10.0, 1.5), Vec2::new(0.0, -40.0));
        let mut bounced = false;
        for _ in 0..10 {
            pool.integrate(&world(&archs, &map, &[], &[]));
            bounced |= pool.flags[0] & flag::BOUNCED != 0;
        }
        assert!(bounced);
        assert!(pool.vel[0].y > 0.0);
        assert_eq!(pool.bounces[0], 2);
    }

    #[test]
    fn erase_field_kills_only_enemy_bullets() {
        let map = Map::foundry();
        let mut a = ProjectileArchetype::basic();
        a.gravity = 0.0;
        let archs = [a.clone()];
        let mut pool = ProjectilePool::with_capacity(2);
        pool.spawn(&a, 0, 1, 0, Vec2::new(20.0, 12.0), Vec2::X);
        pool.spawn(&a, 0, 0, 0, Vec2::new(20.0, 12.0), Vec2::X);
        let fields = [Field {
            kind: FieldKind::Erase,
            owner: 0,
            pos: Vec2::new(20.0, 12.0),
            radius: 2.0,
            strength: 0.0,
            timer: 1.0,
            duration: 1.0,
            follow: false,
        }];
        pool.integrate(&world(&archs, &map, &[], &fields));
        assert!(pool.flags[0] & flag::ERASED != 0, "enemy bullet erased");
        assert_eq!(pool.flags[1] & flag::DEAD, 0, "own bullet untouched");
    }

    /// The per-owner field lists keep the per-bullet rules: fields skip their own
    /// owner and team (non-player owners share one slot and one team), and ghost
    /// SlowPlayers fields never touch bullets.
    #[test]
    fn field_lists_follow_owner_and_team_rules() {
        let map = Map::foundry();
        let mut a = ProjectileArchetype::basic();
        a.gravity = 0.0;
        let archs = [a.clone()];
        let (at_a, at_b, at_c) = (Vec2::new(10.0, 12.0), Vec2::new(30.0, 12.0), Vec2::new(20.0, 15.0));
        let erase =
            |owner, pos| Field { kind: FieldKind::Erase, owner, pos, radius: 1.0, strength: 0.0, timer: 1.0, duration: 1.0, follow: false };
        let fields = [
            erase(0, at_a),
            erase(200, at_b),
            Field {
                kind: FieldKind::SlowPlayers,
                owner: 0,
                pos: at_c,
                radius: 3.0,
                strength: 0.9,
                timer: 1.0,
                duration: 1.0,
                follow: false,
            },
            Field {
                kind: FieldKind::SlowBullets,
                owner: 2,
                pos: at_c,
                radius: 3.0,
                strength: 0.5,
                timer: 1.0,
                duration: 1.0,
                follow: false,
            },
        ];
        // (owner, position, erased?)
        let cases = [
            (1u8, at_a, false), // teammate of the field owner
            (2, at_a, true),    // other team
            (200, at_a, true),  // non-player owner
            (0, at_a, false),   // the field owner itself
            (200, at_b, false), // own non-player field
            (201, at_b, false), // same non-player slot: same team
            (0, at_b, true),
            (0, at_c, false), // SlowPlayers (no effect) and SlowBullets (slows only)
            (1, at_c, false),
        ];
        let mut pool = ProjectilePool::with_capacity(cases.len());
        for &(owner, pos, _) in &cases {
            pool.spawn(&a, 0, owner, 0, pos, Vec2::X);
        }
        let mut w = world(&archs, &map, &[], &fields);
        // Players 0 and 1 are team 0, player 2 is team 1; ids past the roster keep their own.
        w.owner_team[1] = 0;
        w.owner_team[2] = 1;
        pool.integrate(&w);
        for (k, &(owner, pos, erased)) in cases.iter().enumerate() {
            assert_eq!(pool.flags[k] & flag::ERASED != 0, erased, "owner {owner} at {pos}");
        }
        // At C, team-0 bullets are slowed by player 2's SlowBullets field only.
        let mut alone = ProjectilePool::with_capacity(1);
        alone.spawn(&a, 0, 0, 0, at_c, Vec2::X);
        let only_slow = [fields[3]];
        alone.integrate(&{
            let mut w = world(&archs, &map, &[], &only_slow);
            w.owner_team[1] = 0;
            w.owner_team[2] = 1;
            w
        });
        assert_eq!(pool.vel[7], alone.vel[0], "SlowPlayers must not change bullets");
        assert!(pool.vel[7].x < 1.0, "enemy SlowBullets applies");
    }

    #[test]
    fn deployable_targets_take_hits() {
        let map = Map::foundry();
        let mut a = ProjectileArchetype::basic();
        a.gravity = 0.0;
        let archs = [a.clone()];
        let mut pool = ProjectilePool::with_capacity(1);
        pool.spawn(&a, 0, 1, 0, Vec2::new(18.0, 12.0), Vec2::new(40.0, 0.0));
        // target 5 = a deployable owned by player 0
        let mut targets = [Target::default(); 6];
        targets[5] = Target { pos: Vec2::new(18.4, 12.0), owner: 0, team: 0, alive: true, radius: 0.4, hidden: false };
        pool.integrate(&world(&archs, &map, &targets, &[]));
        assert_eq!(flag::hit_target(pool.flags[0]), Some(5));
    }

    /// Teams: homing steers at the nearest *enemy*, past a closer teammate; bullets
    /// pass through teammates unless friendly fire is on.
    #[test]
    fn homing_and_hits_respect_teams() {
        let map = Map::foundry();
        let mut a = ProjectileArchetype::basic();
        a.gravity = 0.0;
        a.homing = 30.0;
        let archs = [a.clone()];
        // Owner 0 (team 0) at x=20 heading +x; teammate (owner 2, team 0) just above,
        // enemy (owner 1, team 1) further away below.
        let targets = [
            Target { pos: Vec2::new(10.0, 2.0), owner: 0, team: 0, alive: true, radius: 0.5, hidden: false },
            Target { pos: Vec2::new(26.0, 6.0), owner: 1, team: 1, alive: true, radius: 0.5, hidden: false },
            Target { pos: Vec2::new(21.0, 12.6), owner: 2, team: 0, alive: true, radius: 0.5, hidden: false },
        ];
        let mut sw = world(&archs, &map, &targets, &[]);
        sw.owner_team = core::array::from_fn(|o| if o == 2 { 0 } else { o as u8 });
        let mut pool = ProjectilePool::with_capacity(1);
        pool.spawn(&a, 0, 0, 0, Vec2::new(20.0, 12.0), Vec2::new(20.0, 0.0));
        for _ in 0..4 {
            pool.integrate(&sw);
        }
        assert!(pool.vel[0].y < 0.0, "steers down toward the enemy, not up at the teammate: {:?}", pool.vel[0]);
        // A bullet straight through the teammate: no hit without friendly fire...
        let mut pool = ProjectilePool::with_capacity(1);
        let mut plain = a.clone();
        plain.homing = 0.0;
        let archs = [plain.clone()];
        let sw = StepWorld { archetypes: &archs, ..sw };
        pool.spawn(&plain, 0, 0, 0, Vec2::new(21.0, 11.9), Vec2::new(0.0, 30.0));
        pool.integrate(&sw);
        assert_eq!(pool.flags[0] & flag::HIT_MASK, 0, "passes through a teammate");
        // ...and a hit with it.
        let mut pool = ProjectilePool::with_capacity(1);
        pool.spawn(&plain, 0, 0, 0, Vec2::new(21.0, 11.9), Vec2::new(0.0, 30.0));
        pool.integrate(&StepWorld { friendly_fire: true, ..sw });
        assert_eq!(flag::hit_target(pool.flags[0]), Some(2), "friendly fire hits the teammate");
    }
}
