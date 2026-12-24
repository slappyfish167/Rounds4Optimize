//! Render-side "game feel": trauma-based screen shake, hit-stop, camera
//! punch/zoom and a short post-FX pulse.
//!
//! Everything here is cosmetic and lives outside the deterministic sim:
//! * **Hit-stop** freezes *rendering* (the renderer re-presents the last HDR
//!   frame and stops advancing VFX time). The sim keeps ticking at 120 Hz, so
//!   after a freeze the picture jumps ahead by the elapsed sim time.
//! * **Shake** is camera translation (the renderer's view transform is a
//!   scale+offset, so roll is not representable and is not attempted).
//! * Input aiming must use the *un-shaken* camera; [`CameraFx`] carries the
//!   shaken values separately for that reason.

use glam::Vec2;

/// Hash a lattice coordinate to [-1, 1].
#[inline]
fn lattice(i: i32, seed: u32) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x >> 8) as f32 / 8_388_608.0 - 1.0
}

/// Smooth 1D value noise in [-1, 1] (quintic interpolation, C2-continuous).
pub fn noise1(x: f32, seed: u32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = lattice(i as i32, seed);
    let b = lattice(i as i32 + 1, seed);
    a + (b - a) * u
}

/// Launch speed (m/s) per metre of kick, matched to the kick spring in `update`.
const KICK_GAIN: f32 = 46.0;
/// Largest combined camera kick (m).
const MAX_KICK: f32 = 0.6;

/// Tunables.
#[derive(Clone, Copy, Debug)]
pub struct JuiceParams {
    /// Peak camera translation at trauma 1 (world metres).
    pub max_shake: f32,
    /// Noise frequency (Hz).
    pub shake_freq: f32,
    /// Trauma lost per second.
    pub trauma_decay: f32,
    /// Longest possible single freeze (seconds).
    pub max_hitstop: f32,
    /// Dead time after a freeze during which normal hits cannot freeze again.
    pub hitstop_cooldown: f32,
    /// Largest zoom-in from punches (fraction of the view).
    pub max_zoom: f32,
}

impl Default for JuiceParams {
    fn default() -> Self {
        Self { max_shake: 0.75, shake_freq: 24.0, trauma_decay: 1.6, max_hitstop: 0.14, hitstop_cooldown: 0.09, max_zoom: 0.05 }
    }
}

/// Camera adjustment produced by the juice state for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFx {
    /// World-space offset of the camera centre (shake + punch pull).
    pub offset: Vec2,
    /// Zoom factor >= 1.
    pub zoom: f32,
}

impl CameraFx {
    pub const NONE: CameraFx = CameraFx { offset: Vec2::ZERO, zoom: 1.0 };
}

#[derive(Clone, Debug)]
pub struct Juice {
    pub params: JuiceParams,
    trauma: f32,
    time: f32,
    hitstop: f32,
    cooldown: f32,
    zoom: f32,
    zoom_vel: f32,
    focus: Vec2,
    pulse: f32,
    kick: Vec2,
    kick_vel: Vec2,
    /// Scale applied to new shake / punch / pulse (accessibility, sliders).
    pub shake_scale: f32,
    pub punch_scale: f32,
    pub pulse_scale: f32,
    pub hitstop_enabled: bool,
}

impl Default for Juice {
    fn default() -> Self {
        Self::new()
    }
}

impl Juice {
    pub fn new() -> Self {
        Self {
            params: JuiceParams::default(),
            trauma: 0.0,
            time: 0.0,
            hitstop: 0.0,
            cooldown: 0.0,
            zoom: 0.0,
            zoom_vel: 0.0,
            focus: Vec2::ZERO,
            pulse: 0.0,
            kick: Vec2::ZERO,
            kick_vel: Vec2::ZERO,
            shake_scale: 1.0,
            punch_scale: 1.0,
            pulse_scale: 1.0,
            hitstop_enabled: true,
        }
    }

    pub fn trauma(&self) -> f32 {
        self.trauma
    }

    pub fn pulse(&self) -> f32 {
        self.pulse
    }

    pub fn hitstop_remaining(&self) -> f32 {
        self.hitstop
    }

    /// True while rendering should be frozen.
    pub fn hitstop_active(&self) -> bool {
        self.hitstop > 0.0
    }

    /// Add trauma (clamped to 1). Shake amplitude is trauma^2.
    pub fn add_trauma(&mut self, amount: f32) {
        self.trauma = (self.trauma + amount * self.shake_scale).clamp(0.0, 1.0);
    }

    /// Like [`Juice::add_trauma`] but never pushes trauma above `cap`, so a
    /// flood of small events (a stress scene's hundreds of hits per second)
    /// cannot pin the camera at maximum shake.
    pub fn add_trauma_capped(&mut self, amount: f32, cap: f32) {
        let cap = cap.clamp(0.0, 1.0);
        if self.trauma < cap {
            self.trauma = (self.trauma + amount * self.shake_scale).min(cap.max(self.trauma));
        }
    }

