//! The bundled card packs (Classic Arsenal, Stargazer) load cleanly and their
//! cards play deterministically in bot matches.

use std::path::PathBuf;

use ss_sim::bot::Bot;
use ss_sim::cards::CardPool;
use ss_sim::{SimConfig, World};

/// (mod id, cards)
const PACKS: [(&str, usize); 2] = [("classic_arsenal", 97), ("stargazer", 100)];

fn mods_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods")
}

fn pack_ids(pool: &CardPool, pack: &str) -> Vec<String> {
    let prefix = format!("{pack}:");
    pool.cards.iter().filter(|c| c.id.starts_with(&prefix)).map(|c| c.id.clone()).collect()
}

#[test]
fn pack_loads_cleanly() {
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    assert!(set.errors.is_empty(), "{:#?}", set.errors);
    for (pack, n) in PACKS {
        let m = set.mods.iter().find(|m| m.manifest.id == pack).unwrap_or_else(|| panic!("{pack} loads"));
        assert_eq!(m.cards, n, "{m:?}");
        assert_eq!(pack_ids(&set.cards, pack).len(), n);
    }
    // No two cards share a name, across the base game and every bundled mod.
    let mut names: Vec<&str> = set.cards.cards.iter().map(|c| c.name.as_str()).collect();
    names.sort_unstable();
    for w in names.windows(2) {
        assert_ne!(w[0], w[1], "two cards share a name");
    }
}

fn run(pack: &str, seed: u64, ticks: u32) -> Vec<u64> {
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    let ids = pack_ids(&set.cards, pack);
    let mut w = World::new(SimConfig { seed, cards: set.cards.clone(), ..Default::default() });
    // Deal the whole pack out, alternating players, so every card is in play.
    for (k, id) in ids.iter().enumerate() {
        let c = w.cards.index_of(id).unwrap();
        w.give_card(k % 2, c);
    }
    let mut bots = [Bot::new(seed ^ 1), Bot::new(seed ^ 2)];
    let mut sums = Vec::new();
    for _ in 0..ticks {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        sums.push(w.checksum());
    }
    sums
}

#[test]
fn pack_plays_deterministically() {
    for (pack, _) in PACKS {
        for seed in [3, 11] {
            assert_eq!(run(pack, seed, 120 * 30), run(pack, seed, 120 * 30), "{pack}, seed {seed}");
        }
    }
}
