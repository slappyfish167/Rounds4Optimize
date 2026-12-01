//! Stackshot audio: procedural sounds and music, voice limiting, rollback-safe event feed.
//!
//! Cosmetic only. The sim never reads anything from here. Sounds come from the
//! same one-way [`VisualEvent`] stream the VFX consume (see ARCHITECTURE.md §6
//! and NETCODE.md), so a muzzle flash and its "pew" fire from one event.
//!
//! Three layers keep 10,000 impacts from becoming 10,000 sounds:
//!
//! 1. **Per-frame merging** ([`Audio::consume`]): events of the same sound in
//!    one frame land in one bucket. A bucket becomes at most `per_frame`
//!    voices (1-2), louder with `log2(count)` and panned across the spread.
//! 2. **Rate gate**: each sound has a minimum retrigger interval; buckets wait
//!    (and keep merging) until it has passed.
//! 3. **Voice pool** ([`mixer::Mixer`]): 32 voices with per-category caps;
//!    a full category steals its quietest voice, and a new sound quieter than
//!    every candidate is dropped instead.
//!
//! Rollback: the netplay layer already drops visual events it has seen
//! (`EventDedupe` by stable id); audio keeps its own dedupe as well, and drops
//! events whose tick is more than [`STALE_TICKS`] behind the present (a
//! rollback that changes an outcome 200 ms ago shouldn't play it now).
//! A sound that was already played for a mispredicted tick can't be unplayed:
//! sounds are short, so that is accepted (as for VFX).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod ambient;
#[cfg(feature = "device")]
pub mod device;
pub mod mixer;
pub mod music;
pub mod synth;

use std::sync::Arc;
use std::sync::atomic::Ordering;
#[cfg(feature = "device")]
use std::sync::mpsc::{SyncSender, TrySendError};

use ss_core::dedupe::EventDedupe;
use ss_sim::events::{VisualEvent, VisualKind};

use glam::Vec2;
pub use mixer::{Bus, Category, Command, MAX_VOICES, Mixer, Play, SharedStats};
pub use music::Mood;
pub use synth::{Bank, SoundId};

/// Events older than this many 120 Hz ticks (~125 ms) are not played.
pub const STALE_TICKS: u64 = 15;

/// Per-sound playback rules.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub cat: Category,
    pub gain: f32,
    /// Minimum seconds between two triggers of this sound.
    pub interval: f32,
    /// Voices one frame's bucket may become.
    pub per_frame: u8,
    /// Random pitch variation (+-fraction).
    pub jitter: f32,
    pub duck: bool,
}

const fn r(cat: Category, gain: f32, interval: f32, per_frame: u8, jitter: f32) -> Rule {
    Rule { cat, gain, interval, per_frame, jitter, duck: false }
}

