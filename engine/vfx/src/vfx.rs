//! CPU side of the VFX system: turns the sim's one-way [`VisualEvent`]s into
//! compact GPU spawn requests, decal stamps, lights, shockwaves and juice.
//!
//! Hard rules:
//! * Strictly cosmetic. Nothing here reads or writes sim state; the only
//!   input from the sim is the `VisualEvent` slice.
//! * Bounded. Every list has a fixed capacity allocated once; under overload
//!   events are dropped (low-priority first), never queued without limit.
//! * No per-frame allocation: all `Vec`s are pre-sized and only `push`ed
//!   within capacity.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use ss_sim::MAX_PLAYERS;
use ss_sim::events::{VisualEvent, VisualKind};

use crate::budget::VfxBudget;
use crate::dedupe::EventDedupe;
use crate::effects::{
    DecalKind, DirMode, EffectDef, EmitterDef, MAX_EMITTERS, Priority, default_effects, default_emitters, em, spawn_effect,
};
use crate::juice::{CameraFx, Juice};
use crate::quality::{MAX_DECALS, MAX_LIGHTS, MAX_SHOCKWAVES, Quality, QualityParams, Reduced, Sliders};

/// One burst request, uploaded to the GPU (48 bytes). The GPU expands it into
/// `count` particles; only this compact record crosses the bus.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct SpawnRequest {
    pub pos: [f32; 2],
    pub dir: [f32; 2],
    /// Index of this request's first particle in the frame's spawn range.
    pub first: u32,
    pub count: u32,
    /// emitter index (bits 0..8) | owner colour slot (bits 8..16)
    pub emit: u32,
    pub seed: u32,
    pub speed_mul: f32,
    pub size_mul: f32,
    pub life_mul: f32,
    pub _pad: f32,
}

/// Decal stamp (48 bytes): `a` = (x, y, radius, rotation), `b` = (rgb, alpha),
/// `c` = (kind, seed, 0, 0).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct DecalStamp {
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 4],
}

/// Light instance (32 bytes): `a` = (x, y, radius, intensity), `b` = (rgb, t).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct LightInst {
    pub a: [f32; 4],
    pub b: [f32; 4],
}

/// Shockwave instance (32 bytes): `a` = (x, y, radius, strength), `b` = (t, 0, 0, 0).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct ShockInst {
    pub a: [f32; 4],
    pub b: [f32; 4],
}

#[derive(Clone, Copy)]
struct Timed<T> {
    inst: T,
    age: f32,
    life: f32,
}

/// Per-frame counters for the overlay.
#[derive(Clone, Copy, Debug, Default)]
pub struct VfxStats {
    pub events_in: u32,
    pub events_dropped: u32,
    pub requests: u32,
    pub particles_requested: u32,
    pub decals: u32,
    pub lights: u32,
    pub shocks: u32,
    pub deduped: u64,
}

/// Slider identifiers for the runtime toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderKind {
    Particles,
    Decals,
    Lights,
    Distortion,
    Shake,
}

/// Colour slots: one per player, then [`NEUTRAL_SLOT`]. Matches `owners` in `vfx_common.wgsl`.
pub const OWNER_SLOTS: usize = MAX_PLAYERS + 1;
/// Grey slot for dust and owners that are not players.
pub const NEUTRAL_SLOT: usize = MAX_PLAYERS;
const NEUTRAL_COLOR: [f32; 3] = [0.6, 0.62, 0.7];

const EST_BINS: usize = 512;
const EST_BIN_S: f32 = 1.0 / 32.0;

/// CPU model of the live particle count. The GPU never reports it back (no
/// readback), so each burst schedules its own expiry; the sum is an estimate.
struct LiveEstimator {
    expire: [u32; EST_BINS],
    cursor: usize,
    acc: f32,
    live: u32,
}

impl LiveEstimator {
    fn new() -> Self {
        Self { expire: [0; EST_BINS], cursor: 0, acc: 0.0, live: 0 }
    }

    fn add(&mut self, count: u32, avg_life: f32) {
        let bins = ((avg_life / EST_BIN_S).ceil() as usize).clamp(1, EST_BINS - 1);
        self.expire[(self.cursor + bins) % EST_BINS] += count;
        self.live = self.live.saturating_add(count);
    }

