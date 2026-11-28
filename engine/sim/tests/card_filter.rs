//! Host draft filter (`SimConfig::card_filter`) and the second card batch:
//! drafts never offer a filtered card, an all-off filter skips drafts cleanly,
//! the filter is part of the (initial-state) checksum, and matches built on the
//! new cards survive save/load/re-simulate with wrong inputs.

use ss_sim::bot::Bot;
use ss_sim::cards::Category;
use ss_sim::world::{RoundPhase, Snapshot};
use ss_sim::{CardFilter, PlayerInput, SimConfig, World};

fn world(seed: u64, filter: CardFilter) -> World {
    World::new(SimConfig { seed, players: 2, card_filter: filter, ..Default::default() })
}

fn offense_and_abilities_off() -> CardFilter {
    let mut f = CardFilter::default();
    f.set_category(Category::Offense, false);
    f.set_category(Category::Ability, false);
    f.set_card("core:rubber_rounds", false);
    f.set_card("parry:hyper_reflect", false);
    f
}

#[test]
fn drafts_never_offer_filtered_cards() {
    let f = offense_and_abilities_off();
    let mut w = world(5, f.clone());
    let mut bots = [Bot::new(11), Bot::new(12)];
    let mut picks = 0;
    for _ in 0..120 * 60 * 10 {
        if let RoundPhase::Picking(ps) = w.phase
            && ps.ticks == 1
        {
            picks += 1;
            for &o in &ps.offers[..ps.n_offers as usize] {
                let c = &w.cards.cards[o as usize];
                assert!(!f.disables(c), "offered filtered card {} ({:?})", c.id, c.category());
            }
        }
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        if matches!(w.phase, RoundPhase::MatchOver { .. }) {
            break;
        }
    }
    assert!(picks >= 3, "only {picks} drafts happened");
    for p in &w.players {
        for &c in &p.cards {
            assert!(!f.disables(&w.cards.cards[c as usize]), "a filtered card was drafted");
        }
    }
}

#[test]
fn filter_that_leaves_no_cards_skips_the_draft() {
    let mut f = CardFilter::default();
    for c in Category::ALL {
        f.set_category(c, false);
    }
    let mut w = world(3, f);
    assert_eq!(w.cards.enabled_count(), 0);
    w.players[1].alive = false; // P0 wins round 1
    for _ in 0..600 {
        w.step(&[PlayerInput::default(); 2]);
        assert!(!matches!(w.phase, RoundPhase::Picking(_)), "no pick phase with an empty pool");
    }
    assert_eq!(w.round, 2, "went straight to the next round");
    assert!(matches!(w.phase, RoundPhase::Fighting));
    assert!(w.players.iter().all(|p| p.cards.is_empty()));

    // Only ability cards left, but nobody holds an ability yet and the only base
    // abilities are filtered: the draft skips the picker without an offer.
    let mut f = CardFilter::default();
    for c in Category::ALL.into_iter().filter(|c| *c != Category::Ability) {
        f.set_category(c, false);
    }
    let pool = ss_sim::cards::CardPool::builtin();
    for c in pool.cards.iter().filter(|c| matches!(c.kind, ss_sim::cards::CardKind::BaseAbility(_))) {
        f.set_card(&c.id, false);
    }
    let mut w = world(3, f);
    assert!(w.cards.enabled_count() > 0, "ability modifiers are still on");
    w.players[1].alive = false;
    for _ in 0..600 {
        w.step(&[PlayerInput::default(); 2]);
        assert!(!matches!(w.phase, RoundPhase::Picking(_)), "nothing eligible: no pick phase");
    }
    assert_eq!(w.round, 2);
}

#[test]
fn checksum_covers_the_filter() {
    let plain = world(9, CardFilter::default()).checksum();
    let filtered = world(9, offense_and_abilities_off()).checksum();
    assert_ne!(plain, filtered, "different filters must fail the initial-state check");
    let mut one_card = CardFilter::default();
    one_card.set_card("core:berserker", false);
    assert_ne!(plain, world(9, one_card.clone()).checksum());
    let mut cat = CardFilter::default();
    cat.set_category(Category::Chaos, false);
    assert_ne!(plain, world(9, cat).checksum());
    // The wire form (hashed ids) resolves to the same world.
    let wire = CardFilter::from_wire(one_card.disabled_categories, &one_card.wire_hashes());
    assert_eq!(world(9, one_card).checksum(), world(9, wire).checksum());
    // Ids that aren't in the pool change nothing.
    let mut ghost = CardFilter::default();
    ghost.set_card("nobody:nothing", false);
    assert_eq!(plain, world(9, ghost).checksum());
}

