//! Static map geometry and its collision acceleration grid.
//!
//! Maps are authored as axis-aligned solid rectangles (fits the flat,
//! geometric Neon Ink look). At load time the rects are rasterised into a
//! uniform grid where each cell lists the rects within `GRID_MARGIN` of it, so
//! a small projectile only ever checks the single cell containing its centre.

use glam::Vec2;
use ss_core::time::TICK_HZ;

use crate::MAX_PLAYERS;
use crate::player::PLAYER_HALF;

/// Minimum thickness of any solid rect. Projectile sub-stepping guarantees
/// bullets move at most half this per sub-step, which makes tunnelling impossible.
pub const MIN_THICKNESS: f32 = 0.5;
/// Max distance a projectile may travel in one sub-step.
pub const MAX_SUBSTEP_TRAVEL: f32 = MIN_THICKNESS * 0.5;
/// Cell size of the static collision grid.
pub const GRID_CELL: f32 = 1.0;
/// Rects are registered in every cell within this margin, so a circle of
/// radius <= margin only needs to query the cell containing its centre.
pub const GRID_MARGIN: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) }
    }

    #[inline]
    pub fn overlaps_aabb(&self, c: Vec2, h: Vec2) -> bool {
        c.x + h.x > self.min.x && c.x - h.x < self.max.x && c.y + h.y > self.min.y && c.y - h.y < self.max.y
    }

    pub fn center(&self) -> Vec2 {
        (self.min + self.max) * 0.5
    }
}

/// Surfaces at most this steep can be stood and walked on (`normal.y`, about 53 degrees).
pub const WALKABLE_NY: f32 = 0.6;

/// A solid box turned by an angle: ramps, roofs, tilted blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tilted {
    pub center: Vec2,
    pub half: Vec2,
    /// (cos, sin) of the counter-clockwise turn.
    pub rot: Vec2,
}

impl Tilted {
    /// `degrees` counter-clockwise. Uses the sim's own trigonometry, so every platform
    /// gets the same block.
    pub fn new(center: Vec2, size: Vec2, degrees: f32) -> Self {
        Self { center, half: size * 0.5, rot: ss_core::dmath::from_angle(degrees * (core::f32::consts::PI / 180.0)) }
    }

    #[inline]
    fn to_local(self, p: Vec2) -> Vec2 {
        let d = p - self.center;
        Vec2::new(d.x * self.rot.x + d.y * self.rot.y, d.y * self.rot.x - d.x * self.rot.y)
    }

    #[inline]
    fn turn(&self, v: Vec2) -> Vec2 {
        Vec2::new(v.x * self.rot.x - v.y * self.rot.y, v.x * self.rot.y + v.y * self.rot.x)
    }

    #[inline]
    fn local_rect(&self) -> Rect {
        Rect { min: -self.half, max: self.half }
    }

    /// Half extents of the axis-aligned box around it.
    pub fn extent(&self) -> Vec2 {
        let r = self.rot.abs();
        Vec2::new(self.half.x * r.x + self.half.y * r.y, self.half.x * r.y + self.half.y * r.x)
    }

    /// The axis-aligned box around it.
    pub fn bounds(&self) -> Rect {
        let e = self.extent();
        Rect { min: self.center - e, max: self.center + e }
    }

    pub fn contains(&self, p: Vec2) -> bool {
        let l = self.to_local(p).abs();
        l.x < self.half.x && l.y < self.half.y
    }

    /// Push a circle out. Returns the contact normal if they overlapped.
    #[inline]
    pub fn push_circle_out(&self, p: &mut Vec2, r: f32) -> Option<Vec2> {
        let mut l = self.to_local(*p);
        let n = push_circle_out(&self.local_rect(), &mut l, r)?;
        *p = self.center + self.turn(l);
        Some(self.turn(n))
    }

    pub fn overlaps_circle(&self, p: Vec2, r: f32) -> bool {
        let l = self.to_local(p);
        l.distance_squared(l.clamp(-self.half, self.half)) < r * r
    }

    /// Overlap with an axis-aligned box (separating axes).
    pub fn overlaps_aabb(&self, c: Vec2, h: Vec2) -> bool {
        if !self.bounds().overlaps_aabb(c, h) {
            return false;
        }
        let (l, r) = (self.to_local(c).abs(), self.rot.abs());
        l.x < self.half.x + h.x * r.x + h.y * r.y && l.y < self.half.y + h.x * r.y + h.y * r.x
    }

    /// Segment `a`-`b` crosses it.
    pub fn hits_segment(&self, a: Vec2, b: Vec2) -> bool {
        seg_hits_rect(self.to_local(a), self.to_local(b), &self.local_rect())
    }

    /// The face that points up: its left end, right end and normal.
    pub fn top_face(&self) -> (Vec2, Vec2, Vec2) {
        let (x, y) = (self.turn(Vec2::new(self.half.x, 0.0)), self.turn(Vec2::new(0.0, self.half.y)));
        // Out of the four faces, the one whose normal is most upright.
        let (up, along) = if self.rot.x.abs() >= self.rot.y.abs() { (y, x) } else { (x, y) };
        let up = if up.y < 0.0 { -up } else { up };
        let along = if along.x < 0.0 { -along } else { along };
        let n = ss_core::dmath::normalize_or(up, Vec2::Y);
        (self.center + up - along, self.center + up + along, n)
    }

