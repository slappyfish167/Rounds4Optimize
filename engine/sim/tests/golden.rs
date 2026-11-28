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

#[test]
fn golden_checksums() {
    let got = (duel(12_000), crowd(600));
    println!("golden: duel {:#018x}, crowd {:#018x}", got.0, got.1);
    assert_eq!(got, (GOLDEN_DUEL, GOLDEN_CROWD), "sim output changed (or this platform is not bit-identical)");
}

// SIM_VERSION 3: the ruleset is part of the checksum (layout change; behaviour proven unchanged first).
const GOLDEN_DUEL: u64 = 0x49456e7ee0005644;
const GOLDEN_CROWD: u64 = 0x075c4540e1dc2184;
