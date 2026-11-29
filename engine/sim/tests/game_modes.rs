//! King of the Hill, Hot Potato, Survival and Last Stand: the rules of each
//! mode, full bot matches, determinism across thread counts and rollback.

use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::ruleset::{Mode, Ruleset};
use ss_sim::world::{NO_SIDE, RoundPhase, Snapshot, Winner};
use ss_sim::{PlayerInput, SimConfig, World};

const IDLE: PlayerInput = PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 };

fn world(mode: Mode, players: u8, edit: impl FnOnce(&mut Ruleset)) -> World {
    let mut ruleset = Ruleset::preset(mode);
    edit(&mut ruleset);
    World::new(SimConfig { seed: 42, players, ruleset, ..Default::default() })
}

fn idle(w: &mut World, ticks: usize) {
    let inputs = vec![IDLE; w.humans as usize];
    for _ in 0..ticks {
        w.step(&inputs);
        w.visuals.clear();
    }
}

/// Bots for the lobby players (the sim drives the horde itself).
fn bots(w: &mut World, ticks: usize, seed: u64, mut each: impl FnMut(&World)) {
    let n = w.humans as usize;
    let mut b: Vec<Bot> = (0..n).map(|i| Bot::new(seed + i as u64)).collect();
    let mut inputs = vec![IDLE; n];
    for _ in 0..ticks {
        for (i, bot) in b.iter_mut().enumerate() {
            inputs[i] = bot.think(w, i);
        }
        w.step(&inputs);
        w.visuals.clear();
        each(w);
    }
}

fn round_result(w: &World) -> Option<Winner> {
    match w.phase {
        RoundPhase::Ending { winner, .. } | RoundPhase::MatchOver { winner, .. } => Some(winner),
        _ => None,
    }
}

/// Park every player somewhere quiet (no gravity / movement surprises), alive.
fn park(w: &mut World, i: usize, pos: Vec2) {
    let p = &mut w.players[i];
    p.pos = pos;
    p.prev = pos;
    p.vel = Vec2::ZERO;
}

// ------------------------------------------------------------------ every mode

#[test]
fn every_mode_plays_to_a_match_result_with_bots() {
    for &mode in &[Mode::Hill, Mode::Potato, Mode::Survival, Mode::LastStand] {
        for players in [2u8, 4] {
            let mut w = world(mode, players, |r| r.rounds_to_win = 2);
            let mut over = None;
            bots(&mut w, 120 * 60 * 20, 9, |w| {
                if over.is_none()
                    && let RoundPhase::MatchOver { winner, .. } = w.phase
                {
                    over = Some(winner);
                }
            });
            let winner = over.unwrap_or_else(|| panic!("{mode:?} with {players} players never finished (round {})", w.round));
            assert_ne!(winner, Winner::Draw, "{mode:?}: a match always has a winner");
        }
    }
}

#[test]
fn modes_are_identical_on_one_and_four_threads() {
    let run = |mode: Mode, threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut w = world(mode, 4, |_| {});
            let mut sums = Vec::new();
            bots(&mut w, 4000, 3, |w| sums.push(w.checksum()));
            sums
        })
    };
    for &mode in &[Mode::Hill, Mode::Potato, Mode::Survival, Mode::LastStand] {
        let (a, b) = (run(mode, 1), run(mode, 4));
        for (t, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(x, y, "{mode:?}: desync at tick {t}");
        }
    }
}

/// Save, run on, load, re-run: the replay must match the straight run (mode
/// state, horde brains and per-round loans are all in the snapshot).
#[test]
fn rollback_resimulates_every_mode_exactly() {
    for &mode in &[Mode::Hill, Mode::Potato, Mode::Survival, Mode::LastStand] {
        let mut w = world(mode, 4, |_| {});
        let n = w.humans as usize;
        let mut b: Vec<Bot> = (0..n).map(|i| Bot::new(70 + i as u64)).collect();
        let mut record: Vec<Vec<PlayerInput>> = Vec::new();
        let mut snap = Snapshot::new();
        let mut straight = Vec::new();
        for t in 0..6000 {
            if t == 2500 {
                w.save(&mut snap);
            }
            let inputs: Vec<PlayerInput> = (0..n).map(|i| b[i].think(&w, i)).collect();
            w.step(&inputs);
            w.visuals.clear();
            if t >= 2500 {
                record.push(inputs);
                straight.push(w.checksum());
            }
        }
        w.load(&snap);
        for (k, inputs) in record.iter().enumerate() {
            w.step(inputs);
            w.visuals.clear();
            assert_eq!(w.checksum(), straight[k], "{mode:?}: re-simulation diverged {k} ticks after the snapshot");
        }
    }
}

