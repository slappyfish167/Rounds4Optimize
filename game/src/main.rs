//! Stackshot: an original round-based arena shooter.
//!
//! Usage:
//!   stackshot                       play (keyboard + mouse vs bot)
//!   stackshot --bots [--players N]  watch N bots (2..16, default 2)
//!   stackshot --bot-skill easy|normal|hard|expert   bot difficulty (also LOCAL MATCH > BOT SKILL; saved)
//!   stackshot --stress 50000        stress scene (chaos projectiles, invulnerable players)
//!   stackshot --novsync             uncapped frame rate
//!   stackshot --theme ice           map skin: shapes (default), slate-pink, ice, sand   [T cycles]
//!   stackshot --shot out.png [--ticks 600] [--size 1920x1080] [--shot-frames 24]   headless screenshot
//!   stackshot --shot 'f{n}.png' --shot-frames 180   save every live frame (60 fps), for clips
//!   stackshot --quality low|medium|high|insane      VFX quality preset (F4 cycles at runtime)
//!   stackshot --particles 1000000                   particle soak test (keeps ~N particles alive)
//!   stackshot --vfx-off lights,decals,distortion,particles,shake   disable effect categories (A/B costs)
//!   stackshot --legacy-flashes                      also feed wall-impact events to the CPU flash system
//!   stackshot --host [PORT] [--players N]           host a rollback netplay match (default port 7777, N = 2..8)
//!   stackshot --join HOST:PORT                      join one (mod set, sim version and initial state are verified)
//!   stackshot --net-sim LAT[,JITTER[,LOSS]]         bot opponent in this process over a simulated lossy network
//!   stackshot --net-delay TICKS                     input delay in 120 Hz ticks (default 3)
//!   stackshot --mode teams|hill|potato|survival|laststand|MODID:NAME [--teams N] [--rounds N] [--round-time SECS] [--timeout most-hp|draw|ring] [--ff] [--respawn SECS]
//!                                                   match rules (also the menu's MODE / RULES screens; synced online)
//!   stackshot --steam-host [N]                      Steam lobby for N = 2..16 players; friends are invited via the overlay
//!   stackshot --steam-join LOBBY_ID                 join a Steam lobby (Steam also passes +connect_lobby ID)
//!   stackshot --workshop-upload DIR [--change-note TEXT]   publish / update a mod folder on the Steam Workshop
//!   stackshot --no-steam                            skip Steam even in a Steam build; --fullscreen for borderless fullscreen
//!   stackshot --adapter low-power|high-performance|NAME   pick the GPU (NAME = part of the adapter name, e.g. radeon)
//!
//!   stackshot --play / --menu                       skip the menu (match vs bot) / force the menu
//!   stackshot --sandbox                             sandbox: give yourself any card (C / Select), invincibility, target dummy
//!   stackshot --mute                                no audio; --audio-dump out.wav mixes a headless run to a WAV
//!   stackshot --shot m.png --screen main            headless: render a menu screen (main, local, online, settings, creator, ...)
//!   stackshot --shot g.png --card-gallery 0          headless: page 0 of a grid of every loaded card (faces + animated art)
//!   stackshot --shot h.png --card-hand 12[:taken]    headless: a pick-screen hand from card 12 (middle highlighted, or being taken)
//!   stackshot --shot m.png --looks                  headless: players wear built-in character looks
//!   stackshot --touch / --render-scale 0.6          headless: draw the touch controls / render at a fraction of the window size
//!   stackshot --trace-input / --offscreen           log touches and their inputs / draw into a texture (browser test rigs)
//!   Browser build (tools/web): the same options come from the page URL, e.g. ?play&players=4&quality=low.
//!
//! Without match options the game opens on the main menu. Controls: A/D move, W/Space jump, mouse aim, LMB fire,
//! RMB/S tap = parry / hold = block, Shift/E ability, Esc pause; gamepads: see input.rs. F3 overlay, T theme,
//! F4 quality preset, F5 reduced shake/flash mode, F6-F9 toggle decals/lights/distortion/particles.

/// `println!` / `eprintln!` that also work in the browser (they go to the developer console there).
#[cfg(not(target_arch = "wasm32"))]
macro_rules! log {
    ($($t:tt)*) => { println!($($t)*) };
}
#[cfg(not(target_arch = "wasm32"))]
macro_rules! warn {
    ($($t:tt)*) => { eprintln!($($t)*) };
}
#[cfg(target_arch = "wasm32")]
macro_rules! log {
    ($($t:tt)*) => { $crate::web::log(&format!($($t)*)) };
}
#[cfg(target_arch = "wasm32")]
macro_rules! warn {
    ($($t:tt)*) => { $crate::web::warn(&format!($($t)*)) };
}

mod app;
mod creator;
mod editor;
mod frontend;
mod hud;
mod input;
mod looks;
mod mods;
mod netplay;
mod platform_glue;
mod settings;
mod sound;
mod touch;
#[cfg(target_arch = "wasm32")]
mod web;

use web_time::Instant;

use ss_render::capture::Capture;
use ss_render::color::{Style, Theme};
use ss_render::{Gpu, Renderer, Visuals};
use ss_sim::bot::Bot;
use ss_sim::events::{VisualEvent, VisualKind};
use ss_sim::{SimConfig, StressConfig, World};
use ss_vfx::{Quality, SliderKind};
use winit::event_loop::EventLoop;

