//! Steamworks backend (steamworks-rs). Compiled only with the `steam` feature.
//!
//! * Init with [`crate::app_id`]; relaunch through Steam when a shipped build is
//!   started outside it (`SteamAPI_RestartAppIfNecessary`, skipped for the 480
//!   test app and when `STACKSHOT_NO_RESTART` is set).
//! * Manual callback dispatch once per frame ([`Platform::pump`]).
//! * Overlay, lobby invites and "Join game" from the friends list arrive as
//!   [`PlatformEvent`]s.
//! * P2P: [`SteamTransport`] sends `ss_net` packets through
//!   `ISteamNetworkingMessages` (Steam Datagram Relay: NAT traversal, IP
//!   addresses stay private). Sessions are only accepted from lobby members.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use steamworks::networking_messages::NetworkingMessages;
use steamworks::networking_types::{NetworkingIdentity, SendFlags};
use steamworks::{
    AppId, CallbackHandle, Client, DownloadItemResult, FileType, GameLobbyJoinRequested, GameOverlayActivated,
    GameRichPresenceJoinRequested, ItemState, LobbyId, LobbyType, NewUrlLaunchParameters, PublishedFileId, SteamId,
};

use crate::lobby_flow::LobbyBackend;
use crate::{Platform, PlatformEvent, WorkshopItem, app_id};

pub enum Started {
    Ready(SteamPlatform),
    Restart,
}

type Events = Arc<Mutex<VecDeque<PlatformEvent>>>;

fn push(ev: &Events, e: PlatformEvent) {
    if let Ok(mut q) = ev.lock()
        && q.len() < 256
    {
        q.push_back(e);
    }
}

/// Parse a rich presence connect string (`+connect_lobby <id>`).
pub fn parse_connect(s: &str) -> Option<u64> {
    let mut it = s.split_whitespace();
    while let Some(t) = it.next() {
        if t == "+connect_lobby" {
            return it.next()?.parse().ok();
        }
    }
    None
}

type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

pub struct SteamLobby {
    client: Client,
    id: Arc<Mutex<Option<u64>>>,
    me: u64,
}

impl SteamLobby {
    fn lid(&self) -> Option<LobbyId> {
        self.id.lock().ok().and_then(|g| *g).map(LobbyId::from_raw)
    }
}

impl LobbyBackend for SteamLobby {
    fn me(&self) -> u64 {
        self.me
    }
    fn lobby(&self) -> Option<u64> {
        self.lid().map(|l| l.raw())
    }
    fn owner(&self) -> Option<u64> {
        self.lid().map(|l| self.client.matchmaking().lobby_owner(l).raw())
    }
    fn members(&self) -> Vec<u64> {
        self.lid().map(|l| self.client.matchmaking().lobby_members(l).iter().map(|m| m.raw()).collect()).unwrap_or_default()
    }
    fn data(&self, key: &str) -> Option<String> {
        self.client.matchmaking().lobby_data(self.lid()?, key).filter(|v| !v.is_empty())
    }
    fn member_data(&self, member: u64, key: &str) -> Option<String> {
        self.client.matchmaking().get_lobby_member_data(self.lid()?, SteamId::from_raw(member), key).filter(|v| !v.is_empty())
    }
    fn set_data(&mut self, key: &str, value: &str) {
        if let Some(l) = self.lid() {
            self.client.matchmaking().set_lobby_data(l, key, value);
        }
    }
    fn set_member_data(&mut self, key: &str, value: &str) {
        if let Some(l) = self.lid() {
            self.client.matchmaking().set_lobby_member_data(l, key, value);
        }
    }
    fn set_joinable(&mut self, joinable: bool) {
        if let Some(l) = self.lid() {
            self.client.matchmaking().set_lobby_joinable(l, joinable);
        }
    }
    fn leave(&mut self) {
        if let Some(l) = self.lid() {
            self.client.matchmaking().leave_lobby(l);
        }
        if let Ok(mut g) = self.id.lock() {
            *g = None;
        }
    }
}

pub struct SteamPlatform {
    client: Client,
    events: Events,
    _handles: Vec<CallbackHandle>,
    lobby: SteamLobby,
    /// Steam ids we accept P2P sessions from (lobby members / roster).
    allowed: Arc<Mutex<Vec<u64>>>,
    deck: bool,
    name: String,
    /// `steam://run/<app>//+connect_lobby <id>` arrived while running: read the launch command line.
    url_launch: Arc<AtomicBool>,
}

