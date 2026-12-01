//! Replays a 16-bot match to the tick where the L2 merge fires on ~135k bullets, then
//! times that tick repeatedly from a snapshot.
use ss_sim::bot::Bot;
use ss_sim::world::Snapshot;
use ss_sim::{PlayerInput, SimConfig, World};
use std::time::Instant;
fn main() {
    let reps: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(30);
    let n = 16;
    let mut w = World::new(SimConfig { seed: 1616, players: n as u8, ..Default::default() });
    let mut bots: Vec<Bot> = (0..n as u64).map(|i| Bot::new(i + 1)).collect();
    let mut inputs = vec![PlayerInput::default(); n];
    for _ in 0..4531 {
        for (i, b) in bots.iter_mut().enumerate() {
            inputs[i] = b.think(&w, i);
        }
        w.step(&inputs);
        w.visuals.clear();
    }
    for (i, b) in bots.iter_mut().enumerate() {
        inputs[i] = b.think(&w, i);
    }
    let mut snap = Snapshot::new();
    w.save(&mut snap);
    let mut best = f64::INFINITY;
    let mut sum = 0;
    for _ in 0..reps {
        w.load(&snap);
        let t0 = Instant::now();
        measured(&mut w, &inputs);
        best = best.min(t0.elapsed().as_secs_f64() * 1e3);
        sum = w.checksum();
        w.visuals.clear();
    }
    println!("spike tick: n after {} merged {} best {best:.2} ms checksum {sum:#x}", w.projectiles.len(), w.stats.merged);
}

#[inline(never)]
fn measured(w: &mut World, inputs: &[PlayerInput]) {
    w.step(inputs);
}