#[derive(Clone, Debug)]
pub(crate) struct Args {
    bots: bool,
    /// `--bot-skill`: bot difficulty 0..=3 (overrides the saved setting).
    bot_skill: Option<u8>,
    stress: Option<usize>,
    vsync: bool,
    shot: Option<String>,
    ticks: u32,
    size: (u32, u32),
    seed: u64,
    quit_after: Option<f32>,
    theme: Theme,
    quality: Quality,
    shot_frames: usize,
    /// Headless: stop the pre-roll when this phase is reached (pick, vote, match).
    until: Option<String>,
    /// Cards given to player 0 / 1 at the start (comma-separated ids).
    cards: [Vec<String>; 2],
    /// Arena law active from the start.
    law: Option<ss_sim::laws::Law>,
    /// Mod roots (default: ./mods if present).
    mods: Vec<std::path::PathBuf>,
    no_mods: bool,
    /// Map by name (built-in Foundry or a mod map).
    map: Option<String>,
    /// Dev mode: hot-reload mods when their files change.
    dev: bool,
    /// In-game VFX editor.
    vfx_editor: bool,
    vfx_out: std::path::PathBuf,
    particles: Option<u32>,
    legacy_flashes: bool,
    reduced: bool,
    vfx_off: Vec<SliderKind>,
    net: Option<netplay::NetMode>,
    net_delay: u32,
    seed_set: bool,
    players: u8,
    no_steam: bool,
    steam_host: Option<u8>,
    steam_join: Option<u64>,
    fullscreen: bool,
    workshop_upload: Option<std::path::PathBuf>,
    change_note: String,
    /// `--mode` naming no built-in mode: matched against the mod modes once mods load.
    mode_query: Option<String>,
    /// No audio device (silent).
    mute: bool,
    /// Headless: also mix the match's audio offline and write it as a WAV.
    audio_dump: Option<String>,
    /// Skip the menu (match vs bot) / force the menu.
    play: bool,
    menu: bool,
    /// Start in a sandbox match.
    sandbox: bool,
    /// Headless: draw this front-end screen over the frame.
    screen: Option<String>,
    /// Headless: draw page N of a grid of every loaded card instead of the HUD.
    card_gallery: Option<usize>,
    /// Headless: a pick-screen hand starting at this card (`N` or `N:taken`).
    card_hand: Option<(usize, bool)>,
    /// Headless: every player wears a built-in character look.
    looks: bool,
    quality_set: bool,
    theme_set: bool,
    vsync_set: bool,
    /// Accessibility from the command line (also the settings menu).
    colorblind: bool,
    tags: bool,
    hud_scale: u8,
    /// Match rules from `--mode` and friends (the host's rules in netplay).
    ruleset: ss_sim::Ruleset,
    /// Render at this fraction of the window's resolution (browser builds pick one for phones).
    render_scale: Option<f32>,
    /// Headless: draw the touchscreen controls over the frame.
    touch: bool,
    /// Log touches and the inputs they produce (also `STACKSHOT_TRACE_INPUT`).
    trace_input: bool,
    /// Draw into an offscreen texture instead of the window (test rigs that can't present).
    offscreen: bool,
}

/// Command-line options; in the browser they come from the page URL (`?play&players=4`).
fn raw_args() -> Vec<String> {
    #[cfg(target_arch = "wasm32")]
    {
        web::args()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::args().skip(1).collect()
    }
}