#[test]
fn classic_and_teams_have_no_mode_state() {
    for mode in [Mode::Classic, Mode::Teams] {
        let w = world(mode, 4, |_| {});
        assert!(!w.mode_active());
        assert_eq!(w.players.len(), 4);
        assert!(!w.mode.zone.active());
    }
}

// ------------------------------------------------------------------ King of the Hill

#[test]
fn hill_alone_in_the_zone_captures_and_wins() {
    let mut w = world(Mode::Hill, 2, |r| {
        r.hill.capture_secs_to_win = 5;
        r.hill.zone_move_secs = 0;
        r.round_time_secs = 0;
    });
    let zone = w.mode.zone;
    assert!(zone.active());
    assert_eq!(zone.pos, w.map.zones[0], "starts on the most central spot");
    let away = w.map.spawns[1];
    for t in 0..(5 * 120 + 20) {
        park(&mut w, 0, zone.pos);
        park(&mut w, 1, away);
        idle(&mut w, 1);
        if round_result(&w).is_some() {
            assert!(t >= 5 * 120 - 2, "won too early ({t} ticks)");
            break;
        }
    }
    assert_eq!(round_result(&w), Some(Winner::Player(0)));
    assert!(w.mode.points[0] >= 5.0 && w.mode.points[1] == 0.0);
}

#[test]
fn hill_contested_zone_scores_for_nobody_and_respawns_keep_the_round_going() {
    let mut w = world(Mode::Hill, 2, |r| {
        r.hill.zone_move_secs = 0;
        r.round_time_secs = 0;
    });
    let zone = w.mode.zone.pos;
    for _ in 0..240 {
        park(&mut w, 0, zone);
        park(&mut w, 1, zone + Vec2::new(0.5, 0.0));
        idle(&mut w, 1);
    }
    assert_eq!(w.mode.points, [0.0; 16], "contested: no progress");
    // A dead player respawns (no teammate needed), so the round doesn't end.
    w.players[1].hp = 0.0;
    w.players[1].alive = false;
    w.players[1].respawn_timer = 1.0;
    idle(&mut w, 60);
    assert!(round_result(&w).is_none(), "respawning players keep their side in the round");
    idle(&mut w, 120);
    assert!(w.players[1].alive, "respawned");
}

#[test]
fn hill_zone_moves_and_the_timer_rewards_the_most_capture() {
    let mut w = world(Mode::Hill, 2, |r| {
        r.hill.zone_move_secs = 2;
        r.hill.capture_secs_to_win = 600;
        r.round_time_secs = 15;
    });
    let first = w.mode.zone.pos;
    idle(&mut w, 2 * 120 + 2);
    assert_ne!(w.mode.zone.pos, first, "the zone moved to the next spot");
    assert_eq!(w.mode.zone.pos, w.map.zones[1]);
    // Player 1 holds whatever spot is current until the timer ends the round.
    while round_result(&w).is_none() {
        let z = w.mode.zone.pos;
        park(&mut w, 1, z);
        let s0 = w.map.spawns[0];
        park(&mut w, 0, s0);
        idle(&mut w, 1);
    }
    assert_eq!(round_result(&w), Some(Winner::Player(1)));
}

// ------------------------------------------------------------------ Hot Potato

