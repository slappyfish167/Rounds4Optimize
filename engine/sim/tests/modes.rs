//! Ruleset and game-mode behaviour: checksum coverage, draft styles, law modes,
//! tuning, and (Teams) friendly fire, team wins, round timers and rollback.

use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::laws::Law;
use ss_sim::ruleset::{DraftStyle, LawMode, Mode, Ruleset, StartAbility};
use ss_sim::world::{RoundPhase, Snapshot, player_arch};
use ss_sim::{PlayerInput, SimConfig, World, button};

const IDLE: PlayerInput = PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 };

fn world_with(players: u8, ruleset: Ruleset) -> World {
    World::new(SimConfig { players, ruleset, ..Default::default() })
}

fn idle(w: &mut World, n: usize) {
    let inputs = vec![IDLE; w.players.len()];
    for _ in 0..n {
        w.step(&inputs);
        w.visuals.clear();
    }
}

/// Step idle until `f` holds (or panic after `max` ticks).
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

fn picking(w: &World) -> Option<ss_sim::world::PickState> {
    match w.phase {
        RoundPhase::Picking(ps) => Some(ps),
        _ => None,
    }
}

/// End the round with only `survivors` alive, then collect who drafts (in order).
fn pickers_after_round(w: &mut World, survivors: &[usize]) -> Vec<u8> {
    for (i, p) in w.players.iter_mut().enumerate() {
        p.alive = survivors.contains(&i);
    }
    until(w, 1000, "a pick", |w| picking(w).is_some());
    let mut order = Vec::new();
    let mut last = (u8::MAX, u64::MAX);
    for _ in 0..20_000 {
        match w.phase {
            RoundPhase::Picking(ps) => {
                if (ps.picker, w.round as u64) != last && ps.ticks == 1 {
                    order.push(ps.picker);
                    last = (ps.picker, w.round as u64);
                }
            }
            _ => break,
        }
        idle(w, 1);
    }
    order
}

// ---------------------------------------------------------------- checksum coverage

