//! L2 merge cost: a stress scene that keeps crossing the merge threshold (50% of the
//! 262k pool), so every 4th tick merges ~130k bullets. Prints tick and merge-pass cost
//! and a digest of every tick's checksum (equal digests = bit-identical runs, e.g.
//! across RAYON_NUM_THREADS values or before/after a change).
//!
//!   cargo run --release -p ss_sim --features profile --example merge_cost -- [target]
use ss_sim::bot::Bot;
use ss_sim::{SimConfig, StressConfig, World};
use std::time::Instant;
fn main() {
    let target: usize = std::env::args().nth(1).and_then(|v| v.parse().ok()).unwrap_or(200_000);
    let mut w =
        World::new(SimConfig { seed: 5, stress: Some(StressConfig { target, rate: 20_000, invulnerable: true }), ..Default::default() });
    let mut bots = [Bot::new(1), Bot::new(2)];
    let (mut worst, mut worst_merge, mut merges, mut merge_ns, mut over) = (0f64, 0u64, 0u32, 0u64, 0u32);
    let mut tick_ms = Vec::new();
    let mut digest: u64 = 0xcbf29ce484222325;
    for _ in 0..1200 {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        let before = w.phases.ns[6];
        let t = Instant::now();
        w.step(&inputs);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        w.visuals.clear();
        digest = (digest ^ w.checksum()).wrapping_mul(0x100000001b3);
        let m = w.phases.ns[6] - before;
        if w.stats.merged > 0 {
            merges += 1;
            merge_ns += m;
        }
        worst_merge = worst_merge.max(m);
        worst = worst.max(ms);
        if ms > 8.33 {
            over += 1;
        }
        tick_ms.push(ms);
    }
    println!("checksum digest {digest:016x}");
    tick_ms.sort_by(|a, b| a.total_cmp(b));
    println!(
        "target {target}: tick avg {:.3} p99 {:.3} max {:.3} ms, {over} over 8.33 | merge ticks {merges}, merge avg {:.3} ms, merge max {:.3} ms | live {}",
        tick_ms.iter().sum::<f64>() / tick_ms.len() as f64,
        tick_ms[tick_ms.len() * 99 / 100],
        worst,
        merge_ns as f64 / merges.max(1) as f64 / 1e6,
        worst_merge as f64 / 1e6,
        w.projectiles.len()
    );
}
