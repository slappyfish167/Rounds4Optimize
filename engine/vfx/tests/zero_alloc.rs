//! The VFX CPU hot path (event consume, per-frame update, list building,
//! end-of-frame reset) must not allocate once warm. A counting global
//! allocator wraps the system allocator and we assert zero allocations.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use glam::Vec2;
use ss_sim::events::{VisualEvent, VisualKind};
use ss_vfx::{Quality, Vfx};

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

const KINDS: [VisualKind; 8] = [
    VisualKind::Muzzle,
    VisualKind::Impact,
    VisualKind::Hit,
    VisualKind::Block,
    VisualKind::Kill,
    VisualKind::Land,
    VisualKind::Jump,
    VisualKind::Fizzle,
];

fn batch(base: u64, n: usize, out: &mut Vec<VisualEvent>) {
    out.clear();
    for i in 0..n as u64 {
        // Mostly wall impacts with a sprinkling of everything else.
        let kind = if i % 7 == 0 { KINDS[(i / 7 % 8) as usize] } else { VisualKind::Impact };
        out.push(VisualEvent {
            kind,
            owner: (i & 3) as u8,
            pos: Vec2::new((i % 40) as f32, (i % 22) as f32),
            dir: Vec2::new(1.0, (i % 3) as f32 - 1.0),
            magnitude: 10.0 + (i % 50) as f32,
            id: (base << 24) ^ i,
            effect: 0,
        });
    }
}

#[test]
fn steady_state_vfx_frame_does_not_allocate() {
    let mut vfx = Vfx::new(Quality::Insane);
    let mut events = Vec::with_capacity(4096);
    // Warm up every list to its working size.
    for f in 0..200u64 {
        batch(f, 3000, &mut events);
        vfx.consume(&events);
        vfx.update(1.0 / 60.0, 5.0);
        let _ = vfx.light_instances().len();
        let _ = vfx.shock_instances().len();
        vfx.end_frame();
        vfx.juice.reset();
    }
    ALLOCS.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    for f in 1000..1400u64 {
        batch(f, 3000, &mut events);
        // `batch` only writes into a pre-sized Vec; the VFX calls are what we measure.
        COUNTING.store(true, Ordering::SeqCst);
        vfx.consume(&events);
        vfx.update(1.0 / 60.0, 5.0);
        let _ = vfx.light_instances().len();
        let _ = vfx.shock_instances().len();
        let _ = vfx.requests().len() + vfx.decal_stamps().len();
        vfx.end_frame();
    }
    COUNTING.store(false, Ordering::SeqCst);
    assert_eq!(ALLOCS.load(Ordering::SeqCst), 0, "VFX hot path allocated");
}
