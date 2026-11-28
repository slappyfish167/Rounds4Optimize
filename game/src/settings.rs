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
    // Video.
    pub quality: String,
    pub theme: String,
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
    // Online.
    pub last_join: String,
    pub host_port: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            master: 80,
            sfx: 90,
            ui: 80,
            quality: "high".into(),
            theme: "slate-pink".into(),
            fullscreen: false,
            vsync: true,
            shake: 100,
            flashes: 100,
            colorblind: false,
            player_tags: true,
            hud_scale: 0,
            aim_assist: 40,
            rumble: true,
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
        for v in [&mut self.master, &mut self.sfx, &mut self.ui, &mut self.shake, &mut self.flashes, &mut self.aim_assist] {
            *v = (*v).min(100);
        }
        self.hud_scale = self.hud_scale.min(2);
        if self.host_port == 0 {
            self.host_port = 7777;
        }
        self
    }

    pub fn volumes(&self) -> ss_audio::Volumes {
        ss_audio::Volumes { master: self.master as f32 / 100.0, sfx: self.sfx as f32 / 100.0, ui: self.ui as f32 / 100.0 }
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
    }

    #[test]
    fn saves_to_the_config_dir() {
        let dir = std::env::temp_dir().join(format!("stackshot-settings-{}", std::process::id()));
        // SAFETY: test-only env var; this test is the only one reading it.
        unsafe { std::env::set_var("STACKSHOT_CONFIG_DIR", &dir) };
        let s = Settings { theme: "ice".into(), ..Default::default() };
        s.save().unwrap();
        assert_eq!(Settings::load(), s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
