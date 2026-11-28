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
        ..Default::default()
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
    let mut merged = 0u64;
    for _ in 0..600 {
        let t = Instant::now();
        w.step(&[fire, fire]);
        w.visuals.clear();
        worst = worst.max(t.elapsed().as_secs_f64());
        assert!(w.projectiles.len() <= cap);
        assert!(w.stats.spawned <= 8_000, "spawn budget exceeded: {}", w.stats.spawned);
        overflow += w.stats.spawn_overflow as u64;
        merged += w.stats.merged as u64;
    }
    // L2 degradation (merging above 50% of capacity) must have engaged.
    assert!(merged > 0, "merge degradation never engaged");
    assert!(overflow > 0, "overflow must be counted, not silently ignored");
    // Generous bound (debug builds, shared CI machines): no tick may hang.
    assert!(worst < 2.0, "worst tick took {worst:.3}s");
    eprintln!(
        "600 saturated ticks in {:.2}s, worst {:.2} ms, overflow {overflow}, merged {merged}",
        t0.elapsed().as_secs_f64(),
        worst * 1e3
    );
}

#[test]
fn oversized_shot_conserves_total_damage() {
    let mut w = World::new(SimConfig {
        seed: 5,
        players: 2,
        budgets: Budgets { max_projectiles: 10, ..Default::default() },
        stress: None,
        ..Default::default()
    });
    w.players[0].gun.bullets_per_shot = 100;
    let base_damage = w.archetypes[w.players[0].gun.archetype as usize].damage;
    let fire = PlayerInput { buttons: button::FIRE, ..Default::default() };
    w.step(&[fire, PlayerInput::default()]);
    assert_eq!(w.projectiles.len(), 10);
    let total: f32 = w.projectiles.damage.iter().sum();
    assert!((total - 100.0 * base_damage).abs() < 1e-2, "total damage {total}");
    assert_eq!(w.stats.spawn_overflow, 90);
}

#[test]
fn merge_degradation_conserves_damage() {
    use ss_sim::world::Budgets;
    let cap = 20_000;
    let mut w = World::new(SimConfig {
        seed: 3,
        budgets: Budgets { max_projectiles: cap, merge_above: 0.3, ..Default::default() },
        stress: Some(StressConfig { target: cap, rate: 20_000, invulnerable: true }),
        ..Default::default()
    });
    // Fill the pool, then stop the emitter and watch merges conserve total damage.
    for _ in 0..3 {
        w.step(&[]);
        w.visuals.clear();
    }
    w.stress = None;
    let mut merged = 0;
    for _ in 0..8 {
        let before: f64 = w.projectiles.damage.iter().map(|&d| d as f64).sum();
        w.step(&[]);
        w.visuals.clear();
        let after: f64 = w.projectiles.damage.iter().map(|&d| d as f64).sum();
        let lost: f64 = w.stats.hits as f64 + 0.0; // chaos bullets deal 1 damage per hit
        let expired_upper = before - after - lost;
        if w.stats.merged > 0 {
            merged += w.stats.merged;
            // Merging moves damage, never deletes it: only despawns/hits can reduce the total.
            assert!(expired_upper >= -1e-3, "damage appeared from nowhere");
            assert!(
                expired_upper <= w.stats.despawned as f64 * 1.0 + 1e-3,
                "merging lost damage: before {before} after {after} despawned {}",
                w.stats.despawned
            );
        }
    }
    assert!(merged > 0);
}

/// Regression (found by the M7 audio flood test): stress bullets belong to owner
/// ids past the roster; with vulnerable players a stress kill used to index the
/// killer's career stats out of bounds.
#[test]
fn vulnerable_stress_scene_never_panics() {
    let mut w = World::new(SimConfig {
        seed: 5,
        players: 2,
        stress: Some(StressConfig { target: 20_000, rate: 4_000, invulnerable: false }),
        ..Default::default()
    });
    let mut bots = [ss_sim::bot::Bot::new(1), ss_sim::bot::Bot::new(2)];
    let mut deaths = 0;
    for _ in 0..3_000 {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        w.step(&inputs);
        w.visuals.clear();
        deaths = w.career.iter().map(|c| c.deaths).sum::<u32>();
    }
    assert!(deaths > 0, "stress bullets did kill someone");
}
