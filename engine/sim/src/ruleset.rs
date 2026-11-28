//! The match ruleset: every host-editable rule in one flat, `Copy` struct.
//!
//! A *mode* is a named preset ([`Ruleset::preset`]) that fills in defaults and
//! enables a rule component (teams today; zone, bomb, waves and boss later).
//! "Custom" is just a preset the host edited. See `docs/GAMEMODES.md`.
//!
//! The ruleset is part of the deterministic state: [`crate::World`] owns it, it
//! is covered by `save`/`load` and `checksum()`, and the lobby ships it to every
//! client with the fixed-size versioned encoding below ([`Ruleset::encode`] /
//! [`Ruleset::decode`]). No sim code reads rules from anywhere else.

use serde::{Deserialize, Serialize};

use crate::laws::Law;

/// Slots the ruleset can address (per-slot team assignment). Sized for the
/// planned 16-player cap so the encoding does not change when the cap rises.
pub const RULESET_SLOTS: usize = 16;
const _: () = assert!(RULESET_SLOTS >= crate::MAX_PLAYERS, "every player slot needs a host-chosen team");
/// Most teams a match can have.
pub const MAX_TEAMS: usize = 8;
/// Bumped whenever the encoded layout changes.
pub const RULESET_VERSION: u8 = 1;
/// Encoded size in bytes (fixed; unused bytes are zero).
pub const RULESET_BYTES: usize = 96;
/// `allowed_laws` with every law enabled.
pub const ALL_LAWS: u8 = (1u16 << Law::ALL.len()).wrapping_sub(1) as u8;

macro_rules! byte_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident = $n:expr),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            #[default]
            $($(#[$vm])* $v = $n),+
        }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn to_u8(self) -> u8 {
                self as u8
            }
            pub fn from_u8(b: u8) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| *v as u8 == b)
            }
        }
    };
}

byte_enum!(
    /// How a round is won (each mode is a rule component on top of the shared loop).
    Mode {
        Classic = 0,
        Teams = 1,
        Hill = 2,
        Potato = 3,
        Survival = 4,
        LastStand = 5,
    }
);

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Classic => "Classic",
            Mode::Teams => "Teams",
            Mode::Hill => "King of the Hill",
            Mode::Potato => "Hot Potato",
            Mode::Survival => "Survival",
            Mode::LastStand => "Last Stand",
        }
    }

    /// Modes the sim implements so far (the rest are design stubs).
    pub fn implemented(self) -> bool {
        matches!(self, Mode::Classic | Mode::Teams)
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Mode::Classic => "Last player standing wins the round",
            Mode::Teams => "Last team standing wins the round",
            Mode::Hill => "Hold the zone to win the round",
            Mode::Potato => "Don't be holding the bomb",
            Mode::Survival => "Survive the waves together",
            Mode::LastStand => "One boss against everyone",
        }
    }
}

byte_enum!(
    /// What happens when the round timer runs out (sudden death).
    TimeoutRule {
        /// The side with the most total HP wins (equal HP: draw).
        MostHp = 0,
        /// Nobody scores.
        Draw = 1,
        /// The Closing Ring appears and shrinks right away, whatever the law.
        ForceRing = 2,
    }
);

byte_enum!(
    /// How slots map to teams.
    TeamAssign {
        /// Slot `i` joins team `i % teams` (1-2-1-2).
        Alternate = 0,
        /// Consecutive blocks (1-1-2-2).
        Blocks = 1,
        /// `slot_teams[i]` (chosen by the host per slot).
        Host = 2,
    }
);

byte_enum!(
    StartAbility {
        None = 0,
        /// Everyone starts with a random ability card.
        Random = 1,
    }
);

byte_enum!(
    /// Who drafts after a round and in what order.
    DraftStyle {
        /// Everyone except the round winner (or the winning team), in slot order.
        LosersPick = 0,
        /// Everyone, in slot order.
        EveryonePicks = 1,
        /// Everyone; the winner (first member of the winning team) picks first.
        WinnerPicksFirst = 2,
        /// The losers pick in turn from one shared offer set; taken cards are removed.
        SharedPool = 3,
        /// Only the trailing team(s) pick (free-for-all: the trailing players).
        TeamPick = 4,
    }
);

