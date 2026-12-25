//! Deterministic bot that produces [`PlayerInput`]s.
//!
//! It is an *input producer*: it only reads the world and returns input, so it
//! works the same for local play, headless benchmarks, replays and the Survival
//! horde (which the sim drives itself). Everything it does is a pure function of
//! the world and its own seeded RNG: no clocks, no heap, no trig outside
//! `dmath`, so two machines running the same bots stay bit-identical.
//!
//! Each tick it:
//! - picks a target (sticky, prefers enemies it can see and that are hurt),
//! - plans a destination: a preferred range from the target, cover while it
//!   reloads (Hard+), the objective in modes, away from a bomb carrier,
//! - walks there across platforms: it finds a ledge it can jump onto when the
//!   goal is higher, walks off the near edge when it is lower, hops low walls
//!   and boxes, wall-jumps, and uses air jumps and a Grapple when it has them,
//! - checks the next half second against every sawblade's track and picks the
//!   move that keeps clear, refuses to drop onto a blade, and keeps away from
//!   explosive barrels when it is hurt,
//! - aims with lead and bullet-drop compensation, holds fire without a clear
//!   line (unless its bullets bounce or home), shoots barrels next to enemies,
//!   and (Hard+) stops shooting into a parry,
//! - parries from the real time-to-impact of incoming bullets and holds a
//!   block against a stream, and uses its ability for what it is for,
//! - drafts cards by value (stats, class synergy, ability fit) and votes.
//!
//! [`Difficulty`] scales reaction, accuracy, parry rate and how much of that it uses.

use glam::Vec2;
use ss_core::dmath;
use ss_core::rng::Pcg32;

use crate::MAX_PLAYERS;
use crate::abilities::{AbilityKind, DASH_SPEED, DASH_TIME};
use crate::cards::{Card, CardKind, Modifier, Rarity, Stat};
use crate::entities::BARREL_RADIUS;
use crate::map::{Rect, Tilted, seg_hits_rect};
use crate::player::{PLAYER_HALF, Player, PlayerInput, button};
use crate::projectile::meta_owner;
use crate::world::{RoundPhase, World};
use ss_core::time::TICK_HZ;

/// How well a bot plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Difficulty {
    /// Wanders, sprays, parries now and then, drafts mostly at random.
    Easy,
    /// The default: solid movement, decent aim, avoids hazards.
    #[default]
    Normal,
    /// Leads its shots, parries most bullets, uses cover and barrels.
    Hard,
    /// Near-perfect reactions and aim.
    Expert,
}

impl Difficulty {
    pub const ALL: [Difficulty; 4] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard, Difficulty::Expert];

    /// 0 = Easy .. 3 = Expert (values past 3 clamp to Expert).
    pub fn from_index(i: u8) -> Self {
        Self::ALL[(i as usize).min(3)]
    }

    pub fn index(self) -> u8 {
        self as u8
    }

    pub fn label(self) -> &'static str {
        match self {
            Difficulty::Easy => "EASY",
            Difficulty::Normal => "NORMAL",
            Difficulty::Hard => "HARD",
            Difficulty::Expert => "EXPERT",
        }
    }

    fn skill(self) -> Skill {
        match self {
            Difficulty::Easy => Skill {
                parry_chance: 0.25,
                parry_lead: 0.05,
                react: 0.2,
                scan_bullets: false,
                aim_noise: 0.2,
                lead: 0.0,
                burst_chance: 0.025,
                burst_len: 18,
                saw_margin: 0.35,
                saw_horizon: 2,
                cover: false,
                barrels: false,
                respect_parry: false,
                smart_ability: false,
                pick_noise: 4.0,
                discipline: 0.0,
                dodge: 0.0,
            },
            Difficulty::Normal => Skill {
                parry_chance: 0.75,
                parry_lead: 0.1,
                react: 0.08,
                scan_bullets: true,
                aim_noise: 0.08,
                lead: 0.5,
                burst_chance: 0.06,
                burst_len: 22,
                saw_margin: 0.8,
                saw_horizon: 5,
                cover: false,
                barrels: true,
                respect_parry: false,
                smart_ability: true,
                pick_noise: 0.8,
                discipline: 0.5,
                dodge: 0.4,
            },
            Difficulty::Hard => Skill {
                parry_chance: 0.9,
                parry_lead: 0.12,
                react: 0.06,
                scan_bullets: true,
                aim_noise: 0.04,
                lead: 0.85,
                burst_chance: 0.12,
                burst_len: 28,
                saw_margin: 1.0,
                saw_horizon: 6,
                cover: true,
                barrels: true,
                respect_parry: true,
                smart_ability: true,
                pick_noise: 0.3,
                discipline: 0.85,
                dodge: 0.8,
            },
            Difficulty::Expert => Skill {
                parry_chance: 0.98,
                parry_lead: 0.13,
                react: 0.0,
                scan_bullets: true,
                aim_noise: 0.015,
                lead: 1.0,
                burst_chance: 1.0,
                burst_len: 30,
                saw_margin: 1.2,
                saw_horizon: 7,
                cover: true,
                barrels: true,
                respect_parry: true,
                smart_ability: true,
                pick_noise: 0.05,
                discipline: 1.0,
                dodge: 1.0,
            },
        }
    }
}

/// Tunables per [`Difficulty`].
#[derive(Clone, Copy, Debug)]
struct Skill {
    /// Chance to answer an incoming bullet with a parry (rolled once per threat).
    parry_chance: f32,
    /// Parry this long (s) before a bullet lands.
    parry_lead: f32,
    /// Read the projectile pool for time-to-impact (otherwise the sim's short-range threat count).
    scan_bullets: bool,
    /// Aim error (radians, rolled per burst).
    aim_noise: f32,
    /// Fraction of the target's velocity to lead by.
    lead: f32,
    /// Reaction lag (s): aims where the target was this long ago.
    react: f32,
    /// Per-tick chance to start a burst when the shot is on.
    burst_chance: f32,
    burst_len: u32,
    /// Clearance (m) kept from sawblades.
    saw_margin: f32,
    /// Look-ahead samples (0.1 s apart) for sawblades.
    saw_horizon: u8,
    /// Hide behind boxes and walls while reloading / hurt.
    cover: bool,
    /// Shoot barrels next to enemies.
    barrels: bool,
    /// Hold fire into a parry or held block.
    respect_parry: bool,
    /// Use the ability for what it does (else: now and then near the enemy).
    smart_ability: bool,
    /// Random spread added to card values (bigger = closer to a random pick).
    pick_noise: f32,
    /// Chance to hold bursts while the target can parry (bait single shots instead).
    discipline: f32,
    /// Chance to jump a bullet it can't block.
    dodge: f32,
}

