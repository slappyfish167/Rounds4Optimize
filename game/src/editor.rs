//! In-game VFX editor / previewer (`--vfx-editor`).
//!
//! Previews any effect at the arena centre on a loop. Mod effects (and their
//! mod emitters) can be tuned live and saved as a VFX RON file that drops
//! straight into a mod's `vfx/` folder. Built-in effects are preview-only.
//!
//! Keys: Up/Down effect · Left/Right parameter · `=`/`-` adjust (Shift = fine) ·
//! Space fire now · S save · F3 overlay.

use std::fmt::Write;
use std::path::PathBuf;

use glam::Vec2;
use ss_render::Renderer;
use ss_render::text::TextBatch;
use ss_sim::events::{VisualEvent, VisualKind};
use ss_vfx::vfx_file::{EffectFile, EmitterFile, VfxFile};

const BUILTIN: [(&str, VisualKind); 9] = [
    ("Muzzle", VisualKind::Muzzle),
    ("Impact", VisualKind::Impact),
    ("Hit", VisualKind::Hit),
    ("Block", VisualKind::Block),
    ("Kill", VisualKind::Kill),
    ("Explode", VisualKind::Explode),
    ("Parry", VisualKind::Parry),
    ("Pulse", VisualKind::Pulse),
    ("Rewind", VisualKind::Rewind),
];

#[derive(Clone, Copy, Debug)]
enum Param {
    Magnitude,
    EmitCount(usize),
    EmitPerMag(usize),
    LifeMax(usize),
    SpeedMax(usize),
    SizeMax(usize),
    Spread(usize),
    Gravity(usize),
    Intensity(usize),
    Trauma,
    LightRadius,
    ShockRadius,
}

pub struct Editor {
    /// Mod effect names (editable) followed by built-ins (preview only).
    custom: Vec<String>,
    sel: usize,
    param: usize,
    timer: f32,
    next_id: u64,
    magnitude: f32,
    out: PathBuf,
    message: String,
    message_t: f32,
}

impl Editor {
    pub fn new(r: &Renderer, out: PathBuf) -> Self {
        let custom = r.vfx.custom_effects().map(|(n, _)| n.to_string()).collect();
        Self { custom, sel: 0, param: 0, timer: 0.0, next_id: 1 << 60, magnitude: 1.0, out, message: String::new(), message_t: 0.0 }
    }

    /// Refresh the effect list after a hot reload.
    pub fn refresh(&mut self, r: &Renderer) {
        self.custom = r.vfx.custom_effects().map(|(n, _)| n.to_string()).collect();
        self.sel = self.sel.min(self.len() - 1);
    }

    fn len(&self) -> usize {
        self.custom.len() + BUILTIN.len()
    }

    fn selected_custom(&self) -> Option<&str> {
        self.custom.get(self.sel).map(|s| s.as_str())
    }

    fn params(&self, r: &Renderer) -> Vec<Param> {
        let mut v = vec![Param::Magnitude];
        let Some(name) = self.selected_custom() else { return v };
        let Some(def) = r.vfx.custom_effects().find(|(n, _)| *n == name).map(|(_, d)| d) else { return v };
        let ems = r.vfx.emitters();
        for (k, e) in def.emits.iter().enumerate() {
            v.push(Param::EmitCount(k));
            v.push(Param::EmitPerMag(k));
            // Only mod emitters are editable (built-in ones are shared by many effects).
            if ems.get(e.emitter as usize).is_some_and(|x| x.name.contains(':')) {
                v.extend([
                    Param::LifeMax(k),
                    Param::SpeedMax(k),
                    Param::SizeMax(k),
                    Param::Spread(k),
                    Param::Gravity(k),
                    Param::Intensity(k),
                ]);
            }
        }
        v.push(Param::Trauma);
        if def.light.is_some() {
            v.push(Param::LightRadius);
        }
        if def.shock.is_some() {
            v.push(Param::ShockRadius);
        }
        v
    }

