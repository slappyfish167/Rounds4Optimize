//! Match-start renderer cost: building a `Renderer` from scratch vs resetting one
//! for the new world (what the game does between matches).
//!   cargo run --release -p ss_render --example renderer_init
use std::time::Instant;

use ss_render::Gpu;
use ss_render::renderer::Renderer;
use ss_sim::{SimConfig, World};
use ss_vfx::Quality;

fn main() {
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(None), None)).expect("gpu");
    println!("adapter: {}", gpu.adapter_name());
    let world = World::new(SimConfig::default());
    let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
    let wait = || {
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).ok();
    };
    let mut r = Renderer::new_with_quality(&gpu.device, &gpu.queue, fmt, 1920, 1080, &world, Quality::High);
    wait();
    for k in 0..4 {
        let t0 = Instant::now();
        let fresh = Renderer::new_with_quality(&gpu.device, &gpu.queue, fmt, 1920, 1080, &world, Quality::High);
        wait();
        let new_ms = t0.elapsed().as_secs_f64() * 1e3;
        drop(fresh);
        let t0 = Instant::now();
        r.reset_for_world(&gpu.device, &gpu.queue, &world, 1920, 1080, Quality::High);
        wait();
        println!("run {k}: new {new_ms:6.1} ms   reset_for_world {:6.1} ms", t0.elapsed().as_secs_f64() * 1e3);
    }
}
