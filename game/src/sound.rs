//! Game-side sound the sim doesn't emit as visual events: round start / win
//! jingles, match win, card-pick and vote cursor ticks, spawn shimmers, box
//! landings, the sawblade hum, and the music (mood, intensity, per-match tune).
//! Everything here is read from the world (cosmetic, read-only), so it works
//! the same offline, in netplay and in the attract-mode demo behind the menu,
//! and none of it can change the simulation.

use ss_audio::{Audio, Mood, PropKind, SoundId};
use ss_sim::world::RoundPhase;
use ss_sim::{MAX_PLAYERS, World};

/// Props tracked for landing thuds (more than any built-in map has).
const TRACKED_PROPS: usize = 256;
/// Falling speed (m/s) a box must have had for its landing to thud.
const LAND_SPEED: f32 = 6.0;

pub struct Cues {
    last: Option<Key>,
    alive: [bool; MAX_PLAYERS],
    prop_vy: [f32; TRACKED_PROPS],
    matches: u32,
    seeded: bool,
}

impl Default for Cues {
    fn default() -> Self {
        Self { last: None, alive: [false; MAX_PLAYERS], prop_vy: [0.0; TRACKED_PROPS], matches: 0, seeded: false }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Fighting(u32),
    Ending(u32),
    Picking { round: u32, picker: u8, cursor: u8, chosen: bool },
    Voting { round: u32, cursors: [u8; MAX_PLAYERS], votes: [u8; MAX_PLAYERS], result: bool },
    MatchOver,
}

impl Cues {
    /// A new world: forget the old one and pick a new tune on the next observe.
    pub fn reset(&mut self) {
        self.last = None;
        self.alive = [false; MAX_PLAYERS];
        self.prop_vy = [0.0; TRACKED_PROPS];
        self.matches = self.matches.wrapping_add(1);
        self.seeded = false;
    }

    /// Once per frame. `menu`: the title menu is up over the attract demo.
    pub fn observe(&mut self, world: &World, audio: &mut Audio, menu: bool) {
        if !self.seeded {
            self.seeded = true;
            audio.seed_music(tune_seed(world, self.matches));
        }
        self.scene(world, audio);
        self.music(world, audio, menu);
        self.boxes(world, audio);
        self.spawns(world, audio);
        self.phase(world, audio);
    }

    /// Map snapshot that turns generic impacts into saw / wood / metal sounds,
    /// and the saw hum (louder with more saws and with players close to one).
    fn scene(&mut self, world: &World, audio: &mut Audio) {
        audio.scene.clear();
        let t = world.round_ticks as f32;
        let fighting = matches!(world.phase, RoundPhase::Fighting | RoundPhase::Ending { .. });
        let (mut close_max, mut wsum, mut xsum) = (0.0f32, 0.0f32, 0.0f32);
        for saw in &world.map.saws {
            let c = saw.pos(t);
            audio.scene.add_saw(c, saw.radius);
            let mut d2 = f32::MAX;
            for p in world.players.iter().filter(|p| p.alive) {
                d2 = d2.min(p.pos.distance_squared(c));
            }
            let near = (saw.radius + 3.0) * (saw.radius + 3.0);
            let close = if d2.is_finite() { near / (near + d2) } else { 0.0 };
            close_max = close_max.max(close);
            let w = 0.2 + close;
            wsum += w;
            xsum += w * c.x;
        }
        for p in world.props.iter().filter(|p| p.alive) {
            let kind = if p.steel {
                PropKind::Steel
            } else if p.barrel {
                PropKind::Barrel
            } else {
                PropKind::Crate
            };
            audio.scene.add_prop(p.rect.min, p.rect.max, kind);
        }
        let n = world.map.saws.len();
        if fighting && n > 0 {
            let gain = (0.22 * (n as f32).sqrt() + 0.6 * close_max).min(1.0);
            audio.set_saw_hum(gain, xsum / wsum.max(1e-3));
        } else {
            audio.set_saw_hum(0.0, world.map.size.x * 0.5);
        }
    }

    fn music(&self, world: &World, audio: &mut Audio, menu: bool) {
        let mood = if menu {
            Mood::Menu
        } else {
            match world.phase {
                RoundPhase::Fighting | RoundPhase::Ending { .. } => Mood::Fight,
                RoundPhase::Picking(_) | RoundPhase::Voting(_) => Mood::Pick,
                RoundPhase::MatchOver { .. } => Mood::Victory,
            }
        };
        audio.set_music(mood);
        if mood == Mood::Fight {
            audio.set_intensity(intensity(world));
        }
    }

