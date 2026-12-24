//! Character creator (main menu > CHARACTERS): build a look for your blob from
//! original procedural parts, drag them onto the body, then resize, tilt,
//! recolour, mirror and layer them. Characters are saved to `characters.ron`
//! and worn by local players (P1..P4) and, online, by you.
//!
//! Immediate-mode screen: [`Creator::frame`] reads the pointer / keys, edits the
//! current character and draws itself in one pass. Mouse first; arrows nudge,
//! Q / E tilt, + / - resize, M mirror, F flip, Delete removes, Esc leaves.

use glam::Vec2;
use ss_audio::SoundId;
use ss_render::Renderer;
use ss_render::avatar::{self, Look, MAX_OFFSET, MAX_PARTS, MAX_SCALE, MIN_SCALE, PART_UNIT, Part, PartDef, Slot};
use ss_render::color::{Style, hex};
use ss_render::text::TextBatch;
use ss_render::ui::{XInst, uik};

use crate::input::Action;
use crate::looks::{MAX_CHARACTERS, WEARERS, Wardrobe};

/// Pointer state for one frame (window pixels).
#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
    pub pos: Vec2,
    /// Left button held.
    pub down: bool,
    /// Left button went down this frame.
    pub pressed: bool,
    /// Wheel notches this frame (up = positive).
    pub wheel: f32,
}

pub struct Frame<'a> {
    pub pointer: Pointer,
    pub actions: &'a [Action],
    pub typed: &'a str,
    pub dt: f32,
    pub text_mult: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    /// Pressed on a palette tile; becomes a `Move` of a new part once the pointer travels.
    Tile {
        style: u8,
        from: Vec2,
    },
    Move {
        idx: usize,
        twin: Option<usize>,
        grab: Vec2,
    },
    Scale {
        idx: usize,
        twin: Option<usize>,
        d0: f32,
        s0: f32,
    },
    Rotate {
        idx: usize,
        twin: Option<usize>,
        a0: f32,
        r0: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// Leave the creator (the caller saves the wardrobe).
    Done,
}

pub struct Creator {
    pub wardrobe: Wardrobe,
    cur: usize,
    sel: Option<usize>,
    tab: usize,
    drag: Drag,
    naming: bool,
    symmetry: bool,
    /// Preview body colour (owner palette index).
    body_col: usize,
    template: usize,
    time: f32,
    blink: f32,
    blink_in: f32,
    note: Option<(String, f32)>,
    pub sfx: Vec<SoundId>,
    pub changed: bool,
    presets: Vec<Look>,
}

const NUDGE: f32 = 0.04;
const TILT: f32 = 0.12;
const GROW: f32 = 1.08;

struct Layout {
    u: f32,
    ts: f32,
    stage_c: Vec2,
    stage_h: Vec2,
    right_c: Vec2,
    right_h: Vec2,
    body: Vec2,
    r: f32,
}

impl Creator {
    pub fn new(mut wardrobe: Wardrobe) -> Self {
        if wardrobe.characters.is_empty() {
            let mut l = Look::classic();
            l.name = "PLAYER 1".into();
            wardrobe.characters.push(l);
            wardrobe.wear(0, Some(0));
        }
        let cur = wardrobe.wearer_of(0).unwrap_or(0).min(wardrobe.characters.len() - 1);
        Self {
            wardrobe,
            cur,
            sel: None,
            tab: 0,
            drag: Drag::None,
            naming: false,
            symmetry: true,
            body_col: 0,
            template: 1,
            time: 0.0,
            blink: 0.0,
            blink_in: 2.5,
            note: None,
            sfx: Vec::new(),
            changed: true,
            presets: Look::presets(),
        }
    }

    /// Text keys go to the name field (the game routes keys accordingly).
    pub fn typing(&self) -> bool {
        self.naming
    }

    /// Select a part (headless screenshots / tests).
    pub fn select(&mut self, i: Option<usize>) {
        self.sel = i.filter(|&i| i < self.look().parts.len());
    }

    pub fn load_template(&mut self, i: usize) {
        let p = self.presets[i % self.presets.len()].clone();
        let name = self.look().name.clone();
        *self.look_mut() = Look { name, ..p };
        self.sel = None;
        self.changed = true;
    }

    fn look(&self) -> &Look {
        &self.wardrobe.characters[self.cur]
    }

    fn look_mut(&mut self) -> &mut Look {
        self.changed = true;
        &mut self.wardrobe.characters[self.cur]
    }

    fn say(&mut self, s: &str) {
        self.note = Some((s.to_string(), 2.5));
    }

    fn layout(r: &Renderer, mult: f32) -> Layout {
        let (w, h) = r.size();
        let (wf, hf) = (w as f32, h as f32);
        let u = (hf / 540.0).max(0.6);
        let ts = (hf / 540.0 * mult).round().max(1.0);
        let cy = hf * 0.5 - 6.0 * u;
        let stage_c = Vec2::new(wf * 0.285, cy);
        let stage_h = Vec2::new(wf * 0.25, 208.0 * u);
        let right_c = Vec2::new(wf * 0.77, cy);
        let right_h = Vec2::new(wf * 0.205, 208.0 * u);
        let r = (92.0 * u).min(stage_h.x * 0.36);
        Layout { u, ts, stage_c, stage_h, right_c, right_h, body: stage_c + Vec2::new(0.0, 22.0 * u), r }
    }