#[test]
fn every_ruleset_field_changes_the_initial_checksum() {
    let base = world_with(2, Ruleset::default()).checksum();
    let teams = Ruleset::preset(Mode::Teams);
    let edits: Vec<(&str, Ruleset)> = vec![
        ("mode", teams),
        ("rounds_to_win", Ruleset { rounds_to_win: 3, ..Default::default() }),
        ("round_time_secs", Ruleset { round_time_secs: 60, ..Default::default() }),
        ("timeout_rule", Ruleset { timeout_rule: ss_sim::ruleset::TimeoutRule::Draw, ..Default::default() }),
        ("ending_ticks", Ruleset { ending_ticks: 120, ..Default::default() }),
        ("team_assign", Ruleset { team_assign: ss_sim::ruleset::TeamAssign::Blocks, ..Default::default() }),
        ("slot_teams", Ruleset { slot_teams: [1; 16], ..Default::default() }),
        ("friendly_fire_bullets", Ruleset { friendly_fire_bullets: true, ..Default::default() }),
        ("friendly_fire_explosions", Ruleset { friendly_fire_explosions: false, ..Default::default() }),
        ("respawn_secs", Ruleset { respawn_secs: 3, ..Default::default() }),
        ("max_hp_pct", Ruleset { max_hp_pct: 150, ..Default::default() }),
        ("damage_pct", Ruleset { damage_pct: 150, ..Default::default() }),
        ("move_speed_pct", Ruleset { move_speed_pct: 150, ..Default::default() }),
        ("bullet_speed_pct", Ruleset { bullet_speed_pct: 150, ..Default::default() }),
        ("gravity_pct", Ruleset { gravity_pct: 150, ..Default::default() }),
        ("reload_pct", Ruleset { reload_pct: 150, ..Default::default() }),
        ("cooldown_pct", Ruleset { cooldown_pct: 150, ..Default::default() }),
        ("starting_cards", Ruleset { starting_cards: 1, ..Default::default() }),
        ("starting_ability", Ruleset { starting_ability: StartAbility::Random, ..Default::default() }),
        ("draft_style", Ruleset { draft_style: DraftStyle::EveryonePicks, ..Default::default() }),
        ("offers", Ruleset { offers: 2, ..Default::default() }),
        ("pick_time_secs", Ruleset { pick_time_secs: 10, ..Default::default() }),
        ("rarity_bias_pct", Ruleset { rarity_bias_pct: 200, ..Default::default() }),
        ("card_cap", Ruleset { card_cap: 5, ..Default::default() }),
        ("underdog_gap", Ruleset { underdog_gap: 3, ..Default::default() }),
        ("underdog_extra_offers", Ruleset { underdog_extra_offers: 0, ..Default::default() }),
        ("underdog_hp_pct", Ruleset { underdog_hp_pct: 120, ..Default::default() }),
        ("leader_hp_pct", Ruleset { leader_hp_pct: 80, ..Default::default() }),
        ("law_mode", Ruleset { law_mode: LawMode::Off, ..Default::default() }),
        ("law_interval_rounds", Ruleset { law_interval_rounds: 3, ..Default::default() }),
        ("law_duration_rounds", Ruleset { law_duration_rounds: 1, ..Default::default() }),
        ("allowed_laws", Ruleset { allowed_laws: 1, ..Default::default() }),
        ("hill", Ruleset { hill: ss_sim::ruleset::HillRules { capture_secs_to_win: 99, ..Default::default() }, ..Default::default() }),
        ("potato", Ruleset { potato: ss_sim::ruleset::PotatoRules { fuse_secs: 9, ..Default::default() }, ..Default::default() }),
        ("survival", Ruleset { survival: ss_sim::ruleset::SurvivalRules { waves: 9, ..Default::default() }, ..Default::default() }),
        (
            "last_stand",
            Ruleset { last_stand: ss_sim::ruleset::LastStandRules { boss_hp_pct: 999, ..Default::default() }, ..Default::default() },
        ),
    ];
    let mut seen = vec![base];
    for (name, r) in edits {
        let r = r.validated();
        assert_ne!(r, Ruleset::default(), "{name}: the edit survives validation");
        let sum = world_with(2, r).checksum();
        assert!(!seen.contains(&sum), "{name}: changing it must change the initial-state checksum");
        seen.push(sum);
    }
}

#[test]
fn ruleset_is_restored_by_load() {
    let mut w = world_with(2, Ruleset { round_time_secs: 60, ..Default::default() });
    let mut snap = Snapshot::new();
    w.save(&mut snap);
    let before = w.checksum();
    w.ruleset.round_time_secs = 0;
    assert_ne!(w.checksum(), before, "checksum covers the live ruleset");
    w.load(&snap);
    assert_eq!(w.ruleset.round_time_secs, 60);
    assert_eq!(w.checksum(), before);
}

// ---------------------------------------------------------------- tuning, starting cards

#[test]
fn global_tuning_scales_compiled_stats() {
    let base = world_with(2, Ruleset::default());
    let r = Ruleset { damage_pct: 200, max_hp_pct: 50, gravity_pct: 50, move_speed_pct: 150, ..Default::default() };
    let w = world_with(2, r);
    let (a, b) = (&base.loadouts[0], &w.loadouts[0]);
    assert_eq!(b.arch.damage, a.arch.damage * 2.0);
    assert_eq!(b.max_hp, a.max_hp * 0.5);
    assert_eq!(w.players[0].hp, w.players[0].max_hp, "players start at full (scaled) HP");
    assert_eq!(b.tuning.run_speed, a.tuning.run_speed * 1.5);
    assert_eq!(w.effective_gravity(), base.effective_gravity() * 0.5);
    assert_eq!(w.archetypes[player_arch(0) as usize].damage, b.arch.damage, "bullets use the scaled damage");
}

