//! Player settings, saved as RON in the user's config directory:
//! `$XDG_CONFIG_HOME/stackshot` (or `~/.config/stackshot`), `%APPDATA%\Stackshot`,
//! `~/Library/Application Support/Stackshot`. `STACKSHOT_CONFIG_DIR` overrides it.
//!
//! All of these are cosmetic or input-side; none of them can reach the sim.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Audio (percent).
    pub master: u8,
    pub sfx: u8,
    pub ui: u8,
    pub music: u8,
    // Video.
    pub quality: String,
    pub theme: String,
    /// Bumped when the default art style changes, so a saved old default
    /// theme moves to the new one (see [`Settings::sanitized`]). Missing in
    /// older files, which reads as 0.
    #[serde(default)]
    pub style_version: u8,
    pub fullscreen: bool,
    pub vsync: bool,
    // Accessibility.
    /// Screen shake / camera punch strength (percent).
    pub shake: u8,
    /// Flashes, chromatic pulses, distortion and light strength (percent).
    pub flashes: u8,
    /// Colourblind-safe owner palette.
    pub colorblind: bool,
    /// "P1".."P4" tags above every player.
    pub player_tags: bool,
    /// HUD text size: 0 = normal, 1 = large, 2 = huge.
    pub hud_scale: u8,
    /// Controller aim assist (percent).
    pub aim_assist: u8,
    pub rumble: bool,
    // Gameplay.
    /// Bot difficulty: 0 = easy, 1 = normal, 2 = hard, 3 = expert.
    pub bot_skill: u8,
    // Online.
    pub last_join: String,
    pub host_port: u16,
}

/// Current art-style revision: 1 = silhouette blocks on per-map backdrops.
pub const STYLE_VERSION: u8 = 1;

impl Default for Settings {
    fn default() -> Self {
        Self {
            master: 80,
            sfx: 90,
            ui: 80,
            music: 60,
            quality: "high".into(),
            theme: "silhouette".into(),
            style_version: STYLE_VERSION,
            fullscreen: false,
            vsync: true,
            shake: 100,
            flashes: 100,
            colorblind: false,
            player_tags: true,
            hud_scale: 0,
            aim_assist: 40,
            rumble: true,
            bot_skill: 1,
            last_join: "127.0.0.1:7777".into(),
            host_port: 7777,
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("STACKSHOT_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        env("APPDATA").map(|d| d.join("Stackshot"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/Stackshot"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).map(|d| d.join("stackshot"))
    }
}

/// Saved match-rules presets: `rulesets.ron` next to `settings.ron`.
pub mod presets {
    use super::config_dir;
    use crate::frontend::{MAX_PRESETS, NamedRules};

    pub fn path() -> Option<std::path::PathBuf> {
        config_dir().map(|d| d.join("rulesets.ron"))
    }

    /// Load (validated); a missing or broken file gives none.
    pub fn load() -> Vec<NamedRules> {
        let Some(p) = path() else { return Vec::new() };
        let Ok(s) = std::fs::read_to_string(&p) else { return Vec::new() };
        match ron::from_str::<Vec<NamedRules>>(&s) {
            Ok(mut v) => {
                v.truncate(MAX_PRESETS);
                for r in &mut v {
                    r.rules.validate();
                }
                v
            }
            Err(e) => {
                eprintln!("rules presets: {} is invalid ({e}); ignoring it", p.display());
                Vec::new()
            }
        }
    }

    pub fn save(v: &[NamedRules]) -> Result<(), String> {
        let p = path().ok_or("no config directory")?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let s = ron::ser::to_string_pretty(v, ron::ser::PrettyConfig::default()).map_err(|e| e.to_string())?;
        std::fs::write(&p, s).map_err(|e| e.to_string())
    }
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        config_dir().map(|d| d.join("settings.ron"))
    }

