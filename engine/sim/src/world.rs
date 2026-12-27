//! The deterministic simulation world and its fixed tick.
//!
//! Tick order (Fighting / Ending phases):
//! players (+ abilities, statuses) -> deployables, fields, fuses, hazards ->
//! stress emitter -> parallel integrate -> flag scan -> apply flags (bounces,
//! parries, blocks, hits) -> despawn -> trigger loop (bounded FIFO, depth
//! limit, per-tick budget, deferred queue) -> L2 merge degradation -> sweep
//! dead entities -> round flow. Pick / vote / match-over phases skip the fight.

use glam::Vec2;
use rayon::prelude::*;
use ss_core::checksum::Checksum;
use ss_core::dmath;
use ss_core::rng::Pcg32;
use ss_core::time::DT;

pub use crate::MAX_PLAYERS;
use crate::abilities::*;
use crate::cards::{AOE_KNEE, AOE_MAX, Action, Card, CardPool, Loadout, On, soft_cap};
use crate::entities::*;
use crate::events::{EventKind, EventQueue, SimEvent, VisualKind, VisualQueue};
use crate::laws::{Law, LawMods, RING_DELAY, RING_DPS, ring_radius};
use crate::map::{Map, Rect};
use crate::player::{Gun, MoveTuning, PLAYER_HALF, PLAYER_HIT_RADIUS, Player, PlayerInput, button};
use crate::projectile::{
    Field, FieldKind, MAX_SPEED, MAX_TARGETS, ProjectileArchetype, ProjectilePool, StepWorld, Target, flag, meta_arch, meta_depth,
    meta_owner, pack_meta,
};
use crate::ruleset::{DraftStyle, LawMode, MAX_TEAMS, Mode, Ruleset, StartAbility, TimeoutRule};
use crate::spatial::SpatialHash;

mod modes;
pub use modes::{ARENA_ACTOR, CONTESTED, MAX_HORDE, MODE_VARS, ModModeDef, ModeState, NO_SIDE, WAVE_DELAY, WAVE_DELAY_TICKS, Zone};

/// Hard limits. Data-driven later (budgets.ron), see ARCHITECTURE.md §3.
#[derive(Clone, Debug)]
pub struct Budgets {
    pub max_projectiles: usize,
    pub spawns_per_tick: u32,
    pub events_per_tick: usize,
    pub visual_events: usize,
    /// Trigger actions executed per tick; the rest are deferred.
    pub triggers_per_tick: u32,
    /// Effect generations beyond this don't trigger anything.
    pub max_depth: u8,
    /// Events carried to the next tick when the trigger budget runs out.
    pub deferred_events: usize,
    /// L2 merging starts above this fraction of pool capacity (> 1 disables it).
    pub merge_above: f32,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            max_projectiles: 262_144,
            spawns_per_tick: 16_384,
            events_per_tick: 65_536,
            visual_events: 65_536,
            triggers_per_tick: 4096,
            max_depth: 8,
            deferred_events: 8192,
            merge_above: 0.5,
        }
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
    pub parries: u32,
    pub spawn_overflow: u32,
    pub events: u32,
    /// Trigger actions executed.
    pub triggers: u32,
    /// Events pushed to the next tick (trigger budget exhausted).
    pub deferred: u32,
    /// Events dropped (deferred queue full).
    pub event_overflow: u32,
    /// Trigger chains stopped by the depth limit.
    pub depth_capped: u32,
    /// Projectiles merged away by L2 degradation.
    pub merged: u32,
    /// Mod script calls run / commands applied / calls dropped this tick.
    pub script_calls: u32,
    pub script_commands: u32,
    pub script_overflow: u32,
}

impl TickStats {
    /// Any degradation active this tick (drives the HUD "CHAOS OVERFLOW" tag).
    pub fn overflow(&self) -> u32 {
        self.spawn_overflow + self.deferred + self.event_overflow + self.merged + self.script_overflow
    }
}

pub const MAX_OFFERS: usize = 4;
pub const PICK_LOCKOUT: u32 = 40;
pub const PICK_REVEAL: u32 = 60;
pub const VOTE_OPTIONS: usize = 3;
pub const VOTE_TIME: u32 = 10 * 120;
pub const VOTE_REVEAL: u32 = 150;
/// How long the match-over screen waits for a "keep playing" vote (ticks).
pub const CONTINUE_VOTE_TICKS: u32 = 12 * 120;
/// How long the match-over screen shows when there is no vote (ticks).
pub const MATCH_OVER_TICKS: u32 = 420;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickState {
    pub picker: u8,
    /// Bitmask of players still to pick after this one (bit `i` = player `i`).
    pub queue: u16,
    pub offers: [u16; MAX_OFFERS],
    pub n_offers: u8,
    pub cursor: u8,
    pub ticks: u32,
    pub chosen: Option<u8>,
    pub chosen_ticks: u32,
    /// Shared-pool draft: pool size dealt when the shared set runs out (0 = own offers).
    pub shared: u8,
    prev_move: i8,
    prev_buttons: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoteState {
    /// Indices into `Law::ALL` (the first `n_options` are used).
    pub options: [u8; VOTE_OPTIONS],
    pub n_options: u8,
    /// Per player: chosen option (u8::MAX = not yet).
    pub votes: [u8; MAX_PLAYERS],
    pub cursors: [u8; MAX_PLAYERS],
    pub ticks: u32,
    pub result: Option<u8>,
    pub result_ticks: u32,
    prev_move: [i8; MAX_PLAYERS],
    prev_buttons: [u8; MAX_PLAYERS],
}

/// Who won a round or match (mode-dispatched, see [`World::round_winner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Winner {
    /// Free-for-all: a player index.
    Player(u8),
    /// Teams: a team id.
    Team(u8),
    /// Nobody (everyone died at once, or the round timed out as a draw).
    Draw,
}

impl Winner {
    pub fn player(self) -> Option<u8> {
        match self {
            Winner::Player(p) => Some(p),
            _ => None,
        }
    }

    pub fn team(self) -> Option<u8> {
        match self {
            Winner::Team(t) => Some(t),
            _ => None,
        }
    }

    /// Checksum encoding (free-for-all values match the pre-teams layout).
    fn code(self) -> u32 {
        match self {
            Winner::Player(p) => p as u32,
            Winner::Team(t) => 0x100 | t as u32,
            Winner::Draw => 255,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundPhase {
    Fighting,
    /// Round over; counting down.
    Ending {
        timer_ticks: u32,
        winner: Winner,
    },
    /// Losers draft cards one at a time.
    Picking(PickState),
    /// Everyone votes on the next Arena Law.
    Voting(VoteState),
    /// A player or team reached `ruleset.rounds_to_win` (never `Winner::Draw`).
    /// When the match can continue ([`World::can_continue`]), voters press fire or
    /// jump to keep playing: once every voter agrees, `ruleset.overtime_rounds`
    /// more round points are played with the cards and scores kept.
    MatchOver {
        timer_ticks: u32,
        winner: Winner,
        /// Voters who agreed to keep playing (bit per player).
        votes: u32,
        /// Vote buttons held last tick (a vote needs a fresh press).
        held: u32,
    },
}

pub struct SimConfig {
    pub seed: u64,
    pub players: u8,
    pub budgets: Budgets,
    pub stress: Option<StressConfig>,
    pub cards: CardPool,
    pub map: Map,
    /// Match rules (validated by `World::new`).
    pub ruleset: Ruleset,
    /// Cards / categories the host switched off for this match (fixed for the
    /// whole match; resolved against `cards` at world build).
    pub card_filter: crate::card_filter::CardFilter,
    /// The mod mode `ruleset.mod_mode` names (from the mod set). Ignored unless its
    /// key matches; without it the ruleset's base mode plays.
    pub mod_mode: Option<ModModeDef>,
    /// Maps for `ruleset.map_rotation` (a new one every fight). Every peer must pass
    /// the same list in the same order. Fewer than two: `map` plays every fight.
    pub map_pool: Vec<Map>,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            seed: 0x5eed,
            players: 2,
            budgets: Budgets::default(),
            stress: None,
            cards: CardPool::builtin(),
            map: Map::foundry(),
            ruleset: Ruleset::default(),
            card_filter: Default::default(),
            mod_mode: None,
            map_pool: Vec::new(),
        }
    }
}

/// Accumulated nanoseconds per tick phase (only filled with the `profile` feature).
#[derive(Clone, Copy, Debug, Default)]
pub struct PhaseTimes {
    pub names: [&'static str; 8],
    pub ns: [u64; 8],
}

// Every phase is also a Tracy zone (`zone!` is a no-op unless `ss_core/tracy` is on).
#[cfg(feature = "profile")]
macro_rules! phase {
    ($self:ident, $i:expr, $name:literal, $body:block) => {{
        ss_core::zone!($name);
        let t0 = std::time::Instant::now();
        let r = $body;
        $self.phases.ns[$i] += t0.elapsed().as_nanos() as u64;
        r
    }};
}
#[cfg(not(feature = "profile"))]
macro_rules! phase {
    ($self:ident, $i:expr, $name:literal, $body:block) => {{
        ss_core::zone!($name);
        $body
    }};
}

pub const ARCH_BASIC: u16 = 0;
pub const ARCH_CHAOS: u16 = 1;
pub const ARCH_TURRET: u16 = 2;
/// Ticks between `Pulse` events (one second).
const PULSE_TICKS: u32 = 120;
/// How far a `BounceSeek` bullet looks for an opponent (m), and how many bullets may look per tick.
const BOUNCE_SEEK_RANGE: f32 = 18.0;
const MAX_BOUNCE_SEEKS: u32 = 256;
/// `Pull` reaches further than blasts do (soft-capped, m).
const PULL_MAX_RADIUS: f32 = 10.0;
/// Archetypes before the per-player ones (basic, chaos, turret).
pub const FIRST_PLAYER_ARCH: u16 = 3;
/// Archetype index of player `i`'s compiled bullets.
#[inline]
pub const fn player_arch(i: usize) -> u16 {
    FIRST_PLAYER_ARCH + i as u16
}
/// Total archetypes a world holds with a full roster.
pub const MAX_ARCHETYPES: usize = FIRST_PLAYER_ARCH as usize + MAX_PLAYERS;
/// Player bitmasks (`PickState::queue`) must hold every player.
const _: () = assert!(MAX_PLAYERS <= u16::BITS as usize);
/// `SimEvent::source` for damage dealt by effects (explosions, zaps, lasers):
/// such hits never re-trigger On-Hit cards.
pub const EFFECT_SOURCE: u32 = u32::MAX - 1;
const STRESS_OWNERS: [u8; 2] = [2, 3];
const BASE_HP: f32 = 100.0;
/// HP fraction a Revive brings a player back with, and its spawn-protection time.
pub const REVIVE_HP: f32 = 0.4;
pub const REVIVE_GRACE: f32 = 1.2;
/// Delayed Damage drains `pending / DELAY_TAU` per second, never slower than `DELAY_MIN_DPS`.
pub const DELAY_TAU: f32 = 1.5;
pub const DELAY_MIN_DPS: f32 = 6.0;
/// Longest freeze an area freeze applies (s).
pub const MAX_FREEZE: f32 = 3.0;

// Map physics boxes.
/// Walking speed a player can push a crate to (steel: under half).
const PUSH_SPEED: f32 = 4.5;
const PUSH_ACCEL: f32 = 30.0;
/// Sliding friction on the ground (m/s²).
const PROP_FRICTION: f32 = 20.0;
/// Per-axis speed cap: at 120 Hz a box moves at most 0.23 m a tick, under half the
/// thinnest wall, so boxes never tunnel.
const PROP_MAX_SPEED: f32 = 28.0;
/// Speed change per point of bullet damage on a 1-mass crate.
const BULLET_SHOVE: f32 = 0.1;
/// Upward speed added to a bullet hit, per unit of its knockback, and its limit (m/s).
const HIT_LIFT: f32 = 0.35;
const MAX_HIT_LIFT: f32 = 6.0;
/// Speed change per unit of blast knockback on a 1-mass crate.
const BLAST_SHOVE: f32 = 0.9;
const PROP_MAX_SHOVE: f32 = 9.0;
/// A box landing on a player faster than this crushes them.
const CRUSH_MIN_SPEED: f32 = 7.0;
const CRUSH_DAMAGE_PER_MS: f32 = 3.5;
const CRUSH_MAX_DAMAGE: f32 = 45.0;

// Sawblades.
const SAW_DAMAGE: f32 = 22.0;
const SAW_KNOCK: f32 = 15.0;
const SAW_LIFT: f32 = 5.0;
/// Ticks between two saw hits on the same player.
const SAW_COOLDOWN: u8 = 30;
const SAW_PROP_DPS: f32 = 90.0;
/// Push on a box touching a saw (m/s², 1-mass crate).
const SAW_PROP_SHOVE: f32 = 60.0;

/// What a moving box ran into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PropTouch {
    Map,
    Prop,
    Player(usize),
}

#[inline]
fn overlaps(a: Vec2, ah: Vec2, b: Vec2, bh: Vec2) -> bool {
    (a.x - b.x).abs() < ah.x + bh.x && (a.y - b.y).abs() < ah.y + bh.y
}
const NO_PLAYER: u8 = u8::MAX;
/// `World::map_index` when the map is not in the rotation pool.
pub const NO_MAP: u16 = u16::MAX;
/// Draft weight multiplier for class cards (past the entry) offered to members.
pub const CLASS_OFFER_WEIGHT: u32 = 2;
/// Seconds of bullet immunity after a mid-round respawn.
pub const RESPAWN_PROTECTION: f32 = 1.0;

/// A ruleset percentage as a multiplier.
#[inline]
fn pct(v: u16) -> f32 {
    v as f32 / 100.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dmg {
    /// A projectile hit (already past parry/block checks). Triggers On-Hit.
    Bullet { arch: u16, source: u32 },
    /// Explosions: blocked by block/parry and AoE immunity.
    Area,
    /// Zaps: blockable.
    Direct,
    /// Counter-lasers: ignore block.
    Unblockable,
    /// Ring / burn: no events; a held block absorbs it.
    Hazard,
}

/// Per-player counters for the whole session (never reset between matches):
/// deterministic, snapshotted and checksummed, so platform achievements/stats can
/// read them safely under rollback (only committing values from confirmed frames).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Career {
    pub shots: u32,
    pub kills: u32,
    pub deaths: u32,
    pub parries: u32,
    pub blocks: u32,
    pub abilities: u32,
    pub rounds_won: u32,
    pub matches_won: u32,
    /// Matches won without the opponents scoring a round.
    pub flawless_wins: u32,
    pub cards_picked: u32,
    /// Most cards held at once.
    pub peak_cards: u32,
    /// Most live projectiles in the arena while this player was in a fight.
    pub peak_bullets: u32,
}

pub struct World {
    pub phases: PhaseTimes,
    pub tick: u64,
    pub map: Map,
    /// Base gravity; the active law scales it.
    pub gravity: f32,
    pub players: Vec<Player>,
    pub archetypes: Vec<ProjectileArchetype>,
    /// Bumped whenever archetypes change (renderer refreshes its palette).
    pub archetype_version: u32,
    /// Identity of the current loadout/archetype contents (rollback snapshots share
    /// unchanged sets). Fresh values come from `gen_counter`, which is never rewound.
    loadout_gen: u64,
    gen_counter: u64,
    pub projectiles: ProjectilePool,
    pub events: EventQueue,
    pub visuals: VisualQueue,
    pub budgets: Budgets,
    pub stress: Option<StressConfig>,
    /// Sandbox: one bit per player index; those players take no damage (hits,
    /// knockback and on-hit triggers still happen). Offline only: not part of
    /// snapshots or the checksum, and always 0 in normal and online matches.
    pub invincible: u32,
    pub phase: RoundPhase,
    pub round: u32,
    /// Ticks since the current round started.
    pub round_ticks: u32,
    pub stats: TickStats,
    pub cards: CardPool,
    pub loadouts: Vec<Loadout>,
    /// Session-long per-player counters (achievements / stats).
    pub career: Vec<Career>,
    /// Equalizer: (card slot, seconds) disabled per player.
    pub disabled: Vec<Option<(usize, f32)>>,
    pub law: Option<Law>,
    pub law_rounds_left: u8,
    /// The match rules. Constant during a match, but still snapshotted and checksummed.
    pub ruleset: Ruleset,
    /// Rounds won per team (Teams; members' `score` mirrors it).
    pub team_scores: [u32; MAX_TEAMS],
    /// Fights won toward the next round point (`ruleset.wins_per_point`), per player
    /// (Teams: every member of the winning team).
    pub fight_wins: [u8; MAX_PLAYERS],
    /// Round points left to play after everyone voted to keep playing (0 = the match
    /// is not in overtime).
    pub overtime_left: u8,
    /// Players whose vote counts in the match-over "keep playing" vote (bit per
    /// player). Every lobby player by default; local matches leave bots out.
    pub voters: u32,
    /// Maps for rotation (shared, never changes during a match).
    map_pool: std::sync::Arc<[Map]>,
    /// Index of `map` in the pool (`NO_MAP` when it isn't in it).
    pub map_index: u16,
    /// Lobby players; `players[humans..]` are sim-driven bots (Survival horde).
    pub humans: u8,
    /// Runtime state of the mode's rule component (rollback-safe).
    pub mode: ModeState,
    /// The active mod mode, if any (constant per match).
    pub mod_mode: Option<ModModeDef>,
    /// Brains of the sim-driven bots (indexed like `players`; only NPC slots are used).
    npc_bots: Vec<crate::bot::Bot>,
    pub deployables: Vec<Deployable>,
    pub fields: Vec<Field>,
    pub fuses: Vec<Fuse>,
    pub props: Vec<Prop>,
    prop_rects: Vec<Rect>,
    /// Ticks until each player can be hit by a sawblade again.
    saw_cd: [u8; MAX_PLAYERS],
    /// Per target (players then deployables): enemy bullets within `THREAT_RADIUS`
    /// heading at it (bot blocking).
    pub threats: [u32; MAX_TARGETS],
    rng: Pcg32,
    dead: Vec<u32>,
    targets: Vec<Target>,
    /// Indices of projectiles with any flag set this tick (ascending).
    flagged: Vec<u32>,
    deferred: Vec<SimEvent>,
    carry: Vec<SimEvent>,
    /// Mod script host (None = no scripted mods loaded).
    pub script_host: Option<Box<dyn crate::script::ScriptHost>>,
    script_calls: Vec<crate::script::CallRecord>,
    script_batch: Vec<crate::script::CallRecord>,
    script_cmds: Vec<crate::script::Command>,
    /// `BounceSeek` lookups done this tick (scratch, reset every tick).
    bounce_seeks: u32,
    merge_hash: SpatialHash,
    /// L2 merge: 1 = merged away this pass (indexed like the pool, preallocated).
    merge_gone: Vec<u8>,
    base_gun: Gun,
    base_tuning: MoveTuning,
    base_arch: ProjectileArchetype,
}

impl World {
    pub fn new(cfg: SimConfig) -> Self {
        let map = cfg.map;
        // The starting map joins the rotation pool if it isn't in it (so a rollback to
        // the first fight can always restore it).
        let mut pool = cfg.map_pool;
        let mut map_index = pool.iter().position(|m| m.name == map.name).map_or(NO_MAP, |k| k as u16);
        if map_index == NO_MAP && !pool.is_empty() {
            pool.push(map.clone());
            map_index = (pool.len() - 1) as u16;
        }
        let map_pool: std::sync::Arc<[Map]> = pool.into();
        let mut cards = cfg.cards;
        cards.set_filter(cfg.card_filter);
        let mut rng = Pcg32::new(cfg.seed, 1);
        let mut ruleset = cfg.ruleset.validated();
        let mod_mode = cfg.mod_mode.filter(|d| ruleset.mod_mode != 0 && d.key == ruleset.mod_mode);
        if mod_mode.is_none() {
            ruleset.mod_mode = 0;
        }
        let humans = (cfg.players as usize).clamp(1, MAX_PLAYERS);
        // Survival: the horde takes the free slots after the lobby's players.
        let horde = if ruleset.mode == Mode::Survival { (MAX_PLAYERS - humans).min(MAX_HORDE) } else { 0 };
        let np = humans + horde;
        let players = (0..np).map(|i| Player::new(i as u8, map.spawns[i])).collect::<Vec<_>>();
        let mut archetypes = Vec::with_capacity(MAX_ARCHETYPES);
        archetypes.extend([ProjectileArchetype::basic(), ProjectileArchetype::chaos(), ProjectileArchetype::turret()]);
        archetypes.extend((0..np).map(|_| ProjectileArchetype::basic()));
        debug_assert_eq!(archetypes.len(), player_arch(np) as usize);
        let cap = cfg.budgets.max_projectiles;
        let mut w = Self {
            phases: PhaseTimes {
                names: ["players+entities", "integrate", "flag scan", "apply flags", "despawn", "triggers", "merge", "-"],
                ns: [0; 8],
            },
            tick: 0,
            gravity: 38.0,
            projectiles: ProjectilePool::with_capacity(cap),
            events: EventQueue::with_capacity(cfg.budgets.events_per_tick),
            visuals: VisualQueue::with_capacity(cfg.budgets.visual_events),
            dead: Vec::with_capacity(cap),
            targets: Vec::with_capacity(MAX_TARGETS),
            flagged: Vec::with_capacity(cap),
            deferred: Vec::with_capacity(cfg.budgets.deferred_events),
            carry: Vec::with_capacity(cfg.budgets.deferred_events),
            script_host: None,
            script_calls: Vec::with_capacity(crate::script::MAX_SCRIPT_CALLS),
            script_batch: Vec::with_capacity(crate::script::MAX_SCRIPT_CALLS),
            script_cmds: Vec::with_capacity(ss_mod_api::MAX_COMMANDS),
            bounce_seeks: 0,
            merge_hash: SpatialHash::new(map.size, 0.5, cap),
            merge_gone: Vec::with_capacity(cap),
            stress: cfg.stress,
            invincible: 0,
            phase: RoundPhase::Fighting,
            round: 1,
            round_ticks: 0,
            stats: TickStats::default(),
            cards,
            loadouts: Vec::with_capacity(np),
            career: vec![Career::default(); np],
            disabled: vec![None; np],
            law: None,
            law_rounds_left: 0,
            ruleset,
            team_scores: [0; MAX_TEAMS],
            fight_wins: [0; MAX_PLAYERS],
            overtime_left: 0,
            voters: if humans >= 32 { u32::MAX } else { (1u32 << humans) - 1 },
            map_pool,
            map_index,
            humans: humans as u8,
            mode: ModeState::default(),
            mod_mode,
            npc_bots: (0..np)
                .map(|i| {
                    crate::bot::Bot::with_difficulty(
                        cfg.seed ^ (i as u64) << 32,
                        crate::bot::Difficulty::from_index(ruleset.survival.bot_difficulty),
                    )
                })
                .collect(),
            deployables: Vec::with_capacity(MAX_DEPLOYABLES),
            fields: Vec::with_capacity(MAX_FIELDS),
            fuses: Vec::with_capacity(MAX_FUSES),
            props: Vec::with_capacity(MAX_PROPS),
            prop_rects: Vec::with_capacity(MAX_PROPS),
            saw_cd: [0; MAX_PLAYERS],
            threats: [0; MAX_TARGETS],
            rng: rng.split(2),
            players,
            archetypes,
            archetype_version: 0,
            loadout_gen: 0,
            gen_counter: 0,
            map,
            budgets: cfg.budgets,
            base_gun: Gun::default(),
            base_tuning: MoveTuning::default(),
            base_arch: ProjectileArchetype::basic(),
        };
        w.law = w.fixed_law();
        for i in 0..np {
            w.players[i].team = w.ruleset.team_of_slot(i, np);
        }
        w.mode_round_start();
        for i in 0..np {
            let l = w.compile_loadout(i);
            w.loadouts.push(l);
            w.apply_loadout(i);
        }
        w.deal_starting_cards();
        for p in w.players.iter_mut().take(np) {
            p.hp = p.max_hp;
            p.ammo = p.gun.ammo_max;
        }
        w.spawn_map_boxes();
        if w.law == Some(Law::VolatileMap) {
            w.spawn_props();
        }
        w.rebuild_prop_rects();
        w.mode_after_spawn();
        w.touch_loadouts();
        w
    }

