# Modding Stackshot

A mod is a folder. Drop it under `./mods/` (up to two folders deep, so `mods/examples/neon_pack/` works) and start the game.
A mod can add **cards**, **maps**, **game modes**, **VFX**, **bullet shaders** and **WASM scripts**. Every file is validated on load. A broken mod is
switched off and reported in the overlay (and on the console); it never crashes the game or touches other mods.

Two complete working examples: [`mods/examples/neon_pack/`](mods/examples/neon_pack/) (cards, a map, VFX, a shader and a card
script) and [`mods/examples/gold_rush/`](mods/examples/gold_rush/) (a game mode with its own rules, run by a director script).

```
mods/my_mod/
  mod.toml            manifest (required)
  cards/*.ron         data-only cards
  maps/*.ron          arenas
  modes/*.ron         game modes (a built-in base, rule overrides, an optional director script)
  vfx/*.ron           particle emitters, named effects, overrides of built-in effects
  shaders/*.wgsl      bullet styles (one sandboxed function each)
  scripts/*.wasm      optional logic, any language that compiles to wasm32
```

## Running and iterating

```sh
cargo run --release                              # loads ./mods if it exists
cargo run --release -- --mods path/to/mods --mods other/dir   # explicit roots (repeatable)
cargo run --release -- --no-mods                 # vanilla
cargo run --release -- --map twin                # pick a map by name or prefix (built-in or any mod map)
cargo run --release -- --dev                     # hot reload: edit any mod file, it reloads within ~1 s
cargo run --release -- --vfx-editor              # VFX previewer / tuner (see below)
cargo run --release -- --cards0 neon_pack:plasma_rounds,neon_pack:supernova   # start with mod cards
```

`F3` shows the loaded mods, the mod-set hash and up to six problems. With the overlay off, a red "N mod problem(s)" line still appears if anything failed.

**Hot reload (`--dev`)** reloads cards, scripts, VFX and shaders into the running match: card ids are remapped, the current pick restarts, a
new WASM host is built, the projectile shader is recompiled with the new styles. Maps are only read at startup.

## mod.toml

```toml
id = "my_mod"              # [a-z0-9_], unique. Everything the mod defines is named "my_mod:..."
name = "My Mod"
version = "1.2.0"          # semver
api = "^1.0"               # mod API requirement (current API: 1.2.0)
description = "..."        # optional
authors = ["you"]          # optional
load_after = ["other_mod"] # optional ordering hint (ignored if that mod is absent)

[dependencies]             # optional, hard requirements with semver ranges
other_mod = "^1.0"
```

Rules: a mod whose `api` doesn't match, whose dependency is missing / wrong version / disabled, or that is part of a dependency cycle is
disabled together with everything that depends on it. Load order is deterministic (dependencies and `load_after` first, then by id), and
the **mod-set hash** (FNV-64 over ids, versions and file contents) is what netplay will compare (M6), so two peers with different mod files
won't silently desync.

## Cards (`cards/*.ron`)

Same format as the built-in pool in [`assets/cards/core.ron`](assets/cards/core.ron), which is the reference for every stat, action, trigger,
icon and card kind. Ids **must** start with `my_mod:`. A mod can't replace or delete core cards.

```ron
(
  cards: [
    (
      id: "my_mod:storm",
      name: "Storm",
      category: Projectile,                 // display category (see below)
      tags: [Chaos],                        // optional secondary categories (display only)
      class: Trickshot,                     // optional: a class card (see Classes below)
      requires: 3,                          // class cards needed first (default 1; entries 0)
      rarity: Uncommon,                     // Common (default), Uncommon, Rare
      text: "Bounces split into sparks.",
      stats: [Add(Bounces, 2.0), Mul(BulletSpeed, 1.2)],
      triggers: [(on: Bounce, actions: [
        Split(count: 2, spread_deg: 30.0, damage_mul: 0.5, speed_mul: 1.0),
        Vfx(name: "my_mod:zap", magnitude: 0.6),           // custom effect from vfx/*.ron
        Script(name: "my_mod:chain", param: 3.0),          // call into scripts/*.wasm
      ])],
      visuals: (color: "#7CF8FF", icon: Bounce, bullet_style: Some("my_mod:plasma"),
                anim: Split, summary: "Bounces split"),     // both optional
    ),
  ],
)
```

