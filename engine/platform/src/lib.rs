//! Platform services: Steam (feature `steam`) or offline.
//!
//! The game talks to [`Platform`] only. Everything here is **cosmetic or
//! meta**: achievements, stats, rich presence, overlay, Workshop, lobbies and
//! the P2P transport. None of it feeds the deterministic sim except the
//! match setup and inputs that already go through `ss_net`.
//!
//! * [`achievements`]: rollback-safe tracker (commits confirmed frames only).
//! * [`lobby_flow`]: match setup over a lobby (mod hash, sim version and
//!   initial-state checks), backend-independent and tested in memory.
//! * [`presence`]: rich presence key/values from the world.
//! * `steam` (feature): steamworks-rs backend: init / restart-through-Steam,
//!   callbacks, overlay, invites, lobbies, Steam Datagram Relay transport
//!   (`ISteamNetworkingMessages`), stats, achievements, Workshop.

#![deny(unsafe_op_in_unsafe_fn)]

use std::path::{Path, PathBuf};

pub mod achievements;
pub mod lobby_flow;
pub mod presence;
#[cfg(feature = "steam")]
pub mod steam;

pub use lobby_flow::{FlowStatus, LobbyBackend, LobbyFlow};

/// The Steam App ID: `STACKSHOT_STEAM_APPID` at build time, else 480 (Valve's
/// public "Spacewar" test app, fine for development; ship with the real id).
pub const fn app_id() -> u32 {
    match option_env!("STACKSHOT_STEAM_APPID") {
        Some(s) => parse_u32(s),
        None => 480,
    }
}

const fn parse_u32(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut v = 0u32;
    let mut i = 0;
    while i < b.len() {
        assert!(b[i].is_ascii_digit(), "STACKSHOT_STEAM_APPID must be a number");
        v = v * 10 + (b[i] - b'0') as u32;
        i += 1;
    }
    v
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlatformEvent {
    /// The Steam overlay opened / closed.
    Overlay(bool),
    /// The user accepted an invite or chose "Join game" in the friends list.
    JoinLobby(u64),
    /// A lobby we asked to create / join is ready (id) or failed.
    LobbyEntered(u64),
    LobbyFailed(String),
    /// A subscribed Workshop item finished downloading.
    WorkshopInstalled(u64),
}

/// A mod folder to publish to the Workshop.
pub struct WorkshopItem<'a> {
    pub dir: &'a Path,
    /// Existing item id (update) or None (create).
    pub existing: Option<u64>,
    pub title: &'a str,
    pub description: &'a str,
    pub tags: &'a [String],
    /// Stored with the item (we put `mod_id@version`).
    pub metadata: &'a str,
    pub change_note: &'a str,
}

pub trait Platform {
    /// "Steam" or "Offline".
    fn name(&self) -> &'static str;
    fn online_services(&self) -> bool;
    fn user_name(&self) -> String;
    /// Running on Steam Deck (or `SteamDeck=1`).
    fn steam_deck(&self) -> bool;
    /// Run platform callbacks; call once per frame.
    fn pump(&mut self);
    fn poll_event(&mut self) -> Option<PlatformEvent>;

    // --- stats & achievements
    fn stat(&self, api: &str) -> Option<i32>;
    fn achieved(&self, api: &str) -> bool;
    fn set_stat(&mut self, api: &str, value: i32);
    fn unlock(&mut self, api: &str);
    /// Upload stats/achievements (rate-limited by the caller).
    fn store_stats(&mut self);

