//! HUD, perf overlay, card-pick and law-vote screens. Text goes into the
//! renderer's text batch; shapes (cards, panels, the picker's blob) into its
//! UI batch. Layout is in pixels, scaled by `u = height / 540`.

use std::fmt::Write;

use glam::Vec2;
use ss_render::Renderer;
use ss_render::color::{Style, hex};
use ss_render::text::TextBatch;
use ss_render::ui::{CardInst, XInst, uik};
use ss_sim::World;
use ss_sim::cards::{Card, CardAnim, CardKind, Icon, stat_line};
use ss_sim::laws::Law;
use ss_sim::world::{PICK_REVEAL, RoundPhase, VOTE_REVEAL, VOTE_TIME, Winner};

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

/// Accessibility / mode options for the HUD.
#[derive(Clone, Copy)]
pub struct HudOpts {
    /// Text size multiplier (1, 1.5, 2).
    pub scale: f32,
    /// "P1".."P16" tags above players.
    pub tags: bool,
    /// Attract demo behind the menu: no scores, no pick/vote screens.
    pub hidden: bool,
    /// Mod problems (shown in red even with the overlay off).
    pub mod_problems: usize,
    /// Touchscreen: hints say "tap" instead of naming keys.
    pub touch: bool,
}

impl Default for HudOpts {
    fn default() -> Self {
        Self { scale: 1.0, tags: false, hidden: false, mod_problems: 0, touch: false }
    }
}

/// Cosmetic menu animation state (hover easing, phase-change wipes).
pub struct MenuAnim {
    hover: [f32; 4],
    /// Phase (and picker) seen last frame; a change starts a wipe.
    phase_key: u16,
    /// Seconds since the current wipe started (>= WIPE_TIME: none).
    wipe_t: f32,
    wipe_col: [f32; 4],
}

impl Default for MenuAnim {
    fn default() -> Self {
        Self { hover: [0.0; 4], phase_key: u16::MAX, wipe_t: WIPE_TIME, wipe_col: [1.0; 4] }
    }
}

/// Length of the screen wipe between round phases (seconds).
const WIPE_TIME: f32 = 0.55;

fn phase_key(world: &World) -> u16 {
    match world.phase {
        RoundPhase::Fighting => 0,
        RoundPhase::Ending { .. } => 1,
        RoundPhase::Picking(ps) => 0x100 | ps.picker as u16,
        RoundPhase::Voting(_) => 3,
        RoundPhase::MatchOver { .. } => 4,
    }
}

impl MenuAnim {
    /// Start a colour wipe whenever the round phase (or the picker) changes,
    /// except Fighting -> Ending, which keeps the arena in view for the kill.
    fn track_phase(&mut self, world: &World, dt: f32) {
        self.wipe_t = (self.wipe_t + dt).min(WIPE_TIME);
        let key = phase_key(world);
        if key == self.phase_key {
            return;
        }
        let first = self.phase_key == u16::MAX;
        self.phase_key = key;
        if first || key == 1 {
            return;
        }
        self.wipe_t = 0.0;
        self.wipe_col = match world.phase {
            RoundPhase::Picking(ps) => owner(ps.picker as usize),
            RoundPhase::MatchOver { winner, .. } => winner_name(world, winner).1,
            RoundPhase::Voting(_) => [1.0, 0.75, 0.55, 1.0],
            _ => [0.86, 0.9, 1.0, 1.0],
        };
    }

    /// Wipe progress 0..1 (1 = finished).
    fn wipe(&self) -> f32 {
        (self.wipe_t / WIPE_TIME).clamp(0.0, 1.0)
    }

    fn ease(&mut self, cursor: Option<u8>, dt: f32) {
        let k = 1.0 - (-dt * 14.0).exp();
        for (i, h) in self.hover.iter_mut().enumerate() {
            let target = if cursor == Some(i as u8) { 1.0 } else { 0.0 };
            *h += (target - *h) * k;
        }
    }
}

const NAMES: [&str; ss_render::color::OWNER_COLORS] = Style::OWNER_NAMES;

fn name(i: usize) -> &'static str {
    NAMES[i % NAMES.len()]
}

fn owner(i: usize) -> [f32; 4] {
    hex(Style::owner(i))
}

/// Per-player scores in owner colours, centred in one row that always fits the
/// screen (64 px apart at 4 players, closer and smaller for big lobbies).
fn score_row(r: &mut Renderer, world: &World, y: f32, ui: f32, wf: f32, line: &mut String) {
    let n = world.players.len();
    let spacing = (64.0 * ui).min((wf - 32.0 * ui) / n.max(1) as f32);
    let scale = if spacing < 40.0 * ui { (ui * 1.5).round().max(1.0) } else { ui * 2.0 };
    for (i, p) in world.players.iter().enumerate() {
        line.clear();
        let _ = write!(line, "{}", p.score);
        let tw = TextBatch::width(line, scale);
        let x = wf * 0.5 + (i as f32 - (n as f32 - 1.0) * 0.5) * spacing - tw * 0.5;
        r.text.draw(x, y, scale, owner(i), line);
    }
}

/// Mirrors `GUN_REACH` in scene.wgsl: how far out from the body centre the gun is held.
const GUN_REACH: f32 = 0.80;

/// Ammo as little circles in a row locked just above each living player's gun,
/// turning with the aim (the row runs along the barrel, on the gun's top side):
/// filled for loaded rounds, hollow for spent ones; while reloading they refill
/// from the grip end. Big magazines (cards) show as many circles as fit, then a count.
fn ammo_pips(r: &mut Renderer, world: &World, alpha: f32, ui: f32) {
    const MAX_PIPS: u16 = 12;
    for (i, p) in world.players.iter().enumerate() {
        if !p.alive || p.cloak > 0.0 {
            continue;
        }
        let max = p.gun.ammo_max.max(1);
        let shown = max.min(MAX_PIPS);
        let loaded = if p.reload_timer > 0.0 {
            let k = 1.0 - p.reload_timer / p.gun.reload_time.max(0.01);
            ((k.clamp(0.0, 1.0) * shown as f32) as u16).min(shown)
        } else {
            // Spent rounds come off the muzzle end.
            (p.ammo as u32 * shown as u32).div_ceil(max as u32) as u16
        };
        let pos = p.prev.lerp(p.pos, alpha);
        let aim = if p.aim.length_squared() > 1e-6 { p.aim.normalize() } else { Vec2::X };
        // Same frame as the gun in scene.wgsl: `along` points down the barrel but
        // stays left-to-right on screen, `up` is the gun's top side.
        let flip = if aim.x < 0.0 { -1.0 } else { 1.0 };
        let up = Vec2::new(-aim.y, aim.x) * flip;
        let along = aim * flip;
        // Over the middle of the gun (receiver + barrel span 0.07 behind to 0.53 ahead).
        let anchor = pos + aim * (GUN_REACH + 0.36) + up * 0.25;
        let sp = r.world_to_screen(world, anchor);
        let dir = (r.world_to_screen(world, anchor + along) - sp).normalize_or(Vec2::X);
        let step = 9.0 * ui;
        let col = owner(i);
        // Pip k counts from the grip end, so with `along` flipped it starts on the other side.
        let first = -(shown as f32 - 1.0) * 0.5;
        for k in 0..shown {
            let slot = if flip > 0.0 { first + k as f32 } else { -(first + k as f32) };
            let c = sp + dir * slot * step;
            r.extras.ui.push(XInst {
                a: [c.x, c.y, 3.6 * ui, 3.6 * ui],
                b: if p.reload_timer > 0.0 { [col[0], col[1], col[2], 0.75] } else { col },
                c: [uik::MARKER, (k < loaded) as u8 as f32, 0.0, 0.0],
                d: [0.0; 4],
            });
        }
        if max > MAX_PIPS {
            let mut t = String::with_capacity(4);
            let _ = write!(t, "{}", p.ammo);
            // Past the muzzle end of the row.
            let end = sp + dir * flip * (-first + 1.0) * step;
            let tw = TextBatch::width(&t, ui);
            let tx = if flip > 0.0 { end.x } else { end.x - tw };
            r.text.draw(tx, end.y - 4.0 * ui, ui, col, &t);
        }
    }
}

/// Fight wins of a side toward its next round point (Teams: any member's count,
/// they all move together).
fn side_fight_wins(world: &World, w: Winner) -> u32 {
    match w {
        Winner::Player(p) => world.fight_wins.get(p as usize).copied().unwrap_or(0) as u32,
        Winner::Team(t) => world.players.iter().find(|p| p.team == t).map_or(0, |p| world.fight_wins[p.index as usize] as u32),
        Winner::Draw => 0,
    }
}

/// ROUNDS-style scoring: one small marker per fight a round point needs, filled
/// for the fights already won, in a column starting at (`x`, `y`) going right.
fn fight_pips(r: &mut Renderer, world: &World, won: u8, x: f32, y: f32, ui: f32, col: [f32; 4]) {
    let need = world.wins_per_point();
    if need < 2 {
        return;
    }
    for k in 0..need {
        r.extras.ui.push(XInst {
            a: [x + 5.0 * ui + k as f32 * 12.0 * ui, y, 4.5 * ui, 4.5 * ui],
            b: col,
            c: [uik::MARKER, (k < won) as u8 as f32, 0.0, 0.0],
            d: [0.0; 4],
        });
    }
}