/// Maximum projectiles read per tick for time-to-impact (bounded cost in floods;
/// past it the sim's own short-range threat count still triggers parries).
const SCAN_CAP: usize = 4096;
/// Ignore bullets further than this when scanning.
const SCAN_RANGE: f32 = 14.0;

#[derive(Clone, Copy, Debug)]
pub struct Bot {
    rng: Pcg32,
    difficulty: Difficulty,
    strafe: i8,
    strafe_ticks: u32,
    fire_hold: u32,
    /// Aim error for the current burst (radians).
    aim_err: f32,
    /// (round, kind) of the menu we last chose a target for, and that target.
    menu_key: (u32, u8),
    menu_target: u8,
    menu_delay: u32,
    /// Current target and how long until we may switch.
    target: u8,
    target_lock: u32,
    /// The parry decision for the current threat, valid until `parry_until`.
    parry_yes: bool,
    /// Dodge (jump) the current threat when the block is down.
    dodge_yes: bool,
    parry_until: u64,
    /// Stuck detection: where we were, and for how many ticks we've barely moved.
    last_x: f32,
    stuck: u32,
    /// Ticks to keep pressing jump (unsticking).
    unstick: u32,
    /// Open maps: ticks since the target was last close and in sight, and ticks left of wandering
    /// off to find another angle (sign = direction).
    blind: u32,
    roam: i32,
}

/// One standable surface: a solid's top edge.
#[derive(Clone, Copy, Debug)]
struct Surface {
    x0: f32,
    x1: f32,
    top: f32,
    bottom: f32,
}

impl Surface {
    fn of(r: &Rect) -> Self {
        Self { x0: r.min.x, x1: r.max.x, top: r.max.y, bottom: r.min.y }
    }
    /// A gentle slope: its upward face, taken as flat at mid height.
    fn of_slope(t: &Tilted) -> Self {
        let (a, b, _) = t.top_face();
        Self { x0: a.x, x1: b.x, top: (a.y + b.y) * 0.5, bottom: t.bounds().min.y }
    }
    fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    /// The nearest x on the surface a player can stand on.
    fn landing(&self, x: f32) -> f32 {
        let inset = (self.width() * 0.5).min(0.5);
        x.clamp(self.x0 + inset, self.x1 - inset)
    }
}

/// What navigation wants this tick.
#[derive(Clone, Copy, Debug, Default)]
struct Nav {
    move_x: i8,
    jump: bool,
    /// The goal is above what jumping reaches: a grapple point, if any.
    grapple_to: Option<Vec2>,
    /// Climb the wall we're moving into (wall jumps).
    climb: bool,
}

impl Bot {
    /// A Normal bot.
    pub fn new(seed: u64) -> Self {
        Self::with_difficulty(seed, Difficulty::Normal)
    }

    pub fn with_difficulty(seed: u64, difficulty: Difficulty) -> Self {
        Self {
            rng: Pcg32::new(seed, 77),
            difficulty,
            strafe: 1,
            strafe_ticks: 0,
            fire_hold: 0,
            aim_err: 0.0,
            menu_key: (u32::MAX, 0),
            menu_target: 0,
            menu_delay: 0,
            target: u8::MAX,
            target_lock: 0,
            parry_yes: false,
            dodge_yes: false,
            parry_until: 0,
            last_x: f32::MAX,
            stuck: 0,
            unstick: 0,
            blind: 0,
            roam: 0,
        }
    }

    pub fn difficulty(&self) -> Difficulty {
        self.difficulty
    }

    pub fn set_difficulty(&mut self, d: Difficulty) {
        self.difficulty = d;
    }

    // ------------------------------------------------------------------ menus

    /// Navigate a horizontal (wrapping) menu: step the cursor toward the target
    /// the short way on alternate ticks (edges), then confirm.
    fn menu(&mut self, world: &World, kind: u8, n: u8, cursor: u8, ticks: u32, target: impl FnOnce(&mut Self) -> u8) -> PlayerInput {
        if self.menu_key != (world.round, kind) {
            self.menu_key = (world.round, kind);
            self.menu_target = target(self).min(n.saturating_sub(1));
            self.menu_delay = 60 + self.rng.next_u32() % 60;
        }
        let mut input = PlayerInput::default();
        if ticks < self.menu_delay || !world.tick.is_multiple_of(2) {
            return input;
        }
        if cursor != self.menu_target {
            let n = n.max(1) as i32;
            let fwd = (self.menu_target as i32 - cursor as i32).rem_euclid(n);
            input.move_x = if fwd <= n - fwd { 1 } else { -1 };
        } else {
            input.buttons |= button::FIRE;
        }
        input
    }

    /// The offer to draft: the best value, with difficulty-scaled noise.
    fn pick_card(&mut self, world: &World, me: usize, offers: &[u16]) -> u8 {
        let noise = self.difficulty.skill().pick_noise;
        let mut best = (0u8, f32::MIN);
        for (k, &o) in offers.iter().enumerate() {
            let Some(card) = world.cards.cards.get(o as usize) else { continue };
            let v = card_value(world, me, card) + self.rng.signed() * noise;
            if v > best.1 {
                best = (k as u8, v);
            }
        }
        best.0
    }

    // ------------------------------------------------------------------ main

