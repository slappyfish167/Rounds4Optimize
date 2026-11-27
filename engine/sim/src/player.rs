//! Player controller: run, jump (coyote time + buffering + variable height),
//! wall-cling/slide + wall jump, aim, shoot, block.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use ss_core::time::DT;

use crate::map::Map;

pub mod button {
    pub const JUMP: u8 = 1;
    pub const FIRE: u8 = 2;
    pub const BLOCK: u8 = 4;
}

/// One tick of input for one player. 4 bytes, POD: ready for netcode.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct PlayerInput {
    /// -1, 0 or 1.
    pub move_x: i8,
    pub buttons: u8,
    /// Quantised aim angle (full turn = 65536).
    pub aim: u16,
}

impl PlayerInput {
    #[inline]
    pub fn held(&self, b: u8) -> bool {
        self.buttons & b != 0
    }
}

/// Movement tuning (per player so cards can modify it later).
#[derive(Clone, Debug, PartialEq)]
pub struct MoveTuning {
    pub run_speed: f32,
    pub ground_accel: f32,
    pub air_accel: f32,
    pub jump_speed: f32,
    pub max_fall: f32,
    pub wall_slide: f32,
    pub wall_jump: Vec2,
    pub air_jumps: u8,
    pub coyote: f32,
    pub jump_buffer: f32,
}

impl Default for MoveTuning {
    fn default() -> Self {
        Self {
            run_speed: 9.5,
            ground_accel: 95.0,
            air_accel: 60.0,
            jump_speed: 15.5,
            max_fall: 24.0,
            wall_slide: 3.0,
            wall_jump: Vec2::new(10.0, 14.0),
            air_jumps: 0,
            coyote: 0.08,
            jump_buffer: 0.1,
        }
    }
}

/// Weapon stats (cards modify these in M4).
#[derive(Clone, Debug, PartialEq)]
pub struct Gun {
    pub archetype: u16,
    pub fire_interval: f32,
    pub ammo_max: u16,
    pub reload_time: f32,
    pub bullets_per_shot: u16,
    /// Total spread in radians across all bullets of one shot.
    pub spread: f32,
    /// Random angular jitter per bullet (radians).
    pub jitter: f32,
}

impl Default for Gun {
    fn default() -> Self {
        Self { archetype: 0, fire_interval: 0.28, ammo_max: 3, reload_time: 1.6, bullets_per_shot: 1, spread: 0.0, jitter: 0.01 }
    }
}

pub const PLAYER_HALF: Vec2 = Vec2::new(0.45, 0.45);
pub const PLAYER_HIT_RADIUS: f32 = crate::projectile::HIT_RADIUS;
pub const BLOCK_DURATION: f32 = 0.25;
pub const BLOCK_COOLDOWN: f32 = 3.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub index: u8,
    pub pos: Vec2,
    pub prev: Vec2,
    pub vel: Vec2,
    pub aim: Vec2,
    pub hp: f32,
    pub max_hp: f32,
    pub alive: bool,
    pub grounded: bool,
    /// -1 = touching wall on the left, 1 = right, 0 = none.
    pub wall: i8,
    pub coyote: f32,
    pub jump_buffer: f32,
    pub air_jumps_left: u8,
    pub prev_buttons: u8,
    pub block_timer: f32,
    pub block_cooldown: f32,
    pub fire_cooldown: f32,
    pub ammo: u16,
    pub reload_timer: f32,
    pub score: u32,
    pub tuning: MoveTuning,
    pub gun: Gun,
}

/// Things that happened to a player this tick (turned into events by the world).
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerTickOut {
    pub jumped: bool,
    pub wall_jumped: bool,
    pub landed: Option<f32>,
    pub fire: bool,
    pub block_started: bool,
}

impl Player {
    pub fn new(index: u8, pos: Vec2) -> Self {
        let gun = Gun::default();
        Self {
            index,
            pos,
            prev: pos,
            vel: Vec2::ZERO,
            aim: if pos.x < 20.0 { Vec2::X } else { Vec2::NEG_X },
            hp: 100.0,
            max_hp: 100.0,
            alive: true,
            grounded: false,
            wall: 0,
            coyote: 0.0,
            jump_buffer: 0.0,
            air_jumps_left: 0,
            prev_buttons: 0,
            block_timer: 0.0,
            block_cooldown: 0.0,
            fire_cooldown: 0.0,
            ammo: gun.ammo_max,
            reload_timer: 0.0,
            score: 0,
            tuning: MoveTuning::default(),
            gun,
        }
    }

