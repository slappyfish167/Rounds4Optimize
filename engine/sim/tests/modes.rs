//! Ruleset and game-mode behaviour: checksum coverage, draft styles, law modes,
//! tuning, and (Teams) friendly fire, team wins, round timers and rollback.

use glam::Vec2;
use ss_sim::bot::Bot;
use ss_sim::laws::Law;
use ss_sim::ruleset::{DraftStyle, LawMode, Mode, Ruleset, StartAbility};
use ss_sim::world::{RoundPhase, Snapshot, player_arch};
use ss_sim::{PlayerInput, SimConfig, World, button};

const IDLE: PlayerInput = PlayerInput { move_x: 0, buttons: 0, aim: 0, cursor_x: 0, cursor_y: 0 };

/// Every fight scores here (`wins_per_point: 1`), so a won fight goes straight to
/// the draft; ROUNDS-style points have their own tests in `scoring.rs`.
fn world_with(players: u8, ruleset: Ruleset) -> World {
    World::new(SimConfig { players, ruleset: Ruleset { wins_per_point: 1, ..ruleset }, ..Default::default() })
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

// ---------------------------------------------------------------- teams

use ss_sim::entities::Fuse;
use ss_sim::ruleset::{TeamAssign, TimeoutRule};
use ss_sim::world::Winner;

/// 4 players, 2 alternating teams (P0+P2 vs P1+P3), parked on the floor apart.
fn teams_world(ruleset: Ruleset) -> World {
    let mut w = world_with(4, Ruleset { mode: Mode::Teams, team_count: 2, ..ruleset });
    for (i, x) in [5.0f32, 15.0, 25.0, 35.0].into_iter().enumerate() {
        w.players[i].pos = Vec2::new(x, 1.45);
        w.players[i].prev = w.players[i].pos;
    }
    w
}

fn shoot(w: &mut World, owner: usize, from: Vec2, vel: Vec2, dmg: f32) {
    let arch = player_arch(owner);
    let a = w.archetypes[arch as usize].clone();
    assert!(w.projectiles.spawn(&a, arch, owner as u8, 0, from, vel));
    let last = w.projectiles.len() - 1;
    w.projectiles.damage[last] = dmg;
}

fn hurt(w: &World, i: usize) -> bool {
    w.players[i].hp < w.players[i].max_hp
}

#[test]
fn teams_are_assigned_from_the_ruleset() {
    let w = teams_world(Ruleset::default());
    assert_eq!(w.players.iter().map(|p| p.team).collect::<Vec<_>>(), [0, 1, 0, 1]);
    let w = world_with(4, Ruleset { mode: Mode::Teams, team_assign: TeamAssign::Blocks, ..Default::default() });
    assert_eq!(w.players.iter().map(|p| p.team).collect::<Vec<_>>(), [0, 0, 1, 1]);
    let w = world_with(3, Ruleset::default());
    assert_eq!(w.players.iter().map(|p| p.team).collect::<Vec<_>>(), [0, 1, 2], "free-for-all: own team");
    assert!(w.enemies(0, 1) && !w.enemies(0, 0));
}

#[test]
fn friendly_fire_matrix() {
    for (ff_bullets, ff_blasts) in [(false, false), (false, true), (true, false), (true, true)] {
        let tag = format!("bullets {ff_bullets}, explosions {ff_blasts}");
        let rs = Ruleset { friendly_fire_bullets: ff_bullets, friendly_fire_explosions: ff_blasts, ..Default::default() };
        // Bullets: P0 shoots its teammate P2 (from just beside them) and the enemy P1.
        let mut w = teams_world(rs);
        shoot(&mut w, 0, Vec2::new(23.5, 1.45), Vec2::new(40.0, 0.0), 20.0);
        shoot(&mut w, 0, Vec2::new(13.5, 1.45), Vec2::new(40.0, 0.0), 20.0);
        idle(&mut w, 20);
        assert_eq!(hurt(&w, 2), ff_bullets, "{tag}: teammate hit by a bullet");
        assert!(hurt(&w, 1), "{tag}: enemies are always hit");
        assert!(!hurt(&w, 0), "{tag}: shooter untouched");
        // Explosions: a P0 blast between P2 and P3 (teammate and enemy).
        let mut w = teams_world(rs);
        w.players[3].pos = Vec2::new(27.0, 1.45);
        w.fuses.push(Fuse { pos: Vec2::new(26.0, 1.45), owner: 0, timer: 0.01, radius: 2.5, damage: 30.0, depth: 0 });
        idle(&mut w, 3);
        assert_eq!(hurt(&w, 2), ff_blasts, "{tag}: teammate hit by an explosion");
        assert!(hurt(&w, 3), "{tag}: enemy hit by the explosion");
        // Hazards: a burn applied by a teammate follows the explosion rule; the ring hurts everyone.
        let mut w = teams_world(rs);
        for (i, by) in [(2usize, 0u8), (1, 0)] {
            let p = &mut w.players[i];
            p.burn_dps = 30.0;
            p.burn_timer = 1.0;
            p.burn_by = by;
        }
        idle(&mut w, 30);
        assert_eq!(hurt(&w, 2), ff_blasts, "{tag}: burn from a teammate");
        assert!(hurt(&w, 1), "{tag}: burn on an enemy");
    }
}

#[test]
fn bullets_pass_through_teammates_and_home_on_enemies() {
    // P0's bullet flies through teammate P2 (no friendly fire) and hits enemy P3 behind.
    let mut w = teams_world(Ruleset::default());
    shoot(&mut w, 0, Vec2::new(23.0, 1.45), Vec2::new(40.0, 0.0), 20.0);
    idle(&mut w, 40);
    assert!(!hurt(&w, 2));
    assert!(hurt(&w, 3), "the bullet continued to the enemy");
    // Kill credit: friendly fire never counts as a kill.
    let mut w = teams_world(Ruleset { friendly_fire_bullets: true, ..Default::default() });
    w.players[2].hp = 1.0;
    shoot(&mut w, 0, Vec2::new(23.5, 1.45), Vec2::new(40.0, 0.0), 20.0);
    idle(&mut w, 20);
    assert!(!w.players[2].alive);
    assert_eq!(w.career[0].kills, 0, "team kill gives no credit");
}

#[test]
fn bots_only_target_the_other_team() {
    let mut w = teams_world(Ruleset::default());
    let mut bots: Vec<Bot> = (0..4).map(|i| Bot::new(9 + i)).collect();
    let mut team_hits = 0;
    for _ in 0..120 * 40 {
        let inputs: Vec<PlayerInput> = (0..4).map(|i| bots[i].think(&w, i)).collect();
        w.step(&inputs);
        w.visuals.clear();
        if !matches!(w.phase, RoundPhase::Fighting) {
            break;
        }
        for e in w.events.as_slice() {
            if e.kind == ss_sim::events::EventKind::Hit
                && (e.actor as usize) < 4
                && (e.target as usize) < 4
                && w.players[e.actor as usize].team == w.players[e.target as usize].team
            {
                team_hits += 1;
            }
        }
    }
    assert_eq!(team_hits, 0, "no friendly hits without friendly fire");
}

#[test]
fn last_team_standing_wins_and_scores_for_every_member() {
    let mut w = teams_world(Ruleset { rounds_to_win: 2, ..Default::default() });
    w.players[1].alive = false;
    idle(&mut w, 1);
    assert!(matches!(w.phase, RoundPhase::Fighting), "team 1 still has P3");
    w.players[3].alive = false;
    w.players[0].alive = false; // a dead winner still scores with its team
    idle(&mut w, 1);
    assert_eq!(w.round_winner(), Some(Winner::Team(0)));
    let RoundPhase::Ending { winner, .. } = w.phase else { panic!("{:?}", w.phase) };
    assert_eq!(winner, Winner::Team(0));
    until(&mut w, 400, "scoring", |w| !matches!(w.phase, RoundPhase::Ending { .. }));
    assert_eq!(w.team_scores[..2], [1, 0]);
    assert_eq!(w.players.iter().map(|p| p.score).collect::<Vec<_>>(), [1, 0, 1, 0]);
    assert_eq!((w.career[0].rounds_won, w.career[2].rounds_won, w.career[1].rounds_won), (1, 1, 0));
    // Team 1 lost: its members draft (Teams preset default: trailing team picks).
    let ps = picking(&w).expect("losing team drafts");
    assert_eq!(ps.picker, 1);
    // Second round win ends the match for the team.
    until(&mut w, 20_000, "round 2", |w| matches!(w.phase, RoundPhase::Fighting));
    w.players[1].alive = false;
    w.players[3].alive = false;
    until(&mut w, 400, "match over", |w| matches!(w.phase, RoundPhase::MatchOver { .. }));
    let RoundPhase::MatchOver { winner, .. } = w.phase else { unreachable!() };
    assert_eq!(winner, Winner::Team(0));
    assert_eq!((w.career[0].matches_won, w.career[2].matches_won, w.career[1].matches_won), (1, 1, 0));
    assert_eq!(w.career[0].flawless_wins, 1);
    // Nobody votes to keep playing: the next match starts from zero.
    until(&mut w, 2000, "reset", |w| matches!(w.phase, RoundPhase::Fighting));
    assert_eq!(w.team_scores, [0; 8]);
}

#[test]
fn simultaneous_wipe_is_a_draw_and_uneven_teams_work() {
    let mut w = teams_world(Ruleset::default());
    for p in &mut w.players {
        p.alive = false;
    }
    idle(&mut w, 1);
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Draw, .. }));
    // 3 players, 2 teams in blocks: P0 + P1 vs P2 alone.
    let mut w = world_with(3, Ruleset { mode: Mode::Teams, team_assign: TeamAssign::Blocks, ..Default::default() });
    assert_eq!(w.players.iter().map(|p| p.team).collect::<Vec<_>>(), [0, 0, 1]);
    w.players[2].alive = false;
    idle(&mut w, 1);
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Team(0), .. }));
    // 3 teams of one.
    let mut w = world_with(3, Ruleset { mode: Mode::Teams, team_count: 3, ..Default::default() });
    w.players[0].alive = false;
    idle(&mut w, 1);
    assert!(matches!(w.phase, RoundPhase::Fighting), "two teams left");
    w.players[2].alive = false;
    idle(&mut w, 1);
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Team(1), .. }));
}