impl DraftStyle {
    pub fn name(self) -> &'static str {
        match self {
            DraftStyle::LosersPick => "Losers pick",
            DraftStyle::EveryonePicks => "Everyone picks",
            DraftStyle::WinnerPicksFirst => "Winner picks first",
            DraftStyle::SharedPool => "Shared pool",
            DraftStyle::TeamPick => "Trailing team picks",
        }
    }
}

/// How the Arena Law is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LawMode {
    /// Players vote between 3 allowed laws (today's behaviour).
    #[default]
    Vote,
    /// A random allowed law is drawn on the vote schedule, no vote.
    Random,
    /// One law is active for the whole match.
    Fixed(Law),
    /// No laws.
    Off,
}

impl LawMode {
    fn encode(self) -> [u8; 2] {
        match self {
            LawMode::Vote => [0, 0],
            LawMode::Random => [1, 0],
            LawMode::Fixed(l) => [2, l.index()],
            LawMode::Off => [3, 0],
        }
    }

    fn decode(b: [u8; 2]) -> Option<Self> {
        Some(match b[0] {
            0 => LawMode::Vote,
            1 => LawMode::Random,
            2 => LawMode::Fixed(*Law::ALL.get(b[1] as usize)?),
            3 => LawMode::Off,
            _ => return None,
        })
    }
}

/// King of the Hill rules (design stub: not simulated yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HillRules {
    /// Zone radius in tenths of a metre.
    pub zone_radius_dm: u16,
    pub capture_secs_to_win: u16,
    pub zone_move_secs: u16,
    /// 0 = a contested zone scores for nobody.
    pub contested_rule: u8,
    pub decay_when_empty: bool,
}

impl Default for HillRules {
    fn default() -> Self {
        Self { zone_radius_dm: 40, capture_secs_to_win: 30, zone_move_secs: 30, contested_rule: 0, decay_when_empty: false }
    }
}

/// Hot Potato rules (design stub).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PotatoRules {
    pub fuse_secs: u8,
    pub fuse_shrink_on_pass_pct: u8,
    /// 0 = one per 4 players.
    pub bombs: u8,
    pub carrier_speed_pct: u16,
    pub carrier_damage_taken_pct: u16,
}

impl Default for PotatoRules {
    fn default() -> Self {
        Self { fuse_secs: 20, fuse_shrink_on_pass_pct: 10, bombs: 0, carrier_speed_pct: 110, carrier_damage_taken_pct: 100 }
    }
}

/// Survival rules (design stub).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SurvivalRules {
    pub waves: u8,
    pub bots_first_wave: u8,
    pub bots_per_wave: u8,
    pub wave_hp_scale_pct: u16,
    pub wave_card_every: u8,
    /// 0 = no boss.
    pub boss_every: u8,
    pub lives: u8,
    pub bot_difficulty: u8,
}

impl Default for SurvivalRules {
    fn default() -> Self {
        Self {
            waves: 5,
            bots_first_wave: 2,
            bots_per_wave: 1,
            wave_hp_scale_pct: 110,
            wave_card_every: 1,
            boss_every: 0,
            lives: 3,
            bot_difficulty: 1,
        }
    }
}

/// Last Stand rules (design stub).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LastStandRules {
    pub boss_hp_pct: u16,
    pub boss_damage_pct: u16,
    pub boss_free_cards: u8,
    /// 0 = rotate, 1 = random, 2 = host.
    pub boss_rotation: u8,
    /// 0 = survive the round timer, 1 = kill time.
    pub boss_win: u8,
    pub challengers_respawn_secs: u8,
}

