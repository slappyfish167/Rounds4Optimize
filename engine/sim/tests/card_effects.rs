//! The SIM_VERSION 8 card primitives: piercing and growing bullets, body size,
//! regeneration, delayed damage, revives, area freeze, blink and cloak. Each is
//! checked in a real world step, plus rollback equivalence with all of them in play.

use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::cards::{CardPool, parse_cards};
use ss_sim::world::{REVIVE_HP, Snapshot, player_arch};
use ss_sim::{PlayerInput, SimConfig, World, button};

const IDLE: PlayerInput = PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 };
/// Aim straight left (half a turn).
const LEFT: u16 = 32768;

const TEST_CARDS: &str = r#"(cards: [
    (id: "t:pierce", name: "T Pierce", stats: [Add(Pierce, 1.0)]),
    (id: "t:grow", name: "T Grow", stats: [Add(BulletGrowth, 1.0)]),
    (id: "t:big", name: "T Big", stats: [Mul(PlayerSize, 1.5)]),
    (id: "t:regen", name: "T Regen", stats: [Add(Regen, 10.0)]),
    (id: "t:delay", name: "T Delay", stats: [Add(DelayedDamage, 0.5)]),
    (id: "t:revive", name: "T Revive", stats: [Add(Revives, 1.0)]),
    (id: "t:blink", name: "T Blink", triggers: [(on: Guard, actions: [Blink(distance: 5.0)])]),
    (id: "t:cloak", name: "T Cloak", triggers: [(on: Guard, actions: [Cloak(seconds: 2.0)])]),
    (id: "t:frost", name: "T Frost", triggers: [(on: Guard, actions: [FreezeArea(radius: 10.0, seconds: 1.0)])]),
    (id: "t:homing", name: "T Homing", stats: [Add(Homing, 30.0)]),
])"#;

fn pool() -> CardPool {
    let mut p = CardPool::builtin();
    p.extend(parse_cards(TEST_CARDS).expect("test cards parse")).unwrap();
    p
}

fn world(players: u8) -> World {
    let ruleset = ss_sim::Ruleset { wins_per_point: 1, ..Default::default() };
    let mut w = World::new(SimConfig { players, cards: pool(), ruleset, ..Default::default() });
    for (i, x) in [6.0, 14.0, 10.0].into_iter().enumerate().take(players as usize) {
        w.players[i].pos = Vec2::new(x, 1.45);
        w.players[i].prev = w.players[i].pos;
    }
    w
}

fn give(w: &mut World, i: usize, id: &str) {
    let c = w.cards.index_of(id).unwrap_or_else(|| panic!("no card {id}"));
    w.give_card(i, c);
}

fn shoot(w: &mut World, owner: usize, from: Vec2, vel: Vec2, dmg: f32) {
    let arch = player_arch(owner);
    let a = w.archetypes[arch as usize].clone();
    assert!(w.projectiles.spawn(&a, arch, owner as u8, 0, from, vel));
    let last = w.projectiles.len() - 1;
    w.projectiles.damage[last] = dmg;
}

fn steps(w: &mut World, inputs: &[PlayerInput], n: usize) {
    for _ in 0..n {
        w.step(inputs);
        w.visuals.clear();
    }
}

/// Hold block until the held guard starts (Guard triggers fire then).
fn guard(w: &mut World, n: usize) {
    let mut inputs = vec![IDLE; w.players.len()];
    inputs[0].buttons = button::BLOCK;
    steps(w, &inputs, n);
}

#[test]
fn piercing_bullet_hits_two_players_once_each() {
    let mut w = world(3);
    give(&mut w, 1, "t:pierce");
    let hp = w.players[0].max_hp;
    // Player 1 at x=14 shoots left through player 2 (x=10) and player 0 (x=6).
    shoot(&mut w, 1, Vec2::new(12.5, 1.5), Vec2::new(-60.0, 0.0), 20.0);
    steps(&mut w, &[IDLE; 3], 30);
    assert_eq!(w.players[2].hp, hp - 20.0, "first body: one hit, not one per overlapping tick");
    assert_eq!(w.players[0].hp, hp - 20.0, "the bullet went on to the second body");
    // Without the card the first body stops it.
    let mut w = world(3);
    shoot(&mut w, 1, Vec2::new(12.5, 1.5), Vec2::new(-60.0, 0.0), 20.0);
    steps(&mut w, &[IDLE; 3], 30);
    assert_eq!(w.players[2].hp, hp - 20.0);
    assert_eq!(w.players[0].hp, hp, "a normal bullet stops in the first body");
}

