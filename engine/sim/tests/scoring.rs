//! ROUNDS-style scoring (win fights for a round point), map rotation, the
//! match-over "keep playing" vote, and solo worlds.

use ss_sim::map::builtin_maps;
use ss_sim::world::{CONTINUE_VOTE_TICKS, RoundPhase, Snapshot, Winner};
use ss_sim::{PlayerInput, Ruleset, SimConfig, World, button};

const IDLE: PlayerInput = PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 };

fn press(b: u8) -> PlayerInput {
    PlayerInput { buttons: b, ..IDLE }
}

fn idle(w: &mut World, n: usize) {
    let inputs = vec![IDLE; w.players.len()];
    for _ in 0..n {
        w.step(&inputs);
        w.visuals.clear();
    }
}

fn until(w: &mut World, max: usize, what: &str, f: impl Fn(&World) -> bool) {
    let inputs = vec![IDLE; w.players.len()];
    for _ in 0..max {
        if f(w) {
            return;
        }
        w.step(&inputs);
        w.visuals.clear();
    }
    panic!("timed out waiting for {what} (phase {:?})", w.phase);
}

/// Player `winner` wins the current fight (everyone else drops dead); waits until
/// the fight's result is applied.
fn win_fight(w: &mut World, winner: usize) {
    until(w, 2000, "fighting", |w| matches!(w.phase, RoundPhase::Fighting));
    for (i, p) in w.players.iter_mut().enumerate() {
        if i != winner {
            p.alive = false;
        }
    }
    idle(w, 1);
    until(w, 2000, "fight over", |w| !matches!(w.phase, RoundPhase::Ending { .. }));
}

/// Finish whatever draft / law vote is running (the picker takes the first card).
fn finish_menus(w: &mut World) {
    for _ in 0..20_000 {
        match w.phase {
            RoundPhase::Fighting => return,
            RoundPhase::Picking(ps) if ps.chosen.is_none() && ps.ticks > 60 => {
                let mut inputs = vec![IDLE; w.players.len()];
                inputs[ps.picker as usize] = press(button::FIRE);
                w.step(&inputs);
            }
            _ => idle(w, 1),
        }
        w.visuals.clear();
    }
    panic!("menus never finished: {:?}", w.phase);
}

fn rules() -> Ruleset {
    Ruleset { law_mode: ss_sim::ruleset::LawMode::Off, ..Default::default() }
}

#[test]
fn two_fight_wins_earn_one_round_point_and_then_a_draft() {
    let mut w = World::new(SimConfig { ruleset: rules(), ..Default::default() });
    assert_eq!(w.wins_per_point(), 2, "ROUNDS-style by default");
    win_fight(&mut w, 0);
    assert_eq!(w.fight_wins[..2], [1, 0]);
    assert_eq!(w.players[0].score, 0, "one fight win is not a point yet");
    assert!(matches!(w.phase, RoundPhase::Fighting), "no draft between fights: {:?}", w.phase);
    assert!(w.players[1].alive, "the next fight started");
    // The loser takes one back: 1-1 in fights, still no point.
    win_fight(&mut w, 1);
    assert_eq!(w.fight_wins[..2], [1, 1]);
    assert_eq!((w.players[0].score, w.players[1].score), (0, 0));
    // Second win: a round point, fight wins reset, the loser drafts.
    win_fight(&mut w, 0);
    assert_eq!((w.players[0].score, w.players[1].score), (1, 0));
    assert_eq!(w.fight_wins[..2], [0, 0]);
    let RoundPhase::Picking(ps) = w.phase else { panic!("draft after the point: {:?}", w.phase) };
    assert_eq!(ps.picker, 1);
}

#[test]
fn one_win_per_point_scores_every_fight() {
    let mut w = World::new(SimConfig { ruleset: Ruleset { wins_per_point: 1, ..rules() }, ..Default::default() });
    win_fight(&mut w, 1);
    assert_eq!(w.players[1].score, 1);
    assert!(matches!(w.phase, RoundPhase::Picking(_)));
}

