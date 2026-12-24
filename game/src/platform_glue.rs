//! Game-side glue for platform services (Steam or offline): lobby flow, invites,
//! Workshop retry, achievements/stats, rich presence and the overlay pause.

use web_time::Instant;

use ss_net::lobby::Setup;
use ss_platform::achievements::{Action, Tracker};
use ss_platform::presence::{Context, presence};
use ss_platform::{FlowStatus, LobbyFlow, Platform, PlatformEvent};
use ss_sim::World;

/// Things the game must do on the glue's behalf (they need the world / renderer / mods).
pub enum Request {
    Toast(String),
    /// Build a world from this setup and call [`Glue::confirm`] with its checksum.
    Check(Setup),
    /// Start the online match.
    Start {
        transport: Box<dyn ss_net::Transport>,
        me: u8,
        setup: Setup,
        /// Cosmetic look blobs by player index (empty = none).
        looks: Vec<Vec<u8>>,
    },
    /// Workshop items needed by the host finished downloading: reload mods, then [`Glue::rejoin`].
    ReloadMods {
        lobby: u64,
    },
    /// A friend's lobby was picked in Steam (invite accepted, "Join Game" in the
    /// friends list or the Shift+Tab overlay): show the lobby screen and [`Glue::join`] it.
    Join(u64),
    /// The Steam overlay opened or closed: drop held keys and buttons. Shift+Tab
    /// starts with Shift (the ability key), and key-ups typed into the overlay never reach us.
    ReleaseInput,
}

/// Seconds after start before asking Steam whether its overlay hooked our window.
const OVERLAY_CHECK_SECS: u64 = 8;

pub struct Glue {
    pub p: Box<dyn Platform>,
    tracker: Option<Tracker>,
    flow: Option<LobbyFlow>,
    lobby_line: Option<String>,
    /// Read-only summary of the lobby's match rules (host's rules; clients can't edit them).
    rules_lines: Vec<String>,
    lobby_members: (usize, usize),
    invited: bool,
    /// Waiting for Workshop downloads before retrying a lobby.
    workshop_wait: Option<(u64, Vec<u64>)>,
    overlay: bool,
    /// The lobby we asked to join and haven't entered yet (repeated join requests are ignored).
    pending_join: Option<u64>,
    started: Instant,
    overlay_checked: bool,
    /// Steam says its overlay isn't drawing over our window (Shift+Tab does nothing).
    overlay_missing: bool,
    last_presence: Instant,
    last_store: Instant,
    actions: Vec<Action>,
    unlocked_now: Vec<&'static str>,
    /// Our character look, published to lobbies we host or join.
    look: Vec<u8>,
}

impl Glue {
    pub fn new(p: Box<dyn Platform>) -> Self {
        Self {
            p,
            tracker: None,
            flow: None,
            lobby_line: None,
            rules_lines: Vec::new(),
            lobby_members: (0, 0),
            invited: false,
            workshop_wait: None,
            overlay: false,
            pending_join: None,
            started: Instant::now(),
            overlay_checked: false,
            overlay_missing: false,
            last_presence: Instant::now().checked_sub(std::time::Duration::from_secs(5)).unwrap_or_else(Instant::now),
            last_store: Instant::now(),
            actions: Vec::with_capacity(32),
            unlocked_now: Vec::new(),
            look: Vec::new(),
        }
    }

    /// Enable achievements/stats for the local player (off for stress, debug cards, bots, editor).
    pub fn track(&mut self, world: &World, me: usize, online: bool, builtin_cards: usize) {
        let p = &self.p;
        let mut t = Tracker::new(me, online, builtin_cards, &|n| p.stat(n), &|n| p.achieved(n));
        t.rebase(world, me, online);
        self.tracker = Some(t);
    }

    /// The look (character creator wire blob) to show other players in lobbies.
    pub fn set_look(&mut self, look: Vec<u8>) {
        self.look = look;
    }

    pub fn overlay_active(&self) -> bool {
        self.overlay
    }

