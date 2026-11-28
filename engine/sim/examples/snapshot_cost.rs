//! Cost of a rollback snapshot (save) and restore (load) at various bullet counts.
use std::time::Instant;

use ss_sim::world::Snapshot;
use ss_sim::{SimConfig, StressConfig, World};

fn main() {
    println!("{:>10} {:>10} {:>10} {:>10} {:>12}", "bullets", "tick ms", "save ms", "load ms", "snap MB");
    for target in [1_000usize, 10_000, 50_000, 250_000] {
        let mut w = World::new(SimConfig {
            seed: 3,
            stress: Some(StressConfig { target, rate: (target / 4) as u32, invulnerable: true }),
            ..Default::default()
        });
        let none = [Default::default(); 2];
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
        println!("{:>10} {:>10.3} {:>10.3} {:>10.3} {:>12.2}", w.projectiles.len(), tick, save, load, snap.bytes() as f64 / 1e6);
    }
}