    /// Height of the upward face at `x` (`None` beside it).
    pub fn height_at(&self, x: f32) -> Option<f32> {
        let (a, b, _) = self.top_face();
        (x >= a.x && x <= b.x).then(|| a.y + (b.y - a.y) * ((x - a.x) / (b.x - a.x).max(1e-3)))
    }

    /// Can its upward face be walked on?
    pub fn walkable(&self) -> bool {
        self.top_face().2.y >= WALKABLE_NY
    }
}

/// Segment `a`-`b` crosses rect `r` (slab test, plain IEEE ops).
pub fn seg_hits_rect(a: Vec2, b: Vec2, r: &Rect) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (o, dd, lo, hi) in [(a.x, d.x, r.min.x, r.max.x), (a.y, d.y, r.min.y, r.max.y)] {
        if dd.abs() < 1e-6 {
            if o <= lo || o >= hi {
                return false;
            }
        } else {
            let inv = 1.0 / dd;
            let (mut ta, mut tb) = ((lo - o) * inv, (hi - o) * inv);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 >= t1 {
                return false;
            }
        }
    }
    true
}

#[derive(Debug, Clone)]
pub struct MapError(pub String);

#[derive(Clone, Debug)]
pub struct Map {
    pub name: String,
    pub size: Vec2,
    pub rects: Vec<Rect>,
    /// Turned boxes: slopes and tilted blocks.
    pub tilted: Vec<Tilted>,
    /// No walls around the arena: touching its left, right or bottom edge hurts and
    /// throws the player back in, and shots fly out.
    pub open: bool,
    /// One spawn per player slot (`MAX_PLAYERS` entries, see [`Map::new`]).
    pub spawns: Vec<Vec2>,
    /// How many spawns the map itself declared (the rest are derived).
    pub declared_spawns: usize,
    /// Objective spots (King of the Hill zones, mod-mode spots), most central first.
    /// Derived from the platforms unless the map declares its own ([`Map::with_zones`]).
    pub zones: Vec<Vec2>,
    /// Physics boxes placed at every round start (see [`Map::with_features`]).
    pub boxes: Vec<MapBox>,
    /// Sawblade hazards (see [`Saw`]).
    pub saws: Vec<Saw>,
    grid_w: u32,
    grid_h: u32,
    cell_start: Vec<u32>,
    cell_items: Vec<u16>,
}

impl Map {
    pub fn new(name: impl Into<String>, size: Vec2, rects: Vec<Rect>, spawns: Vec<Vec2>) -> Result<Self, MapError> {
        Self::with_tilted(name, size, rects, Vec::new(), spawns)
    }