    /// Load, or defaults (a broken file is reported and replaced on the next save).
    pub fn load() -> Self {
        let Some(p) = Self::path() else { return Self::default() };
        match std::fs::read_to_string(&p) {
            Ok(s) => ron::from_str(&s).unwrap_or_else(|e| {
                eprintln!("settings: {} is invalid ({e}); using defaults", p.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
        .sanitized()
    }

    pub fn save(&self) -> Result<(), String> {
        let p = Self::path().ok_or("no config directory")?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let s = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).map_err(|e| e.to_string())?;
        std::fs::write(&p, s).map_err(|e| e.to_string())
    }

    pub fn sanitized(mut self) -> Self {
        for v in [&mut self.master, &mut self.sfx, &mut self.ui, &mut self.music, &mut self.shake, &mut self.flashes, &mut self.aim_assist]
        {
            *v = (*v).min(100);
        }
        self.hud_scale = self.hud_scale.min(2);
        self.bot_skill = self.bot_skill.min(3);
        if self.host_port == 0 {
            self.host_port = 7777;
        }
        // Files saved before the silhouette style kept the old default theme;
        // move them to the new default once. A deliberately picked theme stays.
        if self.style_version < 1 && self.theme == "slate-pink" {
            self.theme = "silhouette".into();
        }
        self.style_version = STYLE_VERSION;
        self
    }

    pub fn volumes(&self) -> ss_audio::Volumes {
        ss_audio::Volumes {
            master: self.master as f32 / 100.0,
            sfx: self.sfx as f32 / 100.0,
            ui: self.ui as f32 / 100.0,
            music: self.music as f32 / 100.0,
        }
    }

    pub fn hud_mult(&self) -> f32 {
        [1.0, 1.5, 2.0][self.hud_scale.min(2) as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_tolerates_missing_and_bad_fields() {
        let s = Settings { colorblind: true, master: 33, ..Default::default() };
        let text = ron::to_string(&s).unwrap();
        assert_eq!(ron::from_str::<Settings>(&text).unwrap(), s);
        // Older files without newer fields load with defaults.
        let partial: Settings = ron::from_str("(master: 10)").unwrap();
        assert_eq!(partial.master, 10);
        assert_eq!(partial.sfx, Settings::default().sfx);
        // Out-of-range values are clamped.
        let wild = Settings { shake: 250, hud_scale: 9, host_port: 0, ..Default::default() }.sanitized();
        assert_eq!((wild.shake, wild.hud_scale, wild.host_port), (100, 2, 7777));
        // A file from before the silhouette style moves off the old default theme
        // once, but a theme picked after that is kept.
        let old: Settings = ron::from_str("(theme: \"slate-pink\")").unwrap();
        assert_eq!(old.sanitized().theme, "silhouette");
        let picked: Settings = ron::from_str("(theme: \"slate-pink\", style_version: 1)").unwrap();
        assert_eq!(picked.sanitized().theme, "slate-pink");
        let ice: Settings = ron::from_str("(theme: \"ice\")").unwrap();
        assert_eq!(ice.sanitized().theme, "ice");
    }

    #[test]
    fn saves_to_the_config_dir() {
        let dir = std::env::temp_dir().join(format!("stackshot-settings-{}", std::process::id()));
        // SAFETY: test-only env var; this test is the only one reading it.
        unsafe { std::env::set_var("STACKSHOT_CONFIG_DIR", &dir) };
        let s = Settings { theme: "ice".into(), ..Default::default() };
        s.save().unwrap();
        assert_eq!(Settings::load(), s);
        // Rules presets live next to the settings (same test: it owns the env var).
        use ss_sim::ruleset::{Mode, Ruleset};
        let rules = Ruleset { round_time_secs: 90, damage_pct: 150, ..Ruleset::preset(Mode::Teams) };
        let v = vec![crate::frontend::NamedRules { name: "spicy teams".into(), rules }];
        presets::save(&v).unwrap();
        assert!(dir.join("rulesets.ron").exists());
        assert_eq!(presets::load(), v);
        std::fs::write(dir.join("rulesets.ron"), "garbage(").unwrap();
        assert!(presets::load().is_empty(), "a broken file is ignored");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
