# Cards: classes, the draft filter, and the card batches

Status: classes and 150 class cards are implemented (`SIM_VERSION` 7). Categories (below) came first (sim version 3) and are now
display tags; the draft filter and the card-pool menu work on classes. The full class card list is generated into
[CLASSES.md](CLASSES.md).

## Classes

Inspired by ROUNDS class mods. A **class** is a family of 15 cards around one fantasy. Its **entry card** (Common) is offered to everyone;
picking it puts you in the class. The other class cards are only offered to members, and higher tiers need more of the class first:

| tier | needs | per class | rarity | notes |
|---|---|---|---|---|
| Entry | nothing | 1 | Common | joining the class is itself a small, on-theme upgrade |
| 1 | the entry | 8 | 5 Common, 3 Uncommon | the class's toolbox |
| 2 | 3 class cards | 4 | 2 Uncommon, 2 Rare | build-defining payoffs |
| Capstone | 5 class cards | 2 | Rare, **unique** | one copy ever; changes how you play |

Rules:

* **At most 2 classes per player** (`MAX_CLASSES`). Once you're in two, other entry cards stop showing up.
* Class cards past the entry get **double draft weight** for members (`CLASS_OFFER_WEIGHT`), so a class build actually materialises.
  Universal (classless) cards stay in every draft.
* Gating is `CardPool::eligible(card, ability, held)`: the ability-slot rules as before, plus the class rules and `unique`. Bots, the shared
  pool, starting cards, Survival horde cards and Last Stand boss cards all draft through it.
* Class cards are ordinary cards: they stack like any other, run through the same budgets, and are rollback-safe.
* Card faces show the class and tier in the class colour ("PYROMANCER ENTRY", "MEDIC T2", "DUELIST CAPSTONE"), along the bottom edge; the corner triangles show rarity (grey, blue, pink); the pick screen lists the
  picker's classes with how many cards they hold of each.

| class | colour | fantasy | key tools |
|---|---|---|---|
| Gunslinger | gold | fire rate, reloads, precision | reload triggers, charge shots, ammo |
| Juggernaut | steel | huge HP, heavy hits, punishes attackers | damage cap, `Hurt` retaliation (rings, blasts, zaps) |
| Medic | mint | heals, lifesteal, staying power | `Heal` on hit / kill / hurt / reload / jump / parry |
| Pyromancer | orange | burns and blasts | `Burn`, explosions on hit / bounce / kill / expire |
| Cryomancer | ice | slows, freezes, control fields | `Slow`, `Freeze`, slow fields on bounce / jump / guard |
| Trickshot | cyan | bounces and impossible angles | bounces, bounce splits, charge on bounce |
| Demolitionist | red | fuses, mines, big explosions | `Fuse` on jump / hit / reload / guard, expire blasts |
| Duelist | violet | parries and reflects | parry window, `Laser` / charge / haste on parry |
| Stormcaller | lavender | chain zaps and bolts | `Zap` on hit / bounce / reload / jump / hurt, bolts |
| Phantom | pale blue | speed, jumps, hit-and-run | `Haste`, air jumps, jump triggers |

### New primitives for classes

* **Triggers** `Hurt` (holder took damage; burn and ring ticks excluded; the event's target is the attacker, so `Slow`/`Burn`/`Freeze` hit
  back, `value` = damage taken), `Reload` (magazine refilled) and `Jump` (ground, air or wall jump). Each is only queued for players
  holding a card that listens to it, so other players' event queues are unchanged.
* **`Haste { amount, seconds }`**: +`amount` run speed (capped at +150%, 10 s). The strongest active haste applies; refreshing extends it.
  A player field, snapshotted and checksummed.

### Balance

Tuned with `cargo run --release -p ss_sim --example classes -- [rounds] [seed]`: every pair of classes, each bot holding its class's full
15-card build (no drafts, no laws), both spawn sides. Final pass (seed 11, 10 rounds per side per pair): Duelist 66%, Demolitionist 65%,
Juggernaut 63%, Stormcaller 63%, Trickshot 58%, Medic 47%, Gunslinger 46%, Phantom 34%, Cryomancer 33%, Pyromancer 26%.

* Bots undersell some classes: they don't kite (Phantom), don't exploit slows (Cryomancer), and hold blocks a lot, which absorbs burn
  ticks (Pyromancer). People will move these numbers; play-testing should decide the next pass.