    pub fn think(&mut self, world: &World, me: usize) -> PlayerInput {
        match world.phase {
            RoundPhase::Picking(ps) => {
                if ps.picker as usize == me && ps.chosen.is_none() {
                    let offers = ps.offers;
                    let n = ps.n_offers;
                    return self.menu(world, 0, n, ps.cursor, ps.ticks, |b| b.pick_card(world, me, &offers[..n as usize]));
                }
                return PlayerInput::default();
            }
            RoundPhase::Voting(vs) => {
                if me < vs.votes.len() && vs.votes[me] == u8::MAX && vs.result.is_none() {
                    let n = vs.n_options;
                    return self.menu(world, 1, n, vs.cursors[me], vs.ticks, |b| (b.rng.next_u32() % n.max(1) as u32) as u8);
                }
                return PlayerInput::default();
            }
            RoundPhase::MatchOver { .. } => return PlayerInput::default(),
            RoundPhase::Fighting | RoundPhase::Ending { .. } => {}
        }
        let p = &world.players[me];
        if !p.alive {
            self.target_lock = 0;
            return PlayerInput::default();
        }
        let skill = self.difficulty.skill();
        let mut input = PlayerInput { aim: dmath::dir_to_aim(p.aim), ..Default::default() };
        let Some(ti) = self.choose_target(world, me) else {
            // Nobody to fight: hold still, keep clear of blades.
            let nav = Nav::default();
            let (mx, jump) = self.avoid_hazards(world, p, nav.move_x, false, &skill);
            input.move_x = mx;
            if jump && p.grounded {
                input.buttons |= button::JUMP;
            }
            return input;
        };
        let t = &world.players[ti];
        let d = t.pos - p.pos;
        let dist = d.length();
        let see = line_clear(world, p.pos, t.pos, false);

        // ---- where to go
        if self.strafe_ticks == 0 {
            self.strafe = if self.rng.next_f32() < 0.5 { -1 } else { 1 };
            self.strafe_ticks = 30 + (self.rng.next_u32() % 90);
        }
        self.strafe_ticks -= 1;

        let (near, far) = preferred_range(world, p, t);
        let hurt = p.hp < p.max_hp * 0.35;
        let mut goal = t.pos;
        let mut hold_band = true; // strafe in place when in range and in sight
        if skill.cover
            && (p.reload_timer > 0.0 || (hurt && p.block_cooldown > 0.5))
            && dist < 22.0
            && let Some(c) = cover_spot(world, p, t.pos)
        {
            goal = c;
            hold_band = false;
        }
        // Objectives (only when a mode is in play, so Classic / Teams bots fight).
        let mut objective = false;
        if world.mode_active() {
            if let Some(f) = world.bomb_fuse(me) {
                goal = t.pos; // carrying the bomb: close in and shoot to pass it
                hold_band = dist > 3.0;
                objective = true;
                if dist < 20.0 || f < 4.0 {
                    self.fire_hold = self.fire_hold.max(4);
                }
            } else if let Some(c) = (0..world.players.len())
                .filter(|&i| i != me && world.players[i].alive && world.bomb_fuse(i).is_some())
                .min_by(|&a, &b| world.players[a].pos.distance_squared(p.pos).total_cmp(&world.players[b].pos.distance_squared(p.pos)))
                .filter(|&c| world.players[c].pos.distance_squared(p.pos) < 9.0 * 9.0)
            {
                let away = world.away_from(me, world.players[c].pos);
                goal = p.pos + Vec2::new(away.x.signum() * 6.0, 0.0);
                hold_band = false;
                objective = true;
            } else if let Some(z) = world.objective_for(me) {
                let r = world.mode.zone.radius.max(1.0);
                if (z - p.pos).length_squared() > (r * 0.6) * (r * 0.6) {
                    goal = z;
                    hold_band = false;
                    objective = true;
                }
            }
        }

        let nav = if hold_band && !objective && see && dist >= near && dist <= far && (t.pos.y - p.pos.y).abs() < 4.0 {
            // In range with a shot: strafe, but don't strafe into a wall or off a ledge.
            let mut s = self.strafe;
            if wall_ahead(world, p, s) || ledge_ahead(world, p, s) {
                s = -s;
                self.strafe = s;
            }
            Nav { move_x: s, ..Default::default() }
        } else if hold_band && !objective && see && dist < near {
            // Too close: back off (the way that isn't a wall).
            let mut away = -(d.x.signum() as i8);
            if wall_ahead(world, p, away) {
                away = -away;
            }
            Nav { move_x: away, ..Default::default() }
        } else {
            navigate(world, p, goal)
        };

        // ---- hazards override the plan
        let (mut move_x, mut jump) = self.avoid_hazards(world, p, nav.move_x, nav.jump, &skill);
        if hurt
            && skill.barrels
            && let Some(b) = near_barrel(world, p.pos)
        {
            let away = if p.pos.x >= b.x { 1 } else { -1 };
            if move_x != away && safe_move(world, p, away, &skill) {
                move_x = away;
            }
        }

        // ---- unstick: wanted to move but didn't
        if move_x != 0 && (p.pos.x - self.last_x).abs() < 0.01 {
            self.stuck += 1;
            if self.stuck > 40 {
                self.stuck = 0;
                self.unstick = 12;
                self.strafe = -self.strafe;
            }
        } else {
            self.stuck = 0;
        }
        self.last_x = p.pos.x;
        if self.unstick > 0 {
            self.unstick -= 1;
            jump = true;
        }
        let mut climb = nav.climb;
        if world.map.open {
            // Slopes and gaps make for spots with no shot and no obvious way over: after a
            // few seconds without seeing anyone, try somewhere else.
            self.blind += 1;
            if see && dist < 20.0 {
                self.blind = 0;
                self.roam = 0;
            } else if self.blind > 240 && self.roam == 0 {
                self.blind = 0;
                let len = 100 + (self.rng.next_u32() % 220) as i32;
                // Mostly toward the target.
                let toward = d.x >= 0.0;
                let right = if self.rng.next_f32() < 0.65 { toward } else { !toward };
                self.roam = if right { len } else { -len };
            }
            if self.roam != 0 {
                move_x = self.roam.signum() as i8;
                self.roam -= self.roam.signum();
                climb = false;
                jump = wall_ahead(world, p, move_x) || self.rng.next_f32() < 0.05;
            }
            let leap = self.roam != 0 && self.roam % 3 == 0 && self.rng.next_f32() < 0.02;
            if leap {
                jump = true; // over the edge if need be: it throws you back up
            } else {
                (move_x, jump) = mind_the_gap(world, p, move_x, jump);
            }
        }
        input.move_x = move_x;

        // ---- jumping (each wall or air jump needs a fresh press: release a tick first)
        let held = p.prev_buttons & button::JUMP != 0;
        if !p.grounded && p.wall != 0 && p.wall == move_x && (jump || climb) {
            // Wall-climb: kick off, keep steering back into the wall, kick again.
            if !held {
                input.buttons |= button::JUMP;
            }
        } else if p.grounded {
            if jump || climb || (self.difficulty == Difficulty::Easy && self.rng.next_f32() < 0.015) {
                input.buttons |= button::JUMP;
            }
        } else if p.vel.y > 0.0 {
            input.buttons |= button::JUMP; // hold for full height
        } else if p.vel.y < -1.0 && jump && p.air_jumps_left > 0 && !held {
            input.buttons |= button::JUMP; // air jump on the way down
        }

        // ---- aim
        let arch = world.archetypes.get(p.gun.archetype as usize);
        let (speed, bgrav, bounces, homing) = arch.map_or((40.0, 0.0, 0, 0.0), |a| (a.speed.max(1.0), a.gravity, a.bounces, a.homing));
        let mut aim_at = t.pos;
        let mut shot_on = see || bounces >= 2 || homing > 0.5;
        let barrel_aim = if skill.barrels { barrel_shot(world, p.pos, t.pos) } else { None };
        if let Some(b) = barrel_aim {
            aim_at = b;
            shot_on = true;
        }
        let tof = (aim_at - p.pos).length() / speed;
        if aim_at == t.pos {
            aim_at += t.vel * (tof * skill.lead - skill.react);
            // Good aim also follows an airborne target's arc.
            if skill.lead >= 0.8 && !t.grounded {
                aim_at.y -= 0.5 * world.effective_gravity() * tof * tof * skill.lead;
                aim_at.y = aim_at.y.max(floor_below(world, aim_at.x, t.pos.y) + PLAYER_HALF.y);
            }
        }
        // Bullet drop: aim above by g*t^2/2 (bullet gravity is a multiplier of world gravity).
        let drop = 0.5 * bgrav * world.effective_gravity() * tof * tof;
        let raw = dmath::normalize_or(aim_at - p.pos + Vec2::new(0.0, drop), Vec2::X);
        let aim_dir = dmath::rotate(raw, self.aim_err);
        input.aim = dmath::dir_to_aim(aim_dir);
        input = input.with_cursor(aim_at, world.map.size);

        // ---- fire
        let range = arch.map_or(30.0, |a| (a.speed * a.lifetime).clamp(8.0, 60.0));
        let at_target = (aim_at - t.pos).length_squared() < 16.0 && barrel_aim.is_none();
        let into_parry = skill.respect_parry && (t.parrying() || t.guarding) && at_target;
        let friendly = world.ruleset.friendly_fire_bullets && teammate_in_line(world, me, p.pos, aim_at);
        // A parry reflects the whole burst back: while the target's block is ready, a
        // disciplined bot only fires single bait shots, and unloads once it's spent.
        let parry_ready = at_target && t.block_cooldown <= tof + 0.05 && !t.blocking();
        let disciplined = parry_ready && self.rng.next_f32() < skill.discipline;
        if self.fire_hold > 0 {
            self.fire_hold -= 1;
            if !into_parry && !friendly && !(disciplined && self.fire_hold > 0 && t.block_cooldown <= 0.0) {
                input.buttons |= button::FIRE;
            }
        } else if shot_on && dist < range && !into_parry && !friendly {
            let window = at_target && t.block_cooldown > tof + 0.1;
            let chance = if window {
                skill.burst_chance.max(0.25 * skill.discipline)
            } else if disciplined {
                skill.burst_chance * 0.4
            } else {
                skill.burst_chance
            };
            if self.rng.next_f32() < chance {
                self.fire_hold = if disciplined { 1 } else { skill.burst_len };
                self.aim_err = self.rng.signed() * skill.aim_noise;
                input.buttons |= button::FIRE;
            }
        }

        // Semi-auto guns fire once per press: release the trigger on the tick after a
        // press so a held burst becomes a stream of taps.
        if !p.gun.auto && p.prev_buttons & button::FIRE != 0 {
            input.buttons &= !button::FIRE;
        }

        // ---- defend
        let (incoming, tti) = if skill.scan_bullets { incoming(world, me) } else { (world.threats[me], 0.0) };
        let can_block = p.block_cooldown <= 0.0;
        if world.tick >= self.parry_until && incoming > 0 {
            self.parry_yes = self.rng.next_f32() < skill.parry_chance;
            self.dodge_yes = self.rng.next_f32() < skill.dodge;
            self.parry_until = world.tick + (TICK_HZ as u64) / 3;
        }
        if p.blocking() && p.guarding {
            // Holding a block: keep it while the stream lasts.
            if incoming > 0 {
                input.buttons |= button::BLOCK;
            }
        } else if can_block && incoming > 0 && (!skill.scan_bullets || tti <= skill.parry_lead) {
            if self.parry_yes {
                // Held while bullets keep coming: a stream turns the parry into a block.
                input.buttons |= button::BLOCK;
            }
        } else if p.parrying() && incoming >= 3 && p.shield > 0.3 {
            input.buttons |= button::BLOCK;
        } else if !can_block && incoming > 0 && tti < 0.3 && self.dodge_yes && p.grounded {
            // Can't block it: hop over it.
            input.buttons |= button::JUMP;
        }

        // ---- ability
        if p.ability_charges > 0 {
            let kind = world.loadouts.get(me).and_then(|l| l.ability);
            if self.use_ability(world, p, t, kind, &nav, incoming, tti, can_block, see, &skill) {
                input.buttons |= button::ABILITY;
                if kind == Some(AbilityKind::Grapple)
                    && let Some(g) = nav.grapple_to
                {
                    input.aim = dmath::dir_to_aim(dmath::normalize_or(g - p.pos, Vec2::Y));
                }
            }
        }
        input
    }