    fn label(p: Param) -> String {
        match p {
            Param::Magnitude => "preview magnitude".into(),
            Param::EmitCount(k) => format!("emit[{k}].count"),
            Param::EmitPerMag(k) => format!("emit[{k}].per_mag"),
            Param::LifeMax(k) => format!("emit[{k}] emitter.life max"),
            Param::SpeedMax(k) => format!("emit[{k}] emitter.speed max"),
            Param::SizeMax(k) => format!("emit[{k}] emitter.size max"),
            Param::Spread(k) => format!("emit[{k}] emitter.spread"),
            Param::Gravity(k) => format!("emit[{k}] emitter.gravity"),
            Param::Intensity(k) => format!("emit[{k}] emitter.intensity"),
            Param::Trauma => "trauma (shake)".into(),
            Param::LightRadius => "light.radius".into(),
            Param::ShockRadius => "shock.radius".into(),
        }
    }

    /// Read (and optionally scale) a parameter. Returns the current value.
    fn touch(&mut self, r: &mut Renderer, p: Param, scale: Option<f32>) -> Option<f32> {
        if let Param::Magnitude = p {
            if let Some(s) = scale {
                self.magnitude = (self.magnitude * s).clamp(0.05, 20.0);
            }
            return Some(self.magnitude);
        }
        let name = self.selected_custom()?.to_string();
        let emitter_of = |r: &Renderer, k: usize| {
            r.vfx.custom_effects().find(|(n, _)| *n == name).and_then(|(_, d)| d.emits.get(k)).map(|e| e.emitter as usize)
        };
        let mut emitter_dirty = false;
        let val = match p {
            Param::EmitCount(k) | Param::EmitPerMag(k) => {
                let d = r.vfx.custom_effect_mut(&name)?;
                let e = d.emits.get_mut(k)?;
                let f = if matches!(p, Param::EmitCount(_)) { &mut e.count } else { &mut e.per_mag };
                if let Some(s) = scale {
                    *f = (*f * s + if s > 1.0 { 0.5 } else { 0.0 }).clamp(0.0, 2000.0);
                }
                *f
            }
            Param::Trauma | Param::LightRadius | Param::ShockRadius => {
                let d = r.vfx.custom_effect_mut(&name)?;
                let f = match p {
                    Param::Trauma => &mut d.trauma,
                    Param::LightRadius => &mut d.light.as_mut()?.radius,
                    _ => &mut d.shock.as_mut()?.radius,
                };
                if let Some(s) = scale {
                    *f = (*f * s + if s > 1.0 { 0.01 } else { 0.0 }).clamp(0.0, 50.0);
                }
                *f
            }
            _ => {
                let k = match p {
                    Param::LifeMax(k)
                    | Param::SpeedMax(k)
                    | Param::SizeMax(k)
                    | Param::Spread(k)
                    | Param::Gravity(k)
                    | Param::Intensity(k) => k,
                    _ => return None,
                };
                let idx = emitter_of(r, k)?;
                let e = r.vfx.emitters_mut().get_mut(idx)?;
                let f = match p {
                    Param::LifeMax(_) => &mut e.life[1],
                    Param::SpeedMax(_) => &mut e.speed[1],
                    Param::SizeMax(_) => &mut e.size[1],
                    Param::Spread(_) => &mut e.spread,
                    Param::Gravity(_) => &mut e.gravity,
                    _ => &mut e.intensity,
                };
                if let Some(s) = scale {
                    *f = (*f * s + if s > 1.0 { 0.01 } else { 0.0 }).clamp(0.0, 200.0);
                    emitter_dirty = true;
                }
                let v = *f;
                // Keep ranges valid.
                e.life[1] = e.life[1].max(e.life[0]).min(10.0);
                e.size[1] = e.size[1].max(e.size[0]).min(5.0);
                e.speed[1] = e.speed[1].max(e.speed[0]);
                e.spread = e.spread.min(std::f32::consts::PI);
                v
            }
        };
        if emitter_dirty {
            self.message = "emitter updated (live)".into();
            self.message_t = 0.8;
        }
        Some(val)
    }

    pub fn key(&mut self, r: &mut Renderer, queue: &wgpu::Queue, key: winit::keyboard::KeyCode, shift: bool) {
        use winit::keyboard::KeyCode as K;
        let n = self.len();
        let np = self.params(r).len().max(1);
        match key {
            K::ArrowUp => {
                self.sel = (self.sel + n - 1) % n;
                self.param = 0;
            }
            K::ArrowDown => {
                self.sel = (self.sel + 1) % n;
                self.param = 0;
            }
            K::ArrowLeft => self.param = (self.param + np - 1) % np,
            K::ArrowRight => self.param = (self.param + 1) % np,
            K::Equal | K::NumpadAdd | K::Minus | K::NumpadSubtract => {
                let up = matches!(key, K::Equal | K::NumpadAdd);
                let step = if shift { 1.03 } else { 1.15 };
                let s = if up { step } else { 1.0 / step };
                if let Some(p) = self.params(r).get(self.param).copied() {
                    self.touch(r, p, Some(s));
                    r.upload_emitters(queue);
                    self.timer = 0.0;
                }
            }
            K::Space => self.timer = 0.0,
            K::KeyS => self.save(r),
            _ => {}
        }
    }

