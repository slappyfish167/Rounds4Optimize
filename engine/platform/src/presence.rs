//! Steam Rich Presence derived from the sim (read-only).
//!
//! Display strings are localization tokens defined in
//! `tools/steam/rich_presence.vdf`; values here fill their `%placeholders%`.

use ss_sim::World;
use ss_sim::world::RoundPhase;

/// Where the player is, for the friends list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// Local match vs bots.
    Practice,
    /// In a lobby, waiting for players.
    Lobby {
        members: usize,
        max: usize,
    },
    Online,
}

/// Rich presence key/values. `lobby` (joinable lobby id) adds a `connect` string so friends can join from the friends list.
pub fn presence(world: &World, me: usize, ctx: Context, lobby: Option<u64>) -> Vec<(&'static str, String)> {
    let mut v = Vec::with_capacity(8);
    let my = world.players.get(me).map_or(0, |p| p.score);
    let best_other = world.players.iter().enumerate().filter(|(i, _)| *i != me).map(|(_, p)| p.score).max().unwrap_or(0);
    let status = match (ctx, world.phase) {
        (Context::Lobby { members, max }, _) => {
            v.push(("members", members.to_string()));
            v.push(("max", max.to_string()));
            "#Status_Lobby"
        }
        (_, RoundPhase::Picking(_)) => "#Status_Picking",
        (_, RoundPhase::Voting(_)) => "#Status_Voting",
        (Context::Practice, _) => "#Status_Practice",
        (Context::Online, _) => "#Status_Online",
    };
    v.push(("steam_display", status.to_string()));
    v.push(("round", world.round.to_string()));
    v.push(("score", format!("{my}-{best_other}")));
    if let Some(id) = lobby {
        v.push(("connect", format!("+connect_lobby {id}")));
        v.push(("steam_player_group", id.to_string()));
        v.push(("steam_player_group_size", world.players.len().to_string()));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss_sim::SimConfig;

    #[test]
    fn tokens_exist_in_the_localization_file() {
        let vdf = include_str!("../../../tools/steam/rich_presence.vdf");
        let w = World::new(SimConfig::default());
        for ctx in [Context::Practice, Context::Online, Context::Lobby { members: 1, max: 2 }] {
            let p = presence(&w, 0, ctx, Some(5));
            let token = &p.iter().find(|(k, _)| *k == "steam_display").unwrap().1;
            assert!(vdf.contains(&format!("\"{token}\"")), "{token} missing from rich_presence.vdf");
            assert!(p.iter().any(|(k, v)| *k == "connect" && v == "+connect_lobby 5"));
        }
        for t in ["#Status_Picking", "#Status_Voting"] {
            assert!(vdf.contains(t));
        }
    }
}