    /// Host a lobby; friends are invited through the overlay.
    pub fn host(&mut self, setup: Setup, mod_hash: u64, workshop: Vec<u64>) -> Result<(), String> {
        self.rules_lines = crate::frontend::rules_summary(&setup.ruleset);
        if !self.p.online_services() {
            return Err("hosting a Steam lobby needs the Steam client running (and a `--features steam` build)".into());
        }
        self.p.create_lobby(setup.players);
        self.flow = Some(LobbyFlow::host(setup, mod_hash, workshop).with_look(&self.look));
        self.invited = false;
        Ok(())
    }

    pub fn join(&mut self, lobby: u64, mod_hash: u64) {
        self.p.leave_lobby();
        self.p.join_lobby(lobby);
        self.flow = Some(LobbyFlow::client(mod_hash).with_look(&self.look));
        self.pending_join = Some(lobby);
        self.lobby_line = Some("LOBBY: CONNECTING...".into());
    }

    /// In (or joining) a Steam lobby.
    pub fn in_lobby(&self) -> bool {
        self.flow.is_some()
    }

    /// The lobby we're in, or the one we're joining.
    fn current_lobby(&mut self) -> Option<u64> {
        self.pending_join.or_else(|| self.p.lobby().and_then(|l| l.lobby()))
    }

    /// Open Steam's invite dialog for our lobby. Returns a message when it can't.
    pub fn invite(&mut self) -> Option<String> {
        if !self.p.online_services() {
            return Some("STEAM IS NOT RUNNING".into());
        }
        if self.flow.is_none() || self.p.lobby().is_none() {
            return Some("NOT IN A STEAM LOBBY YET".into());
        }
        if self.overlay_missing {
            return Some("THE STEAM OVERLAY IS OFF: INVITE FROM THE STEAM FRIENDS LIST (RIGHT-CLICK A FRIEND)".into());
        }
        self.p.invite_overlay();
        None
    }

    /// Leave / cancel any Steam lobby (back to the menu).
    pub fn leave(&mut self) {
        if self.flow.take().is_some() || self.lobby_line.is_some() {
            self.p.leave_lobby();
        }
        self.lobby_line = None;
        self.workshop_wait = None;
        self.pending_join = None;
    }

    /// Stop counting achievements (menu demo, debug matches).
    pub fn untrack(&mut self) {
        self.tracker = None;
    }

    /// After a Workshop-triggered mod reload.
    pub fn rejoin(&mut self, lobby: u64, mod_hash: u64) {
        self.join(lobby, mod_hash);
    }

    pub fn confirm(&mut self, checksum: u64) -> Result<(), String> {
        let (Some(flow), Some(lobby)) = (self.flow.as_mut(), self.p.lobby()) else { return Err("not in a lobby".into()) };
        let r = flow.confirm(lobby, checksum);
        if r.is_err() {
            self.flow = None;
        }
        r
    }