    /// [`Map::new`] with turned boxes as well.
    pub fn with_tilted(
        name: impl Into<String>,
        size: Vec2,
        rects: Vec<Rect>,
        tilted: Vec<Tilted>,
        spawns: Vec<Vec2>,
    ) -> Result<Self, MapError> {
        let name = name.into();
        let mut spawns = spawns;
        if !(10.0..=200.0).contains(&size.x) || !(8.0..=120.0).contains(&size.y) {
            return Err(MapError(format!("map size {size:?} out of range (10..200 x 8..120 m)")));
        }
        if spawns.is_empty() {
            return Err(MapError("map needs at least one spawn point".into()));
        }
        if spawns.len() > MAX_PLAYERS {
            return Err(MapError(format!("map declares {} spawns, at most {MAX_PLAYERS}", spawns.len())));
        }
        for (i, sp) in spawns.iter().enumerate() {
            let inside_bounds = sp.x > 0.5 && sp.y > 0.5 && sp.x < size.x - 0.5 && sp.y < size.y - 0.5;
            if !inside_bounds || body_hits(&rects, &tilted, *sp) {
                return Err(MapError(format!("spawn {i} at {sp:?} is outside the map or inside a solid")));
            }
        }
        let given = spawns.len();
        if rects.len() + tilted.len() > u16::MAX as usize {
            return Err(MapError("too many rects".into()));
        }
        for (i, r) in rects.iter().enumerate() {
            let s = r.max - r.min;
            if s.x < MIN_THICKNESS || s.y < MIN_THICKNESS {
                return Err(MapError(format!("rect {i} thinner than {MIN_THICKNESS}: {r:?}")));
            }
        }
        for (i, t) in tilted.iter().enumerate() {
            if t.half.min_element() * 2.0 < MIN_THICKNESS || !t.center.is_finite() || !t.half.is_finite() || !t.rot.is_finite() {
                return Err(MapError(format!("tilted block {i} thinner than {MIN_THICKNESS}: {t:?}")));
            }
        }
        // Tilted blocks are registered by the box around them, after the rects.
        let boxes: Vec<Rect> = rects.iter().copied().chain(tilted.iter().map(Tilted::bounds)).collect();
        let grid_w = (size.x / GRID_CELL).ceil() as u32;
        let grid_h = (size.y / GRID_CELL).ceil() as u32;
        let ncell = (grid_w * grid_h) as usize;

        // Two-pass counting build: count, prefix-sum, fill. Deterministic order.
        let mut counts = vec![0u32; ncell + 1];
        let cells_for = |r: &Rect| {
            let x0 = (((r.min.x - GRID_MARGIN) / GRID_CELL).floor().max(0.0)) as u32;
            let y0 = (((r.min.y - GRID_MARGIN) / GRID_CELL).floor().max(0.0)) as u32;
            let x1 = ((((r.max.x + GRID_MARGIN) / GRID_CELL).floor()) as u32).min(grid_w - 1);
            let y1 = ((((r.max.y + GRID_MARGIN) / GRID_CELL).floor()) as u32).min(grid_h - 1);
            (x0, y0, x1, y1)
        };
        for r in &boxes {
            let (x0, y0, x1, y1) = cells_for(r);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    counts[(y * grid_w + x) as usize + 1] += 1;
                }
            }
        }
        for i in 1..counts.len() {
            counts[i] += counts[i - 1];
        }
        let mut fill = counts.clone();
        let mut items = vec![0u16; counts[ncell] as usize];
        for (ri, r) in boxes.iter().enumerate() {
            let (x0, y0, x1, y1) = cells_for(r);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let c = (y * grid_w + x) as usize;
                    items[fill[c] as usize] = ri as u16;
                    fill[c] += 1;
                }
            }
        }
        // Fill every player slot: reuse the declared points with a deterministic offset.
        let free = |p: Vec2| p.x > 0.5 && p.y > 0.5 && p.x < size.x - 0.5 && p.y < size.y - 0.5 && !body_hits(&rects, &tilted, p);
        for i in given..MAX_PLAYERS {
            spawns.push(spread_spawn(spawns[i % given], i / given, free));
        }
        let zones = derive_zones(size, &rects, &tilted);
        Ok(Self {
            name,
            size,
            rects,
            tilted,
            open: false,
            spawns,
            declared_spawns: given,
            zones,
            boxes: Vec::new(),
            saws: Vec::new(),
            grid_w,
            grid_h,
            cell_start: counts,
            cell_items: items,
        })
    }

    /// Replace the derived objective spots with declared ones (at most [`MAX_ZONES`],
    /// each inside the map and not inside a solid). An empty list keeps the derived spots.
    pub fn with_zones(mut self, zones: Vec<Vec2>) -> Result<Self, MapError> {
        if zones.is_empty() {
            return Ok(self);
        }
        if zones.len() > MAX_ZONES {
            return Err(MapError(format!("map declares {} zones, at most {MAX_ZONES}", zones.len())));
        }
        for (i, z) in zones.iter().enumerate() {
            let inside = z.x > 0.5 && z.y > 0.5 && z.x < self.size.x - 0.5 && z.y < self.size.y - 0.5;
            if !inside || self.body_hits(*z) {
                return Err(MapError(format!("zone {i} at {z:?} is outside the map or inside a solid")));
            }
        }
        self.zones = zones;
        Ok(self)
    }

    /// Add interactive features: physics boxes (respawned at every round start) and
    /// sawblades. Boxes must sit inside the map, clear of solids, spawns and each
    /// other; saws must stay inside the map along their whole track.
    pub fn with_features(mut self, boxes: Vec<MapBox>, saws: Vec<Saw>) -> Result<Self, MapError> {
        if boxes.len() > MAX_MAP_BOXES {
            return Err(MapError(format!("map declares {} boxes, at most {MAX_MAP_BOXES}", boxes.len())));
        }
        if saws.len() > MAX_SAWS {
            return Err(MapError(format!("map declares {} saws, at most {MAX_SAWS}", saws.len())));
        }
        for (i, b) in boxes.iter().enumerate() {
            let s = b.size;
            if !(BOX_MIN..=BOX_MAX).contains(&s.x) || !(BOX_MIN..=BOX_MAX).contains(&s.y) {
                return Err(MapError(format!("box {i} size {s:?} out of range ({BOX_MIN}..{BOX_MAX} m)")));
            }
            let r = b.rect();
            let inside = r.min.x > 0.0 && r.min.y > 0.0 && r.max.x < self.size.x && r.max.y < self.size.y;
            // Touching (a box resting on a platform or on another box) is fine.
            let (c, h) = (r.center(), s * 0.5 - Vec2::splat(BOX_TOUCH));
            if !inside || self.aabb_hits(c, h) {
                return Err(MapError(format!("box {i} at {:?} is outside the map or inside a solid", b.pos)));
            }
            if self.spawns[..self.declared_spawns].iter().any(|sp| r.overlaps_aabb(*sp, PLAYER_HALF)) {
                return Err(MapError(format!("box {i} at {:?} overlaps a spawn", b.pos)));
            }
            if boxes[..i].iter().any(|o| o.rect().overlaps_aabb(c, h)) {
                return Err(MapError(format!("box {i} at {:?} overlaps another box", b.pos)));
            }
        }
        for (i, sw) in saws.iter().enumerate() {
            if !(SAW_MIN_RADIUS..=SAW_MAX_RADIUS).contains(&sw.radius) {
                return Err(MapError(format!("saw {i} radius {} out of range ({SAW_MIN_RADIUS}..{SAW_MAX_RADIUS} m)", sw.radius)));
            }
            if !(0.0..1.0).contains(&sw.phase) {
                return Err(MapError(format!("saw {i} phase {} must be in 0..1", sw.phase)));
            }
            if sw.period_ticks != 0 && sw.period_ticks < SAW_MIN_PERIOD {
                return Err(MapError(format!("saw {i} period too short (at least {} s)", SAW_MIN_PERIOD as f32 / TICK_HZ as f32)));
            }
            for p in [sw.a, sw.b] {
                if p.x < 0.0 || p.y < 0.0 || p.x > self.size.x || p.y > self.size.y {
                    return Err(MapError(format!("saw {i} track point {p:?} is outside the map")));
                }
            }
        }
        self.boxes = boxes;
        self.saws = saws;
        Ok(self)
    }

    /// A readable warning when this map has fewer spawn points than `players`
    /// (shared spawns are offset, so players may start close together).
    pub fn spawn_warning(&self, players: usize) -> Option<String> {
        (players > self.declared_spawns).then(|| {
            format!(
                "map \"{}\" has {} spawn points for {players} players: spawns are shared (offset sideways)",
                self.name, self.declared_spawns
            )
        })
    }

    #[inline]
    fn cell_index(&self, p: Vec2) -> Option<usize> {
        if p.x < 0.0 || p.y < 0.0 {
            return None;
        }
        let x = (p.x * (1.0 / GRID_CELL)) as u32;
        let y = (p.y * (1.0 / GRID_CELL)) as u32;
        if x >= self.grid_w || y >= self.grid_h {
            return None;
        }
        Some((y * self.grid_w + x) as usize)
    }

    /// Solids near `p` (valid for query radius <= GRID_MARGIN): rect indices, then
    /// `rects.len()` + tilted block index.
    #[inline]
    pub fn rects_near(&self, p: Vec2) -> &[u16] {
        match self.cell_index(p) {
            Some(c) => &self.cell_items[self.cell_start[c] as usize..self.cell_start[c + 1] as usize],
            None => &[],
        }
    }

    /// Resolve a circle against the map. Returns the contact normal of the
    /// deepest contact if the circle was overlapping (position is pushed out).
    #[inline]
    pub fn resolve_circle(&self, p: &mut Vec2, r: f32) -> Option<Vec2> {
        let mut normal = None;
        if r <= GRID_MARGIN {
            let near = self.rects_near(*p);
            for &ri in near {
                let k = ri as usize;
                let hit = match self.rects.get(k) {
                    Some(rect) => push_circle_out(rect, p, r),
                    None => self.tilted[k - self.rects.len()].push_circle_out(p, r),
                };
                if let Some(n) = hit {
                    normal = Some(n);
                }
            }
        } else {
            // Large projectiles: brute force (rare, and the rect count is small).
            for rect in &self.rects {
                if let Some(n) = push_circle_out(rect, p, r) {
                    normal = Some(n);
                }
            }
            for t in &self.tilted {
                if let Some(n) = t.push_circle_out(p, r) {
                    normal = Some(n);
                }
            }
        }
        normal
    }

    /// Does a player's body at `c` overlap any solid? Bodies are square against flat
    /// blocks and round against tilted ones (see `Player::step`).
    pub fn body_hits(&self, c: Vec2) -> bool {
        body_hits(&self.rects, &self.tilted, c)
    }

    /// Is `p` inside a solid?
    pub fn contains(&self, p: Vec2) -> bool {
        self.rects.iter().any(|r| p.x > r.min.x && p.x < r.max.x && p.y > r.min.y && p.y < r.max.y)
            || self.tilted.iter().any(|t| t.contains(p))
    }

    /// Does segment `a`-`b` cross any solid?
    pub fn blocks_segment(&self, a: Vec2, b: Vec2) -> bool {
        self.rects.iter().any(|r| seg_hits_rect(a, b, r)) || self.tilted.iter().any(|t| t.hits_segment(a, b))
    }

    /// Does an AABB overlap any solid?
    pub fn aabb_hits(&self, c: Vec2, h: Vec2) -> bool {
        self.rects.iter().any(|r| r.overlaps_aabb(c, h)) || self.tilted.iter().any(|t| t.overlaps_aabb(c, h))
    }

    /// Built-in arena for M1/M2: "Foundry", 40 x 22.5 m, enclosed.
    pub fn foundry() -> Self {
        let w = 40.0;
        let h = 22.5;
        let rects = vec![
            // shell
            Rect::new(0.0, 0.0, w, 1.0),
            Rect::new(0.0, 1.0, 1.0, h),
            Rect::new(w - 1.0, 1.0, w, h),
            Rect::new(1.0, h - 1.0, w - 1.0, h),
            // low platforms
            Rect::new(5.0, 5.0, 12.0, 5.6),
            Rect::new(28.0, 5.0, 35.0, 5.6),
            // centre pillar + mid shelf
            Rect::new(19.2, 1.0, 20.8, 3.6),
            Rect::new(16.0, 9.2, 24.0, 9.8),
            // high side ledges
            Rect::new(1.0, 12.6, 7.5, 13.2),
            Rect::new(32.5, 12.6, 39.0, 13.2),
            // floating blocks
            Rect::new(11.5, 13.5, 13.5, 15.5),
            Rect::new(26.5, 13.5, 28.5, 15.5),
            Rect::new(17.0, 16.6, 23.0, 17.2),
        ];
        let spawns = vec![
            // The original 4 (unchanged: 2-4 player matches start exactly as before).
            Vec2::new(8.5, 6.2),
            Vec2::new(31.5, 6.2),
            Vec2::new(4.0, 13.8),
            Vec2::new(36.0, 13.8),
            // 5..16: floor corners, mid shelf, floating blocks, inner floor, low platforms, top shelf.
            Vec2::new(3.0, 1.6),
            Vec2::new(37.0, 1.6),
            Vec2::new(18.0, 10.4),
            Vec2::new(22.0, 10.4),
            Vec2::new(12.5, 16.1),
            Vec2::new(27.5, 16.1),
            Vec2::new(14.5, 1.6),
            Vec2::new(25.5, 1.6),
            Vec2::new(5.8, 6.2),
            Vec2::new(34.2, 6.2),
            Vec2::new(18.5, 17.8),
            Vec2::new(21.5, 17.8),
        ];
        Self::new("Foundry", Vec2::new(w, h), rects, spawns).expect("built-in map is valid")
    }
}