/// Where player `p`'s vote marker sits under a card centred at `x`: one row for up
/// to 8 players, two rows of 8 for bigger lobbies.
fn marker_pos(p: usize, n: usize, x: f32, y: f32, u: f32) -> Vec2 {
    let per_row = n.min(8);
    let (row, col) = (p / per_row, p % per_row);
    let in_row = if n > per_row && row == n / per_row && !n.is_multiple_of(per_row) { n % per_row } else { per_row };
    Vec2::new(x + (col as f32 - (in_row as f32 - 1.0) * 0.5) * 22.0 * u, y + row as f32 * 18.0 * u)
}

/// Team colours: the owner palette for teams 1-4 (so they follow the colourblind
/// setting), then four more distinct hues.
fn team_color(t: u8) -> [f32; 4] {
    const MORE: [u32; 4] = [0xB07CFF, 0xFFFFFF, 0xFF7A3D, 0x3DFFA8];
    let t = t as usize % ss_sim::ruleset::MAX_TEAMS;
    if t < 4 { owner(t) } else { hex(MORE[t - 4]) }
}

/// "PINK" in free-for-all, "TEAM 2" with teams ("THE HORDE", "THE BOSS" in the
/// modes whose sides have names).
fn winner_name(world: &World, w: Winner) -> (String, [f32; 4]) {
    use ss_sim::ruleset::Mode;
    match (world.ruleset.mode, w) {
        (Mode::Survival, Winner::Team(0)) => ("THE HUMANS".into(), team_color(0)),
        (Mode::Survival, Winner::Team(_)) => ("THE HORDE".into(), [1.0, 0.35, 0.3, 1.0]),
        (Mode::LastStand, Winner::Team(0)) => ("THE BOSS".into(), owner(world.mode.boss as usize)),
        (Mode::LastStand, Winner::Team(_)) => ("THE CHALLENGERS".into(), [0.86, 0.9, 1.0, 1.0]),
        (_, Winner::Player(i)) => (name(i as usize).to_string(), owner(i as usize)),
        (_, Winner::Team(t)) => (format!("TEAM {}", t + 1), team_color(t)),
        (_, Winner::Draw) => ("NOBODY".to_string(), [1.0; 4]),
    }
}

/// Short name of a side (team id with teams, else a player).
fn side_name(world: &World, side: usize) -> (String, [f32; 4]) {
    if world.ruleset.teams() { (format!("TEAM {}", side + 1), team_color(side as u8)) } else { (format!("P{}", side + 1), owner(side)) }
}

/// The mode's live status under the scores: capture times, bombs, waves, the
/// boss's health, a mod mode's points and variables. Returns the next free y.
fn mode_status(r: &mut Renderer, world: &World, mut y: f32, ui: f32, line: &mut String) -> f32 {
    use ss_sim::ruleset::Mode;
    let grey = [0.86, 0.9, 1.0, 1.0];
    let m = &world.mode;
    // Per-side points (Hill capture seconds, or a mod mode's points), best first.
    let points_label = match (&world.mod_mode, world.ruleset.mode) {
        (Some(d), _) => d.points_label.clone(),
        (None, Mode::Hill) => Some("HOLD".to_string()),
        _ => None,
    };
    if let Some(label) = points_label {
        let mut sides: Vec<usize> = (0..ss_sim::MAX_PLAYERS).filter(|&s| m.points[s] >= 0.5).collect();
        sides.sort_by(|&a, &b| m.points[b].total_cmp(&m.points[a]).then(a.cmp(&b)));
        line.clear();
        let _ = write!(line, "{label}:");
        if world.ruleset.mode == Mode::Hill && world.mod_mode.is_none() {
            let _ = write!(line, " {} S TO WIN", world.capture_goal() as u32);
        }
        if sides.is_empty() {
            line.push_str(" -");
        }
        let lw = TextBatch::width(line, ui);
        // Label, then each side in its colour.
        let mut parts: Vec<(String, [f32; 4])> = vec![(line.clone(), grey)];
        for &s in sides.iter().take(5) {
            let (n, c) = side_name(world, s);
            parts.push((format!(" {n} {:.0}", m.points[s]), c));
        }
        let total: f32 = lw + parts[1..].iter().map(|(t, _)| TextBatch::width(t, ui)).sum::<f32>();
        let (w, _) = r.size();
        let mut x = w as f32 * 0.5 - total * 0.5;
        for (t, c) in &parts {
            r.text.draw(x, y, ui, *c, t);
            x += TextBatch::width(t, ui);
        }
        y += 14.0 * ui;
    }
    match world.ruleset.mode {
        Mode::Hill if world.ruleset.hill.zone_move_secs > 0 && world.map.zones.len() > 1 => {
            line.clear();
            let _ = write!(line, "ZONE MOVES IN {:.0} S", m.zone_timer.ceil());
            centered(r, y, ui, grey, line);
            y += 14.0 * ui;
        }
        Mode::Potato => {
            line.clear();
            line.push_str("BOMB:");
            let lw = TextBatch::width(line, ui);
            let mut parts: Vec<(String, [f32; 4])> = vec![(line.clone(), [1.0, 0.6, 0.3, 1.0])];
            for (i, p) in world.players.iter().enumerate() {
                if let Some(f) = world.bomb_fuse(i) {
                    parts.push((format!(" {} {:.1}S", name(p.index as usize), f), owner(i)));
                }
            }
            let total: f32 = lw + parts[1..].iter().map(|(t, _)| TextBatch::width(t, ui)).sum::<f32>();
            let (w, _) = r.size();
            let mut x = w as f32 * 0.5 - total * 0.5;
            for (t, c) in &parts {
                r.text.draw(x, y, ui, *c, t);
                x += TextBatch::width(t, ui);
            }
            y += 14.0 * ui;
        }
        Mode::Survival => {
            let s = &world.ruleset.survival;
            let horde = world.npc_range().filter(|&i| world.players[i].alive).count();
            line.clear();
            if m.wave > s.waves {
                line.push_str("ALL WAVES CLEARED");
            } else if m.wave_timer > 0.0 {
                let _ = write!(line, "WAVE {}/{} IN {:.0}   LIVES {}", m.wave, s.waves, m.wave_timer.ceil(), m.lives);
            } else {
                let _ = write!(line, "WAVE {}/{}   HORDE LEFT {horde}   LIVES {}", m.wave, s.waves, m.lives);
            }
            centered(r, y, ui, [1.0, 0.75, 0.55, 1.0], line);
            y += 14.0 * ui;
            if let Some(b) = world.players.get(m.boss as usize).filter(|b| b.alive) {
                y = health_bar(r, y, ui, "HORDE BOSS", b.hp / b.max_hp.max(1.0), [1.0, 0.35, 0.3, 1.0], line);
            }
        }
        Mode::LastStand => {
            if let Some(b) = world.players.get(m.boss as usize) {
                let label = format!("BOSS: {}", name(m.boss as usize));
                let frac = if b.alive { b.hp / b.max_hp.max(1.0) } else { 0.0 };
                y = health_bar(r, y, ui, &label, frac, owner(m.boss as usize), line);
            }
        }
        _ => {}
    }
    if let Some(d) = &world.mod_mode {
        for (label, var) in &d.var_labels {
            line.clear();
            let _ = write!(line, "{}: {:.0}", label.to_uppercase(), m.vars[*var as usize % ss_sim::world::MODE_VARS].ceil());
            centered(r, y, ui, grey, line);
            y += 14.0 * ui;
        }
    }
    y
}

/// A labelled health bar centred on screen; returns the next free y.
fn health_bar(r: &mut Renderer, y: f32, ui: f32, label: &str, frac: f32, col: [f32; 4], line: &mut String) -> f32 {
    let (w, _) = r.size();
    let cx = w as f32 * 0.5;
    let half = Vec2::new(110.0 * ui, 5.0 * ui);
    let at = Vec2::new(cx, y + 6.0 * ui);
    r.extras.ui.panel(at, half, [0.03, 0.035, 0.06, 0.85], [0.3, 0.32, 0.4, 1.0]);
    let fw = half.x * frac.clamp(0.0, 1.0);
    if fw > 0.5 {
        r.extras.ui.panel(Vec2::new(cx - half.x + fw, at.y), Vec2::new(fw, half.y - ui), col, col);
    }
    line.clear();
    line.push_str(label);
    let tw = TextBatch::width(line, ui);
    r.text.draw(cx - tw * 0.5, y + 14.0 * ui, ui, col, line);
    y + 28.0 * ui
}

/// `m:ss`.
fn clock(ticks: u32) -> String {
    let s = ticks.div_ceil(120);
    format!("{}:{:02}", s / 60, s % 60)
}

fn parse_hex(s: &str) -> [f32; 4] {
    u32::from_str_radix(s.trim_start_matches('#'), 16).map(hex).unwrap_or([0.7, 0.7, 0.8, 1.0])
}

