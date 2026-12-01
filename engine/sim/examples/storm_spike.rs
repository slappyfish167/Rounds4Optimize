//! The 16-player card-combo storm: plays the `melee` scenario (16 bots, seed 2024,
//! bullet-heavy start cards), finds the slowest fighting ticks, then replays each
//! from a snapshot and reports its best-of-N time and per-phase split.
//!
//!   cargo run --release -p ss_sim --features profile --example storm_spike -- [start cards] [reps] [top]
use std::time::Instant;

use ss_sim::bot::Bot;
use ss_sim::world::{RoundPhase, Snapshot};
use ss_sim::{PlayerInput, SimConfig, World};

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
const PLAYERS: usize = 16;
const TICKS: u64 = 120 * 120;

fn setup(start_cards: usize) -> (World, Vec<Bot>) {
    let mut w = World::new(SimConfig { seed: 2024, players: PLAYERS as u8, ..Default::default() });
    for i in 0..w.players.len() {
        for k in 0..start_cards {
            if let Some(c) = w.cards.index_of(CARDS[(i + k * 5) % CARDS.len()]) {
                w.give_card(i, c);
            }
        }
    }
    (w, (0..PLAYERS as u64).map(|i| Bot::new(1 + i)).collect())
}

fn main() {
    let a: Vec<usize> = std::env::args().skip(1).filter_map(|v| v.parse().ok()).collect();
    let start_cards = a.first().copied().unwrap_or(6);
    let reps = a.get(1).copied().unwrap_or(15);
    let top = a.get(2).copied().unwrap_or(5);

    // STORM_TICKS=a,b,...: skip the search and replay exactly those ticks (callgrind).
    let fixed: Option<Vec<(u64, usize)>> =
        std::env::var("STORM_TICKS").ok().map(|v| v.split(',').filter_map(|t| t.parse().ok()).map(|t| (t, 0)).collect());
    // Pass 1: find the heaviest fighting ticks (by bullets entering the tick, merge ticks first).
    let (mut w, mut bots) = setup(start_cards);
    let mut inputs = vec![PlayerInput::default(); PLAYERS];
    let ticks = if fixed.is_some() { 0 } else { TICKS };
    let mut cand: Vec<(f32, u64, usize)> = Vec::new();
    for t in 0..ticks {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        let fighting = matches!(w.phase, RoundPhase::Fighting | RoundPhase::Ending { .. });
        let n = w.projectiles.len();
        let t0 = Instant::now();
        w.step(&inputs);
        let ms = t0.elapsed().as_secs_f32() * 1e3;
        w.visuals.clear();
        if fighting {
            cand.push((ms, t, n));
        }
    }
    let end_sum = w.checksum();
    cand.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut picks: Vec<(u64, usize)> = fixed.unwrap_or_else(|| cand.iter().take(top).map(|c| (c.1, c.2)).collect());
    picks.sort();

    // Pass 2: replay to each pick, snapshot, time it repeatedly.
    let (mut w, mut bots) = setup(start_cards);
    let mut snap = Snapshot::new();
    let mut t = 0u64;
    let mut total_best = 0.0;
    for &(pick, n) in &picks {
        while t < pick {
            for (i, b) in bots.iter_mut().enumerate() {
                inputs[i] = b.think(&w, i);
            }
            w.step(&inputs);
            w.visuals.clear();
            t += 1;
        }
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        w.save(&mut snap);
        let mut best = f64::INFINITY;
        let mut best_phases = [0u64; 8];
        let mut sum = 0;
        for _ in 0..reps {
            w.load(&snap);
            let before = w.phases.ns;
            let t0 = Instant::now();
            measured(&mut w, &inputs);
            let ms = t0.elapsed().as_secs_f64() * 1e3;
            if ms < best {
                best = ms;
                for k in 0..8 {
                    best_phases[k] = w.phases.ns[k] - before[k];
                }
            }
            sum = w.checksum();
            w.visuals.clear();
        }
        total_best += best;
        let parts: Vec<String> = w
            .phases
            .names
            .iter()
            .zip(best_phases)
            .filter(|(_, ns)| *ns > 0)
            .map(|(name, ns)| format!("{name} {:.2}", ns as f64 / 1e6))
            .collect();
        println!(
            "tick {pick:>5}: {n:>6} -> {:>6} bullets (merged {:>6})  best {best:.2} ms  checksum {sum:#x}",
            w.projectiles.len(),
            w.stats.merged
        );
        println!("             {}", parts.join(", "));
        // Continue the real timeline from the snapshot.
        w.load(&snap);
    }
    println!("sum of best: {total_best:.2} ms over {} ticks ({} threads)", picks.len(), rayon::current_num_threads());
    println!("end-of-run checksum {end_sum:#x}");
}

#[inline(never)]
fn measured(w: &mut World, inputs: &[PlayerInput]) {
    w.step(inputs);
}
