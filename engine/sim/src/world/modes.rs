//! Mode rule components on top of the shared round loop: King of the Hill,
//! Hot Potato, Survival, Last Stand, and mod-defined modes (a built-in base
//! plus a WASM "director" script). See `docs/GAMEMODES.md`.
//!
//! All mode state lives in [`ModeState`], a plain `Copy` struct that is saved
//! and restored with every rollback snapshot and checksummed whenever a mode
//! other than Classic / Teams is active (so those two stay bit-identical to the
//! builds before modes existed). Randomness only comes from the world's seeded
//! RNG, and only in the modes that need it.

use glam::Vec2;
use ss_core::dmath;
use ss_core::time::DT;

use super::*;
use crate::bot::Bot;

/// Script-visible variables per mod mode (`SET_VAR`).
pub const MODE_VARS: usize = 16;
/// `ModeState::zone_owner` / side values that are not a side.
pub const NO_SIDE: u8 = u8::MAX;
pub const CONTESTED: u8 = u8::MAX - 1;
/// `CallRecord::actor` of mode-director calls: commands they return act as the arena.
pub const ARENA_ACTOR: u32 = ss_mod_api::ARENA;
/// Hot Potato: a passer can't get the bomb straight back for this long.
pub const PASS_LOCK: f32 = 0.75;
/// Hot Potato: shortest fuse a pass can leave.
pub const MIN_FUSE: f32 = 3.0;
/// Hot Potato blast.
const BOMB_RADIUS: f32 = 3.2;
const BOMB_DAMAGE: f32 = 35.0;
const BOMB_KNOCK: f32 = 18.0;
/// Survival: pause before each wave.
pub const WAVE_DELAY: f32 = 2.5;
/// [`WAVE_DELAY`] in ticks.
pub const WAVE_DELAY_TICKS: u32 = 300;
const _: () = assert!(WAVE_DELAY_TICKS as f32 == WAVE_DELAY * 120.0);
/// Survival: most horde slots (performance; the rest of the 16 stay for humans).
pub const MAX_HORDE: usize = 12;
/// Survival: horde max HP in wave 1, and damage per `bot_difficulty` (percent).
const HORDE_HP: u32 = 50;
const HORDE_DMG: [u16; 4] = [50, 75, 100, 130];
/// Survival: boss multipliers.
const BOSS_HP_PCT: u32 = 400;
const BOSS_DMG_PCT: u32 = 150;

/// A circular objective (King of the Hill, or a mod's `SET_ZONE`). Radius 0 = none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zone {
    pub pos: Vec2,
    pub radius: f32,
}

impl Zone {
    pub fn active(&self) -> bool {
        self.radius > 0.0
    }

    pub fn contains(&self, p: Vec2) -> bool {
        self.active() && p.distance_squared(self.pos) <= self.radius * self.radius
    }
}

/// Every piece of runtime mode state (rollback-safe: `Copy`, snapshotted, checksummed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModeState {
    /// Per side (team id with teams, else player index): Hill capture seconds, or mod points.
    pub points: [f32; MAX_PLAYERS],
    pub zone: Zone,
    /// Index into `Map::zones` (Hill).
    pub zone_spot: u8,
    /// Seconds until the Hill zone moves.
    pub zone_timer: f32,
    /// Side scoring in the zone this tick ([`NO_SIDE`], [`CONTESTED`] or a side).
    pub zone_owner: u8,
    /// Bit per player standing in the zone this tick.
    pub in_zone: u16,
    /// Hot Potato: seconds left on the bomb a player carries (0 = no bomb).
    pub fuse: [f32; MAX_PLAYERS],
    /// Hot Potato: the fuse length that bomb was last reset to.
    pub fuse_len: [f32; MAX_PLAYERS],
    /// Hot Potato: can't receive a bomb while > 0.
    pub pass_lock: [f32; MAX_PLAYERS],
    /// Hot Potato: bombs kept in play this round.
    pub bombs: u8,
    /// Survival: current wave (1-based).
    pub wave: u8,
    /// Survival: seconds until the next wave spawns (0 = wave in progress).
    pub wave_timer: f32,
    /// Survival: shared human respawns left this round.
    pub lives: u8,
    /// Survival: the boss bot of this wave / Last Stand: the boss ([`NO_SIDE`] = none).
    pub boss: u8,
    /// Last Stand: cards lent to the boss for this round (taken back after it).
    pub temp_cards: u8,
    /// Per-player stat multipliers (percent; 100 = unchanged).
    pub hp_pct: [u16; MAX_PLAYERS],
    pub dmg_pct: [u16; MAX_PLAYERS],
    pub speed_pct: [u16; MAX_PLAYERS],
    /// Mod modes: script variables and marked players.
    pub vars: [f32; MODE_VARS],
    pub marks: u16,
    /// A script ended the round (`END_ROUND`).
    pub pending: Option<Winner>,
    /// The director still has to hear about the round start.
    pub round_start_pending: bool,
}

