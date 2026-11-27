//! Projectiles as pure data: a structure-of-arrays pool with fixed capacity.
//!
//! * No per-bullet allocation: every column is allocated once at startup.
//! * Behaviour lives in a shared [`ProjectileArchetype`] table (compiled from a
//!   player's card stack); each bullet only stores a 16-bit index into it.
//! * Integration + map collision run in parallel chunks. Every projectile is
//!   independent there, so results don't depend on thread scheduling.

use glam::Vec2;
use rayon::prelude::*;
use ss_core::time::DT;

use crate::map::{MAX_SUBSTEP_TRAVEL, Map};

/// Per-tick flags (column `flags`).
pub mod flag {
    pub const BOUNCED: u8 = 1;
    pub const DEAD: u8 = 2;
    /// Died by hitting a wall with no bounces left.
    pub const FIZZLED: u8 = 4;
    pub const EXPIRED: u8 = 8;
    /// Bits 4..8: the bullet hit player `i` (bit `HIT_SHIFT + i`). Players <= 4.
    pub const HIT_SHIFT: u32 = 4;
    pub const HIT_MASK: u8 = 0xF0;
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
    pub knockback: f32,
    // --- visual traits (cosmetic, read by the renderer) ---
    /// Seconds of travel shown as a trail.
    pub trail: f32,
    /// Glow multiplier (HDR intensity).
    pub glow: f32,
}

