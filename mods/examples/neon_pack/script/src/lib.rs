//! neon_pack scripts: three effects that data alone can't express.
//!
//! * `neon_pack:sniper` (On Bounce): fire one bullet from the bounce point aimed
//!   *exactly* at the nearest living enemy (reads the world snapshot).
//! * `neon_pack:tether` (On Hit): yank the hit enemy toward the shooter and slow them.
//! * `neon_pack:dice` (On Fire): 1-in-6 chance (host RNG, deterministic) to also
//!   fire a full ring of bullets.

use ss_mod_api::guest::{Ctx, rng};
use ss_mod_api::{Command, name_hash, op, status};

const SNIPER: u32 = name_hash("neon_pack:sniper");
const TETHER: u32 = name_hash("neon_pack:tether");
const DICE: u32 = name_hash("neon_pack:dice");
const ZAP: u32 = name_hash("neon_pack:zap");
const NOVA: u32 = name_hash("neon_pack:nova");

fn norm(x: f32, y: f32) -> (f32, f32, f32) {
    let l = (x * x + y * y).sqrt();
    if l > 1e-4 { (x / l, y / l, l) } else { (1.0, 0.0, 0.0) }
}

fn run(ctx: &mut Ctx) {
    let world = *ctx.world();
    let players = &world.players[..world.n_players as usize];
    for i in 0..ctx.calls().len() {
        let c = ctx.calls()[i];
        let me = c.actor as usize;
        if me >= players.len() {
            continue;
        }
        match c.script {
            SNIPER => {
                // Nearest living enemy to the bounce point.
                let mut best: Option<(f32, [f32; 2])> = None;
                for p in players {
                    if p.index as usize != me && p.alive != 0 {
                        let (dx, dy) = (p.pos[0] - c.pos[0], p.pos[1] - c.pos[1]);
                        let d2 = dx * dx + dy * dy;
                        if best.is_none_or(|(b, _)| d2 < b) {
                            best = Some((d2, p.pos));
                        }
                    }
                }
                if let Some((_, t)) = best {
                    let (dx, dy, _) = norm(t[0] - c.pos[0], t[1] - c.pos[1]);
                    let (_, _, speed) = norm(c.dir[0], c.dir[1]);
                    let speed = speed.max(30.0);
                    ctx.push(Command {
                        op: op::SPAWN,
                        player: c.actor,
                        count: 1,
                        pos: c.pos,
                        vel: [dx * speed, dy * speed],
                        f: [c.value * c.param, 0.0, 0.0, 0.0],
                        ..Default::default()
                    });
                    ctx.push(Command { op: op::VFX, player: c.actor, effect: ZAP, pos: c.pos, vel: [dx * 4.0, dy * 4.0], f: [1.0, 0.0, 0.0, 0.0], ..Default::default() });
                }
            }
            TETHER => {
                let t = c.target as usize;
                if t < players.len() && t != me && players[t].alive != 0 {
                    let a = players[me].pos;
                    let b = players[t].pos;
                    let (dx, dy, _) = norm(a[0] - b[0], a[1] - b[1]);
                    let pull = 9.0 + c.param;
                    ctx.push(Command { op: op::IMPULSE, player: c.target, count: c.actor, vel: [dx * pull, dy * pull + 3.0], ..Default::default() });
                    ctx.push(Command { op: op::STATUS, player: c.target, count: c.actor, effect: status::SLOW, f: [0.35, 0.8, 0.0, 0.0], ..Default::default() });
                    ctx.push(Command { op: op::VFX, player: c.actor, effect: ZAP, pos: b, vel: [dx * (a[0] - b[0]).abs(), dy * (a[1] - b[1]).abs()], f: [1.0, 0.0, 0.0, 0.0], ..Default::default() });
                }
            }
            DICE => {
                if rng() % 6 == 0 {
                    let p = players[me];
                    ctx.push(Command {
                        op: op::SPAWN,
                        player: c.actor,
                        count: 10,
                        pos: [p.pos[0] + p.aim[0] * 0.8, p.pos[1] + p.aim[1] * 0.8],
                        vel: [p.aim[0] * 28.0, p.aim[1] * 28.0],
                        f: [c.value * 0.5, 6.0, 0.0, 0.0],
                        ..Default::default()
                    });
                    ctx.push(Command { op: op::VFX, player: c.actor, effect: NOVA, pos: p.pos, vel: [0.0, 1.0], f: [0.6, 0.0, 0.0, 0.0], ..Default::default() });
                }
            }
            _ => {}
        }
    }
}

ss_mod_api::export_mod!(run);
