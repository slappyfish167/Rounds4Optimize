//! Wire format: small little-endian packets, hand-rolled so every read is
//! bounds-checked (a malformed or hostile datagram can only be ignored).

use ss_sim::PlayerInput;

pub const MAGIC: u16 = 0x5353; // "SS"
/// Bump when the packet layout changes.
pub const PROTOCOL: u8 = 1;
/// Most input frames one packet carries (also bounds how far a peer may lag).
pub const MAX_INPUTS_PER_PACKET: usize = 64;
/// Checkpoint checksums carried per packet.
pub const MAX_SUMS: usize = 4;
/// Largest datagram we ever send (stays under a typical 1200-byte safe MTU).
pub const MAX_PACKET: usize = 1200;
/// Size of the fullest input packet: header 4 + fixed fields 23 + 1 + 64 x 8-byte
/// inputs + 1 + 4 x 12-byte sums = 589 bytes, independent of the player count (a
/// packet carries only its sender's inputs; a peer sends one per remote peer per tick).
pub const FULL_PACKET_BYTES: usize = 4 + 23 + 1 + MAX_INPUTS_PER_PACKET * 8 + 1 + MAX_SUMS * 12;
const _: () = assert!(FULL_PACKET_BYTES <= MAX_PACKET);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// In-match: inputs + checksums + timing.
    Input = 1,
    /// Lobby: client -> host.
    Join = 2,
    /// Lobby: host -> client (accepted, here is the setup).
    Welcome = 3,
    /// Lobby: host -> client (everyone is here, begin).
    Start = 4,
    /// Lobby: either way (refused / leaving), with a reason code.
    Reject = 5,
    /// Lobby: client -> host, "I got Start, beginning".
    Ready = 6,
}

impl Kind {
    pub fn from_u8(v: u8) -> Option<Kind> {
        Some(match v {
            1 => Kind::Input,
            2 => Kind::Join,
            3 => Kind::Welcome,
            4 => Kind::Start,
            5 => Kind::Reject,
            6 => Kind::Ready,
            _ => return None,
        })
    }
}

pub struct Writer<'a> {
    buf: &'a mut Vec<u8>,
}

impl<'a> Writer<'a> {
    pub fn new(buf: &'a mut Vec<u8>) -> Self {
        buf.clear();
        Self { buf }
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(b);
        self
    }
    /// Length-prefixed (u8) string, truncated to 255 bytes.
    pub fn str(&mut self, s: &str) -> &mut Self {
        let b = s.as_bytes();
        let n = b.len().min(255);
        self.u8(n as u8).bytes(&b[..n])
    }
    pub fn header(&mut self, kind: Kind) -> &mut Self {
        self.u16(MAGIC).u8(PROTOCOL).u8(kind as u8)
    }
}

pub struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.b.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_le_bytes([s[0], s[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|s| u64::from_le_bytes(s.try_into().unwrap()))
    }
    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        self.take(n)
    }
    pub fn str(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    /// Check magic + protocol and return the packet kind.
    pub fn header(&mut self) -> Option<Kind> {
        if self.u16()? != MAGIC || self.u8()? != PROTOCOL {
            return None;
        }
        Kind::from_u8(self.u8()?)
    }
    pub fn remaining(&self) -> usize {
        self.b.len() - self.pos
    }
}

/// An in-match packet (decoded).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputPacket {
    pub sender: u8,
    /// Sender's current sim frame when it sent this.
    pub frame: u32,
    /// Sender's clock (ms, wrapping) and the last timestamp it saw from us plus
    /// how long it held it: lets us measure RTT without clock sync.
    pub ts: u32,
    pub echo: u32,
    pub echo_delay: u16,
    /// Receiver's frames below this are confirmed at the sender (stop resending).
    pub ack: u32,
    pub start: u32,
    pub inputs: Vec<PlayerInput>,
    /// Final (fully confirmed) checkpoint checksums: (frame, checksum).
    pub sums: Vec<(u32, u64)>,
}