    /// Sticky target choice: visible, close and hurt enemies first.
    fn choose_target(&mut self, world: &World, me: usize) -> Option<usize> {
        let p = &world.players[me];
        // Cloaked players are hidden unless they are close.
        let valid = |i: usize| {
            i < world.players.len()
                && i != me
                && world.players[i].alive
                && world.enemies(me, i)
                && world.players[i].visible_at(world.players[i].pos.distance_squared(p.pos))
        };
        if self.target_lock > 0 && valid(self.target as usize) {
            self.target_lock -= 1;
            return Some(self.target as usize);
        }
        let mut best: Option<(usize, f32)> = None;
        for (i, o) in world.players.iter().enumerate() {
            if !valid(i) {
                continue;
            }
            let dist = o.pos.distance(p.pos);
            let mut score = dist;
            if self.difficulty != Difficulty::Easy {
                if line_clear(world, p.pos, o.pos, false) {
                    score -= 8.0;
                }
                score -= (1.0 - o.hp / o.max_hp.max(1.0)) * 10.0;
            }
            if best.is_none_or(|(_, s)| score < s) {
                best = Some((i, score));
            }
        }
        let (i, _) = best?;
        self.target = i as u8;
        self.target_lock = 45;
        Some(i)
    }

    /// Keep clear of sawblades over the next few tenths of a second: keep the planned
    /// move if it stays clear, else take the clearest of the alternatives. Also never
    /// walk off a ledge onto a blade's track.
    fn avoid_hazards(&mut self, world: &World, p: &Player, move_x: i8, jump: bool, skill: &Skill) -> (i8, bool) {
        let saws = &world.map.saws;
        if saws.is_empty() {
            return (move_x, jump);
        }
        let now = world.round_ticks as f32;
        // Only bother when a blade's whole track passes within reach.
        let reach = 6.0 + p.tuning.run_speed * 0.1 * skill.saw_horizon as f32;
        if !saws.iter().any(|s| seg_dist(p.pos, s.a, s.b) < reach + s.radius) {
            return (move_x, jump);
        }
        let floor = floor_below(world, p.pos.x, p.pos.y - PLAYER_HALF.y + 0.05);
        let g = world.effective_gravity();
        let blocked = [wall_ahead(world, p, -1), wall_ahead(world, p, 1)];
        let clearance = |mx: i8, jmp: bool| -> f32 {
            let mut worst = f32::MAX;
            // A wall in that direction stops us (unless we jump it).
            let walled = mx != 0 && !jmp && blocked[(mx > 0) as usize];
            for k in 0..=skill.saw_horizon {
                let dt = k as f32 * 0.1;
                let vx = if walled { 0.0 } else { p.vel.x * 0.3 + mx as f32 * p.tuning.run_speed * 0.7 };
                let vy = if jmp && p.grounded { p.tuning.jump_speed } else { p.vel.y };
                let mut q = p.pos + Vec2::new(vx * dt, vy * dt - 0.5 * g * dt * dt);
                q.y = q.y.max(floor + PLAYER_HALF.y);
                q.x = q.x.clamp(0.5, world.map.size.x - 0.5);
                for s in saws {
                    let c = (q - s.pos(now + dt * TICK_HZ as f32)).length() - s.radius - PLAYER_HALF.x;
                    worst = worst.min(c);
                }
            }
            worst
        };
        let ledge_safe = |mx: i8| mx == 0 || !p.grounded || !drop_onto_saw(world, p, mx);
        let planned = clearance(move_x, jump);
        if planned >= skill.saw_margin && ledge_safe(move_x) {
            return (move_x, jump);
        }
        let mut best = (move_x, jump, if ledge_safe(move_x) { planned } else { f32::MIN });
        for (mx, jmp) in [(-1, false), (1, false), (0, false), (-1, true), (1, true), (0, true)] {
            if !ledge_safe(mx) || (jmp && !p.grounded) {
                continue;
            }
            let c = clearance(mx, jmp);
            // Prefer the planned direction on near-ties.
            let bias = if mx == move_x { 0.05 } else { 0.0 };
            if c + bias > best.2 {
                best = (mx, jmp, c + bias);
            }
        }
        (best.0, best.1)
    }

