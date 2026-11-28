//! Netplay glue for the game binary: a rollback [`Session`] driving the local
//! world, VFX dedupe for re-simulated ticks, an optional in-process opponent over
//! a simulated lossy network (`--net-sim`), and the overlay lines.

use std::time::Instant;

use ss_net::lobby::{Client, ClientStatus, Host, HostStatus, SIM_VERSION, Setup};
use ss_net::transport::Link;
use ss_net::{Config, Session, SimNet, State, Transport};
use ss_sim::bot::Bot;
use ss_sim::events::VisualEvent;
use ss_sim::{PlayerInput, World};
use ss_vfx::EventDedupe;

/// How the match is connected.
#[derive(Clone, Debug)]
pub enum NetMode {
    Host {
        port: u16,
        players: u8,
    },
    Join {
        addr: String,
    },
    /// Opponent(s) in this process, bots over a simulated link: for solo testing and demos.
    Sim {
        players: u8,
        link: Link,
    },
}

struct SimPeer {
    world: World,
    sess: Session<Box<dyn Transport>>,
    bot: Bot,
}

pub struct NetPlay {
    pub sess: Session<Box<dyn Transport>>,
    pub me: u8,
    started: Instant,
    pub dedupe: EventDedupe,
    scratch: Vec<VisualEvent>,
    sim: Option<(SimNet, Vec<SimPeer>, Link)>,
    last_state: State,
    /// Set when the session ends (desync / disconnect) so the UI can say so once.
    pub ended: Option<String>,
}

impl NetPlay {
    fn new(sess: Session<Box<dyn Transport>>, me: u8) -> Self {
        Self {
            sess,
            me,
            started: Instant::now(),
            dedupe: EventDedupe::new(1 << 15),
            scratch: Vec::with_capacity(1024),
            sim: None,
            last_state: State::Running,
            ended: None,
        }
    }

    pub fn from_transport(transport: Box<dyn Transport>, me: u8, setup: &Setup, world: &World) -> Self {
        let mut cfg = Config::new(setup.players, me);
        cfg.input_delay = setup.input_delay;
        let mut sess = Session::new(cfg, transport, world);
        sess.record_inputs(false);
        Self::new(sess, me)
    }

    /// Local player 0 against `players - 1` bot peers over a simulated network.
    pub fn simulated(players: u8, link: Link, delay: u32, remote_worlds: Vec<World>, world: &World) -> Self {
        let net = SimNet::new(players as usize, link, 0xC0FFEE);
        let mut cfg = Config::new(players, 0);
        cfg.input_delay = delay;
        let sess = Session::new(cfg, Box::new(net.endpoint(0)) as Box<dyn Transport>, world);
        let peers = (1..players)
            .zip(remote_worlds)
            .map(|(i, w)| {
                let mut c = Config::new(players, i);
                c.input_delay = delay;
                let sess = Session::new(c, Box::new(net.endpoint(i)) as Box<dyn Transport>, &w);
                SimPeer { world: w, sess, bot: Bot::new(0xB07 + i as u64) }
            })
            .collect();
        let mut s = Self::new(sess, 0);
        s.sim = Some((net, peers, link));
        s
    }

    /// Advance one 120 Hz tick. `sink` sees the world after every simulated step and its
    /// new visual events. Visual events of every simulated step (including
    /// re-simulated ones) go to `sink` once: ids already seen are skipped.
    pub fn tick(&mut self, world: &mut World, local: PlayerInput, sink: &mut dyn FnMut(&World, &[VisualEvent])) {
        let now = self.started.elapsed().as_millis() as u64;
        self.tick_at(now, world, local, sink);
    }

    /// Like [`NetPlay::tick`] with an explicit clock (ms): headless runs use virtual time.
    pub fn tick_at(&mut self, now: u64, world: &mut World, local: PlayerInput, sink: &mut dyn FnMut(&World, &[VisualEvent])) {
        if let Some((net, peers, _)) = &mut self.sim {
            net.advance_to(now);
            for p in peers.iter_mut() {
                let me = p.sess.config().local as usize;
                if p.sess.should_wait() {
                    p.sess.pump(now);
                } else {
                    let input = p.bot.think(&p.world, me);
                    p.sess.update(&mut p.world, input, now, &mut |w| w.visuals.clear());
                }
            }
        }
        if self.sess.should_wait() {
            self.sess.pump(now);
        } else {
            let (dedupe, scratch) = (&mut self.dedupe, &mut self.scratch);
            self.sess.update(world, local, now, &mut |w| {
                scratch.clear();
                for e in w.visuals.as_slice() {
                    if dedupe.insert(e.id) {
                        scratch.push(*e);
                    }
                }
                sink(w, scratch);
                w.visuals.clear();
            });
        }
        let st = self.sess.state();
        if st != self.last_state {
            self.last_state = st;
            self.ended = match st {
                State::Running => None,
                State::Desynced { frame, local, remote, peer } => {
                    Some(format!("DESYNC with player {} at frame {frame} ({local:016x} vs {remote:016x})", peer + 1))
                }
                State::Disconnected { peer } => Some(format!("PLAYER {} DISCONNECTED", peer + 1)),
                State::Failed => Some("NETPLAY FAILED".into()),
            };
        }
    }

