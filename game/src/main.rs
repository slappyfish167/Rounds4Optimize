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
//!
//! Controls: A/D move, W/Space jump, mouse aim, LMB fire, RMB/S tap = parry / hold = block, Shift/E ability, F3 overlay, T theme,
//! F4 quality preset, F5 reduced shake/flash mode, F6-F9 toggle decals/lights/distortion/particles, Esc quit.

mod editor;
mod hud;
mod mods;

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
    };
    let mut it = std::env::args().skip(1);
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
            "--seed" => a.seed = it.next().and_then(|v| v.parse().ok()).unwrap_or(a.seed),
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
    a
}

fn load_mods(args: &Args) -> mods::ModRuntime {
    if args.no_mods {
        return mods::ModRuntime::none();
    }
    let roots = if args.mods.is_empty() {
        let d = std::path::PathBuf::from("mods");
        if d.is_dir() { vec![d] } else { Vec::new() }
    } else {
        args.mods.clone()
    };
    let m = mods::ModRuntime::load(roots);
    m.print();
    m
}

fn make_world(args: &Args, mods: &mut mods::ModRuntime) -> World {
    let map = match &args.map {
        Some(name) => mods.map_named(name).unwrap_or_else(|| {
            eprintln!("unknown map {name:?}; available: {}", mods.map_names().join(", "));
            ss_sim::map::Map::foundry()
        }),
        None => ss_sim::map::Map::foundry(),
    };
    let mut w = World::new(SimConfig {
        seed: args.seed,
        players: 2,
        stress: args.stress.map(|target| StressConfig { target, rate: 4_000, invulnerable: true }),
        cards: mods.set.cards.clone(),
        map,
        ..Default::default()
    });
    mods.attach(&mut w);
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
    fn to_input(&self, world: &World, r: &Renderer) -> PlayerInput {
        let p = &world.players[0];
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
    bots: [Bot; 2],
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
}

/// Feed one tick's visual events to the cosmetic systems.
///
/// * VFX (GPU particles, decals, lights, shockwaves, juice) gets every event.
/// * The CPU flash system (`Visuals`) keeps hits, kills, blocks, muzzle, land and
///   jump, but not wall impacts / fizzles: those are the highest-volume events and
///   are now covered by spark particles + lights + decals, so flashes would double
///   them. `--legacy-flashes` restores the old behaviour.
fn feed_visuals(visuals: &mut Visuals, renderer: &mut Renderer, scratch: &mut Vec<VisualEvent>, legacy: bool, events: &[VisualEvent]) {
    renderer.vfx.consume(events);
    if legacy {
        visuals.consume(events);
    } else {
        scratch.clear();
        scratch.extend(events.iter().copied().filter(|e| !matches!(e.kind, VisualKind::Impact | VisualKind::Fizzle)));
        visuals.consume(scratch);
    }
}

impl Game {
    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64();
        self.last = now;
        let ticks = self.timestep.advance(dt);
        let human = !self.bot_controlled();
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
            let p0 = if editing {
                idle
            } else if human {
                self.local.to_input(&self.world, &self.renderer)
            } else {
                self.bots[0].think(&self.world, 0)
            };
            let p1 = if editing { idle } else { self.bots[1].think(&self.world, 1) };
            self.world.step(&[p0, p1]);
            feed_visuals(&mut self.visuals, &mut self.renderer, &mut self.flash_events, self.legacy_flashes, self.world.visuals.as_slice());
            self.world.visuals.clear();
        }
        let sim_ms = t0.elapsed().as_secs_f32() * 1e3;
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
        hud::build(
            &mut self.renderer,
            &self.world,
            &self.perf,
            &mut self.menu,
            dt as f32,
            alpha,
            self.show_perf,
            &self.adapter,
            &self.mod_lines,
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
}

struct App {
    args: Args,
    game: Option<Game>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.game.is_some() {
            return;
        }
        let attrs = Window::default_attributes().with_title("Stackshot").with_inner_size(winit::dpi::LogicalSize::new(1600.0, 900.0));
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        let instance = Gpu::instance(Some(Box::new(el.owned_display_handle())));
        let surface = WindowSurface::create(&instance, window.clone()).expect("surface");
        let gpu = pollster::block_on(Gpu::new(instance, Some(&surface))).expect("gpu");
        let size = window.inner_size();
        let surface = WindowSurface::configure(&gpu, surface, size.width, size.height, self.args.vsync).expect("configure surface");
        let mut mods = load_mods(&self.args);
        let world = make_world(&self.args, &mut mods);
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
        self.game = Some(Game {
            window,
            gpu,
            surface,
            renderer,
            world,
            visuals: Visuals::new(),
            bots: [Bot::new(self.args.seed ^ 1), Bot::new(self.args.seed ^ 2)],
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
        });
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
    let mut world = make_world(args, &mut mods);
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
    let mut bots = [Bot::new(args.seed ^ 1), Bot::new(args.seed ^ 2)];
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
        let inputs = [bots[0].think(world, 0), bots[1].think(world, 1)];
        world.step(&inputs);
        *sim_s += ts.elapsed().as_secs_f64();
        feed_visuals(visuals, renderer, &mut flash_events, args.legacy_flashes, world.visuals.as_slice());
        world.visuals.clear();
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
        hud::build(renderer, world, perf, &mut menu, 1.0 / 60.0, alpha, args.stress.is_some(), &adapter, &mod_lines, &mut line);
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

fn main() {
    let args = parse_args();
    if let Some(path) = args.shot.clone() {
        if let Err(e) = headless_shot(&args, &path) {
            eprintln!("headless shot failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    let event_loop = EventLoop::new().expect("event loop");
    let mut app = App { args, game: None };
    event_loop.run_app(&mut app).expect("run app");
}
