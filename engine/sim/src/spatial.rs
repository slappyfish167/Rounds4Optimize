//! Uniform-grid spatial hash rebuilt every tick with a counting sort.
//!
//! O(n) build, no allocation after construction, deterministic: projectile
//! indices inside each cell stay in ascending order.

use glam::Vec2;

pub const INVALID_CELL: u32 = u32::MAX;

pub struct SpatialHash {
    pub cell: f32,
    inv_cell: f32,
    pub w: u32,
    pub h: u32,
    /// Prefix sums: items of cell c are `sorted[start[c]..start[c+1]]`.
    start: Vec<u32>,
    sorted: Vec<u32>,
    cell_of: Vec<u32>,
}

impl SpatialHash {
    pub fn new(size: Vec2, cell: f32, capacity: usize) -> Self {
        let w = (size.x / cell).ceil() as u32;
        let h = (size.y / cell).ceil() as u32;
        Self {
            cell,
            inv_cell: 1.0 / cell,
            w,
            h,
            start: vec![0; (w * h + 1) as usize],
            sorted: Vec::with_capacity(capacity),
            cell_of: Vec::with_capacity(capacity),
        }
    }

    #[inline]
    fn cell_xy(&self, p: Vec2) -> Option<(u32, u32)> {
        if p.x < 0.0 || p.y < 0.0 {
            return None;
        }
        let x = (p.x * self.inv_cell) as u32;
        let y = (p.y * self.inv_cell) as u32;
        (x < self.w && y < self.h).then_some((x, y))
    }

    /// Rebuild from positions; entries with `skip(i) == true` are left out.
    pub fn build(&mut self, pos: &[Vec2], skip: impl Fn(usize) -> bool) {
        let ncell = (self.w * self.h) as usize;
        self.start.iter_mut().for_each(|c| *c = 0);
        self.cell_of.clear();
        for (i, p) in pos.iter().enumerate() {
            let c = if skip(i) {
                INVALID_CELL
            } else {
                match self.cell_xy(*p) {
                    Some((x, y)) => y * self.w + x,
                    None => INVALID_CELL,
                }
            };
            self.cell_of.push(c);
            if c != INVALID_CELL {
                self.start[c as usize + 1] += 1;
            }
        }
        for c in 0..ncell {
            self.start[c + 1] += self.start[c];
        }
        let total = self.start[ncell] as usize;
        self.sorted.clear();
        self.sorted.resize(total, 0);
        // Scatter using start[] as a moving cursor, then shift back.
        for (i, &c) in self.cell_of.iter().enumerate() {
            if c != INVALID_CELL {
                let slot = &mut self.start[c as usize];
                self.sorted[*slot as usize] = i as u32;
                *slot += 1;
            }
        }
        // After scatter, start[c] == original start[c+1]; shift right by one.
        for c in (1..=ncell).rev() {
            self.start[c] = self.start[c - 1];
        }
        self.start[0] = 0;
    }

    /// Visit every indexed item whose cell overlaps the AABB [lo, hi].
    #[inline]
    pub fn for_each_in(&self, lo: Vec2, hi: Vec2, mut f: impl FnMut(u32)) {
        let x0 = ((lo.x * self.inv_cell).floor().max(0.0)) as u32;
        let y0 = ((lo.y * self.inv_cell).floor().max(0.0)) as u32;
        let x1 = ((hi.x * self.inv_cell).floor().max(0.0) as u32).min(self.w - 1);
        let y1 = ((hi.y * self.inv_cell).floor().max(0.0) as u32).min(self.h - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let c = (y * self.w + x) as usize;
                for &i in &self.sorted[self.start[c] as usize..self.start[c + 1] as usize] {
                    f(i);
                }
            }
        }
    }

    /// Number of cells in the grid.
    pub fn cells(&self) -> usize {
        (self.w * self.h) as usize
    }

    pub fn cell_items(&self, c: usize) -> &[u32] {
        &self.sorted[self.start[c] as usize..self.start[c + 1] as usize]
    }

    pub fn len(&self) -> usize {
        self.sorted.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sorted.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_matches_brute_force() {
        let mut rng = ss_core::rng::Pcg32::new(9, 9);
        let pts: Vec<Vec2> = (0..5000).map(|_| Vec2::new(rng.range(0.0, 40.0), rng.range(0.0, 22.5))).collect();
        let mut sh = SpatialHash::new(Vec2::new(40.0, 22.5), 1.0, 5000);
        sh.build(&pts, |i| i % 7 == 0);
        assert_eq!(sh.len(), pts.len() - pts.len().div_ceil(7));
        let (lo, hi) = (Vec2::new(10.2, 5.5), Vec2::new(13.9, 8.1));
        let mut got = Vec::new();
        sh.for_each_in(lo, hi, |i| {
            let p = pts[i as usize];
            if p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y {
                got.push(i);
            }
        });
        got.sort();
        let want: Vec<u32> = (0..pts.len() as u32)
            .filter(|&i| i % 7 != 0)
            .filter(|&i| {
                let p = pts[i as usize];
                p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y
            })
            .collect();
        assert_eq!(got, want);
    }
}
