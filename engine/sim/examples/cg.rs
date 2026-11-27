//! Fixed workload for callgrind: single thread, 20k bullets.
use ss_sim::{SimConfig, StressConfig, World};
fn main() {
    let mut w = World::new(SimConfig {
        seed: 99,
        stress: Some(StressConfig { target: 20_000, rate: 20_000, invulnerable: true }),
        ..Default::default()
    });
    for _ in 0..40 {
        w.step(&[]);
        w.visuals.clear();
    }
    for _ in 0..60 {
        w.step(&[]);
        w.visuals.clear();
    }
    println!("{}", w.projectiles.len());
}
