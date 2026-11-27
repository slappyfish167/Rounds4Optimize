//! The deterministic simulation world and its fixed tick.

use glam::Vec2;
use ss_core::checksum::Checksum;
use ss_core::dmath;
use ss_core::rng::Pcg32;
use ss_core::time::DT;

use crate::events::{EventKind, EventQueue, SimEvent, VisualKind, VisualQueue};
use crate::map::Map;
use crate::player::{Player, PlayerInput};
use crate::projectile::{MAX_TARGETS, ProjectileArchetype, ProjectilePool, Target, flag, meta_arch, meta_depth, meta_owner};

/// Hard limits. Data-driven later (budgets.ron), see ARCHITECTURE.md §3.
#[derive(Clone, Debug)]
pub struct Budgets {
    pub max_projectiles: usize,
    pub spawns_per_tick: u32,
    pub events_per_tick: usize,
    pub visual_events: usize,
}

impl Default for Budgets {
    fn default() -> Self {
        Self { max_projectiles: 262_144, spawns_per_tick: 16_384, events_per_tick: 65_536, visual_events: 65_536 }
    }
}

/// Stress-test emitter: keeps `target` chaos projectiles alive.
#[derive(Clone, Debug)]
pub struct StressConfig {
    pub target: usize,
    /// Spawned per tick at most (on top of the global spawn budget).
    pub rate: u32,
    /// Players take no damage (hits are still fully processed).
    pub invulnerable: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TickStats {
    pub spawned: u32,
    pub despawned: u32,
    pub bounces: u32,
    pub hits: u32,
    pub blocks: u32,
    pub spawn_overflow: u32,
    pub events: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundPhase {
    Fighting,
    /// Round over; counting down to the next round. Winner index or None (draw).
    Ending {
        timer_ticks: u32,
        winner: Option<u8>,
    },
}

pub struct SimConfig {
    pub seed: u64,
    pub players: u8,
    pub budgets: Budgets,
    pub stress: Option<StressConfig>,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self { seed: 0x5eed, players: 2, budgets: Budgets::default(), stress: None }
    }
}

/// Accumulated nanoseconds per tick phase (only filled with the `profile` feature).
#[derive(Clone, Copy, Debug, Default)]
pub struct PhaseTimes {
    pub names: [&'static str; 8],
    pub ns: [u64; 8],
}

pub struct World {
    pub phases: PhaseTimes,
    pub tick: u64,
    pub map: Map,
    pub gravity: f32,
    pub players: Vec<Player>,
    pub archetypes: Vec<ProjectileArchetype>,
    pub projectiles: ProjectilePool,
    pub events: EventQueue,
    pub visuals: VisualQueue,
    pub budgets: Budgets,
    pub stress: Option<StressConfig>,
    pub phase: RoundPhase,
    pub round: u32,
    pub stats: TickStats,
    rng: Pcg32,
    dead: Vec<u32>,
    targets: Vec<Target>,
    /// Indices of projectiles with any flag set this tick (ascending).
    flagged: Vec<u32>,
    /// Per player: enemy bullets within `THREAT_RADIUS` and heading at them (bot blocking).
    pub threats: [u32; MAX_TARGETS],
}

#[cfg(feature = "profile")]
macro_rules! phase {
    ($self:ident, $i:expr, $body:block) => {{
        let t0 = std::time::Instant::now();
        let r = $body;
        $self.phases.ns[$i] += t0.elapsed().as_nanos() as u64;
        r
    }};
}
#[cfg(not(feature = "profile"))]
macro_rules! phase {
    ($self:ident, $i:expr, $body:block) => {
        $body
    };
}

pub const ARCH_BASIC: u16 = 0;
pub const ARCH_CHAOS: u16 = 1;
const STRESS_OWNERS: [u8; 2] = [2, 3];

impl World {
    pub fn new(cfg: SimConfig) -> Self {
        let map = Map::foundry();
        let mut rng = Pcg32::new(cfg.seed, 1);
        let players = (0..cfg.players.min(4)).map(|i| Player::new(i, map.spawns[i as usize])).collect::<Vec<_>>();
        let archetypes = vec![ProjectileArchetype::basic(), ProjectileArchetype::chaos()];
        let cap = cfg.budgets.max_projectiles;
        Self {
            phases: PhaseTimes {
                names: ["players+spawn", "integrate", "flag scan", "apply flags", "despawn", "round", "-", "-"],
                ns: [0; 8],
            },
            tick: 0,
            gravity: 38.0,
            projectiles: ProjectilePool::with_capacity(cap),
            events: EventQueue::with_capacity(cfg.budgets.events_per_tick),
            visuals: VisualQueue::with_capacity(cfg.budgets.visual_events),
            dead: Vec::with_capacity(cap),
            targets: Vec::with_capacity(4),
            budgets: cfg.budgets,
            stress: cfg.stress,
            phase: RoundPhase::Fighting,
            round: 1,
            stats: TickStats::default(),
            rng: rng.split(2),
            players,
            archetypes,
            map,
            flagged: Vec::with_capacity(cap),
            threats: [0; MAX_TARGETS],
        }
    }