/// Most physics boxes a map may declare (the rest of `MAX_PROPS` is for Volatile Map).
pub const MAX_MAP_BOXES: usize = 16;
/// Most sawblades a map may declare.
pub const MAX_SAWS: usize = 8;
pub const BOX_MIN: f32 = 0.5;
pub const BOX_MAX: f32 = 4.0;
pub const SAW_MIN_RADIUS: f32 = 0.3;
pub const SAW_MAX_RADIUS: f32 = 3.0;
/// Overlap allowed between a declared box and what it rests on (rounding).
pub const BOX_TOUCH: f32 = 0.02;
/// Shortest saw round trip, in ticks (1 s).
pub const SAW_MIN_PERIOD: u32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxKind {
    /// Light wooden crate: pushable, knocked around by shots, breaks.
    Crate,
    /// Heavy steel block: pushable but slow, barely moved by shots, never breaks.
    Steel,
    /// Explosive barrel: light, explodes when broken.
    Barrel,
}

/// A physics box as the map declares it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapBox {
    pub kind: BoxKind,
    /// Bottom-left corner at round start.
    pub pos: Vec2,
    pub size: Vec2,
}

impl MapBox {
    pub fn rect(&self) -> Rect {
        Rect { min: self.pos, max: self.pos + self.size }
    }
}

