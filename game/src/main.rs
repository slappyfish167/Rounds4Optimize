//! Stackshot: an original round-based arena shooter.
//!
//! Usage:
//!   stackshot                       play (keyboard + mouse vs bot)
//!   stackshot --bots                watch two bots
//!   stackshot --stress 50000        stress scene (chaos projectiles, invulnerable players)
//!   stackshot --novsync             uncapped frame rate
//!   stackshot --theme ice           map skin: slate-pink (default), ice, sand   [T cycles]
//!   stackshot --shot out.png [--ticks 600] [--size 1920x1080] [--shot-frames 24]   headless screenshot
//!   stackshot --quality low|medium|high|insane      VFX quality preset (F4 cycles at runtime)
//!   stackshot --particles 1000000                   particle soak test (keeps ~N particles alive)
//!   stackshot --vfx-off lights,decals,distortion,particles,shake   disable effect categories (A/B costs)
//!   stackshot --legacy-flashes                      also feed wall-impact events to the CPU flash system
//!   stackshot --host [PORT] [--players N]           host a rollback netplay match (default port 7777)
//!   stackshot --join HOST:PORT                      join one (mod set, sim version and initial state are verified)
//!   stackshot --net-sim LAT[,JITTER[,LOSS]]         bot opponent in this process over a simulated lossy network
//!   stackshot --net-delay TICKS                     input delay in 120 Hz ticks (default 3)
//!   stackshot --steam-host [N]                      Steam lobby for N players; friends are invited via the overlay
//!   stackshot --steam-join LOBBY_ID                 join a Steam lobby (Steam also passes +connect_lobby ID)
//!   stackshot --workshop-upload DIR [--change-note TEXT]   publish / update a mod folder on the Steam Workshop
//!   stackshot --no-steam                            skip Steam even in a Steam build; --fullscreen for borderless fullscreen
//!
//! Controls: A/D move, W/Space jump, mouse aim, LMB fire, RMB/S tap = parry / hold = block, Shift/E ability, F3 overlay, T theme,
//! F4 quality preset, F5 reduced shake/flash mode, F6-F9 toggle decals/lights/distortion/particles, Esc quit.

mod editor;
mod hud;
mod mods;
mod netplay;
mod platform_glue;
mod sound;

use std::sync::Arc;
use std::time::Instant;

use glam::Vec2;
use ss_core::dmath;
use ss_core::time::FixedTimestep;
use ss_render::capture::Capture;
use ss_render::color::Theme;
use ss_render::{Gpu, Renderer, Visuals, WindowSurface};
use ss_sim::bot::Bot;
use ss_sim::events::{VisualEvent, VisualKind};
use ss_sim::{PlayerInput, SimConfig, StressConfig, World, button};
use ss_vfx::{Quality, SliderKind};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

#[derive(Clone, Debug)]
struct Args {
    bots: bool,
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
    /// No audio device (silent).
    mute: bool,
    /// Headless: also mix the match's audio offline and write it as a WAV.
    audio_dump: Option<String>,
}