#[test]
fn respawn_while_a_teammate_lives() {
    let mut w = teams_world(Ruleset { respawn_secs: 2, ..Default::default() });
    w.players[2].hp = 1.0;
    shoot(&mut w, 1, Vec2::new(23.5, 1.45), Vec2::new(40.0, 0.0), 20.0);
    idle(&mut w, 20);
    assert!(!w.players[2].alive);
    assert!(w.players[2].respawn_timer > 1.5);
    idle(&mut w, 2 * 120);
    assert!(w.players[2].alive, "respawned after 2 s");
    assert_eq!(w.players[2].hp, w.players[2].max_hp);
    assert!(w.players[2].intangible > 0.0, "spawn protection");
    // A wiped team doesn't come back: the round ends.
    w.players[1].alive = false;
    w.players[1].respawn_timer = 2.0;
    w.players[3].alive = false;
    w.players[3].respawn_timer = 2.0;
    idle(&mut w, 1);
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Team(0), .. }));
    // Free-for-all never respawns (nobody is on your team).
    let mut w = world_with(3, Ruleset { respawn_secs: 2, ..Default::default() });
    w.players[0].hp = 1.0;
    let at = w.players[0].pos;
    shoot(&mut w, 1, at + Vec2::new(1.5, 0.0), Vec2::new(-40.0, 0.0), 20.0);
    idle(&mut w, 400);
    assert!(!w.players[0].alive);
}

