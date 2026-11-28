//! Rollback sessions over a simulated lossy network (virtual clock, deterministic).

use std::collections::BTreeMap;

use ss_net::transport::SimEndpoint;
use ss_net::{CHECK_INTERVAL, Config, Link, Session, SimNet, State};
use ss_sim::bot::Bot;
use ss_sim::{SimConfig, World};

struct Peer {
    world: World,
    sess: Session<SimEndpoint>,
    bot: Bot,
    local: usize,
    sums: BTreeMap<u32, u64>,
    visuals_seen: u64,
}

fn world(players: u8) -> World {
    World::new(SimConfig { seed: 77, players, ..Default::default() })
}

fn peers(players: u8, link: Link, seed: u64, delay: u32) -> (Vec<Peer>, SimNet) {
    let net = SimNet::new(players as usize, link, seed);
    let v = (0..players)
        .map(|i| {
            let w = world(players);
            let mut cfg = Config::new(players, i);
            cfg.input_delay = delay;
            let mut sess = Session::new(cfg, net.endpoint(i), &w);
            sess.record_inputs(true);
            Peer { world: w, sess, bot: Bot::new(100 + i as u64), local: i as usize, sums: BTreeMap::new(), visuals_seen: 0 }
        })
        .collect();
    (v, net)
}

/// Run `ms` of virtual time at 120 Hz. Returns ticks simulated per peer.
fn run(ps: &mut [Peer], net: &SimNet, ms: u64) -> Vec<u32> {
    let mut stepped = vec![0u32; ps.len()];
    let iters = ms * 120 / 1000;
    for i in 0..iters {
        let now = i * 1000 / 120;
        net.advance_to(now);
        for (k, p) in ps.iter_mut().enumerate() {
            if p.sess.state() != State::Running {
                continue;
            }
            if p.sess.should_wait() {
                p.sess.pump(now);
                continue;
            }
            let input = p.bot.think(&p.world, p.local);
            let mut seen = 0;
            let info = p.sess.update(&mut p.world, input, now, &mut |w| {
                seen += w.visuals.len() as u64;
                w.visuals.clear();
            });
            p.visuals_seen += seen;
            stepped[k] += info.stepped as u32;
            // Remember final checkpoints as they appear.
            let f = p.sess.confirmed_frame() / CHECK_INTERVAL * CHECK_INTERVAL;
            for ff in [f.saturating_sub(CHECK_INTERVAL), f] {
                if ff > 0
                    && let Some(s) = p.sess.checkpoint(ff)
                {
                    p.sums.insert(ff, s);
                }
            }
        }
    }
    stepped
}

/// Replays peer 0's confirmed input log on a fresh world and compares every
/// checkpoint every peer recorded with the reference.
fn verify(ps: &[Peer], players: u8) -> u32 {
    let log_len = ps.iter().map(|p| p.sess.input_log().len()).min().unwrap();
    assert!(log_len > 300, "too little progress: {log_len} confirmed frames");
    // All peers agree on the confirmed input history.
    for p in ps {
        assert_eq!(&p.sess.input_log()[..log_len], &ps[0].sess.input_log()[..log_len], "confirmed inputs differ");
    }
    let mut w = world(players);
    let mut reference = BTreeMap::new();
    for (f, row) in ps[0].sess.input_log()[..log_len].iter().enumerate() {
        w.step(&row[..players as usize]);
        w.visuals.clear();
        if (f as u32 + 1).is_multiple_of(CHECK_INTERVAL) {
            reference.insert(f as u32 + 1, w.checksum());
        }
    }
    let mut compared = 0;
    for (i, p) in ps.iter().enumerate() {
        for (f, s) in &p.sums {
            if let Some(r) = reference.get(f) {
                assert_eq!(s, r, "peer {i} checkpoint {f} differs from the authoritative replay");
                compared += 1;
            }
        }
    }
    assert!(compared >= 4 * players as u32, "only {compared} checkpoints compared");
    log_len as u32
}

fn assert_running(ps: &[Peer]) {
    for (i, p) in ps.iter().enumerate() {
        assert_eq!(p.sess.state(), State::Running, "peer {i}: {:?}", p.sess.state());
    }
}

#[test]
fn perfect_network_needs_no_rollbacks() {
    let (mut ps, net) = peers(2, Link::PERFECT, 1, 3);
    let stepped = run(&mut ps, &net, 25_000);
    assert_running(&ps);
    assert!(stepped.iter().all(|&s| s > 2900), "{stepped:?}");
    for p in &ps {
        assert_eq!(p.sess.stats().rollbacks, 0, "no latency, no misprediction");
    }
    verify(&ps, 2);
}