#[test]
fn teams_earn_points_together() {
    let rs = Ruleset::preset(ss_sim::ruleset::Mode::Teams);
    let mut w =
        World::new(SimConfig { players: 4, ruleset: Ruleset { law_mode: ss_sim::ruleset::LawMode::Off, ..rs }, ..Default::default() });
    let kill_team = |w: &mut World, loser: u8| {
        until(w, 2000, "fighting", |w| matches!(w.phase, RoundPhase::Fighting));
        for p in w.players.iter_mut().filter(|p| p.team == loser) {
            p.alive = false;
        }
        idle(w, 1);
        until(w, 2000, "fight over", |w| !matches!(w.phase, RoundPhase::Ending { .. }));
    };
    kill_team(&mut w, 1);
    assert_eq!(w.fight_wins[..4], [1, 0, 1, 0]);
    assert_eq!(w.team_scores[..2], [0, 0]);
    kill_team(&mut w, 1);
    assert_eq!(w.team_scores[..2], [1, 0]);
    assert_eq!(w.players.iter().map(|p| p.score).collect::<Vec<_>>(), [1, 0, 1, 0]);
}

#[test]
fn a_new_map_every_fight_and_rollback_restores_it() {
    let pool = builtin_maps();
    assert!(pool.len() > 2);
    let cfg = || SimConfig { seed: 9, ruleset: rules(), map: pool[0].clone(), map_pool: pool.clone(), ..Default::default() };
    let mut w = World::new(cfg());
    assert_eq!(w.map_index, 0);
    let mut names = vec![w.map.name.clone()];
    let mut snap = Snapshot::new();
    w.save(&mut snap);
    let before = w.checksum();
    for k in 0..6 {
        win_fight(&mut w, k % 2);
        finish_menus(&mut w);
        assert_ne!(&w.map.name, names.last().unwrap(), "never the same map twice in a row");
        assert_eq!(w.map.name, pool[w.map_index as usize].name);
        names.push(w.map.name.clone());
    }
    // Every peer draws the same maps.
    let mut b = World::new(cfg());
    let mut names_b = vec![b.map.name.clone()];
    for k in 0..6 {
        win_fight(&mut b, k % 2);
        finish_menus(&mut b);
        names_b.push(b.map.name.clone());
    }
    assert_eq!(names, names_b);
    // Rolling back to the first fight brings its map back.
    w.load(&snap);
    assert_eq!(w.map.name, pool[0].name);
    assert_eq!(w.checksum(), before);
    // Off: the same map every fight.
    let mut off = World::new(SimConfig { ruleset: Ruleset { map_rotation: false, ..rules() }, ..cfg() });
    win_fight(&mut off, 0);
    assert_eq!(off.map.name, pool[0].name);
}

/// Play `w` to a 2-player match win for player 0 (first to `rounds_to_win`).
fn win_match(w: &mut World) {
    for _ in 0..50 {
        if matches!(w.phase, RoundPhase::MatchOver { .. }) {
            return;
        }
        win_fight(w, 0);
        if !matches!(w.phase, RoundPhase::MatchOver { .. }) {
            finish_menus(w);
        }
    }
    panic!("match never ended: {:?}", w.phase);
}

#[test]
fn everyone_agrees_to_keep_playing_three_more_rounds() {
    let mut w = World::new(SimConfig { ruleset: Ruleset { rounds_to_win: 2, ..rules() }, ..Default::default() });
    win_match(&mut w);
    assert!(w.can_continue());
    let RoundPhase::MatchOver { winner, timer_ticks, .. } = w.phase else { unreachable!() };
    assert_eq!(winner, Winner::Player(0));
    assert_eq!(timer_ticks, CONTINUE_VOTE_TICKS);
    // Buttons held from the fight don't count, and votes before the lockout don't either.
    w.step(&[press(button::FIRE), press(button::FIRE)]);
    idle(&mut w, 60);
    // Player 0 agrees; player 1 hasn't yet: still match over.
    w.step(&[press(button::FIRE), IDLE]);
    let RoundPhase::MatchOver { votes, .. } = w.phase else { panic!("{:?}", w.phase) };
    assert_eq!(votes, 0b01);
    idle(&mut w, 1);
    w.step(&[IDLE, press(button::JUMP)]);
    // Both agreed: overtime, cards and scores kept, the loser drafts.
    assert_eq!(w.overtime_left, 3);
    assert_eq!((w.players[0].score, w.players[1].score), (2, 0));
    assert!(matches!(w.phase, RoundPhase::Picking(_)), "{:?}", w.phase);
    finish_menus(&mut w);
    // Three more round points (player 1 takes them all), then the leader wins.
    for k in 0..3 {
        assert!(!matches!(w.phase, RoundPhase::MatchOver { .. }), "overtime round {k}");
        win_fight(&mut w, 1);
        win_fight(&mut w, 1);
        if k < 2 {
            assert_eq!(w.overtime_left, 2 - k as u8);
            finish_menus(&mut w);
        }
    }
    let RoundPhase::MatchOver { winner, .. } = w.phase else { panic!("overtime over: {:?}", w.phase) };
    assert_eq!(winner, Winner::Player(1), "3-2 after overtime");
    assert_eq!(w.overtime_left, 0);
}