/// A sawblade: a spinning disc that hurts players and shreds boxes. It glides
/// back and forth between `a` and `b` (eased at the ends) once every
/// `period_ticks`, or sits still at `a` when the period is 0 or `a == b`.
/// Its position is a pure function of the round tick, so it needs no state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Saw {
    pub a: Vec2,
    pub b: Vec2,
    pub radius: f32,
    pub period_ticks: u32,
    /// Start offset along the cycle, 0..1.
    pub phase: f32,
}

impl Saw {
    /// Centre at `t` ticks into the round (fractional for rendering).
    /// Basic IEEE operations only, so the sim gets the same result everywhere.
    pub fn pos(&self, t: f32) -> Vec2 {
        if self.period_ticks == 0 || self.a == self.b {
            return self.a;
        }
        let period = self.period_ticks as f32;
        let u = (t.max(0.0) + self.phase * period) % period / period;
        let tri = 1.0 - (2.0 * u - 1.0).abs();
        let s = tri * tri * (3.0 - 2.0 * tri);
        self.a + (self.b - self.a) * s
    }
}

/// Map file format (built-in maps in `assets/maps/` and mods' `maps/*.ron`).
#[derive(serde::Deserialize, Debug)]
struct MapFile {
    name: String,
    size: (f32, f32),
    rects: Vec<(f32, f32, f32, f32)>,
    /// Turned boxes, centre + size + degrees counter-clockwise: `(cx, cy, w, h, deg)`.
    #[serde(default)]
    tilted: Vec<(f32, f32, f32, f32, f32)>,
    /// No walls: the arena's sides and bottom hurt and throw players back in.
    #[serde(default)]
    open: bool,
    spawns: Vec<(f32, f32)>,
    /// Optional objective spots (King of the Hill zones, mod modes); derived when absent.
    #[serde(default)]
    zones: Vec<(f32, f32)>,
    /// Wooden crates, bottom-left corner + size: `(x, y, w, h)`.
    #[serde(default)]
    crates: Vec<(f32, f32, f32, f32)>,
    /// Steel blocks, `(x, y, w, h)`.
    #[serde(default)]
    steel: Vec<(f32, f32, f32, f32)>,
    /// Explosive barrels, bottom-centre: `(x, y)` (0.7 x 0.9 m).
    #[serde(default)]
    barrels: Vec<(f32, f32)>,
    #[serde(default)]
    saws: Vec<SawFile>,
}

#[derive(serde::Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct SawFile {
    /// Start of the track (or the fixed spot).
    at: (f32, f32),
    /// Other end of the track; absent = the saw stays put.
    #[serde(default)]
    to: Option<(f32, f32)>,
    #[serde(default = "default_saw_radius")]
    radius: f32,
    /// Seconds for a full round trip.
    #[serde(default = "default_saw_secs")]
    secs: f32,
    /// Start offset along the round trip, 0..1.
    #[serde(default)]
    phase: f32,
}

