//! The windowed game: front end, local and online matches, input routing,
//! settings, audio and the platform layer around one `World`.
//!
//! There is always a world. Behind the main menu it is an all-bot "attract"
//! match (HUD hidden); a local match maps each player to a keyboard, a
//! gamepad or a bot; online, our player is the device that last drove the menu.

use std::sync::Arc;
use web_time::Instant;

use ss_core::time::FixedTimestep;
use ss_net::lobby::{Client, ClientStatus, Host, HostStatus, Route, Setup, check_players};
use ss_render::color::{Style, Theme};
use ss_render::{Gpu, Renderer, Visuals, WindowSurface};
use ss_sim::bot::{Bot, Difficulty};
use ss_sim::card_filter::CardGroup;
use ss_sim::events::VisualEvent;
use ss_sim::ruleset::LawMode;
use ss_sim::world::RoundPhase;
use ss_sim::{CardFilter, MAX_PLAYERS, PlayerInput, Ruleset, World};
use ss_vfx::{Quality, SliderKind};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::frontend::{Cmd, Ctx, Front, SandboxCmd, SandboxView, Screen, SlotChoice};
use crate::input::{Action, Input, Source};
use crate::settings::Settings;
use crate::touch::{Layout, Swipe};
use crate::{
    Args, NetBoot, Sinks, editor, feed_visuals, hud, load_mods_with, make_world_filtered, make_world_spec, mods, netplay, platform_glue,
    random_seed, sound,
};

/// Who drives a sim player on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Keyboard,
    Pad(usize),
    Bot,
    /// Sandbox target dummy: stands still while fighting (a bot still drafts / votes for it).
    Dummy,
}

impl Control {
    /// A person on this machine drives it.
    fn human(self) -> bool {
        matches!(self, Control::Keyboard | Control::Pad(_))
    }

    fn from_source(s: Source) -> Self {
        match s {
            Source::Pad(p) => Control::Pad(p),
            _ => Control::Keyboard,
        }
    }
}

/// Sandbox match state (offline only; the world is rebuilt without it for any other match).
#[derive(Clone, Copy, Debug)]
struct Sandbox {
    /// Player that gets the cards.
    target: usize,
    /// Invincible players (bit per index), mirrored into `World::invincible` every frame.
    invincible: u32,
    drafts: bool,
}

/// Every card group off: the draft is skipped (cards given directly ignore the filter).
fn no_draft_filter() -> CardFilter {
    let mut f = CardFilter::default();
    for g in CardGroup::all() {
        f.set_group(g, false);
    }
    f
}

/// A plain-UDP lobby in progress (polled every frame; never blocks the window).
enum UdpLobby {
    Host {
        host: Option<Host>,
        setup: Setup,
        port: u16,
        players: u8,
    },
    /// `rules`: the host's rules once welcomed (shown read-only).
    Join {
        client: Option<Client>,
        addr: String,
        started: Instant,
        rules: Option<ss_sim::Ruleset>,
    },
}

pub struct Game {
    window: Arc<Window>,
    gpu: Gpu,
    surface: WindowSurface,
    /// Fraction of the window's pixels the game renders at (the browser upscales the rest).
    render_scale: f32,
    /// Browsers only start audio after a tap: the device is opened on the first one.
    audio_pending: bool,
    /// `--offscreen`: the target frames are drawn into instead of the window's surface.
    offscreen: Option<wgpu::Texture>,
    /// Offscreen frames submitted but not yet finished (there is no present to throttle them).
    offscreen_inflight: Arc<std::sync::atomic::AtomicU32>,
    /// A card (or law) the player tapped: the sim only knows left / right / take, so we step to it.
    pick_target: Option<usize>,
    pick_flip: bool,
    renderer: Renderer,
    world: World,
    visuals: Visuals,
    bots: Vec<Bot>,
    net: Option<netplay::NetPlay>,
    me: usize,
    controls: Vec<Control>,
    /// The device that last drove the menu: it plays quick and online matches.
    primary: Control,
    timestep: FixedTimestep,
    input: Input,
    perf: hud::PerfStats,
    menu: hud::MenuAnim,
    front: Front,
    settings: Settings,
    /// The world is the menu's demo match.
    attract: bool,
    pub quit: bool,
    arch_version: u32,
    show_perf: bool,
    last: Instant,
    pub started: Instant,
    pub frames: u64,
    line: String,
    adapter: String,
    flash_events: Vec<VisualEvent>,
    legacy_flashes: bool,
    mods: mods::ModRuntime,
    mod_lines: Vec<String>,
    dev: bool,
    editor: Option<editor::Editor>,
    shift: bool,
    glue: platform_glue::Glue,
    requests: Vec<platform_glue::Request>,
    args: Args,
    audio: ss_audio::Audio,
    cues: sound::Cues,
    udp: Option<UdpLobby>,
    lobby_lines: Vec<String>,
    pads: Vec<(usize, String)>,
    hp_last: [f32; MAX_PLAYERS],
    alive_last: [bool; MAX_PLAYERS],
    /// Saved characters (`characters.ron`).
    wardrobe: crate::looks::Wardrobe,
    creator_actions: Vec<Action>,
    /// The character creator, while it is open (over the main menu).
    creator: Option<crate::creator::Creator>,
    /// Looks the online lobby handed us, by player index (cosmetic, outside the sim).
    net_looks: Vec<Option<ss_render::avatar::Look>>,
    /// The map the renderer was built for (`World::map_index`; map rotation).
    map_index: u16,
    sandbox: Option<Sandbox>,
    /// What the sandbox screen shows (refreshed each frame while a menu is open).
    sandbox_view: SandboxView,
}

impl Game {
    /// Follow the window's size even if a resize event was missed (the browser fires them lazily, and
    /// the first one can land before the game exists).
    fn sync_size(&mut self) {
        let (w, h) = self.target_size(self.window.inner_size());
        if (w, h) != (self.surface.config.width, self.surface.config.height) {
            self.surface.resize(&self.gpu, w, h);
            self.renderer.resize(&self.gpu.device, w, h);
            if self.offscreen.is_some() {
                self.offscreen = Some(Self::make_offscreen(&self.gpu.device, self.surface.config.format, w, h));
            }
        }
    }