pub const fn rule(id: SoundId) -> Rule {
    use Category::*;
    match id {
        SoundId::Shot => r(Weapon, 0.32, 0.03, 2, 0.08),
        SoundId::Impact => r(Impact, 0.2, 0.035, 2, 0.15),
        SoundId::Hit => r(Hit, 0.6, 0.04, 2, 0.08),
        SoundId::Block => r(Hit, 0.45, 0.05, 1, 0.06),
        SoundId::Parry => r(Hit, 0.65, 0.05, 1, 0.04),
        SoundId::Kill => Rule { duck: true, ..r(Big, 1.0, 0.0, 2, 0.05) },
        SoundId::Explode => r(Big, 0.55, 0.06, 2, 0.1),
        SoundId::Zap => r(Big, 0.35, 0.06, 1, 0.1),
        SoundId::Jump => r(Player, 0.28, 0.05, 1, 0.05),
        SoundId::Land => r(Player, 0.32, 0.05, 1, 0.08),
        SoundId::Fizzle => r(Impact, 0.13, 0.04, 1, 0.2),
        SoundId::Heal => r(Player, 0.45, 0.15, 1, 0.0),
        SoundId::Status => r(Player, 0.3, 0.1, 1, 0.1),
        SoundId::Dash => r(Player, 0.5, 0.05, 1, 0.05),
        SoundId::Pulse => Rule { duck: true, ..r(Big, 0.75, 0.1, 1, 0.03) },
        SoundId::Deploy => r(Player, 0.22, 0.05, 1, 0.0),
        SoundId::Shatter => r(Big, 0.5, 0.06, 2, 0.08),
        SoundId::Rewind => r(Player, 0.4, 0.2, 1, 0.0),
        SoundId::Sparkle => r(Player, 0.35, 0.06, 1, 0.1),
        SoundId::UiMove => r(Ui, 0.3, 0.02, 1, 0.0),
        SoundId::UiConfirm => r(Ui, 0.45, 0.05, 1, 0.0),
        SoundId::UiBack => r(Ui, 0.4, 0.05, 1, 0.0),
        SoundId::RoundStart => r(Ui, 0.5, 0.3, 1, 0.0),
        SoundId::RoundWin => r(Ui, 0.6, 0.5, 1, 0.0),
        SoundId::MatchWin => r(Ui, 0.7, 1.0, 1, 0.0),
        SoundId::CardPick => r(Ui, 0.55, 0.1, 1, 0.0),
        SoundId::Spawn => r(Player, 0.4, 0.04, 2, 0.06),
        SoundId::SawHit => r(Hit, 0.7, 0.08, 1, 0.06),
        SoundId::SawGrind => r(Impact, 0.22, 0.09, 1, 0.12),
        SoundId::BoxHit => r(Impact, 0.3, 0.035, 2, 0.12),
        SoundId::MetalHit => r(Impact, 0.22, 0.04, 2, 0.1),
        SoundId::BoxBreak => r(Big, 0.6, 0.05, 2, 0.1),
        SoundId::BoxLand => r(Player, 0.5, 0.06, 2, 0.1),
    }
}

/// Which sound a visual event makes, and its gain / pitch multipliers from `magnitude`.
pub fn sound_for(e: &VisualEvent) -> (SoundId, f32, f32) {
    let m = if e.magnitude.is_finite() { e.magnitude.max(0.0) } else { 0.0 };
    match e.kind {
        VisualKind::Muzzle => {
            // magnitude = bullets in the shot: bigger volleys are louder and a bit lower.
            let l = (m.max(1.0)).log2();
            (SoundId::Shot, (1.0 + 0.15 * l).min(1.6), 1.0 / (1.0 + 0.05 * l))
        }
        VisualKind::Impact => (SoundId::Impact, 1.0, 1.0),
        VisualKind::Hit => (SoundId::Hit, (m / 25.0).powf(0.4).clamp(0.5, 1.5), 1.0),
        VisualKind::Block => (SoundId::Block, (m / 25.0).powf(0.4).clamp(0.6, 1.3), 1.0),
        VisualKind::Parry => (SoundId::Parry, 1.0, 1.0),
        VisualKind::Kill => (SoundId::Kill, (0.85 + m / 120.0).min(1.4), (1.0 - m / 600.0).clamp(0.8, 1.0)),
        VisualKind::Explode => {
            let k = (m / 2.5).max(0.05);
            (SoundId::Explode, k.sqrt().clamp(0.5, 1.4), (1.0 / k.sqrt()).clamp(0.7, 1.4))
        }
        VisualKind::Zap => (SoundId::Zap, 1.0, 1.0),
        VisualKind::Land => (SoundId::Land, 1.0, 1.0),
        VisualKind::Jump => (SoundId::Jump, 1.0, 1.0),
        VisualKind::Fizzle => (SoundId::Fizzle, 1.0, 1.0),
        VisualKind::Heal => (SoundId::Heal, 1.0, 1.0),
        VisualKind::Status => (SoundId::Status, 1.0, 1.0 + 0.08 * m.min(3.0)),
        VisualKind::Dash => (SoundId::Dash, 1.0, 1.0),
        VisualKind::Pulse => {
            let k = (m / 6.0).max(0.1);
            (SoundId::Pulse, k.sqrt().clamp(0.6, 1.3), (1.0 / k.sqrt()).clamp(0.7, 1.3))
        }
        VisualKind::Deploy => (SoundId::Deploy, 1.0, 1.0),
        VisualKind::Shatter => (SoundId::Shatter, 1.0, 1.0),
        VisualKind::Rewind => (SoundId::Rewind, 1.0, 1.0),
        VisualKind::Custom => (SoundId::Sparkle, 1.0, 1.0),
    }
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    count: u32,
    gain: f32,
    pitch: f32,
    pan_sum: f32,
    pan_min: f32,
    pan_max: f32,
}

