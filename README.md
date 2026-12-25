# Stackshot

An original round-based 2D arena shooter in the "pick a card, stack absurd builds" genre, on a custom Rust engine.
It's built for **massive performance and stability** (bullet hell that never crashes), **first-class modding**, and **over-the-top VFX**.

- [`PROMPT.md`](PROMPT.md): the full project brief.
- [`ARCHITECTURE.md`](ARCHITECTURE.md): the design (tick pipeline, storage, budgets, degradation, render graph, mod API, determinism).
- [`MODDING.md`](MODDING.md): how to make a mod (cards, maps, VFX, bullet shaders, WASM scripts).
- [`docs/CARDS.md`](docs/CARDS.md): card categories, the host card-pool filter, and design notes for the second card batch.
- [`NETCODE.md`](NETCODE.md): rollback netplay (lobby, prediction, rollback, desync detection, tests, soak).
- [`docs/GAMEMODES.md`](docs/GAMEMODES.md): game modes design and rollout (ruleset, Teams, timed rounds; Hill, Potato, Survival, Last Stand next).
- [Phones and tablets](#phones-and-tablets-browser-build): the browser build with touch controls.
- [`STEAM.md`](STEAM.md): Steamworks integration (lobbies + relay networking, achievements, rich presence, Workshop, Deck, packaging, partner-site checklist).

**Status: M1–M7 done**: the ability-slot / parry / arena-law design additions, modding, rollback netplay, Steam, and M7 polish
(audio, menus, local multiplayer with controllers, accessibility, Tracy, final perf pass). What is and isn't verified is in the
[M7 report](#m7-report-polish). **Game modes, steps 1 and 3**: the host-editable ruleset with custom settings screens, and
Teams with timed rounds / sudden death ([report](#game-modes-ruleset-teams-timed-rounds)).

## Art direction (blob pass)

Neon Ink evolved toward simple, friendly, readable shapes. Collision and determinism are untouched.

| Duel | Kill burst |
|---|---|
| ![duel](docs/media/art-duel.jpg) | ![kill](docs/media/art-kill.jpg) |
| **Block** (theme `ice`) | **50,000 projectiles**: players and bullets stay readable |
| ![block](docs/media/art-block-ice.jpg) | ![50k](docs/media/art-stress.jpg) |

- **Ball players with limbs:** round neon bodies on two walking legs, with bendy noodle arms: one holds the gun, the other swings free. Feet stay planted and step when the body moves on, trail in the air and brace on walls (all procedural, `visuals.rs`). Big oval eyes follow the aim, and a tiny mouth reacts (neutral, "o" when firing, wavy when hurt, flat and narrowed when blocking, worried at low HP). They are still drawn again after tonemapping so chaos never washes them out.
- **Living blocks (default theme `shapes`):** the map blocks are windows onto layers of circles, rounded squares and triangles that drift, turn and keep sliding between three bright shades. Behind them the same shapes move in near-black shades of a contrasting colour, and a slow light from above throws long soft shadows off every block. Each map gets its own pair of colour families (ember, reef, blossom, ice, gold, coral, violet), blended like paint with dry brush strokes. Collision remains plain AABBs. Themes (`shapes`, plus the classic flat `slate-pink`, `ice` and `sand`) are data in `engine/render/src/color.rs`; add one by adding a `Theme` const.
- **Classic themes, navy backdrop with light:** diagonal light shafts, analytic shadow wedges cast by the blocks (no extra pass), drifting dust motes. The dot grid is gone.
- **Glowing bullets:** a bright ball with a white-hot nose, a short flame and a long trail in the owner's colour. They collapse to plain dots when tiny or when the screen is crowded.
- **Explosions as blob clusters:** bursts are overlapping soft discs fading white-hot, yellow, owner colour, plus hair-thin streak sparks. Kills add a second cluster, a hot core, a streak spray and a shockwave ring.
- **Punchy post:** strong bloom on neon, a vignette, and colour fringing that spikes on hits and kills. ACES tonemapping and light grain.
- **Heavy hits:** shots push the shooter back and kick the camera, hits launch the target, and kills freeze, zoom and shake the screen. Shake and flash follow the accessibility sliders.
- **Text:** Fredoka (SIL OFL) from a distance-field atlas, sharp at every size (`tools/font/gen_atlas.py`).

![before and after](docs/media/style-living-blocks-before-after.jpg)

![in motion](docs/media/style-living-blocks.gif)

Everything is original: the shapes, faces, palette and names are ours; the references only informed the qualities (simplicity, blob silhouettes, circle-cluster explosions).

**M3 (GPU particles & juice)**

| Kill explosion: blob clusters + streak sparks, light, shockwave | Block: shockwave refraction, sparks, light |
|---|---|
| ![m3 kill](docs/media/m3-kill.jpg) | ![m3 block](docs/media/m3-block.jpg) |
| **50,000 projectiles** with VFX on (readability scaling) | **~975,000 live particles** (`--quality insane --particles 1000000`), players still readable |
| ![m3 stress](docs/media/m3-stress-50k.jpg) | ![m3 soak](docs/media/m3-soak-1m.jpg) |

## Run it

Requires a Rust toolchain (stable, 1.85+) and a Vulkan, Metal or DX12 capable GPU. For a phone, see [Phones and tablets](#phones-and-tablets-browser-build).

```sh
cargo run --release                         # main menu: quick match, local 2-16 players, sandbox, online, settings, mods
cargo run --release -- --play               # skip the menu: keyboard + mouse vs bot
cargo run --release -- --sandbox            # sandbox: give yourself any card (C / Select), invincibility, target dummy
cargo run --release -- --play --players 4   # 4 players (you + 3 bots); controllers are assigned in the menu
cargo run --release -- --bots --players 16  # a 16-bot free-for-all
cargo run --release --features tracy        # with Tracy profiler zones (connect Tracy 0.15)
cargo run --release -- --mute               # no audio device
cargo run --release -- --shot m.png --screen settings   # headless: render a menu screen
cargo run --release -- --bots               # watch two bots
cargo run --release -- --stress 50000       # stress scene, perf overlay on
cargo run --release -- --stress 250000 --novsync
cargo run --release -- --shot out.png --ticks 900 --size 1920x1080   # headless screenshot
cargo run --release -- --theme ice          # map skin: shapes (default), slate-pink, ice, sand
cargo run --release -- --quality low|medium|high|insane              # VFX preset (default high)
cargo run --release -- --bots --particles 1000000 --quality insane   # particle soak: keep ~1M particles alive
cargo run --release -- --shot k.png --ticks 1490 --shot-frames 24    # screenshot after 24 live 60 fps frames
cargo run --release -- --vfx-off lights,decals,distortion,particles  # A/B the cost of each effect category
cargo run --release -- --cards0 ability:phase_dash,parry:mirror_split --law ricochet   # start with cards / a law
cargo run --release -- --shot pick.png --until pick --shot-frames 45   # headless: run bots until the pick screen
cargo run --release -- --no-mods            # vanilla (mods load from ./mods by default; --mods <dir> adds roots)
cargo run --release -- --map sawmill        # pick a map by name (or prefix): a built-in or mod map
cargo run --release -- --dev                # hot-reload mod files while playing
cargo run --release -- --vfx-editor         # VFX previewer/tuner; S saves mod effects as RON (--vfx-out)
cargo run --release -- --play --players 4 --mode teams --round-time 90 --respawn 3   # 2v2 Teams, 90 s rounds, respawns
cargo run --release -- --play --round-time 60 --timeout ring   # sudden death: the ring closes when time runs out
cargo run --release -- --host --players 2   # host a rollback netplay match (UDP, port 7777)
cargo run --release -- --join 192.168.1.5:7777
cargo run --release -- --net-sim 80,30,8    # bot opponent over a simulated 80 ms / 30 ms jitter / 8% loss link
cargo run --release --features steam -- --steam-host 2              # Steam lobby; friends join via the overlay invite
cargo run --release --features steam -- --workshop-upload mods/my_mod  # publish a mod to the Workshop
```

**Controls:** `A`/`D` move · `W`/`Space` jump (hold for height, wall-jump off walls) · mouse aim · `LMB` fire ·
`RMB`/`S` **tap = parry, hold = block** · `Shift`/`E` ability · `Esc` pause menu · `F3` perf overlay · `T` cycle map theme · `F4` cycle VFX quality · `F5` reduced shake/flash mode ·
`F6`/`F7`/`F8`/`F9` toggle decals / lights / distortion / particles.
**Gamepad** (any standard pad; a Steam Deck through Steam Input's gamepad template): left stick / d-pad move · right stick aim
(the last aim is kept) · `RT`/`RB` fire · `LT`/`B` tap = parry, hold = block · `A`/`LB` jump · `X`/`Y` ability · `Start` pause.
In the card-pick and law-vote screens: `A`/`D` or the stick choose, `Space`/`LMB`/`A` confirm. Menus take keyboard, mouse and pads.

### Sandbox

**Main menu → SANDBOX** (or `--sandbox`) starts an endless practice match against a target dummy, with the card menu open. In the
match, `C` (`Select` on a pad, or the pause menu) reopens it. From there you can:

- **Give or take any card**, mods included: `Right`/`Enter`/`A` adds a copy, `Left`/`Backspace`/`X` removes one. Class and tier
  requirements don't apply. **SEARCH** filters by name, id or class (`rubber`, `pyromancer`).
- Pick **who gets the cards** (you or the opponent), and make either player **invincible**. Invincible players still take hits,
  knockback and on-hit triggers, just no damage. You start invincible.
- Switch the opponent between a **target dummy** (stands still) and a **bot that fights back**.
- **Reset the round** (heal, respawn, clear the arena; cards stay) or **clear** a player's cards.
- Turn **round-end drafts** back on (off by default, so the dummy doesn't pick up cards).

Rounds restart forever (scores stay 0-0, no laws), and achievements are off. The sandbox is local only: invincibility lives in
`World::invincible`, which online matches never set.

## Phones and tablets (browser build)

The game also runs in the browser, which is how it runs on a phone: WebGPU in Chrome / Edge on **Android** (Chrome 121+, Android 12+)
and Safari 26+ on **iPhone / iPad**. The same Rust code compiles to WebAssembly (`wasm32-unknown-unknown`); `wgpu` talks WebGPU, audio goes
through Web Audio, settings live in `localStorage`.

**Get it on a phone.** WebGPU only works on `https://` pages (or `localhost`), so the easy way is GitHub Pages. In the repository set
*Settings > Pages > Source* to **GitHub Actions**, then run the `web` workflow from the Actions tab (on `main`); it builds the site
and publishes it. Open the page URL on the phone. In the browser menu choose **Add to Home Screen** for a full-screen, app-style launch
(on iPhone this is the only way to hide Safari's toolbars; Android goes fullscreen on the first tap by itself).

**Build it yourself.**

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock> --locked
tools/web/build.sh          # builds dist/web (about 4 MB of wasm + a small page)
tools/web/build.sh serve    # ...and serves http://localhost:8080 (works on this machine; a phone needs https)
```

**Touch controls** (landscape; drawn over the match, see `game/src/touch.rs`):

| | |
|---|---|
| left thumb | floating stick: drag left / right to run, push **up to jump** (hold for height) |
| right thumb | floating aim stick: it aims where you drag and **fires while pushed** (controller aim assist applies) |
| `JUMP` / `BLOCK` / `SKILL` | buttons: BLOCK is tap = parry, hold = block; SKILL is your ability |
| top right | pause |
| menus, card pick, law vote | **tap** (a card is chosen by tapping it); drag to scroll a long list |

Phones start with large text and the `medium` VFX preset, and render at most 720 lines tall (the browser scales the canvas up), so a 3x
display doesn't cost 9x the pixels. Tune it from the page URL: `?quality=low|medium|high|insane`, `?render-scale=0.6`, or any other
command-line option (`?play&players=4&mode=teams`). Switching apps pauses the match.

**What the browser build leaves out:** online play (there are no UDP sockets or Steam in a page; it is local matches vs bots), mods
(no mod folder to read, and mod scripts need wasmtime, which doesn't build for wasm), and the quit / fullscreen / vsync menu rows.
The sim itself is unchanged and bit-identical to native (checked: a 50,000-bullet stress run gives the same checksum natively and in
wasm); rayon falls back to one thread in the browser.

**What is and isn't verified.** CI lints the wasm build; the touch state machine, card tap targeting and settings storage are unit
tested; the wasm sim matches native bit for bit; in headless Chromium the page loads, creates the WebGPU device, compiles the shaders
and pipelines it creates at start-up without validation errors, runs the frame loop, takes real touch events at the right coordinates, opens audio on the first
tap and starts a match from a menu tap. **Not verified: pixels on a real phone** (the test machine's software GPU can't present
WebGPU canvases, so frame rate and look on actual phone hardware are untested; if it is too slow, lower `?quality=` or `?render-scale=`).
A native Android / iOS app isn't included: it needs the Android SDK / Xcode toolchains, which the build machine doesn't have.

## Test & benchmark

```sh
cargo test --workspace --release            # unit + determinism + zero-alloc + pathological + shader validation + VFX GPU smoke
cargo run --release -p ss_vfx --example cpu_cost   # CPU cost of the VFX event path per preset / load
cargo bench -p ss_sim                       # criterion: tick @ 10k/50k/250k, spatial hash, checksum
cargo run --release -p ss_sim --example stress -- 50000 250000   # headless sim timings
cargo run --release -p ss_sim --example duel                     # bot-vs-bot gameplay sanity check
cargo run --release -p ss_sim --features profile --example profile   # per-phase tick breakdown
cargo run --release -p ss_sim --example memory -- 14400              # RSS + live heap under sustained chaos (Linux)
cargo run --release -p ss_audio --example bank -- out_dir            # write every synthesized sound as a WAV
cargo run --release -- --shot s.png --ticks 3600 --audio-dump duel.wav   # mix a headless match's audio offline
cargo run --release -p ss_net --example soak -- 50000 60 0.05 30 2   # rollback soak (bullets, ms, loss, s, peers)
```

## Workspace

```
engine/core     ss_core    deterministic math (libm), PCG32, fixed timestep, checksums
engine/sim      ss_sim     SoA projectile pool, map + collision grid, spatial hash, players, events, bot
engine/render   ss_render  wgpu HDR renderer, bloom, composite, trails, flashes, procedural animation, overlay
engine/vfx      ss_vfx     GPU particles (compute), decals, 2D lights, distortion, quality presets, budget scaler, juice, VFX RON
engine/audio    ss_audio   procedural sound bank, voice-limited mixer, cpal output, rollback-safe event feed
engine/mods     ss_mods    mod discovery, manifests, semver/deps, load order, mod-set hash, card/map/vfx/shader/script loading
engine/platform ss_platform Steam (feature `steam`) or offline: lobbies, relay transport, achievements, presence, Workshop
engine/net      ss_net     rollback session, wire format, lobby (mod-hash + initial-state checks), UDP + simulated network
engine/script   ss_script  wasmtime host: fuel + memory limits, import allow-list, batched calls, disable-on-error
mod_api         ss_mod_api the versioned mod ABI (no_std) + guest SDK (`export_mod!`)
mods/examples   neon_pack  example mod using every feature
game            stackshot  the binary: front end, input + gamepads, settings, HUD, local/online matches, headless modes
```

## Match flow: ROUNDS-style points, a new map every fight, keep playing, solo practice

- **Win two fights for a round point.** A fight is one life each; the second fight win earns a round point
  (Teams: the team's), and only then does the loser draft a card. Small circles next to each score show the
  fight wins toward the next point. **MATCH SETTINGS > FIGHTS PER ROUND POINT** sets 1-5 (1 = the old pace,
  every fight scores). Classic and Teams only; the other modes score every fight.
- **A new map every fight.** Each fight draws a different map from every built-in and mod map with enough
  spawn points (seeded, so online peers draw the same one; rollback restores it). The map name shows over
  the ROUND banner. **NEW MAP EVERY FIGHT** turns it off.
- **Keep playing after a win.** The match-over screen asks everyone to press fire or jump within 12 seconds.
  If every player agrees, the match goes on for 3 more round points with cards and scores kept, then the
  leader wins (a tied lead plays one more round at a time). One "no" (not pressing) ends the match as before.
  Local matches only count the people on this machine, never bots. **ADVANCED RULES > MATCH > KEEP PLAYING
  AFTER A WIN** sets 0-10 rounds (0 = no vote).
- **Solo practice and giving yourself cards.** In **LOCAL MATCH**, PLAYERS now goes down to 1: just you, no
  opponents, the round never ends. In any offline match, **pause > GIVE CARDS** lists every card (mods
  included) with a search box: right / Enter gives a copy, left / Backspace takes one back. Achievements are
  off once you give yourself a card. Online matches don't have it.
- **Ammo above the gun.** Little circles over each player's gun: filled for loaded rounds, hollow for spent
  ones, refilling during the reload. Magazines past 12 show a count.

The lobby's `SIM_VERSION` is 9 and the ruleset wire format is version 2 (99 bytes), so older builds refuse to
join newer ones instead of desyncing.

## Character creator

![the character creator](docs/media/creator.jpg)

Main menu > **CHARACTERS** builds a look for your blob from 50 original procedural parts in five groups (eyes, brows,
mouths, face details, headwear). Click a part to add it (or swap the selected part of the same kind), or drag it straight
onto the blob. Drag parts around; the corner handle or mouse wheel resizes, the top handle or Q / E tilts, arrows nudge,
Delete removes. **SYMMETRY** keeps mirrored pairs (eyes, brows, horns, ears) moving together. Each part takes one of 15
colours, including **P** (the player's own team colour), and can be flipped, mirror-copied and layered (to front / back).

- **Saved** in `characters.ron` next to `settings.ron` (up to 32 characters, 16 parts each). **WORN BY P1..P4** picks
  which local human wears which character (humans in slot order); online, you wear P1's.
- **Bots** wear one of 12 built-in characters (also the TEMPLATE button's starting points), so the menu demo and
  local matches show the variety.
- **Online** looks travel with the lobby handshake (a trailing blob on the UDP `Join` / `Start` packets, `look` member
  data in Steam lobbies, at most 146 bytes). Older builds ignore the extra bytes and show the stock face.
- **Render-side only.** A look never reaches the sim, its snapshots or checksums: parts are SDF shapes in
  `engine/render/src/shaders/avatar.wgsl`, drawn by one instanced pipeline (one draw call for every part of every
  player) over the LDR player pass. The HP bar rises over tall hats so it stays readable.
- Headless: `stackshot --shot c.png --screen creator`, or `--looks` to dress every player in a match screenshot.

## Maps: slopes, tilted blocks and open arenas

![12 new maps](docs/media/maps-slopes.jpg)

- **Tilted blocks** (`tilted` in the map files): ramps, roofs, diamonds and big blocks at any angle. Players walk up and down slopes to
  about 53 degrees at normal speed and slide off steeper ones, shots bounce along the true angle, boxes slide down, and shadows and
  decals follow. On maps with tilted blocks the body is a circle against them and stays a square against flat blocks.
- **Open arenas** (`open: true`): no walls or ceiling. The sides and the bottom glow red; touching one costs 25 HP (blockable) and throws
  you back in. Lobbed shots may leave the top of the screen and come back down.
- **12 new maps**: Rooftops, Halfpipe, Switchback, Archipelago, Windmill, Peaks, Shards, Landslide, Canopy, Broken Bridge, Slipway and
  Tumbledown. The 24 maps below were all opened up and got slopes and extra steps where the walls used to be the only way up.
  Foundry keeps its walls.
- Bots walk slopes, jump gaps, steer back over ground, and wander off to find a new angle when they lose sight of everyone.
- `SIM_VERSION` 12. Closed maps with only flat blocks simulate exactly as before (golden checksums unchanged).

## Maps: 24 new arenas, physics boxes and sawblades

![the 24 maps](docs/media/maps.jpg)

Foundry now has 24 siblings (pick one in the match menu, or `--map <name>`). Two new interactive map features, available to mod maps too:

- **Physics boxes**: wooden **crates** (pushable, shoved by shots and blasts, break after 90 damage), heavy **steel** blocks (4x the mass,
  half the push speed, never break) and explosive **barrels**. Walk into a box to push it; stand on it, hide behind it, or knock it off a
  ledge: a box landing hard on someone crushes them (up to 45 damage, credited to whoever last shoved it). Boxes reset every round.
- **Sawblades**: spinning discs, still or gliding back and forth along a track (eased at the ends). A touch costs 22 HP and flings you
  away (blockable, one hit per quarter second; the kill goes to the last enemy who hit you). Saws also grind through crates.
- Both are deterministic and rollback-safe: boxes are integrated axis by axis in index order with a speed cap that rules out tunnelling,
  and a saw's position is a pure function of the round tick (no state). They're snapshotted and checksummed, steady-state ticks still
  allocate nothing, and maps without them simulate bit-identically to before (the golden checksums are unchanged).
- Bots back away from nearby saws and hop over ones coming along the floor.

| Map | Features | |
|---|---|---|
| Avalanche | crates, steel, barrels | Steel and crates perch on high shelves. Knock them down onto whoever is below. |
| Box Fort | crates, steel | Each side starts behind a crate fort. Blow a hole in theirs. |
| Buzzsaw Run | crates, saws | A long bridge with blades running along it and overhead. Keep moving. |
| Crate Yard | crates, steel, barrels | A loading yard full of crates and steel. Push your cover around, or knock it down on someone. |
| Crossfire | crates, saws | Two blades cut diagonal paths that cross in the middle. |
| Grinder | crates, saws | A big blade spins at the bottom of the centre pit. Don't get knocked in. |
| Hourglass | crates, saws | Wide at the top and bottom, a narrow neck in the middle guarded by a blade. |
| Junkyard | crates, steel, barrels, saws | Scrap piles of every kind: crates, steel, barrels and one hungry blade. |
| Longhall | crates, steel, barrels | A very wide hall for snipers and charge builds alike. |
| Overpass | crates, barrels, saws | A long arena with two decks. The lower road has a blade on patrol. |
| Pendulum | crates, saws | A blade rides the centre column up and down. Time your crossing. |
| Pillars | crates | A hall of columns with ledges between them. Close quarters. |
| Piston Hall | saws | Four blades pump up and down out of sync along the hall. |
| Powder Keg | crates, barrels | Barrels everywhere. One stray shot sets off a chain. |
| Sawmill | crates, steel, saws | Two blades sweep the floor; the lumber stacks up top are cover you can shove. |
| Sawtooth | crates, saws | Still blades sit in the gaps of a jagged floor. Watch your landings. |
| Scaffold | crates | A lattice of thin planks. Drop through the gaps, dash through the boards. |
| Shaft | crates, steel, saws | A tall mine shaft. Fight your way up the ledges; crates fall a long way. |
| Stacks | crates, barrels | Towers of crates on both sides. Shoot the bottom one and watch them topple. |
| Staircase | crates, steel | Two stairways climb to a high landing. Boxes tumble down the steps. |
| Steel Garden | steel | Heavy steel blocks that never break. Slow to push, perfect to hide behind. |
| The Pit | crates, saws | High ground on the rim, a pit of blades below. Crates make shaky bridges. |
| Twin Blades | crates, saws | Two blades cross the arena at different heights, in opposite rhythm. |
| Ziggurat | crates, steel, saws | A stepped pyramid in the middle. Hold the top, if you can. |

## Card classes: 10 classes, 150 class cards

| A Medic in the draft: the class line and a class card | Entry cards are offered to everyone |
|---|---|
| ![classes pick](docs/media/classes-pick.jpg) | ![class entry](docs/media/classes-entry.jpg) |

ROUNDS-style classes (like the class mods): **Gunslinger, Juggernaut, Medic, Pyromancer, Cryomancer, Trickshot, Demolitionist, Duelist,
Stormcaller, Phantom**, 15 cards each ([full list](docs/CLASSES.md), rules in [CARDS.md](docs/CARDS.md#classes)). Pick a class's entry
card to join it (at most 2 classes); tier 1 cards need the entry, tier 2 needs 3 class cards, and each class has 2 unique capstones that
need 5. Class cards are only offered to members, at double weight. The card pool now holds 217 cards (67 universal + 150 class).

- **Sim**: `CardClass`, card fields `class` / `class_entry` / `requires` / `unique` (validated), gating in `CardPool::eligible`, the draft
  weight boost, three new triggers (`Hurt`, `Reload`, `Jump`) and the `Haste` action, all deterministic and rollback-safe. The host's
  draft filter and the card-pool menu now work on classes (plus "universal"), replacing categories (which remain as display tags).
- **Game**: class and tier on card faces in the class colour, the picker's classes on the pick screen, the card-pool menu grouped by class.
- **Mods** (API 1.4): mod cards can join the built-in classes (entries included) and use the new triggers and `Haste`; `Some(..)` is
  optional in card files.
- **Verified**: gating (entries, tiers, the 2-class limit, unique), every class has 1 entry + 15 cards + 2 capstones, unique names, the new
  triggers fire, bots draft into classes identically on 1 and 4 threads, the full workspace suite (287 tests). Class balance with bots
  ranges from 26% to 66% win rate per class (see CARDS.md for why bots undersell some classes). Goldens re-recorded (`SIM_VERSION` 7)
  after checking that fights without drafts are unchanged.
- **Not verified**: no class has been played by people.

## Game modes: King of the Hill, Hot Potato, Survival, Last Stand, mod modes

| King of the Hill: zone, capture progress arc, hold times | Hot Potato: the bomb and its fuse |
|---|---|
| ![hill](docs/media/modes-hill.jpg) | ![potato](docs/media/modes-potato.jpg) |
| **Survival**: humans vs a sim-driven horde, waves and lives | **Last Stand**: one boss, its health bar and crown |
| ![survival](docs/media/modes-survival.jpg) | ![last stand](docs/media/modes-laststand.jpg) |
| **Gold Rush** (an example *mod* mode): the vein, gold per player, the leader crowned | Each mode's own settings page |
| ![gold rush](docs/media/modes-gold-rush.jpg) | ![mode settings](docs/media/modes-mode-settings.jpg) |

Steps 4 to 8 of the [game modes rollout](docs/GAMEMODES.md#rollout-order). `SIM_VERSION` 6.

### What's in
- **King of the Hill**: a zone on the map's objective spots (most central first, moving every `zone_move_secs`). A side alone in it
  gains hold time; first to `capture_secs_to_win` wins the round; contested scores for nobody (or for the side with more players).
  Players respawn without needing a teammate, so the round is decided by the zone or, on timeout, by the most hold time. Free-for-all
  or 2-8 teams.
- **Hot Potato**: one bomb per 4 players (or a set number). A bullet hit passes it on (no ping-pong: the passer is locked out for
  0.75 s) and resets the fuse to a shorter length each pass; when it runs out the carrier explodes and is out, and a new bomb is dealt.
  Carriers run faster; bullets do 35% damage by default so the bomb decides rounds.
- **Survival**: every lobby player on one team against a horde of **sim-driven bots** in the free player slots (up to 12; menus cap
  Survival at 12 players). Waves grow and get tougher (HP compounds per wave), horde bots gain random cards every few waves, a boss
  every 5th wave, shared lives for the humans, and clearing a wave heals the survivors and brings fallen humans back. The horde's
  brains run inside the deterministic sim and are part of every rollback snapshot.
- **Last Stand**: one boss against everyone (rotating, random or always player 1), with HP and damage bonuses that scale with the
  number of challengers and free cards lent for the round only. The boss wins by surviving the timer (or must kill everyone), and
  the match goes to the first *player* to the target score.
- **Mod modes** (`modes/*.ron`, see [MODDING.md](MODDING.md#game-modes-modesron)): a built-in base, any rule overrides (typos are load
  errors) and an optional **director** WASM script with round-start / tick / kill / timeout hooks and commands for variables, per-side
  points, ending the round, an objective zone, respawns, cards and crowns. All mode state lives in the sim (snapshotted, checksummed),
  so mod modes are rollback-safe online. Mod ABI 3 / API 1.3; ABI 1 and 2 modules keep working. Example:
  [`mods/examples/gold_rush`](mods/examples/gold_rush/).
- **Bots** play the objectives (head for the zone, chase with the bomb, keep away from a carrier).
- **Front end**: every mode (and every loaded mod mode) in the mode selector and `--mode`, a MODE SETTINGS page per mode, resets that
  go back to a mod mode's own rules. HUD: zone ring with a progress arc, hold times / mod points per side, zone timer, bombs and fuses,
  wave / horde / lives, boss health bars, crowns, mod HUD lines, mode-aware round and timeout messages.

### Verified here
- **Classic and Teams are bit-identical**: every existing golden checksum (duel, crowd, 4 and 16 players, Teams) is unchanged. A new
  golden pins a 4-player bot match of each new mode.
- `engine/sim/tests/game_modes.rs` (16 tests): every mode plays to a match result with bots at 2 and 4 players, is identical on 1 and
  4 threads, and re-simulates exactly after a rollback; capture, contested zones, respawns, zone moves and timeouts; bomb dealing,
  passing, fuse shrink, pass lock, detonation and re-dealing; the horde slots, wave sizes, HP scaling, healing between waves, both
  ways a Survival round ends, humans-only drafts; boss rotation, scaling, lent cards taken back, both timeout outcomes. Planted bugs
  (horde brains or mode state left out of snapshots, no bomb pass, cards never returned, no capture) each fail them.
- Gold Rush end to end (`engine/script/tests/gold_rush.rs`): loaded from disk, played by bots to a round won through the director,
  identical on 1 and 4 threads, rollback-safe. Mode files are validated and hashed; an ABI 3 test module reads the mode view.
- `cargo run --release -p ss_sim --example modes -- [players] [seed] [mode...]` plays each mode with bots and prints the rounds; it
  was used to tune the defaults. Full workspace tests, clippy (default, steam, tracy) and rustfmt are clean.

### Not verified
- No mode has been play-tested by people. The defaults were tuned with bots on both sides; Survival is deliberately hard for bots
  (bot humans win about a quarter of rounds).
- Online play of the new modes ran only through the sim-level rollback tests, not over a real network.

## Game modes: ruleset, Teams, timed rounds

| 2v2 Teams: team markers and tags, team scores, alive counts, round clock | Custom rules: grouped pages, preset defaults shown |
|---|---|
| ![teams](docs/media/modes-teams.jpg) | ![rules](docs/media/modes-rules.jpg) |

Steps 1 and 3 of the [game modes rollout](docs/GAMEMODES.md#rollout-order). The player cap (step 2) and the card pool / bans are
separate work.

### What's in
- **`Ruleset`** (`engine/sim/src/ruleset.rs`): one flat `Copy` struct with every rule (match structure, players/teams, global
  tuning %, draft, handicap, laws, and stub components for Hill / Potato / Survival / Last Stand). Modes are presets
  (`Ruleset::preset`); `validate()` clamps every field; a fixed-size (96 bytes) versioned encoding goes over the wire and its
  decoder is fuzz-tested. `World.ruleset` replaces `ROUNDS_TO_WIN`, `PICK_TIMEOUT`, the hardcoded underdog rule (gap, extra
  offers), the law cadence and duration, and the 240-tick round-end pause. It is saved/loaded with snapshots and covered by
  `checksum()` and so by the lobby's initial-state check.
- **Draft styles**: losers pick (default), everyone picks, winner picks first, shared pool (one offer set, taken cards removed),
  trailing team picks. Plus offers 2-4, pick time, rare-card weight, card limit, starting cards and a random starting ability.
- **Law modes**: vote (default), random, fixed for the whole match, off; vote interval, law duration and an allowed-laws mask.
- **Teams**: 2-8 teams, alternate / blocks / host-chosen per player, uneven sizes. Friendly fire is two flags (bullets, zaps and
  lasers; explosions and burn). Every damage path checks it; homing, zaps, turrets, slow zones, Nullify, Gravity Pulse,
  clear-projectiles, statuses, Equalizer and bots skip teammates; bullets fly through teammates without friendly fire. A team
  win scores for every member; Bounty on the Leader and the leader handicap use the leading *team*. Respawns after
  `respawn_secs` while a teammate lives (1 s spawn protection).
- **Mode-dispatched round end**: `World::round_winner() -> Option<Winner>` (`Player`, `Team`, `Draw`).
- **Timed rounds / sudden death**: a round timer with three timeout rules: most total HP wins, draw, or the Closing Ring appears
  and shrinks right away whatever the law (`ForceRing`).
- **Front end**: the Local screen lists only the players in use, then MODE, MAP (or RANDOM), FIRST TO and MATCH SETTINGS;
  Online has HOST MODE and HOST MATCH SETTINGS. MATCH SETTINGS is one short page with the common options (mode, map, first to,
  round timer, player HP, damage, cards offered, who picks, arena laws, card packs, the mode's own settings) and shows how many
  rules differ from the mode defaults. ADVANCED RULES holds every rules page (Match, Players & Teams, Draft, Handicap, Arena
  Laws, Tuning) with steppers and toggles, the preset value shown next to changed rows, Backspace /
  pad X resets a row, plus reset page and reset all. Named presets are saved in `rulesets.ron` next to `settings.ron`. Lobbies
  show the host's rules read-only (UDP and Steam). Tuned rules (global %, starting cards) turn achievements off.
- **HUD**: team markers over players, team scores with alive counts, the round clock (red in the last 10 s), a sudden-death
  notice, the timeout reason, respawn countdowns at spawn points, and the mode name and blurb at round start.
- **Netcode**: the lobby `Setup` carries the ruleset (UDP Welcome packet; Steam lobby key `rules`); clients build their world
  from it; unreadable rules are refused with a reason. `SIM_VERSION` 2 to 3 on its branch; 5 after merging with the
  16-player cap and card categories.

### Verified here
- With the default ruleset Classic is unchanged: the existing golden test passed **unchanged** after the ruleset replaced the
  constants, and again with all team / timer code in place before the new checksum fields were added. The golden constants
  then changed only for the checksum layout (ruleset bytes, team, respawn timer, team scores); a new golden pins a 2v2 Teams
  match with friendly fire, respawns and sudden death.
- `cargo test --release --workspace` is green, including `ss_sim`'s determinism, rollback, zero-alloc and golden tests, and
  the new `engine/sim/tests/modes.rs` (23 tests): checksum changes for every ruleset field, load restores the rules, tuning,
  starting cards, each draft style, shared pool, pick time, card cap, rarity weight, law modes, allowed laws, a friendly-fire
  matrix (bullets, explosions, burn), pass-through and team-aware homing, team wins / draws / uneven teams, respawns, the
  leading-team bounty, the three timeout rules, sudden death, **rollback over a Teams match with mispredicted inputs**, a Teams
  match deterministic on 1 and 4 threads, and zero allocation for Teams ticks and snapshots. The ruleset decoder survives
  50,000 fuzzed inputs; menu tests cover navigation, value ranges, reset and presets. Clippy and rustfmt are clean.
- Screenshots above are headless renders on llvmpipe.

### Not verified
- Teams have not been play-tested by people (balance of the defaults, readability of team markers in 4-player chaos).
- Online Teams matches ran only through the sim-level rollback tests and the lobby tests, not over a real network.

## M7 report: polish

| Main menu over a live bot demo | Local match: keyboard, pads or bots in 2-4 slots |
|---|---|
| ![main](docs/media/m7-main.jpg) | ![local](docs/media/m7-local.jpg) |
| **Accessibility** settings | **Colourblind palette + player tags**, 4 players |
| ![access](docs/media/m7-access.jpg) | ![cb](docs/media/m7-cb4.jpg) |
| **Pause** over a match | Largest text at Steam Deck resolution (1280x800) |
| ![pause](docs/media/m7-pause.jpg) | ![deck](docs/media/m7-deck-huge.jpg) |

All screenshots are headless llvmpipe renders (`--shot --screen ...`); no controller was connected.

### What's in

- **Audio** (`engine/audio`, new crate `ss_audio`). All 33 sounds are **synthesized at startup** (oscillators, noise, envelopes,
  filters; about 2.4 MB, 19 ms), so the game ships no audio files and nothing is borrowed. Voice limiting has three layers:
  same-sound events in a frame merge into one or two voices (louder with `log2(count)`, panned across their spread); each sound
  has a minimum retrigger interval; and a **32-voice pool with per-category caps** (weapon, impact, hit, big, player, UI) steals its
  quietest voice, while a new sound quieter than every candidate is dropped instead. Kills duck the rest briefly, and a peak
  limiter keeps the output from clipping. Sounds come from the **same `VisualEvent`** as the VFX (after the netplay dedupe), plus audio's own
  `EventDedupe` and a **staleness cutoff** (an event re-emitted by a rollback more than 15 ticks late is dropped, not played late).
  The device side is `cpal` behind the default `device` feature. The mixer runs on the audio thread, takes commands through a bounded
  channel and never allocates. Volumes are Master / Effects / Music / Menus.
- **Music and ambience** (`engine/audio/src/music.rs`, `ambient.rs`). The music is a **procedural step sequencer** rendered live on
  the audio thread (kick, snare, hats, plucked bass, detuned pad, arpeggio with a ping-pong echo), with no music files. Each match
  gets its own tune from a seed (key, chord progression, drum, bass and arpeggio patterns). Moods follow the round phase: **menu**
  (pads and a slow arpeggio), **fight**, **card pick** (a relaxed groove) and **victory**. Mood changes fade out and back in. During a fight an **intensity**
  value (bullets in the air, the most-hurt player's health, match point) fades layers in: drums, then snare and arpeggio, then
  double-time hats and an open filter. Kills duck the music along with the effects. Sawblades get a continuous **hum** that
  gets louder with more saws and when a player is close to one, panned toward the nearest saw.
  Saws, boxes and spawns have their own sounds (saw hit, saw grinding a crate, wood knock, steel ping, crate break, box landing,
  spawn shimmer). The sim still emits generic `Impact` / `Shatter` events. Audio matches them against a per-frame snapshot of
  saw and prop positions (`ss_audio::Scene`), so the sim stays unchanged and deterministic.
- **Front end** (`game/src/frontend.rs`): main menu over a live attract match (bots; restarted when it gets busy); quick match;
  **local match** (2-16 slots in a scrolling list, each keyboard+mouse, a gamepad or a bot, a PLAYERS stepper that fills slots with
  bots, map, first-to rounds; `Start` on a pad joins); **online** (2-8 players over LAN/UDP, 2-16 in a Steam lobby):
  LAN/UDP host (shows the LAN address) and join (address field), Steam lobby host / join by id (Steam builds), netcode demo;
  **settings** (audio, video, accessibility, controls); **mods** (loaded mods, problems, hash, reload); **pause menu** (offline
  matches pause; online matches keep running). `--host` / `--join` now run their lobby inside the window (non-blocking), the same
  path the menu uses. The command line still starts matches directly.
- **Input and local multiplayer** (`game/src/input.rs`): gilrs gamepads with deadzones, aim memory, **controller aim assist**
  (bends aim toward an enemy within ~14 degrees, adjustable), and **rumble** on damage and death. Any mix of keyboard, pads and bots
  plays local matches of 2 to 16 players (one human per input device, the rest bots).
- **Accessibility** (saved in `settings.ron` in the user config dir): separate **screen shake** and **flashes/pulses** sliders
  (`Vfx::set_comfort`: shake, punch, hit-stop, chromatic pulses, distortion, light flashes, damage white-flash), a
  **colourblind-safe owner palette** (Okabe-Ito based, differing in lightness as well as hue; recolours bullets, particles, players
  and HUD), **player tags** (P1-P4 above every blob), **text size** (normal / large / huge; large by default on a Steam Deck),
  aim assist and rumble. Menus, text and footers wrap and shrink to fit the screen.
- **Tracy** (`--features tracy`): zones for the frame, every sim phase, each parallel integrate chunk, snapshot save/load/checksum,
  the rollback session, render encode / acquire / submit / present, VFX consume and audio, plus plots (sim ms, GPU ms, projectiles,
  particles, voices). Without the feature `zone!`/`plot!` expand to nothing.

### Crates added
| Crate | Why |
|---|---|
| `cpal` 0.18 | Audio output on every desktop OS (ALSA, WASAPI, CoreAudio). The PROMPT allowed `kira` or `cpal`: kira's mixer and sample streaming would sit on top of our own voice limiting and procedural bank and add allocation we can't control, so the mixer is ~300 lines of our own. |
| `gilrs` 0.11 | Gamepads on Linux (evdev), Windows (XInput/WGI) and macOS, with the standard mapping database and force feedback. On a Steam Deck, Steam Input presents the built-in controls as a standard pad that gilrs reads. |
| `tracy-client` 0.19 (optional) | The PROMPT's Tracy integration; only built with `--features tracy`. |

### Measured here (final perf pass)
Same container as before: 4-core Xeon VM, **no GPU** (llvmpipe), so GPU targets can't be measured here.

| PROMPT target | Measured | Status |
|---|---|---|
| 50,000 projectiles (bounce + homing + hits): sim tick ≤ 4 ms | **0.60 ms** avg, p99 1.0 ms (`--example stress`) | met |
| 50,000 at ≥ 144 FPS | CPU per frame from a Tracy capture of `--stress 50000`: sim 0.67 ms/tick, render encode 0.54 ms, audio 0.03 ms/tick, VFX consume 0.01 ms/tick. GPU time unmeasured | CPU side fits in 6.9 ms; **GPU unverified** |
| 250,000 at ≥ 60 FPS | sim **2.26 ms** avg, p99 3.25 ms | CPU side met; **GPU unverified** |
| Pathological build: no crash, no hang, no frame > 33 ms | 600 saturated ticks (2 guns x 10k bullets/shot, emitter asking 1M): worst tick **3.67 ms**; 127M spawn requests budgeted away | met (sim) |
| Full post-FX ≤ 2 ms GPU, 1M particles ≤ 3 ms GPU | not measurable without a GPU | **unverified** |
| Zero heap allocation in the steady-state sim loop | 0 (1 and 4 threads, plus snapshot save/load) | met |
| Memory bounded, plateaus under chaos | Sim (`--example memory`, 250k stress + 20x Split Decision each, 14,400 ticks): RSS flat at 16.8 MB, live heap flat at 24 MB. Whole game, headless, same chaos: **Rust heap flat at 29 MB** for 9,600 ticks. Windowed menu: RSS plateaus at 343 MB. | sim and Rust side met; see the llvmpipe note below |
| Audio voice limiting (new) | 50k-bullet flood: 504k visual events in 10 s became **106 voices/s**, at most 13 at once, peak ≤ 0.95, **0 allocations** in consume/update/mix | met |
| Determinism / rollback (regression) | golden checksums unchanged; 50k soak: 119 identical checkpoints | met |
| Rollback cost at 50k (known gap from M6) | soak p99 9.1-11.6 ms per update (both peers in one process) vs. 8.3 ms budget | **not met** (unchanged; see NETCODE.md) |

**llvmpipe memory note.** Under 250,000 bullets with stacked splits at the Insane preset, the headless game's RSS climbs about
0.28 MB/s while the Rust heap stays flat, so the growth is in C allocations below wgpu (the software Vulkan driver). The idle
windowed menu plateaus, so it isn't a per-frame resource leak of ours, but I couldn't pin it further without a real driver. It needs
the same RSS check on real hardware.

**Measuring on real hardware:** run `--stress 50000 --novsync` (and `250000`, and `--quality insane --particles 1000000`), read the
overlay's `gpu` line, or connect Tracy to a `--features tracy` build, which plots `gpu ms` next to the CPU zones.

### Verified here
- 7 front-end tests (navigation, slot assignment rules, pad join, settings edit/apply/save, text fields, disabled Steam rows,
  pause), settings round-trip/clamping/save, gamepad mapping (deadzones, trigger thresholds, aim memory, NaN axes), aim assist.
- Driving the **real windowed build** with synthetic key presses under Xvfb: main menu → quick match → `Esc` → pause → quit to
  menu → quit (settings saved on exit).
- **Two processes** on loopback through the new in-window lobby (`--host` / `--join`, bots): both played the same online match
  (same score, no desync).
- Audio: 9 mixer/bank unit tests and 2 integration tests (50k flood with a real sim; rollback replay is never played twice;
  stale events dropped); a 30 s headless duel mixed to WAV (280 voices, peak 0.83); every sound rendered and checked (no DC
  offset, no clicks, deterministic bank). The audio device path falls back cleanly with no device (this container).
- Tracy: a real capture with `tracy-capture` 0.15 of a 50k stress run, zones exported with `tracy-csvexport`.
- Everything in CI: `fmt`, `clippy -D warnings` (default and `steam`), `cargo test --workspace --release`, the Steam build and a
  `tracy` build.

### Not verified (needs hardware or accounts)
- **Hearing the audio.** There's no sound device here. Levels, clipping, voice counts and spectra were checked numerically and
  as WAV files, not by ear. Mix balance and how the sounds feel need a listen.
- **A real gamepad / Steam Deck.** There's no `/dev/input` or `/dev/uinput` in the container. gilrs initializes, and the mapping is
  unit-tested on a snapshot struct, but no physical pad was read, rumbled or hot-plugged.
- Steam lobby host/join from the menu (same code path as `--steam-host`, which also needs a Steam client).
- Every GPU target, and the llvmpipe-only RSS growth above.
- Colourblind palette: chosen from the Okabe-Ito set and checked for lightness separation; not simulated through CVD filters.

### Also fixed
- **Sim panic** found by the audio flood test: a stress-scene bullet (owner id past the roster) killing a *vulnerable* player indexed
  the career stats out of bounds. Only real players get kill credit now (regression test added). It was unreachable in the shipped
  game (stress players are invulnerable), and the golden checksums are unchanged, so `SIM_VERSION` stays.
- Visual-event ids use a 12-bit per-tick sequence, so in absurd floods (> 4,096 visual events in one tick) ids can repeat and the
  cosmetic dedupe drops some of them (in a 3-minute 250k chaos run: 1.3% of audio events, 12 VFX events). Those events would have been
  merged into the same voices anyway, so there is no audible or visible difference. Widening the id needs a sim-side change and was left
  alone.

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
golden cross-platform checksum test in CI. Joining through the Shift+Tab overlay was hardened: on Linux the window is X11 under Steam so
the overlay can draw, *Join Game* opens the lobby screen from anywhere (menus, local and sandbox matches), held keys are released when
the overlay opens, and the pause / lobby menus have **INVITE FRIENDS**. Details, the partner-site checklist and what still needs a real Steam account to verify:
[`STEAM.md`](STEAM.md).

## M6 report: rollback netcode

Full details: [`NETCODE.md`](NETCODE.md).

![netsim](docs/media/m6-netsim.jpg)
*`--net-sim 80,30,8`: a match against an in-process peer over a simulated 80 ms / 30 ms jitter / 8% loss link (overlay: rollbacks, resimulated ticks, packets, dedupe).*

### What's in
- **Snapshots:** `World::save` / `World::load`, allocation-free after warm-up; 0.25 ms to save 50,000 bullets.
- **Rollback session** (`ss_net`): input delay, prediction, batched rollback, stall at the prediction limit, redundant input resend (no
  retransmit logic), RTT and frame-advantage pacing, 2 to 8 players over plain UDP, up to 16 over the Steam relay (see NETCODE.md).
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

| Card pick (cards fanned out over the picker's huge face, which holds up the highlighted one) | Arena-law vote (markers per player, trailing player breaks ties) |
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
| **Spawn & round flow** | Render-side only (the sim is untouched, so goldens and rollback are unaffected): players **pop in** on round start and respawn (short delay, ease-out-back scale, white-hot glow cooling to their colour, a shockwave ring, a particle burst and a light). Each round opens with a **ROUND N / FIGHT!** banner; the winner banner punches in on a strip after a beat so the kill reads first. Phase changes (pick, vote, match over, back to the fight) play a slanted **colour wipe** in the picker's or winner's colour. Card hands are **dealt up one by one** with an overshoot, then flip; the taken card glides to centre. HP bars show a trailing **recent-damage chip** that holds, then drains. |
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