#[test]
fn bounty_on_the_leader_uses_the_leading_team() {
    let mut w = teams_world(Ruleset { law_mode: LawMode::Fixed(Law::BountyOnLeader), ..Default::default() });
    w.players[0].score = 1;
    w.players[2].score = 1; // team 0 leads 1-0
    w.new_round();
    let taken: Vec<f32> = w.loadouts.iter().map(|l| l.damage_taken).collect();
    assert_eq!(taken, [1.15, 1.0, 1.15, 1.0]);
    assert_eq!(w.leading_team(), Some(0));
    // Tied teams: no leader.
    w.players[1].score = 1;
    w.players[3].score = 1;
    w.new_round();
    assert!(w.loadouts.iter().all(|l| l.damage_taken == 1.0));
}

// ---------------------------------------------------------------- timers

#[test]
fn round_timer_most_hp_and_draw() {
    // Free-for-all, Most HP: the healthier player takes it at the buzzer.
    let mut w = world_with(2, Ruleset { round_time_secs: 15, ..Default::default() });
    assert_eq!(w.round_ticks_left(), Some(15 * 120));
    w.players[1].hp -= 10.0;
    until(&mut w, 15 * 120 + 5, "timeout", |w| !matches!(w.phase, RoundPhase::Fighting));
    assert_eq!(w.round_ticks, 15 * 120);
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Player(0), .. }));
    // Equal HP: draw.
    let mut w = world_with(2, Ruleset { round_time_secs: 15, ..Default::default() });
    until(&mut w, 15 * 120 + 5, "timeout", |w| !matches!(w.phase, RoundPhase::Fighting));
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Draw, .. }));
    // Draw rule: nobody scores even with an HP lead.
    let mut w = world_with(2, Ruleset { round_time_secs: 15, timeout_rule: TimeoutRule::Draw, ..Default::default() });
    w.players[1].hp -= 50.0;
    until(&mut w, 15 * 120 + 5, "timeout", |w| !matches!(w.phase, RoundPhase::Fighting));
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Draw, .. }));
    // Teams, Most HP: totals per team (two hurt players beat one badly hurt).
    let mut w = teams_world(Ruleset { round_time_secs: 15, ..Default::default() });
    w.players[0].hp -= 30.0;
    w.players[2].hp -= 30.0; // team 0: 140
    w.players[1].hp -= 70.0; // team 1: 130
    until(&mut w, 15 * 120 + 5, "timeout", |w| !matches!(w.phase, RoundPhase::Fighting));
    assert!(matches!(w.phase, RoundPhase::Ending { winner: Winner::Team(0), .. }), "{:?}", w.phase);
}