/// Game-side counters.
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioStats {
    pub events_in: u64,
    pub deduped: u64,
    pub stale: u64,
    /// Events folded into another event's voice.
    pub merged: u64,
    pub sent: u64,
    pub queue_full: u64,
}

enum Output {
    #[cfg(feature = "device")]
    Device { _out: device::DeviceOut, tx: SyncSender<Command> },
    /// Mixer owned by the caller's thread (tests, `--audio-dump`).
    Offline(Box<Mixer>),
    /// No device: everything is accounted for but nothing is mixed.
    Null,
}

/// Linear volumes; 0..1. Stored in settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volumes {
    pub master: f32,
    pub sfx: f32,
    pub ui: f32,
    pub music: f32,
}

impl Default for Volumes {
    fn default() -> Self {
        Self { master: 0.8, sfx: 0.9, ui: 0.8, music: 0.6 }
    }
}

/// Saws and props the event classifier can match against.
pub const SCENE_SAWS: usize = 32;
pub const SCENE_PROPS: usize = 256;

/// What a prop is made of (decides the hit / break sound).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropKind {
    Crate,
    Barrel,
    Steel,
}

/// A cosmetic snapshot of the map's moving parts, refreshed each frame by the
/// game. The sim emits generic `Impact` / `Shatter` events for sawblades and
/// boxes; matching an event's position against this snapshot picks a saw,
/// wood or metal sound instead, without the sim having to know about audio.
#[derive(Clone)]
pub struct Scene {
    saws: [(Vec2, f32); SCENE_SAWS],
    n_saws: usize,
    props: [(Vec2, Vec2, PropKind); SCENE_PROPS],
    n_props: usize,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            saws: [(Vec2::ZERO, 0.0); SCENE_SAWS],
            n_saws: 0,
            props: [(Vec2::ZERO, Vec2::ZERO, PropKind::Crate); SCENE_PROPS],
            n_props: 0,
        }
    }
}

impl Scene {
    pub fn clear(&mut self) {
        self.n_saws = 0;
        self.n_props = 0;
    }

    /// Saw centre and radius (extra saws past [`SCENE_SAWS`] are ignored).
    pub fn add_saw(&mut self, centre: Vec2, radius: f32) {
        if self.n_saws < SCENE_SAWS {
            self.saws[self.n_saws] = (centre, radius);
            self.n_saws += 1;
        }
    }

    /// Prop bounds (live props only, plus ones that just broke this frame).
    pub fn add_prop(&mut self, min: Vec2, max: Vec2, kind: PropKind) {
        if self.n_props < SCENE_PROPS {
            self.props[self.n_props] = (min, max, kind);
            self.n_props += 1;
        }
    }

    fn near_saw(&self, p: Vec2, slack: f32) -> bool {
        self.saws[..self.n_saws].iter().any(|&(c, r)| c.distance_squared(p) <= (r + slack) * (r + slack))
    }

    fn prop_at(&self, p: Vec2, slack: f32) -> Option<PropKind> {
        self.props[..self.n_props]
            .iter()
            .find(|&&(lo, hi, _)| p.x >= lo.x - slack && p.x <= hi.x + slack && p.y >= lo.y - slack && p.y <= hi.y + slack)
            .map(|p| p.2)
    }