    #[allow(clippy::too_many_arguments)]
    fn use_ability(
        &mut self,
        world: &World,
        p: &Player,
        t: &Player,
        kind: Option<AbilityKind>,
        nav: &Nav,
        incoming: u32,
        tti: f32,
        can_block: bool,
        see: bool,
        skill: &Skill,
    ) -> bool {
        let dist = t.pos.distance(p.pos);
        if !skill.smart_ability {
            return dist < 16.0 && self.rng.next_f32() < 0.012;
        }
        let danger = incoming > 0 && (!skill.scan_bullets || tti < 0.2) && !can_block;
        match kind {
            // Dodge what can't be blocked; close a long gap.
            Some(AbilityKind::PhaseDash) => {
                // Never dash into a blade.
                let dir = if nav.move_x != 0 { Vec2::new(nav.move_x as f32, 0.0) } else { p.aim };
                let end = p.pos + dir * (DASH_SPEED * DASH_TIME);
                let now = world.round_ticks as f32 + DASH_TIME * TICK_HZ as f32;
                let clear = world.map.saws.iter().all(|s| seg_dist(s.pos(now), p.pos, end) > s.radius + 1.0);
                clear && (danger || (see && dist > 18.0 && self.rng.next_f32() < 0.01))
            }
            // Climb past what jumping reaches.
            Some(AbilityKind::Grapple) => nav.grapple_to.is_some() && p.grapple.is_none() && self.rng.next_f32() < 0.1,
            Some(AbilityKind::HoloDecoy) => (danger || incoming >= 2) && see,
            Some(AbilityKind::GravityPulse) => dist < 4.5 || incoming >= 3,
            Some(AbilityKind::MiniTurret) => see && dist < 20.0,
            Some(AbilityKind::NullifyPulse) => incoming >= 3 || (danger && incoming >= 1 && world.projectiles.len() > 30),
            Some(AbilityKind::PhaseAnchor) => p.hp < p.max_hp * 0.5 && dist < 20.0,
            None => false,
        }
    }
}

// ---------------------------------------------------------------------- range

/// Preferred distance band to the target: shotgun builds close in, the rest keep range;
/// a badly hurt bot backs off.
fn preferred_range(world: &World, p: &Player, t: &Player) -> (f32, f32) {
    let shotgun = p.gun.bullets_per_shot >= 3 || p.gun.spread > 0.35;
    let (mut near, mut far): (f32, f32) = if shotgun { (3.5, 8.0) } else { (7.0, 15.0) };
    if let Some(a) = world.archetypes.get(p.gun.archetype as usize) {
        far = far.min((a.speed * a.lifetime * 0.8).max(near + 3.0));
    }
    if p.hp < t.hp * 0.5 {
        near += 3.0;
        far += 4.0;
    }
    (near, far)
}

// ---------------------------------------------------------------------- navigation

/// Every surface a player could stand on: map solids and live boxes.
fn surfaces(world: &World) -> impl Iterator<Item = Surface> + '_ {
    let top = world.map.size.y - 1.0;
    world
        .map
        .rects
        .iter()
        .map(Surface::of)
        .chain(world.map.tilted.iter().filter(|t| t.walkable()).map(Surface::of_slope))
        .chain(world.props.iter().filter(|b| b.alive).map(|b| Surface::of(&b.rect)))
        .filter(move |s| s.top < top && s.width() >= 0.6)
}

/// Is a body at `c` blocked by a solid or a box?
fn solid_at(world: &World, c: Vec2, h: Vec2) -> bool {
    world.map.rects.iter().any(|r| r.overlaps_aabb(c, h))
        // Gentle slopes are ground to walk up, not walls.
        || world.map.tilted.iter().any(|t| !t.walkable() && t.overlaps_aabb(c, h))
        || world.props.iter().any(|b| b.alive && b.rect.overlaps_aabb(c, h))
}

/// Top of the highest surface under `(x, y)` (0 if none).
fn floor_below(world: &World, x: f32, y: f32) -> f32 {
    let mut best = 0.0f32;
    for t in &world.map.tilted {
        if let Some(h) = t.height_at(x)
            && h <= y + 0.4
            && h > best
        {
            best = h;
        }
    }
    for s in surfaces(world) {
        if x > s.x0 - 0.3 && x < s.x1 + 0.3 && s.top <= y + 0.05 && s.top > best {
            best = s.top;
        }
    }
    best
}

/// The surface we stand on, if any.
fn standing_on(world: &World, p: &Player) -> Option<Surface> {
    let feet = p.pos.y - PLAYER_HALF.y;
    surfaces(world)
        .filter(|s| (s.top - feet).abs() < 0.12 && p.pos.x > s.x0 - PLAYER_HALF.x && p.pos.x < s.x1 + PLAYER_HALF.x)
        .max_by(|a, b| a.width().total_cmp(&b.width()))
}

/// Peak jump height with the player's jumps (air jumps included), with a safety factor.
fn jump_reach(world: &World, p: &Player) -> f32 {
    let g = world.effective_gravity().max(1.0);
    let v = p.tuning.jump_speed;
    let h = v * v / (2.0 * g);
    (h + p.tuning.air_jumps as f32 * h * 0.81) * 0.85
}

