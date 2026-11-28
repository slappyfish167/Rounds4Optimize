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

#[test]
fn golden_checksums() {
    let got = (duel(12_000), crowd(600));
    println!("golden: duel {:#018x}, crowd {:#018x}", got.0, got.1);
    assert_eq!(got, (GOLDEN_DUEL, GOLDEN_CROWD), "sim output changed (or this platform is not bit-identical)");
}

#[test]
fn golden_teams_checksum() {
    let got = teams(12_000);
    println!("golden: teams {got:#018x}");
    assert_eq!(got, GOLDEN_TEAMS, "teams sim output changed (or this platform is not bit-identical)");
}

// SIM_VERSION 3: the ruleset, player teams, respawn timers and team scores joined the
// checksum. Layout changes only: each was proven to leave Classic's behaviour unchanged
// (this test passed with the old layout) before the constants were updated.
const GOLDEN_DUEL: u64 = 0x1541c61b677ada44;
const GOLDEN_CROWD: u64 = 0x01c9cb32a773a451;
const GOLDEN_TEAMS: u64 = 0x21f1ec2e6f4d3211;
