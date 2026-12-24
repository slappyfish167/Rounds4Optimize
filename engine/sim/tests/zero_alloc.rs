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

/// The counter is process-wide: tests that count must not overlap.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn measure(threads: usize, target: usize, players: u8) -> u64 {
    measure_with(threads, target, players, Default::default())
}

fn measure_with(threads: usize, target: usize, players: u8, budgets: ss_sim::world::Budgets) -> u64 {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
    pool.install(|| {
        let stress = Some(StressConfig { target, rate: 4_000, invulnerable: true });
        let mut w = World::new(SimConfig { seed: 7, players, stress, budgets, ..Default::default() });
        let mut bots: Vec<Bot> = (0..players as u64).map(|i| Bot::new(i + 1)).collect();
        let mut inputs = [ss_sim::PlayerInput::default(); ss_sim::MAX_PLAYERS];
        let n = players as usize;
        let mut step = |w: &mut World| {
            for (i, b) in bots.iter_mut().enumerate() {
                inputs[i] = b.think(w, i);
            }
            w.step(&inputs[..n]);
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
    let _serial = serial();
    let single = measure(1, 30_000, 2);
    assert_eq!(single, 0, "single-threaded sim allocated {single} times in 600 ticks");
    let multi = measure(4, 30_000, 2);
    assert_eq!(multi, 0, "parallel sim allocated {multi} times in 600 ticks");
    let sixteen = measure(4, 30_000, 16);
    assert_eq!(sixteen, 0, "16-player sim allocated {sixteen} times in 600 ticks");
}

/// The parallel L2 merge pass (engaged here above 30% of a 40k pool).
#[test]
fn merging_ticks_do_not_allocate() {
    let _serial = serial();
    let budgets = || ss_sim::world::Budgets { max_projectiles: 40_000, merge_above: 0.3, ..Default::default() };
    for threads in [1, 4] {
        let n = measure_with(threads, 40_000, 2, budgets());
        assert_eq!(n, 0, "merging sim allocated {n} times in 600 ticks on {threads} threads");
    }
}

/// Physics boxes and sawblades (every built-in map that has them).
#[test]
fn box_and_saw_maps_do_not_allocate() {
    let _serial = serial();
    for map in ss_sim::map::builtin_maps().into_iter().filter(|m| !m.boxes.is_empty() || !m.saws.is_empty()) {
        let name = map.name.clone();
        // Invulnerable (saws and crushes still hit, but nobody dies): one long round.
        let stress = Some(StressConfig { target: 3_000, rate: 1_000, invulnerable: true });
        let mut w = World::new(SimConfig { seed: 11, players: 4, map, stress, ..Default::default() });
        let mut bots: Vec<Bot> = (0..4).map(|i| Bot::new(i + 1)).collect();
        let mut inputs = [ss_sim::PlayerInput::default(); 4];
        let mut step = |w: &mut World| {
            for (i, b) in bots.iter_mut().enumerate() {
                inputs[i] = b.think(w, i);
            }
            w.step(&inputs);
            w.visuals.clear();
        };
        for _ in 0..300 {
            step(&mut w);
        }
        ALLOCS.store(0, Ordering::SeqCst);
        COUNTING.store(true, Ordering::SeqCst);
        for _ in 0..1200 {
            step(&mut w);
        }
        COUNTING.store(false, Ordering::SeqCst);
        let n = ALLOCS.load(Ordering::SeqCst);
        assert_eq!(n, 0, "{name}: sim allocated {n} times in 1200 ticks");
    }
}

#[test]
fn snapshot_save_and_load_do_not_allocate_after_warmup() {
    let _serial = serial();
    for players in [2, 16] {
        let n = save_load_allocs(players);
        assert_eq!(n, 0, "save/load allocated {n} times with {players} players");
    }
}

fn save_load_allocs(players: u8) -> u64 {
    use ss_sim::world::Snapshot;
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    pool.install(|| {
        let mut w = World::new(SimConfig {
            seed: 9,
            players,
            stress: Some(StressConfig { target: 30_000, rate: 4_000, invulnerable: true }),
            ..Default::default()
        });
        let mut ring: Vec<Snapshot> = (0..8).map(|_| Snapshot::new()).collect();
        let none = vec![ss_sim::PlayerInput::default(); players as usize];
        // Warm up: grow the world and every snapshot to the working size.
        for t in 0..400usize {
            w.step(&none);
            w.visuals.clear();
            w.save(&mut ring[t % 8]);
        }
        for t in 400..460usize {
            w.step(&none);
            w.visuals.clear();
            w.save(&mut ring[t % 8]);
        }
        ALLOCS.store(0, Ordering::SeqCst);
        COUNTING.store(true, Ordering::SeqCst);
        for t in 460..700usize {
            w.step(&none);
            w.visuals.clear();
            w.save(&mut ring[t % 8]);
            if t % 10 == 0 {
                w.load(&ring[(t - 3) % 8]);
                for j in (t - 3)..t {
                    w.step(&none);
                    w.save(&mut ring[(j + 1) % 8]);
                }
                w.visuals.clear();
            }
        }
        COUNTING.store(false, Ordering::SeqCst);
        ALLOCS.load(Ordering::SeqCst)
    })
}

/// Teams state (team ids, scores, respawn timers, sudden death) is preallocated too.
#[test]
fn teams_match_ticks_and_snapshots_do_not_allocate() {
    use ss_sim::ruleset::{Mode, Ruleset, TimeoutRule};
    use ss_sim::world::Snapshot;
    // The allocation counter is process-wide: without the lock, this test's set-up
    // (World::new, a thread pool) could land inside another test's counting window,
    // or theirs inside this one's (seen once on macOS CI as a single stray allocation).
    let _serial = serial();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let n = pool.install(|| {
        let ruleset = Ruleset {
            respawn_secs: 2,
            round_time_secs: 15,
            timeout_rule: TimeoutRule::ForceRing,
            friendly_fire_bullets: true,
            ..Ruleset::preset(Mode::Teams)
        };
        let mut w = World::new(SimConfig {
            seed: 5,
            players: 4,
            ruleset,
            // Invulnerable: the round can only run into its timer and sudden death.
            stress: Some(StressConfig { target: 5_000, rate: 2_000, invulnerable: true }),
            ..Default::default()
        });
        let mut bots: Vec<Bot> = (0..4).map(|i| Bot::new(40 + i)).collect();
        let mut inputs = vec![ss_sim::PlayerInput::default(); 4];
        let mut ring: Vec<Snapshot> = (0..8).map(|_| Snapshot::new()).collect();
        let mut fight = |w: &mut World, ring: &mut Vec<Snapshot>, t: usize| {
            for (i, b) in bots.iter_mut().enumerate() {
                inputs[i] = b.think(w, i);
            }
            w.step(&inputs);
            w.visuals.clear();
            w.save(&mut ring[t % 8]);
        };
        // Warm up into sudden death (the round timer is 15 s).
        for t in 0..1900usize {
            fight(&mut w, &mut ring, t);
        }
        ALLOCS.store(0, Ordering::SeqCst);
        COUNTING.store(true, Ordering::SeqCst);
        let mut sudden = 0;
        for t in 1900..2200usize {
            fight(&mut w, &mut ring, t);
            sudden += w.sudden_death_secs().is_some() as u32;
            if t % 10 == 0 {
                w.load(&ring[(t - 3) % 8]);
            }
        }
        COUNTING.store(false, Ordering::SeqCst);
        (ALLOCS.load(Ordering::SeqCst), sudden, w.ring_radius().is_some())
    });
    assert_eq!(n.1, 300, "measured ticks were in sudden death");
    assert!(n.2, "with the ring forced on");
    assert_eq!(n.0, 0, "teams tick/save/load allocated {} times", n.0);
}
