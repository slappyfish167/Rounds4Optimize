//! Mod runtime for the game binary: load, apply to sim + renderer, hot reload.

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use web_time::Instant;

use ss_mods::ModSet;
use ss_render::Renderer;
use ss_sim::World;
use ss_sim::cards::CardPool;
use ss_sim::map::Map;

/// The built-in maps, parsed once.
fn builtin_maps() -> &'static [Map] {
    static MAPS: std::sync::OnceLock<Vec<Map>> = std::sync::OnceLock::new();
    MAPS.get_or_init(ss_sim::map::builtin_maps)
}

pub struct ModRuntime {
    pub roots: Vec<PathBuf>,
    pub set: ModSet,
    /// Problems from loading, scripts, shaders and VFX (most recent load).
    pub problems: Vec<String>,
    fingerprint: u64,
    last_poll: Instant,
}

impl ModRuntime {
    pub fn load(roots: Vec<PathBuf>) -> Self {
        let set = ss_mods::load(&roots, CardPool::builtin());
        let problems = set.errors.clone();
        let fingerprint = fingerprint(&roots);
        let rt = Self { roots, set, problems, fingerprint, last_poll: Instant::now() };
        rt.publish_modes();
        rt
    }

    /// Tell the menus which mod modes exist.
    fn publish_modes(&self) {
        crate::frontend::set_mod_modes(
            self.set
                .modes
                .iter()
                .map(|m| crate::frontend::ModeEntry {
                    key: m.def.key,
                    name: m.def.name.clone(),
                    blurb: m.def.blurb.clone(),
                    rules: m.rules,
                })
                .collect(),
        );
    }

    pub fn none() -> Self {
        Self::load(Vec::new())
    }

    /// One-line summary for the overlay / console.
    pub fn summary(&self) -> String {
        if self.set.mods.is_empty() && self.problems.is_empty() {
            return "mods: none".to_string();
        }
        let list: Vec<String> = self.set.mods.iter().map(|m| format!("{} {}", m.manifest.id, m.manifest.version)).collect();
        format!(
            "mods: {}  hash {:016x}  {}",
            if list.is_empty() { "none".to_string() } else { list.join(", ") },
            self.set.hash,
            if self.problems.is_empty() { "ok".to_string() } else { format!("{} problem(s)", self.problems.len()) }
        )
    }

    /// A built-in or mod map by name (case, spaces, `_` and `-` ignored): an exact
    /// match wins, otherwise the first map whose name starts with `name`.
    pub fn map_named(&self, name: &str) -> Option<Map> {
        let norm = |n: &str| n.to_lowercase().replace([' ', '_', '-'], "");
        let want = norm(name);
        let all = || builtin_maps().iter().chain(self.set.maps.iter());
        all().find(|m| norm(&m.name) == want).or_else(|| all().find(|m| norm(&m.name).starts_with(&want))).cloned()
    }

    /// Loaded mods as (id, name): the card packs of the card-packs screen.
    pub fn packs(&self) -> Vec<(String, String)> {
        self.set.mods.iter().map(|m| (m.manifest.id.clone(), m.manifest.name.clone())).collect()
    }

    /// Maps for map rotation in a `players`-player match: built-in then mod maps
    /// (the same order on every peer, since peers share the mod set), minus maps
    /// without enough spawn points of their own (unless that leaves fewer than two).
    pub fn map_pool(&self, players: usize) -> Vec<Map> {
        let all = || builtin_maps().iter().chain(self.set.maps.iter());
        let roomy: Vec<Map> = all().filter(|m| m.spawn_warning(players).is_none()).cloned().collect();
        if roomy.len() >= 2 { roomy } else { all().cloned().collect() }
    }

    /// Built-in maps (Foundry first), then mod maps.
    pub fn map_names(&self) -> Vec<String> {
        builtin_maps().iter().chain(self.set.maps.iter()).map(|m| m.name.clone()).collect()
    }

