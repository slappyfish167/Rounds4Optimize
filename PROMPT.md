# Role
You are a senior engine programmer with deep experience in data-oriented design,
high-performance Rust, deterministic simulation, real-time rendering/VFX, and
game modding ecosystems.

# Project
Build an ORIGINAL 2D physics-based arena shooter in the same genre as ROUNDS:
short 1v1 (up to 4-player) rounds. After each round the loser picks one of
several upgrade cards, and the cards stack and combine into increasingly absurd builds.
Use your own name, art direction, cards and maps. Do not copy any existing game's
assets, names or content.

The main goal is that it's **massively more performant and stable** than ROUNDS.
Absurd builds (thousands of bouncing, splitting, homing, exploding bullets with
dozens of stacked effects) must keep a smooth frame rate and **must never crash
or hang**. The second goal is that it's **as moddable as ROUNDS** (where mods add
cards, effects, maps and game modes), but with a proper, versioned modding API
instead of runtime patching. The third goal is that it **looks as cool and crazy
as it plays**, with over-the-top VFX that don't cost stability.

# Tech constraints
- Language: Rust (stable). No general-purpose engine (no Unity, Godot or Bevy-the-engine).
  Small focused crates are fine: `wgpu` (rendering), `winit` (windowing),
  `glam` (math), `kira` or `cpal` (audio), `wasmtime` (mod sandbox),
  `naga` (shader validation), `serde` + `ron`/`toml` (data),
  `ggrs` or a custom rollback layer (netcode), `egui` (dev tools only).
  Justify any crate you add.
- Custom ECS or archetype/SoA storage, designed for this game's access patterns.
  Explain why it beats a generic ECS here, or use `hecs`/`bevy_ecs` standalone if
  you can show it doesn't.
- Fixed-timestep, **deterministic** simulation, decoupled from rendering
  (interpolated). Sim must be bit-reproducible given the same inputs: no HashMap
  iteration order, no floating-point nondeterminism in sim-critical paths
  (consider fixed-point for physics/projectiles), and seeded RNG only.

# Root causes to design against
ROUNDS-style games die because of:
1. Exponential projectile growth (split-on-hit × bounce × multishot).
2. Unbounded effect recursion (on-hit triggers spawning things that trigger on-hit).
3. Per-object GameObjects, GC churn, and per-bullet draw calls.
4. O(n²) collision checks.
5. Mods that hook anything with no budget or isolation.

Address each one explicitly:
- **Projectiles as pure data**: SoA pools, no per-bullet allocation, and a
  single GPU-instanced draw (or compute-driven) for all projectiles.
- **Spatial acceleration**: uniform grid / spatial hash rebuilt per tick.
  Broadphase must be O(n), and collision is parallelized with `rayon` where it helps.
- **Effect system as a bounded event queue**, not direct recursion. Each event
  carries a generation/depth counter. There are per-tick budgets for events
  processed, projectiles spawned and effect depth, and the budgets are
  configurable.
- **Graceful degradation instead of crashing** when budgets are exceeded:
  merge co-located projectiles into "heavier" ones that keep their total damage,
  cap visual-only particles first, drop to cheaper collision for low-impact
  bullets, and show a subtle "chaos overflow" indicator. Gameplay outcomes should
  stay as close to the ideal as possible. Document the exact strategy.
- Zero heap allocation in the steady-state sim loop. Prove it with a counting
  allocator in tests.

# Modding architecture
- **Data-first**: most cards are pure data files (RON/TOML) that compose built-in
  effect primitives. Examples of primitives: `on_fire`, `on_hit`, `on_bounce`,
  `on_kill`, `on_block`, `stat_modifier`, `spawn_projectile`, `apply_status`,
  `chain`, `area`.
  A modder should be able to make a new card with no code.
- **Scripted logic**: for behavior beyond primitives, mods ship WASM modules,
  so any language that compiles to WASM works. Runtime is `wasmtime` with
  fuel/epoch limits and a memory cap per mod. A misbehaving mod gets
  disabled with an error message. It never crashes or hangs the game.
- **Stable, versioned mod API** (semver). It's a WIT/interface definition the
  engine guarantees across updates. Mods declare dependencies, load order hints
  and API version in a `mod.toml` manifest.
- Mods can add: cards, effect primitives, projectile behaviors, maps, game modes,
  UI panels (limited), sounds, sprites, VFX and shaders (sandboxed/validated).
