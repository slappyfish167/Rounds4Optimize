//! Achievements and stats, rollback-safe.
//!
//! The sim keeps deterministic per-player [`Career`] counters. The [`Tracker`]
//! observes them after every simulated step (including re-simulated ones) but
//! only **commits** observations from frames whose inputs are confirmed, so a
//! mispredicted kill that a rollback later erases can never unlock anything.
//! Offline, every frame is confirmed immediately.

use ss_sim::World;
use ss_sim::world::Career;

/// A Steam stat (API name) and how it is derived from career counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    Kills,
    Deaths,
    Parries,
    Blocks,
    Abilities,
    Shots,
    RoundsWon,
    MatchesWon,
    FlawlessWins,
    CardsPicked,
    OnlineWins,
    ModdedRounds,
    /// Max-type stats: the best value ever, not a sum.
    PeakCards,
    PeakBullets,
}

impl Stat {
    pub const ALL: [Stat; 14] = [
        Stat::Kills,
        Stat::Deaths,
        Stat::Parries,
        Stat::Blocks,
        Stat::Abilities,
        Stat::Shots,
        Stat::RoundsWon,
        Stat::MatchesWon,
        Stat::FlawlessWins,
        Stat::CardsPicked,
        Stat::OnlineWins,
        Stat::ModdedRounds,
        Stat::PeakCards,
        Stat::PeakBullets,
    ];