fn default_saw_radius() -> f32 {
    0.9
}
fn default_saw_secs() -> f32 {
    4.0
}

/// Most rects a map file may declare.
pub const MAX_FILE_RECTS: usize = 256;

/// Parse a map file (RON). Used for the built-in maps and for mod maps.
pub fn parse_map(src: &str) -> Result<Map, String> {
    let opts = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let f: MapFile = opts.from_str(src).map_err(|e| format!("map RON: {e}"))?;
    if f.rects.len() + f.tilted.len() > MAX_FILE_RECTS {
        return Err(format!("too many rects (max {MAX_FILE_RECTS})"));
    }
    let rects = f.rects.iter().map(|&(a, b, c, d)| Rect::new(a.min(c), b.min(d), a.max(c), b.max(d))).collect();
    let spawns = f.spawns.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    let zones = f.zones.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    let block = |kind| move |&(x, y, w, h): &(f32, f32, f32, f32)| MapBox { kind, pos: Vec2::new(x, y), size: Vec2::new(w, h) };
    let mut boxes: Vec<MapBox> = f.crates.iter().map(block(BoxKind::Crate)).collect();
    boxes.extend(f.steel.iter().map(block(BoxKind::Steel)));
    boxes.extend(f.barrels.iter().map(|&(x, y)| MapBox { kind: BoxKind::Barrel, pos: Vec2::new(x - 0.35, y), size: Vec2::new(0.7, 0.9) }));
    let mut saws = Vec::with_capacity(f.saws.len());
    for (i, s) in f.saws.iter().enumerate() {
        if !(s.secs == 0.0 || (1.0..=60.0).contains(&s.secs)) {
            return Err(format!("saw {i}: secs must be 0 (still) or 1..60"));
        }
        let a = Vec2::new(s.at.0, s.at.1);
        saws.push(Saw {
            a,
            b: s.to.map_or(a, |(x, y)| Vec2::new(x, y)),
            radius: s.radius,
            period_ticks: (s.secs * TICK_HZ as f32).round() as u32,
            phase: s.phase,
        });
    }
    let tilted = f.tilted.iter().map(|&(x, y, w, h, deg)| Tilted::new(Vec2::new(x, y), Vec2::new(w, h), deg)).collect();
    Map::with_tilted(f.name, Vec2::new(f.size.0, f.size.1), rects, tilted, spawns)
        .map(|m| Map { open: f.open, ..m })
        .and_then(|m| m.with_zones(zones))
        .and_then(|m| m.with_features(boxes, saws))
        .map_err(|e| e.0)
}

/// The built-in map files (besides Foundry, which is defined in code).
pub const BUILTIN_MAP_FILES: &[&str] = &[
    include_str!("../../../assets/maps/sawmill.ron"),
    include_str!("../../../assets/maps/crate_yard.ron"),
    include_str!("../../../assets/maps/grinder.ron"),
    include_str!("../../../assets/maps/pendulum.ron"),
    include_str!("../../../assets/maps/stacks.ron"),
    include_str!("../../../assets/maps/piston_hall.ron"),
    include_str!("../../../assets/maps/steel_garden.ron"),
    include_str!("../../../assets/maps/powder_keg.ron"),
    include_str!("../../../assets/maps/twin_blades.ron"),
    include_str!("../../../assets/maps/staircase.ron"),
    include_str!("../../../assets/maps/pillars.ron"),
    include_str!("../../../assets/maps/the_pit.ron"),
    include_str!("../../../assets/maps/overpass.ron"),
    include_str!("../../../assets/maps/ziggurat.ron"),
    include_str!("../../../assets/maps/shaft.ron"),
    include_str!("../../../assets/maps/longhall.ron"),
    include_str!("../../../assets/maps/box_fort.ron"),
    include_str!("../../../assets/maps/buzzsaw_run.ron"),
    include_str!("../../../assets/maps/crossfire.ron"),
    include_str!("../../../assets/maps/scaffold.ron"),
    include_str!("../../../assets/maps/avalanche.ron"),
    include_str!("../../../assets/maps/hourglass.ron"),
    include_str!("../../../assets/maps/sawtooth.ron"),
    include_str!("../../../assets/maps/junkyard.ron"),
    include_str!("../../../assets/maps/rooftops.ron"),
    include_str!("../../../assets/maps/halfpipe.ron"),
    include_str!("../../../assets/maps/switchback.ron"),
    include_str!("../../../assets/maps/archipelago.ron"),
    include_str!("../../../assets/maps/windmill.ron"),
    include_str!("../../../assets/maps/peaks.ron"),
    include_str!("../../../assets/maps/shards.ron"),
    include_str!("../../../assets/maps/landslide.ron"),
    include_str!("../../../assets/maps/canopy.ron"),
    include_str!("../../../assets/maps/causeway.ron"),
    include_str!("../../../assets/maps/slipway.ron"),
    include_str!("../../../assets/maps/tumbledown.ron"),
];

/// Every built-in map: Foundry first, then the map files in order.
pub fn builtin_maps() -> Vec<Map> {
    let mut v = vec![Map::foundry()];
    v.extend(BUILTIN_MAP_FILES.iter().map(|src| parse_map(src).unwrap_or_else(|e| panic!("built-in map is invalid: {e}"))));
    v
}

