//! Bot behaviour guards: determinism per difficulty, and that bots get to each other
//! and finish rounds on every built-in map (no stalemates behind walls or pits).
use ss_sim::bot::{Bot, Difficulty};
use ss_sim::map::builtin_maps;
use ss_sim::{PlayerInput, SimConfig, World};

fn inputs(map: &ss_sim::map::Map, d: Difficulty, seed: u64, ticks: usize) -> Vec<[PlayerInput; 2]> {
    let mut w = World::new(SimConfig { seed, players: 2, map: map.clone(), ..Default::default() });
    let mut bots = [Bot::with_difficulty(seed + 1, d), Bot::with_difficulty(seed + 2, d)];
    let mut out = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        let i = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&i);
        w.visuals.clear();
        out.push(i);
    }
    out
}

#[test]
fn bots_are_deterministic_at_every_difficulty() {
    let maps = builtin_maps();
    let map = maps.iter().find(|m| !m.saws.is_empty() && !m.boxes.is_empty()).unwrap_or(&maps[0]);
    for d in Difficulty::ALL {
        let a = inputs(map, d, 7, 2400);
        let b = inputs(map, d, 7, 2400);
        assert!(a == b, "{d:?} bots on {} diverged between identical runs", map.name);
    }
}

#[test]
fn difficulty_index_round_trips() {
    for d in Difficulty::ALL {
        assert_eq!(Difficulty::from_index(d.index()), d);
    }
    assert_eq!(Difficulty::from_index(200), Difficulty::Expert);
    assert_eq!(Bot::new(1).difficulty(), Difficulty::Normal);
}

/// Normal bots finish rounds on every map within two minutes of play.
#[test]
fn bots_finish_rounds_on_every_map() {
    for map in builtin_maps() {
        let mut w = World::new(SimConfig { seed: 31, players: 2, map: map.clone(), ..Default::default() });
        let mut bots = [Bot::new(1), Bot::new(2)];
        for _ in 0..120 * 120 {
            let i = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
            w.step(&i);
            w.visuals.clear();
            // A finished fight starts the next one (or a draft).
            if w.round > 1 || !matches!(w.phase, ss_sim::world::RoundPhase::Fighting | ss_sim::world::RoundPhase::Ending { .. }) {
                break;
            }
        }
        assert!(w.round > 1 || w.players[0].score + w.players[1].score >= 1, "{}: no fight finished in 2 minutes", map.name);
    }
}
