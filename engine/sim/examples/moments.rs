//! Print ticks with hits/kills (useful for picking screenshot moments).
use ss_sim::bot::Bot;
use ss_sim::events::EventKind;
use ss_sim::{SimConfig, World};
fn main() {
    let mut w = World::new(SimConfig::default());
    let mut bots = [Bot::new(0x5eed ^ 1), Bot::new(0x5eed ^ 2)];
    for t in 1..=4000u32 {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        for e in w.events.as_slice() {
            match e.kind {
                EventKind::Hit | EventKind::Kill | EventKind::Block => println!("tick {t}: {:?} live {}", e.kind, w.projectiles.len()),
                _ => {}
            }
        }
    }
}