fn parse_args() -> Args {
    let mut a = Args {
        bots: false,
        bot_skill: None,
        stress: None,
        vsync: true,
        shot: None,
        ticks: 600,
        size: (1920, 1080),
        seed: 0x5eed,
        quit_after: None,
        theme: Theme::DEFAULT,
        quality: Quality::High,
        shot_frames: 24,
        until: None,
        cards: [Vec::new(), Vec::new()],
        law: None,
        mods: Vec::new(),
        no_mods: false,
        map: None,
        dev: false,
        vfx_editor: false,
        vfx_out: std::path::PathBuf::from("vfx_editor_out.ron"),
        particles: None,
        legacy_flashes: false,
        reduced: false,
        vfx_off: Vec::new(),
        net: None,
        net_delay: 3,
        seed_set: false,
        players: 2,
        no_steam: false,
        steam_host: None,
        steam_join: None,
        fullscreen: false,
        workshop_upload: None,
        change_note: String::from("Update"),
        mode_query: None,
        mute: false,
        audio_dump: None,
        play: false,
        sandbox: false,
        menu: false,
        screen: None,
        card_gallery: None,
        card_hand: None,
        looks: false,
        quality_set: false,
        theme_set: false,
        vsync_set: false,
        colorblind: false,
        tags: false,
        hud_scale: 0,
        ruleset: ss_sim::Ruleset::default(),
        render_scale: None,
        touch: false,
        trace_input: false,
        offscreen: false,
    };
    let mut it = raw_args().into_iter().peekable();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--bots" => a.bots = true,
            "--bot-skill" => {
                a.bot_skill = it.next().and_then(|v| match v.to_ascii_lowercase().as_str() {
                    "easy" | "0" => Some(0),
                    "normal" | "1" => Some(1),
                    "hard" | "2" => Some(2),
                    "expert" | "3" => Some(3),
                    _ => None,
                })
            }
            "--novsync" => {
                a.vsync = false;
                a.vsync_set = true;
            }
            "--play" => a.play = true,
            "--sandbox" => a.sandbox = true,
            "--menu" => a.menu = true,
            "--screen" => a.screen = it.next(),
            "--looks" => a.looks = true,
            "--touch" => a.touch = true,
            "--trace-input" => a.trace_input = true,
            "--offscreen" => a.offscreen = true,
            "--render-scale" => a.render_scale = it.next().and_then(|v| v.parse().ok()),
            "--colorblind" => a.colorblind = true,
            "--tags" => a.tags = true,
            "--hud-scale" => a.hud_scale = it.next().and_then(|v| v.parse().ok()).unwrap_or(1u8).min(2),
            "--stress" => a.stress = it.next().and_then(|v| v.parse().ok()).or(Some(50_000)),
            "--shot" => a.shot = it.next(),
            "--theme" => {
                let name = it.next().unwrap_or_default();
                match Theme::by_name(&name) {
                    Some(t) => {
                        a.theme = t;
                        a.theme_set = true;
                    }
                    None => eprintln!("unknown theme {name:?}; try shapes, slate-pink, ice or sand"),
                }
            }
            "--ticks" => a.ticks = it.next().and_then(|v| v.parse().ok()).unwrap_or(600),
            "--quit-after" => a.quit_after = it.next().and_then(|v| v.parse().ok()),
            "--quality" => match it.next().as_deref().and_then(Quality::parse) {
                Some(q) => {
                    a.quality = q;
                    a.quality_set = true;
                }
                None => eprintln!("--quality expects low|medium|high|insane"),
            },
            "--until" => a.until = it.next(),
            "--card-gallery" => a.card_gallery = it.next().and_then(|v| v.parse().ok()),
            "--card-hand" => {
                a.card_hand = it.next().and_then(|v| {
                    let (n, taken) = v.split_once(':').map_or((v.as_str(), false), |(n, t)| (n, t == "taken"));
                    n.parse().ok().map(|n| (n, taken))
                })
            }
            "--mods" => a.mods.extend(it.next().map(std::path::PathBuf::from)),
            "--no-mods" => a.no_mods = true,
            "--map" => a.map = it.next(),
            "--dev" => a.dev = true,
            "--vfx-editor" => {
                a.vfx_editor = true;
                a.dev = true;
            }
            "--vfx-out" => a.vfx_out = it.next().map(std::path::PathBuf::from).unwrap_or(a.vfx_out),
            "--cards0" | "--cards1" => {
                let k = (arg == "--cards1") as usize;
                a.cards[k] = it.next().map(|v| v.split(',').map(|s| s.trim().to_string()).collect()).unwrap_or_default();
            }
            "--law" => {
                let name = it.next().unwrap_or_default().to_lowercase().replace(['-', '_', ' '], "");
                a.law = ss_sim::laws::Law::ALL.iter().copied().find(|l| l.name().to_lowercase().replace(['-', ' '], "").starts_with(&name));
                if a.law.is_none() {
                    eprintln!("unknown law: {name}");
                }
            }
            "--shot-frames" => a.shot_frames = it.next().and_then(|v| v.parse().ok()).unwrap_or(a.shot_frames),
            "--particles" => a.particles = it.next().and_then(|v| v.parse().ok()).or(Some(1_000_000)),
            "--legacy-flashes" => a.legacy_flashes = true,
            "--reduced" => a.reduced = true,
            "--vfx-off" => {
                for name in it.next().unwrap_or_default().split(',') {
                    match name {
                        "particles" => a.vfx_off.push(SliderKind::Particles),
                        "decals" => a.vfx_off.push(SliderKind::Decals),
                        "lights" => a.vfx_off.push(SliderKind::Lights),
                        "distortion" => a.vfx_off.push(SliderKind::Distortion),
                        "shake" => a.vfx_off.push(SliderKind::Shake),
                        other => eprintln!("--vfx-off: unknown effect {other}"),
                    }
                }
            }
            "--seed" => {
                a.seed = it.next().and_then(|v| v.parse().ok()).unwrap_or(a.seed);
                a.seed_set = true;
            }
            "--players" => a.players = it.next().and_then(|v| v.parse().ok()).unwrap_or(2u8).clamp(2, ss_sim::MAX_PLAYERS as u8),
            "--net-delay" => a.net_delay = it.next().and_then(|v| v.parse().ok()).unwrap_or(3u32).min(12),
            "--no-steam" => a.no_steam = true,
            "--adapter" => match it.next() {
                Some(v) => ss_render::gpu::set_adapter_choice(v),
                None => eprintln!("--adapter expects low-power, high-performance or part of a GPU name"),
            },
            "--fullscreen" => a.fullscreen = true,
            "--steam-host" => {
                let n = it.next_if(|v| v.parse::<u8>().is_ok()).and_then(|v| v.parse().ok()).unwrap_or(2u8);
                a.steam_host = Some(n.clamp(2, ss_net::lobby::MAX_RELAY_PLAYERS));
            }
            "--steam-join" | "+connect_lobby" => a.steam_join = it.next().and_then(|v| v.parse().ok()),
            "--workshop-upload" => a.workshop_upload = it.next().map(std::path::PathBuf::from),
            "--change-note" => a.change_note = it.next().unwrap_or_default(),
            "--mute" => a.mute = true,
            "--audio-dump" => a.audio_dump = it.next(),
            "--host" => {
                let port = it.next_if(|v| v.parse::<u16>().is_ok()).and_then(|v| v.parse().ok()).unwrap_or(7777);
                a.net = Some(netplay::NetMode::Host { port, players: 2 });
            }
            "--join" => match it.next() {
                Some(addr) => a.net = Some(netplay::NetMode::Join { addr }),
                None => eprintln!("--join expects HOST:PORT"),
            },
            "--net-sim" => match it.next().as_deref().and_then(netplay::parse_link) {
                Some(link) => a.net = Some(netplay::NetMode::Sim { players: 2, link }),
                None => eprintln!("--net-sim expects LATENCY_MS[,JITTER_MS[,LOSS]]"),
            },
            "--size" => {
                if let Some((w, h)) = it.next().as_deref().and_then(|s| s.split_once('x')) {
                    a.size = (w.parse().unwrap_or(1920), h.parse().unwrap_or(1080));
                }
            }
            "--mode" => {
                use ss_sim::ruleset::Ruleset;
                let name = it.next().unwrap_or_default();
                match builtin_mode(&name) {
                    Some(m) => a.ruleset = Ruleset { rounds_to_win: a.ruleset.rounds_to_win, ..Ruleset::preset(m) },
                    // Maybe a mod mode (id "modid:name" or its name): resolved after mods load.
                    None => a.mode_query = Some(name),
                }
            }
            "--teams" => a.ruleset.team_count = it.next().and_then(|v| v.parse().ok()).unwrap_or(2),
            "--rounds" => a.ruleset.rounds_to_win = it.next().and_then(|v| v.parse().ok()).unwrap_or(5),
            "--round-time" => a.ruleset.round_time_secs = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--timeout" => {
                use ss_sim::ruleset::TimeoutRule;
                a.ruleset.timeout_rule = match it.next().as_deref() {
                    Some("draw") => TimeoutRule::Draw,
                    Some("ring") => TimeoutRule::ForceRing,
                    _ => TimeoutRule::MostHp,
                };
            }
            "--ff" => a.ruleset.friendly_fire_bullets = true,
            "--respawn" => a.ruleset.respawn_secs = it.next().and_then(|v| v.parse().ok()).unwrap_or(5),
            "-h" | "--help" => {
                println!("{}", include_str!("main.rs").lines().take(39).collect::<Vec<_>>().join("\n"));
                std::process::exit(0);
            }
            other => eprintln!("unknown argument: {other}"),
        }
    }
    a.ruleset.validate();
    if let Some(netplay::NetMode::Host { players, .. } | netplay::NetMode::Sim { players, .. }) = &mut a.net {
        *players = a.players;
    }
    if a.net.is_some() {
        // Netplay starts from a clean, identical state on every peer.
        a.dev = false;
        a.stress = None;
        a.law = None;
        a.cards = [Vec::new(), Vec::new()];
        if !a.seed_set && matches!(a.net, Some(netplay::NetMode::Host { .. })) {
            a.seed = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0x5eed, |d| d.as_nanos() as u64);
        }
    }
    a
}

