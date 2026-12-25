# Netcode

Rollback netcode for 2 to 16 players on the deterministic sim (plain UDP: 2 to 8; Steam relay: 2 to 16; see "16 players"). Crate: `engine/net` (`ss_net`). No external netcode dependency: the
sim already guarantees identical results for identical inputs, so the layer is small.

```sh
stackshot --host [PORT] [--players N]     # default port 7777, N = 2..8 (Steam lobbies: up to 16)
stackshot --join HOST:PORT
stackshot --net-sim 80,30,8               # bot opponent in this process over a simulated link: latency ms, jitter ms, loss %
stackshot --net-delay 3                   # input delay in 120 Hz ticks (host's value is used by everyone)
```

The menu's **Online** screen does the same (host with a port and player count, join with an address field). `--host` and
`--join` open the window right away and run the lobby inside it: the lobby screen shows joins, refusals and the host's LAN
address, and `Esc` cancels. Plain UDP, peer to peer. Clients must be able to reach the host's port (LAN, VPN, or a forwarded port) and each other for 3 or
more players (a full mesh), which is why plain UDP stops at 8. **On Steam** (`--steam-host`, invites) the same session runs over Steam Datagram Relay instead: NAT traversal and relayed routes,
no port forwarding (see STEAM.md).

## How a match works

1. **Lobby** (`lobby.rs`). The client sends `Join{sim_version, mod_hash}`. The host refuses on a mismatch with a readable reason
   ("install the same mods"). The host answers with the setup (seed, players, input delay, map, **match rules**, **initial state
   checksum**). The rules are the host's `Ruleset` (mode, teams, timer, draft, laws, tuning: see `docs/GAMEMODES.md`) in a
   fixed-size versioned encoding (96 bytes); the host's rules are authoritative and clients can't edit them (the lobby shows them
   read-only). A client that can't decode them refuses with a reason ("update the game"). The client builds the world from that
   setup and compares the checksum: it covers the seed, map, rules, card pool, the host's draft filter (`Setup.card_filter`: disabled
   categories plus disabled card ids, sent as id hashes), mods and every sim constant, so a wrong build, rule
   set or data set is refused before the match starts instead of desyncing in it. Start is retransmitted until every client
   acknowledges it. Over Steam the same setup travels as lobby data (the rules as the hex key `rules`, the card filter as the text key `cards`).
2. **Inputs.** Each peer simulates frame `f` and sends its input for frame `f + delay`. Frame `f` = the step from tick `f` to `f + 1`, so
   `world.tick == session.frame()`. A `PlayerInput` is 8 bytes. Each packet carries every input the peer has not acknowledged (at most
   64), so packet loss and reordering need no retransmit logic. A packet carries only its sender's inputs, so its size does not depend
   on the player count: typically 100 to 250 bytes, at most 589 (64 inputs + 4 checksums, `wire::FULL_PACKET_BYTES`, checked at
   compile time against the 1200-byte budget). What grows with the lobby is the fan-out: each peer sends one packet per remote peer per
   sent tick, so 15 per tick at 16 players.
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
* `SIM_VERSION` (`engine/net/src/lobby.rs`) is 12. The 16-player cap, the ruleset (teams, round timer) and card categories
  (host card filter, new cards) were developed in parallel, each claiming 3; the merges took 4 and 5. 6 added King of the Hill,
  Hot Potato, Survival, Last Stand and mod modes. A mod mode travels as the ruleset's `mod_mode` key; its definition (and director
  script) comes from the mod set, whose hash the lobby already checks, so both peers run the same rules. Survival's horde bots are
  simulated (not players), so they cost no input traffic. The Welcome packet
  (ruleset plus card filter) is tested to fit `MAX_DATAGRAM` (2048 bytes) in the worst case.

## Tests

* `engine/sim/tests/rollback.rs`: save / load / re-simulate equals a straight run, over whole matches (fights, picks, votes, abilities,
  deployables, merging), including re-simulating **after simulating wrong inputs**, 2, 4 and 16 players, a 20k-bullet crowd, and an exhaustive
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

## 16 players

