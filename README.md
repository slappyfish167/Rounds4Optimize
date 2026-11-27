# Stackshot

An original round-based 2D arena shooter in the "pick a card, stack absurd builds" genre, on a custom Rust engine.
It's built for **massive performance and stability** (bullet hell that never crashes), **first-class modding**, and **over-the-top VFX**.

- [`PROMPT.md`](PROMPT.md): the full project brief.
- [`ARCHITECTURE.md`](ARCHITECTURE.md): the design (tick pipeline, storage, budgets, degradation, render graph, mod API, determinism).

**Status: M1 + M2 done.** Next up is M3 (GPU particles & juice).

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

## Run it

Requires a Rust toolchain (stable, 1.85+) and a Vulkan, Metal or DX12 capable GPU.

```sh
cargo run --release                         # play: keyboard + mouse vs bot
cargo run --release -- --bots               # watch two bots
cargo run --release -- --stress 50000       # stress scene, perf overlay on
cargo run --release -- --stress 250000 --novsync
cargo run --release -- --shot out.png --ticks 900 --size 1920x1080   # headless screenshot
cargo run --release -- --theme ice          # map skin: slate-pink (default), ice, sand
```

**Controls:** `A`/`D` move · `W`/`Space` jump (hold for height, wall-jump off walls) · mouse aim · `LMB` fire ·
`RMB`/`Shift` block · `F3` perf overlay · `T` cycle map theme · `Esc` quit.

## Test & benchmark

```sh
cargo test --workspace --release            # unit + determinism + zero-alloc + pathological + shader validation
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

### Known gaps / next

- M3: compute-shader particles, decals, distortion, 2D lights, hit-stop, screen shake, VFX budget scaler, quality presets.
- The checksum (0.8 ms at 50k; tests and netplay only) is single-threaded.
- L2 degradation (merging co-located projectiles) arrives with the effect system in M4. At very high counts, reducing the *number* of bullets beats any per-bullet speedup.
- GPU performance targets are unverified until run on real hardware (see above).
