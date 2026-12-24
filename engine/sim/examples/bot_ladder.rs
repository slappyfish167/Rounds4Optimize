//! Bot ladder: pits bot difficulties against each other (and against the old,
//! pre-difficulty bot kept here as a fixed baseline) on every built-in map, and
//! counts how often each side touches a sawblade.
//!
//!   cargo run --release -p ss_sim --example bot_ladder [SECONDS_PER_MATCH] [SEEDS]
use ss_sim::bot::{Bot, Difficulty};
use ss_sim::map::builtin_maps;
use ss_sim::player::PLAYER_HALF;
use ss_sim::{PlayerInput, SimConfig, World};

#[path = "bot_ladder/legacy.rs"]
mod legacy;

#[derive(Clone, Copy)]
enum Side {
    Legacy,
    New(Difficulty),
}

impl Side {
    fn label(self) -> &'static str {
        match self {
            Side::Legacy => "OLD",
            Side::New(d) => d.label(),
        }
    }
}

enum Brain {
    Legacy(legacy::Bot),
    New(Bot),
}

impl Brain {
    fn new(side: Side, seed: u64) -> Self {
        match side {
            Side::Legacy => Brain::Legacy(legacy::Bot::new(seed)),
            Side::New(d) => Brain::New(Bot::with_difficulty(seed, d)),
        }
    }
    fn think(&mut self, w: &World, i: usize) -> PlayerInput {
        match self {
            Brain::Legacy(b) => b.think(w, i),
            Brain::New(b) => b.think(w, i),
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Tally {
    rounds: [u32; 2],
    saw_hits: [u32; 2],
    shots: [u32; 2],
    parries: [u32; 2],
    blocks: [u32; 2],
    dmg_taken: [f32; 2],
}

impl Tally {
    fn add(&mut self, o: &Tally, swap: bool) {
        for k in 0..2 {
            let j = if swap { 1 - k } else { k };
            self.rounds[k] += o.rounds[j];
            self.saw_hits[k] += o.saw_hits[j];
            self.shots[k] += o.shots[j];
            self.parries[k] += o.parries[j];
            self.blocks[k] += o.blocks[j];
            self.dmg_taken[k] += o.dmg_taken[j];
        }
    }
}

fn play(map: &ss_sim::map::Map, a: Side, b: Side, seed: u64, ticks: u32) -> Tally {
    let mut w = World::new(SimConfig { seed, players: 2, map: map.clone(), ..Default::default() });
    let mut brains = [Brain::new(a, seed * 2 + 1), Brain::new(b, seed * 2 + 2)];
    let mut t = Tally::default();
    let mut touching = [false; 2];
    let mut last_round = w.round;
    for _ in 0..ticks {
        let inputs = [brains[0].think(&w, 0), brains[1].think(&w, 1)];
        let scores = [w.players[0].score, w.players[1].score];
        let hp = [w.players[0].hp, w.players[1].hp];
        let alive = [w.players[0].alive, w.players[1].alive];
        let career = [w.career[0], w.career[1]];
        w.step(&inputs);
        for i in 0..2 {
            if alive[i] && w.players[i].hp < hp[i] {
                t.dmg_taken[i] += hp[i] - w.players[i].hp.max(0.0);
            }
            t.shots[i] += w.career[i].shots.saturating_sub(career[i].shots);
            t.parries[i] += w.career[i].parries.saturating_sub(career[i].parries);
            t.blocks[i] += w.career[i].blocks.saturating_sub(career[i].blocks);
        }
        w.visuals.clear();
        for i in 0..2 {
            if w.players[i].score > scores[i] {
                t.rounds[i] += 1;
            }
            let p = &w.players[i];
            let now = w.round_ticks as f32;
            let on = p.alive
                && matches!(w.phase, ss_sim::world::RoundPhase::Fighting)
                && w.map.saws.iter().any(|s| p.pos.distance(s.pos(now)) < s.radius + PLAYER_HALF.x);
            if on && !touching[i] {
                t.saw_hits[i] += 1;
                if std::env::var("LADDER_DEBUG").is_ok() {
                    let s = w.map.saws.iter().map(|s| s.pos(now)).min_by(|a, b| a.distance(p.pos).total_cmp(&b.distance(p.pos))).unwrap();
                    eprintln!(
                        "{} p{i} saw hit at {:.1},{:.1} vel {:.1},{:.1} grounded {} saw {:.1},{:.1} hp {:.0}",
                        w.map.name, p.pos.x, p.pos.y, p.vel.x, p.vel.y, p.grounded, s.x, s.y, p.hp
                    );
                }
            }
            touching[i] = on;
        }
        if w.round != last_round {
            last_round = w.round;
        }
        if matches!(w.phase, ss_sim::world::RoundPhase::MatchOver { .. }) {
            w = World::new(SimConfig { seed: seed ^ w.tick, players: 2, map: map.clone(), ..Default::default() });
        }
    }
    t
}

fn main() {
    let secs: u32 = std::env::args().nth(1).and_then(|v| v.parse().ok()).unwrap_or(90);
    let seeds: u64 = std::env::args().nth(2).and_then(|v| v.parse().ok()).unwrap_or(2);
    let maps = builtin_maps();
    let pairs = [
        (Side::Legacy, Side::New(Difficulty::Easy)),
        (Side::Legacy, Side::New(Difficulty::Normal)),
        (Side::New(Difficulty::Easy), Side::New(Difficulty::Normal)),
        (Side::New(Difficulty::Normal), Side::New(Difficulty::Hard)),
        (Side::New(Difficulty::Hard), Side::New(Difficulty::Expert)),
        (Side::Legacy, Side::New(Difficulty::Hard)),
        (Side::New(Difficulty::Normal), Side::New(Difficulty::Expert)),
    ];
    let only = std::env::var("LADDER_PAIR").ok().and_then(|v| v.parse::<usize>().ok());
    for (k, (a, b)) in pairs.into_iter().enumerate() {
        if only.is_some_and(|o| o != k) {
            continue;
        }
        let mut total = Tally::default();
        let mut per_map = Vec::new();
        for m in &maps {
            let mut mt = Tally::default();
            for s in 0..seeds {
                // Play both sides of the map.
                let x = play(m, a, b, 100 + s, secs * 120);
                let y = play(m, b, a, 200 + s, secs * 120);
                mt.add(&x, false);
                mt.add(&y, true);
            }
            total.add(&mt, false);
            per_map.push((m.name.clone(), mt));
        }
        let n = (total.rounds[0] + total.rounds[1]).max(1) as f32;
        println!(
            "{:>6} vs {:<6}  rounds {:>4}-{:<4} ({:>3.0}% for {})   saw hits {} vs {}",
            a.label(),
            b.label(),
            total.rounds[0],
            total.rounds[1],
            100.0 * total.rounds[1] as f32 / n,
            b.label(),
            total.saw_hits[0],
            total.saw_hits[1]
        );
        println!(
            "                  shots {} vs {}, parries {} vs {}, blocks {} vs {}, damage taken {:.0} vs {:.0}",
            total.shots[0],
            total.shots[1],
            total.parries[0],
            total.parries[1],
            total.blocks[0],
            total.blocks[1],
            total.dmg_taken[0],
            total.dmg_taken[1]
        );
        if std::env::var("LADDER_MAPS").is_ok() {
            for (name, mt) in per_map {
                println!("    {:<14} {:>3}-{:<3}  saws {} vs {}", name, mt.rounds[0], mt.rounds[1], mt.saw_hits[0], mt.saw_hits[1]);
            }
        }
    }
}
