//! The mod API 1.7 card primitives (SIM_VERSION 13): bounce damage and seeking bounces,
//! drilling, steered and floor-hugging bullets, crits, near-full-HP armor, chase speed,
//! pulses, standing still, last bullet, pulls, silence, area slows, drains, temporary HP,
//! free blocks, HP costs, following / harmful / healing fields and granted cards.

use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::cards::{CardPool, parse_cards};
use ss_sim::projectile::FieldKind;
use ss_sim::world::{RoundPhase, Snapshot, player_arch};
use ss_sim::{PlayerInput, SimConfig, World, button};

const IDLE: PlayerInput = PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 };

const TEST_CARDS: &str = r#"(cards: [
    (id: "t:bounce_dmg", name: "A", stats: [Add(Bounces, 4.0), Add(BounceDamage, 0.5)]),
    (id: "t:seek", name: "B", stats: [Add(Bounces, 4.0), Add(BounceSeek, 1.0)]),
    (id: "t:drill", name: "C", stats: [Add(Drill, 7.0), Mul(BulletGravity, 0.0)]),
    (id: "t:steer", name: "D", stats: [Add(Steer, 8.0), Mul(BulletGravity, 0.0)]),
    (id: "t:skim", name: "E", stats: [Add(Skim, 1.0)]),
    (id: "t:crit", name: "F", stats: [Add(CritChance, 1.0)]),
    (id: "t:armor", name: "G", stats: [Add(HealthyArmor, 0.5)]),
    (id: "t:chase", name: "H", stats: [Add(ChaseSpeed, 0.5)]),
    (id: "t:pulse", name: "I", triggers: [(on: Pulse, every: 2, phase: 1, actions: [Heal(flat: 10.0)])]),
    (id: "t:still", name: "J", triggers: [(on: Still, actions: [Heal(flat: 10.0)])]),
    (id: "t:empty", name: "K", triggers: [(on: Empty, actions: [Shield(amount: 40.0, seconds: 2.0)])]),
    (id: "t:pull", name: "L", triggers: [(on: Guard, actions: [Pull(radius: 9.0, speed: 12.0)])]),
    (id: "t:silence", name: "M", triggers: [(on: Guard, actions: [Silence(radius: 6.0, seconds: 1.0)])]),
    (id: "t:slow", name: "N", triggers: [(on: Guard, actions: [SlowArea(radius: 6.0, amount: 0.5, seconds: 1.0)])]),
    (id: "t:drain", name: "O", triggers: [(on: Guard, actions: [Drain(radius: 6.0, damage: 10.0, max_hp_frac: 0.1, heal: 0.5)])]),
    (id: "t:echo", name: "P", triggers: [(on: Guard, actions: [AutoBlock(delay: 1.0, seconds: 0.5), HurtSelf(hp: 5.0)])]),
    (id: "t:harm", name: "Q", triggers: [(on: Guard, actions: [Field(field: Harm, radius: 3.0, seconds: 2.0, strength: 20.0, follow: true)])]),
    (id: "t:mend", name: "R", triggers: [(on: Guard, actions: [Field(field: Mend, radius: 3.0, seconds: 2.0, strength: 20.0)])]),
    (id: "t:egg", name: "S", grants: 2),
])"#;

fn pool() -> CardPool {
    let mut p = CardPool::builtin();
    p.extend(parse_cards(TEST_CARDS).expect("test cards parse")).unwrap();
    p
}

/// Player 0 at x = 6, player 1 at x = 6 + `gap`, both on the floor of Foundry.
fn world(gap: f32, cards: &[&str]) -> World {
    let ruleset = ss_sim::Ruleset { wins_per_point: 1, ..Default::default() };
    let mut w = World::new(SimConfig { players: 2, cards: pool(), ruleset, ..Default::default() });
    for (i, x) in [6.0, 6.0 + gap].into_iter().enumerate() {
        w.players[i].pos = Vec2::new(x, 1.45);
        w.players[i].prev = w.players[i].pos;
    }
    for id in cards {
        let c = w.cards.index_of(id).unwrap_or_else(|| panic!("no card {id}"));
        w.give_card(0, c);
    }
    w
}