impl InputPacket {
    pub fn encode(&self, out: &mut Vec<u8>) {
        let mut w = Writer::new(out);
        w.header(Kind::Input)
            .u8(self.sender)
            .u32(self.frame)
            .u32(self.ts)
            .u32(self.echo)
            .u16(self.echo_delay)
            .u32(self.ack)
            .u32(self.start);
        let n = self.inputs.len().min(MAX_INPUTS_PER_PACKET);
        w.u8(n as u8);
        for i in &self.inputs[..n] {
            w.bytes(bytemuck::bytes_of(i));
        }
        let m = self.sums.len().min(MAX_SUMS);
        w.u8(m as u8);
        for &(f, s) in &self.sums[..m] {
            w.u32(f).u64(s);
        }
    }

    /// Decode after the header has been read.
    pub fn decode(r: &mut Reader) -> Option<Self> {
        let sender = r.u8()?;
        let frame = r.u32()?;
        let ts = r.u32()?;
        let echo = r.u32()?;
        let echo_delay = r.u16()?;
        let ack = r.u32()?;
        let start = r.u32()?;
        let n = r.u8()? as usize;
        if n > MAX_INPUTS_PER_PACKET {
            return None;
        }
        let mut inputs = Vec::with_capacity(n);
        for _ in 0..n {
            inputs.push(bytemuck::pod_read_unaligned::<PlayerInput>(r.bytes(8)?));
        }
        let m = r.u8()? as usize;
        if m > MAX_SUMS {
            return None;
        }
        let mut sums = Vec::with_capacity(m);
        for _ in 0..m {
            sums.push((r.u32()?, r.u64()?));
        }
        Some(Self { sender, frame, ts, echo, echo_delay, ack, start, inputs, sums })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_packet_roundtrip() {
        let p = InputPacket {
            sender: 2,
            frame: 1234,
            ts: 99,
            echo: 55,
            echo_delay: 7,
            ack: 1200,
            start: 1200,
            inputs: vec![PlayerInput { move_x: -1, buttons: 5, aim: 777, cursor_x: 1, cursor_y: 2 }; 30],
            sums: vec![(120, 0xDEAD_BEEF_0000_1111), (150, 42)],
        };
        let mut buf = Vec::new();
        p.encode(&mut buf);
        assert!(buf.len() < MAX_PACKET);
        let mut r = Reader::new(&buf);
        assert_eq!(r.header(), Some(Kind::Input));
        assert_eq!(InputPacket::decode(&mut r), Some(p));
    }

    /// The fullest input packet (64 unacked inputs + 4 checkpoint sums). Each packet
    /// carries one sender's inputs only, so its size does not grow with the player count.
    #[test]
    fn fullest_packet_fits_a_datagram() {
        let p = InputPacket {
            sender: 15,
            frame: u32::MAX,
            inputs: vec![PlayerInput::default(); MAX_INPUTS_PER_PACKET],
            sums: vec![(u32::MAX, u64::MAX); MAX_SUMS],
            ..Default::default()
        };
        let mut buf = Vec::new();
        p.encode(&mut buf);
        assert_eq!(buf.len(), FULL_PACKET_BYTES);
        assert!(buf.len() <= MAX_PACKET);
    }

    #[test]
    fn garbage_never_panics() {
        let mut x = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..20_000 {
            let n = (next() % 200) as usize;
            let mut b: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            // Sometimes make the header valid so the body parser gets exercised.
            if n > 4 && next() % 2 == 0 {
                b[0] = 0x53;
                b[1] = 0x53;
                b[2] = PROTOCOL;
                b[3] = 1;
            }
            let mut r = Reader::new(&b);
            if r.header() == Some(Kind::Input) {
                let _ = InputPacket::decode(&mut r);
            }
        }
    }
}