#[test]
fn potato_deals_bombs_and_a_hit_passes_one_with_a_shorter_fuse() {
    let mut w = world(Mode::Potato, 5, |_| {});
    let carriers: Vec<usize> = (0..5).filter(|&i| w.bomb_fuse(i).is_some()).collect();
    assert_eq!(carriers.len(), 2, "one bomb per 4 players, rounded up");
    let from = carriers[0];
    let to = (0..5).find(|i| !carriers.contains(i)).unwrap();
    let fuse_len = w.mode.fuse_len[from];
    // A bullet from the carrier hits a non-carrier.
    let at = w.players[to].pos;
    let arch = ss_sim::world::player_arch(from);
    let a = w.archetypes[arch as usize].clone();
    w.projectiles.spawn(&a, arch, from as u8, 0, at + Vec2::new(-0.6, 0.0), Vec2::new(40.0, 0.0));
    idle(&mut w, 3);
    assert!(w.bomb_fuse(from).is_none(), "passed on");
    let f = w.bomb_fuse(to).expect("the victim carries it now");
    let shrunk = fuse_len * (1.0 - w.ruleset.potato.fuse_shrink_on_pass_pct as f32 / 100.0);
    assert!((f - shrunk).abs() < 0.05, "fuse reset to the shrunk length ({f} vs {shrunk})");
    assert!(w.mode.pass_lock[from] > 0.0, "can't get it straight back");
    // The carrier is faster.
    assert!(w.players[to].tuning.run_speed > w.players[from].tuning.run_speed);
}

#[test]
fn potato_fuse_kills_the_carrier_and_a_new_bomb_is_dealt() {
    let mut w = world(Mode::Potato, 3, |r| r.potato.fuse_secs = 3);
    let carrier = (0..3).find(|&i| w.bomb_fuse(i).is_some()).unwrap();
    // Spread everyone out so only the carrier is caught in the blast.
    for i in 0..3 {
        let s = w.map.spawns[i];
        park(&mut w, i, s);
    }
    idle(&mut w, 3 * 120 + 5);
    assert!(!w.players[carrier].alive, "the fuse ran out");
    let carriers = (0..3).filter(|&i| w.bomb_fuse(i).is_some()).count();
    assert_eq!(carriers, 1, "a fresh bomb went to a survivor");
    idle(&mut w, 3 * 120 + 5);
    assert!(round_result(&w).is_some(), "last survivor wins");
}

// ------------------------------------------------------------------ Survival

#[test]
fn survival_adds_a_sleeping_horde_that_never_drafts_or_votes() {
    let w = world(Mode::Survival, 3, |_| {});
    assert_eq!(w.humans, 3);
    assert_eq!(w.players.len(), 3 + ss_sim::world::MAX_HORDE);
    for i in 0..3 {
        assert!(w.players[i].alive && w.players[i].team == 0);
    }
    for i in w.npc_range() {
        assert!(!w.players[i].alive && w.players[i].team == 1 && w.is_npc(i));
    }
    assert_eq!(w.mode.wave, 1);
    assert_eq!(w.mode.lives, w.ruleset.survival.lives);
}

#[test]
fn survival_waves_spawn_scale_and_clear() {
    let mut w = world(Mode::Survival, 2, |r| {
        r.survival.bots_first_wave = 2;
        r.survival.bots_per_wave = 1;
    });
    idle(&mut w, (ss_sim::world::WAVE_DELAY_TICKS + 2) as usize);
    let alive: Vec<usize> = w.npc_range().filter(|&i| w.players[i].alive).collect();
    assert_eq!(alive.len(), 2 + 2 / 2, "first wave: bots_first_wave + humans / 2");
    let hp1 = w.players[alive[0]].max_hp;
    // Clear the wave; the next one is bigger and tougher.
    for &i in &alive {
        w.players[i].hp = 0.0;
        w.players[i].alive = false;
    }
    w.players[0].hp = 10.0;
    idle(&mut w, 1);
    assert_eq!(w.mode.wave, 2);
    assert_eq!(w.players[0].hp, w.players[0].max_hp, "survivors heal when a wave is cleared");
    idle(&mut w, (ss_sim::world::WAVE_DELAY_TICKS + 2) as usize);
    let alive2: Vec<usize> = w.npc_range().filter(|&i| w.players[i].alive).collect();
    assert_eq!(alive2.len(), 4);
    assert!(w.players[alive2[0]].max_hp > hp1, "HP compounds per wave");
}

