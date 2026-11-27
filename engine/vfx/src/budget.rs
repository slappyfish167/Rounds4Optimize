//! VFX budget scaler: an EMA of frame (or GPU) time drives a scale factor
//! `s` in [0.1, 1] that multiplies spawn rate, particle lifetime, trail
//! length and bloom resolution/intensity.
//!
//! The scaler is cosmetic-only and may use wall-clock timings: it never
//! touches the sim, so different machines degrading differently is fine.
//!
//! Control law (dt-based so it behaves the same at 30 and 300 fps):
//! * `ema > target * HIGH`  -> scale falls, faster the further over budget.
//! * `ema < target * LOW`   -> scale recovers slowly.
//! * in between (dead band) -> hold. Under vsync the frame time pins at the
//!   refresh interval and carries no "headroom" information, so after
//!   `PROBE_AFTER` seconds of calm the scaler nudges up by `PROBE_STEP`; if that
//!   overshoots the budget the fall rule pulls it back down.

const HIGH: f32 = 1.06;
const LOW: f32 = 0.85;
const FALL_BASE: f32 = 0.25;
const FALL_GAIN: f32 = 1.2;
const RISE: f32 = 0.12;
const PROBE_AFTER: f32 = 4.0;
const PROBE_STEP: f32 = 0.02;
const EMA_TAU: f32 = 0.4;
pub const MIN_SCALE: f32 = 0.1;

#[derive(Clone, Debug)]
pub struct VfxBudget {
    ema_ms: f32,
    scale: f32,
    target_ms: f32,
    calm: f32,
    seeded: bool,
    /// Pinned scale (debug / tests); the EMA still updates.
    pub locked: Option<f32>,
}

impl VfxBudget {
    pub fn new(target_ms: f32) -> Self {
        Self { ema_ms: target_ms, scale: 1.0, target_ms, calm: 0.0, seeded: false, locked: None }
    }

    pub fn scale(&self) -> f32 {
        self.locked.unwrap_or(self.scale).clamp(MIN_SCALE, 1.0)
    }

    pub fn ema_ms(&self) -> f32 {
        self.ema_ms
    }

    pub fn target_ms(&self) -> f32 {
        self.target_ms
    }

    pub fn set_target(&mut self, target_ms: f32) {
        self.target_ms = target_ms.max(1.0);
    }

    pub fn reset(&mut self) {
        self.scale = 1.0;
        self.calm = 0.0;
        self.seeded = false;
    }

    /// Feed one frame: `sample_ms` is GPU time (timestamps) or CPU frame time,
    /// `dt` real seconds since the previous frame. Returns the new scale.
    pub fn update(&mut self, sample_ms: f32, dt: f32) -> f32 {
        let dt = dt.clamp(0.0, 0.1);
        // One hitch must not crater the scale: clamp outliers.
        let s = sample_ms.clamp(0.0, self.target_ms * 4.0);
        if self.seeded {
            let k = 1.0 - (-dt / EMA_TAU).exp();
            self.ema_ms += (s - self.ema_ms) * k;
        } else {
            self.ema_ms = s;
            self.seeded = true;
        }
        let ratio = self.ema_ms / self.target_ms;
        if ratio > HIGH {
            let over = (ratio - 1.0).clamp(0.0, 1.0);
            self.scale -= (FALL_BASE + FALL_GAIN * over) * dt;
            self.calm = 0.0;
        } else if ratio < LOW {
            self.scale += RISE * dt;
            self.calm = 0.0;
        } else {
            self.calm += dt;
            if self.calm >= PROBE_AFTER {
                self.scale += PROBE_STEP;
                self.calm = 0.0;
            }
        }
        self.scale = self.scale.clamp(MIN_SCALE, 1.0);
        self.scale()
    }

    // Derived knobs. All monotonic in `scale`, all > 0.

    /// Multiplier on burst counts (spawn rate).
    pub fn spawn_factor(&self) -> f32 {
        self.scale()
    }

