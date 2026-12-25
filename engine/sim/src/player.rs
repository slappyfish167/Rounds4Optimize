//! Player controller: run, jump (coyote time + buffering + variable height),
//! wall-cling/slide + wall jump, aim, shoot, tap-parry / hold-block, ability
//! charges, Phase Dash movement, statuses.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use ss_core::time::DT;

use crate::abilities::{DASH_INTANGIBLE, DASH_MAX_WALL, DASH_SPEED, DASH_TIME};
use crate::map::{Map, Rect, WALKABLE_NY};

pub mod button {
    pub const JUMP: u8 = 1;
    pub const FIRE: u8 = 2;
    /// Defensive key: tap = parry, hold = block.
    pub const BLOCK: u8 = 4;
    pub const ABILITY: u8 = 8;
}

/// One tick of input for one player. 8 bytes, POD: ready for netcode.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct PlayerInput {
    /// -1, 0 or 1.
    pub move_x: i8,
    pub buttons: u8,
    /// Quantised aim angle (full turn = 65536).
    pub aim: u16,
    /// Cursor position, quantised to 1/65535 of the map size (ghost pings).
    pub cursor_x: u16,
    pub cursor_y: u16,
}

impl PlayerInput {
    #[inline]
    pub fn held(&self, b: u8) -> bool {
        self.buttons & b != 0
    }

    /// Cursor in world units.
    pub fn cursor(&self, map_size: Vec2) -> Vec2 {
        Vec2::new(self.cursor_x as f32 / 65535.0 * map_size.x, self.cursor_y as f32 / 65535.0 * map_size.y)
    }

    pub fn with_cursor(mut self, p: Vec2, map_size: Vec2) -> Self {
        self.cursor_x = ((p.x / map_size.x).clamp(0.0, 1.0) * 65535.0) as u16;
        self.cursor_y = ((p.y / map_size.y).clamp(0.0, 1.0) * 65535.0) as u16;
        self
    }
}

/// Movement tuning (per player; cards modify it).
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Standard cooldown after a held block (parry cooldowns scale with it).
    pub block_cooldown: f32,
    /// Parry window after pressing the defensive key.
    pub parry_window: f32,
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
            block_cooldown: BLOCK_COOLDOWN,
            parry_window: crate::cards::BASE_PARRY_WINDOW,
        }
    }
}

/// Weapon stats (cards modify these).
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Full auto: holding fire keeps shooting. Off by default (semi-auto: one shot
    /// per press); the `FullAuto` card stat turns it on.
    pub auto: bool,
}

impl Default for Gun {
    fn default() -> Self {
        Self {
            archetype: 0,
            fire_interval: 0.5,
            ammo_max: 3,
            reload_time: 1.6,
            bullets_per_shot: 1,
            spread: 0.0,
            jitter: 0.01,
            auto: false,
        }
    }
}

impl Gun {
    /// Backward speed the shooter gets per shot. Slow guns kick hardest; rapid fire
    /// adds up to about the same push per second without launching the shooter.
    pub fn recoil_speed(&self) -> f32 {
        (BASE_RECOIL * self.fire_interval / 0.5).clamp(0.2, MAX_BASE_RECOIL)
    }
}

/// Recoil of the starting gun (m/s) and the most any gun has without recoil cards.
pub const BASE_RECOIL: f32 = 3.5;
const MAX_BASE_RECOIL: f32 = 6.0;

/// Slowing down from faster than you can run (knockback, recoil, wall jumps, dashes),
/// or letting go of the stick in the air: momentum carries instead of stopping dead.
const GROUND_SLIDE: f32 = 50.0;
const AIR_DRAG: f32 = 24.0;
/// Holding jump near the top of the arc floats: gravity factor below this rise/fall speed.
const APEX_SPEED: f32 = 2.5;
const APEX_GRAVITY: f32 = 0.75;

/// How long a semi-auto press waits for the gun to come off cooldown (s).
pub const FIRE_BUFFER: f32 = 0.15;

