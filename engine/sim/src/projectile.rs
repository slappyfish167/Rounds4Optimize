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

/// What integration needs to know about players (for homing).
#[derive(Clone, Copy, Debug, Default)]
pub struct HomingTarget {
    pub pos: Vec2,
    pub owner: u8,
    pub alive: bool,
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
    pub flags: Vec<u8>,
    // cold
    pub meta: Vec<u32>,
    pub id: Vec<u32>,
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

    /// Start-of-tick bookkeeping: remember positions for interpolation, reset flags.
    pub fn begin_tick(&mut self) {
        self.prev.copy_from_slice(&self.pos);
        self.flags.iter_mut().for_each(|f| *f = 0);
    }

    /// Integrate motion, steer homing bullets, collide/bounce against the map.
    /// Sets `flag::BOUNCED`/`flag::DEAD` etc. in the `flags` column.
    pub fn integrate(&mut self, archetypes: &[ProjectileArchetype], map: &Map, targets: &[HomingTarget], gravity: f32) {
        const CHUNK: usize = 2048;
        let n = self.len();
        let ctx = StepCtx { archetypes, map, targets, gravity, bounds: map.size };
        if n < CHUNK * 2 {
            step_slice(
                &ctx,
                &mut self.pos,
                &mut self.vel,
                &mut self.anchor,
                &mut self.life,
                &mut self.bounces,
                &mut self.flags,
                &self.radius,
                &self.meta,
            );
            return;
        }
        self.pos
            .par_chunks_mut(CHUNK)
            .zip(self.vel.par_chunks_mut(CHUNK))
            .zip(self.anchor.par_chunks_mut(CHUNK))
            .zip(self.life.par_chunks_mut(CHUNK))
            .zip(self.bounces.par_chunks_mut(CHUNK))
            .zip(self.flags.par_chunks_mut(CHUNK))
            .zip(self.radius.par_chunks(CHUNK))
            .zip(self.meta.par_chunks(CHUNK))
            .for_each(|(((((((p, v), a), l), b), f), r), m)| step_slice(&ctx, p, v, a, l, b, f, r, m));
    }
}

struct StepCtx<'a> {
    archetypes: &'a [ProjectileArchetype],
    map: &'a Map,
    targets: &'a [HomingTarget],
    gravity: f32,
    bounds: Vec2,
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn step_slice(
    ctx: &StepCtx,
    pos: &mut [Vec2],
    vel: &mut [Vec2],
    anchor: &mut [Vec2],
    life: &mut [f32],
    bounces: &mut [u16],
    flags: &mut [u8],
    radius: &[f32],
    meta: &[u32],
) {
    let dt = DT;
    for i in 0..pos.len() {
        let a = &ctx.archetypes[meta_arch(meta[i]) as usize];
        let mut p = pos[i];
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
        if a.homing > 0.0 {
            let owner = meta_owner(meta[i]);
            let mut best = f32::INFINITY;
            let mut tgt = p;
            for t in ctx.targets {
                if t.alive && t.owner != owner {
                    let d = t.pos - p;
                    let d2 = d.x * d.x + d.y * d.y;
                    if d2 < best {
                        best = d2;
                        tgt = t.pos;
                    }
                }
            }
            if best.is_finite() && best > 1e-6 {
                let speed = (v.x * v.x + v.y * v.y).sqrt();
                let inv = 1.0 / best.sqrt();
                let desired = (tgt - p) * (inv * speed);
                let k = (a.homing * dt).min(1.0);
                v += (desired - v) * k;
            }
        }

        // Sub-stepped motion so bullets can't tunnel through MIN_THICKNESS walls.
        let speed2 = v.x * v.x + v.y * v.y;
        let travel = speed2.sqrt() * dt;
        let steps = ((travel / MAX_SUBSTEP_TRAVEL) as u32 + 1).min(16);
        let sub = dt / steps as f32;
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
        pos[i] = p;
        vel[i] = v;
        flags[i] = f;
    }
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
                pool.begin_tick();
                pool.integrate(&archs, &map, &[], 38.0);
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
            pool.begin_tick();
            pool.integrate(&archs, &map, &[], 38.0);
            bounced |= pool.flags[0] & flag::BOUNCED != 0;
        }
        assert!(bounced);
        assert!(pool.vel[0].y > 0.0);
        assert_eq!(pool.bounces[0], 2);
    }
}
