//! The real-time mixer: a fixed voice pool with per-category caps, priority
//! stealing, a sidechain duck, bus volumes and a peak limiter.
//!
//! The mixer runs on the audio thread (or offline in tests). It never
//! allocates after construction: voices are a fixed array, commands arrive
//! through a bounded channel, and the bank is shared read-only.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::ambient::SawHum;
use crate::music::{Mood, Music};
use crate::synth::{Bank, SR, SoundId};

/// Audible voices. A stolen voice fades out over a few ms in one of the
/// extra [`FADE_SLOTS`], so stealing never clicks.
pub const MAX_VOICES: usize = 32;
const FADE_SLOTS: usize = 8;
const SLOTS: usize = MAX_VOICES + FADE_SLOTS;
/// Samples (at the output rate) a stolen voice takes to fade out.
const FADE_SAMPLES: f32 = 128.0;

/// Voice-limiting group. Each has its own cap; together they fill [`MAX_VOICES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Category {
    /// Gunfire.
    Weapon,
    /// Bullets hitting walls, fizzles.
    Impact,
    /// Bullets hitting players, blocks, parries.
    Hit,
    /// Kills, explosions, pulses, shatters.
    Big,
    /// Movement and abilities (jump, land, dash, heal, ...).
    Player,
    /// Menus and round jingles (never stolen by gameplay).
    Ui,
}

impl Category {
    pub const COUNT: usize = 6;

    pub const fn cap(self) -> u8 {
        match self {
            Category::Weapon => 6,
            Category::Impact => 5,
            Category::Hit => 6,
            Category::Big => 6,
            Category::Player => 5,
            Category::Ui => 4,
        }
    }
}

/// Output bus (each has its own volume).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Bus {
    Sfx,
    Ui,
}

/// Bus volume slots in [`Command::Volumes`].
pub const VOL_MASTER: usize = 0;
pub const VOL_SFX: usize = 1;
pub const VOL_UI: usize = 2;
pub const VOL_MUSIC: usize = 3;

/// One voice request.
#[derive(Clone, Copy, Debug)]
pub struct Play {
    pub sound: SoundId,
    /// Linear gain (1 = the bank's normalised level).
    pub gain: f32,
    /// Playback rate multiplier (1 = original pitch).
    pub pitch: f32,
    /// -1 = left, 1 = right.
    pub pan: f32,
    pub cat: Category,
    pub bus: Bus,
    /// This voice ducks the rest of the SFX bus briefly (kills, big blasts).
    pub duck: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Play(Play),
    /// Master, SFX, UI, music (linear 0..1; see `VOL_*`).
    Volumes([f32; 4]),
    /// Fades out every sound effect and the saw hum (music keeps playing).
    StopAll,
    /// Change the music; it fades out and back in on the new mood.
    Music(Mood),
    /// Fight intensity 0..1 (layers fade in as it rises).
    MusicIntensity(f32),
    /// Pick this match's tune.
    MusicSeed(u32),
    /// Sawblade ambience: gain 0..1, pan -1..1.
    Hum {
        gain: f32,
        pan: f32,
    },
}

/// Counters shared with the game thread (relaxed atomics; for the overlay and tests).
#[derive(Default)]
pub struct SharedStats {
    pub active: AtomicU32,
    pub played: AtomicU64,
    pub stolen: AtomicU64,
    pub dropped: AtomicU64,
    /// Peak absolute output since the last read (f32 bits).
    pub peak: AtomicU32,
    pub frames: AtomicU64,
}

impl SharedStats {
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed))
    }
}

#[derive(Clone, Copy)]
struct Voice {
    on: bool,
    sound: u8,
    cat: u8,
    bus: u8,
    ducks: bool,
    pos: f32,
    step: f32,
    len: f32,
    gl: f32,
    gr: f32,
    gain: f32,
    /// 1 = playing; < 1 = fading out after being stolen (doesn't count toward caps).
    fade: f32,
}