/// Settings fill in what the command line didn't set; command-line choices win (and show in the menus).
fn merge_settings(a: &mut Args, s: &mut settings::Settings) {
    if a.quality_set {
        s.quality = a.quality.name().to_string();
    } else if let Some(q) = Quality::parse(&s.quality) {
        a.quality = q;
    }
    if a.theme_set {
        s.theme = a.theme.name.to_string();
    } else if let Some(t) = Theme::by_name(&s.theme) {
        a.theme = t;
    }
    if a.vsync_set {
        s.vsync = a.vsync;
    } else {
        a.vsync = s.vsync;
    }
    if a.fullscreen {
        s.fullscreen = true;
    }
    if a.colorblind {
        s.colorblind = true;
    }
    if a.tags {
        s.player_tags = true;
    }
    if a.hud_scale > 0 {
        s.hud_scale = a.hud_scale;
    }
    if let Some(b) = a.bot_skill {
        s.bot_skill = b;
    }
    Style::set_colorblind(s.colorblind);
}

/// A built-in mode by (part of) its name: `classic`, `teams`, `hill` / `koth`,
/// `potato`, `survival`, `laststand` / `boss`.
pub(crate) fn builtin_mode(name: &str) -> Option<ss_sim::ruleset::Mode> {
    use ss_sim::ruleset::Mode;
    let q: String = name.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if q.is_empty() {
        return None;
    }
    match q.as_str() {
        "koth" => return Some(Mode::Hill),
        "boss" => return Some(Mode::LastStand),
        _ => {}
    }
    Mode::ALL.iter().copied().find(|m| {
        let n: String = m.name().to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        n.starts_with(&q) || n.contains(&q)
    })
}

/// `--mode NAME` that named no built-in mode: find it among the loaded mod modes.
pub(crate) fn resolve_mode_query(args: &mut Args, mods: &mods::ModRuntime) {
    let Some(q) = args.mode_query.take() else { return };
    let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == ':').collect::<String>();
    let want = norm(&q);
    let found =
        mods.set.modes.iter().find(|m| norm(&m.def.id) == want).or_else(|| {
            mods.set.modes.iter().find(|m| norm(&m.def.name).starts_with(&want) || norm(&m.def.id).ends_with(&format!(":{want}")))
        });
    match found {
        Some(m) => args.ruleset = m.rules,
        None => {
            let mut names: Vec<String> = ss_sim::ruleset::Mode::ALL.iter().map(|m| m.name().to_lowercase().replace(' ', "")).collect();
            names.extend(mods.set.modes.iter().map(|m| m.def.id.clone()));
            eprintln!("unknown mode {q:?}; available: {}", names.join(", "));
        }
    }
}

fn load_mods(args: &Args) -> mods::ModRuntime {
    load_mods_with(args, &[])
}

/// Mod roots: `--mods` (or ./mods) plus installed Steam Workshop items.
pub(crate) fn load_mods_with(args: &Args, workshop: &[std::path::PathBuf]) -> mods::ModRuntime {
    if args.no_mods {
        return mods::ModRuntime::none();
    }
    let mut roots = if args.mods.is_empty() {
        // ./mods, else the folder next to the executable (Steam installs).
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("mods")));
        [Some(std::path::PathBuf::from("mods")), exe_dir].into_iter().flatten().find(|d| d.is_dir()).into_iter().collect()
    } else {
        args.mods.clone()
    };
    roots.extend(workshop.iter().cloned());
    let m = mods::ModRuntime::load(roots);
    m.print();
    m
}

fn make_world(args: &Args, mods: &mut mods::ModRuntime) -> World {
    make_world_spec(args, mods, args.players, args.seed, args.map.as_deref(), &args.ruleset, false, true)
}

/// Build the match world. Netplay passes the host's players/seed/map. `debug` applies the
/// command-line debug options (`--cards*`, `--law`, `--stress`): only for the match the
/// command line started, never online or from the menu.
#[allow(clippy::too_many_arguments)]
pub(crate) fn make_world_spec(
    args: &Args,
    mods: &mut mods::ModRuntime,
    players: u8,
    seed: u64,
    map_name: Option<&str>,
    ruleset: &ss_sim::Ruleset,
    net: bool,
    debug: bool,
) -> World {
    make_world_filtered(args, mods, players, seed, map_name, ruleset, net, debug, &ss_sim::CardFilter::default())
}

/// [`make_world_spec`] with the host's draft filter (custom games, netplay `Setup`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn make_world_filtered(
    args: &Args,
    mods: &mut mods::ModRuntime,
    players: u8,
    seed: u64,
    map_name: Option<&str>,
    ruleset: &ss_sim::Ruleset,
    net: bool,
    debug: bool,
    card_filter: &ss_sim::CardFilter,
) -> World {
    let debug = debug && !net;
    let map = match map_name {
        Some(name) => mods.map_named(name).unwrap_or_else(|| {
            eprintln!("unknown map {name:?}; available: {}", mods.map_names().join(", "));
            ss_sim::map::Map::foundry()
        }),
        None => ss_sim::map::Map::foundry(),
    };
    if let Some(warn) = map.spawn_warning(players as usize) {
        eprintln!("warning: {warn}");
    }
    let mut w = World::new(SimConfig {
        seed,
        players,
        stress: if !debug { None } else { args.stress.map(|target| StressConfig { target, rate: 4_000, invulnerable: true }) },
        cards: mods.set.cards.clone(),
        map,
        ruleset: *ruleset,
        card_filter: card_filter.clone(),
        mod_mode: mods.set.mode_for(ruleset.mod_mode).map(|m| m.def.clone()),
        map_pool: if ruleset.map_rotation { mods.map_pool(players as usize) } else { Vec::new() },
        ..Default::default()
    });
    mods.attach(&mut w);
    if net {
        if let Some(h) = w.script_host.as_mut() {
            h.set_sticky_disable(false);
        }
        return w;
    }
    if !debug {
        return w;
    }
    for (i, ids) in args.cards.iter().enumerate() {
        for id in ids {
            match w.cards.index_of(id) {
                Some(c) => w.give_card(i, c),
                None => eprintln!("unknown card id: {id}"),
            }
        }
    }
    if let Some(law) = args.law {
        w.law = Some(law);
        w.law_rounds_left = 2;
        w.round = 0;
        w.new_round();
    }
    w
}