    /// Heavy boxes thud when they land after a real fall.
    fn boxes(&mut self, world: &World, audio: &mut Audio) {
        for (k, p) in world.props.iter().enumerate().take(TRACKED_PROPS) {
            let was = std::mem::replace(&mut self.prop_vy[k], p.vel.y);
            if p.alive && p.dynamic && -was > LAND_SPEED && p.vel.y.abs() < 0.5 {
                let gain = ((-was - LAND_SPEED) / 8.0 + 0.5).clamp(0.5, 1.3);
                audio.play_at(SoundId::BoxLand, gain, p.rect.center().x);
            }
        }
    }

    /// Spawn shimmer for everyone at round start and for each respawn after.
    fn spawns(&mut self, world: &World, audio: &mut Audio) {
        let round_start = matches!(world.phase, RoundPhase::Fighting)
            && self.last.is_some_and(|k| k != Key::Fighting(world.round))
            && world.round_ticks < 30;
        for (i, p) in world.players.iter().enumerate().take(MAX_PLAYERS) {
            let was = std::mem::replace(&mut self.alive[i], p.alive);
            if p.alive && (round_start || (!was && matches!(world.phase, RoundPhase::Fighting))) {
                audio.play_at(SoundId::Spawn, 1.0, p.pos.x);
            }
        }
    }

    fn phase(&mut self, world: &World, audio: &mut Audio) {
        let key = match world.phase {
            RoundPhase::Fighting => Key::Fighting(world.round),
            RoundPhase::Ending { .. } => Key::Ending(world.round),
            RoundPhase::Picking(ps) => {
                Key::Picking { round: world.round, picker: ps.picker, cursor: ps.cursor, chosen: ps.chosen.is_some() }
            }
            RoundPhase::Voting(vs) => Key::Voting { round: world.round, cursors: vs.cursors, votes: vs.votes, result: vs.result.is_some() },
            RoundPhase::MatchOver { .. } => Key::MatchOver,
        };
        let Some(prev) = self.last.replace(key) else { return };
        if prev == key {
            return;
        }
        match (prev, key) {
            (_, Key::Fighting(r)) if prev != Key::Fighting(r) => audio.ui(SoundId::RoundStart),
            (_, Key::Ending(_)) => audio.ui(SoundId::RoundWin),
            (_, Key::MatchOver) => audio.ui(SoundId::MatchWin),
            (Key::Picking { round, picker, cursor, chosen: false }, Key::Picking { round: r2, picker: p2, cursor: c2, chosen })
                if round == r2 && picker == p2 =>
            {
                if chosen {
                    audio.ui(SoundId::CardPick);
                } else if cursor != c2 {
                    audio.ui(SoundId::UiMove);
                }
            }
            (Key::Voting { round, cursors, votes, result: false }, Key::Voting { round: r2, cursors: c2, votes: v2, result })
                if round == r2 =>
            {
                if result {
                    audio.ui(SoundId::CardPick);
                } else if votes != v2 {
                    audio.ui(SoundId::UiConfirm);
                } else if cursors != c2 {
                    audio.ui(SoundId::UiMove);
                }
            }
            _ => {}
        }
    }
}

/// 0..1: bullets in the air, the most-hurt player's health, and match point.
fn intensity(world: &World) -> f32 {
    let bullets = ((1.0 + world.projectiles.len() as f32).ln() / 601.0f32.ln()).min(1.0);
    let lowest = world.players.iter().filter(|p| p.alive).map(|p| p.hp / p.max_hp.max(1.0)).fold(1.0f32, f32::min);
    let to_win = world.ruleset.rounds_to_win as u32;
    let match_point = world.players.iter().any(|p| p.score + 1 >= to_win);
    0.15 + 0.45 * bullets + 0.3 * (1.0 - lowest.clamp(0.0, 1.0)) + if match_point { 0.15 } else { 0.0 }
}

/// A tune per match: the map's shape plus a match counter (render-side only).
fn tune_seed(world: &World, matches: u32) -> u32 {
    let mut h = 0x811C_9DC5u32;
    for v in [
        world.map.size.x.to_bits(),
        world.map.size.y.to_bits(),
        world.map.saws.len() as u32,
        world.props.len() as u32,
        world.players.len() as u32,
        matches,
    ] {
        h = (h ^ v).wrapping_mul(0x0100_0193);
    }
    h | 1
}
