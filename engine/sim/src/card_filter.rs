//! Host-chosen draft filter: switch whole card categories or single cards off
//! for a custom game.
//!
//! [`CardFilter`] is plain, self-contained data (a category bitmask and a list
//! of card ids) so it can be embedded in a bigger match ruleset, sent in a
//! lobby setup and saved in a preset. The sim never reads it after the world is
//! built: [`crate::cards::CardPool::set_filter`] resolves it to per-index flags
//! once (at world build, or after a mod hot reload), and the draft only looks at
//! those flags. The filter cannot change during a match, so it is not part of
//! rollback snapshots; its resolved form is part of [`crate::World::checksum`],
//! which makes it part of the initial-state check every client runs at join.
//!
//! On the wire, card ids travel as FNV-1a hashes ([`ss_mod_api::name_hash`]) to
//! keep lobby packets small. A received hash is stored as the id `"#xxxxxxxx"`
//! and matches the card whose id hashes to it; peers have already proved they
//! load the same card pool (mod-set hash), so both sides resolve the same indices.

use crate::cards::{Card, Category};

/// Most individually disabled cards a filter keeps (fits one lobby datagram).
pub const MAX_FILTER_CARDS: usize = 384;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CardFilter {
    /// Bit per [`Category`] (`Category::bit`): set = every card whose primary
    /// category this is stays out of drafts.
    pub disabled_categories: u16,
    /// Card ids that stay out of drafts, whatever their category. An entry can
    /// also be a wire hash (`"#"` + 8 hex digits). Unknown ids are ignored.
    pub disabled_cards: Vec<String>,
}

fn hash_of(entry: &str) -> u32 {
    match entry.strip_prefix('#').filter(|h| h.len() == 8).and_then(|h| u32::from_str_radix(h, 16).ok()) {
        Some(h) => h,
        None => ss_mod_api::name_hash(entry),
    }
}

impl CardFilter {
    /// Nothing is switched off.
    pub fn is_empty(&self) -> bool {
        self.disabled_categories & Category::MASK_ALL == 0 && self.disabled_cards.is_empty()
    }

    pub fn category_enabled(&self, c: Category) -> bool {
        self.disabled_categories & c.bit() == 0
    }

    pub fn set_category(&mut self, c: Category, enabled: bool) {
        if enabled {
            self.disabled_categories &= !c.bit();
        } else {
            self.disabled_categories |= c.bit();
        }
    }

    /// Is this card id on the per-card list (by id or by wire hash)?
    pub fn card_listed(&self, id: &str) -> bool {
        let h = ss_mod_api::name_hash(id);
        self.disabled_cards.iter().any(|e| e == id || (e.starts_with('#') && hash_of(e) == h))
    }

    /// Put a card on (`enabled = false`) or take it off the per-card list.
    pub fn set_card(&mut self, id: &str, enabled: bool) {
        let h = ss_mod_api::name_hash(id);
        self.disabled_cards.retain(|e| !(e == id || (e.starts_with('#') && hash_of(e) == h)));
        if !enabled {
            self.disabled_cards.push(id.to_string());
            self.disabled_cards.sort();
        }
    }

    /// Does this filter keep `card` out of drafts?
    pub fn disables(&self, card: &Card) -> bool {
        !self.category_enabled(card.category()) || self.card_listed(&card.id)
    }

    /// Canonical form: known category bits only, ids sorted and deduplicated,
    /// at most [`MAX_FILTER_CARDS`] ids (the first ones in sort order).
    pub fn normalize(&mut self) {
        self.disabled_categories &= Category::MASK_ALL;
        self.disabled_cards.retain(|e| !e.is_empty());
        self.disabled_cards.sort();
        self.disabled_cards.dedup();
        self.disabled_cards.truncate(MAX_FILTER_CARDS);
    }

    /// Card entries as wire hashes (normalised order, capped).
    pub fn wire_hashes(&self) -> Vec<u32> {
        let mut f = self.clone();
        f.normalize();
        f.disabled_cards.iter().map(|e| hash_of(e)).collect()
    }