    pub fn respawn(&mut self, pos: Vec2) {
        self.pos = pos;
        self.prev = pos;
        self.vel = Vec2::ZERO;
        self.hp = self.max_hp;
        self.alive = true;
        self.block_timer = 0.0;
        self.block_cooldown = 0.0;
        self.fire_cooldown = 0.0;
        self.ammo = self.gun.ammo_max;
        self.reload_timer = 0.0;
        self.jump_buffer = 0.0;
        self.coyote = 0.0;
    }

    #[inline]
    pub fn blocking(&self) -> bool {
        self.block_timer > 0.0
    }

    /// Movement + timers. Firing is resolved by the world (it needs the pool).
    pub fn step(&mut self, input: PlayerInput, map: &Map, gravity: f32) -> PlayerTickOut {
        let mut out = PlayerTickOut::default();
        let dt = DT;
        let t = self.tuning.clone(); // plain data, no heap
        let pressed = input.buttons & !self.prev_buttons;
        let released = !input.buttons & self.prev_buttons;
        self.prev_buttons = input.buttons;

        let aim = ss_core::dmath::aim_to_dir(input.aim);
        self.aim = aim;

        // Timers.
        self.block_timer = (self.block_timer - dt).max(0.0);
        self.block_cooldown = (self.block_cooldown - dt).max(0.0);
        self.fire_cooldown = (self.fire_cooldown - dt).max(0.0);
        self.coyote = (self.coyote - dt).max(0.0);
        self.jump_buffer = (self.jump_buffer - dt).max(0.0);
        if self.reload_timer > 0.0 {
            self.reload_timer -= dt;
            if self.reload_timer <= 0.0 {
                self.reload_timer = 0.0;
                self.ammo = self.gun.ammo_max;
            }
        }

        // Horizontal.
        let mx = input.move_x.clamp(-1, 1) as f32;
        let target = mx * t.run_speed;
        let accel = if self.grounded { t.ground_accel } else { t.air_accel };
        self.vel.x = approach(self.vel.x, target, accel * dt);

        // Gravity + wall slide.
        self.vel.y -= gravity * dt;
        if self.wall != 0 && !self.grounded && mx == self.wall as f32 && self.vel.y < -t.wall_slide {
            self.vel.y = -t.wall_slide;
        }
        self.vel.y = self.vel.y.max(-t.max_fall);

        // Jumping.
        if pressed & button::JUMP != 0 {
            self.jump_buffer = t.jump_buffer;
        }
        if self.jump_buffer > 0.0 {
            if self.grounded || self.coyote > 0.0 {
                self.vel.y = t.jump_speed;
                self.grounded = false;
                self.coyote = 0.0;
                self.jump_buffer = 0.0;
                out.jumped = true;
            } else if self.wall != 0 {
                self.vel.x = -(self.wall as f32) * t.wall_jump.x;
                self.vel.y = t.wall_jump.y;
                self.jump_buffer = 0.0;
                out.wall_jumped = true;
            } else if self.air_jumps_left > 0 {
                self.vel.y = t.jump_speed * 0.9;
                self.air_jumps_left -= 1;
                self.jump_buffer = 0.0;
                out.jumped = true;
            }
        }
        // Variable jump height: releasing jump while rising cuts the jump.
        if released & button::JUMP != 0 && self.vel.y > 0.0 {
            self.vel.y *= 0.5;
        }

        // Block.
        if pressed & button::BLOCK != 0 && self.block_cooldown <= 0.0 {
            self.block_timer = BLOCK_DURATION;
            self.block_cooldown = BLOCK_COOLDOWN;
            out.block_started = true;
        }

        // Fire request (world spawns the bullets).
        if input.held(button::FIRE) && self.fire_cooldown <= 0.0 && self.ammo > 0 && self.reload_timer <= 0.0 {
            out.fire = true;
            self.fire_cooldown = self.gun.fire_interval;
            self.ammo -= 1;
            if self.ammo == 0 {
                self.reload_timer = self.gun.reload_time;
            }
        }

        // Move + collide, axis separated.
        let fall_speed = -self.vel.y;
        let was_grounded = self.grounded;
        self.move_axis(map, Vec2::new(self.vel.x * dt, 0.0));
        self.move_axis(map, Vec2::new(0.0, self.vel.y * dt));

        // Contact probes.
        let probe = 0.04;
        self.grounded = self.vel.y <= 0.0 && map.aabb_hits(self.pos - Vec2::new(0.0, probe), PLAYER_HALF - Vec2::new(0.02, 0.0));
        self.wall = if map.aabb_hits(self.pos + Vec2::new(probe, 0.0), PLAYER_HALF - Vec2::new(0.0, 0.05)) {
            1
        } else if map.aabb_hits(self.pos - Vec2::new(probe, 0.0), PLAYER_HALF - Vec2::new(0.0, 0.05)) {
            -1
        } else {
            0
        };
        if self.grounded {
            self.coyote = t.coyote;
            self.air_jumps_left = t.air_jumps;
            if !was_grounded {
                out.landed = Some(fall_speed.max(0.0));
            }
        }
        out
    }