#[test]
fn growing_bullets_get_bigger_and_hit_harder() {
    let mut w = world(2);
    give(&mut w, 1, "t:grow");
    let base_r = w.archetypes[player_arch(1) as usize].radius;
    // Fly straight up in open air for half a second.
    shoot(&mut w, 1, Vec2::new(14.5, 10.5), Vec2::new(0.0, 15.0), 10.0);
    steps(&mut w, &[IDLE; 2], 60);
    let r = w.projectiles.radius[0];
    assert!((r / base_r - 1.5).abs() < 0.03, "radius x{} after 0.5 s at +100%/s", r / base_r);
    // A bullet that has flown ~0.4 s before it lands hits for ~1.4x.
    let mut w = world(2);
    give(&mut w, 1, "t:grow");
    let hp = w.players[0].hp;
    shoot(&mut w, 1, Vec2::new(13.0, 1.6), Vec2::new(-17.0, 0.0), 10.0);
    steps(&mut w, &[IDLE; 2], 90);
    let taken = hp - w.players[0].hp;
    assert!(taken > 12.5 && taken < 16.0, "grown hit dealt {taken}");
}

#[test]
fn body_size_scales_the_hitbox() {
    let run = |big: bool| {
        let mut w = world(2);
        if big {
            give(&mut w, 0, "t:big");
            assert_eq!(w.players[0].size, 1.5);
        }
        let hp = w.players[0].hp;
        // Passes 0.8 m above player 0's centre: misses a normal body, clips a big one.
        shoot(&mut w, 1, Vec2::new(10.0, 1.45 + 0.8), Vec2::new(-80.0, 0.0), 10.0);
        steps(&mut w, &[IDLE; 2], 20);
        hp - w.players[0].hp
    };
    assert_eq!(run(false), 0.0);
    assert_eq!(run(true), 10.0);
}

#[test]
fn regeneration_heals_over_time() {
    let mut w = world(2);
    give(&mut w, 0, "t:regen");
    w.players[0].hp = 50.0;
    steps(&mut w, &[IDLE; 2], 120);
    assert!((w.players[0].hp - 60.0).abs() < 0.05, "10 HP/s for 1 s: {}", w.players[0].hp);
    steps(&mut w, &[IDLE; 2], 120 * 10);
    assert_eq!(w.players[0].hp, w.players[0].max_hp, "never above Max HP");
}

#[test]
fn delayed_damage_lands_later_and_credits_the_shooter() {
    let mut w = world(2);
    give(&mut w, 0, "t:delay");
    let hp = w.players[0].hp;
    shoot(&mut w, 1, Vec2::new(8.0, 1.5), Vec2::new(-60.0, 0.0), 40.0);
    steps(&mut w, &[IDLE; 2], 5);
    let now = hp - w.players[0].hp;
    assert!((20.0..21.0).contains(&now), "half lands at once: {now}");
    assert!(w.players[0].pending_dmg > 18.0);
    steps(&mut w, &[IDLE; 2], 120 * 4);
    assert!((w.players[0].hp - (hp - 40.0)).abs() < 1e-3, "the rest lands later: {}", w.players[0].hp);
    assert_eq!(w.players[0].pending_dmg, 0.0);
    // Delayed damage can finish the job, credited to whoever dealt it.
    let mut w = world(2);
    give(&mut w, 0, "t:delay");
    w.players[0].hp = 30.0;
    shoot(&mut w, 1, Vec2::new(8.0, 1.5), Vec2::new(-60.0, 0.0), 50.0);
    steps(&mut w, &[IDLE; 2], 120 * 4);
    assert!(!w.players[0].alive, "dies from the delayed part");
    assert_eq!(w.career[1].kills, 1, "the shooter gets the kill");
}

#[test]
fn revive_once_then_die() {
    let mut w = world(2);
    give(&mut w, 0, "t:revive");
    assert_eq!(w.players[0].revives_left, 1);
    w.players[0].hp = 5.0;
    shoot(&mut w, 1, Vec2::new(8.0, 1.5), Vec2::new(-60.0, 0.0), 40.0);
    steps(&mut w, &[IDLE; 2], 5);
    let p = &w.players[0];
    assert!(p.alive, "revived");
    assert_eq!(p.revives_left, 0);
    assert!((p.hp - REVIVE_HP * p.max_hp).abs() < 1e-3);
    assert!(p.intangible > 0.0, "brief protection after reviving");
    // Protection over: the next lethal hit sticks.
    steps(&mut w, &[IDLE; 2], 200);
    w.players[0].hp = 5.0;
    let x = w.players[0].pos.x;
    shoot(&mut w, 1, Vec2::new(x + 2.0, 1.5), Vec2::new(-60.0, 0.0), 40.0);
    steps(&mut w, &[IDLE; 2], 5);
    assert!(!w.players[0].alive);
    // A new round gives the revive back.
    w.new_round();
    assert_eq!(w.players[0].revives_left, 1);
}

