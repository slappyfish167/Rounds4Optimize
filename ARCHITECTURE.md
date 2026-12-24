# Architecture

Working title: **Stackshot**. It's an original 2D arena shooter where cards stack into absurd builds.
This doc answers the "Before writing code" section of [`PROMPT.md`](PROMPT.md).

---

## 0. Guiding decisions

| Decision | Choice | Why |
|---|---|---|
| Language | Rust stable | Memory safety plus zero-cost abstractions, and `panic`-free sim is enforceable with lints. |
| Sim numerics | `f32` under strict rules (see §7), behind a `Real` alias | IEEE `+ - * / sqrt` are correctly rounded on every target, so they're deterministic. Fixed-point was considered: it's equally deterministic, but slower to write and harder for modders, with no SIMD win on modern CPUs. `Real` keeps a swap to fixed-point possible if the desync detector ever proves otherwise. |
| Storage | Bespoke SoA pools per entity kind, not a generic ECS | See §2. |
| Rendering | `wgpu`, HDR `Rgba16Float`, GPU-driven particles | One API for Vulkan, Metal, DX12 and GL, with compute shaders everywhere. |
| Sim ↔ VFX | One-way event queue. VFX never feeds back into the sim | Visuals can scale freely without touching determinism. |
| Modding | Data files (RON) first, WASM (`wasmtime`) second | Most cards need no code, and code is sandboxed and metered. |
| Netcode | Rollback on the deterministic sim (M6) | The sim state is a few flat arrays, so snapshots are memcpys. |

### Workspace layout

```
engine/
  core/      fixed timestep, Real math, deterministic RNG, budgets, checksums
  sim/       storage pools, players, projectiles, map collision, spatial hash, events
  render/    wgpu device, HDR targets, render graph, sprite/projectile/trail passes, post-FX
  vfx/       GPU particle system, decals, lights, shake/hit-stop, VFX budget scaler
  audio/     (M7) procedural sound bank, voice-limited mixer, cpal output
game/        the binary: front end + menus, input/gamepads, settings, HUD, local/online matches
  mods/      (M5) mod discovery, manifest/semver/deps, load order, mod-set hash
  script/    (M5) wasmtime host (fuel, memory caps, import allow-list)
  net/       (M6) rollback session, wire format, lobby, UDP + simulated network
  platform/  Steam (feature) or offline: lobbies, relay transport, achievements, presence, Workshop
mod_api/     (M5) versioned core-WASM ABI records + guest SDK
mods/examples/
benches/     criterion benches + headless stress scenes
tools/       VFX editor, replay runner
```

---

## 1. One sim tick (fixed 120 Hz)

```mermaid
flowchart TD
    A[Inputs for tick N<br/>local + network] --> B[Player sim<br/>move, jump, wall-cling, block]
    B --> C[Weapons fire<br/>→ spawn requests]
    C --> D[Spawn resolve<br/>budget check, degradation L1/L3]
    D --> E[Projectile integrate<br/>gravity, drag, homing<br/>rayon chunks, independent]
    E --> F[Map collision + bounce<br/>static tile/segment grid<br/>emits Bounce events]
    F --> G[Flag scan, 8 at a time]
    G --> H[Apply hits/bounces<br/>ascending order, emits events<br/>player hits tested inside the integrate pass]
    H --> I[Event resolution loop<br/>bounded FIFO, depth counter,<br/>card triggers → events/spawns]
    I --> J[Apply damage, status,<br/>deaths, round state]
    J --> K[Despawn<br/>lifetime / out-of-bounds]
    K --> L[Degradation L2<br/>merge same-cell projectiles]
    L --> M[Emit visual events<br/>one-way → VFX queue]
    M --> N[State checksum<br/>debug + netplay]
```

All sorting, merging and ordering keys are deterministic: entity index, then a stable ID. There is no `HashMap` iteration anywhere in the sim. Parallel steps (E, F) only touch per-projectile data, so thread scheduling can't change the result.

## 2. Storage layout

A generic ECS optimizes for many archetypes with unknown queries. This game has the opposite shape: about 99% of entities are projectiles, which all have the same known columns. Bespoke pools give us:
- contiguous, SIMD-friendly hot loops with no query or archetype indirection,
- a deterministic iteration order for free,
- a rollback snapshot that's a `copy_from_slice` per column into a preallocated ring.

