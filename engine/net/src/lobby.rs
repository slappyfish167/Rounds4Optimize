//! Host / join handshake over UDP.
//!
//! ```text
//! client                         host
//!   Join{sim_version, mod_hash} ->           (resent every 250 ms)
//!                              <- Welcome{index, setup}     or Reject{reason}
//!   (client builds the world from `setup` and compares the initial checksum)
//!                              <- Start{roster}             (resent until Ready)
//!   Ready ->
//! ```
//!
//! Cosmetics ride along outside the sim: `Join` may end with the player's look
//! (an opaque blob, at most [`MAX_LOOK`] bytes) and `Start` may end with every
//! player's look in roster order. Older builds simply don't read the tail, so the
//! format stays compatible; looks never enter the world or its checksum.
//!
//! The host verifies the **mod-set hash** and the **sim version**; the client
//! verifies the **initial state checksum** (it covers seed, map, cards, mods and
//! every sim constant). Any mismatch refuses the match with a readable reason
//! instead of letting it start and desync.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::time::Duration;
use web_time::Instant;

use ss_sim::CardFilter;
use ss_sim::card_filter::MAX_FILTER_CARDS;
use ss_sim::ruleset::{RULESET_BYTES, Ruleset};

use crate::transport::UdpTransport;
use crate::wire::{Kind, Reader, Writer};

/// Bump when sim behaviour changes in a way that breaks lockstep with older builds.
/// 3: 16-player cap (per-player state arrays, mod ABI 2) / `Ruleset` (in the Welcome packet and the
///    state checksum), teams, round timer (developed in parallel; never shipped as one build).
/// 4: both of the above merged.
/// 5: card categories and the host's card filter (in the Welcome packet and the state checksum),
///    stat order by card id, the `Recoil` action, 17 new cards.
/// 6: King of the Hill, Hot Potato, Survival, Last Stand and mod modes (mode state in the snapshot
///    and checksum, `Ruleset::mod_mode`, the Survival horde slots). Classic / Teams are unchanged.
/// 7: card classes (class cards in the pool, class gating and offer weights, the filter's class
///    groups in the Welcome packet), the `Hurt` / `Reload` / `Jump` triggers and `Haste`.
/// 8: smarter bots with difficulty levels (the Survival horde is a sim-side bot and follows the
///    HORDE SKILL rule), piercing and growing bullets (a `pierce` projectile column), body size,
///    regeneration, delayed damage, revives, `FreezeArea`, `Blink` and `Cloak` (cloaked players are
///    hidden from homing, zaps and bots). Card effects are hashed only when in use.
/// 11: movement and gun feel. Every shot pushes the shooter back, bullet hits knock harder and
///    pop the target up, speed above running pace carries, and holding jump floats at the apex.
/// 13: the API 1.7 card effects (bounce damage and seeking bounces, drilling, steered and
///    floor-hugging bullets, crits, silence, temporary HP, free blocks, pulls, following, harmful
///    and healing fields, pulse / still / last-bullet triggers). Hashed only when in use.
///    (12 is the tilted-blocks and open-arenas work, developed in parallel.)
pub const SIM_VERSION: u32 = 13;

/// How an online match's packets travel. Each route has its own player cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Plain UDP, peer to peer (full mesh, no NAT traversal).
    Udp,
    /// Steam Datagram Relay (NAT traversal, relayed routes).
    SteamRelay,
}

/// Plain-UDP cap: every peer must reach every other peer directly, which gets
/// unreliable beyond 8 behind home NATs (see GAMEMODES.md "Player cap 16").
pub const MAX_UDP_PLAYERS: u8 = 8;
/// Steam relay cap: the sim's full roster.
pub const MAX_RELAY_PLAYERS: u8 = ss_sim::MAX_PLAYERS as u8;

impl Route {
    pub const fn max_players(self) -> u8 {
        match self {
            Route::Udp => MAX_UDP_PLAYERS,
            Route::SteamRelay => MAX_RELAY_PLAYERS,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Route::Udp => "plain-UDP",
            Route::SteamRelay => "Steam",
        }
    }
}

/// Is `players` allowed for an online match over `route`? The error is a readable refusal.
pub fn check_players(players: u8, route: Route) -> Result<(), String> {
    let max = route.max_players();
    if (2..=max).contains(&players) {
        return Ok(());
    }
    let hint = match route {
        Route::Udp if players > max => format!(" (host through Steam for up to {MAX_RELAY_PLAYERS}, or play locally with bots)"),
        _ => String::new(),
    };
    Err(format!("{} matches allow 2 to {max} players, not {players}{hint}", route.name()))
}

