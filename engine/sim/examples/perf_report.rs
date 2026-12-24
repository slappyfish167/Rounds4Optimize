//! Realistic-load perf report: full bot matches, rollback resimulation, prop-heavy
//! maps and start-up costs. Complements `profile` (raw stress throughput).
//!
//!   cargo run --release -p ss_sim --example perf_report
use std::time::Instant;

use ss_sim::bot::Bot;
use ss_sim::cards::CardPool;
use ss_sim::map::{Map, builtin_maps};
use ss_sim::world::Snapshot;
use ss_sim::{PlayerInput, SimConfig, StressConfig, World};

fn best_of<F: FnMut() -> f64>(runs: usize, mut f: F) -> f64 {
    (0..runs).map(|_| f()).fold(f64::INFINITY, f64::min)
}

/// A bot match: returns microseconds per tick.
fn bot_match(players: usize, seed: u64, ticks: usize, map: Map) -> f64 {
    let mut w = World::new(SimConfig { seed, players: players as u8, map, ..Default::default() });
    let mut bots: Vec<Bot> = (0..players as u64).map(|i| Bot::new(i + 1)).collect();
    let mut inputs = vec![PlayerInput::default(); players];
    let mut sim = std::time::Duration::ZERO;
    for _ in 0..ticks {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        let t0 = Instant::now();
        w.step(&inputs);
        sim += t0.elapsed();
        w.visuals.clear();
    }
    sim.as_secs_f64() * 1e6 / ticks as f64
}

/// Stress scene on a given map: microseconds per tick after warm-up.
fn stress_on(map: Map, target: usize) -> f64 {
    let mut w = World::new(SimConfig {
        seed: 7,
        map,
        stress: Some(StressConfig { target, rate: (target / 8) as u32, invulnerable: true }),
        budgets: ss_sim::world::Budgets { merge_above: 2.0, ..Default::default() },
        ..Default::default()
    });
    for _ in 0..240 {
        w.step(&[]);
        w.visuals.clear();
    }
    let ticks = 300;
    let t0 = Instant::now();
    for _ in 0..ticks {
        w.step(&[]);
        w.visuals.clear();
    }
    t0.elapsed().as_secs_f64() * 1e6 / ticks as f64
}

/// One 8-tick rollback (load + 8 x (save + step)) in a mid-match duel with card loadouts.
fn rollback_cost(players: usize, depth: usize) -> (f64, f64, f64) {
    let mut w = World::new(SimConfig { seed: 1234, players: players as u8, ..Default::default() });
    let mut bots: Vec<Bot> = (0..players as u64).map(|i| Bot::new(i + 1)).collect();
    let mut inputs = vec![PlayerInput::default(); players];
    // Play into a later round so loadouts hold several cards.
    let mut ring: Vec<Snapshot> = (0..depth + 1).map(|_| Snapshot::new()).collect();
    let mut log: Vec<Vec<PlayerInput>> = Vec::new();
    for t in 0..9_000 {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        if t >= 9_000 - depth {
            log.push(inputs.clone());
        }
        if t == 9_000 - depth {
            w.save(&mut ring[0]);
        }
        w.step(&inputs);
        w.visuals.clear();
    }
    let reps = 400;
    let (mut save_ns, mut step_ns, mut load_ns) = (0f64, 0f64, 0f64);
    for _ in 0..reps {
        let t0 = Instant::now();
        w.load(&ring[0]);
        load_ns += t0.elapsed().as_nanos() as f64;
        for (g, inp) in log.iter().enumerate() {
            if g > 0 {
                let t0 = Instant::now();
                w.save(&mut ring[g]);
                save_ns += t0.elapsed().as_nanos() as f64;
            }
            let t0 = Instant::now();
            w.step(inp);
            w.visuals.clear();
            step_ns += t0.elapsed().as_nanos() as f64;
        }
    }
    let r = reps as f64;
    (load_ns / r / 1e3, save_ns / r / 1e3, step_ns / r / 1e3)
}

fn main() {
    println!("threads {}", rayon::current_num_threads());
    println!("\n== start-up");
    let t = best_of(5, || {
        let t0 = Instant::now();
        std::hint::black_box(CardPool::builtin());
        t0.elapsed().as_secs_f64() * 1e3
    });
    println!("  CardPool::builtin       {t:8.3} ms");
    let t = best_of(5, || {
        let t0 = Instant::now();
        std::hint::black_box(builtin_maps());
        t0.elapsed().as_secs_f64() * 1e3
    });
    println!("  builtin_maps            {t:8.3} ms");
    let t = best_of(5, || {
        let t0 = Instant::now();
        std::hint::black_box(World::new(SimConfig::default()));
        t0.elapsed().as_secs_f64() * 1e3
    });
    println!("  World::new (default)    {t:8.3} ms");
    let pool = CardPool::builtin();
    let t = best_of(5, || {
        let p = pool.clone();
        let t0 = Instant::now();
        std::hint::black_box(World::new(SimConfig { cards: p, ..Default::default() }));
        t0.elapsed().as_secs_f64() * 1e3
    });
    println!("  World::new (pool given) {t:8.3} ms");

    println!("\n== bot matches (sim us/tick, bot thinking excluded, whole match incl. picks)");
    println!("  duel   12k ticks        {:8.2}", best_of(3, || bot_match(2, 1234, 12_000, Map::foundry())));
    println!("  4p     12k ticks        {:8.2}", best_of(3, || bot_match(4, 4321, 12_000, Map::foundry())));
    println!("  16p     9k ticks        {:8.2}", best_of(3, || bot_match(16, 1616, 9_000, Map::foundry())));
    let maps = builtin_maps();
    let mut tot = 0.0;
    for m in &maps {
        tot += best_of(2, || bot_match(4, 99, 6_000, m.clone()));
    }
    println!("  4p on each builtin map  {:8.2} (mean of {})", tot / maps.len() as f64, maps.len());

    println!("\n== rollback (us)              load     save/tick  step/tick");
    for (np, d) in [(2usize, 8usize), (4, 8), (16, 8)] {
        let (l, s, st) = rollback_cost(np, d);
        println!("  {np:>2}p depth {d}            {l:8.2}  {s:8.2}  {st:8.2}   total {:8.1}", l + (d as f64 - 1.0) * s + d as f64 * st);
    }

    println!("\n== stress on maps (us/tick)");
    for target in [5_000usize, 50_000] {
        println!("  foundry      {target:>6}   {:8.1}", best_of(2, || stress_on(Map::foundry(), target)));
        for name in ["Box Fort", "Junkyard", "Crate Yard", "Sawmill"] {
            if let Some(m) = maps.iter().find(|m| m.name == name) {
                println!("  {:<12} {target:>6}   {:8.1}", name, best_of(2, || stress_on(m.clone(), target)));
            }
        }
    }
}
