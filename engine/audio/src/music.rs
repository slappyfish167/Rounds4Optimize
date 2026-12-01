//! Procedural music: a small step sequencer and six synth voices, rendered in
//! real time on the audio thread. There are no music files: every track is
//! generated from a seed (key, chord progression, drum and bass patterns), so
//! each match gets its own tune and nothing is borrowed from anyone.
//!
//! The game sets a [`Mood`] (menu, fight, card pick, victory) and, while
//! fighting, an intensity in 0..1 (bullets in the air, low health, match
//! point). Intensity fades layers in and out: pads and bass always, then
//! drums, then the arpeggio, then double-time hats and an open filter.
//!
//! Like everything in `ss_audio` this is cosmetic only and never touches the
//! sim. It allocates once (the echo buffer) when the mixer is built; rendering
//! is allocation-free.

use std::f32::consts::TAU;

/// What the music is doing. Set by the game from the round phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mood {
    Off,
    /// Title screen and attract demo: pads, slow arpeggio, no drums.
    Menu,
    /// A round in progress: full kit, intensity-driven.
    Fight,
    /// Card pick / vote: relaxed groove, hats only.
    Pick,
    /// Match over: one held chord on the tonic, fading.
    Victory,
}

impl Mood {
    fn bpm(self) -> f32 {
        match self {
            Mood::Off | Mood::Menu => 92.0,
            Mood::Fight => 128.0,
            Mood::Pick => 104.0,
            Mood::Victory => 80.0,
        }
    }
}

const STEPS: usize = 16;
const BARS: usize = 4;
/// Natural minor, in semitones.
const SCALE: [i32; 7] = [0, 2, 3, 5, 7, 8, 10];
/// Chord roots (scale degrees) per bar.
const PROGS: [[u8; BARS]; 6] = [[0, 5, 2, 6], [0, 3, 4, 0], [0, 6, 5, 4], [0, 5, 3, 4], [0, 2, 5, 6], [5, 6, 0, 0]];
/// Kick patterns (bit i = step i).
const KICKS: [u16; 4] = [0x1111, 0x9111, 0x1191, 0x5111];
/// Bass lines: octave offset per step, or `-1` for rest.
const BASS: [[i8; STEPS]; 4] = [
    [0, -1, 0, -1, -1, 0, -1, 1, 0, -1, 0, -1, -1, 0, 1, -1],
    [0, -1, -1, 0, -1, -1, 0, -1, 0, -1, -1, 0, -1, 1, -1, 0],
    [0, 0, -1, 0, 0, -1, 0, -1, 0, 0, -1, 0, 1, -1, 0, -1],
    [0, -1, 1, -1, 0, -1, 1, -1, 0, -1, 1, -1, 0, 1, 0, 1],
];
/// Arpeggio: chord-tone index per eighth (3+ = up an octave).
const ARPS: [[u8; 8]; 4] = [[0, 1, 2, 3, 2, 1, 0, 1], [0, 2, 1, 3, 0, 2, 4, 3], [2, 1, 0, 1, 2, 3, 4, 3], [0, 0, 2, 1, 3, 2, 4, 5]];

/// Layer indices for the smoothed gains.
const PAD: usize = 0;
const BASSL: usize = 1;
const KICK: usize = 2;
const SNARE: usize = 3;
const HAT: usize = 4;
const ARP: usize = 5;
const HAT16: usize = 6;
const LAYERS: usize = 7;

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    fn f(&mut self) -> f32 {
        (self.next() as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() % n as u32) as usize
    }
}

fn midi(n: f32) -> f32 {
    440.0 * ((n - 69.0) / 12.0).exp2()
}

fn saw(p: f32) -> f32 {
    p * 2.0 - 1.0
}

/// One-pole low-pass with the coefficient computed per call.
#[derive(Default, Clone, Copy)]
struct Lp {
    y: f32,
}

impl Lp {
    #[inline]
    fn run(&mut self, x: f32, a: f32) -> f32 {
        self.y += (x - self.y) * a;
        self.y
    }
}

fn lp_coef(cutoff: f32, rate: f32) -> f32 {
    1.0 - (-TAU * cutoff.clamp(10.0, rate * 0.45) / rate).exp()
}

