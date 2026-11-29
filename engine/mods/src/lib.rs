//! Mod discovery, validation and loading.
//!
//! A mod is a folder with a `mod.toml` manifest:
//!
//! ```toml
//! id = "neon_pack"            # [a-z0-9_], unique; card/effect/script names are "neon_pack:..."
//! name = "Neon Pack"
//! version = "1.0.0"           # semver
//! api = "^1.0"                # mod API this mod was written against
//! description = "..."
//! load_after = ["other_mod"]  # optional ordering hints (only if present)
//! [dependencies]
//! other_mod = "^1.2"
//! ```
//!
//! and any of `cards/*.ron`, `maps/*.ron`, `modes/*.ron`, `vfx/*.ron`,
//! `shaders/*.wgsl`, `scripts/*.wasm`. Every problem is reported per mod and disables that mod
//! (and its dependents); nothing here panics or aborts the game.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::Vec2;
use serde::Deserialize;
use ss_sim::cards::{Card, CardPool, parse_cards};
use ss_sim::map::{Map, Rect};
use ss_sim::ruleset::{Mode, RuleOverrides, Ruleset, mod_mode_key};
use ss_sim::world::{MODE_VARS, ModModeDef};

#[derive(Deserialize, Clone, Debug)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub load_after: Vec<String>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
    /// Steam Workshop item id, written by `stackshot --workshop-upload` after the first upload.
    #[serde(default)]
    pub workshop_id: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ModInfo {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub cards: usize,
    pub maps: usize,
    pub vfx: usize,
    pub shaders: usize,
    pub scripts: usize,
    pub modes: usize,
}

/// A mod-defined game mode: what the sim needs, and the rules a match of it starts
/// from (the base mode's preset with the file's overrides, `mod_mode` set).
#[derive(Clone, Debug)]
pub struct ModMode {
    pub def: ModModeDef,
    pub rules: Ruleset,
}

/// A text asset with its origin (for error messages).
#[derive(Clone, Debug)]
pub struct Source {
    pub mod_id: String,
    pub path: PathBuf,
    pub text: String,
}

