# Steam

Steamworks integration lives in `engine/platform` (`ss_platform`). It uses [steamworks-rs] 0.13.1, which bundles the Steamworks SDK headers and
redistributable libraries. It is **behind a cargo feature**, so the default build has no Steam dependency at all:

```sh
cargo run --release --features steam                 # Steam build (Steam client must be running)
STACKSHOT_STEAM_APPID=1234560 tools/steam/package.sh # ship build: dist/linux/ (or windows / macos on those OSes)
```

If Steam isn't running, the game isn't owned, or `--no-steam` is passed, a Steam build falls back to offline play with one console
line. It never refuses to start.

[steamworks-rs]: https://github.com/Noxime/steamworks-rs

## What is integrated

| Feature | How |
|---|---|
| **Init / relaunch** | `SteamAPI_InitFlat` via `Client::init_app(app id)`. A shipped build (app id ≠ 480) started outside Steam calls `RestartAppIfNecessary` and exits so Steam relaunches it (`STACKSHOT_NO_RESTART=1` skips this while developing). |
| **Callbacks** | Manual dispatch once per frame (`Platform::pump`). |
| **Overlay** | Works with the Vulkan / DX12 / Metal swapchain (nothing to hook). Opening it **pauses** an offline match; online matches can't pause. Held keys and buttons are released when it opens or closes (Shift+Tab starts with Shift, the ability key, and key-ups typed into the overlay never reach the game; `Tab` also cancels a held Shift). **Linux:** the Steam overlay only draws over X11 windows, so a Steam build opens an X11 window (XWayland on a Wayland desktop) whenever `DISPLAY` is set; `STACKSHOT_WAYLAND=1` keeps native Wayland, without the overlay. About 8 s after start the game asks Steam whether the overlay hooked the window (`IsOverlayEnabled`); if not, it says so once (toast + console) and the lobby hints point at the Steam friends list instead. |
| **Lobbies + invites** | `--steam-host [N]` creates a friends-only lobby and opens the invite dialog. You play a practice match against a bot until friends arrive, then the online match starts. **INVITE FRIENDS** in the pause menu (while hosting) and on the lobby screen reopens the dialog. Accepting an invite or using *Join Game* (Shift+Tab overlay or the Steam friends list) works while the game runs (`GameLobbyJoinRequested`, `GameRichPresenceJoinRequested`, and `NewUrlLaunchParameters` for `steam://run/<app>//+connect_lobby <id>` links) and at launch (`+connect_lobby <id>`). A join from inside a local, sandbox or practice match leaves it and opens the lobby screen (with CANCEL); during an online match it's refused with a toast. Steam can report one click twice (lobby invite + rich presence connect), so a request for the lobby we're already in or joining is ignored. Every member of a lobby that's still filling up advertises it (`connect`), so friends of any member can join, not only the host's. |
| **Match verification** | The host publishes sim version, mod-set hash, Workshop ids and the match setup as lobby data. Joiners refuse a different version or mod set, then compare the **initial state checksum** of the world they build, before the match starts (`lobby_flow.rs`). |
| **P2P networking** | `SteamTransport` carries the rollback netcode's packets over `ISteamNetworkingMessages` (Steam Datagram Relay): NAT traversal, relayed routes, no IP addresses exposed. Unreliable, no Nagle; the netcode resends inputs itself. Only lobby members can open a session. |
| **Achievements + stats** | 15 achievements, 14 stats (tables below). Progress comes from deterministic per-player counters in the sim (`World::career`). The tracker only **commits frames whose inputs are confirmed**, so a rollback can never award a mispredicted kill. Stats upload at most once a minute, or right away when something unlocks. Off for stress tests, debug cards / laws, bots and the VFX editor. |
| **Rich presence** | Practice / online / lobby / drafting / voting, with round and score. The `connect` key lets friends join from the friends list. `steam_player_group` groups party members. |
| **Workshop** | Installed subscribed items are added to the mod roots automatically. `--workshop-upload <mod dir>` validates the mod, creates or updates the item (title, description, tags from content, `preview.png`, metadata `id@version`) and writes `workshop_id` into `mod.toml`. A joiner missing the host's Workshop mods subscribes, waits for the download, reloads mods and rejoins on its own. |
| **Steam Deck** | Detected (`IsSteamRunningOnSteamDeck` or `SteamDeck=1`), starts borderless fullscreen with large menu text. Native Linux build, played with the built-in controls through Steam Input's gamepad template (see step 6). |
| **Menus** | The main menu's **Online** screen hosts a Steam lobby (practice vs a bot until friends arrive) or joins one by id; invites and *Join Game* work from anywhere, menu included. |
| **Packaging** | `tools/steam/package.sh` (shipping profile, stripped, redistributable next to the binary, `$ORIGIN` rpath on Linux, shipped mods without sources), `tools/steam/app_build.sh` (SteamPipe `app_build` VDF + optional `steamcmd` upload), `tools/steam/build_in_steam_runtime.sh` (Linux build inside Steam Runtime 3 "sniper" for glibc compatibility). |
| **Cross-platform determinism** | `engine/sim/tests/golden.rs` pins exact checksums; CI (`.github/workflows/ci.yml`) runs it on Linux, Windows and macOS, and builds the Steam binary on all three. |