#[test]
fn survival_humans_lose_when_lives_run_out_and_win_after_the_last_wave() {
    // Every human down with nobody respawning: the horde takes the round.
    let mut w = world(Mode::Survival, 2, |r| r.survival.lives = 0);
    for i in 0..2 {
        w.players[i].hp = 0.0;
        w.players[i].alive = false;
    }
    idle(&mut w, 1);
    assert_eq!(round_result(&w), Some(Winner::Team(1)));

    // Clearing every wave wins it for the humans.
    let mut w = world(Mode::Survival, 1, |r| r.survival.waves = 2);
    for _ in 0..2 {
        idle(&mut w, (ss_sim::world::WAVE_DELAY_TICKS + 2) as usize);
        for i in w.npc_range() {
            w.players[i].alive = false;
        }
        idle(&mut w, 1);
    }
    assert_eq!(round_result(&w), Some(Winner::Team(0)));
}

#[test]
fn survival_only_humans_draft() {
    let mut w = world(Mode::Survival, 2, |r| r.survival.waves = 1);
    idle(&mut w, (ss_sim::world::WAVE_DELAY_TICKS + 2) as usize);
    for i in w.npc_range() {
        w.players[i].alive = false;
    }
    let mut pickers = Vec::new();
    for _ in 0..20_000 {
        idle(&mut w, 1);
        if let RoundPhase::Picking(ps) = w.phase
            && !pickers.contains(&ps.picker)
        {
            pickers.push(ps.picker);
        }
        if matches!(w.phase, RoundPhase::Fighting) && w.round == 2 {
            break;
        }
    }
    assert_eq!(w.round, 2);
    assert!(!pickers.is_empty() && pickers.iter().all(|&p| (p as usize) < 2), "pickers {pickers:?}");
}

// ------------------------------------------------------------------ Last Stand

#[test]
fn last_stand_rotates_a_buffed_boss_and_lends_cards_for_one_round() {
    let mut w = world(Mode::LastStand, 4, |r| r.last_stand.boss_free_cards = 2);
    assert_eq!(w.mode.boss, 0, "rotation starts with player 1");
    assert_eq!(w.players[0].team, 0);
    assert!(w.players[1..].iter().all(|p| p.team == 1));
    assert_eq!(w.players[0].cards.len(), 2, "free cards for the round");
    assert!(w.players[0].max_hp > w.players[1].max_hp * 2.5, "boss HP scales with 3 challengers");
    // Kill the boss: the challengers win the round and each scores.
    w.players[0].hp = 0.0;
    w.players[0].alive = false;
    idle(&mut w, 1);
    assert_eq!(round_result(&w), Some(Winner::Team(1)));
    let mut seen_round2 = false;
    for _ in 0..30_000 {
        idle(&mut w, 1);
        if matches!(w.phase, RoundPhase::Fighting) && w.round == 2 {
            seen_round2 = true;
            break;
        }
    }
    assert!(seen_round2);
    assert_eq!(w.mode.boss, 1, "next boss in rotation");
    assert!(w.players[1].team == 0 && w.players[0].team == 1);
    assert!(w.players[1..].iter().skip(1).all(|p| p.score == 1) && w.players[0].score == 0 && w.players[1].score == 1);
    assert!(w.players[0].cards.len() <= 1, "the loaned cards were taken back (only a drafted card may remain)");
}

#[test]
fn last_stand_timer_goes_to_the_boss_unless_the_boss_must_kill() {
    for (boss_win, expect) in [(0u8, Winner::Team(0)), (1, Winner::Team(1))] {
        let mut w = world(Mode::LastStand, 3, |r| {
            r.round_time_secs = 15;
            r.last_stand.boss_win = boss_win;
        });
        for i in 0..3 {
            let s = w.map.spawns[i];
            park(&mut w, i, s);
        }
        idle(&mut w, 15 * 120 + 1);
        assert_eq!(round_result(&w), Some(expect), "boss_win {boss_win}");
    }
}

#[test]
fn zone_owner_is_reported_for_any_mode_with_a_zone() {
    let mut w = world(Mode::Hill, 2, |r| r.hill.zone_move_secs = 0);
    idle(&mut w, 1);
    assert_eq!(w.mode.zone_owner, NO_SIDE);
    let z = w.mode.zone.pos;
    park(&mut w, 1, z);
    idle(&mut w, 1);
    assert_eq!(w.mode.zone_owner, 1);
    assert_eq!(w.mode.in_zone, 0b10);
}
