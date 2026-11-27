//! Absurd builds must never crash, hang or exceed hard limits.

use std::time::Instant;

use ss_sim::player::button;
use ss_sim::world::Budgets;
use ss_sim::{PlayerInput, SimConfig, StressConfig, World};

#[test]
fn absurd_guns_and_overflowing_emitter_stay_bounded() {
    let cap = 50_000;
    let mut w = World::new(SimConfig {
        seed: 11,
        players: 2,
        budgets: Budgets { max_projectiles: cap, spawns_per_tick: 8_000, ..Default::default() },
        // Emitter asks for 20x the pool capacity.
        stress: Some(StressConfig { target: 1_000_000, rate: 200_000, invulnerable: true }),
    });
    // "Every multishot card stacked 20x": 10k bullets per shot, no cooldown,
    // 24 bounces, homing.
    for p in &mut w.players {
        p.gun.bullets_per_shot = 10_000;
        p.gun.fire_interval = 0.0;
        p.gun.ammo_max = u16::MAX;
        p.ammo = u16::MAX;
        p.gun.spread = std::f32::consts::TAU;
        p.gun.archetype = ss_sim::world::ARCH_CHAOS;
    }
    let fire = PlayerInput { buttons: button::FIRE, ..Default::default() };
    let t0 = Instant::now();
    let mut worst = 0.0f64;
    let mut overflow = 0u64;
    for _ in 0..600 {
        let t = Instant::now();
        w.step(&[fire, fire]);
        w.visuals.clear();
        worst = worst.max(t.elapsed().as_secs_f64());
        assert!(w.projectiles.len() <= cap);
        assert!(w.stats.spawned <= 8_000, "spawn budget exceeded: {}", w.stats.spawned);
        overflow += w.stats.spawn_overflow as u64;
    }
    assert!(w.projectiles.len() >= cap * 8 / 10, "pool should be near capacity: {}", w.projectiles.len());
    assert!(overflow > 0, "overflow must be counted, not silently ignored");
    // Generous bound (debug builds, shared CI machines): no tick may hang.
    assert!(worst < 2.0, "worst tick took {worst:.3}s");
    eprintln!("600 saturated ticks in {:.2}s, worst {:.2} ms, overflow {overflow}", t0.elapsed().as_secs_f64(), worst * 1e3);
}

#[test]
fn oversized_shot_conserves_total_damage() {
    let mut w = World::new(SimConfig { seed: 5, players: 2, budgets: Budgets { max_projectiles: 10, ..Default::default() }, stress: None });
    w.players[0].gun.bullets_per_shot = 100;
    let base_damage = w.archetypes[w.players[0].gun.archetype as usize].damage;
    let fire = PlayerInput { buttons: button::FIRE, ..Default::default() };
    w.step(&[fire, PlayerInput::default()]);
    assert_eq!(w.projectiles.len(), 10);
    let total: f32 = w.projectiles.damage.iter().sum();
    assert!((total - 100.0 * base_damage).abs() < 1e-2, "total damage {total}");
    assert_eq!(w.stats.spawn_overflow, 90);
}