impl Default for ModeState {
    fn default() -> Self {
        Self {
            points: [0.0; MAX_PLAYERS],
            zone: Zone::default(),
            zone_spot: 0,
            zone_timer: 0.0,
            zone_owner: NO_SIDE,
            in_zone: 0,
            fuse: [0.0; MAX_PLAYERS],
            fuse_len: [0.0; MAX_PLAYERS],
            pass_lock: [0.0; MAX_PLAYERS],
            bombs: 0,
            wave: 0,
            wave_timer: 0.0,
            lives: 0,
            boss: NO_SIDE,
            temp_cards: 0,
            hp_pct: [100; MAX_PLAYERS],
            dmg_pct: [100; MAX_PLAYERS],
            speed_pct: [100; MAX_PLAYERS],
            vars: [0.0; MODE_VARS],
            marks: 0,
            pending: None,
            round_start_pending: false,
        }
    }
}

impl ModeState {
    fn hash(&self, h: &mut Checksum) {
        h.f32s(&self.points);
        h.f32s(&[self.zone.pos.x, self.zone.pos.y, self.zone.radius, self.zone_timer, self.wave_timer]);
        h.u32(self.zone_spot as u32 | (self.zone_owner as u32) << 8 | (self.in_zone as u32) << 16);
        h.f32s(&self.fuse);
        h.f32s(&self.fuse_len);
        h.f32s(&self.pass_lock);
        h.u32(self.bombs as u32 | (self.wave as u32) << 8 | (self.lives as u32) << 16 | (self.boss as u32) << 24);
        h.u32(self.temp_cards as u32 | (self.marks as u32) << 16);
        for k in 0..MAX_PLAYERS {
            h.u32(self.hp_pct[k] as u32 | (self.dmg_pct[k] as u32) << 16);
            h.u32(self.speed_pct[k] as u32);
        }
        h.f32s(&self.vars);
        h.u32(self.pending.map_or(u32::MAX, |w| w.code()) ^ (self.round_start_pending as u32) << 31);
    }
}

/// A mod-defined mode, resolved from the mod set (`modes/*.ron`). The rule
/// overrides are already folded into the match's `Ruleset`; this carries what
/// the sim needs on top: the director script and how respawns work.
#[derive(Clone, Debug, PartialEq)]
pub struct ModModeDef {
    /// `"modid:name"`.
    pub id: String,
    /// [`crate::ruleset::mod_mode_key`] of `id`.
    pub key: u32,
    pub name: String,
    pub blurb: String,
    pub base: Mode,
    /// `name_hash("modid")` and `name_hash("modid:script")` of the director, if any.
    pub script: Option<(u32, u32)>,
    /// The director's tick call runs every N ticks (1..=120).
    pub tick_every: u8,
    /// Passed to every director call as `CallRecord::param`.
    pub param: f32,
    /// Players respawn after `respawn_secs` in free-for-all too (no teammate needed).
    pub free_respawn: bool,
    /// HUD: label for per-side points (none = points hidden).
    pub points_label: Option<String>,
    /// HUD: (label, var index) lines.
    pub var_labels: Vec<(String, u8)>,
}

impl World {
    // ------------------------------------------------------------ queries

    /// Player `i` is a sim-driven bot (Survival horde), not a lobby slot.
    #[inline]
    pub fn is_npc(&self, i: usize) -> bool {
        i >= self.humans as usize
    }

    /// Horde slots (Survival): `humans..players.len()`.
    pub fn npc_range(&self) -> std::ops::Range<usize> {
        self.humans as usize..self.players.len()
    }

    /// Any mode state beyond Classic / Teams is in play (gates the checksum layout).
    pub fn mode_active(&self) -> bool {
        !matches!(self.ruleset.mode, Mode::Classic | Mode::Teams) || self.mod_mode.is_some()
    }

    /// The side a player scores for: their team with teams on, else their index.
    #[inline]
    pub fn side_of(&self, i: usize) -> u8 {
        let p = &self.players[i];
        if self.ruleset.teams() { p.team } else { p.index }
    }

    /// Display name of the mode in play (mod name for mod modes).
    pub fn mode_name(&self) -> &str {
        match &self.mod_mode {
            Some(d) => &d.name,
            None => self.ruleset.mode.name(),
        }
    }

    pub fn mode_blurb(&self) -> &str {
        match &self.mod_mode {
            Some(d) => &d.blurb,
            None => self.ruleset.mode.blurb(),
        }
    }