- Hot reload of data and WASM mods during development.
- Multiplayer: lobby computes a hash of the active mod set, and mismatches are
  reported clearly. Because the sim is deterministic, mod logic must run inside
  it deterministically, so expose only deterministic APIs to mods
  (seeded RNG, fixed-point math helpers, no wall-clock access).
- Ship an example mod pack (5+ cards, 1 scripted effect, 1 custom VFX, 1 map) and a
  `MODDING.md` guide as proof the API is pleasant to use.

# Performance targets (measure them, don't assume them)
On a mid-range PC (e.g. 6-core CPU, GTX 1660-class GPU), 1080p:
- 50,000 live projectiles with bounce + homing + on-hit effects: ≥ 144 FPS,
  sim tick ≤ 4 ms.
- 250,000 projectiles: still ≥ 60 FPS, possibly using degradation.
- Pathological build (every split/multiply card stacked 20×): no crash, no hang,
  no frame > 33 ms. Degradation must kick in smoothly.
- Full post-FX stack ≤ 2 ms GPU, and 1M particles ≤ 3 ms GPU.
- Memory stays bounded and plateaus under sustained chaos.

# Visual style & VFX
The game has to look as crazy as it plays. Visuals carry as much weight as
gameplay: when a stacked build fires, the screen should explode. It also has to
stay readable and smooth while that happens.

**Art direction (original, not copied):**
- Bold, minimal, high-contrast look: flat-shaded shapes, strong silhouettes,
  limited palettes per map, and saturated neon/emissive colors for projectiles
  and effects against muted backgrounds.
- Players are simple, expressive characters with procedural animation:
  squash-and-stretch, wobbly limbs/bodies, recoil and knockback poses.
  No hand-animated sprite sheets.
- Propose 2–3 art direction options (with reference descriptions and palettes)
  before M1. I'll pick one.

**Rendering pipeline (wgpu):**
- HDR render target. Emissive projectiles and effects feed a fast multi-pass bloom
  (dual Kawase or downsample/upsample), followed by tonemapping.
- Additive and alpha blending paths, sorted/batched to keep draw calls in the
  single digits even in chaos.
- **GPU-driven particles**: compute-shader simulation (spawn/update/compact in
  GPU buffers), indirect draw, and no CPU readback. Target 1,000,000+ live
  particles.
- **GPU bullet trails**: ribbon trails stored in a ring buffer per projectile.
  They're rendered instanced, and their length/width scale with speed and damage.
- Screen-space distortion: shockwaves, heat haze, and lens-warp on explosions
  and big hits.
- Post-FX stack: chromatic aberration pulses, vignette flashes on damage, an
  optional film grain, and a screen-wide color grade that shifts as the match
  gets tense. Every effect can be toggled and scaled.
- Lightweight 2D lighting: projectiles and explosions act as cheap point
  lights (clustered or tiled) that illuminate the map.
- Dynamic decals: scorch marks, paint/ink splatters and bullet scars stay on the
  map, stored in an accumulation texture so they cost nothing after placement.

**Game feel / "juice" systems:**
- Hit-stop (a few frozen frames on big hits and kills), trauma-based screen shake
  (Perlin, decaying), and camera punch/zoom on kills and round wins.
- Impact flashes, white-frame flash on damage, and knockback smears.
- A satisfying death explosion that scales with how overkill the hit was.
- Card pick screen: animated cards with parallax, glow, shimmer, a flip-in
  animation and juicy hover states. Picking a card should feel great.
- Audio-visual sync: VFX events and sound events fire from the same event,
  with pitch/volume variation and voice limiting so 10k impacts don't produce
  10k sounds.

**Cards must be visible:**
- Every card changes how bullets and players look, not just numbers: color
  tints, size, trail style, glow intensity, particle emitters, muzzle flash and
  impact effect. Effects layer as cards stack, so a 15-card build looks visibly
  monstrous.
- Visual traits are data-driven (defined in the card file) and combine by
  clear rules: blend colors, add emitters, max/sum sizes.

**Readability in chaos (non-negotiable):**
- Players always stay visible: outline/rim pass, rendered above particles,
  with an off-screen indicator.
- Team/owner color-coding on every projectile, so you can tell your bullets
  from your opponent's at a glance.
- Purely cosmetic effects automatically fade, desaturate or shrink when screen
  density gets extreme, so gameplay-relevant objects stay legible.