impl Voice {
    const OFF: Voice =
        Voice { on: false, sound: 0, cat: 0, bus: 0, ducks: false, pos: 0.0, step: 1.0, len: 0.0, gl: 0.0, gr: 0.0, gain: 0.0, fade: 1.0 };

    fn audible(&self) -> bool {
        self.on && self.fade >= 1.0
    }

    /// Rough current loudness: gain times the fraction left (every sound decays).
    fn loudness(&self) -> f32 {
        self.gain * (1.0 - self.pos / self.len.max(1.0))
    }
}

pub struct Mixer {
    bank: Arc<Bank>,
    out_rate: f32,
    voices: [Voice; SLOTS],
    cat_count: [u8; Category::COUNT],
    vol_target: [f32; 4],
    vol: [f32; 4],
    music: Music,
    hum: SawHum,
    duck: f32,
    duck_release: f32,
    limiter: f32,
    limiter_release: f32,
    stats: Arc<SharedStats>,
}

impl Mixer {
    pub fn new(bank: Arc<Bank>, out_rate: u32, stats: Arc<SharedStats>) -> Self {
        let r = out_rate.max(8000) as f32;
        Self {
            bank,
            out_rate: r,
            voices: [Voice::OFF; SLOTS],
            cat_count: [0; Category::COUNT],
            vol_target: [1.0; 4],
            vol: [1.0; 4],
            music: Music::new(out_rate),
            hum: SawHum::new(out_rate),
            duck: 0.0,
            duck_release: (-1.0 / (0.22 * r)).exp(),
            limiter: 1.0,
            limiter_release: (-1.0 / (0.15 * r)).exp(),
            stats,
        }
    }

    pub fn out_rate(&self) -> u32 {
        self.out_rate as u32
    }

    pub fn stats(&self) -> &Arc<SharedStats> {
        &self.stats
    }

    /// Audible voices (excluding fading ones).
    pub fn active(&self) -> usize {
        self.voices.iter().filter(|v| v.audible()).count()
    }

    pub fn active_in(&self, cat: Category) -> u8 {
        self.cat_count[cat as usize]
    }

