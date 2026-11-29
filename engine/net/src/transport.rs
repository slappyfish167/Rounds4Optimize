//! Datagram transports. The session only needs "send these bytes to player N" and
//! "give me the next datagram"; everything else (UDP, a simulated lossy network)
//! lives behind this trait.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::rc::Rc;

pub trait Transport {
    /// Best-effort send to player `peer`. May drop silently.
    fn send(&mut self, peer: u8, data: &[u8]);
    /// Next received datagram, replacing the contents of `buf`; returns the sender's player index.
    fn recv(&mut self, buf: &mut Vec<u8>) -> Option<u8>;
}

impl Transport for Box<dyn Transport> {
    fn send(&mut self, peer: u8, data: &[u8]) {
        (**self).send(peer, data)
    }
    fn recv(&mut self, buf: &mut Vec<u8>) -> Option<u8> {
        (**self).recv(buf)
    }
}

// ------------------------------------------------------------------------ UDP

/// UDP between known peers. `peers[i]` is player `i`'s address (None for ourselves
/// or players not known yet). Datagrams from other addresses are dropped.
pub struct UdpTransport {
    pub socket: UdpSocket,
    pub peers: Vec<Option<SocketAddr>>,
    scratch: Vec<u8>,
}

impl UdpTransport {
    pub fn bind(addr: &str) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(Self { socket, peers: Vec::new(), scratch: vec![0; crate::lobby::MAX_DATAGRAM] })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.socket.local_addr().expect("bound socket")
    }

    /// Raw receive with the source address (lobby handshake).
    pub fn recv_from(&mut self, buf: &mut Vec<u8>) -> Option<SocketAddr> {
        match self.socket.recv_from(&mut self.scratch) {
            Ok((n, from)) => {
                buf.clear();
                buf.extend_from_slice(&self.scratch[..n]);
                Some(from)
            }
            Err(_) => None,
        }
    }

    pub fn send_to(&self, addr: SocketAddr, data: &[u8]) {
        let _ = self.socket.send_to(data, addr);
    }
}

impl Transport for UdpTransport {
    fn send(&mut self, peer: u8, data: &[u8]) {
        if let Some(Some(a)) = self.peers.get(peer as usize) {
            let _ = self.socket.send_to(data, a);
        }
    }

    fn recv(&mut self, buf: &mut Vec<u8>) -> Option<u8> {
        loop {
            let from = self.recv_from(buf)?;
            if let Some(i) = self.peers.iter().position(|p| *p == Some(from)) {
                return Some(i as u8);
            }
            // Unknown sender: ignore and keep draining.
        }
    }
}

// ------------------------------------------------------------ simulated network

/// Link conditions for [`SimNet`] (one direction).
#[derive(Clone, Copy, Debug)]
pub struct Link {
    /// Base one-way latency (ms).
    pub latency_ms: u32,
    /// Extra random latency 0..=jitter (ms). Different per packet, so packets reorder.
    pub jitter_ms: u32,
    /// Probability a packet is lost.
    pub loss: f32,
    /// Probability a packet is delivered twice.
    pub dup: f32,
}

impl Link {
    pub const PERFECT: Link = Link { latency_ms: 0, jitter_ms: 0, loss: 0.0, dup: 0.0 };
    pub fn new(latency_ms: u32, jitter_ms: u32, loss: f32) -> Self {
        Self { latency_ms, jitter_ms, loss, dup: 0.0 }
    }
}

struct InFlight {
    to: u8,
    from: u8,
    due: u64,
    data: Vec<u8>,
}

struct NetInner {
    now_ms: u64,
    rng: u64,
    link: Link,
    /// Per ordered pair (from, to) override; `None` = use `link`.
    overrides: Vec<((u8, u8), Link)>,
    flight: Vec<InFlight>,
    inbox: Vec<VecDeque<(u8, Vec<u8>)>>,
    /// Partition: while `Some(until)`, everything is dropped.
    blackout_until: u64,
    pub sent: u64,
    pub delivered: u64,
    pub dropped: u64,
}

impl NetInner {
    fn rnd(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// A deterministic in-process network with latency, jitter (reordering), loss and
/// duplication on a *virtual* clock: the tool for testing netcode without sockets.
#[derive(Clone)]
pub struct SimNet(Rc<RefCell<NetInner>>);

pub struct SimEndpoint {
    net: SimNet,
    me: u8,
}

impl SimNet {
    pub fn new(players: usize, link: Link, seed: u64) -> Self {
        Self(Rc::new(RefCell::new(NetInner {
            now_ms: 0,
            rng: seed | 1,
            link,
            overrides: Vec::new(),
            flight: Vec::new(),
            inbox: (0..players).map(|_| VecDeque::new()).collect(),
            blackout_until: 0,
            sent: 0,
            delivered: 0,
            dropped: 0,
        })))
    }

    pub fn endpoint(&self, me: u8) -> SimEndpoint {
        SimEndpoint { net: self.clone(), me }
    }

    pub fn set_link(&self, link: Link) {
        self.0.borrow_mut().link = link;
    }

    pub fn set_pair(&self, from: u8, to: u8, link: Link) {
        let mut n = self.0.borrow_mut();
        n.overrides.retain(|(k, _)| *k != (from, to));
        n.overrides.push(((from, to), link));
    }

    /// Drop everything sent until the virtual clock reaches `until_ms`.
    pub fn blackout_until(&self, until_ms: u64) {
        self.0.borrow_mut().blackout_until = until_ms;
    }

    pub fn now_ms(&self) -> u64 {
        self.0.borrow().now_ms
    }

    /// Advance the virtual clock and deliver everything that is due.
    pub fn advance_to(&self, now_ms: u64) {
        let mut n = self.0.borrow_mut();
        n.now_ms = now_ms;
        let mut i = 0;
        while i < n.flight.len() {
            if n.flight[i].due <= now_ms {
                let f = n.flight.swap_remove(i);
                n.delivered += 1;
                n.inbox[f.to as usize].push_back((f.from, f.data));
            } else {
                i += 1;
            }
        }
    }

    pub fn stats(&self) -> (u64, u64, u64) {
        let n = self.0.borrow();
        (n.sent, n.delivered, n.dropped)
    }
}

impl Transport for SimEndpoint {
    fn send(&mut self, peer: u8, data: &[u8]) {
        let mut n = self.net.0.borrow_mut();
        n.sent += 1;
        let link = n.overrides.iter().find(|(k, _)| *k == (self.me, peer)).map_or(n.link, |(_, l)| *l);
        if n.now_ms < n.blackout_until || n.rnd() < link.loss || peer as usize >= n.inbox.len() {
            n.dropped += 1;
            return;
        }
        let copies = if n.rnd() < link.dup { 2 } else { 1 };
        for _ in 0..copies {
            let jitter = (n.rnd() * (link.jitter_ms as f32 + 1.0)) as u64;
            let due = n.now_ms + link.latency_ms as u64 + jitter;
            n.flight.push(InFlight { to: peer, from: self.me, due, data: data.to_vec() });
        }
    }

    fn recv(&mut self, buf: &mut Vec<u8>) -> Option<u8> {
        let mut n = self.net.0.borrow_mut();
        let (from, data) = n.inbox[self.me as usize].pop_front()?;
        buf.clear();
        buf.extend_from_slice(&data);
        Some(from)
    }
}

/// A shared virtual clock for tests.
#[derive(Clone, Default)]
pub struct Clock(pub Rc<Cell<u64>>);
