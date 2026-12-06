//! Cosmetic, render-side state: procedural player animation and impact
//! flashes. Driven by the sim's one-way visual event stream; never feeds back.

use glam::Vec2;
use ss_sim::MAX_PLAYERS;
use ss_sim::events::{VisualEvent, VisualKind};
use ss_sim::world::World;

use crate::color::{OWNER_COLORS, Style, hex};

#[derive(Clone, Copy, Debug)]
pub struct Flash {
    pub pos: Vec2,
    pub dir: Vec2,
    pub color: [f32; 3],
    pub radius: f32,
    pub age: f32,
    pub life: f32,
    pub kind: u8,
    pub intensity: f32,
    pub seed: f32,
}

pub mod flash_kind {
    pub const BURST: u8 = 0;
    pub const RING: u8 = 1;
    pub const SPARK: u8 = 2;
    pub const DUST: u8 = 3;
}

/// Spring-driven squash/stretch, lean, recoil, blink and hit flash.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerAnim {
    squash: f32,
    squash_vel: f32,
    pub lean: f32,
    pub recoil: f32,
    pub hit_flash: f32,
    blink_timer: f32,
    pub blink: f32,
    last_hp: f32,
    pub shield: f32,
    /// Seconds since this player (re)spawned; drives the pop-in.
    pub spawn_age: f32,
    was_alive: bool,
    /// HP fraction shown by the trailing "recent damage" chip on the HP bar.
    pub hp_lag: f32,
    hp_lag_hold: f32,
}

/// Length of the spawn pop-in (seconds).
pub const SPAWN_TIME: f32 = 0.42;

impl PlayerAnim {
    /// Uniform spawn scale: a short delay, then an overshooting pop
    /// (ease-out-back), settling at 1.
    pub fn spawn_scale(&self) -> f32 {
        let t = ((self.spawn_age - 0.05) / (SPAWN_TIME - 0.05)).clamp(0.0, 1.0);
        if t >= 1.0 {
            return 1.0;
        }
        let c1 = 2.2;
        let c3 = c1 + 1.0;
        let u = t - 1.0;
        (1.0 + c3 * u * u * u + c1 * u * u).max(0.0)
    }

    /// White-hot glow that fades as the pop settles (0..1).
    pub fn spawn_glow(&self) -> f32 {
        let t = (self.spawn_age / (SPAWN_TIME * 1.4)).clamp(0.0, 1.0);
        (1.0 - t) * (1.0 - t)
    }

    /// (x, y) body scale. Roughly volume-preserving.
    pub fn scale(&self) -> Vec2 {
        let s = self.squash.clamp(-0.5, 0.5);
        Vec2::new(1.0 - s * 0.7, 1.0 + s)
    }
}

pub struct Visuals {
    pub flashes: Vec<Flash>,
    pub max_flashes: usize,
    /// Cap on flashes spawned per frame (cheap VFX budget until M3's scaler).
    pub spawn_per_frame: usize,
    pub players: [PlayerAnim; MAX_PLAYERS],
    pub time: f32,
    owner_colors: [[f32; 3]; OWNER_COLORS],
    rng: u32,
    pub dropped: u64,
    last_round: u32,
    /// Players that (re)spawned during the last `update`: (position, owner).
    /// The game forwards these to the GPU particle system.
    pub spawned: Vec<(Vec2, u8)>,
}

impl Default for Visuals {
    fn default() -> Self {
        Self::new()
    }
}

impl Visuals {
    pub fn new() -> Self {
        let owner_colors = Style::owners().map(|c| {
            let l = hex(c);
            [l[0], l[1], l[2]]
        });
        Self {
            flashes: Vec::with_capacity(8192),
            max_flashes: 8192,
            spawn_per_frame: 768,
            players: [PlayerAnim { blink_timer: 2.0, last_hp: -1.0, spawn_age: 10.0, hp_lag: 1.0, ..Default::default() }; MAX_PLAYERS],
            time: 0.0,
            owner_colors,
            rng: 0x9E37_79B9,
            dropped: 0,
            last_round: u32::MAX,
            spawned: Vec::with_capacity(MAX_PLAYERS),
        }
    }