    /// Hill capture time needed to win, in seconds.
    pub fn capture_goal(&self) -> f32 {
        self.ruleset.hill.capture_secs_to_win as f32
    }

    /// Dead players respawn only while a teammate is alive (otherwise a wiped side
    /// is out). Not in King of the Hill, for Survival humans (lives), or in mod modes
    /// with `free_respawn`.
    pub(super) fn respawn_needs_teammate(&self, i: usize) -> bool {
        match self.ruleset.mode {
            Mode::Hill => false,
            Mode::Survival => self.is_npc(i),
            _ => !self.mod_mode.as_ref().is_some_and(|d| d.free_respawn),
        }
    }

    /// A dead player still counts for their side (respawning without needing a teammate).
    pub(super) fn standing(&self, i: usize) -> bool {
        let p = &self.players[i];
        p.alive || (p.respawn_timer > 0.0 && !self.respawn_needs_teammate(i))
    }

    /// Respawn delay for player `pi` who just died, if they will respawn.
    /// Classic / Teams: `respawn_secs` with teams on (unchanged).
    pub(super) fn take_respawn(&mut self, pi: usize) -> Option<f32> {
        let rs = self.ruleset;
        let secs = rs.respawn_secs as f32;
        match rs.mode {
            Mode::Hill => (secs > 0.0).then_some(secs),
            Mode::Survival => {
                if self.is_npc(pi) || self.mode.lives == 0 {
                    return None;
                }
                self.mode.lives -= 1;
                Some(secs.max(1.0))
            }
            Mode::LastStand => {
                let s = rs.last_stand.challengers_respawn_secs as f32;
                (s > 0.0 && self.mode.boss != pi as u8).then_some(s)
            }
            _ => {
                let free = self.mod_mode.as_ref().is_some_and(|d| d.free_respawn);
                (secs > 0.0 && (rs.teams() || free)).then_some(secs)
            }
        }
    }

    // ------------------------------------------------------------ round start

    /// Before the round's loadouts are compiled and players spawned: sides,
    /// multipliers and per-round state.
    pub(super) fn mode_round_start(&mut self) {
        if !self.mode_active() {
            return;
        }
        let rs = self.ruleset;
        let keep_vars = self.mode.vars;
        self.mode = ModeState { round_start_pending: true, ..ModeState::default() };
        // Mod modes keep their variables across rounds (the director resets them if it wants).
        if self.mod_mode.is_some() {
            self.mode.vars = keep_vars;
        }
        let humans = self.humans as usize;
        match rs.mode {
            Mode::Hill => {
                self.mode.zone_spot = 0;
                self.mode.zone = Zone { pos: self.map.zones[0], radius: rs.hill.zone_radius_dm as f32 * 0.1 };
                self.mode.zone_timer = rs.hill.zone_move_secs as f32;
            }
            Mode::Survival => {
                for i in 0..self.players.len() {
                    self.players[i].team = if self.is_npc(i) { 1 } else { 0 };
                }
                for i in self.npc_range() {
                    self.players[i].cards.clear();
                    self.mode.dmg_pct[i] = HORDE_DMG[rs.survival.bot_difficulty.min(3) as usize];
                }
                self.mode.wave = 1;
                self.mode.wave_timer = WAVE_DELAY;
                self.mode.lives = rs.survival.lives;
            }
            Mode::LastStand => {
                let boss = match rs.last_stand.boss_rotation {
                    0 => (self.round.max(1) as usize - 1) % humans,
                    1 => (self.rng.next_u32() as usize) % humans,
                    _ => 0,
                };
                for i in 0..self.players.len() {
                    self.players[i].team = if i == boss { 0 } else { 1 };
                }
                // Tuned for 3 challengers; HP scales with their number, and so does the
                // damage bonus (never below 100%).
                let challengers = (humans - 1).max(1) as i32;
                let hp = (rs.last_stand.boss_hp_pct as i32 * challengers / 3).clamp(100, u16::MAX as i32);
                let dmg = (100 + (rs.last_stand.boss_damage_pct as i32 - 100) * challengers / 3).clamp(25, u16::MAX as i32);
                self.mode.boss = boss as u8;
                self.mode.hp_pct[boss] = hp as u16;
                self.mode.dmg_pct[boss] = dmg as u16;
            }
            Mode::Classic | Mode::Teams | Mode::Potato => {}
        }
    }