    pub fn frame(&mut self) {
        ss_core::zone!("frame");
        self.sync_size();
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64();
        self.last = now;
        let mut ticks = self.timestep.advance(dt);

        // Input devices and menus.
        for note in self.input.poll() {
            self.perf.toast(note);
        }
        if self.input.touch.take_pause() {
            self.input.push(Source::Mouse, Action::Pause);
        }
        if self.front.active() && self.input.touch.holding() {
            self.input.touch.release_all();
        }
        self.pads = self.input.pads.iter().map(|p| (p.id, p.name.clone())).collect();
        let actions = self.input.take_actions();
        if !actions.is_empty() && (self.args.trace_input || std::env::var_os("STACKSHOT_TRACE_INPUT").is_some()) {
            warn!("actions {actions:?} screen {:?}", self.front.screen());
        }
        if let Some(&(src, _)) = actions.last()
            && self.front.active()
        {
            self.primary = Control::from_source(src);
        }
        if self.creator.is_some() {
            // The creator runs (input + drawing) in `draw`, after the HUD is built.
            self.creator_actions = actions.iter().map(|(_, a)| *a).collect();
        } else if self.front.active() {
            let mouse = (self.input.mouse_moved || self.input.clicked).then_some((self.input.keys.cursor, self.input.clicked));
            let typed = std::mem::take(&mut self.input.typed);
            let maps = self.mods.map_names();
            let steam_note = "STEAM LOBBIES NEED A STEAM BUILD WITH THE STEAM CLIENT RUNNING";
            let held = self.held_card_ids();
            self.refresh_sandbox_view();
            let ctx = Ctx {
                pads: &self.pads,
                maps: &maps,
                mod_lines: &self.mod_lines,
                steam: self.glue.p.online_services(),
                steam_note,
                online_match: self.net.is_some(),
                lobby_lines: &self.lobby_lines,
                themes: &Theme::NAMES,
                gamepad_note: self.input.gilrs_error.as_deref(),
                held_cards: &held,
                steam_lobby: self.glue.in_lobby(),
                sandbox: self.sandbox.is_some().then_some(&self.sandbox_view),
                touch: self.input.touch.enabled,
            };
            let cmds = self.front.update(&actions, &typed, mouse, &mut self.settings, &ctx, dt as f32);
            for c in cmds {
                self.command(c);
            }
        } else if !self.attract && actions.iter().any(|(s, a)| *a == Action::Pause || (*a == Action::Back && *s == Source::Keyboard)) {
            self.input.keys.release();
            self.front.open(Screen::Pause);
            self.audio.ui(ss_audio::SoundId::UiConfirm);
        } else if self.sandbox.is_some() && actions.iter().any(|(_, a)| *a == Action::Cards) {
            // C on the keyboard, Select on a pad (B blocks in a match, so not Back).
            self.input.keys.release();
            self.front.open(Screen::Sandbox);
            self.audio.ui(ss_audio::SoundId::UiConfirm);
        }
        for s in self.front.sfx.drain(..) {
            self.audio.ui(s);
        }

        // Platform: callbacks, lobby progress, invites, presence, stats.
        let mut reqs = std::mem::take(&mut self.requests);
        self.glue.frame(&self.world, self.me, self.net.is_some(), &mut reqs);
        for r in reqs.drain(..) {
            self.handle_request(r);
        }
        self.requests = reqs;
        self.poll_udp();
        if self.front.screen() == Some(Screen::Lobby) && self.udp.is_none() {
            self.lobby_lines = self.glue.lines();
        }
        if let Some(sb) = &self.sandbox {
            self.world.invincible = sb.invincible;
        }
        // Offline matches pause under the pause menu and the Steam overlay (netplay can't pause).
        let paused = !self.attract && self.front.active();
        if self.net.is_none() && (paused || self.glue.overlay_active()) {
            ticks = 0;
        }
        if self.dev && self.mods.changed() {
            self.mods.reload(&mut self.world, &mut self.renderer, &self.gpu.device, &self.gpu.queue);
            self.mod_lines = self.mods.lines();
            if let Some(ed) = self.editor.as_mut() {
                ed.refresh(&self.renderer);
            }
            self.perf.toast(format!("MODS RELOADED ({} problem(s))", self.mods.problems.len()));
        }

        // Keep the menu's demo match light: bots stacking cards for minutes would
        // turn it into a stress test behind the menu.
        if self.attract && (self.world.round > 2 || self.world.projectiles.len() > 8_000) {
            self.reset_demo();
        }
        let t0 = Instant::now();
        self.simulate(ticks, paused);
        let sim_ms = t0.elapsed().as_secs_f32() * 1e3;
        self.cues.observe(&self.world, &mut self.audio, self.attract);
        self.audio.update(dt as f32);
        self.rumble();
        self.visuals.update(dt as f32, &self.world);
        for &(pos, owner) in &self.visuals.spawned {
            self.renderer.vfx.on_spawn(pos, owner);
        }
        let sample_ms = self.perf.gpu_ms.unwrap_or(dt as f32 * 1e3);
        self.renderer.vfx.update(dt as f32, sample_ms);

        let t1 = Instant::now();
        self.draw(dt as f32);
        let render_ms = t1.elapsed().as_secs_f32() * 1e3;
        self.perf.frame(dt as f32 * 1e3, sim_ms, ticks, render_ms);
        ss_core::plot!("sim ms/tick", self.perf.sim_ms);
        ss_core::plot!("projectiles", self.world.projectiles.len());
        ss_core::plot!("particles (est)", self.renderer.vfx.live_estimate());
        if let Some(g) = self.perf.gpu_ms {
            ss_core::plot!("gpu ms", g);
        }
        self.frames += 1;
        self.input.end_frame();
        ss_core::profile::frame_mark();
    }

    fn input_for(&mut self, i: usize, menu_open: bool) -> PlayerInput {
        if self.editor.is_some() {
            return PlayerInput::default();
        }
        let c = if self.attract { Control::Bot } else { self.controls.get(i).copied().unwrap_or(Control::Bot) };
        match c {
            Control::Bot => self.bots[i].think(&self.world, i),
            // The dummy stands still; drafts and votes still need someone to choose.
            Control::Dummy if self.world.phase == RoundPhase::Fighting => PlayerInput::default(),
            Control::Dummy => self.bots[i].think(&self.world, i),
            _ if menu_open => PlayerInput::default(),
            Control::Keyboard => {
                let base = self.input.keys.to_input(&self.world, &self.renderer, i);
                if !self.input.touch.enabled {
                    return base;
                }
                let lay = Layout::new(self.renderer.size());
                let assist = self.settings.aim_assist as f32 / 100.0;
                let merged = self.input.touch.merge(base, &self.world, i, &lay, assist);
                let out = self.touch_pick(i, merged);
                if self.args.trace_input && self.world.tick.is_multiple_of(30) && (out.move_x != 0 || out.buttons != 0) {
                    log!("touch input: move {} buttons {:#06b} aim {}", out.move_x, out.buttons, out.aim);
                }
                out
            }
            Control::Pad(p) => {
                let assist = self.settings.aim_assist as f32 / 100.0;
                self.input.pad_input(p, &self.world, i, assist)
            }
        }
    }

    fn simulate(&mut self, ticks: u32, menu_open: bool) {
        ss_core::zone!("simulate");
        let n = self.world.players.len();
        let mut inputs = [PlayerInput::default(); MAX_PLAYERS];
        for _ in 0..ticks {
            if self.net.is_some() {
                // Netplay: our input goes to the rollback session, which simulates (and
                // re-simulates) the world and hands every tick's visuals through dedupe.
                let input = self.input_for(self.me, menu_open);
                let present = self.world.tick + 1;
                let glue = &mut self.glue;
                let mut sinks = Sinks {
                    visuals: &mut self.visuals,
                    renderer: &mut self.renderer,
                    audio: &mut self.audio,
                    scratch: &mut self.flash_events,
                    legacy: self.legacy_flashes,
                };
                let net = self.net.as_mut().expect("checked");
                net.tick(&mut self.world, input, &mut |w, ev| {
                    feed_visuals(&mut sinks, present, ev);
                    glue.observe(w);
                });
                // Achievements only count frames whose inputs everyone has confirmed.
                glue.commit(net.sess.confirmed_frame() as u64);
                continue;
            }
            for (i, slot) in inputs.iter_mut().enumerate().take(n) {
                *slot = self.input_for(i, menu_open);
            }
            {
                ss_core::zone!("world.step");
                self.world.step(&inputs[..n]);
            }
            let mut sinks = Sinks {
                visuals: &mut self.visuals,
                renderer: &mut self.renderer,
                audio: &mut self.audio,
                scratch: &mut self.flash_events,
                legacy: self.legacy_flashes,
            };
            feed_visuals(&mut sinks, self.world.tick, self.world.visuals.as_slice());
            self.world.visuals.clear();
            if self.sandbox.is_some() && self.world.phase == RoundPhase::Fighting {
                // Endless: rounds restart forever (a match is won at `rounds_to_win`).
                for p in &mut self.world.players {
                    p.score = 0;
                }
                self.world.team_scores.fill(0);
            }
            self.glue.observe(&self.world);
            self.glue.commit(self.world.tick);
        }
    }

    /// Rumble the pads of local players who got hurt or died.
    fn rumble(&mut self) {
        for (i, p) in self.world.players.iter().enumerate().take(MAX_PLAYERS) {
            let was = (self.hp_last[i], self.alive_last[i]);
            self.hp_last[i] = p.hp;
            self.alive_last[i] = p.alive;
            let Some(Control::Pad(pad)) = self.controls.get(i).copied() else { continue };
            if self.attract || !self.settings.rumble {
                continue;
            }
            if was.1 && !p.alive {
                self.input.rumble(pad, 0.9, 350);
            } else if p.alive && p.hp < was.0 - 0.5 {
                let k = ((was.0 - p.hp) / p.max_hp.max(1.0)).min(1.0);
                self.input.rumble(pad, 0.25 + 0.6 * k, 120);
            }
        }
    }