/// The world a netplay `Setup` describes (the host's players, seed, map, rules and card filter).
pub(crate) fn net_world(args: &Args, mods: &mut mods::ModRuntime, setup: &ss_net::lobby::Setup) -> World {
    make_world_filtered(args, mods, setup.players, setup.seed, Some(&setup.map), &setup.ruleset, true, false, &setup.card_filter)
}

pub(crate) type NetBoot = (Box<dyn ss_net::Transport>, u8, ss_net::lobby::Setup);

/// Build the world and (for netplay) the session. `boot` is the finished lobby.
pub(crate) fn build_match(args: &Args, mods: &mut mods::ModRuntime, boot: Option<NetBoot>) -> (World, Option<netplay::NetPlay>, usize) {
    match (&args.net, boot) {
        (Some(netplay::NetMode::Sim { players, link }), _) => {
            let (map, rules) = (args.map.as_deref(), &args.ruleset);
            let world = make_world_spec(args, mods, *players, args.seed, map, rules, true, false);
            let remote = (1..*players).map(|_| make_world_spec(args, mods, *players, args.seed, map, rules, true, false)).collect();
            let net = netplay::NetPlay::simulated(*players, *link, args.net_delay, remote, &world);
            (world, Some(net), 0)
        }
        (Some(_), Some((transport, me, setup))) => {
            let world = net_world(args, mods, &setup);
            let net = netplay::NetPlay::from_transport(transport, me, &setup, &world);
            (world, Some(net), me as usize)
        }
        _ => (make_world(args, mods), None, 0),
    }
}

/// Feed one tick's visual events to the cosmetic systems.
///
/// * VFX (GPU particles, decals, lights, shockwaves, juice) gets every event.
/// * The CPU flash system (`Visuals`) keeps hits, kills, blocks, muzzle, land and
///   jump, but not wall impacts / fizzles: those are the highest-volume events and
///   are now covered by spark particles + lights + decals, so flashes would double
///   them. `--legacy-flashes` restores the old behaviour.
///
/// Audio hears the same events (sounds and effects fire from one event). In
/// netplay the events have already been through the rollback dedupe; `present`
/// is the newest simulated tick so audio can skip events re-emitted too late.
pub(crate) struct Sinks<'a> {
    pub visuals: &'a mut Visuals,
    pub renderer: &'a mut Renderer,
    pub audio: &'a mut ss_audio::Audio,
    pub scratch: &'a mut Vec<VisualEvent>,
    pub legacy: bool,
}

pub(crate) fn feed_visuals(k: &mut Sinks, present: u64, events: &[VisualEvent]) {
    k.audio.consume(events, present);
    k.renderer.vfx.consume(events);
    if k.legacy {
        k.visuals.consume(events);
    } else {
        k.scratch.clear();
        k.scratch.extend(events.iter().copied().filter(|e| !matches!(e.kind, VisualKind::Impact | VisualKind::Fizzle)));
        k.visuals.consume(k.scratch);
    }
}

