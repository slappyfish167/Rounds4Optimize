//! The Classic Arsenal card pack (mods/classic_arsenal) loads cleanly and its
//! cards play deterministically in bot matches.

use std::path::PathBuf;

use ss_sim::bot::Bot;
use ss_sim::cards::CardPool;
use ss_sim::{SimConfig, World};

const PREFIX: &str = "classic_arsenal:";

fn mods_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods")
}

fn pack_ids(pool: &CardPool) -> Vec<String> {
    pool.cards.iter().filter(|c| c.id.starts_with(PREFIX)).map(|c| c.id.clone()).collect()
}

#[test]
fn pack_loads_cleanly() {
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    assert!(set.errors.is_empty(), "{:#?}", set.errors);
    let m = set.mods.iter().find(|m| m.manifest.id == "classic_arsenal").expect("classic_arsenal loads");
    assert_eq!(m.cards, 50, "{m:?}");
    assert_eq!(pack_ids(&set.cards).len(), 50);
    // Names don't collide with the built-in pool.
    let core = CardPool::builtin();
    for c in set.cards.cards.iter().filter(|c| c.id.starts_with(PREFIX)) {
        assert!(!core.cards.iter().any(|k| k.name == c.name), "{} reuses a core card name", c.name);
    }
}

fn run(seed: u64, ticks: u32) -> Vec<u64> {
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    let ids = pack_ids(&set.cards);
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
    for seed in [3, 11] {
        assert_eq!(run(seed, 120 * 30), run(seed, 120 * 30), "seed {seed}");
    }
}
