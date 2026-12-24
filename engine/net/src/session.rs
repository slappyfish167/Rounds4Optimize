//! Rollback session: N peers, each simulating the same deterministic [`World`].
//!
//! * Every peer sends its inputs for frame `f + delay` while simulating frame `f`
//!   (a small input delay hides most latency).
//! * Missing remote inputs are **predicted** (the peer's last confirmed input) so
//!   the sim never waits; when the real input arrives and differs, we **roll
//!   back** to the snapshot of that frame and re-simulate to the present.
//! * Inputs are resent redundantly (everything the peer hasn't acknowledged), so
//!   loss and reordering need no retransmit logic.
//! * If a peer falls more than `max_prediction` frames behind we **stall** rather
//!   than predict forever.
//! * Every [`CHECK_INTERVAL`] frames each peer reports the checksum of the (fully
//!   confirmed) state; a mismatch is a **desync** and ends the session.
//! * A frame-advantage estimate tells the caller when to skip ticks so the peers
//!   stay in step ([`Session::should_wait`]).
//!
//! Frame `f` means "the step that takes the world from tick `f` to `f + 1`", so
//! `world.tick == session.frame()` always.

use ss_sim::world::Snapshot;
use ss_sim::{MAX_PLAYERS, PlayerInput, World};

use crate::transport::Transport;
use crate::wire::{InputPacket, MAX_INPUTS_PER_PACKET, MAX_PACKET, MAX_SUMS, Reader};

/// Frames between checksum checkpoints (part of the protocol: all peers must agree).
pub const CHECK_INTERVAL: u32 = 30;
/// Sim ticks per second.
pub const TICK_HZ: f32 = 120.0;
const CAP: usize = 256; // input ring (> max_prediction + delay + packet window)
const RING: usize = 32; // snapshot ring (max_prediction + 2 <= RING)
const SUM_SLOTS: usize = 8;
const WAIT_THRESHOLD: f32 = 2.0;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub players: u8,
    pub local: u8,
    /// Input delay in ticks (default 3 = 25 ms).
    pub input_delay: u32,
    /// Most frames we simulate beyond the last fully confirmed one (default 24 = 200 ms).
    pub max_prediction: u32,
    /// No packet from a peer for this long => disconnected.
    pub timeout_ms: u64,
    /// Roll back at most every N ticks (default 2). Remote inputs that mispredict
    /// (aim changes every tick) would otherwise trigger a re-simulation *every*
    /// tick; batching halves the resimulated ticks for at most N ticks of
    /// delay in correcting the display. Never affects correctness: pending
    /// corrections are always applied before a checkpoint is finalised.
    pub rollback_interval: u32,
}