    fn advance(&mut self, dt: f32) {
        self.acc += dt;
        while self.acc >= EST_BIN_S {
            self.acc -= EST_BIN_S;
            self.cursor = (self.cursor + 1) % EST_BINS;
            self.live = self.live.saturating_sub(self.expire[self.cursor]);
            self.expire[self.cursor] = 0;
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }
}

pub struct Vfx {
    pub quality: Quality,
    pub params: QualityParams,
    pub sliders: Sliders,
    pub budget: VfxBudget,
    pub juice: Juice,
    pub dedupe: EventDedupe,
    pub stats: VfxStats,
    reduced: bool,
    comfort: Reduced,
    emitters: Vec<EmitterDef>,
    effects: Vec<EffectDef>,
    spawn_fx: EffectDef,
    /// Named (mod) effects for `VisualKind::Custom`: (name hash, name, def).
    custom: Vec<(u32, String, EffectDef)>,
    /// Custom events whose effect name is unknown (counted, never fatal).
    pub unknown_custom: u64,
    owner_colors: [[f32; 3]; OWNER_SLOTS],
    requests: Vec<SpawnRequest>,
    spawn_total: u32,
    decals: Vec<DecalStamp>,
    lights: Vec<Timed<LightInst>>,
    shocks: Vec<Timed<ShockInst>>,
    light_scratch: Vec<LightInst>,
    shock_scratch: Vec<ShockInst>,
    density: f32,
    dt: f32,
    arena: Vec2,
    rng: u32,
    // Low-priority sampling.
    low_seen: u32,
    low_ema: f32,
    low_stride: u32,
    low_counter: u32,
    // Frame accounting.
    frame_events: u32,
    frame_dropped: u32,
    capacity_dirty: bool,
    clear_decals: bool,
    est: LiveEstimator,
    /// Soak test: target live particle count (`--particles N`).
    soak: Option<u32>,
    soak_carry: f32,
}

#[inline]
fn norm_or(v: Vec2, fallback: Vec2) -> Vec2 {
    let l2 = v.length_squared();
    if l2 > 1e-10 { v * l2.sqrt().recip() } else { fallback }
}

impl Vfx {
    pub fn new(quality: Quality) -> Self {
        let params = quality.params();
        let mut owner_colors = [[0.8, 0.8, 0.85]; OWNER_SLOTS];
        owner_colors[NEUTRAL_SLOT] = NEUTRAL_COLOR;
        Self {
            quality,
            params,
            sliders: Sliders::default(),
            budget: VfxBudget::new(params.frame_target_ms),
            juice: Juice::new(),
            dedupe: EventDedupe::new(4096),
            stats: VfxStats::default(),
            reduced: false,
            comfort: Reduced::OFF,
            emitters: default_emitters(),
            effects: default_effects(),
            spawn_fx: spawn_effect(),
            custom: Vec::new(),
            unknown_custom: 0,
            owner_colors,
            requests: Vec::with_capacity(4096 + 64),
            spawn_total: 0,
            decals: Vec::with_capacity(MAX_DECALS),
            lights: Vec::with_capacity(MAX_LIGHTS),
            shocks: Vec::with_capacity(MAX_SHOCKWAVES),
            light_scratch: Vec::with_capacity(MAX_LIGHTS),
            shock_scratch: Vec::with_capacity(MAX_SHOCKWAVES),
            density: 1.0,
            dt: 0.0,
            arena: Vec2::new(40.0, 22.5),
            rng: 0xC0FF_EE11,
            low_seen: 0,
            low_ema: 0.0,
            low_stride: 1,
            low_counter: 0,
            frame_events: 0,
            frame_dropped: 0,
            capacity_dirty: false,
            clear_decals: false,
            est: LiveEstimator::new(),
            soak: None,
            soak_carry: 0.0,
        }
    }

    // ------------------------------------------------------------ configuration

    /// Owner colours (linear RGB) for the player slots `0..MAX_PLAYERS`. Slot
    /// [`NEUTRAL_SLOT`] (dust, non-player owners) stays grey.
    pub fn set_owner_colors(&mut self, colors: &[[f32; 3]]) {
        for (i, c) in colors.iter().take(MAX_PLAYERS).enumerate() {
            self.owner_colors[i] = *c;
        }
        self.owner_colors[NEUTRAL_SLOT] = NEUTRAL_COLOR;
    }

    pub fn owner_colors(&self) -> &[[f32; 3]; OWNER_SLOTS] {
        &self.owner_colors
    }

    pub fn set_arena(&mut self, size: Vec2) {
        self.arena = size;
    }

    pub fn emitters(&self) -> &[EmitterDef] {
        &self.emitters
    }

    /// Replace the emitter/effect tables (M5 loads these from RON).
    pub fn set_tables(&mut self, emitters: Vec<EmitterDef>, effects: Vec<EffectDef>) {
        assert!(emitters.len() <= MAX_EMITTERS);
        assert_eq!(effects.len(), VisualKind::Rewind as usize + 1);
        self.emitters = emitters;
        self.effects = effects;
    }

    pub fn set_quality(&mut self, q: Quality) {
        if q == self.quality {
            return;
        }
        let old_cap = self.params.particle_capacity;
        self.quality = q;
        self.params = q.params();
        self.budget.set_target(self.params.frame_target_ms);
        self.budget.reset();
        if self.params.particle_capacity != old_cap {
            self.capacity_dirty = true;
            self.est.reset();
        }
        self.lights.truncate(self.params.max_lights as usize);
        self.shocks.truncate(self.params.max_shockwaves as usize);
    }

