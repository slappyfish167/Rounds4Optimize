//! Static map geometry and its collision acceleration grid.
//!
//! Maps are authored as axis-aligned solid rectangles (fits the flat,
//! geometric Neon Ink look). At load time the rects are rasterised into a
//! uniform grid where each cell lists the rects within `GRID_MARGIN` of it, so
//! a small projectile only ever checks the single cell containing its centre.

use glam::Vec2;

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
    pub spawns: Vec<Vec2>,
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
        for (i, sp) in spawns.iter().enumerate() {
            let inside_bounds = sp.x > 0.5 && sp.y > 0.5 && sp.x < size.x - 0.5 && sp.y < size.y - 0.5;
            if !inside_bounds || rects.iter().any(|r| r.overlaps_aabb(*sp, crate::player::PLAYER_HALF)) {
                return Err(MapError(format!("spawn {i} at {sp:?} is outside the map or inside a solid")));
            }
        }
        // Up to 4 players: repeat spawn points cyclically if fewer are given.
        let given = spawns.len();
        while spawns.len() < 4 {
            spawns.push(spawns[spawns.len() % given]);
        }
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
        Ok(Self { name, size, rects, spawns, grid_w, grid_h, cell_start: counts, cell_items: items })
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
        let spawns = vec![Vec2::new(8.5, 6.2), Vec2::new(31.5, 6.2), Vec2::new(4.0, 13.8), Vec2::new(36.0, 13.8)];
        Self::new("Foundry", Vec2::new(w, h), rects, spawns).expect("built-in map is valid")
    }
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