impl Config {
    pub fn new(players: u8, local: u8) -> Self {
        Self { players, local, input_delay: 3, max_prediction: 24, timeout_ms: 5_000, rollback_interval: 2 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    /// A peer's state checksum differs from ours at a confirmed frame.
    Desynced {
        frame: u32,
        local: u64,
        remote: u64,
        peer: u8,
    },
    /// No packets from `peer` for `timeout_ms`.
    Disconnected {
        peer: u8,
    },
    /// Cannot recover (rollback target older than the snapshot ring).
    Failed,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub rollbacks: u64,
    pub resimulated: u64,
    pub max_rollback: u32,
    pub stalled_ticks: u64,
    pub packets_sent: u64,
    pub packets_received: u64,
    pub packets_bad: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateInfo {
    /// Frame simulated this call (false = stalled / session over).
    pub stepped: bool,
    pub rolled_back: u32,
}

#[derive(Clone, Copy)]
struct Slot {
    frame: u32,
    input: PlayerInput,
    confirmed: bool,
    used: PlayerInput,
    used_valid: bool,
}

const EMPTY: Slot = Slot {
    frame: u32::MAX,
    input: PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 },
    confirmed: false,
    used: PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 },
    used_valid: false,
};

struct Queue {
    slots: Vec<Slot>,
}

impl Queue {
    fn new() -> Self {
        Self { slots: vec![EMPTY; CAP] }
    }
    #[inline]
    fn slot(&mut self, frame: u32) -> &mut Slot {
        let s = &mut self.slots[frame as usize % CAP];
        if s.frame != frame {
            *s = Slot { frame, ..EMPTY };
        }
        s
    }
    #[inline]
    fn peek(&self, frame: u32) -> Option<&Slot> {
        let s = &self.slots[frame as usize % CAP];
        (s.frame == frame).then_some(s)
    }
}

#[derive(Clone, Copy)]
struct Sum {
    frame: u32,
    sum: u64,
    fin: bool,
}

struct Peer {
    last_recv_ms: u64,
    /// Smoothed round trip (ms).
    rtt: f32,
    last_ts: u32,
    last_ts_at: u64,
    /// The peer's `next_needed` for *our* inputs.
    ack: u32,
    adv: f32,
    seen: bool,
}

pub struct Session<T: Transport> {
    cfg: Config,
    transport: T,
    frame: u32,
    queues: Vec<Queue>,
    /// Per player: frames below this are confirmed here.
    next_needed: Vec<u32>,
    snaps: Vec<Snapshot>,
    pending_rollback: Option<u32>,
    last_rollback: u32,
    sums: [Sum; SUM_SLOTS],
    remote_sums: Vec<[(u32, u64); SUM_SLOTS]>,
    finals: Vec<(u32, u64)>,
    peers: Vec<Peer>,
    state: State,
    stats: Stats,
    started_ms: Option<u64>,
    now_ms: u64,
    log: Option<Vec<[PlayerInput; MAX_PLAYERS]>>,
    logged: u32,
    out: Vec<u8>,
    inb: Vec<u8>,
}

impl<T: Transport> Session<T> {
    /// `world` must be the freshly created start state (tick 0), identical on all peers.
    pub fn new(cfg: Config, transport: T, world: &World) -> Self {
        assert!(cfg.players >= 1 && cfg.players as usize <= MAX_PLAYERS && cfg.local < cfg.players);
        assert!(world.tick == 0, "session starts at tick 0");
        assert!(cfg.max_prediction as usize + 2 <= RING && cfg.input_delay + cfg.max_prediction + 4 <= MAX_INPUTS_PER_PACKET as u32);
        let n = cfg.players as usize;
        let mut s = Self {
            cfg,
            transport,
            frame: 0,
            queues: (0..n).map(|_| Queue::new()).collect(),
            next_needed: vec![0; n],
            snaps: (0..RING).map(|_| Snapshot::new()).collect(),
            pending_rollback: None,
            last_rollback: 0,
            sums: [Sum { frame: u32::MAX, sum: 0, fin: false }; SUM_SLOTS],
            remote_sums: vec![[(u32::MAX, 0); SUM_SLOTS]; n],
            finals: Vec::new(),
            peers: (0..n).map(|_| Peer { last_recv_ms: 0, rtt: 0.0, last_ts: 0, last_ts_at: 0, ack: 0, adv: 0.0, seen: false }).collect(),
            state: State::Running,
            stats: Stats::default(),
            started_ms: None,
            now_ms: 0,
            log: None,
            logged: 0,
            out: Vec::with_capacity(MAX_PACKET),
            inb: Vec::with_capacity(MAX_PACKET),
        };
        // Frames below `input_delay` are "no input" for everyone, known without a message.
        for p in 0..n {
            for f in 0..cfg.input_delay {
                let sl = s.queues[p].slot(f);
                sl.confirmed = true;
            }
            s.next_needed[p] = cfg.input_delay;
        }
        for (p, peer) in s.peers.iter_mut().enumerate().take(n) {
            if p != cfg.local as usize {
                peer.ack = cfg.input_delay;
            }
        }
        world.save(&mut s.snaps[0]);
        s
    }

