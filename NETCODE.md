# Netcode

Rollback netcode for 2 to 4 players on the deterministic sim. Crate: `engine/net` (`ss_net`). No external netcode dependency: the
sim already guarantees identical results for identical inputs, so the layer is small.

```sh
stackshot --host [PORT] [--players N]     # default port 7777, N = 2..4
stackshot --join HOST:PORT
stackshot --net-sim 80,30,8               # bot opponent in this process over a simulated link: latency ms, jitter ms, loss %
stackshot --net-delay 3                   # input delay in 120 Hz ticks (host's value is used by everyone)
```

The menu's **Online** screen does the same (host with a port and player count, join with an address field). `--host` and
`--join` open the window right away and run the lobby inside it: the lobby screen shows joins, refusals and the host's LAN
address, and `Esc` cancels. Plain UDP, peer to peer. Clients must be able to reach the host's port (LAN, VPN, or a forwarded port) and each other for 3 to 4
players. **On Steam** (`--steam-host`, invites) the same session runs over Steam Datagram Relay instead: NAT traversal and relayed routes,
no port forwarding (see STEAM.md).

## How a match works

1. **Lobby** (`lobby.rs`). The client sends `Join{sim_version, mod_hash}`. The host refuses on a mismatch with a readable reason
   ("install the same mods"). The host answers with the setup (seed, players, input delay, map, **match rules**, **initial state
   checksum**). The rules are the host's `Ruleset` (mode, teams, timer, draft, laws, tuning: see `docs/GAMEMODES.md`) in a
   fixed-size versioned encoding (96 bytes); the host's rules are authoritative and clients can't edit them (the lobby shows them
   read-only). A client that can't decode them refuses with a reason ("update the game"). The client builds the world from that
   setup and compares the checksum: it covers the seed, map, rules, card pool, mods and every sim constant, so a wrong build, rule
   set or data set is refused before the match starts instead of desyncing in it. Start is retransmitted until every client
   acknowledges it. Over Steam the same setup travels as lobby data (the rules as the hex key `rules`).
2. **Inputs.** Each peer simulates frame `f` and sends its input for frame `f + delay`. Frame `f` = the step from tick `f` to `f + 1`, so
   `world.tick == session.frame()`. A `PlayerInput` is 8 bytes. Each packet carries every input the peer has not acknowledged (at most
   64), so packet loss and reordering need no retransmit logic. A packet is about 100 bytes.
3. **Prediction.** An unconfirmed remote input is predicted as that player's last confirmed input. The sim never waits for the network
   unless a peer is more than `max_prediction` (24 ticks = 200 ms) behind; then it **stalls** until inputs arrive.
4. **Rollback.** When a real input differs from what was simulated, the session loads the snapshot of that frame and re-simulates to the
   present. Corrections are batched (`rollback_interval`, default every 2 ticks); a pending correction is always applied before a
   checkpoint is finalised and when the prediction window is nearly used up.
5. **Pacing.** Each packet carries the sender's frame; with an RTT estimate (timestamp echo, no clock sync) the session estimates how far
   ahead of each peer it is. `should_wait()` tells the game loop to skip a tick when it is more than 2 ticks ahead, so peers converge
   instead of one of them rolling back constantly.
6. **Desync detection.** Every 30 frames each peer computes `World::checksum()` of the state at that frame. A checkpoint becomes *final*
   once all inputs before it are confirmed (so it can never change again); final checksums ride along in input packets and are compared.
   A mismatch ends the session with `State::Desynced{frame, local, remote, peer}`. The checksum covers players (including team and
   respawn timer), team scores, the ruleset, projectiles,
   deployables, fields, props, RNG state, round / pick / vote / law state, Equalizer state and the compiled loadouts.
7. **Disconnect.** No packet from a peer for 5 s => `State::Disconnected`. The match ends (mid-match drop-in/out or AI takeover is not
   implemented).

## Snapshots

`World::save` / `World::load` copy all state that can influence a future tick into preallocated storage. No allocation after warm-up (tested
with a counting allocator). Compiled loadouts and archetypes (only change on a pick, law change or Equalizer) are shared by `Arc` between
snapshots.

| bullets | tick | save | load | snapshot size |
|---|---|---|---|---|
| 1,000 | 0.03 ms | 0.002 ms | 0.001 ms | 0.08 MB |
| 10,000 | 0.25 ms | 0.016 ms | 0.015 ms | 0.8 MB |
| 50,000 | 0.78 ms | 0.25 ms | 0.26 ms | 3.8 MB |
| 112,000 | 4.0 ms | 0.40 ms | 0.39 ms | 6.1 MB |

(`cargo run --release -p ss_sim --example snapshot_cost`, this machine, 4 threads.) The ring holds 32 snapshots, so at 50k bullets that is
about 120 MB.

## Rules that keep rollback safe

