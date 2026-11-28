//! Rollback equivalence: saving, loading and re-simulating (even after simulating
//! *wrong* inputs) gives exactly the state of a straight run, through whole
//! matches (fights, card picks, law votes, abilities, deployables, merges).

use ss_sim::bot::Bot;
use ss_sim::world::Snapshot;
use ss_sim::{PlayerInput, SimConfig, StressConfig, World};

const RING: usize = 16;

fn record(players: u8, ticks: usize, seed: u64) -> Vec<Vec<PlayerInput>> {
    let mut w = World::new(SimConfig { seed, players, ..Default::default() });
    let mut bots: Vec<Bot> = (0..players).map(|i| Bot::new(seed + i as u64)).collect();
    let mut out = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        let inputs: Vec<PlayerInput> = (0..players as usize).map(|i| bots[i].think(&w, i)).collect();
        w.step(&inputs);
        w.visuals.clear();
        out.push(inputs);
    }
    out
}

fn straight(players: u8, seed: u64, inputs: &[Vec<PlayerInput>]) -> (Vec<u64>, World) {
    let mut w = World::new(SimConfig { seed, players, ..Default::default() });
    let mut sums = Vec::new();
    for inp in inputs {
        w.step(inp);
        w.visuals.clear();
        sums.push(w.checksum());
    }
    (sums, w)
}

/// A cheap deterministic "random" stream for choosing rollback points.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

fn wrong(i: &PlayerInput, r: u64) -> PlayerInput {
    PlayerInput { move_x: (r % 3) as i8 - 1, buttons: (r >> 3) as u8, aim: (r >> 11) as u16, ..*i }
}

fn run_with_rollbacks(players: u8, seed: u64, inputs: &[Vec<PlayerInput>], reference: &[u64], mispredict: bool) -> (World, usize) {
    let mut w = World::new(SimConfig { seed, players, ..Default::default() });
    let mut ring: Vec<Snapshot> = (0..RING).map(|_| Snapshot::new()).collect();
    w.save(&mut ring[0]);
    let mut rng = Lcg(seed ^ 0xABCD);
    let mut rollbacks = 0;
    let mut t = 0usize; // ticks simulated (w.tick == t)
    while t < inputs.len() {
        w.step(&inputs[t]);
        w.visuals.clear();
        t += 1;
        assert_eq!(w.checksum(), reference[t - 1], "diverged at tick {t} (rollbacks so far {rollbacks})");
        w.save(&mut ring[t % RING]);
        // Occasionally roll back k ticks and re-simulate them.
        if t > RING && rng.next(97) == 0 {
            let k = 1 + rng.next(RING as u64 - 2) as usize;
            let to = t - k;
            w.load(&ring[to % RING]);
            assert_eq!(w.tick, to as u64);
            if mispredict {
                // Simulate garbage first (as a wrong prediction would), then roll back again.
                for inp in &inputs[to..t] {
                    let bad: Vec<PlayerInput> = inp.iter().map(|i| wrong(i, rng.next(1 << 28))).collect();
                    w.step(&bad);
                    w.visuals.clear();
                }
                w.load(&ring[to % RING]);
            }
            for j in to..t {
                w.step(&inputs[j]);
                w.visuals.clear();
                assert_eq!(w.checksum(), reference[j], "resim diverged at tick {}", j + 1);
                w.save(&mut ring[(j + 1) % RING]);
            }
            rollbacks += 1;
        }
    }
    (w, rollbacks)
}

fn check(players: u8, seed: u64, ticks: usize, mispredict: bool) {
    let inputs = record(players, ticks, seed);
    let (sums, reference) = straight(players, seed, &inputs);
    let (w, rollbacks) = run_with_rollbacks(players, seed, &inputs, &sums, mispredict);
    assert!(rollbacks > 20, "only {rollbacks} rollbacks");
    assert_eq!(w.checksum(), reference.checksum());
    assert_eq!(w.loadouts, reference.loadouts, "loadouts");
    assert_eq!(w.archetypes, reference.archetypes, "archetypes");
    assert_eq!(w.loadout_digest(), reference.loadout_digest());
    assert_eq!(w.players, reference.players, "players");
    assert_eq!(w.round, reference.round);
}

#[test]
fn rollback_matches_straight_run_duel() {
    check(2, 11, 30_000, false);
}

#[test]
fn rollback_after_wrong_prediction_matches_straight_run() {
    check(2, 12, 30_000, true);
}

#[test]
fn rollback_matches_with_four_players() {
    check(4, 13, 20_000, true);
}

#[test]
fn rollback_matches_with_sixteen_players() {
    // Full roster: 16 bots through fights and the (sequential) loser draft.
    check(16, 14, 9_000, true);
}

#[test]
fn rollback_with_a_crowded_screen() {
    // Stress: thousands of live projectiles + merging degradation.
    let seed = 5;
    let stress = || Some(StressConfig { target: 20_000, rate: 2_000, invulnerable: true });
    let mut w = World::new(SimConfig { seed, players: 2, stress: stress(), ..Default::default() });
    let mut r = World::new(SimConfig { seed, players: 2, stress: stress(), ..Default::default() });
    let mut snaps: Vec<Snapshot> = (0..RING).map(|_| Snapshot::new()).collect();
    let none = [PlayerInput::default(); 2];
    r.save(&mut snaps[0]);
    for t in 1..=900usize {
        w.step(&none);
        r.step(&none);
        r.save(&mut snaps[t % RING]);
        if t % 40 == 0 {
            let to = t - 9;
            r.load(&snaps[to % RING]);
            for j in to..t {
                r.step(&none);
                r.save(&mut snaps[(j + 1) % RING]);
            }
        }
        assert_eq!(w.checksum(), r.checksum(), "tick {t}");
    }
    assert!(w.projectiles.len() > 5_000);
}

#[test]
fn every_single_tick_is_repeatable_from_its_snapshot() {
    // save -> step -> load -> step must agree on *every* tick, including round
    // starts (deferred RoundStart triggers) and pick/vote screens.
    let mut w = World::new(SimConfig { seed: 21, players: 2, ..Default::default() });
    let eq = w.cards.index_of("counter:equalizer").expect("card exists");
    for i in 0..2 {
        w.give_card(i, eq);
    }
    let mut bots = [Bot::new(1), Bot::new(2)];
    let mut snap = Snapshot::new();
    for t in 0..25_000 {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.save(&mut snap);
        w.step(&inputs);
        w.visuals.clear();
        let first = (w.checksum(), w.loadout_digest(), w.disabled.clone(), w.players.clone());
        w.load(&snap);
        w.step(&inputs);
        w.visuals.clear();
        let again = (w.checksum(), w.loadout_digest(), w.disabled.clone(), w.players.clone());
        assert_eq!(first, again, "not repeatable at tick {t}");
    }
}