    // ---------------------------------------------------------------- geometry

    fn part_center(l: &Layout, p: &Part) -> Vec2 {
        l.body + Vec2::new(p.pos[0], -p.pos[1]) * l.r
    }

    fn part_half(l: &Layout, p: &Part) -> f32 {
        PART_UNIT * l.r * p.scale
    }

    fn scale_handle(l: &Layout, p: &Part) -> Vec2 {
        Self::part_center(l, p) + Vec2::splat(std::f32::consts::FRAC_1_SQRT_2) * (Self::part_half(l, p) * 1.04 + 4.0 * l.u)
    }

    fn rotate_handle(l: &Layout, p: &Part) -> Vec2 {
        let (s, c) = p.rot.sin_cos();
        Self::part_center(l, p) + Vec2::new(-s, -c) * (Self::part_half(l, p) * 1.04 + 12.0 * l.u)
    }

    fn to_body(l: &Layout, px: Vec2) -> Vec2 {
        let v = (px - l.body) / l.r;
        Vec2::new(v.x, -v.y)
    }

    /// Topmost part under the pointer.
    fn hit_part(&self, l: &Layout, at: Vec2) -> Option<usize> {
        self.look()
            .parts
            .iter()
            .enumerate()
            .rev()
            .find(|(_, p)| at.distance(Self::part_center(l, p)) < (Self::part_half(l, p) * 0.8).max(9.0 * l.u))
            .map(|(i, _)| i)
    }

    /// The mirrored partner of part `i` (same style, opposite side), when symmetry is on.
    fn twin_of(&self, i: usize) -> Option<usize> {
        if !self.symmetry {
            return None;
        }
        let parts = &self.look().parts;
        let a = parts.get(i)?;
        if a.pos[0].abs() < 0.02 {
            return None;
        }
        parts.iter().enumerate().find_map(|(k, b)| {
            (k != i
                && b.style == a.style
                && b.flip != a.flip
                && (a.pos[0] + b.pos[0]).abs() < 0.06
                && (a.pos[1] - b.pos[1]).abs() < 0.06
                && (a.scale - b.scale).abs() < 0.06
                && (a.rot + b.rot).abs() < 0.08)
                .then_some(k)
        })
    }

    /// Apply `f` to part `i` and mirror the result onto `twin`.
    fn edit(&mut self, i: usize, twin: Option<usize>, f: impl Fn(&mut Part)) {
        let look = self.look_mut();
        let Some(p) = look.parts.get_mut(i) else { return };
        f(p);
        *p = p.sanitized();
        let m = *p;
        if let Some(t) = twin.and_then(|t| look.parts.get_mut(t)) {
            t.pos = [-m.pos[0], m.pos[1]];
            t.scale = m.scale;
            t.rot = -m.rot;
            t.color = m.color;
        }
    }

    // ---------------------------------------------------------------- part ops

    fn add(&mut self, d: &PartDef) -> Option<usize> {
        let need = if d.pair { 2 } else { 1 };
        if self.look().parts.len() + need > MAX_PARTS {
            self.say(&format!("{MAX_PARTS} PARTS MAX: REMOVE ONE FIRST"));
            self.sfx.push(SoundId::UiBack);
            return None;
        }
        let look = self.look_mut();
        if d.pair {
            look.parts.push(Part::new(d, -1.0));
        }
        look.parts.push(Part::new(d, 1.0));
        self.sfx.push(SoundId::UiConfirm);
        Some(self.look().parts.len() - 1)
    }

    /// Swap the selected part (and its twin) to style `d`, keeping placement.
    fn swap(&mut self, i: usize, d: &PartDef) {
        let twin = self.twin_of(i);
        let look = self.look_mut();
        for k in std::iter::once(i).chain(twin) {
            if let Some(p) = look.parts.get_mut(k) {
                p.style = d.id;
                p.color = d.color;
            }
        }
        self.sfx.push(SoundId::UiConfirm);
    }

    fn delete(&mut self, i: usize) {
        let twin = self.twin_of(i);
        let look = self.look_mut();
        let mut del = vec![i];
        del.extend(twin);
        del.sort_unstable_by(|a, b| b.cmp(a));
        for k in del {
            if k < look.parts.len() {
                look.parts.remove(k);
            }
        }
        self.sel = None;
        self.sfx.push(SoundId::UiBack);
    }

    fn mirror_copy(&mut self, i: usize) {
        if self.look().parts.len() >= MAX_PARTS {
            self.say(&format!("{MAX_PARTS} PARTS MAX: REMOVE ONE FIRST"));
            return;
        }
        let mut p = self.look().parts[i];
        p.pos[0] = if p.pos[0].abs() < 0.05 { p.pos[0] + 0.3 } else { -p.pos[0] };
        p.flip = !p.flip;
        p.rot = -p.rot;
        let look = self.look_mut();
        look.parts.insert(i + 1, p);
        self.sel = Some(i + 1);
        self.sfx.push(SoundId::UiConfirm);
    }