/// Match parameters chosen by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub seed: u64,
    pub players: u8,
    pub input_delay: u32,
    pub map: String,
    /// The host's match rules (authoritative; clients build their world from them).
    pub ruleset: Ruleset,
    /// Checksum of the host's initial world (verified by every client).
    pub initial_checksum: u64,
    /// Cards / categories the host switched off. Card ids travel as hashes, so a
    /// client's copy holds `"#xxxxxxxx"` entries; it resolves to the same cards.
    pub card_filter: CardFilter,
}

fn put_filter(w: &mut Writer, f: &CardFilter) {
    let hashes = f.wire_hashes();
    w.u16(f.disabled_groups).u16(hashes.len() as u16);
    for h in hashes {
        w.u32(h);
    }
}

fn get_filter(r: &mut Reader) -> Option<CardFilter> {
    let cats = r.u16()?;
    let n = r.u16()? as usize;
    if n > MAX_FILTER_CARDS {
        return None;
    }
    let mut hashes = Vec::with_capacity(n);
    for _ in 0..n {
        hashes.push(r.u32()?);
    }
    Some(CardFilter::from_wire(cats, &hashes))
}

pub fn encode_ready(out: &mut Vec<u8>) {
    Writer::new(out).header(Kind::Ready);
}

/// Largest datagram a peer reads (`transport.rs` receive buffer). The Welcome packet must fit.
pub const MAX_DATAGRAM: usize = 2048;

/// Largest cosmetic look blob a player may send (the character creator's wire format
/// is smaller; longer blobs are dropped).
pub const MAX_LOOK: usize = 150;

fn put_look(w: &mut Writer, look: &[u8]) {
    let look = if look.len() <= MAX_LOOK { look } else { &[] };
    w.u8(look.len() as u8).bytes(look);
}

/// An optional trailing look: absent (older peers) reads as empty.
fn get_look(r: &mut Reader) -> Vec<u8> {
    let Some(n) = r.u8() else { return Vec::new() };
    if n as usize > MAX_LOOK {
        return Vec::new();
    }
    r.bytes(n as usize).map(|b| b.to_vec()).unwrap_or_default()
}

fn encode_welcome(out: &mut Vec<u8>, player: u8, s: &Setup) {
    let mut w = Writer::new(out);
    w.header(Kind::Welcome)
        .u8(player)
        .u8(s.players)
        .u64(s.seed)
        .u32(s.input_delay)
        .str(&s.map)
        .u64(s.initial_checksum)
        .bytes(&s.ruleset.encode());
    put_filter(&mut w, &s.card_filter);
}

fn encode_reject(out: &mut Vec<u8>, why: &str) {
    Writer::new(out).header(Kind::Reject).str(why);
}

fn put_addr(w: &mut Writer, a: Option<SocketAddr>) {
    match a {
        None => {
            w.u8(0);
        }
        Some(SocketAddr::V4(a)) => {
            w.u8(4).bytes(&a.ip().octets()).u16(a.port());
        }
        Some(SocketAddr::V6(a)) => {
            w.u8(6).bytes(&a.ip().octets()).u16(a.port());
        }
    }
}

fn get_addr(r: &mut Reader) -> Option<Option<SocketAddr>> {
    Some(match r.u8()? {
        0 => None,
        4 => {
            let o: [u8; 4] = r.bytes(4)?.try_into().ok()?;
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(o)), r.u16()?))
        }
        6 => {
            let o: [u8; 16] = r.bytes(16)?.try_into().ok()?;
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(o)), r.u16()?))
        }
        _ => return None,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum HostStatus {
    /// `joined` of `needed` clients have connected.
    Waiting { joined: usize, needed: usize },
    /// Everyone has acknowledged Start: call [`Host::finish`].
    Ready,
    /// Gave up (a client vanished before acknowledging).
    Failed(String),
}

