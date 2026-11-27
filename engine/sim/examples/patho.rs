use ss_sim::player::button;
use ss_sim::world::Budgets;
use ss_sim::{PlayerInput, SimConfig, StressConfig, World};
use std::time::Instant;
fn main() {
    let mut w = World::new(SimConfig {
        seed: 11,
        players: 2,
        budgets: Budgets { max_projectiles: 50_000, spawns_per_tick: 8_000, ..Default::default() },
        stress: Some(StressConfig { target: 1_000_000, rate: 200_000, invulnerable: true }),
    });
    for p in &mut w.players {
        p.gun.bullets_per_shot = 10_000;
        p.gun.fire_interval = 0.0;
        p.gun.ammo_max = u16::MAX;
        p.ammo = u16::MAX;
        p.gun.spread = std::f32::consts::TAU;
        p.gun.archetype = ss_sim::world::ARCH_CHAOS;
    }
    let fire = PlayerInput { buttons: button::FIRE, ..Default::default() };
    for i in 0..600 {
        let t = Instant::now();
        w.step(&[fire, fire]);
        w.visuals.clear();
        if i % 100 == 99 {
            println!(
                "tick {i}: {:.2} ms live {} spawned {} despawned {} hits {} bounces {} events {}",
                t.elapsed().as_secs_f64() * 1e3,
                w.projectiles.len(),
                w.stats.spawned,
                w.stats.despawned,
                w.stats.hits,
                w.stats.bounces,
                w.events.len()
            );
        }
    }
}
