//! Netplay soak: two peers on a simulated lossy link with a bullet-hell stress
//! scene. Prints rollback counts, per-update cost and checks that nothing desyncs.
//!
//!   cargo run --release -p ss_net --example soak -- [bullets] [latency_ms] [loss] [seconds] [rollback_interval]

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

    let net = SimNet::new(2, Link { latency_ms: latency, jitter_ms: latency / 4, loss, dup: 0.02 }, 7);
    let mk = || {
        World::new(SimConfig {
            seed: 3,
            players: 2,
            stress: Some(StressConfig { target: bullets as usize, rate: 3_000, invulnerable: true }),
            ..Default::default()
        })
    };
    let mut worlds = [mk(), mk()];
    let mut sess: Vec<Session<_>> = (0..2u8)
        .map(|i| Session::new(Config { rollback_interval: interval, ..Config::new(2, i) }, net.endpoint(i), &worlds[i as usize]))
        .collect();
    let mut bots = [Bot::new(1), Bot::new(2)];
    let mut cost: Vec<Vec<f32>> = vec![Vec::new(), Vec::new()];
    let mut sums: [Vec<(u32, u64)>; 2] = [Vec::new(), Vec::new()];
    for i in 0..secs * 120 {
        let now = i * 1000 / 120;
        net.advance_to(now);
        for p in 0..2 {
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
    for p in 0..2 {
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
    let common = sums[0].iter().filter(|(f, s)| sums[1].iter().any(|(g, t)| g == f && t == s)).count();
    let bad = sums[0].iter().filter(|(f, s)| sums[1].iter().any(|(g, t)| g == f && t != s)).count();
    println!("{common} identical checkpoints, {bad} mismatching");
    assert!(bad == 0 && sess.iter().all(|s| s.state() == State::Running), "desync");
}
