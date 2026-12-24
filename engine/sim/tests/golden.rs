//! Cross-platform determinism guard: fixed inputs must produce *these exact*
//! checksums on every OS / CPU / compiler (CI runs this on Linux, Windows and
//! macOS). Players on different platforms play together online, so any drift
//! here is a desync in the wild.
//!
//! If a change to the sim is intentional, update the constants (and bump
//! `ss_net::lobby::SIM_VERSION` so old and new builds refuse to play together).

use ss_sim::bot::Bot;
use ss_sim::{SimConfig, StressConfig, World};

fn duel(ticks: usize) -> u64 {
    let mut w = World::new(SimConfig { seed: 1234, players: 2, ..Default::default() });
    let mut bots = [Bot::new(1), Bot::new(2)];
    for _ in 0..ticks {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
    }
    w.checksum()
}

/// A bot free-for-all with `players` players.
fn melee(players: usize, seed: u64, ticks: usize) -> u64 {
    let mut w = World::new(SimConfig { seed, players: players as u8, ..Default::default() });
    let mut bots: Vec<Bot> = (0..players as u64).map(|i| Bot::new(i + 1)).collect();
    let mut inputs = vec![ss_sim::PlayerInput::default(); players];
    for _ in 0..ticks {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        w.step(&inputs);
        w.visuals.clear();
    }
    w.checksum()
}

fn crowd(ticks: usize) -> u64 {
    let stress = Some(StressConfig { target: 20_000, rate: 2_000, invulnerable: true });
    let mut w = World::new(SimConfig { seed: 99, players: 2, stress, ..Default::default() });
    for _ in 0..ticks {
        w.step(&[]);
        w.visuals.clear();
    }
    w.checksum()
}

/// 2v2 Teams with friendly fire, respawns, a round timer and sudden death.
fn teams(ticks: usize) -> u64 {
    use ss_sim::ruleset::{Mode, Ruleset, TimeoutRule};
    let ruleset = Ruleset {
        respawn_secs: 3,
        round_time_secs: 30,
        timeout_rule: TimeoutRule::ForceRing,
        friendly_fire_bullets: true,
        ..Ruleset::preset(Mode::Teams)
    };
    let mut w = World::new(SimConfig { seed: 4321, players: 4, ruleset, ..Default::default() });
    let mut bots = [Bot::new(1), Bot::new(2), Bot::new(3), Bot::new(4)];
    for _ in 0..ticks {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1), bots[2].think(&w, 2), bots[3].think(&w, 3)];
        w.step(&inputs);
        w.visuals.clear();
    }
    w.checksum()
}

/// A 4-player bot match of a mode with a rule component (preset rules).
fn mode_match(mode: ss_sim::ruleset::Mode, ticks: usize) -> u64 {
    let ruleset = ss_sim::ruleset::Ruleset::preset(mode);
    let mut w = World::new(SimConfig { seed: 2468, players: 4, ruleset, ..Default::default() });
    let mut bots: Vec<Bot> = (0..4).map(|i| Bot::new(i + 11)).collect();
    let mut inputs = [ss_sim::PlayerInput::default(); 4];
    for _ in 0..ticks {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        w.step(&inputs);
        w.visuals.clear();
    }
    w.checksum()
}

/// King of the Hill, Hot Potato, Survival (sim-driven horde) and Last Stand.
#[test]
fn golden_mode_checksums() {
    use ss_sim::ruleset::Mode;
    let got = [Mode::Hill, Mode::Potato, Mode::Survival, Mode::LastStand].map(|m| mode_match(m, 12_000));
    println!("golden modes: {:#018x?}", got);
    assert_eq!(got, GOLDEN_MODES, "mode sim output changed (or this platform is not bit-identical)");
}

#[test]
fn golden_checksums() {
    let got = (duel(12_000), crowd(600));
    println!("golden: duel {:#018x}, crowd {:#018x}", got.0, got.1);
    assert_eq!(got, (GOLDEN_DUEL, GOLDEN_CROWD), "sim output changed (or this platform is not bit-identical)");
}

/// 2-4 player matches were bit-identical across the player-cap change (checked on the
/// cap branch against the SIM_VERSION 2 build before the layout constants moved).
#[test]
fn golden_checksums_four_and_sixteen_players() {
    let got = (melee(4, 4321, 12_000), melee(16, 1616, 9_000));
    println!("golden: four {:#018x}, sixteen {:#018x}", got.0, got.1);
    assert_eq!(got, (GOLDEN_FOUR, GOLDEN_SIXTEEN), "sim output changed (or this platform is not bit-identical)");
}

#[test]
fn golden_teams_checksum() {
    let got = teams(12_000);
    println!("golden: teams {got:#018x}");
    assert_eq!(got, GOLDEN_TEAMS, "teams sim output changed (or this platform is not bit-identical)");
}

// SIM_VERSION 11: movement and gun feel. Every shot pushes the shooter back, bullet hits knock
// harder and lift the target, speed above running pace carries, and holding jump floats at the
// apex. Every value moved: they all contain shots or hits.
// SIM_VERSION 10: the starting gun is slower (24 m/s bullets, 0.5 s between shots) and
// semi-auto by default (one shot per press; the `FullAuto` stat brings back hold-to-fire).
// Every value moved: the base gun and bullet are hashed through each loadout, and bots now tap.
// SIM_VERSION 9: ROUNDS-style scoring (two fight wins per round point, drafts after a point),
// the match-over "keep playing" vote, map rotation state, and the new ruleset fields. Every
// value moved: fights no longer go straight to a draft, and the checksum layout grew (map
// index, overtime, fight wins). The worlds here have no map pool, so no map rotation runs.
// SIM_VERSION 8: smarter bots with difficulty levels. Every bot-driven value moved (the bots
// drive these matches, and the Survival horde is a sim-side bot); the crowd scene, which has no
// bots, stayed bit-identical.
// SIM_VERSION 7: card classes (150 class cards in the draft pool, class gating, offer weights)
// and the player's haste in the checksum. Every value moved: drafts draw from the bigger pool,
// and the checksum layout grew. Fight behaviour without drafts was checked unchanged first (the
// crowd scene matched its SIM_VERSION 6 value with the haste fields left out of the hash).
// SIM_VERSION 5: the 16-player cap, the ruleset/teams branch and card categories merged
// (each branch verified its own change on its own); re-recorded on the merged build. The card
// branch changes behaviour (new cards in the draft pool, stat order by card id), so every value moved.
const GOLDEN_FOUR: u64 = 0x61aa06957e088fe2;
const GOLDEN_SIXTEEN: u64 = 0x04143e421ea4ad70;
const GOLDEN_DUEL: u64 = 0x374814c3a26bed95;
const GOLDEN_CROWD: u64 = 0x54e7a058b245693d;
const GOLDEN_TEAMS: u64 = 0xaecd60c6c42529ad;
// SIM_VERSION 6: King of the Hill, Hot Potato, Survival, Last Stand and mod modes. Every
// value above stayed bit-identical (Classic / Teams don't touch the new mode state).
const GOLDEN_MODES: [u64; 4] = [0x0ddbe73d9eea63d2, 0x82ffee274b6feb39, 0xc344004e4e874d7e, 0x40e60cbd5f5ba640];