```rust
struct ProjectilePool {           // capacity fixed at startup (default 262_144)
    // hot: touched every tick (one column per component)
    pos: Vec<Vec2>, vel: Vec<Vec2>,
    prev: Vec<Vec2>,                      // for render interpolation
    anchor: Vec<Vec2>,                    // last bounce/spawn point, used for trails
    // warm
    radius: Vec<f32>, damage: Vec<f32>, life: Vec<f32>,
    bounces: Vec<u16>, merged: Vec<u16>,  // merged = how many bullets this one represents
    // cold / identity
    meta: Vec<u32>,                       // packed archetype (16) | owner (8) | depth (8)
    id: Vec<u32>,                         // stable ID: VFX dedupe, homing targets
}
```

The render-facing columns (`pos`, `prev`, `vel`, `anchor`, `radius`, `meta`) are uploaded to the GPU as raw instance buffers with a plain `memcpy`. There's no per-frame repacking.

- **Archetypes:** a player's card stack is compiled once per round into a `ProjectileArchetype`: behavior flags, trigger lists, visual traits. Bullets store a 2-byte index into it, not their own copy of every modifier. That keeps a bullet at about 48 bytes. 50k bullets is about 2.4 MB, and a rollback snapshot of them copies in about 0.25 ms.
- **Removal:** swap-remove keeps the arrays dense, and the resulting order is deterministic.
- **Other kinds** (players ≤ 4, area effects, pickups) are small AoS arrays. The map is static: a tile grid plus segment list built at load time.
- **Zero allocation:** every `Vec` is allocated once at startup with fixed capacity. A counting global allocator in tests asserts 0 allocations per tick once the sim is warm.

## 3. Event queue & budgets

```rust
enum SimEvent { Fire, Hit, Bounce, Kill, Block, Expire, Explode, /* mod-defined: */ Custom(u16) }
struct EventRecord { kind: SimEvent, depth: u8, source: u32, target: u32, pos: Vec2, value: f32 }
```

- Triggers never call each other directly. A card's `on_hit` pushes new events or spawn requests into the queue, which turns recursion into iteration.
- Each record carries `depth`. Child events and child projectiles get `depth + 1`.
- Per-tick budgets (data-driven, in `budgets.ron`):

| Budget | Default | On overflow |
|---|---|---|
| `max_projectiles` | 262,144 | L3 conservation (§4) |
| `spawns_per_tick` | 16,384 | L1 coalescing |
| `events_per_tick` | 65,536 | Defer to next tick (bounded) → coalesce |
| `max_depth` | 8 | Triggers stop firing past this depth ("chain limit", stated in card text) |
| `wasm_fuel_per_tick` | per mod | Mod disabled for the match, with a message |

## 4. Degradation

There are two separate degradation systems, for a reason:

**Sim degradation reacts only to deterministic counters** (projectile count, queue length), never to wall-clock time. If it reacted to time, two peers on different hardware would degrade differently and desync. Every level is **damage-conserving**, so results stay close to the "ideal" game.

| Level | Trigger | Action |
|---|---|---|
| L0 | normal | Nothing |
| L1 | spawns this tick > budget | A split into *k* children becomes ⌈*k*/2⌉ children with 2× damage each |
| L2 | live > 50% capacity | Per spatial cell, merge projectiles with the same (owner, archetype, 8-way heading bucket): sum damage, average position and velocity, add up `merged`, grow radius by √n (visual size capped) |
| L3 | live = capacity | Spawns that don't fit add their damage to their parent projectile instead. Nothing is silently lost |
| Events | > `events_per_tick` | Defer extras to next tick (FIFO). If the deferred queue is full, coalesce by (kind, target): 500 explosions on one target become one explosion with the summed damage and a bigger radius |

The HUD shows a small "CHAOS OVERFLOW ×n" tag whenever L1+ is active.

*Optimization note:* the per-tick spatial hash was removed. Player hits and bot threat counts run inside the parallel integrate pass (profile showed the hash was 25–29% of the tick for 2–4 targets). The hash module remains for L2 merging, which builds it on demand.

*L2 implemented in M4* (`World::merge_pass`, every 4th tick above `merge_above`).

*Implemented so far (M2):* L1/L3 at the spawn site. If a shot or emitter request doesn't fit in the remaining pool room or spawn budget,
an evenly spread subset spawns, carrying the full requested damage (`merged` records the factor). Spawn work is O(spawned), never O(requested).

