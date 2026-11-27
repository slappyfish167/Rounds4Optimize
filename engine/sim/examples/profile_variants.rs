//! Single-thread integrate cost per bullet under variants (find what's expensive).
use ss_sim::{SimConfig, StressConfig, World};
use std::time::Instant;

fn run(label: &str, tweak: impl Fn(&mut World)) {
    let mut w = World::new(SimConfig {
        seed: 99,
        stress: Some(StressConfig { target: 100_000, rate: 16_000, invulnerable: true }),
        ..Default::default()
    });
    tweak(&mut w);
    for _ in 0..240 {
        w.step(&[]);
        w.visuals.clear();
    }
    let n = 400;
    let t0 = Instant::now();
    for _ in 0..n {
        w.step(&[]);
        w.visuals.clear();
    }
    let ns = t0.elapsed().as_nanos() as f64 / n as f64 / w.projectiles.len() as f64;
    println!("{label:<28} {ns:>6.1} ns/bullet/tick (whole tick, 1 thread)");
}

fn main() {
    run("baseline", |_| {});
    run("no homing", |w| w.archetypes[1].homing = 0.0);
    run("no homing, no gravity", |w| {
        w.archetypes[1].homing = 0.0;
        w.archetypes[1].gravity = 0.0;
    });
}