/// Headless: simulate with bots and render offscreen frames, then save a PNG.
///
/// The first `ticks - 2 * shot_frames` ticks are a quiet pre-roll (a frame is
/// still rendered every 30 ticks so decals and particles accumulate); the last
/// `shot_frames` frames run at 60 fps (2 sim ticks each) so explosions are
/// captured mid-flight. `--shot-frames 0` renders just two frames after the sim.
fn headless_shot(args: &Args, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    // Headless runs ignore the settings file (reproducible screenshots); flags still apply.
    Style::set_colorblind(args.colorblind);
    let instance = Gpu::instance(None);
    let gpu = pollster::block_on(Gpu::new(instance, None))?;
    let (w, h) = args.size;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut mods = load_mods(args);
    let mut resolved = args.clone();
    resolve_mode_query(&mut resolved, &mods);
    let args = &resolved;
    let (mut world, mut net, me) = build_match(args, &mut mods, None);
    let mut renderer = Renderer::new_with_quality(&gpu.device, &gpu.queue, format, w, h, &world, args.quality);
    renderer.set_theme(&gpu.queue, &world, args.theme);
    mods.apply_renderer(&mut renderer, &gpu.device, &gpu.queue, &world);
    println!("bullet styles: {}, custom vfx: {}", renderer.bullet_style_count(), renderer.vfx.custom_effects().count());
    for p in &mods.problems {
        eprintln!("mod problem: {p}");
    }
    let mod_lines = mods.lines();
    renderer.vfx.set_reduced(args.reduced);
    renderer.vfx.set_soak(args.particles);
    for k in &args.vfx_off {
        renderer.vfx.toggle(*k);
    }
    let mut visuals = Visuals::new();
    let mut flash_events = Vec::with_capacity(4096);
    // `--audio-dump`: mix the match offline, in sim time (one 120 Hz tick = 400 frames at 48 kHz).
    let mut audio = if args.audio_dump.is_some() { ss_audio::Audio::offline(48_000) } else { ss_audio::Audio::null() };
    audio.set_arena(world.map.size.x);
    audio.set_volumes(ss_audio::Volumes::default());
    let mut cues = sound::Cues::default();
    let mut pcm: Vec<f32> = Vec::new();
    let mut tick_buf = vec![0.0f32; 800];
    let mut bots: Vec<Bot> = (0..ss_sim::MAX_PLAYERS as u64).map(|i| Bot::new(args.seed ^ (i + 1))).collect();
    let mut vclock = 0u64;
    // `--screen NAME`: draw a front-end screen over the frame (the match behind is the demo, or paused for `pause`).
    let set = settings::Settings { colorblind: args.colorblind, player_tags: args.tags, hud_scale: args.hud_scale, ..Default::default() };
    let mut front = frontend::Front::new(&set).with_rules(args.ruleset);
    front.set_card_catalog(&mods.set.cards, &mods.packs());
    let screen = args.screen.as_deref().map(|n| match n {
        "rules" => frontend::Screen::Rules,
        "rules-advanced" | "advanced" => frontend::Screen::Advanced,
        "packs" | "card-packs" => frontend::Screen::Packs,
        "rules-mode" => frontend::Screen::RulesPage(frontend::RulesPage::Mode),
        "rules-match" => frontend::Screen::RulesPage(frontend::RulesPage::Match),
        "rules-teams" => frontend::Screen::RulesPage(frontend::RulesPage::Teams),
        "rules-draft" => frontend::Screen::RulesPage(frontend::RulesPage::Draft),
        "rules-handicap" => frontend::Screen::RulesPage(frontend::RulesPage::Handicap),
        "rules-laws" => frontend::Screen::RulesPage(frontend::RulesPage::Laws),
        "rules-tuning" => frontend::Screen::RulesPage(frontend::RulesPage::Tuning),
        "presets" => frontend::Screen::Presets,
        "cards" | "card-pool" => frontend::Screen::CardPool,
        "local" => frontend::Screen::Local,
        "online" => frontend::Screen::Online,
        "lobby" => frontend::Screen::Lobby,
        "settings" => frontend::Screen::Settings,
        "audio" => frontend::Screen::Audio,
        "video" => frontend::Screen::Video,
        "access" | "accessibility" => frontend::Screen::Access,
        "controls" => frontend::Screen::Controls,
        "mods" => frontend::Screen::Mods,
        "pause" => frontend::Screen::Pause,
        "sandbox" => frontend::Screen::Sandbox,
        _ => frontend::Screen::Main,
    });
    let mut creator = (args.screen.as_deref() == Some("creator")).then(|| {
        let mut c = creator::Creator::new(looks::Wardrobe::default());
        c.load_template(3);
        c.select(Some(2));
        c
    });
    if let Some(s) = screen
        && creator.is_none()
    {
        front.open(s);
    }
    if args.looks || creator.is_some() {
        for (i, look) in renderer.avatar.looks.iter_mut().enumerate().take(ss_sim::MAX_PLAYERS) {
            *look = Some(looks::bot_look(args.seed, i));
        }
    }
    let fake_pads: [(usize, String); 0] = [];
    let maps = mods.map_names();
    let mut lobby_lines = vec!["HOSTING FOR 2 PLAYERS ON PORT 7777".to_string(), "1 / 2 JOINED".into()];
    lobby_lines.extend(frontend::rules_summary(&args.ruleset));
    let demo = screen.is_some_and(|s| s != frontend::Screen::Pause);
    let hud_opts =
        hud::HudOpts { scale: set.hud_mult(), tags: args.tags, hidden: demo, mod_problems: mods.problems.len(), touch: args.touch };
    let net_lines: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
    let capture = Capture::new(&gpu, w, h, format);
    let mut perf = hud::PerfStats::default();
    let mut menu = hud::MenuAnim::default();
    perf.sim_ticks = 1;
    let mut line = String::new();
    let adapter = gpu.adapter_name();
    let t0 = Instant::now();
    let mut sim_s = 0.0f64;
    let mut ticks_done = 0u32;

    let live_ticks = (args.shot_frames as u32 * 2).min(args.ticks);
    let pre = args.ticks - live_ticks;
    let mut step = |world: &mut World, renderer: &mut Renderer, visuals: &mut Visuals, sim_s: &mut f64| {
        let ts = Instant::now();
        if let Some(n) = net.as_mut() {
            // Virtual clock: the simulated link runs in sim time, not wall time.
            vclock += 1;
            let now = vclock * 1000 / 120;
            let input = bots[me].think(world, me);
            let present = world.tick + 1;
            let mut sinks = Sinks { visuals, renderer, audio: &mut audio, scratch: &mut flash_events, legacy: args.legacy_flashes };
            n.tick_at(now, world, input, &mut |_, ev| feed_visuals(&mut sinks, present, ev));
            *net_lines.borrow_mut() = n.lines();
        } else {
            let n = world.players.len().min(ss_sim::MAX_PLAYERS);
            let mut inputs = [ss_sim::PlayerInput::default(); ss_sim::MAX_PLAYERS];
            for (i, slot) in inputs.iter_mut().enumerate().take(n) {
                *slot = bots[i].think(world, i);
            }
            world.step(&inputs[..n]);
            let mut sinks = Sinks { visuals, renderer, audio: &mut audio, scratch: &mut flash_events, legacy: args.legacy_flashes };
            feed_visuals(&mut sinks, world.tick, world.visuals.as_slice());
            world.visuals.clear();
        }
        *sim_s += ts.elapsed().as_secs_f64();
        if audio.offline_rate().is_some() {
            cues.observe(world, &mut audio, false);
            audio.update(ss_core::time::DT);
            audio.render_offline(&mut tick_buf);
            pcm.extend_from_slice(&tick_buf);
        }
        visuals.update(ss_core::time::DT, world);
        for &(pos, owner) in &visuals.spawned {
            renderer.vfx.on_spawn(pos, owner);
        }
    };

    let seen_map = std::cell::Cell::new(ss_sim::world::NO_MAP);
    let mut frame = |renderer: &mut Renderer,
                     world: &World,
                     visuals: &Visuals,
                     perf: &mut hud::PerfStats,
                     alpha: f32,
                     copy: bool|
     -> Result<f32, Box<dyn std::error::Error>> {
        if world.map_index != seen_map.replace(world.map_index) {
            renderer.set_map(&gpu.device, &gpu.queue, world);
        }
        renderer.refresh_palette(&gpu.queue, world);
        let mut all = mod_lines.clone();
        all.extend(net_lines.borrow().iter().cloned());
        if let Some(page) = args.card_gallery {
            hud::card_gallery(renderer, world, page);
        } else if let Some((first, taken)) = args.card_hand {
            hud::card_hand(renderer, world, first, taken);
        } else {
            hud::build(
                renderer,
                world,
                perf,
                &mut menu,
                1.0 / 60.0,
                alpha,
                args.stress.is_some() || args.net.is_some(),
                &adapter,
                &all,
                &mut line,
                hud_opts,
            );
        }
        if front.active() {
            // `--screen sandbox`: player 0's cards (`--cards0`) as the sandbox target.
            let sb_view = frontend::SandboxView {
                target: 0,
                players: world.players.len(),
                me: 0,
                opponent_bot: false,
                invincible: true,
                drafts: false,
                held: world.players[0].cards.iter().filter_map(|&c| world.cards.get(c).map(|c| c.id.clone())).collect(),
            };
            let ctx = frontend::Ctx {
                pads: &fake_pads,
                maps: &maps,
                mod_lines: &mod_lines,
                steam: false,
                steam_note: "STEAM LOBBIES NEED A STEAM BUILD WITH THE STEAM CLIENT RUNNING",
                online_match: false,
                lobby_lines: &lobby_lines,
                themes: &Theme::NAMES,
                gamepad_note: None,
                held_cards: &[],
                steam_lobby: false,
                sandbox: (screen == Some(frontend::Screen::Sandbox)).then_some(&sb_view),
                touch: args.touch,
            };
            let mut set = set.clone();
            front.update(&[], "", None, &mut set, &ctx, 1.0 / 60.0);
            front.draw(renderer, &set, &ctx, !demo, &mut line);
        }
        if let Some(c) = creator.as_mut() {
            let (w, h) = renderer.size();
            let f = creator::Frame {
                pointer: creator::Pointer { pos: glam::Vec2::new(w as f32 * 0.42, h as f32 * 0.3), ..Default::default() },
                actions: &[],
                typed: "",
                dt: 1.0 / 60.0,
                text_mult: set.hud_mult(),
            };
            c.frame(renderer, &f);
        }
        if args.touch && !front.active() {
            // A sample of the touchscreen controls: a thumb on each stick.
            let lay = touch::Layout::new((w, h));
            let mut t = touch::Touch::default();
            let u = lay.h;
            t.start(1, glam::Vec2::new(0.3 * u, 0.75 * u), &lay);
            t.moved(1, glam::Vec2::new(0.3 * u + 0.1 * u, 0.75 * u - 0.03 * u));
            t.start(2, glam::Vec2::new(lay.w - 0.3 * u, 0.75 * u), &lay);
            t.moved(2, glam::Vec2::new(lay.w - 0.3 * u - 0.08 * u, 0.75 * u - 0.08 * u));
            t.draw(renderer, &lay);
        }
        let tr = Instant::now();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        renderer.render(&gpu.device, &gpu.queue, &mut enc, &capture.view, world, visuals, alpha);
        if copy {
            capture.copy(&mut enc);
        }
        gpu.queue.submit([enc.finish()]);
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        let ms = tr.elapsed().as_secs_f32() * 1e3;
        perf.gpu_ms = Some(ms);
        perf.render_ms = ms;
        perf.frame_ms = ms;
        perf.fps = 1000.0 / ms.max(0.001);
        Ok(ms)
    };

    // Pre-roll (optionally until a phase is reached).
    let reached = |w: &World| match args.until.as_deref() {
        Some("pick") => matches!(w.phase, ss_sim::world::RoundPhase::Picking(_)),
        Some("vote") => matches!(w.phase, ss_sim::world::RoundPhase::Voting(_)),
        Some("match") => matches!(w.phase, ss_sim::world::RoundPhase::MatchOver { .. }),
        _ => false,
    };
    let pre = if args.until.is_some() { 120 * 60 * 15 } else { pre };
    for i in 0..pre {
        if reached(&world) {
            break;
        }
        step(&mut world, &mut renderer, &mut visuals, &mut sim_s);
        renderer.vfx.update(ss_core::time::DT, 0.0);
        ticks_done += 1;
        if i % 30 == 29 {
            perf.sim_ms = (sim_s * 1e3 / ticks_done.max(1) as f64) as f32;
            frame(&mut renderer, &world, &visuals, &mut perf, 1.0, false)?;
        }
    }
    // Live frames at 60 fps (2 ticks each); with `--shot-frames 0` just two final frames.
    let frames = args.shot_frames.max(2);
    let mut gpu_ms = 0.0;
    let save = |path: &str| -> Result<(), Box<dyn std::error::Error>> {
        let px = capture.read_rgba(&gpu);
        let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&px)?;
        Ok(())
    };
    let sequence = path.contains("{n}");
    for f in 0..frames {
        if args.shot_frames > 0 {
            for _ in 0..2 {
                step(&mut world, &mut renderer, &mut visuals, &mut sim_s);
                ticks_done += 1;
            }
            renderer.vfx.update(1.0 / 60.0, 0.0);
        }
        perf.sim_ms = (sim_s * 1e3 / ticks_done.max(1) as f64) as f32;
        gpu_ms = frame(&mut renderer, &world, &visuals, &mut perf, 1.0, sequence || f + 1 == frames)?;
        if sequence {
            save(&path.replace("{n}", &format!("{f:04}")))?;
        }
    }
    if let Some(path) = &args.audio_dump {
        ss_audio::write_wav(std::path::Path::new(path), 48_000, &pcm)?;
        let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let rms = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32).sqrt();
        println!("wrote {path}: {:.1} s, peak {peak:.3}, rms {rms:.4}", pcm.len() as f32 / 96_000.0);
        println!("{}", audio.line());
    }
    if !sequence {
        save(path)?;
    }
    let v = &renderer.vfx;
    println!(
        "wrote {path}: {w}x{h}, adapter {adapter}, {} ticks in {:.2}s (sim {:.3} ms/tick avg), {} projectiles, last frame (submit+wait) {:.1} ms, {} draws",
        ticks_done,
        t0.elapsed().as_secs_f32(),
        perf.sim_ms,
        world.projectiles.len(),
        gpu_ms,
        renderer.stats.draw_calls
    );
    println!(
        "vfx: quality {} (capacity {}), ~live particles {}, trauma {:.2}, scale {:.2}, dedup rejected {}",
        v.quality.name(),
        v.params.particle_capacity,
        v.live_estimate(),
        v.juice.trauma(),
        v.budget.scale(),
        v.dedupe.rejected
    );
    Ok(())
}

