//! Real sockets on loopback: lobby handshake (including refusals) and a short
//! rollback match between two threads.

use std::time::{Duration, Instant};

use ss_net::lobby::{Client, ClientStatus, Host, HostStatus, Setup};
use ss_net::{Config, Session, State};
use ss_sim::bot::Bot;
use ss_sim::{SimConfig, World};

fn world(setup: &Setup) -> World {
    World::new(SimConfig {
        seed: setup.seed,
        players: setup.players,
        ruleset: setup.ruleset,
        card_filter: setup.card_filter.clone(),
        ..Default::default()
    })
}

fn setup() -> (Setup, u64) {
    let ruleset = ss_sim::Ruleset { rounds_to_win: 3, ..Default::default() };
    let mut s = Setup {
        seed: 4242,
        players: 2,
        input_delay: 3,
        map: "Foundry".into(),
        ruleset,
        initial_checksum: 0,
        card_filter: Default::default(),
    };
    s.initial_checksum = world(&s).checksum();
    (s, 0xFEED_FACE_CAFE_BEEF)
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let t0 = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn mismatched_mods_are_refused() {
    let (s, hash) = setup();
    let mut host = Host::new("127.0.0.1:0", s, hash).unwrap();
    let addr = host.local_addr();
    let mut client = Client::connect(&addr.to_string(), hash ^ 1).unwrap();
    let why = wait("rejection", || {
        host.poll();
        match client.poll() {
            ClientStatus::Rejected(w) => Some(w),
            _ => None,
        }
    });
    assert!(why.contains("mod set mismatch"), "{why}");
    assert!(host.rejected.iter().any(|r| r.contains("mod set")));
}

#[test]
fn looks_travel_with_join_and_start() {
    let (mut s, hash) = setup();
    s.players = 3;
    s.initial_checksum = world(&s).checksum();
    let mut host = Host::new("127.0.0.1:0", s.clone(), hash).unwrap();
    host.set_look(vec![1, 0]);
    let addr = host.local_addr().to_string();
    let mut a = Client::connect(&addr, hash).unwrap();
    a.set_look(vec![1, 2, 3, 4]);
    // `b` sends nothing (like an older build); oversized blobs are dropped, not refused.
    let mut b = Client::connect(&addr, hash).unwrap();
    b.set_look(vec![7; 400]);
    let mut idx = [0u8; 2];
    wait("both ready", || {
        let hs = host.poll();
        let mut ready = 0;
        for (k, c) in [&mut a, &mut b].into_iter().enumerate() {
            match c.poll() {
                ClientStatus::Welcomed(i, st) => {
                    idx[k] = i;
                    c.confirm(st.initial_checksum).unwrap();
                }
                ClientStatus::Ready => ready += 1,
                ClientStatus::Rejected(w) => panic!("refused: {w}"),
                _ => {}
            }
        }
        (hs == HostStatus::Ready && ready == 2).then_some(())
    });
    let mut want = vec![Vec::new(); 3];
    want[0] = vec![1, 0];
    want[idx[0] as usize] = vec![1, 2, 3, 4];
    assert_eq!(host.looks(), want);
    assert_eq!(a.looks(), want);
    assert_eq!(b.looks(), want);
}

#[test]
fn udp_lobbies_allow_two_to_eight_players() {
    let (mut s, hash) = setup();
    for players in [1u8, 9, 16] {
        s.players = players;
        let err = Host::new("127.0.0.1:0", s.clone(), hash).err().expect("refused");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains(&format!("plain-UDP matches allow 2 to 8 players, not {players}")), "{err}");
    }
    assert!(Host::new("127.0.0.1:0", Setup { players: 9, ..s.clone() }, hash).err().unwrap().to_string().contains("Steam"));
}

#[test]
fn eight_player_udp_lobby_fills_and_starts() {
    let (mut s, hash) = setup();
    s.players = 8;
    s.initial_checksum = world(&s).checksum();
    let mut host = Host::new("127.0.0.1:0", s.clone(), hash).unwrap();
    let addr = host.local_addr().to_string();
    let mut clients: Vec<Client> = (0..7).map(|_| Client::connect(&addr, hash).unwrap()).collect();
    let mut idx = vec![0u8; 7];
    let mut confirmed = [false; 7];
    wait("eight players ready", || {
        let hs = host.poll();
        let mut ready = 0;
        for (k, c) in clients.iter_mut().enumerate() {
            match c.poll() {
                ClientStatus::Welcomed(i, st) => {
                    assert_eq!(st, s);
                    idx[k] = i;
                }
                ClientStatus::Ready => ready += 1,
                ClientStatus::Rejected(w) => panic!("client {k} refused: {w}"),
                _ => {}
            }
            if idx[k] != 0 && !confirmed[k] {
                c.confirm(s.initial_checksum).unwrap();
                confirmed[k] = true;
            }
        }
        (hs == HostStatus::Ready && ready == 7).then_some(())
    });
    idx.sort_unstable();
    assert_eq!(idx, (1..8).collect::<Vec<u8>>(), "every client got its own slot");
    // A ninth player is turned away.
    let mut late = Client::connect(&addr, hash).unwrap();
    let why = wait("full", || {
        host.poll();
        match late.poll() {
            ClientStatus::Rejected(w) => Some(w),
            _ => None,
        }
    });
    assert!(why.contains("full"), "{why}");
}