#[test]
fn starting_cards_and_ability_are_dealt_every_match() {
    let r = Ruleset { starting_cards: 3, starting_ability: StartAbility::Random, rounds_to_win: 1, ..Default::default() };
    let mut w = world_with(2, r);
    for (i, p) in w.players.iter().enumerate() {
        assert_eq!(p.cards.len(), 4, "player {i}: ability + 3 cards");
        assert!(w.loadouts[i].ability.is_some(), "player {i} has an ability");
    }
    let same = world_with(2, r);
    assert_eq!(same.checksum(), w.checksum(), "dealt from the seeded RNG");
    // Win the (one-round) match; the next match deals fresh cards.
    w.players[1].alive = false;
    until(&mut w, 5000, "the next match", |w| w.round == 1 && matches!(w.phase, RoundPhase::Fighting) && w.tick > 300);
    assert!(w.players.iter().all(|p| p.cards.len() == 4 && p.score == 0));
}

#[test]
fn defaults_deal_nothing_and_classic_is_unchanged() {
    let w = world_with(2, Ruleset::default());
    assert!(w.players.iter().all(|p| p.cards.is_empty()));
    assert_eq!(w.law, None);
}

// ---------------------------------------------------------------- draft styles

#[test]
fn draft_styles_choose_who_picks() {
    let order = |style: DraftStyle, survivors: &[usize]| {
        let mut w = world_with(4, Ruleset { draft_style: style, pick_time_secs: 5, ..Default::default() });
        pickers_after_round(&mut w, survivors)
    };
    assert_eq!(order(DraftStyle::LosersPick, &[2]), [0, 1, 3]);
    assert_eq!(order(DraftStyle::EveryonePicks, &[2]), [0, 1, 2, 3]);
    assert_eq!(order(DraftStyle::WinnerPicksFirst, &[2]), [2, 0, 1, 3]);
    assert_eq!(order(DraftStyle::SharedPool, &[2]), [0, 1, 3]);
    // Draw: everyone lost.
    assert_eq!(order(DraftStyle::LosersPick, &[]), [0, 1, 2, 3]);
    // Free-for-all "trailing team" pick: only the lowest scores pick.
    let mut w = world_with(3, Ruleset { draft_style: DraftStyle::TeamPick, pick_time_secs: 5, ..Default::default() });
    w.players[0].score = 2;
    w.players[1].score = 1;
    assert_eq!(pickers_after_round(&mut w, &[1]), [2], "P1 won to 2-2-0; only P2 trails");
}

#[test]
fn shared_pool_removes_taken_cards() {
    let mut w = world_with(3, Ruleset { draft_style: DraftStyle::SharedPool, offers: 3, ..Default::default() });
    w.players[0].alive = false;
    w.players[1].alive = false;
    until(&mut w, 1000, "first pick", |w| picking(w).is_some());
    let first = picking(&w).unwrap();
    assert_eq!(first.picker, 0);
    assert_eq!(first.n_offers, 4, "3 offers + 1 per extra picker");
    let taken = first.offers[0];
    // P0 takes the first card.
    idle(&mut w, 45);
    w.step(&[PlayerInput { buttons: button::FIRE, ..IDLE }, IDLE, IDLE]);
    until(&mut w, 400, "second pick", |w| picking(w).is_some_and(|p| p.picker == 1));
    let second = picking(&w).unwrap();
    let left: Vec<u16> = second.offers[..second.n_offers as usize].to_vec();
    assert!(!left.contains(&taken), "taken card removed");
    assert!(left.iter().all(|o| first.offers[..4].contains(o)), "same pool");
    assert!(w.players[0].cards.contains(&taken));
}

#[test]
fn offers_pick_time_and_card_cap() {
    let r = Ruleset { offers: 2, underdog_gap: 0, pick_time_secs: 5, card_cap: 1, ..Default::default() };
    let mut w = world_with(2, r);
    w.players[0].score = 3; // would be an underdog gap, but the underdog rule is off
    w.players[0].alive = false;
    until(&mut w, 1000, "pick", |w| picking(w).is_some());
    let ps = picking(&w).unwrap();
    assert_eq!(ps.n_offers, 2);
    // Nobody presses anything: the 5 s pick timer picks for P0.
    until(&mut w, 5 * 120 + 200, "auto pick", |w| picking(w).is_none());
    assert_eq!(w.players[0].cards.len(), 1);
    // P0 is at the card cap: losing again skips their draft.
    until(&mut w, 3000, "next fight", |w| matches!(w.phase, RoundPhase::Fighting));
    w.players[0].alive = false;
    until(&mut w, 1000, "round end", |w| !matches!(w.phase, RoundPhase::Fighting | RoundPhase::Ending { .. }));
    assert!(picking(&w).is_none(), "capped player doesn't draft: {:?}", w.phase);
}