fn shoot(w: &mut World, owner: usize, from: Vec2, vel: Vec2, dmg: f32) {
    let arch = player_arch(owner);
    let a = w.archetypes[arch as usize].clone();
    assert!(w.projectiles.spawn(&a, arch, owner as u8, 0, from, vel));
    let last = w.projectiles.len() - 1;
    w.projectiles.damage[last] = dmg;
}

fn steps(w: &mut World, input: PlayerInput, n: usize) {
    for _ in 0..n {
        w.step(&[input, IDLE]);
        w.visuals.clear();
    }
}

/// Tap-hold the block key until the held guard (and its triggers) starts.
fn guard(w: &mut World) {
    steps(w, PlayerInput { buttons: button::BLOCK, ..IDLE }, 26);
}

#[test]
fn bounces_add_damage_up_to_the_cap() {
    let mut w = world(30.0, &["t:bounce_dmg"]);
    shoot(&mut w, 0, Vec2::new(14.0, 2.0), Vec2::new(0.0, -20.0), 10.0);
    steps(&mut w, IDLE, 10);
    assert_eq!(w.projectiles.damage[0], 15.0, "+50% after one bounce");
}

#[test]
fn seeking_bounces_turn_at_a_visible_opponent() {
    let mut w = world(10.0, &["t:seek"]);
    shoot(&mut w, 0, Vec2::new(8.0, 1.5), Vec2::new(0.0, -20.0), 10.0);
    steps(&mut w, IDLE, 4);
    let v = w.projectiles.vel[0];
    assert!(v.x > 15.0, "heads for player 1: {v:?}");
}

#[test]
fn drills_through_a_platform_but_not_forever() {
    // Foundry's low platform spans x 5..12, y 5..5.6.
    let mut w = world(30.0, &["t:drill"]);
    shoot(&mut w, 0, Vec2::new(8.0, 4.0), Vec2::new(0.0, 24.0), 10.0);
    steps(&mut w, IDLE, 15);
    assert!(w.projectiles.pos[0].y > 5.8, "came out on top: {:?}", w.projectiles.pos[0]);
    // Along the 7 m of platform it runs out before its normal range is up.
    let mut w = world(30.0, &["t:drill"]);
    shoot(&mut w, 0, Vec2::new(5.5, 5.3), Vec2::new(24.0, 0.0), 10.0);
    steps(&mut w, IDLE, 60);
    assert!(w.projectiles.is_empty(), "7 m of wall uses up the bullet");
}

#[test]
fn steered_bullets_follow_the_aim_at_the_same_speed() {
    let mut w = world(30.0, &["t:steer"]);
    shoot(&mut w, 0, Vec2::new(20.0, 10.0), Vec2::new(0.0, 20.0), 10.0);
    steps(&mut w, IDLE, 40); // aim 0 = right
    let v = w.projectiles.vel[0];
    assert!(v.x > 15.0 && (v.length() - 20.0).abs() < 0.1, "{v:?}");
}

#[test]
fn skimming_bullets_slide_along_the_floor() {
    let mut w = world(33.0, &["t:skim"]);
    shoot(&mut w, 0, Vec2::new(8.0, 1.6), Vec2::new(12.0, -6.0), 10.0);
    steps(&mut w, IDLE, 60);
    let (p, v) = (w.projectiles.pos[0], w.projectiles.vel[0]);
    assert!(p.x > 13.0 && p.y < 1.3 && v.x > 11.9, "still sliding: {p:?} {v:?}");
    assert_eq!(w.projectiles.bounces[0], 1, "no bounce used");
}

#[test]
fn crits_double_the_shot() {
    let mut w = world(30.0, &["t:crit"]);
    steps(&mut w, PlayerInput { buttons: button::FIRE, ..IDLE }, 1);
    let base = w.archetypes[player_arch(0) as usize].damage;
    assert_eq!(w.projectiles.damage[0], base * 2.0);
}

#[test]
fn armor_only_near_full_hp() {
    let mut w = world(30.0, &["t:armor"]);
    shoot(&mut w, 1, Vec2::new(8.0, 1.5), Vec2::new(-60.0, 0.0), 20.0);
    steps(&mut w, IDLE, 5);
    assert_eq!(w.players[0].hp, 90.0, "halved at full HP");
    w.players[0].hp = 80.0;
    let x = w.players[0].pos.x;
    let from = Vec2::new(x + 2.0, w.players[0].pos.y);
    shoot(&mut w, 1, from, Vec2::new(-60.0, 0.0), 20.0);
    steps(&mut w, IDLE, 5);
    assert_eq!(w.players[0].hp, 60.0, "no armor below 90%");
}

