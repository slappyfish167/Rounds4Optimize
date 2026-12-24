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
use ss_sim::CardFilter;
use ss_sim::MAX_PLAYERS;
use ss_sim::card_filter::CardGroup;
use ss_sim::cards::{CardPool, Rarity};
use ss_sim::laws::Law;
use ss_sim::ruleset::{DraftStyle, LawMode, Mode, RULESET_SLOTS, Ruleset, StartAbility, TeamAssign, TimeoutRule};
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
    /// Match settings: the common options on one page (mode, map, length, HP,
    /// draft, laws, card packs), with the rest one level down in [`Screen::Advanced`].
    Rules,
    /// Every rules page, saved presets and reset.
    Advanced,
    RulesPage(RulesPage),
    Presets,
    /// Host's draft filter: categories and single cards on/off.
    CardPool,
    /// Whole card packs (the base game, each card mod) on/off.
    Packs,
    /// Offline matches (pause menu): give yourself any card, or take cards back.
    GiveCards,
    /// Sandbox match: give / take any card, invincibility, the opponent's behaviour.
    Sandbox,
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
            Screen::Rules => "MATCH SETTINGS",
            Screen::Advanced => "ADVANCED RULES",
            Screen::RulesPage(p) => p.title(),
            Screen::Presets => "SAVED PRESETS",
            Screen::CardPool => "CARD POOL",
            Screen::Packs => "CARD PACKS",
            Screen::GiveCards => "GIVE CARDS",
            Screen::Sandbox => "SANDBOX",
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
    /// Index into `Ctx::maps`; `maps.len()` means a random map (see [`resolve_map`]).
    pub map: usize,
    /// Mode and every custom rule (`rounds_to_win` is the FIRST TO row).
    pub ruleset: Ruleset,
}

/// One card in the card-pool screen (built from the loaded pool, mods included).
#[derive(Clone, Debug, PartialEq)]
pub struct CardRow {
    pub id: String,
    pub name: String,
    pub rarity: Rarity,
    pub group: CardGroup,
    /// Class tier (0 = entry; universal cards 0).
    pub tier: u8,
    /// Index into `Front::packs` (0 = the base game).
    pub pack: u8,
}

/// A card pack in the card-packs screen: the base game, or one card mod.
#[derive(Clone, Debug, PartialEq)]
pub struct PackRow {
    /// Card id prefix (`"modid"`); empty for the base game.
    pub id: String,
    pub name: String,
}

/// The map a choice names: `maps[choice]`, or a random one when `choice` is
/// past the list (the RANDOM entry). `roll` picks the random map.
pub fn resolve_map(choice: usize, maps: &[String], roll: u64) -> Option<String> {
    match maps.get(choice) {
        Some(m) => Some(m.clone()),
        None if maps.is_empty() => None,
        None => Some(maps[(roll % maps.len() as u64) as usize].clone()),
    }
}

fn map_label(choice: usize, maps: &[String]) -> String {
    match maps.get(choice) {
        Some(m) => m.to_uppercase(),
        None if maps.len() > 1 => format!("RANDOM ({})", maps.len()),
        None => "FOUNDRY".into(),
    }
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
    /// The saved rules presets changed: write `rulesets.ron`.
    SavePresets,
    /// Open the character creator.
    Characters,
    /// Give our player a copy of a card (by id; offline matches only).
    GiveCard(String),
    /// Take back our newest copy of a card (by id).
    TakeCard(String),
    /// Take back every card our player holds.
    ClearCards,
    /// Open Steam's invite dialog for the current lobby.
    Invite,
    Sandbox(SandboxCmd),
}

/// Sandbox edits (the game applies them to the match world; card ids, not indices).
#[derive(Clone, Debug, PartialEq)]
pub enum SandboxCmd {
    /// Start a sandbox match (the device that asked plays).
    Start(Source),
    Give(String),
    Take(String),
    Clear,
    /// Step which player gets the cards.
    Target(i32),
    /// Opponent: fighting bot <-> target dummy.
    Opponent,
    /// Invincibility for the target player.
    Invincible,
    /// Round-end card drafts on / off.
    Drafts,
    /// Heal, respawn and clear the arena (a fresh round; cards stay).
    ResetRound,
}

/// What the sandbox screen shows about the match (built by the game each frame).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SandboxView {
    /// Player receiving cards, and how many players there are.
    pub target: usize,
    pub players: usize,
    /// The local player (labelled YOU).
    pub me: usize,
    pub opponent_bot: bool,
    /// The target is invincible.
    pub invincible: bool,
    /// Losers still draft a card when a round ends.
    pub drafts: bool,
    /// Card ids the target holds, in pick order.
    pub held: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Quick,
    Local,
    Online,
    Characters,
    Settings,
    Mods,
    Quit,
    Back,
    Slot(u8),
    /// Total players: turns the first free slot into a bot / the last bot off.
    Players,
    /// Difficulty of every bot (a saved setting).
    BotSkill,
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
    Music,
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
    Mode,
    Rules,
    HostMode,
    HostRules,
    Advanced,
    RulesPage(RulesPage),
    Rule(Rule),
    ResetRules,
    ResetPage,
    Presets,
    PresetName,
    SavePreset,
    LoadPreset(u8),
    CardPool,
    CardsAll,
    CardsReset,
    /// Index into `CardGroup::all()` (universal, then the classes).
    Group(u8),
    /// Index into `Front::cards`.
    Card(u16),
    Packs,
    /// Index into `Front::packs`.
    Pack(u8),
    /// From the packs screen to the per-class / per-card list.
    PickCards,
    /// Pause menu: open the give-cards screen.
    GiveCards,
    /// Give-cards search text.
    CardSearch,
    /// Give-cards: take back every card.
    ClearCards,
    /// Give-cards row: index into `Front::cards`.
    Give(u16),
    Sandbox,
    Invite,
    SbCards,
    SbTarget,
    SbOpponent,
    SbInvincible,
    SbDrafts,
    SbReset,
    SbClear,
    SbSearch,
    /// Index into `Front::cards`: Right / Enter gives a copy, Left takes one back.
    SbCard(u16),
}

struct Item {
    id: Id,
    label: String,
    value: Option<String>,
    enabled: bool,
    text: bool,
    /// Opens a screen on Confirm; `value` is a summary of what is behind it.
    link: bool,
}

fn item(id: Id, label: &str) -> Item {
    Item { id, label: label.into(), value: None, enabled: true, text: false, link: false }
}

fn value(id: Id, label: &str, v: String) -> Item {
    Item { id, label: label.into(), value: Some(v), enabled: true, text: false, link: false }
}

/// A row that opens a screen and shows a summary of it.
fn link(id: Id, label: &str, summary: String) -> Item {
    Item { id, label: label.into(), value: Some(summary), enabled: true, text: false, link: true }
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
    /// Card ids our player holds (the give-cards screen), in pick order.
    pub held_cards: &'a [String],
    /// In (or joining) a Steam lobby: offer INVITE FRIENDS.
    pub steam_lobby: bool,
    /// The match is a sandbox.
    pub sandbox: Option<&'a SandboxView>,
    /// A touchscreen is in use (controls help, hints).
    pub touch: bool,
}

/// The browser build: no online play, mods, fullscreen / vsync toggles or quit.
const WEB: bool = cfg!(target_arch = "wasm32");

