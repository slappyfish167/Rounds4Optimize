//! End-to-end: the Gold Rush example mod mode (mode file + WASM director) loaded
//! from disk and played by bots: the director's rules run, a round ends through
//! `END_ROUND`, and the whole thing is deterministic and rollback-safe.

use std::path::PathBuf;

use ss_mods::ModMode;
use ss_script::WasmHost;
use ss_sim::bot::Bot;
use ss_sim::cards::CardPool;
use ss_sim::ruleset::{Mode, mod_mode_key};
use ss_sim::world::{RoundPhase, Snapshot, Winner};
use ss_sim::{PlayerInput, SimConfig, World};

fn mods_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/examples")
}

fn gold_rush() -> (ModMode, Vec<(String, Vec<u8>)>) {
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    assert!(set.errors.is_empty(), "{:#?}", set.errors);
    let mode = set.mode_for(mod_mode_key("gold_rush:gold_rush")).expect("the example mode loads").clone();
    let scripts = set.scripts.iter().map(|s| (s.mod_id.clone(), s.bytes.clone())).collect();
    (mode, scripts)
}

fn make(players: u8, seed: u64, mode: &ModMode, scripts: &[(String, Vec<u8>)], netplay: bool) -> World {
    let mut w = World::new(SimConfig { seed, players, ruleset: mode.rules, mod_mode: Some(mode.def.clone()), ..Default::default() });
    let mut host = WasmHost::new(scripts);
    host.sticky_disable = !netplay;
    w.script_host = Some(Box::new(host));
    w
}

#[test]
fn the_mode_file_resolves_to_rules_and_a_director() {
    let (m, _) = gold_rush();
    assert_eq!(m.def.name, "Gold Rush");
    assert_eq!(m.def.base, Mode::Classic);
    assert!(m.def.script.is_some() && m.def.free_respawn);
    assert_eq!(m.rules.round_time_secs, 150);
    assert_eq!(m.rules.respawn_secs, 3);
    assert_eq!(m.rules.rounds_to_win, 3);
    assert_eq!(m.def.points_label.as_deref(), Some("GOLD"));
}

#[test]
fn bots_play_gold_rush_and_the_director_ends_rounds() {
    let (m, scripts) = gold_rush();
    let mut w = make(3, 11, &m, &scripts, false);
    assert!(w.mod_mode.is_some() && w.mode_active());
    let mut bots: Vec<Bot> = (0..3).map(|i| Bot::new(40 + i)).collect();
    let (mut saw_zone, mut saw_mark, mut max_gold) = (false, false, 0.0f32);
    let mut round_end = None;
    for _ in 0..120 * 200 {
        let inputs: Vec<PlayerInput> = (0..3).map(|i| bots[i].think(&w, i)).collect();
        w.step(&inputs);
        w.visuals.clear();
        saw_zone |= w.mode.zone.active();
        saw_mark |= w.mode.marks != 0;
        max_gold = w.mode.points.iter().copied().fold(max_gold, f32::max);
        if let RoundPhase::Ending { winner, .. } = w.phase {
            round_end = Some(winner);
            break;
        }
    }
    eprintln!("round ended after {:.1} s: {:?}, gold {:?}", w.round_ticks as f32 / 120.0, round_end, &w.mode.points[..3]);
    let errors = w.script_host.as_ref().unwrap().errors();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(saw_zone, "the director placed the vein");
    assert!(saw_mark, "the leader was marked");
    let winner = round_end.expect("a round ended");
    match winner {
        // Mined to 100, or the richest when the timer ran out.
        Winner::Player(p) => assert!(w.mode.points[p as usize] >= max_gold - 1e-3, "{winner:?} {:?}", w.mode.points),
        other => panic!("unexpected {other:?} ({:?})", w.mode.points),
    }
    assert!(max_gold > 5.0, "gold was mined ({max_gold})");
    assert!(w.mode.vars[0] > 0.0, "the vein timer lives in a mode variable");
}

#[test]
fn gold_rush_is_identical_on_one_and_four_threads() {
    let (m, scripts) = gold_rush();
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut w = make(4, 5, &m, &scripts, false);
            let mut bots: Vec<Bot> = (0..4).map(|i| Bot::new(9 + i)).collect();
            let mut sums = Vec::new();
            for _ in 0..5000 {
                let inputs: Vec<PlayerInput> = (0..4).map(|i| bots[i].think(&w, i)).collect();
                w.step(&inputs);
                w.visuals.clear();
                sums.push(w.checksum());
            }
            sums
        })
    };
    assert_eq!(run(1), run(4));
}

/// Rollback re-runs the director: since it is stateless and its state lives in
/// the snapshot (vars, points, zone, marks), the replay matches the straight run.
#[test]
fn gold_rush_survives_rollback() {
    let (m, scripts) = gold_rush();
    let mut w = make(3, 21, &m, &scripts, true);
    let mut bots: Vec<Bot> = (0..3).map(|i| Bot::new(60 + i)).collect();
    let mut inputs = Vec::new();
    let mut reference = Vec::new();
    for _ in 0..6000 {
        let i: Vec<PlayerInput> = (0..3).map(|k| bots[k].think(&w, k)).collect();
        w.step(&i);
        w.visuals.clear();
        inputs.push(i);
        reference.push(w.checksum());
    }
    let mut w = make(3, 21, &m, &scripts, true);
    let mut ring: Vec<Snapshot> = (0..16).map(|_| Snapshot::new()).collect();
    w.save(&mut ring[0]);
    let mut t = 0;
    while t < inputs.len() {
        w.step(&inputs[t]);
        w.visuals.clear();
        t += 1;
        assert_eq!(w.checksum(), reference[t - 1], "tick {t}");
        w.save(&mut ring[t % 16]);
        if t % 41 == 0 {
            let to = t - 9;
            w.load(&ring[to % 16]);
            for j in to..t {
                w.step(&inputs[j]);
                w.visuals.clear();
                assert_eq!(w.checksum(), reference[j], "resim tick {}", j + 1);
                w.save(&mut ring[(j + 1) % 16]);
            }
        }
    }
}

#[test]
fn without_the_definition_the_base_mode_plays() {
    // A ruleset naming a mod mode this build doesn't have falls back to its base mode.
    let (m, _) = gold_rush();
    let w = World::new(SimConfig { players: 2, ruleset: m.rules, ..Default::default() });
    assert_eq!(w.ruleset.mod_mode, 0);
    assert!(w.mod_mode.is_none() && !w.mode_active());
}