fn parse_args() -> Args {
    let mut a = Args {
        bots: false,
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
        mute: false,
        audio_dump: None,
    };
    let mut it = std::env::args().skip(1).peekable();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--bots" => a.bots = true,
            "--novsync" => a.vsync = false,
            "--stress" => a.stress = it.next().and_then(|v| v.parse().ok()).or(Some(50_000)),
            "--shot" => a.shot = it.next(),
            "--theme" => {
                let name = it.next().unwrap_or_default();
                match Theme::by_name(&name) {
                    Some(t) => a.theme = t,
                    None => eprintln!("unknown theme {name:?}; try slate-pink, ice or sand"),
                }
            }
            "--ticks" => a.ticks = it.next().and_then(|v| v.parse().ok()).unwrap_or(600),
            "--quit-after" => a.quit_after = it.next().and_then(|v| v.parse().ok()),
            "--quality" => match it.next().as_deref().and_then(Quality::parse) {
                Some(q) => a.quality = q,
                None => eprintln!("--quality expects low|medium|high|insane"),
            },
            "--until" => a.until = it.next(),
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
            "--players" => a.players = it.next().and_then(|v| v.parse().ok()).unwrap_or(2u8).clamp(2, 4),
            "--net-delay" => a.net_delay = it.next().and_then(|v| v.parse().ok()).unwrap_or(3u32).min(12),
            "--no-steam" => a.no_steam = true,
            "--fullscreen" => a.fullscreen = true,
            "--steam-host" => {
                let n = it.next_if(|v| v.parse::<u8>().is_ok()).and_then(|v| v.parse().ok()).unwrap_or(2u8);
                a.steam_host = Some(n.clamp(2, 4));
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
            "-h" | "--help" => {
                println!("{}", include_str!("main.rs").lines().take(16).collect::<Vec<_>>().join("\n"));
                std::process::exit(0);
            }
            other => eprintln!("unknown argument: {other}"),
        }
    }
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
            a.seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x5eed, |d| d.as_nanos() as u64);
        }
    }
    a
}

fn load_mods(args: &Args) -> mods::ModRuntime {
    load_mods_with(args, &[])
}

/// Mod roots: `--mods` (or ./mods) plus installed Steam Workshop items.
fn load_mods_with(args: &Args, workshop: &[std::path::PathBuf]) -> mods::ModRuntime {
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
    make_world_spec(args, mods, 2, args.seed, args.map.as_deref(), false)
}