pub(crate) fn wrap(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + word.len() > max {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn law_icon(l: Law) -> f32 {
    match l {
        Law::LowGravity => 8.0,
        Law::RicochetArena => 1.0,
        Law::BulletTime => 9.0,
        Law::GlassWorld => 4.0,
        Law::HyperCooldowns => 3.0,
        Law::ClosingRing => 12.0,
        Law::BountyOnLeader => 10.0,
        Law::VolatileMap => 2.0,
    }
}

fn law_color(l: Law) -> [f32; 4] {
    hex(match l {
        Law::LowGravity => 0x9FE8FF,
        Law::RicochetArena => 0x3DF5FF,
        Law::BulletTime => 0xA8B4FF,
        Law::GlassWorld => 0xE6E9F5,
        Law::HyperCooldowns => 0xFFE13D,
        Law::ClosingRing => 0xFF3D5A,
        Law::BountyOnLeader => 0xFFB23D,
        Law::VolatileMap => 0xFF7A3D,
    })
}

/// What a card slot shows: art, name, a few words and the stat changes. What does
/// not fit goes in the small plate under the highlighted card.
struct Face<'a> {
    name: &'a str,
    tag: String,
    tag_color: [f32; 3],
    /// What it does, in a few words (empty when the stats say it all).
    headline: String,
    /// Stat changes with their polarity (+1 good, -1 bad, 0 neutral).
    stats: Vec<(String, i8)>,
    /// Lines for the plate.
    details: Vec<String>,
    color: [f32; 4],
    icon: f32,
    rarity: f32,
    kind: f32,
    /// Animated-art motif (`CardAnim` index).
    anim: f32,
}

fn card_face(c: &Card) -> Face<'_> {
    let kind = match c.kind {
        CardKind::Generic => 0.0,
        CardKind::BaseAbility(_) => 1.0,
        CardKind::AbilityModifier(_) => 2.0,
    };
    // Class cards: "PYROMANCER ENTRY", "MEDIC T2", "DUELIST CAPSTONE", in the class
    // colour. Ability cards say so; rarity is shown by the gems and border instead.
    let (tag, tag_color) = match c.class {
        Some(cl) => {
            let tier = match (c.class_entry, c.tier()) {
                (true, _) => " ENTRY".to_string(),
                (false, 3) if c.unique => " CAPSTONE".to_string(),
                (false, t) if t >= 2 => format!(" T{t}"),
                _ => String::new(),
            };
            let col = parse_hex(cl.color());
            (format!("{}{tier}", cl.label().to_uppercase()), [col[0], col[1], col[2]])
        }
        None => match c.kind {
            CardKind::Generic => (String::new(), [1.0, 0.95, 0.75]),
            CardKind::BaseAbility(_) => ("ABILITY".to_string(), [0.95, 0.7, 1.0]),
            CardKind::AbilityModifier(_) => ("ABILITY MOD".to_string(), [0.95, 0.7, 1.0]),
        },
    };
    let mut stats: Vec<(String, i8)> = c.stats.iter().map(|m| stat_line(*m)).collect();
    // A headline that only repeats a stat is left out.
    let mut headline = c.headline().0;
    if stats.iter().any(|(s, _)| *s == headline) {
        headline.clear();
    }
    let cut = stats.split_off(stats.len().min(if headline.is_empty() { 5 } else { 4 }));
    let details = c.trigger_lines().into_iter().chain(cut.into_iter().map(|(s, _)| s)).collect();
    Face {
        name: &c.name,
        tag,
        tag_color,
        headline,
        stats,
        details,
        color: parse_hex(&c.visuals.color),
        icon: face_icon(c) as u8 as f32,
        rarity: c.rarity as u8 as f32,
        kind,
        anim: c.anim() as u8 as f32,
    }
}

/// The icon on the face: the card's own, except that cards left on the default
/// bullets icon get one matching their art motif (a heal card shows a heart).
fn face_icon(c: &Card) -> Icon {
    if c.visuals.icon != Icon::Bullets {
        return c.visuals.icon;
    }
    match c.anim() {
        CardAnim::Ricochet => Icon::Bounce,
        CardAnim::Seeker => Icon::Target,
        CardAnim::Split | CardAnim::Volley => Icon::Spray,
        CardAnim::Nova => Icon::Ring,
        CardAnim::Blast => Icon::Burst,
        CardAnim::Arc => Icon::Bolt,
        CardAnim::Fire => Icon::Flame,
        CardAnim::Frost => Icon::Snow,
        CardAnim::Heal => Icon::Heart,
        CardAnim::Shield => Icon::Shield,
        CardAnim::Speed => Icon::Dash,
        CardAnim::Gears => Icon::Clock,
        CardAnim::Charge => Icon::Bolt,
        CardAnim::Ghost => Icon::Ghost,
        CardAnim::Drones => Icon::Drone,
        CardAnim::Vortex => Icon::Dome,
        CardAnim::Hook => Icon::Hook,
        CardAnim::Impact | CardAnim::Beam | CardAnim::Chaos | CardAnim::Grow => Icon::Bullets,
    }
}

fn law_anim(l: Law) -> CardAnim {
    match l {
        Law::LowGravity => CardAnim::Vortex,
        Law::RicochetArena => CardAnim::Ricochet,
        Law::BulletTime => CardAnim::Gears,
        Law::GlassWorld => CardAnim::Shield,
        Law::HyperCooldowns => CardAnim::Charge,
        Law::ClosingRing => CardAnim::Nova,
        Law::BountyOnLeader => CardAnim::Seeker,
        Law::VolatileMap => CardAnim::Blast,
    }
}

fn law_face(l: Law) -> Face<'static> {
    Face {
        name: l.name(),
        tag: "ARENA LAW".to_string(),
        tag_color: [1.0, 0.95, 0.75],
        headline: l.lines().join(". "),
        stats: Vec::new(),
        details: Vec::new(),
        color: law_color(l),
        icon: law_icon(l),
        rarity: 2.0,
        kind: 3.0,
        anim: law_anim(l) as u8 as f32,
    }
}

/// Card size in UI units (half extents); multiply by the HUD's `u`. The shader
/// measures its frame in these units too.
const CARD_HALF: Vec2 = Vec2::new(92.0, 126.0);

/// Text size on the card, and the distance between its lines (UI units).
const CARD_TEXT: f32 = 1.45;
const CARD_LINE: f32 = 14.0;
/// Most lines of text a card face holds.
const CARD_ROWS: usize = 6;

/// `s` broken on spaces into lines at most `width` pixels wide.
fn wrap_px(s: &str, scale: f32, width: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in s.split_whitespace() {
        match out.last_mut() {
            Some(l) if TextBatch::width(l, scale) + TextBatch::width(" ", scale) + TextBatch::width(word, scale) <= width => {
                l.push(' ');
                l.push_str(word);
            }
            _ => out.push(word.to_string()),
        }
    }
    out
}

/// Where and how a card is drawn.
#[derive(Clone, Copy)]
struct Pose {
    center: Vec2,
    u: f32,
    /// Tilt, clockwise (radians).
    angle: f32,
    /// 0 back .. 1 front.
    flip: f32,
    hover: f32,
    /// 0 .. 1 as the card is taken.
    chosen: f32,
    /// 0 in the shade .. 1 lit.
    lit: f32,
    alpha: f32,
    seed: f32,
}

impl Pose {
    /// Centre and half size once lifted and grown by hovering / being taken.
    fn grown(&self) -> (Vec2, Vec2) {
        let up = Vec2::from_angle(self.angle).rotate(Vec2::new(0.0, -(self.hover * 8.0 + self.chosen * 14.0) * self.u));
        (self.center + up, CARD_HALF * self.u * (1.0 + self.hover * 0.1 + self.chosen * 0.08))
    }
}