    fn restack(&mut self, i: usize, up: bool) {
        let n = self.look().parts.len();
        let j = if up { i + 1 } else { i.wrapping_sub(1) };
        if j < n {
            self.look_mut().parts.swap(i, j);
            self.sel = Some(j);
            self.sfx.push(SoundId::UiMove);
        }
    }

    fn switch_char(&mut self, d: i32) {
        let n = self.wardrobe.characters.len() as i32;
        self.cur = (self.cur as i32 + d).rem_euclid(n) as usize;
        self.sel = None;
        self.naming = false;
        self.sfx.push(SoundId::UiMove);
    }

    fn new_char(&mut self, copy: bool) {
        if self.wardrobe.characters.len() >= MAX_CHARACTERS {
            self.say("CHARACTER LIST IS FULL");
            return;
        }
        let mut l = if copy { self.look().clone() } else { Look::classic() };
        l.name = if copy { avatar::clean_name(&format!("{} 2", l.name)) } else { format!("PLAYER {}", self.wardrobe.characters.len() + 1) };
        self.wardrobe.characters.push(l);
        self.cur = self.wardrobe.characters.len() - 1;
        self.sel = None;
        self.changed = true;
        self.sfx.push(SoundId::UiConfirm);
    }

    fn delete_char(&mut self) {
        if self.wardrobe.characters.len() <= 1 {
            // Keep one: reset it instead.
            let name = self.look().name.clone();
            *self.look_mut() = Look { name, ..Look::classic() };
            self.say("RESET TO THE CLASSIC FACE");
        } else {
            self.wardrobe.remove(self.cur);
            self.cur = self.cur.min(self.wardrobe.characters.len() - 1);
            self.changed = true;
        }
        self.sel = None;
        self.sfx.push(SoundId::UiBack);
    }

    // ---------------------------------------------------------------- frame