    pub fn cycle_quality(&mut self) -> Quality {
        let q = self.quality.next();
        self.set_quality(q);
        q
    }

    /// Accessibility mode: gentler shake, flashes, distortion and lights; no hit-stop.
    pub fn set_reduced(&mut self, on: bool) {
        self.reduced = on;
        let r = if on { Reduced::ON } else { Reduced::OFF };
        self.comfort = r;
        self.apply_juice_scales(r);
    }

    pub fn reduced(&self) -> bool {
        self.reduced
    }

    /// Accessibility sliders (0..1 each): `shake` scales screen shake and camera
    /// punch (hit-stop is off below 0.5); `flash` scales chromatic pulses,
    /// distortion and light flashes. (1, 1) is the full effect; `set_reduced(true)`
    /// is a preset of these.
    pub fn set_comfort(&mut self, shake: f32, flash: f32) {
        let (s, f) = (shake.clamp(0.0, 1.0), flash.clamp(0.0, 1.0));
        self.comfort = Reduced { shake: s, punch: s, pulse: f, distortion: 0.15 + 0.85 * f, lights: 0.3 + 0.7 * f, hitstop: s >= 0.5 };
        self.reduced = s < 1.0 || f < 1.0;
        let r = self.comfort;
        self.apply_juice_scales(r);
    }

    pub fn comfort(&self) -> Reduced {
        self.comfort
    }

    fn reduced_params(&self) -> Reduced {
        self.comfort
    }

    fn apply_juice_scales(&mut self, r: Reduced) {
        self.juice.shake_scale = r.shake * self.sliders.shake;
        self.juice.punch_scale = r.punch * self.sliders.shake.min(1.0);
        self.juice.pulse_scale = r.pulse;
        self.juice.hitstop_enabled = r.hitstop;
    }

    /// Toggle an effect category between full strength and off.
    pub fn toggle(&mut self, k: SliderKind) -> f32 {
        let s = &mut self.sliders;
        let slot = match k {
            SliderKind::Particles => &mut s.particles,
            SliderKind::Decals => &mut s.decals,
            SliderKind::Lights => &mut s.lights,
            SliderKind::Distortion => &mut s.distortion,
            SliderKind::Shake => &mut s.shake,
        };
        *slot = if *slot > 0.0 { 0.0 } else { 1.0 };
        let v = *slot;
        let r = self.reduced_params();
        self.apply_juice_scales(r);
        v
    }

    /// Screen density factor in (0, 1] (the renderer's `Renderer::density`).
    pub fn set_density(&mut self, d: f32) {
        self.density = d.clamp(0.05, 1.0);
    }

    /// Real seconds the particle compute should advance this frame.
    pub fn dt(&self) -> f32 {
        self.dt
    }

    pub fn density(&self) -> f32 {
        self.density
    }

    /// Particle soak test: keep ~`n` long-lived particles alive (None = off).
    pub fn set_soak(&mut self, n: Option<u32>) {
        self.soak = n;
    }

    pub fn soak(&self) -> Option<u32> {
        self.soak
    }

    pub fn take_capacity_dirty(&mut self) -> bool {
        std::mem::take(&mut self.capacity_dirty)
    }

    pub fn take_clear_decals(&mut self) -> bool {
        std::mem::take(&mut self.clear_decals)
    }

    /// New round: wipe the decal accumulation texture.
    pub fn on_new_round(&mut self) {
        self.clear_decals = true;
        self.decals.clear();
    }

    /// A player popped into the arena (round start or respawn). Render-side
    /// only: the sim has no spawn event, so there is nothing to dedupe.
    pub fn on_spawn(&mut self, pos: Vec2, owner: u8) {
        let fx = std::mem::replace(&mut self.spawn_fx, EffectDef::empty());
        let ev = VisualEvent { kind: VisualKind::Deploy, owner, pos, dir: Vec2::Y, magnitude: 1.0, id: 0, effect: 0 };
        self.handle(&fx, &ev);
        self.spawn_fx = fx;
    }

    /// Round just ended: gentle camera punch toward the winner/arena.
    pub fn on_round_end(&mut self, focus: Vec2) {
        self.juice.punch(0.7, focus);
        self.juice.add_pulse_capped(0.5, 0.8);
    }

    // ------------------------------------------------------------ queries for the renderer

    pub fn requests(&self) -> &[SpawnRequest] {
        &self.requests
    }

    pub fn spawn_total(&self) -> u32 {
        self.spawn_total
    }

    pub fn decal_stamps(&self) -> &[DecalStamp] {
        &self.decals
    }

    pub fn camera_fx(&self, centre: Vec2) -> CameraFx {
        self.juice.camera(centre)
    }

    pub fn hitstop_active(&self) -> bool {
        self.juice.hitstop_active()
    }

    /// Estimated live particles (CPU model, not a GPU readback).
    pub fn live_estimate(&self) -> u32 {
        self.est.live.min(self.params.particle_capacity)
    }