    /// After every player respawned for the new round.
    pub(super) fn mode_after_spawn(&mut self) {
        if !self.mode_active() {
            return;
        }
        let rs = self.ruleset;
        match rs.mode {
            Mode::Survival => {
                for i in self.npc_range() {
                    let p = &mut self.players[i];
                    p.alive = false;
                    p.hp = 0.0;
                    p.respawn_timer = 0.0;
                }
            }
            Mode::Potato => {
                let alive = self.players.iter().filter(|p| p.alive).count();
                let want = if rs.potato.bombs == 0 { alive.div_ceil(4) } else { rs.potato.bombs as usize };
                self.mode.bombs = want.clamp(1, alive.saturating_sub(1).max(1)) as u8;
                for _ in 0..self.mode.bombs {
                    self.give_bomb(rs.potato.fuse_secs as f32);
                }
            }
            Mode::LastStand => {
                let boss = self.mode.boss as usize;
                for _ in 0..rs.last_stand.boss_free_cards {
                    let mut pick = [u16::MAX; 1];
                    let ability = self.loadouts[boss].ability;
                    if self.roll_offers(&mut pick, 1, ability, false, rs.rarity_bias_pct) == 1 {
                        self.players[boss].cards.push(pick[0]);
                        self.mode.temp_cards += 1;
                        self.recompile(boss);
                    }
                }
                let p = &mut self.players[boss];
                p.hp = p.max_hp;
            }
            Mode::Classic | Mode::Teams | Mode::Hill => {}
        }
    }

    /// The round is over (before scoring and drafts): undo per-round loans.
    pub(super) fn mode_round_end(&mut self) {
        if self.ruleset.mode == Mode::LastStand && self.mode.temp_cards > 0 {
            let boss = self.mode.boss as usize;
            let keep = self.players[boss].cards.len().saturating_sub(self.mode.temp_cards as usize);
            self.players[boss].cards.truncate(keep);
            self.mode.temp_cards = 0;
            self.recompile(boss);
        }
    }

    // ------------------------------------------------------------ per tick

    /// Mode logic for one fighting tick (after respawns, before players move).
    pub(super) fn mode_tick(&mut self) {
        if !self.mode_active() {
            return;
        }
        self.update_zone();
        match self.ruleset.mode {
            Mode::Hill => self.hill_tick(),
            Mode::Potato => self.potato_tick(),
            Mode::Survival => self.survival_tick(),
            Mode::Classic | Mode::Teams | Mode::LastStand => {}
        }
        self.director_tick();
    }

    /// Zone occupancy (any mode with a zone): who stands in it, and which side scores.
    fn update_zone(&mut self) {
        self.mode.in_zone = 0;
        self.mode.zone_owner = NO_SIDE;
        let zone = self.mode.zone;
        if !zone.active() {
            return;
        }
        let mut count = [0u8; MAX_PLAYERS];
        let mut sides = 0u32;
        for i in 0..self.players.len() {
            let p = &self.players[i];
            if p.alive && zone.contains(p.pos) {
                self.mode.in_zone |= 1 << i;
                let s = self.side_of(i) as usize % MAX_PLAYERS;
                count[s] += 1;
                sides |= 1 << s;
            }
        }
        self.mode.zone_owner = match sides.count_ones() {
            0 => NO_SIDE,
            1 => sides.trailing_zeros() as u8,
            _ if self.ruleset.hill.contested_rule == 1 => {
                // The side with strictly the most players in the zone.
                let best = *count.iter().max().unwrap_or(&0);
                let mut top = (0..MAX_PLAYERS).filter(|&s| count[s] == best);
                match (top.next(), top.next()) {
                    (Some(s), None) => s as u8,
                    _ => CONTESTED,
                }
            }
            _ => CONTESTED,
        };
    }

    fn hill_tick(&mut self) {
        let rs = self.ruleset.hill;
        let n = self.map.zones.len();
        if rs.zone_move_secs > 0 && n > 1 {
            self.mode.zone_timer -= DT;
            if self.mode.zone_timer <= 0.0 {
                self.mode.zone_spot = ((self.mode.zone_spot as usize + 1) % n) as u8;
                self.mode.zone.pos = self.map.zones[self.mode.zone_spot as usize];
                self.mode.zone_timer = rs.zone_move_secs as f32;
                let pos = self.mode.zone.pos;
                self.visuals.push(self.tick, VisualKind::Pulse, NO_PLAYER, pos, Vec2::Y, self.mode.zone.radius);
            }
        }
        match self.mode.zone_owner {
            NO_SIDE if rs.decay_when_empty => {
                for v in &mut self.mode.points {
                    *v = (*v - DT * 0.5).max(0.0);
                }
            }
            NO_SIDE | CONTESTED => {}
            s => self.mode.points[s as usize] += DT,
        }
    }

