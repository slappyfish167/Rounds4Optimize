//! Memory under sustained chaos: resident set size and heap traffic over a long
//! run of the stress scene with stacked split cards (Linux: reads /proc).
//!
//! cargo run --release -p ss_sim --example memory -- [ticks] [projectiles] [split cards per player]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use ss_sim::bot::Bot;
use ss_sim::{SimConfig, StressConfig, World};

/// Counts live heap bytes and allocation calls.
struct Tracking;

static LIVE: AtomicI64 = AtomicI64::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards every call unchanged to `System`, only adding counters.
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as i64, Ordering::Relaxed);
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: caller upholds GlobalAlloc's contract; we pass it through.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as i64, Ordering::Relaxed);
        // SAFETY: as above.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        LIVE.fetch_add(n as i64 - l.size() as i64, Ordering::Relaxed);
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: as above.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static GLOBAL: Tracking = Tracking;

fn rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS")).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()))
        .map_or(0.0, |kb| kb / 1024.0)
}

fn main() {
    let mut a = std::env::args().skip(1);
    let ticks: u64 = a.next().and_then(|v| v.parse().ok()).unwrap_or(20_000);
    let target: usize = a.next().and_then(|v| v.parse().ok()).unwrap_or(250_000);
    let splits: usize = a.next().and_then(|v| v.parse().ok()).unwrap_or(20);
    let mut w =
        World::new(SimConfig { seed: 9, stress: Some(StressConfig { target, rate: 4_000, invulnerable: true }), ..Default::default() });
    if let Some(c) = w.cards.index_of("core:split_decision") {
        for p in 0..2 {
            for _ in 0..splits {
                w.give_card(p, c);
            }
        }
    }
    let mut bots = [Bot::new(1), Bot::new(2)];
    println!("{ticks} ticks, stress target {target}, {splits}x split_decision per player");
    println!("{:>7} {:>9} {:>9} {:>11} {:>10}", "tick", "live", "rss MB", "heap MB", "allocs");
    let report = ticks / 12;
    for t in 1..=ticks {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        if t % report == 0 || t == 1 {
            println!(
                "{t:>7} {:>9} {:>9.1} {:>11.1} {:>10}",
                w.projectiles.len(),
                rss_mb(),
                LIVE.load(Ordering::Relaxed) as f64 / (1 << 20) as f64,
                CALLS.load(Ordering::Relaxed)
            );
        }
    }
}