    fn draw(&mut self, dt: f32) {
        ss_core::zone!("render");
        if self.world.map_index != self.map_index {
            self.map_index = self.world.map_index;
            self.renderer.set_map(&self.gpu.device, &self.gpu.queue, &self.world);
            self.audio.set_arena(self.world.map.size.x);
        }
        if self.world.archetype_version != self.arch_version {
            self.arch_version = self.world.archetype_version;
            self.renderer.refresh_palette(&self.gpu.queue, &self.world);
        }
        if let Some(ed) = self.editor.as_mut() {
            ed.update(&mut self.renderer, dt, self.world.map.size * 0.5);
        }
        let alpha = self.timestep.alpha();
        let mut lines = self.mod_lines.clone();
        lines.push(self.audio.line());
        lines.push(format!(
            "input: {} controller(s){}",
            self.pads.len(),
            self.input.gilrs_error.as_ref().map_or(String::new(), |e| format!(" ({e})"))
        ));
        lines.extend(self.glue.lines());
        if let Some(n) = &self.net {
            lines.extend(n.lines());
        }
        if let Some(e) = self.net.as_ref().and_then(|n| n.ended.clone()) {
            self.perf.toast(e);
        } else if let Some(b) = self.glue.banner() {
            self.perf.toast(b.to_string());
        }
        let opts = hud::HudOpts {
            scale: self.settings.hud_mult(),
            tags: self.settings.player_tags && !self.attract,
            hidden: self.attract,
            mod_problems: self.mods.problems.len(),
            touch: self.input.touch.enabled,
        };
        hud::build(
            &mut self.renderer,
            &self.world,
            &self.perf,
            &mut self.menu,
            dt,
            alpha,
            self.show_perf,
            &self.adapter,
            &lines,
            &mut self.line,
            opts,
        );
        if let Some(ed) = self.editor.as_mut() {
            ed.draw(&mut self.renderer, &mut self.line);
        }
        if let Some(c) = self.creator.as_mut() {
            let f = crate::creator::Frame {
                pointer: crate::creator::Pointer {
                    pos: self.input.keys.cursor,
                    down: self.input.mouse_down,
                    pressed: self.input.clicked,
                    wheel: self.input.wheel,
                },
                actions: &self.creator_actions,
                typed: &self.input.typed,
                dt,
                text_mult: self.settings.hud_mult(),
            };
            let out = c.frame(&mut self.renderer, &f);
            for s in c.sfx.drain(..) {
                self.audio.ui(s);
            }
            self.creator_actions.clear();
            if out == Some(crate::creator::Out::Done) {
                self.close_creator();
            }
        } else if self.front.active() {
            let maps = self.mods.map_names();
            let held = self.held_card_ids();
            let ctx = Ctx {
                pads: &self.pads,
                maps: &maps,
                mod_lines: &self.mod_lines,
                steam: self.glue.p.online_services(),
                steam_note: "STEAM LOBBIES NEED A STEAM BUILD WITH THE STEAM CLIENT RUNNING",
                online_match: self.net.is_some(),
                lobby_lines: &self.lobby_lines,
                themes: &Theme::NAMES,
                gamepad_note: self.input.gilrs_error.as_deref(),
                held_cards: &held,
                steam_lobby: self.glue.in_lobby(),
                sandbox: self.sandbox.is_some().then_some(&self.sandbox_view),
                touch: self.input.touch.enabled,
            };
            self.front.draw(&mut self.renderer, &self.settings, &ctx, !self.attract, &mut self.line);
        }
        if self.touch_playing() {
            let lay = Layout::new(self.renderer.size());
            self.input.touch.draw(&mut self.renderer, &lay);
        }
        // `--offscreen` (debugging, test rigs that can't present a canvas): render into a plain texture.
        let frame = if self.offscreen.is_some() {
            if self.offscreen_inflight.load(std::sync::atomic::Ordering::Relaxed) >= 2 {
                return;
            }
            None
        } else {
            let acquire = {
                ss_core::zone!("render: acquire surface");
                self.surface.surface.get_current_texture()
            };
            match acquire {
                wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => Some(f),
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    let (w, h) = self.target_size(self.window.inner_size());
                    self.surface.resize(&self.gpu, w, h);
                    return;
                }
                _ => return,
            }
        };
        let view = match (&frame, &self.offscreen) {
            (Some(f), _) => f.texture.create_view(&Default::default()),
            (None, Some(t)) => t.create_view(&Default::default()),
            (None, None) => return,
        };
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        self.renderer.render(&self.gpu.device, &self.gpu.queue, &mut enc, &view, &self.world, &self.visuals, alpha);
        {
            ss_core::zone!("render: submit");
            self.gpu.queue.submit([enc.finish()]);
        }
        if self.offscreen.is_some() {
            use std::sync::atomic::Ordering::Relaxed;
            let inflight = self.offscreen_inflight.clone();
            inflight.fetch_add(1, Relaxed);
            self.gpu.queue.on_submitted_work_done(move || {
                inflight.fetch_sub(1, Relaxed);
            });
        }
        if let Some(t) = self.renderer.timer.as_mut() {
            t.after_submit();
            self.perf.gpu_ms = t.poll(&self.gpu.device);
        }
        if let Some(frame) = frame {
            self.window.pre_present_notify();
            ss_core::zone!("render: present");
            self.gpu.queue.present(frame);
        }
    }

    /// The `--offscreen` render target for a `w` x `h` frame.
    fn make_offscreen(device: &wgpu::Device, format: wgpu::TextureFormat, w: u32, h: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    // ------------------------------------------------------------ menus -> game

    fn command(&mut self, c: Cmd) {
        if !matches!(c, Cmd::Apply) {
            log!("menu: {c:?}");
        }
        match c {
            Cmd::Quick(src) => {
                self.start_local(vec![Control::from_source(src), Control::Bot], None, Default::default(), &CardFilter::default())
            }
            Cmd::StartLocal => {
                let l = self.front.local.clone();
                let controls: Vec<Control> = l
                    .slots
                    .iter()
                    .filter_map(|s| match s {
                        SlotChoice::Off => None,
                        SlotChoice::Keyboard => Some(Control::Keyboard),
                        SlotChoice::Pad(p) => Some(Control::Pad(*p)),
                        SlotChoice::Bot => Some(Control::Bot),
                    })
                    .collect();
                let map = crate::frontend::resolve_map(l.map, &self.mods.map_names(), random_seed());
                let filter = self.front.card_filter.clone();
                self.start_local(controls, map, l.ruleset, &filter);
            }
            Cmd::HostUdp { port, players } => self.host_udp(port, players),
            Cmd::JoinUdp(addr) => self.join_udp(addr),
            Cmd::SteamHost(players) => self.steam_host(players),
            Cmd::SteamJoin(id) => {
                self.glue.join(id, self.mods.set.hash);
                self.lobby_lines = vec![format!("JOINING STEAM LOBBY {id}...")];
                self.front.open(Screen::Lobby);
            }
            Cmd::NetSim => {
                let link = netplay::parse_link("80,30,8").expect("valid link");
                self.start_netsim(2, link);
            }
            Cmd::CancelLobby => {
                self.udp = None;
                self.glue.leave();
                if self.front.screen() == Some(Screen::Lobby) {
                    self.front.reset_to(Screen::Online);
                }
                self.audio.ui(ss_audio::SoundId::UiBack);
            }
            Cmd::Resume => self.input.keys.release(),
            Cmd::QuitToMenu => self.enter_attract(),
            Cmd::Quit => self.quit = true,
            Cmd::Apply => self.apply_settings(),
            Cmd::Save => {
                self.apply_settings();
                if let Err(e) = self.settings.save() {
                    self.perf.toast(format!("COULD NOT SAVE SETTINGS: {}", e.to_uppercase()));
                }
            }
            Cmd::Characters => {
                self.creator = Some(crate::creator::Creator::new(self.wardrobe.clone()));
                self.input.mouse_down = false;
            }
            Cmd::SavePresets => {
                if let Err(e) = crate::settings::presets::save(&self.front.presets) {
                    self.perf.toast(format!("COULD NOT SAVE RULES PRESETS: {}", e.to_uppercase()));
                }
            }
            Cmd::ReloadMods => {
                self.reload_mods();
                self.enter_attract();
                self.front.open(Screen::Mods);
                self.perf.toast(format!("MODS RELOADED ({} problem(s))", self.mods.problems.len()));
            }
            Cmd::GiveCard(_) | Cmd::TakeCard(_) | Cmd::ClearCards => self.edit_my_cards(c),
            Cmd::Invite => {
                if let Some(why) = self.glue.invite() {
                    self.perf.toast(why);
                }
            }
            Cmd::Sandbox(c) => self.sandbox_cmd(c),
        }
    }

    /// Ids of the cards our player holds (the give-cards screen).
    fn held_card_ids(&self) -> Vec<String> {
        let w = &self.world;
        if self.attract {
            return Vec::new();
        }
        w.players.get(self.me).map_or_else(Vec::new, |p| p.cards.iter().filter_map(|&c| w.cards.get(c).map(|c| c.id.clone())).collect())
    }

    /// Give / take cards on our player (offline matches only: online every peer must
    /// simulate the same thing). Giving yourself cards turns achievements off.
    fn edit_my_cards(&mut self, c: Cmd) {
        if self.net.is_some() || self.attract || self.me >= self.world.players.len() {
            return;
        }
        let me = self.me;
        match c {
            Cmd::GiveCard(id) => match self.world.cards.index_of(&id) {
                Some(card) => {
                    self.world.give_card(me, card);
                    self.glue.untrack();
                }
                None => self.perf.toast(format!("NO CARD {}", id.to_uppercase())),
            },
            Cmd::TakeCard(id) => {
                if let Some(card) = self.world.cards.index_of(&id) {
                    self.world.take_card(me, card);
                }
            }
            Cmd::ClearCards => self.world.clear_cards(me),
            _ => {}
        }
    }

    /// Start a sandbox: the given device vs a target dummy, endless rounds, no drafts,
    /// invincible by default; cards come from the sandbox menu (C / Select).
    pub fn start_sandbox(&mut self, me: Control) {
        let mut rules = Ruleset {
            rounds_to_win: 20,
            law_mode: LawMode::Off,
            // Resetting the round keeps the arena you're testing in.
            map_rotation: false,
            wins_per_point: 1,
            ..Ruleset::default()
        };
        rules.validate();
        let map = self.args.map.clone().or_else(|| self.mods.map_names().get(self.front.local.map).cloned());
        self.start_local(vec![me, Control::Dummy], map, rules, &no_draft_filter());
        self.glue.untrack();
        self.sandbox = Some(Sandbox { target: self.me, invincible: 1 << self.me, drafts: false });
        self.world.invincible = 1 << self.me;
        let key = if matches!(me, Control::Pad(_)) { "SELECT" } else { "C" };
        self.perf.toast(format!("SANDBOX: PRESS {key} TO GIVE YOURSELF CARDS"));
        self.front.open(Screen::Sandbox);
    }

    fn refresh_sandbox_view(&mut self) {
        let Some(sb) = &self.sandbox else { return };
        let w = &self.world;
        let target = sb.target.min(w.players.len().saturating_sub(1));
        let v = &mut self.sandbox_view;
        v.target = target;
        v.players = w.players.len();
        v.me = self.me;
        v.opponent_bot = self.controls.iter().enumerate().any(|(i, c)| i != self.me && *c == Control::Bot);
        v.invincible = sb.invincible & (1 << target) != 0;
        v.drafts = sb.drafts;
        v.held.clear();
        if let Some(p) = w.players.get(target) {
            v.held.extend(p.cards.iter().filter_map(|&c| w.cards.get(c).map(|c| c.id.clone())));
        }
    }

    fn sandbox_cmd(&mut self, c: SandboxCmd) {
        if let SandboxCmd::Start(src) = c {
            self.start_sandbox(Control::from_source(src));
            return;
        }
        let Some(sb) = self.sandbox.as_mut() else { return };
        let n = self.world.players.len();
        let target = sb.target.min(n - 1);
        match c {
            SandboxCmd::Start(_) => {}
            SandboxCmd::Give(id) => match self.world.cards.index_of(&id) {
                Some(card) => self.world.give_card(target, card),
                None => self.perf.toast(format!("NO CARD {}", id.to_uppercase())),
            },
            SandboxCmd::Take(id) => {
                if let Some(card) = self.world.cards.index_of(&id) {
                    self.world.take_card(target, card);
                }
            }
            SandboxCmd::Clear => self.world.clear_cards(target),
            SandboxCmd::Target(d) => sb.target = (target as i32 + d).rem_euclid(n as i32) as usize,
            SandboxCmd::Opponent => {
                for (i, ctl) in self.controls.iter_mut().enumerate() {
                    if i != self.me {
                        *ctl = match *ctl {
                            Control::Dummy => Control::Bot,
                            Control::Bot => Control::Dummy,
                            other => other,
                        };
                    }
                }
            }
            SandboxCmd::Invincible => {
                sb.invincible ^= 1 << target;
                self.world.invincible = sb.invincible;
            }
            SandboxCmd::Drafts => {
                sb.drafts = !sb.drafts;
                let f = if sb.drafts { CardFilter::default() } else { no_draft_filter() };
                self.world.cards.set_filter(f);
            }
            SandboxCmd::ResetRound => {
                self.world.new_round();
                self.visuals = Visuals::new();
                self.input.keys.release();
            }
        }
        self.refresh_sandbox_view();
    }

    fn reload_mods(&mut self) {
        let dirs = self.glue.p.workshop_dirs();
        self.mods = load_mods_with(&self.args, &dirs);
        self.mod_lines = self.mods.lines();
        self.front.set_card_catalog(&self.mods.set.cards, &self.mods.packs());
    }

    /// Settings -> audio, renderer, window.
    pub fn apply_settings(&mut self) {
        let s = self.settings.clone();
        self.audio.set_volumes(s.volumes());
        let skill = Difficulty::from_index(s.bot_skill);
        for b in &mut self.bots {
            b.set_difficulty(skill);
        }
        if let Some(q) = Quality::parse(&s.quality)
            && q != self.renderer.vfx.quality
        {
            self.renderer.vfx.set_quality(q);
        }
        if let Some(t) = Theme::by_name(&s.theme)
            && t != self.renderer.theme
        {
            self.renderer.set_theme(&self.gpu.queue, &self.world, t);
        }
        // The browser build goes fullscreen from the page (a tap), not from a setting.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let fs = self.window.fullscreen().is_some();
            if fs != s.fullscreen {
                self.window.set_fullscreen(s.fullscreen.then_some(winit::window::Fullscreen::Borderless(None)));
            }
        }
        let mode = if s.vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync };
        if self.surface.config.present_mode != mode {
            self.surface.config.present_mode = mode;
            self.surface.surface.configure(&self.gpu.device, &self.surface.config);
        }
        self.apply_comfort();
        if Style::colorblind() != s.colorblind {
            Style::set_colorblind(s.colorblind);
            self.renderer.refresh_owner_colors(&self.gpu.queue, &self.world);
            self.visuals.refresh_colors();
        }
    }

    fn apply_comfort(&mut self) {
        let (shake, flash) = (self.settings.shake as f32 / 100.0, self.settings.flashes as f32 / 100.0);
        self.renderer.vfx.set_comfort(shake, flash);
        self.renderer.flash_scale = 0.2 + 0.8 * flash;
    }

    /// The menu with a bot-vs-bot demo match behind it.
    pub fn enter_attract(&mut self) {
        self.net = None;
        self.net_looks.clear();
        self.udp = None;
        self.glue.leave();
        self.glue.untrack();
        self.front.reset_to(Screen::Main);
        self.reset_demo();
    }

    /// A fresh bot-vs-bot demo world (the menu stays as it is).
    fn reset_demo(&mut self) {
        self.world = make_world_spec(&self.args, &mut self.mods, 2, random_seed(), None, &Default::default(), false, false);
        self.controls = vec![Control::Bot; 2];
        self.me = 0;
        self.attract = true;
        self.after_new_world();
    }

    fn after_new_world(&mut self) {
        self.sandbox = None;
        self.timestep = FixedTimestep::default();
        let skill = Difficulty::from_index(self.settings.bot_skill);
        self.bots = (0..MAX_PLAYERS as u64).map(|i| Bot::with_difficulty(random_seed() ^ (i + 1), skill)).collect();
        self.audio.stop_all();
        self.audio.set_arena(self.world.map.size.x);
        self.cues.reset();
        self.input.keys.release();
        self.hp_last = [0.0; MAX_PLAYERS];
        self.alive_last = [false; MAX_PLAYERS];
        self.rebuild_renderer();
        self.apply_looks();
    }

    /// Who wears what: local humans their saved characters (in slot order), bots a
    /// built-in look, online players the looks the lobby exchanged. Cosmetic only.
    fn apply_looks(&mut self) {
        let mut looks: [Option<ss_render::avatar::Look>; MAX_PLAYERS] = Default::default();
        let seed = random_seed();
        let online = self.net.is_some();
        let mut human = 0;
        for (i, slot) in looks.iter_mut().enumerate().take(self.world.players.len()) {
            let c = self.controls.get(i).copied().unwrap_or(Control::Bot);
            *slot = if online {
                match self.net_looks.get(i).cloned().flatten() {
                    Some(l) => Some(l),
                    None if i == self.me => self.wardrobe.look_for(0),
                    None => None,
                }
            } else if self.attract || c == Control::Bot {
                Some(crate::looks::bot_look(seed, i))
            } else {
                human += 1;
                self.wardrobe.look_for(human - 1)
            };
        }
        self.renderer.avatar.looks = looks;
    }

    /// Our character as a lobby blob (empty = the stock face).
    fn my_look(&self) -> Vec<u8> {
        self.wardrobe.look_for(0).map(|l| l.encode()).unwrap_or_default()
    }

    fn set_net_looks(&mut self, blobs: &[Vec<u8>]) {
        self.net_looks = blobs.iter().map(|b| ss_render::avatar::Look::decode(b)).collect();
    }

    fn close_creator(&mut self) {
        if let Some(c) = self.creator.take() {
            self.wardrobe = c.wardrobe.sanitized();
            if let Err(e) = self.wardrobe.save() {
                self.perf.toast(format!("COULD NOT SAVE CHARACTERS: {}", e.to_uppercase()));
            } else {
                self.perf.toast("CHARACTERS SAVED".into());
            }
            self.audio.ui(ss_audio::SoundId::UiBack);
            let look = self.my_look();
            self.glue.set_look(look);
            self.apply_looks();
        }
    }

    fn fair(&self) -> bool {
        let a = &self.args;
        a.stress.is_none()
            && !a.vfx_editor
            && a.particles.is_none()
            && a.cards.iter().all(|c| c.is_empty())
            && a.law.is_none()
            && crate::frontend::fair_rules(&self.world.ruleset)
    }

    pub fn start_local(&mut self, controls: Vec<Control>, map: Option<String>, ruleset: ss_sim::Ruleset, card_filter: &CardFilter) {
        let mut controls: Vec<Control> = controls.into_iter().take(MAX_PLAYERS).collect();
        // One player is solo practice (no opponents: give yourself cards from the pause menu).
        if controls.is_empty() {
            controls.push(Control::Keyboard);
        }
        let n = controls.len() as u8;
        self.net = None;
        self.udp = None;
        self.world = make_world_filtered(&self.args, &mut self.mods, n, random_seed(), map.as_deref(), &ruleset, false, false, card_filter);
        self.me = controls.iter().position(|c| c.human()).unwrap_or(0);
        // Only the people here vote on "keep playing" after the match (bots never agree).
        self.world.voters = controls.iter().enumerate().filter(|(_, c)| c.human()).fold(0, |m, (i, _)| m | 1 << i);
        self.controls = controls;
        self.attract = false;
        self.front.close();
        self.after_new_world();
        self.glue.untrack();
        if self.fair() && self.controls.iter().any(|c| c.human()) {
            self.glue.track(&self.world, self.me, false, ss_sim::cards::CardPool::builtin().len());
        }
        let humans = self.controls.iter().filter(|c| c.human()).count();
        let rs = &self.world.ruleset;
        let cards = if card_filter.is_empty() { String::new() } else { format!(", {}", card_filter.summary()) };
        match self.world.map.spawn_warning(n as usize) {
            _ if n == 1 => self.perf.toast("SOLO PRACTICE: PAUSE (ESC / START) > GIVE CARDS TO BUILD A DECK".into()),
            Some(w) => self.perf.toast(format!("! {}", w.to_uppercase())),
            None => self.perf.toast(format!(
                "{}: {} PLAYERS, {humans} HUMAN: FIRST TO {}{cards}",
                rs.mode.name().to_uppercase(),
                n,
                rs.rounds_to_win
            )),
        }
    }

    fn start_netsim(&mut self, players: u8, link: ss_net::transport::Link) {
        let seed = random_seed();
        let world = make_world_spec(&self.args, &mut self.mods, players, seed, None, &Default::default(), true, false);
        let remote = (1..players)
            .map(|_| make_world_spec(&self.args, &mut self.mods, players, seed, None, &Default::default(), true, false))
            .collect();
        self.net = Some(netplay::NetPlay::simulated(players, link, self.args.net_delay, remote, &world));
        let seed = random_seed();
        self.net_looks =
            (0..players as usize).map(|i| if i == 0 { self.wardrobe.look_for(0) } else { Some(crate::looks::bot_look(seed, i)) }).collect();
        self.world = world;
        self.me = 0;
        self.controls = vec![self.primary, Control::Bot];
        self.attract = false;
        self.front.close();
        self.after_new_world();
        self.perf.toast("NETCODE DEMO: BOT OVER 80 MS / 30 MS JITTER / 8% LOSS".into());
    }

    /// The map a hosted match uses: `--map`, else the host's menu choice (RANDOM rolls once here).
    fn host_map(&self) -> String {
        self.args.map.clone().unwrap_or_else(|| {
            crate::frontend::resolve_map(self.front.host_map, &self.mods.map_names(), random_seed()).unwrap_or_else(|| "Foundry".into())
        })
    }

    fn host_udp(&mut self, port: u16, players: u8) {
        if let Err(why) = check_players(players, Route::Udp) {
            warn!("cannot host: {why}");
            self.perf.toast(why.to_uppercase());
            return;
        }
        let mut setup = Setup {
            seed: if self.args.seed_set { self.args.seed } else { random_seed() },
            players,
            input_delay: self.args.net_delay,
            map: self.host_map(),
            ruleset: self.front.host_rules,
            initial_checksum: 0,
            card_filter: self.front.card_filter.clone(),
        };
        setup.initial_checksum = self.setup_world(&setup).checksum();
        match Host::new(&format!("0.0.0.0:{port}"), setup.clone(), self.mods.set.hash) {
            Ok(mut h) => {
                h.set_look(self.my_look());
                log!("hosting on {} for {players} players", h.local_addr());
                self.udp = Some(UdpLobby::Host { host: Some(h), setup, port, players });
                self.lobby_lines = vec![format!("HOSTING ON PORT {port}")];
                self.front.open(Screen::Lobby);
            }
            Err(e) => self.perf.toast(format!("CANNOT LISTEN ON PORT {port}: {e}").to_uppercase()),
        }
    }

    pub fn join_udp(&mut self, addr: String) {
        match Client::connect(&addr, self.mods.set.hash) {
            Ok(mut c) => {
                c.set_look(self.my_look());
                log!("joining {addr}...");
                self.udp = Some(UdpLobby::Join { client: Some(c), addr: addr.clone(), started: Instant::now(), rules: None });
                self.lobby_lines = vec![format!("JOINING {addr}...")];
                if self.front.screen() != Some(Screen::Lobby) {
                    self.front.open(Screen::Lobby);
                }
            }
            Err(e) => self.perf.toast(format!("CANNOT CONNECT TO {addr}: {e}").to_uppercase()),
        }
    }

    fn poll_udp(&mut self) {
        let Some(l) = self.udp.as_mut() else { return };
        let mut done: Option<NetBoot> = None;
        let mut fail: Option<String> = None;
        let mut net_looks: Vec<Vec<u8>> = Vec::new();
        match l {
            UdpLobby::Host { host, setup, port, players } => {
                let h = host.as_mut().expect("present until finished");
                match h.poll() {
                    HostStatus::Waiting { joined, needed } => {
                        let mut v = vec![format!("HOSTING FOR {players} PLAYERS ON PORT {port}"), format!("{joined} / {needed} JOINED")];
                        if let Some(ip) = lan_ip() {
                            v.push(format!("FRIENDS JOIN: {ip}:{port}"));
                        }
                        v.extend(crate::frontend::rules_summary(&setup.ruleset));
                        v.extend(h.rejected.iter().rev().take(3).map(|r| format!("! REFUSED: {r}")));
                        self.lobby_lines = v;
                    }
                    HostStatus::Ready => {
                        let h = host.take().expect("present");
                        net_looks = h.looks();
                        let (t, me) = h.finish();
                        done = Some((Box::new(t), me, setup.clone()));
                    }
                    HostStatus::Failed(e) => fail = Some(e),
                }
            }
            UdpLobby::Join { client, addr, started, rules } => {
                let c = client.as_mut().expect("present until finished");
                match c.poll() {
                    ClientStatus::Welcomed(i, setup) => {
                        *rules = Some(setup.ruleset);
                        self.lobby_lines =
                            vec![format!("WELCOME: YOU ARE PLAYER {} OF {}", i + 1, setup.players), "CHECKING MATCH DATA...".into()];
                        self.lobby_lines.extend(crate::frontend::rules_summary(&setup.ruleset));
                        if !setup.card_filter.is_empty() {
                            self.lobby_lines.push(setup.card_filter.summary().to_uppercase());
                        }
                        let sum = crate::net_world(&self.args, &mut self.mods, &setup).checksum();
                        if let Err(e) = c.confirm(sum) {
                            fail = Some(e);
                        }
                    }
                    ClientStatus::Rejected(why) => fail = Some(format!("refused: {why}")),
                    ClientStatus::Ready => match client.take().and_then(|c| {
                        net_looks = c.looks();
                        c.finish()
                    }) {
                        Some((t, me, setup)) => done = Some((Box::new(t), me, setup)),
                        None => fail = Some("lobby ended without a roster".into()),
                    },
                    ClientStatus::Connecting | ClientStatus::Waiting => {
                        if started.elapsed().as_secs() > 60 {
                            fail = Some("timed out waiting for the host".into());
                        } else {
                            self.lobby_lines = vec![format!("JOINING {addr}..."), "WAITING FOR THE HOST".into()];
                            if let Some(r) = rules {
                                self.lobby_lines.push("HOST'S RULES (READ-ONLY):".into());
                                self.lobby_lines.extend(crate::frontend::rules_summary(r));
                            }
                        }
                    }
                }
            }
        }
        if let Some(e) = fail {
            warn!("netplay: {e}");
            self.udp = None;
            self.lobby_lines = vec![format!("! {e}")];
            self.perf.toast(format!("NETPLAY: {e}").to_uppercase());
        } else if let Some((t, me, setup)) = done {
            self.udp = None;
            self.set_net_looks(&net_looks);
            self.start_online(t, me, &setup);
        }
    }

    fn steam_host(&mut self, players: u8) {
        if !self.glue.p.online_services() {
            self.perf.toast("STEAM IS NOT RUNNING".into());
            return;
        }
        if let Err(why) = check_players(players, Route::SteamRelay) {
            self.perf.toast(why.to_uppercase());
            return;
        }
        // Practice against a bot until friends arrive; the online match starts then.
        let primary = self.primary;
        self.start_local(vec![primary, Control::Bot], None, Default::default(), &CardFilter::default());
        let a = &self.args;
        let mut setup = Setup {
            seed: if a.seed_set { a.seed } else { random_seed() },
            players,
            input_delay: a.net_delay,
            map: self.host_map(),
            ruleset: self.front.host_rules,
            initial_checksum: 0,
            card_filter: self.front.card_filter.clone(),
        };
        setup.initial_checksum = self.setup_world(&setup).checksum();
        let ws = self.mods.set.workshop_ids();
        if let Err(e) = self.glue.host(setup, self.mods.set.hash, ws) {
            warn!("{e}");
            self.perf.toast(e.to_uppercase());
        }
    }

    fn handle_request(&mut self, r: platform_glue::Request) {
        use platform_glue::Request;
        match r {
            Request::Toast(t) => self.perf.toast(t),
            Request::Check(setup) => {
                let sum = self.setup_world(&setup).checksum();
                if let Err(e) = self.glue.confirm(sum) {
                    self.perf.toast(format!("CAN'T JOIN: {}", e.to_uppercase()));
                }
            }
            Request::Start { transport, me, setup, looks } => {
                self.set_net_looks(&looks);
                self.start_online(transport, me, &setup)
            }
            Request::Join(id) => {
                // From an invite or "Join Game" (Shift+Tab overlay or friends list): leave any
                // local match or UDP lobby and show the Steam lobby screen.
                if !self.attract || self.udp.is_some() {
                    self.enter_attract();
                }
                self.command(Cmd::SteamJoin(id));
            }
            Request::ReleaseInput => self.input.keys.release(),
            Request::ReloadMods { lobby } => {
                self.reload_mods();
                let in_menu = self.attract;
                self.world = make_world_spec(&self.args, &mut self.mods, 2, random_seed(), None, &Default::default(), false, false);
                self.after_new_world();
                if !in_menu {
                    self.front.close();
                }
                self.glue.rejoin(lobby, self.mods.set.hash);
                self.perf.toast("WORKSHOP MODS INSTALLED: REJOINING".into());
            }
        }
    }

    /// Switch to the online match a lobby just started.
    /// The online match world a lobby `Setup` describes (host and clients alike).
    fn setup_world(&mut self, setup: &Setup) -> World {
        crate::net_world(&self.args, &mut self.mods, setup)
    }

    pub fn start_online(&mut self, transport: Box<dyn ss_net::Transport>, me: u8, setup: &Setup) {
        let world = self.setup_world(setup);
        self.net = Some(netplay::NetPlay::from_transport(transport, me, setup, &world));
        self.world = world;
        self.me = me as usize;
        let mut controls = vec![Control::Bot; setup.players as usize];
        controls[self.me] = if self.args.bots { Control::Bot } else { self.primary };
        self.controls = controls;
        self.attract = false;
        self.front.close();
        self.after_new_world();
        self.glue.untrack();
        if self.fair() && !self.args.bots {
            self.glue.track(&self.world, self.me, true, ss_sim::cards::CardPool::builtin().len());
        }
        self.perf.toast(format!("ONLINE MATCH: YOU ARE PLAYER {}", me + 1));
    }

    /// The renderer holds map geometry and arena-sized VFX state: reset it for a new world.
    /// Pipelines (and compiled mod bullet styles) are kept, so a new match doesn't
    /// recompile every shader.
    fn rebuild_renderer(&mut self) {
        #[cfg(target_arch = "wasm32")]
        log!("rebuilding the renderer (wasm heap {} MiB)", crate::web::heap_mib());
        let size = winit::dpi::PhysicalSize::new(self.surface.config.width, self.surface.config.height);
        let quality = self.renderer.vfx.quality;
        let r = &mut self.renderer;
        r.reset_for_world(&self.gpu.device, &self.gpu.queue, &self.world, size.width.max(1), size.height.max(1), quality);
        self.mods.apply_vfx(r, &self.gpu.queue);
        r.vfx.set_soak(self.args.particles);
        self.apply_comfort();
        if self.args.reduced {
            self.renderer.vfx.set_reduced(true);
        }
        self.visuals = Visuals::new();
        self.arch_version = u32::MAX;
        self.map_index = self.world.map_index;
    }
}

