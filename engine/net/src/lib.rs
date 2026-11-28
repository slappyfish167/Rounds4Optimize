//! Rollback netcode for the deterministic sim (M6).
//!
//! * [`session::Session`]: input prediction, rollback / re-simulation, stalls,
//!   frame-advantage pacing and per-checkpoint desync detection.
//! * [`wire`]: hand-rolled, bounds-checked packet format.
//! * [`transport`]: the datagram trait, UDP, and a deterministic simulated
//!   network (latency, jitter, loss, duplication, blackouts) used by the tests.
//! * [`lobby`]: host/join handshake that also verifies the mod set, sim version
//!   and the initial state checksum, so mismatched builds never start a match.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod lobby;
pub mod session;
pub mod transport;
pub mod wire;

pub use session::{CHECK_INTERVAL, Config, Session, State, Stats, TICK_HZ, UpdateInfo};
pub use transport::{Link, SimNet, Transport, UdpTransport};
