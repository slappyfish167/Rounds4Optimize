//! cargo bench -p ss_sim
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::spatial::SpatialHash;
use ss_sim::{SimConfig, StressConfig, World};

fn warm_world(target: usize) -> World {
    let mut w = World::new(SimConfig {
        seed: 3,
        stress: Some(StressConfig { target, rate: 16_000, invulnerable: true }),
        budgets: ss_sim::world::Budgets { merge_above: 2.0, ..Default::default() },
        ..Default::default()
    });
    for _ in 0..240 {
        w.step(&[]);
        w.visuals.clear();
    }
    w
}

fn tick(c: &mut Criterion) {
    let mut g = c.benchmark_group("tick");
    g.sample_size(30);
    for &n in &[10_000usize, 50_000, 250_000] {
        let mut w = warm_world(n);
        let mut bots = [Bot::new(1), Bot::new(2)];
        g.throughput(Throughput::Elements(n as u64));
        g.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            b.iter(|| {
                let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
                w.step(&inputs);
                w.visuals.clear();
            })
        });
    }
    g.finish();
}

fn spatial(c: &mut Criterion) {
    let w = warm_world(50_000);
    let mut sh = SpatialHash::new(Vec2::new(40.0, 22.5), 1.0, 262_144);
    c.bench_function("spatial_build/50000", |b| b.iter(|| sh.build(&w.projectiles.pos, |_| false)));
}

fn checksum(c: &mut Criterion) {
    let w = warm_world(50_000);
    c.bench_function("checksum/50000", |b| b.iter(|| w.checksum()));
}

criterion_group!(benches, tick, spatial, checksum);
criterion_main!(benches);
