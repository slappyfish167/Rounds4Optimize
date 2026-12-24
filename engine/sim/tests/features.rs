//! Behaviour tests for cards, abilities, parry/block, laws and match flow.

use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::cards::CardKind;
use ss_sim::laws::Law;
use ss_sim::player::PARRY_CD_SUCCESS;
use ss_sim::world::{ARCH_TURRET, RoundPhase, player_arch};
use ss_sim::{PlayerInput, SimConfig, World, button};

const IDLE: PlayerInput = PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 };

fn press(b: u8) -> PlayerInput {
    PlayerInput { buttons: b, ..IDLE }
}

fn world() -> World {
    // Every fight scores (ROUNDS-style points have their own tests in `scoring.rs`).
    let ruleset = ss_sim::Ruleset { wins_per_point: 1, ..Default::default() };
    let mut w = World::new(SimConfig { ruleset, ..Default::default() });
    w.players[0].pos = Vec2::new(6.0, 1.45);
    w.players[1].pos = Vec2::new(14.0, 1.45);
    w.players[0].prev = w.players[0].pos;
    w.players[1].prev = w.players[1].pos;
    w
}

fn card(w: &World, id: &str) -> u16 {
    w.cards.index_of(id).unwrap_or_else(|| panic!("no card {id}"))
}

/// Fire a bullet owned by `owner` from `from` with velocity `vel` and damage `dmg`.
fn shoot(w: &mut World, owner: usize, from: Vec2, vel: Vec2, dmg: f32) {
    let arch = player_arch(owner);
    let a = w.archetypes[arch as usize].clone();
    assert!(w.projectiles.spawn(&a, arch, owner as u8, 0, from, vel));
    let last = w.projectiles.len() - 1;
    w.projectiles.damage[last] = dmg;
}

fn steps(w: &mut World, inputs: [PlayerInput; 2], n: usize) {
    for _ in 0..n {
        w.step(&inputs);
        w.visuals.clear();
    }
}

#[test]
fn tap_parry_reflects_bullet_back_at_shooter() {
    let mut w = world();
    shoot(&mut w, 1, Vec2::new(11.0, 1.45), Vec2::new(-42.0, 0.0), 30.0);
    w.step(&[press(button::BLOCK), IDLE]);
    let mut parried = false;
    for _ in 0..20 {
        w.step(&[IDLE, IDLE]);
        parried |= w.stats.parries > 0;
    }
    assert!(parried, "bullet should be parried");
    assert_eq!(w.players[0].hp, w.players[0].max_hp, "parrier takes no damage");
    let reflected =
        (0..w.projectiles.len()).any(|i| ss_sim::projectile::meta_owner(w.projectiles.meta[i]) == 0 && w.projectiles.vel[i].x > 0.0);
    let p1_hit = w.players[1].hp < w.players[1].max_hp;
    assert!(reflected || p1_hit, "reflected bullet flies back at (or already hit) the shooter");
    assert!(w.players[0].block_cooldown <= PARRY_CD_SUCCESS + 1e-3, "success cooldown, not whiff: {}", w.players[0].block_cooldown);
}

#[test]
fn held_block_absorbs_bullets() {
    let mut w = world();
    steps(&mut w, [press(button::BLOCK), IDLE], 40);
    assert!(w.players[0].guarding);
    shoot(&mut w, 1, Vec2::new(9.0, 1.45), Vec2::new(-42.0, 0.0), 30.0);
    let mut blocks = 0;
    for _ in 0..15 {
        w.step(&[press(button::BLOCK), IDLE]);
        blocks += w.stats.blocks;
    }
    assert!(blocks > 0);
    assert_eq!(w.players[0].hp, w.players[0].max_hp);
}

#[test]
fn thick_skin_caps_a_single_hit() {
    let mut w = world();
    let c = card(&w, "core:thick_skin");
    w.give_card(0, c);
    w.players[0].hp = w.players[0].max_hp;
    shoot(&mut w, 1, Vec2::new(9.0, 1.45), Vec2::new(-42.0, 0.0), 10_000.0);
    steps(&mut w, [IDLE, IDLE], 15);
    let p = &w.players[0];
    assert!(p.alive, "a capped hit cannot one-shot");
    assert!((p.max_hp - p.hp - 0.35 * p.max_hp).abs() < 0.5, "took {} of {}", p.max_hp - p.hp, p.max_hp);
}

