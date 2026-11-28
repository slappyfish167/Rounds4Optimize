//! cargo run --release -p ss_sim --features profile --example profile -- 50000
use ss_sim::bot::Bot;
use ss_sim::{SimConfig, StressConfig, World};
use std::time::Instant;

fn main() {
    let targets: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    for target in if targets.is_empty() { vec![50_000, 250_000] } else { targets } {
        let mut w = World::new(SimConfig {
            seed: 99,
            stress: Some(StressConfig { target, rate: 16_000, invulnerable: true }),
            // Raw throughput: keep the population at target (no L2 merging).
            budgets: ss_sim::world::Budgets { merge_above: 2.0, ..Default::default() },
            ..Default::default()
        });
        let mut bots = [Bot::new(1), Bot::new(2)];
        for _ in 0..240 {
            let i = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
            w.step(&i);
            w.visuals.clear();
        }
        w.phases.ns = [0; 8];
        let ticks = 600;
        let t0 = Instant::now();
        for _ in 0..ticks {
            let i = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
            w.step(&i);
            w.visuals.clear();
        }
        let total = t0.elapsed().as_nanos() as f64;
        println!("== {target} projectiles: {:.3} ms/tick (threads {})", total / ticks as f64 / 1e6, rayon::current_num_threads());
        for (n, ns) in w.phases.names.iter().zip(w.phases.ns) {
            if ns > 0 {
                println!("  {:<14} {:>7.3} ms  {:>5.1}%", n, ns as f64 / ticks as f64 / 1e6, ns as f64 * 100.0 / total);
            }
        }
    }
}
