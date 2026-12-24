//! Host-authoritative match setup over a platform lobby (Steam matchmaking
//! lobbies), independent of the backend so it can be tested in memory.
//!
//! Lobby data written by the host:
//!
//! | key | value |
//! |---|---|
//! | `game` | `stackshot` |
//! | `sim` | sim version |
//! | `mods` | mod-set hash (hex) |
//! | `workshop` | comma-separated Workshop ids of the host's mods (so joiners can subscribe) |
//! | `seed`, `players`, `delay`, `map`, `check` | match setup; `check` = initial state checksum (hex) |
//! | `rules` | the host's `Ruleset`, fixed-size encoding as hex |
//! | `roster` | comma-separated member ids in player order (written at start) |
//! | `start` | `1` once the roster is final |
//!
//! Member data `look` (hex) carries each player's cosmetic character look; it is
//! read for the roster at start and never enters the sim or its checksum.
//!
//! Each client verifies sim version, mod hash and the initial-state checksum,
//! then sets its member data `ready=1` (or `ready=refused` and leaves).

use ss_net::lobby::{MAX_RELAY_PLAYERS, Route, SIM_VERSION, Setup, check_players};
use ss_sim::ruleset::Ruleset;

fn rules_hex(r: &Ruleset) -> String {
    r.encode().iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_rules(s: Option<String>) -> Result<Ruleset, String> {
    let s = s.ok_or("the host sent no match rules")?;
    let s = s.trim();
    if !s.is_ascii() || s.len() % 2 != 0 {
        return Err("the host's match rules are malformed".into());
    }
    let bytes: Option<Vec<u8>> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect();
    let bytes = bytes.ok_or("the host's match rules are malformed")?;
    Ruleset::decode(&bytes).map_err(|e| format!("cannot read the host's match rules ({e}): update the game"))
}

/// What a lobby backend must provide (Steam, or an in-memory fake in tests).
pub trait LobbyBackend {
    fn me(&self) -> u64;
    /// The lobby we are in (None while creating / joining / after leaving).
    fn lobby(&self) -> Option<u64>;
    fn owner(&self) -> Option<u64>;
    fn members(&self) -> Vec<u64>;
    fn data(&self, key: &str) -> Option<String>;
    fn member_data(&self, member: u64, key: &str) -> Option<String>;
    fn set_data(&mut self, key: &str, value: &str);
    fn set_member_data(&mut self, key: &str, value: &str);
    fn set_joinable(&mut self, joinable: bool);
    fn leave(&mut self);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowStatus {
    /// Creating / joining the lobby.
    Connecting,
    /// In the lobby, waiting for players (host) or for the start (client).
    Waiting { members: usize, needed: usize },
    /// Client: build the world from this setup and call [`LobbyFlow::confirm`] with its checksum.
    NeedsCheck(Setup),
    /// Begin the match: player order (member ids) and our index.
    Started { roster: Vec<u64>, me: u8, setup: Setup },
    /// We cannot play in this lobby. `workshop` lists the host's Workshop mods
    /// (subscribe to them, reload mods, and retry).
    Refused { reason: String, workshop: Vec<u64> },
}

enum Role {
    Host(Setup),
    Client,
}

pub struct LobbyFlow {
    role: Role,
    mod_hash: u64,
    workshop: Vec<u64>,
    published: bool,
    asked: bool,
    confirmed: bool,
    done: bool,
    /// Our cosmetic look as hex (member data `look`), published once.
    look: String,
    look_sent: bool,
}

/// Longest look blob read back from member data (bytes).
const MAX_LOOK: usize = 150;

fn parse_hex(s: Option<String>) -> Option<u64> {
    u64::from_str_radix(s?.trim(), 16).ok()
}

fn parse_ids(s: &str) -> Vec<u64> {
    s.split(',').filter_map(|v| v.trim().parse().ok()).collect()
}

impl LobbyFlow {
    /// Host: `setup.initial_checksum` must already be set.
    pub fn host(setup: Setup, mod_hash: u64, workshop: Vec<u64>) -> Self {
        Self {
            role: Role::Host(setup),
            mod_hash,
            workshop,
            published: false,
            asked: false,
            confirmed: false,
            done: false,
            look: String::new(),
            look_sent: false,
        }
    }

    pub fn client(mod_hash: u64) -> Self {
        Self {
            role: Role::Client,
            mod_hash,
            workshop: Vec::new(),
            published: false,
            asked: false,
            confirmed: false,
            done: false,
            look: String::new(),
            look_sent: false,
        }
    }

    /// Our cosmetic look blob (published as member data once we are in the lobby).
    pub fn with_look(mut self, look: &[u8]) -> Self {
        self.look = if look.len() <= MAX_LOOK { look.iter().map(|b| format!("{b:02x}")).collect() } else { String::new() };
        self
    }

    /// Every roster member's look blob, in player order (empty = none / malformed).
    pub fn looks(lobby: &dyn LobbyBackend, roster: &[u64]) -> Vec<Vec<u8>> {
        roster
            .iter()
            .map(|&m| {
                let s = lobby.member_data(m, "look").unwrap_or_default();
                let s = s.trim();
                if !s.is_ascii() || s.len() % 2 != 0 || s.len() > MAX_LOOK * 2 {
                    return Vec::new();
                }
                (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect::<Option<Vec<u8>>>().unwrap_or_default()
            })
            .collect()
    }

    pub fn is_host(&self) -> bool {
        matches!(self.role, Role::Host(_))
    }

    /// Client: report the checksum of the world built from the [`FlowStatus::NeedsCheck`] setup.
    pub fn confirm(&mut self, lobby: &mut dyn LobbyBackend, checksum: u64) -> Result<(), String> {
        let expect = parse_hex(lobby.data("check")).unwrap_or(0);
        if expect != checksum {
            lobby.set_member_data("ready", "refused");
            lobby.leave();
            self.done = true;
            return Err(format!(
                "initial state mismatch (host {expect:016x}, ours {checksum:016x}): different map, rules, cards, mods or build"
            ));
        }
        self.confirmed = true;
        lobby.set_member_data("ready", "1");
        Ok(())
    }

    pub fn poll(&mut self, lobby: &mut dyn LobbyBackend) -> FlowStatus {
        if lobby.lobby().is_none() {
            return FlowStatus::Connecting;
        }
        if !self.look_sent {
            self.look_sent = true;
            if !self.look.is_empty() {
                lobby.set_member_data("look", &self.look);
            }
        }
        match &self.role {
            Role::Host(setup) => {
                let setup = setup.clone();
                self.poll_host(lobby, setup)
            }
            Role::Client => self.poll_client(lobby),
        }
    }

    fn poll_host(&mut self, lobby: &mut dyn LobbyBackend, setup: Setup) -> FlowStatus {
        if let Err(reason) = check_players(setup.players, Route::SteamRelay) {
            lobby.leave();
            return FlowStatus::Refused { reason, workshop: Vec::new() };
        }
        let needed = setup.players as usize;
        if !self.published {
            self.published = true;
            let ws: Vec<String> = self.workshop.iter().map(|w| w.to_string()).collect();
            for (k, v) in [
                ("game", "stackshot".to_string()),
                ("sim", SIM_VERSION.to_string()),
                ("mods", format!("{:016x}", self.mod_hash)),
                ("workshop", ws.join(",")),
                ("seed", setup.seed.to_string()),
                ("players", setup.players.to_string()),
                ("delay", setup.input_delay.to_string()),
                ("map", setup.map.clone()),
                ("check", format!("{:016x}", setup.initial_checksum)),
                ("rules", rules_hex(&setup.ruleset)),
                ("cards", setup.card_filter.to_text()),
            ] {
                lobby.set_data(k, &v);
            }
            lobby.set_member_data("ready", "1");
        }
        if let Some(roster) = lobby.data("roster").filter(|_| lobby.data("start").as_deref() == Some("1")) {
            let roster = parse_ids(&roster);
            return FlowStatus::Started { roster, me: 0, setup };
        }
        let me = lobby.me();
        let mut members = lobby.members();
        members.retain(|&m| m != me);
        let ready: Vec<u64> = members.iter().copied().filter(|&m| lobby.member_data(m, "ready").as_deref() == Some("1")).collect();
        if members.len() + 1 >= needed && ready.len() + 1 >= needed {
            // Owner first, then by id: everyone gets the same order from the lobby data.
            let mut others = ready;
            others.sort_unstable();
            others.truncate(needed - 1);
            let roster: Vec<u64> = std::iter::once(me).chain(others).collect();
            let csv: Vec<String> = roster.iter().map(|r| r.to_string()).collect();
            lobby.set_data("roster", &csv.join(","));
            lobby.set_data("start", "1");
            lobby.set_joinable(false);
            return FlowStatus::Started { roster, me: 0, setup };
        }
        FlowStatus::Waiting { members: members.len() + 1, needed }
    }

    fn poll_client(&mut self, lobby: &mut dyn LobbyBackend) -> FlowStatus {
        if self.done {
            return FlowStatus::Refused { reason: "left the lobby".into(), workshop: Vec::new() };
        }
        // Lobby data arrives asynchronously after joining.
        if lobby.data("game").as_deref() != Some("stackshot") {
            return FlowStatus::Connecting;
        }
        let workshop = lobby.data("workshop").map(|w| parse_ids(&w)).unwrap_or_default();
        let sim: u32 = lobby.data("sim").and_then(|s| s.parse().ok()).unwrap_or(0);
        let refuse = |lobby: &mut dyn LobbyBackend, reason: String, workshop: Vec<u64>| {
            lobby.set_member_data("ready", "refused");
            lobby.leave();
            FlowStatus::Refused { reason, workshop }
        };
        if sim != SIM_VERSION {
            self.done = true;
            return refuse(lobby, format!("game version mismatch (host sim v{sim}, ours v{SIM_VERSION}): update the game"), Vec::new());
        }
        let players: u8 = lobby.data("players").and_then(|s| s.parse().ok()).unwrap_or(0);
        if let Err(why) = check_players(players, Route::SteamRelay) {
            self.done = true;
            return refuse(lobby, format!("host's match is not playable here: {why}"), Vec::new());
        }
        let theirs = parse_hex(lobby.data("mods")).unwrap_or(0);
        if theirs != self.mod_hash {
            self.done = true;
            return refuse(
                lobby,
                format!("mod set mismatch (host {theirs:016x}, ours {:016x}): install the host's mods", self.mod_hash),
                workshop,
            );
        }
        let setup = match self.setup(lobby) {
            Ok(s) => s,
            Err(why) => {
                self.done = true;
                return refuse(lobby, why, Vec::new());
            }
        };
        let me = lobby.me();
        if lobby.data("start").as_deref() == Some("1")
            && let Some(r) = lobby.data("roster")
        {
            let roster = parse_ids(&r);
            return match roster.iter().position(|&m| m == me) {
                Some(i) if self.confirmed => {
                    self.done = true;
                    FlowStatus::Started { roster, me: i as u8, setup }
                }
                _ => {
                    self.done = true;
                    lobby.leave();
                    FlowStatus::Refused { reason: "the match started without us".into(), workshop: Vec::new() }
                }
            };
        }
        if !self.asked {
            self.asked = true;
            return FlowStatus::NeedsCheck(setup);
        }
        let needed: usize = lobby.data("players").and_then(|p| p.parse().ok()).unwrap_or(2);
        FlowStatus::Waiting { members: lobby.members().len(), needed }
    }

    fn setup(&self, lobby: &dyn LobbyBackend) -> Result<Setup, String> {
        Ok(Setup {
            seed: lobby.data("seed").and_then(|s| s.parse().ok()).unwrap_or(0),
            players: lobby.data("players").and_then(|s| s.parse().ok()).unwrap_or(2u8).clamp(2, MAX_RELAY_PLAYERS),
            input_delay: lobby.data("delay").and_then(|s| s.parse().ok()).unwrap_or(3u32).min(12),
            map: lobby.data("map").unwrap_or_else(|| "Foundry".into()),
            ruleset: parse_rules(lobby.data("rules"))?,
            initial_checksum: parse_hex(lobby.data("check")).unwrap_or(0),
            // Malformed or missing: no filter (the initial-state check then refuses a mismatch).
            card_filter: lobby.data("cards").and_then(|c| ss_sim::CardFilter::from_text(&c)).unwrap_or_default(),
        })
    }
}

// ------------------------------------------------------------------ in-memory

/// An in-memory lobby for tests and offline development.
pub mod mem {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use super::LobbyBackend;

    #[derive(Default)]
    pub struct Shared {
        pub members: Vec<u64>,
        pub data: BTreeMap<String, String>,
        pub member_data: BTreeMap<(u64, String), String>,
        pub joinable: bool,
    }

    #[derive(Clone)]
    pub struct MemLobby {
        pub shared: Rc<RefCell<Shared>>,
        pub me: u64,
        pub joined: bool,
    }

    impl MemLobby {
        pub fn create(me: u64) -> Self {
            let shared = Rc::new(RefCell::new(Shared { members: vec![me], joinable: true, ..Default::default() }));
            Self { shared, me, joined: true }
        }
        pub fn join(&self, me: u64) -> Self {
            let mut s = self.shared.borrow_mut();
            if s.joinable && !s.members.contains(&me) {
                s.members.push(me);
            }
            Self { shared: self.shared.clone(), me, joined: s.members.contains(&me) }
        }
    }

    impl LobbyBackend for MemLobby {
        fn me(&self) -> u64 {
            self.me
        }
        fn lobby(&self) -> Option<u64> {
            self.joined.then_some(1)
        }
        fn owner(&self) -> Option<u64> {
            self.shared.borrow().members.first().copied()
        }
        fn members(&self) -> Vec<u64> {
            self.shared.borrow().members.clone()
        }
        fn data(&self, key: &str) -> Option<String> {
            self.shared.borrow().data.get(key).cloned()
        }
        fn member_data(&self, member: u64, key: &str) -> Option<String> {
            self.shared.borrow().member_data.get(&(member, key.to_string())).cloned()
        }
        fn set_data(&mut self, key: &str, value: &str) {
            if self.owner() == Some(self.me) {
                self.shared.borrow_mut().data.insert(key.into(), value.into());
            }
        }
        fn set_member_data(&mut self, key: &str, value: &str) {
            self.shared.borrow_mut().member_data.insert((self.me, key.into()), value.into());
        }
        fn set_joinable(&mut self, joinable: bool) {
            self.shared.borrow_mut().joinable = joinable;
        }
        fn leave(&mut self) {
            self.shared.borrow_mut().members.retain(|&m| m != self.me);
            self.joined = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mem::MemLobby;
    use super::*;

    fn setup(players: u8) -> Setup {
        let ruleset = Ruleset { rounds_to_win: 7, ..Ruleset::preset(ss_sim::ruleset::Mode::Teams) };
        Setup {
            seed: 42,
            players,
            input_delay: 3,
            map: "Foundry".into(),
            ruleset,
            initial_checksum: 0xABCD,
            card_filter: Default::default(),
        }
    }

    #[test]
    fn rules_hex_round_trips_and_garbage_is_refused() {
        let r = setup(2).ruleset;
        assert_eq!(parse_rules(Some(rules_hex(&r))), Ok(r));
        assert!(parse_rules(None).is_err());
        assert!(parse_rules(Some("zz".into())).is_err());
        assert!(parse_rules(Some("é1".into())).is_err());
        assert!(parse_rules(Some("00".repeat(ss_sim::ruleset::RULESET_BYTES))).unwrap_err().contains("version"));
    }

    #[test]
    fn unreadable_rules_refuse_the_join() {
        let mut h = MemLobby::create(1);
        LobbyFlow::host(setup(2), 5, vec![]).poll(&mut h);
        h.shared.borrow_mut().data.insert("rules".into(), "abc".into());
        let mut c = h.join(2);
        let FlowStatus::Refused { reason, .. } = LobbyFlow::client(5).poll(&mut c) else { panic!() };
        assert!(reason.contains("match rules"), "{reason}");
    }

    #[test]
    fn card_filter_reaches_the_client() {
        let mut s = setup(2);
        s.card_filter.set_group(ss_sim::card_filter::CardGroup::Class(ss_sim::cards::CardClass::Pyromancer), false);
        s.card_filter.set_card("core:berserker", false);
        let mut h = MemLobby::create(100);
        LobbyFlow::host(s.clone(), 7, vec![]).poll(&mut h);
        let mut c = h.join(55);
        let FlowStatus::NeedsCheck(got) = LobbyFlow::client(7).poll(&mut c) else { panic!() };
        // Ids arrive hashed; both resolve to the same cards.
        let (mut a, mut b) = (ss_sim::cards::CardPool::builtin(), ss_sim::cards::CardPool::builtin());
        a.set_filter(s.card_filter);
        b.set_filter(got.card_filter.clone());
        assert_eq!(a.filter_digest(), b.filter_digest());
        assert!(
            !got.card_filter.group_enabled(ss_sim::card_filter::CardGroup::Class(ss_sim::cards::CardClass::Pyromancer))
                && got.card_filter.card_listed("core:berserker")
        );
    }

    #[test]
    fn looks_are_read_back_in_roster_order() {
        let mut h = MemLobby::create(100);
        let _ = LobbyFlow::host(setup(2), 7, vec![]).with_look(&[1, 2, 3]).poll(&mut h);
        let mut c = h.join(55);
        let _ = LobbyFlow::client(7).with_look(&[9, 9]).poll(&mut c);
        // A garbage entry reads as no look.
        h.shared.borrow_mut().member_data.insert((77, "look".into()), "zz".into());
        assert_eq!(LobbyFlow::looks(&h, &[100, 55, 77, 999]), vec![vec![1, 2, 3], vec![9, 9], vec![], vec![]]);
    }

    #[test]
    fn two_players_start_with_the_same_roster() {
        let mut h = MemLobby::create(100);
        let mut host = LobbyFlow::host(setup(2), 7, vec![]);
        assert_eq!(host.poll(&mut h), FlowStatus::Waiting { members: 1, needed: 2 });
        let mut c = h.join(55);
        let mut client = LobbyFlow::client(7);
        let FlowStatus::NeedsCheck(s) = client.poll(&mut c) else { panic!() };
        assert_eq!(s, setup(2));
        // Not ready yet: host keeps waiting.
        assert!(matches!(host.poll(&mut h), FlowStatus::Waiting { .. }));
        client.confirm(&mut c, 0xABCD).unwrap();
        let FlowStatus::Started { roster, me, .. } = host.poll(&mut h) else { panic!() };
        assert_eq!((roster.clone(), me), (vec![100, 55], 0));
        let FlowStatus::Started { roster: r2, me: m2, setup: s2 } = client.poll(&mut c) else { panic!() };
        assert_eq!((r2, m2), (roster, 1));
        assert_eq!(s2, setup(2));
        assert!(!h.shared.borrow().joinable, "lobby closed once started");
    }

    #[test]
    fn four_players_order_is_deterministic() {
        let mut h = MemLobby::create(9);
        let mut host = LobbyFlow::host(setup(4), 1, vec![]);
        host.poll(&mut h);
        let mut clients: Vec<(MemLobby, LobbyFlow)> = [30u64, 10, 20].iter().map(|&id| (h.join(id), LobbyFlow::client(1))).collect();
        for (l, f) in clients.iter_mut() {
            assert!(matches!(f.poll(l), FlowStatus::NeedsCheck(_)));
            f.confirm(l, 0xABCD).unwrap();
        }
        let FlowStatus::Started { roster, .. } = host.poll(&mut h) else { panic!() };
        assert_eq!(roster, vec![9, 10, 20, 30]);
        for (l, f) in clients.iter_mut() {
            let FlowStatus::Started { me, .. } = f.poll(l) else { panic!() };
            assert_eq!(roster[me as usize], l.me);
        }
    }

    #[test]
    fn sixteen_players_start_and_seventeen_are_refused() {
        let mut h = MemLobby::create(1000);
        let mut host = LobbyFlow::host(setup(16), 1, vec![]);
        host.poll(&mut h);
        let mut clients: Vec<(MemLobby, LobbyFlow)> = (1..16u64).map(|id| (h.join(id), LobbyFlow::client(1))).collect();
        for (l, f) in clients.iter_mut() {
            let FlowStatus::NeedsCheck(s) = f.poll(l) else { panic!() };
            assert_eq!(s.players, 16);
            f.confirm(l, 0xABCD).unwrap();
        }
        let FlowStatus::Started { roster, .. } = host.poll(&mut h) else { panic!() };
        assert_eq!(roster.len(), 16);
        for (l, f) in clients.iter_mut() {
            let FlowStatus::Started { me, .. } = f.poll(l) else { panic!() };
            assert_eq!(roster[me as usize], l.me);
        }

        let mut h = MemLobby::create(1);
        let FlowStatus::Refused { reason, .. } = LobbyFlow::host(setup(17), 1, vec![]).poll(&mut h) else { panic!() };
        assert!(reason.contains("Steam matches allow 2 to 16 players, not 17"), "{reason}");
        // A client refuses a lobby advertising an impossible roster.
        let mut h = MemLobby::create(1);
        LobbyFlow::host(setup(4), 1, vec![]).poll(&mut h);
        h.shared.borrow_mut().data.insert("players".into(), "40".into());
        let mut c = h.join(2);
        let FlowStatus::Refused { reason, .. } = LobbyFlow::client(1).poll(&mut c) else { panic!() };
        assert!(reason.contains("not 40"), "{reason}");
    }

    #[test]
    fn mismatched_mods_refuse_and_point_at_workshop_items() {
        let mut h = MemLobby::create(1);
        let mut host = LobbyFlow::host(setup(2), 0xAAAA, vec![3_000_001, 3_000_002]);
        host.poll(&mut h);
        let mut c = h.join(2);
        let mut client = LobbyFlow::client(0xBBBB);
        let FlowStatus::Refused { reason, workshop } = client.poll(&mut c) else { panic!() };
        assert!(reason.contains("mod set mismatch"), "{reason}");
        assert_eq!(workshop, vec![3_000_001, 3_000_002]);
        assert_eq!(h.members(), vec![1], "refused client left");
    }

    #[test]
    fn initial_state_mismatch_is_refused() {
        let mut h = MemLobby::create(1);
        LobbyFlow::host(setup(2), 5, vec![]).poll(&mut h);
        let mut c = h.join(2);
        let mut client = LobbyFlow::client(5);
        assert!(matches!(client.poll(&mut c), FlowStatus::NeedsCheck(_)));
        assert!(client.confirm(&mut c, 0x1234).unwrap_err().contains("initial state mismatch"));
        assert!(matches!(client.poll(&mut c), FlowStatus::Connecting | FlowStatus::Refused { .. }));
    }
}
