//! Procedural sound bank. Every sound in the game is synthesized here at
//! startup from oscillators, noise, envelopes and simple filters, so the game
//! ships no audio assets at all (and nothing borrowed from anyone else).
//!
//! The generators are deliberately small and deterministic (a fixed-seed
//! xorshift for noise), so the bank is identical on every run and tests can pin
//! properties of individual sounds.

use std::f32::consts::TAU;

/// Bank sample rate. The mixer resamples to the device rate.
pub const SR: u32 = 48_000;
const SRF: f32 = SR as f32;

/// Every sound in the bank. The order is the bank index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum SoundId {
    Shot,
    Impact,
    Hit,
    Block,
    Parry,
    Kill,
    Explode,
    Zap,
    Jump,
    Land,
    Fizzle,
    Heal,
    Status,
    Dash,
    Pulse,
    Deploy,
    Shatter,
    Rewind,
    Sparkle,
    UiMove,
    UiConfirm,
    UiBack,
    RoundStart,
    RoundWin,
    MatchWin,
    CardPick,
    Spawn,
    SawHit,
    SawGrind,
    BoxHit,
    MetalHit,
    BoxBreak,
    BoxLand,
}

impl SoundId {
    pub const COUNT: usize = 33;
    pub const ALL: [SoundId; Self::COUNT] = [
        SoundId::Shot,
        SoundId::Impact,
        SoundId::Hit,
        SoundId::Block,
        SoundId::Parry,
        SoundId::Kill,
        SoundId::Explode,
        SoundId::Zap,
        SoundId::Jump,
        SoundId::Land,
        SoundId::Fizzle,
        SoundId::Heal,
        SoundId::Status,
        SoundId::Dash,
        SoundId::Pulse,
        SoundId::Deploy,
        SoundId::Shatter,
        SoundId::Rewind,
        SoundId::Sparkle,
        SoundId::UiMove,
        SoundId::UiConfirm,
        SoundId::UiBack,
        SoundId::RoundStart,
        SoundId::RoundWin,
        SoundId::MatchWin,
        SoundId::CardPick,
        SoundId::Spawn,
        SoundId::SawHit,
        SoundId::SawGrind,
        SoundId::BoxHit,
        SoundId::MetalHit,
        SoundId::BoxBreak,
        SoundId::BoxLand,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SoundId::Shot => "shot",
            SoundId::Impact => "impact",
            SoundId::Hit => "hit",
            SoundId::Block => "block",
            SoundId::Parry => "parry",
            SoundId::Kill => "kill",
            SoundId::Explode => "explode",
            SoundId::Zap => "zap",
            SoundId::Jump => "jump",
            SoundId::Land => "land",
            SoundId::Fizzle => "fizzle",
            SoundId::Heal => "heal",
            SoundId::Status => "status",
            SoundId::Dash => "dash",
            SoundId::Pulse => "pulse",
            SoundId::Deploy => "deploy",
            SoundId::Shatter => "shatter",
            SoundId::Rewind => "rewind",
            SoundId::Sparkle => "sparkle",
            SoundId::UiMove => "ui_move",
            SoundId::UiConfirm => "ui_confirm",
            SoundId::UiBack => "ui_back",
            SoundId::RoundStart => "round_start",
            SoundId::RoundWin => "round_win",
            SoundId::MatchWin => "match_win",
            SoundId::CardPick => "card_pick",
            SoundId::Spawn => "spawn",
            SoundId::SawHit => "saw_hit",
            SoundId::SawGrind => "saw_grind",
            SoundId::BoxHit => "box_hit",
            SoundId::MetalHit => "metal_hit",
            SoundId::BoxBreak => "box_break",
            SoundId::BoxLand => "box_land",
        }
    }
}

/// One synthesized sound: mono PCM at [`SR`], peak-normalised to 0.9.
pub struct Sound {
    pub samples: Vec<f32>,
}

impl Sound {
    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / SRF
    }
}

