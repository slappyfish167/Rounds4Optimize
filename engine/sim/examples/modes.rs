//! Play every game mode with bots and print how the rounds go (winner, length,
//! mode details). A quick balance / sanity check for mode changes.
//!
//!   cargo run --release -p ss_sim --example modes -- [players] [seed] [mode...]
//!   modes: classic teams hill potato survival laststand (default: all)

use ss_sim::bot::Bot;
use ss_sim::ruleset::{Mode, Ruleset};
use ss_sim::world::{RoundPhase, Winner};
use ss_sim::{PlayerInput, SimConfig, World};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let players: u8 = a.first().and_then(|v| v.parse().ok()).unwrap_or(4);
    let seed: u64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(7);
    let wanted: Vec<String> = a.iter().skip(2).map(|s| s.to_lowercase()).collect();
    for &mode in Mode::ALL {
        let key = mode.name().to_lowercase().replace(' ', "").replace("kingofthe", "");
        if !wanted.is_empty() && !wanted.iter().any(|w| key.contains(w.as_str())) {
            continue;
        }
        play(mode, players, seed);
    }
}

fn play(mode: Mode, players: u8, seed: u64) {
    let ruleset = Ruleset::preset(mode);
    let mut w = World::new(SimConfig { seed, players, ruleset, ..Default::default() });
    let n = w.players.len();
    let mut bots: Vec<Bot> = (0..n as u64).map(|i| Bot::new(seed * 31 + i)).collect();
    let mut inputs = vec![PlayerInput::default(); n];
    println!(
        "== {} ({} players{}, first to {})",
        mode.name(),
        players,
        if n > players as usize { format!(" + {} horde slots", n - players as usize) } else { String::new() },
        w.ruleset.rounds_to_win
    );
    let mut last_round = 0;
    let mut round_start = 0u64;
    let t0 = std::time::Instant::now();
    for _ in 0..120 * 60 * 30 {
        for (i, b) in bots.iter_mut().enumerate().take(players as usize) {
            inputs[i] = b.think(&w, i);
        }
        w.step(&inputs[..players as usize]);
        w.visuals.clear();
        if let RoundPhase::Ending { timer_ticks, winner } = w.phase
            && timer_ticks == w.ruleset.ending_ticks as u32
            && last_round != w.round
        {
            last_round = w.round;
            let secs = (w.tick - round_start) as f32 / 120.0;
            let extra = match mode {
                Mode::Hill => format!("capture {:?}", w.mode.points[..4].iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>()),
                Mode::Survival => {
                    format!("wave {}/{} lives {}", w.mode.wave.min(w.ruleset.survival.waves), w.ruleset.survival.waves, w.mode.lives)
                }
                Mode::LastStand => format!("boss P{}", w.mode.boss + 1),
                _ => String::new(),
            };
            println!("  round {:>2}: {:<10} after {:>5.1} s  {extra}", w.round, describe(winner), secs);
        }
        if matches!(w.phase, RoundPhase::Fighting) && w.round_ticks == 1 {
            round_start = w.tick;
        }
        if let RoundPhase::MatchOver { winner, .. } = w.phase {
            println!(
                "  match: {} wins (scores {:?}), {:.1} s of play simulated in {:.2} s",
                describe(winner),
                w.players.iter().take(players as usize).map(|p| p.score).collect::<Vec<_>>(),
                w.tick as f32 / 120.0,
                t0.elapsed().as_secs_f32()
            );
            return;
        }
    }
    println!("  no match result after 30 min (round {})", w.round);
}

fn describe(w: Winner) -> String {
    match w {
        Winner::Player(p) => format!("P{}", p + 1),
        Winner::Team(t) => format!("team {}", t + 1),
        Winner::Draw => "draw".into(),
    }
}
