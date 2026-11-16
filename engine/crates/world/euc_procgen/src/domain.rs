//! The sample lattice. Every spatial value a graph makes sits on one lattice anchored at the
//! world origin: sample `(x, z)` is the world point `(x · resolution, z · resolution)` on the
//! ground plane. Regions and tiles are whole numbers of samples, so a sample's position, and
//! with it anything hashed from it, never depends on which tile asked for it. Indices are
//! `i64`: a lattice of centimetres still spans far more than any world.

use serde::{Deserialize, Serialize};

/// A rectangle of lattice samples: `w × h` samples from `(x, z)`, exclusive at the far edges.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct GridRect {
    pub x: i64,
    pub z: i64,
    pub w: u32,
    pub h: u32,
}

impl GridRect {
    pub const fn new(x: i64, z: i64, w: u32, h: u32) -> Self {
        Self { x, z, w, h }
    }

    /// The smallest rectangle of samples at `resolution_m` whose positions cover the world
    /// rectangle from `min` to `max` (ground-plane `[x, z]`, metres): every sample position
    /// `p` with `min ≤ p < max`. Empty when `max ≤ min`, or when `resolution_m` is not a
    /// positive finite number.
    pub fn covering(min: [f64; 2], max: [f64; 2], resolution_m: f32) -> Self {
        let res = f64::from(resolution_m);
        if !(res.is_finite() && res > 0.0) {
            return Self::default();
        }
        let first = |v: f64| (v / res).ceil() as i64;
        let (x0, z0) = (first(min[0]), first(min[1]));
        let (x1, z1) = (first(max[0]), first(max[1]));
        let span = |a: i64, b: i64| u32::try_from(b.saturating_sub(a).max(0)).unwrap_or(u32::MAX);
        Self::new(x0, z0, span(x0, x1), span(z0, z1))
    }

    pub const fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// One past the last sample on each axis.
    pub const fn end(self) -> (i64, i64) {
        (self.x + self.w as i64, self.z + self.h as i64)
    }

    pub const fn sample_count(self) -> u64 {
        self.w as u64 * self.h as u64
    }

    pub const fn contains(self, x: i64, z: i64) -> bool {
        let (x1, z1) = self.end();
        x >= self.x && x < x1 && z >= self.z && z < z1
    }

    pub const fn contains_rect(self, other: GridRect) -> bool {
        let (x1, z1) = self.end();
        let (ox1, oz1) = other.end();
        other.is_empty() || (other.x >= self.x && ox1 <= x1 && other.z >= self.z && oz1 <= z1)
    }

    /// This rectangle grown by `margin` samples on every side: a node's inputs for a halo.
    pub const fn expand(self, margin: u32) -> Self {
        Self {
            x: self.x - margin as i64,
            z: self.z - margin as i64,
            w: self.w.saturating_add(margin.saturating_mul(2)),
            h: self.h.saturating_add(margin.saturating_mul(2)),
        }
    }

    /// The samples in both rectangles; empty (at this rectangle's corner) when they are apart.
    pub fn intersect(self, other: GridRect) -> Self {
        let (ax1, az1) = self.end();
        let (bx1, bz1) = other.end();
        let (x0, z0) = (self.x.max(other.x), self.z.max(other.z));
        let (x1, z1) = (ax1.min(bx1), az1.min(bz1));
        if x1 <= x0 || z1 <= z0 {
            return Self::new(self.x, self.z, 0, 0);
        }
        Self::new(x0, z0, (x1 - x0) as u32, (z1 - z0) as u32)
    }

    /// The world position of sample `(x, z)` on the ground plane, in metres.
    pub fn world(x: i64, z: i64, resolution_m: f32) -> [f64; 2] {
        let res = f64::from(resolution_m);
        [x as f64 * res, z as f64 * res]
    }

    /// The tiles of `tile_samples` samples a side that this rectangle touches, row by row
    /// (z, then x): the fixed order every reduction over tiles uses. No tiles when the
    /// rectangle is empty or `tile_samples` is 0.
    pub fn tiles(self, tile_samples: u32) -> Vec<TileKey> {
        if self.is_empty() || tile_samples == 0 {
            return Vec::new();
        }
        let t = i64::from(tile_samples);
        let (x1, z1) = self.end();
        let (tx0, tz0) = (self.x.div_euclid(t), self.z.div_euclid(t));
        let (tx1, tz1) = ((x1 - 1).div_euclid(t), (z1 - 1).div_euclid(t));
        let mut out = Vec::new();
        for z in tz0..=tz1 {
            for x in tx0..=tx1 {
                out.push(TileKey { x, z });
            }
        }
        out
    }
}

/// A tile of the generation grid: tile `(x, z)` holds the samples from `(x · n, z · n)` for a
/// tile of `n` samples a side. Ordered by `z` then `x`, the order [`GridRect::tiles`] lists.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct TileKey {
    pub x: i64,
    pub z: i64,
}

impl TileKey {
    pub const fn new(x: i64, z: i64) -> Self {
        Self { x, z }
    }

    /// The samples this tile holds when a tile is `tile_samples` a side.
    pub const fn rect(self, tile_samples: u32) -> GridRect {
        GridRect {
            x: self.x * tile_samples as i64,
            z: self.z * tile_samples as i64,
            w: tile_samples,
            h: tile_samples,
        }
    }
}

impl PartialOrd for TileKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TileKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.z, self.x).cmp(&(other.z, other.x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covering_takes_the_samples_inside_the_bounds() {
        let rect = GridRect::covering([-3.0, 0.0], [5.0, 4.0], 2.0);
        // Positions -2, 0, 2, 4 on x; 0, 2 on z.
        assert_eq!(rect, GridRect::new(-1, 0, 4, 2));
        assert!(GridRect::covering([1.0, 1.0], [1.0, 9.0], 1.0).is_empty());
        assert!(GridRect::covering([0.0, 0.0], [9.0, 9.0], 0.0).is_empty());
        assert!(GridRect::covering([0.0, 0.0], [9.0, 9.0], f32::NAN).is_empty());
    }

    #[test]
    fn expand_and_intersect() {
        let rect = GridRect::new(-4, 2, 8, 4);
        assert_eq!(rect.expand(3), GridRect::new(-7, -1, 14, 10));
        assert_eq!(rect.end(), (4, 6));
        assert_eq!(
            rect.intersect(GridRect::new(0, 0, 10, 4)),
            GridRect::new(0, 2, 4, 2)
        );
        assert!(rect.intersect(GridRect::new(4, 2, 3, 3)).is_empty());
        assert!(rect.contains(-4, 2) && !rect.contains(4, 2));
        assert!(rect.expand(1).contains_rect(rect));
        assert!(!rect.contains_rect(rect.expand(1)));
    }

    #[test]
    fn tiles_cover_negative_coordinates_in_row_order() {
        let tiles = GridRect::new(-1, -1, 3, 2).tiles(2);
        assert_eq!(
            tiles,
            vec![
                TileKey::new(-1, -1),
                TileKey::new(0, -1),
                TileKey::new(-1, 0),
                TileKey::new(0, 0)
            ]
        );
        let mut sorted = tiles.clone();
        sorted.sort();
        assert_eq!(sorted, tiles);
        assert_eq!(TileKey::new(-1, 2).rect(4), GridRect::new(-4, 8, 4, 4));
        assert!(GridRect::new(0, 0, 0, 5).tiles(2).is_empty());
        assert!(GridRect::new(0, 0, 5, 5).tiles(0).is_empty());
    }
}