fn body_hits(rects: &[Rect], tilted: &[Tilted], c: Vec2) -> bool {
    rects.iter().any(|r| r.overlaps_aabb(c, PLAYER_HALF)) || tilted.iter().any(|t| t.overlaps_circle(c, PLAYER_HALF.x))
}

/// Most objective spots a map has.
pub const MAX_ZONES: usize = 8;

/// Standing spots on top of every platform at least 3 m wide (1 m above its top
/// edge, at its centre), most central first (ties: left first). Deterministic.
fn derive_zones(size: Vec2, rects: &[Rect], tilted: &[Tilted]) -> Vec<Vec2> {
    let free = |p: Vec2| p.x > 0.5 && p.y > 0.5 && p.x < size.x - 0.5 && p.y < size.y - 0.5 && !body_hits(rects, tilted, p);
    let centre = size * 0.5;
    let mut spots: Vec<Vec2> = rects
        .iter()
        .filter(|r| r.max.x - r.min.x >= 3.0 && r.max.y < size.y - 1.5)
        .map(|r| Vec2::new((r.min.x + r.max.x) * 0.5, r.max.y + 1.0))
        .filter(|&p| free(p))
        .collect();
    if spots.is_empty() {
        spots.push(centre);
    }
    spots.sort_by(|a, b| a.distance_squared(centre).total_cmp(&b.distance_squared(centre)).then(a.x.total_cmp(&b.x)));
    spots.dedup_by(|a, b| a.distance_squared(*b) < 1.0);
    spots.truncate(MAX_ZONES);
    spots
}

/// Spawn for the `k`-th reuse (k >= 1) of `base`: alternately right / left of it in
/// 1.2 m steps, the first free position wins (falls back to `base` itself).
fn spread_spawn(base: Vec2, k: usize, free: impl Fn(Vec2) -> bool) -> Vec2 {
    const STEP: f32 = 1.2;
    let side = if k % 2 == 1 { 1.0 } else { -1.0 };
    let dist = k.div_ceil(2) as f32 * STEP;
    for d in [side * dist, -side * dist, side * STEP * 0.5, -side * STEP * 0.5] {
        let p = base + Vec2::new(d, 0.0);
        if free(p) {
            return p;
        }
    }
    base
}