    /// Handle input and draw. Call after the HUD has been built for this frame.
    pub fn frame(&mut self, r: &mut Renderer, f: &Frame) -> Option<Out> {
        let l = Self::layout(r, f.text_mult);
        let p = f.pointer;
        self.time += f.dt;
        self.blink_in -= f.dt;
        if self.blink_in <= 0.0 {
            self.blink = 1.0;
            self.blink_in = 2.0 + (self.time * 7.31).sin().abs() * 3.0;
        }
        self.blink = (self.blink - f.dt * 8.0).max(0.0);
        if let Some((_, t)) = &mut self.note {
            *t -= f.dt;
            if *t <= 0.0 {
                self.note = None;
            }
        }
        if self.sel.is_some_and(|s| s >= self.look().parts.len()) {
            self.sel = None;
        }
        let mut out = None;

        // 1. An ongoing drag follows the pointer.
        self.update_drag(&l, p);

        // 2. Chrome (buttons, palette) and its clicks.
        let mut consumed = !p.pressed || !matches!(self.drag, Drag::None);
        let (w, h) = r.size();
        let (wf, hf) = (w as f32, h as f32);
        let u = l.u;
        let ts = l.ts;
        r.extras.ui.push(XInst {
            a: [wf * 0.5, hf * 0.5, wf * 0.5, hf * 0.5],
            b: [0.01, 0.012, 0.03, 0.72],
            c: [uik::BACKDROP, 0.0, 0.0, 0.0],
            d: [0.0; 4],
        });
        let accent = hex(Style::owners()[0]);
        let title = "CHARACTER CREATOR";
        let tsz = ts * 2.0;
        let tw = TextBatch::width(title, tsz);
        let ty = (l.stage_c.y - l.stage_h.y) * 0.5 - 4.0 * tsz;
        r.text.draw(wf * 0.5 - tw * 0.5 + 2.0 * u, ty + 2.0 * u, tsz, [0.0, 0.0, 0.0, 0.6], title);
        r.text.draw(wf * 0.5 - tw * 0.5, ty, tsz, [1.0; 4], title);
        let panel_fill = [0.03, 0.035, 0.07, 0.82];
        let panel_edge = [0.25, 0.28, 0.4, 0.6];
        r.extras.ui.panel(l.stage_c, l.stage_h, panel_fill, panel_edge);
        r.extras.ui.panel(l.right_c, l.right_h, panel_fill, panel_edge);

        // Stage top: character switcher and name.
        let top = l.stage_c.y - l.stage_h.y + 18.0 * u;
        let bh = 10.0 * u + 4.0 * ts;
        let n_chars = self.wardrobe.characters.len();
        if self.button(
            r,
            &l,
            Vec2::new(l.stage_c.x - l.stage_h.x + 24.0 * u, top),
            Vec2::new(14.0 * u, bh),
            "<",
            false,
            n_chars > 1,
            p,
            &mut consumed,
        ) {
            self.switch_char(-1);
        }
        if self.button(
            r,
            &l,
            Vec2::new(l.stage_c.x + l.stage_h.x - 24.0 * u, top),
            Vec2::new(14.0 * u, bh),
            ">",
            false,
            n_chars > 1,
            p,
            &mut consumed,
        ) {
            self.switch_char(1);
        }
        let caret = if self.naming && (self.time * 2.0).fract() < 0.5 { "_" } else { " " };
        let name_label = format!("{}{}", self.look().name, if self.naming { caret } else { "" });
        let name_half = Vec2::new(l.stage_h.x - 50.0 * u, bh);
        if self.button(r, &l, Vec2::new(l.stage_c.x, top), name_half, &name_label, self.naming, true, p, &mut consumed) {
            self.naming = !self.naming;
            self.sel = None;
        }
        let count = format!("CHARACTER {} OF {}   (CLICK THE NAME TO RENAME)", self.cur + 1, n_chars);
        let cw = TextBatch::width(&count, ts);
        r.text.draw(l.stage_c.x - cw * 0.5, top + bh + 5.0 * u, ts, [0.6, 0.64, 0.78, 1.0], &count);

        // Stage bottom: symmetry and preview colour.
        let bot = l.stage_c.y + l.stage_h.y - 18.0 * u;
        let sym = if self.symmetry { "SYMMETRY: ON" } else { "SYMMETRY: OFF" };
        let half_w = l.stage_h.x * 0.5 - 14.0 * u;
        if self.button(
            r,
            &l,
            Vec2::new(l.stage_c.x - l.stage_h.x * 0.5, bot),
            Vec2::new(half_w, bh),
            sym,
            self.symmetry,
            true,
            p,
            &mut consumed,
        ) {
            self.symmetry = !self.symmetry;
            self.sfx.push(SoundId::UiMove);
        }
        let owners = Style::owners();
        let cname = Style::OWNER_NAMES.get(self.body_col).copied().unwrap_or("COLOUR");
        let preview = format!("PREVIEW: {cname}");
        if self.button(
            r,
            &l,
            Vec2::new(l.stage_c.x + l.stage_h.x * 0.5, bot),
            Vec2::new(half_w, bh),
            &preview,
            false,
            true,
            p,
            &mut consumed,
        ) {
            self.body_col = (self.body_col + 1) % owners.len();
            self.sfx.push(SoundId::UiMove);
        }

        // Right panel: slot tabs.
        let inner_l = l.right_c.x - l.right_h.x + 10.0 * u;
        let inner_w = l.right_h.x * 2.0 - 20.0 * u;
        let rtop = l.right_c.y - l.right_h.y;
        let tab_w = inner_w / Slot::ALL.len() as f32;
        for (k, s) in Slot::ALL.iter().enumerate() {
            let c = Vec2::new(inner_l + tab_w * (k as f32 + 0.5), rtop + 18.0 * u);
            if self.button(r, &l, c, Vec2::new(tab_w * 0.5 - 2.0 * u, bh), s.label(), self.tab == k, true, p, &mut consumed)
                && self.tab != k
            {
                self.tab = k;
                self.sfx.push(SoundId::UiMove);
            }
        }
        // Palette tiles.
        let slot = Slot::ALL[self.tab];
        let cols = 7usize;
        let tile = inner_w / cols as f32;
        let grid_top = rtop + 18.0 * u + bh + 8.0 * u;
        let player = hex(owners[self.body_col]);
        let mut hover_label: Option<String> = None;
        for (k, d) in avatar::parts_in(slot).enumerate() {
            let c = Vec2::new(inner_l + tile * ((k % cols) as f32 + 0.5), grid_top + tile * ((k / cols) as f32 + 0.5));
            let half = Vec2::splat(tile * 0.5 - 2.5 * u);
            let hot = (p.pos - c).abs().cmple(half).all();
            let used = self.look().parts.iter().any(|q| q.style == d.id);
            let fill = if hot { [0.12, 0.13, 0.22, 0.95] } else { [0.06, 0.065, 0.11, 0.9] };
            r.extras.ui.panel(c, half, fill, if used { accent } else { [0.2, 0.22, 0.32, 0.5] });
            r.avatar.ui.push(avatar::body_inst(c + Vec2::new(0.0, 4.0 * u), tile * 0.3, player, self.time));
            let mut part = Part::new(d, 1.0);
            part.rot = 0.0;
            let thumb = (tile * 0.42 / d.scale.max(1.0).sqrt()).min(tile * 0.36);
            let look_dir = (p.pos - c).normalize_or_zero() * Vec2::new(1.0, -1.0);
            r.avatar.ui.push(avatar::screen_inst(&part, c, thumb, player, look_dir, 0.0, 0.0, self.time));
            if hot {
                hover_label = Some(format!("{} {}", d.label, slot_noun(slot)));
                if p.pressed && !consumed {
                    consumed = true;
                    self.drag = Drag::Tile { style: d.id, from: p.pos };
                }
            }
        }
        let rows = avatar::parts_in(slot).count().div_ceil(cols).max(2);
        let mut y = grid_top + tile * rows as f32 + 10.0 * u;

        // Selected part: label, colours, tools.
        let sel = self.sel;
        let sel_label = match (hover_label.clone(), sel.and_then(|i| self.look().parts.get(i))) {
            (Some(h), _) => format!("ADD {h}"),
            (None, Some(sp)) => {
                let d = avatar::part_def(sp.style);
                format!("SELECTED: {} {}", d.map_or("?", |d| d.label), d.map_or("", |d| slot_noun(d.slot)))
            }
            (None, None) => "CLICK TO ADD, OR DRAG ONTO THE BLOB".into(),
        };
        let mut sel_label = sel_label;
        while TextBatch::width(&sel_label, ts) > inner_w && sel_label.len() > 4 {
            sel_label.pop();
        }
        let lw = TextBatch::width(&sel_label, ts);
        r.text.draw(l.right_c.x - lw * 0.5, y, ts, [0.85, 0.88, 1.0, 1.0], &sel_label);
        y += 8.0 * ts + 8.0 * u;
        let n_col = avatar::COLORS.len();
        let sw = inner_w / n_col as f32;
        for k in 0..n_col {
            let c = Vec2::new(inner_l + sw * (k as f32 + 0.5), y + sw * 0.5);
            let half = Vec2::splat(sw * 0.5 - 2.0 * u);
            let (rgb, ink) = avatar::part_rgb(k as u8, player);
            let rgb = if ink { hex(Style::INK) } else { [rgb[0], rgb[1], rgb[2], 1.0] };
            let on = sel.and_then(|i| self.look().parts.get(i)).is_some_and(|sp| sp.color as usize == k);
            let edge = if on { [1.0, 1.0, 1.0, 1.0] } else { [0.35, 0.38, 0.5, 0.7] };
            r.extras.ui.panel(c, half, [rgb[0], rgb[1], rgb[2], if sel.is_some() { 1.0 } else { 0.35 }], edge);
            if k == avatar::C_PLAYER as usize {
                r.text.draw(c.x - 4.0 * ts, c.y - 4.0 * ts, ts, [0.0, 0.0, 0.0, 0.8], "P");
            }
            if p.pressed && !consumed && (p.pos - c).abs().cmple(half).all() {
                consumed = true;
                if let Some(i) = sel {
                    let twin = self.twin_of(i);
                    self.edit(i, twin, |q| q.color = k as u8);
                    self.sfx.push(SoundId::UiMove);
                } else {
                    self.say("SELECT A PART FIRST");
                }
            }
        }
        y += sw + 8.0 * u;
        let has = sel.is_some();
        let tw3 = inner_w / 3.0;
        let row = |k: usize, y: f32| Vec2::new(inner_l + tw3 * (k as f32 + 0.5), y + bh);
        let bhalf = Vec2::new(tw3 * 0.5 - 3.0 * u, bh);
        if self.button(r, &l, row(0, y), bhalf, "MIRROR COPY", false, has, p, &mut consumed) {
            self.mirror_copy(sel.unwrap_or(0));
        }
        if self.button(r, &l, row(1, y), bhalf, "FLIP", false, has, p, &mut consumed)
            && let Some(i) = sel
        {
            self.look_mut().parts[i].flip ^= true;
            self.sfx.push(SoundId::UiMove);
        }
        if self.button(r, &l, row(2, y), bhalf, "REMOVE", false, has, p, &mut consumed)
            && let Some(i) = sel
        {
            self.delete(i);
        }
        y += bh * 2.0 + 6.0 * u;
        if self.button(r, &l, row(0, y), bhalf, "TO FRONT", false, has, p, &mut consumed)
            && let Some(i) = sel
        {
            self.restack(i, true);
        }
        if self.button(r, &l, row(1, y), bhalf, "TO BACK", false, has, p, &mut consumed)
            && let Some(i) = sel
        {
            self.restack(i, false);
        }
        if self.button(r, &l, row(2, y), bhalf, "RESET SIZE", false, has, p, &mut consumed)
            && let Some(i) = sel
        {
            let twin = self.twin_of(i);
            let d = avatar::part_def(self.look().parts[i].style).map_or(1.0, |d| d.scale);
            self.edit(i, twin, |q| {
                q.scale = d;
                q.rot = 0.0;
            });
            self.sfx.push(SoundId::UiMove);
        }
        y += bh * 2.0 + 6.0 * u;
        let tw4 = inner_w / 4.0;
        let row4 = |k: usize| Vec2::new(inner_l + tw4 * (k as f32 + 0.5), y + bh);
        let b4 = Vec2::new(tw4 * 0.5 - 3.0 * u, bh);
        let steps: [(&str, f32, f32); 4] =
            [("SMALLER", 1.0 / GROW, 0.0), ("BIGGER", GROW, 0.0), ("TILT L", 1.0, TILT), ("TILT R", 1.0, -TILT)];
        for (k, (label, ds, dr)) in steps.iter().enumerate() {
            if self.button(r, &l, row4(k), b4, label, false, has, p, &mut consumed)
                && let Some(i) = sel
            {
                let twin = self.twin_of(i);
                let (ds, dr) = (*ds, *dr);
                self.edit(i, twin, |q| {
                    q.scale *= ds;
                    q.rot += dr;
                });
                self.sfx.push(SoundId::UiMove);
            }
        }
        y += bh * 2.0 + 10.0 * u;
        for hint in
            ["DRAG PARTS AROUND THE BLOB", "CORNER HANDLE OR WHEEL: SIZE", "TOP HANDLE OR Q / E: TILT", "ARROWS: NUDGE   DEL: REMOVE"]
        {
            let hw = TextBatch::width(hint, ts);
            if y + 8.0 * ts < l.right_c.y + l.right_h.y - 4.0 * u {
                r.text.draw(l.right_c.x - hw * 0.5, y, ts, [0.55, 0.6, 0.74, 1.0], hint);
            }
            y += 10.0 * ts;
        }

        // Bottom bar: characters and who wears this one.
        let by = hf - 22.0 * u - bh;
        let tpl = format!("TEMPLATE: {}", self.presets[self.template % self.presets.len()].name);
        let labels: [&str; 4] = ["NEW", "COPY", "DELETE", &tpl];
        let pad = 16.0 * u;
        let wear_w = 4.0 * (TextBatch::width("P1", ts) + pad) + TextBatch::width("WORN BY", ts) + 8.0 * u;
        let done_w = TextBatch::width("DONE", ts) + pad * 2.0;
        let mut total = labels.iter().map(|s| TextBatch::width(s, ts) + pad).sum::<f32>() + wear_w + done_w + 8.0 * u * 6.0;
        total = total.min(wf - 8.0 * u);
        let mut x = wf * 0.5 - total * 0.5;
        for (k, lab) in labels.iter().enumerate() {
            let bw = TextBatch::width(lab, ts) + pad;
            let c = Vec2::new(x + bw * 0.5, by);
            if self.button(r, &l, c, Vec2::new(bw * 0.5, bh), lab, false, true, p, &mut consumed) {
                match k {
                    0 => self.new_char(false),
                    1 => self.new_char(true),
                    2 => self.delete_char(),
                    _ => {
                        self.load_template(self.template);
                        self.template = (self.template + 1) % self.presets.len();
                        self.sfx.push(SoundId::UiConfirm);
                    }
                }
            }
            x += bw + 8.0 * u;
        }
        r.text.draw(x, by - 4.0 * ts, ts, [0.7, 0.75, 0.9, 1.0], "WORN BY");
        x += TextBatch::width("WORN BY", ts) + 8.0 * u;
        for k in 0..WEARERS {
            let lab = format!("P{}", k + 1);
            let bw = TextBatch::width(&lab, ts) + pad;
            let on = self.wardrobe.wearer_of(k) == Some(self.cur);
            if self.button(r, &l, Vec2::new(x + bw * 0.5, by), Vec2::new(bw * 0.5 - 1.0 * u, bh), &lab, on, true, p, &mut consumed) {
                self.wardrobe.wear(k, if on { None } else { Some(self.cur) });
                self.changed = true;
                self.sfx.push(SoundId::UiMove);
            }
            x += bw;
        }
        x += 8.0 * u;
        if self.button(r, &l, Vec2::new(x + done_w * 0.5, by), Vec2::new(done_w * 0.5, bh), "DONE", true, true, p, &mut consumed) {
            out = Some(Out::Done);
        }
        if let Some((n, _)) = &self.note {
            let nw = TextBatch::width(n, ts);
            r.text.draw(wf * 0.5 - nw * 0.5, by - bh - 14.0 * u - 8.0 * ts, ts, [1.0, 0.6, 0.45, 1.0], n);
        }

        // 3. Stage clicks: handles, then parts (topmost first), else deselect.
        let in_stage = (p.pos - l.stage_c).abs().cmple(l.stage_h).all();
        if p.pressed && !consumed && in_stage {
            consumed = true;
            self.naming = false;
            let hr = 9.0 * u;
            let sel_part = sel.and_then(|i| self.look().parts.get(i).copied().map(|q| (i, q)));
            if let Some((i, sp)) = sel_part
                && p.pos.distance(Self::scale_handle(&l, &sp)) < hr * 1.4
            {
                let c = Self::part_center(&l, &sp);
                self.drag = Drag::Scale { idx: i, twin: self.twin_of(i), d0: p.pos.distance(c).max(1.0), s0: sp.scale };
            } else if let Some((i, sp)) = sel_part
                && p.pos.distance(Self::rotate_handle(&l, &sp)) < hr * 1.4
            {
                let c = Self::part_center(&l, &sp);
                self.drag = Drag::Rotate { idx: i, twin: self.twin_of(i), a0: screen_angle(p.pos - c), r0: sp.rot };
            } else if let Some(i) = self.hit_part(&l, p.pos) {
                let sp = self.look().parts[i];
                self.sel = Some(i);
                let grab = Self::to_body(&l, p.pos) - Vec2::from(sp.pos);
                self.drag = Drag::Move { idx: i, twin: self.twin_of(i), grab };
                self.sfx.push(SoundId::UiMove);
            } else {
                self.sel = None;
            }
        }
        let _ = consumed;
        // Wheel resizes the selected (or hovered) part.
        if p.wheel != 0.0
            && let Some(i) = self.sel.or_else(|| self.hit_part(&l, p.pos))
        {
            let twin = self.twin_of(i);
            let k = GROW.powf(p.wheel);
            self.edit(i, twin, |q| q.scale *= k);
        }

        // 4. Keys.
        for a in f.actions {
            if self.naming {
                match a {
                    Action::Backspace => {
                        let mut n = self.look().name.clone();
                        n.pop();
                        self.look_mut().name = n;
                    }
                    Action::Confirm | Action::Back | Action::Pause => {
                        self.naming = false;
                        let n = avatar::clean_name(&self.look().name);
                        self.look_mut().name = n;
                    }
                    _ => {}
                }
                continue;
            }
            match (a, self.sel) {
                (Action::Back | Action::Pause, _) => out = Some(Out::Done),
                (Action::Backspace, Some(i)) => self.delete(i),
                (Action::Left | Action::Right | Action::Up | Action::Down, Some(i)) => {
                    let d = match a {
                        Action::Left => Vec2::new(-NUDGE, 0.0),
                        Action::Right => Vec2::new(NUDGE, 0.0),
                        Action::Up => Vec2::new(0.0, NUDGE),
                        _ => Vec2::new(0.0, -NUDGE),
                    };
                    let twin = self.twin_of(i);
                    self.edit(i, twin, |q| q.pos = [q.pos[0] + d.x, q.pos[1] + d.y]);
                }
                (Action::Left | Action::Right, None) => {
                    let n = Slot::ALL.len();
                    self.tab = if *a == Action::Left { (self.tab + n - 1) % n } else { (self.tab + 1) % n };
                    self.sfx.push(SoundId::UiMove);
                }
                _ => {}
            }
        }
        if self.naming {
            let mut n = self.look().name.clone();
            for c in f.typed.chars() {
                if (c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '!')) && n.chars().count() < avatar::MAX_NAME {
                    n.push(c.to_ascii_uppercase());
                }
            }
            if n != self.look().name {
                self.look_mut().name = n;
            }
        } else if let Some(i) = self.sel {
            let twin = self.twin_of(i);
            for c in f.typed.chars() {
                match c.to_ascii_lowercase() {
                    'q' => self.edit(i, twin, |q| q.rot += TILT),
                    'e' => self.edit(i, twin, |q| q.rot -= TILT),
                    '+' | '=' => self.edit(i, twin, |q| q.scale *= GROW),
                    '-' | '_' => self.edit(i, twin, |q| q.scale /= GROW),
                    'f' => self.look_mut().parts[i].flip ^= true,
                    'm' => {
                        self.mirror_copy(i);
                        break;
                    }
                    _ => {}
                }
            }
        }
        if !p.down && !p.pressed {
            self.end_drag(&l, p);
        }