impl Default for LastStandRules {
    fn default() -> Self {
        Self { boss_hp_pct: 300, boss_damage_pct: 150, boss_free_cards: 3, boss_rotation: 0, boss_win: 0, challengers_respawn_secs: 0 }
    }
}

/// Every host-editable rule. `Ruleset::default()` is Classic and reproduces the
/// game exactly as it was before rulesets existed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ruleset {
    // --- match structure
    pub mode: Mode,
    pub rounds_to_win: u8,
    /// 0 = no round timer.
    pub round_time_secs: u16,
    pub timeout_rule: TimeoutRule,
    /// Pause after a round, in 120 Hz ticks.
    pub ending_ticks: u16,
    // --- players / teams
    /// 0 = free-for-all, else 2..=MAX_TEAMS.
    pub team_count: u8,
    pub team_assign: TeamAssign,
    /// Per-slot team for `TeamAssign::Host`.
    pub slot_teams: [u8; RULESET_SLOTS],
    pub friendly_fire_bullets: bool,
    /// Explosions and hazards (burn) hurt teammates.
    pub friendly_fire_explosions: bool,
    /// Dead players respawn after this many seconds while a teammate lives (0 = off).
    pub respawn_secs: u8,
    // --- global tuning (percent; stacked with laws and cards)
    pub max_hp_pct: u16,
    pub damage_pct: u16,
    pub move_speed_pct: u16,
    pub bullet_speed_pct: u16,
    pub gravity_pct: u16,
    /// Reload time.
    pub reload_pct: u16,
    /// Block, parry and ability cooldowns.
    pub cooldown_pct: u16,
    pub starting_cards: u8,
    pub starting_ability: StartAbility,
    // --- draft
    pub draft_style: DraftStyle,
    pub offers: u8,
    pub pick_time_secs: u8,
    /// Weight multiplier for rare cards.
    pub rarity_bias_pct: u16,
    /// Most cards a player may hold (0 = no cap). Capped players skip the draft.
    pub card_cap: u8,
    // TODO(card_filter): `banned_cards` lives in the card session's `CardFilter` on
    // `SimConfig`; it plugs into the offer eligibility check in `World::roll_offers`.
    // --- handicap
    /// Rounds behind the leader that make a player an underdog (0 = off).
    pub underdog_gap: u8,
    pub underdog_extra_offers: u8,
    pub underdog_hp_pct: u16,
    pub leader_hp_pct: u16,
    // --- laws
    pub law_mode: LawMode,
    pub law_interval_rounds: u8,
    pub law_duration_rounds: u8,
    /// Bit per `Law::ALL` index.
    pub allowed_laws: u8,
    // --- mode components (ignored unless the mode uses them)
    pub hill: HillRules,
    pub potato: PotatoRules,
    pub survival: SurvivalRules,
    pub last_stand: LastStandRules,
}

impl Default for Ruleset {
    fn default() -> Self {
        Self {
            mode: Mode::Classic,
            rounds_to_win: 5,
            round_time_secs: 0,
            timeout_rule: TimeoutRule::MostHp,
            ending_ticks: 240,
            team_count: 0,
            team_assign: TeamAssign::Alternate,
            slot_teams: core::array::from_fn(|i| (i % 2) as u8),
            friendly_fire_bullets: false,
            friendly_fire_explosions: true,
            respawn_secs: 0,
            max_hp_pct: 100,
            damage_pct: 100,
            move_speed_pct: 100,
            bullet_speed_pct: 100,
            gravity_pct: 100,
            reload_pct: 100,
            cooldown_pct: 100,
            starting_cards: 0,
            starting_ability: StartAbility::None,
            draft_style: DraftStyle::LosersPick,
            offers: 3,
            pick_time_secs: 20,
            rarity_bias_pct: 100,
            card_cap: 0,
            underdog_gap: 2,
            underdog_extra_offers: 1,
            underdog_hp_pct: 100,
            leader_hp_pct: 100,
            law_mode: LawMode::Vote,
            law_interval_rounds: 2,
            law_duration_rounds: 2,
            allowed_laws: ALL_LAWS,
            hill: HillRules::default(),
            potato: PotatoRules::default(),
            survival: SurvivalRules::default(),
            last_stand: LastStandRules::default(),
        }
    }
}

