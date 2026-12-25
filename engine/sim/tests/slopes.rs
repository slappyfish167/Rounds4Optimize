//! Tilted blocks and open arenas: walking up and down slopes, glancing off steep faces,
//! bullets bouncing along the true normal, and edges that throw players back in.

use glam::Vec2;
use ss_sim::map::{Map, Rect, Tilted, builtin_maps, parse_map};
use ss_sim::player::{PLAYER_HALF, Player, PlayerInput, button};
use ss_sim::{SimConfig, World};

const G: f32 = 38.0;

/// Flat ground, a 30 degree ramp up to a platform, and a 70 degree wall on the right.
fn hill() -> Map {
    parse_map(
        r#"(name: "Hill", size: (40.0, 22.0), open: true,
        rects: [(2.0, 0.0, 34.0, 1.0), (17.0, 0.0, 22.0, 5.0)],
        tilted: [(13.64, 2.31, 8.2, 1.0, 30.0), (31.0, 3.0, 8.0, 1.0, 70.0)],
        spawns: [(5.0, 1.6), (20.0, 5.6)])"#,
    )
    .unwrap()
}

fn go(p: &mut Player, m: &Map, input: PlayerInput, ticks: usize, mut each: impl FnMut(&Player)) {
    for _ in 0..ticks {
        p.step(input, m, &[], G);
        each(p);
    }
}

fn dir(move_x: i8) -> PlayerInput {
    PlayerInput { move_x, ..Default::default() }
}

#[test]
fn walks_up_a_ramp_onto_the_platform_and_back_down() {
    let m = hill();
    let mut p = Player::new(0, Vec2::new(5.0, 1.5));
    go(&mut p, &m, dir(0), 30, |_| {});
    let mut airborne = 0;
    let mut slope = false;
    let mut t = 0;
    while p.pos.x < 19.0 && t < 400 {
        go(&mut p, &m, dir(1), 1, |q| {
            airborne += !q.grounded as u32;
            slope |= q.ground_n.y < 0.9;
        });
        t += 1;
    }
    assert!(t < 260, "stuck on the way up at {:?}", p.pos);
    assert!(slope, "never stood on the ramp");
    assert!((p.pos.y - (5.0 + PLAYER_HALF.y)).abs() < 0.05, "not on the platform: {:?}", p.pos);
    assert!(airborne <= 3, "lost the ground {airborne} times going up");
    // And down again without hopping.
    airborne = 0;
    t = 0;
    while p.pos.x > 7.0 && t < 400 {
        go(&mut p, &m, dir(-1), 1, |q| airborne += !q.grounded as u32);
        t += 1;
    }
    assert!(t < 260, "stuck on the way down at {:?}", p.pos);
    assert!(airborne <= 3, "lost the ground {airborne} times going down");
    assert!((p.pos.y - (1.0 + PLAYER_HALF.y)).abs() < 0.05, "not back on the floor: {:?}", p.pos);
}

#[test]
fn stands_still_on_a_gentle_slope_and_slides_off_a_steep_one() {
    let m = hill();
    let mut p = Player::new(0, Vec2::new(13.0, 5.0));
    go(&mut p, &m, dir(0), 120, |_| {});
    let at = p.pos;
    assert!(p.grounded && p.ground_n.y < 0.9);
    go(&mut p, &m, dir(0), 240, |_| {});
    assert!((p.pos - at).length() < 1e-3, "crept from {at:?} to {:?}", p.pos);
    // Jumping works from the slope.
    go(&mut p, &m, PlayerInput { buttons: button::JUMP, ..Default::default() }, 20, |_| {});
    assert!(p.pos.y > at.y + 1.5);

    let mut q = Player::new(0, Vec2::new(30.2, 6.0));
    go(&mut q, &m, dir(0), 240, |_| {});
    assert!(q.pos.y < 1.6, "stuck on the steep face at {:?}", q.pos);
}