    /// Once per frame: callbacks, events, lobby progress, presence, stat upload.
    pub fn frame(&mut self, world: &World, me: usize, online: bool, out: &mut Vec<Request>) {
        self.p.pump();
        while let Some(ev) = self.p.poll_event() {
            match ev {
                PlatformEvent::Overlay(on) => {
                    self.overlay = on;
                    out.push(Request::ReleaseInput);
                }
                PlatformEvent::JoinLobby(id) => {
                    // Steam can report one click twice (lobby invite + rich presence connect).
                    if self.flow.is_some() && self.current_lobby() == Some(id) {
                        continue;
                    }
                    if online {
                        out.push(Request::Toast("FINISH THIS MATCH FIRST".into()));
                    } else {
                        out.push(Request::Toast("JOINING FRIEND'S LOBBY...".into()));
                        out.push(Request::Join(id));
                    }
                }
                PlatformEvent::LobbyEntered(_) => {
                    self.pending_join = None;
                    if self.flow.as_ref().is_some_and(|f| f.is_host()) && !self.invited {
                        self.invited = true;
                        self.p.invite_overlay();
                    }
                }
                PlatformEvent::LobbyFailed(e) => {
                    self.pending_join = None;
                    self.flow = None;
                    self.lobby_line = None;
                    out.push(Request::Toast(e.to_uppercase()));
                }
                PlatformEvent::WorkshopInstalled(_) => {}
            }
        }
        if !self.overlay_checked && self.p.online_services() && self.started.elapsed().as_secs() >= OVERLAY_CHECK_SECS {
            self.overlay_checked = true;
            if self.p.overlay_enabled() == Some(false) {
                self.overlay_missing = true;
                eprintln!(
                    "steam: the overlay is not active in this window (Shift+Tab won't open it). Check Steam > Settings > In Game > \
                     \"Enable the Steam Overlay while in-game\" and the game's Properties; on Linux the overlay needs an X11 / \
                     XWayland window (set STACKSHOT_WAYLAND=1 only if you don't need it). Invites and \"Join Game\" still work \
                     from the Steam friends list."
                );
                out.push(Request::Toast("STEAM OVERLAY NOT AVAILABLE: INVITE AND JOIN FROM THE STEAM FRIENDS LIST".into()));
            }
        }
        if let Some((lobby, ids)) = &self.workshop_wait
            && !self.p.workshop_pending(ids)
        {
            out.push(Request::ReloadMods { lobby: *lobby });
            self.workshop_wait = None;
        }
        self.poll_flow(out);
        // Rich presence once a second.
        if self.last_presence.elapsed().as_secs_f32() >= 1.0 && self.p.online_services() {
            self.last_presence = Instant::now();
            let ctx = if self.flow.is_some() {
                Context::Lobby { members: self.lobby_members.0.max(1), max: self.lobby_members.1.max(2) }
            } else if online {
                Context::Online
            } else {
                Context::Practice
            };
            // Every member of a lobby that's still filling up advertises it, so friends of
            // any member (not just the host's) get "Join Game" in their friends list.
            let joinable = if self.flow.is_some() { self.p.lobby().and_then(|l| l.lobby()) } else { None };
            let kv = presence(world, me, ctx, joinable);
            self.p.set_presence(&kv);
        }
        // Upload stats at most once a minute, or right away when something unlocked.
        if let Some(t) = self.tracker.as_mut()
            && t.changed
            && (!self.unlocked_now.is_empty() || self.last_store.elapsed().as_secs() >= 60)
        {
            t.changed = false;
            self.p.store_stats();
            self.last_store = Instant::now();
            for a in self.unlocked_now.drain(..) {
                if let Some(def) = ss_platform::achievements::ACHIEVEMENTS.iter().find(|d| d.api == a) {
                    out.push(Request::Toast(format!("ACHIEVEMENT: {}", def.name.to_uppercase())));
                }
            }
        }
    }

    fn poll_flow(&mut self, out: &mut Vec<Request>) {
        let Some(flow) = self.flow.as_mut() else { return };
        let Some(lobby) = self.p.lobby() else {
            self.lobby_line = Some("LOBBY: CONNECTING...".into());
            return;
        };
        let lobby_id = lobby.lobby().unwrap_or(0);
        match flow.poll(lobby) {
            FlowStatus::Connecting => self.lobby_line = Some("LOBBY: CONNECTING...".into()),
            FlowStatus::Waiting { members, needed } => {
                self.lobby_members = (members, needed);
                let hint = match (flow.is_host(), self.overlay_missing) {
                    (true, false) => "  SHIFT+TAB OR PAUSE > INVITE FRIENDS",
                    (true, true) => "  INVITE FRIENDS FROM THE STEAM FRIENDS LIST",
                    (false, _) => "  WAITING FOR THE HOST",
                };
                self.lobby_line = Some(format!("LOBBY {members}/{needed}{hint}"));
            }
            FlowStatus::NeedsCheck(setup) => {
                self.rules_lines = crate::frontend::rules_summary(&setup.ruleset);
                out.push(Request::Check(setup));
            }
            FlowStatus::Started { roster, me, setup } => {
                let looks = LobbyFlow::looks(&*lobby, &roster);
                self.flow = None;
                self.lobby_line = None;
                self.rules_lines.clear();
                match self.p.transport(&roster) {
                    Some(transport) => out.push(Request::Start { transport, me, setup, looks }),
                    None => out.push(Request::Toast("NO NETWORK TRANSPORT".into())),
                }
            }
            FlowStatus::Refused { reason, workshop } => {
                self.flow = None;
                self.lobby_line = None;
                self.rules_lines.clear();
                if !workshop.is_empty() && self.p.online_services() && reason.contains("mod set") {
                    out.push(Request::Toast("DOWNLOADING THE HOST'S WORKSHOP MODS...".into()));
                    self.p.subscribe_workshop(&workshop);
                    self.workshop_wait = Some((lobby_id, workshop));
                } else {
                    out.push(Request::Toast(format!("CAN'T JOIN: {}", reason.to_uppercase())));
                }
            }
        }
    }