**VFX degradation is cosmetic, so it may use real frame timings** (see §6).

## 5. One rendered frame

```mermaid
flowchart LR
    S[Sim state N-1, N] -->|interpolate α| U[Upload instance buffers<br/>1 write per stream]
    VE[Visual events] --> VS[VFX spawn buffer]
    U --> P1
    VS --> C1
    subgraph GPU
      C1[Compute: particle<br/>spawn/update/compact] --> C2[Indirect args]
      P1[Background + map] --> P2[Decal composite]
      P2 --> P3[2D lights, tiled]
      P3 --> P4[Trails, instanced ribbons]
      P4 --> P5[Projectiles, instanced SDF quads]
      C2 --> P6[Particles, indirect, additive]
      P5 --> P6
      P6 --> P7[Players + outline<br/>always on top]
      P7 --> D[Distortion buffer<br/>shockwaves]
      D --> B[Bloom<br/>6-mip down/up]
      B --> F[Composite: distortion,<br/>chromatic aberration, tonemap,<br/>vignette, grade, grain]
      F --> UI[UI / egui] --> SC[Swapchain]
    end
```

### Render graph and GPU budget (1080p, GTX 1660-class, "Insane" preset)

| Pass | Target | Est. cost |
|---|---|---|
| Background + map | HDR `Rgba16Float` | 0.10 ms |
| Decal composite (accumulation tex, 2048²) | HDR | 0.05 ms |
| 2D lights (tiled, up to 4k lights) | HDR (additive) | 0.30 ms |
| Trails (50k tapered ribbons) | HDR (additive) | 0.30 ms |
| Projectiles (50k instanced quads, 1 draw) | HDR | 0.25 ms |
| Particle compute (1M) | storage buffers | 0.60 ms |
| Particle draw (1M, indirect, small quads) | HDR (additive) | 1.50–2.20 ms (overdraw-bound) |
| Players + outline | HDR | 0.05 ms |
| Distortion (≤ 64 shockwaves) | `Rg16Float` half-res | 0.10 ms |
| Bloom (dual-filter, 6 mips) | mip chain | 0.45 ms |
| Composite + tonemap + post | swapchain | 0.20 ms |
| **Total** | | **≈ 3.9–4.6 ms**, inside the 6.9 ms of a 144 Hz frame |

The post-FX stack (distortion, bloom, composite) totals about 0.75 ms, under the 2 ms target. Draw calls stay in the single digits, with one draw per stream.

## 6. VFX system

- **Input:** the sim's `VisualEvent` ring (kind, position, direction, magnitude, owner color, archetype visual-traits index, event ID). During rollback re-simulation, events whose ID was already consumed are skipped (dedupe).
- **GPU particles:** a fixed-capacity storage buffer and a free list, both kept on the GPU. CPU uploads compact spawn requests only. Compute updates, kills and compacts, then writes the indirect args. There's no CPU readback.
- **Trails:** tapered, velocity-aligned ribbons anchored at each bullet's last bounce or spawn point (`anchor` column). They need no per-bullet history, survive swap-remove, and are generated entirely in the vertex shader. Length scales with speed and is clipped at the anchor, so trails never poke through walls after a bounce. Width and glow scale with damage.
- **Juice** (CPU side, cheap): trauma-based shake (smooth value noise, trauma² falloff), hit-stop (render-time freeze: the renderer re-presents the last HDR+bloom frame while the sim keeps ticking), and camera punch and zoom. *(Implemented in M3, `engine/vfx/src/juice.rs`.)*
- **Budget scaler:** an EMA of GPU frame time (timestamp queries when available, otherwise CPU frame time) drives a scale factor `s ∈ [0.1, 1]`, applied to spawn rate, particle lifetime, trail length and bloom resolution. Above a density threshold, cosmetic particles also fade and desaturate so players and bullets stay readable.
- **Readability guarantees:** players render after particles with a rim/outline pass, and every projectile carries its owner color in its core.
  *(Implemented in M2.)* Players are drawn twice: once in HDR, which feeds their rim glow into bloom, and once on the tonemapped output, so they're never washed out.
  A screen-density factor shrinks and dims bullet halos, trails, flashes, bloom and exposure as the arena fills, while bullet cores keep their owner colour.