/// The whole bank, indexed by `SoundId as usize`.
pub struct Bank {
    pub sounds: Vec<Sound>,
}

impl Bank {
    pub fn generate() -> Self {
        let sounds = SoundId::ALL.iter().map(|&id| Sound { samples: normalise(render(id)) }).collect();
        Self { sounds }
    }

    pub fn get(&self, id: SoundId) -> &Sound {
        &self.sounds[id as usize]
    }

    pub fn bytes(&self) -> usize {
        self.sounds.iter().map(|s| s.samples.len() * 4).sum()
    }
}

fn normalise(mut v: Vec<f32>) -> Vec<f32> {
    // 2 ms fade-in/out so no sound starts or ends with a click.
    let fade = (SRF * 0.002) as usize;
    let n = v.len();
    for i in 0..fade.min(n) {
        let k = i as f32 / fade as f32;
        v[i] *= k;
        v[n - 1 - i] *= k;
    }
    let peak = v.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 1e-6 {
        let g = 0.9 / peak;
        v.iter_mut().for_each(|s| *s *= g);
    }
    v
}

// ---------------------------------------------------------------- building blocks

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        // xorshift32: deterministic, cheap, good enough for audio noise.
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// One-pole low-pass.
struct Lp {
    y: f32,
}

impl Lp {
    fn run(&mut self, x: f32, cutoff: f32) -> f32 {
        let a = 1.0 - (-TAU * cutoff.clamp(10.0, SRF * 0.45) / SRF).exp();
        self.y += (x - self.y) * a;
        self.y
    }
}

/// Chamberlin state-variable filter (band-pass output, `q` ~ 0.5..10).
struct Svf {
    low: f32,
    band: f32,
}

impl Svf {
    fn band(&mut self, x: f32, cutoff: f32, q: f32) -> f32 {
        let f = 2.0 * (std::f32::consts::PI * cutoff.clamp(20.0, SRF * 0.2) / SRF).sin();
        let high = x - self.low - self.band / q;
        self.band += f * high;
        self.low += f * self.band;
        self.band
    }
}

fn len(secs: f32) -> usize {
    (secs * SRF) as usize
}

fn t_of(i: usize) -> f32 {
    i as f32 / SRF
}

/// Exponential decay envelope with a short linear attack.
fn env(t: f32, attack: f32, decay: f32) -> f32 {
    if t < attack { t / attack.max(1e-5) } else { (-(t - attack) / decay.max(1e-5)).exp() }
}

/// Sine sweep: frequency moves exponentially from `f0` to `f1` with time constant `k` seconds.
fn sweep(f0: f32, f1: f32, t: f32, k: f32) -> f32 {
    f1 + (f0 - f1) * (-t / k).exp()
}

fn square(phase: f32) -> f32 {
    if phase.fract() < 0.5 { 1.0 } else { -1.0 }
}

fn saw(phase: f32) -> f32 {
    phase.fract() * 2.0 - 1.0
}

/// A sequence of short tones (`(freq, start, dur)`) as soft sine+octave bells.
fn chime(notes: &[(f32, f32, f32)], total: f32, bright: f32) -> Vec<f32> {
    let n = len(total);
    let mut out = vec![0.0; n];
    for &(f, start, dur) in notes {
        let s = len(start);
        for (i, o) in out.iter_mut().enumerate().skip(s) {
            let t = t_of(i - s);
            if t > dur * 4.0 {
                break;
            }
            let e = env(t, 0.004, dur);
            *o += e * ((TAU * f * t).sin() + bright * (TAU * f * 2.0 * t).sin() * (-t / (dur * 0.4)).exp());
        }
    }
    out
}

// ---------------------------------------------------------------- the sounds