    /// Re-read the owner palette (colourblind mode switch).
    pub fn refresh_colors(&mut self) {
        self.owner_colors = Style::owners().map(|c| {
            let l = hex(c);
            [l[0], l[1], l[2]]
        });
    }

    fn rand(&mut self) -> f32 {
        // xorshift32: cosmetic only, never touches the sim RNG.
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / 16_777_216.0
    }

    fn color(&self, owner: u8) -> [f32; 3] {
        self.owner_colors[owner as usize % OWNER_COLORS]
    }

    fn push(&mut self, f: Flash) -> bool {
        if self.flashes.len() < self.max_flashes {
            self.flashes.push(f);
            true
        } else {
            self.dropped += 1;
            false
        }
    }

    /// Turn sim visual events into effects. Important events (kills, hits,
    /// blocks, muzzle) always get through; wall impacts are sampled under load.
    pub fn consume(&mut self, events: &[VisualEvent]) {
        let mut spawned = 0usize;
        let impacts = events.iter().filter(|e| e.kind == VisualKind::Impact).count();
        let budget_for_impacts = self.spawn_per_frame.saturating_sub(events.len() - impacts).max(32);
        // Deterministic stride sampling of wall impacts (cosmetic, so any rule is fine).
        let stride = impacts.div_ceil(budget_for_impacts).max(1);
        let mut impact_i = 0usize;
        for e in events {
            let c = self.color(e.owner);
            let seed = self.rand();
            let f = match e.kind {
                VisualKind::Impact => {
                    impact_i += 1;
                    if !impact_i.is_multiple_of(stride) || spawned >= self.spawn_per_frame {
                        continue;
                    }
                    let n = ss_core::dmath::normalize_or(e.dir, Vec2::Y);
                    Flash {
                        pos: e.pos,
                        dir: n,
                        color: c,
                        radius: 0.35 + e.magnitude * 2.0,
                        age: 0.0,
                        life: 0.14,
                        kind: flash_kind::SPARK,
                        intensity: 1.6,
                        seed,
                    }
                }
                VisualKind::Fizzle => {
                    if spawned >= self.spawn_per_frame {
                        continue;
                    }
                    Flash {
                        pos: e.pos,
                        dir: Vec2::Y,
                        color: c,
                        radius: 0.3,
                        age: 0.0,
                        life: 0.12,
                        kind: flash_kind::BURST,
                        intensity: 0.8,
                        seed,
                    }
                }
                VisualKind::Hit => {
                    // Thin streaks plus a cluster of soft blobs.
                    self.push(Flash {
                        pos: e.pos,
                        dir: e.dir,
                        color: c,
                        radius: 2.0,
                        age: 0.0,
                        life: 0.28,
                        kind: flash_kind::SPARK,
                        intensity: 3.0,
                        seed,
                    });
                    Flash {
                        pos: e.pos,
                        dir: e.dir,
                        color: c,
                        radius: 1.2,
                        age: 0.0,
                        life: 0.3,
                        kind: flash_kind::BURST,
                        intensity: 2.5,
                        seed: seed * 0.71 + 0.13,
                    }
                }
                VisualKind::Muzzle => {
                    let p = &mut self.players[e.owner as usize % MAX_PLAYERS];
                    p.recoil = 1.0;
                    Flash {
                        // The sim fires from 0.75 out; the drawn muzzle sits at
                        // GUN_REACH + 0.53 (scene.wgsl), so the flash moves out to it.
                        pos: e.pos + e.dir * 0.5,
                        dir: e.dir,
                        color: c,
                        radius: 0.55,
                        age: 0.0,
                        life: 0.07,
                        kind: flash_kind::BURST,
                        intensity: 2.5,
                        seed,
                    }
                }
                // Mod effects are GPU particle effects only (ss_vfx custom table).
                VisualKind::Custom => continue,
                VisualKind::Explode => {
                    let r = e.magnitude.max(0.5);
                    self.push(Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: c,
                        radius: r * 1.3,
                        age: 0.0,
                        life: 0.5,
                        kind: flash_kind::RING,
                        intensity: 3.0,
                        seed,
                    });
                    Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: c,
                        radius: r * 1.1,
                        age: 0.0,
                        life: 0.45,
                        kind: flash_kind::BURST,
                        intensity: 3.5,
                        seed: seed * 0.6 + 0.3,
                    }
                }
                VisualKind::Zap => {
                    let end = e.pos + e.dir;
                    self.push(Flash {
                        pos: e.pos,
                        dir: e.dir,
                        color: c,
                        radius: 0.9,
                        age: 0.0,
                        life: 0.18,
                        kind: flash_kind::SPARK,
                        intensity: 3.0,
                        seed,
                    });
                    Flash {
                        pos: end,
                        dir: -e.dir,
                        color: [1.0, 1.0, 1.0],
                        radius: 1.1,
                        age: 0.0,
                        life: 0.22,
                        kind: flash_kind::SPARK,
                        intensity: 4.0,
                        seed: seed * 0.5,
                    }
                }
                VisualKind::Heal => Flash {
                    pos: e.pos,
                    dir: Vec2::Y,
                    color: [0.3, 1.0, 0.55],
                    radius: 1.1,
                    age: 0.0,
                    life: 0.45,
                    kind: flash_kind::BURST,
                    intensity: 1.8,
                    seed,
                },
                VisualKind::Status => {
                    let col = match e.magnitude as u32 {
                        0 => [0.55, 0.85, 1.0],
                        1 => [1.0, 0.45, 0.1],
                        2 => [0.85, 0.95, 1.0],
                        _ => [1.0, 0.85, 0.2],
                    };
                    Flash {
                        pos: e.pos,
                        dir: Vec2::Y,
                        color: col,
                        radius: 1.2,
                        age: 0.0,
                        life: 0.35,
                        kind: flash_kind::RING,
                        intensity: 2.0,
                        seed,
                    }
                }
                VisualKind::Parry => {
                    self.push(Flash {
                        pos: e.pos,
                        dir: e.dir,
                        color: [1.0, 1.0, 1.0],
                        radius: 1.2,
                        age: 0.0,
                        life: 0.2,
                        kind: flash_kind::SPARK,
                        intensity: 4.5,
                        seed,
                    });
                    Flash {
                        pos: e.pos,
                        dir: e.dir,
                        color: c,
                        radius: 2.0,
                        age: 0.0,
                        life: 0.3,
                        kind: flash_kind::RING,
                        intensity: 4.0,
                        seed,
                    }
                }
                VisualKind::Dash => Flash {
                    pos: e.pos,
                    dir: -e.dir,
                    color: c,
                    radius: 1.4,
                    age: 0.0,
                    life: 0.25,
                    kind: flash_kind::SPARK,
                    intensity: 2.5,
                    seed,
                },
                VisualKind::Pulse => Flash {
                    pos: e.pos,
                    dir: Vec2::ZERO,
                    color: c,
                    radius: e.magnitude.clamp(1.0, 30.0),
                    age: 0.0,
                    life: 0.5,
                    kind: flash_kind::RING,
                    intensity: 2.5,
                    seed,
                },
                VisualKind::Deploy => {
                    if e.magnitude <= 0.0 {
                        continue; // menu confirmations / grapple casts carry no flash
                    }
                    Flash {
                        pos: e.pos,
                        dir: Vec2::Y,
                        color: c,
                        radius: e.magnitude.max(0.9),
                        age: 0.0,
                        life: 0.3,
                        kind: flash_kind::RING,
                        intensity: 1.8,
                        seed,
                    }
                }
                VisualKind::Shatter => Flash {
                    pos: e.pos,
                    dir: Vec2::Y,
                    color: c,
                    radius: 1.2 * e.magnitude.max(1.0),
                    age: 0.0,
                    life: 0.4,
                    kind: flash_kind::BURST,
                    intensity: 2.5,
                    seed,
                },
                VisualKind::Rewind => {
                    self.push(Flash {
                        pos: e.pos + e.dir,
                        dir: Vec2::ZERO,
                        color: c,
                        radius: 1.6,
                        age: 0.0,
                        life: 0.4,
                        kind: flash_kind::BURST,
                        intensity: 2.5,
                        seed,
                    });
                    Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: [0.4, 1.0, 0.75],
                        radius: 2.4,
                        age: 0.0,
                        life: 0.5,
                        kind: flash_kind::RING,
                        intensity: 3.0,
                        seed,
                    }
                }
                VisualKind::Block => Flash {
                    pos: e.pos,
                    dir: e.dir,
                    color: c,
                    radius: 1.6,
                    age: 0.0,
                    life: 0.25,
                    kind: flash_kind::RING,
                    intensity: 3.0,
                    seed,
                },
                VisualKind::Kill => {
                    // Kill: a big cluster of owner-colour blobs, a hot white cluster
                    // inside it, a shockwave ring and a spray of streak sparks.
                    let s2 = self.rand();
                    let s3 = self.rand();
                    self.push(Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: c,
                        radius: 6.5,
                        age: 0.0,
                        life: 0.75,
                        kind: flash_kind::RING,
                        intensity: 3.5,
                        seed,
                    });
                    self.push(Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: c,
                        radius: 4.2,
                        age: 0.0,
                        life: 0.7,
                        kind: flash_kind::BURST,
                        intensity: 3.5,
                        seed: s2,
                    });
                    self.push(Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: c,
                        radius: 3.0,
                        age: 0.0,
                        life: 0.55,
                        kind: flash_kind::BURST,
                        intensity: 3.5,
                        seed: s3,
                    });
                    self.push(Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: c,
                        radius: 5.5,
                        age: 0.0,
                        life: 0.6,
                        kind: flash_kind::SPARK,
                        intensity: 4.0,
                        seed: s3 * 0.5 + 0.2,
                    });
                    Flash {
                        pos: e.pos,
                        dir: Vec2::ZERO,
                        color: [1.0, 1.0, 1.0],
                        radius: 2.2,
                        age: 0.0,
                        life: 0.4,
                        kind: flash_kind::BURST,
                        intensity: 4.0,
                        seed,
                    }
                }
                VisualKind::Land => {
                    let p = &mut self.players[e.owner as usize % MAX_PLAYERS];
                    p.squash_vel -= (e.magnitude * 0.22).min(6.0);
                    Flash {
                        pos: e.pos - Vec2::new(0.0, 0.45),
                        dir: Vec2::Y,
                        color: [0.55, 0.6, 0.7],
                        radius: 0.4 + e.magnitude * 0.05,
                        age: 0.0,
                        life: 0.3,
                        kind: flash_kind::DUST,
                        intensity: 1.0,
                        seed,
                    }
                }
                VisualKind::Jump => {
                    let p = &mut self.players[e.owner as usize % MAX_PLAYERS];
                    p.squash_vel += 4.0;
                    continue;
                }
            };
            if self.push(f) {
                spawned += 1;
            }
        }
    }

    /// Spawn flash: a white core, an owner-colour shockwave ring and a puff of
    /// dust at the feet.
    fn spawn_flashes(&mut self, pos: Vec2, owner: u8) {
        let c = self.color(owner);
        let s = self.rand();
        self.push(Flash {
            pos,
            dir: Vec2::ZERO,
            color: c,
            radius: 3.2,
            age: 0.0,
            life: 0.45,
            kind: flash_kind::RING,
            intensity: 3.0,
            seed: s,
        });
        self.push(Flash {
            pos,
            dir: Vec2::ZERO,
            color: [1.0, 1.0, 1.0],
            radius: 1.6,
            age: 0.0,
            life: 0.22,
            kind: flash_kind::BURST,
            intensity: 3.5,
            seed: s * 0.7 + 0.1,
        });
        self.push(Flash {
            pos,
            dir: Vec2::Y,
            color: c,
            radius: 1.8,
            age: 0.0,
            life: 0.35,
            kind: flash_kind::SPARK,
            intensity: 2.5,
            seed: s * 0.4 + 0.3,
        });
        self.push(Flash {
            pos: pos - Vec2::new(0.0, 0.45),
            dir: Vec2::Y,
            color: [0.55, 0.6, 0.7],
            radius: 0.9,
            age: 0.0,
            life: 0.35,
            kind: flash_kind::DUST,
            intensity: 1.0,
            seed: s * 0.3,
        });
    }

    /// Advance cosmetic animation by real frame time.
    pub fn update(&mut self, dt: f32, world: &World) {
        self.time += dt;
        for f in &mut self.flashes {
            f.age += dt;
        }
        self.flashes.retain(|f| f.age < f.life);

        // A new round respawns everyone at once (they may never have been
        // "dead" from our point of view, e.g. the round winner).
        let new_round = world.round != self.last_round;
        self.last_round = world.round;
        self.spawned.clear();
        for (i, p) in world.players.iter().enumerate().take(MAX_PLAYERS) {
            let mut a = self.players[i];
            if p.alive && (!a.was_alive || new_round) {
                a.spawn_age = 0.0;
                a.squash = 0.0;
                a.squash_vel = 0.0;
                a.hit_flash = 0.0;
                a.hp_lag = 1.0;
                a.last_hp = p.hp;
                self.spawned.push((p.pos, p.index));
                self.spawn_flashes(p.pos, p.index);
            }
            a.was_alive = p.alive;
            a.spawn_age += dt;
            // Stretch with vertical speed while airborne; spring back to neutral.
            let target = if p.grounded { 0.0 } else { (p.vel.y * 0.012).clamp(-0.18, 0.22) };
            // Underdamped spring: the blob jiggles for a moment after every landing or hit.
            let k = 280.0;
            let damp = 10.0;
            let acc = (target - a.squash) * k - a.squash_vel * damp;
            a.squash_vel += acc * dt;
            a.squash += a.squash_vel * dt;
            // Lean into horizontal motion.
            let lean_target = (-p.vel.x * 0.025).clamp(-0.3, 0.3);
            a.lean += (lean_target - a.lean) * (1.0 - (-dt * 12.0).exp());
            a.recoil *= (-dt * 18.0).exp();
            // Slow decay: the face stays "ouch" for ~0.4 s, the white flash (shader
            // uses flash^3) is gone much sooner.
            a.hit_flash *= (-dt * 5.0).exp();
            if a.last_hp >= 0.0 && p.hp < a.last_hp - 0.01 {
                a.hit_flash = 1.0;
                a.squash_vel -= 3.5;
            }
            a.last_hp = p.hp;
            // Recent-damage chip: holds briefly, then drains down to the real HP.
            let frac = (p.hp / p.max_hp.max(1.0)).clamp(0.0, 1.0);
            if frac >= a.hp_lag {
                a.hp_lag = frac;
                a.hp_lag_hold = 0.0;
            } else if a.hit_flash > 0.95 {
                a.hp_lag_hold = 0.35;
            } else if a.hp_lag_hold > 0.0 {
                a.hp_lag_hold -= dt;
            } else {
                a.hp_lag = (a.hp_lag - dt * 1.2).max(frac);
            }
            let shield_target = if p.blocking() { 1.0 } else { 0.0 };
            a.shield += (shield_target - a.shield) * (1.0 - (-dt * 25.0).exp());
            // Blink every few seconds.
            a.blink_timer -= dt;
            if a.blink_timer <= 0.0 {
                a.blink_timer = 2.0 + self.rand() * 3.0;
                a.blink = 1.0;
            }
            a.blink = (a.blink - dt * 8.0).max(0.0);
            self.players[i] = a;
        }
    }
}
