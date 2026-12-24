//! Host draft filter (`SimConfig::card_filter`) and the second card batch:
//! drafts never offer a filtered card, an all-off filter skips drafts cleanly,
//! the filter is part of the (initial-state) checksum, and matches built on the
//! new cards survive save/load/re-simulate with wrong inputs.

use ss_sim::bot::Bot;
use ss_sim::card_filter::CardGroup;
use ss_sim::cards::CardClass;
use ss_sim::world::{RoundPhase, Snapshot};
use ss_sim::{CardFilter, PlayerInput, SimConfig, World};

fn world(seed: u64, filter: CardFilter) -> World {
    World::new(SimConfig { seed, players: 2, card_filter: filter, ..Default::default() })
}

fn some_groups_off() -> CardFilter {
    let mut f = CardFilter::default();
    f.set_group(CardGroup::Class(CardClass::Pyromancer), false);
    f.set_group(CardGroup::Class(CardClass::Gunslinger), false);
    f.set_card("core:rubber_rounds", false);
    f.set_card("parry:hyper_reflect", false);
    f
}

#[test]
fn drafts_never_offer_filtered_cards() {
    let f = some_groups_off();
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
                assert!(!f.disables(c), "offered filtered card {} ({:?})", c.id, c.class);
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
    for g in CardGroup::all() {
        f.set_group(g, false);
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

    // Only ability modifiers and class cards (no entries) left: nobody holds an
    // ability or a class, so nothing is eligible and the draft skips the picker.
    let mut f = CardFilter::default();
    let pool = ss_sim::cards::CardPool::builtin();
    for c in
        pool.cards.iter().filter(|c| c.class_entry || (c.class.is_none() && !matches!(c.kind, ss_sim::cards::CardKind::AbilityModifier(_))))
    {
        f.set_card(&c.id, false);
    }
    let mut w = world(3, f);
    assert!(w.cards.enabled_count() > 0, "ability modifiers and class cards are still on");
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
    let filtered = world(9, some_groups_off()).checksum();
    assert_ne!(plain, filtered, "different filters must fail the initial-state check");
    let mut one_card = CardFilter::default();
    one_card.set_card("core:berserker", false);
    assert_ne!(plain, world(9, one_card.clone()).checksum());
    let mut group = CardFilter::default();
    group.set_group(CardGroup::Class(CardClass::Medic), false);
    assert_ne!(plain, world(9, group).checksum());
    // The wire form (hashed ids) resolves to the same world.
    let wire = CardFilter::from_wire(one_card.disabled_groups, &one_card.wire_hashes());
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
    // Career counters survive the match reset (the bots may finish a whole match in 3 minutes).
    assert!(w.career.iter().any(|c| c.rounds_won > 0), "the bots finished at least one round");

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

// ---------------------------------------------------------------- class cards

fn give(w: &mut World, p: usize, id: &str) {
    let c = w.cards.index_of(id).unwrap_or_else(|| panic!("missing {id}"));
    w.give_card(p, c);
}

/// The class-card triggers (Hurt, Reload, Jump) and Haste actually fire.
#[test]
fn hurt_reload_jump_triggers_and_haste() {
    // Hurt: Grounding Rod zaps the attacker.
    let mut w = world(2, CardFilter::default());
    give(&mut w, 1, "class:grounding_rod");
    for _ in 0..60 {
        w.step(&[PlayerInput::default(); 2]);
    }
    // Stand the shooter within zap range of the victim.
    let near = w.players[1].pos + glam::Vec2::new(-4.0, 0.0);
    w.players[0].pos = near;
    w.players[0].prev = near;
    let hp0 = w.players[0].hp;
    let arch = ss_sim::world::player_arch(0);
    let a = w.archetypes[arch as usize].clone();
    let at = w.players[1].pos;
    w.projectiles.spawn(&a, arch, 0, 0, at + glam::Vec2::new(-0.7, 0.0), glam::Vec2::new(40.0, 0.0));
    for _ in 0..4 {
        w.step(&[PlayerInput::default(); 2]);
    }
    assert!(w.players[1].hp < w.players[1].max_hp, "the bullet hit");
    assert!(w.players[0].hp < hp0, "and the victim's Hurt trigger zapped the shooter back");

    // Reload: Spin the Cylinder hastes; Jump: Ghost Step hastes too.
    let mut w = world(2, CardFilter::default());
    give(&mut w, 0, "class:spin_the_cylinder");
    give(&mut w, 1, "class:ghost_step");
    for _ in 0..60 {
        w.step(&[PlayerInput::default(); 2]);
    }
    let fire = PlayerInput { buttons: ss_sim::button::FIRE, aim: 16384, ..Default::default() };
    let jump = PlayerInput { buttons: ss_sim::button::JUMP, ..Default::default() };
    let (mut reload_haste, mut jump_haste) = (false, false);
    for t in 0..600 {
        let j = if t % 40 < 2 { jump } else { PlayerInput::default() };
        // Guns are semi-auto: tap the trigger.
        let f = if t % 2 == 0 { fire } else { PlayerInput { aim: 16384, ..Default::default() } };
        w.step(&[f, j]);
        w.visuals.clear();
        reload_haste |= w.players[0].haste > 0.0;
        jump_haste |= w.players[1].haste > 0.0;
    }
    assert!(reload_haste, "emptying the magazine reloaded and hasted");
    assert!(jump_haste, "jumping hasted");
}

/// Bots drafting from the full pool join classes and climb their tiers, and the
/// whole thing replays identically on 1 and 4 threads.
#[test]
fn bots_draft_into_classes_deterministically() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut w = World::new(SimConfig { seed: 77, players: 4, ..Default::default() });
            let mut bots: Vec<Bot> = (0..4).map(|i| Bot::new(90 + i)).collect();
            let mut sums = Vec::new();
            for _ in 0..120 * 60 * 12 {
                let inputs: Vec<PlayerInput> = (0..4).map(|i| bots[i].think(&w, i)).collect();
                w.step(&inputs);
                w.visuals.clear();
                sums.push(w.checksum());
                if matches!(w.phase, RoundPhase::MatchOver { .. }) {
                    break;
                }
            }
            (w, sums)
        })
    };
    let (w, a) = run(1);
    let (_, b) = run(4);
    assert_eq!(a, b, "identical on 1 and 4 threads");
    let mut members = 0;
    for p in &w.players {
        let counts = w.cards.class_counts(&p.cards);
        let joined = counts.iter().filter(|&&n| n > 0).count();
        assert!(joined <= ss_sim::cards::MAX_CLASSES, "at most two classes");
        for (k, &n) in counts.iter().enumerate() {
            if n > 0 {
                members += 1;
                // Every class card held was legal when drafted: its entry is held too.
                let cl = ss_sim::cards::CardClass::ALL[k];
                assert!(p.cards.iter().any(|&c| w.cards.cards[c as usize].class == Some(cl) && w.cards.cards[c as usize].class_entry));
            }
        }
    }
    assert!(members > 0, "somebody joined a class");
}