    // --- presence & overlay
    fn set_presence(&mut self, kv: &[(&'static str, String)]);
    fn clear_presence(&mut self);
    /// Open the invite-friends overlay for the current lobby.
    fn invite_overlay(&mut self);
    /// Whether the Steam overlay (Shift+Tab) hooked our window. Steam only knows
    /// after a few presented frames, so ask some seconds after start. None = no overlay here.
    fn overlay_enabled(&self) -> Option<bool> {
        None
    }

    // --- Workshop
    /// Install folders of subscribed, installed Workshop items (each may hold mods).
    fn workshop_dirs(&self) -> Vec<PathBuf>;
    fn subscribe_workshop(&mut self, ids: &[u64]);
    /// True while any of `ids` is not installed yet.
    fn workshop_pending(&self, ids: &[u64]) -> bool;
    /// Create / update a Workshop item (blocking, with progress lines). Steam only.
    fn upload_workshop(&mut self, _item: &WorkshopItem, _progress: &mut dyn FnMut(String)) -> Result<u64, String> {
        Err("Workshop uploads need Steam (build with `--features steam` and run the Steam client)".into())
    }

    // --- lobbies & transport
    fn create_lobby(&mut self, max_players: u8);
    fn join_lobby(&mut self, id: u64);
    fn leave_lobby(&mut self);
    fn lobby(&mut self) -> Option<&mut dyn LobbyBackend>;
    /// A lobby id passed on the command line by Steam (`+connect_lobby <id>`).
    fn launch_lobby(&self) -> Option<u64>;
    /// Datagram transport to the given members (player order). Our own entry is ignored.
    fn transport(&mut self, roster: &[u64]) -> Option<Box<dyn ss_net::Transport>>;
}

/// No platform: everything is a no-op (stats live only for this session).
#[derive(Default)]
pub struct Offline {
    stats: std::collections::BTreeMap<String, i32>,
    achieved: std::collections::BTreeSet<String>,
}

impl Platform for Offline {
    fn name(&self) -> &'static str {
        "Offline"
    }
    fn online_services(&self) -> bool {
        false
    }
    fn user_name(&self) -> String {
        "Player".into()
    }
    fn steam_deck(&self) -> bool {
        std::env::var("SteamDeck").is_ok_and(|v| v == "1")
    }
    fn pump(&mut self) {}
    fn poll_event(&mut self) -> Option<PlatformEvent> {
        None
    }
    fn stat(&self, api: &str) -> Option<i32> {
        self.stats.get(api).copied()
    }
    fn achieved(&self, api: &str) -> bool {
        self.achieved.contains(api)
    }
    fn set_stat(&mut self, api: &str, value: i32) {
        self.stats.insert(api.into(), value);
    }
    fn unlock(&mut self, api: &str) {
        self.achieved.insert(api.into());
    }
    fn store_stats(&mut self) {}
    fn set_presence(&mut self, _kv: &[(&'static str, String)]) {}
    fn clear_presence(&mut self) {}
    fn invite_overlay(&mut self) {}
    fn workshop_dirs(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn subscribe_workshop(&mut self, _ids: &[u64]) {}
    fn workshop_pending(&self, _ids: &[u64]) -> bool {
        false
    }
    fn create_lobby(&mut self, _max_players: u8) {}
    fn join_lobby(&mut self, _id: u64) {}
    fn leave_lobby(&mut self) {}
    fn lobby(&mut self) -> Option<&mut dyn LobbyBackend> {
        None
    }
    fn launch_lobby(&self) -> Option<u64> {
        launch_lobby_arg()
    }
    fn transport(&mut self, _roster: &[u64]) -> Option<Box<dyn ss_net::Transport>> {
        None
    }
}

/// `+connect_lobby <id>` from the process arguments (Steam adds it when a friend joins).
pub fn launch_lobby_arg() -> Option<u64> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == "+connect_lobby").and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok())
}

/// Result of [`init`].
pub enum Init {
    Ready(Box<dyn Platform>),
    /// The game was not launched through Steam and Steam will relaunch it: exit now.
    Restart,
}

/// Start the best available platform. `use_steam = false` forces offline.
/// Any Steam failure (client not running, not owned, no app id) falls back to
/// offline with a message instead of exiting.
pub fn init(use_steam: bool) -> (Init, String) {
    #[cfg(feature = "steam")]
    if use_steam {
        return match steam::SteamPlatform::init() {
            Ok(steam::Started::Ready(p)) => {
                let msg =
                    format!("Steam: signed in as {} (app {}){}", p.user_name(), app_id(), if p.steam_deck() { ", Steam Deck" } else { "" });
                (Init::Ready(Box::new(p)), msg)
            }
            Ok(steam::Started::Restart) => (Init::Restart, "Steam: relaunching through Steam".into()),
            Err(e) => (Init::Ready(Box::<Offline>::default()), format!("Steam unavailable: {e}; running offline")),
        };
    }
    let why = if cfg!(feature = "steam") { "disabled with --no-steam" } else { "not built with the `steam` feature" };
    let _ = use_steam;
    (Init::Ready(Box::<Offline>::default()), format!("Steam {why}; running offline"))
}