    /// Request a freeze of `secs`. Normal requests respect the cooldown;
    /// `force` (kills) does not. Returns true if a freeze was (re)armed.
    pub fn hit_stop(&mut self, secs: f32, force: bool) -> bool {
        if !self.hitstop_enabled || secs <= 0.0 {
            return false;
        }
        if self.hitstop > 0.0 {
            // Extend only up to the cap.
            let want = secs.min(self.params.max_hitstop);
            if want > self.hitstop {
                self.hitstop = want;
                return true;
            }
            return false;
        }
        if self.cooldown > 0.0 && !force {
            return false;
        }
        self.hitstop = secs.min(self.params.max_hitstop);
        true
    }

    /// Camera punch: a quick zoom-in toward `focus` that springs back.
    pub fn punch(&mut self, strength: f32, focus: Vec2) {
        self.zoom_vel += strength * self.punch_scale * 1.6;
        self.focus = focus;
    }

    /// Directional camera kick: shoves the view about `v` metres and springs back.
    /// The total is capped, so rapid fire leans the camera instead of throwing it.
    pub fn kick(&mut self, v: Vec2) {
        self.kick_vel = (self.kick_vel + v * self.shake_scale * KICK_GAIN).clamp_length_max(MAX_KICK * KICK_GAIN);
    }

    /// Short chromatic-aberration / flash pulse, capped at `cap` (<= 1).
    pub fn add_pulse_capped(&mut self, amount: f32, cap: f32) {
        let cap = cap.clamp(0.0, 1.0);
        if self.pulse < cap {
            self.pulse = (self.pulse + amount * self.pulse_scale).min(cap.max(self.pulse));
        }
    }

    /// Advance by real frame time. While frozen, only the freeze timer runs:
    /// shake, punch and pulses pause too ("freeze camera effects").
    pub fn update(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        if self.hitstop > 0.0 {
            self.hitstop = (self.hitstop - dt).max(0.0);
            if self.hitstop == 0.0 {
                self.cooldown = self.params.hitstop_cooldown;
            }
            return;
        }
        self.cooldown = (self.cooldown - dt).max(0.0);
        self.time += dt;
        self.trauma = (self.trauma - self.params.trauma_decay * dt).max(0.0);
        // Critically damped-ish spring pulling the zoom punch back to 0.
        let k = 220.0;
        let c = 17.0;
        self.zoom_vel += (-k * self.zoom - c * self.zoom_vel) * dt;
        self.zoom += self.zoom_vel * dt;
        self.zoom = self.zoom.clamp(-0.02, self.params.max_zoom);
        self.pulse *= (-dt * 9.0).exp();
        // Short steps keep the stiff kick spring stable at low frame rates.
        let n = (dt / 0.008).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as u32 {
            self.kick_vel += (self.kick * -520.0 - self.kick_vel * 30.0) * h;
            self.kick += self.kick_vel * h;
        }
    }

    /// Shake offset in world metres for the current time.
    pub fn shake_offset(&self) -> Vec2 {
        let amp = self.trauma * self.trauma * self.params.max_shake;
        if amp <= 1e-5 {
            return Vec2::ZERO;
        }
        let t = self.time * self.params.shake_freq;
        Vec2::new(noise1(t, 0x51), noise1(t + 71.7, 0xA3)) * amp
    }

    /// Camera adjustment for this frame. `centre` is the arena centre.
    pub fn camera(&self, centre: Vec2) -> CameraFx {
        let z = self.zoom.max(0.0);
        // Pull the view toward the punch focus in proportion to the zoom.
        let pull = (self.focus - centre) * (z * 2.2);
        CameraFx { offset: self.shake_offset() + self.kick + pull, zoom: 1.0 + z }
    }