* **The sim is the only authority.** Everything cosmetic (VFX, flashes, shake, audio, menus) reads the sim and never feeds back.
* **VFX dedupe.** Visual events get an id from (tick, per-tick sequence, a hash of kind, owner and position). A re-simulated tick that
  produces the same event gets the same id, so `EventDedupe` skips it and the effect does not play twice. If the correction changed the
  outcome, the id differs and the new effect plays. `NetPlay::tick` runs every step, including re-simulated ones, through this filter.
* **Audio** hears the same deduped visual events as the VFX (one event, one effect, one sound). It also keeps its own
  `EventDedupe` and drops events whose tick is more than 15 ticks behind the present, so a deep correction doesn't play a sound
  200 ms late. A sound already played for a mispredicted tick can't be taken back; sounds are short, so this is accepted,
  as for VFX. Round jingles are derived from the (possibly predicted) phase and are cosmetic too.
* **Mod scripts are stateless.** Each `ss_run` happens in a fresh WASM instance, so a script is a pure function of the world view, the
  calls and `rng()`. In netplay a failing script call (trap, fuel) voids only that call instead of permanently disabling the mod, because
  whether a call fails can depend on predicted inputs that differ between peers.
* **Mod-set hash.** The lobby compares it, and the initial-state checksum covers the mod data that affects the sim.
* `--dev` hot reload, `--cards0/1`, `--law` and `--stress` are ignored in netplay (they would diverge the peers). The match rules
  (`--mode`, `--round-time`, ... or the HOST RULES menu) are not: they are the host's and are sent to every client.
* `SIM_VERSION` (`engine/net/src/lobby.rs`) is 3: the ruleset, teams and round timer changed the sim and the state layout.

## Tests

* `engine/sim/tests/rollback.rs`: save / load / re-simulate equals a straight run, over whole matches (fights, picks, votes, abilities,
  deployables, merging), including re-simulating **after simulating wrong inputs**, 2 and 4 players, a 20k-bullet crowd, and an exhaustive
  "every single tick is repeatable from its snapshot" check. Mutation-checked: removing RNG or deferred-event restore fails them.
* `engine/sim/tests/zero_alloc.rs`: save and load do not allocate after warm-up.
* `engine/script`: `scripts_are_stateless_across_calls`, `scripted_cards_survive_rollback` (neon_pack cards, rollback every 53 ticks).
* `engine/net/tests/session.rs` (simulated network, virtual clock): perfect link needs no rollbacks; 60 ms + jitter + 8% loss + duplicates;
  4 players at 90 ms / 15% loss; asymmetric links (10 ms one way, 150 ms the other); a 1.5 s blackout (stalls, then recovers); injected
  desync is detected by **both** peers; peer timeout; hostile and garbage packets are ignored; visual ids stay stable across rollbacks.
  Each run replays the peers' confirmed input log on a fresh world and checks that **every checkpoint equals the authoritative replay**.
* `engine/net/tests/udp.rs` (real sockets on loopback): lobby refusal on mod mismatch, refusal on initial-state mismatch, and a 4 s
  rollback match between two threads with equal checkpoints.
* Fuzz-style test: 20,000 random datagrams never panic the decoder.

## Soak

`cargo run --release -p ss_net --example soak -- 50000 60 0.05 30 2` (50,000 live bullets, 60 ms latency, jitter, 5% loss, 2% duplicates,
30 s, both peers in one thread):

| | avg update | p99 | max | rollbacks | resimulated ticks |
|---|---|---|---|---|---|
| peer 0 | 4.6 ms | 10.4 ms | 15.7 ms | 1,775 | 9,874 |
| peer 1 | 5.8 ms | 13.3 ms | 19.1 ms | 1,771 | 13,419 |

119 identical checkpoints, 0 mismatches. Two peers share one thread here, so each number is one peer's cost. The 120 Hz budget is
8.3 ms: at 50k bullets the p99 rollback tick is over it. On the lighter 10k scene avg is 1.5 to 2 ms, p99 under 3.5 ms. The prediction
window absorbs a slow tick (the sim catches up), but a sustained 50k-bullet match online will need the sim itself to be faster or the
bullet budget lower: see "Known gaps".

## Known gaps

* **Cross-platform determinism is not verified here.** All checks ran on one Linux machine. `engine/sim/tests/golden.rs` pins exact
  checksums and CI runs it on Linux, Windows and macOS: once that passes there, the platforms are bit-identical. ARM is still unchecked.
* Plain-UDP mode has no NAT traversal (Steam mode does, via the relay). No public matchmaking, spectators or replay file format (the session can record confirmed inputs, `record_inputs`).
* Peers that drop end the match (no AI takeover).
* Input delay is fixed per match (no adaptive delay).
* Rollback cost scales with bullets: see the soak above.
* Verified over loopback and a simulated link only; real internet conditions are untested.