#[test]
fn phase_anchor_rewinds_a_lethal_hit_once() {
    let mut w = world();
    let c = card(&w, "ability:phase_anchor");
    w.give_card(0, c);
    assert_eq!(w.players[0].ability_charges, 1);
    w.step(&[press(button::ABILITY), IDLE]);
    let anchor = w.players[0].anchor.expect("anchor placed");
    w.players[0].pos = Vec2::new(10.0, 1.45);
    shoot(&mut w, 1, Vec2::new(13.0, 1.45), Vec2::new(-42.0, 0.0), 10_000.0);
    steps(&mut w, [IDLE, IDLE], 15);
    let p = &w.players[0];
    assert!(p.alive, "anchor saves the player");
    assert!((p.hp - 0.4 * p.max_hp).abs() < 1e-3);
    assert!(p.pos.distance(anchor) < 1.0, "rewound to the anchor");
    assert!(p.anchor_used);
}

#[test]
fn holo_decoy_absorbs_a_shot() {
    let mut w = world();
    let c = card(&w, "ability:holo_decoy");
    w.give_card(0, c);
    w.step(&[press(button::ABILITY), IDLE]);
    assert_eq!(w.deployables.len(), 1);
    let decoy = w.deployables[0].pos;
    w.players[0].pos = Vec2::new(3.0, 1.45); // step away from the decoy
    shoot(&mut w, 1, decoy + Vec2::new(4.0, 0.0), Vec2::new(-42.0, 0.0), 30.0);
    steps(&mut w, [IDLE, IDLE], 20);
    assert!(w.deployables.is_empty(), "decoy shattered");
    assert_eq!(w.players[0].hp, w.players[0].max_hp);
}

#[test]
fn mini_turret_harasses_the_enemy() {
    let mut w = world();
    let c = card(&w, "ability:mini_turret");
    w.give_card(0, c);
    w.step(&[press(button::ABILITY), IDLE]);
    let mut turret_shots = 0;
    for _ in 0..120 {
        w.step(&[IDLE, IDLE]);
        turret_shots += (0..w.projectiles.len()).filter(|&i| ss_sim::projectile::meta_arch(w.projectiles.meta[i]) == ARCH_TURRET).count();
    }
    assert!(turret_shots > 0);
    steps(&mut w, [IDLE, IDLE], 600);
    assert!(w.deployables.is_empty(), "turret expires after its lifetime");
}

#[test]
fn nullify_dome_erases_enemy_bullets() {
    let mut w = world();
    let c = card(&w, "ability:nullify_pulse");
    w.give_card(0, c);
    w.step(&[press(button::ABILITY), IDLE]);
    let p0 = w.players[0].pos;
    shoot(&mut w, 1, p0 + Vec2::new(1.5, 2.0), Vec2::new(0.0, 1.0), 30.0);
    shoot(&mut w, 0, p0 + Vec2::new(-1.5, 2.0), Vec2::new(0.0, 1.0), 30.0);
    w.step(&[IDLE, IDLE]);
    assert_eq!(w.projectiles.len(), 1, "enemy bullet erased, own bullet kept");
    assert_eq!(ss_sim::projectile::meta_owner(w.projectiles.meta[0]), 0);
}

#[test]
fn phase_dash_is_intangible_to_bullets() {
    let mut w = world();
    let c = card(&w, "ability:phase_dash");
    w.give_card(0, c);
    let dash = PlayerInput { move_x: 1, buttons: button::ABILITY, ..IDLE };
    shoot(&mut w, 1, Vec2::new(8.0, 1.45), Vec2::new(-40.0, 0.0), 50.0);
    w.step(&[dash, IDLE]);
    steps(&mut w, [IDLE, IDLE], 10);
    assert_eq!(w.players[0].hp, w.players[0].max_hp, "dash passes through the shot");
}

