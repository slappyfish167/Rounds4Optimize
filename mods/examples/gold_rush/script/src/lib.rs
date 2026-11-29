//! Gold Rush director: every rule of the mode in ~150 lines.
//!
//! * Round start: put the gold vein (a zone) on a random objective spot.
//! * Every tick call (20 per second): count down the vein timer (var 0) and move
//!   the vein when it runs out; the side alone in the vein mines `MINE_RATE` gold
//!   per second; mark the richest side; end the round at `param` gold.
//! * Kill: the killer's side steals a quarter of the victim's side's gold.
//! * Timeout: the richest side wins (a tie is a draw).
//!
//! The script is stateless (a fresh instance per call): everything that must last
//! lives in the engine through `SET_VAR` (vein timer, current spot) and
//! `ADD_POINTS` (gold per side), which rollback netplay snapshots for us.

use ss_mod_api::guest::{Ctx, rng};
use ss_mod_api::{ARENA, Command, MAX_PLAYERS, WorldView, event, name_hash, op};

const DIRECTOR: u32 = name_hash("gold_rush:director");
const VEIN_RADIUS: f32 = 2.6;
const VEIN_SECS: f32 = 12.0;
const MINE_RATE: f32 = 6.0;
const STEAL: f32 = 0.25;
const TICK_SECS: f32 = 6.0 / 120.0; // matches tick_every in the mode file
const VAR_TIMER: u32 = 0;
const VAR_SPOT: u32 = 1;

/// Free-for-all: every player is their own team.
fn teams(w: &WorldView) -> bool {
    w.players[..w.n_players as usize].iter().any(|p| p.team != p.index)
}

fn side_of(w: &WorldView, player: usize) -> usize {
    if teams(w) { w.players[player].team as usize } else { player }
}

fn end_round(ctx: &mut Ctx, w: &WorldView, side: usize) {
    let kind = if teams(w) { 1 } else { 0 };
    ctx.push(Command { op: op::END_ROUND, count: kind, player: side as u32, ..Default::default() });
}

fn move_vein(ctx: &mut Ctx, w: &WorldView) {
    let n = w.mode.n_spots.max(1);
    let current = w.mode.vars[VAR_SPOT as usize] as u32;
    // A different spot than now (when there is more than one).
    let mut spot = rng() % n;
    if n > 1 && spot == current {
        spot = (spot + 1 + rng() % (n - 1)) % n;
    }
    let at = w.mode.spots[spot as usize];
    ctx.push(Command { op: op::SET_ZONE, pos: at, f: [VEIN_RADIUS, 0.0, 0.0, 0.0], ..Default::default() });
    ctx.push(Command { op: op::SET_VAR, count: VAR_SPOT, f: [spot as f32, 0.0, 0.0, 0.0], ..Default::default() });
    ctx.push(Command { op: op::SET_VAR, count: VAR_TIMER, f: [VEIN_SECS, 0.0, 0.0, 0.0], ..Default::default() });
}

fn run(ctx: &mut Ctx) {
    let w = *ctx.world();
    let mut gold = w.mode.points; // this call's view, updated as we add
    for i in 0..ctx.calls().len() {
        let c = ctx.calls()[i];
        if c.script != DIRECTOR || c.actor != ARENA {
            continue;
        }
        let target = c.param.max(1.0);
        match c.event {
            event::MODE_ROUND_START => move_vein(ctx, &w),
            event::MODE_TICK => {
                // The vein.
                let left = w.mode.vars[VAR_TIMER as usize] - TICK_SECS;
                if left <= 0.0 || w.mode.zone[2] <= 0.0 {
                    move_vein(ctx, &w);
                } else {
                    ctx.push(Command { op: op::SET_VAR, count: VAR_TIMER, f: [left, 0.0, 0.0, 0.0], ..Default::default() });
                }
                // Mining: only a side alone in the vein (0xFE contested, 0xFF empty).
                let owner = w.mode.zone_owner as usize;
                if owner < MAX_PLAYERS {
                    let amount = MINE_RATE * TICK_SECS;
                    gold[owner] += amount;
                    ctx.push(Command { op: op::ADD_POINTS, player: owner as u32, f: [amount, 0.0, 0.0, 0.0], ..Default::default() });
                    if gold[owner] >= target {
                        end_round(ctx, &w, owner);
                        return;
                    }
                }
                // Mark the richest side's players (nobody while tied or at zero).
                let best = gold.iter().copied().fold(0.0f32, f32::max);
                let leaders = gold.iter().filter(|&&g| g == best).count();
                for p in 0..w.n_players as usize {
                    let lead = best > 0.0 && leaders == 1 && gold[side_of(&w, p)] == best;
                    let marked = w.mode.marks & (1 << p) != 0;
                    if lead != marked {
                        ctx.push(Command { op: op::MARK, player: p as u32, count: lead as u32, ..Default::default() });
                    }
                }
            }
            event::MODE_KILL => {
                let victim = c.target as usize;
                let killer = c.value;
                if killer < 0.0 || victim >= w.n_players as usize {
                    continue;
                }
                let (vs, ks) = (side_of(&w, victim), side_of(&w, killer as usize));
                let stolen = gold[vs] * STEAL;
                if vs != ks && stolen > 0.0 {
                    gold[vs] -= stolen;
                    gold[ks] += stolen;
                    ctx.push(Command { op: op::ADD_POINTS, player: vs as u32, f: [-stolen, 0.0, 0.0, 0.0], ..Default::default() });
                    ctx.push(Command { op: op::ADD_POINTS, player: ks as u32, f: [stolen, 0.0, 0.0, 0.0], ..Default::default() });
                    if gold[ks] >= target {
                        end_round(ctx, &w, ks);
                        return;
                    }
                }
            }
            event::MODE_TIMEOUT => {
                let best = gold.iter().copied().fold(0.0f32, f32::max);
                let mut top = (0..MAX_PLAYERS).filter(|&s| best > 0.0 && gold[s] == best);
                match (top.next(), top.next()) {
                    (Some(s), None) => end_round(ctx, &w, s),
                    _ => {
                        ctx.push(Command { op: op::END_ROUND, count: 2, ..Default::default() });
                    }
                }
                return;
            }
            _ => {}
        }
    }
}

ss_mod_api::export_mod!(run);