/// Why a received ruleset was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RulesetError {
    Length(usize),
    Version(u8),
    Field(&'static str),
}

impl std::fmt::Display for RulesetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RulesetError::Length(n) => write!(f, "ruleset is {n} bytes, expected {RULESET_BYTES}"),
            RulesetError::Version(v) => write!(f, "ruleset version {v} (this build reads {RULESET_VERSION})"),
            RulesetError::Field(name) => write!(f, "ruleset field {name} has an unknown value"),
        }
    }
}

impl std::error::Error for RulesetError {}

/// Inclusive ranges enforced by [`Ruleset::validate`] (also used by the menus).
pub mod limits {
    pub const ROUNDS: (u8, u8) = (1, 20);
    /// 0 is also allowed (no timer).
    pub const ROUND_TIME: (u16, u16) = (15, 600);
    pub const ENDING_TICKS: (u16, u16) = (60, 960);
    pub const TEAMS: (u8, u8) = (2, super::MAX_TEAMS as u8);
    pub const RESPAWN: (u8, u8) = (0, 30);
    pub const TUNING_PCT: (u16, u16) = (25, 400);
    pub const STARTING_CARDS: (u8, u8) = (0, 10);
    pub const OFFERS: (u8, u8) = (2, crate::world::MAX_OFFERS as u8);
    pub const PICK_TIME: (u8, u8) = (5, 60);
    pub const RARITY_BIAS: (u16, u16) = (0, 500);
    pub const CARD_CAP: (u8, u8) = (0, 50);
    pub const UNDERDOG_GAP: (u8, u8) = (0, 10);
    pub const UNDERDOG_EXTRA: (u8, u8) = (0, 2);
    pub const HANDICAP_HP_PCT: (u16, u16) = (50, 300);
    pub const LAW_ROUNDS: (u8, u8) = (1, 10);
}

impl Ruleset {
    /// The defaults for a mode. Unimplemented modes fall back to Classic.
    pub fn preset(mode: Mode) -> Self {
        let mut r = Self::default();
        match mode {
            Mode::Teams => {
                r.mode = Mode::Teams;
                r.team_count = 2;
                r.draft_style = DraftStyle::TeamPick;
            }
            Mode::Classic | Mode::Hill | Mode::Potato | Mode::Survival | Mode::LastStand => {}
        }
        r
    }

    /// Teams are on (otherwise every player is their own team).
    pub fn teams(&self) -> bool {
        self.team_count >= 2
    }