#[test]
fn trigger_chains_stop_at_the_depth_limit() {
    let mut w = world();
    let c = card(&w, "core:split_decision");
    for _ in 0..12 {
        w.give_card(0, c);
    }
    let fire_down = PlayerInput { buttons: button::FIRE, aim: 49152, ..IDLE }; // straight down
    let mut capped = 0;
    let mut worst = 0;
    for t in 0..600 {
        // Guns are semi-auto: tap the trigger.
        w.step(&[if t % 2 == 0 { fire_down } else { IDLE }, IDLE]);
        w.visuals.clear();
        capped += w.stats.depth_capped;
        worst = worst.max(w.projectiles.len());
    }
    assert!(capped > 0, "depth limit must engage");
    assert!(worst <= w.projectiles.capacity());
}

#[test]
fn equalizer_disables_the_leaders_best_card() {
    let mut w = world();
    let eq = card(&w, "counter:equalizer");
    let rare = card(&w, "core:overclock");
    w.give_card(0, eq);
    w.give_card(1, rare);
    w.players[1].score = 3;
    w.new_round();
    w.step(&[IDLE, IDLE]); // Round Start triggers run on the first tick
    assert!(w.disabled[1].is_some(), "leader's card disabled");
    assert_ne!(w.loadouts[1].gun.fire_interval, w.players[1].gun.fire_interval * 0.0);
    steps(&mut w, [IDLE, IDLE], 6 * 120 + 5);
    assert!(w.disabled[1].is_none(), "comes back after 6s");
}

#[test]
fn laws_change_the_rules() {
    let mut w = world();
    w.law = Some(Law::GlassWorld);
    w.new_round();
    assert_eq!(w.players[0].max_hp, 50.0);

    let mut w = world();
    w.law = Some(Law::ClosingRing);
    w.new_round();
    w.round_ticks = 120 * 45; // ring fully closed
    w.players[0].pos = Vec2::new(3.0, 1.45);
    w.players[0].prev = w.players[0].pos;
    steps(&mut w, [IDLE, IDLE], 30);
    assert!(w.players[0].hp < w.players[0].max_hp, "outside the ring hurts");

    let mut w = world();
    w.law = Some(Law::VolatileMap);
    w.new_round();
    assert!(w.props.len() >= 4, "props spawned: {}", w.props.len());
    assert!(w.props.iter().any(|p| p.barrel));
}

fn run_match(seed: u64, max_ticks: u32) -> (World, Vec<u64>) {
    let mut w = World::new(SimConfig { seed, ..Default::default() });
    let mut bots = [Bot::new(seed ^ 1), Bot::new(seed ^ 2)];
    let mut sums = Vec::new();
    let mut gated_ok = true;
    let mut seen_law = false;
    for _ in 0..max_ticks {
        if let RoundPhase::Picking(ps) = w.phase
            && ps.ticks == 1
        {
            let ability = w.loadouts[ps.picker as usize].ability;
            for &o in &ps.offers[..ps.n_offers as usize] {
                gated_ok &= w.cards.eligible(o, ability, &w.players[ps.picker as usize].cards);
            }
        }
        seen_law |= w.law.is_some();
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        sums.push(w.checksum());
        if matches!(w.phase, RoundPhase::MatchOver { .. }) {
            break;
        }
    }
    assert!(gated_ok, "an ineligible card was offered");
    assert!(seen_law, "a law was voted in at some point");
    (w, sums)
}

#[test]
fn bots_play_a_full_match_deterministically() {
    let pool = |t: usize| rayon::ThreadPoolBuilder::new().num_threads(t).build().unwrap();
    let (a, sa) = pool(1).install(|| run_match(77, 120 * 60 * 12));
    let (_, sb) = pool(4).install(|| run_match(77, 120 * 60 * 12));
    assert!(matches!(a.phase, RoundPhase::MatchOver { .. }), "match finished (round {})", a.round);
    assert!(a.players.iter().any(|p| p.score >= a.ruleset.rounds_to_win as u32));
    assert!(a.players.iter().any(|p| !p.cards.is_empty()), "cards were drafted");
    assert_eq!(sa, sb, "full-feature match is deterministic across thread counts");
}