Online caps (`ss_net::lobby::check_players`): **plain UDP 2 to 8** (every peer must reach every other peer; a full mesh behind home
NATs gets unreliable past 8), **Steam relay 2 to 16**. Local and bot matches take up to 16 (`ss_sim::MAX_PLAYERS`). Anything else is
refused with a readable reason (e.g. "plain-UDP matches allow 2 to 8 players, not 12 (host through Steam for up to 16, or play
locally with bots)"). The topology is unchanged (full mesh); a host-relayed star is future work.

**Packets.** Unchanged format: a packet holds one sender's unacked inputs (at most 64 x 8 bytes) plus up to 4 checksums, at most 589
bytes at any player count. The cost of a big lobby is fan-out: 15 packets per sent tick per peer at 16 players. Estimated upstream
per peer at 16 players: ~200-byte steady-state packets (100 ms RTT) x 15 x 120 Hz ≈ 0.4 MB/s, worst case (64 unacked inputs) ≈ 1 MB/s.
That is fine on the relay for friends' lobbies but is the main reason to consider a star topology or 60 Hz input bundling later.

**Snapshots** (`snapshot_cost`, every player holding a 6-card loadout, stress bullets, 4 threads):

| players | bullets | tick | save | load | snapshot |
|---|---|---|---|---|---|
| 2 | 10,000 | 0.25 ms | 0.014 ms | 0.014 ms | 0.76 MB |
| 16 | 10,000 | 0.39 ms | 0.015 ms | 0.015 ms | 0.76 MB |
| 2 | 50,000 | 0.80 ms | 0.21 ms | 0.21 ms | 3.8 MB |
| 16 | 50,000 | 1.51 ms | 0.23 ms | 0.23 ms | 3.8 MB |
| 2 | 112,000 | 4.1 ms | 0.34 ms | 0.35 ms | 6.1 MB |
| 16 | 111,000 | 4.4 ms | 0.34 ms | 0.34 ms | 6.0 MB |

Save/load do not depend on the player count (players and loadouts are a few KB; loadouts are shared by `Arc`). The tick does: each
bullet tests every living enemy target in the integrate pass, so it is O(bullets x targets) (19 targets at 16 players vs 1 to 3).

**`World::step` with N bots really fighting** (`cargo run --release -p ss_sim --features profile --example melee -- N 120 CARDS`,
full matches with picks and votes, CARDS = bullet-heavy cards each player starts with; fighting ticks only):

| bots | start cards | avg | p99 | max | ticks > 8.33 ms | peak bullets |
|---|---|---|---|---|---|---|
| 4 | 0 | 0.001 ms | 0.002 ms | 0.04 ms | 0 | 34 |
| 16 | 0 | 0.13 ms | 1.4 ms | 12-17 ms | 2 | 139k |
| 4 | 6 | 0.21 ms | 3.5 ms | 25 ms | 30 | 154k |
| 16 | 6 | 0.70 ms | 9.7 ms | 14 ms | 29 | 151k |
| 4 | 12 | 0.44 ms | 4.5 ms | 26 ms | 63 | 155k |
| 16 | 12 | 1.8 ms | 14 ms | 20 ms | 88 | 154k |

Every tick over budget at every player count is the **L2 merge pass** (10 to 28 ms in one tick), which runs every 4th tick once live
bullets pass 50% of the pool (131k). That spike is pre-existing (4 bots hit it too); 16 players reach the cap sooner and more often, and
the average tick grows with the target count. With the sequential draft a 16-bot match spends about 2/3 of its time in pick screens.

**Soak** (`soak -- BULLETS 60 0.05 SECONDS 2 PLAYERS`, all peers in one thread, per-peer update cost):

| peers | bullets | avg | p99 | max | rollbacks (all peers) | stalls | checkpoints |
|---|---|---|---|---|---|---|---|
| 2 | 10,000 | 1.4 ms | 3.5 ms | 64 ms* | 3,544 | 0 | 119 equal |
| 16 | 10,000 | 2.5 ms | 6.1 ms | 38 ms* | 28,635 | 0 | 1,785 equal |
| 2 | 50,000 | 4.9 ms | 12.1 ms | 21 ms | 3,546 | 0 | 119 equal |
| 8 | 50,000 | 7.0 ms | 17.4 ms | 72 ms* | 7,112 | 0 | 413 equal |
| 16 | 50,000 | 8.6 ms | 20.7 ms | 57 ms* | 14,235 | 0 | 885 equal |