impl SteamPlatform {
    pub fn init() -> Result<Started, String> {
        let id = app_id();
        if id != 480 && std::env::var_os("STACKSHOT_NO_RESTART").is_none() && steamworks::restart_app_if_necessary(AppId(id)) {
            return Ok(Started::Restart);
        }
        let client = Client::init_app(AppId(id)).map_err(|e| format!("{e:?}"))?;
        let events: Events = Arc::new(Mutex::new(VecDeque::new()));
        let mut handles = Vec::new();
        let ev = events.clone();
        handles.push(client.register_callback(move |e: GameOverlayActivated| push(&ev, PlatformEvent::Overlay(e.active))));
        let ev = events.clone();
        handles
            .push(client.register_callback(move |e: GameLobbyJoinRequested| push(&ev, PlatformEvent::JoinLobby(e.lobby_steam_id.raw()))));
        let ev = events.clone();
        handles.push(client.register_callback(move |e: GameRichPresenceJoinRequested| {
            if let Some(id) = parse_connect(&e.connect) {
                push(&ev, PlatformEvent::JoinLobby(id));
            }
        }));
        // "Join game" from a web page / chat link while the game runs.
        let url_launch = Arc::new(AtomicBool::new(false));
        let flag = url_launch.clone();
        handles.push(client.register_callback(move |_: NewUrlLaunchParameters| flag.store(true, Ordering::Relaxed)));
        let ev = events.clone();
        handles.push(client.register_callback(move |e: DownloadItemResult| {
            if e.error.is_none() && e.app_id == AppId(app_id()) {
                push(&ev, PlatformEvent::WorkshopInstalled(e.published_file_id.0));
            }
        }));
        // P2P: only lobby members may open a session with us.
        let allowed: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
        let ok = allowed.clone();
        client.networking_messages().session_request_callback(move |req| {
            let who = req.remote().steam_id().map(|s| s.raw());
            if who.is_some_and(|w| ok.lock().is_ok_and(|a| a.contains(&w))) {
                req.accept();
            } else {
                req.reject();
            }
        });
        let me = client.user().steam_id().raw();
        let deck = client.utils().is_steam_running_on_steam_deck() || std::env::var("SteamDeck").is_ok_and(|v| v == "1");
        let name = client.friends().name();
        let lobby = SteamLobby { client: client.clone(), id: Arc::new(Mutex::new(None)), me };
        Ok(Started::Ready(Self { client, events, _handles: handles, lobby, allowed, deck, name, url_launch }))
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    fn refresh_allowed(&self) {
        let members = self.lobby.members();
        if let Ok(mut a) = self.allowed.lock() {
            for m in members {
                if !a.contains(&m) {
                    a.push(m);
                }
            }
        }
    }

    /// Create or update a Workshop item from a mod folder. Blocks while uploading,
    /// reporting progress lines. Returns the published file id.
    fn upload(&self, item: &WorkshopItem, progress: &mut dyn FnMut(String)) -> Result<u64, String> {
        let WorkshopItem { dir, existing, title, description, tags, metadata, change_note } = *item;
        let ugc = self.client.ugc();
        let pump = |until: &dyn Fn() -> bool, secs: u64| -> Result<(), String> {
            let t0 = Instant::now();
            while !until() {
                self.client.run_callbacks();
                if t0.elapsed() > Duration::from_secs(secs) {
                    return Err("timed out talking to Steam".into());
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Ok(())
        };
        let id = match existing {
            Some(id) => id,
            None => {
                progress("creating Workshop item...".into());
                let slot: Slot<(u64, bool)> = Arc::new(Mutex::new(None));
                let s = slot.clone();
                ugc.create_item(AppId(app_id()), FileType::Community, move |r| {
                    *s.lock().unwrap() = Some(r.map(|(id, legal)| (id.0, legal)).map_err(|e| e.to_string()));
                });
                pump(&|| slot.lock().unwrap().is_some(), 60)?;
                let (id, legal) = slot.lock().unwrap().take().unwrap()?;
                if legal {
                    progress(
                        "you must accept the Workshop legal agreement: https://steamcommunity.com/sharedfiles/workshoplegalagreement"
                            .into(),
                    );
                }
                id
            }
        };
        let mut update = ugc
            .start_item_update(AppId(app_id()), PublishedFileId(id))
            .title(title)
            .description(description)
            .content_path(dir)
            .metadata(metadata)
            .tags(tags.to_vec(), false);
        let preview = dir.join("preview.png");
        if preview.is_file() {
            update = update.preview_path(&preview);
        }
        let done: Slot<bool> = Arc::new(Mutex::new(None));
        let d = done.clone();
        let watch = update.submit(Some(change_note), move |r| {
            *d.lock().unwrap() = Some(r.map(|(_, legal)| legal).map_err(|e| e.to_string()));
        });
        let t0 = Instant::now();
        let mut last = String::new();
        while done.lock().unwrap().is_none() {
            self.client.run_callbacks();
            let (status, sent, total) = watch.progress();
            let line = format!("uploading: {status:?} {sent}/{total} bytes");
            if line != last {
                progress(line.clone());
                last = line;
            }
            if t0.elapsed() > Duration::from_secs(1800) {
                return Err("upload timed out".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let legal = done.lock().unwrap().take().unwrap()?;
        if legal {
            progress("uploaded, but hidden until you accept the Workshop legal agreement".into());
        }
        Ok(id)
    }
}

impl Platform for SteamPlatform {
    fn name(&self) -> &'static str {
        "Steam"
    }
    fn online_services(&self) -> bool {
        true
    }
    fn user_name(&self) -> String {
        self.name.clone()
    }
    fn steam_deck(&self) -> bool {
        self.deck
    }
    fn pump(&mut self) {
        self.client.run_callbacks();
        if self.url_launch.swap(false, Ordering::Relaxed)
            && let Some(id) = parse_connect(&self.client.apps().launch_command_line())
        {
            push(&self.events, PlatformEvent::JoinLobby(id));
        }
    }
    fn poll_event(&mut self) -> Option<PlatformEvent> {
        self.events.lock().ok()?.pop_front()
    }

    fn stat(&self, api: &str) -> Option<i32> {
        self.client.user_stats().get_stat_i32(api).ok()
    }
    fn achieved(&self, api: &str) -> bool {
        self.client.user_stats().achievement(api).get().unwrap_or(false)
    }
    fn set_stat(&mut self, api: &str, value: i32) {
        let _ = self.client.user_stats().set_stat_i32(api, value);
    }
    fn unlock(&mut self, api: &str) {
        let _ = self.client.user_stats().achievement(api).set();
    }
    fn store_stats(&mut self) {
        let _ = self.client.user_stats().store_stats();
    }

    fn set_presence(&mut self, kv: &[(&'static str, String)]) {
        let f = self.client.friends();
        for (k, v) in kv {
            f.set_rich_presence(k, Some(v));
        }
    }
    fn clear_presence(&mut self) {
        self.client.friends().clear_rich_presence();
    }
    fn invite_overlay(&mut self) {
        if let Some(l) = self.lobby.lid() {
            self.client.friends().activate_invite_dialog(l);
        }
    }
    fn overlay_enabled(&self) -> Option<bool> {
        Some(self.client.utils().is_overlay_enabled())
    }

    fn workshop_dirs(&self) -> Vec<PathBuf> {
        let ugc = self.client.ugc();
        ugc.subscribed_items(false)
            .into_iter()
            .filter(|id| ugc.item_state(*id).contains(ItemState::INSTALLED))
            .filter_map(|id| ugc.item_install_info(id))
            .map(|i| PathBuf::from(i.folder))
            .collect()
    }
    fn subscribe_workshop(&mut self, ids: &[u64]) {
        let ugc = self.client.ugc();
        for &id in ids {
            ugc.subscribe_item(PublishedFileId(id), |_| {});
            ugc.download_item(PublishedFileId(id), true);
        }
    }
    fn workshop_pending(&self, ids: &[u64]) -> bool {
        let ugc = self.client.ugc();
        ids.iter().any(|&id| {
            let s = ugc.item_state(PublishedFileId(id));
            !s.contains(ItemState::INSTALLED)
                || s.intersects(ItemState::NEEDS_UPDATE | ItemState::DOWNLOADING | ItemState::DOWNLOAD_PENDING)
        })
    }

    fn create_lobby(&mut self, max_players: u8) {
        let slot = self.lobby.id.clone();
        let ev = self.events.clone();
        self.client.matchmaking().create_lobby(
            LobbyType::FriendsOnly,
            max_players.clamp(2, ss_net::lobby::MAX_RELAY_PLAYERS) as u32,
            move |r| match r {
                Ok(id) => {
                    *slot.lock().unwrap() = Some(id.raw());
                    push(&ev, PlatformEvent::LobbyEntered(id.raw()));
                }
                Err(e) => push(&ev, PlatformEvent::LobbyFailed(format!("could not create a lobby: {e}"))),
            },
        );
    }
    fn join_lobby(&mut self, id: u64) {
        let slot = self.lobby.id.clone();
        let ev = self.events.clone();
        self.client.matchmaking().join_lobby(LobbyId::from_raw(id), move |r| match r {
            Ok(id) => {
                *slot.lock().unwrap() = Some(id.raw());
                push(&ev, PlatformEvent::LobbyEntered(id.raw()));
            }
            Err(()) => push(&ev, PlatformEvent::LobbyFailed("could not join the lobby (full, closed or gone)".into())),
        });
    }
    fn leave_lobby(&mut self) {
        self.lobby.leave();
    }
    fn lobby(&mut self) -> Option<&mut dyn LobbyBackend> {
        self.lobby.lobby()?;
        self.refresh_allowed();
        Some(&mut self.lobby)
    }
    fn launch_lobby(&self) -> Option<u64> {
        crate::launch_lobby_arg().or_else(|| parse_connect(&self.client.apps().launch_command_line()))
    }
    fn upload_workshop(&mut self, item: &WorkshopItem, progress: &mut dyn FnMut(String)) -> Result<u64, String> {
        self.upload(item, progress)
    }
    fn transport(&mut self, roster: &[u64]) -> Option<Box<dyn ss_net::Transport>> {
        if let Ok(mut a) = self.allowed.lock() {
            for &r in roster {
                if !a.contains(&r) {
                    a.push(r);
                }
            }
        }
        let me = self.lobby.me;
        let peers = roster.iter().map(|&r| (r != me).then(|| SteamId::from_raw(r))).collect();
        Some(Box::new(SteamTransport { msgs: self.client.networking_messages(), peers, inbox: VecDeque::new() }))
    }
}

/// `ss_net` datagrams over Steam Datagram Relay (`ISteamNetworkingMessages`, channel 0).
pub struct SteamTransport {
    msgs: NetworkingMessages,
    /// Player index -> Steam id (None = ourselves).
    peers: Vec<Option<SteamId>>,
    inbox: VecDeque<(u8, Vec<u8>)>,
}

impl ss_net::Transport for SteamTransport {
    fn send(&mut self, peer: u8, data: &[u8]) {
        if let Some(Some(id)) = self.peers.get(peer as usize) {
            // Unreliable + no Nagle: rollback resends inputs redundantly by itself.
            let _ = self.msgs.send_message_to_user(
                NetworkingIdentity::new_steam_id(*id),
                SendFlags::UNRELIABLE_NO_NAGLE | SendFlags::AUTO_RESTART_BROKEN_SESSION,
                data,
                0,
            );
        }
    }

    fn recv(&mut self, buf: &mut Vec<u8>) -> Option<u8> {
        if self.inbox.is_empty() {
            for m in self.msgs.receive_messages_on_channel(0, 64) {
                let from = m.identity_peer().steam_id();
                if let Some(i) = self.peers.iter().position(|p| p.is_some() && *p == from) {
                    self.inbox.push_back((i as u8, m.data().to_vec()));
                }
            }
        }
        let (from, data) = self.inbox.pop_front()?;
        buf.clear();
        buf.extend_from_slice(&data);
        Some(from)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn connect_strings() {
        assert_eq!(super::parse_connect("+connect_lobby 109775241021923456"), Some(109775241021923456));
        assert_eq!(super::parse_connect("-foo +connect_lobby 12 +bar"), Some(12));
        assert_eq!(super::parse_connect("+connect_lobby"), None);
        assert_eq!(super::parse_connect(""), None);
    }

    /// Without a running Steam client init must fail cleanly (never panic).
    #[test]
    fn init_without_steam_fails_gracefully() {
        if std::env::var_os("STACKSHOT_STEAM_LIVE_TEST").is_some() {
            return;
        }
        // (If a Steam client happens to be running, Ok is fine too.)
        if let Err(e) = super::SteamPlatform::init() {
            assert!(!e.is_empty());
        }
    }
}