impl Game {
    /// Size the game renders at for a window of `size` physical pixels.
    fn target_size(&self, size: winit::dpi::PhysicalSize<u32>) -> (u32, u32) {
        scaled(size, self.render_scale)
    }

    /// A pointer position in window pixels -> render pixels.
    fn pointer(&self, p: winit::dpi::PhysicalPosition<f64>) -> glam::Vec2 {
        glam::Vec2::new(p.x as f32, p.y as f32) * self.render_scale
    }

    /// Open the audio device on the first user gesture (browsers refuse to play before one).
    fn gesture(&mut self) {
        if self.audio_pending {
            self.audio_pending = false;
            self.audio = ss_audio::Audio::open();
            self.audio.set_arena(self.world.map.size.x);
            self.audio.set_volumes(self.settings.volumes());
            log!("audio: {}", self.audio.description);
        }
    }

    /// Are the on-screen controls live: a touch device in a running fight?
    pub fn touch_playing(&self) -> bool {
        self.input.touch.enabled
            && !self.front.active()
            && !self.attract
            && self.editor.is_none()
            && matches!(self.world.phase, ss_sim::world::RoundPhase::Fighting | ss_sim::world::RoundPhase::Ending { .. })
            && self.controls.get(self.me).is_some_and(|c| *c == Control::Keyboard)
    }