    /// Advance one fixed tick. `inputs[i]` belongs to player `i`.
    pub fn step(&mut self, inputs: &[PlayerInput]) {
        self.tick += 1;
        self.stats = TickStats::default();
        self.events.clear();
        let tick = self.tick;

        // 1. Players.
        phase!(self, 0, {
            let fighting = matches!(self.phase, RoundPhase::Fighting);
            for i in 0..self.players.len() {
                let input = if fighting { inputs.get(i).copied().unwrap_or_default() } else { PlayerInput::default() };
                let p = &mut self.players[i];
                p.prev = p.pos;
                if !p.alive {
                    continue;
                }
                let out = p.step(input, &self.map, self.gravity);
                let (pos, owner) = (p.pos, p.index);
                if let Some(speed) = out.landed
                    && speed > 4.0
                {
                    self.visuals.push(tick, VisualKind::Land, owner, pos, Vec2::NEG_Y, speed);
                }
                if out.jumped || out.wall_jumped {
                    self.visuals.push(tick, VisualKind::Jump, owner, pos, Vec2::Y, 1.0);
                }
                if out.fire {
                    self.fire(i);
                }
            }

            // 2. Stress emitter.
            if let Some(stress) = self.stress.clone() {
                self.stress_spawn(&stress);
            }
        });

        // 3. Integrate + map collision + player hits + threat counts, one parallel pass.
        phase!(self, 1, {
            self.targets.clear();
            for p in &self.players {
                self.targets.push(Target { pos: p.pos, owner: p.index, alive: p.alive });
            }
            self.threats = self.projectiles.integrate(&self.archetypes, &self.map, &self.targets, self.gravity, tick as u32);
        });

        // 4. Find flagged projectiles. Most bullets have no flag, so test 8 at a time.
        phase!(self, 2, {
            self.flagged.clear();
            let flags = &self.projectiles.flags;
            let (words, rest) = flags.as_chunks::<8>();
            for (w, c) in words.iter().enumerate() {
                if u64::from_ne_bytes(*c) == 0 {
                    continue;
                }
                for (k, &f) in c.iter().enumerate() {
                    if f != 0 {
                        self.flagged.push((w * 8 + k) as u32);
                    }
                }
            }
            let tail = words.len() * 8;
            for (k, &f) in rest.iter().enumerate() {
                if f != 0 {
                    self.flagged.push((tail + k) as u32);
                }
            }
        });

        // 5. Apply bounces, hits and despawns in ascending projectile order (deterministic).
        phase!(self, 3, {
            self.apply_flags();
        });

        // 6. Despawn: swap-remove in descending index order.
        phase!(self, 4, {
            self.stats.despawned = self.dead.len() as u32;
            for k in (0..self.dead.len()).rev() {
                self.projectiles.swap_remove(self.dead[k] as usize);
            }
        });

        // 7. Round flow.
        self.update_round();
        self.stats.events = self.events.len() as u32;
    }

    /// How many more projectiles may spawn this tick (pool room and spawn budget).
    #[inline]
    fn spawn_room(&self) -> u32 {
        let pool_room = (self.projectiles.capacity() - self.projectiles.len()) as u32;
        let budget_room = self.budgets.spawns_per_tick.saturating_sub(self.stats.spawned);
        pool_room.min(budget_room)
    }

