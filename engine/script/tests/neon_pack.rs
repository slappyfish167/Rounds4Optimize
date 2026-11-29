//! End-to-end: load the example mod pack from disk and play with its cards.

use std::path::PathBuf;

use ss_script::WasmHost;
use ss_sim::bot::Bot;
use ss_sim::cards::CardPool;
use ss_sim::{SimConfig, World};

fn mods_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/examples")
}

#[test]
fn example_pack_loads_cleanly() {
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    assert!(set.errors.is_empty(), "{:#?}", set.errors);
    let m = set.mods.iter().find(|m| m.manifest.id == "neon_pack").expect("neon_pack is among the examples");
    assert!(m.cards >= 6 && m.maps == 1 && m.vfx == 1 && m.shaders == 1 && m.scripts == 1, "{m:?}");
    // VFX definitions parse and resolve.
    let mut vfx = ss_vfx::Vfx::new(ss_vfx::Quality::Low);
    let srcs: Vec<(String, String)> = set.vfx.iter().map(|s| (s.path.display().to_string(), s.text.clone())).collect();
    let errs = vfx.load_sources(&srcs);
    assert!(errs.is_empty(), "{errs:?}");
    assert_eq!(vfx.custom_effects().count(), 2);
    // Script module instantiates.
    let host = WasmHost::new(&set.scripts.iter().map(|s| (s.mod_id.clone(), s.bytes.clone())).collect::<Vec<_>>());
    assert!(ss_sim::script::ScriptHost::errors(&host).is_empty(), "{:?}", ss_sim::script::ScriptHost::errors(&host));
}

fn run(seed: u64, ticks: u32) -> (Vec<u64>, u32, u32) {
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    let scripts: Vec<(String, Vec<u8>)> = set.scripts.iter().map(|s| (s.mod_id.clone(), s.bytes.clone())).collect();
    let mut w = World::new(SimConfig { seed, cards: set.cards.clone(), ..Default::default() });
    w.script_host = Some(Box::new(WasmHost::new(&scripts)));
    for (p, ids) in [(0, ["neon_pack:ricochet_sniper", "neon_pack:lucky_dice"]), (1, ["neon_pack:tether", "neon_pack:static_shell"])] {
        for id in ids {
            let c = w.cards.index_of(id).unwrap();
            w.give_card(p, c);
        }
    }
    let mut bots = [Bot::new(seed ^ 1), Bot::new(seed ^ 2)];
    let (mut calls, mut cmds) = (0, 0);
    let mut sums = Vec::new();
    for _ in 0..ticks {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        calls += w.stats.script_calls;
        cmds += w.stats.script_commands;
        sums.push(w.checksum());
    }
    assert!(w.script_host.as_ref().unwrap().errors().is_empty(), "{:?}", w.script_host.as_ref().unwrap().errors());
    (sums, calls, cmds)
}

#[test]
fn scripted_cards_run_deterministically() {
    let pool = |t: usize| rayon::ThreadPoolBuilder::new().num_threads(t).build().unwrap();
    let (a, calls, cmds) = pool(1).install(|| run(5, 120 * 40));
    let (b, _, _) = pool(4).install(|| run(5, 120 * 40));
    assert!(calls > 20, "scripts were called ({calls})");
    assert!(cmds > 10, "script commands were applied ({cmds})");
    assert_eq!(a, b, "scripted match is deterministic across thread counts");
}

/// Scripts are re-run when ticks are re-simulated after a rollback: the result
/// must equal the straight run (this is what the stateless-instance rule buys).
#[test]
fn scripted_cards_survive_rollback() {
    use ss_sim::world::Snapshot;
    let set = ss_mods::load(&[mods_root()], CardPool::builtin());
    let scripts: Vec<(String, Vec<u8>)> = set.scripts.iter().map(|s| (s.mod_id.clone(), s.bytes.clone())).collect();
    let make = || {
        let mut w = World::new(SimConfig { seed: 8, cards: set.cards.clone(), ..Default::default() });
        let mut host = WasmHost::new(&scripts);
        host.sticky_disable = false; // netplay mode
        w.script_host = Some(Box::new(host));
        for (p, ids) in [(0, ["neon_pack:ricochet_sniper", "neon_pack:lucky_dice"]), (1, ["neon_pack:tether", "neon_pack:static_shell"])] {
            for id in ids {
                let c = w.cards.index_of(id).unwrap();
                w.give_card(p, c);
            }
        }
        w
    };
    // Record the inputs from a bot-driven run.
    let mut w = make();
    let mut bots = [Bot::new(1), Bot::new(2)];
    let mut inputs = Vec::new();
    let mut reference = Vec::new();
    for _ in 0..6000 {
        let i = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&i);
        w.visuals.clear();
        inputs.push(i);
        reference.push(w.checksum());
    }
    let mut calls_total = 0;
    // Same match, but roll back 7 ticks every 53 ticks.
    let mut w = make();
    let mut ring: Vec<Snapshot> = (0..16).map(|_| Snapshot::new()).collect();
    w.save(&mut ring[0]);
    let mut t = 0;
    while t < inputs.len() {
        w.step(&inputs[t]);
        w.visuals.clear();
        calls_total += w.stats.script_calls;
        t += 1;
        assert_eq!(w.checksum(), reference[t - 1], "tick {t}");
        w.save(&mut ring[t % 16]);
        if t % 53 == 0 {
            let to = t - 7;
            w.load(&ring[to % 16]);
            for j in to..t {
                w.step(&inputs[j]);
                w.visuals.clear();
                assert_eq!(w.checksum(), reference[j], "resim tick {}", j + 1);
                w.save(&mut ring[(j + 1) % 16]);
            }
        }
    }
    assert!(calls_total > 20, "scripts ran ({calls_total})");
    assert!(w.script_host.as_ref().unwrap().errors().is_empty());
}