// ---------------------------------------------------------------- new cards under rollback

const NEW_CARDS: [&[&str]; 2] = [
    &["core:recoil_jets", "core:minelayer", "core:event_horizon", "core:tar_rounds", "core:loose_cannon", "core:executioner"],
    &["core:sidestep", "core:smoke_screen", "core:up_is_down", "core:scavenger", "core:tactical_reload", "core:cloud_hopper"],
];

fn new_card_world(seed: u64) -> World {
    let mut w = world(seed, CardFilter::default());
    for (i, ids) in NEW_CARDS.iter().enumerate() {
        for id in ids.iter() {
            let c = w.cards.index_of(id).unwrap_or_else(|| panic!("missing {id}"));
            w.give_card(i, c);
        }
    }
    w
}

fn record(seed: u64, ticks: usize) -> Vec<[PlayerInput; 2]> {
    let mut w = new_card_world(seed);
    let mut bots = [Bot::new(seed + 1), Bot::new(seed + 2)];
    (0..ticks)
        .map(|_| {
            let i = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
            w.step(&i);
            w.visuals.clear();
            i
        })
        .collect()
}

#[test]
fn new_cards_survive_rollback() {
    let seed = 31;
    let inputs = record(seed, 120 * 60 * 3);
    let mut w = new_card_world(seed);
    let mut reference = Vec::with_capacity(inputs.len());
    let mut saw_mines = false;
    for i in &inputs {
        w.step(i);
        w.visuals.clear();
        saw_mines |= !w.fuses.is_empty();
        reference.push(w.checksum());
    }
    assert!(saw_mines, "Minelayer placed fuses");
    assert!(w.round > 1 || w.players.iter().any(|p| p.score > 0), "the bots finished at least one round");

    // Every 37 ticks: save, simulate 9 ticks of garbage input, load, carry on.
    let mut w = new_card_world(seed);
    let mut snap = Snapshot::new();
    let mut t = 0;
    while t < inputs.len() {
        if t % 37 == 5 {
            w.save(&mut snap);
            for k in 0..9 {
                let r = (t * 31 + k * 7) as u16;
                let junk =
                    PlayerInput { move_x: (r % 3) as i8 - 1, buttons: (r >> 2) as u8, aim: r.wrapping_mul(2654), ..Default::default() };
                w.step(&[junk, junk]);
            }
            w.load(&snap);
            w.visuals.clear();
        }
        w.step(&inputs[t]);
        w.visuals.clear();
        assert_eq!(w.checksum(), reference[t], "diverged at tick {}", t + 1);
        t += 1;
    }
}

#[test]
fn recoil_pushes_away_from_aim_and_is_capped() {
    let mut w = world(1, CardFilter::default());
    let c = w.cards.index_of("core:recoil_jets").unwrap();
    for _ in 0..8 {
        w.give_card(0, c); // stacked: 8 x 9 m/s, capped
    }
    // Settle on the floor, then fire straight down.
    for _ in 0..120 {
        w.step(&[PlayerInput::default(); 2]);
    }
    let down = PlayerInput { buttons: ss_sim::button::FIRE, aim: 49152 /* 270 deg: straight down */, ..Default::default() };
    let y0 = w.players[0].pos.y;
    let mut top = 0.0f32;
    for _ in 0..30 {
        w.step(&[down, PlayerInput::default()]);
        top = top.max(w.players[0].vel.y);
    }
    assert!(w.players[0].pos.y > y0 + 0.3, "fired down, went up ({} -> {})", y0, w.players[0].pos.y);
    assert!(top <= ss_sim::cards::MAX_RECOIL_SPEED + 1e-3, "speed {top} over the cap");
}