* The first version had Trickshot at 86%: five cards split bullets on every bounce, which multiplied when stacked (and cost up to 71 ms
  ticks). Three of them were redesigned (Kaleidoscope splits on hit, Rebound Surge charges the next shot, Prism bursts on expire); the
  two left (Wall Splitter, Impossible Shot) keep the fantasy.
* Full 15-card builds in long stalemates can still reach 50-60k live bullets (Trickshot or Demolitionist against Medic), with occasional
  30-60 ms ticks on this 4-core VM. That's the engine's existing high-count regime (degradation budgets apply), not a cascade; it's
  rare in real drafts, where a player holds a handful of class cards.

## Categories

Every card has one **primary category** and up to three optional secondary **tags**. The set is fixed (an enum in the sim, `ss_sim::cards::Category`). Its declaration order is the bit order of the filter bitmask, so new categories may only be appended.

| category | meaning | core cards |
|---|---|---|
| `Offense` | raw damage, fire rate, kill pressure | 10 |
| `Defense` | HP, block, parry, sustain | 13 |
| `Mobility` | run speed, jumps, repositioning | 6 |
| `Projectile` | how bullets fly: bounces, homing, splits, gravity, range | 8 |
| `Utility` | ammo, reloads, status effects, control, economy | 8 |
| `Chaos` | wild, swingy, board-flooding effects | 6 |
| `Ability` | base abilities and ability modifiers (the Ability Slot) | 16 |

Rules:

* `category` is a card field in RON (`category: Chaos`). **Every core card declares it** (a unit test enforces this). Base abilities and ability modifiers must be `Ability`, and nothing else may be.
* **Default (decided here):** the field is optional for mod cards, so mods written for API 1.0 keep loading. A missing category defaults deterministically from the card kind: `BaseAbility`/`AbilityModifier` become `Ability`, everything else becomes `Utility`. An unknown name is a load error (the mod is disabled and the error shows in the overlay), and so is a tag that repeats the primary category, a duplicate tag or more than three tags. Mod API bumped to 1.2.0 when merged with the 16-player cap, which had taken 1.1.0 (additive).
* **Tags are display only.** The draft filter looks at the primary category only, so "Chaos off" never removes a card whose primary category is something else. This keeps the toggles predictable: every card sits under exactly one header in the menu.

Assignment notes for the existing pool: parry cards are `Defense` (their payoff is often offensive, so they carry `Offense`/`Utility` tags). `Equalizer` and `Frostbite` are `Utility` (control). `Fireworks` and `Chain Letter` are `Chaos`.

## Draft filter (`CardFilter`)

**Since `SIM_VERSION` 7 the filter works on groups, not categories:** `ss_sim::CardFilter { disabled_groups: u16, disabled_cards }`,
one bit per class (bits 0-9, the `CardClass` order) plus bit 15 for the universal (classless) cards (`CardGroup`). The menu shows
`== UNIVERSAL ==` then one `== CLASS: NAME ==` toggle per class, each followed by its cards (`[RARITY ENTRY]`, `[RARITY T2]`, ...). The wire
format is unchanged (a `u16` mask plus card hashes). The text below describes the original category version; everything except the
bit meaning still applies.

`ss_sim::CardFilter { disabled_categories: u16, disabled_cards: Vec<String> }` lives in `engine/sim/src/card_filter.rs`. It is self-contained so the game-mode `Ruleset` can embed it later as its `banned_cards` (plus a category mask).

* Passed in through `SimConfig.card_filter`. `World::new` resolves it once to per-index flags on the `CardPool` (`CardPool::set_filter`). `CardPool::eligible` returns false for filtered cards, so `start_pick` never offers one. `CardPool::extend` and `World::replace_cards` (mod hot reload) resolve it again against the new indices.
* Unknown ids are ignored, the same way on every peer (all peers load the same pool, which the mod-set hash proves).
* **Checksum:** `World::checksum` hashes `CardPool::filter_digest()` (category bits plus the resolved disabled indices). That makes the filter part of the initial-state check, so a client with a different filter is refused at join. The filter can't change mid-match, so it is **not** in rollback snapshots.
* **Empty pool:** if the filter leaves no cards on, `begin_drafts` skips the pick phase and goes straight to the law vote or the next round. If cards remain but none is eligible for a picker (for example only ability modifiers are on and the picker has no ability), that picker is skipped without an offer (existing `start_pick` behaviour).
* Debug `--cards0/1` and `give_card` ignore the filter on purpose (tests and debugging).
* **Wire format:** card ids travel as FNV-1a hashes (`name_hash`) to keep the UDP `Welcome` inside one 2 KB datagram: `u16 categories, u16 n, n × u32`. A received entry is stored as `"#xxxxxxxx"` and matches the card whose id hashes to it. A filter keeps at most `MAX_FILTER_CARDS = 384` ids (sorted, first ones kept). Steam lobbies carry the same data as text in the `cards` key (`CardFilter::to_text` / `from_text`).