    fn save(&mut self, r: &Renderer) {
        let Some(name) = self.selected_custom().map(str::to_string) else {
            self.message = "built-in effects are preview-only (copy one into a mod VFX file to edit it)".into();
            self.message_t = 3.0;
            return;
        };
        let Some((_, def)) = r.vfx.custom_effects().find(|(n, _)| *n == name) else { return };
        let ems = r.vfx.emitters();
        let mut file = VfxFile { effects: vec![EffectFile::from_def(&name, def, ems)], ..Default::default() };
        for e in &def.emits {
            if let Some(em) = ems.get(e.emitter as usize)
                && em.name.contains(':')
                && !file.emitters.iter().any(|x| x.name == em.name)
            {
                file.emitters.push(EmitterFile::from_def(em));
            }
        }
        let text = match ron::ser::to_string_pretty(&file, ron::ser::PrettyConfig::default()) {
            Ok(t) => t,
            Err(e) => {
                self.message = format!("save failed: {e}");
                self.message_t = 3.0;
                return;
            }
        };
        let header =
            format!("// Saved by the Stackshot VFX editor: {name}\n// Drop into a mod's vfx/ folder (and remove the old definition).\n");
        self.message = match std::fs::write(&self.out, header + &text) {
            Ok(()) => format!("saved {name} -> {}", self.out.display()),
            Err(e) => format!("save failed: {e}"),
        };
        self.message_t = 3.0;
    }

    /// Fire the selected effect at the arena centre every 0.9 s.
    pub fn update(&mut self, r: &mut Renderer, dt: f32, center: Vec2) {
        self.message_t = (self.message_t - dt).max(0.0);
        self.timer -= dt;
        if self.timer > 0.0 {
            return;
        }
        self.timer = 0.9;
        self.next_id += 1;
        let (kind, effect) = match self.selected_custom() {
            Some(n) => (VisualKind::Custom, ss_mod_api_hash(n)),
            None => (BUILTIN[self.sel - self.custom.len()].1, 0),
        };
        let ev = VisualEvent {
            kind,
            owner: 0,
            pos: center,
            dir: Vec2::new(0.6, 0.8),
            magnitude: self.magnitude * 34.0,
            id: self.next_id,
            effect,
        };
        r.vfx.consume(&[ev]);
    }

    pub fn draw(&mut self, r: &mut Renderer, line: &mut String) {
        let (_, h) = r.size();
        let ui = (h as f32 / 540.0).max(1.0).round();
        line.clear();
        let _ = writeln!(line, "VFX EDITOR   up/down effect  left/right param  =/- adjust (shift fine)  space fire  S save");
        let _ = writeln!(line);
        for (i, n) in self.custom.iter().enumerate() {
            let _ = writeln!(line, "{} {n}", if i == self.sel { ">" } else { " " });
        }
        for (i, (n, _)) in BUILTIN.iter().enumerate() {
            let _ = writeln!(line, "{} [built-in] {n}", if i + self.custom.len() == self.sel { ">" } else { " " });
        }
        let _ = writeln!(line);
        let params = self.params(r);
        for (i, p) in params.iter().enumerate() {
            let v = self.touch(r, *p, None).unwrap_or(0.0);
            let _ = writeln!(line, "{} {:<30} {v:>8.3}", if i == self.param { ">" } else { " " }, Self::label(*p));
        }
        r.text.draw(10.0 * ui, 40.0 * ui, ui, [0.9, 0.95, 1.0, 1.0], line);
        if self.message_t > 0.0 {
            let w = TextBatch::width(&self.message, ui);
            let (sw, _) = r.size();
            r.text.draw(sw as f32 - w - 12.0 * ui, h as f32 - 20.0 * ui, ui, [1.0, 0.9, 0.5, 1.0], &self.message);
        }
    }
}

fn ss_mod_api_hash(name: &str) -> u32 {
    ss_mod_api::name_hash(name)
}