#[test]
fn lossy_jittery_two_player() {
    // 60 ms one way, 25 ms jitter (reordering), 8% loss, some duplicates.
    let link = Link { latency_ms: 60, jitter_ms: 25, loss: 0.08, dup: 0.05 };
    let (mut ps, net) = peers(2, link, 2, 3);
    let stepped = run(&mut ps, &net, 40_000);
    assert_running(&ps);
    let st = ps[0].sess.stats();
    assert!(st.rollbacks > 50, "prediction was exercised: {st:?}");
    assert!(stepped.iter().all(|&s| s > 3000), "kept simulating: {stepped:?}");
    let n = verify(&ps, 2);
    eprintln!("2p lossy: {n} confirmed frames, stats {st:?}, rtt {:.0} ms", ps[0].sess.rtt_ms(1));
}

#[test]
fn four_players_terrible_network() {
    let link = Link { latency_ms: 90, jitter_ms: 40, loss: 0.15, dup: 0.05 };
    let (mut ps, net) = peers(4, link, 3, 3);
    run(&mut ps, &net, 40_000);
    assert_running(&ps);
    let n = verify(&ps, 4);
    eprintln!("4p terrible: {n} confirmed frames, stats {:?}", ps[0].sess.stats());
}

#[test]
fn eight_players_lossy_network() {
    // The plain-UDP cap: a full mesh of 8 peers, 60 ms + jitter, 5% loss.
    let link = Link { latency_ms: 60, jitter_ms: 20, loss: 0.05, dup: 0.02 };
    let (mut ps, net) = peers(8, link, 10, 3);
    let stepped = run(&mut ps, &net, 20_000);
    assert_running(&ps);
    assert!(stepped.iter().all(|&s| s > 1800), "kept simulating: {stepped:?}");
    let n = verify(&ps, 8);
    let st = ps[0].sess.stats();
    // Stalls only happen when some peer is more than max_prediction behind: with every
    // link under 100 ms that should stay rare even with 7 remote peers.
    let stall_pct = st.stalled_ticks as f32 * 100.0 / (stepped[0] as f32 + st.stalled_ticks as f32);
    assert!(stall_pct < 5.0, "stalled {stall_pct:.1}% of ticks: {st:?}");
    eprintln!("8p lossy: {n} confirmed frames, stalled {stall_pct:.2}%, stats {st:?}");
}

#[test]
fn sixteen_players_relay_network() {
    // The Steam relay cap: 16 peers, relayed latency (80 ms + jitter), 3% loss.
    let link = Link { latency_ms: 80, jitter_ms: 20, loss: 0.03, dup: 0.0 };
    let (mut ps, net) = peers(16, link, 11, 3);
    let stepped = run(&mut ps, &net, 12_000);
    assert_running(&ps);
    assert!(stepped.iter().all(|&s| s > 1000), "kept simulating: {stepped:?}");
    let n = verify(&ps, 16);
    let st = ps[0].sess.stats();
    let stall_pct = st.stalled_ticks as f32 * 100.0 / (stepped[0] as f32 + st.stalled_ticks as f32);
    eprintln!("16p relay: {n} confirmed frames, stalled {stall_pct:.2}%, stats {st:?}");
}

#[test]
fn asymmetric_links() {
    let (mut ps, net) = peers(2, Link::new(10, 2, 0.0), 4, 3);
    net.set_pair(0, 1, Link::new(150, 30, 0.02));
    run(&mut ps, &net, 30_000);
    assert_running(&ps);
    verify(&ps, 2);
}

#[test]
fn blackout_stalls_then_recovers() {
    let (mut ps, net) = peers(2, Link::new(40, 10, 0.0), 5, 3);
    run(&mut ps, &net, 3_000);
    net.blackout_until(net.now_ms() + 1_500);
    // `run` restarts its virtual clock at 0, so drive time manually from here.
    let mut now = net.now_ms();
    let mut stalled_seen = false;
    for _ in 0..(120 * 12) {
        now += 8;
        net.advance_to(now);
        for p in ps.iter_mut() {
            if p.sess.should_wait() {
                p.sess.pump(now);
                continue;
            }
            let input = p.bot.think(&p.world, p.local);
            p.sess.update(&mut p.world, input, now, &mut |w| w.visuals.clear());
        }
        stalled_seen |= ps[0].sess.stats().stalled_ticks > 0;
    }
    assert!(stalled_seen, "the sim stalls at the prediction limit during a blackout");
    assert_running(&ps);
    let confirmed = ps[0].sess.confirmed_frame();
    assert!(confirmed > 600, "and keeps going afterwards ({confirmed})");
    // No stall means no spiral: both peers are within a few frames of each other.
    let d = (ps[0].sess.frame() as i64 - ps[1].sess.frame() as i64).abs();
    assert!(d < 30, "frame gap {d}");
}