    /// Lights as GPU instances (progress `t` filled in). Returns a slice of a
    /// reusable scratch buffer.
    pub fn light_instances(&mut self) -> &[LightInst] {
        self.light_scratch.clear();
        for l in &self.lights {
            let mut i = l.inst;
            i.b[3] = (l.age / l.life).clamp(0.0, 1.0);
            self.light_scratch.push(i);
        }
        &self.light_scratch
    }

    pub fn shock_instances(&mut self) -> &[ShockInst] {
        self.shock_scratch.clear();
        for s in &self.shocks {
            let mut i = s.inst;
            i.b[0] = (s.age / s.life).clamp(0.0, 1.0);
            self.shock_scratch.push(i);
        }
        &self.shock_scratch
    }

    /// Emitter table packed for the GPU (padded to `MAX_EMITTERS`).
    pub fn emitter_table(&self) -> Vec<crate::effects::EmitterGpu> {
        let mut t: Vec<_> = self.emitters.iter().map(|e| e.pack()).collect();
        t.resize(MAX_EMITTERS, bytemuck::Zeroable::zeroed());
        t
    }

    // ------------------------------------------------------------ per-frame flow

    #[inline]
    fn rand(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / 16_777_216.0
    }

    #[inline]
    fn rand_u32(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }

    /// Per-frame advance. `dt` is real seconds; `sample_ms` is the cost the
    /// budget scaler should track (GPU time if timestamps exist, else CPU
    /// frame time). While hit-stop freezes rendering, time and the scaler pause.
    pub fn update(&mut self, dt: f32, sample_ms: f32) {
        let dt = dt.clamp(0.0, 0.1);
        let was_frozen = self.juice.hitstop_active();
        self.juice.update(dt);
        if was_frozen {
            return;
        }
        self.dt = dt;
        self.budget.update(sample_ms, dt);
        self.est.advance(dt);
        for l in &mut self.lights {
            l.age += dt;
        }
        self.lights.retain(|l| l.age < l.life);
        for s in &mut self.shocks {
            s.age += dt;
        }
        self.shocks.retain(|s| s.age < s.life);
        if self.soak.is_some() {
            self.emit_soak(dt);
        }
    }

    /// Called by the GPU side once it consumed the frame's requests and stamps.
    pub fn end_frame(&mut self) {
        self.stats = VfxStats {
            events_in: self.frame_events,
            events_dropped: self.frame_dropped,
            requests: self.requests.len() as u32,
            particles_requested: self.spawn_total,
            decals: self.decals.len() as u32,
            lights: self.lights.len() as u32,
            shocks: self.shocks.len() as u32,
            deduped: self.dedupe.rejected,
        };
        // Adapt the wall-impact sampling stride to last frame's pressure.
        self.low_ema = self.low_ema * 0.5 + self.low_seen as f32 * 0.5;
        let allowed = self.params.impact_budget as f32 * self.budget.spawn_factor() * (0.25 + 0.75 * self.density);
        let want = self.low_ema / allowed.max(1.0);
        self.low_stride = (want.ceil() as u32).clamp(1, 4096);
        self.low_seen = 0;
        self.low_counter = 0;
        self.frame_events = 0;
        self.frame_dropped = 0;
        self.requests.clear();
        self.decals.clear();
        self.spawn_total = 0;
    }

    /// Drop everything pending without a GPU (headless pre-roll).
    pub fn discard_pending(&mut self) {
        self.end_frame();
    }

    // ------------------------------------------------------------ events

    /// Consume a slice of sim visual events (one tick or many).
    pub fn consume(&mut self, events: &[VisualEvent]) {
        ss_core::zone!("vfx: consume");
        let effects = std::mem::take(&mut self.effects);
        let custom = std::mem::take(&mut self.custom);
        let spawn_budget = (self.params.max_spawn_per_frame as f32 * self.budget.spawn_factor()) as u32;
        for ev in events {
            let fx = if ev.kind == VisualKind::Custom {
                match custom.iter().find(|(h, _, _)| *h == ev.effect) {
                    Some((_, _, d)) => d,
                    None => {
                        self.unknown_custom += 1;
                        continue;
                    }
                }
            } else {
                match effects.get(ev.kind as usize) {
                    Some(d) => d,
                    None => continue,
                }
            };
            // Cheap budget / sampling gate first, so a flood of wall impacts costs a
            // few ns per dropped event instead of a hash insert.
            if !self.admit(fx.priority, spawn_budget) {
                self.frame_dropped += 1;
                continue;
            }
            if !self.dedupe.insert(ev.id) {
                continue;
            }
            self.frame_events += 1;
            self.handle(fx, ev);
        }
        self.effects = effects;
        self.custom = custom;
    }

    /// Reset to the built-in tables and apply VFX RON sources `(label, text)`
    /// (mods, the editor). Returns problems; bad entries are skipped. Call
    /// `emitter_table()` afterwards and upload it to the GPU.
    pub fn load_sources(&mut self, sources: &[(String, String)]) -> Vec<String> {
        let l = crate::vfx_file::apply(default_emitters(), default_effects(), sources);
        self.emitters = l.emitters;
        self.effects = l.effects;
        self.custom = l.custom;
        l.errors
    }