        // 5. The preview: body, parts, handles.
        let look_dir = {
            let v = (p.pos - l.body) * Vec2::new(1.0, -1.0);
            (v / 260.0 / u).clamp_length_max(1.0)
        };
        r.avatar.ui.push(avatar::body_inst(l.body, l.r, player, self.time));
        let sel = self.sel;
        for (k, part) in self.look().parts.iter().enumerate() {
            let c = Self::part_center(&l, part);
            let hl = if sel == Some(k) { 1.0 } else { 0.0 };
            let half = Self::part_half(&l, part);
            r.avatar.ui.push(avatar::screen_inst(part, c, half, player, look_dir, self.blink, hl, self.time));
        }
        if let Some(sp) = sel.and_then(|i| self.look().parts.get(i)) {
            let hr = 9.0 * u;
            let hot_s = p.pos.distance(Self::scale_handle(&l, sp)) < hr * 1.4 || matches!(self.drag, Drag::Scale { .. });
            let hot_r = p.pos.distance(Self::rotate_handle(&l, sp)) < hr * 1.4 || matches!(self.drag, Drag::Rotate { .. });
            r.avatar.ui.push(avatar::handle_inst(avatar::HANDLE_SCALE, Self::scale_handle(&l, sp), hr, hot_s));
            r.avatar.ui.push(avatar::handle_inst(avatar::HANDLE_ROTATE, Self::rotate_handle(&l, sp), hr, hot_r));
        }
        out
    }

    fn update_drag(&mut self, l: &Layout, p: Pointer) {
        match self.drag {
            Drag::None => {}
            Drag::Tile { style, from } => {
                if p.down
                    && p.pos.distance(from) > 6.0 * l.u
                    && let Some(d) = avatar::part_def(style)
                    && let Some(i) = self.add(d)
                {
                    self.sel = Some(i);
                    let twin = self.twin_of(i);
                    self.drag = Drag::Move { idx: i, twin, grab: Vec2::ZERO };
                } else if !p.down || avatar::part_def(style).is_none() {
                    self.drag = Drag::None;
                    let Some(d) = avatar::part_def(style) else { return };
                    // A click: swap the selected part when it is the same kind, else add.
                    match self.sel.filter(|&i| self.look().parts.get(i).is_some_and(|q| q.slot() == d.slot)) {
                        Some(i) => self.swap(i, d),
                        None => {
                            if let Some(i) = self.add(d) {
                                self.sel = Some(i);
                            }
                        }
                    }
                } else if self.drag == (Drag::Tile { style, from }) && !p.down {
                    self.drag = Drag::None;
                }
            }
            Drag::Move { idx, twin, grab } if p.down => {
                let at = Self::to_body(l, p.pos) - grab;
                self.edit(idx, twin, |q| q.pos = [at.x.clamp(-MAX_OFFSET, MAX_OFFSET), at.y.clamp(-MAX_OFFSET, MAX_OFFSET)]);
            }
            Drag::Scale { idx, twin, d0, s0 } if p.down => {
                let Some(sp) = self.look().parts.get(idx).copied() else { return };
                let d = p.pos.distance(Self::part_center(l, &sp));
                self.edit(idx, twin, |q| q.scale = (s0 * d / d0).clamp(MIN_SCALE, MAX_SCALE));
            }
            Drag::Rotate { idx, twin, a0, r0 } if p.down => {
                let Some(sp) = self.look().parts.get(idx).copied() else { return };
                let a = screen_angle(p.pos - Self::part_center(l, &sp));
                self.edit(idx, twin, |q| q.rot = r0 + (a - a0));
            }
            _ => {}
        }
    }

    fn end_drag(&mut self, l: &Layout, p: Pointer) {
        if let Drag::Move { idx, .. } = self.drag {
            // Dropped far outside the stage: throw the part away.
            let out = !(p.pos - l.stage_c).abs().cmple(l.stage_h).all();
            if out && idx < self.look().parts.len() {
                self.delete(idx);
            }
        }
        if !matches!(self.drag, Drag::Tile { .. }) {
            self.drag = Drag::None;
        }
    }

    /// Immediate-mode button: draws itself; true when clicked this frame.
    #[allow(clippy::too_many_arguments)]
    fn button(
        &mut self,
        r: &mut Renderer,
        l: &Layout,
        c: Vec2,
        half: Vec2,
        label: &str,
        on: bool,
        enabled: bool,
        p: Pointer,
        consumed: &mut bool,
    ) -> bool {
        let hot = enabled && (p.pos - c).abs().cmple(half).all();
        let accent = hex(Style::owners()[0]);
        let fill = match (on, hot) {
            (true, _) => [0.16, 0.1, 0.2, 0.95],
            (false, true) => [0.12, 0.13, 0.22, 0.95],
            _ => [0.06, 0.065, 0.11, 0.9],
        };
        let edge = if on || hot { accent } else { [0.25, 0.28, 0.4, 0.6] };
        r.extras.ui.panel(c, half, fill, edge);
        let ts = l.ts;
        let mut s = label.to_string();
        while TextBatch::width(&s, ts) > half.x * 2.0 - 6.0 * l.u && s.len() > 2 {
            s.pop();
        }
        let tw = TextBatch::width(&s, ts);
        let a = if enabled { 1.0 } else { 0.35 };
        r.text.draw(c.x - tw * 0.5, c.y - 4.0 * ts, ts, [1.0, 1.0, 1.0, a], &s);
        if hot && p.pressed && !*consumed {
            *consumed = true;
            return true;
        }
        false
    }
}