    /// API name as configured in Steamworks (Stats & Achievements, type INT).
    pub const fn api(self) -> &'static str {
        match self {
            Stat::Kills => "STAT_KILLS",
            Stat::Deaths => "STAT_DEATHS",
            Stat::Parries => "STAT_PARRIES",
            Stat::Blocks => "STAT_BLOCKS",
            Stat::Abilities => "STAT_ABILITIES",
            Stat::Shots => "STAT_SHOTS",
            Stat::RoundsWon => "STAT_ROUNDS_WON",
            Stat::MatchesWon => "STAT_MATCHES_WON",
            Stat::FlawlessWins => "STAT_FLAWLESS_WINS",
            Stat::CardsPicked => "STAT_CARDS_PICKED",
            Stat::OnlineWins => "STAT_ONLINE_WINS",
            Stat::ModdedRounds => "STAT_MODDED_ROUNDS",
            Stat::PeakCards => "STAT_PEAK_CARDS",
            Stat::PeakBullets => "STAT_PEAK_BULLETS",
        }
    }

    pub const fn is_max(self) -> bool {
        matches!(self, Stat::PeakCards | Stat::PeakBullets)
    }

    fn value_in(self, c: &Career) -> u32 {
        match self {
            Stat::Kills => c.kills,
            Stat::Deaths => c.deaths,
            Stat::Parries => c.parries,
            Stat::Blocks => c.blocks,
            Stat::Abilities => c.abilities,
            Stat::Shots => c.shots,
            Stat::RoundsWon => c.rounds_won,
            Stat::MatchesWon => c.matches_won,
            Stat::FlawlessWins => c.flawless_wins,
            Stat::CardsPicked => c.cards_picked,
            Stat::PeakCards => c.peak_cards,
            Stat::PeakBullets => c.peak_bullets,
            // Derived by the tracker, not stored in the sim.
            Stat::OnlineWins | Stat::ModdedRounds => 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Achievement {
    /// API name as configured in Steamworks.
    pub api: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Unlocked when this stat reaches the threshold (Steam can show progress for these).
    pub stat: Stat,
    pub threshold: u32,
}

const fn ach(api: &'static str, name: &'static str, description: &'static str, stat: Stat, threshold: u32) -> Achievement {
    Achievement { api, name, description, stat, threshold }
}

/// Every achievement. Keep in sync with the Steamworks partner configuration (see STEAM.md).
pub const ACHIEVEMENTS: [Achievement; 15] = [
    ach("ACH_FIRST_KILL", "First Splat", "Eliminate an opponent.", Stat::Kills, 1),
    ach("ACH_KILLS_100", "Splat Collector", "Eliminate 100 opponents.", Stat::Kills, 100),
    ach("ACH_KILLS_1000", "Splat Museum", "Eliminate 1,000 opponents.", Stat::Kills, 1000),
    ach("ACH_ROUND_WIN", "Last Blob Standing", "Win a round.", Stat::RoundsWon, 1),
    ach("ACH_MATCH_WIN", "Stacked", "Win a match.", Stat::MatchesWon, 1),
    ach("ACH_MATCHES_25", "Stack Overflow", "Win 25 matches.", Stat::MatchesWon, 25),
    ach("ACH_FLAWLESS", "Untouchable", "Win a match without losing a round.", Stat::FlawlessWins, 1),
    ach("ACH_PARRY_10", "Return to Sender", "Parry 10 projectiles.", Stat::Parries, 10),
    ach("ACH_PARRY_500", "Hall of Mirrors", "Parry 500 projectiles.", Stat::Parries, 500),
    ach("ACH_BLOCK_100", "Shield Wall", "Block 100 times.", Stat::Blocks, 100),
    ach("ACH_ABILITY_100", "Power User", "Use your ability 100 times.", Stat::Abilities, 100),
    ach("ACH_STACK_12", "Card Hoarder", "Hold 12 cards at once.", Stat::PeakCards, 12),
    ach("ACH_BULLET_HELL", "Bullet Hell", "Fight with 10,000 projectiles in the arena.", Stat::PeakBullets, 10_000),
    ach("ACH_ONLINE_WIN", "Long Distance", "Win an online match.", Stat::OnlineWins, 1),
    ach("ACH_MODDED_ROUND", "Tinkerer", "Win a round holding a modded card.", Stat::ModdedRounds, 1),
];

/// What the tracker wants the platform to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    SetStat(&'static str, i32),
    Unlock(&'static str),
}

#[derive(Clone, Copy, Debug)]
struct Obs {
    frame: u64,
    career: Career,
    holds_mod_card: bool,
}

/// Turns confirmed career progress into stat updates and unlocks.
pub struct Tracker {
    me: usize,
    online: bool,
    builtin_cards: usize,
    /// Persistent totals per stat (loaded from the platform at start).
    totals: [u32; Stat::ALL.len()],
    unlocked: [bool; ACHIEVEMENTS.len()],
    /// Career as of the last committed observation (deltas are taken from here).
    base: Career,
    pending: Vec<Obs>,
    dirty: [bool; Stat::ALL.len()],
    /// Commits since stats were last stored (callers store occasionally).
    pub changed: bool,
}

impl Tracker {
    /// `load(stat api) -> Option<i32>` reads existing totals; `achieved(api)` existing unlocks.
    pub fn new(me: usize, online: bool, builtin_cards: usize, load: &dyn Fn(&str) -> Option<i32>, achieved: &dyn Fn(&str) -> bool) -> Self {
        let mut totals = [0u32; Stat::ALL.len()];
        for (i, s) in Stat::ALL.iter().enumerate() {
            totals[i] = load(s.api()).unwrap_or(0).max(0) as u32;
        }
        let mut unlocked = [false; ACHIEVEMENTS.len()];
        for (i, a) in ACHIEVEMENTS.iter().enumerate() {
            unlocked[i] = achieved(a.api);
        }
        Self {
            me,
            online,
            builtin_cards,
            totals,
            unlocked,
            base: Career::default(),
            pending: Vec::with_capacity(64),
            dirty: [false; Stat::ALL.len()],
            changed: false,
        }
    }

    /// Re-point at a new match (local player index / online flag); keeps totals.
    pub fn rebase(&mut self, world: &World, me: usize, online: bool) {
        self.me = me;
        self.online = online;
        self.pending.clear();
        self.base = world.career.get(me).copied().unwrap_or_default();
    }

    pub fn total(&self, s: Stat) -> u32 {
        self.totals[Stat::ALL.iter().position(|x| *x == s).unwrap()]
    }

    pub fn is_unlocked(&self, api: &str) -> bool {
        ACHIEVEMENTS.iter().zip(&self.unlocked).any(|(a, u)| a.api == api && *u)
    }

    /// Call after every simulated step, including re-simulated ones. Observations at or
    /// after `world.tick` from an older timeline are discarded.
    pub fn observe(&mut self, world: &World) {
        let frame = world.tick;
        while self.pending.last().is_some_and(|o| o.frame >= frame) {
            self.pending.pop();
        }
        let Some(career) = world.career.get(self.me).copied() else { return };
        let holds_mod_card = world.players.get(self.me).is_some_and(|p| p.cards.iter().any(|&c| c as usize >= self.builtin_cards));
        if self.pending.len() == self.pending.capacity() {
            self.pending.remove(0); // bounded: the oldest are long confirmed anyway
        }
        self.pending.push(Obs { frame, career, holds_mod_card });
    }

    /// Apply everything observed at frames `<= confirmed` (the world tick up to which all
    /// inputs are known). Returns platform actions (stat writes, unlocks).
    pub fn commit(&mut self, confirmed: u64, out: &mut Vec<Action>) {
        let n = self.pending.iter().take_while(|o| o.frame <= confirmed).count();
        if n == 0 {
            return;
        }
        let last = self.pending[n - 1];
        let won_rounds = last.career.rounds_won.saturating_sub(self.base.rounds_won);
        let won_matches = last.career.matches_won.saturating_sub(self.base.matches_won);
        for (i, s) in Stat::ALL.iter().enumerate() {
            let before = self.totals[i];
            self.totals[i] = match s {
                Stat::OnlineWins => before + if self.online { won_matches } else { 0 },
                Stat::ModdedRounds => before + if last.holds_mod_card { won_rounds } else { 0 },
                s if s.is_max() => before.max(s.value_in(&last.career)),
                s => before + s.value_in(&last.career).saturating_sub(s.value_in(&self.base)),
            };
            if self.totals[i] != before {
                self.dirty[i] = true;
            }
        }
        self.base = last.career;
        self.pending.drain(..n);
        for (i, s) in Stat::ALL.iter().enumerate() {
            if self.dirty[i] {
                self.dirty[i] = false;
                self.changed = true;
                out.push(Action::SetStat(s.api(), self.totals[i].min(i32::MAX as u32) as i32));
            }
        }
        for (i, a) in ACHIEVEMENTS.iter().enumerate() {
            if !self.unlocked[i] && self.total(a.stat) >= a.threshold {
                self.unlocked[i] = true;
                self.changed = true;
                out.push(Action::Unlock(a.api));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss_sim::world::Snapshot;
    use ss_sim::{PlayerInput, SimConfig, bot::Bot};

    fn tracker(me: usize, online: bool) -> Tracker {
        Tracker::new(me, online, ss_sim::cards::CardPool::builtin().len(), &|_| None, &|_| false)
    }

    #[test]
    fn api_names_are_unique_and_valid() {
        let mut names: Vec<&str> = ACHIEVEMENTS.iter().map(|a| a.api).chain(Stat::ALL.iter().map(|s| s.api())).collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n);
        assert!(names.iter().all(|s| s.len() <= 64 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')));
    }

    #[test]
    fn a_bot_match_unlocks_and_counts() {
        let mut w = World::new(SimConfig { seed: 3, ..Default::default() });
        let mut bots = [Bot::new(1), Bot::new(2)];
        let mut t = tracker(0, false);
        let mut out = Vec::new();
        for _ in 0..120 * 300 {
            let i = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
            w.step(&i);
            w.visuals.clear();
            t.observe(&w);
            t.commit(w.tick, &mut out);
        }
        assert!(t.total(Stat::Shots) > 100);
        assert_eq!(t.total(Stat::Kills), w.career[0].kills);
        assert_eq!(t.total(Stat::Shots), w.career[0].shots);
        assert!(w.career[0].rounds_won + w.career[1].rounds_won > 3, "rounds were played");
        if w.career[0].kills > 0 {
            assert!(out.contains(&Action::Unlock("ACH_FIRST_KILL")));
        }
        // Unlocks are reported once.
        let n = out.iter().filter(|a| **a == Action::Unlock("ACH_FIRST_KILL")).count();
        assert!(n <= 1);
    }

    #[test]
    fn mispredicted_frames_never_commit() {
        // Timeline A (wrong prediction) produces kills that timeline B (the truth) does not.
        let mut w = World::new(SimConfig { seed: 9, ..Default::default() });
        let mut snap = Snapshot::new();
        let mut t = tracker(0, true);
        let mut out = Vec::new();
        let idle = [PlayerInput::default(); 2];
        for _ in 0..200 {
            w.step(&idle);
            t.observe(&w);
        }
        t.commit(w.tick, &mut out);
        w.save(&mut snap);
        let confirmed = w.tick;
        // Wrong timeline: we "observe" an inflated career (as if kills happened).
        for _ in 0..10 {
            w.step(&idle);
            w.career[0].kills += 5;
            t.observe(&w);
        }
        t.commit(confirmed, &mut out); // nothing beyond `confirmed` may count
        assert_eq!(t.total(Stat::Kills), 0);
        // Rollback and re-simulate the truth.
        w.load(&snap);
        for _ in 0..10 {
            w.step(&idle);
            t.observe(&w);
        }
        t.commit(w.tick, &mut out);
        assert_eq!(t.total(Stat::Kills), 0, "the phantom kills were discarded");
        assert!(!out.contains(&Action::Unlock("ACH_FIRST_KILL")));
    }

    #[test]
    fn totals_accumulate_on_top_of_saved_stats_and_maxes_keep_the_best() {
        let mut t = Tracker::new(
            0,
            false,
            999,
            &|n| match n {
                "STAT_KILLS" => Some(99),
                "STAT_PEAK_BULLETS" => Some(5000),
                _ => None,
            },
            &|_| false,
        );
        let mut w = World::new(SimConfig { seed: 1, ..Default::default() });
        w.step(&[]);
        w.career[0].kills += 1;
        w.career[0].peak_bullets = 1200;
        t.observe(&w);
        let mut out = Vec::new();
        t.commit(w.tick, &mut out);
        assert_eq!(t.total(Stat::Kills), 100);
        assert_eq!(t.total(Stat::PeakBullets), 5000);
        assert!(out.contains(&Action::Unlock("ACH_KILLS_100")));
        assert!(out.contains(&Action::SetStat("STAT_KILLS", 100)));
    }
}