/// Build the match world. Netplay passes the host's players/seed/map; debug options
/// (`--cards*`, `--law`, `--stress`) are single-player only.
fn make_world_spec(args: &Args, mods: &mut mods::ModRuntime, players: u8, seed: u64, map_name: Option<&str>, net: bool) -> World {
    let map = match map_name {
        Some(name) => mods.map_named(name).unwrap_or_else(|| {
            eprintln!("unknown map {name:?}; available: {}", mods.map_names().join(", "));
            ss_sim::map::Map::foundry()
        }),
        None => ss_sim::map::Map::foundry(),
    };
    let mut w = World::new(SimConfig {
        seed,
        players,
        stress: if net { None } else { args.stress.map(|target| StressConfig { target, rate: 4_000, invulnerable: true }) },
        cards: mods.set.cards.clone(),
        map,
        ..Default::default()
    });
    mods.attach(&mut w);
    if net {
        if let Some(h) = w.script_host.as_mut() {
            h.set_sticky_disable(false);
        }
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

type NetBoot = (Box<dyn ss_net::Transport>, u8, ss_net::lobby::Setup);

/// Build the world and (for netplay) the session. `boot` is the finished lobby.
fn build_match(args: &Args, mods: &mut mods::ModRuntime, boot: Option<NetBoot>) -> (World, Option<netplay::NetPlay>, usize) {
    match (&args.net, boot) {
        (Some(netplay::NetMode::Sim { players, link }), _) => {
            let world = make_world_spec(args, mods, *players, args.seed, args.map.as_deref(), true);
            let remote = (1..*players).map(|_| make_world_spec(args, mods, *players, args.seed, args.map.as_deref(), true)).collect();
            let net = netplay::NetPlay::simulated(*players, *link, args.net_delay, remote, &world);
            (world, Some(net), 0)
        }
        (Some(_), Some((transport, me, setup))) => {
            let world = make_world_spec(args, mods, setup.players, setup.seed, Some(&setup.map), true);
            let net = netplay::NetPlay::from_transport(transport, me, &setup, &world);
            (world, Some(net), me as usize)
        }
        _ => (make_world(args, mods), None, 0),
    }
}

/// Local keyboard + mouse state for player 0.
#[derive(Default)]
struct LocalInput {
    left: bool,
    right: bool,
    jump: bool,
    fire: bool,
    block: bool,
    ability: bool,
    cursor: Vec2,
}

impl LocalInput {
    fn to_input(&self, world: &World, r: &Renderer, me: usize) -> PlayerInput {
        let p = &world.players[me.min(world.players.len() - 1)];
        let target = r.screen_to_world(world, self.cursor);
        let dir = dmath::normalize_or(target - p.pos, p.aim);
        let mut b = 0;
        if self.jump {
            b |= button::JUMP;
        }
        if self.fire {
            b |= button::FIRE;
        }
        if self.block {
            b |= button::BLOCK;
        }
        if self.ability {
            b |= button::ABILITY;
        }
        PlayerInput { move_x: self.right as i8 - self.left as i8, buttons: b, aim: dmath::dir_to_aim(dir), ..Default::default() }
            .with_cursor(target, world.map.size)
    }
}

struct Game {
    window: Arc<Window>,
    gpu: Gpu,
    surface: WindowSurface,
    renderer: Renderer,
    world: World,
    visuals: Visuals,
    bots: Vec<Bot>,
    /// Netplay session (None = local match vs bot).
    net: Option<netplay::NetPlay>,
    /// Index of the player this machine controls.
    me: usize,
    timestep: FixedTimestep,
    local: LocalInput,
    perf: hud::PerfStats,
    menu: hud::MenuAnim,
    arch_version: u32,
    show_perf: bool,
    last: Instant,
    started: Instant,
    frames: u64,
    line: String,
    adapter: String,
    /// Scratch for the flash system's event view (wall impacts are handled by VFX particles).
    flash_events: Vec<VisualEvent>,
    legacy_flashes: bool,
    mods: mods::ModRuntime,
    mod_lines: Vec<String>,
    dev: bool,
    editor: Option<editor::Editor>,
    shift: bool,
    /// Steam / offline platform services.
    glue: platform_glue::Glue,
    requests: Vec<platform_glue::Request>,
    args: Args,
    audio: ss_audio::Audio,
    cues: sound::Cues,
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
struct Sinks<'a> {
    visuals: &'a mut Visuals,
    renderer: &'a mut Renderer,
    audio: &'a mut ss_audio::Audio,
    scratch: &'a mut Vec<VisualEvent>,
    legacy: bool,
}

fn feed_visuals(k: &mut Sinks, present: u64, events: &[VisualEvent]) {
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

impl Game {
    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64();
        self.last = now;
        let mut ticks = self.timestep.advance(dt);
        let human = !self.bot_controlled();
        // Platform: callbacks, lobby progress, invites, presence, stats.
        let mut reqs = std::mem::take(&mut self.requests);
        self.glue.frame(&self.world, self.me, self.net.is_some(), self.mods.set.hash, &mut reqs);
        for r in reqs.drain(..) {
            self.handle_request(r);
        }
        self.requests = reqs;
        // Offline: the Steam overlay pauses the match (netplay can't pause).
        if self.net.is_none() && self.glue.overlay_active() {
            ticks = 0;
        }
        // Dev mode: hot-reload mods when their files change.
        if self.dev && self.mods.changed() {
            self.mods.reload(&mut self.world, &mut self.renderer, &self.gpu.device, &self.gpu.queue);
            self.mod_lines = self.mods.lines();
            if let Some(ed) = self.editor.as_mut() {
                ed.refresh(&self.renderer);
            }
            self.perf.toast(format!("MODS RELOADED ({} problem(s))", self.mods.problems.len()));
        }
        let editing = self.editor.is_some();
        let t0 = Instant::now();
        for _ in 0..ticks {
            let idle = PlayerInput::default();
            if let Some(net) = self.net.as_mut() {
                // Netplay: our input goes to the rollback session, which simulates (and
                // re-simulates) the world and hands every tick's visuals through dedupe.
                let input = if human {
                    self.local.to_input(&self.world, &self.renderer, self.me)
                } else {
                    self.bots[self.me].think(&self.world, self.me)
                };
                let present = self.world.tick + 1;
                let glue = &mut self.glue;
                let mut sinks = Sinks {
                    visuals: &mut self.visuals,
                    renderer: &mut self.renderer,
                    audio: &mut self.audio,
                    scratch: &mut self.flash_events,
                    legacy: self.legacy_flashes,
                };
                net.tick(&mut self.world, input, &mut |w, ev| {
                    feed_visuals(&mut sinks, present, ev);
                    glue.observe(w);
                });
                // Achievements only count frames whose inputs everyone has confirmed.
                glue.commit(net.sess.confirmed_frame() as u64);
                continue;
            }
            let p0 = if editing {
                idle
            } else if human {
                self.local.to_input(&self.world, &self.renderer, 0)
            } else {
                self.bots[0].think(&self.world, 0)
            };
            let p1 = if editing { idle } else { self.bots[1].think(&self.world, 1) };
            self.world.step(&[p0, p1]);
            let mut sinks = Sinks {
                visuals: &mut self.visuals,
                renderer: &mut self.renderer,
                audio: &mut self.audio,
                scratch: &mut self.flash_events,
                legacy: self.legacy_flashes,
            };
            feed_visuals(&mut sinks, self.world.tick, self.world.visuals.as_slice());
            self.world.visuals.clear();
            self.glue.observe(&self.world);
            self.glue.commit(self.world.tick);
        }
        let sim_ms = t0.elapsed().as_secs_f32() * 1e3;
        self.cues.observe(&self.world, &mut self.audio);
        self.audio.update(dt as f32);
        self.visuals.update(dt as f32, &self.world);
        // VFX budget scaler: GPU time when timestamp queries exist, else CPU frame time.
        let sample_ms = self.perf.gpu_ms.unwrap_or(dt as f32 * 1e3);
        self.renderer.vfx.update(dt as f32, sample_ms);

        let t1 = Instant::now();
        if self.world.archetype_version != self.arch_version {
            self.arch_version = self.world.archetype_version;
            self.renderer.refresh_palette(&self.gpu.queue, &self.world);
        }
        if let Some(ed) = self.editor.as_mut() {
            ed.update(&mut self.renderer, dt as f32, self.world.map.size * 0.5);
        }
        let alpha = self.timestep.alpha();
        let mut lines = self.mod_lines.clone();
        lines.push(self.audio.line());
        lines.extend(self.glue.lines());
        if let Some(n) = &self.net {
            lines.extend(n.lines());
        }
        let overlay: &[String] = &lines;
        if let Some(e) = self.net.as_ref().and_then(|n| n.ended.clone()) {
            self.perf.toast(e); // re-armed every frame: stays up until quit
        } else if let Some(b) = self.glue.banner() {
            self.perf.toast(b.to_string());
        }
        hud::build(
            &mut self.renderer,
            &self.world,
            &self.perf,
            &mut self.menu,
            dt as f32,
            alpha,
            self.show_perf,
            &self.adapter,
            overlay,
            &mut self.line,
        );
        if let Some(ed) = self.editor.as_mut() {
            ed.draw(&mut self.renderer, &mut self.line);
        }
        let frame = match self.surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                let size = self.window.inner_size();
                self.surface.resize(&self.gpu, size.width, size.height);
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        self.renderer.render(&self.gpu.device, &self.gpu.queue, &mut enc, &view, &self.world, &self.visuals, self.timestep.alpha());
        self.gpu.queue.submit([enc.finish()]);
        if let Some(t) = self.renderer.timer.as_mut() {
            t.after_submit();
            self.perf.gpu_ms = t.poll(&self.gpu.device);
        }
        self.window.pre_present_notify();
        self.gpu.queue.present(frame);
        let render_ms = t1.elapsed().as_secs_f32() * 1e3;
        self.perf.frame(dt as f32 * 1e3, sim_ms, ticks, render_ms);
        self.frames += 1;
    }

    fn bot_controlled(&self) -> bool {
        std::env::args().any(|a| a == "--bots")
    }

    fn handle_request(&mut self, r: platform_glue::Request) {
        use platform_glue::Request;
        match r {
            Request::Toast(t) => self.perf.toast(t),
            Request::Check(setup) => {
                let sum = make_world_spec(&self.args, &mut self.mods, setup.players, setup.seed, Some(&setup.map), true).checksum();
                if let Err(e) = self.glue.confirm(sum) {
                    self.perf.toast(format!("CAN'T JOIN: {}", e.to_uppercase()));
                }
            }
            Request::Start { transport, me, setup } => self.start_online(transport, me, &setup),
            Request::ReloadMods { lobby } => {
                let dirs = self.glue.p.workshop_dirs();
                self.mods = load_mods_with(&self.args, &dirs);
                self.mod_lines = self.mods.lines();
                self.world = make_world(&self.args, &mut self.mods);
                self.rebuild_renderer();
                self.glue.rejoin(lobby, self.mods.set.hash);
                self.perf.toast("WORKSHOP MODS INSTALLED: REJOINING".into());
            }
        }
    }

    /// Switch from practice to the online match the lobby just started.
    fn start_online(&mut self, transport: Box<dyn ss_net::Transport>, me: u8, setup: &ss_net::lobby::Setup) {
        let world = make_world_spec(&self.args, &mut self.mods, setup.players, setup.seed, Some(&setup.map), true);
        self.net = Some(netplay::NetPlay::from_transport(transport, me, setup, &world));
        self.world = world;
        self.me = me as usize;
        self.timestep = FixedTimestep::default();
        self.rebuild_renderer();
        self.glue.retarget(&self.world, self.me, true);
        self.perf.toast(format!("ONLINE MATCH: YOU ARE PLAYER {}", me + 1));
    }

    /// The renderer holds map geometry and arena-sized VFX state: rebuild it for a new world.
    fn rebuild_renderer(&mut self) {
        let size = self.window.inner_size();
        let theme = self.renderer.theme;
        let mut r = Renderer::new_with_quality(
            &self.gpu.device,
            &self.gpu.queue,
            self.surface.config.format,
            size.width.max(1),
            size.height.max(1),
            &self.world,
            self.args.quality,
        );
        r.set_theme(&self.gpu.queue, &self.world, theme);
        self.mods.apply_renderer(&mut r, &self.gpu.device, &self.gpu.queue, &self.world);
        r.vfx.set_reduced(self.renderer.vfx.reduced());
        r.timer = self.renderer.timer.take();
        self.renderer = r;
        self.visuals = Visuals::new();
        self.arch_version = u32::MAX;
    }
}

struct App {
    args: Args,
    game: Option<Game>,
    mods: Option<mods::ModRuntime>,
    net_boot: Option<NetBoot>,
    platform: Option<Box<dyn ss_platform::Platform>>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.game.is_some() {
            return;
        }
        let platform = self.platform.take().unwrap_or_else(|| Box::<ss_platform::Offline>::default());
        let mut attrs = Window::default_attributes().with_title("Stackshot").with_inner_size(winit::dpi::LogicalSize::new(1600.0, 900.0));
        // Steam Deck (or --fullscreen): borderless fullscreen at the native resolution.
        if self.args.fullscreen || platform.steam_deck() {
            attrs = attrs.with_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
        }
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        let instance = Gpu::instance(Some(Box::new(el.owned_display_handle())));
        let surface = WindowSurface::create(&instance, window.clone()).expect("surface");
        let gpu = pollster::block_on(Gpu::new(instance, Some(&surface))).expect("gpu");
        let size = window.inner_size();
        let surface = WindowSurface::configure(&gpu, surface, size.width, size.height, self.args.vsync).expect("configure surface");
        let mut mods = self.mods.take().unwrap_or_else(|| load_mods_with(&self.args, &platform.workshop_dirs()));
        let (world, net, me) = build_match(&self.args, &mut mods, self.net_boot.take());
        let mut renderer =
            Renderer::new_with_quality(&gpu.device, &gpu.queue, surface.config.format, size.width, size.height, &world, self.args.quality);
        renderer.set_theme(&gpu.queue, &world, self.args.theme);
        mods.apply_renderer(&mut renderer, &gpu.device, &gpu.queue, &world);
        for p in &mods.problems {
            eprintln!("mod problem: {p}");
        }
        renderer.vfx.set_reduced(self.args.reduced);
        renderer.vfx.set_soak(self.args.particles);
        for k in &self.args.vfx_off {
            renderer.vfx.toggle(*k);
        }
        if gpu.timestamps {
            renderer.timer = Some(ss_render::timer::GpuTimer::new(&gpu.device, &gpu.queue));
        }
        let adapter = gpu.adapter_name();
        println!("adapter: {adapter}, surface {:?} {:?}", surface.config.format, surface.config.present_mode);
        let mut audio = if self.args.mute { ss_audio::Audio::null() } else { ss_audio::Audio::open() };
        audio.set_arena(world.map.size.x);
        audio.set_volumes(ss_audio::Volumes::default());
        println!("audio: {}", audio.description);
        self.game = Some(Game {
            window,
            gpu,
            surface,
            renderer,
            world,
            visuals: Visuals::new(),
            bots: (0..4).map(|i| Bot::new(self.args.seed ^ (i + 1))).collect(),
            net,
            me,
            timestep: FixedTimestep::default(),
            local: LocalInput::default(),
            perf: hud::PerfStats::default(),
            menu: hud::MenuAnim::default(),
            arch_version: u32::MAX,
            show_perf: self.args.stress.is_some(),
            last: Instant::now(),
            started: Instant::now(),
            frames: 0,
            line: String::with_capacity(1024),
            adapter,
            flash_events: Vec::with_capacity(4096),
            legacy_flashes: self.args.legacy_flashes,
            mod_lines: mods.lines(),
            mods,
            dev: self.args.dev,
            editor: None,
            shift: false,
            glue: platform_glue::Glue::new(platform),
            requests: Vec::new(),
            args: self.args.clone(),
            audio,
            cues: sound::Cues::default(),
        });
        if let Some(g) = self.game.as_mut() {
            // Achievements: only for a human playing a normal match.
            let a = &self.args;
            let fair = a.stress.is_none()
                && !a.vfx_editor
                && a.particles.is_none()
                && a.cards.iter().all(|c| c.is_empty())
                && a.law.is_none()
                && !a.bots;
            if fair {
                g.glue.track(&g.world, g.me, g.net.is_some(), ss_sim::cards::CardPool::builtin().len());
            }
            // Steam lobbies: host one (practice vs bot until friends arrive), or join one.
            if let Some(players) = a.steam_host {
                let mut setup = ss_net::lobby::Setup {
                    seed: if a.seed_set { a.seed } else { random_seed() },
                    players,
                    input_delay: a.net_delay,
                    map: a.map.clone().unwrap_or_else(|| "Foundry".into()),
                    initial_checksum: 0,
                };
                setup.initial_checksum = make_world_spec(a, &mut g.mods, setup.players, setup.seed, Some(&setup.map), true).checksum();
                let ws = g.mods.set.workshop_ids();
                if let Err(e) = g.glue.host(setup, g.mods.set.hash, ws) {
                    eprintln!("{e}");
                    g.perf.toast(e.to_uppercase());
                }
            } else if let Some(id) = a.steam_join.or_else(|| g.glue.p.launch_lobby()) {
                g.glue.join(id, g.mods.set.hash);
            }
        }
        if self.args.vfx_editor
            && let Some(g) = self.game.as_mut()
        {
            g.editor = Some(editor::Editor::new(&g.renderer, self.args.vfx_out.clone()));
            g.show_perf = false;
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(g) = self.game.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                g.surface.resize(&g.gpu, s.width, s.height);
                g.renderer.resize(&g.gpu.device, s.width.max(1), s.height.max(1));
            }
            WindowEvent::RedrawRequested => {
                g.frame();
                if let Some(q) = self.args.quit_after {
                    let secs = g.started.elapsed().as_secs_f32();
                    if secs >= q {
                        println!(
                            "ran {:.1}s: {} frames ({:.1} fps avg), sim {:.3} ms/tick, gpu {}, projectiles {}, score {}-{}",
                            secs,
                            g.frames,
                            g.frames as f32 / secs,
                            g.perf.sim_ms,
                            g.perf.gpu_ms.map_or("n/a".to_string(), |v| format!("{v:.2} ms")),
                            g.world.projectiles.len(),
                            g.world.players[0].score,
                            g.world.players[1].score
                        );
                        el.exit();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => g.local.cursor = Vec2::new(position.x as f32, position.y as f32),
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                match button {
                    MouseButton::Left => g.local.fire = down,
                    MouseButton::Right => g.local.block = down,
                    _ => {}
                }
            }
            WindowEvent::ModifiersChanged(m) => g.shift = m.state().shift_key(),
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if let (Some(ed), PhysicalKey::Code(code)) = (g.editor.as_mut(), event.physical_key)
                    && down
                    && !matches!(code, KeyCode::Escape | KeyCode::F3 | KeyCode::F4 | KeyCode::F5)
                {
                    ed.key(&mut g.renderer, &g.gpu.queue, code, g.shift);
                    return;
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    match code {
                        KeyCode::KeyA | KeyCode::ArrowLeft => g.local.left = down,
                        KeyCode::KeyD | KeyCode::ArrowRight => g.local.right = down,
                        KeyCode::KeyW | KeyCode::Space | KeyCode::ArrowUp => g.local.jump = down,
                        KeyCode::KeyS => g.local.block = down,
                        KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::KeyE => g.local.ability = down,
                        KeyCode::F3 if down && !event.repeat => g.show_perf = !g.show_perf,
                        KeyCode::KeyT if down && !event.repeat => {
                            let next = g.renderer.theme.next();
                            g.renderer.set_theme(&g.gpu.queue, &g.world, next);
                        }
                        KeyCode::F4 if down && !event.repeat => {
                            let q = g.renderer.vfx.cycle_quality();
                            g.perf.toast(format!("VFX QUALITY: {}", q.name().to_uppercase()));
                        }
                        KeyCode::F5 if down && !event.repeat => {
                            let on = !g.renderer.vfx.reduced();
                            g.renderer.vfx.set_reduced(on);
                            g.perf.toast(format!("REDUCED SHAKE/FLASH: {}", if on { "ON" } else { "OFF" }));
                        }
                        KeyCode::F6 | KeyCode::F7 | KeyCode::F8 | KeyCode::F9 if down && !event.repeat => {
                            let (kind, name) = match code {
                                KeyCode::F6 => (SliderKind::Decals, "DECALS"),
                                KeyCode::F7 => (SliderKind::Lights, "LIGHTS"),
                                KeyCode::F8 => (SliderKind::Distortion, "DISTORTION"),
                                _ => (SliderKind::Particles, "PARTICLES"),
                            };
                            let v = g.renderer.vfx.toggle(kind);
                            g.perf.toast(format!("{name}: {}", if v > 0.0 { "ON" } else { "OFF" }));
                        }
                        KeyCode::Escape => el.exit(),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(g) = &self.game {
            g.window.request_redraw();
        }
    }
}

/// Headless: simulate with bots and render offscreen frames, then save a PNG.
///
/// The first `ticks - 2 * shot_frames` ticks are a quiet pre-roll (a frame is
/// still rendered every 30 ticks so decals and particles accumulate); the last
/// `shot_frames` frames run at 60 fps (2 sim ticks each) so explosions are
/// captured mid-flight. `--shot-frames 0` renders just two frames after the sim.
fn headless_shot(args: &Args, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let instance = Gpu::instance(None);
    let gpu = pollster::block_on(Gpu::new(instance, None))?;
    let (w, h) = args.size;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut mods = load_mods(args);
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
    let mut bots = [Bot::new(args.seed ^ 1), Bot::new(args.seed ^ 2)];
    let mut vclock = 0u64;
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
            let inputs = [bots[0].think(world, 0), bots[1].think(world, 1)];
            world.step(&inputs);
            let mut sinks = Sinks { visuals, renderer, audio: &mut audio, scratch: &mut flash_events, legacy: args.legacy_flashes };
            feed_visuals(&mut sinks, world.tick, world.visuals.as_slice());
            world.visuals.clear();
        }
        *sim_s += ts.elapsed().as_secs_f64();
        if audio.offline_rate().is_some() {
            cues.observe(world, &mut audio);
            audio.update(ss_core::time::DT);
            audio.render_offline(&mut tick_buf);
            pcm.extend_from_slice(&tick_buf);
        }
        visuals.update(ss_core::time::DT, world);
    };

    let mut frame = |renderer: &mut Renderer,
                     world: &World,
                     visuals: &Visuals,
                     perf: &mut hud::PerfStats,
                     alpha: f32,
                     copy: bool|
     -> Result<f32, Box<dyn std::error::Error>> {
        renderer.refresh_palette(&gpu.queue, world);
        let mut all = mod_lines.clone();
        all.extend(net_lines.borrow().iter().cloned());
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
        );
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
    for f in 0..frames {
        if args.shot_frames > 0 {
            for _ in 0..2 {
                step(&mut world, &mut renderer, &mut visuals, &mut sim_s);
                ticks_done += 1;
            }
            renderer.vfx.update(1.0 / 60.0, 0.0);
        }
        perf.sim_ms = (sim_s * 1e3 / ticks_done.max(1) as f64) as f32;
        gpu_ms = frame(&mut renderer, &world, &visuals, &mut perf, 1.0, f + 1 == frames)?;
    }
    if let Some(path) = &args.audio_dump {
        ss_audio::write_wav(std::path::Path::new(path), 48_000, &pcm)?;
        let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let rms = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32).sqrt();
        println!("wrote {path}: {:.1} s, peak {peak:.3}, rms {rms:.4}", pcm.len() as f32 / 96_000.0);
        println!("{}", audio.line());
    }
    let px = capture.read_rgba(&gpu);
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&px)?;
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

fn random_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x5eed, |d| d.as_nanos() as u64)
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

fn main() {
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
    let event_loop = EventLoop::new().expect("event loop");
    // Netplay: load mods now (the lobby verifies the mod-set hash) and run the lobby before the window opens.
    let mut mods = None;
    let mut net_boot = None;
    if matches!(args.net, Some(netplay::NetMode::Host { .. } | netplay::NetMode::Join { .. })) {
        let mut m = load_mods_with(&args, &platform.workshop_dirs());
        let mode = args.net.clone().unwrap();
        let make_setup = || ss_net::lobby::Setup {
            seed: args.seed,
            players: 2,
            input_delay: args.net_delay,
            map: args.map.clone().unwrap_or_else(|| "Foundry".to_string()),
            initial_checksum: 0,
        };
        let hash = m.set.hash;
        let mut check = |s: &ss_net::lobby::Setup| make_world_spec(&args, &mut m, s.players, s.seed, Some(&s.map), true).checksum();
        match netplay::lobby(&mode, hash, &make_setup, &mut check) {
            Ok(b) => net_boot = Some(b),
            Err(e) => {
                eprintln!("netplay: {e}");
                std::process::exit(1);
            }
        }
        mods = Some(m);
    }
    let mut app = App { args, game: None, mods, net_boot, platform: Some(platform) };
    event_loop.run_app(&mut app).expect("run app");
}