#[test]
fn sudden_death_ring_forces_a_finish() {
    let mut w = world_with(2, Ruleset { round_time_secs: 15, timeout_rule: TimeoutRule::ForceRing, ..Default::default() });
    assert_eq!(w.ring_radius(), None);
    idle(&mut w, 15 * 120);
    assert!(matches!(w.phase, RoundPhase::Fighting), "the timer doesn't end a ForceRing round");
    assert_eq!(w.ring_radius(), Some(ss_sim::laws::RING_START), "the ring appears at once, with no law");
    assert_eq!(w.law, None);
    idle(&mut w, 120 * 10);
    assert!(w.ring_radius().unwrap() < ss_sim::laws::RING_START, "and shrinks");
    // Idle players get caught by the ring eventually: the round always ends.
    until(&mut w, 120 * 120, "a finish", |w| !matches!(w.phase, RoundPhase::Fighting));
    // With the ring law already active, the smaller ring wins.
    let mut w = world_with(2, Ruleset { round_time_secs: 15, timeout_rule: TimeoutRule::ForceRing, ..Default::default() });
    w.law = Some(Law::ClosingRing);
    idle(&mut w, 15 * 120 + 120 * 5);
    let law_only = ss_sim::laws::ring_radius(w.round_ticks as f32 / 120.0).unwrap();
    assert!(w.ring_radius().unwrap() <= law_only);
}

// ---------------------------------------------------------------- rollback

fn teams_rules() -> Ruleset {
    Ruleset {
        mode: Mode::Teams,
        team_count: 2,
        respawn_secs: 3,
        round_time_secs: 30,
        timeout_rule: TimeoutRule::ForceRing,
        friendly_fire_bullets: true,
        draft_style: DraftStyle::SharedPool,
        rounds_to_win: 2,
        wins_per_point: 1,
        ..Default::default()
    }
}

