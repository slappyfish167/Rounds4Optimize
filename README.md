# Stackshot

An original round-based 2D arena shooter in the "pick a card, stack absurd builds" genre, on a custom Rust engine.
It's built for **massive performance and stability** (bullet hell that never crashes), **first-class modding**, and **over-the-top VFX**.

- [`PROMPT.md`](PROMPT.md): the full project brief.
- [`ARCHITECTURE.md`](ARCHITECTURE.md): the design (tick pipeline, storage, budgets, degradation, render graph, mod API, determinism).
- [`MODDING.md`](MODDING.md): how to make a mod (cards, maps, VFX, bullet shaders, WASM scripts).
- [`NETCODE.md`](NETCODE.md): rollback netplay (lobby, prediction, rollback, desync detection, tests, soak).
- [`STEAM.md`](STEAM.md): Steamworks integration (lobbies + relay networking, achievements, rich presence, Workshop, Deck, packaging, partner-site checklist).

**Status: M1–M6 done**, including the ability-slot / parry / arena-law design additions, modding and rollback netplay. Next up is M7 (polish).

## Art direction (blob pass)

Neon Ink evolved toward simple, friendly, readable shapes. Render-side only: the sim, collision and determinism are untouched.

| Duel | Kill burst |
|---|---|
| ![duel](docs/media/art-duel.jpg) | ![kill](docs/media/art-kill.jpg) |
| **Block** (theme `ice`) | **50,000 projectiles**: players and bullets stay readable |
| ![block](docs/media/art-block-ice.jpg) | ![50k](docs/media/art-stress.jpg) |

- **Blob players:** wobbly flat neon bodies with faceted translucent shards (seeded per player), big oval eyes that follow the aim, a tiny mouth that reacts (neutral, "o" when firing, wavy when hurt, flat and narrowed when blocking, worried at low HP), a stubby hand with a simple gun, a jelly squash spring, and a thin ink outline. They are still drawn again after tonemapping so chaos never washes them out.
- **Chunky flat blocks:** one solid colour per map with a lighter top face, soft inner shading, chamfered free corners and cheap-noise streaks. Collision remains plain AABBs. Three themes (`slate-pink`, `ice`, `sand`) are data in `engine/render/src/color.rs`; add one by adding a `Theme` const.
- **Navy backdrop with light:** diagonal light shafts, analytic shadow wedges cast by the blocks (no extra pass), drifting dust motes. The dot grid is gone.
- **Rocket bullets:** capsule with a white-hot nose and a flickering owner-coloured flame. They collapse to plain dots when tiny or when the screen is crowded.
- **Explosions as blob clusters:** bursts are overlapping soft discs fading white-hot, yellow, owner colour, plus hair-thin streak sparks. Kills add a second cluster, a hot core, a streak spray and a shockwave ring.
- **Calmer post:** less bloom (only neon blooms), almost no grain, half the chromatic aberration. ACES and a slight vignette stay.

Everything is original: the shapes, faces, palette and names are ours; the references only informed the qualities (simplicity, blob silhouettes, circle-cluster explosions).

**M3 (GPU particles & juice)**

| Kill explosion: blob clusters + streak sparks, light, shockwave | Block: shockwave refraction, sparks, light |
|---|---|
| ![m3 kill](docs/media/m3-kill.jpg) | ![m3 block](docs/media/m3-block.jpg) |
| **50,000 projectiles** with VFX on (readability scaling) | **~975,000 live particles** (`--quality insane --particles 1000000`), players still readable |
| ![m3 stress](docs/media/m3-stress-50k.jpg) | ![m3 soak](docs/media/m3-soak-1m.jpg) |

## Run it

Requires a Rust toolchain (stable, 1.85+) and a Vulkan, Metal or DX12 capable GPU.

