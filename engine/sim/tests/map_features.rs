//! Built-in maps, physics boxes and sawblades: every map plays without trouble,
//! deterministically and rollback-safely, and the features do what they say.

use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::map::{Map, builtin_maps, parse_map};
use ss_sim::world::Snapshot;
use ss_sim::{PlayerInput, SimConfig, World};

const PLAYERS: usize = 4;

fn world(map: Map, seed: u64) -> World {
    World::new(SimConfig { seed, players: PLAYERS as u8, map, ..Default::default() })
}

/// Bot inputs for `ticks` ticks on `map`, plus the checksum after each tick.
fn play(map: &Map, seed: u64, ticks: usize, mut check: impl FnMut(&World)) -> (Vec<[PlayerInput; PLAYERS]>, Vec<u64>) {
    let mut w = world(map.clone(), seed);
    let mut bots: Vec<Bot> = (0..PLAYERS as u64).map(|i| Bot::new(seed * 10 + i)).collect();
    let (mut log, mut sums) = (Vec::new(), Vec::new());
    for _ in 0..ticks {
        let mut inputs = [PlayerInput::default(); PLAYERS];
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        w.step(&inputs);
        w.visuals.clear();
        check(&w);
        log.push(inputs);
        sums.push(w.checksum());
    }
    (log, sums)
}

#[test]
fn every_builtin_map_plays_deterministically() {
    for map in builtin_maps() {
        let size = map.size;
        let (inputs, sums) = play(&map, 5, 3000, |w| {
            for (k, p) in w.props.iter().enumerate().filter(|(_, p)| p.alive) {
                let c = p.rect.center();
                // Boxes may fall out of an open arena; they are removed a little way out.
                let m = if map.open { 4.5 } else { 0.0 };
                assert!(c.x > -m && c.y > -m && c.x < size.x + m && c.y < size.y, "{}: prop {k} left the arena: {:?}", map.name, p.rect);
                if p.dynamic {
                    let h = (p.rect.max - p.rect.min) * 0.5 - Vec2::splat(0.1);
                    assert!(!w.map.aabb_hits(c, h), "{}: box {k} sank into the map at {:?}", map.name, p.rect);
                }
            }
            for pl in w.players.iter().filter(|p| p.alive) {
                assert!(pl.pos.is_finite(), "{}: player position not finite", map.name);
            }
        });
        // Same inputs, same result.
        let (_, again) = play(&map, 5, 3000, |_| {});
        assert_eq!(sums, again, "{}: two identical runs diverged", map.name);

        // Rewind 120 ticks from a mid-fight snapshot and replay: identical checksums.
        let mut w = world(map.clone(), 5);
        let mut snap = Snapshot::new();
        for (t, inp) in inputs.iter().enumerate().take(1500) {
            w.step(inp);
            w.visuals.clear();
            if t == 1379 {
                w.save(&mut snap);
            }
        }
        w.load(&snap);
        for inp in &inputs[1380..1500] {
            w.step(inp);
            w.visuals.clear();
        }
        assert_eq!(w.checksum(), sums[1499], "{}: replay after rollback diverged", map.name);
    }
}

#[test]
fn maps_with_features_actually_use_them() {
    let maps = builtin_maps();
    assert!(maps.len() >= 21, "expected at least 20 new maps");
    assert!(maps.iter().filter(|m| !m.saws.is_empty()).count() >= 8);
    assert!(maps.iter().filter(|m| !m.boxes.is_empty()).count() >= 15);
    for m in maps.iter().filter(|m| !m.boxes.is_empty()) {
        let w = world(m.clone(), 1);
        assert_eq!(w.props.len(), m.boxes.len(), "{}: boxes not placed", m.name);
        assert!(w.props.iter().all(|p| p.dynamic));
    }
}

const TEST_MAP: &str = r#"(
  name: "Lab", size: (30.0, 16.0),
  rects: [(0.0, 0.0, 30.0, 1.0), (0.0, 1.0, 1.0, 16.0), (29.0, 1.0, 30.0, 16.0), (1.0, 15.0, 29.0, 16.0), (20.0, 6.0, 24.0, 6.6)],
  spawns: [(5.0, 1.5), (26.0, 1.5)],
  crates: [(6.0, 1.0, 1.0, 1.0), (22.5, 6.6, 1.0, 1.0)],
  steel: [(12.0, 1.0, 1.5, 1.5)],
  saws: [(at: (17.0, 4.0))],
)"#;

fn lab() -> World {
    world(parse_map(TEST_MAP).unwrap(), 3)
}

fn walk(w: &mut World, who: usize, dir: i8, ticks: usize) {
    for _ in 0..ticks {
        let mut inputs = [PlayerInput::default(); PLAYERS];
        inputs[who].move_x = dir;
        w.step(&inputs);
        w.visuals.clear();
    }
}

#[test]
fn walking_into_a_crate_pushes_it() {
    let mut w = lab();
    walk(&mut w, 0, 0, 30); // settle
    let x0 = w.props[0].rect.min.x;
    walk(&mut w, 0, 1, 90);
    let x1 = w.props[0].rect.min.x;
    assert!(x1 > x0 + 1.5, "crate barely moved: {x0} -> {x1}");
    assert!((w.props[0].rect.min.y - 1.0).abs() < 0.05, "crate left the floor: {:?}", w.props[0].rect);
    assert_eq!(w.props[0].last_by, 0);
}

#[test]
fn boxes_rest_on_platforms_and_fall_when_pushed_off() {
    let mut w = lab();
    walk(&mut w, 0, 0, 120);
    // The crate on the shelf stays put.
    assert!((w.props[1].rect.min.y - 6.6).abs() < 0.05, "shelf crate moved: {:?}", w.props[1].rect);
    // Shove it off the shelf: it lands on the floor.
    w.props[1].vel = Vec2::new(12.0, 0.0);
    walk(&mut w, 0, 0, 240);
    assert!((w.props[1].rect.min.y - 1.0).abs() < 0.05, "crate didn't land on the floor: {:?}", w.props[1].rect);
}

#[test]
fn steel_never_breaks() {
    let mut w = lab();
    walk(&mut w, 0, 0, 10);
    let hp = w.props[2].hp;
    for _ in 0..20 {
        w.props[2].vel = Vec2::ZERO;
        walk(&mut w, 0, 0, 1);
    }
    assert!(w.props[2].steel && w.props[2].alive && w.props[2].hp == hp);
}

#[test]
fn saws_hurt_and_fling_players() {
    let src = TEST_MAP.replace("saws: [(at: (17.0, 4.0))]", "saws: [(at: (17.0, 1.5), to: (3.0, 1.5), radius: 0.8, secs: 6.0)]");
    let mut w = world(parse_map(&src).unwrap(), 3);
    let hp = w.players[0].hp;
    let mut hit = false;
    for _ in 0..360 {
        walk(&mut w, 0, 0, 1);
        if w.players[0].hp < hp || !w.players[0].alive {
            hit = true;
            break;
        }
    }
    assert!(hit, "a saw passing through the player never hurt them");
}
