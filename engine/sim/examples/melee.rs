//! `World::step` cost with N bots really fighting (no stress emitter): full matches
//! with card picks and law votes, optionally with every player starting on a
//! bullet-heavy loadout. Reports the fighting-tick cost distribution against the
//! 8.33 ms budget of a 120 Hz tick.
//!
//!   cargo run --release -p ss_sim --example melee -- [players] [seconds] [start cards]
use std::time::Instant;

use ss_sim::bot::Bot;
use ss_sim::world::RoundPhase;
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

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let players: u8 = a.first().and_then(|v| v.parse().ok()).unwrap_or(16);
    let secs: u64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(120);
    let start_cards: usize = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);

    let mut w = World::new(SimConfig { seed: 2024, players, ..Default::default() });
    for i in 0..w.players.len() {
        for k in 0..start_cards {
            if let Some(c) = w.cards.index_of(CARDS[(i + k * 5) % CARDS.len()]) {
                w.give_card(i, c);
            }
        }
    }
    let np = players as usize;
    let mut bots: Vec<Bot> = (0..np as u64).map(|i| Bot::new(1 + i)).collect();
    let mut inputs = vec![PlayerInput::default(); np];
    let mut fight_ms: Vec<f32> = Vec::new();
    let mut other_ms: Vec<f32> = Vec::new();
    let (mut peak_bullets, mut peak_tick_bullets) = (0usize, 0usize);
    let mut worst = 0.0f32;
    // Per-phase split of the worst tick (needs `--features profile`).
    let mut worst_phases = [0u64; 8];
    for _ in 0..secs * 120 {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        let fighting = matches!(w.phase, RoundPhase::Fighting | RoundPhase::Ending { .. });
        let before = w.phases.ns;
        let t = Instant::now();
        w.step(&inputs);
        let ms = t.elapsed().as_secs_f32() * 1e3;
        w.visuals.clear();
        let live = w.projectiles.len();
        peak_bullets = peak_bullets.max(live);
        if ms > worst {
            worst = ms;
            peak_tick_bullets = live;
            for k in 0..8 {
                worst_phases[k] = w.phases.ns[k] - before[k];
            }
        }
        if fighting { fight_ms.push(ms) } else { other_ms.push(ms) }
    }
    let stats = |v: &mut Vec<f32>| {
        if v.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }
        v.sort_by(|a, b| a.total_cmp(b));
        let avg = v.iter().sum::<f32>() / v.len() as f32;
        (avg, v[v.len() / 2], v[v.len() * 99 / 100], v[v.len() - 1])
    };
    let f = stats(&mut fight_ms);
    let o = stats(&mut other_ms);
    let over = fight_ms.iter().filter(|&&m| m > 1000.0 / 120.0).count();
    println!(
        "{players} bots, {secs} s, {start_cards} start cards, {} threads: round {}, peak {peak_bullets} bullets",
        rayon::current_num_threads(),
        w.round
    );
    println!(
        "  fighting ticks {:>6}: avg {:.3} ms  p50 {:.3}  p99 {:.3}  max {:.3} ms (at {peak_tick_bullets} bullets), {over} over 8.33 ms",
        fight_ms.len(),
        f.0,
        f.1,
        f.2,
        f.3
    );
    println!("  menu ticks     {:>6}: avg {:.3} ms  p99 {:.3}  max {:.3} ms", other_ms.len(), o.0, o.2, o.3);
    if worst_phases.iter().any(|&n| n > 0) {
        let parts: Vec<String> = w
            .phases
            .names
            .iter()
            .zip(worst_phases)
            .filter(|(_, n)| *n > 0)
            .map(|(name, n)| format!("{name} {:.2}", n as f64 / 1e6))
            .collect();
        println!("  worst tick by phase (ms): {}", parts.join(", "));
    }
}
