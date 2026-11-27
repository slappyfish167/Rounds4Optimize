# Stackshot

An original round-based 2D arena shooter in the "pick a card, stack absurd builds" genre, on a custom Rust engine.
It's built for **massive performance and stability** (bullet hell that never crashes), **first-class modding**, and **over-the-top VFX**.

- [`PROMPT.md`](PROMPT.md): the full project brief.
- [`ARCHITECTURE.md`](ARCHITECTURE.md): the design (tick pipeline, storage, budgets, degradation, render graph, mod API, determinism).

**Status: M1 + M2 done.** Next up is M3 (GPU particles & juice).

| Duel (Neon Ink) | Kill burst |
|---|---|
| ![duel](docs/media/m2-duel.jpg) | ![kill](docs/media/m2-kill.jpg) |
| **50,000 projectiles** (bounce + homing + hits) | **250,000 projectiles**: players stay readable |
| ![50k](docs/media/m2-stress-50k.jpg) | ![250k](docs/media/m2-stress-250k.jpg) |

## Run it

Requires a Rust toolchain (stable, 1.85+) and a Vulkan, Metal or DX12 capable GPU.

```sh
cargo run --release                         # play: keyboard + mouse vs bot
cargo run --release -- --bots               # watch two bots
cargo run --release -- --stress 50000       # stress scene, perf overlay on
cargo run --release -- --stress 250000 --novsync
cargo run --release -- --shot out.png --ticks 900 --size 1920x1080   # headless screenshot
```

**Controls:** `A`/`D` move · `W`/`Space` jump (hold for height, wall-jump off walls) · mouse aim · `LMB` fire ·
`RMB`/`Shift` block · `F3` perf overlay · `Esc` quit.

## Test & benchmark

```sh
cargo test --workspace --release            # unit + determinism + zero-alloc + pathological + shader validation
cargo bench -p ss_sim                       # criterion: tick @ 10k/50k/250k, spatial hash, checksum
cargo run --release -p ss_sim --example stress -- 50000 250000   # headless sim timings
cargo run --release -p ss_sim --example duel                     # bot-vs-bot gameplay sanity check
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

### Sim performance (criterion, release, 4 threads)

| Scenario | Target | Measured |
|---|---|---|
| 50,000 projectiles: bounce + homing + player hits, per tick | ≤ 4 ms | **1.29 ms** |
| 10,000 projectiles, per tick | – | 0.37 ms |
| 250,000 projectiles, per tick | must sustain ≥ 60 FPS | **5.98 ms** (real-time at 120 Hz needs ≤ 8.3 ms) |
| Pathological: 2 guns × 10,000 bullets/shot, no cooldown, emitter asking for 1M, pool cap 50k | no crash, no hang, no frame > 33 ms | 600 ticks, **worst 4.0 ms**, avg ≈ 1.1 ms; 132M spawn requests rejected by budget, total damage conserved |
| Heap allocations per tick in steady state (1 and 4 threads) | 0 | **0** (counting allocator test) |
| Determinism: per-tick checksums, 1 thread vs 4 threads, 20k projectiles | identical | **identical** |

### Rendering (fixed draw count, independent of projectile count)

- 20 draws per frame: background, map, trails, projectiles, flashes, players (HDR); 11 bloom passes; composite, players (LDR), text.
- Projectile data goes to the GPU as **6 raw `memcpy` uploads of the sim's SoA columns**, with no per-frame repacking (about 2 MB at 50k).
- llvmpipe (software) at 1600×900: duel ≈ 45 ms/frame, 50k ≈ 190 ms, 250k ≈ 470 ms. This only shows correctness. It is not a GPU result.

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

### Known gaps / next

- M3: compute-shader particles, decals, distortion, 2D lights, hit-stop, screen shake, VFX budget scaler, quality presets.
- The spatial-hash rebuild (0.30 ms at 50k) and the checksum (0.8 ms at 50k; tests/netplay only) are single-threaded. They're the next CPU optimisation targets.
- L2 degradation (merging co-located projectiles) arrives with the effect system in M4.
- GPU performance targets are unverified until run on real hardware (see above).