pub const PLAYER_HALF: Vec2 = Vec2::new(0.45, 0.45);
pub const PLAYER_HIT_RADIUS: f32 = crate::projectile::HIT_RADIUS;
/// Standard held-block cooldown.
pub const BLOCK_COOLDOWN: f32 = 3.0;
/// Parry cooldowns at the standard block cooldown (they scale with it).
pub const PARRY_CD_SUCCESS: f32 = 1.5;
pub const PARRY_CD_WHIFF: f32 = 4.5;
/// A full shield meter sustains a held block for this long.
pub const SHIELD_SECONDS: f32 = 1.6;
pub const SHIELD_REGEN: f32 = 0.6;
/// Cloaked players are visible to anyone this close (m).
pub const CLOAK_REVEAL: f32 = 3.0;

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
    /// Normal of the ground under us (straight up on flat ground and in the air).
    pub ground_n: Vec2,
    /// -1 = touching wall on the left, 1 = right, 0 = none.
    pub wall: i8,
    pub coyote: f32,
    pub jump_buffer: f32,
    pub air_jumps_left: u8,
    pub prev_buttons: u8,
    // --- defence ---
    /// Remaining parry (reflect) window.
    pub parry_timer: f32,
    /// A projectile was parried during the current window.
    pub parry_success: bool,
    /// Held block active (sustained while the key is held and the meter lasts).
    pub guarding: bool,
    /// Shield meter 0..1.
    pub shield: f32,
    /// Remaining cooldown before the defensive key works again.
    pub block_cooldown: f32,
    // --- weapon ---
    pub fire_cooldown: f32,
    /// Semi-auto press buffer: a press that lands while the gun is still cooling
    /// down fires as soon as it can, within [`FIRE_BUFFER`] seconds.
    pub fire_buffer: f32,
    pub ammo: u16,
    pub reload_timer: f32,
    /// Next-shot empowerment (Kinetic Battery).
    pub charge_damage: f32,
    pub charge_size: f32,
    // --- ability slot ---
    pub ability_charges: u8,
    pub ability_max: u8,
    pub ability_cooldown: f32,
    /// Seconds until the next charge comes back (0 when full).
    pub ability_recharge: f32,
    pub dash_timer: f32,
    pub dash_dir: Vec2,
    pub dash_start: Vec2,
    /// Bullets pass through while > 0.
    pub intangible: f32,
    /// Grapple anchor and remaining pull time.
    pub grapple: Option<Vec2>,
    pub grapple_timer: f32,
    /// Phase Anchor position and remaining window.
    pub anchor: Option<Vec2>,
    pub anchor_timer: f32,
    pub anchor_used: bool,
    // --- match ---
    /// Team id. Free-for-all: the player's own index (everyone is their own team).
    pub team: u8,
    /// Seconds until a dead player respawns (0 = not respawning).
    pub respawn_timer: f32,
    pub score: u32,
    /// Picked cards (indices into the match's `CardPool`), in pick order.
    pub cards: Vec<u16>,
    // --- statuses ---
    /// Movement slow 0..1 and its remaining time.
    pub slow: f32,
    pub slow_timer: f32,
    /// Movement speed-up (0.5 = +50%) and its remaining time (`Haste` cards).
    pub haste: f32,
    pub haste_timer: f32,
    /// Damage over time, remaining time, and who applied it (kill credit).
    pub burn_dps: f32,
    pub burn_timer: f32,
    pub burn_by: u8,
    /// Frozen: no movement, aim or actions.
    pub freeze_timer: f32,
    /// Immune to explosions and area hazards.
    pub aoe_immune: f32,
    /// Last player that damaged us (kill credit).
    pub last_hit_by: u8,
    /// Seconds until a ghost ping is available (eliminated, 3+ players).
    pub ghost_cooldown: f32,
    /// Body scale from cards (hitbox and look; the movement box never changes).
    pub size: f32,
    /// Invisible while > 0 (seconds). Firing ends it.
    pub cloak: f32,
    /// Delayed damage still to be taken, and who dealt it (kill credit).
    pub pending_dmg: f32,
    pub pending_by: u8,
    /// Revives per life from cards, and how many are left this life.
    pub revives: u8,
    pub revives_left: u8,
    pub tuning: MoveTuning,
    pub gun: Gun,
}

impl Player {
    /// Overwrite `self` with `o` without allocating (reuses the `cards` buffer).
    /// Used by rollback snapshots.
    pub fn copy_from(&mut self, o: &Player) {
        let mut cards = std::mem::take(&mut self.cards);
        cards.clone_from(&o.cards);
        *self = Player { cards, ..*o };
    }
}

