//! Game-side sound cues the sim doesn't emit as visual events: round start /
//! win jingles, match win, card-pick and vote cursor ticks. They are read from
//! the world's phase (cosmetic, read-only), so they work the same offline, in
//! netplay and in the attract-mode demo behind the menu.

use ss_audio::{Audio, SoundId};
use ss_sim::world::RoundPhase;
use ss_sim::{MAX_PLAYERS, World};

#[derive(Default)]
pub struct Cues {
    last: Option<Key>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Fighting(u32),
    Ending(u32),
    Picking { round: u32, picker: u8, cursor: u8, chosen: bool },
    Voting { round: u32, cursors: [u8; MAX_PLAYERS], votes: [u8; MAX_PLAYERS], result: bool },
    MatchOver,
}

impl Cues {
    #[allow(dead_code)] // used by the front end (next increment)
    pub fn reset(&mut self) {
        self.last = None;
    }

    pub fn observe(&mut self, world: &World, audio: &mut Audio) {
        let key = match world.phase {
            RoundPhase::Fighting => Key::Fighting(world.round),
            RoundPhase::Ending { .. } => Key::Ending(world.round),
            RoundPhase::Picking(ps) => {
                Key::Picking { round: world.round, picker: ps.picker, cursor: ps.cursor, chosen: ps.chosen.is_some() }
            }
            RoundPhase::Voting(vs) => Key::Voting { round: world.round, cursors: vs.cursors, votes: vs.votes, result: vs.result.is_some() },
            RoundPhase::MatchOver { .. } => Key::MatchOver,
        };
        let Some(prev) = self.last.replace(key) else { return };
        if prev == key {
            return;
        }
        match (prev, key) {
            (_, Key::Fighting(r)) if prev != Key::Fighting(r) => audio.ui(SoundId::RoundStart),
            (_, Key::Ending(_)) => audio.ui(SoundId::RoundWin),
            (_, Key::MatchOver) => audio.ui(SoundId::MatchWin),
            (Key::Picking { round, picker, cursor, chosen: false }, Key::Picking { round: r2, picker: p2, cursor: c2, chosen })
                if round == r2 && picker == p2 =>
            {
                if chosen {
                    audio.ui(SoundId::CardPick);
                } else if cursor != c2 {
                    audio.ui(SoundId::UiMove);
                }
            }
            (Key::Voting { round, cursors, votes, result: false }, Key::Voting { round: r2, cursors: c2, votes: v2, result })
                if round == r2 =>
            {
                if result {
                    audio.ui(SoundId::CardPick);
                } else if votes != v2 {
                    audio.ui(SoundId::UiConfirm);
                } else if cursors != c2 {
                    audio.ui(SoundId::UiMove);
                }
            }
            _ => {}
        }
    }
}