    fn on_touch(&mut self, t: winit::event::Touch) {
        let pos = self.pointer(t.location);
        let lay = Layout::new(self.renderer.size());
        let id = t.id;
        if self.args.trace_input {
            log!("touch {:?} id {id} at ({:.0}, {:.0}) of {}x{}", t.phase, pos.x, pos.y, lay.w, lay.h);
        }
        match t.phase {
            TouchPhase::Started => {
                self.gesture();
                self.input.touch.enabled = true;
                self.input.touch.prefer = true;
                if self.creator.is_some() {
                    // The character creator drags parts around: the finger is the mouse.
                    self.input.keys.cursor = pos;
                    self.input.clicked = true;
                    self.input.mouse_down = true;
                } else if self.front.active() {
                    // Menus: hover where the finger lands; a tap clicks on release, a drag scrolls.
                    self.input.keys.cursor = pos;
                    self.input.mouse_moved = true;
                    *self.input.touch.swipe_mut() = Some(Swipe::new(id, pos));
                } else if matches!(self.world.phase, ss_sim::world::RoundPhase::Picking(_) | ss_sim::world::RoundPhase::Voting(_)) {
                    self.pick_target = crate::hud::pick_slot_at(&self.world, lay.w, lay.h, pos);
                } else if matches!(self.world.phase, ss_sim::world::RoundPhase::MatchOver { .. }) && self.world.can_continue() {
                    // "Keep playing?": a tap anywhere agrees.
                    self.pick_target = Some(0);
                } else {
                    self.input.touch.start(id, pos, &lay);
                }
            }
            TouchPhase::Moved => {
                let step = lay.h * 0.1;
                if self.creator.is_some() {
                    self.input.keys.cursor = pos;
                } else if let Some(sw) = self.input.touch.swipe_mut().as_mut().filter(|s| s.id == id) {
                    for a in sw.drag(pos, step) {
                        self.input.push(Source::Mouse, a);
                    }
                } else {
                    self.input.touch.moved(id, pos);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let cancelled = t.phase == TouchPhase::Cancelled;
                if self.creator.is_some() {
                    self.input.keys.cursor = pos;
                    self.input.mouse_down = false;
                } else if let Some(sw) = self.input.touch.swipe_mut().take_if(|s| s.id == id) {
                    if !sw.dragged && !cancelled {
                        self.input.keys.cursor = sw.start;
                        self.input.mouse_moved = true;
                        self.input.clicked = true;
                    }
                } else {
                    self.input.touch.end(id, cancelled);
                }
            }
        }
    }

    /// Turn a tapped card into inputs: step the cursor to it (alternating press / release so the sim
    /// sees each step), then press take until the pick or vote registers.
    fn touch_pick(&mut self, i: usize, mut input: PlayerInput) -> PlayerInput {
        use ss_sim::world::RoundPhase;
        let Some(target) = self.pick_target else { return input };
        let (cursor, n, done) = match self.world.phase {
            RoundPhase::Picking(ps) if ps.picker as usize == i => (ps.cursor as usize, ps.n_offers as usize, ps.chosen.is_some()),
            RoundPhase::MatchOver { votes, .. } if self.world.can_continue() => (0, 1, votes & (1 << i) != 0),
            RoundPhase::Voting(vs) if i < vs.votes.len() => (vs.cursors[i] as usize, vs.n_options as usize, vs.votes[i] != u8::MAX),
            _ => {
                self.pick_target = None;
                return input;
            }
        };
        if done || target >= n {
            self.pick_target = None;
            return input;
        }
        self.pick_flip = !self.pick_flip;
        if cursor != target {
            input.move_x = self.pick_flip as i8;
        } else if self.pick_flip {
            input.buttons |= ss_sim::button::FIRE;
        }
        input
    }
}

fn scaled(size: winit::dpi::PhysicalSize<u32>, scale: f32) -> (u32, u32) {
    (((size.width as f32 * scale).round() as u32).max(1), ((size.height as f32 * scale).round() as u32).max(1))
}

/// How much of the window's resolution to render at. Phones have 3x pixel ratios and weak GPUs: cap the
/// height (the browser scales the canvas up). `--render-scale` overrides it.
fn pick_render_scale(args: &Args, size: winit::dpi::PhysicalSize<u32>, touch: bool) -> f32 {
    if let Some(s) = args.render_scale {
        return s.clamp(0.25, 1.0);
    }
    if cfg!(not(target_arch = "wasm32")) {
        return 1.0;
    }
    let cap = if touch { 720.0 } else { 1440.0 };
    (cap / size.height.max(1) as f32).min(1.0)
}

/// The primary pointer is a touchscreen (a phone or tablet in the browser).
pub fn is_touch_device() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        crate::web::is_touch_device()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// A GPU that finished starting up (asynchronously in the browser).
pub struct Ready {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
}

/// Only the browser build sends these (its GPU starts asynchronously).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum UserEvent {
    Gpu(Box<Ready>),
    Failed(String),
}