#[test]
fn desync_is_detected_by_both_peers() {
    let (mut ps, net) = peers(2, Link::PERFECT, 6, 3);
    run(&mut ps, &net, 4_000);
    // Corrupt one peer's state (what a nondeterminism bug would do).
    ps[1].world.players[0].hp -= 0.5;
    let mut now = net.now_ms();
    for _ in 0..(120 * 4) {
        now += 8;
        net.advance_to(now);
        for p in ps.iter_mut() {
            let input = p.bot.think(&p.world, p.local);
            p.sess.update(&mut p.world, input, now, &mut |w| w.visuals.clear());
        }
    }
    for (i, p) in ps.iter().enumerate() {
        match p.sess.state() {
            State::Desynced { frame, local, remote, peer } => {
                assert_ne!(local, remote);
                assert_eq!(peer as usize, 1 - i);
                assert!(frame % CHECK_INTERVAL == 0);
            }
            s => panic!("peer {i} did not detect the desync: {s:?}"),
        }
    }
}

#[test]
fn peer_timeout_is_reported() {
    let (mut ps, net) = peers(2, Link::new(20, 5, 0.0), 7, 3);
    run(&mut ps, &net, 2_000);
    // Peer 1 goes silent.
    let mut now = net.now_ms();
    for _ in 0..(120 * 8) {
        now += 8;
        net.advance_to(now);
        let p = &mut ps[0];
        let input = p.bot.think(&p.world, 0);
        p.sess.update(&mut p.world, input, now, &mut |w| w.visuals.clear());
    }
    assert_eq!(ps[0].sess.state(), State::Disconnected { peer: 1 });
}

#[test]
fn hostile_packets_are_ignored() {
    let (mut ps, net) = peers(2, Link::PERFECT, 8, 3);
    // Garbage and spoofed packets straight into peer 0's inbox.
    let mut evil = net.endpoint(1);
    use ss_net::Transport;
    let mut x = 99u64;
    for _ in 0..2000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let n = (x % 300) as usize;
        let junk: Vec<u8> = (0..n).map(|i| (x >> (i % 56)) as u8).collect();
        evil.send(0, &junk);
    }
    run(&mut ps, &net, 5_000);
    assert_running(&ps);
    assert!(ps[0].sess.stats().packets_bad > 0);
    verify(&ps, 2);
}

#[test]
fn visuals_during_rollback_have_stable_ids() {
    // Re-simulated ticks regenerate the same event ids, so VFX dedupe can skip them.
    use ss_vfx::EventDedupe;
    let link = Link { latency_ms: 70, jitter_ms: 30, loss: 0.05, dup: 0.0 };
    let (mut ps, net) = peers(2, link, 9, 3);
    let mut dd = EventDedupe::new(1 << 14);
    let (mut total, mut fresh) = (0u64, 0u64);
    let iters = 30_000u64 * 120 / 1000;
    for i in 0..iters {
        let now = i * 1000 / 120;
        net.advance_to(now);
        for (k, p) in ps.iter_mut().enumerate() {
            if p.sess.should_wait() {
                p.sess.pump(now);
                continue;
            }
            let input = p.bot.think(&p.world, p.local);
            p.sess.update(&mut p.world, input, now, &mut |w| {
                if k == 0 {
                    for e in w.visuals.as_slice() {
                        total += 1;
                        fresh += dd.insert(e.id) as u64;
                    }
                }
                w.visuals.clear();
            });
        }
    }
    let st = ps[0].sess.stats();
    assert!(st.rollbacks > 20 && total > 100);
    assert!(fresh < total, "some replayed events were recognised ({fresh}/{total})");
    eprintln!("visuals: {total} emitted, {fresh} new ({} replays skipped), rollbacks {}", total - fresh, st.rollbacks);
}
