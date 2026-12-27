//! World entities (decoys, turrets, fields, props, tethers, anchors, fuses, the
//! closing ring, shield/ability pips) and screen-space UI (card pick, law vote,
//! panels). Two instanced pipelines; instance lists are rebuilt each frame into
//! preallocated buffers.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use ss_sim::entities::DeployKind;
use ss_sim::projectile::FieldKind;
use ss_sim::world::World;

use crate::color::{Style, hex};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct XInst {
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 4],
    pub d: [f32; 4],
}

pub mod ent {
    pub const DECOY: f32 = 0.0;
    pub const TURRET: f32 = 1.0;
    pub const ATTRACT: f32 = 2.0;
    pub const ERASE: f32 = 3.0;
    pub const SLOW: f32 = 4.0;
    pub const GHOST: f32 = 5.0;
    pub const CRATE: f32 = 6.0;
    pub const BARREL: f32 = 7.0;
    pub const TETHER: f32 = 8.0;
    pub const ANCHOR: f32 = 9.0;
    pub const FUSE: f32 = 10.0;
    pub const RING: f32 = 11.0;
    pub const SHIELD: f32 = 12.0;
    pub const ABILITY: f32 = 13.0;
    pub const FROZEN: f32 = 14.0;
    pub const BOUNTY: f32 = 15.0;
    /// Objective zone (King of the Hill, mod modes): `c.y` = capture progress 0..1,
    /// `c.z` = 1 while contested.
    pub const ZONE: f32 = 16.0;
    /// Hot Potato bomb over its carrier: `c.y` = fuse left 0..1.
    pub const BOMB: f32 = 17.0;
    /// Sawblade: `a.z` = radius.
    pub const SAW: f32 = 18.0;
    /// Steel block (map physics box).
    pub const STEEL: f32 = 19.0;
    /// Sawblade track: segment `a.xy -> a.zw`, half-width `d.x`.
    pub const RAIL: f32 = 20.0;
}

pub mod uik {
    pub const BACKDROP: f32 = 0.0;
    pub const CARD: f32 = 1.0;
    pub const BLOB: f32 = 2.0;
    pub const PANEL: f32 = 3.0;
    pub const MARKER: f32 = 4.0;
    /// Full-screen phase wipe: `c.y` progress 0..1, `b` fill, `d` accent colour.
    pub const WIPE: f32 = 5.0;
    /// The picker's bendy arm ([`UiBatch::arm`](super::UiBatch::arm)).
    pub const ARM: f32 = 6.0;
    /// Translucent disc with a ring (touch controls): `b` fill rgba, `d` ring rgba, `a.z` radius.
    pub const DISC: f32 = 7.0;
}

/// One card for [`UiBatch::card`].
#[derive(Clone, Copy, Debug)]
pub struct CardInst {
    pub center: Vec2,
    pub half: Vec2,
    /// Tilt in radians, clockwise, at most half a radian either way.
    pub angle: f32,
    /// Art colour (linear) and opacity.
    pub color: [f32; 4],
    /// 0 back face .. 1 front face.
    pub flip: f32,
    pub hover: f32,
    pub chosen: f32,
    /// 0 in the shade .. 1 fully lit.
    pub lit: f32,
    pub icon: f32,
    /// 0 common, 1 uncommon, 2 rare.
    pub rarity: f32,
    pub seed: f32,
    /// 0 card, 1 ability, 2 ability mod, 3 arena law.
    pub kind: f32,
    /// Animated-art motif (`CardAnim` index).
    pub motif: f32,
}

/// Screen-space UI instances, filled by the HUD each frame.
pub struct UiBatch {
    items: Vec<XInst>,
    cap: usize,
}