pub(crate) fn random_seed() -> u64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0x5eed, |d| d.as_nanos() as u64)
}

/// `--workshop-upload DIR`: validate the mod, then create / update its Workshop item.
fn workshop_upload(platform: &mut dyn ss_platform::Platform, dir: &std::path::Path, note: &str) -> i32 {
    let manifest = match ss_mods::read_manifest(dir) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("workshop: {e}");
            return 1;
        }
    };
    // Refuse to publish a mod that doesn't load cleanly on its own.
    let set = ss_mods::load(&[dir.to_path_buf()], ss_sim::cards::CardPool::builtin());
    if !set.errors.is_empty() || set.mods.len() != 1 {
        eprintln!("workshop: {} does not load cleanly:", dir.display());
        for e in &set.errors {
            eprintln!("  {e}");
        }
        return 1;
    }
    let info = &set.mods[0];
    let mut tags = vec!["Mod".to_string()];
    for (n, t) in [(info.cards, "Cards"), (info.maps, "Maps"), (info.vfx, "VFX"), (info.shaders, "Shaders"), (info.scripts, "Scripts")] {
        if n > 0 {
            tags.push(t.to_string());
        }
    }
    let description =
        if manifest.description.is_empty() { format!("{} for Stackshot.", manifest.name) } else { manifest.description.clone() };
    let metadata = format!("{}@{}", manifest.id, manifest.version);
    let item = ss_platform::WorkshopItem {
        dir,
        existing: manifest.workshop_id,
        title: &manifest.name,
        description: &description,
        tags: &tags,
        metadata: &metadata,
        change_note: note,
    };
    println!("workshop: publishing {} {} ({})", manifest.id, manifest.version, tags.join(", "));
    match platform.upload_workshop(&item, &mut |line| println!("  {line}")) {
        Ok(id) => {
            if manifest.workshop_id != Some(id)
                && let Err(e) = ss_mods::set_workshop_id(dir, id)
            {
                eprintln!("workshop: uploaded as {id} but could not update mod.toml: {e}");
                return 1;
            }
            println!("workshop: done: https://steamcommunity.com/sharedfiles/filedetails/?id={id}");
            0
        }
        Err(e) => {
            eprintln!("workshop: {e}");
            1
        }
    }
}