    /// Call after every simulated step (offline and inside netplay, including re-simulated ones).
    pub fn observe(&mut self, world: &World) {
        if let Some(t) = self.tracker.as_mut() {
            t.observe(world);
        }
    }

    /// Apply observations from frames whose inputs are confirmed.
    pub fn commit(&mut self, confirmed: u64) {
        let Some(t) = self.tracker.as_mut() else { return };
        self.actions.clear();
        t.commit(confirmed, &mut self.actions);
        for a in &self.actions {
            match a {
                Action::SetStat(n, v) => self.p.set_stat(n, *v),
                Action::Unlock(n) => {
                    self.p.unlock(n);
                    self.unlocked_now.push(n);
                }
            }
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let mut v = vec![format!(
            "platform: {}{}{}",
            self.p.name(),
            if self.p.online_services() { format!(" ({})", self.p.user_name()) } else { String::new() },
            if self.tracker.is_some() { "  achievements on" } else { "  achievements off" }
        )];
        if let Some(l) = &self.lobby_line {
            v.push(l.clone());
            v.extend(self.rules_lines.iter().cloned());
        }
        if self.workshop_wait.is_some() {
            v.push("workshop: downloading the host's mods...".into());
        }
        v
    }

    /// A persistent banner line (lobby status) for when the overlay is hidden.
    pub fn banner(&self) -> Option<&str> {
        self.lobby_line.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ss_platform::{LobbyBackend, Platform, PlatformEvent};
    use ss_sim::{SimConfig, World};

    use super::{Glue, Request};

    /// A Steam stand-in: queued events, a log of the calls the glue makes.
    #[derive(Default)]
    struct Fake {
        events: VecDeque<PlatformEvent>,
        calls: Arc<Mutex<Vec<String>>>,
        overlay: Option<bool>,
    }

    impl Platform for Fake {
        fn name(&self) -> &'static str {
            "Fake"
        }
        fn online_services(&self) -> bool {
            true
        }
        fn user_name(&self) -> String {
            "me".into()
        }
        fn steam_deck(&self) -> bool {
            false
        }
        fn pump(&mut self) {}
        fn poll_event(&mut self) -> Option<PlatformEvent> {
            self.events.pop_front()
        }
        fn stat(&self, _: &str) -> Option<i32> {
            None
        }
        fn achieved(&self, _: &str) -> bool {
            false
        }
        fn set_stat(&mut self, _: &str, _: i32) {}
        fn unlock(&mut self, _: &str) {}
        fn store_stats(&mut self) {}
        fn set_presence(&mut self, _: &[(&'static str, String)]) {}
        fn clear_presence(&mut self) {}
        fn invite_overlay(&mut self) {
            self.calls.lock().unwrap().push("invite".into());
        }
        fn overlay_enabled(&self) -> Option<bool> {
            self.overlay
        }
        fn workshop_dirs(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn subscribe_workshop(&mut self, _: &[u64]) {}
        fn workshop_pending(&self, _: &[u64]) -> bool {
            false
        }
        fn create_lobby(&mut self, _: u8) {}
        fn join_lobby(&mut self, id: u64) {
            self.calls.lock().unwrap().push(format!("join {id}"));
        }
        fn leave_lobby(&mut self) {}
        fn lobby(&mut self) -> Option<&mut dyn LobbyBackend> {
            None
        }
        fn launch_lobby(&self) -> Option<u64> {
            None
        }
        fn transport(&mut self, _: &[u64]) -> Option<Box<dyn ss_net::Transport>> {
            None
        }
    }

    fn glue(events: &[PlatformEvent]) -> (Glue, Arc<Mutex<Vec<String>>>) {
        let f = Fake { events: events.iter().cloned().collect(), ..Default::default() };
        let calls = f.calls.clone();
        (Glue::new(Box::new(f)), calls)
    }

    fn joins(out: &[Request]) -> Vec<u64> {
        out.iter().filter_map(|r| if let Request::Join(id) = r { Some(*id) } else { None }).collect()
    }

    #[test]
    fn join_game_from_the_overlay_goes_to_the_game_once() {
        let w = World::new(SimConfig::default());
        // Steam reports one "Join Game" click as a lobby join and a rich presence connect.
        let (mut g, calls) = glue(&[PlatformEvent::JoinLobby(42), PlatformEvent::JoinLobby(42)]);
        let mut out = Vec::new();
        g.frame(&w, 0, false, &mut out);
        // The glue doesn't join behind the game's back: the game shows the lobby screen and joins.
        assert_eq!(joins(&out), vec![42, 42]);
        assert!(calls.lock().unwrap().is_empty());
        g.join(42, 7);
        assert!(g.in_lobby());
        assert_eq!(*calls.lock().unwrap(), vec!["join 42".to_string()]);
        // Once joining, the same lobby again is ignored; a different one is offered.
        let f = Fake { events: [PlatformEvent::JoinLobby(42), PlatformEvent::JoinLobby(43)].into(), ..Default::default() };
        let mut g3 = Glue::new(Box::new(f));
        g3.join(42, 7);
        let mut out = Vec::new();
        g3.frame(&w, 0, false, &mut out);
        assert_eq!(joins(&out), vec![43]);
    }

    #[test]
    fn join_requests_wait_for_the_online_match_to_end() {
        let w = World::new(SimConfig::default());
        let (mut g, _) = glue(&[PlatformEvent::JoinLobby(5)]);
        let mut out = Vec::new();
        g.frame(&w, 0, true, &mut out);
        assert!(joins(&out).is_empty());
        assert!(out.iter().any(|r| matches!(r, Request::Toast(t) if t.contains("FINISH"))));
    }

    #[test]
    fn overlay_releases_held_input_and_pauses() {
        let w = World::new(SimConfig::default());
        let (mut g, _) = glue(&[PlatformEvent::Overlay(true)]);
        let mut out = Vec::new();
        g.frame(&w, 0, false, &mut out);
        assert!(g.overlay_active());
        assert!(out.iter().any(|r| matches!(r, Request::ReleaseInput)));
        g.p = Box::new(Fake { events: [PlatformEvent::Overlay(false)].into(), ..Default::default() });
        out.clear();
        g.frame(&w, 0, false, &mut out);
        assert!(!g.overlay_active());
        assert!(out.iter().any(|r| matches!(r, Request::ReleaseInput)));
    }

    #[test]
    fn missing_overlay_is_reported_and_invites_explain_the_fallback() {
        let w = World::new(SimConfig::default());
        let f = Fake { overlay: Some(false), ..Default::default() };
        let calls = f.calls.clone();
        let mut g = Glue::new(Box::new(f));
        g.started -= std::time::Duration::from_secs(super::OVERLAY_CHECK_SECS + 1);
        let mut out = Vec::new();
        g.frame(&w, 0, false, &mut out);
        assert!(out.iter().any(|r| matches!(r, Request::Toast(t) if t.contains("OVERLAY NOT AVAILABLE"))));
        // Checked once only.
        out.clear();
        g.frame(&w, 0, false, &mut out);
        assert!(out.is_empty());
        // No lobby yet: says so instead of opening a dialog.
        assert!(g.invite().is_some());
        assert!(calls.lock().unwrap().is_empty());
    }
}
