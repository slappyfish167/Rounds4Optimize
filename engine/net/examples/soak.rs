//! Netplay soak: N peers (default 2) on a simulated lossy link with a bullet-hell
//! stress scene. Prints rollback counts, per-update cost and checks that nothing
//! desyncs. All peers share one thread, so each number is one peer's cost.
//!
//!   cargo run --release -p ss_net --example soak -- [bullets] [latency_ms] [loss] [seconds] [rollback_interval] [players]

use std::time::Instant;

use ss_net::{CHECK_INTERVAL, Config, Link, Session, SimNet, State};
use ss_sim::bot::Bot;
use ss_sim::{SimConfig, StressConfig, World};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bullets: u32 = a.first().and_then(|v| v.parse().ok()).unwrap_or(30_000);
    let latency: u32 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(60);
    let loss: f32 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.05);
    let secs: u64 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(30);
    let interval: u32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(2);
    let players: u8 = a.get(5).and_then(|v| v.parse().ok()).unwrap_or(2);
    let n = players as usize;

    let net = SimNet::new(n, Link { latency_ms: latency, jitter_ms: latency / 4, loss, dup: 0.02 }, 7);
    let mk = || {
        World::new(SimConfig {
            seed: 3,
            players,
            stress: Some(StressConfig { target: bullets as usize, rate: 3_000, invulnerable: true }),
            ..Default::default()
        })
    };
    let mut worlds: Vec<World> = (0..n).map(|_| mk()).collect();
    let mut sess: Vec<Session<_>> = (0..players)
        .map(|i| Session::new(Config { rollback_interval: interval, ..Config::new(players, i) }, net.endpoint(i), &worlds[i as usize]))
        .collect();
    let mut bots: Vec<Bot> = (0..n as u64).map(|i| Bot::new(1 + i)).collect();
    let mut cost: Vec<Vec<f32>> = vec![Vec::new(); n];
    let mut sums: Vec<Vec<(u32, u64)>> = vec![Vec::new(); n];
    for i in 0..secs * 120 {
        let now = i * 1000 / 120;
        net.advance_to(now);
        for p in 0..n {
            if sess[p].should_wait() {
                sess[p].pump(now);
                continue;
            }
            let input = bots[p].think(&worlds[p], p);
            let t = Instant::now();
            sess[p].update(&mut worlds[p], input, now, &mut |w| w.visuals.clear());
            cost[p].push(t.elapsed().as_secs_f32() * 1e3);
            let f = sess[p].confirmed_frame() / CHECK_INTERVAL * CHECK_INTERVAL;
            if let Some(s) = sess[p].checkpoint(f)
                && sums[p].last().is_none_or(|(g, _)| *g != f)
            {
                sums[p].push((f, s));
            }
        }
    }
    let mut all: Vec<f32> = Vec::new();
    for p in 0..n {
        all.extend_from_slice(&cost[p]);
        if n > 4 && p != 0 && p != n - 1 {
            continue; // big lobbies: first and last peer, then the aggregate
        }
        let mut c = cost[p].clone();
        c.sort_by(|a, b| a.total_cmp(b));
        let avg = c.iter().sum::<f32>() / c.len() as f32;
        let st = sess[p].stats();
        println!(
            "peer {p}: {} bullets live, {} updates: avg {:.3} ms, p99 {:.3} ms, max {:.3} ms | rollbacks {} (max depth {}, resim ticks {}), stalls {}, state {:?}",
            worlds[p].projectiles.len(),
            c.len(),
            avg,
            c[c.len() * 99 / 100],
            c[c.len() - 1],
            st.rollbacks,
            st.max_rollback,
            st.resimulated,
            st.stalled_ticks,
            sess[p].state()
        );
    }
    all.sort_by(|a, b| a.total_cmp(b));
    let total_rb: u64 = sess.iter().map(|s| s.stats().rollbacks).sum();
    let total_resim: u64 = sess.iter().map(|s| s.stats().resimulated).sum();
    let stalls: u64 = sess.iter().map(|s| s.stats().stalled_ticks).sum();
    println!(
        "all {n} peers: avg {:.3} ms, p99 {:.3} ms, max {:.3} ms | rollbacks {total_rb}, resim ticks {total_resim}, stalls {stalls}",
        all.iter().sum::<f32>() / all.len() as f32,
        all[all.len() * 99 / 100],
        all[all.len() - 1]
    );
    // Every peer's final checkpoints against peer 0's.
    let (mut common, mut bad) = (0, 0);
    for q in 1..n {
        common += sums[0].iter().filter(|(f, s)| sums[q].iter().any(|(g, t)| g == f && t == s)).count();
        bad += sums[0].iter().filter(|(f, s)| sums[q].iter().any(|(g, t)| g == f && t != s)).count();
    }
    println!("{common} identical checkpoints, {bad} mismatching");
    assert!(bad == 0 && sess.iter().all(|s| s.state() == State::Running), "desync");
}
