//! Bot-vs-bot duel statistics (sanity check for gameplay balance).
use ss_sim::bot::Bot;
use ss_sim::{SimConfig, World};

fn main() {
    let ticks: u64 = std::env::args().nth(1).and_then(|v| v.parse().ok()).unwrap_or(120 * 120);
    let mut w = World::new(SimConfig::default());
    let mut bots = [Bot::new(1), Bot::new(2)];
    let (mut shots, mut hits, mut blocks, mut bounces) = (0u64, 0u64, 0u64, 0u64);
    for _ in 0..ticks {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        shots += w.events.as_slice().iter().filter(|e| e.kind == ss_sim::events::EventKind::Fire).count() as u64;
        hits += w.stats.hits as u64;
        blocks += w.stats.blocks as u64;
        bounces += w.stats.bounces as u64;
    }
    println!(
        "{} s simulated: rounds {}, score {}-{}, shots {shots}, hits {hits}, blocks {blocks}, bounces {bounces}, hp {:.0}/{:.0}",
        ticks / 120,
        w.round,
        w.players[0].score,
        w.players[1].score,
        w.players[0].hp,
        w.players[1].hp
    );
}