#[test]
fn a_tied_overtime_goes_on_one_round_at_a_time() {
    let rs = Ruleset { rounds_to_win: 1, overtime_rounds: 1, ..rules() };
    let mut w = World::new(SimConfig { ruleset: rs, ..Default::default() });
    win_match(&mut w); // 1-0
    idle(&mut w, 60);
    w.step(&[press(button::FIRE), press(button::FIRE)]);
    assert_eq!(w.overtime_left, 1);
    finish_menus(&mut w);
    win_fight(&mut w, 1);
    win_fight(&mut w, 1); // 1-1: tied, one more round
    assert_eq!(w.overtime_left, 1);
    assert!(!matches!(w.phase, RoundPhase::MatchOver { .. }));
    finish_menus(&mut w);
    win_fight(&mut w, 1);
    win_fight(&mut w, 1);
    assert!(matches!(w.phase, RoundPhase::MatchOver { winner: Winner::Player(1), .. }), "{:?}", w.phase);
}

#[test]
fn without_every_vote_the_match_resets() {
    let mut w = World::new(SimConfig { ruleset: Ruleset { rounds_to_win: 1, ..rules() }, ..Default::default() });
    win_match(&mut w);
    idle(&mut w, 60);
    w.step(&[press(button::FIRE), IDLE]);
    until(&mut w, CONTINUE_VOTE_TICKS as usize + 10, "reset", |w| matches!(w.phase, RoundPhase::Fighting));
    assert_eq!((w.players[0].score, w.players[1].score), (0, 0));
    assert_eq!(w.overtime_left, 0);
}

#[test]
fn bots_are_left_out_of_the_vote() {
    let mut w = World::new(SimConfig { ruleset: Ruleset { rounds_to_win: 1, ..rules() }, ..Default::default() });
    w.voters = 0b01; // player 1 is a bot
    win_match(&mut w);
    idle(&mut w, 60);
    w.step(&[press(button::FIRE), IDLE]);
    assert_eq!(w.overtime_left, 3, "the only voter agreed");
}

#[test]
fn no_continue_vote_when_overtime_is_off() {
    let mut w = World::new(SimConfig { ruleset: Ruleset { rounds_to_win: 1, overtime_rounds: 0, ..rules() }, ..Default::default() });
    win_match(&mut w);
    assert!(!w.can_continue());
    idle(&mut w, 60);
    w.step(&[press(button::FIRE), press(button::FIRE)]);
    assert!(matches!(w.phase, RoundPhase::MatchOver { .. }));
}

#[test]
fn a_solo_world_never_ends_its_round_and_takes_any_card() {
    let mut w = World::new(SimConfig { players: 1, ruleset: rules(), ..Default::default() });
    assert_eq!(w.players.len(), 1);
    let card = w.cards.index_of("core:rubber_rounds").expect("card");
    w.give_card(0, card);
    w.give_card(0, card);
    for _ in 0..1200 {
        w.step(&[press(button::FIRE)]);
        w.visuals.clear();
    }
    assert!(matches!(w.phase, RoundPhase::Fighting), "{:?}", w.phase);
    assert!(w.take_card(0, card));
    assert_eq!(w.players[0].cards, vec![card]);
    w.clear_cards(0);
    assert!(w.players[0].cards.is_empty());
    assert!(!w.take_card(0, card));
}
