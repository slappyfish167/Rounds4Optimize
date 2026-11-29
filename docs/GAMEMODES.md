# Game modes design

Status: **all eight rollout steps are implemented** (steps 4-8: King of the Hill, Hot Potato, Survival, Last Stand and mod-defined
modes, `SIM_VERSION` 6). See [Implementation status](#implementation-status) for what shipped and where it deviates from this design.
Decisions below come from the design interview; items marked **Open** still need an answer.

## Goals

* Add modes beyond "last player standing, first to 5": **Teams**, **King of the Hill**, **Hot Potato**, **Survival** (horde vs bots) and **Last Stand** (one boss vs the rest).
* Add **timed rounds / sudden death**, **draft variants** and **handicap rules** as settings usable by every mode.
* Custom games expose a large host-editable ruleset ("tons of settings").
* Raise the player cap from 4 to **16**.
* Mods can define modes as RON data (no WASM for modes yet).
* Every mode keeps the round + card draft + Arena Law loop. A mode only changes *how a round is won* and what objectives exist during a round.

## Today (what we build on)

* `RoundPhase` (`engine/sim/src/world.rs`): `Fighting -> Ending -> Picking -> Voting -> Fighting ... -> MatchOver`. `update_round` ends a round when `alive <= 1`; the winner gets `score += 1`; `score >= rounds_to_win` (const `ROUNDS_TO_WIN = 5`, copied into `World.rounds_to_win`) ends the match.
* Losers draft (`begin_drafts`/`start_pick`, 3 offers, 4 when trailing by 2, hardcoded). A law vote runs every 2nd round or at match point (`after_picks`).
* No team concept: `Player` has `score` and `alive` only. Friendly fire is implicit (everyone is an enemy).
* Arrays sized for 4 players: `VoteState.votes/cursors/prev_*` (`[_; 4]`), `SimConfig.players.clamp(1, 4)`, `Map.spawns` padded to 4 (`map.rs`), lobby accepts `2..=4`, `MAX_TARGETS = 8` (players + deployables, `projectile.rs`), `PickState.queue: u8` bitmask, `LocalSetup.slots: [SlotChoice; 4]`.
* Lobby (`engine/net/src/lobby.rs`): `Setup { seed, players, input_delay, map, initial_checksum }`, `SIM_VERSION = 2`.
* Front end (`game/src/frontend.rs`): `LocalSetup { slots, map, rounds }`, Online screen has host players/port.
* Mods: cards, maps, VFX, WASM scripts. Modes are not moddable (`MODDING.md`).

## Core design: one `Ruleset`, modes are presets

A single flat, `Copy`-friendly `Ruleset` struct lives in the sim (`engine/sim/src/ruleset.rs`). It replaces the loose `rounds_to_win` and hardcoded constants. A **mode** is a named preset: it fills in the ruleset defaults and enables a rule component (teams, zone, bomb, waves, boss). The host can edit any field after picking a mode (a "Custom" game is just a modified preset).

Ownership and sync:

* `World` holds `ruleset: Ruleset`. It is part of `save`/`load`, `checksum()` and the initial-state checksum.
* The lobby `Setup` carries the full ruleset (fixed-size, versioned encoding). The host's ruleset is authoritative; clients build their world from it. A mismatch in the initial checksum refuses the join as it does today.
* No sim code reads settings from anywhere else (menus, env vars, flags). `--cards0/1`, `--law` and `--stress` stay ignored in netplay.

### Ruleset fields (initial list)

Match structure
| field | default | notes |
|---|---|---|
| `mode` | `Classic` | `Classic, Teams, Hill, Potato, Survival, LastStand` (enum in sim; mod modes map to one of these plus overrides, see Mods) |
| `rounds_to_win` | 5 | replaces `ROUNDS_TO_WIN` |
| `round_time_secs` | 0 (off) | 0 = no timer |
| `timeout_rule` | `MostHp` | `MostHp, Draw, ForceRing` on timer expiry (sudden death) |
| `ending_ticks` | 240 | pause after a round |

Players / teams
| field | default | notes |
|---|---|---|
| `team_count` | 0 (free-for-all) | 2..=8 |
| `team_assign` | `Alternate` | `Alternate, Blocks, Host-assigned` per slot |
| `friendly_fire_bullets` | off | |
| `friendly_fire_explosions` | on | explosions and hazards hurt teammates |
| `respawn_secs` | 0 (off) | dead players respawn after N s while their team has someone alive (used by Hill) |
| `max_hp_pct`, `damage_pct`, `move_speed_pct`, `bullet_speed_pct`, `gravity_pct`, `reload_pct`, `cooldown_pct` | 100 | global tuning, stacked with laws and cards |
| `starting_cards` | 0 | cards each player starts with (random, seeded) |
| `starting_ability` | random/none | |

Draft
| field | default | notes |
|---|---|---|
| `draft_style` | `LosersPick` | `LosersPick` (today), `EveryonePicks`, `WinnerPicksFirst`, `SharedPool` (one offer set, picks removed as taken), `TeamPick` (losing team picks) |
| `offers` | 3 | 2..=4 (`MAX_OFFERS`) |
| `pick_time_secs` | 20 | replaces `PICK_TIMEOUT` |
| `rarity_bias_pct` | 100 | weight multiplier for rare+ |
| `card_cap` | 0 (no cap) | max cards held |
| `banned_cards` | empty | by card id; resolved to indices at world build |

Handicap
| field | default | notes |
|---|---|---|
| `underdog_gap` | 2 | rounds behind to trigger (replaces hardcoded 2); 0 = off |
| `underdog_extra_offers` | 1 | |
| `underdog_hp_pct` | 100 | extra HP for trailing players |
| `leader_hp_pct` | 100 | |

Laws
| field | default | notes |
|---|---|---|
| `law_mode` | `Vote` | `Vote` (today), `Random`, `Fixed(law)`, `Off` |
| `law_interval_rounds` | 2 | rounds between votes |
| `law_duration_rounds` | 2 | replaces hardcoded 2 |
| `allowed_laws` | all | bitmask of `Law::ALL` |

Mode components (each has its own struct inside `Ruleset`, ignored unless the mode uses it)
* `Hill`: `zone_radius`, `capture_secs_to_win`, `zone_move_secs`, `contested_rule`, `zone_positions` (from map), `decay_when_empty`.
* `Potato`: `fuse_secs`, `fuse_shrink_on_pass`, `pass_method` (`Hit`), `bombs` (count, scales with players), `carrier_speed_pct`, `carrier_damage_taken_pct`.
* `Survival`: `waves`, `bots_first_wave`, `bots_per_wave`, `wave_hp_scale_pct`, `wave_card_every`, `boss_every` (0 = none), `lives` (team respawns), `bot_difficulty`.
* `LastStand`: `boss_hp_pct`, `boss_damage_pct`, `boss_free_cards`, `boss_rotation` (`Rotate, Random, Host`), `boss_win` (`Survive` the round timer, or `KillTime`), `challengers_respawn_secs`.

Validation: `Ruleset::validate()` clamps/rejects bad values (used on lobby receipt, menu edit and mod load). The decoder is fuzz-tested like the existing one.

## Modes

All modes keep: draft after a round, law vote cadence from the ruleset, `rounds_to_win` for the match.

### Classic (existing)
FFA last player standing. Unchanged behaviour when the ruleset is at defaults; the golden test for it must not change except for the `SIM_VERSION` bump needed by the new state layout (see Tests).

### Teams
* Players are assigned `team: u8`. A team wins the round when all other teams have no living, non-respawning players. Score is per team (`Team.score`); the match ends at `rounds_to_win`.
* Drafting: `draft_style` decides; default is the losing team's members pick (each member gets a pick).
* Friendly fire per the ruleset flags. Needs a `team` check in every damage path (`Dmg::Bullet/Area/Direct/Unblockable/Hazard`) and homing/targeting code, and `Bounty on the Leader` must use the leading *team*.
* Bots can be on any team. HUD shows team colours and team score.
* Supports 2..8 teams, any size (uneven teams allowed).

### King of the Hill
* A zone (circle) is placed from the map's `zone_positions` (new optional map field; falls back to the map centre). It moves to the next position every `zone_move_secs`.
* Each tick a player/team that is alone in the zone gains capture time; contested zones don't score. First to `capture_secs_to_win` wins the round; last-alive still wins early.
* `respawn_secs` default 5 in this mode so the zone stays contested.
* Zone state (`pos index`, `progress per team/player`, `move timer`) is in `World`, snapshotted and checksummed.

### Hot Potato
* `bombs` bombs are given to random players at round start (default: 1 per 4 players). A carrier is marked; hitting another player with a bullet passes the bomb (with a short pass-immunity so it can't bounce back).
* The bomb is a fuse (reusing `Fuse`): after `fuse_secs` the carrier is eliminated with an explosion (AoE hurts nearby players, subject to friendly-fire rules); then a new bomb is assigned from the survivors.
* Last survivor (or team) wins the round. `fuse_shrink_on_pass` makes the timer shorter each pass so rounds can't stall.

### Survival (horde vs bots)
* All humans share one team; bots are the other team. The wave director (sim, seeded RNG) spawns bots at map spawn points in waves.
* A round = clear `waves` waves. The humans win the round if all waves are cleared; they lose it if every human is dead and `lives` is out. `score` counts rounds won by the humans vs by the horde; the match ends at `rounds_to_win` as usual.
* Between rounds the humans draft (like today). The bots also gain cards per round (`wave_card_every`), applied through the existing loadout system so they scale.
* Optional boss every `boss_every` waves: a bot with a stacked loadout and `boss_hp` multiplier.
* Bot counts in a wave depend on the number of humans so 1..16 humans work.

### Last Stand (one boss vs the rest)
* One player is the boss per round (`boss_rotation`: rotate through players, random, or host-chosen). Boss gets `boss_hp_pct`, `boss_damage_pct` and `boss_free_cards` at round start. Everyone else is the challenger team.
* Round win: challengers win by killing the boss; the boss wins if they survive until the round timer ends or kill everyone. `challengers_respawn_secs` (default 0) lets the host soften it.
* Implemented as a Teams variant (two teams, team 0 = boss alone) plus the handicap fields, so it needs no extra damage code.
* All values are editable in the custom settings (host requirement).

## Cross-mode features

* **Timed rounds / sudden death**: `round_time_secs` and `timeout_rule`. The timer is part of `round_ticks` logic in `update_round`. `ForceRing` turns on the Closing Ring immediately even if it isn't the active law (ring state derives from the ruleset, not only from `law`).
* **Draft variants**: `begin_drafts` is parameterised by `draft_style`. `PickState.queue` becomes a wider bitmask (`u16`). Shared-pool drafts need one offer set with taken-slot tracking.
* **Handicap**: `start_pick` reads `underdog_*` from the ruleset; HP/leader multipliers are added to `LawMods`-like stat stacking in `recompile`.

## Player cap 16

* Online: **plain-UDP mesh stays capped at 8** (NAT limits make a 16-peer mesh unreliable). **Steam relay lobbies allow 16**. Local and bot matches allow 16 (human local slots are limited by input devices; the rest are bots). No change to the netcode topology in this work (a host-relayed star is future work, see Open questions).
* Sim changes: `SimConfig.players` clamp to 16; introduce `pub const MAX_PLAYERS: usize = 16` and replace every `4` / `[_; 4]` / `u8` bitmask that means "players" (`VoteState`, `PickState.queue`, `LocalSetup.slots`, `Setup.players` validation `2..=4`, `Map` spawn padding, `MAX_TARGETS = 8`, per-player `archetypes` offset `3 + i`, `Career`/`disabled` vectors, bot input arrays, HUD layouts, input device mapping).
* Maps: `spawns` needs 16 entries for full-size matches. Short maps reuse spawn points with a deterministic offset; mod maps declare up to 16 spawns and `team_spawns` optional per team. Validation warns when a map has fewer spawns than the lobby has players.
* Performance: rollback `save`/`load` and snapshot size must be re-measured with 16 players and 16 loadouts; the soak and snapshot-cost examples get a 16-player variant. The `max_projectiles` budget and the spatial hash stay as is; `MAX_TARGETS` becomes `MAX_PLAYERS + MAX_DEPLOYABLES`.
* Netcode: packet size grows (inputs for 16 players, 8 bytes each); the "every unacked input, at most 64" packing must still fit a datagram. Re-check `max_prediction` stalls with 16 peers.
* Voting/picking with many players: law votes stay simultaneous. Picks are sequential by default, which is slow with 8+ losers: with more than 4 pickers the default `draft_style` for large lobbies is simultaneous picking (each picker has their own offer set, resolved in index order). **Open**: confirm that default.
* **Done (rollout step 2, branch `player-cap-16`):** `ss_sim::MAX_PLAYERS = 16`, Foundry has 16 spawns, short maps spread reused spawns, UDP 8 / Steam 16 lobby caps, mod ABI 2 (16-player world view, ABI 1 still served), 16-colour palettes, scrolling 16-slot local setup. 2-4 player matches are bit-identical to before (4-player golden recorded on the old build). Measurements are in NETCODE.md ("16 players"). Measured: with the sequential draft a 16-bot match spends about 2/3 of its time in pick screens (15 losers pick one after another), which supports the simultaneous-picks default above. The draft change itself belongs to the `Ruleset` / draft-style work.

## Mods

* New `modes/*.ron` in a mod: a `ModeDef { id, name, base: Classic|Teams|Hill|Potato|Survival|LastStand, ruleset overrides, allowed_maps, hud_hint }`. A mod mode cannot add new rule components; it selects a built-in one and sets any ruleset fields (including `banned_cards`, laws, draft style, mod cards as `starting_cards`).
* Loaded and validated like cards and maps (a broken mode file is skipped with an error). Appears in the mode picker next to the built-ins.
* The mod-set hash and the initial-state checksum already cover mod data that affects the sim; the mode def must be included so a different mode def is refused at join.
* Update `MODDING.md` (new `modes/` section, remove "game modes" from the not-moddable list). WASM-scripted rules are explicitly out of scope; a future `Script` hook for win conditions is the extension point.

## Sim changes needed (summary)

1. `Ruleset` + `validate()` + encode/decode; `World.ruleset`; snapshot/checksum coverage.
2. `MAX_PLAYERS = 16` refactor.
3. `Player.team`, team-aware damage and targeting, team scores in `World`.
4. Round-end logic in `update_round` becomes mode-dispatched: `round_winner(&self) -> Option<Winner>` with `Winner::{Player, Team}`; timer and timeout rules.
5. Draft styles in `begin_drafts`/`start_pick`/`step_pick`, handicap fields.
6. Zone entity (`Hill`), bomb state (`Potato`), wave director and bot spawning (`Survival`), boss setup (`Last Stand`).
7. Law scheduling from the ruleset.
8. Respawn timers.
9. All new state is deterministic (seeded `rng` only), allocation-free after warm-up (preallocate arrays at `MAX_PLAYERS`/`MAX_*` sizes), and included in `save`/`load`/`checksum`.

When sim behaviour changes: update `engine/sim/tests/golden.rs` and bump `SIM_VERSION` in `engine/net/src/lobby.rs` (currently 5). Each milestone that changes sim behaviour bumps it once.

## Menu / front end changes

* **Local setup**: add a Mode selector (cycles built-in + mod modes) and a "Settings" screen reachable from Local and Host. `LocalSetup` carries a `Ruleset`. Slots grow to 16 (scrolling list); each slot gets a team column when teams are on.
* **Custom settings screen**: grouped pages (Match, Players & Teams, Draft, Handicap, Laws, plus the active mode's page). Each row is a stepper/toggle/list item with the preset default shown and a "reset to preset" action. Keyboard, pad and mouse navigation like the existing screens.
* **Online lobby**: host chooses mode + settings before hosting; the lobby screen lists players with their team and shows a settings summary; clients see the host's settings read-only. Refusal reason text for `SIM_VERSION` or ruleset mismatch is readable.
* **Saved presets**: the host can save/load a named ruleset (settings file next to the other settings; RON).
* **HUD**: team colours and team score, round timer, hill zone ring + capture bars, bomb carrier marker + fuse timer, wave counter and bots remaining, boss health bar. All HUD reads the sim and never feeds back.
* **In-game**: mode name and a short rules blurb on the round-start banner.

## Balance notes

* Teams: shared drafts can snowball one team; default `underdog_*` stays on and `TeamPick` gives the losing team picks. Friendly-fire explosions default on to stop splash-spam.
* Hill: default zone capture time and respawn delay must keep rounds around 60-90 s; contested-zone stalemates are broken by the zone moving and the optional round timer.
* Hot Potato: fuse shrink on pass prevents infinite passing; pass-immunity avoids ping-pong; blocking/parry rules: a parried bullet does not pass the bomb (**Open**: confirm).
* Survival: bots scale with human count and wave; cards on bots follow `wave_card_every`. With 16 humans the bot cap is bounded by `MAX_TARGETS`/performance budgets (**needs measurement**).
* Last Stand: boss HP/damage defaults must be tuned with playtests per challenger count (scale with number of challengers by default).

## Tests

* Existing: `cargo test --release -p ss_sim` (determinism, rollback, zero-alloc, golden) must stay green for Classic at default ruleset.
* New per mode: a deterministic scripted match (bots) that runs to `MatchOver`, checked by rollback tests (save/load/re-simulate, wrong-input re-simulation), a golden checksum, and a zero-alloc save/load check with the mode's state populated.
* `Ruleset`: encode/decode round-trip, `validate()` clamps, fuzz decoding (random bytes never panic), checksum changes when any field changes.
* 16 players: rollback test and snapshot cost with 16 players; lobby accepts `2..=16` only where allowed (UDP 8, Steam 16); `ss_net` simulated-network test with 8 peers.
* Teams: friendly-fire matrix test (bullets, explosions, hazards); team win conditions.
* Mods: a sample `modes/*.ron` in `mods/examples`, load-time validation errors, mod-set hash covers it.
* Front end: settings screen unit tests like the existing `frontend.rs` tests (navigation, value ranges, reset to preset).

## Rollout order

1. **Ruleset foundation** (done): `Ruleset` struct, replace `ROUNDS_TO_WIN`/hardcoded draft and law constants, lobby sync, checksum, `SIM_VERSION` bump. Classic behaviour unchanged. Custom settings screen with the Classic fields (rounds, timer, draft, laws, handicap, tuning).
2. **Player cap** (done): `MAX_PLAYERS = 16` refactor, maps with 16 spawns, Steam 16 / UDP 8 lobby limits, perf measurements.
3. **Teams + timed rounds / sudden death** (done; Last Stand builds on teams).
4. **King of the Hill** (zone, respawn timers) (done).
5. **Hot Potato** (done).
6. **Survival** (wave director, bot scaling) (done).
7. **Last Stand** (boss rotation on top of Teams) (done).
8. **Mod-defined modes** (`modes/*.ron`, docs, example mod) (done, and beyond this plan: WASM directors).

Each step ships with its tests, docs (`README.md`, `NETCODE.md`, `MODDING.md`) and the golden/`SIM_VERSION` updates.

## Open questions

* Default draft style for lobbies with more than 4 losing players (simultaneous picks proposed above).
* Whether a parried or blocked bullet passes the Hot Potato bomb.
* A host-relayed (star) topology to raise the plain-UDP online cap above 8 (future milestone; not in this design).
* Exact map spawn layouts for 16 players on the built-in maps.
* Whether `Ruleset` presets are shareable between players (export/import string) in a later version.

## Implementation status

Steps 1, 2 and 3 are done. Steps 1 and 3 shipped together on `gamemode-ruleset` (`SIM_VERSION` 2 to 3), step 2 on
`player-cap-16`, and card categories (`docs/CARDS.md`) on `cards-categories`; all three were merged into `gamemode-design`
(`SIM_VERSION` 5). The ruleset's `banned_cards` is the card branch's `CardFilter`, carried next to the ruleset in `SimConfig`
and the lobby `Setup` rather than inside `Ruleset` (it holds a variable-length id list; the ruleset encoding is fixed-size).

**Where it lives**

| Piece | File |
|---|---|
| `Ruleset`, presets, `validate()`, `limits`, encode/decode (96 bytes, `RULESET_VERSION` 1), fuzz test | `engine/sim/src/ruleset.rs` |
| `World.ruleset`, `team_scores`, `round_winner()`, `Winner`, timer, sudden death, respawns, draft styles, law modes, team-aware damage and targeting | `engine/sim/src/world.rs` |
| `Target.team`, per-owner enemy (homing) and hittable (friendly fire) lists, fields per team | `engine/sim/src/projectile.rs` |
| `Player.team`, `Player.respawn_timer` | `engine/sim/src/player.rs` |
| Lobby `Setup.ruleset` (UDP Welcome; Steam key `rules`) | `engine/net/src/lobby.rs`, `engine/platform/src/lobby_flow.rs` |
| Mode selector, rules pages, presets (`rulesets.ron`), lobby summary | `game/src/frontend.rs`, `game/src/settings.rs`, `game/src/app.rs` |
| HUD (team markers/scores, clock, sudden death, banner) | `game/src/hud.rs` |
| Tests | `engine/sim/tests/modes.rs`, `golden.rs` (`golden_teams_checksum`), `zero_alloc.rs`, `ruleset.rs` and `frontend.rs` unit tests |

**Decisions and deviations** (where this doc left room or the code differs)

* `Mode` has all six variants and the encoding carries every component, but only Classic and Teams are simulated:
  `validate()` turns an unimplemented mode into Classic and the menus only offer implemented modes. The Hill / Potato /
  Survival / Last Stand sub-structs are encoded, validated and checksummed stubs.
* Free-for-all players have `team = index`, so "teammate" checks need no special case. Ids past the roster (stress
  emitters) are a team of their own.
* `team_scores` holds the team score, and every member's `Player.score` mirrors it (a team win scores for each member). That
  keeps the per-player rules (underdog offers, vote tie-break, Equalizer, HUD in FFA) working unchanged with teams.
* Friendly fire: `friendly_fire_bullets` covers bullets, zaps and lasers (and the slow / burn / freeze statuses those hits
  apply); `friendly_fire_explosions` covers explosions, burn damage and teammates' deployables. The Closing Ring hurts
  everyone. Team kills never give kill credit. Homing never targets teammates, even with friendly fire on.
* Draft styles in Teams: `LosersPick` = everyone not on the winning team; `TeamPick` = the trailing team(s) by score (when all
  scores are equal, the round's losers). The Teams preset uses `TeamPick`. `SharedPool` deals
  `min(MAX_OFFERS, offers + pickers - 1)` cards, removes taken ones, filters by each picker's eligibility and deals a fresh set
  when nothing eligible is left. Players at `card_cap` skip the draft.
* `PickState.queue` stays a `u8` bitmask (the player-cap work widens it); the draft code itself uses `u32` masks.
* `banned_cards` is not in `Ruleset`: it plugs into the card session's `CardFilter` at `World::roll_offers`
  (`// TODO(card_filter)`).
* Handicap: a player is an underdog when trailing the leader by `underdog_gap` rounds (0 turns the extra offers *and*
  `underdog_hp_pct` off). `leader_hp_pct` applies to the single leading team. `rarity_bias_pct` scales `Rare` (the only rarity
  above uncommon). All percentages are skipped at 100 so the defaults are bit-identical to the old constants.
* `reload_pct` and `cooldown_pct` scale reload time and cooldown length (lower = faster). `starting_ability` is
  `None | Random` (a random base-ability card), dealt before `starting_cards`, from the seeded RNG, at every match start.
* Laws: `Random` draws an allowed law on the vote schedule without a vote. `Fixed(law)` is active from round 1 (Volatile Map
  props spawn in round 1) and never voted on. Votes show fewer than 3 options when fewer laws are allowed.
* Respawns only happen with teams (there is nobody to "keep the team alive" in free-for-all); Hill will extend this. A
  respawned player gets 1 s of bullet immunity (`RESPAWN_PROTECTION`).
* `MostHp` compares the total HP of each side's living players (absolute HP, so a bigger team has an edge); equal totals are
  a draw. `ForceRing` shows the ring at full radius when the timer expires and shrinks it over the usual 30 s; if the Closing
  Ring law is also active, the smaller ring applies.
* `RoundPhase::Ending` / `MatchOver` carry a `Winner` (`Player`, `Team`, `Draw`) instead of a player index.
* Player bodies and bullets keep their owner colours (the readability rule); teams show as a team-coloured marker over each
  player, team-coloured tags, scores and banners. Team colours are the owner palette for teams 1-4 (so the colourblind palette
  applies) plus four more hues.
* Menus: Backspace (or pad X) on a rules row resets it to the mode preset; "reset page" and "reset all" too. Saved presets: up
  to 12, `rulesets.ron` next to `settings.ron`, validated on load. Tuned rules (global % or starting cards) turn
  achievement tracking off.
* Command line: `--mode`, `--teams`, `--rounds`, `--round-time`, `--timeout`, `--ff`, `--respawn` set the (host's) rules.
* Not done here: lobby player-count limits, per-slot team column on the Local screen (team per player is on the Players &
  Teams page with "chosen per player"), mod-defined modes.

### Steps 4-8: the four modes and mod modes (`SIM_VERSION` 6)

**Where it lives**

| Piece | File |
|---|---|
| `ModeState` (all runtime mode state, `Copy`), the four components, the mod-mode director, mode commands | `engine/sim/src/world/modes.rs` |
| Hooks: tick, damage taken, bullet hits, deaths, respawns, round start / end, winners, drafts, votes, snapshots, checksum | `engine/sim/src/world.rs` |
| Presets, `teams_optional` / `fixed_sides`, `mod_mode` (3 spare encoding bytes), `RuleOverrides` | `engine/sim/src/ruleset.rs` |
| Objective spots (`Map::zones`, derived or declared) | `engine/sim/src/map.rs`, `engine/mods/src/lib.rs` |
| Bots playing objectives | `engine/sim/src/bot.rs` |
| `modes/*.ron` loading and validation (`ModMode`) | `engine/mods/src/lib.rs` |
| Mod ABI 3 (`ModeView`, mode events and ops, `ARENA`) | `mod_api/src/lib.rs`, `engine/script/src/lib.rs` |
| Menus (mode list incl. mod modes, MODE SETTINGS page), HUD, `--mode` | `game/src/frontend.rs`, `game/src/hud.rs`, `game/src/main.rs` |
| Zone and bomb visuals | `engine/render/src/ui.rs`, `engine/render/src/shaders/extras.wgsl` |
| Tests | `engine/sim/tests/game_modes.rs`, `golden.rs` (`golden_mode_checksums`), `engine/script/tests/gold_rush.rs`, unit tests |
| Example mod mode | `mods/examples/gold_rush/` |

**Decisions and deviations**

* Classic and Teams stay bit-identical: mode state is only checksummed when a mode beyond them is active, the mode multipliers are
  skipped at 100%, and the component defaults that every ruleset encodes are unchanged (tuned values live in the presets).
* **Hill**: zones come from the map (`zones` in a map file, else the centre top of every platform at least 3 m wide, most central first).
  Hold time is per *side* (player in free-for-all, team with teams). Respawns don't need a living teammate, and respawning players keep
  their side in the round, so last-standing rarely ends a Hill round; the timer gives it to the most hold time (a tie falls back to the
  timeout rule). `decay_when_empty` drains every side at half speed. Preset: first to 3, 2-minute timer, 3 s respawn.
* **Hot Potato**: a pass *resets* the fuse to a shorter length (`fuse_shrink_on_pass_pct`, 3 s minimum) rather than shortening a running
  one. Parried and held-block bullets never reach the hit path, so they don't pass the bomb (open question answered: no). Bombs dealt =
  `ceil(players / 4)` or `bombs`, always fewer than the players alive. A carrier killed by other means drops the bomb; a fresh one is dealt.
  Preset: bullets at 35% damage, so the bomb decides most rounds.
* **Survival**: the horde occupies `players[humans..]` (`World::humans`), at most 12 slots; Survival lobbies are capped at 12 in the menus
  (with 16 humans there would be no horde). Horde bots run `Bot` inside the sim; their state is in the snapshot. Wave size = first wave +
  per-wave growth + one per two humans; horde HP starts at 50% and compounds; `bot_difficulty` sets horde damage (50/75/100/130%). Lives
  are shared; clearing a wave heals survivors and revives fallen humans. Holding out until the timer counts as a human win. Humans only
  draft and vote. Preset: everyone picks, 4 lives, a card for the horde every 2nd wave, a boss every 5th.
* **Last Stand**: `boss_rotation` 2 means player 1 is always the boss. Boss HP is `boss_hp_pct` at 3 challengers and scales linearly
  with their number (never below 100%); the damage bonus scales the same way. Lent cards are taken back before scores and drafts. Sides
  change every round, so Last Stand scores and ends the match per player (several challengers reaching the target together win as the
  challenger side). Team markers are hidden; the boss wears a crown.
* **Mod modes** go beyond the original plan (data-only presets): a mode can attach a WASM **director** with round-start / tick / kill /
  timeout hooks and arena commands (`SET_VAR`, `ADD_POINTS`, `END_ROUND`, `SET_ZONE`, `RESPAWN`, `GIVE_CARD`, `MARK`). Scripts stay
  stateless; everything that lasts is in `ModeState`. The ruleset carries a 24-bit key of the mode's id in its 3 spare bytes (no layout
  change for rulesets without a mod mode); the mode's file is in the mod-set hash, so lobbies only pair peers with the same definition.
  A ruleset naming a mod mode the build doesn't have plays its base mode.