    fn prop_centred(&self, p: Vec2) -> Option<PropKind> {
        self.props[..self.n_props].iter().find(|&&(lo, hi, _)| ((lo + hi) * 0.5).distance_squared(p) < 0.09).map(|p| p.2)
    }

    /// Refine the generic sound for an event using the map snapshot.
    pub fn refine(&self, e: &VisualEvent, base: (SoundId, f32, f32)) -> (SoundId, f32, f32) {
        let m = if e.magnitude.is_finite() { e.magnitude } else { 0.0 };
        match e.kind {
            // Saw events carry the saw's radius (or 0.5 for grinding a box); bullets are much smaller.
            VisualKind::Impact if m >= 0.45 && self.near_saw(e.pos, 0.6) => {
                if e.owner == 7 {
                    (SoundId::SawGrind, 1.0, 1.0)
                } else {
                    (SoundId::SawHit, 1.0, 1.0)
                }
            }
            VisualKind::Impact => match self.prop_at(e.pos, 0.35) {
                Some(PropKind::Steel) => (SoundId::MetalHit, 1.0, 1.0),
                Some(_) => (SoundId::BoxHit, 1.0, 1.0),
                None => base,
            },
            VisualKind::Shatter => match self.prop_centred(e.pos) {
                Some(PropKind::Barrel) => (SoundId::BoxBreak, 1.0, 0.8),
                Some(_) => (SoundId::BoxBreak, 1.0, 1.0),
                None => base,
            },
            _ => base,
        }
    }
}

pub struct Audio {
    out: Output,
    shared: Arc<SharedStats>,
    dedupe: EventDedupe,
    buckets: [Bucket; SoundId::COUNT],
    since: [f32; SoundId::COUNT],
    rng: u32,
    arena_cx: f32,
    arena_half: f32,
    pub stats: AudioStats,
    pub description: String,
    /// Map snapshot for picking saw / box sounds (see [`Scene`]).
    pub scene: Scene,
    music_sent: (Mood, f32, u32),
    hum_sent: (f32, f32),
}

impl Audio {
    fn with(out: Output, shared: Arc<SharedStats>, description: String) -> Self {
        Self {
            out,
            shared,
            dedupe: EventDedupe::new(8192),
            buckets: [Bucket::default(); SoundId::COUNT],
            since: [f32::MAX; SoundId::COUNT],
            rng: 0x1234_5678,
            arena_cx: 16.0,
            arena_half: 16.0,
            stats: AudioStats::default(),
            description,
            scene: Scene::default(),
            music_sent: (Mood::Off, -1.0, 0),
            hum_sent: (-1.0, 0.0),
        }
    }

    /// Open the default output device; falls back to a silent null output (with a reason).
    pub fn open() -> Self {
        let shared = Arc::new(SharedStats::default());
        #[cfg(feature = "device")]
        {
            let bank = Arc::new(Bank::generate());
            match device::open(bank, shared.clone()) {
                Ok((d, tx)) => {
                    let desc = format!("{} {} Hz x{}", d.name, d.rate, d.channels);
                    return Self::with(Output::Device { _out: d, tx }, shared, desc);
                }
                Err(e) => return Self::with(Output::Null, shared, format!("no audio ({e})")),
            }
        }
        #[allow(unreachable_code)]
        Self::with(Output::Null, shared, "no audio (built without the `device` feature)".into())
    }

    /// Silent: no device, no mixer.
    pub fn null() -> Self {
        Self::with(Output::Null, Arc::new(SharedStats::default()), "audio off".into())
    }

    /// A mixer on this thread; pull samples with [`Audio::render_offline`].
    pub fn offline(rate: u32) -> Self {
        let shared = Arc::new(SharedStats::default());
        let m = Mixer::new(Arc::new(Bank::generate()), rate, shared.clone());
        Self::with(Output::Offline(Box::new(m)), shared, format!("offline mixer {rate} Hz"))
    }