#[test]
fn bodies_never_end_up_inside_tilted_blocks() {
    // Random button mashing on every built-in map with slopes.
    let mut rng = ss_core::rng::Pcg32::new(3, 5);
    for m in builtin_maps().iter().filter(|m| !m.tilted.is_empty()) {
        for s in 0..4 {
            let mut p = Player::new(0, m.spawns[s % m.declared_spawns]);
            let mut input = PlayerInput::default();
            for t in 0..2400 {
                if t % 25 == 0 {
                    input.move_x = (rng.next_u32() % 3) as i8 - 1;
                    input.buttons = if rng.next_f32() < 0.4 { button::JUMP } else { 0 };
                    if rng.next_f32() < 0.1 {
                        p.vel += Vec2::new(rng.signed() * 25.0, rng.signed() * 25.0);
                    }
                }
                p.step(input, m, &[], G);
                assert!(p.pos.is_finite());
                let deep = PLAYER_HALF.x - 0.12;
                assert!(!m.tilted.iter().any(|b| b.overlaps_circle(p.pos, deep)), "{}: {:?} inside a tilted block", m.name, p.pos);
                assert!(!m.rects.iter().any(|r| r.overlaps_aabb(p.pos, Vec2::splat(deep))), "{}: {:?} inside a flat block", m.name, p.pos);
                if p.pos.y < 0.5 || p.pos.x < 0.5 || p.pos.x > m.size.x - 0.5 {
                    p = Player::new(0, m.spawns[(t + s) % m.declared_spawns]);
                }
            }
        }
    }
}

#[test]
fn circles_bounce_off_the_true_normal() {
    let t = Tilted::new(Vec2::new(10.0, 10.0), Vec2::new(6.0, 1.0), 45.0);
    let m = Map::with_tilted("T", Vec2::new(20.0, 20.0), vec![Rect::new(0.0, 0.0, 20.0, 1.0)], vec![t], vec![Vec2::new(5.0, 2.0)]).unwrap();
    let mut p = Vec2::new(9.6, 10.45);
    let n = m.resolve_circle(&mut p, 0.2).expect("contact");
    assert!((n - Vec2::new(-0.70710677, 0.70710677)).length() < 1e-3, "{n:?}");
    // The grid and brute force agree everywhere.
    for k in 0..6400 {
        let q = Vec2::new((k % 80) as f32 * 0.25 + 0.03, (k / 80) as f32 * 0.25 + 0.03);
        let grid = m.resolve_circle(&mut q.clone(), 0.3).is_some();
        assert_eq!(grid, t.overlaps_circle(q, 0.3) || Rect::new(0.0, 0.0, 20.0, 1.0).overlaps_aabb(q, Vec2::splat(0.3)), "{q:?}");
    }
    assert!(m.blocks_segment(Vec2::new(8.0, 12.0), Vec2::new(12.0, 8.0)));
    assert!(!m.blocks_segment(Vec2::new(8.0, 9.0), Vec2::new(9.0, 12.0)) || t.hits_segment(Vec2::new(8.0, 9.0), Vec2::new(9.0, 12.0)));
}

#[test]
fn open_edges_hurt_and_throw_you_back() {
    let mut w = World::new(SimConfig { seed: 1, players: 2, map: hill(), ..Default::default() });
    let idle = [PlayerInput::default(); 2];
    // Into the void beside the floor.
    w.players[0].pos = Vec2::new(1.0, 3.0);
    let hp = w.players[0].hp;
    let mut top = 0.0f32;
    let mut hit = false;
    for _ in 0..120 {
        w.step(&idle);
        w.visuals.clear();
        if w.players[0].hp < hp {
            hit = true;
        }
        if hit {
            top = top.max(w.players[0].pos.y);
        }
    }
    assert!(hit, "falling out never hurt");
    assert!(top > 5.0, "not thrown back up: {top}");
    assert!(w.players[0].hp > hp - 60.0 && w.players[0].alive);
    // A held block takes the sting out, but the throw stays.
    let mut w = World::new(SimConfig { seed: 1, players: 2, map: hill(), ..Default::default() });
    w.players[0].pos = Vec2::new(1.2, 6.0);
    w.players[0].vel = Vec2::new(-14.0, 0.0);
    let block = [PlayerInput { buttons: button::BLOCK, ..Default::default() }, PlayerInput::default()];
    for _ in 0..12 {
        w.step(&block);
        w.visuals.clear();
    }
    assert_eq!(w.players[0].hp, hp);
    assert!(w.players[0].vel.x > 0.0, "not thrown back: {:?}", w.players[0].vel);
}

#[test]
fn crates_slide_down_ramps() {
    let src = r#"(name: "Chute", size: (30.0, 18.0), rects: [(0.0, 0.0, 30.0, 1.0)], tilted: [(12.0, 4.0, 10.0, 1.0, -35.0)],
        crates: [(9.0, 7.5, 1.0, 1.0)], spawns: [(3.0, 1.6), (27.0, 1.6)])"#;
    let mut w = World::new(SimConfig { seed: 1, players: 2, map: parse_map(src).unwrap(), ..Default::default() });
    for _ in 0..600 {
        w.step(&[PlayerInput::default(); 2]);
        w.visuals.clear();
    }
    let r = w.props[0].rect;
    assert!(r.min.x > 13.0 && r.min.y < 1.1, "crate didn't slide to the floor: {r:?}");
}