(*single outliers while 2 to 16 peers share one thread; p99 is the meaningful column.) No stalls and no desyncs with 8 or 16 peers
(`max_prediction` 24 ticks is never reached at 60 ms + jitter + 5% loss). Up to about 10k bullets, 16 players stay inside the 8.3 ms
budget with rollbacks. **At 50k bullets 16 players are over budget** (avg 8.6 ms, p99 21 ms per peer), as 2 players already were at p99.

**Proposed fixes** (not done here; budgets are unchanged):
1. *Merge spikes:* **done.** The per-cell merges run in parallel (cells hold disjoint bullets, each cell keeps ascending index
   order) and merged bullets are flagged and removed by one descending scan instead of sorting a list. Results are bit-identical
   to the serial pass (same checksum digest on 1 and 4 threads, before and after; `merge_cost` example). 4-core container:
   merge pass avg 13.4 -> 4.2 ms, max 25.3 -> 5.9 ms, ticks over 8.33 ms 149 -> 0 of 1200 (`merge_cost`); `melee 2 40 6` worst
   tick 18.7 -> 8.5 ms, ticks over budget 14 -> 1. Covered by `merging_identical_across_thread_counts` and
   `merging_ticks_do_not_allocate`. Second pass: removal no longer does a 12-column `swap_remove` per merged bullet
   (`ProjectilePool::remove_flagged` replays the swaps on an index array and copies only the holes below the new length,
   leaving the identical pool, tested against the swap_remove loop), and the cell loop uses small chunks (dense cells
   straggled with big ones). Merge pass avg 4.2-4.8 -> 3.4 ms, max 5.9 -> 5.0 ms; `melee 2 40 6` worst merge 6.7 -> 3.8 ms
   (worst tick 8.5 -> 5.6 ms), `melee 16 40 6` worst merge 5.5 -> 4.7 ms. A parallel counting-sort hash build was tried and
   reverted: it was slower (0.8 vs 0.65 ms) at this size on 4 cores. What is left is the serial hash build (about 0.65 ms)
   and the cell loop, which is memory-bound (random access across ten columns) and scales about 2x on 4 threads.
2. *Target scaling:* bin living targets into a coarse grid once per tick (16 players + deployables) so each bullet tests only nearby
   targets instead of all ~19; integer threat counts stay deterministic. Expected to bring the 16-player integrate back near the
   2-player cost.
3. *Online big lobbies:* until 1-2 land, a per-lobby bullet budget for 9+ player online matches (a `Ruleset` field) is the safe
   lever. It would be a deliberate, visible setting, not a silent budget cut.
4. *Draft time:* simultaneous picks for large lobbies (the `draft_style` default proposed in GAMEMODES.md).

Tests: `rollback_matches_with_sixteen_players` (9,000 ticks, wrong-input re-simulation), 16-player golden checksum and zero-alloc tick +
save/load, `eight_players_lossy_network` and `sixteen_players_relay_network` (simulated network, every checkpoint equals the
authoritative replay, no stalls), UDP lobby caps and an 8-player loopback handshake, Steam lobby flow with 16 and 17 players.

## Known gaps

* **Cross-platform determinism is not verified here.** All checks ran on one Linux machine. `engine/sim/tests/golden.rs` pins exact
  checksums and CI runs it on Linux, Windows and macOS: once that passes there, the platforms are bit-identical. ARM is still unchecked.
* Plain-UDP mode has no NAT traversal (Steam mode does, via the relay). No public matchmaking, spectators or replay file format (the session can record confirmed inputs, `record_inputs`).
* Peers that drop end the match (no AI takeover).
* Input delay is fixed per match (no adaptive delay).
* Rollback cost scales with bullets, and with players through the per-bullet target test: see the soak above and "16 players".
* Verified over loopback and a simulated link only; real internet conditions are untested.
