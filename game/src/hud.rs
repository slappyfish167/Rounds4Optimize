//! HUD, perf overlay, card-pick and law-vote screens. Text goes into the
//! renderer's text batch; shapes (cards, panels, the picker's blob) into its
//! UI batch. Layout is in pixels, scaled by `u = height / 540`.

use std::fmt::Write;

use glam::Vec2;
use ss_render::Renderer;
use ss_render::color::{Style, hex};
use ss_render::text::TextBatch;
use ss_render::ui::{XInst, uik};
use ss_sim::World;
use ss_sim::cards::{Card, CardKind, Rarity};
use ss_sim::laws::Law;
use ss_sim::world::{PICK_REVEAL, RoundPhase, VOTE_REVEAL, VOTE_TIME};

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
}

impl Default for HudOpts {
    fn default() -> Self {
        Self { scale: 1.0, tags: false, hidden: false, mod_problems: 0 }
    }
}

/// Cosmetic menu animation state (hover easing).
#[derive(Default)]
pub struct MenuAnim {
    hover: [f32; 4],
}

impl MenuAnim {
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

/// Where player `p`'s vote marker sits under a card centred at `x`: one row for up
/// to 8 players, two rows of 8 for bigger lobbies.
fn marker_pos(p: usize, n: usize, x: f32, y: f32, u: f32) -> Vec2 {
    let per_row = n.min(8);
    let (row, col) = (p / per_row, p % per_row);
    let in_row = if n > per_row && row == n / per_row && !n.is_multiple_of(per_row) { n % per_row } else { per_row };
    Vec2::new(x + (col as f32 - (in_row as f32 - 1.0) * 0.5) * 22.0 * u, y + row as f32 * 18.0 * u)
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

/// What a card slot shows.
struct Face<'a> {
    name: &'a str,
    tag: &'a str,
    lines: Vec<(String, i8)>,
    flavour: &'a str,
    color: [f32; 4],
    icon: f32,
    rarity: f32,
    kind: f32,
}

fn card_face(c: &Card) -> Face<'_> {
    let (tag, kind) = match c.kind {
        CardKind::Generic => (
            match c.rarity {
                Rarity::Common => "",
                Rarity::Uncommon => "UNCOMMON",
                Rarity::Rare => "RARE",
            },
            0.0,
        ),
        CardKind::BaseAbility(_) => ("ABILITY", 1.0),
        CardKind::AbilityModifier(_) => ("ABILITY MOD", 2.0),
    };
    let lines = c.lines();
    Face {
        name: &c.name,
        tag,
        lines,
        flavour: &c.text,
        color: parse_hex(&c.visuals.color),
        icon: c.visuals.icon as u8 as f32,
        rarity: c.rarity as u8 as f32,
        kind,
    }
}

fn law_face(l: Law) -> Face<'static> {
    Face {
        name: l.name(),
        tag: "ARENA LAW",
        lines: vec![(l.lines().join(" "), 0)],
        flavour: "Active for 2 rounds.",
        color: law_color(l),
        icon: law_icon(l),
        rarity: 2.0,
        kind: 3.0,
    }
}