    fn fire(&mut self, pi: usize) {
        let p = &self.players[pi];
        let gun = p.gun.clone(); // plain data, no heap
        let arch_i = gun.archetype;
        let n = gun.bullets_per_shot.max(1) as u32;
        let base = p.aim;
        let origin = p.pos + base * 0.75;
        let owner = p.index;
        // Degradation (L1/L3, damage-conserving): if the whole shot doesn't fit,
        // spawn an evenly spread subset carrying the shot's total damage.
        // Work is O(spawned), never O(requested).
        let m = n.min(self.spawn_room());
        self.stats.spawn_overflow += n - m;
        if m > 0 {
            let a = &self.archetypes[arch_i as usize];
            let damage = a.damage * n as f32 / m as f32;
            let merged = n.div_ceil(m).min(u16::MAX as u32) as u16;
            for j in 0..m {
                let k = (j as u64 * n as u64 / m as u64) as u32;
                let t = if n > 1 { k as f32 / (n - 1) as f32 - 0.5 } else { 0.0 };
                let ang = gun.spread * t + gun.jitter * self.rng.signed();
                let dir = dmath::rotate(base, ang);
                if self.projectiles.spawn(a, arch_i, owner, 0, origin, dir * a.speed) {
                    let last = self.projectiles.len() - 1;
                    self.projectiles.damage[last] = damage;
                    self.projectiles.merged[last] = merged;
                    self.stats.spawned += 1;
                }
            }
        }
        self.events.push(SimEvent {
            kind: EventKind::Fire,
            depth: 0,
            source: owner as u32,
            target: u32::MAX,
            pos: origin,
            value: n as f32,
        });
        self.visuals.push(self.tick, VisualKind::Muzzle, owner, origin, base, n as f32);
    }

    fn stress_spawn(&mut self, s: &StressConfig) {
        let a = self.archetypes[ARCH_CHAOS as usize].clone();
        let want = s.target.saturating_sub(self.projectiles.len()).min(s.rate as usize) as u32;
        let room = want.min(self.spawn_room());
        self.stats.spawn_overflow += want - room;
        let size = self.map.size;
        for k in 0..room as usize {
            // Emit from open air bands so bullets start outside geometry.
            let x = self.rng.range(2.0, size.x - 2.0);
            let y = self.rng.range(17.6, 20.8);
            let ang = self.rng.range(0.0, core::f32::consts::TAU);
            let speed = a.speed * self.rng.range(0.6, 1.3);
            let owner = STRESS_OWNERS[k & 1];
            if self.projectiles.spawn(&a, ARCH_CHAOS, owner, 0, Vec2::new(x, y), dmath::from_angle(ang) * speed) {
                self.stats.spawned += 1;
            } else {
                self.stats.spawn_overflow += 1;
            }
        }
    }