    /// The law active for the whole match (`LawMode::Fixed`), if any.
    fn fixed_law(&self) -> Option<Law> {
        match self.ruleset.law_mode {
            LawMode::Fixed(l) => Some(l),
            _ => None,
        }
    }

    /// `starting_ability` / `starting_cards`: seeded random cards at match start.
    /// Draws nothing (and so leaves the RNG untouched) at the defaults.
    fn deal_starting_cards(&mut self) {
        let rs = self.ruleset;
        if self.cards.is_empty() || (rs.starting_cards == 0 && rs.starting_ability == StartAbility::None) {
            return;
        }
        for i in 0..self.players.len() {
            self.recompile(i); // eligibility depends on the current (possibly just cleared) stack
            if rs.starting_ability == StartAbility::Random {
                let mut pick = [u16::MAX; 1];
                if self.roll_offers(&mut pick, 1, i, true, 100) == 1 {
                    self.players[i].cards.push(pick[0]);
                    self.recompile(i);
                }
            }
            for _ in 0..rs.starting_cards {
                let mut pick = [u16::MAX; 1];
                if self.roll_offers(&mut pick, 1, i, false, rs.rarity_bias_pct) == 1 {
                    self.players[i].cards.push(pick[0]);
                    self.recompile(i);
                }
            }
        }
    }

    #[inline]
    fn invulnerable(&self) -> bool {
        self.stress.as_ref().is_some_and(|s| s.invulnerable)
    }

    // ------------------------------------------------------------------ teams

    /// Team of an owner id. Ids past the roster (stress emitters, `NO_PLAYER`) are a
    /// team of their own. Free-for-all: a player's team is their index.
    #[inline]
    pub fn team_of(&self, owner: u8) -> u8 {
        self.players.get(owner as usize).map_or(0x80 | owner, |p| p.team)
    }

    /// `a` and `b` are opponents (different players on different teams).
    #[inline]
    pub fn enemies(&self, a: usize, b: usize) -> bool {
        a != b && self.team_of(a as u8) != self.team_of(b as u8)
    }

    /// Effects from `a` may land on player `b`: opponents, or teammates when
    /// bullet friendly fire is on (statuses ride on hits).
    #[inline]
    fn can_affect(&self, a: usize, b: usize) -> bool {
        a != b && (self.enemies(a, b) || self.ruleset.friendly_fire_bullets)
    }

    /// Team per owner id, for closures that can't borrow `self`.
    fn owner_teams(&self) -> [u8; 256] {
        core::array::from_fn(|o| self.team_of(o as u8))
    }

    /// The single team with the most round wins (None while tied or at zero).
    /// Free-for-all: the single leading player.
    pub fn leading_team(&self) -> Option<u8> {
        let max = self.players.iter().map(|p| p.score).max().unwrap_or(0);
        let mut teams = 0u32;
        let mut team = 0u8;
        for p in self.players.iter().filter(|p| p.score == max) {
            teams |= 1 << (p.team as u32 & 31);
            team = p.team;
        }
        (max > 0 && teams.count_ones() == 1).then_some(team)
    }

    /// Players on team `t`, ascending.
    fn members(&self, t: u8) -> impl Iterator<Item = usize> + '_ {
        self.players.iter().filter(move |p| p.team == t).map(|p| p.index as usize)
    }

    /// Round-timer length in ticks (None = no timer).
    pub fn round_limit_ticks(&self) -> Option<u32> {
        (self.ruleset.round_time_secs > 0).then(|| self.ruleset.round_time_secs as u32 * 120)
    }

    /// Ticks left on the round timer (HUD), if there is one.
    pub fn round_ticks_left(&self) -> Option<u32> {
        self.round_limit_ticks().map(|l| l.saturating_sub(self.round_ticks))
    }

    /// Seconds into sudden death (`TimeoutRule::ForceRing` after the timer), if active.
    pub fn sudden_death_secs(&self) -> Option<f32> {
        let limit = self.round_limit_ticks()?;
        (self.ruleset.timeout_rule == TimeoutRule::ForceRing && self.round_ticks >= limit).then(|| (self.round_ticks - limit) as f32 * DT)
    }

    /// The round's winner if it is over now (mode-dispatched), else None.
    ///
    /// Classic: last player standing. Teams: last team with a living member
    /// (dead players only respawn while a teammate lives, so a wiped team is out).
    /// Then the round timer: `MostHp` / `Draw` end the round, `ForceRing` starts
    /// sudden death instead.
    pub fn round_winner(&self) -> Option<Winner> {
        if self.players.len() < 2 {
            return None;
        }
        if let Some(decided) = self.mode_round_winner() {
            return decided;
        }
        let teams = self.ruleset.teams();
        let side = |p: &Player| if teams { p.team } else { p.index } as u32 & 31;
        let mut standing = 0u32;
        let mut last = None;
        // Standing: alive, or respawning without needing a teammate (King of the Hill,
        // mod modes with free respawns). Classic / Teams: alive only.
        for p in self.players.iter().filter(|p| self.standing(p.index as usize)) {
            standing |= 1 << side(p);
            last = Some(p);
        }
        if standing.count_ones() <= 1 {
            return Some(match last {
                None => Winner::Draw,
                Some(p) if teams => Winner::Team(p.team),
                Some(p) => Winner::Player(p.index),
            });
        }
        let limit = self.round_limit_ticks()?;
        if self.round_ticks < limit {
            return None;
        }
        match self.ruleset.timeout_rule {
            TimeoutRule::Draw => Some(Winner::Draw),
            TimeoutRule::ForceRing => None,
            TimeoutRule::MostHp => {
                // Total HP of the living members per side, summed in index order.
                let mut hp = [0.0f32; 32];
                for p in self.players.iter().filter(|p| p.alive) {
                    hp[side(p) as usize] += p.hp.max(0.0);
                }
                let best = hp.iter().copied().fold(0.0f32, f32::max);
                let mut top = (0..32).filter(|&k| hp[k] == best && best > 0.0);
                match (top.next(), top.next()) {
                    (Some(k), None) if teams => Some(Winner::Team(k as u8)),
                    (Some(k), None) => Some(Winner::Player(k as u8)),
                    _ => Some(Winner::Draw),
                }
            }
        }
    }

    /// Dead players count down and respawn at their spawn point while a teammate
    /// is alive (Teams with `respawn_secs`). Brief spawn protection.
    fn update_respawns(&mut self) {
        if self.ruleset.respawn_secs == 0 {
            return;
        }
        for i in 0..self.players.len() {
            let p = &self.players[i];
            if p.alive || p.respawn_timer <= 0.0 {
                continue;
            }
            let (left, team) = ((p.respawn_timer - DT).max(0.0), p.team);
            self.players[i].respawn_timer = left;
            let needs_mate = self.respawn_needs_teammate(i);
            if left > 0.0 || (needs_mate && !self.players.iter().any(|q| q.alive && q.team == team)) {
                continue;
            }
            let spawn = self.map.spawns[self.players[i].index as usize];
            let p = &mut self.players[i];
            p.respawn(spawn);
            p.intangible = RESPAWN_PROTECTION;
            self.visuals.push(self.tick, VisualKind::Rewind, i as u8, spawn, Vec2::Y, 1.0);
        }
    }

    /// Gravity under the active law.
    pub fn effective_gravity(&self) -> f32 {
        let g = self.gravity * LawMods::for_player(self.law, false, false).gravity;
        if self.ruleset.gravity_pct == 100 { g } else { g * pct(self.ruleset.gravity_pct) }
    }