/// Push a circle out of a rect. Returns the push normal if they overlapped.
#[inline]
pub fn push_circle_out(rect: &Rect, p: &mut Vec2, r: f32) -> Option<Vec2> {
    let cx = p.x.clamp(rect.min.x, rect.max.x);
    let cy = p.y.clamp(rect.min.y, rect.max.y);
    let dx = p.x - cx;
    let dy = p.y - cy;
    let d2 = dx * dx + dy * dy;
    if d2 >= r * r {
        return None;
    }
    if d2 > 1e-10 {
        let d = d2.sqrt();
        let n = Vec2::new(dx / d, dy / d);
        *p += n * (r - d);
        Some(n)
    } else {
        // Centre inside the rect: push out along the axis of least penetration.
        let left = p.x - rect.min.x;
        let right = rect.max.x - p.x;
        let down = p.y - rect.min.y;
        let up = rect.max.y - p.y;
        let m = left.min(right).min(down).min(up);
        let n = if m == up {
            Vec2::Y
        } else if m == down {
            Vec2::NEG_Y
        } else if m == left {
            Vec2::NEG_X
        } else {
            Vec2::X
        };
        *p += n * (m + r);
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_maps_are_valid() {
        let mut bad = Vec::new();
        for src in BUILTIN_MAP_FILES {
            if let Err(e) = parse_map(src) {
                bad.push(format!("{}: {e}", src.lines().nth(2).unwrap_or("?").trim()));
            }
        }
        assert!(
            bad.is_empty(),
            "invalid built-in maps:
{}",
            bad.join(
                "
"
            )
        );
        let maps = builtin_maps();
        assert!(maps.len() > 20);
        for (i, m) in maps.iter().enumerate() {
            assert!(maps[..i].iter().all(|o| o.name != m.name), "duplicate map name {}", m.name);
            // Small enough for the renderer's shadow casters / VFX collision lists.
            assert!(m.rects.len() + m.tilted.len() <= 32, "{} has {} solids", m.name, m.rects.len() + m.tilted.len());
            // Every map in the list has at least 4 real spawns, well apart.
            assert!(m.declared_spawns >= 4, "{} declares {} spawns", m.name, m.declared_spawns);
            for (k, a) in m.spawns[..m.declared_spawns].iter().enumerate() {
                for b in &m.spawns[k + 1..m.declared_spawns] {
                    assert!(a.distance(*b) > 2.0, "{}: spawns {a:?} and {b:?} too close", m.name);
                }
                // Not standing in a blade's path at round start.
                for s in &m.saws {
                    assert!(s.pos(0.0).distance(*a) > s.radius + 2.0, "{}: spawn {a:?} next to a saw", m.name);
                }
            }
        }
    }

    #[test]
    fn saw_moves_back_and_forth() {
        let s = Saw { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0), radius: 1.0, period_ticks: 240, phase: 0.0 };
        assert_eq!(s.pos(0.0), s.a);
        assert_eq!(s.pos(120.0), s.b);
        assert_eq!(s.pos(240.0), s.a);
        assert!((s.pos(60.0).x - 5.0).abs() < 1e-4);
        let still = Saw { period_ticks: 0, ..s };
        assert_eq!(still.pos(77.0), s.a);
        let late = Saw { phase: 0.5, ..s };
        assert_eq!(late.pos(0.0), s.b);
    }

    #[test]
    fn map_file_features_parse() {
        let src = r#"(name: "T", size: (30.0, 18.0), rects: [(0.0, 0.0, 30.0, 1.0)], spawns: [(5.0, 2.0), (25.0, 2.0)],
            crates: [(10.0, 1.0, 1.0, 1.0)], steel: [(12.0, 1.0, 1.5, 1.5)], barrels: [(15.0, 1.0)],
            saws: [(at: (20.0, 4.0), to: (20.0, 8.0), radius: 1.0, secs: 2.0, phase: 0.25), (at: (8.0, 10.0))])"#;
        let m = parse_map(src).unwrap();
        assert_eq!(m.boxes.len(), 3);
        assert_eq!(m.boxes[2].kind, BoxKind::Barrel);
        assert_eq!(m.saws.len(), 2);
        assert_eq!(m.saws[0].period_ticks, 240);
        assert_eq!(m.saws[1].b, m.saws[1].a);
        // A box inside the floor, or on a spawn, is refused.
        assert!(parse_map(&src.replace("crates: [(10.0, 1.0,", "crates: [(10.0, 0.5,")).is_err());
        assert!(parse_map(&src.replace("crates: [(10.0, 1.0,", "crates: [(4.8, 1.5,")).is_err());
        assert!(parse_map(&src.replace("radius: 1.0, secs: 2.0", "radius: 9.0, secs: 2.0")).is_err());
    }

    #[test]
    fn rejects_thin_rects() {
        let r = Map::new("t", Vec2::new(10.0, 10.0), vec![Rect::new(0.0, 0.0, 10.0, 0.2)], vec![]);
        assert!(r.is_err());
    }

    #[test]
    fn foundry_has_a_spawn_per_player() {
        let m = Map::foundry();
        assert_eq!(m.declared_spawns, MAX_PLAYERS);
        assert_eq!(m.spawns.len(), MAX_PLAYERS);
        assert_eq!(m.spawn_warning(MAX_PLAYERS), None);
        for (i, a) in m.spawns.iter().enumerate() {
            for b in &m.spawns[i + 1..] {
                assert!(a.distance(*b) > 2.0, "spawns {a:?} and {b:?} too close");
            }
        }
    }

    #[test]
    fn short_maps_spread_reused_spawns() {
        let rects = vec![Rect::new(0.0, 0.0, 30.0, 1.0)];
        let m = Map::new("Box", Vec2::new(30.0, 18.0), rects.clone(), vec![Vec2::new(5.0, 2.0), Vec2::new(25.0, 2.0)]).unwrap();
        assert_eq!(m.spawns.len(), MAX_PLAYERS);
        assert_eq!(m.spawns[..2], [Vec2::new(5.0, 2.0), Vec2::new(25.0, 2.0)]);
        // Reuses are offset sideways, never stacked, and never inside a solid.
        assert_eq!(m.spawns[2], Vec2::new(6.2, 2.0));
        assert_eq!(m.spawns[4], Vec2::new(3.8, 2.0));
        for (i, a) in m.spawns.iter().enumerate() {
            assert!(!m.aabb_hits(*a, PLAYER_HALF), "spawn {i} in a solid");
            assert!(m.spawns[..i].iter().all(|b| b != a), "spawn {i} duplicated");
        }
        assert!(m.spawn_warning(2).is_none());
        assert!(m.spawn_warning(3).unwrap().contains("2 spawn points for 3 players"));
        // Deterministic.
        let again = Map::new("Box", Vec2::new(30.0, 18.0), rects, vec![Vec2::new(5.0, 2.0), Vec2::new(25.0, 2.0)]).unwrap();
        assert_eq!(m.spawns, again.spawns);
    }

    #[test]
    fn rejects_more_than_max_players_spawns() {
        let sp = vec![Vec2::new(5.0, 2.0); MAX_PLAYERS + 1];
        assert!(Map::new("Many", Vec2::new(30.0, 18.0), vec![], sp).is_err());
    }

    #[test]
    fn circle_pushed_out_of_floor() {
        let m = Map::foundry();
        let mut p = Vec2::new(10.0, 1.05);
        let n = m.resolve_circle(&mut p, 0.1).expect("contact");
        assert_eq!(n, Vec2::Y);
        assert!((p.y - 1.1).abs() < 1e-5);
    }

    #[test]
    fn grid_finds_all_overlaps() {
        // Brute force vs grid for many sample points.
        let m = Map::foundry();
        let r = 0.3;
        for i in 0..4000 {
            let p = Vec2::new((i % 80) as f32 * 0.5 + 0.13, (i / 80) as f32 * 0.45 + 0.07);
            let mut a = p;
            let mut b = p;
            let ga = m.resolve_circle(&mut a, r).is_some();
            let mut gb = false;
            for rect in &m.rects {
                if push_circle_out(rect, &mut b, r).is_some() {
                    gb = true;
                }
            }
            assert_eq!(ga, gb, "mismatch at {p:?}");
        }
    }
}
