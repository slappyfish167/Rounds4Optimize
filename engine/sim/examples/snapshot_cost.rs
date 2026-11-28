//! Cost of a rollback snapshot (save) and restore (load) at various bullet counts,
//! for each player count given (default: 2 and 16). Every player holds a 6-card
//! loadout, so the 16-player rows carry 16 compiled loadouts.
//!
//!   cargo run --release -p ss_sim --example snapshot_cost -- [players...]
use std::time::Instant;

use ss_sim::world::Snapshot;
use ss_sim::{PlayerInput, SimConfig, StressConfig, World};

/// Bullet-heavy generic cards, dealt round-robin so neighbouring players differ.
const CARDS: [&str; 12] = [
    "core:scatterbrain",
    "core:split_decision",
    "core:seeker_swarm",
    "core:pop_rocks",
    "core:rubber_rounds",
    "core:fireworks",
    "core:chain_letter",
    "core:hair_trigger",
    "core:heavy_payload",
    "core:deep_pockets",
    "core:mortar_mood",
    "core:overclock",
];

pub fn give_loadouts(w: &mut World, per_player: usize) {
    for i in 0..w.players.len() {
        for k in 0..per_player {
            if let Some(c) = w.cards.index_of(CARDS[(i + k * 5) % CARDS.len()]) {
                w.give_card(i, c);
            }
        }
    }
}

fn main() {
    let mut players: Vec<u8> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    if players.is_empty() {
        players = vec![2, 16];
    }
    println!("{:>8} {:>10} {:>10} {:>10} {:>10} {:>12}", "players", "bullets", "tick ms", "save ms", "load ms", "snap MB");
    for &np in &players {
        for target in [1_000usize, 10_000, 50_000, 250_000] {
            let mut w = World::new(SimConfig {
                seed: 3,
                players: np,
                stress: Some(StressConfig { target, rate: (target / 4) as u32, invulnerable: true }),
                ..Default::default()
            });
            give_loadouts(&mut w, 6);
            let none = vec![PlayerInput::default(); np as usize];
            for _ in 0..600 {
                w.step(&none);
                w.visuals.clear();
            }
            let mut snap = Snapshot::new();
            w.save(&mut snap); // warm
            let n = 50;
            let t0 = Instant::now();
            for _ in 0..n {
                w.save(&mut snap);
            }
            let save = t0.elapsed().as_secs_f64() * 1e3 / n as f64;
            let t0 = Instant::now();
            for _ in 0..n {
                w.load(&snap);
            }
            let load = t0.elapsed().as_secs_f64() * 1e3 / n as f64;
            let t0 = Instant::now();
            for _ in 0..n {
                w.step(&none);
                w.visuals.clear();
            }
            let tick = t0.elapsed().as_secs_f64() * 1e3 / n as f64;
            println!(
                "{:>8} {:>10} {:>10.3} {:>10.3} {:>10.3} {:>12.2}",
                np,
                w.projectiles.len(),
                tick,
                save,
                load,
                snap.bytes() as f64 / 1e6
            );
        }
    }
}