### Menu

`CARD PACKS` on the MATCH SETTINGS page (local matches and games you host) opens the card-packs screen: one ON/OFF row per pack (the base game, then each loaded mod that adds cards; a mod's cards are the ones whose id starts with `modid:`). Switching a pack off puts its cards on the per-card list, so packs travel to clients with no wire change. `CLASSES AND SINGLE CARDS` below it opens the card-pool screen:

* `ENABLE ALL` clears the filter. **`RESET` (decided here) undoes the changes made since the screen was opened.** There is no saved default, since the default is "everything on".
* One `== CATEGORY (n) ==` toggle row per category, each followed by its cards (`NAME [RARITY]`, ON/OFF). Cards in a disabled category are greyed out and show `CATEGORY OFF`, and keyboard/pad navigation skips them.
* Long screens scroll: the view follows the cursor, with "MORE ABOVE/BELOW" markers. Short screens keep the old shrink-to-fit behaviour.
* The filter isn't saved between sessions (**default**; the game-mode presets will cover saving). Quick Match, the attract demo and the Steam practice match always use the full pool.

## New primitive: `Recoil { speed }`

Pushes the holder along `-aim` by `speed` m/s (added to velocity). The result is capped at `MAX_RECOIL_SPEED = 32` m/s, unless the holder was already moving faster, in which case recoil can't add to that speed. Frozen or dead holders are not pushed. It only touches the holder's own velocity, which is snapshotted state, so it is deterministic and rollback-safe, and it costs no allocation. Mobility had only one card and no "on X, move" primitive. Recoil gives mobility cards a trigger-driven move without a new status timer.

Considered and **not** added (would need a bigger primitive): a temporary self speed buff ("Haste", needs a new player status field), piercing bullets (projectile/collision change), and on-jump/on-land triggers (new event kinds).

## Card batch 2 (17 cards)

Rarity budget follows the existing pool: Common = one clear upside with a modest cost, Uncommon = a build-defining effect or two upsides with a real cost, Rare = an effect that changes how rounds play. The pool had thin Mobility (1), Chaos (2) and Utility (4) categories, so most new cards fill those.

### Mobility

**Featherweight** (`core:featherweight`), Mobility, Common
`+15% move speed, +10% jump, −10% Max HP`. Intent: a cheap, plain mobility pick like Spring Heels, paid for with HP. Counter: burst damage (Heavy Payload, Pop Rocks) punishes the lower HP.

**Cloud Hopper** (`core:cloud_hopper`), Mobility, Uncommon
`+2 air jumps, −5% jump`. Intent: air control for dodging and vertical play. Uncommon because two air jumps stack quickly with Spring Heels. Counter: homing (Seeker Swarm), Static Leash zaps, splash (Mortar Mood).

**Recoil Jets** (`core:recoil_jets`), Mobility (tag Chaos), Uncommon
`On fire: recoil 9 m/s; −10% fire rate`. Intent: aim down and fire to hover or rocket-jump, and kite by firing at the enemy. The upside grows with fire rate, but the speed cap bounds it. Counter: being pushed backwards while shooting forwards makes chasing hard, so play aggressive. It is also unreliable near walls.

**Sidestep** (`core:sidestep`), Mobility (tag Defense), Common
`On guard: recoil 13 m/s`. Intent: starting a block hops you back, away from your aim, so you can defend and reposition in one move. Counter: block-baiting, and explosions that reach past the hop.

**Run and Gun** (`core:run_and_gun`), Mobility (tag Utility), Common
`+25% move speed, +8° spread, −15% reload time`. Intent: a pick for players who keep moving, at the cost of accuracy. Counter: range builds (Laser Line, Marksman) win at a distance.

### Chaos

**Loose Cannon** (`core:loose_cannon`), Chaos (tag Projectile), Uncommon
`+2 bullets, +70° spread, +2 bounces, −40% damage, +50% knockback`. Intent: a messy wall of bouncing shots. Hard to aim, it gets value from the room. Counter: Thick Skin and block, because each pellet is weak.

**Minelayer** (`core:minelayer`), Chaos (tag Offense), Uncommon
`On fire: 1.2 s fuse at the muzzle (1.8 m, 14 dmg); −15% fire rate`. Intent: area denial. Every shot drops a mine where you stood. Fuses share the global 64-fuse cap. Counter: stay out of the holder's path. Nullify Pulse and Shockwave Clear erase mines, and blocks and parries stop explosions.

**Up Is Down** (`core:up_is_down`), Chaos (tag Projectile), Common
`+(−0.7) bullet gravity (bullets fall up), +1 bounce, +15% damage`. Intent: shots arc upwards, so you can hit players on higher platforms from below. It combines oddly with Mortar Mood (up-mortars) and is cancelled by Laser Line. Counter: get above the holder's arc, or below them.

**Event Horizon** (`core:event_horizon`), Chaos (tag Projectile), Rare
`On fizzle: 1.2 s gravity well (2.8 m, strength 35); −20% range`. Intent: dead bullets leave small attractors that bend *every* bullet nearby, yours and theirs. Swingy, so it is Rare. Fields share the 32-field cap. Counter: the wells also pull your own bullets in, so the opponent can use them too. Nullify Pulse erases wells.

### Utility

**Scavenger** (`core:scavenger`), Utility (tag Defense), Uncommon
`On kill: heal 20% Max HP, refill magazine, reset block`. Intent: rewards closing out fights in 3–4 player games. Counter: in 1v1 a kill ends the round, so it does less there. That is acceptable for an Uncommon.

**Tar Rounds** (`core:tar_rounds`), Utility, Common
`On hit: slow 25% 1 s. On bounce: slow zone 1.6 m for 1.5 s; −10% bullet speed`. Intent: a weaker Frostbite with board control from ricochets. Counter: mobility cards, and Phase Dash.

**Tactical Reload** (`core:tactical_reload`), Utility (tag Defense), Common
`On block: +2 bullets in the magazine; −10% reload time`. Intent: rewards blocking with faster return fire, so blocking has an offensive payoff. Counter: don't feed it blocks. Use unblockable lasers (Phantom Counter) and burn.

**Smoke Screen** (`core:smoke_screen`), Utility (tag Defense), Uncommon
`On guard: bullet-slow field 2.6 m for 1.2 s`. Intent: guard creates a bubble that bullets crawl through, so the holder can step out of a spray. It is like Afterimage, but triggered by guard instead of an ability. Counter: slowed bullets still land if you wait. Explosions and lasers ignore the field.

### Offense

**Marksman** (`core:marksman`), Offense (tag Projectile), Uncommon
`+60% damage, −30% fire rate, +40% bullet speed, −50% spread`. Intent: rewards precise aim. It is the opposite of Scatterbrain and Hair Trigger. Counter: block and parry (each shot is worth more to stop), and mobility.

**Double Tap** (`core:double_tap`), Offense, Common
`+1 bullet, +4° spread, −30% damage`. Intent: a small DPS gain (2 × 0.7 = 1.4×) for a Common, and more on-hit triggers per shot. Counter: Thick Skin, block.

**Point Blank** (`core:point_blank`), Offense, Common
`+45% damage, −55% range, +60% knockback`. Intent: a close-range build. It pairs with mobility cards. Counter: keep your distance. Range builds win at a distance.

**Executioner** (`core:executioner`), Offense, Rare
`On kill: next shot +80% damage and +30% size, refill magazine`. Intent: snowballs in free-for-all matches with three or more players. The charge is capped by the existing `ChargeShot` limits (×5 damage, ×2 size). Counter: Equalizer (Rare) disables the leader's strongest card. In 1v1 a kill ends the round.

## Balance defaults and open items

* All numbers above are first-pass values. They have not been playtested with humans. Bots draft them, and the full test suite plays matches with them.
* Category sizes after the batch: Mobility 6, Chaos 6, Utility 8. Defense (13) is still the largest generic category because of the parry cards. Future batches should favour Projectile and Chaos.
* Open: whether disabled-category cards should still be grantable through a future `starting_cards` ruleset field (the game-mode work). Today the filter only gates drafts.

## Sim version 8 primitives (mod API 1.5)

Effects that the data format could not express before, added as engine primitives so card packs stay pure data. All of them are
deterministic, rollback-safe (player fields are snapshotted, the one new projectile column is copied with the rest) and allocation-free.
They are hashed into the state checksum only while in use, so matches without these cards keep their old checksums (the golden tests are
unchanged).

| Primitive | Kind | Behaviour and bounds |
|---|---|---|
| `Pierce` | stat, 0..8 | Bullets pass through that many targets. A `pierce` column (pierces left + last target) stops a bullet re-hitting the body it is still inside. A held block still stops it. |
| `BulletGrowth` | stat, 0..4 | Fraction of base size and damage gained per second of flight, capped at 3x (`GROWTH_MAX`); size never passes the bullet soft cap. |
| `PlayerSize` | stat, 0.6..1.8 | Scales the hitbox (bullets, blasts, lasers) and the drawn body. The movement box never changes, so no size can wedge a player in a map. |
| `Regen` | stat, HP/s | Heals every tick while alive, up to Max HP. |
| `DelayedDamage` | stat, 0..0.9 | That share of each hit (after caps) is queued and drained at `pending / 1.5 s`, at least 6 HP/s. It can kill; the kill goes to whoever dealt it. Burn and ring ticks are never delayed. Cleared on death and respawn. |
| `Revives` | stat, 0..3 | Extra lives per round (per life in respawn modes): at 0 HP you stay up with 40% HP and 1.2 s of protection. Phase Anchor rewinds take priority. |
| `FreezeArea(radius, seconds)` | action | Freezes every opponent near the event (radius soft-capped like explosions; at most 3 s). `Freeze` itself already works on any trigger: the victim on `Hit`, the attacker on `Hurt` / `Parry`. |
| `Blink(distance)` | action | Teleports the holder toward their aim, up to 14 m, walking the line in 0.1 m steps and stopping at the last spot the body fits: never into or through a wall, never out of the arena. Frozen holders can't blink. |
| `Cloak(seconds)` | action | Invisible for up to 8 s: homing bullets don't steer at the player, zaps skip them, bots ignore them beyond 3 m, and the renderer draws a faint shimmer without overlays. Firing ends it. Bullets still hit. |

The Classic Arsenal pack (`mods/classic_arsenal`) has 20 cards built on these.

## Starting gun: slower, semi-auto (sim version 10, mod API 1.6)

The no-card gun is slower so early fights are about aim and blocks, and cards that raise fire rate and speed feel like real upgrades.

| Stat | Before | Now |
|---|---|---|
| Bullet speed | 42 m/s | 24 m/s |
| Fire rate | 3.6 shots/s (0.28 s) | 2 shots/s (0.5 s) |
| Trigger | full auto (hold) | semi-auto: one shot per press |

A press that lands up to 0.15 s before the gun is ready is buffered, so mashing never eats a shot. `FireRate` and `BulletSpeed`
cards still stack on the new base as before. The new `FullAuto` stat (`Add(FullAuto, 1.0)`, any value above 0) lets the holder
fire by holding; Hair Trigger, Overclock and Hose Down (Classic Arsenal) grant it. Bots pulse the trigger on semi-auto guns.

## Card effects, round three (sim version 13, mod API 1.7)

New primitives for effects the format could not express: bullets that drill, steer, skim, seek after a bounce, grow on every bounce or
crit; triggers on a clock, on standing still and on the last bullet; pulls, silence, area slows and drains; temporary HP; free blocks; HP
costs; harmful, healing and following fields; cards that grant cards. [`MODDING.md`](../MODDING.md) has the full list with limits, and
`engine/sim/tests/card_effects_17.rs` checks each one in a real world step plus rollback equivalence with all of them in play.

* **State.** Player fields only (temporary HP, free-block timers, silence, standing time) and a `follow` flag on fields. They are hashed
  only while in use, so matches without these cards keep their old checksums (the golden tests are unchanged).
* **No runaway loops.** A free block fires `Guard` triggers one effect generation deeper, and `AutoBlock` ignores events that aren't
  direct player actions, so an echo can't echo. Following fields refresh instead of piling up. Seeking bounces are capped at 256 per tick.
* **Drilling uses flight time.** A bullet inside a wall burns its remaining lifetime so that `Drill` metres use all of it. That needs no
  extra projectile column.

They are used by 27 new cards in `mods/classic_arsenal` and by `mods/stargazer`, a 100-card space-themed pack. Balance was checked with
each card alone against an empty hand, 40 bot fights per card: most land between 40% and 85% wins, the same spread as existing cards
(Heavy Payload 55%, Marksman 87%, Heavyweight 90%). Bots can't use lobbed, steered or area-denial cards well, so those read low.