#[test]
fn chase_speeds_up_only_toward_the_opponent() {
    let speed = |move_x: i8| {
        let mut w = world(14.0, &["t:chase"]);
        w.players[0].pos.x = 13.0;
        steps(&mut w, PlayerInput { move_x, ..IDLE }, 40);
        w.players[0].vel.x.abs()
    };
    let (toward, away) = (speed(1), speed(-1));
    assert!((toward / away - 1.5).abs() < 0.02, "{toward} vs {away}");
}

#[test]
fn pulses_keep_their_beat() {
    let mut w = world(30.0, &["t:pulse"]);
    w.players[0].hp = 50.0;
    // every 2 s, phase 1: at seconds 1, 3 and 5.
    steps(&mut w, IDLE, 120 * 5 + 5);
    assert_eq!(w.players[0].hp, 80.0);
}

#[test]
fn standing_still_pays_after_two_seconds() {
    let mut w = world(30.0, &["t:still"]);
    w.players[0].hp = 50.0;
    steps(&mut w, IDLE, 230);
    assert_eq!(w.players[0].hp, 50.0, "not yet");
    steps(&mut w, IDLE, 20);
    assert_eq!(w.players[0].hp, 60.0);
    steps(&mut w, PlayerInput { move_x: 1, ..IDLE }, 130);
    assert_eq!(w.players[0].hp, 60.0, "moving resets it");
}

#[test]
fn last_bullet_grants_temporary_hp_that_soaks_and_expires() {
    let mut w = world(30.0, &["t:empty"]);
    w.players[0].ammo = 1;
    steps(&mut w, PlayerInput { buttons: button::FIRE, ..IDLE }, 1);
    assert_eq!(w.players[0].temp_hp, 40.0);
    w.projectiles.clear();
    let from = w.players[0].pos + Vec2::new(2.0, 0.0);
    shoot(&mut w, 1, from, Vec2::new(-60.0, 0.0), 30.0);
    steps(&mut w, IDLE, 5);
    assert_eq!((w.players[0].hp, w.players[0].temp_hp), (100.0, 10.0));
    steps(&mut w, IDLE, 120 * 2);
    assert_eq!(w.players[0].temp_hp, 0.0, "runs out");
}

#[test]
fn guard_area_effects_reach_the_opponent() {
    let mut w = world(5.0, &["t:pull"]);
    guard(&mut w);
    assert!(w.players[1].vel.x < -5.0 || w.players[1].pos.x < 10.9, "pulled left: {:?}", w.players[1].vel);

    let mut w = world(4.0, &["t:slow"]);
    guard(&mut w);
    assert_eq!(w.players[1].slow, 0.5);

    let mut w = world(4.0, &["t:drain"]);
    w.players[0].hp = 50.0;
    guard(&mut w);
    assert_eq!(w.players[1].hp, 80.0, "10 + 10% of 100");
    assert_eq!(w.players[0].hp, 60.0, "half of it back");
}

#[test]
fn silence_stops_blocks_then_wears_off() {
    let mut w = world(4.0, &["t:silence"]);
    guard(&mut w);
    assert!(w.players[1].silence > 0.0);
    let block = PlayerInput { buttons: button::BLOCK, ..IDLE };
    for _ in 0..60 {
        w.step(&[IDLE, block]);
        assert!(!w.players[1].blocking());
    }
    for _ in 0..90 {
        w.step(&[IDLE, block]);
    }
    assert!(w.players[1].silence == 0.0 && w.players[1].blocking(), "can block again");
}

#[test]
fn echo_blocks_once_more_and_costs_hp_but_never_kills() {
    let mut w = world(30.0, &["t:echo"]);
    guard(&mut w);
    assert_eq!(w.players[0].hp, 95.0);
    steps(&mut w, IDLE, 125);
    let p = &w.players[0];
    assert!(p.auto_block > 0.0 && p.blocking() && !p.guarding, "free block is up");
    assert_eq!(p.hp, 90.0, "guard triggers fired again");
    let from = w.players[0].pos + Vec2::new(1.5, 0.0);
    shoot(&mut w, 1, from, Vec2::new(-60.0, 0.0), 30.0);
    steps(&mut w, IDLE, 4);
    assert_eq!(w.players[0].hp, 90.0, "blocked");
    steps(&mut w, IDLE, 120 * 4);
    assert_eq!(w.players[0].hp, 90.0, "an echo doesn't echo");
    w.players[0].hp = 3.0;
    w.players[0].block_cooldown = 0.0;
    guard(&mut w);
    assert_eq!(w.players[0].hp, 1.0);
}

