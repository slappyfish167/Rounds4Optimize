//! Saved characters from the character creator: `characters.ron` next to
//! `settings.ron`. Cosmetic only; the sim never sees a look.

use serde::{Deserialize, Serialize};
use ss_render::avatar::Look;

use crate::settings::config_dir;

/// Most saved characters.
pub const MAX_CHARACTERS: usize = 32;
/// Local players that can each wear a character (humans in slot order).
pub const WEARERS: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wardrobe {
    pub characters: Vec<Look>,
    /// `worn[n]`: the character the n-th local human wears (index into `characters`).
    /// Missing / out of range: the stock face. Online, you wear `worn[0]`.
    pub worn: Vec<Option<usize>>,
}

impl Wardrobe {
    pub fn path() -> Option<std::path::PathBuf> {
        config_dir().map(|d| d.join("characters.ron"))
    }

    /// Load (validated); a missing or broken file gives an empty wardrobe.
    pub fn load() -> Self {
        let Some(p) = Self::path() else { return Self::default() };
        let Ok(s) = std::fs::read_to_string(&p) else { return Self::default() };
        match ron::from_str::<Wardrobe>(&s) {
            Ok(w) => w.sanitized(),
            Err(e) => {
                eprintln!("characters: {} is invalid ({e}); ignoring it", p.display());
                Self::default()
            }
        }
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
        self.characters.truncate(MAX_CHARACTERS);
        self.characters = self.characters.into_iter().map(Look::sanitized).collect();
        self.worn.truncate(WEARERS);
        let n = self.characters.len();
        for w in &mut self.worn {
            if w.is_some_and(|i| i >= n) {
                *w = None;
            }
        }
        self
    }

    /// The look the n-th local human wears (`None` = the stock face).
    pub fn look_for(&self, human: usize) -> Option<Look> {
        self.worn.get(human).copied().flatten().and_then(|i| self.characters.get(i)).cloned()
    }

    pub fn wearer_of(&self, human: usize) -> Option<usize> {
        self.worn.get(human).copied().flatten()
    }

    /// The n-th human wears character `c` (or the stock face).
    pub fn wear(&mut self, human: usize, c: Option<usize>) {
        if human >= WEARERS {
            return;
        }
        if self.worn.len() <= human {
            self.worn.resize(human + 1, None);
        }
        self.worn[human] = c;
    }

    /// Remove character `i`, fixing up who wears what.
    pub fn remove(&mut self, i: usize) {
        if i >= self.characters.len() {
            return;
        }
        self.characters.remove(i);
        for w in &mut self.worn {
            *w = match *w {
                Some(k) if k == i => None,
                Some(k) if k > i => Some(k - 1),
                o => o,
            };
        }
    }
}

/// A built-in look for bot `i` (variety in the menu demo and local matches).
pub fn bot_look(seed: u64, i: usize) -> Look {
    let presets = Look::presets();
    let mut x = seed ^ (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 29;
    presets[(x % presets.len() as u64) as usize].clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_keeps_wearers_pointing_at_the_same_characters() {
        let mut w = Wardrobe { characters: Look::presets()[..4].to_vec(), worn: vec![Some(3), Some(1), Some(0)] };
        let three = w.characters[3].clone();
        w.remove(1);
        assert_eq!(w.worn, vec![Some(2), None, Some(0)]);
        assert_eq!(w.look_for(0), Some(three));
        assert_eq!(w.look_for(1), None);
        assert_eq!(w.look_for(7), None);
    }

    #[test]
    fn round_trips_through_ron_and_drops_bad_indices() {
        let w = Wardrobe { characters: Look::presets(), worn: vec![Some(2), Some(99)] };
        let s = ron::ser::to_string_pretty(&w, ron::ser::PrettyConfig::default()).unwrap();
        let back: Wardrobe = ron::from_str::<Wardrobe>(&s).unwrap().sanitized();
        assert_eq!(back.characters, w.characters);
        assert_eq!(back.worn, vec![Some(2), None]);
        // Unknown fields / missing fields are tolerated.
        let old: Wardrobe = ron::from_str("(characters: [(name: \"X\", parts: [(style: 1, pos: (0.1, 0.2))])])").unwrap();
        assert_eq!(old.characters[0].parts[0].scale, 1.0);
    }

    #[test]
    fn bots_get_varied_presets() {
        let names: std::collections::BTreeSet<String> = (0..16).map(|i| bot_look(42, i).name).collect();
        assert!(names.len() >= 5, "{names:?}");
    }
}