fn wall_ahead(world: &World, p: &Player, dir: i8) -> bool {
    dir != 0 && solid_at(world, p.pos + Vec2::new(dir as f32 * 0.9, 0.1), Vec2::new(0.3, 0.3))
}

/// Grounded and about to walk off an edge that drops more than a jump's height.
fn ledge_ahead(world: &World, p: &Player, dir: i8) -> bool {
    if dir == 0 || !p.grounded {
        return false;
    }
    let x = p.pos.x + dir as f32 * 0.9;
    let feet = p.pos.y - PLAYER_HALF.y;
    let floor = floor_below(world, x, feet);
    feet - floor > jump_reach(world, p) || (world.map.open && floor <= 0.0)
}

/// Open maps: nothing to land on below `(x, y)`, or too close to the arena's side.
fn void_at(world: &World, x: f32, y: f32) -> bool {
    x < 1.2 || x > world.map.size.x - 1.2 || floor_below(world, x, y) <= 0.0
}

/// Open maps: don't walk or drift off into the void. Before a gap, jump it when there is
/// something to land on, else stop; in the air, steer for the nearest surface.
fn mind_the_gap(world: &World, p: &Player, move_x: i8, jump: bool) -> (i8, bool) {
    let feet = p.pos.y - PLAYER_HALF.y;
    let reach = jump_reach(world, p);
    if p.grounded {
        // Being pushed or sliding counts as moving.
        let dir = if move_x != 0 { move_x } else { return (move_x, jump) };
        let d = dir as f32;
        if !void_at(world, p.pos.x + d * 0.9, feet) {
            return if jump && void_at(world, p.pos.x + d * 4.0, feet + reach) && void_at(world, p.pos.x + d * 2.5, feet + reach) {
                (0, jump)
            } else {
                (move_x, jump)
            };
        }
        let air = 1.6 * p.tuning.jump_speed / world.effective_gravity().max(1.0);
        let range = (p.tuning.run_speed * air).min(9.0);
        let mut x = 1.5;
        while x <= range {
            let at = p.pos.x + d * x;
            if !void_at(world, at, feet + reach * 0.97) && !void_at(world, at + d * 0.4, feet + reach * 0.97) {
                return (move_x, true);
            }
            x += 0.5;
        }
        return (if void_at(world, p.pos.x + d * 0.5, feet) { -move_x } else { 0 }, false);
    }
    // Airborne: where will we come down?
    let ahead = p.pos.x + p.vel.x * 0.25;
    if p.vel.y > 4.0 || !void_at(world, ahead, feet) {
        return (move_x, jump);
    }
    let mut best: Option<(f32, f32)> = None;
    for s in surfaces(world) {
        if s.top > feet + if p.air_jumps_left > 0 { reach * 0.5 } else { 0.3 } {
            continue;
        }
        let x = s.landing(p.pos.x);
        let d = (x - p.pos.x).abs();
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((x, d));
        }
    }
    match best {
        Some((x, d)) if d > 0.2 => (if x > p.pos.x { 1 } else { -1 }, jump || d > 2.0),
        Some(_) => (0, jump),
        None => (move_x, true),
    }
}

/// Walking off the edge in `dir` would land us on (or next to) a sawblade's track.
fn drop_onto_saw(world: &World, p: &Player, dir: i8) -> bool {
    let x = p.pos.x + dir as f32 * 0.9;
    let feet = p.pos.y - PLAYER_HALF.y;
    if !solid_at(world, Vec2::new(x, feet - 0.3), Vec2::new(0.3, 0.2)) {
        let land = Vec2::new(x + dir as f32 * 0.8, floor_below(world, x, feet) + PLAYER_HALF.y);
        return world.map.saws.iter().any(|s| seg_dist(land, s.a, s.b) < s.radius + 1.0);
    }
    false
}

/// A move is safe from blades and ledges (for barrel avoidance).
fn safe_move(world: &World, p: &Player, dir: i8, skill: &Skill) -> bool {
    let q = p.pos + Vec2::new(dir as f32 * 1.0, 0.0);
    let now = world.round_ticks as f32;
    !wall_ahead(world, p, dir)
        && !(p.grounded && drop_onto_saw(world, p, dir))
        && world.map.saws.iter().all(|s| (q - s.pos(now + 12.0)).length() > s.radius + skill.saw_margin + 0.5)
}