impl UiBatch {
    pub fn with_capacity(cap: usize) -> Self {
        Self { items: Vec::with_capacity(cap), cap }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn push(&mut self, x: XInst) {
        if self.items.len() < self.cap {
            self.items.push(x);
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn as_slice(&self) -> &[XInst] {
        &self.items
    }

    /// A card (see `fs_ui` for how the look is built up).
    pub fn card(&mut self, c: &CardInst) {
        let turn = ((c.angle.clamp(-0.5, 0.5) + 0.5) * 4096.0).round();
        self.push(XInst {
            a: [c.center.x, c.center.y, c.half.x, c.half.y],
            b: c.color,
            c: [uik::CARD, c.flip, c.hover, c.icon + 64.0 * turn],
            d: [c.rarity + 4.0 * (c.lit.clamp(0.0, 1.0) * 63.0).round(), c.seed, c.chosen, c.kind + 4.0 * c.motif],
        });
    }

    /// A bendy arm from `shoulder` to `hand` (pixels), bowed by `bend` pixels to
    /// its side, `width` thick. `front` draws only the fingers, which go over
    /// the held card; without it the arm and palm go behind.
    #[allow(clippy::too_many_arguments)]
    pub fn arm(&mut self, shoulder: Vec2, hand: Vec2, bend: f32, width: f32, angle: f32, front: bool, color: [f32; 4]) {
        let s = shoulder - hand;
        let mid = s * 0.5 + s.perp().normalize_or_zero() * bend;
        let reach = s.abs().max(mid.abs()) + Vec2::splat(width * 3.0);
        self.push(XInst {
            a: [hand.x, hand.y, reach.x, reach.y],
            b: color,
            c: [uik::ARM, s.x, -s.y, mid.x],
            d: [-mid.y, width, angle, front as u8 as f32],
        });
    }

    /// Rounded panel: `center`/`half` in pixels, linear colours.
    pub fn panel(&mut self, center: Vec2, half: Vec2, fill: [f32; 4], border: [f32; 4]) {
        self.push(XInst { a: [center.x, center.y, half.x, half.y], b: fill, c: [uik::PANEL, 0.0, 0.0, 0.0], d: border });
    }
}

pub struct Extras {
    p_entity: wgpu::RenderPipeline,
    p_ui: wgpu::RenderPipeline,
    ent_buf: wgpu::Buffer,
    ui_buf: wgpu::Buffer,
    ents: Vec<XInst>,
    pub ui: UiBatch,
    n_ent: u32,
    n_ui: u32,
}

const ENT_CAP: usize = 256;
const UI_CAP: usize = 256;
const STRIDE: u64 = std::mem::size_of::<XInst>() as u64;

impl Extras {
    pub fn new(device: &wgpu::Device, layout: &wgpu::PipelineLayout, hdr: wgpu::TextureFormat, output: wgpu::TextureFormat) -> Self {
        let src = concat!(include_str!("shaders/common.wgsl"), include_str!("shaders/extras.wgsl"));
        let module = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("extras"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4];
        let buffers =
            [Some(wgpu::VertexBufferLayout { array_stride: STRIDE, step_mode: wgpu::VertexStepMode::Instance, attributes: &attrs })];
        let pipe = |label: &str, vs: &str, fs: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let buf = |label: &str, n: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: STRIDE * n as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            p_entity: pipe("entities", "vs_entity", "fs_entity", hdr),
            p_ui: pipe("ui", "vs_ui", "fs_ui", output),
            ent_buf: buf("entities", ENT_CAP),
            ui_buf: buf("ui", UI_CAP),
            ents: Vec::with_capacity(ENT_CAP),
            ui: UiBatch::with_capacity(UI_CAP),
            n_ent: 0,
            n_ui: 0,
        }
    }

    fn ent(&mut self, x: XInst) {
        if self.ents.len() < ENT_CAP {
            self.ents.push(x);
        }
    }

    /// Rebuild world-entity instances from the sim state.
    pub fn build_world(&mut self, world: &World, alpha: f32) {
        self.ents.clear();
        let owner_col = |o: u8| {
            let c = hex(Style::owner(o as usize));
            [c[0], c[1], c[2], 1.0]
        };
        if let Some(r) = world.ring_radius() {
            // Full-arena quad; the fragment shader reads centre + radius from `d`.
            let c = world.ring_center();
            let half = world.map.size * 0.5 + Vec2::splat(1.0);
            self.ent(XInst { a: [c.x, c.y, half.x, half.y], b: [1.0; 4], c: [ent::RING, 1.0, 0.0, 0.0], d: [c.x, c.y, r, 0.0] });
        }
        let zone = world.mode.zone;
        if zone.active() {
            // Colour of the side holding it (white when empty, flashing when contested).
            let owner = world.mode.zone_owner;
            let contested = owner == ss_sim::world::CONTESTED;
            let col = if (owner as usize) < ss_sim::MAX_PLAYERS { owner_col(owner) } else { [1.0, 0.95, 0.8, 1.0] };
            let progress = if world.ruleset.mode == ss_sim::ruleset::Mode::Hill {
                let goal = world.capture_goal().max(1.0);
                let lead = if (owner as usize) < ss_sim::MAX_PLAYERS {
                    world.mode.points[owner as usize]
                } else {
                    world.mode.points.iter().copied().fold(0.0, f32::max)
                };
                (lead / goal).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let r = zone.radius;
            self.ent(XInst {
                a: [zone.pos.x, zone.pos.y, r, r],
                b: col,
                c: [ent::ZONE, progress, contested as u32 as f32, 0.0],
                d: [0.0; 4],
            });
        }
        for f in &world.fields {
            let kind = match f.kind {
                FieldKind::Attract => ent::ATTRACT,
                FieldKind::Erase => ent::ERASE,
                FieldKind::SlowBullets => ent::SLOW,
                FieldKind::SlowPlayers | FieldKind::Harm | FieldKind::Mend => ent::GHOST,
            };
            let col = match f.kind {
                FieldKind::SlowBullets => [0.55, 0.85, 1.0, 1.0],
                FieldKind::Harm => [1.0, 0.3, 0.15, 1.0],
                FieldKind::Mend => [0.3, 1.0, 0.5, 1.0],
                _ => owner_col(f.owner),
            };
            // Following fields move with the drawn body, not in sim steps.
            let at = match world.players.get(f.owner as usize) {
                Some(p) if f.follow => p.prev.lerp(p.pos, alpha),
                _ => f.pos,
            };
            let life = (f.timer / f.duration.max(1e-3)).clamp(0.0, 1.0);
            self.ent(XInst { a: [at.x, at.y, f.radius, f.radius], b: col, c: [kind, life, 0.0, 0.0], d: [0.0; 4] });
            // A harmful field around its holder shows as blades circling at its edge.
            if f.follow && f.kind == FieldKind::Harm {
                for k in 0..3 {
                    let t = (world.round_ticks as f32 + alpha) * 0.045 + k as f32 * core::f32::consts::TAU / 3.0;
                    let c = at + Vec2::new(t.cos(), t.sin()) * (f.radius - 0.2).max(0.5);
                    self.ent(XInst { a: [c.x, c.y, 0.3, 0.3], b: owner_col(f.owner), c: [ent::SAW, 1.0, 1.0, 0.0], d: [0.0; 4] });
                }
            }
        }
        // Sawblades: tracks first (under everything), then the blades.
        let saw_t = world.round_ticks as f32 - 1.0 + alpha;
        for s in &world.map.saws {
            if s.a != s.b && s.period_ticks != 0 {
                self.ent(XInst {
                    a: [s.a.x, s.a.y, s.b.x, s.b.y],
                    b: [0.3, 0.32, 0.4, 1.0],
                    c: [ent::RAIL, 1.0, 0.0, 0.0],
                    d: [0.07, 0.0, 0.0, 0.0],
                });
            }
        }
        for (k, s) in world.map.saws.iter().enumerate() {
            let c = s.pos(saw_t);
            let spin = if k % 2 == 0 { 1.0 } else { -1.0 };
            self.ent(XInst {
                a: [c.x, c.y, s.radius, s.radius],
                b: [0.78, 0.8, 0.86, 1.0],
                c: [ent::SAW, 1.0, spin, 0.0],
                d: [0.0, k as f32 * 0.61, 0.0, 0.0],
            });
        }
        for p in &world.props {
            let c = p.rect.center();
            let h = (p.rect.max - p.rect.min) * 0.5;
            let (kind, col) = if p.barrel {
                (ent::BARREL, [0.85, 0.12, 0.1, 1.0])
            } else if p.steel {
                (ent::STEEL, hex(0x7C8AA0))
            } else {
                (ent::CRATE, hex(0xC08A55))
            };
            let life = (p.hp / p.max_hp).clamp(0.0, 1.0);
            self.ent(XInst { a: [c.x, c.y, h.x, h.y], b: col, c: [kind, life, 0.0, 0.0], d: [0.0, c.x * 0.13, 0.0, 0.0] });
        }
        for f in &world.fuses {
            self.ent(XInst {
                a: [f.pos.x, f.pos.y, 0.35, 0.35],
                b: owner_col(f.owner),
                c: [ent::FUSE, 1.0 - (f.timer / 0.6).clamp(0.0, 1.0), 0.0, 0.0],
                d: [0.0; 4],
            });
        }
        for (k, d) in world.deployables.iter().enumerate() {
            if !d.alive {
                continue;
            }
            let r = d.radius();
            let kind = match d.kind {
                DeployKind::Decoy => ent::DECOY,
                DeployKind::Turret => ent::TURRET,
            };
            let life = (d.hp / d.max_hp.max(1e-3)).clamp(0.0, 1.0);
            self.ent(XInst {
                a: [d.pos.x, d.pos.y, r, r],
                b: owner_col(d.owner),
                c: [kind, life, d.aim.x, d.aim.y],
                d: [0.0, k as f32 * 0.37, 0.0, 0.0],
            });
        }
        let max_score = world.players.iter().map(|p| p.score).max().unwrap_or(0);
        let leaders = world.players.iter().filter(|p| p.score == max_score).count();
        let bounty = world.law == Some(ss_sim::laws::Law::BountyOnLeader);
        for p in &world.players {
            if !p.alive {
                continue;
            }
            // Cloaked players show no overlays (the body itself is drawn faint).
            if p.cloak > 0.0 {
                continue;
            }
            let pos = p.prev.lerp(p.pos, alpha);
            let col = owner_col(p.index);
            if let Some(a) = p.grapple {
                self.ent(XInst { a: [pos.x, pos.y, a.x, a.y], b: col, c: [ent::TETHER, 1.0, 0.0, 0.0], d: [0.035, 0.0, 0.0, 0.0] });
            }
            if let Some(a) = p.anchor {
                let life = (p.anchor_timer / ss_sim::abilities::ANCHOR_WINDOW).clamp(0.0, 1.0);
                self.ent(XInst { a: [a.x, a.y, 0.45, 0.45], b: [0.25, 1.0, 0.7, 1.0], c: [ent::ANCHOR, life, 0.0, 0.0], d: [0.0; 4] });
            }
            if p.silence <= 0.0 && (p.shield < 0.999 || p.guarding) {
                self.ent(XInst {
                    a: [pos.x, pos.y - 0.78, 0.6, 0.1],
                    b: col,
                    c: [ent::SHIELD, p.shield.clamp(0.0, 1.0), if p.guarding { 1.0 } else { 0.0 }, 0.0],
                    d: [0.0; 4],
                });
            }
            if p.ability_max > 0 {
                let ready =
                    if p.ability_charges > 0 { 1.0 } else { 1.0 - (p.ability_recharge / p.ability_cooldown.max(1e-3)).clamp(0.0, 1.0) };
                self.ent(XInst {
                    a: [pos.x - 0.75, pos.y + 1.0, 0.13, 0.13],
                    b: col,
                    c: [ent::ABILITY, ready, p.ability_charges as f32, p.ability_max as f32],
                    d: [0.0; 4],
                });
            }
            if p.temp_hp > 0.0 || p.auto_block > 0.0 {
                let c = if p.auto_block > 0.0 { col } else { [1.0, 0.85, 0.35, 1.0] };
                self.ent(XInst { a: [pos.x, pos.y, 0.85, 0.85], b: c, c: [ent::ERASE, 1.0, 0.0, 0.0], d: [0.0; 4] });
            }
            if p.silence > 0.0 {
                // An empty, greyed-out shield meter: no block right now.
                self.ent(XInst {
                    a: [pos.x, pos.y - 0.78, 0.6, 0.1],
                    b: [0.5, 0.5, 0.55, 1.0],
                    c: [ent::SHIELD, 0.0, 0.0, 0.0],
                    d: [0.0; 4],
                });
            }
            if p.freeze_timer > 0.0 {
                self.ent(XInst { a: [pos.x, pos.y, 0.65, 0.65], b: [1.0; 4], c: [ent::FROZEN, 1.0, 0.0, 0.0], d: [0.0; 4] });
            }
            // Crown: the bounty leader, a mod mode's marked players, the Last Stand boss.
            let i = p.index as usize;
            let marked = i < 16 && world.mode.marks & (1 << i) != 0;
            let boss = world.ruleset.mode == ss_sim::ruleset::Mode::LastStand && world.mode.boss as usize == i;
            if (bounty && max_score > 0 && leaders == 1 && p.score == max_score) || marked || boss {
                self.ent(XInst { a: [pos.x, pos.y, 0.9, 0.9], b: [1.0; 4], c: [ent::BOUNTY, 1.0, 0.0, 0.0], d: [0.0; 4] });
            }
            if let Some(fuse) = world.bomb_fuse(i) {
                let len = world.mode.fuse_len[i].max(1e-3);
                self.ent(XInst {
                    a: [pos.x, pos.y + 1.35, 0.34, 0.34],
                    b: [1.0; 4],
                    c: [ent::BOMB, (fuse / len).clamp(0.0, 1.0), 0.0, 0.0],
                    d: [0.0; 4],
                });
            }
        }
    }

    pub fn upload(&mut self, queue: &wgpu::Queue) {
        self.n_ent = self.ents.len() as u32;
        if self.n_ent > 0 {
            queue.write_buffer(&self.ent_buf, 0, bytemuck::cast_slice(&self.ents));
        }
        self.n_ui = self.ui.len() as u32;
        if self.n_ui > 0 {
            queue.write_buffer(&self.ui_buf, 0, bytemuck::cast_slice(self.ui.as_slice()));
        }
    }

    /// Draw world entities (scene pass, HDR). Returns draw calls.
    pub fn draw_world(&self, rp: &mut wgpu::RenderPass<'_>) -> u32 {
        if self.n_ent == 0 {
            return 0;
        }
        rp.set_pipeline(&self.p_entity);
        rp.set_vertex_buffer(0, self.ent_buf.slice(..self.n_ent as u64 * STRIDE));
        rp.draw(0..6, 0..self.n_ent);
        1
    }

    /// Draw screen-space UI (composite pass, LDR). Returns draw calls.
    pub fn draw_ui(&self, rp: &mut wgpu::RenderPass<'_>) -> u32 {
        if self.n_ui == 0 {
            return 0;
        }
        rp.set_pipeline(&self.p_ui);
        rp.set_vertex_buffer(0, self.ui_buf.slice(..self.n_ui as u64 * STRIDE));
        rp.draw(0..6, 0..self.n_ui);
        1
    }

    pub fn entity_count(&self) -> u32 {
        self.n_ent
    }
}
