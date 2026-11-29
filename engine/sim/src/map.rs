//! Static map geometry and its collision acceleration grid.
//!
//! Maps are authored as axis-aligned solid rectangles (fits the flat,
//! geometric Neon Ink look). At load time the rects are rasterised into a
//! uniform grid where each cell lists the rects within `GRID_MARGIN` of it, so
//! a small projectile only ever checks the single cell containing its centre.

use glam::Vec2;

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

#[derive(Debug, Clone)]
pub struct MapError(pub String);

#[derive(Clone, Debug)]
pub struct Map {
    pub name: String,
    pub size: Vec2,
    pub rects: Vec<Rect>,
    /// One spawn per player slot (`MAX_PLAYERS` entries, see [`Map::new`]).
    pub spawns: Vec<Vec2>,
    /// How many spawns the map itself declared (the rest are derived).
    pub declared_spawns: usize,
    /// Objective spots (King of the Hill zones, mod-mode spots), most central first.
    /// Derived from the platforms unless the map declares its own ([`Map::with_zones`]).
    pub zones: Vec<Vec2>,
    grid_w: u32,
    grid_h: u32,
    cell_start: Vec<u32>,
    cell_items: Vec<u16>,
}

impl Map {
    pub fn new(name: impl Into<String>, size: Vec2, rects: Vec<Rect>, spawns: Vec<Vec2>) -> Result<Self, MapError> {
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
            if !inside_bounds || rects.iter().any(|r| r.overlaps_aabb(*sp, PLAYER_HALF)) {
                return Err(MapError(format!("spawn {i} at {sp:?} is outside the map or inside a solid")));
            }
        }
        let given = spawns.len();
        if rects.len() > u16::MAX as usize {
            return Err(MapError("too many rects".into()));
        }
        for (i, r) in rects.iter().enumerate() {
            let s = r.max - r.min;
            if s.x < MIN_THICKNESS || s.y < MIN_THICKNESS {
                return Err(MapError(format!("rect {i} thinner than {MIN_THICKNESS}: {r:?}")));
            }
        }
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
        for r in &rects {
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
        for (ri, r) in rects.iter().enumerate() {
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
        let free = |p: Vec2| {
            p.x > 0.5 && p.y > 0.5 && p.x < size.x - 0.5 && p.y < size.y - 0.5 && !rects.iter().any(|r| r.overlaps_aabb(p, PLAYER_HALF))
        };
        for i in given..MAX_PLAYERS {
            spawns.push(spread_spawn(spawns[i % given], i / given, free));
        }
        let zones = derive_zones(size, &rects);
        Ok(Self { name, size, rects, spawns, declared_spawns: given, zones, grid_w, grid_h, cell_start: counts, cell_items: items })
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
            if !inside || self.rects.iter().any(|r| r.overlaps_aabb(*z, PLAYER_HALF)) {
                return Err(MapError(format!("zone {i} at {z:?} is outside the map or inside a solid")));
            }
        }
        self.zones = zones;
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

    /// Rect indices near `p` (valid for query radius <= GRID_MARGIN).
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
                if let Some(n) = push_circle_out(&self.rects[ri as usize], p, r) {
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
        }
        normal
    }

    /// Does an AABB overlap any solid?
    pub fn aabb_hits(&self, c: Vec2, h: Vec2) -> bool {
        self.rects.iter().any(|r| r.overlaps_aabb(c, h))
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

/// Most objective spots a map has.
pub const MAX_ZONES: usize = 8;

/// Standing spots on top of every platform at least 3 m wide (1 m above its top
/// edge, at its centre), most central first (ties: left first). Deterministic.
fn derive_zones(size: Vec2, rects: &[Rect]) -> Vec<Vec2> {
    let free = |p: Vec2| {
        p.x > 0.5 && p.y > 0.5 && p.x < size.x - 0.5 && p.y < size.y - 0.5 && !rects.iter().any(|r| r.overlaps_aabb(p, PLAYER_HALF))
    };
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