    /// Named custom effects (name, def), for the VFX editor.
    pub fn custom_effects(&self) -> impl Iterator<Item = (&str, &EffectDef)> {
        self.custom.iter().map(|(_, n, d)| (n.as_str(), d))
    }

    pub fn custom_effect_mut(&mut self, name: &str) -> Option<&mut EffectDef> {
        self.custom.iter_mut().find(|(_, n, _)| n == name).map(|(_, _, d)| d)
    }

    /// Built-in effect for a `VisualKind` index (for the VFX editor).
    pub fn builtin_effect(&self, kind: usize) -> Option<&EffectDef> {
        self.effects.get(kind)
    }

    pub fn emitters_mut(&mut self) -> &mut [EmitterDef] {
        &mut self.emitters
    }

    /// Priority gating: low-priority events are stride-sampled, and everything
    /// but `High` stops once the frame's particle budget is spent.
    #[inline]
    fn admit(&mut self, prio: Priority, spawn_budget: u32) -> bool {
        match prio {
            Priority::Low => {
                self.low_seen += 1;
                self.low_counter += 1;
                self.low_counter.is_multiple_of(self.low_stride) && self.spawn_total < spawn_budget
            }
            Priority::Normal => self.spawn_total < spawn_budget,
            // Important events may exceed the budget by 50%.
            Priority::High => self.spawn_total < spawn_budget + spawn_budget / 2,
        }
    }

    fn handle(&mut self, fx: &EffectDef, ev: &VisualEvent) {
        let mag = (ev.magnitude / fx.mag_ref).clamp(fx.mag_clamp[0], fx.mag_clamp[1]);
        let dens = self.density;
        let owner = (ev.owner as usize).min(NEUTRAL_SLOT);
        let slot = match ev.kind {
            VisualKind::Land | VisualKind::Jump => NEUTRAL_SLOT,
            _ => owner,
        };
        let base_dir = norm_or(ev.dir, Vec2::Y);

        // Particle bursts.
        let density_k = 0.45 + 0.55 * dens;
        // Wall impacts / fizzles are the highest-volume events: in dense scenes they fade out almost entirely.
        let low_k = if fx.priority == Priority::Low { dens } else { 1.0 };
        let k = self.params.spawn_mult * self.budget.spawn_factor() * self.sliders.particles * density_k * low_k;
        let life_mul = self.params.lifetime_mult * self.budget.lifetime_factor();
        for r in &fx.emits {
            let want = (r.count + r.per_mag * mag) * k;
            let speed_mul = 1.0 + r.speed_per_mag * (mag - 1.0).max(0.0);
            match r.dir {
                DirMode::Along => self.push_burst(ev.pos, base_dir, want, r.emitter, slot, speed_mul, life_mul),
                DirMode::Against => self.push_burst(ev.pos, -base_dir, want, r.emitter, slot, speed_mul, life_mul),
                DirMode::Up => self.push_burst(ev.pos, Vec2::Y, want, r.emitter, slot, speed_mul, life_mul),
                DirMode::Sides => {
                    let foot = ev.pos;
                    self.push_burst(foot, Vec2::new(-1.0, 0.35).normalize(), want * 0.5, r.emitter, slot, speed_mul, life_mul);
                    self.push_burst(foot, Vec2::new(1.0, 0.35).normalize(), want * 0.5, r.emitter, slot, speed_mul, life_mul);
                }
            }
        }

        // Decals (persistent marks).
        if self.params.decals && self.sliders.decals > 0.0 {
            let max_decals = ((self.params.max_decals_per_frame as f32) * (0.4 + 0.6 * self.budget.scale())) as usize;
            for d in &fx.decals {
                let col = self.owner_colors[slot];
                let r = (d.radius + d.per_mag * mag) * self.sliders.decals.min(1.5);
                let rot = self.rand() * std::f32::consts::TAU;
                let seed = self.rand();
                let (kind, colr) = match d.kind {
                    DecalKind::Ink => (0.0, col),
                    DecalKind::Scorch => (1.0, [0.0, 0.0, 0.0]),
                };
                self.push_decal(ev.pos, r, rot, colr, d.alpha, kind, seed, max_decals);
                for _ in 0..d.satellites {
                    let a = self.rand() * std::f32::consts::TAU;
                    let dist = (0.3 + 0.7 * self.rand()) * d.scatter;
                    let p = ev.pos + Vec2::new(a.cos(), a.sin()) * dist;
                    let sr = r * (0.18 + 0.3 * self.rand());
                    let seed = self.rand();
                    self.push_decal(p, sr, a, colr, d.alpha, kind, seed, max_decals);
                }
            }
        }

        // Light.
        if let Some(l) = fx.light
            && self.sliders.lights > 0.0
        {
            let col = self.owner_colors[slot];
            let w = l.white;
            let c = [col[0] + (1.0 - col[0]) * w, col[1] + (1.0 - col[1]) * w, col[2] + (1.0 - col[2]) * w];
            let red = self.reduced_params().lights;
            let intensity = (l.intensity + l.per_mag * (mag - 1.0).max(0.0)) * self.sliders.lights * red;
            self.push_light(ev.pos, l.radius * (0.8 + 0.2 * mag.min(2.0)), intensity, c, l.life, fx.priority);
        }

        // Shockwave (distortion).
        if let Some(s) = fx.shock
            && self.params.distortion
            && self.sliders.distortion > 0.0
            && mag >= s.min_mag
        {
            let red = self.reduced_params().distortion;
            let strength = (s.strength + s.per_mag * (mag - 1.0).max(0.0)) * self.sliders.distortion * red;
            self.push_shock(ev.pos, s.radius * (0.85 + 0.15 * mag.min(2.0)), strength, s.life);
        }

        // Juice. Fewer, softer effects in dense scenes keeps chaos readable.
        if fx.trauma > 0.0 {
            // Kills always get their full cap; everything else is held back in dense scenes.
            let cap = if fx.hitstop_force { fx.trauma_cap } else { fx.trauma_cap * dens };
            self.juice.add_trauma_capped(fx.trauma * (0.7 + 0.3 * mag.min(2.0)) * dens.max(0.3), cap);
        }
        if fx.hitstop > 0.0 && (fx.hitstop_force || dens > 0.5) {
            self.juice.hit_stop(fx.hitstop * (0.8 + 0.2 * mag.min(2.0)), fx.hitstop_force);
        }
        if fx.punch > 0.0 {
            self.juice.punch(fx.punch * dens, ev.pos);
        }
        if fx.kick != 0.0 {
            self.juice.kick(ev.dir.normalize_or_zero() * fx.kick * dens);
        }
        if fx.pulse > 0.0 {
            self.juice.add_pulse_capped(fx.pulse * dens, if fx.hitstop_force { 1.0 } else { 0.5 * dens });
        }
    }

