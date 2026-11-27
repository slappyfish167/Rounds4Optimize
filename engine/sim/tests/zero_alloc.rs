//! The steady-state sim loop must not touch the heap.
//!
//! A counting global allocator wraps the system allocator; after warm-up we
//! assert that stepping the world performs zero allocations.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ss_sim::bot::Bot;
use ss_sim::{SimConfig, StressConfig, World};

struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards every call unchanged to `System`, only adding a counter.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: caller upholds GlobalAlloc's contract; we pass it through.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: as above.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn measure(threads: usize, target: usize) -> u64 {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let mut w =
            World::new(SimConfig { seed: 7, stress: Some(StressConfig { target, rate: 4_000, invulnerable: true }), ..Default::default() });
        let mut bots = [Bot::new(1), Bot::new(2)];
        let mut step = |w: &mut World| {
            let inputs = [bots[0].think(w, 0), bots[1].think(w, 1)];
            w.step(&inputs);
            w.visuals.clear();
        };
        for _ in 0..300 {
            step(&mut w);
        }
        ALLOCS.store(0, Ordering::SeqCst);
        COUNTING.store(true, Ordering::SeqCst);
        for _ in 0..600 {
            step(&mut w);
        }
        COUNTING.store(false, Ordering::SeqCst);
        ALLOCS.load(Ordering::SeqCst)
    })
}

#[test]
fn steady_state_tick_does_not_allocate() {
    // Both tests share the global counter, so run them sequentially here.
    let single = measure(1, 30_000);
    assert_eq!(single, 0, "single-threaded sim allocated {single} times in 600 ticks");
    let multi = measure(4, 30_000);
    assert_eq!(multi, 0, "parallel sim allocated {multi} times in 600 ticks");
}
