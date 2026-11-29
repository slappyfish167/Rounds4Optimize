//! Replay determinism: same seed + same inputs => identical per-tick checksums,
//! regardless of thread count.

use ss_sim::bot::Bot;
use ss_sim::{PlayerInput, SimConfig, StressConfig, World};

fn run(ticks: usize, stress: Option<StressConfig>) -> Vec<u64> {
    run_with(ticks, stress, Default::default()).0
}

/// Per-tick checksums and the number of bullets merged away by L2 degradation.
fn run_with(ticks: usize, stress: Option<StressConfig>, budgets: ss_sim::world::Budgets) -> (Vec<u64>, u64) {
    let mut w = World::new(SimConfig { seed: 1234, players: 2, stress, budgets, ..Default::default() });
    let mut merged = 0u64;
    let mut bots = [Bot::new(1), Bot::new(2)];
    let mut sums = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        let inputs: [PlayerInput; 2] = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        merged += w.stats.merged as u64;
        sums.push(w.checksum());
    }
    (sums, merged)
}

fn in_pool<T: Send>(threads: usize, f: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(f)
}

#[test]
fn duel_replay_is_identical() {
    let a = run(3000, None);
    let b = run(3000, None);
    assert_eq!(a, b);
}

#[test]
fn stress_identical_across_thread_counts() {
    let stress = || Some(StressConfig { target: 20_000, rate: 2_000, invulnerable: true });
    let one = in_pool(1, || run(600, stress()));
    let many = in_pool(4, || run(600, stress()));
    assert_eq!(one.len(), many.len());
    for (t, (x, y)) in one.iter().zip(&many).enumerate() {
        assert_eq!(x, y, "desync at tick {t}");
    }
}

/// L2 merging runs its cells in parallel: it must not depend on the thread count.
#[test]
fn merging_identical_across_thread_counts() {
    let budgets = || ss_sim::world::Budgets { max_projectiles: 30_000, merge_above: 0.3, ..Default::default() };
    let stress = || Some(StressConfig { target: 30_000, rate: 6_000, invulnerable: true });
    let (one, merged) = in_pool(1, || run_with(400, stress(), budgets()));
    let (many, merged_many) = in_pool(4, || run_with(400, stress(), budgets()));
    assert!(merged > 10_000, "merging barely engaged ({merged} merged)");
    assert_eq!(merged, merged_many);
    for (t, (x, y)) in one.iter().zip(&many).enumerate() {
        assert_eq!(x, y, "desync at tick {t}");
    }
}

#[test]
fn different_seed_diverges() {
    let mut a =
        World::new(SimConfig { seed: 1, stress: Some(StressConfig { target: 100, rate: 10, invulnerable: true }), ..Default::default() });
    let mut b =
        World::new(SimConfig { seed: 2, stress: Some(StressConfig { target: 100, rate: 10, invulnerable: true }), ..Default::default() });
    for _ in 0..10 {
        a.step(&[]);
        b.step(&[]);
    }
    assert_ne!(a.checksum(), b.checksum());
}
