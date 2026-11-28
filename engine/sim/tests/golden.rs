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

#[test]
fn golden_checksums() {
    let got = (duel(12_000), crowd(600));
    println!("golden: duel {:#018x}, crowd {:#018x}", got.0, got.1);
    assert_eq!(got, (GOLDEN_DUEL, GOLDEN_CROWD), "sim output changed (or this platform is not bit-identical)");
}

/// The 4-player value was recorded on the build before the player cap was raised
/// (SIM_VERSION 2): 2-4 player matches are bit-identical across that change.
#[test]
fn golden_checksums_four_and_sixteen_players() {
    let got = (melee(4, 4321, 12_000), melee(16, 1616, 9_000));
    println!("golden: four {:#018x}, sixteen {:#018x}", got.0, got.1);
    assert_eq!(got, (GOLDEN_FOUR, GOLDEN_SIXTEEN), "sim output changed (or this platform is not bit-identical)");
}

const GOLDEN_FOUR: u64 = 0xa79c1cdfc4b93b65;
const GOLDEN_SIXTEEN: u64 = 0x0a4181d465240555;
const GOLDEN_DUEL: u64 = 0xbd06d810df3a2f7c;
const GOLDEN_CROWD: u64 = 0x43937d225dd734d9;