    /// Give a bomb with `fuse` seconds to a random living player without one
    /// (and who isn't pass-locked, when possible).
    fn give_bomb(&mut self, fuse: f32) {
        let mut pool = [0u8; MAX_PLAYERS];
        let mut n = 0;
        for (i, p) in self.players.iter().enumerate() {
            if p.alive && self.mode.fuse[i] <= 0.0 {
                pool[n] = i as u8;
                n += 1;
            }
        }
        if n == 0 {
            return;
        }
        let i = pool[(self.rng.next_u32() as usize) % n] as usize;
        self.set_carrier(i, fuse);
        let pos = self.players[i].pos;
        self.visuals.push(self.tick, VisualKind::Pulse, i as u8, pos, Vec2::Y, 1.5);
    }

    fn set_carrier(&mut self, i: usize, fuse: f32) {
        self.mode.fuse[i] = fuse;
        self.mode.fuse_len[i] = fuse;
        self.mode.speed_pct[i] = self.ruleset.potato.carrier_speed_pct;
        self.recompile(i);
    }

    fn clear_carrier(&mut self, i: usize) {
        self.mode.fuse[i] = 0.0;
        self.mode.fuse_len[i] = 0.0;
        if self.mode.speed_pct[i] != 100 {
            self.mode.speed_pct[i] = 100;
            self.recompile(i);
        }
    }

    fn potato_tick(&mut self) {
        for i in 0..self.players.len() {
            self.mode.pass_lock[i] = (self.mode.pass_lock[i] - DT).max(0.0);
            if self.mode.fuse[i] <= 0.0 {
                continue;
            }
            if !self.players[i].alive {
                // Killed some other way: the bomb leaves with them (a fresh one is dealt below).
                self.clear_carrier(i);
                continue;
            }
            self.mode.fuse[i] -= DT;
            if self.mode.fuse[i] <= 0.0 {
                self.detonate(i);
            }
        }
        // Keep the round's bombs in play while at least two players live.
        let alive = self.players.iter().filter(|p| p.alive).count();
        let carriers = (0..self.players.len()).filter(|&i| self.mode.fuse[i] > 0.0).count();
        let want = (self.mode.bombs as usize).min(alive.saturating_sub(1));
        if alive >= 2 && carriers < want {
            self.give_bomb(self.ruleset.potato.fuse_secs as f32);
        }
    }

    /// The carrier's fuse ran out: blast, and the carrier is out.
    fn detonate(&mut self, i: usize) {
        self.clear_carrier(i);
        let pos = self.players[i].pos;
        self.explode(i as u8, pos, BOMB_RADIUS, BOMB_DAMAGE, BOMB_KNOCK, 0);
        if self.players[i].alive {
            let by = self.players[i].last_hit_by;
            self.lethal(i, by, 0, Vec2::Y * BOMB_KNOCK, self.players[i].hp.max(1.0));
        }
    }

    /// A bullet hit landed (Hot Potato passes the bomb on a hit).
    pub(super) fn mode_on_bullet_hit(&mut self, victim: usize, by: u8) {
        if self.ruleset.mode != Mode::Potato {
            return;
        }
        let by = by as usize;
        if by >= self.players.len() || by == victim || !self.enemies(by, victim) {
            return;
        }
        let (from, to) = (self.mode.fuse[by], self.mode.fuse[victim]);
        if from <= 0.0 || to > 0.0 || self.mode.pass_lock[victim] > 0.0 || !self.players[victim].alive {
            return;
        }
        let shrink = 1.0 - self.ruleset.potato.fuse_shrink_on_pass_pct as f32 / 100.0;
        let fuse = (self.mode.fuse_len[by] * shrink).max(MIN_FUSE);
        self.clear_carrier(by);
        self.mode.pass_lock[by] = PASS_LOCK;
        self.set_carrier(victim, fuse);
        let (a, b) = (self.players[by].pos, self.players[victim].pos);
        self.visuals.push(self.tick, VisualKind::Zap, by as u8, a, b - a, 1.0);
    }

    /// Damage taken multiplier from the mode (Hot Potato carriers).
    #[inline]
    pub(super) fn mode_damage_taken(&self, pi: usize) -> f32 {
        if self.ruleset.mode == Mode::Potato && self.mode.fuse[pi] > 0.0 { pct(self.ruleset.potato.carrier_damage_taken_pct) } else { 1.0 }
    }

    /// A player died (after kill credit was settled).
    pub(super) fn mode_on_death(&mut self, pi: usize, killer: u8) {
        if let Some((ns, script)) = self.mod_mode.as_ref().and_then(|d| d.script) {
            let param = self.mod_mode.as_ref().map_or(0.0, |d| d.param);
            let value = if killer == NO_PLAYER { -1.0 } else { killer as f32 };
            self.push_director(ns, script, ss_mod_api::event::MODE_KILL, pi as u32, value, param);
        }
    }