    pub fn reset(&mut self) {
        let params = self.params;
        *self = Self::new();
        self.params = params;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_smooth_and_bounded() {
        let mut prev = noise1(0.0, 1);
        let mut x = 0.0;
        while x < 200.0 {
            x += 0.01;
            let n = noise1(x, 1);
            assert!((-1.0..=1.0).contains(&n));
            assert!((n - prev).abs() < 0.12, "noise must be continuous: {prev} -> {n}");
            prev = n;
        }
    }

    #[test]
    fn noise_differs_by_seed() {
        let a: f32 = (0..50).map(|i| noise1(i as f32 * 0.37, 1)).sum();
        let b: f32 = (0..50).map(|i| noise1(i as f32 * 0.37, 2)).sum();
        assert!((a - b).abs() > 0.01);
    }

    #[test]
    fn trauma_decays_to_zero_and_shake_follows_trauma_squared() {
        let mut j = Juice::new();
        j.add_trauma(1.0);
        let mut peak_hi = 0.0f32;
        for _ in 0..30 {
            j.update(1.0 / 120.0);
            peak_hi = peak_hi.max(j.shake_offset().length());
        }
        let mut j2 = Juice::new();
        j2.add_trauma(0.5);
        let mut peak_lo = 0.0f32;
        for _ in 0..30 {
            j2.update(1.0 / 120.0);
            peak_lo = peak_lo.max(j2.shake_offset().length());
        }
        assert!(peak_hi > peak_lo * 2.0, "shake ~ trauma^2 ({peak_hi} vs {peak_lo})");
        for _ in 0..240 {
            j.update(1.0 / 60.0);
        }
        assert_eq!(j.trauma(), 0.0);
        assert_eq!(j.shake_offset(), Vec2::ZERO);
    }

    #[test]
    fn capped_trauma_cannot_exceed_its_cap() {
        let mut j = Juice::new();
        for _ in 0..1000 {
            j.add_trauma_capped(0.3, 0.4);
        }
        assert!((j.trauma() - 0.4).abs() < 1e-6);
        // A bigger event can still raise it further.
        j.add_trauma_capped(0.5, 1.0);
        assert!(j.trauma() > 0.4);
    }

    #[test]
    fn capped_pulse_is_bounded() {
        let mut j = Juice::new();
        for _ in 0..100 {
            j.add_pulse_capped(0.5, 0.6);
        }
        assert!(j.pulse() <= 0.6 + 1e-6);
    }

    #[test]
    fn trauma_is_clamped() {
        let mut j = Juice::new();
        for _ in 0..10 {
            j.add_trauma(0.8);
        }
        assert_eq!(j.trauma(), 1.0);
        assert!(j.shake_offset().length() <= j.params.max_shake * 1.5);
    }

    #[test]
    fn hitstop_is_capped_expires_and_cools_down() {
        let mut j = Juice::new();
        assert!(j.hit_stop(5.0, false));
        assert!(j.hitstop_remaining() <= j.params.max_hitstop + 1e-6);
        assert!(j.hitstop_active());
        let mut t = 0.0;
        while j.hitstop_active() {
            j.update(1.0 / 60.0);
            t += 1.0 / 60.0;
            assert!(t < 1.0, "freeze must end");
        }
        // Immediately after: normal hits are refused, kills (force) are not.
        assert!(!j.hit_stop(0.05, false));
        assert!(j.hit_stop(0.05, true));
    }

    #[test]
    fn hitstop_freezes_camera_effects() {
        let mut j = Juice::new();
        j.add_trauma(0.8);
        j.hit_stop(0.1, false);
        let t0 = j.trauma();
        j.update(0.05);
        assert_eq!(j.trauma(), t0, "trauma must not decay during a freeze");
    }

    #[test]
    fn reduced_mode_disables_hitstop_and_scales_shake() {
        let mut j = Juice::new();
        j.hitstop_enabled = false;
        j.shake_scale = 0.2;
        assert!(!j.hit_stop(0.1, true));
        j.add_trauma(1.0);
        assert!((j.trauma() - 0.2).abs() < 1e-6);
    }

    #[test]
    fn kick_moves_the_camera_its_way_and_settles() {
        for dt in [1.0 / 144.0, 1.0 / 60.0, 1.0 / 20.0] {
            let mut j = Juice::new();
            for _ in 0..50 {
                j.kick(Vec2::new(0.4, 0.0));
            }
            let mut peak = 0.0f32;
            for _ in 0..200 {
                j.update(dt);
                peak = peak.max(j.camera(Vec2::ZERO).offset.x);
            }
            assert!(peak > 0.2 && peak < MAX_KICK * 1.3, "peak {peak} at dt {dt}");
            assert!(j.camera(Vec2::ZERO).offset.length() < 1e-2, "settles at dt {dt}");
        }
        let mut off = Juice::new();
        off.shake_scale = 0.0;
        off.kick(Vec2::X);
        off.update(0.016);
        assert_eq!(off.camera(Vec2::ZERO).offset, Vec2::ZERO, "no kick with shake off");
    }

    #[test]
    fn punch_zooms_in_then_settles() {
        let mut j = Juice::new();
        j.punch(1.0, Vec2::new(30.0, 10.0));
        let mut max_zoom = 1.0f32;
        for _ in 0..30 {
            j.update(1.0 / 120.0);
            max_zoom = max_zoom.max(j.camera(Vec2::new(20.0, 11.0)).zoom);
        }
        assert!(max_zoom > 1.01, "punch should zoom in ({max_zoom})");
        assert!(max_zoom <= 1.0 + j.params.max_zoom + 1e-4);
        for _ in 0..300 {
            j.update(1.0 / 120.0);
        }
        let cam = j.camera(Vec2::new(20.0, 11.0));
        assert!((cam.zoom - 1.0).abs() < 1e-3 && cam.offset.length() < 1e-2);
    }
}