fn teams_inputs(ticks: usize, seed: u64) -> Vec<Vec<PlayerInput>> {
    let mut w = World::new(SimConfig { seed, players: 4, ruleset: teams_rules(), ..Default::default() });
    // Easy bots: their rounds run long enough to reach the timer and sudden death.
    let mut bots: Vec<Bot> = (0..4).map(|i| Bot::with_difficulty(seed + i, ss_sim::bot::Difficulty::Easy)).collect();
    let mut out = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        let inputs: Vec<PlayerInput> = (0..4).map(|i| bots[i].think(&w, i)).collect();
        w.step(&inputs);
        w.visuals.clear();
        out.push(inputs);
    }
    out
}

#[test]
fn rollback_over_a_teams_match() {
    let seed = 4040;
    let inputs = teams_inputs(120 * 150, seed);
    let new = || World::new(SimConfig { seed, players: 4, ruleset: teams_rules(), ..Default::default() });
    let mut w = new();
    let mut reference = Vec::with_capacity(inputs.len());
    let (mut respawned, mut team_rounds, mut sudden) = (false, 0, false);
    let mut was_dead = [false; 4];
    for inp in &inputs {
        w.step(inp);
        w.visuals.clear();
        reference.push(w.checksum());
        for (i, p) in w.players.iter().enumerate() {
            respawned |= was_dead[i] && p.alive && matches!(w.phase, RoundPhase::Fighting) && w.round_ticks > 1;
            was_dead[i] = !p.alive;
        }
        sudden |= w.sudden_death_secs().is_some();
        if let RoundPhase::Ending { winner: Winner::Team(_), timer_ticks } = w.phase
            && timer_ticks == 1
        {
            team_rounds += 1;
        }
    }
    assert!(respawned, "someone respawned mid-round");
    assert!(team_rounds >= 1, "a team won a round");
    assert!(sudden, "sudden death happened");
    // Roll back every ~50 ticks by up to 15 ticks, simulating garbage first, then the truth.
    const RING: usize = 16;
    let mut w = new();
    let mut ring: Vec<Snapshot> = (0..RING).map(|_| Snapshot::new()).collect();
    w.save(&mut ring[0]);
    let mut t = 0usize;
    let mut k = 1u64;
    while t < inputs.len() {
        w.step(&inputs[t]);
        w.visuals.clear();
        t += 1;
        assert_eq!(w.checksum(), reference[t - 1], "diverged at tick {t}");
        w.save(&mut ring[t % RING]);
        k = k.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        if t > RING && (k >> 33).is_multiple_of(50) {
            let back = 1 + ((k >> 40) % (RING as u64 - 2)) as usize;
            let to = t - back;
            w.load(&ring[to % RING]);
            for inp in &inputs[to..t] {
                let bad: Vec<PlayerInput> =
                    inp.iter().map(|i| PlayerInput { move_x: -i.move_x, buttons: !i.buttons, aim: i.aim ^ 0x5555, ..*i }).collect();
                w.step(&bad);
                w.visuals.clear();
            }
            w.load(&ring[to % RING]);
            for j in to..t {
                w.step(&inputs[j]);
                w.visuals.clear();
                assert_eq!(w.checksum(), reference[j], "resim diverged at tick {}", j + 1);
                w.save(&mut ring[(j + 1) % RING]);
            }
        }
    }
}

#[test]
fn teams_match_is_deterministic_and_finishes() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut w = World::new(SimConfig { seed: 77, players: 4, ruleset: teams_rules(), ..Default::default() });
            let mut bots: Vec<Bot> = (0..4).map(|i| Bot::new(77 + i)).collect();
            let mut sums = Vec::new();
            for _ in 0..120 * 60 * 15 {
                let inputs: Vec<PlayerInput> = (0..4).map(|i| bots[i].think(&w, i)).collect();
                w.step(&inputs);
                w.visuals.clear();
                sums.push(w.checksum());
                if matches!(w.phase, RoundPhase::MatchOver { .. }) {
                    break;
                }
            }
            (w, sums)
        })
    };
    let (a, sa) = run(1);
    let (_, sb) = run(4);
    let RoundPhase::MatchOver { winner: Winner::Team(t), .. } = a.phase else { panic!("teams match finished: {:?}", a.phase) };
    assert_eq!(a.team_scores[t as usize], 2);
    assert_eq!(sa, sb, "deterministic across thread counts");
}