    fn survival_tick(&mut self) {
        let s = self.ruleset.survival;
        if self.mode.wave > s.waves {
            return;
        }
        if self.mode.wave_timer > 0.0 {
            self.mode.wave_timer -= DT;
            if self.mode.wave_timer <= 0.0 {
                self.mode.wave_timer = 0.0;
                self.spawn_wave();
            }
            return;
        }
        if self.npc_range().any(|i| self.players[i].alive) {
            return;
        }
        // Wave cleared: survivors heal and fallen humans come back for the next one.
        self.mode.wave += 1;
        if self.mode.wave <= s.waves {
            self.mode.wave_timer = WAVE_DELAY;
            for i in 0..self.humans as usize {
                let p = &mut self.players[i];
                if p.alive {
                    p.hp = p.max_hp;
                } else {
                    let spawn = self.map.spawns[i];
                    p.respawn(spawn);
                    p.intangible = RESPAWN_PROTECTION;
                    self.visuals.push(self.tick, VisualKind::Rewind, i as u8, spawn, Vec2::Y, 1.0);
                }
            }
        }
    }

    fn spawn_wave(&mut self) {
        let s = self.ruleset.survival;
        let wave = self.mode.wave as usize;
        let humans = self.humans as usize;
        let slots = self.npc_range().len();
        if slots == 0 {
            return;
        }
        let count = (s.bots_first_wave as usize + (wave - 1) * s.bots_per_wave as usize + humans / 2).clamp(1, slots);
        // Horde HP starts below a player's and compounds per wave (integer percent, capped).
        let mut hp = HORDE_HP;
        for _ in 1..wave {
            hp = (hp * s.wave_hp_scale_pct as u32 / 100).min(2000);
        }
        let boss_wave = s.boss_every > 0 && wave.is_multiple_of(s.boss_every as usize);
        let card_wave = s.wave_card_every > 0 && wave > 1 && (wave - 1).is_multiple_of(s.wave_card_every as usize);
        let base_dmg = HORDE_DMG[s.bot_difficulty.min(3) as usize] as u32;
        // Spawn points farthest from the living humans first (ties: lowest index).
        let mut order: [u8; MAX_PLAYERS] = core::array::from_fn(|k| k as u8);
        let far =
            |sp: Vec2| self.players[..humans].iter().filter(|p| p.alive).map(|p| p.pos.distance_squared(sp)).fold(f32::INFINITY, f32::min);
        let n_sp = self.map.spawns.len().min(MAX_PLAYERS);
        let score: [f32; MAX_PLAYERS] = core::array::from_fn(|k| if k < n_sp { far(self.map.spawns[k]) } else { f32::NEG_INFINITY });
        order[..n_sp].sort_by(|&a, &b| score[b as usize].total_cmp(&score[a as usize]).then(a.cmp(&b)));
        self.mode.boss = NO_SIDE;
        let first = self.humans as usize;
        for k in 0..count {
            let i = first + k;
            let boss = boss_wave && k == 0;
            self.mode.hp_pct[i] = if boss { (hp * BOSS_HP_PCT / 100).min(u16::MAX as u32) as u16 } else { hp as u16 };
            self.mode.dmg_pct[i] = if boss { (base_dmg * BOSS_DMG_PCT / 100) as u16 } else { base_dmg as u16 };
            if boss {
                self.mode.boss = i as u8;
            }
            if card_wave {
                let mut pick = [u16::MAX; 1];
                let ability = self.loadouts[i].ability;
                if self.roll_offers(&mut pick, 1, ability, false, self.ruleset.rarity_bias_pct) == 1 {
                    self.players[i].cards.push(pick[0]);
                }
            }
            self.recompile(i);
            let spawn = self.map.spawns[order[k % n_sp] as usize];
            let p = &mut self.players[i];
            p.respawn(spawn);
            p.intangible = RESPAWN_PROTECTION;
            self.npc_bots[i] = Bot::new(self.tick ^ (i as u64) << 40 ^ (wave as u64) << 48);
            self.visuals.push(self.tick, VisualKind::Rewind, i as u8, spawn, Vec2::Y, 1.0);
        }
    }

    /// Inputs for the sim-driven bots (Survival horde), written into `all`.
    pub(super) fn npc_inputs(&mut self, all: &mut [PlayerInput; MAX_PLAYERS]) {
        for i in self.npc_range() {
            let mut bot = self.npc_bots[i];
            all[i] = bot.think(self, i);
            self.npc_bots[i] = bot;
        }
    }

    // ------------------------------------------------------------ winners