/// Exponential decay per sample for a time constant in seconds.
fn decay(secs: f32, rate: f32) -> f32 {
    (-1.0 / (secs.max(1e-4) * rate)).exp()
}

#[derive(Default)]
struct Drum {
    env: f32,
    ph: f32,
    t: f32,
}

pub struct Music {
    rate: f32,
    mood: Mood,
    pending: Option<Mood>,
    /// Overall music fade (mood changes fade out, switch, fade back in).
    fade: f32,
    seed: u32,
    rng: Rng,
    // Sequencer.
    spb: f32,
    clock: f32,
    step: usize,
    bar: usize,
    root: f32,
    prog: [u8; BARS],
    kick_pat: u16,
    bass_pat: usize,
    arp_pat: usize,
    intensity: f32,
    target_intensity: f32,
    layers: [f32; LAYERS],
    // Voices.
    kick: Drum,
    snare: Drum,
    hat: Drum,
    hat_open: bool,
    bass_ph: f32,
    sub_ph: f32,
    bass_f: f32,
    bass_env: f32,
    bass_lp: Lp,
    pad_ph: [f32; 6],
    pad_f: [f32; 6],
    pad_lp: [Lp; 2],
    arp_ph: f32,
    arp_f: f32,
    arp_env: f32,
    arp_lp: Lp,
    snare_bp: (f32, f32),
    hat_lp: Lp,
    // Ping-pong echo for the arpeggio.
    echo: Vec<f32>,
    echo_pos: usize,
    echo_len: usize,
    // Per-rate constants.
    a_slow: f32,
    d_kick: f32,
    d_snare: f32,
    d_hat: f32,
    d_hat_open: f32,
    d_bass: f32,
    d_arp: f32,
}