    /// Clamp every field into its legal range and make the fields agree with the
    /// mode. Idempotent. Used on lobby receipt, menu edits, preset loads and in
    /// `World::new`, so both peers always simulate the same, valid rules.
    pub fn validate(&mut self) {
        use limits::*;
        let c8 = |v: &mut u8, (lo, hi): (u8, u8)| *v = (*v).clamp(lo, hi);
        let c16 = |v: &mut u16, (lo, hi): (u16, u16)| *v = (*v).clamp(lo, hi);
        if !self.mode.implemented() {
            self.mode = Mode::Classic;
        }
        c8(&mut self.rounds_to_win, ROUNDS);
        if self.round_time_secs != 0 {
            c16(&mut self.round_time_secs, ROUND_TIME);
        }
        c16(&mut self.ending_ticks, ENDING_TICKS);
        match self.mode {
            Mode::Classic => self.team_count = 0,
            _ => c8(&mut self.team_count, TEAMS),
        }
        for t in &mut self.slot_teams {
            *t %= MAX_TEAMS as u8;
        }
        c8(&mut self.respawn_secs, RESPAWN);
        for v in [
            &mut self.max_hp_pct,
            &mut self.damage_pct,
            &mut self.move_speed_pct,
            &mut self.bullet_speed_pct,
            &mut self.gravity_pct,
            &mut self.reload_pct,
            &mut self.cooldown_pct,
        ] {
            c16(v, TUNING_PCT);
        }
        c8(&mut self.starting_cards, STARTING_CARDS);
        c8(&mut self.offers, OFFERS);
        c8(&mut self.pick_time_secs, PICK_TIME);
        c16(&mut self.rarity_bias_pct, RARITY_BIAS);
        c8(&mut self.card_cap, CARD_CAP);
        c8(&mut self.underdog_gap, UNDERDOG_GAP);
        c8(&mut self.underdog_extra_offers, UNDERDOG_EXTRA);
        c16(&mut self.underdog_hp_pct, HANDICAP_HP_PCT);
        c16(&mut self.leader_hp_pct, HANDICAP_HP_PCT);
        c8(&mut self.law_interval_rounds, LAW_ROUNDS);
        c8(&mut self.law_duration_rounds, LAW_ROUNDS);
        self.allowed_laws &= ALL_LAWS;
        // Stub components: keep them in a sane range so their encoding stays stable.
        self.hill.zone_radius_dm = self.hill.zone_radius_dm.clamp(10, 200);
        self.hill.capture_secs_to_win = self.hill.capture_secs_to_win.clamp(5, 600);
        self.hill.zone_move_secs = self.hill.zone_move_secs.min(600);
        self.potato.fuse_secs = self.potato.fuse_secs.clamp(3, 120);
        self.potato.fuse_shrink_on_pass_pct = self.potato.fuse_shrink_on_pass_pct.min(90);
        self.potato.carrier_speed_pct = self.potato.carrier_speed_pct.clamp(25, 400);
        self.potato.carrier_damage_taken_pct = self.potato.carrier_damage_taken_pct.clamp(25, 400);
        self.survival.waves = self.survival.waves.clamp(1, 50);
        self.survival.wave_hp_scale_pct = self.survival.wave_hp_scale_pct.clamp(50, 400);
        self.survival.bot_difficulty = self.survival.bot_difficulty.min(3);
        self.last_stand.boss_hp_pct = self.last_stand.boss_hp_pct.clamp(50, 2000);
        self.last_stand.boss_damage_pct = self.last_stand.boss_damage_pct.clamp(25, 1000);
        self.last_stand.boss_free_cards = self.last_stand.boss_free_cards.min(20);
        self.last_stand.boss_rotation = self.last_stand.boss_rotation.min(2);
        self.last_stand.boss_win = self.last_stand.boss_win.min(1);
        self.last_stand.challengers_respawn_secs = self.last_stand.challengers_respawn_secs.min(30);
    }

    /// A validated copy.
    pub fn validated(mut self) -> Self {
        self.validate();
        self
    }

    /// Team of slot `i` in an `n`-player match (free-for-all: `i` itself).
    pub fn team_of_slot(&self, i: usize, n: usize) -> u8 {
        if !self.teams() {
            return i as u8;
        }
        let t = self.team_count as usize;
        (match self.team_assign {
            TeamAssign::Alternate => i % t,
            TeamAssign::Blocks => (i * t / n.max(1)).min(t - 1),
            TeamAssign::Host => self.slot_teams.get(i).copied().unwrap_or(0) as usize % t,
        }) as u8
    }