/// Draw one card: the name above it, its picture, then a short description and
/// the stat changes (value in green or red). The rest is in [`draw_details`].
fn draw_card(r: &mut Renderer, face: &Face, pose: &Pose) {
    let (c, half) = pose.grown();
    let u = half.x / CARD_HALF.x;
    r.extras.ui.card(&CardInst {
        center: c,
        half,
        angle: pose.angle,
        color: [face.color[0], face.color[1], face.color[2], pose.alpha],
        flip: pose.flip,
        hover: pose.hover,
        chosen: pose.chosen,
        lit: pose.lit,
        icon: face.icon,
        rarity: face.rarity,
        seed: pose.seed,
        kind: face.kind,
        motif: face.anim,
    });
    // Text only on the front face, fading in after the flip.
    // and gone early when the card fades: text is drawn over every card.
    let ta = ((pose.flip - 0.6) / 0.3).clamp(0.0, 1.0) * (pose.alpha * 2.0 - 1.0).max(0.0);
    if ta <= 0.01 {
        return;
    }
    let shade = |c: [f32; 3], dim: f32| {
        let k = dim + (1.0 - dim) * pose.lit;
        [c[0] * k, c[1] * k, c[2] * k, ta]
    };
    r.text.tilt = Some((c, pose.angle));
    let mut centered = |y: f32, scale: f32, col: [f32; 4], s: &str| {
        r.text.draw(c.x - TextBatch::width(s, scale) * 0.5, y, scale, col, s);
    };

    // Name, in capitals, floating above the card.
    let name = face.name.to_uppercase();
    let ns = (2.1 * u).min(half.x * 2.0 / TextBatch::width(&name, 1.0));
    let tint = |c: f32| 0.72 + 0.28 * c;
    let bright = [tint(face.color[0]), tint(face.color[1]), tint(face.color[2])];
    centered(c.y - half.y - 11.0 * u - 8.0 * ns, ns, shade(bright, 0.3), &name);
    // Class or kind, along the bottom edge.
    centered(c.y + half.y - 14.0 * u, 0.95 * u, shade(face.tag_color, 0.3), &face.tag);

    let (size, inner) = (CARD_TEXT * u, half.x * 2.0 - 14.0 * u);
    let mut desc = wrap_px(&face.headline, size, inner);
    desc.truncate(CARD_ROWS - face.stats.len());
    let rows = desc.len() + face.stats.len();
    // Centred between the picture and the class label.
    let (top, bottom) = (c.y + half.y * 0.1 + 4.0 * u, c.y + half.y - 17.0 * u);
    let mut y = (top + bottom - rows as f32 * CARD_LINE * u) * 0.5 + 2.0 * u;
    for l in &desc {
        centered(y, size, shade([0.94, 0.96, 1.0], 0.3), l);
        y += CARD_LINE * u;
    }
    for (txt, pol) in &face.stats {
        let size = size.min(inner / TextBatch::width(txt, 1.0));
        // "+80% Fire rate": the value is coloured, the stat's name is white.
        let col = match pol {
            1 => [0.42, 0.95, 0.3],
            -1 => [1.0, 0.2, 0.17],
            _ => [0.95, 0.75, 0.3],
        };
        let cut = txt.find(' ').filter(|_| txt.starts_with(['+', '-'])).unwrap_or(txt.len());
        let (value, stat) = txt.split_at(cut);
        let x = c.x - TextBatch::width(txt, size) * 0.5;
        r.text.draw(x, y, size, shade(col, 0.3), value);
        r.text.draw(x + TextBatch::width(value, size), y, size, shade([0.94, 0.96, 1.0], 0.3), stat);
        y += CARD_LINE * u;
    }
    r.text.tilt = None;
}

/// What the face leaves out about the highlighted card (exact trigger numbers,
/// stats beyond the first few), in a small plate under it.
fn draw_details(r: &mut Renderer, face: &Face, pose: &Pose, alpha: f32) {
    if alpha <= 0.01 || face.details.is_empty() {
        return;
    }
    let (wf, u) = (r.size().0 as f32, pose.u);
    let (c, half) = pose.grown();
    let size = 1.1 * u;
    let line_h = 11.5 * u;
    let rows: Vec<String> = face.details.iter().flat_map(|l| wrap_px(l, size, 210.0 * u)).collect();
    let w = rows.iter().map(|l| TextBatch::width(l, size)).fold(0.0, f32::max) + 20.0 * u;
    let h = rows.len() as f32 * line_h + 9.0 * u;
    let at = c + Vec2::from_angle(pose.angle).rotate(Vec2::new(0.0, half.y + 12.0 * u));
    let x = at.x.clamp(w * 0.5 + 8.0 * u, (wf - w * 0.5 - 8.0 * u).max(w * 0.5));
    r.extras.ui.panel(
        Vec2::new(x, at.y + h * 0.5),
        Vec2::new(w * 0.5, h * 0.5),
        [0.0035, 0.0065, 0.014, 0.94 * alpha],
        [face.color[0], face.color[1], face.color[2], 0.8 * alpha],
    );
    let mut y = at.y + 6.0 * u;
    for l in &rows {
        r.text.draw(x - TextBatch::width(l, size) * 0.5, y, size, [0.85, 0.9, 1.0, alpha], l);
        y += line_h;
    }
}

/// Resting place, tilt and scale of card `i` of `n`: fanned in an arc, the outer
/// ones lower and tilted outwards. The cards beside
/// the highlighted one (`hover`) make room for it.
fn fan(i: usize, n: usize, hover: &[f32], wf: f32, hf: f32) -> (Vec2, f32, f32) {
    let u = (hf / 540.0).max(0.6).min(wf / 900.0);
    let k = i as f32 - (n as f32 - 1.0) * 0.5;
    let gap = (226.0 * u).min((wf - 250.0 * u) / (n as f32 - 1.0).max(1.0));
    let push: f32 = hover.iter().take(n).enumerate().map(|(j, h)| h * (i as f32 - j as f32).clamp(-1.0, 1.0)).sum();
    (Vec2::new(wf * 0.5 + k * gap + push * 9.0 * u, hf * 0.445 + k * k * 26.0 * u), k * 0.12, u)
}

/// The pick screen's wall of paint, in a hint of `tint`.
fn pick_backdrop(r: &mut Renderer, tint: [f32; 4]) {
    let (w, h) = r.size();
    let half = Vec2::new(w as f32, h as f32) * 0.5;
    r.extras.ui.push(XInst { a: [half.x, half.y, half.x, half.y], b: [0.0, 0.0, 0.0, 0.96], c: [uik::BACKDROP, 1.0, 0.0, 0.0], d: tint });
}

/// A dealt hand with the picker behind it: a huge face at the bottom that
/// watches card `cur`, and an arm that holds it up. `reach` 0..1 brings the arm
/// in, `joy` 0..1 is the reaction to a card being taken.
fn draw_hand(r: &mut Renderer, cards: &[(Face, Pose)], cur: usize, col: [f32; 4], t: f32, reach: f32, joy: f32) {
    let (w, h) = r.size();
    let (wf, hf) = (w as f32, h as f32);
    let u = (hf / 540.0).max(0.6);
    let br = 205.0 * u;
    let head = Vec2::new(wf * 0.5, hf + br * (0.1 - 0.06 * joy));
    let held = cards.get(cur);
    let look = held.map_or(0.0, |(_, p)| (p.center.x - wf * 0.5) / (wf * 0.35)).clamp(-1.0, 1.0);
    r.extras.ui.push(XInst {
        a: [head.x, head.y, br, br],
        b: col,
        c: [uik::BLOB, look, 0.8, ((t * 0.4).fract() > 0.965) as u8 as f32],
        d: [joy, 0.0, 0.0, 0.0],
    });
    // The others first, so the held card and its hand are never covered.
    for (_, (face, pose)) in cards.iter().enumerate().filter(|(i, _)| *i != cur) {
        draw_card(r, face, pose);
    }
    let Some((face, pose)) = held else { return };
    // Grip the lower outer corner, coming round the side of the head.
    let side = if pose.center.x < wf * 0.5 - 1.0 { -1.0 } else { 1.0 };
    let (c, half) = pose.grown();
    let grip = c + Vec2::from_angle(pose.angle).rotate(Vec2::new(side * (half.x + 1.0 * u), half.y * 0.62));
    let shoulder = head + Vec2::new(side * br * 0.86, -br * 0.1);
    let hand = shoulder.lerp(grip, reach);
    let turn = pose.angle - side * 0.95;
    r.extras.ui.arm(shoulder, hand, -side * 34.0 * u, 13.0 * u, turn, false, col);
    draw_card(r, face, pose);
    if reach > 0.8 {
        r.extras.ui.arm(shoulder, hand, -side * 34.0 * u, 13.0 * u, turn, true, col);
    }
}

/// Card `i` of a hand: (deal 0..1 with overshoot, flip 0..1) at `t` seconds
/// after the hand opened. Cards fly up one by one, then turn face up.
fn deal_in(t: f32, i: usize) -> (f32, f32) {
    let d = (t - 0.15 - 0.08 * i as f32) / 0.32;
    let deal = if d <= 0.0 { 0.0 } else { pop(d) };
    let flip = ((t - 0.4 - 0.1 * i as f32) / 0.3).clamp(0.0, 1.0);
    (deal, flip)
}

/// Ticks the round-start banner stays up.
const BANNER_TICKS: u32 = 150;

/// Overshooting 0 -> 1 pop (ease-out-back).
fn pop(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = t - 1.0;
    1.0 + 2.70158 * u * u * u + 1.70158 * u * u
}