    /// Mod scripts run in wasmtime, which isn't available in the browser build.
    #[cfg(target_arch = "wasm32")]
    fn script_host(&mut self) -> Option<Box<dyn ss_sim::script::ScriptHost>> {
        if !self.set.scripts.is_empty() {
            self.problems.push("mod scripts are not supported in the browser build".into());
        }
        None
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn script_host(&mut self) -> Option<Box<dyn ss_sim::script::ScriptHost>> {
        use ss_script::WasmHost;
        if self.set.scripts.is_empty() {
            return None;
        }
        let scripts: Vec<(String, Vec<u8>)> = self.set.scripts.iter().map(|s| (s.mod_id.clone(), s.bytes.clone())).collect();
        let host = WasmHost::new(&scripts);
        self.problems.extend(ss_sim::script::ScriptHost::errors(&host).iter().cloned());
        Some(Box::new(host))
    }

    /// Attach the script host to a world (cards are passed in via `SimConfig`).
    pub fn attach(&mut self, world: &mut World) {
        world.script_host = self.script_host();
    }

    /// Bullet styles + VFX definitions into the renderer.
    pub fn apply_renderer(&mut self, renderer: &mut Renderer, device: &wgpu::Device, queue: &wgpu::Queue, world: &World) {
        let styles: Vec<(String, String)> = self.set.shaders.iter().map(|s| (s.name.clone(), s.body.clone())).collect();
        self.problems.extend(renderer.set_bullet_styles(device, queue, world, &styles));
        self.apply_vfx(renderer, queue);
    }

    /// Mod VFX definitions only (bullet styles live in pipelines that survive
    /// [`Renderer::reset_for_world`]).
    pub fn apply_vfx(&mut self, renderer: &mut Renderer, queue: &wgpu::Queue) {
        let vfx: Vec<(String, String)> = self.set.vfx.iter().map(|s| (s.path.display().to_string(), s.text.clone())).collect();
        self.problems.extend(renderer.load_vfx(queue, &vfx));
    }

    /// Poll mod files (dev mode) at most once per second; true if they changed.
    pub fn changed(&mut self) -> bool {
        if self.last_poll.elapsed().as_secs_f32() < 1.0 || self.roots.is_empty() {
            return false;
        }
        self.last_poll = Instant::now();
        let f = fingerprint(&self.roots);
        if f != self.fingerprint {
            self.fingerprint = f;
            return true;
        }
        false
    }

    /// Reload everything and hot-swap it into a running game.
    pub fn reload(&mut self, world: &mut World, renderer: &mut Renderer, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.set = ss_mods::load(&self.roots, CardPool::builtin());
        self.problems = self.set.errors.clone();
        self.publish_modes();
        world.replace_cards(self.set.cards.clone());
        world.script_host = self.script_host();
        self.apply_renderer(renderer, device, queue, world);
        renderer.refresh_palette(queue, world);
        for p in &self.problems {
            eprintln!("mod problem: {p}");
        }
    }

    /// Overlay lines: summary, then up to 6 problems.
    pub fn lines(&self) -> Vec<String> {
        let mut v = vec![self.summary()];
        v.extend(self.problems.iter().take(6).map(|p| format!("! {p}")));
        v
    }

    pub fn print(&self) {
        println!("{}", self.summary());
        for m in &self.set.mods {
            let i = m;
            println!(
                "  {} {} ({}): {} cards, {} maps, {} vfx, {} shaders, {} scripts",
                i.manifest.id,
                i.manifest.version,
                i.dir.display(),
                i.cards,
                i.maps,
                i.vfx,
                i.shaders,
                i.scripts
            );
        }
        for p in &self.problems {
            eprintln!("  mod problem: {p}");
        }
    }
}

/// Cheap change detector: paths, sizes and mtimes of every file under the roots.
fn fingerprint(roots: &[PathBuf]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3);
        }
    };
    fn walk(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            // Skip build output of script crates.
            if p.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            if p.is_dir() {
                if depth > 0 {
                    walk(&p, depth - 1, out);
                }
            } else {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    for r in roots {
        walk(r, 5, &mut files);
    }
    files.sort();
    for f in files {
        mix(f.to_string_lossy().as_bytes());
        if let Ok(m) = std::fs::metadata(&f) {
            mix(&m.len().to_le_bytes());
            if let Ok(t) = m.modified() {
                let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
                mix(&d.as_nanos().to_le_bytes());
            }
        }
    }
    h
}