    pub fn is_live(&self) -> bool {
        !matches!(self.out, Output::Null)
    }

    /// Stereo pan maps the arena's width to -0.85..0.85.
    pub fn set_arena(&mut self, width: f32) {
        self.arena_cx = width * 0.5;
        self.arena_half = (width * 0.5).max(1.0);
    }

    pub fn set_volumes(&mut self, v: Volumes) {
        self.send(Command::Volumes([v.master, v.sfx, v.ui, v.music]));
    }

    /// Music mood (sent only when it changes).
    pub fn set_music(&mut self, m: Mood) {
        if self.music_sent.0 != m {
            self.music_sent.0 = m;
            self.send(Command::Music(m));
        }
    }

    /// Fight intensity 0..1 (sent when it moves by more than 2%).
    pub fn set_intensity(&mut self, i: f32) {
        let i = if i.is_finite() { i.clamp(0.0, 1.0) } else { 0.0 };
        if (self.music_sent.1 - i).abs() > 0.02 {
            self.music_sent.1 = i;
            self.send(Command::MusicIntensity(i));
        }
    }

    /// Pick the tune for this match.
    pub fn seed_music(&mut self, seed: u32) {
        if self.music_sent.2 != seed {
            self.music_sent.2 = seed;
            self.send(Command::MusicSeed(seed));
        }
    }

    /// Sawblade ambience: `gain` 0..1 at world x position `x`.
    pub fn set_saw_hum(&mut self, gain: f32, x: f32) {
        let pan = self.pan_of(x);
        if (self.hum_sent.0 - gain).abs() > 0.01 || (self.hum_sent.1 - pan).abs() > 0.03 {
            self.hum_sent = (gain, pan);
            self.send(Command::Hum { gain, pan });
        }
    }

    /// Fade out everything (back to the menu, new match).
    pub fn stop_all(&mut self) {
        self.buckets = [Bucket::default(); SoundId::COUNT];
        self.hum_sent = (0.0, 0.0);
        self.send(Command::StopAll);
    }