/// A bullet style shader snippet, named `"modid:stem"`.
#[derive(Clone, Debug)]
pub struct ShaderSource {
    pub name: String,
    pub mod_id: String,
    pub path: PathBuf,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct Script {
    pub mod_id: String,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

/// Everything the enabled mods contribute, in load order.
#[derive(Clone, Debug, Default)]
pub struct ModSet {
    pub mods: Vec<ModInfo>,
    pub errors: Vec<String>,
    pub cards: CardPool,
    pub maps: Vec<Map>,
    pub vfx: Vec<Source>,
    pub shaders: Vec<ShaderSource>,
    pub scripts: Vec<Script>,
    pub modes: Vec<ModMode>,
    /// Hash of every enabled mod's id, version and file contents. Peers must match (M6 lobby).
    pub hash: u64,
}

impl ModSet {
    /// The mod mode a ruleset names (`Ruleset::mod_mode`), if this set has it.
    pub fn mode_for(&self, key: u32) -> Option<&ModMode> {
        (key != 0).then(|| self.modes.iter().find(|m| m.def.key == key)).flatten()
    }
}

/// Mode file format (`modes/*.ron`; `Some(..)` may be left out around optional values).
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct ModeFile {
    /// `"modid:name"`.
    id: String,
    name: String,
    #[serde(default)]
    blurb: String,
    /// Built-in rule component the mode runs on.
    base: Mode,
    /// Ruleset fields to change from the base mode's preset.
    #[serde(default)]
    rules: RuleOverrides,
    /// Director script `"modid:name"` (the mod's `scripts/*.wasm` receives its calls).
    #[serde(default)]
    script: Option<String>,
    #[serde(default = "one")]
    tick_every: u8,
    #[serde(default)]
    param: f32,
    /// Players respawn after `respawn_secs` in free-for-all too.
    #[serde(default)]
    free_respawn: bool,
    /// HUD label for the per-side points (left out: points hidden).
    #[serde(default)]
    points_label: Option<String>,
    /// HUD lines: (label, var index).
    #[serde(default)]
    hud: Vec<(String, u8)>,
}

fn one() -> u8 {
    1
}

/// Parse and check one mode file of mod `mod_id` (`has_script`: the mod ships a module).
pub fn parse_mode(src: &str, mod_id: &str, has_script: bool) -> Result<ModMode, String> {
    let opts = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let f: ModeFile = opts.from_str(src).map_err(|e| format!("mode RON: {e}"))?;
    let ns = format!("{mod_id}:");
    let named = |what: &str, v: &str| -> Result<(), String> {
        let rest = v.strip_prefix(&ns).ok_or_else(|| format!("{what} {v:?} must start with {ns:?}"))?;
        if rest.is_empty() || !valid_id(rest) {
            return Err(format!("{what} {v:?}: the part after {ns:?} must be [a-z0-9_]"));
        }
        Ok(())
    };
    named("mode id", &f.id)?;
    let short = |what: &str, v: &str, max: usize| {
        if v.trim().is_empty() || v.chars().count() > max { Err(format!("{what} must be 1..={max} characters")) } else { Ok(()) }
    };
    short("name", &f.name, 28)?;
    if f.blurb.chars().count() > 80 {
        return Err("blurb must be at most 80 characters".into());
    }
    if !(1..=120).contains(&f.tick_every) {
        return Err(format!("tick_every {} must be 1..=120", f.tick_every));
    }
    if !f.param.is_finite() {
        return Err("param must be a finite number".into());
    }
    if f.hud.len() > 4 {
        return Err("at most 4 hud lines".into());
    }
    for (label, var) in &f.hud {
        short("hud label", label, 16)?;
        if *var as usize >= MODE_VARS {
            return Err(format!("hud var {var} must be < {MODE_VARS}"));
        }
    }
    if let Some(l) = &f.points_label {
        short("points_label", l, 12)?;
    }
    let script = match &f.script {
        Some(s) => {
            named("script", s)?;
            if !has_script {
                return Err(format!("script {s:?} named, but the mod has no scripts/*.wasm"));
            }
            Some((ss_mod_api::name_hash(mod_id), ss_mod_api::name_hash(s)))
        }
        None => None,
    };
    let key = mod_mode_key(&f.id);
    let mut rules = Ruleset::preset(f.base);
    f.rules.apply(&mut rules);
    rules.mode = f.base;
    rules.mod_mode = key;
    rules.validate();
    let def = ModModeDef {
        id: f.id,
        key,
        name: f.name,
        blurb: f.blurb,
        base: f.base,
        script,
        tick_every: f.tick_every,
        param: f.param,
        free_respawn: f.free_respawn,
        points_label: f.points_label,
        var_labels: f.hud,
    };
    Ok(ModMode { def, rules })
}

/// Map file format.
#[derive(Deserialize, Debug)]
struct MapFile {
    name: String,
    size: (f32, f32),
    rects: Vec<(f32, f32, f32, f32)>,
    spawns: Vec<(f32, f32)>,
    /// Optional objective spots (King of the Hill zones, mod modes); derived when absent.
    #[serde(default)]
    zones: Vec<(f32, f32)>,
}

pub fn parse_map(src: &str) -> Result<Map, String> {
    let f: MapFile = ron::from_str(src).map_err(|e| format!("map RON: {e}"))?;
    if f.rects.len() > 256 {
        return Err("too many rects (max 256)".into());
    }
    let rects = f.rects.iter().map(|&(a, b, c, d)| Rect::new(a.min(c), b.min(d), a.max(c), b.max(d))).collect();
    let spawns = f.spawns.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    let zones = f.zones.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    Map::new(f.name, Vec2::new(f.size.0, f.size.1), rects, spawns).and_then(|m| m.with_zones(zones)).map_err(|e| e.0)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 48 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Read and parse `dir/mod.toml`.
pub fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    let path = dir.join("mod.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: invalid manifest: {e}", path.display()))
}

/// Record a Workshop id in `dir/mod.toml` (replacing an existing `workshop_id` line).
pub fn set_workshop_id(dir: &Path, id: u64) -> Result<(), String> {
    let path = dir.join("mod.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::new();
    let mut done = false;
    let mut in_table = false;
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with('[') {
            // Top-level keys must come before the first table.
            if !done && !in_table {
                out.push(format!("workshop_id = {id}"));
                done = true;
            }
            in_table = true;
        }
        if !in_table && t.starts_with("workshop_id") {
            out.push(format!("workshop_id = {id}"));
            done = true;
            continue;
        }
        out.push(line.to_string());
    }
    if !done {
        out.push(format!("workshop_id = {id}"));
    }
    std::fs::write(&path, out.join("\n") + "\n").map_err(|e| e.to_string())?;
    let m = read_manifest(dir)?;
    if m.workshop_id != Some(id) {
        return Err("could not record workshop_id in mod.toml".into());
    }
    Ok(())
}

impl ModSet {
    /// Workshop ids of the loaded mods (lobbies advertise these so joiners can subscribe).
    pub fn workshop_ids(&self) -> Vec<u64> {
        self.mods.iter().filter_map(|m| m.manifest.workshop_id).collect()
    }
}

/// Find mod folders (containing `mod.toml`) up to two levels below each root.
pub fn discover(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn walk(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        if dir.join("mod.toml").is_file() {
            out.push(dir.to_path_buf());
            return;
        }
        if depth == 0 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut subs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        subs.sort();
        for s in subs {
            walk(&s, depth - 1, out);
        }
    }
    for r in roots {
        walk(r, 2, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == ext)).collect();
    v.sort();
    v
}

struct Fnv64(u64);
impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 = (self.0 ^ x as u64).wrapping_mul(0x0000_0100_0000_01B3);
        }
        self.0 = (self.0 ^ b.len() as u64).wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// Discover, validate, order and load all mods under `roots` on top of `base`.