/// "ROUND N" then "FIGHT!", sized by a pop and faded out at the end.
fn round_banner(r: &mut Renderer, world: &World, alpha: f32, hf: f32, ui: f32, line: &mut String) {
    let t = (world.round_ticks as f32 + alpha) / 120.0;
    let fade = (1.0 - (t - 0.95) / 0.3).clamp(0.0, 1.0);
    if fade <= 0.0 {
        return;
    }
    let classic = world.ruleset.mode == ss_sim::ruleset::Mode::Classic && world.mod_mode.is_none();
    // Non-Classic modes show their own banner at 0.3: sit above it.
    let y = if classic { hf * 0.3 } else { hf * 0.16 };
    line.clear();
    let _ = write!(line, "ROUND {}", world.round);
    let s1 = ui * 3.0 * pop(t / 0.22);
    // A quick slide down from above while popping.
    let dy = (1.0 - pop(t / 0.22)) * -24.0 * ui;
    centered(r, y + dy + 3.0 * ui, s1, [0.0, 0.0, 0.0, 0.6 * fade], line);
    centered(r, y + dy, s1, [0.92, 0.95, 1.0, fade], line);
    // Map rotation: name the new map above the banner.
    if world.map_index != ss_sim::world::NO_MAP {
        line.clear();
        line.push_str(&world.map.name);
        line.make_ascii_uppercase();
        centered(r, y + dy - 14.0 * ui, ui, [0.7, 0.76, 0.92, fade], line);
    }
    if classic && t > 0.35 {
        let k = (t - 0.35) / 0.18;
        let s2 = ui * 4.0 * pop(k);
        // Flash white on arrival, then settle to warm orange.
        let w = (1.0 - (k - 1.0).max(0.0) * 3.0).clamp(0.0, 1.0);
        let col = [1.0, 0.55 + 0.45 * w, 0.25 + 0.75 * w, fade];
        let fy = y + 34.0 * ui - (s2 - ui * 4.0) * 4.0;
        centered(r, fy + 3.0 * ui, s2, [0.0, 0.0, 0.0, 0.6 * fade], "FIGHT!");
        centered(r, fy, s2, col, "FIGHT!");
    }
}

fn centered(r: &mut Renderer, y: f32, scale: f32, color: [f32; 4], text: &str) {
    let (w, _) = r.size();
    let tw = TextBatch::width(text, scale);
    r.text.draw(w as f32 * 0.5 - tw * 0.5, y, scale, color, text);
}

fn backdrop(r: &mut Renderer, a: f32) {
    let (w, h) = r.size();
    let (w, h) = (w as f32, h as f32);
    r.extras.ui.push(XInst {
        a: [w * 0.5, h * 0.5, w * 0.5, h * 0.5],
        b: [0.01, 0.012, 0.03, a],
        c: [uik::BACKDROP, 0.0, 0.0, 0.0],
        d: [0.0; 4],
    });
}

/// Headless review sheet: page `page` of a grid of every loaded card (faces,
/// animated art at the current time), instead of the HUD.
pub fn card_gallery(r: &mut Renderer, world: &World, page: usize) {
    let (w, h) = r.size();
    let (wf, hf) = (w as f32, h as f32);
    r.text.clear();
    r.extras.ui.clear();
    r.extras.ui.push(XInst {
        a: [wf * 0.5, hf * 0.5, wf * 0.5, hf * 0.5],
        b: [0.02, 0.022, 0.04, 1.0],
        c: [uik::BACKDROP, 0.0, 0.0, 0.0],
        d: [0.0; 4],
    });
    let u = (hf / 900.0).max(0.6);
    let cell = Vec2::new(CARD_HALF.x * 2.0 + 18.0, CARD_HALF.y * 2.0 + 44.0) * u;
    let cols = ((wf - 20.0 * u) / cell.x).floor().max(1.0) as usize;
    let rows = ((hf - 40.0 * u) / cell.y).floor().max(1.0) as usize;
    let per = cols * rows;
    let cards = &world.cards.cards;
    let pages = cards.len().div_ceil(per);
    let ui = u.round().max(1.0);
    let title = format!("CARD GALLERY  PAGE {} / {}  ({} CARDS)", page + 1, pages.max(1), cards.len());
    r.text.draw(12.0 * u, 10.0 * u, ui, [0.8, 0.85, 1.0, 1.0], &title);
    let x0 = (wf - cols as f32 * cell.x) * 0.5 + cell.x * 0.5;
    for (k, card) in cards.iter().skip(page * per).take(per).enumerate() {
        let (cx, cy) = (k % cols, k / cols);
        let c = Vec2::new(x0 + cx as f32 * cell.x, 42.0 * u + cell.y * 0.5 + cy as f32 * cell.y);
        let pose = Pose { center: c, u, angle: 0.0, flip: 1.0, hover: 0.0, chosen: 0.0, lit: 1.0, alpha: 1.0, seed: k as f32 * 0.37 };
        draw_card(r, &card_face(card), &pose);
    }
}

/// Headless review: a pick-screen hand of four cards starting at pool index
/// `first`, laid out exactly like the real picker, the second one highlighted
/// (details panel shown) or, with `taken`, mid-way through being taken.
pub fn card_hand(r: &mut Renderer, world: &World, first: usize, taken: bool) {
    let (w, h) = r.size();
    let (wf, hf) = (w as f32, h as f32);
    r.text.clear();
    r.extras.ui.clear();
    let col = owner(1);
    pick_backdrop(r, col);
    let n = 4.min(world.cards.cards.len().saturating_sub(first));
    let cur = 1;
    let hand: Vec<(Face, Pose)> = (0..n)
        .map(|i| {
            let (mut center, mut angle, u) = fan(i, n, &[0.0, 1.0], wf, hf);
            let hl = (i == cur) as u8 as f32;
            let took = if taken { hl * 0.55 } else { 0.0 };
            if took > 0.0 {
                center = center.lerp(Vec2::new(wf * 0.5, hf * 0.45), took);
                angle *= 1.0 - took;
            }
            let alpha = if taken && i != cur { 0.45 } else { 1.0 };
            let seed = i as f32 * 0.37;
            (card_face(&world.cards.cards[first + i]), Pose { center, u, angle, flip: 1.0, hover: hl, chosen: took, lit: hl, alpha, seed })
        })
        .collect();
    draw_hand(r, &hand, cur, col, 0.5, 1.0, if taken { 0.55 } else { 0.0 });
    if !taken && let Some((face, pose)) = hand.get(cur) {
        draw_details(r, face, pose, 1.0);
    }
}