    /// Mode-specific round result. `Some(w)`: the mode decided (`w` = None means
    /// the round goes on); `None`: use the shared last-standing / timer rules.
    pub(super) fn mode_round_winner(&self) -> Option<Option<Winner>> {
        if let Some(w) = self.mode.pending {
            return Some(Some(w));
        }
        if !self.mode_active() {
            return None;
        }
        let rs = &self.ruleset;
        let timed_out = self.round_limit_ticks().is_some_and(|l| self.round_ticks >= l);
        let side_win = |s: u8| if rs.teams() { Winner::Team(s) } else { Winner::Player(s) };
        match rs.mode {
            Mode::Hill => {
                let goal = self.capture_goal();
                let mut best = (0.0f32, NO_SIDE);
                for (s, &v) in self.mode.points.iter().enumerate() {
                    if v >= goal && v > best.0 {
                        best = (v, s as u8);
                    }
                }
                if best.1 != NO_SIDE {
                    return Some(Some(side_win(best.1)));
                }
                if timed_out {
                    // Most capture time wins; a tie falls back to the timeout rule.
                    let top = self.mode.points.iter().copied().fold(0.0f32, f32::max);
                    let mut at = (0..MAX_PLAYERS).filter(|&s| top > 0.0 && self.mode.points[s] == top);
                    if let (Some(s), None) = (at.next(), at.next()) {
                        return Some(Some(side_win(s as u8)));
                    }
                }
                None
            }
            Mode::Survival => {
                let humans_standing = (0..self.humans as usize).any(|i| self.standing(i));
                Some(if !humans_standing {
                    Some(Winner::Team(1))
                } else if self.mode.wave > rs.survival.waves {
                    Some(Winner::Team(0))
                } else if timed_out {
                    // Holding out until the timer counts as surviving (unless it is a draw).
                    Some(if rs.timeout_rule == TimeoutRule::Draw { Winner::Draw } else { Winner::Team(0) })
                } else {
                    None
                })
            }
            Mode::LastStand => {
                let boss = self.mode.boss as usize;
                let boss_alive = self.players.get(boss).is_some_and(|p| p.alive);
                let challengers = (0..self.players.len()).any(|i| i != boss && self.standing(i));
                Some(match (boss_alive, challengers) {
                    (false, true) => Some(Winner::Team(1)),
                    (false, false) => Some(Winner::Draw),
                    (true, false) => Some(Winner::Team(0)),
                    (true, true) if timed_out => Some(if rs.last_stand.boss_win == 0 { Winner::Team(0) } else { Winner::Team(1) }),
                    (true, true) => None,
                })
            }
            Mode::Classic | Mode::Teams | Mode::Potato => None,
        }
    }

    /// The match winner after a round, if someone reached `rounds_to_win`, for
    /// modes that score per player while sides change (Last Stand).
    pub(super) fn mode_match_winner(&self) -> Option<Option<Winner>> {
        if self.ruleset.mode != Mode::LastStand {
            return None;
        }
        let target = self.ruleset.rounds_to_win as u32;
        let best = self.players.iter().map(|p| p.score).max().unwrap_or(0);
        if best < target {
            return Some(None);
        }
        let mut top = self.players.iter().filter(|p| p.score == best);
        Some(Some(match (top.next(), top.next()) {
            (Some(p), None) => Winner::Player(p.index),
            // Several challengers reached it together: they win as the challenger side.
            _ => Winner::Team(1),
        }))
    }

    // ------------------------------------------------------------ mod-mode director

    fn director_tick(&mut self) {
        let Some((ns, script, every, param)) = self.mod_mode.as_ref().and_then(|d| d.script.map(|(n, s)| (n, s, d.tick_every, d.param)))
        else {
            return;
        };
        if self.mode.round_start_pending {
            self.mode.round_start_pending = false;
            self.push_director(ns, script, ss_mod_api::event::MODE_ROUND_START, u32::MAX, 0.0, param);
        }
        if self.round_ticks.is_multiple_of(every.max(1) as u32) {
            self.push_director(ns, script, ss_mod_api::event::MODE_TICK, u32::MAX, 0.0, param);
        }
        if self.round_limit_ticks() == Some(self.round_ticks) {
            self.push_director(ns, script, ss_mod_api::event::MODE_TIMEOUT, u32::MAX, 0.0, param);
        }
    }

    fn push_director(&mut self, ns: u32, script: u32, event: u32, target: u32, value: f32, param: f32) {
        if self.script_calls.len() < crate::script::MAX_SCRIPT_CALLS {
            self.script_calls.push(crate::script::CallRecord {
                script,
                event,
                actor: ARENA_ACTOR,
                target,
                depth: 0,
                ns,
                pos: [0.0; 2],
                dir: [0.0; 2],
                value,
                param,
            });
        } else {
            self.stats.script_overflow += 1;
        }
    }