pub struct Host {
    sock: UdpTransport,
    setup: Setup,
    mod_hash: u64,
    /// `clients[i]` is player `i + 1`.
    clients: Vec<SocketAddr>,
    acked: Vec<bool>,
    /// Cosmetic looks: the host's own, then one per client (empty = none sent).
    own_look: Vec<u8>,
    looks: Vec<Vec<u8>>,
    last_start: Option<Instant>,
    started_at: Option<Instant>,
    buf: Vec<u8>,
    out: Vec<u8>,
    /// Rejections sent (for the UI / tests).
    pub rejected: Vec<String>,
}

impl Host {
    /// Fails (`InvalidInput`, readable message) if `setup.players` is outside `2..=MAX_UDP_PLAYERS`.
    pub fn new(bind: &str, setup: Setup, mod_hash: u64) -> io::Result<Self> {
        check_players(setup.players, Route::Udp).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        Ok(Self {
            sock: UdpTransport::bind(bind)?,
            setup,
            mod_hash,
            clients: Vec::new(),
            acked: Vec::new(),
            own_look: Vec::new(),
            looks: Vec::new(),
            last_start: None,
            started_at: None,
            buf: Vec::new(),
            out: Vec::new(),
            rejected: Vec::new(),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.sock.local_addr()
    }

    /// The host's own cosmetic look (sent to every client with the roster).
    pub fn set_look(&mut self, look: Vec<u8>) {
        self.own_look = look;
    }

    /// Every player's look blob by player index (host first; empty = none).
    pub fn looks(&self) -> Vec<Vec<u8>> {
        std::iter::once(self.own_look.clone()).chain(self.looks.iter().cloned()).collect()
    }

    fn roster_packet(&mut self) {
        let mut w = Writer::new(&mut self.out);
        w.header(Kind::Start).u8(self.setup.players);
        put_addr(&mut w, None); // the host itself: clients use the address they dialled
        for c in &self.clients {
            put_addr(&mut w, Some(*c));
        }
        // Cosmetic tail: every player's look in roster order.
        put_look(&mut w, &self.own_look);
        for l in &self.looks {
            put_look(&mut w, l);
        }
    }

    /// Drive the handshake; call every few milliseconds.
    pub fn poll(&mut self) -> HostStatus {
        let needed = self.setup.players as usize - 1;
        while let Some(from) = self.sock.recv_from(&mut self.buf) {
            let buf = std::mem::take(&mut self.buf);
            let mut r = Reader::new(&buf);
            match r.header() {
                Some(Kind::Join) => self.on_join(from, &mut r),
                Some(Kind::Ready) => {
                    if let Some(i) = self.clients.iter().position(|c| *c == from) {
                        self.acked[i] = true;
                    }
                }
                Some(Kind::Reject) => {
                    if let Some(i) = self.clients.iter().position(|c| *c == from) {
                        let why = r.str().unwrap_or_default();
                        self.clients.remove(i);
                        self.acked.remove(i);
                        self.looks.remove(i);
                        self.last_start = None;
                        self.started_at = None;
                        self.rejected.push(format!("client left: {why}"));
                    }
                }
                _ => {}
            }
            self.buf = buf;
        }
        if self.clients.len() < needed {
            return HostStatus::Waiting { joined: self.clients.len(), needed };
        }
        let now = Instant::now();
        let t0 = *self.started_at.get_or_insert(now);
        if self.acked.iter().all(|a| *a) {
            return HostStatus::Ready;
        }
        if now.duration_since(t0) > Duration::from_secs(10) {
            return HostStatus::Failed("a client never acknowledged the start".into());
        }
        if self.last_start.is_none_or(|t| now.duration_since(t) > Duration::from_millis(200)) {
            self.roster_packet();
            for (i, c) in self.clients.iter().enumerate() {
                if !self.acked[i] {
                    self.sock.send_to(*c, &self.out);
                }
            }
            self.last_start = Some(now);
        }
        HostStatus::Waiting { joined: self.clients.len(), needed }
    }

    fn on_join(&mut self, from: SocketAddr, r: &mut Reader) {
        let (Some(ver), Some(hash)) = (r.u32(), r.u64()) else { return };
        let why = if ver != SIM_VERSION {
            Some(format!("sim version mismatch (host {SIM_VERSION}, you {ver})"))
        } else if hash != self.mod_hash {
            Some(format!("mod set mismatch (host {:016x}, you {hash:016x}): install the same mods", self.mod_hash))
        } else {
            None
        };
        if let Some(why) = why {
            encode_reject(&mut self.out, &why);
            self.sock.send_to(from, &self.out);
            self.rejected.push(why);
            return;
        }
        let look = get_look(r);
        let idx = match self.clients.iter().position(|c| *c == from) {
            Some(i) => {
                self.looks[i] = look;
                i
            }
            None if self.clients.len() < self.setup.players as usize - 1 => {
                self.clients.push(from);
                self.acked.push(false);
                self.looks.push(look);
                self.clients.len() - 1
            }
            None => {
                encode_reject(&mut self.out, "match is full");
                self.sock.send_to(from, &self.out);
                return;
            }
        };
        encode_welcome(&mut self.out, idx as u8 + 1, &self.setup);
        self.sock.send_to(from, &self.out);
    }

    /// Hand over the socket with every peer address set. Player 0 is the host.
    pub fn finish(self) -> (UdpTransport, u8) {
        let mut t = self.sock;
        t.peers = std::iter::once(None).chain(self.clients.iter().map(|c| Some(*c))).collect();
        (t, 0)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ClientStatus {
    Connecting,
    /// Got the setup; build the world and call [`Client::confirm`].
    Welcomed(u8, Setup),
    /// Waiting for the other players.
    Waiting,
    Ready,
    Rejected(String),
}

pub struct Client {
    sock: UdpTransport,
    host: SocketAddr,
    sim_version: u32,
    mod_hash: u64,
    last_join: Option<Instant>,
    welcomed: Option<(u8, Setup)>,
    reported: bool,
    /// The caller verified the initial state; only then do we acknowledge Start.
    confirmed: bool,
    roster: Option<Vec<Option<SocketAddr>>>,
    /// Our cosmetic look (sent with Join) and everyone's (from Start, by player index).
    look: Vec<u8>,
    looks: Vec<Vec<u8>>,
    rejected: Option<String>,
    buf: Vec<u8>,
    out: Vec<u8>,
}

impl Client {
    pub fn connect(host: &str, mod_hash: u64) -> io::Result<Self> {
        let host =
            host.to_socket_addrs()?.next().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "cannot resolve host address"))?;
        let bind = if host.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
        Ok(Self {
            sock: UdpTransport::bind(bind)?,
            host,
            sim_version: SIM_VERSION,
            mod_hash,
            last_join: None,
            welcomed: None,
            reported: false,
            confirmed: false,
            roster: None,
            look: Vec::new(),
            looks: Vec::new(),
            rejected: None,
            buf: Vec::new(),
            out: Vec::new(),
        })
    }

    pub fn poll(&mut self) -> ClientStatus {
        while let Some(from) = self.sock.recv_from(&mut self.buf) {
            if from != self.host {
                continue;
            }
            let buf = std::mem::take(&mut self.buf);
            let mut r = Reader::new(&buf);
            match r.header() {
                Some(Kind::Welcome) => {
                    if let (Some(idx), Some(players), Some(seed), Some(delay), Some(map), Some(sum), Some(rules), Some(card_filter)) =
                        (r.u8(), r.u8(), r.u64(), r.u32(), r.str(), r.u64(), r.bytes(RULESET_BYTES), get_filter(&mut r))
                        && idx < players
                        && idx > 0
                        && self.welcomed.is_none()
                    {
                        match (check_players(players, Route::Udp), Ruleset::decode(rules)) {
                            (Err(why), _) => self.rejected = Some(format!("host's match is not playable here: {why}")),
                            (Ok(()), Ok(ruleset)) => {
                                let setup = Setup { seed, players, input_delay: delay, map, ruleset, initial_checksum: sum, card_filter };
                                self.welcomed = Some((idx, setup));
                            }
                            (Ok(()), Err(e)) => {
                                let why = format!("cannot read the host's match rules ({e}): update the game");
                                encode_reject(&mut self.out, &why);
                                self.sock.send_to(self.host, &self.out);
                                self.rejected = Some(why);
                            }
                        }
                    }
                }
                Some(Kind::Start) => {
                    if let Some(n) = r.u8()
                        && self.confirmed
                        && self.welcomed.as_ref().is_some_and(|(_, s)| s.players == n)
                    {
                        let mut roster = Vec::new();
                        for _ in 0..n {
                            match get_addr(&mut r) {
                                Some(a) => roster.push(a),
                                None => {
                                    roster.clear();
                                    break;
                                }
                            }
                        }
                        if roster.len() == n as usize {
                            self.looks = (0..n).map(|_| get_look(&mut r)).collect();
                            self.roster = Some(roster);
                            encode_ready(&mut self.out);
                            self.sock.send_to(self.host, &self.out);
                        }
                    }
                }
                Some(Kind::Reject) => self.rejected = Some(r.str().unwrap_or_else(|| "refused".into())),
                _ => {}
            }
            self.buf = buf;
        }
        if let Some(why) = &self.rejected {
            return ClientStatus::Rejected(why.clone());
        }
        if let Some((idx, setup)) = &self.welcomed {
            if !self.reported {
                self.reported = true;
                return ClientStatus::Welcomed(*idx, setup.clone());
            }
            return if self.roster.is_some() { ClientStatus::Ready } else { ClientStatus::Waiting };
        }
        let now = Instant::now();
        if self.last_join.is_none_or(|t| now.duration_since(t) > Duration::from_millis(250)) {
            let mut w = Writer::new(&mut self.out);
            w.header(Kind::Join).u32(self.sim_version).u64(self.mod_hash);
            put_look(&mut w, &self.look);
            self.sock.send_to(self.host, &self.out);
            self.last_join = Some(now);
        }
        ClientStatus::Connecting
    }

    /// Our cosmetic look, sent with every Join (set it before the first poll).
    pub fn set_look(&mut self, look: Vec<u8>) {
        self.look = look;
    }

    /// Every player's look blob by player index, once the roster arrived (empty = none).
    pub fn looks(&self) -> Vec<Vec<u8>> {
        self.looks.clone()
    }

    /// Compare our freshly built initial world with the host's. On mismatch the host is
    /// told and the match is refused locally.
    pub fn confirm(&mut self, local_checksum: u64) -> Result<(), String> {
        let Some((_, s)) = &self.welcomed else { return Err("not welcomed yet".into()) };
        if s.initial_checksum != local_checksum {
            let why = format!(
                "initial state mismatch (host {:016x}, ours {local_checksum:016x}): different map, rules, cards, mods or build",
                s.initial_checksum
            );
            encode_reject(&mut self.out, &why);
            self.sock.send_to(self.host, &self.out);
            self.rejected = Some(why.clone());
            return Err(why);
        }
        self.confirmed = true;
        Ok(())
    }

    /// Transport with all peer addresses set, and our player index.
    pub fn finish(self) -> Option<(UdpTransport, u8, Setup)> {
        let (idx, setup) = self.welcomed?;
        let roster = self.roster?;
        let mut t = self.sock;
        t.peers = roster
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                if i == 0 {
                    Some(self.host)
                } else if i as u8 == idx {
                    None
                } else {
                    a
                }
            })
            .collect();
        Some((t, idx, setup))
    }
}