/// Platforming toward `goal`: climb via the best ledge in jump reach, drop off the near
/// edge of what we stand on when the goal is below, hop low obstacles.
fn navigate(world: &World, p: &Player, goal: Vec2) -> Nav {
    let feet = p.pos.y - PLAYER_HALF.y;
    let gfeet = goal.y - PLAYER_HALF.y;
    let reach = jump_reach(world, p);
    let mut nav = Nav::default();
    let mut tx = goal.x;

    if gfeet > feet + 1.0 {
        // Climb. Best stepping surface: in reach, toward the goal's height, near us.
        let mut best: Option<(Surface, f32)> = None;
        for s in surfaces(world) {
            if s.top <= feet + 0.4 || s.top > feet + reach || s.top > gfeet + 1.5 {
                continue;
            }
            let lx = s.landing(p.pos.x);
            if world.map.saws.iter().any(|w| seg_dist(Vec2::new(lx, s.top + PLAYER_HALF.y), w.a, w.b) < w.radius + 0.6) {
                continue;
            }
            // Room to stand on it.
            if solid_at(world, Vec2::new(lx, s.top + PLAYER_HALF.y + 0.05), PLAYER_HALF * 0.9) {
                continue;
            }
            let score = (lx - p.pos.x).abs() + (gfeet - s.top).abs() * 1.2 + (lx - goal.x).abs() * 0.25;
            if best.is_none_or(|(_, b)| score < b) {
                best = Some((s, score));
            }
        }
        if let Some((s, _)) = best {
            let head = p.pos.y + PLAYER_HALF.y;
            let under = p.pos.x > s.x0 - PLAYER_HALF.x - 0.1 && p.pos.x < s.x1 + PLAYER_HALF.x + 0.1 && s.bottom >= head - 0.05;
            if under && feet < s.top {
                // Get out from under it: the nearer edge (toward the goal on a tie).
                let (l, r) = (s.x0 - 0.9, s.x1 + 0.9);
                let dl = (p.pos.x - l).abs() + if goal.x < p.pos.x { -0.5 } else { 0.0 };
                let dr = (r - p.pos.x).abs() + if goal.x > p.pos.x { -0.5 } else { 0.0 };
                tx = if dl <= dr { l } else { r };
                // Already past the lip: jump and steer in.
                if (p.pos.x - tx).abs() < 0.4 && p.grounded {
                    nav.jump = true;
                }
                if !p.grounded && feet > s.bottom {
                    tx = s.landing(p.pos.x);
                }
            } else {
                let lx = s.landing(p.pos.x);
                tx = lx + (lx - s.landing(lx - (p.pos.x - lx).signum())).signum() * 0.0;
                let gap = (lx - p.pos.x).abs();
                let h = (s.top - feet + 0.3).max(0.1);
                let g = world.effective_gravity().max(1.0);
                let v = p.tuning.jump_speed;
                let disc = (v * v - 2.0 * g * h).max(0.0);
                let t_up = (v - disc.sqrt()) / g;
                if p.grounded && gap < 0.8 + p.tuning.run_speed * t_up * 1.4 {
                    nav.jump = true;
                }
                // Rising beside the ledge but not above it yet: don't bonk its underside.
                if !p.grounded && feet < s.top && p.pos.x > s.x0 - PLAYER_HALF.x && p.pos.x < s.x1 + PLAYER_HALF.x && s.bottom > p.pos.y {
                    tx = if p.pos.x < (s.x0 + s.x1) * 0.5 { s.x0 - 0.8 } else { s.x1 + 0.8 };
                }
                // Falling short: spend an air jump.
                if !p.grounded && p.vel.y < 0.0 && feet < s.top {
                    nav.jump = true;
                }
            }
        } else {
            // Nothing in reach: climb the nearest wall face that rises toward the goal's
            // height (wall jumps), else head under the goal and try.
            if let Some(x) = climb_face(world, p, goal) {
                tx = x;
                nav.climb = true;
            } else {
                nav.jump = (goal.x - p.pos.x).abs() < 3.0;
            }
            nav.grapple_to = Some(goal);
        }
        if gfeet > feet + reach {
            nav.grapple_to = Some(goal);
        }
    } else if gfeet < feet - 1.0 {
        // Descend: walk off the edge of our surface nearest the goal.
        if let Some(s) = standing_on(world, p)
            && goal.x > s.x0 - 0.5
            && goal.x < s.x1 + 0.5
        {
            let (l, r) = (s.x0 - 0.8, s.x1 + 0.8);
            let l_ok = !drop_saw_at(world, l, feet);
            let r_ok = !drop_saw_at(world, r, feet);
            let pick_left = match (l_ok, r_ok) {
                (true, false) => true,
                (false, true) => false,
                _ => (p.pos.x - l).abs() + (goal.x - l).abs() <= (r - p.pos.x).abs() + (goal.x - r).abs(),
            };
            tx = if pick_left { l } else { r };
        }
    }

    let dx = tx - p.pos.x;
    nav.move_x = if dx.abs() > 0.3 { dx.signum() as i8 } else { 0 };
    // In the way: hop a low obstacle, wall-climb a tall one.
    if nav.move_x != 0 && wall_ahead(world, p, nav.move_x) {
        let probe = Vec2::new(p.pos.x + nav.move_x as f32 * 0.9, feet + reach);
        if !solid_at(world, probe, Vec2::new(0.3, 0.3)) {
            nav.jump |= p.grounded;
        } else {
            nav.climb = true;
        }
    }
    if nav.climb {
        nav.move_x = if nav.move_x != 0 {
            nav.move_x
        } else if p.wall != 0 {
            p.wall
        } else {
            0
        };
    }
    nav
}

/// The x to run to for wall-climbing toward `goal`: the nearest solid side face (map
/// solid, not the outer shell) that starts near our feet and rises past our reach,
/// with open air on our side of it. Prefers faces toward the goal.
fn climb_face(world: &World, p: &Player, goal: Vec2) -> Option<f32> {
    let feet = p.pos.y - PLAYER_HALF.y;
    let mut best: Option<(f32, f32)> = None;
    for r in &world.map.rects {
        if r.min.y > feet + 1.0 || r.max.y < feet + 2.0 || r.max.y >= world.map.size.y - 0.5 {
            continue;
        }
        for (face, side) in [(r.min.x, -1.0f32), (r.max.x, 1.0f32)] {
            let stand = face + side * 0.5;
            if stand <= 0.5 || stand >= world.map.size.x - 0.5 || solid_at(world, Vec2::new(stand, p.pos.y), Vec2::new(0.3, 0.3)) {
                continue;
            }
            // Reachable along our floor: nothing tall between us and it.
            if !line_clear(world, p.pos, Vec2::new(stand, p.pos.y), true) {
                continue;
            }
            let d = (stand - p.pos.x).abs() + (face - goal.x).abs() * 0.3;
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((face - side * 0.5, d));
            }
        }
    }
    best.map(|(x, _)| x)
}

fn drop_saw_at(world: &World, x: f32, feet: f32) -> bool {
    let land = Vec2::new(x, floor_below(world, x, feet - 0.2) + PLAYER_HALF.y);
    world.map.saws.iter().any(|s| seg_dist(land, s.a, s.b) < s.radius + 1.0)
}

/// A spot behind a box or wall from `enemy`, on about our level, close by.
fn cover_spot(world: &World, p: &Player, enemy: Vec2) -> Option<Vec2> {
    let feet = p.pos.y - PLAYER_HALF.y;
    let mut best: Option<(Vec2, f32)> = None;
    let rects = world.map.rects.iter().copied().chain(world.props.iter().filter(|b| b.alive && !b.barrel).map(|b| b.rect));
    for r in rects {
        // Must stand on our level and be at least chest high.
        if (r.min.y - feet).abs() > 0.8 && !(r.min.y < feet && r.max.y > feet + 0.9) {
            continue;
        }
        if r.max.y < feet + 0.9 || r.max.y - r.min.y > world.map.size.y * 0.8 {
            continue;
        }
        let x = if enemy.x > r.center().x { r.min.x - 0.6 } else { r.max.x + 0.6 };
        let spot = Vec2::new(x, feet + PLAYER_HALF.y);
        let d = (spot - p.pos).length();
        if d > 9.0 || solid_at(world, spot, PLAYER_HALF * 0.9) || line_clear(world, enemy, spot, true) {
            continue;
        }
        if world.map.saws.iter().any(|s| seg_dist(spot, s.a, s.b) < s.radius + 1.2) {
            continue;
        }
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((spot, d));
        }
    }
    best.map(|(s, _)| s)
}

// ---------------------------------------------------------------------- sight & targets

/// Nothing solid between `a` and `b`. Crates and barrels break, so they only
/// block when `boxes_block`; steel always does.
fn line_clear(world: &World, a: Vec2, b: Vec2, boxes_block: bool) -> bool {
    !world.map.blocks_segment(a, b) && !world.props.iter().any(|pr| pr.alive && (boxes_block || pr.steel) && seg_hits_rect(a, b, &pr.rect))
}