#[test]
fn rarity_bias_zero_never_offers_rare_cards() {
    let mut w = world_with(2, Ruleset { rarity_bias_pct: 0, rounds_to_win: 20, ..Default::default() });
    for _ in 0..15 {
        w.players[1].alive = false;
        until(&mut w, 1000, "pick", |w| picking(w).is_some());
        let ps = picking(&w).unwrap();
        for &o in &ps.offers[..ps.n_offers as usize] {
            assert!(w.cards.cards[o as usize].rarity < ss_sim::cards::Rarity::Rare);
        }
        w.new_round();
    }
}

// ---------------------------------------------------------------- laws

fn run_bots(w: &mut World, ticks: usize, mut each: impl FnMut(&World)) {
    let n = w.players.len();
    let mut bots: Vec<Bot> = (0..n).map(|i| Bot::new(31 + i as u64)).collect();
    for _ in 0..ticks {
        let inputs: Vec<PlayerInput> = (0..n).map(|i| bots[i].think(w, i)).collect();
        w.step(&inputs);
        w.visuals.clear();
        each(w);
    }
}

#[test]
fn law_modes() {
    // Off: never a vote, never a law.
    let mut w = world_with(2, Ruleset { law_mode: LawMode::Off, ..Default::default() });
    run_bots(&mut w, 120 * 240, |w| {
        assert!(!matches!(w.phase, RoundPhase::Voting(_)));
        assert_eq!(w.law, None);
    });
    // Fixed: the law holds all match, from the first round, and is never voted on.
    let mut w = world_with(2, Ruleset { law_mode: LawMode::Fixed(Law::VolatileMap), ..Default::default() });
    assert!(!w.props.is_empty(), "Volatile Map props spawn in round 1");
    run_bots(&mut w, 120 * 240, |w| {
        assert!(!matches!(w.phase, RoundPhase::Voting(_)));
        assert_eq!(w.law, Some(Law::VolatileMap));
    });
    // Random: laws arrive without a vote and only from the allowed set.
    let allowed = 1 << Law::BulletTime.index() | 1 << Law::LowGravity.index();
    let mut w = world_with(2, Ruleset { law_mode: LawMode::Random, allowed_laws: allowed, ..Default::default() });
    let mut seen = 0u8;
    run_bots(&mut w, 120 * 240, |w| {
        assert!(!matches!(w.phase, RoundPhase::Voting(_)));
        if let Some(l) = w.law {
            seen |= 1 << l.index();
        }
    });
    assert!(seen != 0 && seen & !allowed == 0, "random laws only from the allowed set ({seen:#b})");
}

#[test]
fn votes_offer_only_allowed_laws_and_follow_the_schedule() {
    let only = 1 << Law::ClosingRing.index() | 1 << Law::GlassWorld.index();
    let r = Ruleset { allowed_laws: only, law_interval_rounds: 1, law_duration_rounds: 1, ..Default::default() };
    let mut w = world_with(2, r);
    let mut votes = 0;
    run_bots(&mut w, 120 * 200, |w| {
        if let RoundPhase::Voting(vs) = w.phase
            && vs.ticks == 1
        {
            votes += 1;
            // The active law is never re-offered, so at most one option remains.
            assert!(vs.n_options >= 1 && vs.n_options <= 2);
            for &o in &vs.options[..vs.n_options as usize] {
                assert!(only & (1 << o) != 0, "option {o} is allowed");
                assert_ne!(Some(Law::ALL[o as usize]), w.law, "active law not re-offered");
            }
        }
    });
    assert!(votes >= 3, "a vote after every round ({votes})");
}