impl Music {
    pub fn new(rate: u32) -> Self {
        let r = rate.max(8000) as f32;
        // Up to 3/16 of a bar at the slowest tempo, stereo.
        let max_echo = (r * 60.0 / 80.0 * 0.75) as usize + 16;
        let mut m = Self {
            rate: r,
            mood: Mood::Off,
            pending: None,
            fade: 0.0,
            seed: 1,
            rng: Rng(0x2545_F491),
            spb: 1.0,
            clock: 0.0,
            step: 0,
            bar: 0,
            root: 45.0,
            prog: PROGS[0],
            kick_pat: KICKS[0],
            bass_pat: 0,
            arp_pat: 0,
            intensity: 0.0,
            target_intensity: 0.0,
            layers: [0.0; LAYERS],
            kick: Drum::default(),
            snare: Drum::default(),
            hat: Drum::default(),
            hat_open: false,
            bass_ph: 0.0,
            sub_ph: 0.0,
            bass_f: 110.0,
            bass_env: 0.0,
            bass_lp: Lp::default(),
            pad_ph: [0.0, 0.31, 0.57, 0.13, 0.77, 0.42],
            pad_f: [220.0; 6],
            pad_lp: [Lp::default(); 2],
            arp_ph: 0.0,
            arp_f: 440.0,
            arp_env: 0.0,
            arp_lp: Lp::default(),
            snare_bp: (0.0, 0.0),
            hat_lp: Lp::default(),
            echo: vec![0.0; max_echo * 2],
            echo_pos: 0,
            echo_len: 1,
            a_slow: 1.0 - decay(0.6, r),
            d_kick: decay(0.16, r),
            d_snare: decay(0.07, r),
            d_hat: decay(0.018, r),
            d_hat_open: decay(0.09, r),
            d_bass: decay(0.16, r),
            d_arp: decay(0.11, r),
        };
        m.reseed(1);
        m
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// New tune: key, progression and patterns all come from `seed`.
    pub fn set_seed(&mut self, seed: u32) {
        if seed != self.seed {
            self.reseed(seed);
        }
    }

    fn reseed(&mut self, seed: u32) {
        self.seed = seed;
        self.rng = Rng(seed.wrapping_mul(0x9E37_79B9) | 1);
        for _ in 0..4 {
            self.rng.next();
        }
        // Root between F#2 and D#3.
        self.root = 42.0 + self.rng.pick(10) as f32;
        self.prog = PROGS[self.rng.pick(PROGS.len())];
        self.kick_pat = KICKS[self.rng.pick(KICKS.len())];
        self.bass_pat = self.rng.pick(BASS.len());
        self.arp_pat = self.rng.pick(ARPS.len());
    }

    pub fn set_mood(&mut self, m: Mood) {
        if m == self.mood {
            self.pending = None; // a change of mind mid-fade just fades back in
            return;
        }
        if self.mood == Mood::Off || self.fade < 0.02 {
            self.switch(m);
        } else {
            self.pending = Some(m);
        }
    }

    pub fn set_intensity(&mut self, i: f32) {
        self.target_intensity = if i.is_finite() { i.clamp(0.0, 1.0) } else { 0.0 };
    }

    fn switch(&mut self, m: Mood) {
        self.pending = None;
        self.mood = m;
        self.spb = self.rate * 60.0 / m.bpm() / 4.0;
        self.clock = self.spb; // trigger step 0 on the next sample
        self.step = STEPS - 1;
        self.bar = BARS - 1;
        // Echo: a dotted eighth.
        self.echo_len = ((self.spb * 3.0) as usize).clamp(1, self.echo.len() / 2 - 1);
        self.echo.fill(0.0);
        self.echo_pos = 0;
    }

    /// Gain targets for each layer from mood and intensity.
    fn layer_targets(&self) -> [f32; LAYERS] {
        let i = self.intensity;
        let ramp = |lo: f32, hi: f32| ((i - lo) / (hi - lo)).clamp(0.0, 1.0);
        match self.mood {
            Mood::Off => [0.0; LAYERS],
            Mood::Menu => [1.0, 0.6, 0.0, 0.0, 0.0, 0.7, 0.0],
            Mood::Pick => [0.9, 0.8, 0.0, 0.0, 0.7, 0.5, 0.0],
            Mood::Victory => [1.0, 0.5, 0.0, 0.0, 0.0, 0.4, 0.0],
            Mood::Fight => {
                [0.8, 1.0, 0.55 + 0.45 * ramp(0.1, 0.4), ramp(0.35, 0.6), 0.4 + 0.6 * ramp(0.2, 0.5), ramp(0.45, 0.7), ramp(0.75, 0.95)]
            }
        }
    }

    fn chord_note(&self, bar: usize, k: u8) -> f32 {
        let deg = self.prog[bar] as usize + 2 * (k as usize % 3);
        let oct = (deg / 7) as i32 + (k as i32 / 3);
        self.root + (SCALE[deg % 7] + 12 * oct) as f32
    }

    fn on_step(&mut self) {
        self.step += 1;
        if self.step >= STEPS {
            self.step = 0;
            self.bar = (self.bar + 1) % BARS;
            // New chord on the pad: two detuned oscillators per chord tone.
            let victory = self.mood == Mood::Victory;
            for k in 0..3u8 {
                let n = if victory { self.root + [0.0, 3.0, 7.0][k as usize] } else { self.chord_note(self.bar, k) } + 12.0;
                self.pad_f[k as usize * 2] = midi(n - 0.06);
                self.pad_f[k as usize * 2 + 1] = midi(n + 0.06);
            }
        }
        let (s, bar) = (self.step, self.bar);
        let l = self.layers;
        if l[KICK] > 0.01 && self.kick_pat & (1 << s) != 0 {
            self.kick = Drum { env: 1.0, ph: 0.0, t: 0.0 };
        }
        if l[SNARE] > 0.01 && (s == 4 || s == 12 || (self.intensity > 0.85 && s == 15)) {
            self.snare.env = if s == 15 { 0.5 } else { 1.0 };
            self.snare.t = 0.0;
        }
        let hat = s % 4 == 2 || (l[HAT16] > 0.01 && s % 2 == 1);
        if l[HAT] > 0.01 && hat {
            self.hat.env = if s % 4 == 2 { 1.0 } else { 0.45 * l[HAT16] };
            self.hat_open = s == 14 && self.mood == Mood::Fight;
        }
        if l[BASSL] > 0.01 {
            let oct = if self.mood == Mood::Fight {
                BASS[self.bass_pat][s]
            } else if s % 8 == 0 {
                0
            } else {
                -1
            };
            if oct >= 0 {
                self.bass_f = midi(self.chord_note(bar, 0) - 12.0 + 12.0 * oct as f32);
                self.bass_env = 1.0;
            }
        }
        // Arp: eighths, sixteenths at high intensity; quarters in the menu.
        let every = match self.mood {
            Mood::Menu | Mood::Victory => 4,
            Mood::Fight if self.intensity > 0.8 => 1,
            _ => 2,
        };
        if l[ARP] > 0.01 && s % every == 0 {
            let k = ARPS[self.arp_pat][(s / every.max(1)) % 8];
            self.arp_f = midi(self.chord_note(bar, k) + 24.0);
            self.arp_env = 1.0;
        }
    }

    /// Next stereo sample.
    #[inline]
    pub fn next_frame(&mut self) -> (f32, f32) {
        // Fades: out while a new mood waits, in otherwise.
        let fade_target = if self.pending.is_some() || self.mood == Mood::Off { 0.0 } else { 1.0 };
        self.fade += (fade_target - self.fade) * self.a_slow * 2.0;
        if let Some(m) = self.pending
            && self.fade < 0.01
        {
            self.switch(m);
        }
        if self.mood == Mood::Off && self.fade < 1e-4 {
            return (0.0, 0.0);
        }
        self.intensity += (self.target_intensity - self.intensity) * self.a_slow * 0.5;
        let targets = self.layer_targets();
        for (g, t) in self.layers.iter_mut().zip(targets) {
            *g += (t - *g) * self.a_slow;
        }
        self.clock += 1.0;
        if self.clock >= self.spb {
            self.clock -= self.spb;
            self.on_step();
        }
        let r = self.rate;
        let l = self.layers;

        // Kick: sine with a fast pitch drop.
        let mut mono = 0.0;
        if self.kick.env > 1e-4 {
            let k = &mut self.kick;
            let f = 45.0 + 110.0 * (-k.t * 40.0).exp();
            k.ph = (k.ph + f / r).fract();
            k.t += 1.0 / r;
            mono += (TAU * k.ph).sin() * k.env * 0.9 * l[KICK];
            k.env *= self.d_kick;
        }
        // Snare: band-passed noise plus a short body tone.
        if self.snare.env > 1e-4 {
            let n = self.rng.f();
            let f = 2.0 * (std::f32::consts::PI * 1900.0 / r).sin();
            let (lo, bd) = &mut self.snare_bp;
            let hi = n - *lo - *bd;
            *bd += f * hi;
            *lo += f * *bd;
            self.snare.ph = (self.snare.ph + 190.0 / r).fract();
            self.snare.t += 1.0 / r;
            let body = (TAU * self.snare.ph).sin() * (-self.snare.t * 35.0).exp();
            mono += (*bd * 0.9 + body * 0.35) * self.snare.env * 0.5 * l[SNARE];
            self.snare.env *= self.d_snare;
        }
        // Hat: high-passed noise.
        let mut hat = 0.0;
        if self.hat.env > 1e-4 {
            let n = self.rng.f();
            let lo = self.hat_lp.run(n, lp_coef(7000.0, r));
            hat = (n - lo) * self.hat.env * 0.22 * l[HAT];
            self.hat.env *= if self.hat_open { self.d_hat_open } else { self.d_hat };
        }
        // Bass: plucked saw through an enveloped low-pass, plus a sub sine.
        let mut bass = 0.0;
        if l[BASSL] > 0.01 {
            self.bass_ph = (self.bass_ph + self.bass_f / r).fract();
            self.sub_ph = (self.sub_ph + self.bass_f * 0.5 / r).fract();
            let cut = 180.0 + (500.0 + 1400.0 * self.intensity) * self.bass_env;
            let s = self.bass_lp.run(saw(self.bass_ph), lp_coef(cut, r));
            let gate = 0.35 + 0.65 * self.bass_env;
            bass = (s * 0.6 + (TAU * self.sub_ph).sin() * 0.45) * gate * 0.42 * l[BASSL];
            self.bass_env *= self.d_bass;
        }
        // Pad: three detuned saw pairs, split left/right, dark filter that opens with intensity.
        let (mut pl, mut pr) = (0.0, 0.0);
        if l[PAD] > 0.01 {
            for k in 0..6 {
                self.pad_ph[k] = (self.pad_ph[k] + self.pad_f[k] / r).fract();
                let s = saw(self.pad_ph[k]);
                if k % 2 == 0 { pl += s } else { pr += s }
            }
            let a = lp_coef(700.0 + 1600.0 * self.intensity, r);
            pl = self.pad_lp[0].run(pl, a) * 0.07 * l[PAD];
            pr = self.pad_lp[1].run(pr, a) * 0.07 * l[PAD];
        }
        // Arp: soft square pluck, then a ping-pong echo.
        let mut arp = 0.0;
        if l[ARP] > 0.01 {
            self.arp_ph = (self.arp_ph + self.arp_f / r).fract();
            let sq = if self.arp_ph < 0.5 { 1.0 } else { -1.0 };
            arp = self.arp_lp.run(sq, lp_coef(1200.0 + 2500.0 * self.arp_env, r)) * self.arp_env * 0.1 * l[ARP];
            self.arp_env *= self.d_arp;
        }
        let n = self.echo_len;
        let i = self.echo_pos;
        let (el, er) = (self.echo[i * 2], self.echo[i * 2 + 1]);
        // Cross-feed: left echo feeds right and vice versa.
        self.echo[i * 2] = arp + er * 0.45;
        self.echo[i * 2 + 1] = el * 0.45;
        self.echo_pos = (i + 1) % n;

        // Headroom: the full kit peaks around 1.4 before this.
        let g = self.fade * 0.55;
        let c = mono + bass;
        ((c + hat * 0.8 + pl + arp + el * 0.5) * g, (c + hat + pr + arp + er * 0.5) * g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(m: &mut Music, secs: f32) -> (f32, f32) {
        let mut peak = 0.0f32;
        let mut energy = 0.0f64;
        let n = (secs * 48_000.0) as usize;
        for _ in 0..n {
            let (l, r) = m.next_frame();
            assert!(l.is_finite() && r.is_finite());
            peak = peak.max(l.abs()).max(r.abs());
            energy += (l * l + r * r) as f64;
        }
        (peak, (energy / n as f64).sqrt() as f32)
    }

    #[test]
    fn every_mood_plays_and_stays_in_range() {
        for seed in 1..6 {
            for mood in [Mood::Menu, Mood::Fight, Mood::Pick, Mood::Victory] {
                let mut m = Music::new(48_000);
                m.set_seed(seed);
                m.set_mood(mood);
                m.set_intensity(1.0);
                let (peak, rms) = run(&mut m, 3.0);
                assert!(rms > 0.01, "{mood:?} seed {seed} silent ({rms})");
                assert!(peak < 1.2, "{mood:?} seed {seed} peak {peak}");
            }
        }
    }

    #[test]
    fn off_is_silent_and_intensity_adds_energy() {
        let mut m = Music::new(48_000);
        assert_eq!(run(&mut m, 0.5).0, 0.0);
        m.set_mood(Mood::Fight);
        m.set_intensity(0.0);
        let calm = run(&mut m, 4.0).1;
        m.set_intensity(1.0);
        run(&mut m, 2.0);
        let wild = run(&mut m, 4.0).1;
        assert!(wild > calm * 1.15, "calm {calm} wild {wild}");
    }

    #[test]
    fn mood_change_fades_through_silence() {
        let mut m = Music::new(48_000);
        m.set_mood(Mood::Fight);
        run(&mut m, 2.0);
        m.set_mood(Mood::Pick);
        assert_eq!(m.mood(), Mood::Fight, "waits for the fade");
        run(&mut m, 2.0);
        assert_eq!(m.mood(), Mood::Pick);
        m.set_mood(Mood::Off);
        run(&mut m, 3.0);
        assert!(run(&mut m, 0.2).0 < 1e-3);
    }

    #[test]
    fn same_seed_same_tune() {
        let mut a = Music::new(44_100);
        let mut b = Music::new(44_100);
        for m in [&mut a, &mut b] {
            m.set_seed(77);
            m.set_mood(Mood::Fight);
            m.set_intensity(0.7);
        }
        for _ in 0..44_100 {
            assert_eq!(a.next_frame(), b.next_frame());
        }
    }
}
