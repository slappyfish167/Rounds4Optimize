//! Simple deterministic bot that produces [`PlayerInput`]s.
//!
//! It is an *input producer*: it only reads the world and returns input, so it
//! works the same for local play, headless benchmarks and replays. It fights,
//! tap-parries incoming bullets, uses its ability, drafts cards and votes.

use glam::Vec2;
use ss_core::dmath;
use ss_core::rng::Pcg32;

use crate::player::{PlayerInput, button};
use crate::world::{RoundPhase, World};

pub struct Bot {
    rng: Pcg32,
    strafe: i8,
    strafe_ticks: u32,
    fire_hold: u32,
    /// (round, kind) of the menu we last chose a target for, and that target.
    menu_key: (u32, u8),
    menu_target: u8,
    menu_delay: u32,
}

impl Bot {
    pub fn new(seed: u64) -> Self {
        Self { rng: Pcg32::new(seed, 77), strafe: 1, strafe_ticks: 0, fire_hold: 0, menu_key: (u32::MAX, 0), menu_target: 0, menu_delay: 0 }
    }

    /// Navigate a horizontal menu: step the cursor toward the target on alternate
    /// ticks (edges), then confirm.
    fn menu(&mut self, world: &World, kind: u8, n: u8, cursor: u8, ticks: u32) -> PlayerInput {
        if self.menu_key != (world.round, kind) {
            self.menu_key = (world.round, kind);
            self.menu_target = (self.rng.next_u32() % n.max(1) as u32) as u8;
            self.menu_delay = 60 + self.rng.next_u32() % 60;
        }
        let mut input = PlayerInput::default();
        if ticks < self.menu_delay || !world.tick.is_multiple_of(2) {
            return input;
        }
        if cursor != self.menu_target {
            input.move_x = 1;
        } else {
            input.buttons |= button::FIRE;
        }
        input
    }

    pub fn think(&mut self, world: &World, me: usize) -> PlayerInput {
        match world.phase {
            RoundPhase::Picking(ps) => {
                if ps.picker as usize == me && ps.chosen.is_none() {
                    return self.menu(world, 0, ps.n_offers, ps.cursor, ps.ticks);
                }
                return PlayerInput::default();
            }
            RoundPhase::Voting(vs) => {
                if me < vs.votes.len() && vs.votes[me] == u8::MAX && vs.result.is_none() {
                    return self.menu(world, 1, vs.n_options, vs.cursors[me], vs.ticks);
                }
                return PlayerInput::default();
            }
            RoundPhase::MatchOver { .. } => return PlayerInput::default(),
            RoundPhase::Fighting | RoundPhase::Ending { .. } => {}
        }
        let p = &world.players[me];
        if !p.alive {
            return PlayerInput::default();
        }
        let target = world
            .players
            .iter()
            .filter(|o| o.alive && o.index != p.index && o.team != p.team)
            .min_by(|a, b| a.pos.distance_squared(p.pos).total_cmp(&b.pos.distance_squared(p.pos)));
        let mut input = PlayerInput { aim: dmath::dir_to_aim(p.aim), ..Default::default() };
        let Some(t) = target else { return input };

        let d = t.pos - p.pos;
        let dist = d.length();
        // Aim with a little gravity compensation.
        let aim_dir = dmath::normalize_or(d + Vec2::new(0.0, dist * dist * 0.004), Vec2::X);
        input.aim = dmath::dir_to_aim(aim_dir);
        input = input.with_cursor(t.pos, world.map.size);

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

        // Tap-parry incoming bullets (threat counts come from the sim's integrate pass);
        // holding through a long threat turns it into a block.
        if p.block_cooldown <= 0.0 && world.threats[me] > 0 && (p.blocking() || self.rng.next_f32() < 0.35) {
            input.buttons |= button::BLOCK;
        }

        // Use the ability now and then when the enemy is close-ish.
        if p.ability_charges > 0 && dist < 16.0 && self.rng.next_f32() < 0.012 {
            input.buttons |= button::ABILITY;
        }
        input
    }
}