/// Draw one card (shape + text). `t` = seconds since the menu opened.
#[allow(clippy::too_many_arguments)]
fn draw_card(r: &mut Renderer, face: &Face, center: Vec2, u: f32, flip: f32, hover: f32, chosen: f32, alpha: f32, seed: f32) {
    let half = Vec2::new(100.0 * u, 128.0 * u);
    let lift = hover * 12.0 * u + chosen * 26.0 * u;
    let c = center - Vec2::new(0.0, lift);
    let scale = 1.0 + hover * 0.04 + chosen * 0.06;
    let half = half * scale;
    r.extras.ui.push(XInst {
        a: [c.x, c.y, half.x, half.y],
        b: [face.color[0], face.color[1], face.color[2], alpha],
        c: [uik::CARD, flip, hover, face.icon],
        d: [face.rarity, seed, chosen, face.kind],
    });
    // Text only on the front face, fading in after the flip.
    let ta = ((flip - 0.6) / 0.3).clamp(0.0, 1.0) * alpha;
    if ta <= 0.01 {
        return;
    }
    let big = (u.round()).max(1.0);
    let small = u.round().max(1.0);
    let big = big.max(small);
    let top = c.y - half.y;
    let inner = half.x * 2.0 - 14.0 * u;
    if !face.tag.is_empty() {
        let tw = TextBatch::width(face.tag, small);
        r.text.draw(c.x - tw * 0.5, top + 7.0 * u, small, [1.0, 0.95, 0.75, ta], face.tag);
    }
    // Title: one line at full size, else two wrapped lines, else shrink.
    let title_lines = if TextBatch::width(face.name, big) <= inner {
        vec![face.name.to_string()]
    } else {
        let w = wrap(face.name, (inner / (8.0 * big)).floor().max(4.0) as usize);
        if w.len() <= 2 { w } else { vec![face.name.to_string()] }
    };
    let mut ts = big;
    while ts > 1.0 && title_lines.iter().any(|l| TextBatch::width(l, ts) > inner) {
        ts -= 1.0;
    }
    for (k, l) in title_lines.iter().enumerate() {
        let nw = TextBatch::width(l, ts);
        r.text.draw(c.x - nw * 0.5, top + 19.0 * u + k as f32 * 10.0 * ts, ts, [1.0, 1.0, 1.0, ta], l);
    }
    let max_chars = (inner / (8.0 * small)).floor().max(8.0) as usize;
    let mut y = c.y + 10.0 * u;
    let line_h = 10.0 * small;
    for (txt, pol) in &face.lines {
        let col = match pol {
            1 => [0.45, 1.0, 0.55, ta],
            -1 => [1.0, 0.42, 0.42, ta],
            _ => [0.92, 0.92, 1.0, ta],
        };
        for l in wrap(txt, max_chars) {
            if y > c.y + half.y - line_h {
                break;
            }
            r.text.draw(c.x - half.x + 7.0 * u, y, small, col, &l);
            y += line_h;
        }
    }
    y += line_h * 0.4;
    for l in wrap(face.flavour, max_chars) {
        if y > c.y + half.y - line_h {
            break;
        }
        r.text.draw(c.x - half.x + 7.0 * u, y, small, [0.62, 0.64, 0.74, ta], &l);
        y += line_h;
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

fn slot_x(i: usize, n: usize, w: f32, u: f32) -> f32 {
    let gap = 222.0 * u;
    w * 0.5 + (i as f32 - (n as f32 - 1.0) * 0.5) * gap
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
    if opts.hidden {
        menu.ease(None, dt);
        if show_perf {
            overlay(r, world, perf, adapter, mods, line, ui, hf);
        }
        return;
    }
    if opts.tags && matches!(world.phase, RoundPhase::Fighting | RoundPhase::Ending { .. }) {
        for p in world.players.iter().filter(|p| p.alive) {
            let pos = p.prev.lerp(p.pos, alpha) + Vec2::new(0.0, 1.45);
            let sp = r.world_to_screen(world, pos);
            line.clear();
            let _ = write!(line, "P{}", p.index + 1);
            let tw = TextBatch::width(line, ui);
            r.text.draw(sp.x - tw * 0.5 + ui, sp.y + ui, ui, [0.0, 0.0, 0.0, 0.7], line);
            r.text.draw(sp.x - tw * 0.5, sp.y, ui, owner(p.index as usize), line);
        }
    }

    // Scores, round, active law.
    if world.players.len() >= 2 {
        line.clear();
        let _ = write!(line, "ROUND {}   FIRST TO {}", world.round, world.rounds_to_win);
        let rw = TextBatch::width(line, ui);
        r.text.draw(wf * 0.5 - rw * 0.5, 8.0 * ui, ui, [0.86, 0.9, 1.0, 1.0], line);
        let n = world.players.len();
        if n <= 4 {
            for (i, p) in world.players.iter().enumerate() {
                line.clear();
                let _ = write!(line, "{}", p.score);
                let x = wf * 0.5 + (i as f32 - (n as f32 - 1.0) * 0.5) * 64.0 * ui - 8.0 * ui;
                r.text.draw(x, 20.0 * ui, ui * 2.0, owner(i), line);
            }
        } else {
            // Below the law tag / overflow line so a wide row never runs into them.
            score_row(r, world, 26.0 * ui, ui, wf, line);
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

    match world.phase {
        RoundPhase::Ending { winner, .. } => {
            let (msg, col) = match winner {
                Some(i) => (format!("{} TAKES THE ROUND", name(i as usize)), owner(i as usize)),
                None => ("DRAW".to_string(), [1.0; 4]),
            };
            centered(r, hf * 0.3, ui * 3.0, col, &msg);
            menu.ease(None, dt);
        }
        RoundPhase::Picking(ps) => {
            backdrop(r, 0.72);
            let picker = ps.picker as usize;
            let t = (ps.ticks as f32 + alpha) / 120.0;
            menu.ease(if ps.chosen.is_none() { Some(ps.cursor) } else { ps.chosen }, dt);
            let n = ps.n_offers as usize;
            let reveal = ps.chosen.map(|_| (ps.chosen_ticks as f32 / PICK_REVEAL as f32).clamp(0.0, 1.0)).unwrap_or(0.0);
            // Big blob peeking from the bottom, looking at the highlighted card.
            let look_x = (slot_x(ps.cursor as usize, n, wf, u) - wf * 0.5) / (wf * 0.5);
            let col = owner(picker);
            let br = 120.0 * u;
            r.extras.ui.push(XInst {
                a: [wf * 0.5, hf + br * 0.35, br, br],
                b: col,
                c: [uik::BLOB, look_x * 1.4, 0.9, ((t * 0.9).fract() > 0.96) as u8 as f32],
                d: [0.0; 4],
            });
            for i in 0..n {
                let Some(card) = world.cards.get(ps.offers[i]) else { continue };
                let face = card_face(card);
                let flip = ((t - 0.12 * i as f32) / 0.35).clamp(0.0, 1.0);
                let is_chosen = ps.chosen == Some(i as u8);
                let fade = if ps.chosen.is_some() && !is_chosen { 1.0 - reveal } else { 1.0 };
                let chosen = if is_chosen { reveal.clamp(0.2, 1.0) } else { 0.0 };
                let cy = hf * 0.47 + if ps.chosen.is_some() && !is_chosen { reveal * 40.0 * u } else { 0.0 };
                draw_card(
                    r,
                    &face,
                    Vec2::new(slot_x(i, n, wf, u), cy),
                    u,
                    flip,
                    menu.hover[i],
                    chosen,
                    fade,
                    i as f32 * 0.37 + ps.offers[i] as f32 * 0.11,
                );
            }
            line.clear();
            let _ = write!(line, "{} PICKS A CARD", name(picker));
            centered(r, 40.0 * ui, ui * 2.0, col, line);
            if n == 4 {
                centered(r, 62.0 * ui, ui, [1.0, 0.85, 0.4, 1.0], "UNDERDOG: 4 CHOICES");
            }
            centered(r, 72.0 * ui, ui, [0.7, 0.74, 0.86, 1.0], "A/D or STICK choose    SPACE / CLICK / (A) take");
        }
        RoundPhase::Voting(vs) => {
            backdrop(r, 0.72);
            let t = (vs.ticks as f32 + alpha) / 120.0;
            let n = vs.options.len();
            let reveal = vs.result.map(|_| (vs.result_ticks as f32 / VOTE_REVEAL as f32).clamp(0.0, 1.0)).unwrap_or(0.0);
            menu.ease(vs.result.or(Some(vs.cursors[0])), dt);
            for (i, &o) in vs.options.iter().enumerate() {
                let law = Law::ALL[o as usize];
                let face = law_face(law);
                let flip = ((t - 0.12 * i as f32) / 0.35).clamp(0.0, 1.0);
                let won = vs.result == Some(i as u8);
                let fade = if vs.result.is_some() && !won { 1.0 - reveal * 0.8 } else { 1.0 };
                let chosen = if won { reveal.max(0.2) } else { 0.0 };
                let x = slot_x(i, n, wf, u);
                draw_card(r, &face, Vec2::new(x, hf * 0.47), u, flip, menu.hover[i], chosen, fade, i as f32 * 0.5 + 3.0);
                // Vote markers under the card: filled = voted, hollow = still choosing.
                let np = world.players.len().min(vs.votes.len());
                for p in 0..np {
                    let voted = vs.votes[p] == i as u8;
                    let hovering = vs.votes[p] == u8::MAX && vs.cursors[p] == i as u8;
                    if voted || hovering {
                        let m = marker_pos(p, np, x, hf * 0.47 + 150.0 * u, u);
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
            let _ = write!(line, "{left}s    ties go to the trailing player    A/D + SPACE");
            centered(r, 62.0 * ui, ui, [0.7, 0.74, 0.86, 1.0], line);
        }
        RoundPhase::MatchOver { winner, .. } => {
            backdrop(r, 0.6);
            let col = owner(winner as usize);
            line.clear();
            let _ = write!(line, "{} WINS THE MATCH", name(winner as usize));
            centered(r, hf * 0.36, ui * 3.0, col, line);
            if world.players.len() <= 4 {
                line.clear();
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
    fn every_player_slot_has_a_name() {
        assert_eq!(name(0), "PINK");
        assert_eq!(name(3), "AMBER");
        let mut names: Vec<&str> = (0..ss_sim::MAX_PLAYERS).map(name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ss_sim::MAX_PLAYERS);
    }
}