    fn rand(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    fn pan_of(&self, x: f32) -> f32 {
        if !x.is_finite() {
            return 0.0;
        }
        ((x - self.arena_cx) / self.arena_half).clamp(-1.0, 1.0) * 0.85
    }

    /// Feed one tick's (already netplay-deduped) visual events. `present` is the
    /// newest simulated tick; events from ticks long before it are dropped.
    pub fn consume(&mut self, events: &[VisualEvent], present: u64) {
        ss_core::zone!("audio consume");
        for e in events {
            self.stats.events_in += 1;
            let tick = e.id >> 24;
            if present.saturating_sub(tick) > STALE_TICKS {
                self.stats.stale += 1;
                continue;
            }
            if !self.dedupe.insert(e.id) {
                self.stats.deduped += 1;
                continue;
            }
            let (id, gain, pitch) = self.scene.refine(e, sound_for(e));
            let pan = self.pan_of(e.pos.x);
            self.add(id, gain, pitch, pan);
        }
    }

    /// Queue a sound at a world x position (gameplay sounds the sim doesn't emit, e.g. round jingles).
    pub fn play_at(&mut self, id: SoundId, gain: f32, x: f32) {
        let pan = self.pan_of(x);
        self.add(id, gain, 1.0, pan);
    }

    /// Queue a centred UI sound.
    pub fn ui(&mut self, id: SoundId) {
        self.add(id, 1.0, 1.0, 0.0);
    }

    fn add(&mut self, id: SoundId, gain: f32, pitch: f32, pan: f32) {
        let b = &mut self.buckets[id as usize];
        if b.count == 0 {
            *b = Bucket { count: 0, gain, pitch, pan_sum: 0.0, pan_min: pan, pan_max: pan };
        } else {
            self.stats.merged += 1;
            if gain > b.gain {
                b.gain = gain;
                b.pitch = pitch;
            }
            b.pan_min = b.pan_min.min(pan);
            b.pan_max = b.pan_max.max(pan);
        }
        b.count += 1;
        b.pan_sum += pan;
    }

    /// Once per frame: turn ready buckets into voices.
    pub fn update(&mut self, dt: f32) {
        ss_core::zone!("audio update");
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        for i in 0..SoundId::COUNT {
            self.since[i] = (self.since[i] + dt).min(1e6);
            let b = self.buckets[i];
            let id = synth::SoundId::ALL[i];
            let r = rule(id);
            if b.count == 0 || self.since[i] < r.interval {
                continue;
            }
            self.since[i] = 0.0;
            self.buckets[i].count = 0;
            // Many merged events: louder (log), capped; the limiter handles the rest.
            let boost = (1.0 + 0.3 * (b.count as f32).log2()).min(2.0);
            let gain = r.gain * b.gain * boost;
            let avg = b.pan_sum / b.count as f32;
            let voices = if b.count >= 2 { r.per_frame.max(1) } else { 1 };
            for k in 0..voices {
                let pan = if k == 0 {
                    avg
                } else if (b.pan_max - avg).abs() > (avg - b.pan_min).abs() {
                    b.pan_max
                } else {
                    b.pan_min
                };
                let pitch = b.pitch * (1.0 + r.jitter * self.rand());
                let g = if k == 0 { gain } else { gain * 0.6 };
                self.send(Command::Play(Play { sound: id, gain: g, pitch, pan, cat: r.cat, bus: bus_of(r.cat), duck: r.duck }));
            }
        }
        ss_core::plot!("audio voices", self.shared.active.load(Ordering::Relaxed));
    }

    fn send(&mut self, c: Command) {
        if matches!(c, Command::Play(_)) {
            self.stats.sent += 1;
        }
        match &mut self.out {
            #[cfg(feature = "device")]
            Output::Device { tx, .. } => {
                if let Err(TrySendError::Full(_)) = tx.try_send(c) {
                    self.stats.queue_full += 1;
                }
            }
            Output::Offline(m) => m.handle(c),
            Output::Null => {}
        }
    }

    /// Offline mode: mix the next `out.len() / 2` stereo frames. Silence otherwise.
    pub fn render_offline(&mut self, out: &mut [f32]) {
        match &mut self.out {
            Output::Offline(m) => m.render(out, 2),
            _ => out.fill(0.0),
        }
    }

    pub fn offline_rate(&self) -> Option<u32> {
        match &self.out {
            Output::Offline(m) => Some(m.out_rate()),
            _ => None,
        }
    }

    pub fn shared(&self) -> &SharedStats {
        &self.shared
    }

    /// Overlay line.
    pub fn line(&self) -> String {
        let s = &self.shared;
        format!(
            "audio: {} | voices {:>2}/{MAX_VOICES} played {} stolen {} dropped {} | events {} merged {} dedupe {} stale {}",
            self.description,
            s.active.load(Ordering::Relaxed),
            s.played.load(Ordering::Relaxed),
            s.stolen.load(Ordering::Relaxed),
            s.dropped.load(Ordering::Relaxed),
            self.stats.events_in,
            self.stats.merged,
            self.stats.deduped,
            self.stats.stale
        )
    }
}

fn bus_of(c: Category) -> Bus {
    if c == Category::Ui { Bus::Ui } else { Bus::Sfx }
}

/// Write interleaved stereo f32 as a 16-bit PCM WAV (for `--audio-dump`).
pub fn write_wav(path: &std::path::Path, rate: u32, stereo: &[f32]) -> std::io::Result<()> {
    use std::io::Write;
    let data_len = (stereo.len() * 2) as u32;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&2u16.to_le_bytes())?;
    f.write_all(&rate.to_le_bytes())?;
    f.write_all(&(rate * 4).to_le_bytes())?;
    f.write_all(&4u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for s in stereo {
        f.write_all(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())?;
    }
    f.flush()
}