    /// Ring radius right now (Closing Ring law), if any.
    /// Ring radius right now: the Closing Ring law, or sudden death (`ForceRing`
    /// after the round timer, which shrinks right away whatever the law). Both: the
    /// smaller one.
    pub fn ring_radius(&self) -> Option<f32> {
        if !matches!(self.phase, RoundPhase::Fighting | RoundPhase::Ending { .. }) {
            return None;
        }
        let law = if self.law == Some(Law::ClosingRing) { ring_radius(self.round_ticks as f32 * DT) } else { None };
        let forced = self.sudden_death_secs().and_then(|t| ring_radius(RING_DELAY + t));
        match (law, forced) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn ring_center(&self) -> Vec2 {
        self.map.size * 0.5
    }

    // ------------------------------------------------------------------ tick

    /// Advance one fixed tick. `inputs[i]` belongs to player `i`.
    pub fn step(&mut self, inputs: &[PlayerInput]) {
        ss_core::zone!("sim: step");
        self.tick += 1;
        self.stats = TickStats::default();
        self.events.clear();
        let tick = self.tick;

        match self.phase {
            RoundPhase::Picking(ps) => {
                self.step_pick(ps, inputs);
                return;
            }
            RoundPhase::Voting(vs) => {
                self.step_vote(vs, inputs);
                return;
            }
            RoundPhase::MatchOver { timer_ticks, winner, mut votes, held } => {
                let mut now_held = 0u32;
                if self.can_continue() {
                    let open = CONTINUE_VOTE_TICKS - timer_ticks.min(CONTINUE_VOTE_TICKS) >= PICK_LOCKOUT;
                    for (i, inp) in inputs.iter().enumerate().take((self.humans as usize).min(32)) {
                        let bit = 1u32 << i;
                        if inp.buttons & (button::FIRE | button::JUMP) == 0 {
                            continue;
                        }
                        now_held |= bit;
                        if open && held & bit == 0 && self.voters & bit != 0 && votes & bit == 0 {
                            votes |= bit;
                            self.visuals.push(self.tick, VisualKind::Deploy, i as u8, Vec2::ZERO, Vec2::ZERO, 0.0);
                        }
                    }
                    if votes & self.voters == self.voters {
                        self.continue_match(winner);
                        return;
                    }
                }
                if timer_ticks > 1 {
                    self.phase = RoundPhase::MatchOver { timer_ticks: timer_ticks - 1, winner, votes, held: now_held };
                } else {
                    self.reset_match();
                }
                return;
            }
            RoundPhase::Fighting | RoundPhase::Ending { .. } => {}
        }
        self.round_ticks += 1;

        // 1. Players, abilities, statuses, entities.
        phase!(self, 0, "sim: players+entities", {
            let fighting = matches!(self.phase, RoundPhase::Fighting);
            if fighting {
                self.update_respawns();
                self.mode_tick();
            }
            // Sim-driven bots (Survival horde) think from the same pre-move state.
            let mut all = [PlayerInput::default(); MAX_PLAYERS];
            let npcs = fighting && self.players.len() > self.humans as usize;
            if npcs {
                let n = inputs.len().min(self.humans as usize);
                all[..n].copy_from_slice(&inputs[..n]);
                self.npc_inputs(&mut all);
            }
            let inputs: &[PlayerInput] = if npcs { &all[..self.players.len()] } else { inputs };
            let gravity = self.effective_gravity();
            // Who is walking into a box this tick (see `update_props`).
            let mut pushes = [0i8; MAX_PLAYERS];
            if fighting {
                for (d, inp) in pushes.iter_mut().zip(inputs) {
                    *d = inp.move_x;
                }
            }
            for i in 0..self.players.len() {
                let input = if fighting { inputs.get(i).copied().unwrap_or_default() } else { PlayerInput::default() };
                self.players[i].prev = self.players[i].pos;
                if !self.players[i].alive {
                    self.ghost(i, input);
                    continue;
                }
                self.grapple_pull(i);
                self.chase(i, input.move_x);
                let out = self.players[i].step(input, &self.map, &self.prop_rects, gravity);
                let (pos, owner) = (self.players[i].pos, i as u8);
                if let Some(speed) = out.landed
                    && speed > 4.0
                {
                    self.visuals.push(tick, VisualKind::Land, owner, pos, Vec2::NEG_Y, speed);
                }
                if out.jumped || out.wall_jumped {
                    self.visuals.push(tick, VisualKind::Jump, owner, pos, Vec2::Y, 1.0);
                    if self.loadouts[i].mask & On::Jump.bit() != 0 {
                        self.push_player_event(EventKind::Jump, i, 0.0);
                    }
                }
                if out.reloaded && self.loadouts[i].mask & On::Reload.bit() != 0 {
                    self.push_player_event(EventKind::Reload, i, 0.0);
                }
                if out.guard_started {
                    self.push_player_event(EventKind::Guard, i, 0.0);
                }
                if out.fire {
                    self.fire(i);
                    if self.players[i].ammo == 0 && self.loadouts[i].mask & On::Empty.bit() != 0 {
                        self.push_player_event(EventKind::Empty, i, 0.0);
                    }
                }
                if out.ability {
                    self.use_ability(i, input);
                }
                self.statuses(i);
                if fighting && self.players[i].alive {
                    self.card_timers(i, input);
                }
            }
            self.update_deployables();
            self.update_fields_and_fuses();
            self.update_hazards();
            self.update_props(&pushes);
            self.update_saws(fighting);
            if let Some(stress) = self.stress.clone() {
                self.stress_spawn(&stress);
            }
        });

        // 2. Integrate + collide + fields + target hits: one parallel pass.
        phase!(self, 1, "sim: integrate", {
            self.targets.clear();
            for p in &self.players {
                let alive = p.alive && p.intangible <= 0.0;
                let (radius, hidden) = (p.hit_radius(), p.cloak > 0.0);
                self.targets.push(Target { pos: p.pos, owner: p.index, team: p.team, alive, radius, hidden });
            }
            // Deployable slots (storage order, dead ones included): at least the 8 total
            // targets of the 4-player era, so small matches keep their exact behaviour.
            let cap = (self.players.len() + MAX_DEPLOYABLES).clamp(8, MAX_TARGETS);
            for d in &self.deployables {
                if self.targets.len() < cap {
                    let team = self.team_of(d.owner);
                    self.targets.push(Target { pos: d.pos, owner: d.owner, team, alive: d.alive, radius: d.radius(), hidden: false });
                }
            }
            let sw = StepWorld {
                archetypes: &self.archetypes,
                map: &self.map,
                targets: &self.targets,
                owner_team: core::array::from_fn(|o| self.team_of(o as u8)),
                owner_aim: core::array::from_fn(|o| self.players.get(o).map_or(Vec2::ZERO, |p| if p.alive { p.aim } else { Vec2::ZERO })),
                friendly_fire: self.ruleset.friendly_fire_bullets,
                fields: &self.fields,
                props: &self.prop_rects,
                gravity: self.effective_gravity(),
                tick: tick as u32,
            };
            self.threats = self.projectiles.integrate(&sw);
        });
        let live = self.projectiles.len() as u32;
        for (c, p) in self.career.iter_mut().zip(&self.players) {
            if p.alive {
                c.peak_bullets = c.peak_bullets.max(live);
            }
        }

        // 3. Flagged projectiles (most have no flag: test 4 at a time).
        phase!(self, 2, "sim: flag scan", {
            self.flagged.clear();
            let flags = &self.projectiles.flags;
            let (words, rest) = flags.as_chunks::<4>();
            for (w, c) in words.iter().enumerate() {
                if (c[0] | c[1] | c[2] | c[3]) == 0 {
                    continue;
                }
                for (k, &f) in c.iter().enumerate() {
                    if f != 0 {
                        self.flagged.push((w * 4 + k) as u32);
                    }
                }
            }
            let tail = words.len() * 4;
            for (k, &f) in rest.iter().enumerate() {
                if f != 0 {
                    self.flagged.push((tail + k) as u32);
                }
            }
        });

        // 4. Bounces, parries, blocks, hits, expiry, in ascending order (deterministic).
        phase!(self, 3, "sim: apply flags", {
            self.apply_flags();
        });

        // 5. Despawn: swap-remove in descending index order.
        phase!(self, 4, "sim: despawn", {
            self.stats.despawned = self.dead.len() as u32;
            for k in (0..self.dead.len()).rev() {
                self.projectiles.swap_remove(self.dead[k] as usize);
            }
        });

        // 6. Card triggers (bounded FIFO, depth limit, budget, deferral).
        phase!(self, 5, "sim: triggers", {
            self.run_triggers();
        });

        // 7. L2 degradation + entity sweep.
        phase!(self, 6, "sim: merge", {
            self.merge_pass();
            self.sweep_entities();
        });

        self.update_round();
        self.stats.events = self.events.len() as u32;
    }

    // ------------------------------------------------------------------ players

    fn push_player_event(&mut self, kind: EventKind, i: usize, value: f32) {
        let p = &self.players[i];
        self.events.push(SimEvent {
            kind,
            depth: 0,
            source: i as u32,
            target: u32::MAX,
            pos: p.pos,
            value,
            actor: i as u8,
            arch: player_arch(i),
            dir: p.aim,
        });
    }

    /// Eliminated players in 3+ player matches can drop a slow zone every 6 s.
    fn ghost(&mut self, i: usize, input: PlayerInput) {
        let np = self.players.len();
        let p = &mut self.players[i];
        let pressed = input.buttons & !p.prev_buttons;
        p.prev_buttons = input.buttons;
        p.ghost_cooldown = (p.ghost_cooldown - DT).max(0.0);
        if np < 3 || pressed & button::FIRE == 0 || p.ghost_cooldown > 0.0 {
            return;
        }
        p.ghost_cooldown = 6.0;
        let pos = input.cursor(self.map.size);
        self.add_field(Field {
            kind: FieldKind::SlowPlayers,
            owner: i as u8,
            pos,
            radius: 2.2,
            strength: 0.4,
            timer: 3.0,
            duration: 3.0,
            follow: false,
        });
        self.visuals.push(self.tick, VisualKind::Deploy, i as u8, pos, Vec2::Y, 2.2);
    }

    fn grapple_pull(&mut self, i: usize) {
        let p = &mut self.players[i];
        let Some(anchor) = p.grapple else { return };
        p.grapple_timer -= DT;
        let d = anchor - p.pos;
        let dist = (d.x * d.x + d.y * d.y).sqrt();
        if dist < 1.0 || p.grapple_timer <= 0.0 {
            p.grapple = None;
            return;
        }
        p.vel += d * (GRAPPLE_PULL * DT / dist);
        let s2 = p.vel.x * p.vel.x + p.vel.y * p.vel.y;
        if s2 > 30.0 * 30.0 {
            p.vel *= 30.0 / s2.sqrt();
        }
    }

    /// `ChaseSpeed` cards: running toward the nearest visible opponent is a short haste.
    fn chase(&mut self, i: usize, move_x: i8) {
        let chase = self.loadouts[i].chase;
        if chase <= 0.0 || move_x == 0 {
            return;
        }
        // Leave a haste from another card alone until it runs out.
        let p = &self.players[i];
        if p.haste_timer > DT * 1.5 {
            return;
        }
        let mut best = (f32::INFINITY, 0.0);
        for (j, q) in self.players.iter().enumerate() {
            let d2 = q.pos.distance_squared(p.pos);
            if q.alive && self.enemies(i, j) && d2 < best.0 && q.visible_at(d2) {
                best = (d2, q.pos.x - p.pos.x);
            }
        }
        if best.0.is_finite() && best.1 * move_x as f32 > 0.0 {
            let p = &mut self.players[i];
            p.haste = chase;
            p.haste_timer = DT * 2.0;
        }
    }

    /// Per-tick upkeep of card states: temporary HP, free blocks, pulses, standing still.
    fn card_timers(&mut self, i: usize, input: PlayerInput) {
        let mask = self.loadouts[i].mask;
        let p = &mut self.players[i];
        if p.temp_hp > 0.0 {
            p.temp_hp_timer -= DT;
            if p.temp_hp_timer <= 0.0 {
                p.temp_hp = 0.0;
                p.temp_hp_timer = 0.0;
            }
        }
        if p.auto_block > 0.0 {
            p.auto_block = (p.auto_block - DT).max(0.0);
        }
        let mut auto_guard = false;
        if p.auto_block_delay > 0.0 {
            p.auto_block_delay -= DT;
            if p.auto_block_delay <= 0.0 {
                p.auto_block_delay = 0.0;
                p.auto_block = p.auto_block.max(p.auto_block_next);
                p.auto_block_next = 0.0;
                auto_guard = true;
            }
        }
        let mut still = false;
        if mask & On::Still.bit() != 0 {
            let idle = input.move_x == 0 && p.grounded && p.vel.length_squared() < 0.25;
            let was = p.still;
            p.still = if idle { was + DT } else { 0.0 };
            still = p.still >= crate::cards::STILL_SECS && p.still.floor() > was.floor();
        }
        if auto_guard {
            self.auto_guard_event(i);
        }
        if still {
            self.push_player_event(EventKind::Still, i, 0.0);
        }
        if mask & On::Pulse.bit() != 0 && self.round_ticks.is_multiple_of(PULSE_TICKS) {
            let n = self.round_ticks / PULSE_TICKS;
            let p = &self.players[i];
            self.events.push(SimEvent {
                kind: EventKind::Pulse,
                depth: 0,
                source: n,
                target: u32::MAX,
                pos: p.pos,
                value: 0.0,
                actor: i as u8,
                arch: player_arch(i),
                dir: p.aim,
            });
        }
    }

    /// A free block starts: `Guard` triggers fire like for a held one, one effect
    /// generation deeper so they can't queue another free block.
    fn auto_guard_event(&mut self, i: usize) {
        let p = &self.players[i];
        let (pos, dir) = (p.pos, p.aim);
        self.visuals.push(self.tick, VisualKind::Block, i as u8, pos, dir, 10.0);
        self.events.push(SimEvent {
            kind: EventKind::Guard,
            depth: 1,
            source: i as u32,
            target: u32::MAX,
            pos,
            value: 0.0,
            actor: i as u8,
            arch: player_arch(i),
            dir,
        });
    }

    fn statuses(&mut self, i: usize) {
        // Burn: damage over time, kill credit to whoever applied it.
        if self.players[i].burn_timer > 0.0 {
            let p = &mut self.players[i];
            p.burn_timer = (p.burn_timer - DT).max(0.0);
            let dmg = p.burn_dps * DT;
            let by = p.burn_by;
            if p.burn_timer == 0.0 {
                p.burn_dps = 0.0;
            }
            if self.tick.is_multiple_of(20) {
                self.visuals.push(self.tick, VisualKind::Status, by, self.players[i].pos, Vec2::Y, 1.0);
            }
            self.damage_player(i, dmg, by, Vec2::ZERO, 0, Dmg::Hazard);
        }
        if !self.players[i].alive {
            return;
        }
        // Regeneration.
        let regen = self.loadouts[i].regen;
        let p = &mut self.players[i];
        if regen > 0.0 && p.hp < p.max_hp {
            p.hp = (p.hp + regen * DT).min(p.max_hp);
        }
        // Delayed damage drains: fast at first, never slower than DELAY_MIN_DPS.
        if p.pending_dmg > 0.0 {
            let step = (p.pending_dmg * (DT / DELAY_TAU)).max(DELAY_MIN_DPS * DT).min(p.pending_dmg);
            p.pending_dmg -= step;
            if p.pending_dmg < 1e-3 {
                p.pending_dmg = 0.0;
            }
            let by = p.pending_by;
            if !self.invulnerable() {
                self.players[i].hp -= step;
                if self.players[i].hp <= 0.0 {
                    self.lethal(i, by, 0, Vec2::ZERO, step);
                }
            }
        }
    }

    // ------------------------------------------------------------------ weapons & spawning

    /// How many more projectiles may spawn this tick (pool room and spawn budget).
    #[inline]
    fn spawn_room(&self) -> u32 {
        let pool_room = (self.projectiles.capacity() - self.projectiles.len()) as u32;
        let budget_room = self.budgets.spawns_per_tick.saturating_sub(self.stats.spawned);
        pool_room.min(budget_room)
    }

    /// Spawn a fan of `n` bullets. Degradation (L1/L3, damage-conserving): if the
    /// fan doesn't fit, an evenly spread subset carries the total damage.
    /// Work is O(spawned), never O(requested). Returns bullets spawned.
    #[allow(clippy::too_many_arguments)]
    fn spawn_fan(
        &mut self,
        origin: Vec2,
        base: Vec2,
        n: u32,
        spread: f32,
        jitter: f32,
        damage_each: f32,
        speed: f32,
        size_mul: f32,
        arch_i: u16,
        owner: u8,
        depth: u8,
    ) -> u32 {
        let n = n.max(1);
        let m = n.min(self.spawn_room());
        self.stats.spawn_overflow += n - m;
        if m == 0 {
            return 0;
        }
        let damage = damage_each * n as f32 / m as f32;
        let merged = n.div_ceil(m).min(u16::MAX as u32) as u16;
        let speed = speed.clamp(1.0, MAX_SPEED);
        for j in 0..m {
            let k = (j as u64 * n as u64 / m as u64) as u32;
            let t = if n > 1 { k as f32 / (n - 1) as f32 - 0.5 } else { 0.0 };
            let ang = spread * t + if jitter > 0.0 { jitter * self.rng.signed() } else { 0.0 };
            let dir = dmath::rotate(base, ang);
            let a = &self.archetypes[arch_i as usize];
            if self.projectiles.spawn(a, arch_i, owner, depth, origin, dir * speed) {
                let last = self.projectiles.len() - 1;
                self.projectiles.damage[last] = damage;
                self.projectiles.merged[last] = merged;
                if size_mul != 1.0 {
                    self.projectiles.radius[last] = soft_cap(a.radius * size_mul, crate::cards::SIZE_KNEE, crate::cards::SIZE_MAX);
                }
                self.stats.spawned += 1;
            }
        }
        m
    }

    fn fire(&mut self, pi: usize) {
        self.career[pi].shots += 1;
        let p = &self.players[pi];
        let gun = p.gun; // plain data, no heap
        let arch_i = gun.archetype;
        let base = p.aim;
        let origin = p.pos + base * 0.75;
        let (mut charge_dmg, mut charge_size) = (p.charge_damage, p.charge_size);
        let crit = self.loadouts[pi].crit;
        if crit > 0.0 && self.rng.range(0.0, 1.0) < crit {
            charge_dmg *= crate::cards::CRIT_MUL;
            charge_size *= 1.3;
        }
        let a = &self.archetypes[arch_i as usize];
        let (dmg, speed) = (a.damage * charge_dmg, a.speed);
        let n = gun.bullets_per_shot.max(1) as u32;
        self.spawn_fan(origin, base, n, gun.spread, gun.jitter, dmg, speed, charge_size, arch_i, pi as u8, 0);
        let p = &mut self.players[pi];
        p.charge_damage = 1.0;
        p.charge_size = 1.0;
        p.cloak = 0.0; // firing gives you away
        p.vel -= base * gun.recoil_speed();
        self.events.push(SimEvent {
            kind: EventKind::Fire,
            depth: 0,
            source: pi as u32,
            target: u32::MAX,
            pos: origin,
            value: dmg,
            actor: pi as u8,
            arch: arch_i,
            dir: base * speed,
        });
        self.visuals.push(self.tick, VisualKind::Muzzle, pi as u8, origin, base, n as f32);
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

    // ------------------------------------------------------------------ abilities

    fn use_ability(&mut self, i: usize, input: PlayerInput) {
        let Some(kind) = self.loadouts[i].ability else { return };
        self.career[i].abilities += 1;
        let l = &self.loadouts[i];
        let (aoe, knock_mul, deploy_hp, extra_time, explode) =
            (l.ability_aoe, l.ability_knockback, l.deploy_hp, l.deploy_extra_time, l.deploy_explode);
        let start = self.players[i].pos;
        let aim = self.players[i].aim;
        let tick = self.tick;
        match kind {
            AbilityKind::PhaseDash => {
                let dir = if input.move_x != 0 { Vec2::new(input.move_x.signum() as f32, 0.0) } else { aim };
                self.players[i].start_dash(dir);
                self.visuals.push(tick, VisualKind::Dash, i as u8, start, dir, 1.0);
            }
            AbilityKind::Grapple => {
                match self.raycast(start, aim, GRAPPLE_RANGE, i) {
                    RayHit::Terrain(point) => {
                        let p = &mut self.players[i];
                        p.grapple = Some(point);
                        p.grapple_timer = GRAPPLE_TIME;
                    }
                    RayHit::Player(j) => {
                        let d = dmath::normalize_or(self.players[j].pos - start, aim);
                        self.players[i].vel += d * GRAPPLE_YANK;
                        self.players[j].vel -= d * GRAPPLE_YANK;
                        self.players[j].last_hit_by = i as u8;
                    }
                    RayHit::None => {}
                }
                self.visuals.push(tick, VisualKind::Deploy, i as u8, start, aim * GRAPPLE_RANGE, 0.0);
            }
            AbilityKind::HoloDecoy => {
                let hp = (DECOY_HITS * deploy_hp).round().max(1.0);
                self.add_deployable(Deployable {
                    kind: DeployKind::Decoy,
                    owner: i as u8,
                    pos: start,
                    hp,
                    max_hp: hp,
                    timer: DECOY_TIME + extra_time,
                    fire_cd: 0.0,
                    aim,
                    explode,
                    alive: true,
                });
            }
            AbilityKind::GravityPulse => {
                let r = PULSE_RADIUS * aoe;
                self.add_field(Field {
                    kind: FieldKind::Attract,
                    owner: i as u8,
                    pos: start,
                    radius: r,
                    strength: PULSE_STRENGTH,
                    timer: PULSE_TIME,
                    duration: PULSE_TIME,
                    follow: false,
                });
                for j in 0..self.players.len() {
                    if !self.enemies(i, j) {
                        continue;
                    }
                    let q = &mut self.players[j];
                    if !q.alive {
                        continue;
                    }
                    let d = q.pos - start;
                    if d.length_squared() < r * r {
                        q.vel += dmath::normalize_or(d, Vec2::Y) * PULSE_SHOVE * knock_mul;
                        q.last_hit_by = i as u8;
                    }
                }
                self.visuals.push(tick, VisualKind::Pulse, i as u8, start, Vec2::Y, r);
            }
            AbilityKind::MiniTurret => {
                let hp = TURRET_HP * deploy_hp;
                self.add_deployable(Deployable {
                    kind: DeployKind::Turret,
                    owner: i as u8,
                    pos: start + Vec2::new(0.0, 1.3),
                    hp,
                    max_hp: hp,
                    timer: TURRET_TIME + extra_time,
                    fire_cd: 0.3,
                    aim,
                    explode,
                    alive: true,
                });
            }
            AbilityKind::NullifyPulse => {
                let r = NULLIFY_RADIUS * aoe;
                // Erase enemy fields and pending explosions already inside the dome.
                let owner = i as u8;
                let (teams, mine) = (self.owner_teams(), self.team_of(owner));
                let ally = move |o: u8| teams[o as usize] == mine;
                self.fields.retain(|f| ally(f.owner) || f.pos.distance_squared(start) > r * r);
                self.fuses.retain(|f| ally(f.owner) || f.pos.distance_squared(start) > r * r);
                self.add_field(Field {
                    kind: FieldKind::Erase,
                    owner,
                    pos: start,
                    radius: r,
                    strength: 0.0,
                    timer: NULLIFY_TIME,
                    duration: NULLIFY_TIME,
                    follow: false,
                });
                self.visuals.push(tick, VisualKind::Pulse, owner, start, Vec2::ZERO, r);
            }
            AbilityKind::PhaseAnchor => {
                let p = &mut self.players[i];
                if !p.anchor_used {
                    p.anchor = Some(start);
                    p.anchor_timer = ANCHOR_WINDOW;
                }
                self.visuals.push(tick, VisualKind::Deploy, i as u8, start, Vec2::ZERO, 1.0);
            }
        }
        let value = self.loadouts[i].arch.damage;
        let speed = self.loadouts[i].arch.speed;
        self.events.push(SimEvent {
            kind: EventKind::Ability,
            depth: 0,
            source: i as u32,
            target: u32::MAX,
            pos: start,
            value,
            actor: i as u8,
            arch: player_arch(i),
            dir: aim * speed,
        });
    }

    fn add_deployable(&mut self, d: Deployable) {
        let alive = self.deployables.iter().filter(|x| x.alive).count();
        if alive >= MAX_DEPLOYABLES {
            // Replace this owner's oldest deployable, if any; otherwise the cap holds.
            if let Some(k) = self.deployables.iter().position(|x| x.alive && x.owner == d.owner) {
                self.deployables[k].alive = false;
            } else {
                return;
            }
        }
        if self.deployables.len() >= MAX_DEPLOYABLES * 2 {
            self.deployables.retain(|x| x.alive);
        }
        if self.deployables.len() < MAX_DEPLOYABLES * 2 {
            self.visuals.push(self.tick, VisualKind::Deploy, d.owner, d.pos, Vec2::ZERO, 1.0);
            self.deployables.push(d);
        }
    }

    fn add_field(&mut self, f: Field) {
        // One following field per holder and kind: a new one refreshes it.
        if f.follow
            && let Some(o) = self.fields.iter_mut().find(|o| o.follow && o.owner == f.owner && o.kind == f.kind)
        {
            o.radius = o.radius.max(f.radius);
            o.strength = o.strength.max(f.strength);
            o.timer = o.timer.max(f.timer);
            o.duration = o.duration.max(f.duration);
            return;
        }
        if self.fields.len() < MAX_FIELDS {
            self.fields.push(f);
        }
    }

    fn raycast(&self, from: Vec2, dir: Vec2, range: f32, me: usize) -> RayHit {
        let step = 0.1;
        let n = (range / step) as u32;
        for k in 1..=n {
            let p = from + dir * (k as f32 * step);
            for (j, q) in self.players.iter().enumerate() {
                if j != me && q.alive && q.pos.distance_squared(p) < 0.6 * 0.6 {
                    return RayHit::Player(j);
                }
            }
            let solid = self
                .map
                .rects
                .iter()
                .chain(self.prop_rects.iter())
                .any(|r| p.x > r.min.x && p.x < r.max.x && p.y > r.min.y && p.y < r.max.y);
            if solid {
                return RayHit::Terrain(from + dir * ((k as f32 - 1.0) * step));
            }
        }
        RayHit::None
    }

    fn update_deployables(&mut self) {
        let tick = self.tick;
        for k in 0..self.deployables.len() {
            if !self.deployables[k].alive {
                continue;
            }
            let d = &mut self.deployables[k];
            d.timer -= DT;
            if d.timer <= 0.0 {
                self.destroy_deployable(k);
                continue;
            }
            match d.kind {
                DeployKind::Decoy => {
                    let owner = d.owner as usize;
                    if owner < self.players.len() {
                        let aim = self.players[owner].aim;
                        self.deployables[k].aim = aim;
                    }
                }
                DeployKind::Turret => {
                    d.fire_cd -= DT;
                    if d.fire_cd > 0.0 {
                        continue;
                    }
                    let (pos, owner) = (d.pos, d.owner);
                    let mut best = (f32::INFINITY, Vec2::ZERO);
                    for (j, q) in self.players.iter().enumerate() {
                        if self.enemies(owner as usize, j) && q.alive && q.intangible <= 0.0 {
                            let d2 = q.pos.distance_squared(pos);
                            if d2 < best.0 && d2 < TURRET_RANGE * TURRET_RANGE {
                                best = (d2, q.pos);
                            }
                        }
                    }
                    if best.0.is_finite() {
                        let dir = dmath::normalize_or(best.1 - pos, Vec2::X);
                        let a = &self.archetypes[ARCH_TURRET as usize];
                        let (dmg, speed) = (a.damage, a.speed);
                        self.spawn_fan(pos + dir * 0.5, dir, 1, 0.0, 0.02, dmg, speed, 1.0, ARCH_TURRET, owner, 0);
                        self.visuals.push(tick, VisualKind::Muzzle, owner, pos + dir * 0.5, dir, 0.5);
                        self.deployables[k].aim = dir;
                    }
                    self.deployables[k].fire_cd = TURRET_FIRE;
                }
            }
        }
    }

    fn destroy_deployable(&mut self, k: usize) {
        let d = self.deployables[k];
        if !d.alive {
            return;
        }
        self.deployables[k].alive = false;
        self.visuals.push(self.tick, VisualKind::Shatter, d.owner, d.pos, Vec2::Y, 1.0);
        if d.explode {
            self.explode(d.owner, d.pos, 2.5, 25.0, 8.0, 1);
        }
    }

    fn update_fields_and_fuses(&mut self) {
        for f in &mut self.fields {
            f.timer -= DT;
        }
        for f in self.fields.iter_mut().filter(|f| f.follow) {
            match self.players.get(f.owner as usize) {
                Some(p) if p.alive => f.pos = p.pos,
                _ => f.timer = 0.0,
            }
        }
        self.fields.retain(|f| f.timer > 0.0);
        // Slow zones act on enemy players.
        let teams = self.owner_teams();
        for f in &self.fields {
            if f.kind != FieldKind::SlowPlayers {
                continue;
            }
            let team = teams[f.owner as usize];
            for (j, p) in self.players.iter_mut().enumerate() {
                if j as u8 != f.owner && p.team != team && p.alive && p.pos.distance_squared(f.pos) < f.radius * f.radius {
                    p.slow = p.slow.max(f.strength);
                    p.slow_timer = p.slow_timer.max(0.15);
                }
            }
        }
        // Harmful and healing zones.
        for k in 0..self.fields.len() {
            let f = self.fields[k];
            if !matches!(f.kind, FieldKind::Harm | FieldKind::Mend) {
                continue;
            }
            let team = teams[f.owner as usize];
            for j in 0..self.players.len() {
                let p = &mut self.players[j];
                let reach = f.radius + p.hit_radius();
                if !p.alive || p.pos.distance_squared(f.pos) >= reach * reach {
                    continue;
                }
                let friendly = j as u8 == f.owner || p.team == team;
                if f.kind == FieldKind::Mend && friendly {
                    p.hp = (p.hp + f.strength * DT).min(p.max_hp.max(p.hp));
                } else if f.kind == FieldKind::Harm && !friendly && p.intangible <= 0.0 {
                    p.last_hit_by = f.owner;
                    if self.tick.is_multiple_of(20) {
                        let pos = p.pos;
                        self.visuals.push(self.tick, VisualKind::Status, f.owner, pos, Vec2::Y, 1.0);
                    }
                    self.damage_player(j, f.strength * DT, f.owner, Vec2::ZERO, 0, Dmg::Hazard);
                }
            }
        }
        let mut k = 0;
        while k < self.fuses.len() {
            self.fuses[k].timer -= DT;
            if self.fuses[k].timer <= 0.0 {
                let f = self.fuses.swap_remove(k);
                self.explode(f.owner, f.pos, f.radius, f.damage, 6.0, f.depth);
            } else {
                k += 1;
            }
        }
    }

    fn update_hazards(&mut self) {
        // Closing Ring.
        if let Some(r) = self.ring_radius() {
            let c = self.ring_center();
            for i in 0..self.players.len() {
                let p = &self.players[i];
                if p.alive && p.pos.distance_squared(c) > r * r {
                    self.damage_player(i, RING_DPS * DT, NO_PLAYER, Vec2::ZERO, 0, Dmg::Hazard);
                }
            }
        }
        // Equalizer timers.
        for i in 0..self.disabled.len() {
            if let Some((slot, t)) = self.disabled[i] {
                let t = t - DT;
                if t <= 0.0 {
                    self.disabled[i] = None;
                    self.recompile(i);
                } else {
                    self.disabled[i] = Some((slot, t));
                }
            }
        }
    }

    // ------------------------------------------------------------------ damage

    /// All damage to players goes through here: block/parry/immunity, damage cap,
    /// Phase Anchor rewinds, kill credit, events.
    fn damage_player(&mut self, pi: usize, dmg: f32, by: u8, knock: Vec2, depth: u8, kind: Dmg) {
        // Friendly fire: teammates are only hurt when the ruleset allows that kind.
        if (by as usize) < self.players.len() && by as usize != pi && !self.enemies(by as usize, pi) {
            let allowed = match kind {
                Dmg::Bullet { .. } | Dmg::Direct | Dmg::Unblockable => self.ruleset.friendly_fire_bullets,
                Dmg::Area | Dmg::Hazard => self.ruleset.friendly_fire_explosions,
            };
            if !allowed {
                return;
            }
        }
        let tick = self.tick;
        let invulnerable = self.invulnerable() || (pi < 32 && self.invincible & (1 << pi) != 0);
        let mode_taken = self.mode_damage_taken(pi);
        let p = &mut self.players[pi];
        if !p.alive || (p.intangible > 0.0 && kind != Dmg::Hazard) || dmg <= 0.0 {
            return;
        }
        let blocked = match kind {
            Dmg::Area => p.aoe_immune > 0.0 || p.blocking(),
            Dmg::Direct => p.blocking(),
            Dmg::Hazard => p.guard_up(),
            Dmg::Bullet { .. } | Dmg::Unblockable => false,
        };
        if blocked {
            if kind == Dmg::Hazard {
                p.shield = (p.shield - DT * 0.5).max(0.0);
                return;
            }
            p.shield = (p.shield - (dmg / 200.0).max(0.05)).max(0.0);
            self.stats.blocks += 1;
            self.career[pi].blocks += 1;
            let pos = p.pos;
            self.visuals.push(tick, VisualKind::Block, pi as u8, pos, -dmath::normalize_or(knock, Vec2::Y), dmg);
            self.events.push(SimEvent {
                kind: EventKind::Block,
                depth,
                source: EFFECT_SOURCE,
                target: by as u32,
                pos,
                value: dmg,
                actor: pi as u8,
                arch: player_arch(pi),
                dir: knock,
            });
            return;
        }
        let l = &self.loadouts[pi];
        // Skipped at 1.0 so damage outside Hot Potato is bit-identical to before modes.
        let taken = if mode_taken != 1.0 { l.damage_taken * mode_taken } else { l.damage_taken };
        let taken = if l.healthy_armor > 0.0 && p.hp >= p.max_hp * 0.9 { taken * (1.0 - l.healthy_armor) } else { taken };
        let dmg = (dmg * taken).min(l.damage_cap * p.max_hp);
        p.vel += knock;
        if by != NO_PLAYER && by as usize != pi {
            p.last_hit_by = by;
        }
        // Temporary HP soaks damage first.
        let soaked = if invulnerable { 0.0 } else { dmg.min(p.temp_hp) };
        p.temp_hp -= soaked;
        if !invulnerable {
            let dmg = dmg - soaked;
            // Delayed Damage cards: part of the hit is queued and drained in `statuses`.
            if l.delayed > 0.0 && kind != Dmg::Hazard {
                let later = dmg * l.delayed;
                p.hp -= dmg - later;
                p.pending_dmg += later;
                p.pending_by = by;
            } else {
                p.hp -= dmg;
            }
        }
        let pos = p.pos;
        let lethal = p.hp <= 0.0;
        if kind != Dmg::Hazard {
            self.stats.hits += 1;
            if by != NO_PLAYER {
                let (arch, source) = match kind {
                    Dmg::Bullet { arch, source } => (arch, source),
                    _ => (player_arch(by as usize), EFFECT_SOURCE),
                };
                self.events.push(SimEvent {
                    kind: EventKind::Hit,
                    depth,
                    source,
                    target: pi as u32,
                    pos,
                    value: dmg,
                    actor: by,
                    arch,
                    dir: knock,
                });
            }
        }
        // Hurt triggers (only queued for holders of such cards; never for burn / ring ticks).
        if kind != Dmg::Hazard && self.loadouts[pi].mask & On::Hurt.bit() != 0 {
            self.events.push(SimEvent {
                kind: EventKind::Hurt,
                depth,
                source: EFFECT_SOURCE,
                target: if by != NO_PLAYER && (by as usize) < self.players.len() { by as u32 } else { u32::MAX },
                pos,
                value: dmg,
                actor: pi as u8,
                arch: player_arch(pi),
                dir: knock,
            });
        }
        if lethal {
            self.lethal(pi, by, depth, knock, dmg);
        }
        if matches!(kind, Dmg::Bullet { .. }) {
            self.mode_on_bullet_hit(pi, by);
        }
    }

    fn lethal(&mut self, pi: usize, by: u8, depth: u8, knock: Vec2, dmg: f32) {
        let tick = self.tick;
        let p = &mut self.players[pi];
        if let Some(anchor) = p.anchor
            && p.anchor_timer > 0.0
            && !p.anchor_used
        {
            // Phase Anchor: rewind instead of dying (once per round).
            let from = p.pos;
            p.pos = anchor;
            p.prev = anchor;
            p.vel = Vec2::ZERO;
            p.hp = ANCHOR_HP * p.max_hp;
            p.anchor_used = true;
            p.anchor = None;
            p.anchor_timer = 0.0;
            p.grapple = None;
            p.burn_timer = 0.0;
            p.burn_dps = 0.0;
            self.visuals.push(tick, VisualKind::Rewind, pi as u8, anchor, from - anchor, 1.0);
            return;
        }
        if p.revives_left > 0 {
            // Revive cards: back on your feet in place, briefly untouchable.
            p.revives_left -= 1;
            p.hp = REVIVE_HP * p.max_hp;
            p.intangible = p.intangible.max(REVIVE_GRACE);
            p.burn_timer = 0.0;
            p.burn_dps = 0.0;
            p.pending_dmg = 0.0;
            p.freeze_timer = 0.0;
            let pos = p.pos;
            self.visuals.push(tick, VisualKind::Rewind, pi as u8, pos, Vec2::Y, 1.0);
            return;
        }
        p.hp = 0.0;
        p.alive = false;
        p.grapple = None;
        p.pending_dmg = 0.0;
        p.cloak = 0.0;
        if let Some(secs) = self.take_respawn(pi) {
            self.players[pi].respawn_timer = secs;
        }
        let p = &self.players[pi];
        let (pos, last_hit_by) = (p.pos, p.last_hit_by);
        // Only real opponents get credit (stress-scene bullets use owner ids past the
        // roster; friendly fire doesn't count as a kill).
        let n = self.career.len();
        let credit = |k: u8| k != NO_PLAYER && (k as usize) < n && self.enemies(k as usize, pi);
        let killer = if credit(by) {
            by
        } else if credit(last_hit_by) {
            last_hit_by
        } else {
            NO_PLAYER
        };
        self.career[pi].deaths += 1;
        if killer != NO_PLAYER {
            self.career[killer as usize].kills += 1;
        }
        self.events.push(SimEvent {
            kind: EventKind::Kill,
            depth,
            source: u32::MAX,
            target: pi as u32,
            pos,
            value: dmg,
            actor: killer,
            arch: if killer == NO_PLAYER { u16::MAX } else { player_arch(killer as usize) },
            dir: knock,
        });
        self.visuals.push(tick, VisualKind::Kill, pi as u8, pos, knock, dmg);
        self.mode_on_death(pi, killer);
    }

    /// Area damage. Radius is soft-capped; enemy Nullify domes swallow it;
    /// very large blasts hurt their owner point-blank.
    fn explode(&mut self, actor: u8, pos: Vec2, radius: f32, damage: f32, knockback: f32, depth: u8) {
        let r = soft_cap(radius, AOE_KNEE, AOE_MAX);
        let team = self.team_of(actor);
        let nullified = self
            .fields
            .iter()
            .any(|f| f.kind == FieldKind::Erase && self.team_of(f.owner) != team && f.pos.distance_squared(pos) < f.radius * f.radius);
        if nullified {
            self.visuals.push(self.tick, VisualKind::Fizzle, actor, pos, Vec2::Y, r * 0.2);
            return;
        }
        self.visuals.push(self.tick, VisualKind::Explode, actor, pos, Vec2::Y, r);
        for j in 0..self.players.len() {
            let q = &self.players[j];
            if j as u8 == actor || !q.alive {
                continue;
            }
            let d = q.pos - pos;
            let reach = r + q.hit_radius();
            if d.length_squared() < reach * reach {
                let knock = dmath::normalize_or(d, Vec2::Y) * knockback;
                self.damage_player(j, damage, actor, knock, depth, Dmg::Area);
            }
        }
        // Point-blank self-damage for extreme blasts.
        if r >= AOE_KNEE && (actor as usize) < self.players.len() {
            let q = &self.players[actor as usize];
            if q.alive && q.pos.distance_squared(pos) < (r * 0.4) * (r * 0.4) {
                let knock = dmath::normalize_or(q.pos - pos, Vec2::Y) * knockback;
                self.damage_player(actor as usize, damage * 0.5, NO_PLAYER, knock, depth, Dmg::Area);
            }
        }
        // Enemy deployables (teammates' too under explosive friendly fire) and any props in range.
        let ff = self.ruleset.friendly_fire_explosions;
        for k in 0..self.deployables.len() {
            let d = self.deployables[k];
            let hostile = d.owner != actor && (ff || self.team_of(d.owner) != team);
            if d.alive && hostile && d.pos.distance_squared(pos) < (r + d.radius()) * (r + d.radius()) {
                self.hurt_deployable(k, damage);
            }
        }
        for k in 0..self.props.len() {
            let pr = self.props[k];
            if pr.alive && pr.rect.center().distance_squared(pos) < (r + 0.6) * (r + 0.6) {
                if pr.dynamic {
                    let away = dmath::normalize_or(pr.rect.center() - pos, Vec2::Y);
                    let shove = (knockback * BLAST_SHOVE / pr.mass()).min(PROP_MAX_SHOVE * 2.0);
                    let p = &mut self.props[k];
                    p.vel += away * shove + Vec2::new(0.0, shove * 0.25);
                    if actor != NO_PLAYER {
                        p.last_by = actor;
                    }
                }
                self.hurt_prop(k, damage, actor, depth);
            }
        }
    }

    fn hurt_deployable(&mut self, k: usize, dmg: f32) {
        let d = &mut self.deployables[k];
        if !d.alive {
            return;
        }
        d.hp -= match d.kind {
            DeployKind::Decoy => 1.0,
            DeployKind::Turret => dmg,
        };
        if d.hp <= 0.0 {
            self.destroy_deployable(k);
        }
    }

    fn hurt_prop(&mut self, k: usize, dmg: f32, by: u8, depth: u8) {
        let p = &mut self.props[k];
        if !p.alive || p.steel {
            return;
        }
        p.hp -= dmg;
        if p.hp > 0.0 {
            return;
        }
        p.alive = false;
        let (center, barrel) = (p.rect.center(), p.barrel);
        self.visuals.push(self.tick, VisualKind::Shatter, by.min(7), center, Vec2::Y, if barrel { 2.0 } else { 1.0 });
        self.rebuild_prop_rects();
        if barrel {
            // Chains through other barrels; bounded by the prop count.
            self.explode(by, center, BARREL_RADIUS, BARREL_DAMAGE, 12.0, depth.saturating_add(1));
        }
    }

    fn rebuild_prop_rects(&mut self) {
        self.prop_rects.clear();
        for p in &self.props {
            if p.alive {
                self.prop_rects.push(p.rect);
            }
        }
    }

    // ------------------------------------------------------------------ map physics boxes

    /// Place the map's physics boxes (every round start).
    fn spawn_map_boxes(&mut self) {
        for b in &self.map.boxes {
            if self.props.len() < MAX_PROPS {
                self.props.push(Prop::physics(b));
            }
        }
    }

    /// Players shove boxes they walk into, then every box falls, slides and
    /// collides (axis by axis, in index order: deterministic). Boxes treat
    /// the map, other boxes and living players as solid; one that lands hard on a
    /// player crushes them (credit to whoever last shoved it).
    fn update_props(&mut self, pushes: &[i8; MAX_PLAYERS]) {
        if !self.props.iter().any(|p| p.alive && p.dynamic) {
            return;
        }
        let tick = self.tick;
        for (i, &dir) in pushes.iter().enumerate().take(self.players.len()) {
            let pl = &self.players[i];
            if dir == 0 || !pl.alive {
                continue;
            }
            let (pos, feet) = (pl.pos, pl.pos.y - PLAYER_HALF.y);
            let probe = pos + Vec2::new(dir as f32 * 0.06, 0.0);
            let half = PLAYER_HALF - Vec2::new(0.0, 0.08);
            for p in self.props.iter_mut() {
                let ahead = if dir > 0 { p.rect.center().x > pos.x } else { p.rect.center().x < pos.x };
                if !p.alive || !p.dynamic || !ahead || feet > p.rect.max.y - 0.1 || !p.rect.overlaps_aabb(probe, half) {
                    continue;
                }
                let top = if p.steel { PUSH_SPEED * 0.45 } else { PUSH_SPEED };
                let along = p.vel.x * dir as f32;
                if along < top {
                    p.vel.x += dir as f32 * (PUSH_ACCEL * DT).min(top - along);
                }
                p.last_by = i as u8;
            }
        }
        let gravity = self.effective_gravity();
        let size = self.map.size;
        for k in 0..self.props.len() {
            let mut p = self.props[k];
            if !p.alive || !p.dynamic {
                continue;
            }
            let half = (p.rect.max - p.rect.min) * 0.5;
            let mut c = p.rect.center();
            let grounded = self.prop_solid_at(k, c - Vec2::new(0.0, 0.02), half);
            p.vel.y -= gravity * DT;
            if grounded {
                let f = PROP_FRICTION * DT * if p.steel { 1.6 } else { 1.0 };
                p.vel.x = if p.vel.x > 0.0 { (p.vel.x - f).max(0.0) } else { (p.vel.x + f).min(0.0) };
            }
            p.vel = p.vel.clamp(Vec2::splat(-PROP_MAX_SPEED), Vec2::splat(PROP_MAX_SPEED));
            if p.vel.x != 0.0 && self.prop_move_axis(k, &mut c, half, p.vel.x * DT, true).is_some() {
                p.vel.x *= -0.15;
            }
            if p.vel.y != 0.0 {
                let fall = -p.vel.y;
                if let Some(hit) = self.prop_move_axis(k, &mut c, half, p.vel.y * DT, false) {
                    p.vel.y = 0.0;
                    if let PropTouch::Player(j) = hit
                        && fall > CRUSH_MIN_SPEED
                        && c.y > self.players[j].pos.y
                    {
                        let dmg = ((fall - CRUSH_MIN_SPEED) * CRUSH_DAMAGE_PER_MS * p.mass().min(4.0)).min(CRUSH_MAX_DAMAGE);
                        let by = if p.last_by == j as u8 { NO_PLAYER } else { p.last_by };
                        self.visuals.push(tick, VisualKind::Impact, j as u8, self.players[j].pos, Vec2::NEG_Y, 1.0);
                        self.damage_player(j, dmg, by, Vec2::new(0.0, -4.0), 0, Dmg::Area);
                    }
                }
            }
            p.rect = Rect { min: c - half, max: c + half };
            // Out of the arena (open maps): gone for this round.
            if c.y < -4.0 || c.x < -4.0 || c.x > size.x + 4.0 {
                p.alive = false;
            }
            self.props[k] = p;
        }
        self.rebuild_prop_rects();
    }

    /// Would prop `k`, centred at `c`, overlap the map, another live box or a living player?
    fn prop_solid_at(&self, k: usize, c: Vec2, half: Vec2) -> bool {
        self.map.aabb_hits(c, half)
            || self.props.iter().enumerate().any(|(o, q)| o != k && q.alive && q.rect.overlaps_aabb(c, half))
            || self.players.iter().any(|pl| pl.alive && overlaps(c, half, pl.pos, PLAYER_HALF))
    }

    /// Move prop `k` along one axis, stopping flush against the first solid in
    /// the way. Solids it already overlapped at the start are ignored (so a box
    /// stuck in something works itself free instead of jumping across it).
    fn prop_move_axis(&self, k: usize, c: &mut Vec2, half: Vec2, delta: f32, x_axis: bool) -> Option<PropTouch> {
        let old = *c;
        if x_axis {
            c.x += delta;
        } else {
            c.y += delta;
        }
        let mut hit = None;
        let mut stop = |min: Vec2, max: Vec2, what: PropTouch, c: &mut Vec2| {
            let r = Rect { min, max };
            // Only solids it was already deep inside are skipped (a box resting on a
            // platform may overlap it by a rounding error; that one must still hold it).
            if !r.overlaps_aabb(*c, half) || r.overlaps_aabb(old, half - Vec2::splat(crate::map::BOX_TOUCH * 2.0)) {
                return;
            }
            if x_axis {
                c.x = if delta > 0.0 { r.min.x - half.x } else { r.max.x + half.x };
            } else {
                c.y = if delta > 0.0 { r.min.y - half.y } else { r.max.y + half.y };
            }
            hit = Some(what);
        };
        for r in &self.map.rects {
            stop(r.min, r.max, PropTouch::Map, c);
        }
        for (o, q) in self.props.iter().enumerate() {
            if o != k && q.alive {
                stop(q.rect.min, q.rect.max, PropTouch::Prop, c);
            }
        }
        for (j, pl) in self.players.iter().enumerate() {
            if pl.alive {
                stop(pl.pos - PLAYER_HALF, pl.pos + PLAYER_HALF, PropTouch::Player(j), c);
            }
        }
        hit
    }

    // ------------------------------------------------------------------ sawblades

    /// Sawblades hurt and fling players (one hit per `SAW_COOLDOWN`, blockable)
    /// and grind through boxes. Their positions are a function of the round tick.
    fn update_saws(&mut self, fighting: bool) {
        if self.map.saws.is_empty() {
            return;
        }
        for cd in &mut self.saw_cd {
            *cd = cd.saturating_sub(1);
        }
        if !fighting {
            return;
        }
        let (tick, t) = (self.tick, self.round_ticks as f32);
        for s in 0..self.map.saws.len() {
            let saw = self.map.saws[s];
            let c = saw.pos(t);
            let reach = saw.radius + PLAYER_HIT_RADIUS * 0.8;
            for i in 0..self.players.len() {
                let p = &self.players[i];
                if !p.alive || self.saw_cd[i] > 0 || p.pos.distance_squared(c) >= reach * reach {
                    continue;
                }
                let away = dmath::normalize_or(p.pos - c, Vec2::Y);
                let knock = away * SAW_KNOCK + Vec2::new(0.0, SAW_LIFT);
                self.saw_cd[i] = SAW_COOLDOWN;
                self.visuals.push(tick, VisualKind::Impact, i as u8, c + away * saw.radius, away, saw.radius);
                self.damage_player(i, SAW_DAMAGE, NO_PLAYER, knock, 0, Dmg::Area);
            }
            for k in 0..self.props.len() {
                let pr = self.props[k];
                let mut probe = c;
                if !pr.alive || crate::map::push_circle_out(&pr.rect, &mut probe, saw.radius).is_none() {
                    continue;
                }
                if pr.dynamic {
                    let away = dmath::normalize_or(pr.rect.center() - c, Vec2::Y);
                    let p = &mut self.props[k];
                    p.vel += away * (SAW_PROP_SHOVE * DT / pr.mass());
                }
                if tick.is_multiple_of(8) {
                    self.visuals.push(
                        tick,
                        VisualKind::Impact,
                        7,
                        c + dmath::normalize_or(pr.rect.center() - c, Vec2::Y) * saw.radius,
                        Vec2::Y,
                        0.5,
                    );
                }
                self.hurt_prop(k, SAW_PROP_DPS * DT, pr.last_by, 0);
            }
        }
    }

    // ------------------------------------------------------------------ flags

    fn apply_flags(&mut self) {
        let tick = self.tick;
        let np = self.players.len();
        self.dead.clear();
        self.bounce_seeks = 0;
        for fi in 0..self.flagged.len() {
            let iu = self.flagged[fi];
            let i = iu as usize;
            let pool = &self.projectiles;
            let f = pool.flags[i];
            let m = pool.meta[i];
            let (owner, arch, depth) = (meta_owner(m), meta_arch(m), meta_depth(m));
            let (pos, mut vel, mut dmg, r, id) = (pool.pos[i], pool.vel[i], pool.damage[i], pool.radius[i], pool.id[i]);
            let mut dead = f & flag::DEAD != 0;
            if let Some(a) = self.archetypes.get(arch as usize)
                && a.growth > 0.0
            {
                dmg *= a.growth_factor(pool.life[i]);
            }
            if f & flag::BOUNCED != 0 {
                if f & flag::DEAD == 0 {
                    (vel, dmg) = self.bounce_cards(i, dmg);
                }
                self.stats.bounces += 1;
                self.events.push(SimEvent {
                    kind: EventKind::Bounce,
                    depth,
                    source: id,
                    target: u32::MAX,
                    pos,
                    value: dmg,
                    actor: owner,
                    arch,
                    dir: vel,
                });
                self.visuals.push(tick, VisualKind::Impact, owner, self.projectiles.anchor[i], vel, r);
            }
            if f & flag::PROP != 0 {
                for k in 0..self.props.len() {
                    let pr = self.props[k];
                    let mut probe = pos;
                    if pr.alive && crate::map::push_circle_out(&pr.rect, &mut probe, r + 0.05).is_some() {
                        if pr.dynamic {
                            let shove = (BULLET_SHOVE * dmg.min(80.0) / pr.mass()).min(PROP_MAX_SHOVE);
                            let p = &mut self.props[k];
                            p.vel += dmath::normalize_or(vel, Vec2::X) * shove;
                            p.last_by = owner;
                        }
                        self.hurt_prop(k, dmg, owner, depth);
                        break;
                    }
                }
            }
            let mut reflected = false;
            if let Some(ti) = flag::hit_target(f) {
                let a = &self.archetypes[arch as usize];
                let dir = dmath::normalize_or(vel, Vec2::X);
                // Hits pop the target up a little, so a grounded player gets launched too.
                // The lift tops up to a limit: a volley of pellets doesn't stack it.
                let rising = if ti < np { self.players[ti].vel.y.max(0.0) } else { 0.0 };
                let lift = (a.knockback * HIT_LIFT).min(MAX_HIT_LIFT - rising).max(0.0);
                let knock = dir * a.knockback + Vec2::new(0.0, lift);
                if ti < np {
                    if self.players[ti].parrying() {
                        self.reflect(i, ti, owner);
                        reflected = true;
                    } else if self.players[ti].guard_up() {
                        self.damage_player(ti, dmg, owner, knock, depth, Dmg::Direct);
                        dead = true; // a held block stops piercing bullets too
                    } else {
                        self.damage_player(ti, dmg, owner, knock, depth, Dmg::Bullet { arch, source: id });
                        self.visuals.push(tick, VisualKind::Hit, owner, pos, dir, dmg);
                    }
                } else {
                    // Deployable targets follow players in the target list, in storage
                    // order (entities are only swept at the end of the tick).
                    let k = ti - np;
                    if k < self.deployables.len() {
                        self.hurt_deployable(k, dmg);
                        self.visuals.push(tick, VisualKind::Hit, owner, pos, dir, dmg * 0.5);
                    }
                }
            }
            if !reflected && dead {
                if f & (flag::FIZZLED | flag::EXPIRED) != 0 {
                    self.events.push(SimEvent {
                        kind: EventKind::Expire,
                        depth,
                        source: id,
                        target: u32::MAX,
                        pos,
                        value: dmg,
                        actor: owner,
                        arch,
                        dir: vel,
                    });
                    self.visuals.push(tick, VisualKind::Fizzle, owner, pos, vel, r);
                } else if f & flag::ERASED != 0 {
                    self.visuals.push(tick, VisualKind::Fizzle, owner, pos, vel, r * 0.5);
                }
                self.dead.push(iu);
            }
        }
    }

    /// `BounceDamage` and `BounceSeek`: a bullet that just bounced hits harder and may turn
    /// at the nearest opponent in sight. Returns its velocity and damage (`dmg` = damage of
    /// this hit, growth included).
    fn bounce_cards(&mut self, i: usize, dmg: f32) -> (Vec2, f32) {
        let m = self.projectiles.meta[i];
        let (owner, vel) = (meta_owner(m), self.projectiles.vel[i]);
        let Some(a) = self.archetypes.get(meta_arch(m) as usize) else { return (vel, dmg) };
        let (gain, seek, base) = (a.bounce_damage, a.bounce_seek, a.damage);
        let mut out = (vel, dmg);
        if gain > 0.0 {
            let was = self.projectiles.damage[i];
            // Charged and merged shots may start above the cap: they keep what they have.
            let cap = (base * crate::cards::BOUNCE_DAMAGE_MAX * self.projectiles.merged[i] as f32).max(was);
            let now = (was * (1.0 + gain)).min(cap);
            self.projectiles.damage[i] = now;
            out.1 = dmg * (now / was.max(1e-6));
        }
        if seek && self.bounce_seeks < MAX_BOUNCE_SEEKS {
            self.bounce_seeks += 1;
            let pos = self.projectiles.pos[i];
            let team = self.team_of(owner);
            let mut best = (BOUNCE_SEEK_RANGE * BOUNCE_SEEK_RANGE, Vec2::ZERO);
            for q in &self.players {
                let d2 = q.pos.distance_squared(pos);
                let foe = q.index != owner && q.team != team && q.alive && q.intangible <= 0.0;
                if foe && d2 < best.0 && q.visible_at(d2) && self.clear_line(pos, q.pos) {
                    best = (d2, q.pos - pos);
                }
            }
            if best.1 != Vec2::ZERO {
                out.0 = dmath::normalize_or(best.1, vel) * vel.length();
                self.projectiles.vel[i] = out.0;
            }
        }
        out
    }

    /// No wall between `a` and `b` (sampled finer than the thinnest wall).
    fn clear_line(&self, a: Vec2, b: Vec2) -> bool {
        let n = ((b - a).length() / 0.2).ceil().max(1.0) as u32;
        (1..n).all(|k| !self.map.aabb_hits(a.lerp(b, k as f32 / n as f32), Vec2::splat(0.02)))
    }

    /// Parry: send projectile `i` back at its shooter, owned by the parrier.
    fn reflect(&mut self, i: usize, parrier: usize, shooter: u8) {
        let tick = self.tick;
        let (rs, rd) = (self.loadouts[parrier].reflect_speed, self.loadouts[parrier].reflect_damage);
        let pp = self.players[parrier].pos;
        let pool = &mut self.projectiles;
        let v = pool.vel[i];
        let speed = ((v.x * v.x + v.y * v.y).sqrt() * rs).clamp(8.0, MAX_SPEED);
        let dir = if (shooter as usize) < self.players.len() && self.players[shooter as usize].alive {
            dmath::normalize_or(self.players[shooter as usize].pos - pp, -v)
        } else {
            dmath::normalize_or(-v, Vec2::X)
        };
        let m = pool.meta[i];
        let depth = meta_depth(m).saturating_add(1);
        pool.meta[i] = pack_meta(meta_arch(m), parrier as u8, depth);
        pool.vel[i] = dir * speed;
        pool.pos[i] = pp + dir * (PLAYER_HIT_RADIUS + pool.radius[i] + 0.1);
        pool.prev[i] = pool.pos[i];
        pool.anchor[i] = pool.pos[i];
        pool.damage[i] *= rd;
        pool.life[i] = pool.life[i].max(1.5);
        pool.pierce[i] = crate::projectile::pierce::pack(crate::projectile::pierce::left(pool.pierce[i]), 0);
        let (pos, dmg, id) = (pool.pos[i], pool.damage[i], pool.id[i]);
        self.players[parrier].parry_success = true;
        self.stats.parries += 1;
        self.career[parrier].parries += 1;
        self.events.push(SimEvent {
            kind: EventKind::Parry,
            depth,
            source: id,
            target: shooter as u32,
            pos,
            value: dmg,
            actor: parrier as u8,
            arch: player_arch(parrier),
            dir: dir * speed,
        });
        self.visuals.push(tick, VisualKind::Parry, parrier as u8, pos, dir, dmg);
    }

    // ------------------------------------------------------------------ triggers

    /// Iterative FIFO over this tick's events (plus last tick's deferred ones).
    /// Actions may append events; depth and the per-tick budget bound the work.
    fn run_triggers(&mut self) {
        std::mem::swap(&mut self.carry, &mut self.deferred); // no allocation: both preallocated
        let mut budget = self.budgets.triggers_per_tick;
        let carry_len = self.carry.len();
        let mut k = 0;
        let mut rounds = 0;
        loop {
            while k < carry_len + self.events.len() {
                let e = if k < carry_len { self.carry[k] } else { self.events.get(k - carry_len) };
                k += 1;
                self.process_event(e, &mut budget);
            }
            // Scripts run batched after the queue drains; the events their commands
            // cause are processed by the next pass. Bounded number of passes.
            if self.script_calls.is_empty() || rounds >= crate::script::MAX_SCRIPT_ROUNDS {
                break;
            }
            rounds += 1;
            self.flush_scripts();
        }
        self.script_calls.clear();
        self.carry.clear();
    }

    fn world_view(&self) -> crate::script::WorldView {
        let mut v = crate::script::WorldView {
            tick: self.tick as u32,
            n_players: self.players.len().min(ss_mod_api::MAX_PLAYERS) as u32,
            map_w: self.map.size.x,
            map_h: self.map.size.y,
            max_commands: ss_mod_api::MAX_COMMANDS as u32,
            ..Default::default()
        };
        for (i, p) in self.players.iter().take(ss_mod_api::MAX_PLAYERS).enumerate() {
            v.players[i] = ss_mod_api::PlayerView {
                pos: p.pos.to_array(),
                vel: p.vel.to_array(),
                aim: p.aim.to_array(),
                hp: p.hp,
                max_hp: p.max_hp,
                alive: p.alive as u32,
                score: p.score,
                index: i as u32,
                team: p.team as u32,
            };
        }
        v.mode = self.mode_view();
        v
    }

    /// Hand queued calls to the script host, one batch per mod (first-appearance
    /// order), and apply the returned commands.
    fn flush_scripts(&mut self) {
        let Some(mut host) = self.script_host.take() else {
            self.script_calls.clear();
            return;
        };
        let mut done: [u32; 16] = [0; 16];
        let mut nd = 0;
        for idx in 0..self.script_calls.len() {
            let ns = self.script_calls[idx].ns;
            if done[..nd].contains(&ns) {
                continue;
            }
            if nd < done.len() {
                done[nd] = ns;
                nd += 1;
            }
            self.script_batch.clear();
            let mut depth = 0u32;
            for c in &self.script_calls {
                if c.ns == ns && self.script_batch.len() < ss_mod_api::MAX_CALLS {
                    self.script_batch.push(*c);
                    depth = depth.max(c.depth);
                }
            }
            let mut view = self.world_view();
            view.n_calls = self.script_batch.len() as u32;
            let seed = self.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ ns as u64 ^ (nd as u64) << 56;
            self.script_cmds.clear();
            self.stats.script_calls += self.script_batch.len() as u32;
            if host.run(ns, seed, &view, &self.script_batch, &mut self.script_cmds).is_ok() {
                let d = (depth + 1).min(255) as u8;
                for ci in 0..self.script_cmds.len() {
                    let cmd = self.script_cmds[ci];
                    self.apply_command(cmd, d);
                }
            }
        }
        self.script_calls.clear();
        self.script_host = Some(host);
    }

    /// Apply one script command through the normal budgets. Invalid input is dropped.
    fn apply_command(&mut self, c: crate::script::Command, depth: u8) {
        use ss_mod_api::op;
        let np = self.players.len();
        let finite = c.pos.iter().chain(c.vel.iter()).chain(c.f.iter()).all(|v| v.is_finite());
        if !finite {
            return;
        }
        // Mode-director calls act as the arena: any player, and the mode ops.
        let arena = self.script_batch.iter().any(|b| b.actor == ARENA_ACTOR);
        if self.apply_mode_command(&c, arena) {
            return;
        }
        // The acting player must be one whose card fired in this batch.
        let actor_ok = |p: u32, batch: &[crate::script::CallRecord]| arena || batch.iter().any(|b| b.actor == p);
        let pos = Vec2::from_array(c.pos);
        let vel = Vec2::from_array(c.vel);
        let tick = self.tick;
        match c.op {
            op::SPAWN => {
                if (c.player as usize) < np && actor_ok(c.player, &self.script_batch) {
                    let p = c.player as usize;
                    let speed = vel.length().clamp(1.0, MAX_SPEED);
                    let dir = dmath::normalize_or(vel, self.players[p].aim);
                    let n = c.count.clamp(1, 256);
                    let dmg = c.f[0].clamp(0.0, 10_000.0);
                    let spread = c.f[1].clamp(0.0, core::f32::consts::TAU);
                    self.spawn_fan(pos, dir, n, spread, 0.0, dmg, speed, 1.0, player_arch(p), p as u8, depth);
                    self.stats.script_commands += 1;
                }
            }
            op::DAMAGE => {
                let attacker = if actor_ok(c.count, &self.script_batch) && (c.count as usize) < np { c.count as u8 } else { NO_PLAYER };
                if (c.player as usize) < np && (attacker != NO_PLAYER || arena) {
                    self.damage_player(
                        c.player as usize,
                        c.f[0].clamp(0.0, 10_000.0),
                        attacker,
                        vel.clamp_length_max(60.0),
                        depth,
                        Dmg::Direct,
                    );
                    self.stats.script_commands += 1;
                }
            }
            op::HEAL => {
                if (c.player as usize) < np && actor_ok(c.player, &self.script_batch) {
                    let p = &mut self.players[c.player as usize];
                    if p.alive {
                        p.hp = (p.hp + c.f[0].clamp(0.0, 10_000.0)).min(p.max_hp);
                        let at = p.pos;
                        self.visuals.push(tick, VisualKind::Heal, c.player as u8, at, Vec2::Y, 1.0);
                    }
                    self.stats.script_commands += 1;
                }
            }
            op::STATUS => {
                if (c.player as usize) < np && actor_ok(c.count, &self.script_batch) && c.player != c.count {
                    let secs = c.f[1].clamp(0.0, 10.0);
                    let q = &mut self.players[c.player as usize];
                    if q.alive {
                        match c.effect {
                            ss_mod_api::status::SLOW => {
                                q.slow = q.slow.max(c.f[0].clamp(0.0, 0.9));
                                q.slow_timer = q.slow_timer.max(secs);
                            }
                            ss_mod_api::status::BURN => {
                                q.burn_dps = q.burn_dps.max(c.f[0].clamp(0.0, 500.0));
                                q.burn_timer = q.burn_timer.max(secs);
                                q.burn_by = if (c.count as usize) < np { c.count as u8 } else { NO_PLAYER };
                            }
                            ss_mod_api::status::FREEZE => q.freeze_timer = q.freeze_timer.max(secs.min(3.0)),
                            _ => return,
                        }
                        self.stats.script_commands += 1;
                    }
                }
            }
            op::EXPLODE => {
                if ((c.player as usize) < np || arena) && actor_ok(c.player, &self.script_batch) {
                    self.explode(
                        c.player.min(NO_PLAYER as u32) as u8,
                        pos,
                        c.f[0].clamp(0.0, 50.0),
                        c.f[1].clamp(0.0, 10_000.0),
                        c.f[2].clamp(0.0, 60.0),
                        depth,
                    );
                    self.stats.script_commands += 1;
                }
            }
            op::VFX => {
                self.visuals.push_custom(tick, c.effect, crate::projectile::owner_slot(c.player.min(255) as u8) as u8, pos, vel, c.f[0]);
            }
            op::IMPULSE if (c.player as usize) < np && actor_ok(c.count, &self.script_batch) => {
                let q = &mut self.players[c.player as usize];
                q.vel += vel.clamp_length_max(40.0);
                if c.player != c.count {
                    q.last_hit_by = c.count as u8;
                }
                self.stats.script_commands += 1;
            }
            _ => {}
        }
    }

    fn process_event(&mut self, e: SimEvent, budget: &mut u32) {
        let a = e.actor as usize;
        if a >= self.loadouts.len() || self.loadouts[a].mask & e.bit() == 0 {
            return;
        }
        // Projectile events only trigger the holder's own bullets; effect damage never re-triggers On-Hit.
        let projectile_event = matches!(e.kind, EventKind::Hit | EventKind::Bounce | EventKind::Expire | EventKind::Fire);
        if projectile_event && (e.arch != player_arch(a) || e.source == EFFECT_SOURCE) {
            return;
        }
        if e.depth >= self.budgets.max_depth {
            self.stats.depth_capped += 1;
            return;
        }
        let kind_bit = e.bit();
        let n = self.loadouts[a].triggers.iter().filter(|b| b.reacts(kind_bit, e.source)).count() as u32;
        if n > *budget {
            if self.deferred.len() < self.deferred.capacity() {
                self.deferred.push(e);
                self.stats.deferred += 1;
            } else {
                self.stats.event_overflow += 1;
            }
            return;
        }
        *budget -= n;
        for t in 0..self.loadouts[a].triggers.len() {
            let b = self.loadouts[a].triggers[t];
            if b.reacts(kind_bit, e.source) {
                self.stats.triggers += 1;
                self.execute(a, b.act, &e);
            }
        }
    }

    fn execute(&mut self, a: usize, act: Action, e: &SimEvent) {
        let d = e.depth.saturating_add(1);
        let tick = self.tick;
        let arch_i = player_arch(a);
        let owner = a as u8;
        match act {
            Action::Split { count, spread_deg, damage_mul, speed_mul } => {
                let dir = dmath::normalize_or(e.dir, self.players[a].aim);
                let speed = e.dir.length().max(8.0) * speed_mul;
                let base_dmg = if e.value > 0.0 { e.value } else { self.archetypes[arch_i as usize].damage };
                self.spawn_fan(e.pos, dir, count as u32, spread_deg.to_radians(), 0.0, base_dmg * damage_mul, speed, 1.0, arch_i, owner, d);
            }
            Action::Ring { count, damage_mul, speed_mul } => {
                let n = (count as u32).max(1);
                let a_ = &self.archetypes[arch_i as usize];
                let (dmg, speed) = (a_.damage * damage_mul, a_.speed * speed_mul);
                let spread = core::f32::consts::TAU * (n - 1) as f32 / n as f32;
                self.spawn_fan(e.pos, Vec2::X, n, spread, 0.0, dmg, speed, 1.0, arch_i, owner, d);
            }
            Action::Explode { radius, damage, knockback } => self.explode(owner, e.pos, radius, damage, knockback, d),
            Action::Zap { range, damage } => {
                let mut best = (f32::INFINITY, usize::MAX);
                for (j, q) in self.players.iter().enumerate() {
                    if self.enemies(a, j) && q.alive && q.intangible <= 0.0 {
                        let d2 = q.pos.distance_squared(e.pos);
                        if d2 < range * range && d2 < best.0 && q.visible_at(d2) {
                            best = (d2, j);
                        }
                    }
                }
                if best.1 != usize::MAX {
                    let j = best.1;
                    let to = self.players[j].pos - e.pos;
                    self.visuals.push(tick, VisualKind::Zap, owner, e.pos, to, damage);
                    self.damage_player(j, damage, owner, dmath::normalize_or(to, Vec2::Y) * 2.0, d, Dmg::Direct);
                }
            }
            Action::Heal { fraction, flat, max_hp_frac } => {
                let p = &mut self.players[a];
                if p.alive {
                    p.hp = (p.hp + e.value.max(0.0) * fraction + flat + max_hp_frac * p.max_hp).min(p.max_hp);
                    let pos = p.pos;
                    self.visuals.push(tick, VisualKind::Heal, owner, pos, Vec2::Y, 1.0);
                }
            }
            Action::Slow { amount, seconds } => {
                let t = e.target as usize;
                if t < self.players.len() && self.can_affect(a, t) && self.players[t].alive {
                    let q = &mut self.players[t];
                    q.slow = q.slow.max(amount.clamp(0.0, 0.9));
                    q.slow_timer = q.slow_timer.max(seconds);
                    let pos = q.pos;
                    self.visuals.push(tick, VisualKind::Status, owner, pos, Vec2::Y, 0.0);
                }
            }
            Action::Burn { dps, seconds } => {
                let t = e.target as usize;
                if t < self.players.len() && self.can_affect(a, t) && self.players[t].alive {
                    let q = &mut self.players[t];
                    q.burn_dps = q.burn_dps.max(dps);
                    q.burn_timer = q.burn_timer.max(seconds);
                    q.burn_by = owner;
                }
            }
            Action::Bolt { damage_frac, speed } => {
                let p = &self.players[a];
                if p.alive {
                    let (pos, aim) = (p.pos, p.aim);
                    let dmg = self.loadouts[a].arch.damage * damage_frac;
                    self.spawn_fan(pos + aim * 0.75, aim, 1, 0.0, 0.0, dmg, speed, 1.0, arch_i, owner, d);
                    self.visuals.push(tick, VisualKind::Muzzle, owner, pos + aim * 0.75, aim, 1.0);
                }
            }
            Action::Reload { bullets } => {
                let p = &mut self.players[a];
                let max = p.gun.ammo_max;
                p.ammo = if bullets == 0 { max } else { (p.ammo + bullets).min(max) };
                if p.ammo > 0 {
                    p.reload_timer = 0.0;
                }
            }
            Action::ReduceCooldown { block_frac, ability_frac, ability_secs } => {
                let p = &mut self.players[a];
                p.block_cooldown *= (1.0 - block_frac).max(0.0);
                if p.ability_recharge > 0.0 {
                    p.ability_recharge = (p.ability_recharge * (1.0 - ability_frac).max(0.0) - ability_secs).max(0.0);
                }
            }
            Action::Fuse { delay, radius, damage } => {
                if self.fuses.len() < MAX_FUSES {
                    self.fuses.push(Fuse { pos: e.pos, owner, timer: delay, radius, damage, depth: d });
                }
            }
            Action::Field { field, radius, seconds, strength, follow } => {
                self.add_field(Field {
                    kind: field.kind(),
                    owner,
                    pos: e.pos,
                    radius,
                    strength,
                    timer: seconds,
                    duration: seconds,
                    follow,
                });
                self.visuals.push(tick, VisualKind::Deploy, owner, e.pos, Vec2::ZERO, radius);
            }
            Action::Freeze { seconds } => {
                let t = e.target as usize;
                if t < self.players.len() && self.can_affect(a, t) && self.players[t].alive {
                    let q = &mut self.players[t];
                    q.freeze_timer = q.freeze_timer.max(seconds);
                    let pos = q.pos;
                    self.visuals.push(tick, VisualKind::Status, owner, pos, Vec2::Y, 2.0);
                }
            }
            Action::FreezeArea { radius, seconds } => {
                let r = soft_cap(radius, AOE_KNEE, AOE_MAX);
                for j in 0..self.players.len() {
                    let q = &self.players[j];
                    let reach = r + q.hit_radius();
                    if q.alive && self.enemies(a, j) && q.intangible <= 0.0 && q.pos.distance_squared(e.pos) < reach * reach {
                        let q = &mut self.players[j];
                        q.freeze_timer = q.freeze_timer.max(seconds.min(MAX_FREEZE));
                        let pos = q.pos;
                        self.visuals.push(tick, VisualKind::Status, owner, pos, Vec2::Y, 2.0);
                    }
                }
                self.visuals.push(tick, VisualKind::Pulse, owner, e.pos, Vec2::X, r);
            }
            Action::Blink { distance } => self.blink(a, distance),
            Action::Pull { radius, speed } => {
                let r = soft_cap(radius, AOE_KNEE, PULL_MAX_RADIUS);
                for j in 0..self.players.len() {
                    if self.in_reach(a, j, e.pos, r) {
                        let q = &mut self.players[j];
                        q.vel += dmath::normalize_or(e.pos - q.pos, Vec2::Y) * speed.min(crate::cards::MAX_PULL);
                        q.last_hit_by = owner;
                    }
                }
                self.visuals.push(tick, VisualKind::Pulse, owner, e.pos, Vec2::X, r);
            }
            Action::Silence { radius, seconds } => {
                let secs = seconds.min(crate::cards::MAX_SILENCE);
                let r = soft_cap(radius, AOE_KNEE, AOE_MAX);
                for j in 0..self.players.len() {
                    let hit = if radius > 0.0 {
                        self.in_reach(a, j, e.pos, r)
                    } else {
                        e.target as usize == j && self.can_affect(a, j) && self.players[j].alive
                    };
                    if hit {
                        let q = &mut self.players[j];
                        q.silence = q.silence.max(secs);
                        let pos = q.pos;
                        self.visuals.push(tick, VisualKind::Status, owner, pos, Vec2::Y, 0.0);
                    }
                }
                if radius > 0.0 {
                    self.visuals.push(tick, VisualKind::Pulse, owner, e.pos, Vec2::X, r);
                }
            }
            Action::SlowArea { radius, amount, seconds } => {
                let r = soft_cap(radius, AOE_KNEE, AOE_MAX);
                for j in 0..self.players.len() {
                    if self.in_reach(a, j, e.pos, r) {
                        let q = &mut self.players[j];
                        q.slow = q.slow.max(amount.min(0.9));
                        q.slow_timer = q.slow_timer.max(seconds);
                        let pos = q.pos;
                        self.visuals.push(tick, VisualKind::Status, owner, pos, Vec2::Y, 0.0);
                    }
                }
            }
            Action::Drain { radius, damage, max_hp_frac, heal } => {
                let r = soft_cap(radius, AOE_KNEE, AOE_MAX);
                let dmg = damage + max_hp_frac * self.players[a].max_hp;
                let mut dealt = 0.0;
                for j in 0..self.players.len() {
                    if self.in_reach(a, j, e.pos, r) {
                        let to = self.players[j].pos - e.pos;
                        let before = self.players[j].hp;
                        self.visuals.push(tick, VisualKind::Zap, owner, e.pos, to, dmg);
                        self.damage_player(j, dmg, owner, Vec2::ZERO, d, Dmg::Area);
                        dealt += (before - self.players[j].hp).max(0.0);
                    }
                }
                let p = &mut self.players[a];
                if heal > 0.0 && dealt > 0.0 && p.alive {
                    p.hp = (p.hp + dealt * heal).min(p.max_hp.max(p.hp));
                    let pos = p.pos;
                    self.visuals.push(tick, VisualKind::Heal, owner, pos, Vec2::Y, 1.0);
                }
            }
            Action::Shield { amount, seconds } => {
                // The strongest grant applies; refreshing extends it (no endless stacking).
                let p = &mut self.players[a];
                if p.alive {
                    p.temp_hp = p.temp_hp.max(amount.min(crate::cards::MAX_TEMP_HP));
                    p.temp_hp_timer = p.temp_hp_timer.max(seconds.min(crate::cards::MAX_TEMP_HP_SECS));
                }
            }
            Action::AutoBlock { delay, seconds } => {
                // Effects can't queue blocks (depth > 0), or an echo would echo forever.
                let p = &mut self.players[a];
                if e.depth == 0 && p.alive {
                    let secs = seconds.min(crate::cards::MAX_AUTO_BLOCK);
                    if delay > 0.0 {
                        p.auto_block_delay = delay.min(crate::cards::MAX_AUTO_BLOCK_DELAY);
                        p.auto_block_next = p.auto_block_next.max(secs);
                    } else {
                        p.auto_block = p.auto_block.max(secs);
                        self.auto_guard_event(a);
                    }
                }
            }
            Action::HurtSelf { hp } => {
                let p = &mut self.players[a];
                if p.alive && p.hp > 1.0 {
                    p.hp = (p.hp - hp).max(1.0);
                }
            }
            Action::Cloak { seconds } => {
                let p = &mut self.players[a];
                if p.alive {
                    p.cloak = p.cloak.max(seconds.min(crate::cards::MAX_CLOAK));
                    let pos = p.pos;
                    self.visuals.push(tick, VisualKind::Status, owner, pos, Vec2::Y, 4.0);
                }
            }
            Action::ClearEnemyProjectiles => {
                let (teams, mine) = (self.owner_teams(), self.team_of(owner));
                let ally = move |o: u8| o == owner || teams[o as usize] == mine;
                self.dead.clear();
                for i in 0..self.projectiles.len() {
                    if !ally(meta_owner(self.projectiles.meta[i])) {
                        self.dead.push(i as u32);
                    }
                }
                for k in (0..self.dead.len()).rev() {
                    self.projectiles.swap_remove(self.dead[k] as usize);
                }
                self.fields.retain(|f| ally(f.owner));
                self.fuses.retain(|f| ally(f.owner));
                self.visuals.push(tick, VisualKind::Pulse, owner, e.pos, Vec2::X, 60.0);
            }
            Action::Laser { damage_frac } => {
                let dir = dmath::normalize_or(e.dir, Vec2::X);
                let t = e.target as usize;
                let mut len = 45.0;
                if t < self.players.len() && self.can_affect(a, t) && self.players[t].alive {
                    // Distance from the shooter to the ray.
                    let rel = self.players[t].pos - e.pos;
                    let along = rel.dot(dir);
                    let perp = (rel - dir * along).length();
                    if along > 0.0 && perp < self.players[t].hit_radius() + 0.35 {
                        len = along;
                        self.damage_player(t, e.value * damage_frac, owner, dir * 6.0, d, Dmg::Unblockable);
                    }
                }
                self.visuals.push(tick, VisualKind::Zap, owner, e.pos, dir * len, e.value);
            }
            Action::ChargeShot { damage_mul, size_mul } => {
                let p = &mut self.players[a];
                p.charge_damage = (p.charge_damage * damage_mul).min(5.0);
                p.charge_size = (p.charge_size * size_mul).min(2.0);
            }
            Action::AoeImmunity { seconds } => {
                let p = &mut self.players[a];
                p.aoe_immune = p.aoe_immune.max(seconds);
            }
            Action::Equalize { seconds } => self.equalize(a, seconds),
            Action::Haste { amount, seconds } => {
                let p = &mut self.players[a];
                if p.alive {
                    p.haste = p.haste.max(amount.min(1.5));
                    p.haste_timer = p.haste_timer.max(seconds.min(10.0));
                }
            }
            Action::Recoil { speed } => {
                let p = &mut self.players[a];
                if p.alive && p.freeze_timer <= 0.0 {
                    let v = p.vel - dmath::normalize_or(p.aim, Vec2::X) * speed.min(crate::cards::MAX_RECOIL_SPEED);
                    p.vel = v.clamp_length_max(crate::cards::MAX_RECOIL_SPEED.max(p.vel.length()));
                }
            }
            Action::Script { name, param } => {
                if self.script_host.is_none() {
                    return;
                }
                if self.script_calls.len() >= crate::script::MAX_SCRIPT_CALLS {
                    self.stats.script_overflow += 1;
                    return;
                }
                self.script_calls.push(crate::script::CallRecord {
                    script: name.name,
                    event: e.kind as u32,
                    actor: a as u32,
                    target: e.target,
                    depth: e.depth as u32,
                    ns: name.ns,
                    pos: e.pos.to_array(),
                    dir: e.dir.to_array(),
                    value: e.value,
                    param,
                });
            }
            Action::Vfx { name, magnitude } => {
                self.visuals.push_custom(tick, name, owner, e.pos, e.dir, magnitude);
            }
        }
    }

    /// Is player `j` an opponent of `a` within `r` metres of `at` (body included)?
    fn in_reach(&self, a: usize, j: usize, at: Vec2, r: f32) -> bool {
        let q = &self.players[j];
        let reach = r + q.hit_radius();
        q.alive && q.intangible <= 0.0 && self.enemies(a, j) && q.pos.distance_squared(at) < reach * reach
    }

    /// Teleport player `i` up to `distance` m along their aim. Walks the line in
    /// 0.1 m steps and stops at the last spot where the body fits, so it never ends
    /// inside a wall or past one (no phasing), and never leaves the arena.
    fn blink(&mut self, i: usize, distance: f32) {
        let p = &self.players[i];
        if !p.alive || p.freeze_timer > 0.0 {
            return;
        }
        let dist = distance.min(crate::cards::MAX_BLINK);
        let dir = dmath::normalize_or(p.aim, Vec2::X);
        let from = p.pos;
        let size = self.map.size;
        let steps = ((dist / 0.1).ceil() as u32).max(1);
        let mut to = from;
        for k in 1..=steps {
            let q = from + dir * (dist * k as f32 / steps as f32);
            let out = q.x < PLAYER_HALF.x || q.y < PLAYER_HALF.y || q.x > size.x - PLAYER_HALF.x || q.y > size.y - PLAYER_HALF.y;
            if out || self.map.aabb_hits(q, PLAYER_HALF) || self.prop_rects.iter().any(|r| r.overlaps_aabb(q, PLAYER_HALF)) {
                break;
            }
            to = q;
        }
        if to == from {
            return;
        }
        let tick = self.tick;
        let p = &mut self.players[i];
        p.pos = to;
        p.prev = to;
        p.grapple = None;
        self.visuals.push(tick, VisualKind::Rewind, i as u8, from, to - from, 0.6);
        self.visuals.push(tick, VisualKind::Rewind, i as u8, to, from - to, 1.0);
    }

    /// Disable the highest-rarity card (latest on ties) of the opponent with the
    /// most round wins (lowest index on ties).
    fn equalize(&mut self, a: usize, seconds: f32) {
        let mut leader: Option<usize> = None;
        for (j, p) in self.players.iter().enumerate() {
            if self.enemies(a, j) && !p.cards.is_empty() && leader.is_none_or(|l| p.score > self.players[l].score) {
                leader = Some(j);
            }
        }
        let Some(j) = leader else { return };
        let mut best: Option<(usize, crate::cards::Rarity)> = None;
        for (slot, &ci) in self.players[j].cards.iter().enumerate() {
            let r = self.cards.cards[ci as usize].rarity;
            if best.is_none_or(|(_, br)| r >= br) {
                best = Some((slot, r));
            }
        }
        if let Some((slot, _)) = best {
            self.disabled[j] = Some((slot, seconds));
            self.recompile(j);
            let pos = self.players[j].pos;
            self.visuals.push(self.tick, VisualKind::Status, a as u8, pos, Vec2::Y, 3.0);
        }
    }

    // ------------------------------------------------------------------ degradation

    /// L2 (damage-conserving): above `merge_above` of capacity, merge bullets that
    /// share a 0.5 m cell, owner, archetype and heading octant. Runs every 4th tick.
    ///
    /// Cells are merged in parallel: every bullet sits in exactly one cell, so cells
    /// touch disjoint indices, and each cell runs in ascending index order, so the
    /// result is bit-identical on any thread count. Merged-away bullets are flagged,
    /// then removed in one pass that leaves the pool a descending swap_remove loop would.
    fn merge_pass(&mut self) {
        let n = self.projectiles.len();
        let cap = self.projectiles.capacity();
        if (n as f32) <= self.budgets.merge_above * cap as f32 || !self.tick.is_multiple_of(4) {
            return;
        }
        let pool = &mut self.projectiles;
        let hash = &mut self.merge_hash;
        hash.build(&pool.pos, |_| false);
        let gone = &mut self.merge_gone;
        gone.clear();
        gone.resize(n, 0); // within capacity: no allocation
        let cols = MergeCols {
            pos: pool.pos.as_mut_ptr(),
            prev: pool.prev.as_mut_ptr(),
            vel: pool.vel.as_mut_ptr(),
            damage: pool.damage.as_mut_ptr(),
            merged: pool.merged.as_mut_ptr(),
            life: pool.life.as_mut_ptr(),
            bounces: pool.bounces.as_mut_ptr(),
            radius: pool.radius.as_mut_ptr(),
            meta: pool.meta.as_ptr(),
            gone: gone.as_mut_ptr(),
        };
        let hash = &*hash;
        let archs = &self.archetypes[..];
        (0..hash.cells()).into_par_iter().with_min_len(8).for_each(|c| {
            let items = hash.cell_items(c);
            if items.len() >= 2 {
                // SAFETY: the hash puts each index in at most one cell, and every index
                // is < n (the length of every column and of `gone`). Cells therefore
                // read and write disjoint elements, and the columns outlive the loop.
                unsafe { cols.merge_cell(items, archs) };
            }
        });
        self.stats.merged = self.projectiles.remove_flagged(&self.merge_gone);
    }

    fn sweep_entities(&mut self) {
        if self.deployables.iter().any(|d| !d.alive) {
            self.deployables.retain(|d| d.alive);
        }
        if self.props.iter().any(|p| !p.alive) {
            self.props.retain(|p| p.alive);
            self.rebuild_prop_rects();
        }
    }

    // ------------------------------------------------------------------ loadouts

    fn compile_loadout(&self, i: usize) -> Loadout {
        let p = &self.players[i];
        let disabled = self.disabled.get(i).copied().flatten().map(|(slot, _)| slot);
        let cards: Vec<&Card> =
            p.cards.iter().enumerate().filter(|(slot, _)| Some(*slot) != disabled).map(|(_, &c)| &self.cards.cards[c as usize]).collect();
        let max_score = self.players.iter().map(|q| q.score).max().unwrap_or(0);
        // Bounty on the Leader / leader handicap: the leading *team* (free-for-all: player).
        let leader = self.leading_team() == Some(p.team);
        let trailing = p.score < max_score;
        let mut law = LawMods::for_player(self.law, leader, trailing);
        // Ruleset tuning and handicaps stack on the law (skipped at 100% so the
        // defaults are bit-identical to having no ruleset).
        let rs = &self.ruleset;
        let gap = rs.underdog_gap as u32;
        let underdog = gap > 0 && max_score >= p.score + gap;
        let scale = |v: &mut f32, pc: u16| {
            if pc != 100 {
                *v *= pct(pc);
            }
        };
        scale(&mut law.max_hp, rs.max_hp_pct);
        if underdog {
            scale(&mut law.max_hp, rs.underdog_hp_pct);
        }
        if leader {
            scale(&mut law.max_hp, rs.leader_hp_pct);
        }
        scale(&mut law.move_speed, rs.move_speed_pct);
        scale(&mut law.bullet_speed, rs.bullet_speed_pct);
        scale(&mut law.reload_time, rs.reload_pct);
        scale(&mut law.cooldowns, rs.cooldown_pct);
        // Mode multipliers (boss, horde, bomb carrier); 100 everywhere outside those modes.
        scale(&mut law.max_hp, self.mode.hp_pct[i]);
        scale(&mut law.move_speed, self.mode.speed_pct[i]);
        let mut l = Loadout::compile(&cards, &self.base_gun, &self.base_tuning, BASE_HP, &self.base_arch, &law);
        scale(&mut l.arch.damage, rs.damage_pct);
        scale(&mut l.arch.damage, self.mode.dmg_pct[i]);
        l
    }

    fn apply_loadout(&mut self, i: usize) {
        let l = &self.loadouts[i];
        let p = &mut self.players[i];
        p.gun = l.gun;
        p.gun.archetype = player_arch(i);
        p.tuning = l.tuning;
        p.tuning.parry_window = l.parry_window;
        p.max_hp = l.max_hp;
        p.hp = p.hp.min(p.max_hp);
        p.ammo = p.ammo.min(p.gun.ammo_max);
        let had = p.ability_max;
        p.ability_max = if l.ability.is_some() { l.ability_charges } else { 0 };
        p.ability_cooldown = l.ability_cooldown;
        if p.ability_max > had {
            p.ability_charges += p.ability_max - had;
        }
        p.ability_charges = p.ability_charges.min(p.ability_max);
        p.size = l.size;
        if l.revives > p.revives {
            p.revives_left += l.revives - p.revives;
        }
        p.revives = l.revives;
        p.revives_left = p.revives_left.min(p.revives);
        self.archetypes[player_arch(i) as usize] = l.arch.clone();
        self.archetype_version = self.archetype_version.wrapping_add(1);
    }

    /// Recompile player `i`'s card stack (after a pick, law change or Equalizer).
    pub fn recompile(&mut self, i: usize) {
        self.loadouts[i] = self.compile_loadout(i);
        self.apply_loadout(i);
        self.touch_loadouts();
    }

    fn touch_loadouts(&mut self) {
        self.gen_counter += 1;
        self.loadout_gen = self.gen_counter;
    }

    /// Swap in a new card pool (mod hot reload): held cards are remapped by id,
    /// cards that no longer exist are dropped, loadouts recompiled.
    pub fn replace_cards(&mut self, mut pool: CardPool) {
        // The match's draft filter carries over to the new pool.
        pool.set_filter(self.cards.filter().clone());
        for p in &mut self.players {
            let ids: Vec<String> = p.cards.iter().filter_map(|&c| self.cards.get(c).map(|c| c.id.clone())).collect();
            p.cards = ids.iter().filter_map(|id| pool.index_of(id)).collect();
        }
        self.disabled.fill(None);
        self.cards = pool;
        // Offers shown in a pick screen may point at old indices: restart that pick.
        if let RoundPhase::Picking(ps) = self.phase {
            let queue = ps.queue as u32 | (1 << ps.picker);
            let shared = (ps.shared > 0).then_some(([u16::MAX; MAX_OFFERS], ps.shared as usize));
            self.start_pick(ps.picker as usize, queue, shared);
        }
        for i in 0..self.players.len() {
            self.recompile(i);
        }
    }

    /// Give a card directly (tests, debug, mods).
    pub fn give_card(&mut self, i: usize, card: u16) {
        self.players[i].cards.push(card);
        self.recompile(i);
    }

    /// A drafted card with [`crate::cards::Card::grants`] hands out random cards: any
    /// generic card the player is eligible for, except other granting cards.
    fn grant_cards(&mut self, i: usize, card: u16) {
        let n = self.cards.get(card).map_or(0, |c| c.grants);
        for _ in 0..n {
            let l = &self.loadouts[i];
            let held = &self.players[i].cards;
            let ok = |k: u16| {
                let c = &self.cards.cards[k as usize];
                c.grants == 0 && c.kind == crate::cards::CardKind::Generic && self.cards.eligible(k, l.ability, held)
            };
            let total = (0..self.cards.len() as u16).filter(|&k| ok(k)).count();
            if total == 0 {
                return;
            }
            let pick = self.rng.next_u32() as usize % total;
            let Some(k) = (0..self.cards.len() as u16).filter(|&k| ok(k)).nth(pick) else { return };
            self.give_card(i, k);
        }
    }

    /// Remove the most recently added copy of `card` from player `i` (offline card
    /// menu). Returns whether one was held.
    pub fn take_card(&mut self, i: usize, card: u16) -> bool {
        let Some(p) = self.players.get_mut(i) else { return false };
        let Some(k) = p.cards.iter().rposition(|&c| c == card) else { return false };
        p.cards.remove(k);
        // An Equalizer lock points at a card slot: the slots just moved.
        self.disabled[i] = None;
        self.recompile(i);
        true
    }

    /// Remove every card player `i` holds (offline card menu).
    pub fn clear_cards(&mut self, i: usize) {
        let Some(p) = self.players.get_mut(i) else { return };
        p.cards.clear();
        self.disabled[i] = None;
        self.recompile(i);
    }

    // ------------------------------------------------------------------ round flow

    /// Fight wins per round point: `ruleset.wins_per_point` in Classic and Teams;
    /// every other mode (and mod modes) scores each fight.
    pub fn wins_per_point(&self) -> u8 {
        let plain = matches!(self.ruleset.mode, Mode::Classic | Mode::Teams) && self.mod_mode.is_none();
        if plain { self.ruleset.wins_per_point.max(1) } else { 1 }
    }

    /// Count a fight win; true when it completes a round point.
    fn add_fight_win(&mut self, winner: Winner, need: u8) -> bool {
        match winner {
            Winner::Player(w) => {
                let k = w as usize;
                self.fight_wins[k] = self.fight_wins[k].saturating_add(1);
                self.fight_wins[k] >= need
            }
            Winner::Team(t) => {
                let mut done = false;
                for i in 0..self.players.len().min(MAX_PLAYERS) {
                    if self.players[i].team == t {
                        self.fight_wins[i] = self.fight_wins[i].saturating_add(1);
                        done |= self.fight_wins[i] >= need;
                    }
                }
                done
            }
            Winner::Draw => false,
        }
    }

    /// The match-over screen offers "keep playing" (see [`RoundPhase::MatchOver`]).
    pub fn can_continue(&self) -> bool {
        self.ruleset.overtime_rounds > 0
            && self.voters != 0
            && self.players.len() >= 2
            && !matches!(self.ruleset.mode, Mode::Survival | Mode::LastStand)
            && self.mod_mode.is_none()
    }

    /// Everyone agreed to keep playing: the winner's side is done celebrating, the
    /// others draft as after any round, and `overtime_rounds` more points are played.
    fn continue_match(&mut self, winner: Winner) {
        self.overtime_left = self.ruleset.overtime_rounds.max(1);
        self.fight_wins = [0; MAX_PLAYERS];
        self.begin_drafts(winner);
    }

    /// The single leader by round points (Teams: by team), for the end of overtime.
    fn overtime_leader(&self) -> Option<Winner> {
        if self.ruleset.teams() {
            let best = *self.team_scores.iter().max().unwrap_or(&0);
            let mut top = (0..MAX_TEAMS).filter(|&t| self.team_scores[t] == best);
            return match (top.next(), top.next()) {
                (Some(t), None) => Some(Winner::Team(t as u8)),
                _ => None,
            };
        }
        let best = self.players.iter().map(|p| p.score).max().unwrap_or(0);
        let mut top = self.players.iter().filter(|p| p.score == best);
        match (top.next(), top.next()) {
            (Some(p), None) => Some(Winner::Player(p.index)),
            _ => None,
        }
    }

    /// Swap in pool map `k` (map rotation, or a rollback across a fight boundary).
    fn set_map(&mut self, k: u16) {
        let Some(m) = self.map_pool.get(k as usize) else { return };
        let resize = m.size != self.map.size;
        self.map = m.clone();
        self.map_index = k;
        if resize {
            self.merge_hash = SpatialHash::new(self.map.size, 0.5, self.projectiles.capacity());
        }
    }

    /// Map rotation: a different pool map for the next fight (seeded, so every peer
    /// draws the same one).
    fn rotate_map(&mut self) {
        let n = self.map_pool.len();
        if !self.ruleset.map_rotation || n < 2 {
            return;
        }
        let cur = self.map_index as usize;
        let k = if cur < n {
            // Any map but the current one.
            let r = (self.rng.next_u32() as usize) % (n - 1);
            if r >= cur { r + 1 } else { r }
        } else {
            (self.rng.next_u32() as usize) % n
        };
        self.set_map(k as u16);
    }

    fn update_round(&mut self) {
        match self.phase {
            RoundPhase::Fighting => {
                if let Some(winner) = self.round_winner() {
                    self.phase = RoundPhase::Ending { timer_ticks: self.ruleset.ending_ticks as u32, winner };
                }
            }
            RoundPhase::Ending { timer_ticks, winner } => {
                if timer_ticks > 1 {
                    self.phase = RoundPhase::Ending { timer_ticks: timer_ticks - 1, winner };
                    return;
                }
                self.mode_round_end();
                // ROUNDS-style scoring: a fight win counts toward a round point; the
                // point (and the draft after it) comes with the `wins_per_point`th win.
                let need = self.wins_per_point();
                let scored = need <= 1 || self.add_fight_win(winner, need);
                // A voted law lasts `law_duration_rounds` completed fights.
                if self.law_rounds_left > 0 {
                    self.law_rounds_left -= 1;
                    if self.law_rounds_left == 0 {
                        self.law = None;
                    }
                }
                if !scored {
                    self.clear_arena();
                    self.new_round();
                    return;
                }
                self.fight_wins = [0; MAX_PLAYERS];
                match winner {
                    Winner::Player(w) => {
                        self.players[w as usize].score += 1;
                        self.career[w as usize].rounds_won += 1;
                    }
                    Winner::Team(t) => {
                        self.team_scores[t as usize] += 1;
                        for i in 0..self.players.len() {
                            if self.players[i].team == t {
                                self.players[i].score += 1;
                                self.career[i].rounds_won += 1;
                            }
                        }
                    }
                    Winner::Draw => {}
                }
                let target = self.ruleset.rounds_to_win as u32;
                let overtime = self.overtime_left > 0;
                let (won, winner) = if overtime {
                    // Overtime: after the agreed rounds the leader wins; while the lead
                    // is tied, one more round at a time.
                    self.overtime_left -= 1;
                    match (self.overtime_left, self.overtime_leader()) {
                        (0, Some(w)) => (true, w),
                        (0, None) => {
                            self.overtime_left = 1;
                            (false, winner)
                        }
                        _ => (false, winner),
                    }
                } else {
                    match self.mode_match_winner() {
                        // Sides change between rounds (Last Stand): the match goes to a player.
                        Some(m) => (m.is_some(), m.unwrap_or(winner)),
                        None => (
                            match winner {
                                Winner::Player(w) => self.players[w as usize].score >= target,
                                Winner::Team(t) => self.team_scores[t as usize] >= target,
                                Winner::Draw => false,
                            },
                            winner,
                        ),
                    }
                };
                if won {
                    let mine = |p: &Player| match winner {
                        Winner::Player(w) => p.index == w,
                        Winner::Team(t) => p.team == t,
                        Winner::Draw => false,
                    };
                    let flawless = self.players.iter().all(|p| mine(p) || p.score == 0);
                    for i in 0..self.players.len() {
                        if mine(&self.players[i]) {
                            let c = &mut self.career[i];
                            c.matches_won += 1;
                            if flawless {
                                c.flawless_wins += 1;
                            }
                        }
                    }
                    self.overtime_left = 0;
                    let timer_ticks = if self.can_continue() { CONTINUE_VOTE_TICKS } else { MATCH_OVER_TICKS };
                    self.phase = RoundPhase::MatchOver { timer_ticks, winner, votes: 0, held: u32::MAX };
                    return;
                }
                self.begin_drafts(winner);
            }
            _ => {}
        }
    }

    fn clear_arena(&mut self) {
        self.projectiles.clear();
        self.fields.clear();
        self.fuses.clear();
        self.deployables.clear();
        self.deferred.clear();
    }

    /// Who drafts after a round (`draft_style`), as a bitmask, and who goes first.
    fn draft_queue(&self, winner: Winner) -> (u32, Option<usize>) {
        let rs = &self.ruleset;
        let capped = |p: &Player| rs.card_cap > 0 && p.cards.len() >= rs.card_cap as usize;
        let lowest = self.players.iter().map(|p| p.score).min().unwrap_or(0);
        let highest = self.players.iter().map(|p| p.score).max().unwrap_or(0);
        let mut queue = 0u32;
        // Sim-driven bots (Survival horde) never draft.
        for p in &self.players[..self.humans as usize] {
            let lost = match winner {
                Winner::Player(w) => p.index != w,
                Winner::Team(t) => p.team != t,
                Winner::Draw => true,
            };
            let wants = match rs.draft_style {
                DraftStyle::LosersPick | DraftStyle::SharedPool => lost,
                DraftStyle::EveryonePicks | DraftStyle::WinnerPicksFirst => true,
                // Nobody trails when every score is equal: then the round's losers pick.
                DraftStyle::TeamPick => {
                    if lowest < highest {
                        p.score == lowest
                    } else {
                        lost
                    }
                }
            };
            if wants && !capped(p) {
                queue |= 1 << p.index;
            }
        }
        let first = match (rs.draft_style, winner) {
            (DraftStyle::WinnerPicksFirst, Winner::Player(w)) if queue & (1 << w) != 0 => Some(w as usize),
            (DraftStyle::WinnerPicksFirst, Winner::Team(t)) => self.members(t).find(|&i| queue & (1 << i) != 0),
            _ => None,
        };
        (queue, first)
    }

    fn begin_drafts(&mut self, winner: Winner) {
        self.clear_arena();
        let (queue, first) = self.draft_queue(winner);
        // Nothing to draft: empty pool, or the host's filter switched every card off.
        if self.cards.enabled_count() == 0 || queue == 0 {
            self.after_picks();
            return;
        }
        let picker = first.unwrap_or(queue.trailing_zeros() as usize);
        // Shared pool: one set big enough that the last picker still has a choice.
        let pool = (self.ruleset.draft_style == DraftStyle::SharedPool)
            .then(|| (self.ruleset.offers as usize + queue.count_ones() as usize - 1).min(MAX_OFFERS));
        self.start_pick(picker, queue, pool.map(|n| ([u16::MAX; MAX_OFFERS], n)));
    }

    /// Draft weight: [`World::card_weight`], doubled for class cards past the entry
    /// (only offered to class members), so a class build shows up in its drafts.
    fn offer_weight(&self, i: u16, bias: u16) -> u32 {
        let c = &self.cards.cards[i as usize];
        let w = self.card_weight(i, bias);
        if c.class.is_some() && !c.class_entry { w * CLASS_OFFER_WEIGHT } else { w }
    }

    /// Weight of card `i` in a draw (`rarity_bias_pct` scales rare cards; integer
    /// math, so the default 100 reproduces the plain rarity weights exactly).
    fn card_weight(&self, i: u16, bias: u16) -> u32 {
        let r = self.cards.cards[i as usize].rarity;
        let w = r.weight();
        if bias != 100 && r >= crate::cards::Rarity::Rare { w * bias as u32 / 100 } else { w }
    }

    /// Weighted draw of up to `n` distinct eligible cards into `out` (which must be
    /// filled with `u16::MAX`). `abilities_only` restricts it to base-ability cards.
    /// Returns how many were drawn.
    /// Draw up to `n` distinct offers for player `who` (eligibility: their ability
    /// slot, classes and unique cards; the host's filter).
    fn roll_offers(&mut self, out: &mut [u16], n: usize, who: usize, abilities_only: bool, bias: u16) -> usize {
        let ability = self.loadouts[who].ability;
        // `eligible` also applies the host's `CardFilter` (disabled groups / cards).
        let ok = |w: &Self, i: u16, taken: &[u16]| {
            w.cards.eligible(i, ability, &w.players[who].cards)
                && !taken.contains(&i)
                && (!abilities_only || matches!(w.cards.cards[i as usize].kind, crate::cards::CardKind::BaseAbility(_)))
        };
        let mut count = 0usize;
        for _ in 0..n.min(out.len()) {
            let mut total = 0u32;
            for i in 0..self.cards.len() as u16 {
                if ok(self, i, &out[..count]) {
                    total += self.offer_weight(i, bias);
                }
            }
            if total == 0 {
                break;
            }
            let mut r = self.rng.next_u32() % total;
            for i in 0..self.cards.len() as u16 {
                if !ok(self, i, &out[..count]) {
                    continue;
                }
                let w = self.offer_weight(i, bias);
                if r < w {
                    out[count] = i;
                    count += 1;
                    break;
                }
                r -= w;
            }
        }
        count
    }

    /// Start `picker`'s pick; `queue` (bitmask) still includes them. `shared` is the
    /// remaining shared-pool offers and the pool size to deal when it is empty.
    fn start_pick(&mut self, picker: usize, queue: u32, shared: Option<([u16; MAX_OFFERS], usize)>) {
        let queue = queue & !(1 << picker);
        let rs = self.ruleset;
        let ability = self.loadouts[picker].ability;
        let mut offers = [u16::MAX; MAX_OFFERS];
        let mut count = 0usize;
        let mut pool_size = 0usize;
        if let Some((left, size)) = shared {
            pool_size = size;
            for &o in left.iter().filter(|&&o| o != u16::MAX) {
                if self.cards.eligible(o, ability, &self.players[picker].cards) {
                    offers[count] = o;
                    count += 1;
                }
            }
            if count == 0 {
                count = self.roll_offers(&mut offers, size, picker, false, rs.rarity_bias_pct);
            }
        } else {
            let max_score = self.players.iter().map(|p| p.score).max().unwrap_or(0);
            // Underdog: trailing by `underdog_gap`+ rounds sees extra cards.
            let gap = rs.underdog_gap as u32;
            let underdog = gap > 0 && max_score >= self.players[picker].score + gap;
            let n = rs.offers as usize + if underdog { rs.underdog_extra_offers as usize } else { 0 };
            count = self.roll_offers(&mut offers, n.min(MAX_OFFERS), picker, false, rs.rarity_bias_pct);
        }
        if count == 0 {
            if queue != 0 {
                self.start_pick(queue.trailing_zeros() as usize, queue, shared.map(|_| ([u16::MAX; MAX_OFFERS], pool_size)))
            } else {
                self.after_picks()
            }
            return;
        }
        let prev_buttons = 0xFF; // swallow held buttons from the fight
        self.phase = RoundPhase::Picking(PickState {
            picker: picker as u8,
            queue: queue as _,
            offers,
            n_offers: count as u8,
            cursor: 0,
            ticks: 0,
            chosen: None,
            chosen_ticks: 0,
            shared: pool_size as u8,
            prev_move: 0,
            prev_buttons,
        });
    }

    fn step_pick(&mut self, mut ps: PickState, inputs: &[PlayerInput]) {
        ps.ticks += 1;
        if let Some(c) = ps.chosen {
            ps.chosen_ticks += 1;
            if ps.chosen_ticks >= PICK_REVEAL {
                let picker = ps.picker as usize;
                self.give_card(picker, ps.offers[c as usize]);
                self.grant_cards(picker, ps.offers[c as usize]);
                let held = self.players[picker].cards.len() as u32;
                let cr = &mut self.career[picker];
                cr.cards_picked += 1;
                cr.peak_cards = cr.peak_cards.max(held);
                let queue = ps.queue as u32;
                if queue != 0 {
                    let shared = (ps.shared > 0).then(|| {
                        let mut left = [u16::MAX; MAX_OFFERS];
                        let mut k = 0;
                        for (j, &o) in ps.offers[..ps.n_offers as usize].iter().enumerate() {
                            if j != c as usize {
                                left[k] = o;
                                k += 1;
                            }
                        }
                        (left, ps.shared as usize)
                    });
                    self.start_pick(queue.trailing_zeros() as usize, queue, shared);
                } else {
                    self.after_picks();
                }
                return;
            }
        } else {
            let input = inputs.get(ps.picker as usize).copied().unwrap_or_default();
            let mv = input.move_x.clamp(-1, 1);
            if mv != 0 && mv != ps.prev_move {
                let n = ps.n_offers as i32;
                ps.cursor = (ps.cursor as i32 + mv as i32).rem_euclid(n) as u8;
            }
            let pressed = input.buttons & !ps.prev_buttons;
            let timeout = self.ruleset.pick_time_secs as u32 * 120;
            if (pressed & (button::FIRE | button::JUMP) != 0 && ps.ticks >= PICK_LOCKOUT) || ps.ticks >= timeout {
                ps.chosen = Some(ps.cursor);
                self.visuals.push(self.tick, VisualKind::Deploy, ps.picker, Vec2::ZERO, Vec2::ZERO, 0.0);
            }
            ps.prev_move = mv;
            ps.prev_buttons = input.buttons;
        }
        self.phase = RoundPhase::Picking(ps);
    }

    /// Laws allowed for a vote or random draw, minus the active one. The active
    /// law is swapped out of the ascending list (the order the draw depends on).
    fn law_pool(&self, pool: &mut [u8; 8]) -> usize {
        let mut n = 0;
        for k in 0..Law::ALL.len() {
            if self.ruleset.allowed_laws & (1 << k) != 0 {
                pool[n] = k as u8;
                n += 1;
            }
        }
        if let Some(cur) = self.law
            && let Some(k) = pool[..n].iter().position(|&x| x == cur.index())
        {
            pool.swap(k, n - 1);
            n -= 1;
        }
        n
    }

    fn after_picks(&mut self) {
        let rs = self.ruleset;
        let match_point = self.players.iter().any(|p| p.score + 1 == rs.rounds_to_win as u32);
        let due = self.round.is_multiple_of(rs.law_interval_rounds.max(1) as u32) || match_point;
        match rs.law_mode {
            LawMode::Vote if due => self.start_vote(),
            LawMode::Random if due => {
                let mut pool = [0u8; 8];
                let n = self.law_pool(&mut pool);
                if n > 0 {
                    let k = (self.rng.next_u32() as usize) % n;
                    self.law = Some(Law::ALL[pool[k] as usize]);
                    self.law_rounds_left = rs.law_duration_rounds;
                }
                self.new_round();
            }
            _ => self.new_round(),
        }
    }

    fn start_vote(&mut self) {
        let mut options = [0u8; VOTE_OPTIONS];
        let mut pool = [0u8; 8];
        // Don't re-offer the law that is still active.
        let mut n = self.law_pool(&mut pool);
        if n == 0 {
            self.new_round();
            return;
        }
        let n_options = n.min(VOTE_OPTIONS);
        for o in options.iter_mut().take(n_options) {
            let k = (self.rng.next_u32() as usize) % n;
            *o = pool[k];
            pool.swap(k, n - 1);
            n -= 1;
        }
        self.phase = RoundPhase::Voting(VoteState {
            options,
            n_options: n_options as u8,
            votes: [u8::MAX; MAX_PLAYERS],
            cursors: [0; MAX_PLAYERS],
            ticks: 0,
            result: None,
            result_ticks: 0,
            prev_move: [0; MAX_PLAYERS],
            prev_buttons: [0xFF; MAX_PLAYERS],
        });
    }

    fn step_vote(&mut self, mut vs: VoteState, inputs: &[PlayerInput]) {
        vs.ticks += 1;
        if vs.result.is_some() {
            vs.result_ticks += 1;
            if vs.result_ticks >= VOTE_REVEAL {
                self.new_round();
                return;
            }
            self.phase = RoundPhase::Voting(vs);
            return;
        }
        let np = (self.humans as usize).min(vs.votes.len());
        let no = vs.n_options.max(1) as usize;
        for i in 0..np {
            let input = inputs.get(i).copied().unwrap_or_default();
            if vs.votes[i] == u8::MAX {
                let mv = input.move_x.clamp(-1, 1);
                if mv != 0 && mv != vs.prev_move[i] {
                    vs.cursors[i] = (vs.cursors[i] as i32 + mv as i32).rem_euclid(no as i32) as u8;
                }
                let pressed = input.buttons & !vs.prev_buttons[i];
                if pressed & (button::FIRE | button::JUMP) != 0 && vs.ticks >= PICK_LOCKOUT {
                    vs.votes[i] = vs.cursors[i];
                }
                vs.prev_move[i] = mv;
            }
            vs.prev_buttons[i] = input.buttons;
        }
        let all = vs.votes[..np].iter().all(|&v| v != u8::MAX);
        if all || vs.ticks >= VOTE_TIME {
            let mut counts = [0u32; VOTE_OPTIONS];
            for &v in &vs.votes[..np] {
                if (v as usize) < no {
                    counts[v as usize] += 1;
                }
            }
            let best = *counts[..no].iter().max().unwrap_or(&0);
            let mut tied = [0usize; VOTE_OPTIONS];
            let mut nt = 0;
            for (k, &c) in counts[..no].iter().enumerate() {
                if c == best {
                    tied[nt] = k;
                    nt += 1;
                }
            }
            let tied = &tied[..nt];
            let pick = if tied.len() == 1 {
                tied[0]
            } else {
                // Tie: the trailing player's vote wins; otherwise random among the tied.
                // Nobody trails when every score is equal: fall back to random.
                let min_score = self.players.iter().map(|p| p.score).min().unwrap_or(0);
                let someone_trails = self.players.iter().any(|p| p.score > min_score);
                let trailing_vote =
                    (0..np).find(|&i| someone_trails && self.players[i].score == min_score && tied.contains(&(vs.votes[i] as usize)));
                match trailing_vote {
                    Some(i) => vs.votes[i] as usize,
                    None => tied[(self.rng.next_u32() as usize) % tied.len()],
                }
            };
            vs.result = Some(pick as u8);
            self.law = Some(Law::ALL[vs.options[pick] as usize]);
            self.law_rounds_left = self.ruleset.law_duration_rounds;
        }
        self.phase = RoundPhase::Voting(vs);
    }

    /// Start the next round: reset positions, recompile under the current law,
    /// spawn Volatile Map props, fire Round Start triggers.
    pub fn new_round(&mut self) {
        self.round += 1;
        self.round_ticks = 0;
        self.clear_arena();
        self.rotate_map();
        self.mode_round_start();
        let spawns = self.map.spawns.clone();
        for i in 0..self.players.len() {
            self.recompile(i);
            let p = &mut self.players[i];
            p.respawn(spawns[p.index as usize]);
        }
        self.props.clear();
        self.saw_cd = [0; MAX_PLAYERS];
        self.spawn_map_boxes();
        if self.law == Some(Law::VolatileMap) {
            self.spawn_props();
        }
        self.rebuild_prop_rects();
        self.phase = RoundPhase::Fighting;
        self.mode_after_spawn();
        for i in 0..self.players.len() {
            if self.loadouts[i].mask & On::RoundStart.bit() != 0 && self.deferred.len() < self.deferred.capacity() {
                let p = &self.players[i];
                self.deferred.push(SimEvent {
                    kind: EventKind::RoundStart,
                    depth: 0,
                    source: i as u32,
                    target: u32::MAX,
                    pos: p.pos,
                    value: 0.0,
                    actor: i as u8,
                    arch: player_arch(i),
                    dir: p.aim,
                });
            }
        }
    }

    fn spawn_props(&mut self) {
        let size = self.map.size;
        let platforms: Vec<Rect> = self
            .map
            .rects
            .iter()
            .filter(|r| r.max.x - r.min.x >= 2.0 && r.min.y > 0.5 && r.max.y < size.y - 1.5 && r.min.x > 0.5 && r.max.x < size.x - 0.5)
            .copied()
            .collect();
        let floor = Rect::new(1.0, 0.0, size.x - 1.0, 1.0);
        // Spawns in use, but at least the first 4 (the pre-16-player rule, so small
        // matches place props exactly as before).
        let n_spawns = self.players.len().max(4).min(self.map.spawns.len());
        let mut tries = 0;
        let mut placed = 0;
        while placed < 8 && tries < 200 {
            tries += 1;
            let barrel = placed % 2 == 1;
            let k = (self.rng.next_u32() as usize) % (platforms.len() + 2);
            let base = if k >= platforms.len() { floor } else { platforms[k] };
            let (w, h) = if barrel { (0.7, 0.9) } else { (1.0, 1.0) };
            let x = self.rng.range(base.min.x + 0.2, (base.max.x - w - 0.2).max(base.min.x + 0.21));
            let rect = Rect::new(x, base.max.y, x + w, base.max.y + h);
            let c = rect.center();
            let near_spawn = self.map.spawns[..n_spawns].iter().any(|s| s.distance_squared(c) < 3.0 * 3.0);
            let blocked = self.map.rects.iter().any(|r| r.overlaps_aabb(c, (rect.max - rect.min) * 0.5))
                || self.props.iter().any(|p| p.rect.overlaps_aabb(c, (rect.max - rect.min) * 0.5 + Vec2::splat(0.3)));
            if near_spawn || blocked {
                continue;
            }
            self.props.push(Prop::fixed(rect, barrel));
            placed += 1;
        }
    }

    fn reset_match(&mut self) {
        for i in 0..self.players.len() {
            self.players[i].score = 0;
            self.players[i].cards.clear();
            self.disabled[i] = None;
        }
        self.law = self.fixed_law();
        self.law_rounds_left = 0;
        self.team_scores = [0; MAX_TEAMS];
        self.fight_wins = [0; MAX_PLAYERS];
        self.overtime_left = 0;
        self.round = 0;
        self.deal_starting_cards();
        self.new_round();
    }

    // ------------------------------------------------------------------ checksum

    /// Hash of all gameplay state. Equal checksums == identical simulations.
    pub fn checksum(&self) -> u64 {
        ss_core::zone!("sim: checksum");
        let mut h = Checksum::default();
        h.u64(self.tick);
        let (s, inc) = self.rng.state();
        h.u64(s);
        h.u64(inc);
        h.u32(self.round | (self.round_ticks << 8));
        h.u32(self.law.map_or(255, |l| l.index() as u32) | (self.law_rounds_left as u32) << 8);
        h.u32(match self.phase {
            RoundPhase::Fighting => 0,
            RoundPhase::Ending { timer_ticks, .. } => 1 | timer_ticks << 4,
            RoundPhase::Picking(ps) => 2 | (ps.cursor as u32) << 4 | ps.ticks << 8,
            RoundPhase::Voting(vs) => 3 | vs.ticks << 4,
            RoundPhase::MatchOver { timer_ticks, votes, .. } => 4 | timer_ticks << 4 ^ votes.rotate_left(16),
        });
        h.u32(self.map_index as u32 | (self.overtime_left as u32) << 16);
        for &fw in self.fight_wins.iter().take(self.players.len()) {
            h.u32(fw as u32);
        }
        for p in &self.players {
            h.f32s(&[p.pos.x, p.pos.y, p.vel.x, p.vel.y, p.hp, p.max_hp, p.parry_timer, p.shield, p.block_cooldown]);
            h.f32s(&[p.fire_cooldown, p.reload_timer, p.ability_recharge, p.slow, p.burn_timer, p.freeze_timer, p.dash_timer]);
            h.u32(
                p.ammo as u32
                    | (p.alive as u32) << 16
                    | (p.grounded as u32) << 17
                    | (p.guarding as u32) << 18
                    | (p.ability_charges as u32) << 20,
            );
            h.u32(p.score);
            h.u32(p.team as u32);
            h.f32s(&[p.respawn_timer, p.haste, p.haste_timer]);
            // Card effects from SIM_VERSION 8, hashed only when in use (older matches keep their sums).
            if p.size != 1.0 || p.cloak > 0.0 || p.pending_dmg > 0.0 || p.revives != 0 {
                h.f32s(&[p.size, p.cloak, p.pending_dmg]);
                h.u32(p.revives as u32 | (p.revives_left as u32) << 8 | (p.pending_by as u32) << 16);
            }
            // SIM_VERSION 13 card states, likewise only when in use.
            if p.has_card_state() {
                h.f32s(&[p.temp_hp, p.temp_hp_timer, p.auto_block_delay, p.auto_block_next, p.auto_block, p.silence, p.still]);
            }
            for &c in &p.cards {
                h.u32(c as u32);
            }
        }
        h.u32s(&self.team_scores);
        self.hash_mode(&mut h);
        // The rules (constant per match, so this mostly guards the initial-state check).
        let rules = self.ruleset.encode();
        for c in rules.as_chunks::<4>().0 {
            h.u32(u32::from_le_bytes(*c));
        }
        // Menu state and statuses the fight checksum above doesn't otherwise see.
        match self.phase {
            RoundPhase::Picking(ps) => {
                // Layout kept from the 4-player era (queue byte 1); higher queue bits follow.
                h.u32(ps.picker as u32 | (ps.queue as u32 & 0xFF) << 8 | (ps.chosen.map_or(255, |c| c as u32)) << 16);
                if ps.queue > 0xFF {
                    h.u32(ps.queue as u32 >> 8);
                }
                for &o in &ps.offers[..ps.n_offers as usize] {
                    h.u32(o as u32);
                }
            }
            RoundPhase::Voting(vs) => {
                h.u32s(&vs.options.map(|o| o as u32));
                // At least the 4 slots hashed before the cap was raised (unchanged sums for <= 4 players).
                let nv = self.players.len().clamp(4, MAX_PLAYERS);
                for &v in &vs.votes[..nv] {
                    h.u32(v as u32);
                }
            }
            RoundPhase::Ending { winner, .. } | RoundPhase::MatchOver { winner, .. } => h.u32(winner.code()),
            RoundPhase::Fighting => {}
        }
        for c in &self.career {
            h.u32s(&[
                c.shots,
                c.kills,
                c.deaths,
                c.parries,
                c.blocks,
                c.abilities,
                c.rounds_won,
                c.matches_won,
                c.cards_picked,
                c.peak_bullets,
            ]);
        }
        for d in &self.disabled {
            h.u64(d.map_or(u64::MAX, |(slot, secs)| (slot as u64) << 32 | secs.to_bits() as u64));
        }
        h.u64(self.loadout_digest());
        // The draft filter never changes mid-match; hashing it makes it part of the
        // initial-state check, so a client with a different filter is refused.
        h.u64(self.cards.filter_digest());
        for d in &self.deployables {
            h.f32s(&[d.pos.x, d.pos.y, d.hp, d.timer]);
        }
        for f in &self.fields {
            h.f32s(&[f.pos.x, f.pos.y, f.timer]);
        }
        for f in &self.fuses {
            h.f32s(&[f.pos.x, f.pos.y, f.timer]);
        }
        for p in &self.props {
            h.f32s(&[p.rect.min.x, p.rect.min.y, p.hp]);
            // Physics boxes only (Volatile Map props hash exactly as before).
            if p.dynamic {
                h.f32s(&[p.vel.x, p.vel.y]);
                h.u32(p.last_by as u32 | (p.steel as u32) << 8);
            }
        }
        if !self.map.saws.is_empty() {
            h.u32(self.map.saws.len() as u32);
            for s in &self.map.saws {
                h.f32s(&[s.a.x, s.a.y, s.b.x, s.b.y, s.radius, s.phase]);
                h.u32(s.period_ticks);
            }
            for c in self.saw_cd.as_chunks::<4>().0 {
                h.u32(u32::from_le_bytes(*c));
            }
        }
        let pp = &self.projectiles;
        h.u32(pp.len() as u32);
        for i in 0..pp.len() {
            h.f32s(&[pp.pos[i].x, pp.pos[i].y, pp.vel[i].x, pp.vel[i].y, pp.life[i], pp.damage[i]]);
            h.u32(pp.bounces[i] as u32 | (pp.merged[i] as u32) << 16);
            h.u32(pp.meta[i]);
            h.u32(pp.id[i]);
            if pp.pierce[i] != 0 {
                h.u32(pp.pierce[i] as u32);
                h.f32(pp.radius[i]);
            }
        }
        h.finish()
    }

    pub fn dt(&self) -> f32 {
        DT
    }
}

// ---------------------------------------------------------------------- rollback

/// Compiled card stacks: change only when a pick, law or Equalizer changes a
/// loadout, so snapshots share them instead of copying every tick.
#[derive(Debug)]
pub struct LoadoutSet {
    loadouts: Vec<Loadout>,
    archetypes: Vec<crate::projectile::ProjectileArchetype>,
}

/// Everything that can influence a future tick (the deterministic state). Saved
/// into preallocated storage with [`World::save`] and restored with [`World::load`].
pub struct Snapshot {
    tick: u64,
    round: u32,
    round_ticks: u32,
    phase: RoundPhase,
    law: Option<Law>,
    law_rounds_left: u8,
    ruleset: Ruleset,
    team_scores: [u32; MAX_TEAMS],
    fight_wins: [u8; MAX_PLAYERS],
    overtime_left: u8,
    map_index: u16,
    mode: ModeState,
    npc_bots: Vec<crate::bot::Bot>,
    rng: Pcg32,
    players: Vec<Player>,
    career: Vec<Career>,
    disabled: Vec<Option<(usize, f32)>>,
    deployables: Vec<Deployable>,
    fields: Vec<Field>,
    fuses: Vec<Fuse>,
    props: Vec<Prop>,
    saw_cd: [u8; MAX_PLAYERS],
    threats: [u32; MAX_TARGETS],
    deferred: Vec<SimEvent>,
    projectiles: ProjectilePool,
    set: Option<std::sync::Arc<LoadoutSet>>,
    set_gen: u64,
}

impl Snapshot {
    pub fn new() -> Self {
        Self {
            tick: 0,
            round: 0,
            round_ticks: 0,
            phase: RoundPhase::Fighting,
            law: None,
            law_rounds_left: 0,
            ruleset: Ruleset::default(),
            team_scores: [0; MAX_TEAMS],
            fight_wins: [0; MAX_PLAYERS],
            overtime_left: 0,
            map_index: NO_MAP,
            mode: ModeState::default(),
            npc_bots: Vec::new(),
            rng: Pcg32::new(0, 0),
            players: Vec::new(),
            career: Vec::new(),
            disabled: Vec::new(),
            deployables: Vec::new(),
            fields: Vec::new(),
            fuses: Vec::new(),
            props: Vec::new(),
            saw_cd: [0; MAX_PLAYERS],
            threats: [0; MAX_TARGETS],
            deferred: Vec::new(),
            projectiles: ProjectilePool::snapshot_target(),
            set: None,
            set_gen: u64::MAX,
        }
    }

    /// The sim tick this snapshot was taken after.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Approximate heap bytes held (for budgeting the snapshot ring).
    pub fn bytes(&self) -> usize {
        self.projectiles.len() * 76
            + self.players.len() * std::mem::size_of::<Player>()
            + self.deferred.len() * std::mem::size_of::<SimEvent>()
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    /// Save the full deterministic state into `snap`. Call between ticks.
    /// Allocation-free once `snap` has grown to the working size.
    pub fn save(&self, snap: &mut Snapshot) {
        ss_core::zone!("sim: save snapshot");
        snap.tick = self.tick;
        snap.round = self.round;
        snap.round_ticks = self.round_ticks;
        snap.phase = self.phase;
        snap.law = self.law;
        snap.law_rounds_left = self.law_rounds_left;
        snap.ruleset = self.ruleset;
        snap.team_scores = self.team_scores;
        snap.fight_wins = self.fight_wins;
        snap.overtime_left = self.overtime_left;
        snap.map_index = self.map_index;
        snap.mode = self.mode;
        snap.npc_bots.clone_from(&self.npc_bots);
        snap.rng = self.rng;
        snap.players.truncate(self.players.len());
        for (i, p) in self.players.iter().enumerate() {
            match snap.players.get_mut(i) {
                Some(d) => d.copy_from(p),
                None => snap.players.push(p.clone()),
            }
        }
        snap.career.clone_from(&self.career);
        snap.disabled.clone_from(&self.disabled);
        snap.deployables.clone_from(&self.deployables);
        snap.fields.clone_from(&self.fields);
        snap.fuses.clone_from(&self.fuses);
        snap.props.clone_from(&self.props);
        snap.saw_cd = self.saw_cd;
        snap.threats = self.threats;
        snap.deferred.clone_from(&self.deferred);
        snap.projectiles.copy_state_from(&self.projectiles);
        if snap.set.is_none() || snap.set_gen != self.loadout_gen {
            snap.set = Some(std::sync::Arc::new(LoadoutSet { loadouts: self.loadouts.clone(), archetypes: self.archetypes.clone() }));
            snap.set_gen = self.loadout_gen;
        }
    }

    /// Restore a state saved with [`World::save`]. Output queues are cleared.
    pub fn load(&mut self, snap: &Snapshot) {
        ss_core::zone!("sim: load snapshot");
        self.tick = snap.tick;
        self.round = snap.round;
        self.round_ticks = snap.round_ticks;
        self.phase = snap.phase;
        self.law = snap.law;
        self.law_rounds_left = snap.law_rounds_left;
        self.ruleset = snap.ruleset;
        self.team_scores = snap.team_scores;
        self.fight_wins = snap.fight_wins;
        self.overtime_left = snap.overtime_left;
        if snap.map_index != self.map_index && snap.map_index != NO_MAP {
            self.set_map(snap.map_index);
        }
        self.mode = snap.mode;
        self.npc_bots.clone_from(&snap.npc_bots);
        self.rng = snap.rng;
        for (d, s) in self.players.iter_mut().zip(&snap.players) {
            d.copy_from(s);
        }
        self.career.clone_from(&snap.career);
        self.disabled.clone_from(&snap.disabled);
        self.deployables.clone_from(&snap.deployables);
        self.fields.clone_from(&snap.fields);
        self.fuses.clone_from(&snap.fuses);
        self.props.clone_from(&snap.props);
        self.saw_cd = snap.saw_cd;
        self.rebuild_prop_rects();
        self.threats = snap.threats;
        self.deferred.clone_from(&snap.deferred);
        self.carry.clear();
        self.projectiles.copy_state_from(&snap.projectiles);
        if let Some(set) = &snap.set
            && snap.set_gen != self.loadout_gen
        {
            self.loadouts.clone_from(&set.loadouts);
            self.archetypes.clone_from(&set.archetypes);
            self.loadout_gen = snap.set_gen;
            // The renderer rebuilds its palette when this changes.
            self.archetype_version = self.archetype_version.wrapping_add(1);
        }
        self.events.clear();
        self.stats = TickStats::default();
        self.script_calls.clear();
        self.script_batch.clear();
        self.script_cmds.clear();
    }

    /// Cheap, order-independent digest of the compiled loadouts (desync detail).
    pub fn loadout_digest(&self) -> u64 {
        let mut h = Checksum::default();
        for l in &self.loadouts {
            h.f32s(&[l.max_hp, l.arch.damage, l.arch.speed, l.arch.radius, l.gun.fire_interval, l.tuning.run_speed]);
            h.u32(l.triggers.len() as u32 | (l.mask as u32) << 16);
            // SIM_VERSION 8 stats, only when used (so older loadouts digest as before).
            if l.arch.pierce != 0 || l.arch.growth != 0.0 || l.size != 1.0 || l.regen != 0.0 || l.delayed != 0.0 || l.revives != 0 {
                h.f32s(&[l.arch.growth, l.size, l.regen, l.delayed]);
                h.u32(l.arch.pierce as u32 | (l.revives as u32) << 8);
            }
            let a = &l.arch;
            let new = [a.bounce_damage, a.drill, a.steer, l.crit, l.healthy_armor, l.chase];
            if a.bounce_seek || a.skim || new.iter().any(|v| *v != 0.0) {
                h.f32s(&new);
                h.u32(a.bounce_seek as u32 | (a.skim as u32) << 1);
            }
        }
        h.finish()
    }
}

enum RayHit {
    Terrain(Vec2),
    Player(usize),
    None,
}

/// Raw column pointers for the parallel L2 merge (see `World::merge_pass`).
struct MergeCols {
    pos: *mut Vec2,
    prev: *mut Vec2,
    vel: *mut Vec2,
    damage: *mut f32,
    merged: *mut u16,
    life: *mut f32,
    bounces: *mut u16,
    radius: *mut f32,
    meta: *const u32,
    gone: *mut u8,
}

// SAFETY: shared across rayon workers only inside `merge_pass`, where each worker
// touches the elements of its own cells and no two cells share an element.
unsafe impl Send for MergeCols {}
unsafe impl Sync for MergeCols {}

impl MergeCols {
    /// Merge one cell's bullets (ascending indices) by owner, archetype and heading octant.
    ///
    /// # Safety
    /// Every index in `items` must be in bounds, and no other thread may access them.
    #[inline]
    unsafe fn merge_cell(&self, items: &[u32], archs: &[ProjectileArchetype]) {
        unsafe {
            let mut keys = [(0u32, 0u32); 16];
            let mut nk = 0usize;
            for &iu in items {
                let i = iu as usize;
                let v = *self.vel.add(i);
                let oct = ((v.x < 0.0) as u32) << 2 | ((v.y < 0.0) as u32) << 1 | (v.x.abs() < v.y.abs()) as u32;
                let key = (*self.meta.add(i) & 0x00FF_FFFF) | oct << 24;
                if let Some(&(_, l)) = keys[..nk].iter().find(|(k, _)| *k == key) {
                    let l = l as usize;
                    let (ml, mi) = (*self.merged.add(l) as f32, *self.merged.add(i) as f32);
                    let t = mi / (ml + mi);
                    *self.pos.add(l) = (*self.pos.add(l)).lerp(*self.pos.add(i), t);
                    *self.prev.add(l) = (*self.prev.add(l)).lerp(*self.prev.add(i), t);
                    *self.vel.add(l) = (*self.vel.add(l)).lerp(*self.vel.add(i), t);
                    *self.damage.add(l) += *self.damage.add(i);
                    *self.merged.add(l) = (*self.merged.add(l)).saturating_add(*self.merged.add(i));
                    *self.life.add(l) = (*self.life.add(l)).max(*self.life.add(i));
                    *self.bounces.add(l) = (*self.bounces.add(l)).max(*self.bounces.add(i));
                    let base_r = archs[meta_arch(*self.meta.add(l)) as usize].radius;
                    *self.radius.add(l) = (base_r * (*self.merged.add(l) as f32).sqrt()).min(0.5).max(base_r);
                    *self.gone.add(i) = 1;
                } else if nk < keys.len() {
                    keys[nk] = (key, iu);
                    nk += 1;
                }
            }
        }
    }
}
