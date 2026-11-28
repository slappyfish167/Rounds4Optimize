//! The front end: main menu, local match setup, online (UDP and Steam), settings,
//! mods, controls and the pause menu.
//!
//! The menu is drawn over a live bot-vs-bot "attract" match (or over the paused
//! match). Keyboard, mouse and gamepads all drive it through [`Action`]s.
//! Screens are data: each builds a list of [`Item`]s every frame; Up/Down move,
//! Left/Right change a value, Confirm activates, Back pops. The game reacts to
//! the [`Cmd`]s this returns, so this module never touches the world or network.

use std::fmt::Write;

use glam::Vec2;
use ss_audio::SoundId;
use ss_net::lobby::{MAX_RELAY_PLAYERS, MAX_UDP_PLAYERS};
use ss_render::Renderer;
use ss_render::color::{Style, hex};
use ss_render::text::TextBatch;
use ss_render::ui::{XInst, uik};
use ss_sim::MAX_PLAYERS;
use ss_vfx::Quality;

use crate::input::{Action, Source};
use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Main,
    Local,
    Online,
    Lobby,
    Settings,
    Audio,
    Video,
    Access,
    Controls,
    Mods,
    Pause,
}

impl Screen {
    fn title(self) -> &'static str {
        match self {
            Screen::Main => "STACKSHOT",
            Screen::Local => "LOCAL MATCH",
            Screen::Online => "ONLINE",
            Screen::Lobby => "LOBBY",
            Screen::Settings => "SETTINGS",
            Screen::Audio => "AUDIO",
            Screen::Video => "VIDEO",
            Screen::Access => "ACCESSIBILITY",
            Screen::Controls => "CONTROLS",
            Screen::Mods => "MODS",
            Screen::Pause => "PAUSED",
        }
    }
}

/// Who plays in a local slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotChoice {
    Off,
    Keyboard,
    Pad(usize),
    Bot,
}

#[derive(Clone, Debug)]
pub struct LocalSetup {
    /// One per player slot. Humans are limited by input devices (one keyboard, one
    /// per pad); every other slot is a bot or off.
    pub slots: [SlotChoice; MAX_PLAYERS],
    pub map: usize,
    pub rounds: u32,
}

/// What the game must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// One human (the device that asked) against a bot.
    Quick(Source),
    StartLocal,
    HostUdp {
        port: u16,
        players: u8,
    },
    JoinUdp(String),
    SteamHost(u8),
    SteamJoin(u64),
    /// Bot opponent over a simulated lossy link (netcode demo).
    NetSim,
    CancelLobby,
    Resume,
    QuitToMenu,
    Quit,
    /// A setting changed: apply it now.
    Apply,
    /// Leaving the settings screens: apply and save.
    Save,
    ReloadMods,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Quick,
    Local,
    Online,
    Settings,
    Mods,
    Quit,
    Back,
    Slot(u8),
    /// Total players: turns the first free slot into a bot / the last bot off.
    Players,
    Map,
    Rounds,
    Start,
    HostPlayers,
    HostPort,
    Host,
    JoinAddr,
    Join,
    SteamHost,
    SteamLobby,
    SteamJoin,
    NetSim,
    Audio,
    Video,
    Access,
    Controls,
    Master,
    Sfx,
    Ui,
    Quality,
    Theme,
    Fullscreen,
    Vsync,
    Shake,
    Flashes,
    Colorblind,
    Tags,
    HudScale,
    AimAssist,
    Rumble,
    Reload,
    Resume,
    ToMenu,
    CancelLobby,
}

struct Item {
    id: Id,
    label: String,
    value: Option<String>,
    enabled: bool,
    text: bool,
}

fn item(id: Id, label: &str) -> Item {
    Item { id, label: label.into(), value: None, enabled: true, text: false }
}

fn value(id: Id, label: &str, v: String) -> Item {
    Item { id, label: label.into(), value: Some(v), enabled: true, text: false }
}

/// Read-only facts the menus show.
pub struct Ctx<'a> {
    pub pads: &'a [(usize, String)],
    pub maps: &'a [String],
    pub mod_lines: &'a [String],
    pub steam: bool,
    pub steam_note: &'a str,
    /// The match behind the pause menu is online (it can't pause).
    pub online_match: bool,
    pub lobby_lines: &'a [String],
    pub themes: &'a [&'static str],
    pub gamepad_note: Option<&'a str>,
}

pub struct Front {
    stack: Vec<(Screen, usize)>,
    pub local: LocalSetup,
    pub host_players: u8,
    pub port_text: String,
    pub join_text: String,
    pub steam_id_text: String,
    /// The cursor is on a text field: letters type instead of navigating.
    pub text_focus: bool,
    /// Sounds to play (drained by the game).
    pub sfx: Vec<SoundId>,
    hover: [f32; MAX_ROWS],
    opened_t: f32,
    time: f32,
    /// Drawn rows: (item index, centre, half size), for mouse hit tests.
    rows: Vec<(usize, Vec2, Vec2)>,
    /// First item shown when a screen has more rows than fit (Local with 16 slots).
    scroll: usize,
}

const MAX_ROWS: usize = 32;

/// Default local slots: keyboard vs one bot.
fn default_slots() -> [SlotChoice; MAX_PLAYERS] {
    let mut s = [SlotChoice::Off; MAX_PLAYERS];
    s[0] = SlotChoice::Keyboard;
    s[1] = SlotChoice::Bot;
    s
}