/// The window's event loop. On Linux under Steam the window is X11 (XWayland on a
/// Wayland desktop): the Steam overlay (Shift+Tab: invites, "Join Game", chat) only
/// draws over X11 windows, so a native Wayland window would silently lose it.
/// `STACKSHOT_WAYLAND=1` keeps native Wayland; without a `DISPLAY` there is no choice.
fn event_loop(steam: bool) -> EventLoop<app::UserEvent> {
    #[cfg(target_os = "linux")]
    if force_x11(steam, std::env::var_os("DISPLAY").is_some(), std::env::var_os("STACKSHOT_WAYLAND").is_some()) {
        use winit::platform::x11::EventLoopBuilderExtX11;
        match EventLoop::<app::UserEvent>::with_user_event().with_x11().build() {
            Ok(el) => {
                println!("window: X11 (for the Steam overlay)");
                return el;
            }
            Err(e) => eprintln!("window: X11 unavailable ({e}); the Steam overlay may not show"),
        }
    }
    let _ = steam;
    EventLoop::<app::UserEvent>::with_user_event().build().expect("event loop")
}

/// Use X11 instead of native Wayland: running with Steam, an X server (or XWayland) is there, not overridden.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn force_x11(steam: bool, display: bool, wayland_override: bool) -> bool {
    steam && display && !wayland_override
}

fn main() {
    #[cfg(target_arch = "wasm32")]
    web::init();
    let args = parse_args();
    if let Some(path) = args.shot.clone() {
        if let Err(e) = headless_shot(&args, &path) {
            eprintln!("headless shot failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    // Platform services (Steam in a `--features steam` build, else offline).
    let (init, msg) = ss_platform::init(!args.no_steam);
    println!("{msg}");
    let mut platform = match init {
        ss_platform::Init::Ready(p) => p,
        ss_platform::Init::Restart => return, // Steam relaunches us
    };
    if let Some(dir) = args.workshop_upload.clone() {
        std::process::exit(workshop_upload(&mut *platform, &dir, &args.change_note));
    }
    let first_run = !settings::has_saved(settings::Settings::FILE);
    let mut settings = settings::Settings::load();
    if first_run && app::is_touch_device() {
        // A phone: bigger text and a lighter VFX preset until the player chooses.
        settings.hud_scale = 1;
        settings.quality = "medium".into();
    }
    let mut args = args;
    merge_settings(&mut args, &mut settings);
    ss_core::profile::start();
    let event_loop = event_loop(platform.online_services());
    // `--host` / `--join` run the lobby inside the window (the menu's lobby screen), like the menu does.
    let app = app::App::new(args, platform, settings, event_loop.create_proxy());
    run(event_loop, app);
}

#[cfg(not(target_arch = "wasm32"))]
fn run(event_loop: EventLoop<app::UserEvent>, mut app: app::App) {
    event_loop.run_app(&mut app).expect("run app");
}

/// The browser drives the loop: `spawn_app` returns at once and the page keeps the game alive.
#[cfg(target_arch = "wasm32")]
fn run(event_loop: EventLoop<app::UserEvent>, app: app::App) {
    use winit::platform::web::EventLoopExtWebSys;
    event_loop.spawn_app(app);
}