/// Things that happened to a player this tick (turned into events by the world).
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerTickOut {
    pub jumped: bool,
    pub wall_jumped: bool,
    pub landed: Option<f32>,
    pub fire: bool,
    /// Defensive key pressed: parry window opened.
    pub parry_started: bool,
    /// The parry window turned into a held block.
    pub guard_started: bool,
    /// Ability key pressed with a charge available (world performs it).
    pub ability: bool,
    /// Phase Dash finished this tick.
    pub dash_ended: bool,
    /// The magazine refilled this tick.
    pub reloaded: bool,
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
            ground_n: Vec2::Y,
            wall: 0,
            coyote: 0.0,
            jump_buffer: 0.0,
            air_jumps_left: 0,
            prev_buttons: 0,
            parry_timer: 0.0,
            parry_success: false,
            guarding: false,
            shield: 1.0,
            block_cooldown: 0.0,
            fire_cooldown: 0.0,
            fire_buffer: 0.0,
            ammo: gun.ammo_max,
            reload_timer: 0.0,
            charge_damage: 1.0,
            charge_size: 1.0,
            ability_charges: 0,
            ability_max: 0,
            ability_cooldown: 8.0,
            ability_recharge: 0.0,
            dash_timer: 0.0,
            dash_dir: Vec2::ZERO,
            dash_start: pos,
            intangible: 0.0,
            grapple: None,
            grapple_timer: 0.0,
            anchor: None,
            anchor_timer: 0.0,
            anchor_used: false,
            team: index,
            respawn_timer: 0.0,
            score: 0,
            cards: Vec::new(),
            slow: 0.0,
            slow_timer: 0.0,
            haste: 0.0,
            haste_timer: 0.0,
            burn_dps: 0.0,
            burn_timer: 0.0,
            burn_by: u8::MAX,
            freeze_timer: 0.0,
            aoe_immune: 0.0,
            last_hit_by: u8::MAX,
            ghost_cooldown: 0.0,
            size: 1.0,
            cloak: 0.0,
            pending_dmg: 0.0,
            pending_by: u8::MAX,
            revives: 0,
            revives_left: 0,
            tuning: MoveTuning::default(),
            gun,
        }
    }

    pub fn respawn(&mut self, pos: Vec2) {
        self.pos = pos;
        self.prev = pos;
        self.vel = Vec2::ZERO;
        self.ground_n = Vec2::Y;
        self.hp = self.max_hp;
        self.alive = true;
        self.respawn_timer = 0.0;
        self.parry_timer = 0.0;
        self.parry_success = false;
        self.guarding = false;
        self.shield = 1.0;
        self.block_cooldown = 0.0;
        self.fire_cooldown = 0.0;
        self.fire_buffer = 0.0;
        self.ammo = self.gun.ammo_max;
        self.reload_timer = 0.0;
        self.charge_damage = 1.0;
        self.charge_size = 1.0;
        self.ability_charges = self.ability_max;
        self.ability_recharge = 0.0;
        self.dash_timer = 0.0;
        self.intangible = 0.0;
        self.grapple = None;
        self.grapple_timer = 0.0;
        self.anchor = None;
        self.anchor_timer = 0.0;
        self.anchor_used = false;
        self.slow = 0.0;
        self.slow_timer = 0.0;
        self.haste = 0.0;
        self.haste_timer = 0.0;
        self.burn_dps = 0.0;
        self.burn_timer = 0.0;
        self.burn_by = u8::MAX;
        self.freeze_timer = 0.0;
        self.aoe_immune = 0.0;
        self.last_hit_by = u8::MAX;
        self.cloak = 0.0;
        self.pending_dmg = 0.0;
        self.pending_by = u8::MAX;
        self.revives_left = self.revives;
        self.jump_buffer = 0.0;
        self.coyote = 0.0;
    }

    /// Parry window or held block: incoming bullets are reflected / absorbed.
    #[inline]
    pub fn blocking(&self) -> bool {
        self.parry_timer > 0.0 || self.guarding
    }

    /// Body hit radius (bullets, blasts, lasers), scaled by [`Player::size`].
    #[inline]
    pub fn hit_radius(&self) -> f32 {
        PLAYER_HIT_RADIUS * self.size
    }

    /// Cloaked: can an opponent `dist2` (squared metres) away see this player?
    /// Within [`CLOAK_REVEAL`] they always can.
    #[inline]
    pub fn visible_at(&self, dist2: f32) -> bool {
        self.cloak <= 0.0 || dist2 < CLOAK_REVEAL * CLOAK_REVEAL
    }

    #[inline]
    pub fn parrying(&self) -> bool {
        self.parry_timer > 0.0
    }

    /// Scale applied to parry cooldowns by block-cooldown cards and laws.
    fn cd_scale(&self) -> f32 {
        self.tuning.block_cooldown / BLOCK_COOLDOWN
    }

    /// Movement + timers. Firing and abilities are resolved by the world.
    pub fn step(&mut self, input: PlayerInput, map: &Map, props: &[Rect], gravity: f32) -> PlayerTickOut {
        let mut out = PlayerTickOut::default();
        let dt = DT;
        let t = self.tuning; // plain data, no heap

        // Frozen players keep physics but lose all control.
        let frozen = self.freeze_timer > 0.0;
        if frozen {
            self.freeze_timer = (self.freeze_timer - dt).max(0.0);
        }
        let input = if frozen { PlayerInput { aim: ss_core::dmath::dir_to_aim(self.aim), ..Default::default() } } else { input };
        let pressed = input.buttons & !self.prev_buttons;
        let released = !input.buttons & self.prev_buttons;
        self.prev_buttons = input.buttons;

        if !frozen {
            self.aim = ss_core::dmath::aim_to_dir(input.aim);
        }

        // Timers.
        self.block_cooldown = (self.block_cooldown - dt).max(0.0);
        self.fire_cooldown = (self.fire_cooldown - dt).max(0.0);
        self.coyote = (self.coyote - dt).max(0.0);
        self.jump_buffer = (self.jump_buffer - dt).max(0.0);
        self.aoe_immune = (self.aoe_immune - dt).max(0.0);
        self.intangible = (self.intangible - dt).max(0.0);
        self.ghost_cooldown = (self.ghost_cooldown - dt).max(0.0);
        if self.cloak > 0.0 {
            self.cloak = (self.cloak - dt).max(0.0);
        }
        if self.anchor_timer > 0.0 {
            self.anchor_timer -= dt;
            if self.anchor_timer <= 0.0 {
                self.anchor_timer = 0.0;
                self.anchor = None;
            }
        }
        if self.reload_timer > 0.0 {
            self.reload_timer -= dt;
            if self.reload_timer <= 0.0 {
                self.reload_timer = 0.0;
                self.ammo = self.gun.ammo_max;
                out.reloaded = true;
            }
        }
        if self.haste_timer > 0.0 {
            self.haste_timer = (self.haste_timer - dt).max(0.0);
            if self.haste_timer == 0.0 {
                self.haste = 0.0;
            }
        }
        if self.slow_timer > 0.0 {
            self.slow_timer = (self.slow_timer - dt).max(0.0);
            if self.slow_timer == 0.0 {
                self.slow = 0.0;
            }
        }
        // Ability charges come back one at a time.
        if self.ability_charges < self.ability_max {
            self.ability_recharge -= dt;
            if self.ability_recharge <= 0.0 {
                self.ability_charges += 1;
                self.ability_recharge = if self.ability_charges < self.ability_max { self.ability_cooldown } else { 0.0 };
            }
        }

        // Defence: tap = parry window, hold past the window = sustained block.
        let block_held = input.held(button::BLOCK);
        if pressed & button::BLOCK != 0 && self.block_cooldown <= 0.0 && !self.blocking() {
            self.parry_timer = t.parry_window;
            self.parry_success = false;
            out.parry_started = true;
        }
        if self.parry_timer > 0.0 {
            self.parry_timer -= dt;
            if self.parry_timer <= 0.0 {
                self.parry_timer = 0.0;
                if self.parry_success {
                    self.block_cooldown = PARRY_CD_SUCCESS * self.cd_scale();
                } else if block_held && self.shield > 0.0 {
                    self.guarding = true;
                    out.guard_started = true;
                } else {
                    self.block_cooldown = PARRY_CD_WHIFF * self.cd_scale();
                }
            }
        } else if self.guarding {
            self.shield -= dt / SHIELD_SECONDS;
            if !block_held || self.shield <= 0.0 {
                self.shield = self.shield.max(0.0);
                self.guarding = false;
                self.block_cooldown = t.block_cooldown;
            }
        } else {
            self.shield = (self.shield + SHIELD_REGEN * dt).min(1.0);
        }

        // Ability request.
        if pressed & button::ABILITY != 0 && self.ability_charges > 0 && self.dash_timer <= 0.0 {
            self.ability_charges -= 1;
            if self.ability_recharge <= 0.0 {
                self.ability_recharge = self.ability_cooldown;
            }
            out.ability = true;
        }

        // Fire request (world spawns the bullets).
        // Semi-auto (default) fires once per press; a press during the cooldown is
        // buffered briefly. Full auto fires while the button is held.
        if pressed & button::FIRE != 0 {
            self.fire_buffer = FIRE_BUFFER;
        } else {
            self.fire_buffer = (self.fire_buffer - dt).max(0.0);
        }
        let want_fire = if self.gun.auto { input.held(button::FIRE) } else { self.fire_buffer > 0.0 };
        if want_fire && self.fire_cooldown <= 0.0 && self.ammo > 0 && self.reload_timer <= 0.0 {
            out.fire = true;
            self.fire_buffer = 0.0;
            self.fire_cooldown = self.gun.fire_interval;
            self.ammo -= 1;
            if self.ammo == 0 {
                self.reload_timer = self.gun.reload_time;
            }
        }

        // Phase Dash overrides normal movement.
        if self.dash_timer > 0.0 {
            self.dash_timer -= dt;
            self.vel = self.dash_dir * DASH_SPEED;
            self.dash_move(map, props, self.vel * dt);
            if self.dash_timer <= 0.0 {
                self.dash_timer = 0.0;
                self.vel *= 0.35;
                self.finish_dash(map, props);
                out.dash_ended = true;
            }
            self.update_contacts(map, props, &t, 0.0, true, &mut out);
            return out;
        }

        // Horizontal.
        let mx = input.move_x.clamp(-1, 1) as f32;
        let mut target = mx * t.run_speed * (1.0 - self.slow.clamp(0.0, 0.9));
        if self.haste > 0.0 {
            target *= 1.0 + self.haste;
        }
        // `carried`: moving with (or without) the stick, faster than it asks for.
        let carried = self.vel.x.abs() > target.abs() && self.vel.x * target >= 0.0;
        let accel = match (self.grounded, carried) {
            (true, true) if self.vel.x.abs() > t.run_speed => t.ground_accel.min(GROUND_SLIDE),
            (true, _) => t.ground_accel,
            (false, true) => t.air_accel.min(AIR_DRAG),
            (false, false) => t.air_accel,
        };
        self.vel.x = approach(self.vel.x, target, accel * dt);

        // Gravity + wall slide.
        let floating = !self.grounded && input.held(button::JUMP) && self.vel.y.abs() < APEX_SPEED;
        self.vel.y -= gravity * dt * if floating { APEX_GRAVITY } else { 1.0 };
        if self.wall != 0 && !self.grounded && mx == self.wall as f32 && self.vel.y < -t.wall_slide {
            self.vel.y = -t.wall_slide;
        }
        if self.grapple.is_none() {
            self.vel.y = self.vel.y.max(-t.max_fall);
        }

        // Jumping (also cancels a grapple).
        if pressed & button::JUMP != 0 {
            self.jump_buffer = t.jump_buffer;
            self.grapple = None;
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

        // Move + collide, axis separated.
        let fall_speed = -self.vel.y;
        let was_grounded = self.grounded;
        if map.tilted.is_empty() {
            self.move_axis(map, props, Vec2::new(self.vel.x * dt, 0.0));
            self.move_axis(map, props, Vec2::new(0.0, self.vel.y * dt));
        } else {
            self.move_on_slopes(map, props, was_grounded && !out.jumped);
        }
        self.update_contacts(map, props, &t, fall_speed, was_grounded, &mut out);
        out
    }

    /// Start a Phase Dash toward `dir`.
    pub fn start_dash(&mut self, dir: Vec2) {
        self.dash_dir = ss_core::dmath::normalize_or(dir, self.aim);
        self.dash_timer = DASH_TIME;
        self.dash_start = self.pos;
        self.intangible = DASH_INTANGIBLE;
        self.grapple = None;
    }

    fn update_contacts(&mut self, map: &Map, props: &[Rect], t: &MoveTuning, fall_speed: f32, was_grounded: bool, out: &mut PlayerTickOut) {
        let probe = 0.04;
        // Flat blocks are probed with the body's square, tilted ones with its circle.
        let flat_hits = |c: Vec2, h: Vec2| map.rects.iter().chain(props).any(|r| r.overlaps_aabb(c, h));
        let hits = |c: Vec2, h: Vec2| flat_hits(c, h) || map.tilted.iter().any(|t| touches_side(t, c));
        self.ground_n = Vec2::Y;
        self.grounded = self.vel.y <= 0.0 && flat_hits(self.pos - Vec2::new(0.0, probe), PLAYER_HALF - Vec2::new(0.02, 0.0));
        self.wall = if hits(self.pos + Vec2::new(probe, 0.0), PLAYER_HALF - Vec2::new(0.0, 0.05)) {
            1
        } else if hits(self.pos - Vec2::new(probe, 0.0), PLAYER_HALF - Vec2::new(0.0, 0.05)) {
            -1
        } else {
            0
        };
        if !self.grounded && self.vel.y <= 0.0 {
            for t in &map.tilted {
                let mut q = self.pos - Vec2::new(0.0, probe);
                if let Some(n) = t.push_circle_out(&mut q, PLAYER_HALF.x)
                    && n.y >= WALKABLE_NY
                    && (!self.grounded || n.y > self.ground_n.y)
                {
                    self.grounded = true;
                    self.ground_n = n;
                }
            }
        }
        if self.grounded {
            self.coyote = t.coyote;
            self.air_jumps_left = t.air_jumps;
            if !was_grounded {
                out.landed = Some(fall_speed.max(0.0));
            }
        }
    }

    /// Dash movement: phases through walls no thicker than `DASH_MAX_WALL` along the
    /// dash; anything thicker (the arena shell) stops the dash like a normal wall.
    fn dash_move(&mut self, map: &Map, props: &[Rect], delta: Vec2) {
        let next = self.pos + delta;
        let horizontal = self.dash_dir.x.abs() >= self.dash_dir.y.abs();
        let thick = map.rects.iter().chain(props.iter()).any(|r| {
            r.overlaps_aabb(next, PLAYER_HALF) && {
                let t = if horizontal { r.max.x - r.min.x } else { r.max.y - r.min.y };
                t > DASH_MAX_WALL
            }
        }) || map.tilted.iter().any(|t| t.half.min_element() * 2.0 > DASH_MAX_WALL && t.overlaps_circle(next, PLAYER_HALF.x));
        if thick {
            self.dash_timer = 0.0;
            if !map.tilted.is_empty() {
                return; // stays put this tick; normal movement takes over
            }
            self.move_axis(map, props, Vec2::new(delta.x, 0.0));
            self.move_axis(map, props, Vec2::new(0.0, delta.y));
        } else {
            self.pos = next;
        }
    }

    /// If the dash ended inside geometry, continue along the dash until free
    /// (up to 1.5 m); failing that, rewind to where the dash started.
    fn finish_dash(&mut self, map: &Map, props: &[Rect]) {
        let inside = |p: Vec2| map.body_hits(p) || props.iter().any(|r| r.overlaps_aabb(p, PLAYER_HALF));
        if !inside(self.pos) {
            return;
        }
        for k in 1..=15 {
            let p = self.pos + self.dash_dir * (0.1 * k as f32);
            if !inside(p) {
                self.pos = p;
                return;
            }
        }
        self.pos = self.dash_start;
        self.vel = Vec2::ZERO;
    }

    /// Movement on maps with tilted blocks. Against those the body is a circle: it walks
    /// up and down gentle slopes at running speed, slides along steep ones and glances
    /// off undersides. Flat blocks and boxes still collide axis by axis.
    fn move_on_slopes(&mut self, map: &Map, props: &[Rect], stick: bool) {
        let r = PLAYER_HALF.x;
        let start = self.pos;
        // Same speed along a slope as on the flat.
        let along = if stick { self.ground_n.y } else { 1.0 };
        let (vx, dx) = (self.vel.x, self.vel.x * along * DT);
        self.move_axis(map, props, Vec2::new(dx, 0.0));
        // Where a slope meets a platform the platform's corner pokes out a little: step onto it.
        if stick && vx != 0.0 && self.vel.x == 0.0 {
            let to = Vec2::new(start.x + dx, self.pos.y);
            let lip = map
                .rects
                .iter()
                .chain(props)
                .filter(|b| b.overlaps_aabb(to, PLAYER_HALF))
                .map(|b| b.max.y + PLAYER_HALF.y)
                .fold(to.y, f32::max);
            let up = Vec2::new(to.x, lip + 1e-3);
            if self.ground_n.y < 0.999
                && lip - to.y <= STEP_UP + 1e-3
                && !map.body_hits(up)
                && !props.iter().any(|b| b.overlaps_aabb(up, PLAYER_HALF))
            {
                self.pos = up;
                self.vel.x = vx;
            }
        }
        self.slide_off_tilted(map);
        self.move_axis(map, props, Vec2::new(0.0, self.vel.y * DT));
        self.slide_off_tilted(map);
        // Walking downhill (or off a platform onto a slope): stay on the ground.
        if stick && self.vel.y <= 0.0 && !self.on_flat(map, props) {
            let mut q = self.pos - Vec2::new(0.0, STEP_UP);
            let mut n = Vec2::ZERO;
            for _ in 0..4 {
                for t in &map.tilted {
                    if let Some((lift, m)) = lift_out(t, q, r) {
                        q.y += lift;
                        n = m;
                    }
                }
            }
            let blocked = map.body_hits(q + Vec2::new(0.0, 1e-3)) || props.iter().any(|b| b.overlaps_aabb(q, PLAYER_HALF));
            if n.y >= WALKABLE_NY && q.y <= self.pos.y + 0.01 && !blocked {
                self.pos = q;
                self.vel.y = 0.0;
            }
        }
        // Wedged between a slope and something flat: don't move at all.
        let flat_overlap = |p: Vec2| map.rects.iter().chain(props).any(|b| b.overlaps_aabb(p, PLAYER_HALF - Vec2::splat(1e-3)));
        if flat_overlap(self.pos) && !flat_overlap(start) {
            self.pos = start;
            self.vel = Vec2::ZERO;
        }
    }

    fn on_flat(&self, map: &Map, props: &[Rect]) -> bool {
        let (c, h) = (self.pos - Vec2::new(0.0, 0.04), PLAYER_HALF - Vec2::new(0.02, 0.0));
        map.rects.iter().chain(props).any(|r| r.overlaps_aabb(c, h))
    }

    /// Push the body out of tilted blocks: straight up from walkable ground (so nobody
    /// creeps downhill), along the normal otherwise, losing only the speed into it.
    fn slide_off_tilted(&mut self, map: &Map) {
        for _ in 0..3 {
            let mut touched = false;
            for t in &map.tilted {
                let mut q = self.pos;
                let Some(n) = t.push_circle_out(&mut q, PLAYER_HALF.x) else { continue };
                touched = true;
                let into = self.vel.dot(n);
                if n.y >= WALKABLE_NY && self.vel.y <= 0.0 {
                    self.pos.y += lift_out(t, self.pos, PLAYER_HALF.x).map_or(0.0, |(l, _)| l);
                    self.vel.y = 0.0;
                } else {
                    self.pos = q;
                    if into < 0.0 {
                        self.vel -= n * into;
                    }
                }
            }
            if !touched {
                break;
            }
        }
    }

    fn move_axis(&mut self, map: &Map, props: &[Rect], delta: Vec2) {
        self.pos += delta;
        let h = PLAYER_HALF;
        for r in map.rects.iter().chain(props.iter()) {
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

/// Highest lip a slope may leave at its ends that walking still climbs, and how far down
/// the ground may drop away in one tick with the feet staying on it (m). At most the
/// body's radius, so its centre never passes a surface.
const STEP_UP: f32 = 0.45;

/// How far straight up a circle must go to clear a tilted block, and the contact normal
/// (`None` when they don't overlap, or it is touched from below).
fn lift_out(t: &crate::map::Tilted, p: Vec2, r: f32) -> Option<(f32, Vec2)> {
    let mut q = p;
    let n = t.push_circle_out(&mut q, r)?;
    (n.y > 0.1).then(|| ((q - p).length() / n.y, n))
}

/// A near-vertical face of `t` touches the body at `c`: something to wall-slide on.
fn touches_side(t: &crate::map::Tilted, c: Vec2) -> bool {
    let mut q = c;
    t.push_circle_out(&mut q, PLAYER_HALF.x).is_some_and(|n| n.x.abs() > 0.85)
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
            p.step(input, map, &[], 38.0);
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
            p.step(jump, &map, &[], 38.0);
            peak = peak.max(p.pos.y);
        }
        let h = peak - y0;
        assert!(h > 2.5 && h < 3.6, "jump height {h}");
    }

    #[test]
    fn knockback_carries_in_the_air_and_slides_on_the_ground() {
        let map = Map::foundry();
        // Launched sideways in mid-air with no input: still moving after a quarter second.
        let mut p = Player::new(0, Vec2::new(10.0, 16.0));
        p.vel = Vec2::new(12.0, 8.0);
        run(&mut p, &map, PlayerInput::default(), 30);
        assert!(p.vel.x > 4.0, "momentum should carry: {:?}", p.vel);
        // Steering against it still brakes at full air control.
        let mut q = Player::new(0, Vec2::new(10.0, 16.0));
        q.vel = Vec2::new(12.0, 8.0);
        run(&mut q, &map, PlayerInput { move_x: -1, ..Default::default() }, 30);
        assert!(q.vel.x < 0.0, "the stick wins over knockback: {:?}", q.vel);
        // Letting go of the stick at running speed on the ground stops quickly.
        let mut g = Player::new(0, Vec2::new(14.0, 1.45));
        run(&mut g, &map, PlayerInput::default(), 10);
        g.vel.x = g.tuning.run_speed;
        run(&mut g, &map, PlayerInput::default(), 15);
        assert_eq!(g.vel.x, 0.0);
    }

    #[test]
    fn slow_guns_kick_harder_than_fast_ones() {
        let slow = Gun::default();
        let fast = Gun { fire_interval: 0.05, ..slow };
        assert_eq!(slow.recoil_speed(), BASE_RECOIL);
        assert!(fast.recoil_speed() < 1.0);
        assert!(Gun { fire_interval: 5.0, ..slow }.recoil_speed() <= MAX_BASE_RECOIL);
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
        p.step(jump, &map, &[], 38.0);
        assert!(p.vel.x > 0.0 && p.vel.y > 0.0, "wall jump pushes away: {:?}", p.vel);
    }

    #[test]
    fn tap_is_parry_and_whiff_costs_more() {
        let map = Map::foundry();
        let mut p = Player::new(0, Vec2::new(14.0, 1.45));
        let tap = PlayerInput { buttons: button::BLOCK, ..Default::default() };
        p.step(tap, &map, &[], 38.0);
        assert!(p.parrying());
        run(&mut p, &map, PlayerInput::default(), 40);
        assert!(!p.blocking());
        assert!((p.block_cooldown - (PARRY_CD_WHIFF - 40.0 * DT + p.tuning.parry_window)).abs() < 0.05, "cd {}", p.block_cooldown);
    }

    #[test]
    fn hold_becomes_block_and_drains_shield() {
        let map = Map::foundry();
        let mut p = Player::new(0, Vec2::new(14.0, 1.45));
        let hold = PlayerInput { buttons: button::BLOCK, ..Default::default() };
        run(&mut p, &map, hold, 60);
        assert!(p.guarding && !p.parrying());
        assert!(p.shield < 1.0);
        // The meter runs out eventually even if held forever, then the cooldown starts.
        let mut ticks = 0;
        while p.guarding && ticks < 600 {
            p.step(hold, &map, &[], 38.0);
            ticks += 1;
        }
        assert!(!p.guarding, "meter never ran out");
        assert!((ticks as f32 * DT) < SHIELD_SECONDS + 0.1);
        assert!(p.block_cooldown > 0.0);
    }

    #[test]
    fn dash_phases_through_platform_but_not_shell() {
        let map = Map::foundry();
        // Below the 0.6 m centre shelf (y 9.2..9.8): dash straight up through it.
        let mut p = Player::new(0, Vec2::new(20.0, 8.5));
        p.start_dash(Vec2::Y);
        run(&mut p, &map, PlayerInput::default(), 30);
        assert!(p.pos.y > 9.8, "should be above the shelf: {:?}", p.pos);
        // Into the 1 m left shell wall: stopped.
        let mut q = Player::new(0, Vec2::new(2.0, 18.0));
        q.start_dash(Vec2::NEG_X);
        run(&mut q, &map, PlayerInput::default(), 30);
        assert!(q.pos.x >= 1.0 + PLAYER_HALF.x - 1e-3, "must not leave the arena: {:?}", q.pos);
    }
}