* **Classes** (API 1.4): `class: Medic` makes a card part of a class (`Gunslinger`, `Juggernaut`, `Medic`, `Pyromancer`, `Cryomancer`,
  `Trickshot`, `Demolitionist`, `Duelist`, `Stormcaller`, `Phantom`). `class_entry: true` marks a class's entry card: picking it puts the
  player in the class (a player can be in at most 2). Other class cards are only offered to players in the class, once they hold
  `requires` cards of it (default 1, so the entry is enough; 1..=8). `unique: true` means a player can only ever hold one copy. Mods can add
  cards to the built-in classes, including their own entry cards. Hosts switch classes (or all classless "universal" cards) out of drafts
  in the card-pool menu, which groups cards by class. See [`docs/CARDS.md`](docs/CARDS.md) and [`docs/CLASSES.md`](docs/CLASSES.md).
* **`category`**: one of `Offense`, `Defense`, `Mobility`, `Projectile`, `Utility`, `Chaos`, `Ability`, a display tag. Optional; if missing,
  the card gets `Ability` for `BaseAbility`/`AbilityModifier` kinds and `Utility` for everything else. An unknown category is a load error.
  `tags` (at most 3, no duplicates, not repeating the primary) are display only too. (Before API 1.4 the draft filter used categories;
  it now uses classes.)
* **Card art** (`visuals`, display only, never read by the sim): `color` and `icon` style the card, and every card face shows a big
  animated art window behind its icon plus a one-line effect (the full stat list shows in a panel under the highlighted card).
  `anim` picks the art motif: `Ricochet`, `Volley`, `Impact`, `Seeker`, `Split`, `Nova`, `Blast`, `Arc`, `Fire`, `Frost`, `Heal`,
  `Shield`, `Speed`, `Gears`, `Ghost`, `Drones`, `Vortex`, `Beam`, `Chaos`, `Hook`, `Grow`, `Charge`. Optional: without it the card
  gets one from its first trigger action, base ability, first upgraded stat, icon and category (in that order), so mod cards animate
  out of the box. `summary: "Bounces split"` overrides the auto-written one-line effect (keep it under ~22 characters).
* **Optional fields** may leave out `Some(..)`: `class: Medic` and `class: Some(Medic)` both work.
* **Triggers** (`on:`): `Fire`, `Hit`, `Bounce`, `Kill`, `Block`, `Expire`, `Ability`, `Parry`, `Guard`, `RoundStart`, and (API 1.4)
  `Hurt` (the holder took damage, not from burn or the ring; `Slow`, `Burn` and `Freeze` then hit the attacker), `Reload` (the magazine
  refilled) and `Jump` (any jump).
* **Built-in actions**: `Split`, `Ring`, `Explode`, `Zap`, `Heal`, `Slow`, `Burn`, `Bolt`, `Reload`, `ReduceCooldown`, `Fuse`, `Field`,
  `Freeze`, `ClearEnemyProjectiles`, `Laser`, `ChargeShot`, `AoeImmunity`, `Equalize`, `Recoil` (API 1.1), `Haste(amount, seconds)`
  (API 1.4: +`amount` run speed, e.g. 0.5 = +50%, for `seconds`; the strongest active haste applies), and (API 1.5)
  `FreezeArea(radius, seconds)` (freeze every opponent near the event; radius soft-capped like explosions, at most 3 s),
  `Blink(distance)` (teleport the holder up to `distance` m toward their aim, at most 14 m; stops short of walls, never phases through)
  and `Cloak(seconds)` (invisible for up to 8 s: homing bullets, zaps and bots lose track beyond 3 m; firing ends it). `Freeze` works on
  any trigger: on `Hit` it freezes the victim, on `Hurt` / `Parry` the attacker. See `core.ron` and the class files for parameters.