    /// Multiplier on particle lifetime (shorter life = fewer live particles).
    pub fn lifetime_factor(&self) -> f32 {
        0.5 + 0.5 * self.scale()
    }

    /// Multiplier on bullet-trail length.
    pub fn trail_factor(&self) -> f32 {
        0.3 + 0.7 * self.scale()
    }

    /// Multiplier on bloom intensity.
    pub fn bloom_factor(&self) -> f32 {
        0.55 + 0.45 * self.scale()
    }

    /// Bloom mip levels to drop (0 or 1) when badly over budget.
    pub fn bloom_levels_dropped(&self) -> usize {
        usize::from(self.scale() < 0.35)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(b: &mut VfxBudget, ms: f32, secs: f32) {
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        while t < secs {
            b.update(ms, dt);
            t += dt;
        }
    }

    #[test]
    fn stays_at_one_when_under_budget() {
        let mut b = VfxBudget::new(10.0);
        run(&mut b, 5.0, 10.0);
        assert_eq!(b.scale(), 1.0);
    }

    #[test]
    fn falls_when_over_budget_and_respects_floor() {
        let mut b = VfxBudget::new(10.0);
        run(&mut b, 40.0, 30.0);
        assert_eq!(b.scale(), MIN_SCALE);
        assert!(b.lifetime_factor() >= 0.5 && b.trail_factor() >= 0.3);
        assert_eq!(b.bloom_levels_dropped(), 1);
    }

    #[test]
    fn falls_faster_the_further_over() {
        let mut a = VfxBudget::new(10.0);
        let mut c = VfxBudget::new(10.0);
        run(&mut a, 12.0, 0.5);
        run(&mut c, 25.0, 0.5);
        assert!(c.scale() < a.scale());
        assert!(a.scale() < 1.0);
    }

    #[test]
    fn recovers_when_load_drops() {
        let mut b = VfxBudget::new(10.0);
        run(&mut b, 30.0, 10.0);
        let low = b.scale();
        run(&mut b, 3.0, 30.0);
        assert!(b.scale() > low + 0.5);
        run(&mut b, 3.0, 30.0);
        assert_eq!(b.scale(), 1.0);
    }

    #[test]
    fn dead_band_holds_and_probes_slowly() {
        let mut b = VfxBudget::new(10.0);
        run(&mut b, 30.0, 3.0);
        let s0 = b.scale();
        // Settle the EMA inside the dead band (0.85..1.06 of target), then hold.
        run(&mut b, 9.5, 2.0);
        let s1 = b.scale();
        run(&mut b, 9.5, 3.0);
        assert!((b.scale() - s1).abs() < 1e-6, "no motion inside the dead band before the probe fires");
        assert!(s1 <= s0 + 0.2);
        // Over a long calm period the probe nudges upwards, but only in small steps.
        run(&mut b, 9.5, 30.0);
        assert!(b.scale() > s1);
        assert!(b.scale() <= 1.0);
    }

    #[test]
    fn single_spike_is_ignored() {
        let mut b = VfxBudget::new(10.0);
        run(&mut b, 8.0, 2.0);
        b.update(500.0, 1.0 / 60.0);
        assert!(b.scale() > 0.95, "one hitch must not tank quality: {}", b.scale());
    }

    #[test]
    fn scale_always_in_bounds() {
        let mut b = VfxBudget::new(8.0);
        let mut x = 12345u32;
        for _ in 0..20_000 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            let ms = (x >> 16) as f32 / 65536.0 * 60.0;
            let s = b.update(ms, 1.0 / 144.0);
            assert!((MIN_SCALE..=1.0).contains(&s));
        }
    }

    #[test]
    fn lock_pins_scale() {
        let mut b = VfxBudget::new(10.0);
        b.locked = Some(0.4);
        run(&mut b, 1.0, 5.0);
        assert!((b.scale() - 0.4).abs() < 1e-6);
    }
}