    pub fn frame(&self) -> u32 {
        self.frame
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn stats(&self) -> Stats {
        self.stats
    }
    pub fn config(&self) -> Config {
        self.cfg
    }
    pub fn transport(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Record every fully confirmed frame's inputs (for replays and desync reports).
    pub fn record_inputs(&mut self, on: bool) {
        self.log = on.then(Vec::new);
    }
    /// Rows are `MAX_PLAYERS` wide; entries past `players` are default inputs.
    pub fn input_log(&self) -> &[[PlayerInput; MAX_PLAYERS]] {
        self.log.as_deref().unwrap_or(&[])
    }

    /// First frame whose inputs are not yet confirmed for every player.
    pub fn confirmed_frame(&self) -> u32 {
        self.next_needed.iter().copied().min().unwrap_or(0)
    }

    /// The final (fully confirmed) checksum of the state at `frame`, if it is still remembered.
    pub fn checkpoint(&self, frame: u32) -> Option<u64> {
        let s = self.sums[(frame / CHECK_INTERVAL) as usize % SUM_SLOTS];
        (s.fin && s.frame == frame).then_some(s.sum)
    }

    /// Smoothed round-trip time to `peer` in ms (0 until measured).
    pub fn rtt_ms(&self, peer: u8) -> f32 {
        self.peers.get(peer as usize).map_or(0.0, |p| p.rtt)
    }

    /// How many ticks we are ahead of the slowest-estimated peer (can be negative).
    pub fn frames_ahead(&self) -> f32 {
        let mut a = f32::MIN;
        for (i, p) in self.peers.iter().enumerate() {
            if i != self.cfg.local as usize && p.seen {
                a = a.max(p.adv);
            }
        }
        if a == f32::MIN { 0.0 } else { a }
    }

    /// True when we're far enough ahead of a peer that skipping a tick keeps everyone
    /// in step (fewer rollbacks, fewer stalls). Call before `update`; if true, call
    /// [`Session::pump`] instead.
    pub fn should_wait(&self) -> bool {
        self.frames_ahead() > WAIT_THRESHOLD
    }

    // ------------------------------------------------------------------ network

    /// Receive and send without simulating (used while waiting / stalled).
    pub fn pump(&mut self, now_ms: u64) {
        self.pump_recv(now_ms);
        self.send_all();
    }

    fn pump_recv(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        self.started_ms.get_or_insert(now_ms);
        let mut budget = 512;
        while budget > 0 {
            budget -= 1;
            let mut buf = std::mem::take(&mut self.inb);
            let from = self.transport.recv(&mut buf);
            match from {
                Some(from) => {
                    self.handle(from, &buf);
                    self.inb = buf;
                }
                None => {
                    self.inb = buf;
                    break;
                }
            }
        }
        // Timeouts.
        if self.state == State::Running {
            let start = self.started_ms.unwrap_or(now_ms);
            for (i, p) in self.peers.iter().enumerate() {
                if i == self.cfg.local as usize {
                    continue;
                }
                let last = p.last_recv_ms.max(start);
                if now_ms.saturating_sub(last) > self.cfg.timeout_ms {
                    self.state = State::Disconnected { peer: i as u8 };
                }
            }
        }
    }

    fn handle(&mut self, from: u8, data: &[u8]) {
        let mut r = Reader::new(data);
        match r.header() {
            Some(crate::wire::Kind::Input) => {}
            Some(crate::wire::Kind::Start) => {
                // A late lobby Start (our Ready was lost): acknowledge again.
                crate::lobby::encode_ready(&mut self.out);
                self.transport.send(from, &self.out);
                return;
            }
            Some(crate::wire::Kind::Ready | crate::wire::Kind::Welcome | crate::wire::Kind::Join) => return,
            _ => {
                self.stats.packets_bad += 1;
                return;
            }
        }
        let Some(p) = InputPacket::decode(&mut r) else {
            self.stats.packets_bad += 1;
            return;
        };
        // The transport says who sent it; the packet must agree and name a remote player.
        if p.sender != from || from == self.cfg.local || from as usize >= self.cfg.players as usize {
            self.stats.packets_bad += 1;
            return;
        }
        self.stats.packets_received += 1;
        self.on_packet(p);
    }

    fn on_packet(&mut self, p: InputPacket) {
        let s = p.sender as usize;
        let now = self.now_ms;
        let now32 = now as u32;
        {
            let peer = &mut self.peers[s];
            peer.last_recv_ms = now;
            peer.seen = true;
            peer.last_ts = p.ts;
            peer.last_ts_at = now;
            if p.echo != 0 {
                let rtt = now32.wrapping_sub(p.echo).wrapping_sub(p.echo_delay as u32);
                if rtt < 10_000 {
                    peer.rtt = if peer.rtt == 0.0 { rtt as f32 } else { peer.rtt * 0.9 + rtt as f32 * 0.1 };
                }
            }
            peer.ack = peer.ack.max(p.ack);
            // Where is the peer *now*? Its frame at send time plus one-way travel.
            let owt_ticks = peer.rtt * 0.5 * TICK_HZ / 1000.0;
            let adv = self.frame as f32 - (p.frame as f32 + owt_ticks);
            peer.adv = peer.adv * 0.9 + adv * 0.1;
        }
        // Inputs.
        let need = self.next_needed[s];
        if p.start <= need && !p.inputs.is_empty() {
            for (i, input) in p.inputs.iter().enumerate() {
                let f = p.start.wrapping_add(i as u32);
                if f < need {
                    continue;
                }
                if f - need > (CAP / 2) as u32 {
                    break;
                }
                let sl = self.queues[s].slot(f);
                sl.input = *input;
                sl.confirmed = true;
                // Already simulated with something else? Roll back.
                if f < self.frame && sl.used_valid && sl.used != *input {
                    self.pending_rollback = Some(self.pending_rollback.map_or(f, |r| r.min(f)));
                }
            }
            let end = p.start + p.inputs.len() as u32;
            if end > self.next_needed[s] {
                self.next_needed[s] = end;
            }
        }
        // Checksums.
        for &(f, sum) in p.sums.iter().take(MAX_SUMS) {
            self.remote_sums[s][(f / CHECK_INTERVAL) as usize % SUM_SLOTS] = (f, sum);
            self.compare(f, s as u8);
        }
    }

    fn send_all(&mut self) {
        if self.cfg.players < 2 {
            return;
        }
        let latest = self.next_needed[self.cfg.local as usize]; // local frames < latest exist
        for peer in 0..self.cfg.players {
            if peer == self.cfg.local {
                continue;
            }
            let ps = &self.peers[peer as usize];
            let start = ps.ack.min(latest);
            let count = (latest - start).min(MAX_INPUTS_PER_PACKET as u32);
            let mut inputs = Vec::with_capacity(count as usize);
            for f in start..start + count {
                inputs.push(self.queues[self.cfg.local as usize].peek(f).map_or_else(PlayerInput::default, |s| s.input));
            }
            let pkt = InputPacket {
                sender: self.cfg.local,
                frame: self.frame,
                ts: (self.now_ms as u32).max(1),
                echo: ps.last_ts,
                echo_delay: self.now_ms.saturating_sub(ps.last_ts_at).min(u16::MAX as u64) as u16,
                ack: self.next_needed[peer as usize],
                start,
                inputs,
                sums: self.finals.iter().rev().take(MAX_SUMS).copied().collect(),
            };
            pkt.encode(&mut self.out);
            self.transport.send(peer, &self.out);
            self.stats.packets_sent += 1;
        }
    }

    // ------------------------------------------------------------------- update

    /// Advance one tick with this peer's `local` input. `on_tick` is called after
    /// *every* simulated step including re-simulated ones (drain visuals there:
    /// events carry stable ids so VFX dedupe skips replays).
    pub fn update(&mut self, world: &mut World, local: PlayerInput, now_ms: u64, on_tick: &mut dyn FnMut(&mut World)) -> UpdateInfo {
        ss_core::zone!("net: session update");
        self.pump_recv(now_ms);
        let mut info = UpdateInfo::default();
        if self.state != State::Running {
            self.send_all();
            return info;
        }
        debug_assert_eq!(world.tick, self.frame as u64);

        // Apply pending corrections: at most every `rollback_interval` ticks, but always
        // when the prediction window is nearly used up (the correction is then urgent).
        if let Some(f) = self.pending_rollback
            && (self.frame.saturating_sub(self.last_rollback) >= self.cfg.rollback_interval
                || self.frame + 2 >= self.confirmed_frame() + self.cfg.max_prediction
                || self.frame - f + 2 >= RING as u32)
        {
            self.pending_rollback = None;
            self.last_rollback = self.frame;
            info.rolled_back = self.rollback(world, f, on_tick);
            if self.state != State::Running {
                return info;
            }
        }

        // Too far ahead of the slowest peer: wait.
        let confirmed = self.confirmed_frame();
        if self.cfg.players > 1 && self.frame >= confirmed + self.cfg.max_prediction {
            self.stats.stalled_ticks += 1;
            self.finalize();
            self.send_all();
            return info;
        }

        // Our input for `frame + delay`.
        let target = self.frame + self.cfg.input_delay;
        let sl = self.queues[self.cfg.local as usize].slot(target);
        sl.input = local;
        sl.confirmed = true;
        self.next_needed[self.cfg.local as usize] = target + 1;

        world.save(&mut self.snaps[self.frame as usize % RING]);
        let inputs = self.inputs_for(self.frame);
        world.step(&inputs[..self.cfg.players as usize]);
        on_tick(world);
        self.frame += 1;
        self.record_sum(world);
        info.stepped = true;

        self.finalize();
        self.send_all();
        info
    }

    fn inputs_for(&mut self, frame: u32) -> [PlayerInput; MAX_PLAYERS] {
        let mut out = [PlayerInput::default(); MAX_PLAYERS];
        for (p, o) in out.iter_mut().enumerate().take(self.cfg.players as usize) {
            let pred = if self.next_needed[p] > 0 && p != self.cfg.local as usize {
                self.queues[p].peek(self.next_needed[p] - 1).map(|s| s.input).unwrap_or_default()
            } else {
                PlayerInput::default()
            };
            let sl = self.queues[p].slot(frame);
            let v = if sl.confirmed { sl.input } else { pred };
            sl.used = v;
            sl.used_valid = true;
            *o = v;
        }
        out
    }

    fn rollback(&mut self, world: &mut World, to: u32, on_tick: &mut dyn FnMut(&mut World)) -> u32 {
        let depth = self.frame - to;
        if depth as usize >= RING - 1 || to >= self.frame {
            self.state = State::Failed;
            return 0;
        }
        self.stats.rollbacks += 1;
        self.stats.max_rollback = self.stats.max_rollback.max(depth);
        world.load(&self.snaps[to as usize % RING]);
        for g in to..self.frame {
            if g > to {
                world.save(&mut self.snaps[g as usize % RING]);
            }
            let inputs = self.inputs_for(g);
            world.step(&inputs[..self.cfg.players as usize]);
            on_tick(world);
            self.stats.resimulated += 1;
            // The state at g+1 is recomputed: refresh its checkpoint if it has one.
            if (g + 1) % CHECK_INTERVAL == 0 {
                self.sums[((g + 1) / CHECK_INTERVAL) as usize % SUM_SLOTS] = Sum { frame: g + 1, sum: world.checksum(), fin: false };
            }
        }
        depth
    }

    fn record_sum(&mut self, world: &World) {
        if self.frame.is_multiple_of(CHECK_INTERVAL) {
            self.sums[(self.frame / CHECK_INTERVAL) as usize % SUM_SLOTS] = Sum { frame: self.frame, sum: world.checksum(), fin: false };
        }
    }

    /// Mark checkpoints whose inputs are all confirmed as final, exchange and compare them,
    /// and append newly confirmed frames to the input log.
    fn finalize(&mut self) {
        let confirmed = self.confirmed_frame();
        for i in 0..SUM_SLOTS {
            let s = self.sums[i];
            if s.frame != u32::MAX && !s.fin && s.frame <= confirmed && s.frame <= self.frame && self.pending_rollback.is_none() {
                self.sums[i].fin = true;
                self.finals.push((s.frame, s.sum));
                if self.finals.len() > 2 * MAX_SUMS {
                    self.finals.remove(0);
                }
                for p in 0..self.cfg.players {
                    if p != self.cfg.local {
                        self.compare(s.frame, p);
                    }
                }
            }
        }
        if let Some(log) = &mut self.log {
            let upto = confirmed.min(self.frame);
            while self.logged < upto {
                let f = self.logged;
                let mut row = [PlayerInput::default(); MAX_PLAYERS];
                for (p, r) in row.iter_mut().enumerate().take(self.cfg.players as usize) {
                    *r = self.queues[p].peek(f).map(|s| s.input).unwrap_or_default();
                }
                log.push(row);
                self.logged += 1;
            }
        }
    }

    fn compare(&mut self, frame: u32, peer: u8) {
        if self.state != State::Running {
            return;
        }
        let slot = (frame / CHECK_INTERVAL) as usize % SUM_SLOTS;
        let local = self.sums[slot];
        let remote = self.remote_sums[peer as usize][slot];
        if local.fin && local.frame == frame && remote.0 == frame && local.sum != remote.1 {
            self.state = State::Desynced { frame, local: local.sum, remote: remote.1, peer };
        }
    }
}