pub struct Front {
    stack: Vec<(Screen, usize)>,
    pub local: LocalSetup,
    pub host_players: u8,
    /// Map for matches this player hosts (same encoding as `LocalSetup::map`).
    pub host_map: usize,
    pub port_text: String,
    pub join_text: String,
    pub steam_id_text: String,
    /// Rules for matches this player hosts online.
    pub host_rules: Ruleset,
    /// Which ruleset the rules screens edit.
    pub rules_for: RulesFor,
    /// Saved named rulesets (loaded / saved by the game).
    pub presets: Vec<NamedRules>,
    pub preset_name: String,
    /// Sandbox card search (matches names and ids).
    pub sandbox_search: String,
    /// The cursor is on a text field: letters type instead of navigating.
    pub text_focus: bool,
    /// Sounds to play (drained by the game).
    pub sfx: Vec<SoundId>,
    /// The draft filter for local matches and games this player hosts.
    pub card_filter: CardFilter,
    /// Every loadable card, grouped by category (see [`Front::set_card_catalog`]).
    cards: Vec<CardRow>,
    /// Card packs in the catalog (base game first).
    packs: Vec<PackRow>,
    /// The filter as it was when the card-pool screen opened ("reset").
    filter_on_open: CardFilter,
    /// Give-cards screen search (name or id, lower case).
    pub card_search: String,
    /// First item drawn on screens too long to fit (Local with 16 slots, the card pool).
    scroll: usize,
    hover: [f32; MAX_ROWS],
    opened_t: f32,
    time: f32,
    /// Drawn rows: (item index, centre, half size), for mouse hit tests.
    rows: Vec<(usize, Vec2, Vec2)>,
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
            local: LocalSetup { slots: default_slots(), map: 0, ruleset: Ruleset::default() },
            host_players: 2,
            host_map: 0,
            host_rules: Ruleset::default(),
            rules_for: RulesFor::Local,
            presets: Vec::new(),
            preset_name: String::new(),
            sandbox_search: String::new(),
            port_text: settings.host_port.to_string(),
            join_text: settings.last_join.clone(),
            steam_id_text: String::new(),
            text_focus: false,
            sfx: Vec::new(),
            card_filter: CardFilter::default(),
            cards: Vec::new(),
            packs: vec![PackRow { id: String::new(), name: "Base game".into() }],
            filter_on_open: CardFilter::default(),
            card_search: String::new(),
            scroll: 0,
            hover: [0.0; MAX_ROWS],
            opened_t: 0.0,
            time: 0.0,
            rows: Vec::with_capacity(MAX_ROWS),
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
            // The browser build has no sockets, mod folders or window to close.
            Screen::Main if WEB => {
                vec![item(Id::Quick, "QUICK MATCH VS BOT"), item(Id::Local, "LOCAL MATCH"), item(Id::Settings, "SETTINGS")]
            }
            Screen::Main => vec![
                item(Id::Quick, "QUICK MATCH VS BOT"),
                item(Id::Local, "LOCAL MATCH"),
                item(Id::Sandbox, "SANDBOX (TRY ANY CARD)"),
                item(Id::Online, "ONLINE"),
                item(Id::Characters, "CHARACTERS"),
                item(Id::Settings, "SETTINGS"),
                item(Id::Mods, "MODS"),
                item(Id::Quit, "QUIT"),
            ],
            Screen::Local => {
                // Only the slots in use are listed: PLAYERS adds / removes bots.
                let mut v = vec![value(Id::Players, "PLAYERS", self.local_players().to_string())];
                v.extend((0..MAX_PLAYERS).filter(|&k| self.local.slots[k] != SlotChoice::Off).enumerate().map(|(n, k)| {
                    let label = format!("PLAYER {}", n + 1);
                    value(Id::Slot(k as u8), &label, slot_name(self.local.slots[k], ctx))
                }));
                v.push(value(Id::Mode, "MODE", mode_name(&self.local.ruleset)));
                v.push(value(Id::Map, "MAP", map_label(self.local.map, ctx.maps)));
                v.push(value(Id::Rounds, "FIRST TO", rule_text(Rule::Rounds, &self.local.ruleset)));
                v.push(value(Id::BotSkill, "BOT SKILL", ss_sim::bot::Difficulty::from_index(set.bot_skill).label().into()));
                v.push(link(Id::Rules, "MATCH SETTINGS", self.settings_summary(&self.local.ruleset)));
                v.push(item(Id::Start, "START"));
                v.push(item(Id::Back, "BACK"));
                v
            }
            Screen::Online => {
                let mut v = vec![
                    value(Id::HostPlayers, "PLAYERS", self.host_players.to_string()),
                    value(Id::HostMode, "HOST MODE", mode_name(&self.host_rules)),
                    link(Id::HostRules, "HOST MATCH SETTINGS", self.settings_summary(&self.host_rules)),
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
            Screen::Lobby => {
                let mut v = Vec::new();
                if ctx.steam_lobby {
                    v.push(item(Id::Invite, "INVITE FRIENDS (STEAM)"));
                }
                v.push(item(Id::CancelLobby, "CANCEL"));
                v
            }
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
                value(Id::Music, "MUSIC", pct(set.music)),
                value(Id::Ui, "MENUS AND JINGLES", pct(set.ui)),
                item(Id::Back, "BACK"),
            ],
            Screen::Video => vec![
                value(Id::Quality, "VFX QUALITY", set.quality.to_uppercase()),
                value(Id::Theme, "MAP THEME", set.theme.to_uppercase()),
                value(Id::Fullscreen, "FULLSCREEN", on(set.fullscreen)),
                value(Id::Vsync, "VSYNC", on(set.vsync)),
                item(Id::Back, "BACK"),
            ]
            .into_iter()
            .filter(|i| !(WEB && matches!(i.id, Id::Fullscreen | Id::Vsync)))
            .collect(),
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
            Screen::CardPool => self.card_pool_items(),
            Screen::Packs => self.pack_items(),
            Screen::GiveCards => self.give_items(ctx),
            Screen::Pause => {
                let mut v = vec![item(Id::Resume, "RESUME")];
                if ctx.sandbox.is_some() {
                    // The sandbox menu gives cards too (to either player).
                    v.push(item(Id::SbCards, "SANDBOX: CARDS AND CHEATS"));
                } else if !ctx.online_match {
                    v.push(link(Id::GiveCards, "GIVE CARDS", format!("{} HELD", ctx.held_cards.len())));
                }
                if ctx.steam_lobby {
                    v.push(item(Id::Invite, "INVITE FRIENDS (STEAM)"));
                }
                v.extend([item(Id::Settings, "SETTINGS"), item(Id::Controls, "CONTROLS")]);
                v.push(item(Id::ToMenu, if ctx.online_match { "LEAVE MATCH" } else { "QUIT TO MENU" }));
                if !WEB {
                    v.push(item(Id::Quit, "QUIT GAME"));
                }
                v
            }
            Screen::Rules | Screen::Advanced | Screen::RulesPage(_) | Screen::Presets => self.rules_items(s, ctx),
            Screen::Sandbox => self.sandbox_items(ctx),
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
            let name = matches!(items[cur].id, Id::PresetName | Id::CardSearch | Id::SbSearch);
            let ok = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '[' | ']') || (name && matches!(c, ' ' | '_'));
            for c in typed.chars().filter(ok) {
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
            let give = match it.id {
                Id::Give(i) => self.cards.get(i as usize).map(|c| c.id.clone()),
                _ => None,
            };
            match a {
                Action::Right | Action::Confirm if give.is_some() => {
                    out.push(Cmd::GiveCard(give.unwrap_or_default()));
                    self.sfx.push(SoundId::UiConfirm);
                }
                Action::Left | Action::Backspace if give.is_some() => {
                    out.push(Cmd::TakeCard(give.unwrap_or_default()));
                    self.sfx.push(SoundId::UiBack);
                }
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
                Action::Left | Action::Right if it.value.is_some() && !it.text && !it.link && it.enabled => {
                    let d = if a == Action::Left { -1 } else { 1 };
                    if let Some(c) = self.sandbox_step(it.id, d) {
                        self.sfx.push(SoundId::UiMove);
                        out.push(c);
                    } else if self.adjust(it.id, d, set, ctx) {
                        self.sfx.push(SoundId::UiMove);
                        out.push(if it.id == Id::BotSkill { Cmd::Save } else { Cmd::Apply });
                    }
                }
                Action::Backspace if self.text_focus => {
                    self.field_mut(it.id).pop();
                }
                Action::Backspace if it.enabled && matches!(it.id, Id::SbCard(_)) => {
                    if let Some(c) = self.sandbox_step(it.id, -1) {
                        self.sfx.push(SoundId::UiBack);
                        out.push(c);
                    }
                }
                Action::Backspace if it.enabled => {
                    if let Some(c) = self.rules_erase(it.id) {
                        out.push(c);
                    }
                }
                Action::Confirm if it.enabled => {
                    if let Some(c) = self.sandbox_step(it.id, 1) {
                        self.sfx.push(SoundId::UiConfirm);
                        out.push(c);
                    } else if it.value.is_some() && !it.text && !it.link {
                        if self.adjust(it.id, 1, set, ctx) {
                            self.sfx.push(SoundId::UiMove);
                            out.push(if it.id == Id::BotSkill { Cmd::Save } else { Cmd::Apply });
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
                Action::Back | Action::Pause | Action::Cards => {
                    if self.text_focus && a == Action::Back && src == Source::Keyboard {
                        self.text_focus = false;
                    }
                    match screen {
                        Screen::Main => {}
                        // Opened over a sandbox match (C / Select, or the pause menu): back resumes it.
                        Screen::Sandbox if self.stack.len() == 1 => {
                            self.close();
                            out.push(Cmd::Resume);
                            self.sfx.push(SoundId::UiBack);
                        }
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
        let scroll = self.scroll;
        for (i, h) in self.hover.iter_mut().enumerate() {
            let t = if i + scroll == cur { 1.0 } else { 0.0 };
            *h += (t - *h) * k;
        }
        out
    }

    fn field_mut(&mut self, id: Id) -> &mut String {
        match id {
            Id::HostPort => &mut self.port_text,
            Id::SteamLobby => &mut self.steam_id_text,
            Id::PresetName => &mut self.preset_name,
            Id::CardSearch => &mut self.card_search,
            Id::SbSearch => &mut self.sandbox_search,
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
            Id::Characters => Some(Cmd::Characters),
            Id::Sandbox => Some(Cmd::Sandbox(SandboxCmd::Start(src))),
            Id::SbCards => go(self, Screen::Sandbox),
            Id::Invite => Some(Cmd::Invite),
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
            // Survival needs free slots for the horde.
            Id::Start if self.local.ruleset.mode == Mode::Survival && self.local_players() > SURVIVAL_MAX_PLAYERS => {
                self.sfx.push(SoundId::UiBack);
                None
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
            Id::Rules
            | Id::HostRules
            | Id::Advanced
            | Id::RulesPage(_)
            | Id::Presets
            | Id::ResetRules
            | Id::ResetPage
            | Id::SavePreset
            | Id::LoadPreset(_) => self.rules_activate(id),
            Id::CardPool | Id::PickCards => {
                if id == Id::CardPool {
                    self.filter_on_open = self.card_filter.clone();
                }
                go(self, Screen::CardPool)
            }
            Id::Packs => {
                self.filter_on_open = self.card_filter.clone();
                go(self, Screen::Packs)
            }
            Id::CardsAll => {
                self.card_filter = CardFilter::default();
                None
            }
            Id::GiveCards => go(self, Screen::GiveCards),
            Id::ClearCards => Some(Cmd::ClearCards),
            Id::CardsReset => {
                self.card_filter = self.filter_on_open.clone();
                None
            }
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
                // No OFF here: unused slots are hidden and PLAYERS removes bots.
                opts.push(SlotChoice::Bot);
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
                // Every map, then RANDOM (when there is more than one).
                let n = ctx.maps.len() + usize::from(ctx.maps.len() > 1);
                let host = self.screen() != Some(Screen::Local) && self.rules_for == RulesFor::Host;
                let m = if host { &mut self.host_map } else { &mut self.local.map };
                let cur = (*m).min(n.saturating_sub(1));
                *m = (cur as i32 + d).rem_euclid(n.max(1) as i32) as usize;
                n > 1
            }
            Id::Rounds => {
                const R: [u8; 4] = [3, 5, 7, 10];
                let rs = &mut self.local.ruleset;
                let i = R.iter().position(|&r| r >= rs.rounds_to_win).unwrap_or(1) as i32;
                rs.rounds_to_win = R[(i + d).rem_euclid(4) as usize];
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
                    // Down to 1 player (solo practice); humans stay (change their slot to
                    // remove them).
                    match slots.iter().enumerate().skip(1).rev().find(|(_, s)| **s == SlotChoice::Bot) {
                        Some((k, _)) => slots[k] = SlotChoice::Off,
                        None => return false,
                    }
                }
                true
            }
            Id::Mode | Id::HostMode | Id::Rule(_) => self.rules_adjust(id, d),
            Id::HostPlayers => {
                // 2..=16; plain UDP refuses more than 8 when hosting (see the info line).
                let span = MAX_RELAY_PLAYERS as i32 - 1;
                self.host_players = (self.host_players as i32 - 2 + d).rem_euclid(span) as u8 + 2;
                true
            }
            Id::Master => step(&mut s.master, d * 10),
            Id::Sfx => step(&mut s.sfx, d * 10),
            Id::Ui => step(&mut s.ui, d * 10),
            Id::Music => step(&mut s.music, d * 10),
            Id::Shake => step(&mut s.shake, d * 25),
            Id::BotSkill => {
                s.bot_skill = (s.bot_skill as i32 + d).rem_euclid(4) as u8;
                true
            }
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
                s.theme = ctx.themes.get((i + d).rem_euclid(n) as usize).unwrap_or(&"shapes").to_string();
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
            Id::Group(_) | Id::Card(_) | Id::Pack(_) => self.toggle_pool(id),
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
        } else if matches!(screen, Screen::Rules | Screen::RulesPage(_) | Screen::Presets) {
            "UP/DOWN MOVE   LEFT/RIGHT CHANGE   BACKSPACE / X RESET   ESC / B BACK"
        } else if screen == Screen::GiveCards {
            "UP/DOWN MOVE   RIGHT / ENTER / A: GIVE   LEFT / BACKSPACE: TAKE BACK   ESC / B BACK"
        } else if matches!(screen, Screen::CardPool | Screen::Packs) {
            "UP/DOWN MOVE   LEFT/RIGHT OR ENTER / A: TOGGLE   ESC / B BACK"
        } else if screen == Screen::Sandbox {
            "UP/DOWN MOVE   RIGHT / ENTER / A: GIVE   LEFT / BACKSPACE / X: TAKE   ESC / B RESUME"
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
            Some(v) if i.link => format!("{v}  >"),
            Some(v) => format!("< {v} >"),
            None => String::new(),
        };
        // Long lists (the card pool) scroll at full text size; short ones shrink to fit.
        let long = items.len() > MAX_ROWS;
        let mut rts = ts;
        let row_h = loop {
            let h = (12.0 * rts + 10.0 * u).max(20.0 * u);
            if long || rts <= 1.0 || y + h * items.len() as f32 <= footer_top {
                break h;
            }
            rts -= 1.0;
        };
        // Too many rows (16 player slots on a small screen, the card pool): show a window
        // that follows the cursor, with "more" markers above / below.
        let n_items = items.len();
        let mut visible = n_items.min(MAX_ROWS);
        let marker_h = 10.0 * rts;
        if n_items > MAX_ROWS || y + row_h * visible as f32 > footer_top {
            // Reserve a line above and below the window for the "more" markers.
            y += marker_h;
            visible = ((footer_top - y - marker_h) / row_h).floor().max(0.0) as usize;
            visible = visible.clamp(3.min(n_items), n_items.min(MAX_ROWS));
        }
        self.scroll = scroll_for(cur, self.scroll, visible, n_items);
        let first = self.scroll;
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
        // `k`: item index (rows, cursor, mouse); `j`: shown row (slide-in, hover easing).
        for (j, (k, it)) in items.iter().enumerate().skip(first).take(visible).enumerate() {
            let slide = ((self.opened_t * 6.0 - j as f32 * 0.25).clamp(0.0, 1.0) - 1.0) * 30.0 * u;
            let c = Vec2::new(wf * 0.5 + slide, y + row_h * 0.5);
            let half = Vec2::new(half_w, row_h * 0.5 - gap * 0.5);
            self.rows.push((k, c, half));
            let hv = self.hover[j];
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
                } else if it.link {
                    let _ = write!(line, "{v}  >");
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
                let r = &self.local.ruleset;
                vec![
                    format!(
                        "{} PLAYERS, {humans} HUMAN   {} CONTROLLER(S) CONNECTED   UP TO {MAX_PLAYERS}: EXTRA SLOTS ARE BOTS",
                        self.local_players(),
                        ctx.pads.len()
                    ),
                    format!("{}: {}", mode_name(r), mode_blurb(r)),
                    if r.mode == Mode::Survival && self.local_players() > SURVIVAL_MAX_PLAYERS {
                        format!("! SURVIVAL: UP TO {SURVIVAL_MAX_PLAYERS} PLAYERS (THE HORDE NEEDS THE OTHER SLOTS)")
                    } else if self.local_players() == 1 {
                        "SOLO PRACTICE: NO OPPONENTS. PAUSE > GIVE CARDS TO TRY ANY BUILD".into()
                    } else {
                        String::new()
                    },
                ]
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
            Screen::Controls if ctx.touch => vec![
                "TOUCHSCREEN".to_string(),
                "LEFT THUMB: DRAG LEFT / RIGHT TO RUN, UP TO JUMP".into(),
                "RIGHT THUMB: DRAG TO AIM, YOU FIRE WHILE THE STICK IS PUSHED".into(),
                "BLOCK: TAP TO PARRY, HOLD TO BLOCK    SKILL: YOUR ABILITY    JUMP BUTTON".into(),
                "TOP RIGHT: PAUSE".into(),
                String::new(),
                "CARD PICK / LAW VOTE: TAP A CARD".into(),
                "MENUS: TAP, OR DRAG TO SCROLL".into(),
            ],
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
            Screen::Rules | Screen::Advanced | Screen::RulesPage(_) | Screen::Presets => self.rules_info(s),
            Screen::Pause if ctx.online_match => vec!["ONLINE MATCHES KEEP RUNNING WHILE THIS MENU IS OPEN".into()],
            Screen::CardPool => self.card_pool_info(),
            Screen::Packs => self.pack_info(),
            Screen::GiveCards => vec![
                format!("YOU HOLD {} CARD(S). CARDS STAY UNTIL THE MATCH ENDS", ctx.held_cards.len()),
                "TYPE IN SEARCH TO FILTER BY NAME OR ID. ACHIEVEMENTS ARE OFF ONCE YOU GIVE CARDS".into(),
            ],
            Screen::Sandbox => self.sandbox_info(ctx),
            _ => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------- match rules

/// Pages of the custom rules screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RulesPage {
    Match,
    /// The active mode's own settings (zone, bomb, waves, boss); hidden for Classic / Teams.
    Mode,
    Teams,
    Draft,
    Handicap,
    Laws,
    Tuning,
}

impl RulesPage {
    pub const ALL: [RulesPage; 7] =
        [RulesPage::Match, RulesPage::Mode, RulesPage::Teams, RulesPage::Draft, RulesPage::Handicap, RulesPage::Laws, RulesPage::Tuning];

    fn title(self) -> &'static str {
        match self {
            RulesPage::Match => "MATCH",
            RulesPage::Mode => "MODE SETTINGS",
            RulesPage::Teams => "PLAYERS & TEAMS",
            RulesPage::Draft => "DRAFT",
            RulesPage::Handicap => "HANDICAP",
            RulesPage::Laws => "ARENA LAWS",
            RulesPage::Tuning => "TUNING",
        }
    }
}

/// Which ruleset the rules screens edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RulesFor {
    Local,
    Host,
}

/// One editable ruleset field (a stepper, toggle or list row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Rounds,
    WinsPerPoint,
    MapRotation,
    Overtime,
    RoundTime,
    Timeout,
    Ending,
    Teams,
    TeamAssign,
    SlotTeam(u8),
    FfBullets,
    FfExplosions,
    Respawn,
    StartCards,
    StartAbility,
    Draft,
    Offers,
    PickTime,
    RarityBias,
    CardCap,
    UnderdogGap,
    UnderdogExtra,
    UnderdogHp,
    LeaderHp,
    LawMode,
    FixedLaw,
    LawInterval,
    LawDuration,
    AllowLaw(u8),
    MaxHp,
    Damage,
    Move,
    BulletSpeed,
    Gravity,
    Reload,
    Cooldown,
    // King of the Hill
    ZoneRadius,
    Capture,
    ZoneMove,
    Contested,
    Decay,
    // Hot Potato
    Fuse,
    FuseShrink,
    Bombs,
    CarrierSpeed,
    CarrierDamage,
    // Survival
    Waves,
    FirstWave,
    PerWave,
    WaveHp,
    WaveCards,
    BossEvery,
    Lives,
    Difficulty,
    // Last Stand
    BossHp,
    BossDamage,
    BossCards,
    BossRotation,
    BossWin,
    ChallengerRespawn,
}

/// A named ruleset saved by the host (`rulesets.ron` next to `settings.ron`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NamedRules {
    pub name: String,
    pub rules: Ruleset,
}

/// Most saved presets shown (the row list is bounded).
pub const MAX_PRESETS: usize = 12;
const ROUND_TIMES: [u16; 10] = [0, 30, 45, 60, 90, 120, 180, 240, 300, 600];

/// Modes the menus offer (only the implemented ones).
pub fn menu_modes() -> impl Iterator<Item = Mode> {
    Mode::ALL.iter().copied().filter(|m| m.implemented())
}

/// A mod-defined mode the menus can offer (from the loaded mod set).
#[derive(Clone, Debug, PartialEq)]
pub struct ModeEntry {
    pub key: u32,
    pub name: String,
    pub blurb: String,
    /// The rules a match of it starts from (base preset + the mod's overrides).
    pub rules: Ruleset,
}

/// The loaded mod modes (set whenever mods load or reload). Process-wide, so the
/// free functions that name modes (lobby summaries, info lines) can see them.
static MOD_MODES: std::sync::RwLock<Vec<ModeEntry>> = std::sync::RwLock::new(Vec::new());

pub fn set_mod_modes(v: Vec<ModeEntry>) {
    *MOD_MODES.write().unwrap_or_else(|e| e.into_inner()) = v;
}

fn mod_mode_entry(key: u32) -> Option<ModeEntry> {
    if key == 0 {
        return None;
    }
    MOD_MODES.read().unwrap_or_else(|e| e.into_inner()).iter().find(|m| m.key == key).cloned()
}

/// Every mode the selector cycles through: the built-ins, then the mod modes.
fn mode_choices() -> Vec<(Mode, u32)> {
    let mut v: Vec<(Mode, u32)> = menu_modes().map(|m| (m, 0)).collect();
    v.extend(MOD_MODES.read().unwrap_or_else(|e| e.into_inner()).iter().map(|m| (m.rules.mode, m.key)));
    v
}

/// The mode's display name (a mod mode's own name), upper case.
pub fn mode_name(r: &Ruleset) -> String {
    match mod_mode_entry(r.mod_mode) {
        Some(m) => m.name.to_uppercase(),
        None if r.mod_mode != 0 => format!("{} (MOD MODE MISSING)", r.mode.name().to_uppercase()),
        None => r.mode.name().to_uppercase(),
    }
}

pub fn mode_blurb(r: &Ruleset) -> String {
    match mod_mode_entry(r.mod_mode) {
        Some(m) => m.blurb.to_uppercase(),
        None => r.mode.blurb().to_uppercase(),
    }
}

/// The preset `r` resets to: the mod mode's rules, or the built-in mode's preset.
pub fn preset_of(r: &Ruleset) -> Ruleset {
    match mod_mode_entry(r.mod_mode) {
        Some(m) => m.rules,
        None => Ruleset::preset(r.mode),
    }
}

/// The rows of the MATCH SETTINGS page (besides mode, map and card packs): the
/// options most matches change. Everything else is under ADVANCED RULES.
const QUICK_RULES: &[(Rule, &str)] = &[
    (Rule::Rounds, "FIRST TO"),
    (Rule::WinsPerPoint, "FIGHTS PER ROUND POINT"),
    (Rule::MapRotation, "NEW MAP EVERY FIGHT"),
    (Rule::RoundTime, "ROUND TIMER"),
    (Rule::MaxHp, "PLAYER HP"),
    (Rule::Damage, "DAMAGE"),
    (Rule::Offers, "CARDS OFFERED"),
    (Rule::Draft, "WHO PICKS CARDS"),
    (Rule::LawMode, "ARENA LAWS"),
];

/// Every rule a host can edit (per-player teams for all slots), each once.
fn all_rules(r: &Ruleset) -> Vec<Rule> {
    let mut v: Vec<Rule> = Vec::new();
    for p in RulesPage::ALL {
        for k in page_rules(p, r, RULESET_SLOTS) {
            if !v.contains(&k) {
                v.push(k);
            }
        }
    }
    v
}

/// Rules that differ from the mode's defaults. FIRST TO is left out: it is kept
/// across mode changes and shown on the setup screens anyway.
pub fn changed_rules(r: &Ruleset) -> usize {
    let d = preset_of(r);
    all_rules(r).into_iter().filter(|&k| differs(k, r, &d)).count()
}

/// Does `r` change rule `k` from the defaults `d`? (FIRST TO never counts; the
/// fixed law only counts when both are fixed, else LAWS already does.)
fn differs(k: Rule, r: &Ruleset, d: &Ruleset) -> bool {
    match k {
        Rule::Rounds => false,
        Rule::FixedLaw if !matches!((r.law_mode, d.law_mode), (LawMode::Fixed(_), LawMode::Fixed(_))) => false,
        _ => rule_text(k, r) != rule_text(k, d),
    }
}

/// [`changed_rules`] among the MATCH SETTINGS rows.
fn changed_quick(r: &Ruleset) -> usize {
    let d = preset_of(r);
    let mut ks: Vec<Rule> = QUICK_RULES.iter().map(|q| q.0).collect();
    ks.push(Rule::FixedLaw);
    ks.into_iter().filter(|&k| differs(k, r, &d)).count()
}

/// Survival needs free slots for the horde.
pub const SURVIVAL_MAX_PLAYERS: usize = MAX_PLAYERS - 4;

/// Rules that keep achievements and stats meaningful (no global tuning or free cards).
pub fn fair_rules(r: &Ruleset) -> bool {
    let d = Ruleset::default();
    [r.max_hp_pct, r.damage_pct, r.move_speed_pct, r.bullet_speed_pct, r.gravity_pct, r.reload_pct, r.cooldown_pct] == [d.max_hp_pct; 7]
        && r.starting_cards == 0
        && r.starting_ability == StartAbility::None
}

fn page_rules(page: RulesPage, r: &Ruleset, players: usize) -> Vec<Rule> {
    match page {
        RulesPage::Match => {
            vec![Rule::Rounds, Rule::WinsPerPoint, Rule::MapRotation, Rule::Overtime, Rule::RoundTime, Rule::Timeout, Rule::Ending]
        }
        RulesPage::Mode => match r.mode {
            Mode::Hill => vec![Rule::ZoneRadius, Rule::Capture, Rule::ZoneMove, Rule::Contested, Rule::Decay],
            Mode::Potato => vec![Rule::Fuse, Rule::FuseShrink, Rule::Bombs, Rule::CarrierSpeed, Rule::CarrierDamage],
            Mode::Survival => vec![
                Rule::Waves,
                Rule::FirstWave,
                Rule::PerWave,
                Rule::WaveHp,
                Rule::WaveCards,
                Rule::BossEvery,
                Rule::Lives,
                Rule::Difficulty,
            ],
            Mode::LastStand => {
                vec![Rule::BossHp, Rule::BossDamage, Rule::BossCards, Rule::BossRotation, Rule::BossWin, Rule::ChallengerRespawn]
            }
            Mode::Classic | Mode::Teams => Vec::new(),
        },
        RulesPage::Teams => {
            let mut v = vec![Rule::Teams, Rule::TeamAssign];
            if r.teams() && r.team_assign == TeamAssign::Host {
                v.extend((0..players.min(RULESET_SLOTS) as u8).map(Rule::SlotTeam));
            }
            v.extend([Rule::FfBullets, Rule::FfExplosions, Rule::Respawn, Rule::StartCards, Rule::StartAbility]);
            v
        }
        RulesPage::Draft => vec![Rule::Draft, Rule::Offers, Rule::PickTime, Rule::RarityBias, Rule::CardCap],
        RulesPage::Handicap => vec![Rule::UnderdogGap, Rule::UnderdogExtra, Rule::UnderdogHp, Rule::LeaderHp],
        RulesPage::Laws => {
            let mut v = vec![Rule::LawMode, Rule::FixedLaw, Rule::LawInterval, Rule::LawDuration];
            v.extend((0..Law::ALL.len() as u8).map(Rule::AllowLaw));
            v
        }
        RulesPage::Tuning => vec![Rule::MaxHp, Rule::Damage, Rule::Move, Rule::BulletSpeed, Rule::Gravity, Rule::Reload, Rule::Cooldown],
    }
}

fn rule_label(rule: Rule) -> String {
    match rule {
        Rule::Rounds => "FIRST TO".into(),
        Rule::WinsPerPoint => "FIGHTS PER ROUND POINT".into(),
        Rule::MapRotation => "NEW MAP EVERY FIGHT".into(),
        Rule::Overtime => "KEEP PLAYING AFTER A WIN".into(),
        Rule::RoundTime => "ROUND TIMER".into(),
        Rule::Timeout => "WHEN TIME RUNS OUT".into(),
        Rule::Ending => "PAUSE AFTER A ROUND".into(),
        Rule::Teams => "TEAMS".into(),
        Rule::TeamAssign => "TEAM ASSIGNMENT".into(),
        Rule::SlotTeam(k) => format!("PLAYER {} TEAM", k + 1),
        Rule::FfBullets => "FRIENDLY FIRE: BULLETS".into(),
        Rule::FfExplosions => "FRIENDLY FIRE: EXPLOSIONS".into(),
        Rule::Respawn => "RESPAWN DELAY".into(),
        Rule::StartCards => "STARTING CARDS".into(),
        Rule::StartAbility => "STARTING ABILITY".into(),
        Rule::Draft => "DRAFT STYLE".into(),
        Rule::Offers => "CARDS OFFERED".into(),
        Rule::PickTime => "PICK TIME".into(),
        Rule::RarityBias => "RARE CARD WEIGHT".into(),
        Rule::CardCap => "CARD LIMIT".into(),
        Rule::UnderdogGap => "UNDERDOG: ROUNDS BEHIND".into(),
        Rule::UnderdogExtra => "UNDERDOG: EXTRA OFFERS".into(),
        Rule::UnderdogHp => "UNDERDOG: MAX HP".into(),
        Rule::LeaderHp => "LEADER: MAX HP".into(),
        Rule::LawMode => "LAWS".into(),
        Rule::FixedLaw => "FIXED LAW".into(),
        Rule::LawInterval => "VOTE EVERY".into(),
        Rule::LawDuration => "LAW LASTS".into(),
        Rule::AllowLaw(k) => Law::ALL[k as usize].name().to_uppercase(),
        Rule::MaxHp => "MAX HP".into(),
        Rule::Damage => "DAMAGE".into(),
        Rule::Move => "MOVE SPEED".into(),
        Rule::BulletSpeed => "BULLET SPEED".into(),
        Rule::Gravity => "GRAVITY".into(),
        Rule::Reload => "RELOAD TIME".into(),
        Rule::Cooldown => "COOLDOWNS".into(),
        Rule::ZoneRadius => "ZONE SIZE".into(),
        Rule::Capture => "HOLD TIME TO WIN".into(),
        Rule::ZoneMove => "ZONE MOVES EVERY".into(),
        Rule::Contested => "CONTESTED ZONE".into(),
        Rule::Decay => "EMPTY ZONE DRAINS".into(),
        Rule::Fuse => "FUSE".into(),
        Rule::FuseShrink => "SHORTER FUSE PER PASS".into(),
        Rule::Bombs => "BOMBS".into(),
        Rule::CarrierSpeed => "CARRIER SPEED".into(),
        Rule::CarrierDamage => "CARRIER DAMAGE TAKEN".into(),
        Rule::Waves => "WAVES PER ROUND".into(),
        Rule::FirstWave => "BOTS IN WAVE 1".into(),
        Rule::PerWave => "EXTRA BOTS PER WAVE".into(),
        Rule::WaveHp => "HORDE HP PER WAVE".into(),
        Rule::WaveCards => "HORDE CARD EVERY".into(),
        Rule::BossEvery => "BOSS EVERY".into(),
        Rule::Lives => "SHARED LIVES".into(),
        Rule::Difficulty => "HORDE SKILL".into(),
        Rule::BossHp => "BOSS HP (AT 3 CHALLENGERS)".into(),
        Rule::BossDamage => "BOSS DAMAGE".into(),
        Rule::BossCards => "BOSS FREE CARDS".into(),
        Rule::BossRotation => "WHO IS THE BOSS".into(),
        Rule::BossWin => "WHEN TIME RUNS OUT".into(),
        Rule::ChallengerRespawn => "CHALLENGERS RESPAWN".into(),
    }
}

fn on_off(b: bool) -> String {
    if b { "ON".into() } else { "OFF".into() }
}

fn rule_text(rule: Rule, r: &Ruleset) -> String {
    let pc = |v: u16| format!("{v}%");
    let rounds = |n: u8| format!("{n} ROUND{}", if n == 1 { "" } else { "S" });
    match rule {
        Rule::Rounds => rounds(r.rounds_to_win),
        Rule::WinsPerPoint => match r.wins_per_point {
            1 => "1 (EVERY FIGHT SCORES)".into(),
            n => format!("WIN {n}"),
        },
        Rule::MapRotation => on_off(r.map_rotation),
        Rule::Overtime => match r.overtime_rounds {
            0 => "OFF".into(),
            n => format!("VOTE: +{}", rounds(n)),
        },
        Rule::RoundTime => match r.round_time_secs {
            0 => "OFF".into(),
            s if s % 60 == 0 => format!("{} MIN", s / 60),
            s => format!("{s} S"),
        },
        Rule::Timeout => match r.timeout_rule {
            TimeoutRule::MostHp => "MOST HP WINS".into(),
            TimeoutRule::Draw => "DRAW".into(),
            TimeoutRule::ForceRing => "SUDDEN DEATH RING".into(),
        },
        Rule::Ending => format!("{:.1} S", r.ending_ticks as f32 / 120.0),
        Rule::Teams => {
            if r.teams() {
                r.team_count.to_string()
            } else {
                "OFF".into()
            }
        }
        Rule::TeamAssign => match r.team_assign {
            TeamAssign::Alternate => "ALTERNATE".into(),
            TeamAssign::Blocks => "IN BLOCKS".into(),
            TeamAssign::Host => "CHOSEN PER PLAYER".into(),
        },
        Rule::SlotTeam(k) => format!("TEAM {}", r.slot_teams[k as usize] % r.team_count.max(1) + 1),
        Rule::FfBullets => on_off(r.friendly_fire_bullets),
        Rule::FfExplosions => on_off(r.friendly_fire_explosions),
        Rule::Respawn => {
            if r.respawn_secs == 0 {
                "OFF".into()
            } else {
                format!("{} S", r.respawn_secs)
            }
        }
        Rule::StartCards => r.starting_cards.to_string(),
        Rule::StartAbility => {
            if r.starting_ability == StartAbility::Random {
                "RANDOM".into()
            } else {
                "NONE".into()
            }
        }
        Rule::Draft => r.draft_style.name().to_uppercase(),
        Rule::Offers => r.offers.to_string(),
        Rule::PickTime => format!("{} S", r.pick_time_secs),
        Rule::RarityBias => pc(r.rarity_bias_pct),
        Rule::CardCap => {
            if r.card_cap == 0 {
                "NONE".into()
            } else {
                r.card_cap.to_string()
            }
        }
        Rule::UnderdogGap => {
            if r.underdog_gap == 0 {
                "OFF".into()
            } else {
                rounds(r.underdog_gap)
            }
        }
        Rule::UnderdogExtra => format!("+{}", r.underdog_extra_offers),
        Rule::UnderdogHp => pc(r.underdog_hp_pct),
        Rule::LeaderHp => pc(r.leader_hp_pct),
        Rule::LawMode => match r.law_mode {
            LawMode::Vote => "VOTE".into(),
            LawMode::Random => "RANDOM".into(),
            LawMode::Fixed(_) => "FIXED".into(),
            LawMode::Off => "OFF".into(),
        },
        Rule::FixedLaw => match r.law_mode {
            LawMode::Fixed(l) => l.name().to_uppercase(),
            _ => "-".into(),
        },
        Rule::LawInterval => rounds(r.law_interval_rounds),
        Rule::LawDuration => rounds(r.law_duration_rounds),
        Rule::AllowLaw(k) => {
            if r.allowed_laws & (1 << k) != 0 {
                "ALLOWED".into()
            } else {
                "BANNED".into()
            }
        }
        Rule::MaxHp => pc(r.max_hp_pct),
        Rule::Damage => pc(r.damage_pct),
        Rule::Move => pc(r.move_speed_pct),
        Rule::BulletSpeed => pc(r.bullet_speed_pct),
        Rule::Gravity => pc(r.gravity_pct),
        Rule::Reload => pc(r.reload_pct),
        Rule::Cooldown => pc(r.cooldown_pct),
        Rule::ZoneRadius => format!("{:.1} M", r.hill.zone_radius_dm as f32 / 10.0),
        Rule::Capture => format!("{} S", r.hill.capture_secs_to_win),
        Rule::ZoneMove => match r.hill.zone_move_secs {
            0 => "NEVER".into(),
            s => format!("{s} S"),
        },
        Rule::Contested => {
            if r.hill.contested_rule == 1 {
                "MOST PLAYERS SCORE".into()
            } else {
                "NOBODY SCORES".into()
            }
        }
        Rule::Decay => on_off(r.hill.decay_when_empty),
        Rule::Fuse => format!("{} S", r.potato.fuse_secs),
        Rule::FuseShrink => pc(r.potato.fuse_shrink_on_pass_pct as u16),
        Rule::Bombs => match r.potato.bombs {
            0 => "1 PER 4 PLAYERS".into(),
            n => n.to_string(),
        },
        Rule::CarrierSpeed => pc(r.potato.carrier_speed_pct),
        Rule::CarrierDamage => pc(r.potato.carrier_damage_taken_pct),
        Rule::Waves => r.survival.waves.to_string(),
        Rule::FirstWave => format!("{} (+1 PER 2 PLAYERS)", r.survival.bots_first_wave),
        Rule::PerWave => format!("+{}", r.survival.bots_per_wave),
        Rule::WaveHp => format!("+{}%", r.survival.wave_hp_scale_pct.saturating_sub(100)),
        Rule::WaveCards => match r.survival.wave_card_every {
            0 => "NEVER".into(),
            1 => "EVERY WAVE".into(),
            n => format!("{n} WAVES"),
        },
        Rule::BossEvery => match r.survival.boss_every {
            0 => "NO BOSS".into(),
            1 => "EVERY WAVE".into(),
            n => format!("{n} WAVES"),
        },
        Rule::Lives => r.survival.lives.to_string(),
        Rule::Difficulty => ["EASY, 50% DAMAGE", "NORMAL, 75% DAMAGE", "HARD, 100% DAMAGE", "EXPERT, 130% DAMAGE"]
            [r.survival.bot_difficulty.min(3) as usize]
            .into(),
        Rule::BossHp => pc(r.last_stand.boss_hp_pct),
        Rule::BossDamage => pc(r.last_stand.boss_damage_pct),
        Rule::BossCards => r.last_stand.boss_free_cards.to_string(),
        Rule::BossRotation => ["EVERYONE IN TURN", "RANDOM", "ALWAYS PLAYER 1"][r.last_stand.boss_rotation.min(2) as usize].into(),
        Rule::BossWin => {
            if r.last_stand.boss_win == 0 {
                "BOSS WINS".into()
            } else {
                "CHALLENGERS WIN".into()
            }
        }
        Rule::ChallengerRespawn => match r.last_stand.challengers_respawn_secs {
            0 => "OFF".into(),
            s => format!("{s} S"),
        },
    }
}

/// Rows that only matter under other settings are shown greyed out.
fn rule_enabled(rule: Rule, r: &Ruleset) -> bool {
    match rule {
        // Survival and Last Stand set the sides themselves.
        Rule::Teams => !r.mode.fixed_sides() && r.mode != Mode::Classic,
        Rule::TeamAssign | Rule::SlotTeam(_) => r.teams() && !r.mode.fixed_sides(),
        Rule::FfBullets | Rule::FfExplosions => r.teams(),
        Rule::Respawn => r.teams() || matches!(r.mode, Mode::Hill | Mode::Survival) || r.mod_mode != 0,
        Rule::Timeout => r.round_time_secs > 0,
        // Other modes score every fight, and have no continue vote.
        Rule::WinsPerPoint => matches!(r.mode, Mode::Classic | Mode::Teams) && r.mod_mode == 0,
        Rule::Overtime => !matches!(r.mode, Mode::Survival | Mode::LastStand) && r.mod_mode == 0,
        Rule::UnderdogExtra | Rule::UnderdogHp => r.underdog_gap > 0,
        Rule::FixedLaw => matches!(r.law_mode, LawMode::Fixed(_)),
        Rule::LawInterval | Rule::LawDuration | Rule::AllowLaw(_) => matches!(r.law_mode, LawMode::Vote | LawMode::Random),
        _ => true,
    }
}

fn step_u8(v: &mut u8, d: i32, by: i32, (lo, hi): (u8, u8)) {
    *v = (*v as i32 + d * by).clamp(lo as i32, hi as i32) as u8;
}

fn step_u16(v: &mut u16, d: i32, by: i32, (lo, hi): (u16, u16)) {
    *v = (*v as i32 + d * by).clamp(lo as i32, hi as i32) as u16;
}

fn cycle<T: Copy + PartialEq>(all: &[T], v: &mut T, d: i32) {
    let i = all.iter().position(|x| x == v).unwrap_or(0) as i32;
    *v = all[(i + d).rem_euclid(all.len() as i32) as usize];
}

/// Step one rule (Left/Right); returns whether anything changed. The result is validated.
fn rule_step(rule: Rule, r: &mut Ruleset, d: i32) -> bool {
    use ss_sim::ruleset::limits::*;
    let before = *r;
    match rule {
        Rule::Rounds => step_u8(&mut r.rounds_to_win, d, 1, ROUNDS),
        Rule::WinsPerPoint => step_u8(&mut r.wins_per_point, d, 1, WINS_PER_POINT),
        Rule::MapRotation => r.map_rotation = !r.map_rotation,
        Rule::Overtime => step_u8(&mut r.overtime_rounds, d, 1, OVERTIME),
        Rule::RoundTime => {
            let i = ROUND_TIMES.iter().position(|&t| t >= r.round_time_secs).unwrap_or(0) as i32;
            r.round_time_secs = ROUND_TIMES[(i + d).clamp(0, ROUND_TIMES.len() as i32 - 1) as usize];
        }
        Rule::Timeout => cycle(TimeoutRule::ALL, &mut r.timeout_rule, d),
        Rule::Ending => step_u16(&mut r.ending_ticks, d, 60, ENDING_TICKS),
        Rule::Teams if r.mode.teams_optional() => {
            // Free-for-all (0) or 2..=8 teams.
            let seq: Vec<u8> = std::iter::once(0).chain(TEAMS.0..=TEAMS.1).collect();
            let i = seq.iter().position(|&t| t == r.team_count).unwrap_or(0) as i32;
            r.team_count = seq[(i + d).clamp(0, seq.len() as i32 - 1) as usize];
        }
        Rule::Teams => step_u8(&mut r.team_count, d, 1, TEAMS),
        Rule::TeamAssign => cycle(TeamAssign::ALL, &mut r.team_assign, d),
        Rule::SlotTeam(k) => {
            let n = r.team_count.max(1) as i32;
            let t = &mut r.slot_teams[k as usize];
            *t = ((*t as i32 % n) + d).rem_euclid(n) as u8;
        }
        Rule::FfBullets => r.friendly_fire_bullets = !r.friendly_fire_bullets,
        Rule::FfExplosions => r.friendly_fire_explosions = !r.friendly_fire_explosions,
        Rule::Respawn => step_u8(&mut r.respawn_secs, d, 1, RESPAWN),
        Rule::StartCards => step_u8(&mut r.starting_cards, d, 1, STARTING_CARDS),
        Rule::StartAbility => cycle(StartAbility::ALL, &mut r.starting_ability, d),
        Rule::Draft => cycle(DraftStyle::ALL, &mut r.draft_style, d),
        Rule::Offers => step_u8(&mut r.offers, d, 1, OFFERS),
        Rule::PickTime => step_u8(&mut r.pick_time_secs, d, 5, PICK_TIME),
        Rule::RarityBias => step_u16(&mut r.rarity_bias_pct, d, 25, RARITY_BIAS),
        Rule::CardCap => step_u8(&mut r.card_cap, d, 1, CARD_CAP),
        Rule::UnderdogGap => step_u8(&mut r.underdog_gap, d, 1, UNDERDOG_GAP),
        Rule::UnderdogExtra => step_u8(&mut r.underdog_extra_offers, d, 1, UNDERDOG_EXTRA),
        Rule::UnderdogHp => step_u16(&mut r.underdog_hp_pct, d, 10, HANDICAP_HP_PCT),
        Rule::LeaderHp => step_u16(&mut r.leader_hp_pct, d, 10, HANDICAP_HP_PCT),
        Rule::LawMode => {
            let modes = [LawMode::Vote, LawMode::Random, LawMode::Fixed(Law::ALL[0]), LawMode::Off];
            let i = modes.iter().position(|m| std::mem::discriminant(m) == std::mem::discriminant(&r.law_mode)).unwrap_or(0) as i32;
            r.law_mode = modes[(i + d).rem_euclid(modes.len() as i32) as usize];
        }
        Rule::FixedLaw => {
            if let LawMode::Fixed(l) = &mut r.law_mode {
                cycle(&Law::ALL, l, d);
            }
        }
        Rule::LawInterval => step_u8(&mut r.law_interval_rounds, d, 1, LAW_ROUNDS),
        Rule::LawDuration => step_u8(&mut r.law_duration_rounds, d, 1, LAW_ROUNDS),
        Rule::AllowLaw(k) => r.allowed_laws ^= 1 << k,
        Rule::MaxHp => step_u16(&mut r.max_hp_pct, d, 10, TUNING_PCT),
        Rule::Damage => step_u16(&mut r.damage_pct, d, 10, TUNING_PCT),
        Rule::Move => step_u16(&mut r.move_speed_pct, d, 10, TUNING_PCT),
        Rule::BulletSpeed => step_u16(&mut r.bullet_speed_pct, d, 10, TUNING_PCT),
        Rule::Gravity => step_u16(&mut r.gravity_pct, d, 10, TUNING_PCT),
        Rule::Reload => step_u16(&mut r.reload_pct, d, 10, TUNING_PCT),
        Rule::Cooldown => step_u16(&mut r.cooldown_pct, d, 10, TUNING_PCT),
        Rule::ZoneRadius => step_u16(&mut r.hill.zone_radius_dm, d, 5, (10, 200)),
        Rule::Capture => step_u16(&mut r.hill.capture_secs_to_win, d, 5, (5, 600)),
        Rule::ZoneMove => step_u16(&mut r.hill.zone_move_secs, d, 5, (0, 600)),
        Rule::Contested => r.hill.contested_rule ^= 1,
        Rule::Decay => r.hill.decay_when_empty = !r.hill.decay_when_empty,
        Rule::Fuse => step_u8(&mut r.potato.fuse_secs, d, 1, (3, 120)),
        Rule::FuseShrink => step_u8(&mut r.potato.fuse_shrink_on_pass_pct, d, 5, (0, 90)),
        Rule::Bombs => step_u8(&mut r.potato.bombs, d, 1, (0, 8)),
        Rule::CarrierSpeed => step_u16(&mut r.potato.carrier_speed_pct, d, 10, TUNING_PCT),
        Rule::CarrierDamage => step_u16(&mut r.potato.carrier_damage_taken_pct, d, 10, TUNING_PCT),
        Rule::Waves => step_u8(&mut r.survival.waves, d, 1, (1, 50)),
        Rule::FirstWave => step_u8(&mut r.survival.bots_first_wave, d, 1, (1, 15)),
        Rule::PerWave => step_u8(&mut r.survival.bots_per_wave, d, 1, (0, 15)),
        Rule::WaveHp => step_u16(&mut r.survival.wave_hp_scale_pct, d, 5, (50, 400)),
        Rule::WaveCards => step_u8(&mut r.survival.wave_card_every, d, 1, (0, 10)),
        Rule::BossEvery => step_u8(&mut r.survival.boss_every, d, 1, (0, 50)),
        Rule::Lives => step_u8(&mut r.survival.lives, d, 1, (0, 50)),
        Rule::Difficulty => step_u8(&mut r.survival.bot_difficulty, d, 1, (0, 3)),
        Rule::BossHp => step_u16(&mut r.last_stand.boss_hp_pct, d, 25, (50, 2000)),
        Rule::BossDamage => step_u16(&mut r.last_stand.boss_damage_pct, d, 10, (25, 1000)),
        Rule::BossCards => step_u8(&mut r.last_stand.boss_free_cards, d, 1, (0, 20)),
        Rule::BossRotation => step_u8(&mut r.last_stand.boss_rotation, d, 1, (0, 2)),
        Rule::BossWin => r.last_stand.boss_win ^= 1,
        Rule::ChallengerRespawn => step_u8(&mut r.last_stand.challengers_respawn_secs, d, 1, (0, 30)),
    }
    r.validate();
    *r != before
}

/// Copy one rule's value from `src` (reset to preset).
fn rule_copy(rule: Rule, r: &mut Ruleset, src: &Ruleset) {
    match rule {
        Rule::Rounds => r.rounds_to_win = src.rounds_to_win,
        Rule::WinsPerPoint => r.wins_per_point = src.wins_per_point,
        Rule::MapRotation => r.map_rotation = src.map_rotation,
        Rule::Overtime => r.overtime_rounds = src.overtime_rounds,
        Rule::RoundTime => r.round_time_secs = src.round_time_secs,
        Rule::Timeout => r.timeout_rule = src.timeout_rule,
        Rule::Ending => r.ending_ticks = src.ending_ticks,
        Rule::Teams => r.team_count = src.team_count,
        Rule::TeamAssign => r.team_assign = src.team_assign,
        Rule::SlotTeam(k) => r.slot_teams[k as usize] = src.slot_teams[k as usize],
        Rule::FfBullets => r.friendly_fire_bullets = src.friendly_fire_bullets,
        Rule::FfExplosions => r.friendly_fire_explosions = src.friendly_fire_explosions,
        Rule::Respawn => r.respawn_secs = src.respawn_secs,
        Rule::StartCards => r.starting_cards = src.starting_cards,
        Rule::StartAbility => r.starting_ability = src.starting_ability,
        Rule::Draft => r.draft_style = src.draft_style,
        Rule::Offers => r.offers = src.offers,
        Rule::PickTime => r.pick_time_secs = src.pick_time_secs,
        Rule::RarityBias => r.rarity_bias_pct = src.rarity_bias_pct,
        Rule::CardCap => r.card_cap = src.card_cap,
        Rule::UnderdogGap => r.underdog_gap = src.underdog_gap,
        Rule::UnderdogExtra => r.underdog_extra_offers = src.underdog_extra_offers,
        Rule::UnderdogHp => r.underdog_hp_pct = src.underdog_hp_pct,
        Rule::LeaderHp => r.leader_hp_pct = src.leader_hp_pct,
        Rule::LawMode | Rule::FixedLaw => r.law_mode = src.law_mode,
        Rule::LawInterval => r.law_interval_rounds = src.law_interval_rounds,
        Rule::LawDuration => r.law_duration_rounds = src.law_duration_rounds,
        Rule::AllowLaw(k) => r.allowed_laws = (r.allowed_laws & !(1 << k)) | (src.allowed_laws & (1 << k)),
        Rule::MaxHp => r.max_hp_pct = src.max_hp_pct,
        Rule::Damage => r.damage_pct = src.damage_pct,
        Rule::Move => r.move_speed_pct = src.move_speed_pct,
        Rule::BulletSpeed => r.bullet_speed_pct = src.bullet_speed_pct,
        Rule::Gravity => r.gravity_pct = src.gravity_pct,
        Rule::Reload => r.reload_pct = src.reload_pct,
        Rule::Cooldown => r.cooldown_pct = src.cooldown_pct,
        Rule::ZoneRadius => r.hill.zone_radius_dm = src.hill.zone_radius_dm,
        Rule::Capture => r.hill.capture_secs_to_win = src.hill.capture_secs_to_win,
        Rule::ZoneMove => r.hill.zone_move_secs = src.hill.zone_move_secs,
        Rule::Contested => r.hill.contested_rule = src.hill.contested_rule,
        Rule::Decay => r.hill.decay_when_empty = src.hill.decay_when_empty,
        Rule::Fuse => r.potato.fuse_secs = src.potato.fuse_secs,
        Rule::FuseShrink => r.potato.fuse_shrink_on_pass_pct = src.potato.fuse_shrink_on_pass_pct,
        Rule::Bombs => r.potato.bombs = src.potato.bombs,
        Rule::CarrierSpeed => r.potato.carrier_speed_pct = src.potato.carrier_speed_pct,
        Rule::CarrierDamage => r.potato.carrier_damage_taken_pct = src.potato.carrier_damage_taken_pct,
        Rule::Waves => r.survival.waves = src.survival.waves,
        Rule::FirstWave => r.survival.bots_first_wave = src.survival.bots_first_wave,
        Rule::PerWave => r.survival.bots_per_wave = src.survival.bots_per_wave,
        Rule::WaveHp => r.survival.wave_hp_scale_pct = src.survival.wave_hp_scale_pct,
        Rule::WaveCards => r.survival.wave_card_every = src.survival.wave_card_every,
        Rule::BossEvery => r.survival.boss_every = src.survival.boss_every,
        Rule::Lives => r.survival.lives = src.survival.lives,
        Rule::Difficulty => r.survival.bot_difficulty = src.survival.bot_difficulty,
        Rule::BossHp => r.last_stand.boss_hp_pct = src.last_stand.boss_hp_pct,
        Rule::BossDamage => r.last_stand.boss_damage_pct = src.last_stand.boss_damage_pct,
        Rule::BossCards => r.last_stand.boss_free_cards = src.last_stand.boss_free_cards,
        Rule::BossRotation => r.last_stand.boss_rotation = src.last_stand.boss_rotation,
        Rule::BossWin => r.last_stand.boss_win = src.last_stand.boss_win,
        Rule::ChallengerRespawn => r.last_stand.challengers_respawn_secs = src.last_stand.challengers_respawn_secs,
    }
    r.validate();
}

/// The mode's preset, keeping the match length the host already chose.
fn mode_preset(m: Mode, keep: &Ruleset) -> Ruleset {
    Ruleset { rounds_to_win: keep.rounds_to_win, ..Ruleset::preset(m) }.validated()
}

/// [`mode_preset`] for a selector entry (built-in, or a mod mode by key).
fn choice_preset((m, key): (Mode, u32), keep: &Ruleset) -> Ruleset {
    match mod_mode_entry(key) {
        Some(e) => Ruleset { rounds_to_win: keep.rounds_to_win, ..e.rules }.validated(),
        None => mode_preset(m, keep),
    }
}

/// A short, read-only description of a ruleset (lobby screens, rules menu).
pub fn rules_summary(r: &Ruleset) -> Vec<String> {
    let mut v = Vec::new();
    let mut l = format!("MODE: {}", mode_name(r));
    if r.teams() {
        let _ = write!(l, " ({} TEAMS, {})", r.team_count, rule_text(Rule::TeamAssign, r));
    }
    let _ = write!(l, "   FIRST TO {}", rule_text(Rule::Rounds, r));
    v.push(l);
    let mut l = match r.round_time_secs {
        0 => "ROUND TIMER OFF".to_string(),
        _ => format!("ROUND TIMER {}, THEN {}", rule_text(Rule::RoundTime, r), rule_text(Rule::Timeout, r)),
    };
    if r.teams() {
        let _ = write!(l, "   FRIENDLY FIRE: BULLETS {}, BLASTS {}", on_off(r.friendly_fire_bullets), on_off(r.friendly_fire_explosions));
    }
    if r.respawn_secs > 0 && rule_enabled(Rule::Respawn, r) {
        let _ = write!(l, "   RESPAWN {} S", r.respawn_secs);
    }
    v.push(l);
    let laws = match r.law_mode {
        LawMode::Vote => format!("VOTE EVERY {} RDS", r.law_interval_rounds),
        LawMode::Random => format!("RANDOM EVERY {} RDS", r.law_interval_rounds),
        LawMode::Fixed(law) => law.name().to_uppercase(),
        LawMode::Off => "OFF".into(),
    };
    v.push(format!("DRAFT: {}, {} OFFERS   LAWS: {laws}", r.draft_style.name().to_uppercase(), r.offers));
    let d = preset_of(r);
    let changed: Vec<String> = RulesPage::Tuning
        .rules_for(r)
        .into_iter()
        .chain([Rule::StartCards, Rule::StartAbility, Rule::CardCap, Rule::UnderdogGap])
        .filter(|&k| rule_text(k, r) != rule_text(k, &d))
        .map(|k| format!("{} {}", rule_label(k), rule_text(k, r)))
        .collect();
    if !changed.is_empty() {
        v.push(format!("CUSTOM: {}", changed.join(", ")));
    }
    v
}

impl RulesPage {
    fn rules_for(self, r: &Ruleset) -> Vec<Rule> {
        page_rules(self, r, 0)
    }
}

impl Front {
    /// Start both rulesets (local and host) from the command line's rules.
    pub fn with_rules(mut self, r: Ruleset) -> Self {
        self.local.ruleset = r;
        self.host_rules = r;
        self
    }

    /// The ruleset the rules screens are editing.
    pub fn rules(&self) -> &Ruleset {
        match self.rules_for {
            RulesFor::Local => &self.local.ruleset,
            RulesFor::Host => &self.host_rules,
        }
    }

    fn rules_mut(&mut self) -> &mut Ruleset {
        match self.rules_for {
            RulesFor::Local => &mut self.local.ruleset,
            RulesFor::Host => &mut self.host_rules,
        }
    }

    /// Players in the match the rules are for (per-player team rows).
    fn rules_players(&self) -> usize {
        match self.rules_for {
            RulesFor::Local => self.local.slots.iter().filter(|s| **s != SlotChoice::Off).count(),
            RulesFor::Host => self.host_players as usize,
        }
    }

    /// The map choice of the ruleset being edited.
    fn rules_map(&self) -> usize {
        match self.rules_for {
            RulesFor::Local => self.local.map,
            RulesFor::Host => self.host_map,
        }
    }

    /// One-line summary for the MATCH SETTINGS row: what differs from the mode defaults.
    fn settings_summary(&self, r: &Ruleset) -> String {
        let mut parts = Vec::new();
        match changed_rules(r) {
            0 => {}
            n => parts.push(format!("{n} CHANGED")),
        }
        if !self.card_filter.is_empty() {
            parts.push(if self.cards.is_empty() {
                self.card_filter.summary()
            } else {
                format!("{}/{} CARDS", self.enabled_cards(), self.cards.len())
            });
        }
        if parts.is_empty() { "DEFAULT".into() } else { parts.join(", ") }
    }

    fn rules_items(&self, s: Screen, ctx: &Ctx) -> Vec<Item> {
        let r = self.rules();
        let n = self.rules_players();
        let preset = preset_of(r);
        let page_link = |p: RulesPage, label: &str| {
            let rules = page_rules(p, r, n);
            let changed = rules.iter().filter(|&&k| differs(k, r, &preset)).count();
            link(Id::RulesPage(p), label, if changed == 0 { "DEFAULT".into() } else { format!("{changed} CHANGED") })
        };
        match s {
            Screen::Rules => {
                let mut v = vec![value(Id::Mode, "MODE", mode_name(r)), value(Id::Map, "MAP", map_label(self.rules_map(), ctx.maps))];
                for &(k, label) in QUICK_RULES {
                    v.push(Item { enabled: rule_enabled(k, r), ..value(Id::Rule(k), label, rule_text(k, r)) });
                    if k == Rule::LawMode && matches!(r.law_mode, LawMode::Fixed(_)) {
                        v.push(value(Id::Rule(Rule::FixedLaw), "   WHICH LAW", rule_text(Rule::FixedLaw, r)));
                    }
                }
                v.push(link(Id::Packs, "CARD PACKS", self.packs_summary()));
                if !page_rules(RulesPage::Mode, r, n).is_empty() {
                    v.push(page_link(RulesPage::Mode, &format!("{} SETTINGS", mode_name(r))));
                }
                let more = changed_rules(r) - changed_quick(r);
                v.push(link(Id::Advanced, "ADVANCED RULES", if more == 0 { "DEFAULT".into() } else { format!("{more} CHANGED") }));
                v.push(item(Id::ResetRules, "RESET TO MODE DEFAULTS"));
                v.push(item(Id::Back, "BACK"));
                v
            }
            Screen::Advanced => {
                let mut v: Vec<Item> = RulesPage::ALL
                    .iter()
                    .filter(|&&p| p != RulesPage::Mode || !page_rules(p, r, n).is_empty())
                    .map(|&p| page_link(p, p.title()))
                    .collect();
                v.push(item(Id::Presets, "SAVED PRESETS"));
                v.push(item(Id::ResetRules, "RESET ALL TO MODE DEFAULTS"));
                v.push(item(Id::Back, "BACK"));
                v
            }
            Screen::RulesPage(page) => {
                let preset = preset_of(r);
                let mut v: Vec<Item> = page_rules(page, r, self.rules_players())
                    .into_iter()
                    .map(|k| {
                        let (now, def) = (rule_text(k, r), rule_text(k, &preset));
                        let shown = if now == def { now } else { format!("{now} (PRESET {def})") };
                        Item { enabled: rule_enabled(k, r), ..value(Id::Rule(k), &rule_label(k), shown) }
                    })
                    .collect();
                v.push(item(Id::ResetPage, "RESET PAGE TO PRESET"));
                v.push(item(Id::Back, "BACK"));
                v
            }
            Screen::Presets => {
                let mut v = vec![
                    Item { text: true, ..value(Id::PresetName, "NAME", self.preset_name.clone()) },
                    item(Id::SavePreset, "SAVE CURRENT RULES AS NAME"),
                ];
                for (k, p) in self.presets.iter().take(MAX_PRESETS).enumerate() {
                    v.push(item(Id::LoadPreset(k as u8), &format!("LOAD {} ({})", p.name.to_uppercase(), mode_name(&p.rules))));
                }
                v.push(item(Id::Back, "BACK"));
                v
            }
            _ => Vec::new(),
        }
    }

    /// Activate a rules-screen row (Confirm on a non-value row).
    fn rules_activate(&mut self, id: Id) -> Option<Cmd> {
        match id {
            Id::Rules => {
                self.rules_for = RulesFor::Local;
                self.open(Screen::Rules);
            }
            Id::HostRules => {
                self.rules_for = RulesFor::Host;
                self.open(Screen::Rules);
            }
            Id::Advanced => self.open(Screen::Advanced),
            Id::RulesPage(p) => self.open(Screen::RulesPage(p)),
            Id::Presets => self.open(Screen::Presets),
            Id::ResetRules => {
                let keep = *self.rules();
                *self.rules_mut() = choice_preset((keep.mode, keep.mod_mode), &keep);
            }
            Id::ResetPage => {
                if let Some(Screen::RulesPage(page)) = self.screen() {
                    let preset = preset_of(self.rules());
                    let n = self.rules_players();
                    for k in page_rules(page, self.rules(), n) {
                        rule_copy(k, self.rules_mut(), &preset);
                    }
                }
            }
            Id::SavePreset => {
                let name = self.preset_name.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let rules = self.rules().validated();
                match self.presets.iter().position(|p| p.name == name) {
                    Some(k) => self.presets[k].rules = rules,
                    None if self.presets.len() < MAX_PRESETS => self.presets.push(NamedRules { name, rules }),
                    None => return None,
                }
                return Some(Cmd::SavePresets);
            }
            Id::LoadPreset(k) => {
                if let Some(p) = self.presets.get(k as usize) {
                    let r = p.rules.validated();
                    self.preset_name = p.name.clone();
                    *self.rules_mut() = r;
                    self.pop();
                }
            }
            _ => {}
        }
        None
    }

    /// Step a rules value row; returns whether anything changed.
    fn rules_adjust(&mut self, id: Id, d: i32) -> bool {
        match id {
            Id::Mode | Id::HostMode => {
                if id == Id::HostMode {
                    self.rules_for = RulesFor::Host;
                } else if self.screen() == Some(Screen::Local) {
                    self.rules_for = RulesFor::Local;
                }
                let choices = mode_choices();
                let keep = *self.rules();
                let mut c = (keep.mode, keep.mod_mode);
                if !choices.contains(&c) {
                    c = (keep.mode, 0);
                }
                cycle(&choices, &mut c, d);
                *self.rules_mut() = choice_preset(c, &keep);
                choices.len() > 1
            }
            Id::Rule(k) => rule_step(k, self.rules_mut(), d),
            _ => false,
        }
    }

    /// Backspace / pad X on a row: reset that rule to the preset, or delete a saved preset.
    fn rules_erase(&mut self, id: Id) -> Option<Cmd> {
        match id {
            Id::Rule(k) => {
                let preset = preset_of(self.rules());
                rule_copy(k, self.rules_mut(), &preset);
                self.sfx.push(SoundId::UiBack);
                None
            }
            Id::LoadPreset(k) if (k as usize) < self.presets.len() => {
                self.presets.remove(k as usize);
                self.sfx.push(SoundId::UiBack);
                Some(Cmd::SavePresets)
            }
            _ => None,
        }
    }

    fn rules_info(&self, s: Screen) -> Vec<String> {
        let r = self.rules();
        let whose = match self.rules_for {
            RulesFor::Local => "LOCAL MATCH",
            RulesFor::Host => "MATCHES YOU HOST (CLIENTS SEE THEM READ-ONLY)",
        };
        match s {
            Screen::Rules => vec![format!("{}: {}", mode_name(r), mode_blurb(r)), format!("FOR {whose}")],
            Screen::Advanced => {
                let mut v = vec![format!("EVERY RULE FOR {whose}")];
                v.extend(rules_summary(r));
                v
            }
            Screen::RulesPage(_) => {
                vec![format!("{} RULES FOR {whose}", mode_name(r)), "BACKSPACE / PAD X: RESET ROW TO PRESET".into()]
            }
            Screen::Presets => vec![
                format!("{} SAVED PRESET(S) (UP TO {MAX_PRESETS})", self.presets.len()),
                "CONFIRM LOADS, BACKSPACE / PAD X DELETES".into(),
            ],
            _ => Vec::new(),
        }
    }
}

/// Keep `cur` inside the `visible` rows starting at the returned index.
fn scroll_for(cur: usize, scroll: usize, visible: usize, n: usize) -> usize {
    if visible == 0 || n <= visible {
        return 0;
    }
    // One row of context above/below the cursor where possible.
    let lo = cur.saturating_sub(1);
    let hi = (cur + 2).min(n);
    let s = if lo < scroll {
        lo
    } else if hi > scroll + visible {
        hi - visible
    } else {
        scroll
    };
    s.min(n - visible)
}

// ---------------------------------------------------------------- card pool screen

impl Front {
    /// The cards the card-pool screen lists (call after loading or reloading mods).
    /// `mods` is every loaded mod as (id, display name): a card whose id starts with
    /// `"modid:"` belongs to that mod's pack, every other card to the base game.
    pub fn set_card_catalog(&mut self, pool: &CardPool, mods: &[(String, String)]) {
        self.packs = vec![PackRow { id: String::new(), name: "Base game".into() }];
        let mut pack_of = |id: &str| -> u8 {
            let prefix = id.split_once(':').map_or("", |p| p.0);
            let Some((mid, name)) = mods.iter().find(|(m, _)| m == prefix) else { return 0 };
            match self.packs.iter().position(|p| p.id == *mid) {
                Some(k) => k as u8,
                None if self.packs.len() < u8::MAX as usize => {
                    self.packs.push(PackRow { id: mid.clone(), name: name.clone() });
                    (self.packs.len() - 1) as u8
                }
                None => 0,
            }
        };
        let mut rows: Vec<CardRow> = pool
            .cards
            .iter()
            .map(|c| CardRow {
                id: c.id.clone(),
                name: c.name.clone(),
                rarity: c.rarity,
                group: CardGroup::of(c),
                tier: c.tier(),
                pack: pack_of(&c.id),
            })
            .collect();
        // By group, then class tier (entry first), then name.
        rows.sort_by(|a, b| (a.group, a.tier, &a.name, &a.id).cmp(&(b.group, b.tier, &b.name, &b.id)));
        self.cards = rows;
    }

    /// Cards the current filter leaves in the draft (of the catalog).
    pub fn enabled_cards(&self) -> usize {
        self.cards.iter().filter(|c| self.card_enabled(c)).count()
    }

    fn card_enabled(&self, c: &CardRow) -> bool {
        self.card_filter.group_enabled(c.group) && !self.card_filter.card_listed(&c.id)
    }

    /// Give-cards rows: search, clear, then every card matching the search.
    fn give_items(&self, ctx: &Ctx) -> Vec<Item> {
        let q = self.card_search.trim().to_lowercase();
        let mut v = vec![
            Item { text: true, ..value(Id::CardSearch, "SEARCH", self.card_search.clone()) },
            Item { enabled: !ctx.held_cards.is_empty(), ..item(Id::ClearCards, "TAKE BACK ALL MY CARDS") },
        ];
        for (i, c) in self.cards.iter().enumerate() {
            if !q.is_empty() && !c.name.to_lowercase().contains(&q) && !c.id.contains(&q) {
                continue;
            }
            let held = ctx.held_cards.iter().filter(|h| **h == c.id).count();
            let class = match c.group {
                CardGroup::Universal => String::new(),
                CardGroup::Class(cl) => format!(" {}", cl.label().to_uppercase()),
            };
            let label = format!("{}  [{}{class}]", c.name.to_uppercase(), rarity_name(c.rarity));
            v.push(value(Id::Give(i as u16), &label, if held > 0 { format!("HELD x{held}") } else { "+".into() }));
        }
        v.push(item(Id::Back, "BACK"));
        v
    }

    fn card_pool_items(&self) -> Vec<Item> {
        let on = |b: bool| if b { "ON".to_string() } else { "OFF".to_string() };
        let mut v = vec![item(Id::CardsAll, "ENABLE ALL"), item(Id::CardsReset, "RESET (UNDO CHANGES)")];
        for (k, g) in CardGroup::all().enumerate() {
            let n = self.cards.iter().filter(|c| c.group == g).count();
            if n == 0 && g != CardGroup::Universal {
                continue;
            }
            let g_on = self.card_filter.group_enabled(g);
            let title = match g {
                CardGroup::Universal => format!("== UNIVERSAL ({n}) =="),
                CardGroup::Class(cl) => format!("== CLASS: {} ({n}) ==", cl.label().to_uppercase()),
            };
            v.push(value(Id::Group(k as u8), &title, on(g_on)));
            for (i, c) in self.cards.iter().enumerate().filter(|(_, c)| c.group == g) {
                let tier = match (g, c.tier) {
                    (CardGroup::Universal, _) => String::new(),
                    (_, 0) => " ENTRY".into(),
                    (_, t) => format!(" T{t}"),
                };
                let label = format!("   {}  [{}{tier}]", c.name.to_uppercase(), rarity_name(c.rarity));
                let shown = if g_on { on(!self.card_filter.card_listed(&c.id)) } else { "GROUP OFF".to_string() };
                v.push(Item { enabled: g_on, ..value(Id::Card(i as u16), &label, shown) });
            }
        }
        v.push(item(Id::Back, "BACK"));
        v
    }

    /// (cards in the draft, cards) of one pack.
    fn pack_count(&self, k: usize) -> (usize, usize) {
        let mut n = (0, 0);
        for c in self.cards.iter().filter(|c| c.pack as usize == k) {
            n.1 += 1;
            n.0 += self.card_enabled(c) as usize;
        }
        n
    }

    /// Summary for the CARD PACKS row.
    fn packs_summary(&self) -> String {
        if self.card_filter.is_empty() {
            return format!("ALL ON ({} CARDS)", self.cards.len());
        }
        let on = (0..self.packs.len()).filter(|&k| self.pack_count(k).0 > 0).count();
        format!("{on}/{} PACKS, {}/{} CARDS", self.packs.len(), self.enabled_cards(), self.cards.len())
    }

    fn pack_items(&self) -> Vec<Item> {
        let mut v = Vec::new();
        for (k, p) in self.packs.iter().enumerate() {
            let (on, all) = self.pack_count(k);
            let state = match on {
                0 => "OFF".to_string(),
                n if n == all => "ON".into(),
                n => format!("{n}/{all} ON"),
            };
            v.push(value(Id::Pack(k as u8), &format!("{} ({all})", p.name.to_uppercase()), state));
        }
        v.push(link(Id::PickCards, "CLASSES AND SINGLE CARDS", self.card_filter.summary()));
        v.push(item(Id::CardsAll, "ENABLE ALL"));
        v.push(item(Id::CardsReset, "RESET (UNDO CHANGES)"));
        v.push(item(Id::Back, "BACK"));
        v
    }

    fn pack_info(&self) -> Vec<String> {
        let mut v = vec![
            format!("{} OF {} CARDS IN THE DRAFT", self.enabled_cards(), self.cards.len()),
            "MODS ADD CARD PACKS; TURN A WHOLE PACK ON OR OFF HERE".into(),
        ];
        if self.enabled_cards() == 0 && !self.cards.is_empty() {
            v.push("! NO CARDS LEFT: CARD DRAFTS WILL BE SKIPPED".into());
        }
        v
    }

    fn sandbox_items(&self, ctx: &Ctx) -> Vec<Item> {
        let Some(sb) = ctx.sandbox else { return vec![item(Id::Resume, "RESUME")] };
        let on = |b: bool| if b { "ON".to_string() } else { "OFF".to_string() };
        let who = if sb.target == sb.me {
            format!("YOU (P{})", sb.target + 1)
        } else {
            format!("P{} ({})", sb.target + 1, if sb.opponent_bot { "BOT" } else { "DUMMY" })
        };
        let mut v = vec![
            item(Id::Resume, "RESUME"),
            Item { enabled: sb.players > 1, ..value(Id::SbTarget, "GIVE CARDS TO", who) },
            value(Id::SbOpponent, "OPPONENT", if sb.opponent_bot { "FIGHTS BACK".into() } else { "TARGET DUMMY".into() }),
            value(Id::SbInvincible, "INVINCIBLE", on(sb.invincible)),
            value(Id::SbDrafts, "ROUND-END DRAFTS", on(sb.drafts)),
            item(Id::SbReset, "RESET ROUND (HEAL AND RESPAWN)"),
            Item { enabled: !sb.held.is_empty(), ..item(Id::SbClear, &format!("CLEAR CARDS ({})", sb.held.len())) },
            Item { text: true, ..value(Id::SbSearch, "SEARCH", self.sandbox_search.clone()) },
        ];
        let mut group = None;
        for (i, c) in self.cards.iter().enumerate().filter(|(_, c)| self.sandbox_match(c)) {
            if group != Some(c.group) {
                group = Some(c.group);
                let title = match c.group {
                    CardGroup::Universal => "== UNIVERSAL ==".to_string(),
                    CardGroup::Class(cl) => format!("== CLASS: {} ==", cl.label().to_uppercase()),
                };
                v.push(Item { enabled: false, ..item(Id::SbSearch, &title) });
            }
            let tier = match (c.group, c.tier) {
                (CardGroup::Universal, _) => String::new(),
                (_, 0) => " ENTRY".into(),
                (_, t) => format!(" T{t}"),
            };
            let label = format!("   {}  [{}{tier}]", c.name.to_uppercase(), rarity_name(c.rarity));
            let n = sb.held.iter().filter(|h| **h == c.id).count();
            v.push(value(Id::SbCard(i as u16), &label, format!("x{n}")));
        }
        if group.is_none() {
            v.push(Item { enabled: false, ..item(Id::SbSearch, "NO CARD MATCHES THE SEARCH") });
        }
        v.push(item(Id::ToMenu, "QUIT TO MENU"));
        v
    }

    /// The card matches the sandbox search (name, id or class; empty = everything).
    fn sandbox_match(&self, c: &CardRow) -> bool {
        let q = self.sandbox_search.trim();
        if q.is_empty() {
            return true;
        }
        let class = match c.group {
            CardGroup::Universal => "universal".to_string(),
            CardGroup::Class(cl) => cl.label().to_lowercase(),
        };
        c.name.to_lowercase().contains(q) || c.id.to_lowercase().contains(q) || class.contains(q)
    }

    fn sandbox_info(&self, ctx: &Ctx) -> Vec<String> {
        let Some(sb) = ctx.sandbox else { return vec!["! NOT A SANDBOX MATCH".into()] };
        let name = |id: &String| self.cards.iter().find(|c| c.id == *id).map_or_else(|| id.to_uppercase(), |c| c.name.to_uppercase());
        let mut held = format!("P{} HOLDS {} CARD(S)", sb.target + 1, sb.held.len());
        if !sb.held.is_empty() {
            let last: Vec<String> = sb.held.iter().rev().take(4).map(name).collect();
            let _ = write!(held, ": {}{}", last.join(", "), if sb.held.len() > 4 { ", ..." } else { "" });
        }
        let mut v = vec![held, "IN THE MATCH, C (SELECT ON A PAD) OPENS THIS MENU. NO ACHIEVEMENTS IN THE SANDBOX.".into()];
        if !self.sandbox_search.trim().is_empty() {
            let k = self.cards.iter().filter(|c| self.sandbox_match(c)).count();
            v.push(format!("{k} CARD(S) MATCH \"{}\"", self.sandbox_search.trim().to_uppercase()));
        }
        v
    }

    /// A sandbox row was stepped (d > 0: right / confirm, d < 0: left / backspace).
    fn sandbox_step(&self, id: Id, d: i32) -> Option<Cmd> {
        let c = match id {
            Id::SbCard(i) => {
                let card = self.cards.get(i as usize)?.id.clone();
                if d > 0 { SandboxCmd::Give(card) } else { SandboxCmd::Take(card) }
            }
            Id::SbTarget => SandboxCmd::Target(d),
            Id::SbOpponent => SandboxCmd::Opponent,
            Id::SbInvincible => SandboxCmd::Invincible,
            Id::SbDrafts => SandboxCmd::Drafts,
            Id::SbReset => SandboxCmd::ResetRound,
            Id::SbClear => SandboxCmd::Clear,
            _ => return None,
        };
        Some(Cmd::Sandbox(c))
    }

    fn card_pool_info(&self) -> Vec<String> {
        let n = self.enabled_cards();
        let mut v = vec![
            format!("{n} OF {} CARDS IN THE DRAFT", self.cards.len()),
            "FOR LOCAL MATCHES AND GAMES YOU HOST (SENT TO EVERYONE WHO JOINS)".into(),
        ];
        if n == 0 && !self.cards.is_empty() {
            v.push("! NO CARDS LEFT: CARD DRAFTS WILL BE SKIPPED".into());
        }
        v
    }

    /// Flip a group or card; returns whether anything changed.
    fn toggle_pool(&mut self, id: Id) -> bool {
        match id {
            Id::Group(k) => match CardGroup::all().nth(k as usize) {
                Some(g) => {
                    let on = self.card_filter.group_enabled(g);
                    self.card_filter.set_group(g, !on);
                    true
                }
                None => false,
            },
            Id::Pack(k) => {
                // Partly or fully on: switch every card of it off; off: back on.
                let k = k as usize;
                let turn_on = self.pack_count(k).0 == 0;
                let ids: Vec<String> = self.cards.iter().filter(|c| c.pack as usize == k).map(|c| c.id.clone()).collect();
                if !turn_on && self.card_filter.disabled_cards.len() + ids.len() > ss_sim::card_filter::MAX_FILTER_CARDS {
                    return false; // the per-card list is full (one lobby datagram)
                }
                for id in &ids {
                    self.card_filter.set_card(id, turn_on);
                }
                !ids.is_empty()
            }
            Id::Card(i) => match self.cards.get(i as usize) {
                Some(c) if self.card_filter.group_enabled(c.group) => {
                    let id = c.id.clone();
                    let on = !self.card_filter.card_listed(&id);
                    self.card_filter.set_card(&id, !on);
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }
}

fn rarity_name(r: Rarity) -> &'static str {
    match r {
        Rarity::Common => "COMMON",
        Rarity::Uncommon => "UNCOMMON",
        Rarity::Rare => "RARE",
    }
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
            themes: &["shapes", "slate-pink", "ice", "sand"],
            gamepad_note: None,
            held_cards: &[],
            steam_lobby: false,
            sandbox: None,
            touch: false,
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
        // Unused slots are hidden: after player 2 come mode, map, first to, settings, start.
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.map, 1);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.map, 2, "past the last map: RANDOM");
        assert_eq!(row_value(&f, &set, &c, "MAP"), "RANDOM (2)");
        for _ in 0..4 {
            press(&mut f, &mut set, &c, k, Action::Down); // first to, bot skill, match settings, start
        }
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
        // Only the slots in use are listed (unused ones are hidden, not shown as OFF).
        assert_eq!(f.items(Screen::Local, &set, &c).iter().filter(|i| matches!(i.id, Id::Slot(_))).count(), 3);
        // Back up to 16: the last row before MODE is player 16, a bot that can't become
        // a human (keyboard and pads are taken) or OFF (PLAYERS removes bots).
        for _ in 0..20 {
            press(&mut f, &mut set, &c, k, Action::Right);
        }
        go_to(&mut f, &mut set, &c, "PLAYER 16");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.slots[MAX_PLAYERS - 1], SlotChoice::Bot, "keyboard and pads are taken");
    }

    #[test]
    fn bot_skill_cycles_and_saves() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Main);
        let k = Source::Keyboard;
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Confirm);
        go_to(&mut f, &mut set, &c, "BOT SKILL");
        assert_eq!(set.bot_skill, 1, "normal by default");
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Right), vec![Cmd::Save]);
        assert_eq!(set.bot_skill, 2);
        press(&mut f, &mut set, &c, k, Action::Right);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(set.bot_skill, 0, "wraps from expert to easy");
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
        // PLAYERS, HOST MODE, HOST MATCH SETTINGS, PORT, HOST, ADDRESS
        for _ in 0..5 {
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

    /// Move the cursor to the row with this label (Down presses, like a player would).
    fn go_to(f: &mut Front, set: &mut Settings, c: &Ctx, label: &str) {
        for _ in 0..MAX_ROWS {
            let (screen, cur) = *f.stack.last().unwrap();
            if f.items(screen, set, c)[cur].label == label {
                return;
            }
            press(f, set, c, Source::Keyboard, Action::Down);
        }
        panic!("no enabled row {label:?} on {:?}", f.screen());
    }

    fn row_value(f: &Front, set: &Settings, c: &Ctx, label: &str) -> String {
        let (screen, _) = *f.stack.last().unwrap();
        let items = f.items(screen, set, c);
        let it = items.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("no row {label}"));
        it.value.clone().unwrap_or_default()
    }

    #[test]
    fn local_mode_selector_and_rules_pages() {
        let maps = ["Foundry".to_string()];
        let c = ctx(&[], &maps);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Local);
        let k = Source::Keyboard;
        go_to(&mut f, &mut set, &c, "FIRST TO");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.ruleset.rounds_to_win, 7);
        // Mode: Classic -> Teams applies the Teams preset but keeps the match length.
        go_to(&mut f, &mut set, &c, "MODE");
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Right), vec![Cmd::Apply]);
        assert_eq!(f.local.ruleset.mode, Mode::Teams);
        assert_eq!(f.local.ruleset.team_count, 2);
        assert_eq!(f.local.ruleset.rounds_to_win, 7);
        // Match settings -> advanced rules -> Players & Teams page.
        go_to(&mut f, &mut set, &c, "MATCH SETTINGS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::Rules));
        assert_eq!(f.rules_for, RulesFor::Local);
        go_to(&mut f, &mut set, &c, "ADVANCED RULES");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::Advanced));
        go_to(&mut f, &mut set, &c, "PLAYERS & TEAMS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::RulesPage(RulesPage::Teams)));
        // Steppers clamp at the range ends.
        go_to(&mut f, &mut set, &c, "TEAMS");
        for _ in 0..12 {
            press(&mut f, &mut set, &c, k, Action::Right);
        }
        assert_eq!(f.local.ruleset.team_count, ss_sim::ruleset::MAX_TEAMS as u8);
        assert_eq!(row_value(&f, &set, &c, "TEAMS"), "8 (PRESET 2)", "the preset default is shown");
        for _ in 0..12 {
            press(&mut f, &mut set, &c, k, Action::Left);
        }
        assert_eq!(f.local.ruleset.team_count, 2);
        // Toggle, then reset that row with Backspace.
        go_to(&mut f, &mut set, &c, "FRIENDLY FIRE: BULLETS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert!(f.local.ruleset.friendly_fire_bullets);
        press(&mut f, &mut set, &c, k, Action::Backspace);
        assert!(!f.local.ruleset.friendly_fire_bullets, "row reset to preset");
        // Host-chosen teams add one row per player.
        go_to(&mut f, &mut set, &c, "TEAM ASSIGNMENT");
        press(&mut f, &mut set, &c, k, Action::Left);
        assert_eq!(f.local.ruleset.team_assign, TeamAssign::Host);
        go_to(&mut f, &mut set, &c, "PLAYER 2 TEAM");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.ruleset.team_of_slot(1, 2), 0);
        // Reset the whole page.
        go_to(&mut f, &mut set, &c, "RESET PAGE TO PRESET");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.local.ruleset, mode_preset(Mode::Teams, &f.local.ruleset));
        // Back out to the page list and on to the Match page: timer + sudden death.
        press(&mut f, &mut set, &c, k, Action::Back);
        assert_eq!(f.screen(), Some(Screen::Advanced));
        go_to(&mut f, &mut set, &c, "MATCH");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        let disabled = |f: &Front, set: &Settings, label: &str| {
            let items = f.items(f.screen().unwrap(), set, &c);
            !items.iter().find(|i| i.label == label).unwrap().enabled
        };
        assert!(disabled(&f, &set, "WHEN TIME RUNS OUT"), "no timer: timeout rule greyed out");
        go_to(&mut f, &mut set, &c, "ROUND TIMER");
        press(&mut f, &mut set, &c, k, Action::Right);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.ruleset.round_time_secs, 45);
        assert!(!disabled(&f, &set, "WHEN TIME RUNS OUT"));
        go_to(&mut f, &mut set, &c, "WHEN TIME RUNS OUT");
        press(&mut f, &mut set, &c, k, Action::Left);
        assert_eq!(f.local.ruleset.timeout_rule, TimeoutRule::ForceRing);
        // Reset everything to the mode preset from the rules list.
        press(&mut f, &mut set, &c, k, Action::Back);
        go_to(&mut f, &mut set, &c, "RESET ALL TO MODE DEFAULTS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.local.ruleset.round_time_secs, 0);
        assert_eq!(f.local.ruleset.mode, Mode::Teams);
        // Every rules value an edit produces is valid.
        assert_eq!(f.local.ruleset.validated(), f.local.ruleset);
    }

    #[test]
    fn every_rule_row_steps_within_validated_ranges() {
        for start in Mode::ALL.iter().map(|&m| Ruleset::preset(m)) {
            for page in RulesPage::ALL {
                for rule in page_rules(page, &Ruleset { team_assign: TeamAssign::Host, ..start }, 4) {
                    let mut r = start;
                    for d in [1, 1, 1, -1, -1, -1, -1, -1, 50, -50] {
                        rule_step(rule, &mut r, d);
                        assert_eq!(r.validated(), r, "{rule:?} step {d}");
                        let _ = rule_text(rule, &r);
                    }
                    rule_copy(rule, &mut r, &start);
                    assert_eq!(rule_text(rule, &r), rule_text(rule, &start), "{rule:?} reset");
                }
            }
        }
    }

    #[test]
    fn mode_pages_and_mod_modes_in_the_selector() {
        // Each built-in mode with a component has its own settings page; Classic / Teams don't.
        for &m in Mode::ALL {
            let rows = page_rules(RulesPage::Mode, &Ruleset::preset(m), 4);
            assert_eq!(rows.is_empty(), matches!(m, Mode::Classic | Mode::Teams), "{m:?}");
        }
        // Hill / Potato step through free-for-all and 2..8 teams; Survival / Last Stand keep 2.
        let mut r = Ruleset::preset(Mode::Hill);
        rule_step(Rule::Teams, &mut r, 1);
        assert_eq!(r.team_count, 2);
        rule_step(Rule::Teams, &mut r, -1);
        assert_eq!(r.team_count, 0);
        assert!(!rule_enabled(Rule::Teams, &Ruleset::preset(Mode::Survival)));
        assert!(rule_enabled(Rule::Respawn, &Ruleset::preset(Mode::Hill)), "Hill respawns without teams");
        // A registered mod mode is offered after the built-ins, with its own preset and name.
        let key = ss_sim::ruleset::mod_mode_key("test_mod:test_mode");
        let rules = Ruleset { mod_mode: key, round_time_secs: 77, ..Ruleset::preset(Mode::Hill) };
        set_mod_modes(vec![ModeEntry { key, name: "Test Mode".into(), blurb: "x".into(), rules }]);
        let choices = mode_choices();
        assert_eq!(choices.last(), Some(&(Mode::Hill, key)));
        let picked = choice_preset((Mode::Hill, key), &Ruleset { rounds_to_win: 9, ..Ruleset::default() });
        assert_eq!((picked.mod_mode, picked.round_time_secs, picked.rounds_to_win), (key, 77, 9));
        assert_eq!(mode_name(&picked), "TEST MODE");
        assert_eq!(preset_of(&picked).round_time_secs, 77, "resets go back to the mod's rules");
        assert!(rules_summary(&picked)[0].contains("TEST MODE"));
        // Unknown mod mode: named as missing, resets fall back to the base preset.
        let missing = Ruleset { mod_mode: 0x12, ..Ruleset::preset(Mode::Potato) };
        assert!(mode_name(&missing).contains("MISSING"));
        assert_eq!(preset_of(&missing), Ruleset::preset(Mode::Potato));
        set_mod_modes(Vec::new());
    }

    #[test]
    fn host_rules_are_separate_and_presets_save_load_delete() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Online);
        let k = Source::Keyboard;
        go_to(&mut f, &mut set, &c, "HOST MODE");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.host_rules.mode, Mode::Teams);
        assert_eq!(f.local.ruleset.mode, Mode::Classic, "local rules untouched");
        go_to(&mut f, &mut set, &c, "HOST MATCH SETTINGS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.rules_for, RulesFor::Host);
        go_to(&mut f, &mut set, &c, "ADVANCED RULES");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        go_to(&mut f, &mut set, &c, "TUNING");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        go_to(&mut f, &mut set, &c, "DAMAGE");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.host_rules.damage_pct, 110);
        assert!(!fair_rules(&f.host_rules), "tuned rules don't count for achievements");
        press(&mut f, &mut set, &c, k, Action::Back);
        go_to(&mut f, &mut set, &c, "SAVED PRESETS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::Presets));
        f.update(&[], "", None, &mut set, &c, 0.016); // next frame
        assert!(f.text_focus, "the name field is first");
        f.update(&[], "Big Hits", None, &mut set, &c, 0.016);
        go_to(&mut f, &mut set, &c, "SAVE CURRENT RULES AS NAME");
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Confirm), vec![Cmd::SavePresets]);
        assert_eq!(f.presets.len(), 1);
        assert_eq!(f.presets[0].name, "big hits");
        // Change the rules, then load the preset back.
        f.host_rules = Ruleset::default();
        go_to(&mut f, &mut set, &c, "LOAD BIG HITS (TEAMS)");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.host_rules.damage_pct, 110);
        assert_eq!(f.screen(), Some(Screen::Advanced), "loading returns to the rules list");
        // Delete it.
        go_to(&mut f, &mut set, &c, "SAVED PRESETS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        go_to(&mut f, &mut set, &c, "LOAD BIG HITS (TEAMS)");
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Backspace), vec![Cmd::SavePresets]);
        assert!(f.presets.is_empty());
    }

    #[test]
    fn rules_summary_describes_the_host_rules() {
        let r = Ruleset { round_time_secs: 90, damage_pct: 150, ..Ruleset::preset(Mode::Teams) };
        let s = rules_summary(&r).join(" | ");
        assert!(s.contains("MODE: TEAMS (2 TEAMS, ALTERNATE)"), "{s}");
        assert!(s.contains("ROUND TIMER 90 S, THEN MOST HP WINS"), "{s}");
        assert!(s.contains("DAMAGE 150%"), "{s}");
        assert!(rules_summary(&Ruleset::default()).iter().all(|l| !l.starts_with("CUSTOM")));
    }

    #[test]
    fn card_pool_screen_toggles_groups_and_cards() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        let pool = CardPool::builtin();
        f.set_card_catalog(&pool, &[]);
        let total = pool.len();
        f.reset_to(Screen::Local);
        let k = Source::Keyboard;
        f.activate(Id::CardPool, k, &mut set);
        assert_eq!(f.screen(), Some(Screen::CardPool));
        assert_eq!(f.enabled_cards(), total);
        // Rows: ENABLE ALL, RESET, then "== UNIVERSAL ==".
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert!(!f.card_filter.group_enabled(CardGroup::Universal));
        let offense = pool.cards.iter().filter(|c| c.class.is_none()).count();
        assert_eq!(f.enabled_cards(), total - offense);
        // Universal card rows are greyed out: Down skips to the first class header, then its entry card.
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Down);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.card_filter.disabled_cards.len(), 1);
        let off = &f.card_filter.disabled_cards[0];
        let first = &pool.cards[pool.index_of(off).unwrap() as usize];
        assert!(first.class == Some(ss_sim::cards::CardClass::Gunslinger) && first.class_entry, "{off}");
        assert_eq!(f.enabled_cards(), total - offense - 1);
        // Long list: the view scrolled to keep the cursor visible.
        for _ in 0..40 {
            press(&mut f, &mut set, &c, k, Action::Down);
        }
        // Reset undoes everything changed since the screen opened; enable-all clears.
        let mut f2 = Front::new(&set);
        f2.set_card_catalog(&pool, &[]);
        f2.card_filter = f.card_filter.clone();
        f2.reset_to(Screen::Local);
        f2.activate(Id::CardPool, k, &mut set);
        f2.card_filter.set_group(CardGroup::Class(ss_sim::cards::CardClass::Pyromancer), false);
        f2.activate(Id::CardsReset, k, &mut set);
        assert_eq!(f2.card_filter, f.card_filter);
        f2.activate(Id::CardsAll, k, &mut set);
        assert!(f2.card_filter.is_empty());
        // The setup row shows the count.
        press(&mut f, &mut set, &c, k, Action::Back);
        assert_eq!(f.screen(), Some(Screen::Local));
        assert_eq!(f.settings_summary(&f.local.ruleset.clone()), format!("{}/{total} CARDS", total - offense - 1));
    }

    #[test]
    fn match_settings_page_is_short_and_counts_changes() {
        let maps = ["Foundry".to_string(), "Twin Towers".to_string()];
        let c = ctx(&[], &maps);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.reset_to(Screen::Local);
        let k = Source::Keyboard;
        assert_eq!(row_value(&f, &set, &c, "MATCH SETTINGS"), "DEFAULT");
        go_to(&mut f, &mut set, &c, "MATCH SETTINGS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::Rules));
        let labels: Vec<String> = f.items(Screen::Rules, &set, &c).into_iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            [
                "MODE",
                "MAP",
                "FIRST TO",
                "FIGHTS PER ROUND POINT",
                "NEW MAP EVERY FIGHT",
                "ROUND TIMER",
                "PLAYER HP",
                "DAMAGE",
                "CARDS OFFERED",
                "WHO PICKS CARDS",
                "ARENA LAWS",
                "CARD PACKS",
                "ADVANCED RULES",
                "RESET TO MODE DEFAULTS",
                "BACK"
            ]
        );
        // Common rules change right here; the setup row counts them.
        go_to(&mut f, &mut set, &c, "PLAYER HP");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.ruleset.max_hp_pct, 110);
        go_to(&mut f, &mut set, &c, "ARENA LAWS");
        press(&mut f, &mut set, &c, k, Action::Right);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert!(matches!(f.local.ruleset.law_mode, LawMode::Fixed(_)));
        // A fixed law adds its own row under ARENA LAWS; it counts once with LAWS.
        go_to(&mut f, &mut set, &c, "   WHICH LAW");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(changed_rules(&f.local.ruleset), 2);
        assert_eq!(row_value(&f, &set, &c, "ADVANCED RULES"), "DEFAULT", "both are on this page");
        // Backspace resets one row, like on the advanced pages.
        go_to(&mut f, &mut set, &c, "PLAYER HP");
        press(&mut f, &mut set, &c, k, Action::Backspace);
        assert_eq!(f.local.ruleset.max_hp_pct, 100);
        // A rule from an advanced page shows on the ADVANCED RULES row.
        f.local.ruleset.gravity_pct = 150;
        assert_eq!(row_value(&f, &set, &c, "ADVANCED RULES"), "1 CHANGED");
        // Modes with their own settings get a row for them.
        go_to(&mut f, &mut set, &c, "MODE");
        press(&mut f, &mut set, &c, k, Action::Right);
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(f.local.ruleset.mode, Mode::Hill);
        go_to(&mut f, &mut set, &c, "KING OF THE HILL SETTINGS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::RulesPage(RulesPage::Mode)));
        press(&mut f, &mut set, &c, k, Action::Back);
        // MAP here is the local map for local rules, the host's map for host rules.
        go_to(&mut f, &mut set, &c, "MAP");
        press(&mut f, &mut set, &c, k, Action::Left);
        assert_eq!((f.local.map, f.host_map), (2, 0), "wraps to RANDOM");
        press(&mut f, &mut set, &c, k, Action::Back);
        press(&mut f, &mut set, &c, k, Action::Back);
        f.reset_to(Screen::Online);
        go_to(&mut f, &mut set, &c, "HOST MATCH SETTINGS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        go_to(&mut f, &mut set, &c, "MAP");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!((f.local.map, f.host_map), (2, 1));
        assert_eq!(f.local.ruleset.mode, Mode::Hill, "host rules are separate");
    }

    #[test]
    fn random_map_resolves_to_a_real_map() {
        let maps = ["Foundry".to_string(), "Twin Towers".to_string()];
        assert_eq!(resolve_map(1, &maps, 0).as_deref(), Some("Twin Towers"));
        assert_eq!(resolve_map(2, &maps, 5).as_deref(), Some("Twin Towers"));
        assert_eq!(resolve_map(2, &maps, 4).as_deref(), Some("Foundry"));
        assert_eq!(resolve_map(0, &[], 4), None);
        assert_eq!(map_label(2, &maps), "RANDOM (2)");
        assert_eq!(map_label(0, &[]), "FOUNDRY");
    }

    #[test]
    fn card_packs_switch_a_whole_mod_on_and_off() {
        let c = ctx(&[], &[]);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        let mut pool = CardPool::builtin();
        let base = pool.len();
        let extra = ss_sim::cards::parse_cards(
            r#"(cards: [(id: "pack_a:one", name: "One"), (id: "pack_a:two", name: "Two"), (id: "pack_b:three", name: "Three")])"#,
        )
        .unwrap();
        pool.cards.extend(extra);
        f.set_card_catalog(&pool, &[("pack_a".into(), "Pack A".into()), ("pack_b".into(), "Pack B".into())]);
        f.reset_to(Screen::Packs);
        let k = Source::Keyboard;
        assert_eq!(row_value(&f, &set, &c, &format!("BASE GAME ({base})")), "ON");
        go_to(&mut f, &mut set, &c, "PACK A (2)");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert!(f.card_filter.card_listed("pack_a:one") && f.card_filter.card_listed("pack_a:two"));
        assert_eq!(f.enabled_cards(), base + 1);
        assert_eq!(f.packs_summary(), format!("2/3 PACKS, {}/{} CARDS", base + 1, base + 3));
        // One card back on: the pack is partly on; the next toggle switches it all off.
        f.card_filter.set_card("pack_a:two", true);
        assert_eq!(row_value(&f, &set, &c, "PACK A (2)"), "1/2 ON");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(row_value(&f, &set, &c, "PACK A (2)"), "OFF");
        press(&mut f, &mut set, &c, k, Action::Right);
        assert!(f.card_filter.is_empty(), "back on");
        // The class / single-card list is one level down.
        go_to(&mut f, &mut set, &c, "CLASSES AND SINGLE CARDS");
        press(&mut f, &mut set, &c, k, Action::Confirm);
        assert_eq!(f.screen(), Some(Screen::CardPool));
    }

    #[test]
    fn scrolling_keeps_the_cursor_visible() {
        assert_eq!(scroll_for(0, 0, 10, 5), 0);
        assert_eq!(scroll_for(9, 0, 10, 50), 1);
        assert_eq!(scroll_for(30, 0, 10, 50), 22);
        assert_eq!(scroll_for(5, 22, 10, 50), 4);
        assert_eq!(scroll_for(49, 0, 10, 50), 40);
        for cur in 0..50 {
            let s = scroll_for(cur, 0, 10, 50);
            assert!(s <= cur && cur < s + 10);
        }
    }

    fn sandbox_ctx<'a>(sb: &'a SandboxView) -> Ctx<'a> {
        Ctx { sandbox: Some(sb), ..ctx(&[], &[]) }
    }

    #[test]
    fn sandbox_menu_gives_takes_and_searches_cards() {
        let sb = SandboxView { target: 0, players: 2, me: 0, invincible: true, ..Default::default() };
        let c = sandbox_ctx(&sb);
        let mut set = Settings::default();
        let mut f = Front::new(&set);
        f.set_card_catalog(&CardPool::builtin(), &[]);
        // Main menu: SANDBOX is the third row and starts with the device that chose it.
        f.reset_to(Screen::Main);
        press(&mut f, &mut set, &c, Source::Pad(3), Action::Down);
        press(&mut f, &mut set, &c, Source::Pad(3), Action::Down);
        assert_eq!(press(&mut f, &mut set, &c, Source::Pad(3), Action::Confirm), vec![Cmd::Sandbox(SandboxCmd::Start(Source::Pad(3)))]);
        // The game opens the sandbox screen over the match.
        f.close();
        f.open(Screen::Sandbox);
        let k = Source::Keyboard;
        let down = |f: &mut Front, set: &mut Settings, n: usize| {
            for _ in 0..n {
                press(f, set, &c, k, Action::Down);
            }
        };
        down(&mut f, &mut set, 1);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Right), vec![Cmd::Sandbox(SandboxCmd::Target(1))]);
        down(&mut f, &mut set, 1);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Confirm), vec![Cmd::Sandbox(SandboxCmd::Opponent)]);
        down(&mut f, &mut set, 1);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Left), vec![Cmd::Sandbox(SandboxCmd::Invincible)]);
        down(&mut f, &mut set, 1);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Right), vec![Cmd::Sandbox(SandboxCmd::Drafts)]);
        down(&mut f, &mut set, 1);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Confirm), vec![Cmd::Sandbox(SandboxCmd::ResetRound)]);
        // CLEAR is disabled with no cards held: Down skips to SEARCH.
        down(&mut f, &mut set, 1);
        assert!(f.text_focus, "on the search field");
        f.update(&[], "thick", None, &mut set, &c, 0.016);
        assert_eq!(f.sandbox_search, "thick");
        // Header row is skipped; the first match is Thick Skin.
        down(&mut f, &mut set, 1);
        let give = press(&mut f, &mut set, &c, k, Action::Right);
        assert_eq!(give, vec![Cmd::Sandbox(SandboxCmd::Give("core:thick_skin".into()))]);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Confirm), give);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Left), vec![Cmd::Sandbox(SandboxCmd::Take("core:thick_skin".into()))]);
        assert_eq!(press(&mut f, &mut set, &c, k, Action::Backspace), vec![Cmd::Sandbox(SandboxCmd::Take("core:thick_skin".into()))]);
        // A search matching nothing still leaves a usable menu.
        f.sandbox_search = "zzzz".into();
        let items = f.items(Screen::Sandbox, &set, &c);
        assert!(items.iter().any(|i| i.label.contains("NO CARD MATCHES")));
        assert!(!items.iter().any(|i| matches!(i.id, Id::SbCard(_))));
        // Every card is listed with an empty search.
        f.sandbox_search.clear();
        let n = f.items(Screen::Sandbox, &set, &c).iter().filter(|i| matches!(i.id, Id::SbCard(_))).count();
        assert_eq!(n, CardPool::builtin().len());
        // Back resumes the match; so does Select (which opened it) on a pad.
        assert_eq!(press(&mut f, &mut set, &c, Source::Pad(3), Action::Back), vec![Cmd::Resume]);
        assert!(!f.active());
        f.open(Screen::Sandbox);
        assert_eq!(press(&mut f, &mut set, &c, Source::Pad(3), Action::Cards), vec![Cmd::Resume]);
        assert!(!f.active());
        // Opened from the pause menu, Back returns to it.
        f.open(Screen::Pause);
        f.open(Screen::Sandbox);
        assert!(press(&mut f, &mut set, &c, k, Action::Back).is_empty());
        assert_eq!(f.screen(), Some(Screen::Pause));
    }

    #[test]
    fn sandbox_and_invite_rows_only_when_they_apply() {
        let set = Settings::default();
        let f = Front::new(&set);
        let plain = ctx(&[], &[]);
        let ids = |c: &Ctx, s: Screen| f.items(s, &set, c).iter().map(|i| i.id).collect::<Vec<_>>();
        assert!(!ids(&plain, Screen::Pause).contains(&Id::SbCards));
        assert!(!ids(&plain, Screen::Pause).contains(&Id::Invite));
        assert!(!ids(&plain, Screen::Lobby).contains(&Id::Invite));
        let sb = SandboxView::default();
        let c = Ctx { steam_lobby: true, ..sandbox_ctx(&sb) };
        assert!(ids(&c, Screen::Pause).contains(&Id::SbCards));
        assert!(ids(&c, Screen::Pause).contains(&Id::Invite));
        assert_eq!(ids(&c, Screen::Lobby), vec![Id::Invite, Id::CancelLobby]);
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