    /// Overlay lines.
    pub fn lines(&self) -> Vec<String> {
        let st = self.sess.stats();
        let rtt = (0..self.sess.config().players).filter(|&p| p != self.me).map(|p| self.sess.rtt_ms(p)).fold(0.0f32, f32::max);
        let mut v = vec![format!(
            "net: player {}/{}  rtt {:.0} ms  ahead {:+.1}  delay {}  rollbacks {} (max {}, resim {})  stalls {}",
            self.me + 1,
            self.sess.config().players,
            rtt,
            self.sess.frames_ahead(),
            self.sess.config().input_delay,
            st.rollbacks,
            st.max_rollback,
            st.resimulated,
            st.stalled_ticks
        )];
        if let Some((net, _, link)) = &self.sim {
            let (sent, delivered, dropped) = net.stats();
            v.push(format!(
                "net sim: {} ms +{} ms jitter, {:.0}% loss | sent {sent} delivered {delivered} dropped {dropped}",
                link.latency_ms,
                link.jitter_ms,
                link.loss * 100.0
            ));
        }
        v.push(format!(
            "net: confirmed frame {} / sim frame {}  dedupe skipped {}",
            self.sess.confirmed_frame(),
            self.sess.frame(),
            self.dedupe.rejected
        ));
        if let Some(e) = &self.ended {
            v.push(format!("! {e}"));
        }
        v
    }
}

/// Parse `LAT[,JITTER[,LOSS]]` (ms, ms, fraction or percent).
pub fn parse_link(s: &str) -> Option<Link> {
    let mut it = s.split(',');
    let latency_ms = it.next()?.trim().parse().ok()?;
    let jitter_ms = it.next().map_or(Some(latency_ms / 4), |v| v.trim().parse().ok())?;
    let loss: f32 = it.next().map_or(Some(0.0), |v| v.trim().trim_end_matches('%').parse().ok())?;
    let loss = if loss > 1.0 { loss / 100.0 } else { loss };
    Some(Link { latency_ms, jitter_ms, loss: loss.clamp(0.0, 0.9), dup: 0.02 })
}

/// Blocking lobby for `--host` / `--join` (console feedback; Ctrl-C cancels).
/// Returns the transport, our player index and the shared setup.
pub fn lobby(
    mode: &NetMode,
    mod_hash: u64,
    make_setup: &dyn Fn() -> Setup,
    check: &mut dyn FnMut(&Setup) -> u64,
) -> Result<(Box<dyn Transport>, u8, Setup), String> {
    match mode {
        NetMode::Host { port, players } => {
            let mut setup = make_setup();
            setup.players = *players;
            setup.initial_checksum = check(&setup);
            let mut host =
                Host::new(&format!("0.0.0.0:{port}"), setup.clone(), mod_hash).map_err(|e| format!("cannot listen on port {port}: {e}"))?;
            println!("hosting on {} for {} players (sim v{SIM_VERSION}, mod hash {mod_hash:016x}); waiting...", host.local_addr(), players);
            let mut last = usize::MAX;
            let mut shown = 0;
            loop {
                match host.poll() {
                    HostStatus::Waiting { joined, needed } => {
                        if joined != last {
                            println!("  {joined}/{needed} players joined");
                            last = joined;
                        }
                    }
                    HostStatus::Ready => break,
                    HostStatus::Failed(e) => return Err(e),
                }
                for r in host.rejected.iter().skip(shown) {
                    println!("  refused: {r}");
                }
                shown = host.rejected.len();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let (t, me) = host.finish();
            Ok((Box::new(t), me, setup))
        }
        NetMode::Join { addr } => {
            let mut c = Client::connect(addr, mod_hash).map_err(|e| format!("cannot connect to {addr}: {e}"))?;
            println!("joining {addr} (sim v{SIM_VERSION}, mod hash {mod_hash:016x})...");
            let t0 = Instant::now();
            loop {
                match c.poll() {
                    ClientStatus::Welcomed(i, setup) => {
                        println!("  welcome: you are player {}, {} players, map {:?}", i + 1, setup.players, setup.map);
                        c.confirm(check(&setup))?;
                    }
                    ClientStatus::Rejected(why) => return Err(format!("refused: {why}")),
                    ClientStatus::Ready => break,
                    ClientStatus::Connecting | ClientStatus::Waiting => {}
                }
                if t0.elapsed().as_secs() > 60 {
                    return Err("timed out waiting for the host".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let (t, me, setup) = c.finish().ok_or("lobby ended without a roster")?;
            Ok((Box::new(t), me, setup))
        }
        NetMode::Sim { .. } => Err("not a network lobby".into()),
    }
}
