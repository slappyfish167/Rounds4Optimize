//! Audio under chaos, fed by a real sim: bounded voices, no clipping, no heap
//! allocation in the steady-state audio path, and rollback-safe event handling.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ss_audio::{Audio, MAX_VOICES, STALE_TICKS};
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

const RATE: u32 = 48_000;

fn stress_world(target: usize) -> World {
    World::new(SimConfig { seed: 7, stress: Some(StressConfig { target, rate: 4000, invulnerable: true }), ..Default::default() })
}

/// One 60 fps frame: two sim ticks, their events into audio, mix 1/60 s.
fn frame(w: &mut World, bots: &mut [Bot; 2], audio: &mut Audio, buf: &mut [f32]) -> u64 {
    let mut events = 0;
    for _ in 0..2 {
        let inputs = [bots[0].think(w, 0), bots[1].think(w, 1)];
        w.step(&inputs);
        COUNTING.store(true, Ordering::Relaxed);
        audio.consume(w.visuals.as_slice(), w.tick);
        COUNTING.store(false, Ordering::Relaxed);
        events += w.visuals.len() as u64;
        w.visuals.clear();
    }
    COUNTING.store(true, Ordering::Relaxed);
    audio.update(1.0 / 60.0);
    audio.render_offline(buf);
    COUNTING.store(false, Ordering::Relaxed);
    events
}

#[test]
fn flood_of_events_stays_bounded_clean_and_allocation_free() {
    let mut w = stress_world(50_000);
    let mut bots = [Bot::new(1), Bot::new(2)];
    let mut audio = Audio::offline(RATE);
    audio.set_arena(w.map.size.x);
    let mut buf = vec![0.0f32; (RATE as usize / 60) * 2];
    // Warm-up: the pool fills, the dedupe ring wraps.
    for _ in 0..300 {
        frame(&mut w, &mut bots, &mut audio, &mut buf);
    }
    let played0 = audio.shared().played.load(Ordering::Relaxed);
    ALLOCS.store(0, Ordering::Relaxed);
    let frames = 600u32; // 10 s
    let mut events = 0;
    let mut peak = 0.0f32;
    let mut max_active = 0;
    for _ in 0..frames {
        events += frame(&mut w, &mut bots, &mut audio, &mut buf);
        peak = buf.iter().fold(peak, |p, s| p.max(s.abs()));
        max_active = max_active.max(audio.shared().active.load(Ordering::Relaxed));
    }
    let played = audio.shared().played.load(Ordering::Relaxed) - played0;
    let secs = frames as f32 / 60.0;
    println!(
        "{} live projectiles, {events} visual events in {secs} s -> {played} voices started ({:.0}/s), max {max_active} at once, peak {peak:.3}",
        w.projectiles.len(),
        played as f32 / secs
    );
    println!("{}", audio.line());
    assert!(w.projectiles.len() > 10_000, "the stress scene is busy");
    assert!(events > 100_000, "plenty of events ({events})");
    assert!(max_active as usize <= MAX_VOICES);
    // Every sound's rate gate bounds the voices per second regardless of event count.
    assert!((played as f32 / secs) < 400.0, "{played} voices in {secs} s");
    assert!(peak <= 1.0 && buf.iter().all(|s| s.is_finite()));
    assert!(peak > 0.05, "it is audible");
    assert_eq!(ALLOCS.load(Ordering::Relaxed), 0, "audio consume/update/render allocated");
}

#[test]
fn replayed_events_are_not_played_twice_and_stale_ones_are_dropped() {
    let mut w = World::new(SimConfig { seed: 3, ..Default::default() });
    let mut bots = [Bot::new(1), Bot::new(2)];
    let mut audio = Audio::offline(RATE);
    let mut buf = vec![0.0f32; 1600];
    let mut log = Vec::new();
    for _ in 0..1200 {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        log.extend_from_slice(w.visuals.as_slice());
        audio.consume(w.visuals.as_slice(), w.tick);
        w.visuals.clear();
        audio.update(1.0 / 120.0);
        audio.render_offline(&mut buf);
    }
    assert!(log.len() > 50, "the duel produced events");
    let sent = audio.stats.sent;
    // A rollback re-simulates the last 8 ticks: their events come again with the same ids.
    let recent: Vec<_> = log.iter().copied().filter(|e| (e.id >> 24) + 8 >= w.tick).collect();
    audio.consume(&recent, w.tick);
    audio.update(1.0);
    assert_eq!(audio.stats.sent, sent, "re-simulated events must not replay");
    assert_eq!(audio.stats.deduped, recent.len() as u64);
    // Events from long ago (a deep correction) are dropped, not played late.
    let old: Vec<_> = log.iter().copied().filter(|e| (e.id >> 24) + STALE_TICKS + 1 < w.tick).take(20).collect();
    let stale = audio.stats.stale;
    audio.consume(&old, w.tick);
    assert_eq!(audio.stats.stale, stale + old.len() as u64);
}
