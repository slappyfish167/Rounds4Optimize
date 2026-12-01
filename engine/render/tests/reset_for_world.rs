//! `Renderer::reset_for_world` (reuse compiled pipelines for a new match) must draw
//! exactly what a freshly built renderer draws. Runs on whatever adapter exists
//! (lavapipe / llvmpipe in CI) and skips when there is none.

use ss_render::Gpu;
use ss_render::capture::Capture;
use ss_render::renderer::Renderer;
use ss_render::visuals::Visuals;
use ss_sim::bot::Bot;
use ss_sim::map::builtin_maps;
use ss_sim::{PlayerInput, SimConfig, World};
use ss_vfx::Quality;

const W: u32 = 480;
const H: u32 = 270;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn world(players: u8, seed: u64, map: Option<&str>) -> World {
    let map = map.and_then(|n| builtin_maps().into_iter().find(|m| m.name == n)).unwrap_or_else(ss_sim::map::Map::foundry);
    World::new(SimConfig { seed, players, map, ..Default::default() })
}

/// Play `ticks` bot ticks, feeding visuals and VFX as the game does, rendering every
/// 4th tick; returns the last frame's pixels.
fn play(gpu: &Gpu, r: &mut Renderer, w: &mut World, ticks: usize) -> Vec<u8> {
    let cap = Capture::new(gpu, W, H, FORMAT);
    let mut vis = Visuals::new();
    let n = w.players.len();
    let mut bots: Vec<Bot> = (0..n as u64).map(|i| Bot::new(i + 1)).collect();
    let mut inputs = vec![PlayerInput::default(); n];
    for t in 0..ticks {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(w, i);
        }
        w.step(&inputs);
        r.vfx.consume(w.visuals.as_slice());
        vis.consume(w.visuals.as_slice());
        w.visuals.clear();
        vis.update(ss_core::time::DT, w);
        r.vfx.update(ss_core::time::DT, 0.0);
        if t % 4 == 3 || t + 1 == ticks {
            r.refresh_palette(&gpu.queue, w);
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            r.render(&gpu.device, &gpu.queue, &mut enc, &cap.view, w, &vis, 1.0);
            cap.copy(&mut enc);
            gpu.queue.submit([enc.finish()]);
            r.vfx.end_frame();
        }
    }
    cap.read_rgba(gpu)
}

#[test]
fn reset_renderer_draws_like_a_fresh_one() {
    let Ok(gpu) = pollster::block_on(Gpu::new(Gpu::instance(None), None)) else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    // Fresh renderer for the second match.
    let mut wb = world(4, 77, Some("Box Fort"));
    let mut fresh = Renderer::new_with_quality(&gpu.device, &gpu.queue, FORMAT, W, H, &wb, Quality::Medium);
    let want = play(&gpu, &mut fresh, &mut wb, 360);

    // A renderer that already played a different match (other map, player count and
    // quality), then reset for the second one.
    let mut wa = world(2, 5, None);
    let mut reused = Renderer::new_with_quality(&gpu.device, &gpu.queue, FORMAT, 320, 200, &wa, Quality::High);
    play(&gpu, &mut reused, &mut wa, 240);
    let mut wb = world(4, 77, Some("Box Fort"));
    reused.reset_for_world(&gpu.device, &gpu.queue, &wb, W, H, Quality::Medium);
    let got = play(&gpu, &mut reused, &mut wb, 360);

    assert_eq!(want.len(), got.len());
    let differing = want.iter().zip(&got).filter(|(a, b)| a != b).count();
    assert!(want.iter().any(|&b| b > 16), "the frame should not be blank");
    assert_eq!(differing, 0, "{differing} bytes differ between a fresh and a reset renderer");
}