impl ProjectileArchetype {
    pub fn basic() -> Self {
        Self {
            name: "basic",
            speed: 42.0,
            radius: 0.14,
            damage: 34.0,
            gravity: 0.35,
            drag: 0.0,
            homing: 0.0,
            bounces: 1,
            lifetime: 3.0,
            restitution: 0.9,
            knockback: 7.0,
            trail: 0.06,
            glow: 1.0,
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
            knockback: 0.2,
            trail: 0.05,
            glow: 0.8,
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

/// What integration needs to know about players: homing, hit tests, threat counts.
/// The target's index in the slice is its player index.
#[derive(Clone, Copy, Debug, Default)]
pub struct Target {
    pub pos: Vec2,
    pub owner: u8,
    pub alive: bool,
}

/// Player body radius used for bullet hits.
pub const HIT_RADIUS: f32 = 0.5;
/// A bullet closer than this and heading at a player counts as a "threat" (bot blocking).
pub const THREAT_RADIUS: f32 = 2.0;
/// Homing steering runs every `HOMING_PERIOD` ticks per bullet (staggered by index), at a
/// proportionally higher rate. At 120 Hz this is imperceptible and halves the cost.
pub const HOMING_PERIOD: u32 = 2;
pub const MAX_TARGETS: usize = 4;
/// Owner ids are masked to 3 bits (palette size).
pub const MAX_OWNERS: usize = 8;
const CHUNK: usize = 2048;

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
    pub flags: Vec<u8>,
    // cold
    pub meta: Vec<u32>,
    pub id: Vec<u32>,
    /// Per-chunk threat counters, preallocated so integrate never allocates.
    chunk_threats: Vec<[u32; MAX_TARGETS]>,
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
            meta: Vec::with_capacity(cap),
            id: Vec::with_capacity(cap),
            chunk_threats: Vec::with_capacity(cap / CHUNK + 2),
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
        self.meta.push(pack_meta(arch, owner, depth));
        self.id.push(self.next_id);
        self.next_id = self.next_id.wrapping_add(1).max(1);
        true
    }

    pub fn clear(&mut self) {
        for_each_column!(self, clear);
    }

    /// Remove index `i` by swapping in the last element. O(1), deterministic.
    #[inline]
    pub fn swap_remove(&mut self, i: usize) {
        for_each_column!(self, swap_remove, i);
    }

    /// Integrate motion, steer homing bullets, collide/bounce against the map and
    /// test against players, all in one parallel pass over the columns.
    ///
    /// Also records `prev` (render interpolation) and rewrites `flags`.
    /// Returns, per player, how many enemy bullets are within `THREAT_RADIUS`
    /// and heading toward them (integer counts: deterministic under any thread schedule).
    pub fn integrate(
        &mut self,
        archetypes: &[ProjectileArchetype],
        map: &Map,
        targets: &[Target],
        gravity: f32,
        tick: u32,
    ) -> [u32; MAX_TARGETS] {
        let n = self.len();
        let targets = &targets[..targets.len().min(MAX_TARGETS)];
        // Per owner: living enemy target indices, ascending. Built once per tick so the
        // per-bullet loops need no `alive` / `owner` branches.
        let mut enemy_idx = [[0u8; MAX_TARGETS]; MAX_OWNERS];
        let mut enemy_n = [0u8; MAX_OWNERS];
        for o in 0..MAX_OWNERS {
            for (ti, t) in targets.iter().enumerate() {
                if t.alive && t.owner as usize != o {
                    enemy_idx[o][enemy_n[o] as usize] = ti as u8;
                    enemy_n[o] += 1;
                }
            }
        }
        let ctx = StepCtx { archetypes, map, targets, enemy_idx, enemy_n, gravity, bounds: map.size, tick };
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
                    &self.radius[r.clone()],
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
                .zip(self.radius.par_chunks(CHUNK))
                .zip(self.meta.par_chunks(CHUNK))
                .zip(self.chunk_threats.par_iter_mut())
                .enumerate()
                .for_each(|(c, (((((((((p, pr), v), a), l), b), f), r), m), th))| {
                    *th = step_slice(&ctx, c * CHUNK, p, pr, v, a, l, b, f, r, m);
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
    enemy_idx: [[u8; MAX_TARGETS]; MAX_OWNERS],
    enemy_n: [u8; MAX_OWNERS],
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
    flags: &mut [u8],
    radius: &[f32],
    meta: &[u32],
) -> [u32; MAX_TARGETS] {
    // Equal-length reslices let LLVM drop the per-element bounds checks below.
    let n = pos.len();
    let (prev, vel, anchor, life, bounces, flags, radius, meta) =
        (&mut prev[..n], &mut vel[..n], &mut anchor[..n], &mut life[..n], &mut bounces[..n], &mut flags[..n], &radius[..n], &meta[..n]);
    let dt = DT;
    let sub_limit2 = MAX_SUBSTEP_TRAVEL * MAX_SUBSTEP_TRAVEL;
    let mut threats = [0u32; MAX_TARGETS];
    for i in 0..n {
        let m = meta[i];
        let a = &ctx.archetypes[meta_arch(m) as usize];
        let mut p = pos[i];
        prev[i] = p;
        let mut v = vel[i];
        let r = radius[i];
        let mut f = 0u8;

        let l = life[i] - dt;
        life[i] = l;
        if l <= 0.0 {
            flags[i] = flag::DEAD | flag::EXPIRED;
            continue;
        }

        // Forces.
        v.y -= ctx.gravity * a.gravity * dt;
        if a.drag > 0.0 {
            v *= 1.0 - a.drag * dt;
        }
        let owner = meta_owner(m);
        let o = owner as usize & (MAX_OWNERS - 1);
        let enemies = &ctx.enemy_idx[o][..ctx.enemy_n[o] as usize];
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

        // Sub-stepped motion so bullets can't tunnel through MIN_THICKNESS walls.
        let travel2 = (v.x * v.x + v.y * v.y) * (dt * dt);
        let steps = if travel2 <= sub_limit2 { 1 } else { (((travel2.sqrt()) / MAX_SUBSTEP_TRAVEL) as u32 + 1).min(16) };
        let sub = if steps == 1 { dt } else { dt / steps as f32 };
        let mut b = bounces[i];
        for _ in 0..steps {
            p += v * sub;
            if let Some(n) = ctx.map.resolve_circle(&mut p, r) {
                let vn = v.x * n.x + v.y * n.y;
                if vn < 0.0 {
                    if b == 0 {
                        f |= flag::DEAD | flag::FIZZLED;
                        break;
                    }
                    b -= 1;
                    v -= n * ((1.0 + a.restitution) * vn);
                    anchor[i] = p;
                    f |= flag::BOUNCED;
                }
            }
        }
        bounces[i] = b;

        if p.x < -1.0 || p.y < -1.0 || p.x > ctx.bounds.x + 1.0 || p.y > ctx.bounds.y + 1.0 {
            f |= flag::DEAD;
        }

        // Player hits and threat counting, fused here so no spatial structure is needed.
        // First matching player (ascending index) consumes the bullet.
        if f & flag::DEAD == 0 {
            for &tiu in enemies {
                let ti = tiu as usize;
                let d = p - ctx.targets[ti].pos;
                let d2 = d.x * d.x + d.y * d.y;
                let rr = HIT_RADIUS + r;
                if d2 < rr * rr {
                    f |= flag::DEAD | (1u8 << (flag::HIT_SHIFT + tiu as u32));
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
                pool.integrate(&archs, &map, &[], 38.0, 0);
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
            pool.integrate(&archs, &map, &[], 38.0, 0);
            bounced |= pool.flags[0] & flag::BOUNCED != 0;
        }
        assert!(bounced);
        assert!(pool.vel[0].y > 0.0);
        assert_eq!(pool.bounces[0], 2);
    }
}
