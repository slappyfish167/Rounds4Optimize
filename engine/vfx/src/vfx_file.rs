//! VFX definitions from RON (mods, the VFX editor).
//!
//! ```ron
//! (
//!   emitters: [ (name: "my_mod:spark", shape: Streak, life: (0.1, 0.3), speed: (10.0, 20.0), intensity: 3.0) ],
//!   effects:  [ (name: "my_mod:zap", emits: [(emitter: "my_mod:spark", count: 12.0, dir: Along),
//!                                            (emitter: "hit_blob", count: 3.0)],
//!                light: Some((radius: 2.5, intensity: 1.2, life: 0.12, per_mag: 0.0, white: 0.5))) ],
//!   overrides: [ (kind: "Kill", effect: "my_mod:zap") ],   // replace a built-in event's effect
//! )
//! ```
//! Emitters may reference built-ins by name (`muzzle_spark`, `hit_blob`, `kill_fire`, ...).
//! Unspecified fields take sensible defaults. Every value is validated; a bad
//! entry is skipped with a message and never reaches the GPU.

use serde::{Deserialize, Serialize};

use crate::effects::{DecalDef, DirMode, EffectDef, EmitRef, EmitterDef, LightDef, MAX_EMITTERS, Priority, Shape, ShockDef, base};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct VfxFile {
    #[serde(default)]
    pub emitters: Vec<EmitterFile>,
    #[serde(default)]
    pub effects: Vec<EffectFile>,
    #[serde(default)]
    pub overrides: Vec<OverrideFile>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct EmitterFile {
    pub name: String,
    pub shape: Shape,
    pub life: (f32, f32),
    pub speed: (f32, f32),
    pub spread: f32,
    pub drag: f32,
    pub gravity: f32,
    pub size: (f32, f32),
    pub stretch: f32,
    pub width: f32,
    pub size_curve: [f32; 4],
    pub alpha_curve: [f32; 4],
    pub colors: [[f32; 3]; 4],
    pub owner_mix: [f32; 4],
    pub color_t: [f32; 4],
    pub intensity: f32,
    pub additive: f32,
}

impl Default for EmitterFile {
    fn default() -> Self {
        Self::from_def(&base(""))
    }
}

impl EmitterFile {
    pub fn from_def(d: &EmitterDef) -> Self {
        Self {
            name: d.name.clone(),
            shape: d.shape,
            life: (d.life[0], d.life[1]),
            speed: (d.speed[0], d.speed[1]),
            spread: d.spread,
            drag: d.drag,
            gravity: d.gravity,
            size: (d.size[0], d.size[1]),
            stretch: d.stretch,
            width: d.width,
            size_curve: d.size_curve,
            alpha_curve: d.alpha_curve,
            colors: d.colors,
            owner_mix: d.owner_mix,
            color_t: d.color_t,
            intensity: d.intensity,
            additive: d.additive,
        }
    }

    fn to_def(&self) -> Result<EmitterDef, String> {
        let nums = [
            self.life.0,
            self.life.1,
            self.speed.0,
            self.speed.1,
            self.spread,
            self.drag,
            self.gravity,
            self.size.0,
            self.size.1,
            self.stretch,
            self.width,
            self.intensity,
            self.additive,
        ];
        let all = nums
            .iter()
            .chain(self.size_curve.iter())
            .chain(self.alpha_curve.iter())
            .chain(self.colors.iter().flatten())
            .chain(self.owner_mix.iter())
            .chain(self.color_t.iter());
        if all.clone().any(|v| !v.is_finite()) {
            return Err("non-finite value".into());
        }
        if !(self.life.0 > 0.0 && self.life.0 <= self.life.1 && self.life.1 <= 10.0) {
            return Err("life must be 0 < min <= max <= 10".into());
        }
        if !(self.size.0 > 0.0 && self.size.0 <= self.size.1 && self.size.1 <= 5.0) {
            return Err("size must be 0 < min <= max <= 5".into());
        }
        if self.speed.0 > self.speed.1 || self.speed.1.abs() > 200.0 {
            return Err("speed must be min <= max, |max| <= 200".into());
        }
        if self.intensity < 0.0 || self.intensity > 20.0 {
            return Err("intensity must be 0..20".into());
        }
        Ok(EmitterDef {
            name: self.name.clone(),
            shape: self.shape,
            life: [self.life.0, self.life.1],
            speed: [self.speed.0, self.speed.1],
            spread: self.spread.clamp(0.0, std::f32::consts::PI),
            drag: self.drag.clamp(0.0, 50.0),
            gravity: self.gravity.clamp(-100.0, 100.0),
            size: [self.size.0, self.size.1],
            stretch: self.stretch.clamp(0.0, 1.0),
            width: self.width.clamp(0.01, 2.0),
            size_curve: self.size_curve.map(|v| v.clamp(0.0, 10.0)),
            alpha_curve: self.alpha_curve.map(|v| v.clamp(0.0, 1.0)),
            colors: self.colors.map(|c| c.map(|v| v.clamp(0.0, 20.0))),
            owner_mix: self.owner_mix.map(|v| v.clamp(0.0, 1.0)),
            color_t: self.color_t.map(|v| v.clamp(0.0, 1.0)),
            intensity: self.intensity,
            additive: self.additive.clamp(0.0, 1.0),
        })
    }
}

fn along() -> DirMode {
    DirMode::Along
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EmitFile {
    pub emitter: String,
    pub count: f32,
    #[serde(default)]
    pub per_mag: f32,
    #[serde(default = "along")]
    pub dir: DirMode,
    #[serde(default)]
    pub speed_per_mag: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct EffectFile {
    pub name: String,
    pub emits: Vec<EmitFile>,
    pub mag_ref: f32,
    pub mag_clamp: [f32; 2],
    pub decals: Vec<DecalDef>,
    pub light: Option<LightDef>,
    pub shock: Option<ShockDef>,
    pub trauma: f32,
    pub trauma_cap: f32,
    pub hitstop: f32,
    pub hitstop_force: bool,
    pub punch: f32,
    pub pulse: f32,
    pub priority: Priority,
}

impl Default for EffectFile {
    fn default() -> Self {
        let e = EffectDef::empty();
        Self {
            name: String::new(),
            emits: Vec::new(),
            mag_ref: e.mag_ref,
            mag_clamp: e.mag_clamp,
            decals: Vec::new(),
            light: None,
            shock: None,
            trauma: 0.0,
            trauma_cap: 1.0,
            hitstop: 0.0,
            hitstop_force: false,
            punch: 0.0,
            pulse: 0.0,
            priority: Priority::Normal,
        }
    }
}

impl EffectFile {
    pub fn from_def(name: &str, d: &EffectDef, emitters: &[EmitterDef]) -> Self {
        Self {
            name: name.to_string(),
            emits: d
                .emits
                .iter()
                .map(|e| EmitFile {
                    emitter: emitters.get(e.emitter as usize).map(|x| x.name.clone()).unwrap_or_default(),
                    count: e.count,
                    per_mag: e.per_mag,
                    dir: e.dir,
                    speed_per_mag: e.speed_per_mag,
                })
                .collect(),
            mag_ref: d.mag_ref,
            mag_clamp: d.mag_clamp,
            decals: d.decals.clone(),
            light: d.light,
            shock: d.shock,
            trauma: d.trauma,
            trauma_cap: d.trauma_cap,
            hitstop: d.hitstop,
            hitstop_force: d.hitstop_force,
            punch: d.punch,
            pulse: d.pulse,
            priority: d.priority,
        }
    }

    fn to_def(&self, emitters: &[EmitterDef]) -> Result<EffectDef, String> {
        let mut emits = Vec::new();
        for e in &self.emits {
            let idx = emitters.iter().position(|x| x.name == e.emitter).ok_or_else(|| format!("unknown emitter {:?}", e.emitter))?;
            if ![e.count, e.per_mag, e.speed_per_mag].iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 2000.0) {
                return Err(format!("emitter {:?}: counts must be 0..2000", e.emitter));
            }
            emits.push(EmitRef { emitter: idx as u8, count: e.count, per_mag: e.per_mag, dir: e.dir, speed_per_mag: e.speed_per_mag });
        }
        let nums = [self.mag_ref, self.mag_clamp[0], self.mag_clamp[1], self.trauma, self.trauma_cap, self.hitstop, self.punch, self.pulse];
        if nums.iter().any(|v| !v.is_finite()) || self.mag_ref <= 0.0 {
            return Err("non-finite value or mag_ref <= 0".into());
        }
        Ok(EffectDef {
            kick: 0.0,
            emits,
            mag_ref: self.mag_ref,
            mag_clamp: [self.mag_clamp[0].max(0.0), self.mag_clamp[1].clamp(0.0, 20.0)],
            decals: self.decals.iter().take(8).copied().collect(),
            light: self.light,
            shock: self.shock,
            trauma: self.trauma.clamp(0.0, 1.0),
            trauma_cap: self.trauma_cap.clamp(0.0, 1.0),
            // Mods can't freeze the game for long.
            hitstop: self.hitstop.clamp(0.0, 0.15),
            hitstop_force: self.hitstop_force,
            punch: self.punch.clamp(0.0, 2.0),
            pulse: self.pulse.clamp(0.0, 2.0),
            priority: self.priority,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct OverrideFile {
    /// Built-in event kind (`Muzzle`, `Impact`, `Hit`, `Block`, `Kill`, `Land`, `Jump`, `Fizzle`, `Explode`, ...).
    pub kind: String,
    pub effect: String,
}

/// Index of a built-in `VisualKind` by name.
pub fn kind_index(name: &str) -> Option<usize> {
    const NAMES: [&str; 18] = [
        "Muzzle", "Impact", "Hit", "Block", "Kill", "Land", "Jump", "Fizzle", "Explode", "Zap", "Heal", "Status", "Parry", "Dash", "Pulse",
        "Deploy", "Shatter", "Rewind",
    ];
    NAMES.iter().position(|n| n.eq_ignore_ascii_case(name))
}

/// Result of applying VFX files on top of the built-in tables.
pub struct Loaded {
    pub emitters: Vec<EmitterDef>,
    pub effects: Vec<EffectDef>,
    pub custom: Vec<(u32, String, EffectDef)>,
    pub errors: Vec<String>,
}

/// Apply `(label, ron text)` sources over the given built-in tables.
pub fn apply(mut emitters: Vec<EmitterDef>, mut effects: Vec<EffectDef>, sources: &[(String, String)]) -> Loaded {
    let mut errors = Vec::new();
    let mut custom: Vec<(u32, String, EffectDef)> = Vec::new();
    let mut files = Vec::new();
    for (label, text) in sources {
        match ron::from_str::<VfxFile>(text) {
            Ok(f) => files.push((label.clone(), f)),
            Err(e) => errors.push(format!("{label}: VFX RON: {e}")),
        }
    }
    for (label, f) in &files {
        for em in &f.emitters {
            if emitters.iter().any(|x| x.name == em.name) {
                errors.push(format!("{label}: emitter {:?} already exists", em.name));
            } else if emitters.len() >= MAX_EMITTERS - 1 {
                errors.push(format!("{label}: emitter table full ({MAX_EMITTERS})"));
            } else {
                match em.to_def() {
                    Ok(d) => emitters.push(d),
                    Err(e) => errors.push(format!("{label}: emitter {:?}: {e}", em.name)),
                }
            }
        }
    }
    for (label, f) in &files {
        for ef in &f.effects {
            if ef.name.is_empty() {
                errors.push(format!("{label}: effect without a name"));
                continue;
            }
            let h = ss_mod_api::name_hash(&ef.name);
            if custom.iter().any(|(x, _, _)| *x == h) {
                errors.push(format!("{label}: effect {:?} defined twice", ef.name));
                continue;
            }
            match ef.to_def(&emitters) {
                Ok(d) => custom.push((h, ef.name.clone(), d)),
                Err(e) => errors.push(format!("{label}: effect {:?}: {e}", ef.name)),
            }
        }
    }
    for (label, f) in &files {
        for o in &f.overrides {
            let Some(k) = kind_index(&o.kind) else {
                errors.push(format!("{label}: override: unknown event kind {:?}", o.kind));
                continue;
            };
            match custom.iter().find(|(_, n, _)| *n == o.effect) {
                Some((_, _, d)) if k < effects.len() => effects[k] = d.clone(),
                _ => errors.push(format!("{label}: override {:?}: unknown effect {:?}", o.kind, o.effect)),
            }
        }
    }
    Loaded { emitters, effects, custom, errors }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::{default_effects, default_emitters};

    #[test]
    fn loads_emitters_effects_and_overrides() {
        let src = r#"(
          emitters: [(name: "m:spark", shape: Streak, life: (0.1, 0.3), speed: (5.0, 10.0), intensity: 3.0)],
          effects: [(name: "m:zap", emits: [(emitter: "m:spark", count: 8.0), (emitter: "hit_blob", count: 2.0, dir: Up)])],
          overrides: [(kind: "Kill", effect: "m:zap")],
        )"#;
        let l = apply(default_emitters(), default_effects(), &[("t".into(), src.into())]);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.custom.len(), 1);
        assert_eq!(l.custom[0].0, ss_mod_api::name_hash("m:zap"));
        assert_eq!(l.effects[4].emits.len(), 2, "Kill overridden");
    }

    #[test]
    fn rejects_bad_values() {
        let src = r#"(emitters: [(name: "m:bad", life: (0.0, -1.0)), (name: "m:nan", intensity: 1e40)],
                      effects: [(name: "m:x", emits: [(emitter: "nope", count: 1.0)])],
                      overrides: [(kind: "Sneeze", effect: "m:x")])"#;
        let l = apply(default_emitters(), default_effects(), &[("t".into(), src.into())]);
        assert_eq!(l.errors.len(), 4, "{:?}", l.errors);
        assert!(l.custom.is_empty());
    }

    #[test]
    fn roundtrips_through_ron() {
        let em = default_emitters();
        let f = VfxFile {
            emitters: vec![EmitterFile::from_def(&em[0])],
            effects: vec![EffectFile::from_def("m:kill", &default_effects()[4], &em)],
            overrides: vec![],
        };
        let text = ron::ser::to_string_pretty(&f, ron::ser::PrettyConfig::default()).unwrap();
        let back: VfxFile = ron::from_str(&text).unwrap();
        assert_eq!(back.effects[0].emits.len(), default_effects()[4].emits.len());
    }
}