    /// Fixed-size, versioned little-endian encoding (lobby wire format).
    pub fn encode(&self) -> [u8; RULESET_BYTES] {
        let mut w = Enc { b: [0; RULESET_BYTES], n: 0 };
        w.u8(RULESET_VERSION);
        w.u8(self.mode.to_u8());
        w.u8(self.rounds_to_win);
        w.u16(self.round_time_secs);
        w.u8(self.timeout_rule.to_u8());
        w.u16(self.ending_ticks);
        w.u8(self.team_count);
        w.u8(self.team_assign.to_u8());
        for t in self.slot_teams {
            w.u8(t);
        }
        w.u8(self.friendly_fire_bullets as u8 | (self.friendly_fire_explosions as u8) << 1);
        w.u8(self.respawn_secs);
        for v in [
            self.max_hp_pct,
            self.damage_pct,
            self.move_speed_pct,
            self.bullet_speed_pct,
            self.gravity_pct,
            self.reload_pct,
            self.cooldown_pct,
        ] {
            w.u16(v);
        }
        w.u8(self.starting_cards);
        w.u8(self.starting_ability.to_u8());
        w.u8(self.draft_style.to_u8());
        w.u8(self.offers);
        w.u8(self.pick_time_secs);
        w.u16(self.rarity_bias_pct);
        w.u8(self.card_cap);
        w.u8(self.underdog_gap);
        w.u8(self.underdog_extra_offers);
        w.u16(self.underdog_hp_pct);
        w.u16(self.leader_hp_pct);
        for b in self.law_mode.encode() {
            w.u8(b);
        }
        w.u8(self.law_interval_rounds);
        w.u8(self.law_duration_rounds);
        w.u8(self.allowed_laws);
        let h = &self.hill;
        w.u16(h.zone_radius_dm);
        w.u16(h.capture_secs_to_win);
        w.u16(h.zone_move_secs);
        w.u8(h.contested_rule);
        w.u8(h.decay_when_empty as u8);
        let p = &self.potato;
        w.u8(p.fuse_secs);
        w.u8(p.fuse_shrink_on_pass_pct);
        w.u8(p.bombs);
        w.u16(p.carrier_speed_pct);
        w.u16(p.carrier_damage_taken_pct);
        let s = &self.survival;
        for b in [s.waves, s.bots_first_wave, s.bots_per_wave] {
            w.u8(b);
        }
        w.u16(s.wave_hp_scale_pct);
        for b in [s.wave_card_every, s.boss_every, s.lives, s.bot_difficulty] {
            w.u8(b);
        }
        let l = &self.last_stand;
        w.u16(l.boss_hp_pct);
        w.u16(l.boss_damage_pct);
        for b in [l.boss_free_cards, l.boss_rotation, l.boss_win, l.challengers_respawn_secs] {
            w.u8(b);
        }
        debug_assert!(w.n <= RULESET_BYTES);
        w.b
    }