*Implemented in M3 (`engine/vfx`, crate `ss_vfx`):*
- **Layout:** `Vfx` (CPU: events to requests/decals/lights/shockwaves, dedupe, budget, presets, juice) and `VfxGpu` (compute + draw passes). The VFX bind groups sit at `@group(2)`/`(3)`, so they never disturb the renderer's `@group(0)` globals.
- **Particle pool:** `particles[cap]` (40 B), ping-pong `alive[2][cap]`, a free-list stack and counters. Per frame, `update` (indirect dispatch sized by last frame's survivors) compacts survivors and recycles the dead, `emit` pops free slots for compact spawn requests, and `finalize` writes the next indirect draw/dispatch args. The invariant `free + alive == capacity` is tested on llvmpipe.
- **Draw order deviation:** decals, lights and particles are drawn *before* trails/bullets/flashes (not after the bullets as in the §5 diagram), so owner-coloured bullet cores are never covered by an explosion. Players remain last (HDR, then again in LDR).
- **Lights:** one instanced quad per light with `dst * (1 + light)` blending (cap 256). There is no per-pixel light loop, so cost is bounded by the light caps and no tiling is needed at this count. Tiled/clustered lighting stays an option if thousands of lights are ever wanted.
- **Distortion:** half-res `Rg16Float` UV offsets sampled by the composite pass, so bloom refracts with the scene.
- **Decals:** 2048x1152 RGBA8 accumulation texture, stamped on demand, composited with one fetch, masked at stamp time against the map rectangles.
- **Budget scaler:** EMA of GPU (timestamp) or CPU frame time gives `s` in [0.1, 1] with a dead band. It scales spawn rate, lifetime, trail length and bloom, while the presets Low/Medium/High/Insane fix the ceilings.

## 7. Determinism strategy

1. Fixed 120 Hz tick. Rendering interpolates and never feeds back.
2. Floating-point rules for sim code: only IEEE basic ops plus `sqrt`, no `mul_add`, and `libm` (pure Rust) for `sin`/`cos`/`atan2`/`exp`. There are no fast-math flags in Rust, and LLVM doesn't fuse ops without them.
3. RNG: `Pcg32`-style generator owned by the sim, seeded per match and split per subsystem. It's never thread-local, and never seeded from time.
4. No `HashMap`/`HashSet` iteration in the sim. Use sorted `Vec`s or index maps.
5. Parallel steps write only to their own index ranges. Reductions happen in a fixed order.
6. WASM mods: wasmtime with NaN canonicalization on, and **fuel** (deterministic) as the execution limit. There's no clock API.
7. A **replay test** runs a recorded input stream twice (and in CI on Linux, Windows and macOS) and asserts equal per-tick checksums. Netplay compares checksums every 30 frames once they are final (M6, see NETCODE.md).

## 8. Mod API surface (M5)

```
mods/my_mod/
  mod.toml          # id, version, api = "^1.0", deps, load-order hints
  cards/*.ron       # data-only cards composed from primitives
  vfx/*.ron         # emitters, curves, trails, decals, lights, shake
  maps/*.ron
  shaders/*.wgsl    # validated with naga, restricted bindings
  scripts/*.wasm    # optional, any language → WASM
```

Example data-only card:

```ron
Card(
  id: "my_mod:ricochet_storm",
  name: "Ricochet Storm",
  stats: [ Mul(bullet_speed, 1.3), Add(bounces, 3) ],
  triggers: [ On(Bounce, [ SpawnProjectile(count: 2, spread_deg: 30, damage_mul: 0.5) ]) ],
  visuals: ( tint: "#7CF8FF", trail: "spark", glow: 1.5, impact_vfx: "my_mod:zap" ),
)
```

**As implemented (M5):** the interface below was the plan; the shipped ABI is a versioned **core-WASM** ABI (exports `ss_api_version`,
`ss_io`, `ss_run`; imports `stackshot.rng`/`stackshot.log` only) with fixed 48-byte records in one 64 KB buffer: a `WorldView` plus
batched `CallRecord`s in, `Command`s out. Same principles (batched once per tick per mod, commands not mutation, deterministic helpers,
no clock/fs/net, fuel limits) but cheaper and without the component-model toolchain. Scripts are called via a card's
`Script(name, param)` action; read-only queries are the world snapshot. Full reference: [`MODDING.md`](MODDING.md).

Original plan (WIT, semver-versioned):
- **Host → mod:** `on-events(ctx, events: list<event>) -> list<command>`. It's called **once per tick per mod**, batched, and only with events from archetypes that use that mod's scripted effects.
- **Commands, not mutation:** the mod returns `spawn-projectile`, `apply-status`, `modify-stat`, `emit-vfx`, `deal-damage`. These go through the same budgeted queue as built-in cards, so a mod can't bypass the budgets.
- **Read-only queries:** `player(id)`, `projectiles-near(pos, r, max)`, `map-raycast`.
- **Deterministic helpers:** `ctx.rng()` and math helpers. There's no wall clock, filesystem or network access.

## 9. Art direction

The pick changes palettes, map shapes and post-FX defaults. The rendering tech is the same for all three.

**A. Neon Ink (chosen; evolved by the "blob pass").** The first Neon Ink pass was charcoal, outlined and bloom-heavy. The blob pass keeps its saturated owner colours and the "dark ground, bright bullets" readability rule, but moves the world and characters to a simpler, friendlier flat style (collision is untouched):

- **Players are balls with noodle limbs.** `visuals.rs` animates two feet (planted in the world, stepping when the body moves on; trailing in the air; bracing on walls) and a spring-driven free hand; the shader draws the legs and arms as quadratic curves to them. A round neon body rides above the feet (`BODY_RADIUS` / `BODY_LIFT`, mirrored in `avatar.rs`) with 2-3 translucent faceted shards (seeded per player from its colour), big oval eyes that follow the aim, a tiny ink mouth that changes by state (neutral / "o" when shooting / wavy when hurt / flat and narrowed when blocking / worried when low HP), a stubby hand holding a simple blocky gun, and a thin ink outline. The squash spring is under-damped so landings and hits jiggle. The second LDR pass and the rounded HP pill are unchanged, so players stay crisp at 250k bullets.
- **Map blocks are flat chunky colour.** One solid colour per map with a lighter top face, soft inner shading, chamfered free top corners (corners touching another block or wall are left square so nothing gets a notch) and cheap-noise streaks. Collision stays AABB-only. The look is a data-driven `Theme` (`color.rs`): `shapes` (default: `shapes = 1` fills the blocks with drifting, shade-shifting shapes over a near-black backdrop of the same, lit by a point light whose block shadows are analytic, in `scene.wgsl`; colours come from `SHAPE_PALETTES[World::map_index % 7]` as `[backdrop dark, mid, light, block dark, mid, light]`), then the classic `slate-pink`, `ice` and `sand`, chosen with `--theme <name>` or the `T` key. The arena shell is drawn darker so it frames the play area and keeps the HUD readable.
- **Backdrop is dark navy with analytic light.** A navy gradient with soft painted mottling, diagonal light shafts, shadow wedges cast by the interior blocks (an analytic ray-vs-box loop over up to 32 rects mirrored into the palette, with no extra pass) and two layers of drifting dust motes. The old dot grid is gone.
- **Bullets are glowing balls.** A slightly stretched ball with a white-hot nose, a short flickering flame and a long trail in the owner colour. The shape collapses to a plain dot for tiny bullets and when density is high (`G.t.w`), so crowds still read as simple dots.
- **Flashes are circle clusters plus streaks.** Bursts are 6 hash-seeded soft overlapping discs that expand and fade from white-hot through yellow to the owner colour. Sparks are hair-thin tapered streaks (about 1-2 px at any zoom). Kills layer two clusters, a white-hot core, a spray of streaks and a crisp shockwave ring. Everything is analytic inside one quad per CPU-spawned flash; the GPU particle system is separate work.
- **Post is punchy.** Bloom 0.8 over a threshold of 1.0 (only neon blooms), vignette 0.5, light grain, and chromatic aberration that spikes with the hit pulse. `Juice::kick` adds a directional camera shove on shots, hits and kills, scaled by the shake slider.

Palette tokens: owner colours `#FF3D7F #3DF5FF #B6FF3D #FFB23D`, ink `#0A0D1A`, backdrops from `#15233F` to `#070B18`; slate-pink block `#9C6286` / top `#D08FB0`, ice `#C4DCF0` / `#F2FAFF`, sand `#B59563` / `#E3CC96`.

**B. Paper Cut.** Warm paper backgrounds (`#F2E8D5`, `#D9C7A7`), layered cut-paper parallax, bold flat primaries (red `#E63946`, blue `#1D4ED8`, yellow `#FFC93C`, ink black `#1B1B1B`). Bloom stays restrained, and effects read as bold graphic shapes, confetti and paint. It's more distinctive and poster-like, but harder to keep readable at 50k bullets on a light background.

**C. Void Arcade.** Near-black (`#05060A`) with a faint grid, and everything drawn as glowing vector outlines in an electric palette (violet `#9B5CFF`, cyan `#00E5FF`, magenta `#FF2BD6`, white-hot cores). Bloom, chromatic aberration and optional scanlines are pushed to the max. It's the most "crazy" looking, but the least characterful players.

## 9b. Cards, abilities and laws (M4)

- **Data flow**: `CardPool` (RON, sorted by id) → per-player `Loadout::compile(cards, base, law)` → gun / movement / HP /
  per-player projectile archetype (`player_arch(i)`) / flattened `(On, Action)` triggers with a bitmask. Recompiled on picks, at round
  start (laws, bounty standing) and by Equalizer. Stat modifiers fold in card-id order so stacking is bit-exactly order-independent;
  triggers keep pick order.
- **Categories and the draft filter** (see `docs/CARDS.md`): every card has a primary `Category`. `SimConfig.card_filter`
  (`CardFilter`: category bitmask + card ids) is resolved once into per-index flags on the `CardPool`; `CardPool::eligible` rejects
  filtered cards, an all-off pool skips drafts, and the resolved filter is hashed into `World::checksum` (initial-state check).
- **Events → triggers**: every sim event carries `actor`, `arch`, `dir`, `depth`. `run_triggers` walks last tick's deferred events then
  this tick's queue by index (FIFO; actions may append). Projectile events only fire the holder's own archetype; effect damage uses
  `EFFECT_SOURCE` and never re-triggers On-Hit. Depth ≥ `max_depth` stops a chain; exceeding `triggers_per_tick` defers whole events.
- **Damage pipeline** (`damage_player`): intangibility → block/parry/AoE-immunity by damage kind → law multiplier → damage cap →
  HP → Phase Anchor rewind or kill (credit: attacker, else last hitter).
- **Targets**: integrate tests bullets against up to 8 targets (players, then decoys/turrets); effect fields (attract / erase / slow)
  and dynamic props are applied in the same parallel pass. All entity lists are capped and preallocated.
- **Round flow**: Fighting → Ending → Picking (losers, gated + weighted offers, underdog 4) → Voting (every 2 rounds / match point)
  → Fighting; first to `rounds_to_win` → MatchOver → reset. All driven by `PlayerInput`, so it is deterministic and netcode-ready.
  Since the game-modes work every number here comes from `World.ruleset` (`engine/sim/src/ruleset.rs`; defaults = the values
  above), the round winner is mode-dispatched (`World::round_winner`, `Winner::{Player, Team, Draw}`), and players carry a
  `team` (free-for-all: their own index, so team checks reduce to "anyone else"). See `docs/GAMEMODES.md`.

## 10. Top risks

| Risk | Mitigation |
|---|---|
| **Float determinism across platforms/compilers** | Strict op rules (§7), `libm`, NaN canonicalization in WASM, cross-platform replay test in CI, and a per-tick checksum desync detector. The `Real` alias allows a fixed-point fallback without rewriting gameplay code. |
| **Particle overdraw on low-end GPUs** (and slow software rendering in CI) | Particle size caps, the VFX budget scaler, quality presets, and an overdraw heatmap debug view. Perf targets are only claimed from measurements on real hardware. Headless CI checks correctness and CPU time. |
| **WASM call overhead / mod scope creep** | Batched once-per-tick calls, mods subscribe only to the triggers they use, commands go through the shared budgets, and the API surface stays small and versioned. |

---

## Milestone status

- [x] M1 – Core skeleton + look
- [x] M2 – Projectiles, collision & trails (see README for measured results)
- [x] M3 – GPU particles & juice (see README for measured results and what is unverified without a GPU)
- [x] M4 – Effects & cards, plus the ability slot / parry / arena-law design additions (see README)
- [x] M5 – Modding (see README and MODDING.md; WASM ABI is core-WASM records instead of WIT, see §8)
- [x] M6 – Netcode (see NETCODE.md and README; cross-platform determinism still unverified)
- [x] M7 – Polish (see the plan and as-built notes below, and the README's M7 report)

### M7 plan

The rule from M3 and M6 still holds: everything in M7 is cosmetic or front-end. Nothing here feeds back into the sim. The sim only
ever sees `PlayerInput`s, so `ss_sim`'s determinism, rollback, zero-alloc and golden tests must stay green without edits.

| Increment | What | Where |
|---|---|---|
| 1. Audio | New crate `engine/audio` (`ss_audio`). All sounds are **synthesized at startup** (oscillators, noise, envelopes, filters) into a small PCM bank, so there are no audio assets at all. A fixed **voice pool** (32 voices) with per-category caps, priority stealing (quietest/oldest goes first), a **per-frame rate gate** that merges same-kind events into one louder voice (10k impacts in a frame → a handful of voices), per-event pitch/volume jitter and stereo pan from the world x. Events come from the same `VisualEvent` stream as the VFX, through the netplay dedupe, plus its own `EventDedupe` and a staleness cutoff (an event re-emitted by a rollback more than ~120 ms late is dropped rather than played late). The mixer is plain Rust and testable offline; the `cpal` output stream is behind the default `device` feature. The audio thread gets commands through a bounded lock-free ring and never allocates. | `engine/audio`, `game` |
| 2. Input + local multiplayer | `gilrs` gamepads (Steam Deck: Steam Input exposes the Deck's controls as a standard gamepad, so the Deck no longer needs a keyboard/mouse template). A device layer maps keyboard+mouse or a gamepad to `PlayerInput` (left stick/d-pad move, right stick aim with a hold-last-aim fallback, triggers/bumpers fire/block, face buttons jump/ability). **Local matches for 2-4 players**: each slot is keyboard+mouse, a gamepad or a bot. | `game/src/input.rs` |
| 3. Settings + accessibility | `settings.ron` in the user config dir: volumes (master/sfx/ui), VFX quality, theme, fullscreen, vsync; accessibility: separate **shake** and **flash** sliders (replacing the single reduced toggle), **colourblind-safe owner palette** (Okabe-Ito based, with player number tags over every blob), HUD text scale, hold vs toggle block, controller aim assist strength, rumble. | `game/src/settings.rs`, `ss_render::color` |
| 4. Front end | Main menu over a live bot-vs-bot "attract" match; **Local match** setup (slots, devices, map, rounds); **Online**: host/join over UDP with an IP text field, **Steam lobby** host/join (Steam builds); **Settings**; **Mods** list (loaded mods, problems, mod-set hash); **pause menu** in matches (offline pauses, online doesn't). Keyboard, mouse and gamepad all drive the menus. The UDP lobby runs on a worker thread so the menu stays live and can cancel. Command-line flags keep working and skip the menu. | `game/src/frontend.rs` |
| 5. Tracy | `tracy` cargo feature (off by default) on `ss_core`, `ss_sim`, `ss_render`, `stackshot`. A `zone!` macro is a no-op without the feature, so the zero-alloc test is unaffected. Zones cover the frame, sim phases, VFX, audio mixing and render encoding; plots for GPU ms, projectiles, particles and voices. | `ss_core::profile` |
| 6. Perf pass | Re-measure every PROMPT target, add audio/UI cost to the table, and look at the known 50k rollback p99 gap. GPU targets can't be measured here (no GPU), so they stay marked unverified. | README |

**As built (differences from the plan):**
- Audio uses `cpal` plus our own ~300-line mixer rather than `kira`. Voice limiting, the procedural bank and zero allocation are
  simpler to guarantee in code we own. The command path is a bounded `std::sync::mpsc::sync_channel` (array-backed; `try_send` /
  `try_recv` neither block nor allocate), so no `unsafe` ring was needed.
- Steam Input's action-set API isn't used. With the Steam Deck's default config set to the **gamepad** template, Steam presents
  the Deck as a standard pad, and gilrs reads it like any other controller (STEAM.md, partner-site step 6).
- The single reduced-motion toggle became two sliders (`Vfx::set_comfort(shake, flash)`); `--reduced`/`F5` are a preset of them.
- The owner palette is runtime-switchable (`Style::owners()`, `Renderer::refresh_owner_colors`). It's cosmetic only, so the sim and
  checksums are unaffected.
- `EventDedupe` moved to `ss_core` (audio and VFX share it); `ss_vfx::dedupe` re-exports it.
- Settings live in the game crate (`settings.ron`, serde + ron). Headless runs ignore the file so screenshots stay reproducible.
