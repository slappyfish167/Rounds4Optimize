//! CPU-side cost of the VFX system (no GPU involved).
//!
//!   cargo run --release -p ss_vfx --example cpu_cost
//!
//! Reports ns/event for `Vfx::consume` and the per-frame CPU time for a few
//! load levels (events per frame) on each quality preset.

use std::time::Instant;

use glam::Vec2;
use ss_sim::events::{VisualEvent, VisualKind};
use ss_vfx::{Quality, Vfx};

fn batch(base: u64, n: usize, out: &mut Vec<VisualEvent>) {
    out.clear();
    for i in 0..n as u64 {
        // Realistic mix: mostly wall impacts, some hits/blocks/muzzles, rare kills.
        let kind = match i % 40 {
            0 => VisualKind::Kill,
            1..=3 => VisualKind::Hit,
            4..=5 => VisualKind::Block,
            6..=9 => VisualKind::Muzzle,
            10..=11 => VisualKind::Fizzle,
            _ => VisualKind::Impact,
        };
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

fn main() {
    println!(
        "{:<8} {:>10} {:>12} {:>12} {:>10} {:>10} {:>9} {:>9}",
        "quality", "events/frm", "frame us", "ns/event", "requests", "particles", "handled", "dropped"
    );
    for q in Quality::ALL {
        for n in [100usize, 1_000, 10_000, 100_000] {
            let mut vfx = Vfx::new(q);
            let mut events = Vec::with_capacity(n);
            let frames = (2_000_000 / n).clamp(20, 2000);
            let mut total = 0.0f64;
            let (mut req, mut parts, mut handled, mut dropped) = (0, 0, 0, 0);
            for f in 0..frames + 5 {
                batch(f as u64, n, &mut events);
                let t = Instant::now();
                vfx.consume(&events);
                vfx.update(1.0 / 60.0, 5.0);
                let _ = vfx.light_instances().len();
                let _ = vfx.shock_instances().len();
                req = vfx.requests().len();
                parts = vfx.spawn_total();
                vfx.end_frame();
                handled = vfx.stats.events_in;
                dropped = vfx.stats.events_dropped;
                if f >= 5 {
                    total += t.elapsed().as_secs_f64();
                }
                vfx.juice.reset();
            }
            let per_frame = total / frames as f64;
            println!(
                "{:<8} {:>10} {:>12.1} {:>12.1} {:>10} {:>10} {:>9} {:>9}",
                q.name(),
                n,
                per_frame * 1e6,
                per_frame * 1e9 / n as f64,
                req,
                parts,
                handled,
                dropped
            );
        }
    }
}