    /// Decode and validate. Never panics on any input (fuzz-tested).
    pub fn decode(bytes: &[u8]) -> Result<Self, RulesetError> {
        if bytes.len() != RULESET_BYTES {
            return Err(RulesetError::Length(bytes.len()));
        }
        let mut r = Dec { b: bytes, n: 0 };
        let v = r.u8();
        if v != RULESET_VERSION {
            return Err(RulesetError::Version(v));
        }
        let e = RulesetError::Field;
        let mut o = Ruleset { mode: Mode::from_u8(r.u8()).ok_or(e("mode"))?, ..Default::default() };
        o.rounds_to_win = r.u8();
        o.round_time_secs = r.u16();
        o.timeout_rule = TimeoutRule::from_u8(r.u8()).ok_or(e("timeout_rule"))?;
        o.ending_ticks = r.u16();
        o.team_count = r.u8();
        o.team_assign = TeamAssign::from_u8(r.u8()).ok_or(e("team_assign"))?;
        for t in &mut o.slot_teams {
            *t = r.u8();
        }
        let ff = r.u8();
        o.friendly_fire_bullets = ff & 1 != 0;
        o.friendly_fire_explosions = ff & 2 != 0;
        o.respawn_secs = r.u8();
        for v in [
            &mut o.max_hp_pct,
            &mut o.damage_pct,
            &mut o.move_speed_pct,
            &mut o.bullet_speed_pct,
            &mut o.gravity_pct,
            &mut o.reload_pct,
            &mut o.cooldown_pct,
        ] {
            *v = r.u16();
        }
        o.starting_cards = r.u8();
        o.starting_ability = StartAbility::from_u8(r.u8()).ok_or(e("starting_ability"))?;
        o.draft_style = DraftStyle::from_u8(r.u8()).ok_or(e("draft_style"))?;
        o.offers = r.u8();
        o.pick_time_secs = r.u8();
        o.rarity_bias_pct = r.u16();
        o.card_cap = r.u8();
        o.underdog_gap = r.u8();
        o.underdog_extra_offers = r.u8();
        o.underdog_hp_pct = r.u16();
        o.leader_hp_pct = r.u16();
        o.law_mode = LawMode::decode([r.u8(), r.u8()]).ok_or(e("law_mode"))?;
        o.law_interval_rounds = r.u8();
        o.law_duration_rounds = r.u8();
        o.allowed_laws = r.u8();
        let h = &mut o.hill;
        h.zone_radius_dm = r.u16();
        h.capture_secs_to_win = r.u16();
        h.zone_move_secs = r.u16();
        h.contested_rule = r.u8();
        h.decay_when_empty = r.u8() != 0;
        let p = &mut o.potato;
        p.fuse_secs = r.u8();
        p.fuse_shrink_on_pass_pct = r.u8();
        p.bombs = r.u8();
        p.carrier_speed_pct = r.u16();
        p.carrier_damage_taken_pct = r.u16();
        let s = &mut o.survival;
        s.waves = r.u8();
        s.bots_first_wave = r.u8();
        s.bots_per_wave = r.u8();
        s.wave_hp_scale_pct = r.u16();
        s.wave_card_every = r.u8();
        s.boss_every = r.u8();
        s.lives = r.u8();
        s.bot_difficulty = r.u8();
        let l = &mut o.last_stand;
        l.boss_hp_pct = r.u16();
        l.boss_damage_pct = r.u16();
        l.boss_free_cards = r.u8();
        l.boss_rotation = r.u8();
        l.boss_win = r.u8();
        l.challengers_respawn_secs = r.u8();
        o.validate();
        Ok(o)
    }
}

struct Enc {
    b: [u8; RULESET_BYTES],
    n: usize,
}

impl Enc {
    fn u8(&mut self, v: u8) {
        if let Some(s) = self.b.get_mut(self.n) {
            *s = v;
        }
        self.n += 1;
    }
    fn u16(&mut self, v: u16) {
        for b in v.to_le_bytes() {
            self.u8(b);
        }
    }
}

/// Reads past the end as zero (the length is checked up front; this keeps it panic-free).
struct Dec<'a> {
    b: &'a [u8],
    n: usize,
}

