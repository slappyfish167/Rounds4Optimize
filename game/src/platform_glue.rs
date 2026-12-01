//! Game-side glue for platform services (Steam or offline): lobby flow, invites,
//! Workshop retry, achievements/stats, rich presence and the overlay pause.

use std::time::Instant;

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
}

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
            last_presence: Instant::now() - std::time::Duration::from_secs(5),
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
    }

    /// Leave / cancel any Steam lobby (back to the menu).
    pub fn leave(&mut self) {
        if self.flow.take().is_some() || self.lobby_line.is_some() {
            self.p.leave_lobby();
        }
        self.lobby_line = None;
        self.workshop_wait = None;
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
    pub fn frame(&mut self, world: &World, me: usize, online: bool, mod_hash: u64, out: &mut Vec<Request>) {
        self.p.pump();
        while let Some(ev) = self.p.poll_event() {
            match ev {
                PlatformEvent::Overlay(on) => self.overlay = on,
                PlatformEvent::JoinLobby(id) => {
                    if online {
                        out.push(Request::Toast("FINISH THIS MATCH FIRST".into()));
                    } else {
                        out.push(Request::Toast("JOINING FRIEND'S LOBBY...".into()));
                        self.join(id, mod_hash);
                    }
                }
                PlatformEvent::LobbyEntered(_) => {
                    if self.flow.as_ref().is_some_and(|f| f.is_host()) && !self.invited {
                        self.invited = true;
                        self.p.invite_overlay();
                    }
                }
                PlatformEvent::LobbyFailed(e) => {
                    self.flow = None;
                    self.lobby_line = None;
                    out.push(Request::Toast(e.to_uppercase()));
                }
                PlatformEvent::WorkshopInstalled(_) => {}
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
            let joinable = self.flow.as_ref().filter(|f| f.is_host()).and_then(|_| self.p.lobby().and_then(|l| l.lobby()));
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
                let hint = if flow.is_host() { "  SHIFT+TAB TO INVITE FRIENDS" } else { "  WAITING FOR THE HOST" };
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
