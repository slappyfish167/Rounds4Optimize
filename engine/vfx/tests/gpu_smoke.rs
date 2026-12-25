//! Headless GPU smoke test: runs the real compute pipelines on whatever
//! adapter is available (llvmpipe / lavapipe in CI) and checks the particle
//! pool invariants through the `debug-readback` counters.
//!
//! If no adapter exists the tests skip (print and return), so they never make
//! a GPU-less machine fail.

use glam::Vec2;
use ss_sim::events::{VisualEvent, VisualKind};
use ss_vfx::{FrameParams, Quality, Vfx, VfxGpu};

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .ok()
}

struct Rig {
    dev: wgpu::Device,
    queue: wgpu::Queue,
    vfx: Vfx,
    gpu: VfxGpu,
    frames: u32,
}

impl Rig {
    fn new(q: Quality) -> Option<Rig> {
        let (dev, queue) = device()?;
        let vfx = Vfx::new(q);
        let gpu = VfxGpu::new(
            &dev,
            &queue,
            wgpu::TextureFormat::Rgba16Float,
            Vec2::new(40.0, 22.5),
            &[[[10.0, 5.0, 20.0, 6.0], [1.0, 0.0, 0.0, 0.0]]],
            640,
            360,
            vfx.params.particle_capacity,
            &vfx.emitter_table(),
        );
        Some(Rig { dev, queue, vfx, gpu, frames: 0 })
    }

    /// One frame: upload + compute (+ decal/light/shock lists), no scene pass.
    fn frame(&mut self, dt: f32) {
        let fp = FrameParams { view: [0.05, 0.09, -1.0, -1.0], width: 640.0, height: 360.0, ppm: 16.0, time: 0.0, dt, density: 1.0 };
        let mut enc = self.dev.create_command_encoder(&Default::default());
        self.gpu.prepare(&self.dev, &self.queue, &mut enc, &mut self.vfx, &fp);
        self.gpu.encode_distortion(&mut enc);
        self.queue.submit([enc.finish()]);
        self.frames += 1;
    }

    /// `(free, alive in the list written by the last frame)`.
    fn counters(&self) -> (u32, u32) {
        let c = self.gpu.debug_counters(&self.dev, &self.queue);
        // Frame k (1-based) ran with parity (k-1)%2 and wrote list 1+(1-parity).
        let out = if self.frames % 2 == 1 { c[2] } else { c[1] };
        (c[0], out)
    }
}

fn ev(id: u64, kind: VisualKind, mag: f32) -> VisualEvent {
    VisualEvent { kind, owner: 1, pos: Vec2::new(15.0, 8.0), dir: Vec2::X, magnitude: mag, id, effect: 0 }
}

#[test]
fn burst_spawns_ages_and_recycles_every_slot() {
    let Some(mut rig) = Rig::new(Quality::Low) else {
        eprintln!("no GPU adapter: skipping");
        return;
    };
    let cap = rig.vfx.params.particle_capacity;
    rig.vfx.consume(&[ev(1, VisualKind::Kill, 34.0), ev(2, VisualKind::Hit, 34.0), ev(3, VisualKind::Muzzle, 1.0)]);
    let n = rig.vfx.spawn_total();
    assert!(n > 100, "expected a real burst, got {n}");
    rig.frame(1.0 / 60.0);
    let (free, alive) = rig.counters();
    assert_eq!(alive, n, "every requested particle must be alive after the spawn frame");
    assert_eq!(free + alive, cap, "pool invariant: free + alive == capacity");

    // Age everything out (longest emitter life ~1.4 s at Low); invariant holds every frame.
    for _ in 0..40 {
        rig.frame(0.05);
        let (free, alive) = rig.counters();
        assert_eq!(free + alive, cap, "slot leaked or duplicated at frame {}", rig.frames);
        assert!(alive <= n);
    }
    let (free, alive) = rig.counters();
    assert_eq!(alive, 0, "all particles must have expired");
    assert_eq!(free, cap, "all slots must be back on the free list");
}

#[test]
fn pool_exhaustion_drops_silently_and_recovers() {
    let Some(mut rig) = Rig::new(Quality::Low) else {
        eprintln!("no GPU adapter: skipping");
        return;
    };
    let cap = rig.vfx.params.particle_capacity;
    // Ask for far more soak particles than the pool holds.
    rig.vfx.set_soak(Some(cap * 20));
    rig.vfx.update(0.1, 0.0);
    assert!(rig.vfx.spawn_total() > cap * 2, "test must over-subscribe the pool ({})", rig.vfx.spawn_total());
    rig.frame(0.1);
    let (free, alive) = rig.counters();
    assert_eq!(alive, cap, "pool is full");
    assert_eq!(free, 0, "no free slots left, and the counter must not have wrapped");

    // Stop spawning; soak particles live 6-10 s. The GPU clamps dt to 50 ms, so 240 frames = 12 s.
    rig.vfx.set_soak(None);
    for _ in 0..240 {
        rig.frame(0.1);
        let (free, alive) = rig.counters();
        assert_eq!(free + alive, cap);
    }
    let (free, alive) = rig.counters();
    assert_eq!((free, alive), (cap, 0));
}

#[test]
fn capacity_change_reallocates_a_clean_pool() {
    let Some(mut rig) = Rig::new(Quality::Low) else {
        eprintln!("no GPU adapter: skipping");
        return;
    };
    rig.vfx.consume(&[ev(1, VisualKind::Kill, 34.0)]);
    rig.frame(1.0 / 60.0);
    rig.vfx.set_quality(Quality::Medium);
    rig.frames = 0;
    rig.frame(1.0 / 60.0);
    assert_eq!(rig.gpu.capacity(), Quality::Medium.params().particle_capacity);
    let (free, alive) = rig.counters();
    assert_eq!((free, alive), (rig.gpu.capacity(), 0));
}

#[test]
fn decals_lights_and_shockwaves_record_without_validation_errors() {
    let Some(mut rig) = Rig::new(Quality::High) else {
        eprintln!("no GPU adapter: skipping");
        return;
    };
    let scope = rig.dev.push_error_scope(wgpu::ErrorFilter::Validation);
    rig.vfx.consume(&[ev(1, VisualKind::Kill, 68.0), ev(2, VisualKind::Impact, 0.1), ev(3, VisualKind::Block, 34.0)]);
    rig.vfx.on_new_round(); // clear + stamp in one pass
    rig.vfx.consume(&[ev(4, VisualKind::Hit, 34.0)]);
    rig.frame(1.0 / 60.0);
    rig.frame(1.0 / 60.0);
    let err = pollster::block_on(scope.pop());
    assert!(err.is_none(), "validation error: {err:?}");
}
