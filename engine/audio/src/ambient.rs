//! Continuous ambience synthesized on the audio thread: the whine and grind of
//! the arena's sawblades. One shared "hum" stands for every saw on the map; the
//! game sets its loudness (more saws, players closer to one) and stereo
//! position each frame, and the hum glides to them, so it never clicks.

use std::f32::consts::TAU;

pub struct SawHum {
    rate: f32,
    gain: f32,
    target_gain: f32,
    pan: f32,
    target_pan: f32,
    ph: [f32; 3],
    teeth: f32,
    lp: f32,
    bp: (f32, f32),
    nz: u32,
    a: f32,
}

impl SawHum {
    pub fn new(rate: u32) -> Self {
        let r = rate.max(8000) as f32;
        Self {
            rate: r,
            gain: 0.0,
            target_gain: 0.0,
            pan: 0.0,
            target_pan: 0.0,
            ph: [0.0, 0.33, 0.66],
            teeth: 0.0,
            lp: 0.0,
            bp: (0.0, 0.0),
            nz: 0x6C8E_9CF5,
            a: 1.0 - (-1.0 / (0.12 * r)).exp(),
        }
    }

    /// `gain` 0..1, `pan` -1..1.
    pub fn set(&mut self, gain: f32, pan: f32) {
        self.target_gain = if gain.is_finite() { gain.clamp(0.0, 1.0) } else { 0.0 };
        self.target_pan = if pan.is_finite() { pan.clamp(-1.0, 1.0) } else { 0.0 };
    }

    pub fn stop(&mut self) {
        self.target_gain = 0.0;
    }

    #[inline]
    pub fn next_frame(&mut self) -> (f32, f32) {
        self.gain += (self.target_gain - self.gain) * self.a;
        self.pan += (self.target_pan - self.pan) * self.a;
        if self.gain < 1e-4 {
            return (0.0, 0.0);
        }
        let r = self.rate;
        // Motor whine: three slightly detuned saws; louder spins a little higher.
        let base = 150.0 + 40.0 * self.gain;
        let mut whine = 0.0;
        for (k, f) in [base, base * 1.006, base * 2.003].into_iter().enumerate() {
            self.ph[k] = (self.ph[k] + f / r).fract();
            whine += (self.ph[k] * 2.0 - 1.0) * if k == 2 { 0.4 } else { 1.0 };
        }
        // Teeth: a fast amplitude flutter.
        self.teeth = (self.teeth + 38.0 / r).fract();
        let flutter = 0.75 + 0.25 * (TAU * self.teeth).sin();
        self.lp += (whine - self.lp) * (1.0 - (-TAU * 1800.0 / r).exp());
        // Grit: band-passed noise around 3 kHz.
        let mut x = self.nz;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.nz = x;
        let n = (x as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let f = 2.0 * (std::f32::consts::PI * 3200.0 / r).sin();
        let (lo, bd) = &mut self.bp;
        let hi = n - *lo - *bd * 0.7;
        *bd += f * hi;
        *lo += f * *bd;
        let s = (self.lp * 0.16 * flutter + *bd * 0.05) * self.gain;
        let a = (self.pan + 1.0) * std::f32::consts::FRAC_PI_4;
        (s * a.cos(), s * a.sin())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hum_glides_in_and_out_without_clicks() {
        let mut h = SawHum::new(48_000);
        assert_eq!(h.next_frame(), (0.0, 0.0));
        h.set(1.0, 0.5);
        let mut prev = 0.0f32;
        let mut peak = 0.0f32;
        for _ in 0..48_000 {
            let (l, r) = h.next_frame();
            assert!(l.is_finite() && r.is_finite());
            assert!((r - prev).abs() < 0.2, "jump");
            prev = r;
            peak = peak.max(l.abs()).max(r.abs());
        }
        assert!(peak > 0.02 && peak < 0.6, "peak {peak}");
        h.stop();
        for _ in 0..48_000 {
            h.next_frame();
        }
        assert!(h.next_frame().0.abs() < 1e-3);
    }
}