pub fn load(roots: &[PathBuf], base: CardPool) -> ModSet {
    let mut set = ModSet { cards: base, ..Default::default() };
    let api = semver::Version::parse(ss_mod_api::API_SEMVER).expect("valid API semver");

    // 1. Manifests.
    let mut candidates: Vec<(Manifest, PathBuf, semver::Version)> = Vec::new();
    for dir in discover(roots) {
        let path = dir.join("mod.toml");
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                set.errors.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let m: Manifest = match toml::from_str(&text) {
            Ok(m) => m,
            Err(e) => {
                set.errors.push(format!("{}: invalid manifest: {e}", path.display()));
                continue;
            }
        };
        if !valid_id(&m.id) {
            set.errors.push(format!("{}: id {:?} must be [a-z0-9_]", path.display(), m.id));
            continue;
        }
        let version = match semver::Version::parse(&m.version) {
            Ok(v) => v,
            Err(e) => {
                set.errors.push(format!("{}: version {:?}: {e}", m.id, m.version));
                continue;
            }
        };
        match semver::VersionReq::parse(&m.api) {
            Ok(req) if req.matches(&api) => {}
            Ok(_) => {
                set.errors.push(format!("{}: needs mod API {}, engine provides {}", m.id, m.api, api));
                continue;
            }
            Err(e) => {
                set.errors.push(format!("{}: api {:?}: {e}", m.id, m.api));
                continue;
            }
        }
        if candidates.iter().any(|(c, _, _)| c.id == m.id) {
            set.errors.push(format!("{}: duplicate mod id (second copy at {} ignored)", m.id, dir.display()));
            continue;
        }
        candidates.push((m, dir, version));
    }

    // 2. Dependencies: drop mods whose deps are missing / wrong version, until stable.
    loop {
        let mut drop = None;
        'outer: for (i, (m, _, _)) in candidates.iter().enumerate() {
            for (dep, req) in &m.dependencies {
                let Ok(req) = semver::VersionReq::parse(req) else {
                    drop = Some((i, format!("{}: dependency {dep} = {req:?} is not a valid version requirement", m.id)));
                    break 'outer;
                };
                match candidates.iter().find(|(c, _, _)| &c.id == dep) {
                    None => {
                        drop = Some((i, format!("{}: missing dependency {dep} {req}", m.id)));
                        break 'outer;
                    }
                    Some((_, _, v)) if !req.matches(v) => {
                        drop = Some((i, format!("{}: dependency {dep} {req} not satisfied by {v}", m.id)));
                        break 'outer;
                    }
                    _ => {}
                }
            }
        }
        match drop {
            Some((i, msg)) => {
                set.errors.push(msg);
                candidates.remove(i);
            }
            None => break,
        }
    }

    // 3. Load order: dependencies and load_after hints first, ties by id (deterministic).
    let mut order: Vec<usize> = Vec::new();
    let mut placed = vec![false; candidates.len()];
    while order.len() < candidates.len() {
        let mut next = None;
        for (i, (m, _, _)) in candidates.iter().enumerate() {
            if placed[i] {
                continue;
            }
            let ready = m.dependencies.keys().chain(m.load_after.iter()).all(|d| {
                // Hints on absent mods are ignored; present ones must be placed first.
                candidates.iter().position(|(c, _, _)| &c.id == d).is_none_or(|j| placed[j])
            });
            if ready && next.is_none_or(|n: usize| m.id < candidates[n].0.id) {
                next = Some(i);
            }
        }
        match next {
            Some(i) => {
                placed[i] = true;
                order.push(i);
            }
            None => {
                let stuck: Vec<&str> =
                    candidates.iter().enumerate().filter(|(i, _)| !placed[*i]).map(|(_, (m, _, _))| m.id.as_str()).collect();
                set.errors.push(format!("load-order cycle between: {}", stuck.join(", ")));
                break;
            }
        }
    }

    // 4. Content, in load order.
    let mut hash = Fnv64::new();
    for i in order {
        let (m, dir, _) = &candidates[i];
        let mut info = ModInfo { manifest: m.clone(), dir: dir.clone(), cards: 0, maps: 0, vfx: 0, shaders: 0, scripts: 0, modes: 0 };
        let mut mod_hash = Fnv64::new();
        mod_hash.bytes(m.id.as_bytes());
        mod_hash.bytes(m.version.as_bytes());
        let ns = format!("{}:", m.id);
        let mut staged: Vec<Card> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        for f in files(&dir.join("cards"), "ron") {
            match std::fs::read_to_string(&f) {
                Ok(src) => {
                    mod_hash.bytes(src.as_bytes());
                    match parse_cards(&src) {
                        Ok(cards) => {
                            for c in cards {
                                if !c.id.starts_with(&ns) {
                                    errors.push(format!("{}: card id {:?} must start with {ns:?}", f.display(), c.id));
                                } else {
                                    staged.push(c);
                                }
                            }
                        }
                        Err(e) => errors.push(format!("{}: {e}", f.display())),
                    }
                }
                Err(e) => errors.push(format!("{}: {e}", f.display())),
            }
        }
        let mut maps = Vec::new();
        for f in files(&dir.join("maps"), "ron") {
            match std::fs::read_to_string(&f) {
                Ok(src) => {
                    mod_hash.bytes(src.as_bytes());
                    match parse_map(&src) {
                        Ok(map) => maps.push(map),
                        Err(e) => errors.push(format!("{}: {e}", f.display())),
                    }
                }
                Err(e) => errors.push(format!("{}: {e}", f.display())),
            }
        }
        let mut vfx = Vec::new();
        for f in files(&dir.join("vfx"), "ron") {
            match std::fs::read_to_string(&f) {
                Ok(text) => {
                    mod_hash.bytes(text.as_bytes());
                    vfx.push(Source { mod_id: m.id.clone(), path: f, text });
                }
                Err(e) => errors.push(format!("{}: {e}", f.display())),
            }
        }
        let mut shaders = Vec::new();
        for f in files(&dir.join("shaders"), "wgsl") {
            match std::fs::read_to_string(&f) {
                Ok(body) => {
                    mod_hash.bytes(body.as_bytes());
                    let stem = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    shaders.push(ShaderSource { name: format!("{}:{stem}", m.id), mod_id: m.id.clone(), path: f, body });
                }
                Err(e) => errors.push(format!("{}: {e}", f.display())),
            }
        }
        let mut scripts = Vec::new();
        for f in files(&dir.join("scripts"), "wasm") {
            match std::fs::read(&f) {
                Ok(bytes) => {
                    mod_hash.bytes(&bytes);
                    scripts.push(Script { mod_id: m.id.clone(), path: f, bytes });
                }
                Err(e) => errors.push(format!("{}: {e}", f.display())),
            }
        }
        if scripts.len() > 1 {
            errors.push(format!("{}: at most one script module per mod ({} found)", m.id, scripts.len()));
        }
        let mut modes: Vec<ModMode> = Vec::new();
        for f in files(&dir.join("modes"), "ron") {
            match std::fs::read_to_string(&f) {
                Ok(src) => {
                    mod_hash.bytes(src.as_bytes());
                    match parse_mode(&src, &m.id, !scripts.is_empty()) {
                        Ok(mode) => {
                            // Keys are 24-bit: refuse a (very unlikely) collision rather than mix modes up.
                            let clash = set.modes.iter().chain(&modes).find(|o| o.def.key == mode.def.key);
                            match clash {
                                Some(o) => errors.push(format!("{}: mode {:?} collides with {:?}", f.display(), mode.def.id, o.def.id)),
                                None => modes.push(mode),
                            }
                        }
                        Err(e) => errors.push(format!("{}: {e}", f.display())),
                    }
                }
                Err(e) => errors.push(format!("{}: {e}", f.display())),
            }
        }
        // All-or-nothing per mod: a broken mod contributes nothing.
        if !errors.is_empty() {
            set.errors.push(format!("{}: disabled ({} problem(s))", m.id, errors.len()));
            set.errors.extend(errors);
            continue;
        }
        let mut pool = set.cards.clone();
        if let Err(e) = pool.extend(staged.clone()) {
            set.errors.push(format!("{}: disabled: {e}", m.id));
            continue;
        }
        set.cards = pool;
        info.cards = staged.len();
        info.maps = maps.len();
        info.vfx = vfx.len();
        info.shaders = shaders.len();
        info.scripts = scripts.len();
        info.modes = modes.len();
        set.modes.extend(modes);
        set.maps.extend(maps);
        set.vfx.extend(vfx);
        set.shaders.extend(shaders);
        set.scripts.extend(scripts);
        hash.bytes(&mod_hash.0.to_le_bytes());
        set.mods.push(info);
    }
    set.hash = hash.0;
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn manifest(id: &str, version: &str, api: &str, deps: &str) -> String {
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi = \"{api}\"\n[dependencies]\n{deps}\n")
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ss_mods_test_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn resolves_deps_order_and_rejects_bad_mods() {
        let root = tmp("order");
        write(&root.join("b"), "mod.toml", &manifest("b", "1.0.0", "^1.0", "a = \"^1.0\""));
        write(&root.join("a"), "mod.toml", &manifest("a", "1.2.0", "^1.0", ""));
        write(&root.join("c"), "mod.toml", &manifest("c", "1.0.0", "^2.0", ""));
        write(&root.join("d"), "mod.toml", &manifest("d", "1.0.0", "^1.0", "missing = \"^1\""));
        write(&root.join("e"), "mod.toml", &manifest("e", "1.0.0", "^1.0", "a = \"^2\""));
        write(&root.join("a"), "cards/x.ron", r#"(cards: [(id: "a:thing", name: "Thing", stats: [Add(Damage, 1.0)])])"#);
        write(&root.join("b"), "cards/x.ron", r#"(cards: [(id: "nope:thing", name: "Bad")])"#);
        let set = load(std::slice::from_ref(&root), CardPool::builtin());
        let ids: Vec<&str> = set.mods.iter().map(|m| m.manifest.id.as_str()).collect();
        assert_eq!(ids, vec!["a"], "only a loads: b has a bad card id, c wrong API, d/e bad deps; errors {:?}", set.errors);
        assert!(set.cards.index_of("a:thing").is_some());
        assert!(set.errors.iter().any(|e| e.contains("needs mod API")));
        assert!(set.errors.iter().any(|e| e.contains("missing dependency")));
        assert!(set.errors.iter().any(|e| e.contains("not satisfied")));
        assert!(set.errors.iter().any(|e| e.contains("must start with")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn card_categories_are_validated_on_load() {
        use ss_sim::cards::Category;
        let root = tmp("category");
        write(&root.join("good"), "mod.toml", &manifest("good", "1.0.0", "^1.0", ""));
        write(
            &root.join("good"),
            "cards/x.ron",
            r#"(cards: [(id: "good:a", name: "A", category: Mobility, tags: [Chaos]), (id: "good:b", name: "B")])"#,
        );
        write(&root.join("typo"), "mod.toml", &manifest("typo", "1.0.0", "^1.0", ""));
        write(&root.join("typo"), "cards/x.ron", r#"(cards: [(id: "typo:a", name: "A", category: Speedy)])"#);
        write(&root.join("dup"), "mod.toml", &manifest("dup", "1.0.0", "^1.0", ""));
        write(&root.join("dup"), "cards/x.ron", r#"(cards: [(id: "dup:a", name: "A", category: Chaos, tags: [Chaos])])"#);
        let set = load(std::slice::from_ref(&root), CardPool::builtin());
        let ids: Vec<&str> = set.mods.iter().map(|m| m.manifest.id.as_str()).collect();
        assert_eq!(ids, vec!["good"], "{:?}", set.errors);
        let a = &set.cards.cards[set.cards.index_of("good:a").unwrap() as usize];
        assert_eq!((a.category(), a.tags.as_slice()), (Category::Mobility, &[Category::Chaos][..]));
        // Undeclared: the deterministic default for a generic card.
        assert_eq!(set.cards.cards[set.cards.index_of("good:b").unwrap() as usize].category(), Category::Utility);
        assert!(set.errors.iter().any(|e| e.contains("typo") && e.contains("Speedy")), "{:?}", set.errors);
        assert!(set.errors.iter().any(|e| e.contains("repeats the primary category")), "{:?}", set.errors);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn workshop_id_is_recorded_in_the_manifest() {
        let root = tmp("ws");
        write(
            &root.join("w"),
            "mod.toml",
            &format!("{}[dependencies]\n", manifest("w", "1.0.0", "^1", "").replace("[dependencies]\n", "")),
        );
        set_workshop_id(&root.join("w"), 3_141_592_653).unwrap();
        assert_eq!(read_manifest(&root.join("w")).unwrap().workshop_id, Some(3_141_592_653));
        set_workshop_id(&root.join("w"), 42).unwrap();
        assert_eq!(read_manifest(&root.join("w")).unwrap().workshop_id, Some(42));
        let set = load(std::slice::from_ref(&root), CardPool::builtin());
        assert_eq!(set.workshop_ids(), vec![42]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hash_changes_with_content() {
        let root = tmp("hash");
        write(&root.join("a"), "mod.toml", &manifest("a", "1.0.0", "^1", ""));
        let h1 = load(std::slice::from_ref(&root), CardPool::builtin()).hash;
        write(&root.join("a"), "cards/x.ron", r#"(cards: [(id: "a:x", name: "X")])"#);
        let h2 = load(std::slice::from_ref(&root), CardPool::builtin()).hash;
        assert_ne!(h1, h2);
        assert_eq!(h2, load(std::slice::from_ref(&root), CardPool::builtin()).hash, "deterministic");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mode_files_are_parsed_validated_and_hashed() {
        let src = r#"(
            id: "fun:koth_plus",
            name: "Hill Plus",
            blurb: "A bigger hill",
            base: Hill,
            rules: (round_time_secs: 90, hill: (zone_radius_dm: 60)),
            points_label: "HOLD",
            hud: [("TIMER", 0)],
        )"#;
        let m = parse_mode(src, "fun", false).unwrap();
        assert_eq!(m.def.base, Mode::Hill);
        assert_eq!(m.rules.mode, Mode::Hill);
        assert_eq!(m.rules.round_time_secs, 90);
        assert_eq!(m.rules.hill.zone_radius_dm, 60);
        assert_eq!(m.rules.respawn_secs, Ruleset::preset(Mode::Hill).respawn_secs, "preset fields kept");
        assert_eq!(m.rules.mod_mode, mod_mode_key("fun:koth_plus"));
        assert!(m.def.script.is_none());
        // Problems are reported.
        for (bad, why) in [
            (src.replace("fun:koth_plus", "other:koth"), "must start with"),
            (src.replace("round_time_secs", "round_tme_secs"), "mode RON"),
            (src.replace("base: Hill", "base: Hilly"), "mode RON"),
            (src.replace("blurb", "script: \"fun:director\", blurb"), "no scripts"),
            (src.replace("(\"TIMER\", 0)", "(\"TIMER\", 16)"), "hud var"),
        ] {
            let e = parse_mode(&bad, "fun", false).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        // In a mod folder: loaded, listed, and part of the hash.
        let root = tmp("modes");
        write(&root, "fun/mod.toml", &manifest("fun", "1.0.0", "^1.0", ""));
        write(&root, "fun/modes/plus.ron", src);
        let set = load(std::slice::from_ref(&root), CardPool::builtin());
        assert!(set.errors.is_empty(), "{:?}", set.errors);
        assert_eq!(set.modes.len(), 1);
        assert_eq!(set.mods[0].modes, 1);
        assert!(set.mode_for(mod_mode_key("fun:koth_plus")).is_some());
        let h1 = set.hash;
        write(&root, "fun/modes/plus.ron", &src.replace("90", "95"));
        assert_ne!(load(std::slice::from_ref(&root), CardPool::builtin()).hash, h1);
        // A broken mode file disables the mod.
        write(&root, "fun/modes/plus.ron", "(id: \"fun:x\")");
        let set = load(std::slice::from_ref(&root), CardPool::builtin());
        assert!(set.mods.is_empty() && set.modes.is_empty() && !set.errors.is_empty());
    }

    #[test]
    fn maps_are_validated() {
        assert!(
            parse_map("(name: \"Box\", size: (30.0, 18.0), rects: [(0.0, 0.0, 30.0, 1.0)], spawns: [(5.0, 2.0), (25.0, 2.0)])").is_ok()
        );
        let thin = "(name: \"Thin\", size: (30.0, 18.0), rects: [(0.0, 0.0, 30.0, 0.1)], spawns: [(5.0, 2.0)])";
        assert!(parse_map(thin).is_err());
        let buried = "(name: \"Buried\", size: (30.0, 18.0), rects: [(0.0, 0.0, 30.0, 3.0)], spawns: [(5.0, 2.0)])";
        assert!(parse_map(buried).is_err());
    }

    #[test]
    fn load_after_cycles_are_reported() {
        let root = tmp("cycle");
        write(
            &root.join("x"),
            "mod.toml",
            &format!("{}load_after = [\"y\"]\n", manifest("x", "1.0.0", "^1", "").replace("[dependencies]\n", "")),
        );
        write(
            &root.join("y"),
            "mod.toml",
            &format!("{}load_after = [\"x\"]\n", manifest("y", "1.0.0", "^1", "").replace("[dependencies]\n", "")),
        );
        let set = load(std::slice::from_ref(&root), CardPool::builtin());
        assert!(set.errors.iter().any(|e| e.contains("cycle")), "{:?}", set.errors);
        let _ = std::fs::remove_dir_all(&root);
    }
}