/// Distance from `p` to segment `a`-`b`.
fn seg_dist(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_squared();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + ab * t)).length()
}

/// An explosive barrel we're standing in the blast of.
fn near_barrel(world: &World, at: Vec2) -> Option<Vec2> {
    world.props.iter().filter(|b| b.alive && b.barrel).map(|b| b.rect.center()).find(|c| (*c - at).length() < BARREL_RADIUS + 0.3)
}

/// A barrel whose blast reaches the enemy but not us, that we can hit.
fn barrel_shot(world: &World, me: Vec2, enemy: Vec2) -> Option<Vec2> {
    world
        .props
        .iter()
        .filter(|b| b.alive && b.barrel)
        .map(|b| b.rect.center())
        .filter(|c| (*c - enemy).length() < BARREL_RADIUS - 0.6 && (*c - me).length() > BARREL_RADIUS + 1.0)
        .find(|c| {
            // Line to the barrel, ignoring the barrel itself.
            let to = *c - me;
            let stop = me + to * (1.0 - 0.6 / to.length().max(0.6));
            line_clear(world, me, stop, true)
        })
}

/// With friendly fire on: a teammate sits on the line of fire.
fn teammate_in_line(world: &World, me: usize, from: Vec2, to: Vec2) -> bool {
    world.players.iter().enumerate().any(|(i, o)| i != me && o.alive && !world.enemies(me, i) && seg_dist(o.pos, from, to) < 0.8)
}

/// Enemy bullets on course to hit us: how many, and the soonest time to impact (s).
/// Reads at most [`SCAN_CAP`] projectiles; past that, the sim's threat count fills in.
fn incoming(world: &World, me: usize) -> (u32, f32) {
    let p = &world.players[me];
    let pool = &world.projectiles;
    let n = pool.len().min(SCAN_CAP);
    let mut count = 0u32;
    let mut soonest = f32::MAX;
    let r = PLAYER_HALF.x + 0.35;
    for k in 0..n {
        let owner = meta_owner(pool.meta[k]) as usize;
        if owner == me || (owner < MAX_PLAYERS && owner < world.players.len() && !world.enemies(me, owner)) {
            continue;
        }
        let d = p.pos - pool.pos[k];
        if d.x.abs() > SCAN_RANGE || d.y.abs() > SCAN_RANGE {
            continue;
        }
        let v = pool.vel[k];
        let closing = d.dot(v);
        let v2 = v.length_squared();
        if closing <= 0.0 || v2 < 1e-4 {
            continue;
        }
        let t = closing / v2;
        if t > 0.5 {
            continue;
        }
        let miss = d - v * t;
        let rr = r + pool.radius[k];
        if miss.length_squared() < rr * rr {
            count += 1;
            soonest = soonest.min(t);
        }
    }
    if count == 0 && world.threats[me] > 0 {
        return (world.threats[me], 0.0);
    }
    (count, soonest)
}

// ---------------------------------------------------------------------- drafting

/// How much a card is worth to player `me` (higher = better). No allocation.
fn card_value(world: &World, me: usize, card: &Card) -> f32 {
    let p = &world.players[me];
    let mut v = 0.0f32;
    for m in &card.stats {
        let (s, amount) = match *m {
            Modifier::Add(s, x) => (s, x / stat_unit(s)),
            Modifier::Mul(s, x) => (s, (x - 1.0) / 0.25),
        };
        v += stat_weight(s) * s.polarity() as f32 * amount.clamp(-3.0, 3.0);
    }
    v += card.triggers.len() as f32 * 0.7;
    v += match card.rarity {
        Rarity::Common => 0.0,
        Rarity::Uncommon => 0.3,
        Rarity::Rare => 0.6,
    };
    let ability = world.loadouts.get(me).and_then(|l| l.ability);
    match card.kind {
        CardKind::BaseAbility(_) => v += if ability.is_none() { 1.2 } else { -2.0 },
        CardKind::AbilityModifier(_) => v += if ability.is_some() { 0.5 } else { -2.0 },
        CardKind::Generic => {}
    }
    // Classes: stack the one we're in; a second class spreads us thin.
    if let Some(cl) = card.class {
        let mut mine = 0u32;
        let mut other = 0u32;
        for &c in &p.cards {
            if let Some(held) = world.cards.cards.get(c as usize).and_then(|h| h.class) {
                if held == cl {
                    mine += 1;
                } else {
                    other += 1;
                }
            }
        }
        if mine > 0 {
            v += 0.8 + 0.15 * mine.min(6) as f32;
        } else if card.class_entry {
            v += if other == 0 { 0.6 } else { -0.8 };
        }
    }
    // Hurting: value staying alive a bit more.
    if p.max_hp < 80.0 && card.stats.iter().any(|m| matches!(m, Modifier::Add(Stat::MaxHp, _) | Modifier::Mul(Stat::MaxHp, _))) {
        v += 0.3;
    }
    v
}

/// What counts as "one unit" of an additive stat change.
fn stat_unit(s: Stat) -> f32 {
    match s {
        Stat::Damage => 8.0,
        Stat::BulletSpeed => 10.0,
        Stat::BulletSize => 0.1,
        Stat::Bounces | Stat::BulletsPerShot | Stat::AirJumps | Stat::AbilityCharges => 1.0,
        Stat::FireRate => 1.0,
        Stat::Ammo => 2.0,
        Stat::ReloadTime | Stat::BlockCooldown => 0.4,
        Stat::Homing => 1.5,
        Stat::Lifetime => 0.5,
        Stat::Knockback => 5.0,
        Stat::MaxHp => 25.0,
        Stat::RunSpeed => 1.0,
        Stat::JumpPower => 1.5,
        Stat::AbilityCooldown => 1.0,
        Stat::ParryWindow => 0.05,
        Stat::DamageCap => 20.0,
        _ => 1.0,
    }
}

/// How much a stat matters for winning duels.
fn stat_weight(s: Stat) -> f32 {
    match s {
        Stat::Damage => 1.3,
        Stat::MaxHp => 1.1,
        Stat::FireRate => 1.0,
        Stat::BulletsPerShot => 0.9,
        Stat::BlockCooldown | Stat::ReloadTime => 0.7,
        Stat::Bounces | Stat::Homing => 0.6,
        Stat::Ammo | Stat::AirJumps | Stat::RunSpeed | Stat::AbilityCharges | Stat::ParryWindow => 0.5,
        Stat::BulletSpeed | Stat::AbilityCooldown => 0.4,
        Stat::BulletSize | Stat::JumpPower | Stat::ReflectDamage | Stat::AbilityAoe => 0.3,
        Stat::Trail | Stat::Glow | Stat::Spread | Stat::BulletGravity => 0.0,
        _ => 0.2,
    }
}