    /// Stochastic rounding keeps small expected counts unbiased.
    #[inline]
    fn round_count(&mut self, want: f32) -> u32 {
        if want <= 0.0 {
            return 0;
        }
        let f = want.floor();
        (f as u32) + u32::from(self.rand() < want - f)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_burst(&mut self, pos: Vec2, dir: Vec2, want: f32, emitter: u8, slot: usize, speed_mul: f32, life_mul: f32) {
        let mut n = self.round_count(want);
        if n == 0 {
            return;
        }
        let hard_cap = (self.params.max_spawn_per_frame * 2).max(1024);
        if self.requests.len() >= self.params.max_requests_per_frame as usize + 32 || self.spawn_total >= hard_cap {
            self.frame_dropped += 1;
            return;
        }
        n = n.min(hard_cap - self.spawn_total).min(8192);
        let seed = self.rand_u32();
        self.requests.push(SpawnRequest {
            pos: pos.into(),
            dir: dir.into(),
            first: self.spawn_total,
            count: n,
            emit: emitter as u32 | ((slot as u32) << 8),
            seed,
            speed_mul,
            size_mul: 1.0,
            life_mul,
            _pad: 0.0,
        });
        self.spawn_total += n;
        let e = &self.emitters[emitter as usize];
        self.est.add(n, 0.5 * (e.life[0] + e.life[1]) * life_mul);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_decal(&mut self, p: Vec2, radius: f32, rot: f32, col: [f32; 3], alpha: f32, kind: f32, seed: f32, cap: usize) {
        if self.decals.len() >= cap.min(MAX_DECALS) {
            return;
        }
        self.decals.push(DecalStamp { a: [p.x, p.y, radius, rot], b: [col[0], col[1], col[2], alpha], c: [kind, seed, 0.0, 0.0] });
    }

    fn push_light(&mut self, p: Vec2, radius: f32, intensity: f32, col: [f32; 3], life: f32, prio: Priority) {
        let cap = (self.params.max_lights as usize).min(MAX_LIGHTS);
        let inst = LightInst { a: [p.x, p.y, radius, intensity], b: [col[0], col[1], col[2], 0.0] };
        let t = Timed { inst, age: 0.0, life };
        if self.lights.len() < cap {
            self.lights.push(t);
        } else if prio == Priority::High {
            // Replace the light that is closest to expiring.
            if let Some(i) = self
                .lights
                .iter()
                .enumerate()
                .max_by(|a, b| (a.1.age / a.1.life).partial_cmp(&(b.1.age / b.1.life)).unwrap_or(std::cmp::Ordering::Equal))
            {
                let i = i.0;
                self.lights[i] = t;
            }
        }
    }

    fn push_shock(&mut self, p: Vec2, radius: f32, strength: f32, life: f32) {
        let cap = (self.params.max_shockwaves as usize).min(MAX_SHOCKWAVES);
        let t = Timed { inst: ShockInst { a: [p.x, p.y, radius, strength], b: [0.0; 4] }, age: 0.0, life };
        if self.shocks.len() < cap {
            self.shocks.push(t);
        } else if let Some(i) = self
            .shocks
            .iter()
            .enumerate()
            .max_by(|a, b| (a.1.age / a.1.life).partial_cmp(&(b.1.age / b.1.life)).unwrap_or(std::cmp::Ordering::Equal))
        {
            let i = i.0;
            self.shocks[i] = t;
        }
    }

    // ------------------------------------------------------------ soak test

    fn emit_soak(&mut self, dt: f32) {
        let Some(target) = self.soak else { return };
        // Mean lifetime of the soak emitter (seconds); steady state live ~= rate * life.
        let life = {
            let e = &self.emitters[em::SOAK as usize];
            0.5 * (e.life[0] + e.life[1])
        };
        // Steady-state refill rate, plus a fast ramp while the pool is still filling.
        let deficit = target.saturating_sub(self.est.live) as f32;
        self.soak_carry += (target as f32 / life).max(deficit / 0.5) * dt;
        const CHUNK: f32 = 512.0;
        while self.soak_carry >= CHUNK && self.requests.len() < 4096 {
            self.soak_carry -= CHUNK;
            let p = Vec2::new(self.rand() * self.arena.x, self.rand() * self.arena.y);
            let a = self.rand() * std::f32::consts::TAU;
            let seed = self.rand_u32();
            let slot = self.rand_u32() & 3;
            self.requests.push(SpawnRequest {
                pos: p.into(),
                dir: [a.cos(), a.sin()],
                first: self.spawn_total,
                count: CHUNK as u32,
                emit: em::SOAK as u32 | (slot << 8),
                seed,
                speed_mul: 1.0,
                size_mul: 1.0,
                life_mul: 1.0,
                _pad: 0.0,
            });
            self.spawn_total += CHUNK as u32;
            self.est.add(CHUNK as u32, life);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss_sim::events::VisualQueue;

    fn ev(kind: VisualKind, id: u64, mag: f32) -> VisualEvent {
        VisualEvent { kind, owner: 0, pos: Vec2::new(10.0, 5.0), dir: Vec2::X, magnitude: mag, id, effect: 0 }
    }

    #[test]
    fn struct_sizes_match_gpu_layout() {
        assert_eq!(std::mem::size_of::<SpawnRequest>(), 48);
        assert_eq!(std::mem::size_of::<DecalStamp>(), 48);
        assert_eq!(std::mem::size_of::<LightInst>(), 32);
        assert_eq!(std::mem::size_of::<ShockInst>(), 32);
    }

    #[test]
    fn kill_spawns_far_more_than_impact() {
        let mut v = Vfx::new(Quality::High);
        v.consume(&[ev(VisualKind::Impact, 1, 0.1)]);
        let impact = v.spawn_total();
        v.end_frame();
        v.consume(&[ev(VisualKind::Kill, 2, 34.0)]);
        let kill = v.spawn_total();
        assert!(kill > impact * 8, "kill {kill} vs impact {impact}");
    }

    #[test]
    fn overkill_scales_the_explosion() {
        let mut a = Vfx::new(Quality::High);
        a.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
        let small = a.spawn_total();
        let mut b = Vfx::new(Quality::High);
        b.consume(&[ev(VisualKind::Kill, 1, 34.0 * 3.0)]);
        assert!(b.spawn_total() > small + small / 2, "{} vs {small}", b.spawn_total());
    }

    #[test]
    fn duplicate_event_ids_are_skipped() {
        let mut v = Vfx::new(Quality::High);
        let e = ev(VisualKind::Kill, 77, 34.0);
        v.consume(&[e]);
        let n = v.spawn_total();
        v.consume(&[e, e]);
        assert_eq!(v.spawn_total(), n, "rollback re-emission must not double the effect");
        assert_eq!(v.dedupe.rejected, 2);
    }

    #[test]
    fn quality_scales_particle_counts() {
        let count = |q| {
            let mut v = Vfx::new(q);
            v.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
            v.spawn_total()
        };
        assert!(count(Quality::Low) < count(Quality::Medium));
        assert!(count(Quality::Medium) < count(Quality::High));
        assert!(count(Quality::High) < count(Quality::Insane));
    }

    #[test]
    fn budget_scale_reduces_spawn() {
        let mut v = Vfx::new(Quality::High);
        v.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
        let full = v.spawn_total();
        let mut w = Vfx::new(Quality::High);
        w.budget.locked = Some(0.2);
        w.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
        assert!(w.spawn_total() * 3 < full * 2, "{} vs {full}", w.spawn_total());
    }

    #[test]
    fn density_reduces_effects() {
        let mut a = Vfx::new(Quality::High);
        a.consume(&[ev(VisualKind::Hit, 1, 34.0)]);
        let sparse = (a.spawn_total(), a.juice.trauma());
        let mut b = Vfx::new(Quality::High);
        b.set_density(0.12);
        b.consume(&[ev(VisualKind::Hit, 1, 34.0)]);
        assert!(b.spawn_total() < sparse.0);
        assert!(b.juice.trauma() < sparse.1);
        assert!(!b.hitstop_active(), "no hit-stop in dense chaos");
    }

    #[test]
    fn flood_is_bounded() {
        // 200k wall impacts in one frame must not blow any list.
        let mut v = Vfx::new(Quality::Insane);
        let mut q = VisualQueue::with_capacity(200_000);
        for i in 0..200_000u64 {
            q.push(i, VisualKind::Impact, 0, Vec2::new(5.0, 5.0), Vec2::Y, 0.1);
        }
        v.consume(q.as_slice());
        assert!(v.requests().len() <= v.params.max_requests_per_frame as usize + 32);
        assert!(v.spawn_total() <= v.params.max_spawn_per_frame * 2);
        assert!(v.decal_stamps().len() <= v.params.max_decals_per_frame as usize);
        assert!(v.lights.len() <= v.params.max_lights as usize);
        v.end_frame();
        // The next frame adapts its sampling stride to the pressure.
        assert!(v.low_stride > 1, "stride {}", v.low_stride);
    }

    #[test]
    fn hits_cause_hitstop_and_kills_override_cooldown() {
        let mut v = Vfx::new(Quality::High);
        v.consume(&[ev(VisualKind::Hit, 1, 34.0)]);
        assert!(v.hitstop_active());
        while v.hitstop_active() {
            v.update(1.0 / 60.0, 5.0);
        }
        v.consume(&[ev(VisualKind::Hit, 2, 34.0)]);
        assert!(!v.hitstop_active(), "cooldown blocks a second hit-stop");
        v.consume(&[ev(VisualKind::Kill, 3, 34.0)]);
        assert!(v.hitstop_active(), "kills always freeze");
    }

    #[test]
    fn reduced_mode_removes_hitstop_and_softens_shake() {
        let mut a = Vfx::new(Quality::High);
        a.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
        let normal = a.juice.trauma();
        let mut b = Vfx::new(Quality::High);
        b.set_reduced(true);
        b.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
        assert!(b.juice.trauma() < normal * 0.5);
        assert!(!b.hitstop_active());
    }

    #[test]
    fn comfort_sliders_scale_shake_and_flashes() {
        let kill = [ev(VisualKind::Kill, 1, 34.0)];
        let mut full = Vfx::new(Quality::High);
        full.consume(&kill);
        let mut none = Vfx::new(Quality::High);
        none.set_comfort(0.0, 0.0);
        none.consume(&kill);
        assert!(none.juice.trauma() < full.juice.trauma() * 0.05, "no shake");
        assert!(!none.hitstop_active());
        assert!(none.comfort().pulse == 0.0 && none.comfort().lights < 0.5);
        let mut half = Vfx::new(Quality::High);
        half.set_comfort(0.5, 1.0);
        half.consume(&kill);
        assert!(half.juice.trauma() < full.juice.trauma() && half.juice.trauma() > none.juice.trauma());
        // Back to full strength restores the defaults.
        half.set_comfort(1.0, 1.0);
        assert!(!half.reduced());
    }

    #[test]
    fn lights_and_shocks_expire() {
        let mut v = Vfx::new(Quality::High);
        v.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
        v.juice.reset();
        assert!(!v.light_instances().is_empty());
        assert!(!v.shock_instances().is_empty());
        for _ in 0..120 {
            v.update(1.0 / 60.0, 5.0);
        }
        assert!(v.light_instances().is_empty() && v.shock_instances().is_empty());
    }

    #[test]
    fn live_estimate_rises_and_falls() {
        let mut v = Vfx::new(Quality::High);
        v.consume(&[ev(VisualKind::Kill, 1, 34.0)]);
        let n = v.live_estimate();
        assert!(n > 50);
        v.end_frame();
        for _ in 0..240 {
            v.update(1.0 / 60.0, 5.0);
            if v.hitstop_active() {
                v.juice.reset();
            }
        }
        assert_eq!(v.live_estimate(), 0);
    }

    #[test]
    fn quality_switch_flags_capacity_change_and_trims_lists() {
        let mut v = Vfx::new(Quality::Insane);
        v.set_quality(Quality::Low);
        assert!(v.take_capacity_dirty());
        assert!(!v.take_capacity_dirty());
        assert_eq!(v.params.particle_capacity, Quality::Low.params().particle_capacity);
    }

    #[test]
    fn soak_emits_bounded_requests() {
        let mut v = Vfx::new(Quality::Insane);
        v.set_soak(Some(1_000_000));
        for _ in 0..10 {
            v.update(1.0 / 60.0, 5.0);
            assert!(v.requests().len() <= 4096);
            v.end_frame();
        }
    }
}