impl Front {
    pub fn new(settings: &Settings) -> Self {
        Self {
            stack: Vec::new(),
            local: LocalSetup { slots: default_slots(), map: 0, rounds: 5 },
            host_players: 2,
            port_text: settings.host_port.to_string(),
            join_text: settings.last_join.clone(),
            steam_id_text: String::new(),
            text_focus: false,
            sfx: Vec::new(),
            hover: [0.0; MAX_ROWS],
            opened_t: 0.0,
            time: 0.0,
            rows: Vec::with_capacity(MAX_ROWS),
            scroll: 0,
        }
    }

    pub fn active(&self) -> bool {
        !self.stack.is_empty()
    }

    pub fn screen(&self) -> Option<Screen> {
        self.stack.last().map(|s| s.0)
    }

    pub fn open(&mut self, s: Screen) {
        self.stack.push((s, 0));
        self.opened_t = 0.0;
        self.scroll = 0;
    }

    /// Replace the whole stack (e.g. back to the main menu).
    pub fn reset_to(&mut self, s: Screen) {
        self.stack.clear();
        self.open(s);
    }

    pub fn close(&mut self) {
        self.stack.clear();
        self.text_focus = false;
    }

    fn pop(&mut self) {
        self.stack.pop();
        self.opened_t = 0.0;
        self.scroll = 0;
        self.sfx.push(SoundId::UiBack);
    }

    /// A gamepad pressed Start on the local setup screen: give it a slot.
    fn claim_slot(&mut self, pad: usize) {
        if self.local.slots.contains(&SlotChoice::Pad(pad)) {
            return;
        }
        if let Some(s) = self.local.slots.iter_mut().find(|s| matches!(s, SlotChoice::Bot | SlotChoice::Off)) {
            *s = SlotChoice::Pad(pad);
            self.sfx.push(SoundId::UiConfirm);
        }
    }

    /// Defaults for the local screen: keyboard + every connected pad, else a bot.
    pub fn default_local(&mut self, pads: &[(usize, String)]) {
        let mut slots = default_slots();
        for (k, (id, _)) in pads.iter().take(MAX_PLAYERS - 1).enumerate() {
            slots[k + 1] = SlotChoice::Pad(*id);
        }
        self.local.slots = slots;
    }

    /// Players in the local setup (slots not off).
    pub fn local_players(&self) -> usize {
        self.local.slots.iter().filter(|s| **s != SlotChoice::Off).count()
    }

    fn items(&self, s: Screen, set: &Settings, ctx: &Ctx) -> Vec<Item> {
        let on = |b: bool| if b { "ON".to_string() } else { "OFF".to_string() };
        let pct = |v: u8| format!("{v}%");
        match s {
            Screen::Main => vec![
                item(Id::Quick, "QUICK MATCH VS BOT"),
                item(Id::Local, "LOCAL MATCH"),
                item(Id::Online, "ONLINE"),
                item(Id::Settings, "SETTINGS"),
                item(Id::Mods, "MODS"),
                item(Id::Quit, "QUIT"),
            ],
            Screen::Local => {
                let mut v = vec![value(Id::Players, "PLAYERS", self.local_players().to_string())];
                v.extend((0..MAX_PLAYERS).map(|k| {
                    let label = format!("PLAYER {}", k + 1);
                    value(Id::Slot(k as u8), &label, slot_name(self.local.slots[k], ctx))
                }));
                let map = ctx.maps.get(self.local.map).cloned().unwrap_or_else(|| "Foundry".into());
                v.push(value(Id::Map, "MAP", map.to_uppercase()));
                v.push(value(Id::Rounds, "FIRST TO", format!("{} ROUNDS", self.local.rounds)));
                v.push(item(Id::Start, "START"));
                v.push(item(Id::Back, "BACK"));
                v
            }
            Screen::Online => {
                let mut v = vec![
                    value(Id::HostPlayers, "PLAYERS", self.host_players.to_string()),
                    Item { text: true, ..value(Id::HostPort, "PORT", self.port_text.clone()) },
                    item(Id::Host, "HOST (LAN / UDP)"),
                    Item { text: true, ..value(Id::JoinAddr, "ADDRESS", self.join_text.clone()) },
                    item(Id::Join, "JOIN (LAN / UDP)"),
                ];
                let steam = ctx.steam;
                v.push(Item { enabled: steam, ..item(Id::SteamHost, "HOST STEAM LOBBY (INVITE FRIENDS)") });
                v.push(Item { enabled: steam, text: true, ..value(Id::SteamLobby, "STEAM LOBBY ID", self.steam_id_text.clone()) });
                v.push(Item { enabled: steam, ..item(Id::SteamJoin, "JOIN STEAM LOBBY") });
                v.push(item(Id::NetSim, "NETCODE DEMO (BOT OVER 80 MS LAGGY LINK)"));
                v.push(item(Id::Back, "BACK"));
                v
            }
            Screen::Lobby => vec![item(Id::CancelLobby, "CANCEL")],
            Screen::Settings => vec![
                item(Id::Audio, "AUDIO"),
                item(Id::Video, "VIDEO"),
                item(Id::Access, "ACCESSIBILITY"),
                item(Id::Controls, "CONTROLS"),
                item(Id::Back, "BACK"),
            ],
            Screen::Audio => vec![
                value(Id::Master, "MASTER VOLUME", pct(set.master)),
                value(Id::Sfx, "EFFECTS", pct(set.sfx)),
                value(Id::Ui, "MENUS AND JINGLES", pct(set.ui)),
                item(Id::Back, "BACK"),
            ],
            Screen::Video => vec![
                value(Id::Quality, "VFX QUALITY", set.quality.to_uppercase()),
                value(Id::Theme, "MAP THEME", set.theme.to_uppercase()),
                value(Id::Fullscreen, "FULLSCREEN", on(set.fullscreen)),
                value(Id::Vsync, "VSYNC", on(set.vsync)),
                item(Id::Back, "BACK"),
            ],
            Screen::Access => vec![
                value(Id::Shake, "SCREEN SHAKE", pct(set.shake)),
                value(Id::Flashes, "FLASHES AND PULSES", pct(set.flashes)),
                value(Id::Colorblind, "COLOURBLIND PALETTE", on(set.colorblind)),
                value(Id::Tags, "PLAYER TAGS", on(set.player_tags)),
                value(Id::HudScale, "TEXT SIZE", ["NORMAL", "LARGE", "HUGE"][set.hud_scale.min(2) as usize].into()),
                value(Id::AimAssist, "CONTROLLER AIM ASSIST", pct(set.aim_assist)),
                value(Id::Rumble, "RUMBLE", on(set.rumble)),
                item(Id::Back, "BACK"),
            ],
            Screen::Controls => vec![item(Id::Back, "BACK")],
            Screen::Mods => vec![item(Id::Reload, "RELOAD MODS"), item(Id::Back, "BACK")],
            Screen::Pause => {
                let mut v = vec![item(Id::Resume, "RESUME"), item(Id::Settings, "SETTINGS"), item(Id::Controls, "CONTROLS")];
                v.push(item(Id::ToMenu, if ctx.online_match { "LEAVE MATCH" } else { "QUIT TO MENU" }));
                v.push(item(Id::Quit, "QUIT GAME"));
                v
            }
        }
    }