    /// The mode part of the script world view (ABI 3).
    pub(super) fn mode_view(&self) -> ss_mod_api::ModeView {
        let m = &self.mode;
        let mut v = ss_mod_api::ModeView {
            mode: self.ruleset.mode.to_u8() as u32,
            mod_mode: self.ruleset.mod_mode,
            zone: [m.zone.pos.x, m.zone.pos.y, m.zone.radius],
            zone_owner: m.zone_owner as u32,
            in_zone: m.in_zone as u32,
            marks: m.marks as u32,
            n_spots: self.map.zones.len().min(ss_mod_api::MAX_SPOTS) as u32,
            round: self.round,
            round_ticks: self.round_ticks,
            humans: self.humans as u32,
            vars: m.vars,
            points: m.points,
            ..Default::default()
        };
        for (k, z) in self.map.zones.iter().take(ss_mod_api::MAX_SPOTS).enumerate() {
            v.spots[k] = z.to_array();
        }
        v
    }

    /// Mode commands (`SET_VAR` ...), only from director calls (`arena`).
    /// Returns false for an op this function doesn't handle.
    pub(super) fn apply_mode_command(&mut self, c: &crate::script::Command, arena: bool) -> bool {
        use ss_mod_api::op;
        if !matches!(c.op, op::SET_VAR | op::ADD_POINTS | op::END_ROUND | op::SET_ZONE | op::RESPAWN | op::GIVE_CARD | op::MARK) {
            return false;
        }
        if !arena {
            return true; // mode ops are the director's alone; drop them from card scripts
        }
        let np = self.players.len();
        let player = c.player as usize;
        match c.op {
            op::SET_VAR => {
                if let Some(v) = self.mode.vars.get_mut(c.count as usize) {
                    *v = c.f[0].clamp(-1.0e9, 1.0e9);
                }
            }
            op::ADD_POINTS => {
                if let Some(v) = self.mode.points.get_mut(player) {
                    *v = (*v + c.f[0]).clamp(-1.0e9, 1.0e9);
                }
            }
            op::END_ROUND => {
                if matches!(self.phase, RoundPhase::Fighting) && self.mode.pending.is_none() {
                    let w = match c.count {
                        0 if player < np => Some(Winner::Player(player as u8)),
                        1 if self.players.iter().any(|p| p.team as usize == player) => Some(Winner::Team(player as u8)),
                        2 => Some(Winner::Draw),
                        _ => None,
                    };
                    self.mode.pending = w;
                }
            }
            op::SET_ZONE => {
                let pos = Vec2::from_array(c.pos);
                let inside = pos.x >= 0.0 && pos.y >= 0.0 && pos.x <= self.map.size.x && pos.y <= self.map.size.y;
                self.mode.zone = if inside { Zone { pos, radius: c.f[0].clamp(0.0, 30.0) } } else { Zone::default() };
            }
            op::RESPAWN => {
                if player < np && !self.players[player].alive && !self.is_npc(player) {
                    let spawn = self.map.spawns[player];
                    let p = &mut self.players[player];
                    p.respawn(spawn);
                    p.intangible = RESPAWN_PROTECTION;
                    self.visuals.push(self.tick, VisualKind::Rewind, player as u8, spawn, Vec2::Y, 1.0);
                }
            }
            op::GIVE_CARD => {
                let card = (0..self.cards.cards.len()).find(|&k| ss_mod_api::name_hash(&self.cards.cards[k].id) == c.effect);
                if let Some(k) = card
                    && player < np
                    && self.players[player].cards.len() < 64
                {
                    self.give_card(player, k as u16);
                }
            }
            op::MARK if player < np.min(16) => {
                if c.count != 0 {
                    self.mode.marks |= 1 << player;
                } else {
                    self.mode.marks &= !(1 << player);
                }
            }
            _ => {}
        }
        self.stats.script_commands += 1;
        true
    }

    /// Hash the mode state (only when a mode beyond Classic / Teams is active).
    pub(super) fn hash_mode(&self, h: &mut Checksum) {
        if self.mode_active() {
            h.u32(self.humans as u32 | (self.players.len() as u32) << 8);
            self.mode.hash(h);
        }
    }

    /// Where a bot should stand for the objective, if anywhere (zones).
    pub fn objective_for(&self, i: usize) -> Option<Vec2> {
        let z = self.mode.zone;
        (z.active() && matches!(self.phase, RoundPhase::Fighting) && !self.is_npc(i)).then_some(z.pos)
    }

    /// Hot Potato: seconds left on player `i`'s bomb, if they carry one.
    pub fn bomb_fuse(&self, i: usize) -> Option<f32> {
        let f = self.mode.fuse.get(i).copied().unwrap_or(0.0);
        (f > 0.0).then_some(f)
    }

    /// Normalized direction helper for bots (avoid a carrier).
    pub fn away_from(&self, me: usize, from: Vec2) -> Vec2 {
        dmath::normalize_or(self.players[me].pos - from, Vec2::X)
    }
}