#[test]
fn initial_state_mismatch_is_refused_by_the_client() {
    let (s, hash) = setup();
    let mut host = Host::new("127.0.0.1:0", s.clone(), hash).unwrap();
    let mut client = Client::connect(&host.local_addr().to_string(), hash).unwrap();
    let got = wait("welcome", || {
        host.poll();
        match client.poll() {
            ClientStatus::Welcomed(i, st) => Some((i, st)),
            _ => None,
        }
    });
    assert_eq!(got.0, 1);
    assert_eq!(got.1, s);
    assert!(client.confirm(s.initial_checksum ^ 1).unwrap_err().contains("initial state mismatch"));
    // A refused client reports the reason and the host forgets it.
    assert!(matches!(client.poll(), ClientStatus::Rejected(_)));
}

#[test]
fn welcome_carries_the_card_filter() {
    let (mut s, hash) = setup();
    s.card_filter.set_group(ss_sim::card_filter::CardGroup::Universal, false);
    for id in ["core:berserker", "core:minelayer", "parry:mirror_split"] {
        s.card_filter.set_card(id, false);
    }
    s.initial_checksum = world(&s).checksum();
    let mut host = Host::new("127.0.0.1:0", s.clone(), hash).unwrap();
    let mut client = Client::connect(&host.local_addr().to_string(), hash).unwrap();
    let (_, got) = wait("welcome", || {
        host.poll();
        match client.poll() {
            ClientStatus::Welcomed(i, st) => Some((i, st)),
            _ => None,
        }
    });
    assert_eq!(got.card_filter.disabled_groups, s.card_filter.disabled_groups);
    assert_eq!(got.card_filter.disabled_cards.len(), 3);
    // The client's world, built from the received setup, passes the initial-state check;
    // a client that ignored the filter would not.
    client.confirm(world(&got).checksum()).unwrap();
    let plain = Setup { card_filter: Default::default(), ..got };
    assert_ne!(world(&plain).checksum(), s.initial_checksum);
}

#[test]
fn handshake_then_real_match_over_udp() {
    let (s, hash) = setup();
    let host_setup = s.clone();
    let (addr_tx, addr_rx) = std::sync::mpsc::channel();

    let host_thread = std::thread::spawn(move || {
        let mut host = Host::new("127.0.0.1:0", host_setup.clone(), hash).unwrap();
        addr_tx.send(host.local_addr()).unwrap();
        wait("clients", || (host.poll() == HostStatus::Ready).then_some(()));
        let (transport, me) = host.finish();
        play(transport, me, &host_setup)
    });
    let addr = addr_rx.recv().unwrap();
    let client_thread = std::thread::spawn(move || {
        let mut c = Client::connect(&addr.to_string(), hash).unwrap();
        let setup = wait("welcome", || match c.poll() {
            ClientStatus::Welcomed(_, s) => Some(s),
            _ => None,
        });
        c.confirm(world(&setup).checksum()).expect("initial state matches");
        wait("start", || (c.poll() == ClientStatus::Ready).then_some(()));
        let (transport, me, setup) = c.finish().unwrap();
        play(transport, me, &setup)
    });
    let a = host_thread.join().unwrap();
    let b = client_thread.join().unwrap();
    assert!(a.0 == State::Running && b.0 == State::Running, "{:?} {:?}", a.0, b.0);
    assert!(a.1 > 300 && b.1 > 300, "confirmed {} / {}", a.1, b.1);
    // Same checkpoint sums at every common frame.
    let mut common = 0;
    for (f, sa) in &a.2 {
        if let Some((_, sb)) = b.2.iter().find(|(g, _)| g == f) {
            assert_eq!(sa, sb, "checkpoint {f}");
            common += 1;
        }
    }
    assert!(common >= 5, "{common} common checkpoints");
}

fn play(transport: ss_net::UdpTransport, me: u8, setup: &Setup) -> (State, u32, Vec<(u32, u64)>) {
    let mut w = world(setup);
    let mut cfg = Config::new(setup.players, me);
    cfg.input_delay = setup.input_delay;
    let mut sess = Session::new(cfg, transport, &w);
    let mut bot = Bot::new(5 + me as u64);
    let t0 = Instant::now();
    let mut sums = Vec::new();
    let mut tick = 0u64;
    while t0.elapsed() < Duration::from_secs(4) {
        let now = t0.elapsed().as_millis() as u64;
        // Fixed 120 Hz pacing.
        if now * 120 / 1000 >= tick {
            tick += 1;
            if sess.should_wait() {
                sess.pump(now);
            } else {
                let input = bot.think(&w, me as usize);
                sess.update(&mut w, input, now, &mut |w| w.visuals.clear());
            }
            let f = sess.confirmed_frame() / ss_net::CHECK_INTERVAL * ss_net::CHECK_INTERVAL;
            if f > 0
                && let Some(s) = sess.checkpoint(f)
                && sums.last().is_none_or(|(g, _)| *g != f)
            {
                sums.push((f, s));
            }
        } else {
            std::thread::sleep(Duration::from_micros(500));
        }
    }
    (sess.state(), sess.confirmed_frame(), sums)
}
