//! HUD + perf overlay text, built into the renderer's reusable text batch.

use std::fmt::Write;

use ss_render::Renderer;
use ss_render::color::{NeonInk, hex};
use ss_sim::World;
use ss_sim::world::RoundPhase;

/// Rolling frame statistics (CPU side).
#[derive(Default)]
pub struct PerfStats {
    pub frame_ms: f32,
    pub sim_ms: f32,
    pub sim_ticks: u32,
    pub render_ms: f32,
    pub gpu_ms: Option<f32>,
    pub fps: f32,
    acc_time: f32,
    acc_frames: u32,
    /// Short on-screen message (F4/F5/... feedback) and its remaining seconds.
    toast: String,
    toast_t: f32,
}

impl PerfStats {
    /// Show `msg` for ~1.5 s in the top-left corner.
    pub fn toast(&mut self, msg: String) {
        self.toast = msg;
        self.toast_t = 1.5;
    }

    /// Smooth with an EMA so the overlay is readable.
    pub fn frame(&mut self, frame_ms: f32, sim_ms: f32, ticks: u32, render_ms: f32) {
        let k = 0.1;
        self.frame_ms += (frame_ms - self.frame_ms) * k;
        if ticks > 0 {
            let per_tick = sim_ms / ticks as f32;
            self.sim_ms += (per_tick - self.sim_ms) * k;
        }
        self.sim_ticks = ticks;
        self.render_ms += (render_ms - self.render_ms) * k;
        self.toast_t = (self.toast_t - frame_ms * 1e-3).max(0.0);
        self.acc_time += frame_ms;
        self.acc_frames += 1;
        if self.acc_time >= 500.0 {
            self.fps = self.acc_frames as f32 * 1000.0 / self.acc_time;
            self.acc_time = 0.0;
            self.acc_frames = 0;
        }
    }
}

pub fn build(r: &mut Renderer, world: &World, perf: &PerfStats, show_perf: bool, adapter: &str, line: &mut String) {
    let (w, h) = r.size();
    let ui = (h as f32 / 540.0).max(1.0).round();
    r.text.clear();

    // Scores.
    let pink = hex(NeonInk::OWNERS[0]);
    let cyan = hex(NeonInk::OWNERS[1]);
    if world.players.len() >= 2 {
        let s0 = world.players[0].score;
        let s1 = world.players[1].score;
        line.clear();
        let _ = write!(line, "ROUND {}", world.round);
        let rw = ss_render::text::TextBatch::width(line, ui);
        r.text.draw(w as f32 * 0.5 - rw * 0.5, 8.0 * ui, ui, [0.6, 0.62, 0.7, 1.0], line);
        line.clear();
        let _ = write!(line, "{s0}");
        r.text.draw(w as f32 * 0.5 - 40.0 * ui, 20.0 * ui, ui * 2.0, pink, line);
        line.clear();
        let _ = write!(line, "{s1}");
        r.text.draw(w as f32 * 0.5 + 24.0 * ui, 20.0 * ui, ui * 2.0, cyan, line);
    }
    if let RoundPhase::Ending { winner, .. } = world.phase {
        let (msg, col) = match winner {
            Some(0) => ("PINK TAKES THE ROUND", pink),
            Some(1) => ("CYAN TAKES THE ROUND", cyan),
            Some(_) => ("ROUND OVER", [1.0; 4]),
            None => ("DRAW", [1.0; 4]),
        };
        let s = ui * 3.0;
        let mw = ss_render::text::TextBatch::width(msg, s);
        r.text.draw(w as f32 * 0.5 - mw * 0.5, h as f32 * 0.32, s, col, msg);
    }

    if perf.toast_t > 0.0 {
        r.text.draw(10.0 * ui, 10.0 * ui, ui * 1.5, [1.0, 0.95, 0.6, 1.0], &perf.toast);
    }
    if !show_perf {
        return;
    }
    let st = r.stats;
    let ws = world.stats;
    line.clear();
    let _ = writeln!(line, "STACKSHOT  M3   [F3] overlay  [F4] quality [F5] reduced [F6-9] toggles");
    let _ = writeln!(line, "{adapter}");
    let _ = writeln!(line, "fps {:>6.1}   frame {:>6.2} ms", perf.fps, perf.frame_ms);
    let _ = writeln!(line, "sim {:>6.3} ms/tick  x{} ticks", perf.sim_ms, perf.sim_ticks);
    match perf.gpu_ms {
        Some(g) => {
            let _ = writeln!(line, "cpu render {:>5.2} ms   gpu {:>5.2} ms", perf.render_ms, g);
        }
        None => {
            let _ = writeln!(line, "cpu render {:>5.2} ms   gpu n/a", perf.render_ms);
        }
    }
    let pool = &world.projectiles;
    let _ =
        writeln!(line, "projectiles {:>7} / {}  ({:.1}%)", pool.len(), pool.capacity(), pool.len() as f32 * 100.0 / pool.capacity() as f32);
    let _ = writeln!(line, "spawned {:>5} despawned {:>5} overflow {}", ws.spawned, ws.despawned, ws.spawn_overflow);
    let _ = writeln!(line, "events/tick {:>5} / {}  bounces {:>5} hits {:>3}", ws.events, world.events.capacity(), ws.bounces, ws.hits);
    let _ = writeln!(line, "flashes {:>5}  draws {:>2}  upload {:>6} KB", st.flashes, st.draw_calls, st.upload_bytes / 1024);
    // VFX (M3): preset, budget scaler, particle estimate (CPU model, no GPU readback), juice.
    let v = &r.vfx;
    let vs = v.stats;
    let _ = writeln!(
        line,
        "vfx {:<6} scale {:.2}  ema {:>5.2}/{:.1} ms{}",
        v.quality.name(),
        v.budget.scale(),
        v.budget.ema_ms(),
        v.budget.target_ms(),
        if v.reduced() { "  REDUCED" } else { "" }
    );
    let _ = writeln!(
        line,
        "particles ~{:>7} / {}  spawn {:>5} ({} req)  decals {} lights {} shocks {}",
        v.live_estimate(),
        v.params.particle_capacity,
        vs.particles_requested,
        vs.requests,
        vs.decals,
        vs.lights,
        vs.shocks
    );
    let _ = writeln!(
        line,
        "trauma {:.2}  hitstop {:>3.0} ms  density {:.2}  vfx events {} dropped {}",
        v.juice.trauma(),
        v.juice.hitstop_remaining() * 1e3,
        v.density(),
        vs.events_in,
        vs.events_dropped
    );
    let nlines = line.lines().count() as f32;
    r.text.draw(10.0, h as f32 - (nlines * 10.0 + 1.0) * ui - 10.0, ui, [0.85, 0.9, 1.0, 1.0], line);
}