#[cfg(test)]
mod welcome_tests {
    use super::*;

    /// Worst case Start: a full UDP roster of IPv6 peers, each with the largest look.
    #[test]
    fn largest_start_fits_a_datagram() {
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out);
        w.header(Kind::Start).u8(MAX_UDP_PLAYERS);
        for _ in 0..MAX_UDP_PLAYERS {
            put_addr(&mut w, Some("[::1]:7777".parse().unwrap()));
        }
        for _ in 0..MAX_UDP_PLAYERS {
            put_look(&mut w, &[0xAB; MAX_LOOK]);
        }
        assert!(out.len() <= MAX_DATAGRAM, "start is {} bytes", out.len());
    }

    /// Worst case: longest map name, the 96-byte ruleset and a full card filter.
    #[test]
    fn largest_welcome_fits_a_datagram() {
        let mut card_filter = CardFilter { disabled_groups: u16::MAX, ..Default::default() };
        for i in 0..MAX_FILTER_CARDS + 10 {
            card_filter.set_card(&format!("some_mod:a_rather_long_card_identifier_{i:04}"), false);
        }
        let setup = Setup {
            seed: u64::MAX,
            players: MAX_RELAY_PLAYERS,
            input_delay: 12,
            map: "m".repeat(300),
            ruleset: Ruleset::default(),
            initial_checksum: u64::MAX,
            card_filter,
        };
        let mut out = Vec::new();
        encode_welcome(&mut out, 1, &setup);
        assert!(out.len() <= MAX_DATAGRAM, "welcome is {} bytes", out.len());
        assert!(out.len() > 1800, "the worst case really is near the limit ({} bytes)", out.len());
    }
}