impl Dec<'_> {
    fn u8(&mut self) -> u8 {
        let v = self.b.get(self.n).copied().unwrap_or(0);
        self.n += 1;
        v
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.u8(), self.u8()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_valid_and_round_trips() {
        let r = Ruleset::default();
        assert_eq!(r.validated(), r, "defaults are already valid");
        assert_eq!(Ruleset::decode(&r.encode()), Ok(r));
        for &m in Mode::ALL {
            let p = Ruleset::preset(m).validated();
            assert_eq!(Ruleset::decode(&p.encode()), Ok(p), "{m:?}");
        }
    }

    #[test]
    fn edited_ruleset_round_trips() {
        let r = Ruleset {
            mode: Mode::Teams,
            team_count: 3,
            team_assign: TeamAssign::Host,
            slot_teams: core::array::from_fn(|i| (i % 3) as u8),
            friendly_fire_bullets: true,
            friendly_fire_explosions: false,
            respawn_secs: 4,
            round_time_secs: 90,
            timeout_rule: TimeoutRule::ForceRing,
            law_mode: LawMode::Fixed(Law::BulletTime),
            allowed_laws: 0b1010_0101,
            draft_style: DraftStyle::SharedPool,
            damage_pct: 150,
            rarity_bias_pct: 0,
            card_cap: 7,
            ..Ruleset::default()
        };
        let r = r.validated();
        assert_eq!(Ruleset::decode(&r.encode()), Ok(r));
    }

    #[test]
    fn validate_clamps_and_is_idempotent() {
        let mut r = Ruleset {
            rounds_to_win: 0,
            round_time_secs: 3,
            team_count: 9,
            mode: Mode::Teams,
            offers: 9,
            damage_pct: 0,
            gravity_pct: 9999,
            allowed_laws: 0xFF,
            ..Ruleset::default()
        };
        r.validate();
        assert_eq!(r.rounds_to_win, 1);
        assert_eq!(r.round_time_secs, limits::ROUND_TIME.0);
        assert_eq!(r.team_count, MAX_TEAMS as u8);
        assert_eq!(r.offers, 4);
        assert_eq!(r.damage_pct, limits::TUNING_PCT.0);
        assert_eq!(r.gravity_pct, limits::TUNING_PCT.1);
        let again = r.validated();
        assert_eq!(again, r);
        // Classic never has teams; unimplemented modes fall back to Classic.
        assert_eq!(Ruleset { team_count: 3, ..Default::default() }.validated().team_count, 0);
        assert_eq!(Ruleset { mode: Mode::Hill, ..Default::default() }.validated().mode, Mode::Classic);
        // Teams always has at least two.
        assert_eq!(Ruleset { mode: Mode::Teams, team_count: 0, ..Default::default() }.validated().team_count, 2);
    }

    #[test]
    fn decode_rejects_bad_input() {
        let good = Ruleset::default().encode();
        assert_eq!(Ruleset::decode(&good[..10]), Err(RulesetError::Length(10)));
        let mut b = good;
        b[0] = 99;
        assert_eq!(Ruleset::decode(&b), Err(RulesetError::Version(99)));
        let mut b = good;
        b[1] = 200; // mode
        assert_eq!(Ruleset::decode(&b), Err(RulesetError::Field("mode")));
    }

    #[test]
    fn fuzzed_bytes_never_panic_and_always_yield_valid_rules() {
        let mut rng = ss_core::rng::Pcg32::new(7, 3);
        let mut ok = 0;
        for k in 0..50_000 {
            let len = if k % 5 == 0 { (rng.next_u32() % 200) as usize } else { RULESET_BYTES };
            let mut b = vec![0u8; len];
            for x in &mut b {
                *x = rng.next_u32() as u8;
            }
            if let Some(x) = b.first_mut() {
                *x = RULESET_VERSION; // get past the version check most of the time
            }
            if k % 3 == 0 {
                // Mostly-valid input: mutate a few bytes of a real encoding.
                let mut g = Ruleset::preset(Mode::Teams).encode();
                for _ in 0..3 {
                    let i = rng.next_u32() as usize % RULESET_BYTES;
                    g[i] = rng.next_u32() as u8;
                }
                b = g.to_vec();
            }
            if let Ok(r) = Ruleset::decode(&b) {
                ok += 1;
                assert_eq!(r.validated(), r, "decoded rules are valid");
                assert_eq!(Ruleset::decode(&r.encode()), Ok(r), "and re-encode to themselves");
            }
        }
        assert!(ok > 1000, "the fuzzer reached the field decoders ({ok})");
    }

    #[test]
    fn team_assignment() {
        let mut r = Ruleset::preset(Mode::Teams);
        let teams = |r: &Ruleset, n| (0..n).map(|i| r.team_of_slot(i, n)).collect::<Vec<_>>();
        assert_eq!(teams(&r, 4), [0, 1, 0, 1]);
        r.team_assign = TeamAssign::Blocks;
        assert_eq!(teams(&r, 4), [0, 0, 1, 1]);
        assert_eq!(teams(&r, 3), [0, 0, 1]);
        r.team_assign = TeamAssign::Host;
        r.slot_teams[0] = 1;
        r.slot_teams[1] = 1;
        r.slot_teams[2] = 0;
        assert_eq!(teams(&r, 3), [1, 1, 0]);
        assert_eq!(teams(&Ruleset::default(), 3), [0, 1, 2], "free-for-all: own team");
    }
}