    pub fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Play(p) => self.play(p),
            Command::Volumes(v) => self.vol_target = v.map(|x| x.clamp(0.0, 1.0)),
            Command::StopAll => {
                for v in self.voices.iter_mut().filter(|v| v.audible()) {
                    v.fade = 0.999; // fade out, no click
                }
                self.cat_count = [0; Category::COUNT];
                self.hum.stop();
            }
            Command::Music(m) => self.music.set_mood(m),
            Command::MusicIntensity(i) => self.music.set_intensity(i),
            Command::MusicSeed(s) => self.music.set_seed(s),
            Command::Hum { gain, pan } => self.hum.set(gain, pan),
        }
    }

    fn total_audible(&self) -> usize {
        self.cat_count.iter().map(|&c| c as usize).sum()
    }

    fn quietest(&self, cat: Option<u8>) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, v) in self.voices.iter().enumerate() {
            if !v.audible() || cat.is_some_and(|c| c != v.cat) || v.cat == Category::Ui as u8 && cat.is_none() {
                continue;
            }
            let l = v.loudness();
            if best.is_none_or(|(_, b)| l < b) {
                best = Some((i, l));
            }
        }
        best.map(|(i, _)| i)
    }

    fn play(&mut self, p: Play) {
        let Some(sound) = self.bank.sounds.get(p.sound as usize) else { return };
        if p.gain.is_nan() || p.gain <= 1e-4 || !p.pitch.is_finite() || !p.pan.is_finite() {
            return;
        }
        let c = p.cat as usize;
        // Voice limiting: a full category steals its own quietest voice; a full pool
        // steals the quietest gameplay voice overall. A new sound quieter than
        // the victim is dropped instead (a faint impact never cuts a kill).
        let victim = if self.cat_count[c] >= p.cat.cap() {
            self.quietest(Some(p.cat as u8))
        } else if self.total_audible() >= MAX_VOICES {
            self.quietest(None)
        } else {
            None
        };
        let must_steal = self.cat_count[c] >= p.cat.cap() || self.total_audible() >= MAX_VOICES;
        if must_steal {
            match victim {
                Some(v) if self.voices[v].loudness() <= p.gain => {
                    let old = self.voices[v].cat as usize;
                    self.voices[v].fade = 0.999;
                    self.cat_count[old] = self.cat_count[old].saturating_sub(1);
                    self.stats.stolen.fetch_add(1, Ordering::Relaxed);
                }
                _ => {
                    self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            }
        }
        // A physical slot: free, else the most-faded fading voice.
        let slot = match self.voices.iter().position(|v| !v.on) {
            Some(s) => s,
            None => {
                let mut best = 0;
                for (i, v) in self.voices.iter().enumerate() {
                    if !v.audible() && (self.voices[best].audible() || v.fade < self.voices[best].fade) {
                        best = i;
                    }
                }
                if self.voices[best].audible() {
                    self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                best
            }
        };
        // Equal-power pan.
        let a = (p.pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
        self.voices[slot] = Voice {
            on: true,
            sound: p.sound as u8,
            cat: p.cat as u8,
            bus: p.bus as u8,
            ducks: p.duck,
            pos: 0.0,
            step: p.pitch.clamp(0.25, 4.0) * SR as f32 / self.out_rate,
            len: sound.samples.len() as f32,
            gl: a.cos() * p.gain,
            gr: a.sin() * p.gain,
            gain: p.gain,
            fade: 1.0,
        };
        self.cat_count[c] += 1;
        if p.duck {
            self.duck = 1.0;
        }
        self.stats.played.fetch_add(1, Ordering::Relaxed);
    }

    /// Mix into `out` (interleaved, `channels` per frame). Overwrites `out`.
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let frames = out.len() / ch;
        out.fill(0.0);
        // Bus volumes ramp once per block (blocks are a few ms: no zipper noise).
        for k in 0..4 {
            self.vol[k] += (self.vol_target[k] - self.vol[k]) * 0.5;
        }
        let bus_gain = [self.vol[VOL_MASTER] * self.vol[VOL_SFX], self.vol[VOL_MASTER] * self.vol[VOL_UI]];
        let fade_step = 1.0 / FADE_SAMPLES;
        let bank = &self.bank;
        // Per-frame sidechain duck value for this block (computed once; cheap and smooth enough).
        let duck_gain = 1.0 - 0.45 * self.duck;
        for v in self.voices.iter_mut().filter(|v| v.on) {
            let samples = &bank.sounds[v.sound as usize].samples;
            let g = bus_gain[v.bus as usize] * if v.ducks || v.bus == Bus::Ui as u8 { 1.0 } else { duck_gain };
            let last = samples.len().saturating_sub(1);
            for f in 0..frames {
                let i = v.pos as usize;
                if i >= last || v.fade <= 0.0 {
                    if v.fade >= 1.0 {
                        // Finished naturally: release its category slot.
                        let c = v.cat as usize;
                        self.cat_count[c] = self.cat_count[c].saturating_sub(1);
                    }
                    *v = Voice::OFF;
                    break;
                }
                let fr = v.pos - i as f32;
                let s = samples[i] + (samples[i + 1] - samples[i]) * fr;
                let fade = if v.fade < 1.0 {
                    v.fade -= fade_step;
                    v.fade.max(0.0)
                } else {
                    1.0
                };
                let s = s * g * fade;
                if ch >= 2 {
                    out[f * ch] += s * v.gl;
                    out[f * ch + 1] += s * v.gr;
                } else {
                    out[f] += s * (v.gl + v.gr) * std::f32::consts::FRAC_1_SQRT_2;
                }
                v.pos += v.step;
            }
        }
        // Music and ambience: streamed synths, not voices (never stolen, never capped).
        // Music sits under the duck like the SFX bus, so kills punch through it.
        let music_gain = self.vol[VOL_MASTER] * self.vol[VOL_MUSIC] * duck_gain;
        let hum_gain = bus_gain[Bus::Sfx as usize] * duck_gain;
        for f in 0..frames {
            let (ml, mr) = self.music.next_frame();
            let (hl, hr) = self.hum.next_frame();
            let (l, r) = (ml * music_gain + hl * hum_gain, mr * music_gain + hr * hum_gain);
            if ch >= 2 {
                out[f * ch] += l;
                out[f * ch + 1] += r;
            } else {
                out[f] += (l + r) * std::f32::consts::FRAC_1_SQRT_2;
            }
        }
        // Duck release and the peak limiter (instant attack, ~150 ms release), then a hard clamp.
        let mut peak = f32::from_bits(self.stats.peak.load(Ordering::Relaxed));
        for f in 0..frames {
            let frame = &mut out[f * ch..f * ch + ch];
            let p = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let want = if p * self.limiter > 0.95 { 0.95 / p } else { 1.0 };
            if want < self.limiter {
                self.limiter = want;
            } else {
                self.limiter = want + (self.limiter - want) * self.limiter_release;
            }
            for s in frame.iter_mut() {
                *s = (*s * self.limiter).clamp(-1.0, 1.0);
                peak = peak.max(s.abs());
            }
        }
        self.duck *= self.duck_release.powi(frames as i32);
        // Multi-channel devices: copy L/R only; extra channels stay silent.
        self.stats.peak.store(peak.to_bits(), Ordering::Relaxed);
        self.stats.active.store(self.total_audible() as u32, Ordering::Relaxed);
        self.stats.frames.fetch_add(frames as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer() -> Mixer {
        Mixer::new(Arc::new(Bank::generate()), 48_000, Arc::new(SharedStats::default()))
    }

    fn play(sound: SoundId, cat: Category, gain: f32) -> Command {
        Command::Play(Play { sound, gain, pitch: 1.0, pan: 0.0, cat, bus: Bus::Sfx, duck: false })
    }

    #[test]
    fn categories_are_capped_and_total_fits_the_pool() {
        let total: usize = [Category::Weapon, Category::Impact, Category::Hit, Category::Big, Category::Player, Category::Ui]
            .iter()
            .map(|c| c.cap() as usize)
            .sum();
        assert_eq!(total, MAX_VOICES);
        let mut m = mixer();
        for _ in 0..1000 {
            m.handle(play(SoundId::Impact, Category::Impact, 0.5));
        }
        assert_eq!(m.active_in(Category::Impact), Category::Impact.cap());
        assert_eq!(m.active(), Category::Impact.cap() as usize);
    }

    #[test]
    fn quiet_sounds_never_steal_loud_ones() {
        let mut m = mixer();
        for _ in 0..Category::Big.cap() {
            m.handle(play(SoundId::Kill, Category::Big, 1.0));
        }
        let stolen = m.stats.stolen.load(Ordering::Relaxed);
        m.handle(play(SoundId::Explode, Category::Big, 0.1));
        assert_eq!(m.stats.stolen.load(Ordering::Relaxed), stolen, "a faint blast must not cut a kill");
        assert_eq!(m.stats.dropped.load(Ordering::Relaxed), 1);
        m.handle(play(SoundId::Explode, Category::Big, 1.0));
        assert_eq!(m.stats.stolen.load(Ordering::Relaxed), stolen + 1);
        assert_eq!(m.active_in(Category::Big), Category::Big.cap());
    }

    #[test]
    fn voices_finish_and_release_their_slots() {
        let mut m = mixer();
        m.handle(play(SoundId::Fizzle, Category::Impact, 1.0));
        assert_eq!(m.active(), 1);
        let mut buf = vec![0.0; 2 * 4800];
        m.render(&mut buf, 2); // 100 ms > fizzle length
        assert_eq!(m.active(), 0);
        assert_eq!(m.active_in(Category::Impact), 0);
        assert!(buf.iter().any(|s| s.abs() > 0.01));
    }

    #[test]
    fn output_never_clips_under_a_flood() {
        let mut m = mixer();
        let mut buf = vec![0.0; 2 * 512];
        let mut peak = 0.0f32;
        for k in 0..200 {
            for s in SoundId::ALL {
                m.handle(play(s, Category::Big, 4.0)); // absurd gain on purpose
            }
            m.render(&mut buf, 2);
            assert!(buf.iter().all(|s| s.is_finite()), "block {k}");
            peak = buf.iter().fold(peak, |p, s| p.max(s.abs()));
        }
        assert!(peak <= 1.0, "peak {peak}");
        assert!(m.active() <= MAX_VOICES);
    }

    #[test]
    fn stolen_voices_fade_instead_of_clicking() {
        let mut m = mixer();
        for _ in 0..Category::Hit.cap() {
            m.handle(play(SoundId::Block, Category::Hit, 1.0));
        }
        let mut buf = vec![0.0; 2 * 256];
        m.render(&mut buf, 2);
        let before = buf[buf.len() - 2];
        m.handle(play(SoundId::Block, Category::Hit, 1.0));
        m.render(&mut buf, 2);
        // The first sample after the steal is continuous with the previous block.
        assert!((buf[0] - before).abs() < 0.2, "jump {} -> {}", before, buf[0]);
    }

    #[test]
    fn mono_and_multichannel_outputs_work() {
        for ch in [1, 2, 6] {
            let mut m = mixer();
            m.handle(play(SoundId::Hit, Category::Hit, 1.0));
            let mut buf = vec![0.0; ch * 1024];
            m.render(&mut buf, ch);
            assert!(buf.iter().any(|s| s.abs() > 0.01), "{ch} channels");
            if ch > 2 {
                assert!(buf.chunks(ch).all(|f| f[2..].iter().all(|s| *s == 0.0)));
            }
        }
    }

    #[test]
    fn music_and_hum_follow_their_volumes() {
        let mut m = mixer();
        m.handle(Command::Music(Mood::Fight));
        m.handle(Command::MusicIntensity(1.0));
        m.handle(Command::Hum { gain: 1.0, pan: 0.0 });
        let mut buf = vec![0.0; 2 * 4800];
        let mut loud = 0.0f32;
        for _ in 0..20 {
            m.render(&mut buf, 2);
            loud = buf.iter().fold(loud, |p, s| p.max(s.abs()));
        }
        assert!(loud > 0.02, "music + hum audible ({loud})");
        m.handle(Command::Volumes([1.0, 0.0, 1.0, 0.0]));
        for _ in 0..10 {
            m.render(&mut buf, 2);
        }
        assert!(buf.iter().all(|s| s.abs() < 1e-3), "muted music and SFX bus are silent");
        m.handle(Command::Volumes([1.0, 1.0, 1.0, 1.0]));
        m.handle(Command::StopAll);
        m.handle(Command::Music(Mood::Off));
        for _ in 0..40 {
            m.render(&mut buf, 2);
        }
        assert!(buf.iter().all(|s| s.abs() < 1e-3), "music off and hum stopped");
    }

    #[test]
    fn resampling_keeps_duration() {
        // A 44.1 kHz device plays a 48 kHz sound in the same wall time.
        let mut m = Mixer::new(Arc::new(Bank::generate()), 44_100, Arc::new(SharedStats::default()));
        m.handle(play(SoundId::Shot, Category::Weapon, 1.0));
        let secs = m.bank.get(SoundId::Shot).seconds();
        let mut buf = vec![0.0; 2];
        let mut frames = 0;
        while m.active() > 0 && frames < 100_000 {
            m.render(&mut buf, 2);
            frames += 1;
        }
        let played = frames as f32 / 44_100.0;
        assert!((played - secs).abs() < 0.002, "{played} vs {secs}");
    }
}