#[test]
fn draft_gating_and_underdog_offers() {
    let mut w = world();
    // P0 leads 4-0 after this round; P1 is the underdog and sees 4 cards.
    w.players[0].score = 3;
    w.players[1].alive = false;
    let mut pick = None;
    for _ in 0..400 {
        w.step(&[IDLE, IDLE]);
        if let RoundPhase::Picking(ps) = w.phase {
            pick = Some(ps);
            break;
        }
    }
    let ps = pick.expect("pick phase");
    assert_eq!(ps.picker, 1);
    assert_eq!(ps.n_offers, 4, "underdog sees 4 cards");
    for &o in &ps.offers[..4] {
        let k = w.cards.cards[o as usize].kind;
        assert!(!matches!(k, CardKind::AbilityModifier(_)), "no ability modifiers before an ability");
    }
}

#[test]
fn vote_ties_go_to_the_trailing_player() {
    let mut w = world();
    w.round = 2; // votes happen after even rounds
    w.players[0].score = 1;
    w.players[1].alive = false; // P0 wins: 2-0, P1 trails
    let mut ticks = 0;
    while !matches!(w.phase, RoundPhase::Picking(_)) && ticks < 400 {
        w.step(&[IDLE, IDLE]);
        ticks += 1;
    }
    // P1 picks the first card.
    steps(&mut w, [IDLE, IDLE], 50);
    w.step(&[IDLE, press(button::FIRE)]);
    steps(&mut w, [IDLE, IDLE], 80);
    let RoundPhase::Voting(_) = w.phase else { panic!("expected a vote, got {:?}", w.phase) };
    steps(&mut w, [IDLE, IDLE], 50);
    // P0 votes option 0; P1 moves to option 1 and votes: 1-1 tie.
    w.step(&[press(button::FIRE), PlayerInput { move_x: 1, ..IDLE }]);
    w.step(&[IDLE, IDLE]);
    w.step(&[IDLE, press(button::FIRE)]);
    let RoundPhase::Voting(vs) = w.phase else { panic!("still voting") };
    assert_eq!(vs.result, Some(1), "trailing player's choice wins the tie");
    assert_eq!(w.law, Some(Law::ALL[vs.options[1] as usize]));
}

#[test]
fn sandbox_invincible_player_survives_lethal_hits() {
    let volley = |w: &mut World| {
        for _ in 0..5 {
            shoot(w, 1, Vec2::new(8.0, 1.45), Vec2::new(-42.0, 0.0), 500.0);
            steps(w, [IDLE, IDLE], 20);
        }
    };
    // Control: the same volley kills a normal player.
    let mut normal = world();
    volley(&mut normal);
    assert!(!normal.players[0].alive, "the volley is lethal");
    let mut w = world();
    w.invincible = 1 << 0;
    volley(&mut w);
    assert!(w.players[0].alive, "invincible player must not die");
    assert_eq!(w.players[0].hp, w.players[0].max_hp);
    assert_eq!(w.phase, RoundPhase::Fighting);
    // The bit is per player: player 1 still takes damage.
    shoot(&mut w, 0, Vec2::new(12.0, 1.45), Vec2::new(42.0, 0.0), 10.0);
    steps(&mut w, [IDLE, IDLE], 20);
    assert!(w.players[1].hp < w.players[1].max_hp);
}

#[test]
fn sandbox_take_and_clear_cards_recompile() {
    let mut w = world();
    let skin = card(&w, "core:thick_skin");
    let rubber = card(&w, "core:rubber_rounds");
    let base = w.loadouts[0].clone();
    w.give_card(0, skin);
    w.give_card(0, rubber);
    w.give_card(0, skin);
    assert_eq!(w.players[0].cards, vec![skin, rubber, skin]);
    assert!(w.take_card(0, skin));
    assert_eq!(w.players[0].cards, vec![skin, rubber], "the newest copy goes first");
    assert!(!w.take_card(0, card(&w, "core:overclock")), "not held");
    assert!(!w.take_card(7, skin), "no such player");
    w.clear_cards(0);
    assert!(w.players[0].cards.is_empty());
    assert_eq!(w.loadouts[0].damage_cap, base.damage_cap, "loadout back to base");
    steps(&mut w, [IDLE, IDLE], 10);
}