/// The card (or law) under a tap at `p` on the card-pick / law-vote screens, for a `w` x `h` frame.
pub fn pick_slot_at(world: &World, w: f32, h: f32, p: Vec2) -> Option<usize> {
    let (n, cur) = match world.phase {
        RoundPhase::Picking(ps) => (ps.n_offers as usize, ps.cursor as usize),
        RoundPhase::Voting(vs) => (vs.n_options as usize, vs.cursors[0] as usize),
        _ => return None,
    };
    let mut hover = [0.0; 16];
    if let Some(c) = hover.get_mut(cur) {
        *c = 1.0;
    }
    // Neighbours overlap at the corners when tilted: the nearest centre wins.
    (0..n)
        .filter_map(|i| {
            let (center, angle, u) = fan(i, n, &hover, w, h);
            let d = Vec2::from_angle(-angle).rotate(p - center).abs();
            // A little slop: cards lift and grow while hovered, and the name sits above them.
            let hit = d.x <= CARD_HALF.x * u * 1.1 && d.y <= CARD_HALF.y * u * 1.14;
            hit.then(|| (i, p.distance_squared(center)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

#[allow(clippy::too_many_arguments)]
pub fn build(
    r: &mut Renderer,
    world: &World,
    perf: &PerfStats,
    menu: &mut MenuAnim,
    dt: f32,
    alpha: f32,
    show_perf: bool,
    adapter: &str,
    mods: &[String],
    line: &mut String,
    opts: HudOpts,
) {
    let (w, h) = r.size();
    let (wf, hf) = (w as f32, h as f32);
    let ui = (hf / 540.0 * opts.scale).round().max(1.0);
    let u = (hf / 540.0).max(0.6);
    r.text.clear();
    r.extras.ui.clear();
    menu.track_phase(world, dt);
    if opts.hidden {
        menu.ease(None, dt);
        if show_perf {
            overlay(r, world, perf, adapter, mods, line, ui, hf);
        }
        return;
    }
    let teams = world.ruleset.teams();
    // Last Stand's sides change every round: it scores (and shows) per player.
    let team_scores = teams && world.ruleset.mode != ss_sim::ruleset::Mode::LastStand;
    let fight = matches!(world.phase, RoundPhase::Fighting | RoundPhase::Ending { .. });
    if (opts.tags || teams) && fight {
        for p in world.players.iter().filter(|p| p.alive) {
            let pos = p.prev.lerp(p.pos, alpha) + Vec2::new(0.0, 1.45);
            let sp = r.world_to_screen(world, pos);
            if teams && world.ruleset.mode != ss_sim::ruleset::Mode::LastStand {
                // Team marker over every player, always on in team modes (Last Stand
                // marks its boss with a crown instead).
                r.extras.ui.push(XInst {
                    a: [sp.x, sp.y - 6.0 * ui, 5.0 * u, 5.0 * u],
                    b: team_color(p.team),
                    c: [uik::MARKER, 1.0, 0.0, 0.0],
                    d: [0.0; 4],
                });
            }
            if !opts.tags {
                continue;
            }
            line.clear();
            let _ = write!(line, "P{}", p.index + 1);
            if teams {
                let _ = write!(line, " T{}", p.team + 1);
            }
            let col = if teams { team_color(p.team) } else { owner(p.index as usize) };
            let tw = TextBatch::width(line, ui);
            r.text.draw(sp.x - tw * 0.5 + ui, sp.y + ui, ui, [0.0, 0.0, 0.0, 0.7], line);
            r.text.draw(sp.x - tw * 0.5, sp.y, ui, col, line);
        }
        // Hot Potato: fuse seconds over each carrier.
        for (i, p) in world.players.iter().enumerate() {
            if let (true, Some(f)) = (p.alive, world.bomb_fuse(i)) {
                let sp = r.world_to_screen(world, p.prev.lerp(p.pos, alpha) + Vec2::new(0.0, 2.1));
                line.clear();
                let _ = write!(line, "{f:.1}");
                let tw = TextBatch::width(line, ui);
                let col = if f < 3.0 { [1.0, 0.3, 0.25, 1.0] } else { [1.0, 0.8, 0.4, 1.0] };
                r.text.draw(sp.x - tw * 0.5, sp.y, ui, col, line);
            }
        }
        // Respawn countdowns at the spawn point.
        for p in world.players.iter().filter(|p| !p.alive && p.respawn_timer > 0.0) {
            let sp = r.world_to_screen(world, world.map.spawns[p.index as usize] + Vec2::new(0.0, 1.0));
            line.clear();
            let _ = write!(line, "P{} {:.0}", p.index + 1, p.respawn_timer.ceil());
            let tw = TextBatch::width(line, ui);
            r.text.draw(sp.x - tw * 0.5, sp.y, ui, team_color(p.team), line);
        }
    }
    if fight {
        ammo_pips(r, world, alpha, ui);
    }

    // Scores, round, timer, active law.
    if world.players.len() >= 2 {
        line.clear();
        if world.ruleset.mode != ss_sim::ruleset::Mode::Classic || world.mod_mode.is_some() {
            let _ = write!(line, "{}   ", world.mode_name().to_uppercase());
        }
        let _ = write!(line, "ROUND {}   FIRST TO {}", world.round, world.ruleset.rounds_to_win);
        if world.wins_per_point() > 1 {
            let _ = write!(line, "   WIN {} FIGHTS FOR A POINT", world.wins_per_point());
        }
        if world.overtime_left > 0 {
            let _ = write!(line, "   OVERTIME: {} LEFT", world.overtime_left);
        }
        let rw = TextBatch::width(line, ui);
        r.text.draw(wf * 0.5 - rw * 0.5, 8.0 * ui, ui, [0.86, 0.9, 1.0, 1.0], line);
        // Lobby players only (the Survival horde has no score of its own).
        let n = world.humans as usize;
        if team_scores {
            // One score per team, in team colours ("TEAM 1" under each).
            let n = world.ruleset.team_count as usize;
            for t in 0..n {
                let x = wf * 0.5 + (t as f32 - (n as f32 - 1.0) * 0.5) * 104.0 * ui;
                line.clear();
                let _ = write!(line, "{}", world.team_scores[t]);
                let sw = TextBatch::width(line, ui * 2.0);
                r.text.draw(x - sw * 0.5, 20.0 * ui, ui * 2.0, team_color(t as u8), line);
                if let Some(m) = world.players.iter().find(|p| p.team == t as u8) {
                    fight_pips(r, world, world.fight_wins[m.index as usize], x + sw * 0.5 + 8.0 * ui, 28.0 * ui, ui, team_color(t as u8));
                }
                line.clear();
                let alive = world.players.iter().filter(|p| p.team == t as u8 && p.alive).count();
                let size = world.players.iter().filter(|p| p.team == t as u8).count();
                match (world.ruleset.mode, t) {
                    (ss_sim::ruleset::Mode::Survival, 0) => {
                        let _ = write!(line, "HUMANS {alive}/{size}");
                    }
                    (ss_sim::ruleset::Mode::Survival, _) => line.push_str("HORDE"),
                    _ => {
                        let _ = write!(line, "TEAM {} {alive}/{size}", t + 1);
                    }
                }
                let lw = TextBatch::width(line, ui);
                r.text.draw(x - lw * 0.5, 40.0 * ui, ui, team_color(t as u8), line);
            }
        } else if n <= 4 {
            for (i, p) in world.players.iter().enumerate().take(n) {
                line.clear();
                let _ = write!(line, "{}", p.score);
                let x = wf * 0.5 + (i as f32 - (n as f32 - 1.0) * 0.5) * 64.0 * ui - 8.0 * ui;
                r.text.draw(x, 20.0 * ui, ui * 2.0, owner(i), line);
                let sw = TextBatch::width(line, ui * 2.0);
                fight_pips(r, world, world.fight_wins[i], x + sw + 6.0 * ui, 28.0 * ui, ui, owner(i));
            }
        } else {
            // Below the law tag / overflow line so a wide row never runs into them.
            score_row(r, world, 26.0 * ui, ui, wf, line);
        }
        // Round timer, then sudden death, then the mode's status lines.
        let y = if team_scores {
            52.0 * ui
        } else if n <= 4 {
            42.0 * ui
        } else {
            58.0 * ui
        };
        let mut status_y = y;
        if let Some(left) = world.round_ticks_left()
            && fight
        {
            line.clear();
            status_y += if left > 0 && left <= 10 * 120 { 24.0 * ui } else { 14.0 * ui };
            if left > 0 {
                let _ = write!(line, "{}", clock(left));
                let urgent = left <= 10 * 120;
                let col = if urgent { [1.0, 0.45, 0.35, 1.0] } else { [0.86, 0.9, 1.0, 1.0] };
                centered(r, y, if urgent { ui * 2.0 } else { ui }, col, line);
            } else if world.sudden_death_secs().is_some() {
                centered(r, y, ui, [1.0, 0.35, 0.3, 1.0], "SUDDEN DEATH: THE RING CLOSES");
            }
        }
        if fight && world.mode_active() {
            mode_status(r, world, status_y, ui, line);
        }
    }
    if let Some(law) = world.law {
        line.clear();
        let _ = write!(line, "LAW: {}  ({} rd)", law.name().to_uppercase(), world.law_rounds_left);
        let lw = TextBatch::width(line, ui);
        r.extras.ui.panel(
            Vec2::new(12.0 * ui + lw * 0.5 + 6.0 * ui, 14.0 * ui),
            Vec2::new(lw * 0.5 + 8.0 * ui, 8.0 * ui),
            [0.03, 0.035, 0.06, 0.8],
            law_color(law),
        );
        r.text.draw(18.0 * ui, 10.0 * ui, ui, law_color(law), line);
    }
    let overflow = world.stats.overflow();
    if overflow > 0 {
        line.clear();
        let _ = write!(line, "CHAOS OVERFLOW x{overflow}");
        let ow = TextBatch::width(line, ui);
        r.text.draw(wf - ow - 12.0 * ui, 10.0 * ui, ui, [1.0, 0.6, 0.2, 1.0], line);
    }

    // Round-start banner: mode name and rules blurb (non-Classic modes).
    if matches!(world.phase, RoundPhase::Fighting)
        && world.round_ticks < 200
        && (world.ruleset.mode != ss_sim::ruleset::Mode::Classic || world.mod_mode.is_some())
    {
        let a = (1.0 - world.round_ticks as f32 / 200.0).min(1.0) * 1.5;
        centered(r, hf * 0.3, ui * 3.0, [1.0, 1.0, 1.0, a.min(1.0)], &world.mode_name().to_uppercase());
        centered(r, hf * 0.3 + 32.0 * ui, ui, [0.86, 0.9, 1.0, a.min(1.0)], &world.mode_blurb().to_uppercase());
        if world.ruleset.mode == ss_sim::ruleset::Mode::LastStand {
            let b = world.mode.boss as usize;
            line.clear();
            let _ = write!(line, "{} IS THE BOSS", name(b));
            centered(r, hf * 0.3 + 48.0 * ui, ui * 2.0, owner(b), line);
        }
    }
    match world.phase {
        RoundPhase::Ending { winner, timer_ticks } => {
            let (msg, col) = match winner {
                Winner::Draw => ("DRAW".to_string(), [1.0; 4]),
                w => {
                    let (name, col) = winner_name(world, w);
                    // Fight wins toward the point, counting this one.
                    let need = world.wins_per_point() as u32;
                    let have = side_fight_wins(world, w) + 1;
                    if need > 1 && have < need {
                        (format!("{name} WINS THE FIGHT {have}/{need}"), col)
                    } else {
                        (format!("{name} TAKES THE ROUND"), col)
                    }
                }
            };
            // Punch in (after a beat, so the kill reads first) with a white flash.
            let since = world.ruleset.ending_ticks as f32 - timer_ticks as f32 + alpha;
            let k = (since - 18.0) / 26.0;
            if k > 0.0 {
                let sc = ui * 3.0 * pop(k);
                let w = (1.0 - k).clamp(0.0, 1.0);
                let c = [col[0] + (1.0 - col[0]) * w, col[1] + (1.0 - col[1]) * w, col[2] + (1.0 - col[2]) * w, 1.0];
                // Panel strip behind the text, growing out from the centre.
                let half_w = wf * 0.5 * pop(k * 1.4).min(1.0);
                r.extras.ui.panel(
                    Vec2::new(wf * 0.5, hf * 0.3 + 11.0 * ui),
                    Vec2::new(half_w, 22.0 * ui),
                    [0.01, 0.012, 0.03, 0.7],
                    [col[0], col[1], col[2], 0.9],
                );
                centered(r, hf * 0.3 + 3.0 * ui, sc, [0.0, 0.0, 0.0, 0.6], &msg);
                centered(r, hf * 0.3, sc, c, &msg);
            }
            // Timed out: say why.
            if world.round_ticks_left() == Some(0) && world.ruleset.timeout_rule != ss_sim::ruleset::TimeoutRule::ForceRing {
                use ss_sim::ruleset::Mode;
                let why = match (world.ruleset.mode, winner) {
                    (_, Winner::Draw) => "TIME! NOBODY SCORES",
                    _ if world.mod_mode.is_some() => "TIME!",
                    (Mode::Hill, _) => "TIME! MOST HOLD TIME WINS",
                    (Mode::Survival, _) => "TIME! THE HUMANS HELD OUT",
                    (Mode::LastStand, Winner::Team(0)) => "TIME! THE BOSS SURVIVED",
                    (Mode::LastStand, _) => "TIME! THE BOSS RAN OUT OF TIME",
                    _ => "TIME! MOST HP WINS",
                };
                centered(r, hf * 0.3 + 32.0 * ui, ui, [0.86, 0.9, 1.0, 1.0], why);
            }
            menu.ease(None, dt);
        }
        RoundPhase::Picking(ps) => {
            let picker = ps.picker as usize;
            let t = (ps.ticks as f32 + alpha) / 120.0;
            menu.ease(if ps.chosen.is_none() { Some(ps.cursor) } else { ps.chosen }, dt);
            let n = ps.n_offers as usize;
            let reveal = ps.chosen.map(|_| (ps.chosen_ticks as f32 / PICK_REVEAL as f32).clamp(0.0, 1.0)).unwrap_or(0.0);
            let col = owner(picker);
            pick_backdrop(r, col);
            let cur = ps.chosen.unwrap_or(ps.cursor) as usize;
            let mut hand: Vec<(Face, Pose)> = Vec::with_capacity(n);
            for i in 0..n {
                let Some(card) = world.cards.get(ps.offers[i]) else { continue };
                // Dealt up from below one after another, then flipped face up.
                let (deal, flip) = deal_in(t, i);
                let is_chosen = ps.chosen == Some(i as u8);
                let chosen = if is_chosen { reveal.clamp(0.2, 1.0) } else { 0.0 };
                let (mut center, mut angle, u) = fan(i, n, &menu.hover, wf, hf);
                center.y += (1.0 - deal) * hf * 0.95;
                let mut alpha = 1.0;
                if is_chosen {
                    // The taken card glides to centre stage and straightens up.
                    let e = reveal * reveal * (3.0 - 2.0 * reveal);
                    center = center.lerp(Vec2::new(wf * 0.5, hf * 0.45), e);
                    angle *= 1.0 - e;
                } else if ps.chosen.is_some() {
                    center.y += reveal * 60.0 * u;
                    alpha = 1.0 - reveal;
                }
                let hover = menu.hover[i];
                let seed = i as f32 * 0.37 + ps.offers[i] as f32 * 0.11;
                hand.push((card_face(card), Pose { center, u, angle, flip, hover, chosen, lit: hover, alpha, seed }));
            }
            // The arm swings over to each newly highlighted card.
            let held = menu.hover.get(cur).copied().unwrap_or(1.0) * deal_in(t, cur).1;
            draw_hand(r, &hand, cur, col, t, held, reveal);
            if ps.chosen.is_none()
                && let Some((face, pose)) = hand.get(cur)
            {
                draw_details(r, face, pose, ((held - 0.7) / 0.3).clamp(0.0, 1.0));
            }
            line.clear();
            let _ = write!(line, "{} PICKS A CARD", name(picker));
            // The taken card needs the room.
            let a = 1.0 - (reveal * 4.0).min(1.0);
            centered(r, 40.0 * ui, ui * 2.0, [col[0], col[1], col[2], a], line);
            if n > world.ruleset.offers as usize && ps.shared == 0 {
                line.clear();
                let _ = write!(line, "UNDERDOG: {n} CHOICES");
                centered(r, 58.0 * ui, ui, [1.0, 0.85, 0.4, a], line);
            } else if ps.shared > 0 {
                centered(r, 58.0 * ui, ui, [0.7, 0.85, 1.0, a], "SHARED POOL: TAKEN CARDS ARE GONE");
            }
            // Controls bottom right; bottom left the picker's classes (class cards
            // held), which decide the class cards offered. Clear of the fan and the face.
            let grey = [0.78, 0.8, 0.88, 1.0];
            let bottom = hf - 32.0 * ui;
            let hints = if opts.touch { ["TAP A CARD", "TO TAKE IT"] } else { ["A/D or STICK choose", "SPACE / CLICK / (A) take"] };
            for (k, hint) in hints.into_iter().enumerate() {
                let x = wf - 14.0 * ui - TextBatch::width(hint, ui);
                r.text.draw(x, bottom + k as f32 * 11.0 * ui, ui, grey, hint);
            }
            let counts = world.cards.class_counts(&world.players[picker].cards);
            let mut held = ss_sim::cards::CardClass::ALL.iter().filter(|cl| counts[**cl as usize] > 0).peekable();
            if held.peek().is_none() {
                r.text.draw(14.0 * ui, bottom, ui, grey, "NO CLASS YET");
                line.clear();
                let _ = write!(line, "An ENTRY card joins one (up to {})", ss_sim::cards::MAX_CLASSES);
                r.text.draw(14.0 * ui, bottom + 11.0 * ui, ui, grey, line);
            }
            for (k, cl) in held.enumerate() {
                line.clear();
                let _ = write!(line, "{} x{}", cl.label().to_uppercase(), counts[*cl as usize]);
                r.text.draw(14.0 * ui, bottom + (1.0 - k as f32) * 11.0 * ui, ui, parse_hex(cl.color()), line);
            }
        }
        RoundPhase::Voting(vs) => {
            pick_backdrop(r, [1.0, 0.75, 0.55, 1.0]);
            let t = (vs.ticks as f32 + alpha) / 120.0;
            let n = vs.n_options as usize;
            let reveal = vs.result.map(|_| (vs.result_ticks as f32 / VOTE_REVEAL as f32).clamp(0.0, 1.0)).unwrap_or(0.0);
            menu.ease(vs.result.or(Some(vs.cursors[0])), dt);
            for (i, &o) in vs.options[..n].iter().enumerate() {
                let law = Law::ALL[o as usize];
                let face = law_face(law);
                let (deal, flip) = deal_in(t, i);
                let won = vs.result == Some(i as u8);
                let fade = if vs.result.is_some() && !won { 1.0 - reveal * 0.8 } else { 1.0 };
                let chosen = if won { reveal.max(0.2) } else { 0.0 };
                let (mut center, angle, u) = fan(i, n, &menu.hover, wf, hf);
                center.y += (1.0 - deal) * hf * 0.95;
                let hover = menu.hover[i];
                // Everyone is choosing at once: nothing is left fully in the shade.
                let lit = 0.45 + 0.55 * hover;
                let pose = Pose { center, u, angle, flip, hover, chosen, lit, alpha: fade, seed: i as f32 * 0.5 + 3.0 };
                draw_card(r, &face, &pose);
                let under = center + Vec2::from_angle(angle).rotate(Vec2::new(0.0, 160.0 * u));
                // Vote markers under the card: filled = voted, hollow = still choosing.
                let np = world.players.len().min(vs.votes.len());
                for p in 0..np {
                    let voted = vs.votes[p] == i as u8;
                    let hovering = vs.votes[p] == u8::MAX && vs.cursors[p] == i as u8;
                    if voted || hovering {
                        let m = marker_pos(p, np, under.x, under.y, u);
                        r.extras.ui.push(XInst {
                            a: [m.x, m.y, 7.0 * u, 7.0 * u],
                            b: owner(p),
                            c: [uik::MARKER, voted as u8 as f32, 0.0, 0.0],
                            d: [0.0; 4],
                        });
                    }
                }
            }
            centered(r, 40.0 * ui, ui * 2.0, [1.0, 0.75, 0.55, 1.0], "VOTE THE NEXT ARENA LAW");
            line.clear();
            let left = VOTE_TIME.saturating_sub(vs.ticks) / 120;
            let _ = write!(line, "{left}s    ties go to the trailing player    {}", if opts.touch { "TAP TO VOTE" } else { "A/D + SPACE" });
            centered(r, 58.0 * ui, ui, [0.78, 0.8, 0.88, 1.0], line);
        }
        RoundPhase::MatchOver { winner, votes, timer_ticks, .. } => {
            backdrop(r, 0.6);
            if world.can_continue() {
                // "Keep playing?": everyone who votes must agree.
                let agreed = (votes & world.voters).count_ones();
                let total = world.voters.count_ones();
                line.clear();
                let _ = write!(
                    line,
                    "{} TO KEEP PLAYING: {} MORE ROUNDS    {agreed}/{total} AGREE    {}s",
                    if opts.touch { "TAP" } else { "PRESS FIRE / JUMP" },
                    world.ruleset.overtime_rounds,
                    timer_ticks.div_ceil(120)
                );
                centered(r, hf * 0.36 + 64.0 * ui, ui, [1.0, 0.8, 0.45, 1.0], line);
                // A marker per voter, filled once they agree.
                let ids: Vec<usize> = (0..world.players.len().min(32)).filter(|&i| world.voters & (1 << i) != 0).collect();
                for (j, &i) in ids.iter().enumerate() {
                    let m = marker_pos(j, ids.len(), wf * 0.5, hf * 0.36 + 82.0 * ui, u);
                    r.extras.ui.push(XInst {
                        a: [m.x, m.y, 7.0 * u, 7.0 * u],
                        b: owner(i),
                        c: [uik::MARKER, (votes & (1 << i) != 0) as u8 as f32, 0.0, 0.0],
                        d: [0.0; 4],
                    });
                }
            }
            let (name, col) = winner_name(world, winner);
            line.clear();
            let _ = write!(line, "{name} WINS THE MATCH");
            centered(r, hf * 0.36, ui * 3.0, col, line);
            line.clear();
            if team_scores {
                for (t, score) in world.team_scores.iter().enumerate().take(world.ruleset.team_count as usize) {
                    if t > 0 {
                        line.push_str("  -  ");
                    }
                    let _ = write!(line, "{score}");
                }
                centered(r, hf * 0.36 + 34.0 * ui, ui * 2.0, [0.9, 0.92, 1.0, 1.0], line);
            } else if world.players.len() <= 4 {
                for (i, p) in world.players.iter().enumerate() {
                    if i > 0 {
                        line.push_str("  -  ");
                    }
                    let _ = write!(line, "{}", p.score);
                }
                centered(r, hf * 0.36 + 34.0 * ui, ui * 2.0, [0.9, 0.92, 1.0, 1.0], line);
            } else {
                score_row(r, world, hf * 0.36 + 34.0 * ui, ui, wf, line);
            }
            menu.ease(None, dt);
        }
        RoundPhase::Fighting => menu.ease(None, dt),
    }

    // Round start: "ROUND N" punches in, then "FIGHT!".
    if matches!(world.phase, RoundPhase::Fighting) && world.round_ticks < BANNER_TICKS {
        round_banner(r, world, alpha, hf, ui, line);
    }

    // Phase-change wipe: a slanted band in the picker's / winner's colour
    // sweeping off the screen. Drawn last so it covers cards and backdrop.
    let wp = menu.wipe();
    if wp < 1.0 {
        r.extras.ui.push(XInst {
            a: [wf * 0.5, hf * 0.5, wf * 0.5, hf * 0.5],
            b: [0.015, 0.017, 0.035, 1.0],
            c: [uik::WIPE, wp, 0.0, 0.0],
            d: menu.wipe_col,
        });
    }

    if perf.toast_t > 0.0 {
        r.text.draw(10.0 * ui, 30.0 * ui, ui * 1.5, [1.0, 0.95, 0.6, 1.0], &perf.toast);
    }
    if !show_perf {
        // Always surface mod problems, even with the overlay off.
        if opts.mod_problems > 0 {
            line.clear();
            let _ = write!(line, "{} mod problem(s): F3 for details", opts.mod_problems);
            let mw = TextBatch::width(line, ui);
            r.text.draw(wf - mw - 12.0 * ui, 22.0 * ui, ui, [1.0, 0.4, 0.4, 1.0], line);
        }
        return;
    }
    overlay(r, world, perf, adapter, mods, line, ui, hf);
}

#[allow(clippy::too_many_arguments)]
fn overlay(r: &mut Renderer, world: &World, perf: &PerfStats, adapter: &str, mods: &[String], line: &mut String, ui: f32, hf: f32) {
    let st = r.stats;
    let ws = world.stats;
    line.clear();
    let _ = writeln!(line, "STACKSHOT  M7   [F3] overlay  [F4] quality [F5] reduced [F6-9] toggles");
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
    let _ = writeln!(line, "spawned {:>5} despawned {:>5} overflow {} merged {}", ws.spawned, ws.despawned, ws.spawn_overflow, ws.merged);
    let _ = writeln!(
        line,
        "events {:>5}  triggers {:>4}  deferred {} dropped {} depth-capped {}",
        ws.events, ws.triggers, ws.deferred, ws.event_overflow, ws.depth_capped
    );
    let _ = writeln!(line, "bounces {:>5} hits {:>3} parries {} blocks {}", ws.bounces, ws.hits, ws.parries, ws.blocks);
    let _ = writeln!(
        line,
        "flashes {:>5}  draws {:>2}  upload {:>6} KB  entities {}",
        st.flashes,
        st.draw_calls,
        st.upload_bytes / 1024,
        r.extras.entity_count()
    );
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
    for m in mods {
        let _ = writeln!(line, "{m}");
    }
    let nlines = line.lines().count() as f32;
    r.text.draw(10.0, hf - (nlines * 10.0 + 1.0) * ui - 10.0, ui, [0.85, 0.9, 1.0, 1.0], line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vote_markers_fit_under_a_card_for_sixteen_players() {
        let u = 1.0;
        // Up to 4 players: the original single row, 22 px apart.
        for p in 0..4 {
            assert_eq!(marker_pos(p, 4, 100.0, 50.0, u), Vec2::new(100.0 + (p as f32 - 1.5) * 22.0, 50.0));
        }
        for n in [8, 12, 16] {
            for p in 0..n {
                let m = marker_pos(p, n, 0.0, 0.0, u);
                assert!(m.x.abs() <= 3.5 * 22.0 + 0.01, "{n} players: marker {p} at {m:?}");
                assert_eq!(m.y, (p / 8) as f32 * 18.0);
            }
        }
        // Distinct positions.
        let all: Vec<Vec2> = (0..16).map(|p| marker_pos(p, 16, 0.0, 0.0, u)).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|b| b != a));
        }
    }

    #[test]
    fn taps_find_the_card_under_the_finger() {
        use ss_sim::SimConfig;
        let mut w = World::new(SimConfig { seed: 3, ..Default::default() });
        let (fw, fh) = (2400.0, 1080.0);
        assert_eq!(pick_slot_at(&w, fw, fh, Vec2::new(fw * 0.5, fh * 0.445)), None, "no pick screen, no cards");
        let mut bots = [ss_sim::bot::Bot::new(1), ss_sim::bot::Bot::new(2)];
        for _ in 0..120 * 60 * 5 {
            if matches!(w.phase, RoundPhase::Picking(_)) {
                break;
            }
            let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
            w.step(&inputs);
            w.visuals.clear();
        }
        let RoundPhase::Picking(ps) = w.phase else { panic!("expected a pick") };
        let n = ps.n_offers as usize;
        let mut hover = [0.0; 16];
        hover[ps.cursor as usize] = 1.0;
        for (fw, fh) in [(2400.0, 1080.0), (852.0, 393.0), (1280.0, 960.0)] {
            for i in 0..n {
                assert_eq!(pick_slot_at(&w, fw, fh, fan(i, n, &hover, fw, fh).0), Some(i), "{fw}x{fh}");
            }
        }
        assert_eq!(pick_slot_at(&w, fw, fh, Vec2::new(5.0, 5.0)), None, "the backdrop is not a card");
    }

    #[test]
    fn every_player_slot_has_a_name() {
        assert_eq!(name(0), "PINK");
        assert_eq!(name(3), "AMBER");
        let mut names: Vec<&str> = (0..ss_sim::MAX_PLAYERS).map(name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ss_sim::MAX_PLAYERS);
    }

    /// Every built-in card and law fits on its face: nothing is cut off, and no
    /// line has to be squeezed much to fit the width.
    #[test]
    fn card_faces_hold_their_text() {
        let mut pool = ss_sim::cards::CardPool::builtin();
        for src in [include_str!("../../mods/classic_arsenal/cards/arsenal.ron"), include_str!("../../mods/stargazer/cards/stargazer.ron")]
        {
            pool.extend(ss_sim::cards::parse_cards(src).unwrap()).unwrap();
        }
        let inner = CARD_HALF.x * 2.0 - 14.0;
        let check = |f: Face| {
            let desc = wrap_px(&f.headline, CARD_TEXT, inner);
            assert!(!desc.is_empty() || !f.stats.is_empty(), "{} says nothing", f.name);
            assert!(desc.len() + f.stats.len() <= CARD_ROWS, "{}: too many lines {desc:?} {:?}", f.name, f.stats);
            for l in desc.iter().chain(f.stats.iter().map(|s| &s.0)) {
                assert!(TextBatch::width(l, CARD_TEXT) <= inner * 1.1, "{}: too wide {l:?}", f.name);
            }
            assert!(TextBatch::width(&f.name.to_uppercase(), 1.3) <= CARD_HALF.x * 2.0, "{}: name too long", f.name);
            assert!(TextBatch::width(&f.tag, 0.95) <= (CARD_HALF.x - 17.0) * 2.0, "{}: label too long", f.tag);
        };
        pool.cards.iter().map(card_face).for_each(check);
        Law::ALL.into_iter().map(law_face).for_each(check);
    }
}