* **Stats added in API 1.5**: `Pierce` (targets a bullet passes through, 0..8), `BulletGrowth` (fraction of base size and damage gained
  per second of flight, up to 3x), `PlayerSize` (body scale 0.6..1.8: the hitbox and the look; the movement box stays the same so no
  size gets stuck in a map), `Regen` (HP per second), `DelayedDamage` (fraction 0..0.9 of each hit taken over the next seconds instead
  of at once; a held block or burn tick is never delayed) and `Revives` (extra lives per round, at most 3: you get back up with 40% HP
  and 1.2 s of protection).
* **Added in API 1.7.** Stats: `BounceDamage` (fraction of damage gained per bounce, up to 6x the gun's damage), `BounceSeek` (> 0: a
  bounce turns the bullet at the nearest opponent in sight), `Drill` (metres of wall a bullet can tunnel through; it then never bounces
  off the map), `Steer` (bullets keep turning toward the holder's aim, 1/s), `Skim` (> 0: bullets slide along floors), `CritChance`
  (0..1: chance of a double-damage shot), `HealthyArmor` (fraction less damage taken at 90% HP or more, at most 0.75) and `ChaseSpeed`
  (extra run speed while moving toward the nearest opponent).
  Triggers: `Pulse` (once a second; `(on: Pulse, every: 5, phase: 1, actions: [..])` fires every 5th second, on the second one of each
  five when `phase` is 1), `Still` (each second after standing still for 2 s) and `Empty` (the last bullet in the magazine was fired).
  Actions: `Pull(radius, speed)`, `Silence(radius, seconds)` (no block, parry or ability; radius 0 = the event's target; at most 4 s),
  `SlowArea(radius, amount, seconds)`, `Drain(radius, damage, max_hp_frac, heal)` (hurt everyone near, heal by a fraction of it),
  `Shield(amount, seconds)` (temporary HP; the strongest applies, no stacking), `AutoBlock(delay, seconds)` (a free block that fires
  `Guard` triggers once more, but can't queue another free block) and `HurtSelf(hp)` (never the last HP).
  Fields: `Harm` (`strength` damage per second to opponents) and `Mend` (`strength` HP per second for your side). `follow: true` on any
  `Field` makes it move with the holder; a holder has one following field per kind, a new one refreshes it.
  `grants: 2` on a card hands out that many random cards when it is drafted (at most 3).
* **`Vfx(name, magnitude)`**: purely cosmetic; plays a named effect from any loaded mod's `vfx/` at the event.
* **`Script(name, param)`**: queued and delivered to that mod's WASM module (below). `param` is passed through untouched.
* **`bullet_style`**: a shader from `shaders/` drawn for this player's bullets (the last card picked with a style wins).
* **Kinds**: `kind: BaseAbility(...)` fills the empty ability slot (see `core.ron` for the seven abilities),
  `kind: AbilityModifier(Some(Movement))` is only offered to players whose ability has that tag (`None` = any ability).
  Parry cards are generic cards with `on: Parry` triggers.

Every trigger runs through the same budgets as core cards: effect depth limit, per-tick spawn caps, the projectile-merge degradation. A mod
can make a silly build; it can't make the game lock up.

## Maps (`maps/*.ron`)

```ron
(
  name: "Twin Towers",
  size: (40.0, 22.5),                         // metres; 10..200 × 8..120
  rects: [ (0.0, 0.0, 40.0, 1.0), ... ],      // solid AABBs as (x0, y0, x1, y1), y up
  spawns: [(5.5, 7.2), (34.5, 7.2)],          // 1 to 16, in player order (player 1 starts at the first)
)
```

Validation: size range, at most 256 rects, no rect thinner than the collision minimum, 1 to 16 spawns, every spawn inside the map and
not inside a solid. Build the outer walls yourself (the example map's first four rects).
Select with `--map <name prefix>`.

**Spawns and big lobbies.** Matches have up to 16 players. Declare 16 spawns for a map that should host full lobbies (spread them out:
players 1 and 2 are the duel, 1 to 4 the classic match, so put the best spots first). A map with fewer spawns still works: player `i`
reuses spawn `i mod n` with a deterministic sideways offset (1.2 m steps, alternating right and left, skipping positions inside a solid),
so nobody starts stacked on someone else. When a match has more players than the map declares spawns, the game prints a warning
(`map "X" has 4 spawn points for 8 players: spawns are shared`) and shows it when the match starts. The built-in Foundry has 16.

Maps may also declare `zones: [(x, y), ...]` (at most 8): the objective spots for King of the Hill and mod modes, most central first.
Without it the spots are derived from the platforms (the centre top of every platform at least 3 m wide, most central first).

**Physics boxes and sawblades** (optional; the 24 built-in maps in [`assets/maps/`](assets/maps/) use the same format):

```ron
  crates:  [(10.0, 1.0, 1.0, 1.0)],          // wooden crates, (x, y, w, h): bottom-left corner + size
  steel:   [(14.0, 1.0, 1.5, 1.5)],          // steel blocks: heavy, never break
  barrels: [(18.0, 1.0)],                    // explosive barrels, bottom-centre (0.7 x 0.9 m)
  saws: [
    (at: (20.0, 1.2), to: (30.0, 1.2), radius: 1.0, secs: 5.0),   // glides a -> b -> a every 5 s
    (at: (8.0, 12.0), to: (8.0, 18.0), secs: 3.0, phase: 0.5),     // half a cycle ahead (starts at `to`)
    (at: (20.0, 2.0), radius: 2.0),                                // no `to`: stays put
  ],
```

Boxes are placed at every round start: at most 16, each 0.5 to 4 m a side, inside the map, not inside a solid (resting on one is fine),
not on a declared spawn and not overlapping another box. Stack them by giving each the top of the one below as its `y`. Saws: at most 8,
radius 0.3 to 3 m (default 0.9), `secs` 1 to 60 for a full round trip (default 4) or 0 to keep it still, `phase` 0..1, and both ends
inside the map (they may sit partly inside walls). Keep saws a few metres from spawns. Boxes share the prop budget with the Volatile Map
law, which still adds its 8 props on top.

## VFX (`vfx/*.ron`)

```ron
(
  emitters: [
    (
      name: "my_mod:spark",
      shape: Streak,                // Blob (soft disc) or Streak (velocity-stretched spark)
      life: (0.14, 0.32),           // seconds, min..max
      speed: (12.0, 28.0),
      spread: 0.55,                 // radians around the emit direction
      drag: 1.4, gravity: 3.0,
      size: (0.04, 0.07), stretch: 0.04, width: 0.45,
      size_curve: (1.0, 1.0, 0.7, 0.0),      // over life (4 keys)
      colors: ((1.0, 1.0, 1.0), (0.6, 1.0, 1.0), (0.4, 0.6, 1.0), (0.7, 0.25, 1.0)),
      owner_mix: (0.0, 0.2, 0.45, 0.7),      // how much the owner's colour bleeds in, per key
      intensity: 3.2, additive: 0.85,
    ),
  ],
  effects: [
    (
      name: "my_mod:zap",
      emits: [
        (emitter: "my_mod:spark", count: 10.0, per_mag: 6.0, dir: Along),
        (emitter: "hit_blob", count: 3.0),   // built-in emitters by name
      ],
      decals: [(kind: Ink, radius: 1.0, per_mag: 0.4, satellites: 5, scatter: 1.6, alpha: 1.0)],
      light: Some((radius: 2.6, intensity: 1.3, life: 0.12, per_mag: 0.0, white: 0.6)),
      shock: Some((radius: 6.0, strength: 0.45, life: 0.5, per_mag: 0.2, min_mag: 0.0)),
      trauma: 0.2, trauma_cap: 0.6, hitstop: 0.0,
      priority: Normal,                       // Low / Normal / High: who survives budget pressure
    ),
  ],
  overrides: [ (kind: "Kill", effect: "my_mod:zap") ],   // replace a built-in event's look
)
```

> **RON gotcha:** fixed-size arrays (colours, 4-key curves, `owner_mix`) are written as **tuples `( )`**, lists (`emitters`, `emits`,
> `decals`) as `[ ]`.

Unspecified fields get defaults. Every number is range-checked, names must resolve, the emitter table has a hard cap; a bad entry is
skipped with a message. Effects are still subject to the quality preset and the frame budget scaler like built-in ones.

Overridable built-in kinds: `Muzzle`, `Impact`, `Hit`, `Block`, `Kill`, `Land`, `Jump`, `Fizzle`, `Explode`, `Zap`, `Heal`, `Status`,
`Parry`, `Dash`, `Pulse`, `Deploy`, `Shatter`, `Rewind`.

### VFX editor (`--vfx-editor`)

Fires the selected effect at the arena centre every 0.9 s.

| key | action |
|---|---|
| `Up` / `Down` | choose effect (built-in ones are preview-only) |
| `Left` / `Right` | choose parameter (effect counts, light, shock, trauma, emitter life/speed/size/intensity...) |
| `=` / `-` | adjust (hold `Shift` for fine steps) |
| `Space` | fire now |
| `S` | save all mod effects + emitters as RON (`--vfx-out`, default `vfx_editor_out.ron`); drops straight into `vfx/` |

## Bullet shaders (`shaders/*.wgsl`)

The file name is the style name: `shaders/plasma.wgsl` → `my_mod:plasma`. A style is **exactly one function** with this signature:

```wgsl
fn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> {
    // uv:    bullet-local position in bullet radii, x points along the flight direction
    // color: owner colour (linear), glow: the card glow stat, t: seconds, seed: per-bullet 0..1
    let d = length(uv);
    return color * exp(-d * d) * glow * (1.0 + 0.5 * sin(t * 10.0 + seed * 6.28));
}
```

The return value is additive HDR colour (it goes through bloom and tonemapping like everything else).

**Sandbox rules** (checked on the text, then the whole shader is validated with naga, including a call with the exact argument types):
no attributes / bindings / globals (`@`, `var`, `override`), no loops (`loop`, `for`, `while`), no `discard`, no textures, no second
function, at most 4 KB, at most 63 styles in total. You may call the shared helpers `hash21`, `value_noise` and `rot2`.
All styles are compiled into the single projectile shader (one pipeline, one draw call, a `switch` per bullet), so 1 or 63 styles cost
the same draw count. A rejected shader just leaves those bullets with the default look.

## Scripts (`scripts/*.wasm`)

Use scripts for what data can't express: aiming at the nearest enemy, conditions, randomness, chaining. Scripts **request** effects;
the engine decides.

### How a call happens

1. A card with `Script(name: "my_mod:sniper", param: 0.6)` triggers (e.g. on `Bounce`).
2. The engine queues a `CallRecord` (no WASM runs inside the parallel sim phases).
3. At the end of the trigger phase, each mod with pending calls gets **one** `ss_run` with a read-only `WorldView` (tick, players: pos,
   vel, aim, hp, alive, score; all 16 player slots) and all its calls for the tick.
4. The module writes `Command`s; the engine validates and applies them through the same budgets as core cards. Commands that trigger
   more events can call scripts again, up to 4 rounds per tick and 1024 calls per tick.

### Commands

| op | effect | fields |
|---|---|---|
| `SPAWN` | bullets of `player`'s archetype | `count` (≤256), `pos`, `vel`, `f[0]` damage, `f[1]` spread (rad) |
| `DAMAGE` | damage `player` (attributed to `count`) | `f[0]` amount, `vel` knockback |
| `HEAL` | heal `player` | `f[0]` amount |
| `STATUS` | `SLOW`/`BURN`/`FREEZE` on `player` (from `count`) | `f[0]` amount, `f[1]` seconds |
| `EXPLODE` | explosion owned by `player` | `pos`, `f[0]` radius, `f[1]` damage, `f[2]` knockback |
| `VFX` | cosmetic named effect | `effect` = `name_hash("mod:fx")`, `pos`, `vel` direction, `f[0]` magnitude |
| `IMPULSE` | push `player` (from `count`) | `vel` |

The acting player (`player` for SPAWN/HEAL/EXPLODE, `count` for DAMAGE/STATUS/IMPULSE) must be a player whose card fired in this batch, so
a mod can't act on behalf of someone who didn't pick its cards. NaN/infinite values drop the command; amounts are clamped.

### Writing one in Rust

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib"]
[dependencies]
ss_mod_api = { path = "../../../../mod_api", features = ["guest"] }   # or the published crate
[profile.release]
opt-level = "s"
lto = true
panic = "abort"
```

```rust
use ss_mod_api::guest::{Ctx, rng};
use ss_mod_api::{Command, name_hash, op};

const DICE: u32 = name_hash("my_mod:dice");

fn run(ctx: &mut Ctx) {
    for i in 0..ctx.calls().len() {
        let c = ctx.calls()[i];
        if c.script == DICE && rng() % 6 == 0 {
            ctx.push(Command { op: op::SPAWN, player: c.actor, count: 8, pos: c.pos,
                               vel: [c.dir[0], c.dir[1]], f: [c.value * 0.5, 6.0, 0.0, 0.0], ..Default::default() });
        }
    }
}
ss_mod_api::export_mod!(run);
```

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/my_mod_script.wasm ../scripts/my_mod.wasm
```

The neon_pack script ([`script/src/lib.rs`](mods/examples/neon_pack/script/src/lib.rs)) is about 100 lines and builds to a 16 KB module.

### Other languages: the raw ABI (version 3)

It's plain core WebAssembly, so C, Zig, AssemblyScript or hand-written WAT all work.

* **Exports:** `memory`; `ss_api_version() -> i32` returning `3`; `ss_io() -> i32` returning the address of a 64 KB, 16-byte-aligned
  buffer; `ss_run() -> i32` returning the number of commands written (negative = error).
* **Imports (module `"stackshot"`), and nothing else:** `rng() -> i32` (deterministic, seeded per tick and mod) and
  `log(ptr, len)` (UTF-8 debug line, rate-limited). Any other import rejects the module.
* **Buffer:** `WorldView` (1040 bytes: a 32-byte header, 16 × 48-byte `PlayerView`, then the 240-byte `ModeView`) at offset 0, then
  `n_calls` × `CallRecord` (48 bytes each, so the calls start at offset 1040). Write up to `max_commands` × `Command` (48 bytes each) at offset 32768. All records are little-endian `repr(C)`;
  layouts are in [`mod_api/src/lib.rs`](mod_api/src/lib.rs). `n_players` says how many player slots are filled.
* **ABI 1 and 2 modules keep working.** A module whose `ss_api_version` returns `2` gets the 800-byte view (no mode view; calls at
  offset 800); one that returns `1` gets the old 224-byte view (header + the first 4 players, `n_players` at most 4) with its calls at
  offset 224, exactly as before. Rebuild against the current `ss_mod_api` to see the mode view (a director needs ABI 3).
* **Names** are compared as `name_hash` = FNV-1a 32-bit of the UTF-8 string (`0` maps to `1`).

### Sandbox and determinism

**Scripts are stateless.** Every call runs in a fresh instance: memory, globals and tables start from the module's initial image, so a
`static mut` counter resets each call. State must come from the world view. This is what makes rollback netplay safe. In netplay a script
call that traps or runs out of fuel voids only that call (the mod is not disabled for the rest of the session).

Scripts run inside the deterministic simulation (rollback netcode will re-run them), so:

* **Fuel, not time:** 5,000,000 fuel per `ss_run`. Fuel is counted in instructions, so every machine stops a runaway mod on exactly the
  same tick. A wall-clock limit would desync.
* 16 MB memory cap, 512 KB stack, one instance, no threads, no relaxed SIMD, NaN canonicalisation on.
* No clock, filesystem, network or host memory access. The only inputs are the world view, the calls and `rng()`.
* **Any trap, fuel exhaustion, bad export or malformed output disables that mod's scripts** for the rest of the session (reported in the
  overlay). The match goes on; the cards still apply their stats.

Tested: the neon_pack match produces identical checksums with 1 and 4 sim threads, a WAT module that loops forever is stopped by fuel,
and modules importing anything else are rejected.

## Game modes (`modes/*.ron`)

A mode file picks a built-in **base** (the rule component it runs on), changes any rules, and can name a **director** script that adds
rules of its own. The mode then appears in the mode selector (Local and Online), in `--mode modid:name`, and in lobbies.

```ron
// mods/gold_rush/modes/gold_rush.ron
(
    id: "gold_rush:gold_rush",          // "modid:name"
    name: "Gold Rush",                  // shown in menus and the HUD (28 chars max)
    blurb: "Hold the gold vein alone to mine it. Kills steal gold. 100 wins",
    base: Classic,                      // Classic, Teams, Hill, Potato, Survival or LastStand
    rules: (                            // any Ruleset field; the rest keep the base mode's preset
        rounds_to_win: 3,
        round_time_secs: 150,
        respawn_secs: 3,
        // nested components too, e.g. hill: (zone_radius_dm: 60, capture_secs_to_win: 45)
    ),
    script: "gold_rush:director",       // optional; the mod's scripts/*.wasm receives the calls
    tick_every: 6,                      // director tick call every N ticks (1..=120; 6 = 20 per second)
    param: 100.0,                       // passed to every director call (here: gold to win)
    free_respawn: true,                 // respawn after respawn_secs in free-for-all too
    points_label: "GOLD",               // HUD: show the per-side points under this label
    hud: [("VEIN MOVES", 0)],           // HUD: up to 4 (label, variable) lines
)
```

Unknown fields and misspelled rule names are load errors (the mod is switched off and the problem is listed), so a typo can't silently
fall back to a default. The rule names are the `Ruleset` fields in [`engine/sim/src/ruleset.rs`](engine/sim/src/ruleset.rs); the host can
still edit every rule in the menus, and "reset to preset" goes back to the mode file's rules. A mode file is part of the mod-set hash,
so lobbies refuse a client whose copy differs.

### The director

Without a script a mod mode is a named preset. With one, the engine calls the mod's module with these extra `CallRecord`s (`actor` is
`ARENA`, `script` is the director's name hash, `param` is the mode's `param`):

| event | when | fields |
|---|---|---|
| `MODE_ROUND_START` | a round started | |
| `MODE_TICK` | every `tick_every` ticks of a fighting round | |
| `MODE_KILL` | a player died | `target` victim, `value` killer index (-1 = nobody) |
| `MODE_TIMEOUT` | the round timer ran out | `END_ROUND` now, or the base mode's timeout rule applies |

Commands returned for these calls act as the **arena**: they may target any player (`SPAWN`, `DAMAGE`, `HEAL`, `STATUS`, `EXPLODE`,
`IMPULSE` all work; damage from the arena has no attacker), and only they may use the mode commands:

| op | effect | fields |
|---|---|---|
| `SET_VAR` | variable `count` (0..16) = `f[0]`; kept across rounds | `count`, `f[0]` |
| `ADD_POINTS` | points of side `player` += `f[0]`; reset each round | `player` (team id with teams, else player index) |
| `END_ROUND` | end the round now | `count` 0 = player `player` wins, 1 = team `player`, 2 = draw |
| `SET_ZONE` | an objective circle (bots head for it, the HUD draws it) | `pos`, `f[0]` radius (0 hides it) |
| `RESPAWN` | bring dead player `player` back at their spawn | `player` |
| `GIVE_CARD` | give a card | `player`, `effect` = `name_hash("modid:card")` |
| `MARK` | crown a player on the HUD (`count` 1) or clear it (0) | `player`, `count` |

The director reads everything it needs from the world view: players (now with `team`) and the **mode view**: the zone and who stands in it
(`zone_owner`, `in_zone`), the map's objective `spots`, its `vars`, the per-side `points`, `marks`, the round and tick, and how many lobby
players there are. Scripts stay stateless, so anything that must last goes into `SET_VAR` / `ADD_POINTS`: those live in the sim, are
snapshotted for rollback and checksummed, which is what keeps mod modes safe online.

The base mode's own rules keep working alongside the director: last player (or team) standing still ends a round, and Hill capture,
Potato bombs, Survival waves and the Last Stand boss all run if the base has them. An `END_ROUND` wins over all of them.

[`mods/examples/gold_rush/script/src/lib.rs`](mods/examples/gold_rush/script/src/lib.rs) is the whole Gold Rush rule set in about 150
lines: a gold vein (`SET_ZONE`) that jumps between objective spots every 12 s (a timer in `SET_VAR`), gold for the side alone in it
(`ADD_POINTS`), a quarter of the victim's gold stolen on a kill, a crown on the leader (`MARK`), and `END_ROUND` at 100 gold or, on
timeout, for the richest side. Tested end to end (`engine/script/tests/gold_rush.rs`): bots play it to a round result, it is identical
on 1 and 4 threads, and it survives rollback re-simulation.

## API versioning

* `api = "^1.0"` in `mod.toml` is checked against the engine's mod API (`1.7.0`). 1.1 widened the world view to 16 players;
  1.2 added card `category`/`tags` and the `Recoil` action; 1.3 added game modes (`modes/*.ron`, directors, binary ABI 3); 1.4 added
  card classes, the `Hurt` / `Reload` / `Jump` triggers (script event codes 10-12) and `Haste`; 1.5 added the `Pierce`, `BulletGrowth`,
  `PlayerSize`, `Regen`, `DelayedDamage` and `Revives` stats and the `FreezeArea`, `Blink` and `Cloak` actions; 1.6 made guns semi-auto by
  default (one shot per press) and added the `FullAuto` stat (`Add(FullAuto, 1.0)` lets the holder fire by holding). A mod with a mode file
  should ask for `api = "^1.3"`, one using classes for `"^1.4"`, one using the 1.5 stats or actions for `"^1.5"`, one using `FullAuto` for `"^1.6"`,
  one using anything from the "Added in API 1.7" list above for `"^1.7"` (script event codes 13-15 are `Pulse`, `Still` and `Empty`).
* Additive changes (new commands, new card actions, new optional fields) bump the minor version. Old mods keep working.
* Record layout or export changes bump `ss_api_version`. If the host still serves the old layout to old modules (as for ABI 1 → 2, the
  16-player world view) it is a minor API bump; otherwise a major one.

### Why not the WIT component model?

The architecture sketch said WIT. The ABI is plain core WASM instead, on purpose: one batched call per mod per tick with fixed-size
records is cheaper than component-model lifting (no per-record allocation), deterministic to the byte, and buildable from any toolchain
without `wit-bindgen`. If a component-model wrapper is ever wanted it can sit on top of this ABI.

## Steam Workshop

Players' subscribed Workshop items load automatically (each item folder is a mod root). To publish:

```sh
stackshot --workshop-upload mods/my_mod --change-note "First release"
```

This needs a `--features steam` build with the Steam client running. The mod must load cleanly on its own. Add a `preview.png` to the
folder for the Workshop image. The first upload writes `workshop_id = ...` into `mod.toml`; later uploads update that item. Online lobbies
list the host's Workshop ids, so a joiner who is missing them downloads them automatically before joining.

## What isn't moddable yet

Sounds, sprites/textures, UI panels (a mode's HUD is the built-in status lines it configures) and new player abilities beyond composing the existing primitives. Maps aren't
hot-reloaded. Shaders are limited to bullet styles (no post-processing passes).