    /// Rebuild a filter received over the wire.
    pub fn from_wire(disabled_categories: u16, hashes: &[u32]) -> Self {
        let mut f =
            Self { disabled_categories, disabled_cards: hashes.iter().take(MAX_FILTER_CARDS).map(|h| format!("#{h:08x}")).collect() };
        f.normalize();
        f
    }

    /// Compact text form (`"<categories hex>:<hash>,<hash>..."`) for lobby
    /// metadata such as Steam lobby data. The empty filter is `"0:"`.
    pub fn to_text(&self) -> String {
        let hashes: Vec<String> = self.wire_hashes().iter().map(|h| format!("{h:08x}")).collect();
        format!("{:x}:{}", self.disabled_categories & Category::MASK_ALL, hashes.join(","))
    }

    /// Parse [`CardFilter::to_text`]. `None` on malformed input.
    pub fn from_text(s: &str) -> Option<Self> {
        let (cats, list) = s.trim().split_once(':')?;
        let cats = u16::from_str_radix(cats, 16).ok()?;
        let mut hashes = Vec::new();
        for h in list.split(',').filter(|h| !h.is_empty()) {
            if h.len() != 8 || hashes.len() >= MAX_FILTER_CARDS {
                return None;
            }
            hashes.push(u32::from_str_radix(h, 16).ok()?);
        }
        Some(Self::from_wire(cats, &hashes))
    }

    /// Short human summary for menus ("ALL CARDS", "2 CATEGORIES, 5 CARDS OFF").
    pub fn summary(&self) -> String {
        let cats = (self.disabled_categories & Category::MASK_ALL).count_ones();
        let cards = self.disabled_cards.len();
        match (cats, cards) {
            (0, 0) => "ALL CARDS".into(),
            (0, n) => format!("{n} CARD{} OFF", if n == 1 { "" } else { "S" }),
            (c, 0) => format!("{c} CATEGOR{} OFF", if c == 1 { "Y" } else { "IES" }),
            (c, n) => format!("{c} CAT. + {n} CARD{} OFF", if n == 1 { "" } else { "S" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::CardPool;

    #[test]
    fn category_and_card_toggles() {
        let mut f = CardFilter::default();
        assert!(f.is_empty());
        f.set_category(Category::Chaos, false);
        assert!(!f.category_enabled(Category::Chaos) && f.category_enabled(Category::Offense));
        f.set_card("core:berserker", false);
        assert!(f.card_listed("core:berserker"));
        f.set_card("core:berserker", true);
        assert!(!f.card_listed("core:berserker"));
        f.set_category(Category::Chaos, true);
        assert!(f.is_empty());
    }

    #[test]
    fn wire_and_text_round_trip_resolve_the_same_cards() {
        let mut f = CardFilter::default();
        f.set_category(Category::Ability, false);
        f.set_card("core:berserker", false);
        f.set_card("core:hot_sauce", false);
        f.set_card("nope:missing", false);
        let back = CardFilter::from_text(&f.to_text()).unwrap();
        let wire = CardFilter::from_wire(f.disabled_categories, &f.wire_hashes());
        assert_eq!(back, wire);
        assert!(back.card_listed("core:berserker") && !back.card_listed("core:rubber_rounds"));
        let mut a = CardPool::builtin();
        let mut b = CardPool::builtin();
        a.set_filter(f);
        b.set_filter(back);
        assert_eq!(a.filter_digest(), b.filter_digest());
        assert_eq!(a.enabled_count(), b.enabled_count());
        assert!(CardFilter::from_text("zz:").is_none());
        assert!(CardFilter::from_text("1:abc").is_none());
        assert_eq!(CardFilter::from_text("0:").unwrap(), CardFilter::default());
    }

    #[test]
    fn normalize_caps_and_dedups() {
        let mut f = CardFilter { disabled_categories: 0xFFFF, disabled_cards: vec!["b".into(), "a".into(), "b".into(), String::new()] };
        f.normalize();
        assert_eq!(f.disabled_categories, Category::MASK_ALL);
        assert_eq!(f.disabled_cards, vec!["a".to_string(), "b".to_string()]);
        let mut big = CardFilter { disabled_cards: (0..1000).map(|i| format!("x:{i:04}")).collect(), ..Default::default() };
        big.normalize();
        assert_eq!(big.disabled_cards.len(), MAX_FILTER_CARDS);
    }
}