```sh
cargo run --release                         # play: keyboard + mouse vs bot
cargo run --release -- --bots               # watch two bots
cargo run --release -- --stress 50000       # stress scene, perf overlay on
cargo run --release -- --stress 250000 --novsync
cargo run --release -- --shot out.png --ticks 900 --size 1920x1080   # headless screenshot
cargo run --release -- --theme ice          # map skin: slate-pink (default), ice, sand
cargo run --release -- --quality low|medium|high|insane              # VFX preset (default high)
cargo run --release -- --bots --particles 1000000 --quality insane   # particle soak: keep ~1M particles alive
cargo run --release -- --shot k.png --ticks 1490 --shot-frames 24    # screenshot after 24 live 60 fps frames
cargo run --release -- --vfx-off lights,decals,distortion,particles  # A/B the cost of each effect category
cargo run --release -- --cards0 ability:phase_dash,parry:mirror_split --law ricochet   # start with cards / a law
cargo run --release -- --shot pick.png --until pick --shot-frames 45   # headless: run bots until the pick screen
cargo run --release -- --no-mods            # vanilla (mods load from ./mods by default; --mods <dir> adds roots)
cargo run --release -- --map twin           # pick a map by name prefix (Foundry or a mod map)
cargo run --release -- --dev                # hot-reload mod files while playing
cargo run --release -- --vfx-editor         # VFX previewer/tuner; S saves mod effects as RON (--vfx-out)
cargo run --release -- --host --players 2   # host a rollback netplay match (UDP, port 7777)
cargo run --release -- --join 192.168.1.5:7777
cargo run --release -- --net-sim 80,30,8    # bot opponent over a simulated 80 ms / 30 ms jitter / 8% loss link
cargo run --release --features steam -- --steam-host 2              # Steam lobby; friends join via the overlay invite
cargo run --release --features steam -- --workshop-upload mods/my_mod  # publish a mod to the Workshop
```

**Controls:** `A`/`D` move · `W`/`Space` jump (hold for height, wall-jump off walls) · mouse aim · `LMB` fire ·
`RMB`/`S` **tap = parry, hold = block** · `Shift`/`E` ability · `F3` perf overlay · `T` cycle map theme · `F4` cycle VFX quality · `F5` reduced shake/flash mode ·
`F6`/`F7`/`F8`/`F9` toggle decals / lights / distortion / particles · `Esc` quit.
In the card-pick and law-vote screens: `A`/`D` choose, `Space`/`LMB` confirm.

## Test & benchmark

```sh
cargo test --workspace --release            # unit + determinism + zero-alloc + pathological + shader validation + VFX GPU smoke
cargo run --release -p ss_vfx --example cpu_cost   # CPU cost of the VFX event path per preset / load
cargo bench -p ss_sim                       # criterion: tick @ 10k/50k/250k, spatial hash, checksum
cargo run --release -p ss_sim --example stress -- 50000 250000   # headless sim timings
cargo run --release -p ss_sim --example duel                     # bot-vs-bot gameplay sanity check
cargo run --release -p ss_sim --features profile --example profile   # per-phase tick breakdown
```

## Workspace

```
engine/core     ss_core    deterministic math (libm), PCG32, fixed timestep, checksums
engine/sim      ss_sim     SoA projectile pool, map + collision grid, spatial hash, players, events, bot
engine/render   ss_render  wgpu HDR renderer, bloom, composite, trails, flashes, procedural animation, overlay
engine/vfx      ss_vfx     GPU particles (compute), decals, 2D lights, distortion, quality presets, budget scaler, juice, VFX RON
engine/mods     ss_mods    mod discovery, manifests, semver/deps, load order, mod-set hash, card/map/vfx/shader/script loading
engine/platform ss_platform Steam (feature `steam`) or offline: lobbies, relay transport, achievements, presence, Workshop
engine/net      ss_net     rollback session, wire format, lobby (mod-hash + initial-state checks), UDP + simulated network
engine/script   ss_script  wasmtime host: fuel + memory limits, import allow-list, batched calls, disable-on-error
mod_api         ss_mod_api the versioned mod ABI (no_std) + guest SDK (`export_mod!`)
mods/examples   neon_pack  example mod using every feature
game            stackshot  the binary: window loop, input, HUD, stress & headless modes
```

## M1 + M2 report

