//! Simple deterministic bot that produces [`PlayerInput`]s.
//!
//! It is an *input producer*: it only reads the world and returns input, so it
//! works the same for local play, headless benchmarks and replays.

use glam::Vec2;
use ss_core::dmath;
use ss_core::rng::Pcg32;

use crate::player::{PlayerInput, button};
use crate::projectile::meta_owner;
use crate::world::World;

pub struct Bot {
    rng: Pcg32,
    strafe: i8,
    strafe_ticks: u32,
    fire_hold: u32,
}

impl Bot {
    pub fn new(seed: u64) -> Self {
        Self { rng: Pcg32::new(seed, 77), strafe: 1, strafe_ticks: 0, fire_hold: 0 }
    }

    pub fn think(&mut self, world: &World, me: usize) -> PlayerInput {
        let p = &world.players[me];
        if !p.alive {
            return PlayerInput::default();
        }
        let target = world
            .players
            .iter()
            .filter(|o| o.alive && o.index != p.index)
            .min_by(|a, b| a.pos.distance_squared(p.pos).total_cmp(&b.pos.distance_squared(p.pos)));
        let mut input = PlayerInput { aim: dmath::dir_to_aim(p.aim), ..Default::default() };
        let Some(t) = target else { return input };

        let d = t.pos - p.pos;
        let dist = d.length();
        // Aim with a little gravity compensation.
        let aim_dir = dmath::normalize_or(d + Vec2::new(0.0, dist * dist * 0.004), Vec2::X);
        input.aim = dmath::dir_to_aim(aim_dir);

        // Movement: keep a preferred range, strafe randomly.
        if self.strafe_ticks == 0 {
            self.strafe = if self.rng.next_f32() < 0.5 { -1 } else { 1 };
            self.strafe_ticks = 30 + (self.rng.next_u32() % 90);
        }
        self.strafe_ticks -= 1;
        input.move_x = if dist > 14.0 {
            d.x.signum() as i8
        } else if dist < 6.0 {
            -(d.x.signum() as i8)
        } else {
            self.strafe
        };
        if p.wall != 0 && p.wall == input.move_x {
            input.buttons |= button::JUMP;
        }
        if p.grounded && (d.y > 2.0 || self.rng.next_f32() < 0.015) {
            input.buttons |= button::JUMP;
        }
        if !p.grounded && p.vel.y > 0.0 {
            input.buttons |= button::JUMP; // hold for full height
        }

        // Fire in bursts.
        if self.fire_hold > 0 {
            self.fire_hold -= 1;
            input.buttons |= button::FIRE;
        } else if dist < 26.0 && self.rng.next_f32() < 0.05 {
            self.fire_hold = 20;
        }

        // Block incoming bullets.
        if p.block_cooldown <= 0.0 {
            let pool = &world.projectiles;
            let mut threat = false;
            world.spatial.for_each_in(p.pos - Vec2::splat(2.0), p.pos + Vec2::splat(2.0), |i| {
                let i = i as usize;
                if i < pool.len() && meta_owner(pool.meta[i]) != p.index {
                    let rel = p.pos - pool.pos[i];
                    if rel.dot(pool.vel[i]) > 0.0 {
                        threat = true;
                    }
                }
            });
            if threat && self.rng.next_f32() < 0.35 {
                input.buttons |= button::BLOCK;
            }
        }
        input
    }
}