#[test]
fn blink_on_guard_teleports_toward_aim_but_never_into_walls() {
    let mut w = world(2);
    give(&mut w, 0, "t:blink");
    guard(&mut w, 40);
    assert!((w.players[0].pos.x - 11.0).abs() < 0.2, "5 m to the right: {:?}", w.players[0].pos);
    // Aimed into the arena wall from close by: stops short, inside the arena, not in the wall.
    let mut w = world(2);
    give(&mut w, 0, "t:blink");
    w.players[0].pos = Vec2::new(2.5, 1.45);
    w.players[0].prev = w.players[0].pos;
    let inputs = [PlayerInput { buttons: button::BLOCK, aim: LEFT, ..IDLE }, IDLE];
    steps(&mut w, &inputs, 40);
    let p = w.players[0].pos;
    assert!(p.x >= 1.0 + ss_sim::player::PLAYER_HALF.x - 1e-3, "left the arena: {p:?}");
    assert!(!w.map.aabb_hits(p, ss_sim::player::PLAYER_HALF), "ended in a wall: {p:?}");
}

#[test]
fn cloak_hides_from_homing_and_breaks_on_fire() {
    // Player 1 homes; a bullet flying up past a cloaked player 0 must not steer.
    let mut w = world(2);
    give(&mut w, 1, "t:homing");
    give(&mut w, 0, "t:cloak");
    guard(&mut w, 40);
    assert!(w.players[0].cloak > 0.0, "guard cloaked the holder");
    shoot(&mut w, 1, Vec2::new(10.0, 6.0), Vec2::new(0.0, 20.0), 10.0);
    steps(&mut w, &[IDLE; 2], 6);
    assert_eq!(w.projectiles.vel[0].x, 0.0, "no steering toward a cloaked player");
    // Firing breaks the cloak; then homing finds them again.
    steps(&mut w, &[PlayerInput { buttons: button::FIRE, ..IDLE }, IDLE], 1);
    assert_eq!(w.players[0].cloak, 0.0);
    steps(&mut w, &[IDLE; 2], 4);
    assert!(w.projectiles.vel.iter().any(|v| v.x < -1.0), "homing again once visible");
}

#[test]
fn freeze_area_locks_nearby_opponents() {
    let mut w = world(2);
    give(&mut w, 0, "t:frost");
    w.players[1].pos.x = 11.0;
    guard(&mut w, 40);
    assert!(w.players[1].freeze_timer > 0.0, "5 m away inside the (soft-capped) 10 m blast");
    assert_eq!(w.players[0].freeze_timer, 0.0, "not the holder");
    // Radius is soft-capped like explosions: 9 m away is out of reach.
    let mut w = world(2);
    give(&mut w, 0, "t:frost");
    w.players[1].pos.x = 15.0;
    guard(&mut w, 40);
    assert_eq!(w.players[1].freeze_timer, 0.0);
}

/// All the new effects in a bot match: saving, loading and re-simulating gives
/// the straight run's checksums.
#[test]
fn new_effects_survive_rollback() {
    let ids = ["t:pierce", "t:grow", "t:big", "t:regen", "t:delay", "t:revive", "t:blink", "t:cloak", "t:frost", "t:homing"];
    let setup = || {
        let mut w = World::new(SimConfig { seed: 77, players: 2, cards: pool(), ..Default::default() });
        for (k, id) in ids.iter().enumerate() {
            give(&mut w, k % 2, id);
            give(&mut w, (k + 1) % 2, id);
        }
        w
    };
    let mut bots = [Bot::new(5), Bot::new(6)];
    let mut w = setup();
    let mut inputs = Vec::new();
    let mut sums = Vec::new();
    for _ in 0..120 * 20 {
        let inp = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inp);
        w.visuals.clear();
        inputs.push(inp);
        sums.push(w.checksum());
    }
    // Replay with a rollback of 7 ticks every 50 ticks.
    let mut w = setup();
    let mut snap = Snapshot::new();
    let mut t = 0;
    while t < inputs.len() {
        if t % 50 == 0 && t + 7 < inputs.len() {
            w.save(&mut snap);
            for inp in &inputs[t..t + 7] {
                w.step(&[inp[1], inp[0]]); // mispredicted
            }
            w.load(&snap);
        }
        w.step(&inputs[t]);
        w.visuals.clear();
        assert_eq!(w.checksum(), sums[t], "tick {t}");
        t += 1;
    }
}
