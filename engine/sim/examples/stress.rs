//! Headless sim stress benchmark.
//!
//! cargo run --release -p ss_sim --example stress -- 50000 250000

use std::time::Instant;

use ss_sim::bot::Bot;
use ss_sim::{SimConfig, StressConfig, World};

fn main() {
    let targets: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let targets = if targets.is_empty() { vec![10_000, 50_000, 100_000, 250_000] } else { targets };
    println!("threads: {}", rayon::current_num_threads());
    for target in targets {
        let mut w = World::new(SimConfig {
            seed: 99,
            stress: Some(StressConfig { target, rate: 16_000, invulnerable: true }),
            // Raw throughput: keep the population at target (no L2 merging).
            budgets: ss_sim::world::Budgets { merge_above: 2.0, ..Default::default() },
            ..Default::default()
        });
        let mut bots = [Bot::new(1), Bot::new(2)];
        let mut step = |w: &mut World| {
            let inputs = [bots[0].think(w, 0), bots[1].think(w, 1)];
            w.step(&inputs);
            w.visuals.clear();
        };
        // Warm up until the population reaches the target.
        for _ in 0..240 {
            step(&mut w);
        }
        let ticks = 600;
        let mut times = Vec::with_capacity(ticks);
        let (mut live, mut bounces, mut hits) = (0usize, 0u64, 0u64);
        for _ in 0..ticks {
            let t0 = Instant::now();
            step(&mut w);
            times.push(t0.elapsed().as_secs_f64() * 1e3);
            live += w.projectiles.len();
            bounces += w.stats.bounces as u64;
            hits += w.stats.hits as u64;
        }
        times.sort_by(f64::total_cmp);
        let avg = times.iter().sum::<f64>() / ticks as f64;
        println!(
            "target {:>7} | live avg {:>7} | tick avg {:>6.3} ms  p50 {:>6.3}  p99 {:>6.3}  max {:>6.3} | bounces/tick {:>6} hits/tick {:>4}",
            target,
            live / ticks,
            avg,
            times[ticks / 2],
            times[ticks * 99 / 100],
            times[ticks - 1],
            bounces / ticks as u64,
            hits / ticks as u64,
        );
    }
}