#[test]
fn harmful_and_healing_fields() {
    let mut w = world(2.5, &["t:harm"]);
    guard(&mut w);
    assert_eq!(w.fields[0].kind, FieldKind::Harm);
    let hp = w.players[1].hp;
    w.players[0].pos = Vec2::new(9.0, 1.45);
    steps(&mut w, IDLE, 60);
    assert!((w.fields[0].pos - w.players[0].pos).length() < 0.1, "follows its holder");
    assert!((hp - w.players[1].hp - 10.0).abs() < 0.2, "20 dps for 0.5 s: {}", hp - w.players[1].hp);
    assert_eq!(w.players[0].hp, 100.0, "never the holder");

    let mut w = world(2.0, &["t:mend"]);
    (w.players[0].hp, w.players[1].hp) = (50.0, 50.0);
    guard(&mut w);
    steps(&mut w, IDLE, 60);
    assert!(w.players[0].hp > 59.0, "{}", w.players[0].hp);
    assert_eq!(w.players[1].hp, 50.0, "not opponents");
}

#[test]
fn drafting_a_granting_card_hands_out_random_cards() {
    let mut w = world(30.0, &[]);
    let egg = w.cards.index_of("t:egg").unwrap();
    w.players[1].hp = 1.0;
    let from = w.players[1].pos + Vec2::new(-2.0, 0.0);
    shoot(&mut w, 0, from, Vec2::new(60.0, 0.0), 50.0);
    let mut fire = false;
    for _ in 0..120 * 20 {
        if let RoundPhase::Picking(ps) = &mut w.phase {
            ps.offers.fill(egg);
        }
        fire = !fire;
        let b = if fire { button::FIRE } else { 0 };
        w.step(&[IDLE, PlayerInput { buttons: b, ..IDLE }]);
        if !w.players[1].cards.is_empty() {
            break;
        }
    }
    assert_eq!(w.players[1].cards.len(), 3, "the card and two more");
    assert_eq!(w.players[1].cards.iter().filter(|&&c| c == egg).count(), 1);
}

#[test]
fn bad_trigger_timing_is_rejected() {
    for bad in ["on: Pulse, every: 0,", "on: Pulse, every: 3, phase: 3,", "on: Hit, every: 2,"] {
        let src = format!(r#"(cards: [(id: "x:y", name: "Y", triggers: [({bad} actions: [Heal(flat: 1.0)])])])"#);
        assert!(parse_cards(&src).is_err(), "{bad}");
    }
    assert!(parse_cards(r#"(cards: [(id: "x:y", name: "Y", grants: 9)])"#).is_err());
}

/// Everything at once in a bot match: mispredict, load, re-simulate, same checksums.
#[test]
fn effects_survive_rollback() {
    let setup = || {
        let mut w = World::new(SimConfig { seed: 91, cards: pool(), ..Default::default() });
        for c in parse_cards(TEST_CARDS).unwrap() {
            let k = w.cards.index_of(&c.id).unwrap();
            w.give_card(0, k);
            w.give_card(1, k);
        }
        w
    };
    let mut bots = [Bot::new(5), Bot::new(6)];
    let mut w = setup();
    let (mut inputs, mut sums) = (Vec::new(), Vec::new());
    for _ in 0..120 * 20 {
        let inp = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inp);
        w.visuals.clear();
        inputs.push(inp);
        sums.push(w.checksum());
    }
    let mut w = setup();
    let mut snap = Snapshot::new();
    for t in 0..inputs.len() {
        if t % 50 == 0 && t + 7 < inputs.len() {
            w.save(&mut snap);
            for inp in &inputs[t..t + 7] {
                w.step(&[inp[1], inp[0]]);
            }
            w.load(&snap);
        }
        w.step(&inputs[t]);
        w.visuals.clear();
        assert_eq!(w.checksum(), sums[t], "tick {t}");
    }
}