    /// Process this frame's actions. Settings are edited in place.
    pub fn update(
        &mut self,
        actions: &[(Source, Action)],
        typed: &str,
        mouse: Option<(Vec2, bool)>,
        set: &mut Settings,
        ctx: &Ctx,
        dt: f32,
    ) -> Vec<Cmd> {
        let mut out = Vec::new();
        self.time += dt;
        self.opened_t += dt;
        let Some(&(screen, cursor)) = self.stack.last() else { return out };
        let items = self.items(screen, set, ctx);
        let n = items.len();
        let mut cur = cursor.min(n.saturating_sub(1));
        // Mouse: hover selects, click activates (value rows step forward).
        let mut clicked = false;
        if let Some((p, click)) = mouse
            && let Some(&(k, _, _)) = self.rows.iter().find(|(_, c, h)| (p - *c).abs().cmple(*h).all())
            && k < n
        {
            if k != cur && items[k].enabled {
                cur = k;
                self.sfx.push(SoundId::UiMove);
            }
            clicked = click;
        }
        self.text_focus = items.get(cur).is_some_and(|i| i.text && i.enabled);
        if self.text_focus && !typed.is_empty() {
            let field = self.field_mut(items[cur].id);
            for c in typed.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '[' | ']')) {
                if field.len() < 64 {
                    field.push(c.to_ascii_lowercase());
                }
            }
        }
        let mut acts: Vec<(Source, Action)> = actions.to_vec();
        if clicked {
            acts.push((Source::Mouse, Action::Confirm));
        }
        for (src, a) in acts {
            let it = &items[cur.min(n - 1)];
            match a {
                Action::Up | Action::Down => {
                    let d = if a == Action::Up { n - 1 } else { 1 };
                    let mut k = cur;
                    for _ in 0..n {
                        k = (k + d) % n;
                        if items[k].enabled {
                            break;
                        }
                    }
                    if k != cur {
                        cur = k;
                        self.sfx.push(SoundId::UiMove);
                    }
                }
                Action::Left | Action::Right if it.value.is_some() && !it.text && it.enabled => {
                    let d = if a == Action::Left { -1 } else { 1 };
                    if self.adjust(it.id, d, set, ctx) {
                        self.sfx.push(SoundId::UiMove);
                        out.push(Cmd::Apply);
                    }
                }
                Action::Backspace if self.text_focus => {
                    self.field_mut(it.id).pop();
                }
                Action::Confirm if it.enabled => {
                    if it.value.is_some() && !it.text {
                        if self.adjust(it.id, 1, set, ctx) {
                            self.sfx.push(SoundId::UiMove);
                            out.push(Cmd::Apply);
                        }
                    } else {
                        if let Some(c) = self.activate(it.id, src, set) {
                            out.push(c);
                        }
                        if it.id == Id::Local {
                            self.default_local(ctx.pads);
                        }
                    }
                }
                Action::Pause if screen == Screen::Local => {
                    if let Source::Pad(p) = src {
                        self.claim_slot(p);
                    }
                }
                Action::Back | Action::Pause => {
                    if self.text_focus && a == Action::Back && src == Source::Keyboard {
                        self.text_focus = false;
                    }
                    match screen {
                        Screen::Main => {}
                        Screen::Pause => {
                            self.close();
                            out.push(Cmd::Resume);
                            self.sfx.push(SoundId::UiBack);
                        }
                        Screen::Lobby => out.push(Cmd::CancelLobby),
                        Screen::Audio | Screen::Video | Screen::Access => {
                            out.push(Cmd::Save);
                            self.pop();
                        }
                        _ => self.pop(),
                    }
                    break;
                }
                _ => {}
            }
            if self.stack.last().map(|s| s.0) != Some(screen) {
                break; // the screen changed; drop the rest of this frame's actions
            }
        }
        if let Some(top) = self.stack.last_mut()
            && top.0 == screen
        {
            top.1 = cur;
            self.text_focus = items.get(cur).is_some_and(|i| i.text && i.enabled);
        } else {
            self.text_focus = false;
        }
        // Hover easing.
        let k = 1.0 - (-dt * 16.0).exp();
        for (i, h) in self.hover.iter_mut().enumerate() {
            let t = if i == cur { 1.0 } else { 0.0 };
            *h += (t - *h) * k;
        }
        out
    }

    fn field_mut(&mut self, id: Id) -> &mut String {
        match id {
            Id::HostPort => &mut self.port_text,
            Id::SteamLobby => &mut self.steam_id_text,
            _ => &mut self.join_text,
        }
    }

    fn activate(&mut self, id: Id, src: Source, set: &mut Settings) -> Option<Cmd> {
        self.sfx.push(SoundId::UiConfirm);
        let go = |f: &mut Self, s: Screen| {
            f.open(s);
            None
        };
        match id {
            Id::Quick => Some(Cmd::Quick(src)),
            Id::Local => go(self, Screen::Local),
            Id::Online => go(self, Screen::Online),
            Id::Settings => go(self, Screen::Settings),
            Id::Mods => go(self, Screen::Mods),
            Id::Audio => go(self, Screen::Audio),
            Id::Video => go(self, Screen::Video),
            Id::Access => go(self, Screen::Access),
            Id::Controls => go(self, Screen::Controls),
            Id::Quit => Some(Cmd::Quit),
            Id::Back => {
                self.sfx.pop();
                let leaving_settings = matches!(self.screen(), Some(Screen::Audio | Screen::Video | Screen::Access));
                self.pop();
                leaving_settings.then_some(Cmd::Save)
            }
            Id::Start => Some(Cmd::StartLocal),
            Id::Host => {
                let port = self.port_text.parse().unwrap_or(7777);
                set.host_port = port;
                Some(Cmd::HostUdp { port, players: self.host_players })
            }
            Id::Join => {
                let mut addr = self.join_text.trim().to_string();
                if addr.is_empty() {
                    return None;
                }
                if !addr.contains(':') {
                    addr.push_str(":7777");
                }
                set.last_join = addr.clone();
                Some(Cmd::JoinUdp(addr))
            }
            Id::SteamHost => Some(Cmd::SteamHost(self.host_players)),
            Id::SteamJoin => self.steam_id_text.trim().parse().ok().map(Cmd::SteamJoin),
            Id::NetSim => Some(Cmd::NetSim),
            Id::Reload => Some(Cmd::ReloadMods),
            Id::Resume => {
                self.close();
                Some(Cmd::Resume)
            }
            Id::ToMenu => Some(Cmd::QuitToMenu),
            Id::CancelLobby => Some(Cmd::CancelLobby),
            _ => None,
        }
    }

    /// Step a value; returns whether anything changed.
    fn adjust(&mut self, id: Id, d: i32, s: &mut Settings, ctx: &Ctx) -> bool {
        let step = |v: &mut u8, by: i32| {
            let n = (*v as i32 + by).clamp(0, 100) as u8;
            let changed = n != *v;
            *v = n;
            changed
        };
        let flip = |b: &mut bool| {
            *b = !*b;
            true
        };
        match id {
            Id::Slot(k) => {
                let k = k as usize;
                let mut opts = vec![SlotChoice::Keyboard];
                opts.extend(ctx.pads.iter().map(|(p, _)| SlotChoice::Pad(*p)));
                opts.push(SlotChoice::Bot);
                if k >= 2 {
                    opts.push(SlotChoice::Off);
                }
                // A device drives one player at most.
                let taken = |c: SlotChoice, slots: &[SlotChoice; MAX_PLAYERS]| {
                    matches!(c, SlotChoice::Keyboard | SlotChoice::Pad(_)) && slots.iter().enumerate().any(|(j, s)| j != k && *s == c)
                };
                let cur = opts.iter().position(|c| *c == self.local.slots[k]).unwrap_or(0) as i32;
                let len = opts.len() as i32;
                for i in 1..=len {
                    let c = opts[(cur + d * i).rem_euclid(len) as usize];
                    if !taken(c, &self.local.slots) {
                        let changed = c != self.local.slots[k];
                        self.local.slots[k] = c;
                        return changed;
                    }
                }
                false
            }
            Id::Map => {
                let n = ctx.maps.len().max(1) as i32;
                self.local.map = (self.local.map as i32 + d).rem_euclid(n) as usize;
                n > 1
            }
            Id::Rounds => {
                const R: [u32; 4] = [3, 5, 7, 10];
                let i = R.iter().position(|&r| r == self.local.rounds).unwrap_or(1) as i32;
                self.local.rounds = R[(i + d).rem_euclid(4) as usize];
                true
            }
            Id::Players => {
                let slots = &mut self.local.slots;
                if d > 0 {
                    match slots.iter_mut().find(|s| **s == SlotChoice::Off) {
                        Some(s) => *s = SlotChoice::Bot,
                        None => return false,
                    }
                } else {
                    // Never below 2 players; humans stay (change their slot to remove them).
                    match slots.iter().enumerate().skip(2).rev().find(|(_, s)| **s == SlotChoice::Bot) {
                        Some((k, _)) => slots[k] = SlotChoice::Off,
                        None => return false,
                    }
                }
                true
            }
            Id::HostPlayers => {
                // 2..=16; plain UDP refuses more than 8 when hosting (see the info line).
                let span = MAX_RELAY_PLAYERS as i32 - 1;
                self.host_players = (self.host_players as i32 - 2 + d).rem_euclid(span) as u8 + 2;
                true
            }
            Id::Master => step(&mut s.master, d * 10),
            Id::Sfx => step(&mut s.sfx, d * 10),
            Id::Ui => step(&mut s.ui, d * 10),
            Id::Shake => step(&mut s.shake, d * 25),
            Id::Flashes => step(&mut s.flashes, d * 25),
            Id::AimAssist => step(&mut s.aim_assist, d * 20),
            Id::Quality => {
                let i = Quality::ALL.iter().position(|q| q.name() == s.quality).unwrap_or(2) as i32;
                s.quality = Quality::ALL[(i + d).rem_euclid(Quality::ALL.len() as i32) as usize].name().to_string();
                true
            }
            Id::Theme => {
                let n = ctx.themes.len().max(1) as i32;
                let i = ctx.themes.iter().position(|t| *t == s.theme).unwrap_or(0) as i32;
                s.theme = ctx.themes.get((i + d).rem_euclid(n) as usize).unwrap_or(&"slate-pink").to_string();
                true
            }
            Id::HudScale => {
                s.hud_scale = (s.hud_scale as i32 + d).rem_euclid(3) as u8;
                true
            }
            Id::Fullscreen => flip(&mut s.fullscreen),
            Id::Vsync => flip(&mut s.vsync),
            Id::Colorblind => flip(&mut s.colorblind),
            Id::Tags => flip(&mut s.player_tags),
            Id::Rumble => flip(&mut s.rumble),
            _ => false,
        }
    }

    /// Draw the top screen. `over_game` = a paused match is behind (vs. the attract demo).
    pub fn draw(&mut self, r: &mut Renderer, set: &Settings, ctx: &Ctx, over_game: bool, line: &mut String) {
        let Some(&(screen, cur)) = self.stack.last() else { return };
        let items = self.items(screen, set, ctx);
        let (w, h) = r.size();
        let (wf, hf) = (w as f32, h as f32);
        let u = (hf / 540.0).max(0.6);
        let ts = (hf / 540.0 * set.hud_mult()).round().max(1.0);
        let accent = hex(Style::owners()[0]);
        // Dim the demo match / paused game.
        r.extras.ui.push(XInst {
            a: [wf * 0.5, hf * 0.5, wf * 0.5, hf * 0.5],
            b: [0.01, 0.012, 0.03, if over_game { 0.7 } else { 0.62 }],
            c: [uik::BACKDROP, 0.0, 0.0, 0.0],
            d: [0.0; 4],
        });
        // Title.
        let (title_scale, title_y) = if screen == Screen::Main { (ts * 4.0, 70.0 * u) } else { (ts * 2.0, 56.0 * u) };
        let title = screen.title();
        let tw = TextBatch::width(title, title_scale);
        let bob = if screen == Screen::Main { (self.time * 2.0).sin() * 2.0 * u } else { 0.0 };
        r.text.draw(wf * 0.5 - tw * 0.5 + 2.0 * u, title_y + 2.0 * u + bob, title_scale, [0.0, 0.0, 0.0, 0.6], title);
        r.text.draw(wf * 0.5 - tw * 0.5, title_y + bob, title_scale, [1.0, 1.0, 1.0, 1.0], title);
        if screen == Screen::Main {
            let sub = "STACK CARDS. BREAK PHYSICS. NEVER CRASH.";
            let sw = TextBatch::width(sub, ts);
            r.text.draw(wf * 0.5 - sw * 0.5, title_y + title_scale * 9.0 + 6.0 * u, ts, accent, sub);
        }
        // Info lines above the list (controls, mods, lobby, notes).
        // Wrap long lines to the screen (large text on small screens).
        let max_chars = ((wf - 32.0 * u) / (8.0 * ts)).floor().max(10.0) as usize;
        let info: Vec<String> = self
            .info(screen, ctx)
            .into_iter()
            .flat_map(|l| {
                if l.is_empty() {
                    vec![l]
                } else {
                    let bang = l.starts_with('!');
                    let mut w = crate::hud::wrap(&l, max_chars);
                    if bang {
                        // Keep the warning colour on every wrapped line.
                        w.iter_mut().skip(1).for_each(|x| x.insert_str(0, "! "));
                    }
                    w
                }
            })
            .collect();
        let mut y = if screen == Screen::Main { 175.0 * u } else { 92.0 * u };
        let line_h = 10.0 * ts;
        for l in &info {
            let col = if l.starts_with('!') { [1.0, 0.45, 0.4, 1.0] } else { [0.78, 0.82, 0.95, 1.0] };
            let lw = TextBatch::width(l, ts);
            r.text.draw(wf * 0.5 - lw * 0.5, y, ts, col, l);
            y += line_h;
        }
        if !info.is_empty() {
            y += 8.0 * u;
        }
        // Footer (wrapped by hint groups), measured first so the rows can fit above it.
        let hint = if self.text_focus {
            "TYPE TO EDIT   BACKSPACE DELETE   UP/DOWN MOVE"
        } else if screen == Screen::Local {
            "UP/DOWN MOVE   LEFT/RIGHT CHANGE   ENTER / A SELECT   START ON A PAD: JOIN   ESC / B BACK"
        } else {
            "UP/DOWN MOVE   LEFT/RIGHT CHANGE   ENTER / A SELECT   ESC / B BACK"
        };
        let mut footer: Vec<String> = Vec::new();
        for group in hint.split("   ") {
            match footer.last_mut() {
                Some(l) if l.len() + 3 + group.len() <= max_chars => {
                    l.push_str("   ");
                    l.push_str(group);
                }
                _ => footer.push(group.to_string()),
            }
        }
        let footer_top = hf - 22.0 * u - 8.0 * ts - (footer.len() as f32 - 1.0) * 10.0 * ts - 6.0 * u;
        // Rows: shrink the row text if they don't fit above the footer.
        let shown = |i: &Item| match &i.value {
            Some(v) if i.text => format!("{v}_"),
            Some(v) => format!("< {v} >"),
            None => String::new(),
        };
        let mut rts = ts;
        let row_h = loop {
            let h = (12.0 * rts + 10.0 * u).max(20.0 * u);
            if rts <= 1.0 || y + h * items.len() as f32 <= footer_top {
                break h;
            }
            rts -= 1.0;
        };
        // Still too many rows (16 player slots on a small screen): show a window that
        // follows the cursor, with "more" markers above / below.
        let n_items = items.len().min(MAX_ROWS);
        let mut visible = n_items;
        let marker_h = 10.0 * rts;
        if y + row_h * n_items as f32 > footer_top {
            // Reserve a line above and below the window for the "more" markers.
            y += marker_h;
            visible = ((footer_top - y - marker_h) / row_h).floor().max(0.0) as usize;
            visible = visible.clamp(3, n_items);
        }
        let first = scroll_window(&mut self.scroll, cur, visible, n_items);
        let more_above = first > 0;
        let more_below = first + visible < n_items;
        let ts_full = ts;
        let ts = rts;
        let half_w = (230.0 * u)
            .max(
                items
                    .iter()
                    .map(|i| TextBatch::width(&i.label, ts) + TextBatch::width(&shown(i), ts) + 32.0 * u + 28.0 * u)
                    .fold(0.0, f32::max)
                    * 0.5,
            )
            .min(wf * 0.5 - 8.0 * u);
        let gap = 4.0 * u;
        self.rows.clear();
        let more_col = [0.6, 0.64, 0.78, 1.0];
        if more_above {
            let m = "^ MORE";
            r.text.draw(wf * 0.5 - TextBatch::width(m, ts) * 0.5, y - marker_h + 1.0 * u, ts, more_col, m);
        }
        for (j, (k, it)) in items.iter().enumerate().skip(first).take(visible).enumerate() {
            let slide = ((self.opened_t * 6.0 - j as f32 * 0.25).clamp(0.0, 1.0) - 1.0) * 30.0 * u;
            let c = Vec2::new(wf * 0.5 + slide, y + row_h * 0.5);
            let half = Vec2::new(half_w, row_h * 0.5 - gap * 0.5);
            self.rows.push((k, c, half));
            let hv = self.hover[k];
            let sel = k == cur;
            let fill = if sel { [0.08 + 0.05 * hv, 0.09 + 0.05 * hv, 0.16 + 0.08 * hv, 0.92] } else { [0.03, 0.035, 0.07, 0.78] };
            let border = if sel { accent } else { [0.25, 0.28, 0.4, 0.6] };
            r.extras.ui.panel(c + Vec2::new(hv * 6.0 * u, 0.0), half, fill, border);
            let alpha = if it.enabled { 1.0 } else { 0.35 };
            let col = if sel { [1.0, 1.0, 1.0, alpha] } else { [0.82, 0.85, 0.95, alpha] };
            let ty = c.y - 4.0 * ts;
            let x0 = c.x - half.x + 14.0 * u + hv * 6.0 * u;
            r.text.draw(x0, ty, ts, col, &it.label);
            if let Some(v) = &it.value {
                line.clear();
                if it.text {
                    let caret = sel && (self.time * 2.0).fract() < 0.5;
                    let _ = write!(line, "{v}{}", if caret { "_" } else { " " });
                } else {
                    let _ = write!(line, "< {v} >");
                }
                let vw = TextBatch::width(line, ts);
                let vcol = if sel { accent } else { [0.7, 0.75, 0.9, alpha] };
                r.text.draw(c.x + half.x - vw - 14.0 * u + hv * 6.0 * u, ty, ts, [vcol[0], vcol[1], vcol[2], alpha], line);
            }
            y += row_h;
        }
        if more_below {
            let m = "v MORE";
            r.text.draw(wf * 0.5 - TextBatch::width(m, ts) * 0.5, y + 2.0 * u, ts, more_col, m);
        }
        // The mascot blob on the main menu watches the selected row.
        if screen == Screen::Main
            && let Some((_, c, half)) = self.rows.iter().find(|(k, _, _)| *k == cur)
        {
            let br = 48.0 * u;
            let look = ((c.y - hf * 0.5) / (hf * 0.5)).clamp(-1.0, 1.0);
            r.extras.ui.push(XInst {
                a: [c.x - half.x - br * 1.3, c.y + br * 0.2, br, br],
                b: accent,
                c: [uik::BLOB, 1.0, -look * 0.8, ((self.time * 0.7).fract() > 0.95) as u8 as f32],
                d: [0.0; 4],
            });
        }
        // Footer.
        let ts = ts_full;
        for (k, l) in footer.iter().rev().enumerate() {
            let hw = TextBatch::width(l, ts);
            r.text.draw(wf * 0.5 - hw * 0.5, hf - 22.0 * u - 8.0 * ts - k as f32 * 10.0 * ts, ts, [0.6, 0.64, 0.78, 1.0], l);
        }
    }

    fn info(&self, s: Screen, ctx: &Ctx) -> Vec<String> {
        match s {
            Screen::Main => {
                let mut v = Vec::new();
                for (_, name) in ctx.pads.iter().take(4) {
                    v.push(format!("CONTROLLER: {}", name.to_uppercase()));
                }
                if let Some(n) = ctx.gamepad_note {
                    v.push(format!("! {}", n.to_uppercase()));
                }
                v
            }
            Screen::Local => {
                let humans = self.local.slots.iter().filter(|s| matches!(s, SlotChoice::Keyboard | SlotChoice::Pad(_))).count();
                vec![format!(
                    "{} PLAYERS, {humans} HUMAN   {} CONTROLLER(S) CONNECTED   UP TO {MAX_PLAYERS}: EXTRA SLOTS ARE BOTS",
                    self.local_players(),
                    ctx.pads.len()
                )]
            }
            Screen::Online => {
                let mut v = vec![format!(
                    "LAN / UDP: UP TO {MAX_UDP_PLAYERS} PLAYERS; THE HOST'S PORT MUST BE REACHABLE (LAN, VPN OR A FORWARDED PORT)"
                )];
                v.push(if ctx.steam {
                    format!("STEAM: UP TO {MAX_RELAY_PLAYERS} PLAYERS; FRIENDS JOIN THROUGH INVITES OR YOUR FRIENDS LIST")
                } else {
                    format!("! {}", ctx.steam_note)
                });
                if self.host_players > MAX_UDP_PLAYERS {
                    v.push(format!(
                        "! {} PLAYERS: LAN / UDP HOSTING ALLOWS {MAX_UDP_PLAYERS}; HOST A STEAM LOBBY FOR UP TO {MAX_RELAY_PLAYERS}",
                        self.host_players
                    ));
                }
                v
            }
            Screen::Lobby => ctx.lobby_lines.iter().map(|l| l.to_uppercase()).collect(),
            Screen::Mods => {
                let mut v: Vec<String> = ctx.mod_lines.iter().map(|l| l.to_uppercase()).collect();
                if v.is_empty() {
                    v.push("NO MODS LOADED".into());
                }
                v.push("PUT MODS IN ./MODS (SEE MODDING.MD); STEAM WORKSHOP ITEMS LOAD AUTOMATICALLY".into());
                v
            }
            Screen::Controls => {
                let mut v = vec![
                    "KEYBOARD + MOUSE".to_string(),
                    "A/D MOVE   W/SPACE JUMP   MOUSE AIM   LEFT CLICK FIRE".into(),
                    "RIGHT CLICK / S: TAP PARRY, HOLD BLOCK   SHIFT / E ABILITY   ESC PAUSE".into(),
                    String::new(),
                    "CONTROLLER".into(),
                    "LEFT STICK MOVE   RIGHT STICK AIM   RT / RB FIRE   A / LB JUMP".into(),
                    "LT / B: TAP PARRY, HOLD BLOCK   X / Y ABILITY   START PAUSE".into(),
                    String::new(),
                    "CARD PICK / LAW VOTE: LEFT/RIGHT CHOOSE, A / SPACE TAKE".into(),
                    "F3 PERF OVERLAY   F4 VFX QUALITY   F5 REDUCED SHAKE/FLASH   T THEME".into(),
                ];
                if !ctx.pads.is_empty() {
                    v.push(String::new());
                }
                for (_, name) in ctx.pads {
                    v.push(format!("CONNECTED: {}", name.to_uppercase()));
                }
                v
            }
            Screen::Access => vec!["CHANGES APPLY IMMEDIATELY AND ARE SAVED WHEN YOU LEAVE".into()],
            Screen::Pause if ctx.online_match => vec!["ONLINE MATCHES KEEP RUNNING WHILE THIS MENU IS OPEN".into()],
            _ => Vec::new(),
        }
    }
}