fn slot_noun(s: Slot) -> &'static str {
    match s {
        Slot::Eyes => "EYES",
        Slot::Brows => "BROWS",
        Slot::Mouth => "MOUTH",
        Slot::Face => "",
        Slot::Head => "",
    }
}

/// Angle of a screen-space vector, CCW with y up.
fn screen_angle(v: Vec2) -> f32 {
    (-v.y).atan2(v.x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn twin_creator() -> Creator {
        let mut c = Creator::new(Wardrobe::default());
        c.load_template(0); // classic: two dot eyes and a mouth
        c
    }

    #[test]
    fn a_new_wardrobe_gets_a_first_character_worn_by_p1() {
        let c = Creator::new(Wardrobe::default());
        assert_eq!(c.wardrobe.characters.len(), 1);
        assert_eq!(c.wardrobe.wearer_of(0), Some(0));
    }

    #[test]
    fn symmetry_mirrors_edits_onto_the_twin() {
        let mut c = twin_creator();
        let (a, b) = (0, 1);
        assert_eq!(c.twin_of(a), Some(b));
        c.edit(a, Some(b), |q| {
            q.pos = [0.6, 0.4];
            q.rot = 0.3;
            q.scale = 1.5;
        });
        let p = &c.look().parts;
        assert_eq!(p[b].pos, [-0.6, 0.4]);
        assert!((p[b].rot + 0.3).abs() < 1e-6);
        assert_eq!(p[b].scale, 1.5);
        c.symmetry = false;
        assert_eq!(c.twin_of(a), None);
    }

    #[test]
    fn delete_removes_the_pair_and_mirror_copy_respects_the_cap() {
        let mut c = twin_creator();
        let n = c.look().parts.len();
        c.delete(0);
        assert_eq!(c.look().parts.len(), n - 2);
        while c.look().parts.len() < MAX_PARTS {
            c.mirror_copy(0);
        }
        c.mirror_copy(0);
        assert_eq!(c.look().parts.len(), MAX_PARTS);
        assert!(c.note.is_some());
    }

    #[test]
    fn deleting_the_last_character_resets_it_instead() {
        let mut c = twin_creator();
        c.load_template(3);
        c.delete_char();
        assert_eq!(c.wardrobe.characters.len(), 1);
        assert_eq!(c.look().parts, Look::classic().parts);
        c.new_char(true);
        c.new_char(false);
        assert_eq!(c.wardrobe.characters.len(), 3);
        c.wardrobe.wear(1, Some(2));
        c.delete_char();
        assert_eq!(c.wardrobe.characters.len(), 2);
        assert_eq!(c.wardrobe.wearer_of(1), None);
    }
}