/// This machine's LAN address (no packet is sent: UDP `connect` only picks a route).
fn lan_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

pub struct App {
    pub args: Args,
    pub game: Option<Game>,
    pub net_boot: Option<NetBoot>,
    pub platform: Option<Box<dyn ss_platform::Platform>>,
    pub settings: Settings,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub proxy: EventLoopProxy<UserEvent>,
    /// The window exists and the GPU is starting (browsers can't block on it).
    starting: bool,
}

impl App {
    pub fn new(args: Args, platform: Box<dyn ss_platform::Platform>, settings: Settings, proxy: EventLoopProxy<UserEvent>) -> Self {
        Self { args, game: None, net_boot: None, platform: Some(platform), settings, proxy, starting: false }
    }

    /// Start straight into a match (command-line options) instead of the menu.
    fn direct(&self, platform: &dyn ss_platform::Platform) -> bool {
        let a = &self.args;
        a.play
            || a.bots
            || a.stress.is_some()
            || a.net.is_some()
            || a.steam_host.is_some()
            || a.steam_join.is_some()
            || platform.launch_lobby().is_some()
            || a.vfx_editor
            || a.particles.is_some()
            || a.cards.iter().any(|c| !c.is_empty())
            || a.law.is_some()
            || a.sandbox
            || a.map.is_some()
            || (a.quit_after.is_some() && !a.menu)
    }