    fn move_axis(&mut self, map: &Map, delta: Vec2) {
        self.pos += delta;
        let h = PLAYER_HALF;
        for r in &map.rects {
            if !r.overlaps_aabb(self.pos, h) {
                continue;
            }
            if delta.x != 0.0 {
                if delta.x > 0.0 {
                    self.pos.x = r.min.x - h.x;
                } else {
                    self.pos.x = r.max.x + h.x;
                }
                self.vel.x = 0.0;
            } else if delta.y != 0.0 {
                if delta.y > 0.0 {
                    self.pos.y = r.min.y - h.y;
                } else {
                    self.pos.y = r.max.y + h.y;
                }
                self.vel.y = 0.0;
            }
        }
    }
}

#[inline]
fn approach(v: f32, target: f32, step: f32) -> f32 {
    if v < target { (v + step).min(target) } else { (v - step).max(target) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(p: &mut Player, map: &Map, input: PlayerInput, ticks: usize) {
        for _ in 0..ticks {
            p.step(input, map, 38.0);
        }
    }

    #[test]
    fn falls_and_lands_on_floor() {
        let map = Map::foundry();
        let mut p = Player::new(0, Vec2::new(14.0, 8.0));
        run(&mut p, &map, PlayerInput::default(), 240);
        assert!(p.grounded);
        assert!((p.pos.y - (1.0 + PLAYER_HALF.y)).abs() < 1e-4, "{:?}", p.pos);
    }

    #[test]
    fn jump_reaches_expected_height() {
        let map = Map::foundry();
        let mut p = Player::new(0, Vec2::new(14.0, 1.45));
        run(&mut p, &map, PlayerInput::default(), 10);
        let y0 = p.pos.y;
        let mut peak = y0;
        let jump = PlayerInput { buttons: button::JUMP, ..Default::default() };
        for _ in 0..120 {
            p.step(jump, &map, 38.0);
            peak = peak.max(p.pos.y);
        }
        let h = peak - y0;
        assert!(h > 2.5 && h < 3.6, "jump height {h}");
    }

    #[test]
    fn wall_slide_and_wall_jump() {
        let map = Map::foundry();
        let mut p = Player::new(0, Vec2::new(1.6, 18.0));
        let hold_left = PlayerInput { move_x: -1, ..Default::default() };
        run(&mut p, &map, hold_left, 30);
        assert_eq!(p.wall, -1);
        assert!(p.vel.y >= -3.01, "should be sliding, vy={}", p.vel.y);
        let jump = PlayerInput { move_x: -1, buttons: button::JUMP, ..Default::default() };
        p.step(jump, &map, 38.0);
        assert!(p.vel.x > 0.0 && p.vel.y > 0.0, "wall jump pushes away: {:?}", p.vel);
    }
}