**VFX performance & architecture rules:**
- VFX are **strictly cosmetic and outside the deterministic sim**. The sim emits
  visual events into a one-way queue, and the renderer consumes them. VFX can
  never affect gameplay, rollback or desync. During rollback, re-simulated
  ticks must not spawn duplicate effects (dedupe by event ID).
- VFX have their own budget, separate from sim budgets: a per-frame GPU time
  target with automatic scaling (spawn rate, particle lifetime, trail length,
  bloom resolution) when the frame budget is threatened.
- Quality presets (Low/Medium/High/Insane) plus per-effect sliders.
  "Insane" should still hold 144 FPS on the target hardware at 50k
  projectiles. "Low" should run on integrated graphics.
- Accessibility: reduced flashing, reduced shake and a colorblind-safe palette
  option.

**VFX modding:**
- Mods define effects in data files: emitters, curves (size/color/velocity over
  lifetime), trails, decals, light flashes and screen-shake amounts. A modder
  can build a new explosion without code.
- Mods may ship custom WGSL shaders for particles/projectiles/post-FX. These
  are validated with `naga` at load time and given a restricted set of
  uniforms/bindings. Invalid shaders fall back to a default effect and never crash.
- Include an in-game **VFX editor/preview tool** (egui is fine for dev tools):
  live-edit emitter parameters, see them update instantly, and save to a
  data file.

# Required deliverables, in milestones
Work through these one at a time. At the end of each milestone, stop, report
results (including benchmark numbers and a short gameplay capture/screenshots
where relevant), and wait for my go-ahead.

**M1 – Core skeleton + look**: window, wgpu HDR pipeline with bloom and
tonemapping, instanced sprites, fixed-timestep loop with interpolation, input,
ECS/storage layer, deterministic RNG, player controller (move, jump, wall-cling,
aim, shoot, block) with procedural squash-and-stretch animation, and one map in
the chosen art style.

**M2 – Projectiles, collision & trails**: SoA projectile pool, spatial hash,
bouncing off map geometry, player hits, GPU ribbon trails, impact flashes, and
a stress-test scene with an on-screen perf overlay (CPU tick time, GPU frame
time, projectile/particle counts, events/tick, budget usage). Benchmarks via
`criterion`. Hit the 50k projectile target here.

**M3 – GPU particles & juice**: compute particle system, explosions, decals,
distortion shockwaves, 2D lights, hit-stop, screen shake, camera punch,
sim→VFX event queue, VFX budget auto-scaling, and quality presets.

**M4 – Effects & cards**: bounded event queue, effect primitives, stat stacking,
data-driven card loader with visual traits, round flow (round → pick card →
next), ~20 original cards with chaotic combos, animated card-pick screen, and
the tuned sim degradation strategy.

**M5 – Modding**: manifest, loader, WASM host with sandbox limits, versioned
API, hot reload, data-driven VFX definitions, validated custom shaders, VFX
editor tool, example mod pack, and `MODDING.md`.

**M6 – Netcode**: rollback netcode on the deterministic sim, desync detector
(per-tick state checksums), mod-set hash verification, and VFX deduplication
during rollback.

**M7 – Polish**: audio with voice limiting, menus, local multiplayer with
controller support, accessibility options, Tracy profiling integration, and a
final perf pass against all targets.

# Engineering standards
- Clean workspace layout: e.g. `engine/` (core, render, vfx, physics, ecs),
  `game/`, `mod_api/`, `mods/examples/`, `benches/`, `tools/`.
- Tests: unit tests for effect resolution and stacking, determinism tests
  (run the same input replay twice and assert identical state hashes),
  fuzz/property tests that throw random card combinations at the sim and assert
  no panics and bounded time.
- `#![deny(unsafe_op_in_unsafe_fn)]`. Any `unsafe` must have a safety comment
  and a reason it's needed for performance.
- No panics in the sim loop. Use errors and degradation.
- Profile before optimizing, and report where time actually goes (CPU and GPU).

# Before writing code
First, give me a short architecture doc covering:
- a data flow diagram of one sim tick, and of one rendered frame
- the ECS/storage layout
- the event queue design and budgets
- the degradation algorithm (sim and VFX)
- the render graph: passes, render targets, and expected GPU cost of each
- 2–3 art direction options with palettes
- the mod API surface
- the determinism strategy
- the top 3 risks and how you'll mitigate them

Then wait for my approval and start M1.