    /// The window and its surface exist; build everything else once the GPU is up.
    fn finish(&mut self, ready: Ready) {
        let Ready { window, gpu, surface } = ready;
        let platform = self.platform.take().unwrap_or_else(|| Box::<ss_platform::Offline>::default());
        let direct = self.direct(&*platform) && !self.args.menu;
        let settings = self.settings.clone();
        let size = window.inner_size();
        let touch = is_touch_device();
        let render_scale = pick_render_scale(&self.args, size, touch);
        let (rw, rh) = scaled(size, render_scale);
        #[cfg(target_arch = "wasm32")]
        gpu.device.set_device_lost_callback(|reason, msg| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                crate::web::fail(&format!("The GPU stopped responding ({msg}). Reload the page to continue."));
            }
        });
        let surface = WindowSurface::configure(&gpu, surface, rw, rh, self.args.vsync).expect("configure surface");
        let mut mods = load_mods_with(&self.args, &platform.workshop_dirs());
        crate::resolve_mode_query(&mut self.args, &mods);
        let (world, net, me) = crate::build_match(&self.args, &mut mods, self.net_boot.take());
        let mut renderer = Renderer::new_with_quality(&gpu.device, &gpu.queue, surface.config.format, rw, rh, &world, self.args.quality);
        renderer.set_theme(&gpu.queue, &world, self.args.theme);
        mods.apply_renderer(&mut renderer, &gpu.device, &gpu.queue, &world);
        for p in &mods.problems {
            warn!("mod problem: {p}");
        }
        renderer.vfx.set_soak(self.args.particles);
        for k in &self.args.vfx_off {
            renderer.vfx.toggle(*k);
        }
        if gpu.timestamps {
            renderer.timer = Some(ss_render::timer::GpuTimer::new(&gpu.device, &gpu.queue));
        }
        let adapter = gpu.adapter_name();
        log!("adapter: {adapter}, surface {:?} {:?}", surface.config.format, surface.config.present_mode);
        // Browsers only allow audio after a tap: start silent, open the device on the first gesture.
        let audio_pending = cfg!(target_arch = "wasm32") && !self.args.mute;
        let mut audio = if self.args.mute || audio_pending { ss_audio::Audio::null() } else { ss_audio::Audio::open() };
        audio.set_arena(world.map.size.x);
        log!("audio: {}", audio.description);
        let mut input = Input::new();
        input.touch.enabled = touch;
        input.touch.prefer = touch;
        log!("input: {} controller(s){}", input.pads.len(), input.gilrs_error.as_ref().map_or(String::new(), |e| format!(" ({e})")));
        let n = world.players.len();
        let human = if self.args.bots { Control::Bot } else { Control::Keyboard };
        let mut controls = vec![Control::Bot; n];
        controls[me.min(n - 1)] = human;
        let offscreen = self.args.offscreen.then(|| Game::make_offscreen(&gpu.device, surface.config.format, rw, rh));
        let mut game = Game {
            window,
            gpu,
            surface,
            render_scale,
            offscreen,
            offscreen_inflight: Arc::default(),
            audio_pending,
            pick_target: None,
            pick_flip: false,
            renderer,
            world,
            visuals: Visuals::new(),
            bots: (0..MAX_PLAYERS as u64)
                .map(|i| Bot::with_difficulty(self.args.seed ^ (i + 1), Difficulty::from_index(settings.bot_skill)))
                .collect(),
            net,
            me,
            controls,
            primary: Control::Keyboard,
            timestep: FixedTimestep::default(),
            input,
            perf: hud::PerfStats::default(),
            menu: hud::MenuAnim::default(),
            front: Front::new(&settings).with_rules(self.args.ruleset),
            settings,
            attract: false,
            quit: false,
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
            udp: None,
            lobby_lines: Vec::new(),
            pads: Vec::new(),
            hp_last: [0.0; MAX_PLAYERS],
            alive_last: [false; MAX_PLAYERS],
            wardrobe: crate::looks::Wardrobe::load(),
            creator: None,
            net_looks: Vec::new(),
            map_index: ss_sim::world::NO_MAP,
            creator_actions: Vec::new(),
            sandbox: None,
            sandbox_view: SandboxView::default(),
        };
        game.front.presets = crate::settings::presets::load();
        let look = game.my_look();
        game.glue.set_look(look);
        game.apply_settings();
        game.front.set_card_catalog(&game.mods.set.cards, &game.mods.packs());
        if self.args.reduced {
            game.renderer.vfx.set_reduced(true);
        }
        if !direct {
            game.enter_attract();
        } else {
            let a = &self.args;
            if game.fair() && !a.bots && a.net.is_none() {
                game.glue.track(&game.world, game.me, false, ss_sim::cards::CardPool::builtin().len());
            }
            match &a.net {
                Some(netplay::NetMode::Host { port, players }) => {
                    let (port, players) = (*port, *players);
                    game.enter_attract();
                    game.host_udp(port, players);
                }
                Some(netplay::NetMode::Join { addr }) => {
                    let addr = addr.clone();
                    game.enter_attract();
                    game.join_udp(addr);
                }
                _ => {}
            }
            if a.sandbox {
                game.start_sandbox(Control::Keyboard);
            } else if let Some(players) = a.steam_host {
                game.steam_host(players);
            } else if let Some(id) = a.steam_join.or_else(|| game.glue.p.launch_lobby()) {
                game.enter_attract();
                game.command(Cmd::SteamJoin(id));
            }
        }
        if self.args.vfx_editor {
            game.editor = Some(editor::Editor::new(&game.renderer, self.args.vfx_out.clone()));
            game.show_perf = false;
        }
        #[cfg(target_arch = "wasm32")]
        crate::web::ready();
        self.game = Some(game);
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.game.is_some() || self.starting {
            return;
        }
        self.starting = true;
        let deck = self.platform.as_ref().is_some_and(|p| p.steam_deck());
        // Handheld screen: start with large text unless the player already chose.
        if deck && !crate::settings::has_saved(Settings::FILE) && self.settings.hud_scale == 0 {
            self.settings.hud_scale = 1;
        }
        let mut attrs = Window::default_attributes().with_title("Stackshot");
        #[cfg(target_arch = "wasm32")]
        {
            // The page's canvas fills the screen (CSS); winit follows its size.
            use winit::platform::web::WindowAttributesExtWebSys;
            attrs = attrs.with_canvas(crate::web::canvas()).with_prevent_default(true).with_focusable(true);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            attrs = attrs.with_inner_size(winit::dpi::LogicalSize::new(1600.0, 900.0));
            // Steam Deck, --fullscreen or the setting: borderless fullscreen at the native resolution.
            if self.args.fullscreen || self.settings.fullscreen || deck {
                attrs = attrs.with_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
            }
        }
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        let instance = Gpu::instance(Some(Box::new(el.owned_display_handle())));
        let surface = WindowSurface::create(&instance, window.clone()).expect("surface");
        #[cfg(not(target_arch = "wasm32"))]
        {
            let gpu = pollster::block_on(Gpu::new(instance, Some(&surface))).expect("gpu");
            self.finish(Ready { window, gpu, surface });
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The browser can't block: request the adapter and device in a task, then continue in `user_event`.
            let proxy = self.proxy.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let ev = match Gpu::new(instance, Some(&surface)).await {
                    Ok(gpu) => UserEvent::Gpu(Box::new(Ready { window, gpu, surface })),
                    Err(e) => UserEvent::Failed(e.to_string()),
                };
                let _ = proxy.send_event(ev);
            });
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Gpu(ready) => self.finish(*ready),
            UserEvent::Failed(e) => {
                warn!("gpu: {e}");
                #[cfg(target_arch = "wasm32")]
                crate::web::fail(&format!(
                    "This browser can't run the game: {e}. It needs WebGPU (Chrome or Edge on Android, Safari 26 on iOS)."
                ));
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(g) = self.game.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Focused(false) => {
                g.input.keys.release();
                g.input.touch.release_all();
                // Switching apps on a phone: don't leave a match running behind the home screen.
                if g.input.touch.enabled && !g.attract && !g.front.active() && g.net.is_none() {
                    g.front.open(Screen::Pause);
                }
            }
            WindowEvent::Resized(s) => {
                let (w, h) = g.target_size(s);
                g.surface.resize(&g.gpu, w, h);
                g.renderer.resize(&g.gpu.device, w, h);
                if g.offscreen.is_some() {
                    g.offscreen = Some(Game::make_offscreen(&g.gpu.device, g.surface.config.format, w, h));
                }
            }
            WindowEvent::Touch(t) => g.on_touch(t),
            WindowEvent::RedrawRequested => {
                g.frame();
                if g.quit {
                    if let Err(e) = g.settings.save() {
                        warn!("settings: {e}");
                    }
                    el.exit();
                    return;
                }
                if let Some(q) = self.args.quit_after {
                    let secs = g.started.elapsed().as_secs_f32();
                    if secs >= q {
                        log!(
                            "ran {:.1}s: {} frames ({:.1} fps avg), sim {:.3} ms/tick, gpu {}, projectiles {}, score {}, menu {:?}",
                            secs,
                            g.frames,
                            g.frames as f32 / secs,
                            g.perf.sim_ms,
                            g.perf.gpu_ms.map_or("n/a".to_string(), |v| format!("{v:.2} ms")),
                            g.world.projectiles.len(),
                            g.world.players.iter().map(|p| p.score.to_string()).collect::<Vec<_>>().join("-"),
                            g.front.screen(),
                        );
                        el.exit();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                g.input.keys.cursor = g.pointer(position);
                g.input.mouse_moved = true;
                g.input.touch.prefer = false;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                g.gesture();
                g.input.touch.prefer = false;
                if g.front.active() || g.creator.is_some() {
                    if button == MouseButton::Left {
                        g.input.clicked |= down;
                        g.input.mouse_down = down;
                    }
                    return;
                }
                match button {
                    MouseButton::Left => g.input.keys.fire = down,
                    MouseButton::Right => g.input.keys.block = down,
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                g.input.wheel += match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
            }
            WindowEvent::ModifiersChanged(m) => g.shift = m.state().shift_key(),
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                g.gesture();
                let PhysicalKey::Code(code) = event.physical_key else { return };
                if let Some(c) = g.creator.as_ref() {
                    // Creator: letters are shortcuts (or type the name); arrows / Esc / Del act.
                    if down {
                        if let Some(t) = &event.text {
                            g.input.typed.push_str(t);
                        }
                        let nav = matches!(
                            code,
                            KeyCode::ArrowUp
                                | KeyCode::ArrowDown
                                | KeyCode::ArrowLeft
                                | KeyCode::ArrowRight
                                | KeyCode::Enter
                                | KeyCode::NumpadEnter
                                | KeyCode::Escape
                                | KeyCode::Backspace
                                | KeyCode::Delete
                        );
                        if nav
                            || !c.typing()
                                && !matches!(code, KeyCode::KeyW | KeyCode::KeyA | KeyCode::KeyS | KeyCode::KeyD | KeyCode::Space)
                        {
                            g.input.key(code, true);
                        }
                    }
                    return;
                }
                if g.front.active() {
                    // Menus: letters type into a focused text field instead of navigating.
                    let typing = g.front.text_focus
                        && !matches!(
                            code,
                            KeyCode::ArrowUp
                                | KeyCode::ArrowDown
                                | KeyCode::ArrowLeft
                                | KeyCode::ArrowRight
                                | KeyCode::Enter
                                | KeyCode::NumpadEnter
                                | KeyCode::Escape
                                | KeyCode::Backspace
                        );
                    if typing {
                        if down && let Some(t) = &event.text {
                            g.input.typed.push_str(t);
                        }
                    } else if down {
                        g.input.key(code, true);
                    }
                    return;
                }
                if let Some(ed) = g.editor.as_mut()
                    && down
                    && !matches!(code, KeyCode::Escape | KeyCode::F3 | KeyCode::F4 | KeyCode::F5)
                {
                    ed.key(&mut g.renderer, &g.gpu.queue, code, g.shift);
                    return;
                }
                let k = &mut g.input.keys;
                match code {
                    KeyCode::KeyA | KeyCode::ArrowLeft => k.left = down,
                    KeyCode::KeyD | KeyCode::ArrowRight => k.right = down,
                    KeyCode::KeyW | KeyCode::Space | KeyCode::ArrowUp => k.jump = down,
                    KeyCode::KeyS => k.block = down,
                    KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::KeyE => k.ability = down,
                    // Shift+Tab opens the Steam overlay: that Shift wasn't meant as the ability.
                    KeyCode::Tab => k.ability = false,
                    KeyCode::KeyC if down && !event.repeat => g.input.push(Source::Keyboard, Action::Cards),
                    KeyCode::F3 if down && !event.repeat => g.show_perf = !g.show_perf,
                    KeyCode::KeyT if down && !event.repeat => {
                        let next = g.renderer.theme.next();
                        g.renderer.set_theme(&g.gpu.queue, &g.world, next);
                        g.settings.theme = next.name.to_string();
                    }
                    KeyCode::F4 if down && !event.repeat => {
                        let q = g.renderer.vfx.cycle_quality();
                        g.settings.quality = q.name().to_string();
                        g.perf.toast(format!("VFX QUALITY: {}", q.name().to_uppercase()));
                    }
                    KeyCode::F5 if down && !event.repeat => {
                        let on = !g.renderer.vfx.reduced();
                        if on {
                            g.renderer.vfx.set_reduced(true);
                        } else {
                            g.renderer.vfx.set_comfort(1.0, 1.0);
                        }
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
                    KeyCode::Escape if down && !event.repeat => g.input.push(Source::Keyboard, Action::Back),
                    _ => {}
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