/// Keep `cur` inside a `visible`-row window over `n` rows; returns the first shown row.
fn scroll_window(scroll: &mut usize, cur: usize, visible: usize, n: usize) -> usize {
    if visible >= n {
        *scroll = 0;
        return 0;
    }
    if cur < *scroll {
        *scroll = cur;
    } else if cur >= *scroll + visible {
        *scroll = cur + 1 - visible;
    }
    *scroll = (*scroll).min(n - visible);
    *scroll
}

fn slot_name(s: SlotChoice, ctx: &Ctx) -> String {
    match s {
        SlotChoice::Off => "OFF".into(),
        SlotChoice::Keyboard => "KEYBOARD + MOUSE".into(),
        SlotChoice::Bot => "BOT".into(),
        SlotChoice::Pad(id) => match ctx.pads.iter().find(|(p, _)| *p == id) {
            Some((_, n)) => {
                let mut n = n.to_uppercase();
                n.truncate(22);
                n
            }
            None => "CONTROLLER (DISCONNECTED)".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(pads: &'a [(usize, String)], maps: &'a [String]) -> Ctx<'a> {
        Ctx {
            pads,
            maps,
            mod_lines: &[],
            steam: false,
            steam_note: "steam off",
            online_match: false,
            lobby_lines: &[],
            themes: &["slate-pink", "ice", "sand"],
            gamepad_note: None,
        }
    }

    fn press(f: &mut Front, set: &mut Settings, c: &Ctx, src: Source, a: Action) -> Vec<Cmd> {
        f.update(&[(src, a)], "", None, set, c, 0.016)
    }

    #[test]
    fn navigate_to_local_and_start() {
        let pads = [(7usize, "Pad".to_string())];
        let maps = ["Foundry".to_string(), "Twin Towers".to_string()];
        let c = ctx(&pads, &maps);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Main);
        let k = Source::Keyboard;
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::Local));
        // The connected pad got player 2 by default.
        assert_eq!(f.local.slots[..2], [SlotChoice::Keyboard, SlotChoice::Pad(7)]);
        // Cycling player 2 back skips the keyboard (player 1 has it) and lands on Bot.
        press(&mut f, &mut set, &c, k, Action::Down); // player 1
        press(&mut f, &mut set, &c, k, Action::Down); // player 2
        press(&mut f, &mut set, &c, k, Action::Left);
        assert_eq!(f.local.slots[1], SlotChoice::Bot, "{:?}", f.local.slots);
        // The pad presses Start to join: it takes the first bot slot.
        press(&mut f, &mut set, &c, Source::Pad(7), Action::Pause);
        assert_eq!(f.local.slots[1], SlotChoice::Pad(7));
        // A pad pressing Start can't claim a second slot.
        press(&mut f, &mut set, &c, Source::Pad(7), Action::Pause);
        assert_eq!(f.local.slots.iter().filter(|s| **s == SlotChoice::Pad(7)).count(), 1);
        // Map and start (past the 14 remaining player slots).
        for _ in 0..MAX_PLAYERS - 1 {
            press(&mut f, &mut set, &c, k, Action::Down);
        }
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.map, 1);
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Down);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Confirm), vec![Cmd::StartLocal]);
        // Back returns to main.
        press(&mut f, &mut set, &c, k, Action::Back);
        assert_eq!(f.screen(), Some(Screen::Main));
    }

    #[test]
    fn local_setup_fills_sixteen_slots_with_bots() {
        let pads = [(1usize, "Pad A".to_string()), (2usize, "Pad B".to_string())];
        let c = ctx(&pads, &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Main);
        let k = Source::Keyboard;
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.local_players(), 3, "keyboard + two pads");
        // The PLAYERS row (first) adds bots up to 16, then stops.
        for _ in 0..20 {
            press(&mut f, &mut set, &c, k, Action::Right);
        }
        assert_eq!(f.local_players(), MAX_PLAYERS);
        assert_eq!(f.local.slots.iter().filter(|s| **s == SlotChoice::Bot).count(), MAX_PLAYERS - 3);
        // Removing goes down to 2 players but keeps the humans.
        for _ in 0..20 {
            press(&mut f, &mut set, &c, k, Action::Left);
        }
        assert_eq!(f.local_players(), 3);
        assert!(f.local.slots[..3].iter().all(|s| matches!(s, SlotChoice::Keyboard | SlotChoice::Pad(_))));
        // Player 16 is reachable (Up wraps: BACK, START, FIRST TO, MAP, PLAYER 16) and can be a bot,
        // but no third pad exists for it.
        for _ in 0..5 {
            press(&mut f, &mut set, &c, k, Action::Up);
        }
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.slots[MAX_PLAYERS - 1], SlotChoice::Bot);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.slots[MAX_PLAYERS - 1], SlotChoice::Off, "keyboard and pads are taken");
    }

    #[test]
    fn scroll_window_follows_the_cursor() {
        let mut s = 0;
        assert_eq!(scroll_window(&mut s, 0, 8, 21), 0);
        assert_eq!(scroll_window(&mut s, 7, 8, 21), 0);
        assert_eq!(scroll_window(&mut s, 8, 8, 21), 1);
        assert_eq!(scroll_window(&mut s, 20, 8, 21), 13);
        assert_eq!(scroll_window(&mut s, 14, 8, 21), 13);
        assert_eq!(scroll_window(&mut s, 2, 8, 21), 2);
        assert_eq!(scroll_window(&mut s, 2, 30, 21), 0, "everything fits");
    }

    #[test]
    fn host_players_step_from_2_to_16_and_warn_past_the_udp_cap() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Online);
        let k = Source::Keyboard;
        press(&mut f, &mut set, &c, k, Action::Left);
        assert_eq!(f.host_players, MAX_RELAY_PLAYERS, "wraps from 2 to 16");
        assert!(f.info(Screen::Online, &c).iter().any(|l| l.contains("LAN / UDP HOSTING ALLOWS 8")));
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.host_players, 2);
        assert!(!f.info(Screen::Online, &c).iter().any(|l| l.starts_with('!') && l.contains("UDP")));
    }

    #[test]
    fn settings_edit_apply_and_save() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Settings);
        let k = Source::Keyboard;
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Confirm); // accessibility
        assert_eq!(f.screen(), Some(Screen::Access));
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Left), vec![Cmd::Apply]);
        assert_eq!(set.shake, 75);
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert!(set.colorblind);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Back), vec![Cmd::Save]);
        assert_eq!(f.screen(), Some(Screen::Settings));
    }

    #[test]
    fn steam_items_are_skipped_without_steam_and_text_fields_type() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Online);
        let k = Source::Keyboard;
        for _ in 0..3 {
            press(&mut f, &mut set, &c, k, Action::Down);
        }
        assert!(f.text_focus, "address field");
        for _ in 0..20 {
            press(&mut f, &mut set, &c, k, Action::Backspace);
        }
        f.update(&[], "10.0.0.2", None, &mut set, &c, 0.016);
        press(&mut f, &mut set, &c, k, Action::Down);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Confirm), vec![Cmd::JoinUdp("10.0.0.2:7777".into())]);
        assert_eq!(set.last_join, "10.0.0.2:7777");
        // Next Down skips the three disabled Steam rows and lands on the netcode demo.
        press(&mut f, &mut set, &c, k, Action::Down);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Confirm), vec![Cmd::NetSim]);
    }

    #[test]
    fn pause_resumes_on_back() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.open(Screen::Pause);
        assert_eq!(press(&mut f, &mut set, &c, Source::Pad(1), Action::Pause), vec![Cmd::Resume]);
        assert!(!f.active());
    }
}