All measurements were taken in this repo's CI-like cloud container: a **4-core Intel Xeon @ 2.1 GHz VM with no GPU**.
Rendering ran on **llvmpipe** (Mesa's CPU software rasterizer). CPU/sim numbers are representative, and conservative compared with the 6-core target machine.
**GPU numbers are not**: llvmpipe is roughly 100× slower than a GTX 1660, so the GPU targets still need verifying on real hardware.
To check them, run `--stress 50000 --novsync` and read the overlay's `gpu` line, which comes from timestamp queries.

**M2 screenshots (first Neon Ink pass, before the blob pass):**

| Duel (Neon Ink) | Kill burst |
|---|---|
| ![duel](docs/media/m2-duel.jpg) | ![kill](docs/media/m2-kill.jpg) |
| **50,000 projectiles** (bounce + homing + hits) | **250,000 projectiles**: players stay readable |
| ![50k](docs/media/m2-stress-50k.jpg) | ![250k](docs/media/m2-stress-250k.jpg) |

### Sim performance (criterion, release, 4 threads)

| Scenario | Target | Measured |
|---|---|---|
| 50,000 projectiles: bounce + homing + player hits, per tick | ≤ 4 ms | **0.69 ms** (was 1.29) |
| 10,000 projectiles, per tick | – | 0.25 ms (was 0.37) |
| 250,000 projectiles, per tick | must sustain ≥ 60 FPS | **2.99 ms** (was 5.98; real-time at 120 Hz needs ≤ 8.3 ms) |
| Pathological: 2 guns × 10,000 bullets/shot, no cooldown, emitter asking for 1M, pool cap 50k | no crash, no hang, no frame > 33 ms | 600 ticks, **worst 4.0 ms**, avg ≈ 1 ms; 132M spawn requests rejected by budget, total damage conserved |
| Heap allocations per tick in steady state (1 and 4 threads) | 0 | **0** (counting allocator test) |
| Determinism: per-tick checksums, 1 thread vs 4 threads, 20k projectiles | identical | **identical** |

### Rendering (fixed draw count, independent of projectile count)

- 20 draws per frame: background, map, trails, projectiles, flashes, players (HDR); 11 bloom passes; composite, players (LDR), text.
- Projectile data goes to the GPU as **6 raw `memcpy` uploads of the sim's SoA columns**, with no per-frame repacking (about 2 MB at 50k).
- llvmpipe (software) at 1600×900: duel ≈ 45 ms/frame, 50k ≈ 190 ms, 250k ≈ 470 ms. This only shows correctness. It is not a GPU result.
  After the blob pass (richer fragment shaders, same 20 draws) llvmpipe measures roughly duel ≈ 55-70 ms and 50k ≈ 250-300 ms (best of several runs on a noisy shared VM, so ±20%).
  Software rasterisation is ALU-bound, so this is the pessimistic view; the extra cost is analytic shading, not draw calls or uploads.

### What's in

**M1:** wgpu 30 HDR pipeline (`Rgba16Float`), bloom (13-tap down / tent up, soft-knee threshold), ACES tonemap, chromatic aberration, vignette and grain.
120 Hz fixed timestep with render interpolation. Deterministic PCG32 and `libm` math.
Player controller with coyote time, jump buffer, variable jump, wall-slide/wall-jump and block.
Procedural squash-and-stretch, lean, recoil, blink and hit-flash. The "Foundry" map in Neon Ink.

**M2:** SoA projectile pool (zero alloc, swap-remove, packed meta).
Static collision grid with sub-stepping (tunnelling-proof, tested at 300 m/s).
Counting-sort spatial hash. Homing. Bounded event and visual queues.
GPU trails anchored at the last bounce, impact/hit/block/kill flashes, stress scene, perf overlay (CPU, sim and GPU-timestamp timings), criterion benches.

### Things done earlier than planned

- **Readability under chaos** (planned for M3). At 50k+ bullets, additive glow whited out the screen.
  Bullet halos, trails, flashes, bloom and exposure now scale with on-screen density, while the owner-coloured cores stay.
  Players are drawn a second time *after* tonemapping, so they're never washed out.
- **Damage-conserving spawn budget** (part of M4's degradation). When a shot doesn't fit, an evenly spread subset spawns, carrying the shot's full damage.
  Spawn work is O(spawned), never O(requested). This took the pathological case from ~7.7 ms to ~1.1 ms per tick.

### Optimization pass: where the time went and what changed

Profiled first (`cargo run --release -p ss_sim --features profile --example profile`), then changed what the profile showed.

| Finding | Action | Result |
|---|---|---|
| Integrate is 60–68% of the tick and already scales ~3.4× on 4 threads. More threads won't help; **per-bullet cost** is the problem (67 ns single-thread, ~7 ns of real work) | Rewrote the pass: no bounds checks, `prev`/`flags` written in-pass, divisions and sqrts removed from the common path, homing runs every 2nd tick (staggered, 2× rate) with 1 sqrt instead of 2 | 67 → 36 ns/bullet |
| Spatial hash was 25–29% of the tick, **single-threaded**, and only existed to test bullets against 2–4 players | Fused the player-hit test and the bot's threat counting into the parallel integrate pass. The hash is gone from the tick; `SpatialHash` stays in the crate for M4's merge degradation | −25% |
| Flag scan and hit resolution were serial | One scan that skips 8 zero flags at a time, resolved in ascending bullet order (deterministic) | 6% → 4% |
| Per-bullet `alive`/`owner` branches in the target loops | Per-owner enemy lists built once per tick | −12% |
| Render re-uploaded 10 MB of columns every frame even without a new sim tick | Bullets are interpolated on the GPU, so frames with no new tick skip the upload | saves up to 50% of uploads at 240 Hz |

**Net: 50k 1.29 → 0.69 ms/tick (−47%), 250k 5.98 → 2.99 ms/tick (−51%).** Determinism (1 vs 4 threads), zero allocation and every other test still pass.

**What I decided *not* to do, and why**
- **GPU-simulate the bullets.** The sim must be bit-identical across machines for rollback netcode, and GPUs don't guarantee that across vendors. Hit results would also have to be read back, adding frame latency. The GPU is for cosmetic work: particles, trails, bloom (M3).
- **More threads.** Already at ~85% scaling efficiency, and what remains is 95% inside one parallel loop.
- **Wider SIMD** (`-C target-cpu=x86-64-v3`): measured, no change. The loop is scalar and branchy. Real SIMD needs a structure-of-scalar-columns rewrite, worth it only if a profile on target hardware says integrate is still the bottleneck.

## Steam integration

Behind `--features steam` (steamworks-rs; the default build has no Steam dependency). Covered: init with relaunch-through-Steam;
lobbies with overlay invites and join-from-friends-list (verified mod set, version and initial state); P2P over Steam Datagram Relay
for the rollback netcode; 15 achievements and 14 stats that only count confirmed frames; rich presence; Workshop (subscribed mods load
automatically, `--workshop-upload`, auto-download of a host's mods); overlay pause; Steam Deck fullscreen; packaging and SteamPipe scripts; a
golden cross-platform checksum test in CI. Details, the partner-site checklist and what still needs a real Steam account to verify:
[`STEAM.md`](STEAM.md).

## M6 report: rollback netcode

Full details: [`NETCODE.md`](NETCODE.md).

![netsim](docs/media/m6-netsim.jpg)
*`--net-sim 80,30,8`: a match against an in-process peer over a simulated 80 ms / 30 ms jitter / 8% loss link (overlay: rollbacks, resimulated ticks, packets, dedupe).*

### What's in
- **Snapshots:** `World::save` / `World::load`, allocation-free after warm-up; 0.25 ms to save 50,000 bullets.
- **Rollback session** (`ss_net`): input delay, prediction, batched rollback, stall at the prediction limit, redundant input resend (no
  retransmit logic), RTT and frame-advantage pacing, 2 to 4 players, plain UDP.
- **Desync detector:** state checksum every 30 frames, compared only once inputs are confirmed; both peers report the frame and checksums.
- **Lobby:** `--host` / `--join` refuse a different **mod set**, sim version or **initial state** with a readable reason.
- **VFX dedupe during rollback:** visual event ids are stable across re-simulation, so replayed ticks don't double effects.
- **Mod scripts are stateless** (fresh WASM instance per call) so re-simulation is safe; in netplay a failing call voids only that call.
- Checksum now also covers menu state, Equalizer state and compiled loadouts.

### Verified here
- Rollback equals a straight run over whole matches, including after simulating wrong inputs (5 sim tests, mutation-checked), also with
  the neon_pack scripted cards.
- Over a simulated network (60 to 150 ms, jitter, up to 15% loss, duplicates, a 1.5 s blackout) every peer's checkpoints equal an
  authoritative replay of the confirmed inputs; an injected desync is detected by both peers.
- Two real processes (`--host` and `--join` on loopback, Xvfb) played and finished with the same score, and a join with a different mod
  set was refused.
- 50,000 bullets live over a lossy link for 30 s: 119 identical checkpoints, no desync.

### Not verified / known gaps
- Cross-platform (Windows / macOS / ARM) determinism: only Linux x86-64 was run.
- Real internet conditions; no NAT traversal / relay / matchmaking; dropped peers end the match.
- At 50k bullets the p99 rollback tick (about 10 to 13 ms in the soak) is over the 8.3 ms tick budget; at 10k it is under 3.5 ms.

## M5 report: modding

Full guide: [`MODDING.md`](MODDING.md). The example pack [`mods/examples/neon_pack`](mods/examples/neon_pack/) loads by default.

| Mod bullet shader `neon_pack:plasma` (Plasma Rounds + stacking) | Mod map **Twin Towers** with the mod `neon_pack:zap` effect |
|---|---|
| ![plasma](docs/media/m5-plasma.jpg) | ![twin towers](docs/media/m5-twin-towers.jpg) |

### What's in
- **Mod folders + `mod.toml`**: id, semver version, `api = "^1.0"`, `[dependencies]` with semver ranges, `load_after` hints. Deterministic
  load order, cycle and missing-dependency detection, per-mod all-or-nothing disable (a broken mod and its dependents are off, the rest
  load). **Mod-set hash** (FNV-64 over ids, versions and file bytes) for netplay to compare.
- **Cards** in RON, same format as core, namespaced `modid:`. New actions `Script(name, param)` and `Vfx(name, magnitude)`, and
  `visuals.bullet_style`.
- **WASM scripts** (wasmtime): one batched `ss_run` per mod per tick with a read-only world view, returning commands (spawn, damage, heal,
  status, explode, vfx, impulse) that go through the same budgets as built-in cards. **Fuel** (5M per call) instead of a timer so
  every machine kills a runaway mod on the same tick, 16 MB memory cap, import allow-list (`rng`, `log` only), NaN canonicalisation,
  and any trap disables that mod's scripts without stopping the match.
- **Data-driven VFX**: emitters, named effects and overrides of built-in events in RON, validated, priority-aware, subject to the
  quality presets and budget scaler.
- **Validated bullet shaders**: one sandboxed WGSL function per style (no loops, bindings, globals, discard or textures; ≤ 4 KB),
  checked by text rules and then by naga with a typed probe call. All styles compile into the single projectile pipeline: one draw for
  any number of styles. A rejected snippet just keeps the default look.
- **Mod maps** (`--map`), validated (size, spawns not in solids, rect limits).
- **Hot reload** (`--dev`): cards, scripts, VFX and shaders reload into a running match within about a second.
- **VFX editor** (`--vfx-editor`): loops any effect, tune mod effects/emitters with the keyboard, save as a drop-in RON file.
- **Overlay**: mods, hash and problems on `F3`; a red problem count otherwise.

### Verified here
- `neon_pack` loads with zero problems: 7 cards, 1 map, 1 VFX file (2 emitters, 2 effects), 1 shader, 1 script (16 KB WASM).
- A full bot match with the scripted cards produces **identical checksums on 1 and 4 sim threads** (script calls and commands > 0).
- A WAT module with an infinite loop is stopped by fuel and disabled; a module importing anything else is rejected; bad shaders
  (loop, binding, two functions, wrong signature, syntax error, discard) are all rejected and the default shader still validates.
- Loader tests: bad manifests, API mismatch, missing/wrong dependency versions, load-order cycles, namespacing.
- Screenshots above are headless (llvmpipe). The VFX editor was started under Xvfb and ran; it was **not** driven by real key presses
  here, and hot reload was not exercised end to end in a window (the reload path compiles and uses the same functions as startup).

### Deviation from the architecture doc
The doc said WIT / component model. It's a **versioned core-WASM ABI** instead (fixed 48-byte little-endian records in one 64 KB buffer,
one call per mod per tick). It's cheaper per call, byte-for-byte deterministic, and buildable from any language without `wit-bindgen`.
See MODDING.md for the reasoning.

### Not moddable yet
Sounds, sprites/textures, game modes, UI panels, post-processing shaders. Maps load at startup only (no hot reload).

## M4 report: effects, cards, abilities, parry, arena laws

| Card pick (flip-in, hover glow, the picker's blob watching) | Arena-law vote (markers per player, trailing player breaks ties) |
|---|---|
| ![pick](docs/media/m4-pick.jpg) | ![vote](docs/media/m4-vote.jpg) |
| **Volatile Map** crates/barrels, Mini-Turret, Holo-Decoy, ability pips | **First to 5**: match over after drafts and two law votes |
| ![abilities](docs/media/m4-abilities.jpg) | ![match](docs/media/m4-match.jpg) |

### Cards (data only: `assets/cards/core.ron`, 50 cards)
- A card is **stat modifiers + triggers + visuals**; no code. Stacking is order-independent `(base + adds) * muls`, clamped, with
  **soft caps** (diminishing returns) on bullet size and blast radius so no build covers the arena.
- **Triggers** (`Fire Hit Bounce Kill Block Expire Ability Parry Guard RoundStart`) run **actions**: split, ring, explode, zap, heal,
  slow, burn, bolt, reload, cooldown cuts, fuse, field, freeze, clear-enemy-shots, counter-laser, charge-shot, AoE immunity, equalize.
- **Bounded trigger loop** (ARCHITECTURE §3): iterative FIFO, never recursion; an 8-generation depth limit; 4096 actions/tick with a
  bounded deferred queue; effect damage (blasts, zaps) never re-triggers On-Hit. Stacking *Split Decision* ×12 and firing into the floor
  engages the depth limit instead of exploding (`tests/features.rs`).
- **L2 degradation** is in: above 50% of pool capacity, bullets sharing a 0.5 m cell, owner, archetype and heading octant merge
  (damage-conserving, tested). The HUD shows `CHAOS OVERFLOW ×n` whenever any degradation is active.

### Your design-doc additions
- **Ability Slot**: starts empty. 7 base abilities as cards: Phase Dash (intangible, phases through platforms ≤ 0.75 m but never the
  arena shell), Grapple Hook (terrain pull / opponent yank), Holo-Decoy (absorbs a shot, homing bullets chase it), Gravity Pulse,
  Mini-Turret, Nullify Pulse (dome erases enemy bullets, blasts and fields), Phase Anchor (lethal hit within 4 s rewinds to 40% HP,
  once per round). Charges + cooldowns; HUD pip above each player.
- **Draft gating**: base abilities only while the slot is empty (then removed from that player's pool); ability modifiers only once you
  hold one, tag-specific ones (Movement / Deployable / Control) only for matching abilities. 6 universal + 3 tag modifiers.
- **Tap = parry, hold = block**: 0.18 s reflect window (1.5 s cooldown on success, 4.5 s on a whiff); hold past it for a sustained
  block that drains a shield meter. Parried bullets fly back at the shooter, owned by the parrier. 8 parry cards (Shockwave Clear,
  Cryo-Counter, Hyper-Reflect, Mirror Split, Chain Parry, Phantom Counter, Parry Siphon, Kinetic Battery).
- **Counterplay**: Thick Skin (single hit capped at 35% Max HP), Reflective Ward, Equalizer, Nullify Pulse and Phase Anchor;
  point-blank self-damage for extreme blasts; **underdog drafts** (trailing by 2+ rounds → 4 cards).
- **Arena Laws**: vote every 2 rounds or at match point; 3 random laws, 10 s, ties go to the trailing player's vote (random if nobody
  trails); lasts 2 rounds. All 8 laws: Low-Gravity Chaos, Ricochet Arena, Bullet Time, Glass World, Hyper-Cooldowns,
  **Closing Ring** (shrinking damaging boundary), Bounty on the Leader (glowing crown), **Volatile Map** (destructible crates +
  chain-reacting explosive barrels).
- **Ghost pings** (3+ players): eliminated players drop a slow zone at their cursor every 6 s.

### Choices I made where the doc left options open
Slot replacement = remove other base abilities once filled (the doc's recommendation) · underdog = 4 cards (no extra reroll input) ·
keys: block/parry `RMB`/`S`, ability `Shift`/`E` · your Thick Skin replaced the earlier card of that name · first to 5 rounds so
"match point" exists.

### Verified here
- 109 tests pass: card parsing/validation/gating, soft caps, stacking order, parry/block/anchor/decoy/turret/nullify/dash behaviour,
  depth limit, Equalizer, laws, underdog offers, vote tie-break, merge damage conservation, and **a full bot match (drafts, votes,
  first to 5) with identical per-tick checksums on 1 and 4 threads**. Zero heap allocation per steady-state tick still holds.
- No sim regression: 50k bullets 0.60 ms/tick, 250k 2.45 ms/tick (merging disabled for raw throughput).
- Not verified: GPU cost of the new entity/UI passes on real hardware (2 extra draws per frame here); game feel/balance of the 50
  cards beyond bot-vs-bot sanity runs.

## M3 report: GPU particles & juice

Everything below is **cosmetic and outside the deterministic sim**. The only input from the sim is the one-way `VisualEvent` stream (each event's `id` goes through a bounded dedupe, so M6 rollback re-simulation cannot double an effect). All sim tests (determinism, zero-alloc, pathological) are untouched and still pass.

### What's in

| Feature | How it works |
|---|---|
| **GPU particles** | One compute pass (`init`, `update` (indirect-sized), `emit`, `finalize`) on GPU storage buffers: particle pool, two ping-pong alive lists, a free-list stack and counters. The CPU uploads only compact 48-byte spawn requests (a burst is one request, expanded on the GPU with a binary search over CPU-built prefix sums). The draw is a single `draw_indirect` whose instance count is written by the GPU. **No CPU readback anywhere** (a `debug-readback` feature exists for tests only). Capacity per preset: 32k / 131k / 524k / **1,048,576**. |
| **Look** | Soft filled round **blobs** and thin velocity-aligned **streaks** (they stretch with speed). Colour over lifetime runs white-hot, yellow, orange, owner colour; sizes pop then shrink. Emitters are plain data structs (curves for size/alpha/colour, spread, drag, gravity, burst counts) that M5 can load from RON. A per-emitter `additive` slider blends from solid blobs to additive sparks. |
| **Event effects** | Muzzle sparks + puff, wall-impact sparks + dust puff, hit blobs + sparks + ink drops, block ring of sparks, **kill explosion that scales with overkill** (`magnitude`: blobs, embers, sparks, ink), landing dust, jump puff, fizzle pop. |
| **Decals** | A 2048x1152 world-mapped accumulation texture. New ink splats / scorch marks are stamped by one small instanced pass (only on frames with new marks); compositing is one fullscreen fetch inside the HDR scene pass, so a decal costs nothing after placement. Marks are masked at stamp time (full strength on map blocks, 45% on the backdrop) and wiped each round. |
| **Distortion** | Up to 64 shockwaves render into a half-res `Rg16Float` UV-offset buffer. The composite pass adds it to its sampling UV, so scene **and** bloom refract. With no active wave the pass is skipped (one clear after the last wave ends). |
| **2D lights** | Up to 256 point lights (muzzle, impact, hit, block, kill). **Design choice:** each light is one instanced quad covering only its radius, blended as `dst * (1 + light)`, so it illuminates whatever is already drawn (map, decals, backdrop) with no per-pixel loop over lights and no tile lists. Cost is bounded by the light-count and radius caps. Lights are drawn *before* bullets and particles, so those stay unlit. |
| **Juice** | Trauma-based screen shake (trauma^2, smooth quintic value noise, decaying), render-side **hit-stop** (2-6 frames on hits and kills: the renderer re-presents the last HDR+bloom frame while the sim keeps ticking, so the picture jumps ahead afterwards), a camera punch/zoom spring on kills and round end, and short chromatic-aberration pulses. Shake and punch move the camera used by **all** passes (`Renderer::camera_with`); mouse aiming (`screen_to_world`) uses the un-shaken camera. |
| **Budget scaler** | An EMA of GPU time (timestamp queries via `GpuTimer` when supported, else CPU frame time) drives `s` in [0.1, 1], with hysteresis and a slow probe. It scales spawn rate, particle lifetime, bullet-trail length, bloom intensity and bloom depth. Per-preset frame targets: 14 / 11 / 8 / 6.5 ms. |
| **Presets** | **Low / Medium / High / Insane** (`--quality`, `F4`). They set particle capacity, per-frame spawn budget, light/shockwave counts, decal budget, bloom resolution (quarter-res on Low) and depth, and whether distortion runs. Low: 32k particles, no distortion, quarter-res 4-level bloom. Per-effect switches: `F6`-`F9`, `--vfx-off lights,decals,...`. |
| **Accessibility** | `F5` / `--reduced`: shake x0.2, punch x0.3, pulses x0.25, distortion x0.35, lights x0.5, no hit-stop. |
| **Readability in chaos** | The renderer's density factor (`G.t.w`, from bullet count) and a CPU estimate of live particles feed the particle shaders: size, opacity and saturation fall as the arena fills. Wall impacts/fizzles are stride-sampled and fade out in dense scenes; trauma and pulses are capped (a flood of hits cannot pin the camera); hit-stop is off above 50% density. Particles, lights and decals are drawn **below** bullets (a small deviation from the ARCHITECTURE diagram, so owner-coloured bullet cores stay on top), and players are still drawn last in the LDR pass. |

### How it combines with the CPU flashes
`Visuals` (flashes) is unchanged. Hits, kills, blocks, muzzle, land and jump still feed it, and particles, lights, decals and shockwaves add **on top**. Wall impacts and fizzles (the highest-volume events) go only to VFX, which replaces their flash with sparks + light + decal (`--legacy-flashes` restores the old double-up, done in `game/src/main.rs::feed_visuals`). The flash budget stays capped at 768 spawns/frame.

### Measured here (CPU only, no GPU)
Container: 4-core Xeon VM, rendering on **llvmpipe**. These numbers show correctness and CPU cost, **not GPU performance**.

| What | Result |
|---|---|
| `Vfx::consume` + update + list build per frame, mixed event stream (`cargo run --release -p ss_vfx --example cpu_cost`) | 100 events: 8-22 us; 1,000 events: 31-197 us; 10,000 events: 46-1,000 us; 100,000-event flood: 0.26-10 ms (Low to Insane). The sampling gate makes a dropped wall impact cost ~2.6 ns |
| Heap allocations in the VFX CPU hot path (3000 events/frame, Insane, 400 frames, counting allocator) | **0** |
| Bounds under a 200,000-event single-frame flood (Insane) | requests <= 4,128, particles <= 2x frame budget, decals <= 256, lights <= 256 (unit test) |
| GPU pool integrity on llvmpipe (headless compute smoke test) | `free + alive == capacity` after every frame, all slots return to the free list, pool exhaustion drops silently without counter wrap, a quality switch reallocates cleanly, decal/light/shock passes record with zero validation errors |
| Draw calls added to a frame | decals 1, lights 0-1, particles 1 (indirect), distortion 0-1, decal stamps 0-1, plus 1 compute pass (3-4 dispatches). 20 -> 23 draws in a duel |
| llvmpipe, 1600x900, 50k stress, High (frame submit+wait) | ~192 ms with all VFX categories off vs ~222 ms on (noise about +-10%); the M2 baseline was ~190 ms |
| llvmpipe, 1600x900, ~975k live particles, Insane | ~1 s/frame (a CPU rasteriser; this only shows that 1M particles run correctly end to end) |

### Not measured / unverified (needs real hardware)
- **1M particles <= 3 ms GPU** on a GTX 1660-class GPU. Run `--quality insane --particles 1000000 --novsync` and read the overlay's `gpu` line (timestamp queries). The design targets it (40-byte particles, one indirect draw, no readback), but it is **not verified**.
- **Full post-FX stack <= 2 ms** at 1080p (distortion + bloom + composite). Unmeasured.
- The budget scaler's thresholds were tuned in unit tests, not against a real GPU's frame times.
- The GL backend has no vertex-stage storage buffers, so the indirect particle draw needs Vulkan, Metal or DX12 (no fallback path is provided).

### Known gaps / trade-offs
- Hit-stop freezes the *picture*, not the sim (as required), so after a freeze the view jumps ahead by the elapsed sim time (<= 0.12 s). Shake has no roll (the view transform is scale + offset).
- Particles do not collide with the map (they pass through blocks). Impact sparks fan away from the wall, so this is rarely visible.
- Lights: no clustered/tiled lighting and no bullet-as-light sampling. Overlapping lights multiply, so count and per-light intensity are capped and scaled by density.
- Decal masking uses the first 64 map rectangles; any more are treated as backdrop.
- The overlay's live particle count is a CPU model (each burst schedules its own expiry), not a GPU readback. Spawns that find no free slot are dropped silently by design.

### Known gaps / next (sim side)
- The checksum (0.8 ms at 50k; tests and netplay only) is single-threaded.
- L2 degradation (merging co-located projectiles) arrives with the effect system in M4. At very high counts, reducing the *number* of bullets beats any per-bullet speedup.
- GPU performance targets are unverified until run on real hardware (see above).