    fn apply_flags(&mut self) {
        let invulnerable = self.stress.as_ref().is_some_and(|s| s.invulnerable);
        let tick = self.tick;
        let np = self.players.len().min(MAX_TARGETS);
        let mut damage = [0.0f32; MAX_TARGETS];
        let mut knock = [Vec2::ZERO; MAX_TARGETS];
        let blocking: [bool; MAX_TARGETS] = std::array::from_fn(|i| i < np && self.players[i].blocking());
        self.dead.clear();
        let pool = &self.projectiles;
        for &iu in &self.flagged {
            let i = iu as usize;
            let f = pool.flags[i];
            let m = pool.meta[i];
            let owner = meta_owner(m);
            if f & flag::BOUNCED != 0 {
                self.stats.bounces += 1;
                self.events.push(SimEvent {
                    kind: EventKind::Bounce,
                    depth: meta_depth(m),
                    source: pool.id[i],
                    target: u32::MAX,
                    pos: pool.pos[i],
                    value: 0.0,
                });
                self.visuals.push(tick, VisualKind::Impact, owner, pool.anchor[i], pool.vel[i], pool.radius[i]);
            }
            if f & flag::HIT_MASK != 0 {
                let pi = ((f & flag::HIT_MASK) >> flag::HIT_SHIFT).trailing_zeros() as usize;
                let a = &self.archetypes[meta_arch(m) as usize];
                let dir = dmath::normalize_or(pool.vel[i], Vec2::X);
                if blocking[pi] {
                    self.stats.blocks += 1;
                    self.events.push(SimEvent {
                        kind: EventKind::Block,
                        depth: meta_depth(m),
                        source: pool.id[i],
                        target: pi as u32,
                        pos: pool.pos[i],
                        value: 0.0,
                    });
                    self.visuals.push(tick, VisualKind::Block, pi as u8, pool.pos[i], -dir, pool.damage[i]);
                } else {
                    self.stats.hits += 1;
                    damage[pi] += pool.damage[i];
                    knock[pi] += dir * a.knockback;
                    self.events.push(SimEvent {
                        kind: EventKind::Hit,
                        depth: meta_depth(m),
                        source: pool.id[i],
                        target: pi as u32,
                        pos: pool.pos[i],
                        value: pool.damage[i],
                    });
                    self.visuals.push(tick, VisualKind::Hit, owner, pool.pos[i], dir, pool.damage[i]);
                }
            }
            if f & flag::DEAD != 0 {
                if f & (flag::FIZZLED | flag::EXPIRED) != 0 {
                    self.visuals.push(tick, VisualKind::Fizzle, owner, pool.pos[i], pool.vel[i], pool.radius[i]);
                }
                self.dead.push(iu);
            }
        }
        for pi in 0..np {
            let p = &mut self.players[pi];
            p.vel += knock[pi];
            if !invulnerable && damage[pi] > 0.0 {
                p.hp -= damage[pi];
                if p.hp <= 0.0 {
                    p.hp = 0.0;
                    p.alive = false;
                    let pidx = p.index;
                    self.events.push(SimEvent {
                        kind: EventKind::Kill,
                        depth: 0,
                        source: u32::MAX,
                        target: pidx as u32,
                        pos: p.pos,
                        value: damage[pi],
                    });
                    self.visuals.push(tick, VisualKind::Kill, pidx, p.pos, knock[pi], damage[pi]);
                }
            }
        }
    }

    fn update_round(&mut self) {
        match self.phase {
            RoundPhase::Fighting => {
                if self.players.len() < 2 {
                    return;
                }
                let alive = self.players.iter().filter(|p| p.alive).count();
                if alive <= 1 {
                    let winner = self.players.iter().find(|p| p.alive).map(|p| p.index);
                    self.phase = RoundPhase::Ending { timer_ticks: 240, winner };
                }
            }
            RoundPhase::Ending { timer_ticks, winner } => {
                if timer_ticks > 1 {
                    self.phase = RoundPhase::Ending { timer_ticks: timer_ticks - 1, winner };
                } else {
                    if let Some(w) = winner {
                        self.players[w as usize].score += 1;
                    }
                    self.new_round();
                }
            }
        }
    }

    /// Reset positions and clear projectiles (card pick goes here in M4).
    pub fn new_round(&mut self) {
        self.round += 1;
        self.projectiles.clear();
        let spawns = self.map.spawns.clone();
        for p in &mut self.players {
            p.respawn(spawns[p.index as usize]);
        }
        self.phase = RoundPhase::Fighting;
    }

    /// Hash of all gameplay state. Equal checksums == identical simulations.
    pub fn checksum(&self) -> u64 {
        let mut h = Checksum::default();
        h.u64(self.tick);
        let (s, inc) = self.rng.state();
        h.u64(s);
        h.u64(inc);
        for p in &self.players {
            h.f32s(&[p.pos.x, p.pos.y, p.vel.x, p.vel.y, p.hp, p.block_timer, p.fire_cooldown, p.reload_timer]);
            h.u32(p.ammo as u32 | (p.alive as u32) << 16 | (p.grounded as u32) << 17);
            h.u32(p.score);
        }
        let pp = &self.projectiles;
        h.u32(pp.len() as u32);
        for i in 0..pp.len() {
            h.f32s(&[pp.pos[i].x, pp.pos[i].y, pp.vel[i].x, pp.vel[i].y, pp.life[i], pp.damage[i]]);
            h.u32(pp.bounces[i] as u32 | (pp.merged[i] as u32) << 16);
            h.u32(pp.meta[i]);
            h.u32(pp.id[i]);
        }
        h.finish()
    }

    pub fn dt(&self) -> f32 {
        DT
    }
}