fn render(id: SoundId) -> Vec<f32> {
    let mut nz = Noise(0x9E37_79B9 ^ (id as u32 + 1).wrapping_mul(0x85EB_CA6B));
    let mut lp = Lp { y: 0.0 };
    let mut bp = Svf { low: 0.0, band: 0.0 };
    match id {
        // A "pew": square blip diving in pitch plus a noise click at the front.
        SoundId::Shot => {
            let mut ph = 0.0;
            (0..len(0.11))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(1500.0, 300.0, t, 0.02) / SRF;
                    let tone = lp.run(square(ph), 5000.0) * env(t, 0.001, 0.035);
                    tone * 0.7 + nz.next() * env(t, 0.0005, 0.006) * 0.6
                })
                .collect()
        }
        // Wall impact: very short band-passed noise tick.
        SoundId::Impact => (0..len(0.06))
            .map(|i| {
                let t = t_of(i);
                bp.band(nz.next(), sweep(4200.0, 1800.0, t, 0.02), 3.0) * env(t, 0.0005, 0.012)
            })
            .collect(),
        // Player hit: punchy body thump plus a noise smack.
        SoundId::Hit => {
            let mut ph = 0.0;
            (0..len(0.22))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(240.0, 55.0, t, 0.04) / SRF;
                    (TAU * ph).sin() * env(t, 0.001, 0.07) + lp.run(nz.next(), 2500.0) * env(t, 0.0005, 0.02) * 1.5
                })
                .collect()
        }
        // Block: metallic clank (inharmonic partials).
        SoundId::Block => (0..len(0.35))
            .map(|i| {
                let t = t_of(i);
                let p = [(523.0, 1.0, 0.09), (1371.0, 0.6, 0.06), (2219.0, 0.45, 0.04), (3307.0, 0.3, 0.03)];
                let tone: f32 = p.iter().map(|&(f, a, d)| a * (TAU * f * t).sin() * env(t, 0.0005, d)).sum();
                tone + bp.band(nz.next(), 3000.0, 2.0) * env(t, 0.0003, 0.008)
            })
            .collect(),
        // Parry: bright rising FM "shing".
        SoundId::Parry => (0..len(0.45))
            .map(|i| {
                let t = t_of(i);
                let f = sweep(900.0, 1900.0, t, 0.05);
                let m = (TAU * f * 2.01 * t).sin() * 2.5 * env(t, 0.0, 0.08);
                (TAU * f * t + m).sin() * env(t, 0.002, 0.14)
            })
            .collect(),
        // Kill: low boom, noise burst through a closing low-pass, and a crackle tail.
        SoundId::Kill => {
            let mut ph = 0.0;
            (0..len(1.0))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(160.0, 38.0, t, 0.12) / SRF;
                    let sub = (TAU * ph).sin() * env(t, 0.002, 0.25);
                    let n = nz.next();
                    let body = lp.run(n, sweep(6000.0, 300.0, t, 0.12)) * env(t, 0.001, 0.22) * 1.8;
                    let crackle = if nz.next() > 0.985 { n * env(t, 0.05, 0.25) } else { 0.0 };
                    sub + body + crackle * 0.8
                })
                .collect()
        }
        // Card explosion: like the kill boom, shorter and less sub.
        SoundId::Explode => {
            let mut ph = 0.0;
            (0..len(0.6))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(120.0, 45.0, t, 0.08) / SRF;
                    (TAU * ph).sin() * env(t, 0.001, 0.12) * 0.7
                        + lp.run(nz.next(), sweep(5000.0, 400.0, t, 0.08)) * env(t, 0.0008, 0.13) * 1.6
                })
                .collect()
        }
        // Zap: buzzy saw that jumps pitch every few ms.
        SoundId::Zap => {
            let mut ph = 0.0;
            let mut f = 600.0;
            (0..len(0.18))
                .map(|i| {
                    if i % 240 == 0 {
                        f = 400.0 + (nz.next() * 0.5 + 0.5) * 900.0;
                    }
                    let t = t_of(i);
                    ph += f / SRF;
                    lp.run(saw(ph), 3500.0) * env(t, 0.001, 0.06)
                })
                .collect()
        }
        // Jump: soft rising chirp.
        SoundId::Jump => {
            let mut ph = 0.0;
            (0..len(0.12))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(260.0, 620.0, t, 0.04) / SRF;
                    (TAU * ph).sin() * env(t, 0.003, 0.045)
                })
                .collect()
        }
        // Landing: muffled low thud.
        SoundId::Land => {
            let mut ph = 0.0;
            (0..len(0.12))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(140.0, 60.0, t, 0.03) / SRF;
                    (TAU * ph).sin() * env(t, 0.001, 0.035) + lp.run(nz.next(), 700.0) * env(t, 0.0005, 0.02)
                })
                .collect()
        }
        // Fizzle: tiny high pop.
        SoundId::Fizzle => (0..len(0.05))
            .map(|i| {
                let t = t_of(i);
                (TAU * sweep(2400.0, 1200.0, t, 0.01) * t).sin() * env(t, 0.0005, 0.01)
            })
            .collect(),
        // Heal: rising major arpeggio.
        SoundId::Heal => chime(&[(523.25, 0.0, 0.08), (659.25, 0.06, 0.08), (783.99, 0.12, 0.12)], 0.55, 0.3),
        // Status (slow / burn / freeze): airy band-passed noise swell.
        SoundId::Status => (0..len(0.35))
            .map(|i| {
                let t = t_of(i);
                let e = (t / 0.06).min(1.0) * (-(t / 0.12)).exp();
                bp.band(nz.next(), sweep(5500.0, 2500.0, t, 0.1), 6.0) * e
            })
            .collect(),
        // Dash: whoosh (noise with a band-pass sweep up then down).
        SoundId::Dash => (0..len(0.3))
            .map(|i| {
                let t = t_of(i);
                let f = 400.0 + 3000.0 * (std::f32::consts::PI * (t / 0.3)).sin();
                bp.band(nz.next(), f, 2.5) * (std::f32::consts::PI * (t / 0.3)).sin()
            })
            .collect(),
        // Gravity / nullify pulse: deep wobbling "wub".
        SoundId::Pulse => {
            let mut ph = 0.0;
            (0..len(0.7))
                .map(|i| {
                    let t = t_of(i);
                    let f = sweep(220.0, 50.0, t, 0.2) * (1.0 + 0.15 * (TAU * 9.0 * t).sin());
                    ph += f / SRF;
                    lp.run(saw(ph), 900.0) * env(t, 0.01, 0.3)
                })
                .collect()
        }
        // Deploy: two-tone square beep.
        SoundId::Deploy => {
            let mut ph = 0.0;
            (0..len(0.16))
                .map(|i| {
                    let t = t_of(i);
                    ph += if t < 0.06 { 880.0 } else { 1320.0 } / SRF;
                    lp.run(square(ph), 3000.0) * if t < 0.06 { 1.0 } else { env(t - 0.06, 0.0, 0.04) }
                })
                .collect()
        }
        // Shatter: glassy noise burst plus scattered high partials.
        SoundId::Shatter => (0..len(0.5))
            .map(|i| {
                let t = t_of(i);
                let glass: f32 = [2637.0, 3520.0, 4186.0, 5274.0]
                    .iter()
                    .enumerate()
                    .map(|(k, &f)| (TAU * f * t).sin() * env(t, 0.0, 0.05 + 0.03 * k as f32))
                    .sum();
                glass * 0.4 + bp.band(nz.next(), 6000.0, 1.5) * env(t, 0.0005, 0.05)
            })
            .collect(),
        // Rewind: falling then rising warble.
        SoundId::Rewind => {
            let mut ph = 0.0;
            (0..len(0.5))
                .map(|i| {
                    let t = t_of(i);
                    let f = 300.0 + 500.0 * ((t / 0.5) * 2.0 - 1.0).abs();
                    ph += f * (1.0 + 0.05 * (TAU * 30.0 * t).sin()) / SRF;
                    (TAU * ph).sin() * (std::f32::consts::PI * (t / 0.5)).sin()
                })
                .collect()
        }
        // Mod effect: sparkle of quick high notes.
        SoundId::Sparkle => chime(&[(1567.98, 0.0, 0.04), (2093.0, 0.03, 0.04), (2637.0, 0.06, 0.06)], 0.35, 0.2),
        SoundId::UiMove => (0..len(0.04))
            .map(|i| {
                let t = t_of(i);
                (TAU * 1800.0 * t).sin() * env(t, 0.0005, 0.008)
            })
            .collect(),
        SoundId::UiConfirm => chime(&[(987.77, 0.0, 0.05), (1318.5, 0.05, 0.08)], 0.35, 0.25),
        SoundId::UiBack => chime(&[(880.0, 0.0, 0.05), (587.33, 0.05, 0.07)], 0.3, 0.2),
        SoundId::RoundStart => chime(&[(659.25, 0.0, 0.06), (659.25, 0.12, 0.06), (987.77, 0.24, 0.16)], 0.9, 0.35),
        SoundId::RoundWin => chime(&[(523.25, 0.0, 0.1), (659.25, 0.1, 0.1), (783.99, 0.2, 0.1), (1046.5, 0.3, 0.3)], 1.4, 0.4),
        SoundId::MatchWin => chime(
            &[
                (392.0, 0.0, 0.12),
                (523.25, 0.12, 0.12),
                (659.25, 0.24, 0.12),
                (783.99, 0.36, 0.2),
                (659.25, 0.6, 0.1),
                (783.99, 0.72, 0.1),
                (1046.5, 0.84, 0.5),
            ],
            2.6,
            0.45,
        ),
        // Card pick: paper flip (short noise) into a warm chord.
        SoundId::CardPick => {
            let mut v = chime(&[(523.25, 0.04, 0.2), (659.25, 0.04, 0.2), (783.99, 0.04, 0.2)], 0.9, 0.2);
            for (i, s) in v.iter_mut().enumerate().take(len(0.05)) {
                *s += bp.band(nz.next(), 2500.0, 1.0) * env(t_of(i), 0.002, 0.015) * 2.0;
            }
            v
        }
        // Spawn: a rising shimmer that "materialises" the player.
        SoundId::Spawn => {
            let mut ph = 0.0;
            (0..len(0.5))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(180.0, 960.0, t, 0.12) / SRF;
                    let swell = (t / 0.08).min(1.0) * (-(t / 0.16)).exp();
                    let tone = (TAU * ph).sin() + 0.35 * (TAU * ph * 2.0).sin() + 0.2 * (TAU * ph * 3.01).sin();
                    let air = bp.band(nz.next(), sweep(800.0, 6000.0, t, 0.1), 4.0);
                    tone * swell * 0.6 + air * swell * 0.8
                })
                .collect()
        }
        // Sawblade hits a player: metal screech plus a body thump.
        SoundId::SawHit => {
            let (mut ph, mut th) = (0.0, 0.0);
            (0..len(0.4))
                .map(|i| {
                    let t = t_of(i);
                    let f = 820.0 + 160.0 * (TAU * 31.0 * t).sin();
                    ph += f / SRF;
                    th += sweep(200.0, 60.0, t, 0.03) / SRF;
                    let screech = lp.run(saw(ph) + 0.6 * saw(ph * 1.51), 4500.0) * env(t, 0.002, 0.11);
                    let grit = bp.band(nz.next(), 3500.0, 2.0) * env(t, 0.001, 0.06);
                    screech * 0.7 + grit * 1.2 + (TAU * th).sin() * env(t, 0.001, 0.05)
                })
                .collect()
        }
        // Sawblade chewing a crate: short gritty buzz.
        SoundId::SawGrind => {
            let mut ph = 0.0;
            (0..len(0.13))
                .map(|i| {
                    let t = t_of(i);
                    ph += 420.0 / SRF;
                    let e = (t / 0.01).min(1.0) * (-(t / 0.04)).exp();
                    (bp.band(nz.next(), 2600.0, 1.5) * 1.4 + saw(ph) * 0.3) * e
                })
                .collect()
        }
        // Shot into a wooden crate: hollow knock.
        SoundId::BoxHit => (0..len(0.14))
            .map(|i| {
                let t = t_of(i);
                let knock = bp.band(nz.next(), 620.0, 9.0) * env(t, 0.0005, 0.03);
                knock * 2.0 + (TAU * 210.0 * t).sin() * env(t, 0.0005, 0.025) * 0.6
            })
            .collect(),
        // Shot into a steel block: short bright ping.
        SoundId::MetalHit => (0..len(0.3))
            .map(|i| {
                let t = t_of(i);
                let p = [(1240.0, 1.0, 0.07), (3130.0, 0.5, 0.04), (4870.0, 0.3, 0.025)];
                let tone: f32 = p.iter().map(|&(f, a, d)| a * (TAU * f * t).sin() * env(t, 0.0003, d)).sum();
                tone + bp.band(nz.next(), 5000.0, 2.0) * env(t, 0.0002, 0.004)
            })
            .collect(),
        // Crate breaks: a few splintering knocks over a crunchy noise burst.
        SoundId::BoxBreak => {
            let cracks = [(0.0, 540.0), (0.035, 760.0), (0.07, 430.0), (0.12, 900.0), (0.18, 620.0)];
            let mut bps = [(); 5].map(|_| Svf { low: 0.0, band: 0.0 });
            (0..len(0.55))
                .map(|i| {
                    let t = t_of(i);
                    let n = nz.next();
                    let mut s = lp.run(n, sweep(4000.0, 600.0, t, 0.08)) * env(t, 0.001, 0.09) * 1.2;
                    for (k, &(at, f)) in cracks.iter().enumerate() {
                        if t >= at {
                            s += bps[k].band(n, f, 8.0) * env(t - at, 0.0005, 0.035) * 1.6;
                        }
                    }
                    s + (TAU * sweep(140.0, 50.0, t, 0.04) * t).sin() * env(t, 0.001, 0.06) * 0.5
                })
                .collect()
        }
        // Heavy box lands: low thud.
        SoundId::BoxLand => {
            let mut ph = 0.0;
            (0..len(0.3))
                .map(|i| {
                    let t = t_of(i);
                    ph += sweep(110.0, 38.0, t, 0.04) / SRF;
                    (TAU * ph).sin() * env(t, 0.001, 0.07) + lp.run(nz.next(), 500.0) * env(t, 0.0005, 0.03) * 1.5
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_is_complete_finite_and_normalised() {
        let bank = Bank::generate();
        assert_eq!(bank.sounds.len(), SoundId::COUNT);
        for (i, s) in bank.sounds.iter().enumerate() {
            let id = SoundId::ALL[i];
            assert_eq!(id as usize, i, "ALL is in enum order");
            assert!(!s.samples.is_empty(), "{} is empty", id.name());
            assert!(s.samples.iter().all(|x| x.is_finite()), "{} has NaN/inf", id.name());
            let peak = s.samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!((peak - 0.9).abs() < 1e-3, "{} peak {peak}", id.name());
            assert!(s.seconds() <= 3.0, "{} is {} s", id.name(), s.seconds());
            // Starts and ends at silence (no clicks).
            assert!(s.samples[0].abs() < 1e-3 && s.samples[s.samples.len() - 1].abs() < 1e-3, "{} clicks", id.name());
        }
        assert!(bank.bytes() < 4 << 20, "bank {} bytes", bank.bytes());
    }

    #[test]
    fn bank_is_deterministic() {
        let a = Bank::generate();
        let b = Bank::generate();
        for (x, y) in a.sounds.iter().zip(&b.sounds) {
            assert_eq!(x.samples, y.samples);
        }
    }
}
