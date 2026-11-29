//! Class balance check: every pair of classes, each bot holding its class's full
//! 15-card build (no drafts, no laws), plays a long bot match. Prints each
//! class's round win rate, the worst tick cost, and flags NaN / runaway state.
//!
//!   cargo run --release -p ss_sim --example classes -- [rounds per pair] [seed]
//!
//! Tuning aids: `CLASSES_ONLY=Trickshot` plays only that class's pairings;
//! `CLASSES_SKIP=class:a,class:b` leaves those cards out of the builds.

use std::time::Instant;

use ss_sim::bot::Bot;
use ss_sim::card_filter::CardGroup;
use ss_sim::cards::CardClass;
use ss_sim::ruleset::{LawMode, Ruleset};
use ss_sim::world::RoundPhase;
use ss_sim::{CardFilter, SimConfig, World};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let rounds: u32 = a.first().and_then(|v| v.parse().ok()).unwrap_or(15);
    let seed: u64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(3);
    let n = CardClass::COUNT;
    let mut wins = vec![0u32; n];
    let mut played = vec![0u32; n];
    let mut worst_ms = 0.0f64;
    let mut worst_pair = String::new();
    let t0 = Instant::now();
    let only = std::env::var("CLASSES_ONLY").ok();
    for i in 0..n {
        for j in (i + 1)..n {
            let (ci, cj) = (CardClass::ALL[i], CardClass::ALL[j]);
            if let Some(o) = &only
                && ci.label() != o
                && cj.label() != o
            {
                continue;
            }
            // Both orders (spawn side matters on Foundry).
            for (x, y) in [(ci, cj), (cj, ci)] {
                let (w0, w1, ms) = duel(x, y, rounds, seed ^ (i * 31 + j) as u64);
                wins[x as usize] += w0;
                wins[y as usize] += w1;
                played[x as usize] += w0 + w1;
                played[y as usize] += w0 + w1;
                if ms > worst_ms {
                    worst_ms = ms;
                    worst_pair = format!("{x:?} vs {y:?}");
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&p, &q| (wins[q] * 1000 / played[q].max(1)).cmp(&(wins[p] * 1000 / played[p].max(1))));
    println!("class win rates over every pairing ({rounds} rounds per side per pair):");
    for k in order {
        let rate = wins[k] as f32 / played[k].max(1) as f32 * 100.0;
        println!("  {:<14} {:>5.1}%  ({}/{})", CardClass::ALL[k].label(), rate, wins[k], played[k]);
    }
    println!("worst tick {worst_ms:.2} ms ({worst_pair}); total {:.1} s", t0.elapsed().as_secs_f32());
}

/// Rounds won by each side, and the worst tick in ms.
fn duel(a: CardClass, b: CardClass, rounds: u32, seed: u64) -> (u32, u32, f64) {
    let mut filter = CardFilter::default();
    for g in CardGroup::all() {
        filter.set_group(g, false); // no drafts: the builds stay as dealt
    }
    let ruleset = Ruleset { rounds_to_win: 99, law_mode: LawMode::Off, ..Ruleset::default() };
    let mut w = World::new(SimConfig { seed, players: 2, ruleset, card_filter: filter, ..Default::default() });
    let skip: Vec<String> = std::env::var("CLASSES_SKIP").map(|s| s.split(',').map(str::to_string).collect()).unwrap_or_default();
    for (p, cl) in [(0usize, a), (1, b)] {
        let ids: Vec<u16> = (0..w.cards.len() as u16)
            .filter(|&c| w.cards.cards[c as usize].class == Some(cl) && !skip.contains(&w.cards.cards[c as usize].id))
            .collect();
        for c in ids {
            w.give_card(p, c);
        }
    }
    let mut bots = [Bot::new(seed + 1), Bot::new(seed + 2)];
    let mut worst = 0.0f64;
    let mut ticks = 0u64;
    while w.career[0].rounds_won + w.career[1].rounds_won < rounds && ticks < 120 * 60 * 30 {
        let inputs = [bots[0].think(&w, 0), bots[1].think(&w, 1)];
        let t = Instant::now();
        w.step(&inputs);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if ms > 20.0 && std::env::var("CLASSES_SLOW").is_ok() {
            eprintln!(
                "slow tick {ms:.1} ms ({a:?} vs {b:?}): {} bullets, events {}, triggers {}, deferred {}, merged {}, spawn overflow {}, phases {:?}",
                w.projectiles.len(),
                w.stats.events,
                w.stats.triggers,
                w.stats.deferred,
                w.stats.merged,
                w.stats.spawn_overflow,
                w.phases.ns
            );
        }
        worst = worst.max(ms);
        w.visuals.clear();
        ticks += 1;
        for p in &w.players {
            assert!(p.pos.is_finite() && p.hp.is_finite() && p.vel.is_finite(), "{a:?} vs {b:?}: non-finite player state");
        }
        // Long stalemate: call it a draw round (the timer is off in Classic).
        if matches!(w.phase, RoundPhase::Fighting) && w.round_ticks > 120 * 90 {
            for p in &mut w.players {
                p.alive = false;
            }
        }
    }
    (w.career[0].rounds_won, w.career[1].rounds_won, worst)
}