## Steamworks partner site setup

Do these once in the Steamworks app admin (they're not code):

1. **App ID:** build with `STACKSHOT_STEAM_APPID=<your app id>`. Without it the game uses 480 (Spacewar), Valve's public test app.
   Lobbies and networking work there, but achievements and stats won't (they're Spacewar's, not ours).
2. **Stats & Achievements:** create the stats (type **INT**, "Set by: Client") and achievements below with exactly these API names. For
   progress bars, link each achievement to its stat with the same threshold. Publish.
3. **Rich Presence:** upload `tools/steam/rich_presence.vdf` (Community → Rich Presence localization).
4. **Workshop:** enable Steam Workshop (Workshop → General), turn on in-game ugc upload, and define the tags `Mod`, `Cards`, `Maps`, `VFX`,
   `Shaders`, `Scripts`.
5. **Depots / launch options:** one depot per OS (Linux, Windows, optionally macOS). Launch option executable `stackshot` / `stackshot.exe`,
   working directory = install folder. For the Linux depot choose **Steam Linux Runtime 3.0 (sniper)** as the runtime.
6. **Steam Input / Deck:** set the default controller configuration (and the Steam Deck default) to the **Gamepad** template
   (Xbox-style layout). The game reads controllers natively through gilrs (M7), and Steam Input then presents the Deck's controls
   as a standard pad: left stick move, right stick aim, RT fire, LT parry/block, A jump, X ability, Start pause. No keyboard/mouse
   template is needed. Declare **full controller support** in the store page's controller settings once tested on a Deck.
7. **Build upload:** `tools/steam/package.sh` on each OS (or `build_in_steam_runtime.sh` for Linux), copy the `dist/<os>` folders
   together, then `STEAM_BUILD_USER=<builder account> tools/steam/app_build.sh <app> <linux depot> <windows depot> [<mac depot>] --upload`.
   Set the build live in the partner site.

### Achievements

| API name | Name | Unlock | Stat |
|---|---|---|---|
| `ACH_FIRST_KILL` | First Splat | Eliminate an opponent | `STAT_KILLS` ≥ 1 |
| `ACH_KILLS_100` | Splat Collector | Eliminate 100 opponents | `STAT_KILLS` ≥ 100 |
| `ACH_KILLS_1000` | Splat Museum | Eliminate 1,000 opponents | `STAT_KILLS` ≥ 1000 |
| `ACH_ROUND_WIN` | Last Blob Standing | Win a round | `STAT_ROUNDS_WON` ≥ 1 |
| `ACH_MATCH_WIN` | Stacked | Win a match | `STAT_MATCHES_WON` ≥ 1 |
| `ACH_MATCHES_25` | Stack Overflow | Win 25 matches | `STAT_MATCHES_WON` ≥ 25 |
| `ACH_FLAWLESS` | Untouchable | Win a match without losing a round | `STAT_FLAWLESS_WINS` ≥ 1 |
| `ACH_PARRY_10` | Return to Sender | Parry 10 projectiles | `STAT_PARRIES` ≥ 10 |
| `ACH_PARRY_500` | Hall of Mirrors | Parry 500 projectiles | `STAT_PARRIES` ≥ 500 |
| `ACH_BLOCK_100` | Shield Wall | Block 100 times | `STAT_BLOCKS` ≥ 100 |
| `ACH_ABILITY_100` | Power User | Use your ability 100 times | `STAT_ABILITIES` ≥ 100 |
| `ACH_STACK_12` | Card Hoarder | Hold 12 cards at once | `STAT_PEAK_CARDS` ≥ 12 |
| `ACH_BULLET_HELL` | Bullet Hell | Fight with 10,000 projectiles in the arena | `STAT_PEAK_BULLETS` ≥ 10000 |
| `ACH_ONLINE_WIN` | Long Distance | Win an online match | `STAT_ONLINE_WINS` ≥ 1 |
| `ACH_MODDED_ROUND` | Tinkerer | Win a round holding a modded card | `STAT_MODDED_ROUNDS` ≥ 1 |

Stats (INT): `STAT_KILLS`, `STAT_DEATHS`, `STAT_PARRIES`, `STAT_BLOCKS`, `STAT_ABILITIES`, `STAT_SHOTS`, `STAT_ROUNDS_WON`, `STAT_MATCHES_WON`,
`STAT_FLAWLESS_WINS`, `STAT_CARDS_PICKED`, `STAT_ONLINE_WINS`, `STAT_MODDED_ROUNDS`, and the max-type `STAT_PEAK_CARDS`, `STAT_PEAK_BULLETS`.
The source of truth is `engine/platform/src/achievements.rs`; a test checks the names are unique and valid API names.

## Command line

```sh
stackshot --steam-host 2          # lobby for 2 (2..16); the invite overlay opens; practice until friends join
stackshot --steam-join <lobby id> # or let Steam pass +connect_lobby <id>
stackshot --workshop-upload mods/my_mod --change-note "New cards"
stackshot --no-steam              # offline even in a Steam build
stackshot --fullscreen            # automatic on Steam Deck
```

The plain-UDP `--host` / `--join` from NETCODE.md still work in every build (LAN, no Steam needed).

## Verified here vs. not

Verified in this environment (Linux, no Steam client):

- The Steam build compiles and links the real `libsteam_api.so`. Init fails cleanly without a client and falls back to offline (windowed and
  `--workshop-upload`).
- `tools/steam/package.sh` produced a working `dist/linux` (stripped binary, redistributable, `$ORIGIN` rpath, mods found next to the
  executable from another working directory). `app_build.sh` writes a valid-looking `app_build` VDF.
- Unit tests:
  - the lobby flow over an in-memory lobby: 2, 4 and 16 players get the same roster; 17 players (or a lobby advertising an impossible
    roster) is refused; mod mismatch is refused and points at Workshop items;
    initial-state mismatch is refused;
  - the achievement tracker: a bot match counts and unlocks; mispredicted frames never commit; totals add to saved stats; max-type stats
    keep the best value;
  - the rich-presence tokens exist in the VDF;
  - connect-string parsing;
  - `workshop_id` is written to `mod.toml`.
  - the join glue over a fake platform (`game/src/platform_glue.rs`): *Join Game* reaches the game (which opens the lobby screen)
    instead of joining behind the menu; a repeated request for the lobby being joined is ignored and a different one isn't;
    joins wait for an online match to end; the overlay opening and closing releases held input; a missing overlay is reported once
    and INVITE FRIENDS explains the friends-list fallback.
- The golden checksums are identical with 1 and 8 threads and in debug and release builds.

**Not verified** (needs a Steam account, a running Steam client and, for achievements, our own app id). None of these could run here:

- a real lobby, an invite, or a P2P match over Steam Datagram Relay;
- achievements and stats reaching Steam, rich presence showing in the friends list;
- Workshop create / upload / subscribe / download;
- overlay pause, and Shift+Tab *Join Game* / invites end to end (including the X11 window under Steam on a Wayland desktop, and
  `IsOverlayEnabled` reporting true once the overlay hooks the window);
- Steam Deck behaviour, including the built-in controls through Steam Input (no Deck or controller was available);
- Windows / macOS packaging;
- the CI workflow itself (it runs when pushed to GitHub).

The Steam-specific code is a thin layer (`steam.rs`, about 450 lines) over logic that *is* tested (lobby flow, tracker, netcode). Expect
small fixes on first contact with real Steam.
