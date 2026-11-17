//! Structure-of-arrays batch types: eight vectors or eight boxes with each coordinate in its
//! own array, so a kernel in [`crate::query`] handles eight items per pass (MATH-12).
//!
//! The types are plain arrays, 32-byte aligned. The kernels are written as loops over the
//! eight lanes, which the compiler turns into SIMD for the target; there is no platform
//! intrinsic and no `unsafe`, so results are the same bits on every platform.

use crate::{Aabb, DAabb, Vec3, WorldPos};

/// Items in one batch.
pub const LANES: usize = 8;

/// Eight vectors, one array per coordinate.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C, align(32))]
pub struct Vec3x8 {
    pub x: [f32; LANES],
    pub y: [f32; LANES],
    pub z: [f32; LANES],
}

impl Vec3x8 {
    pub const ZERO: Vec3x8 = Vec3x8::splat(Vec3::ZERO);

    /// Every lane set to `v`.
    pub const fn splat(v: Vec3) -> Vec3x8 {
        Vec3x8 {
            x: [v.x; LANES],
            y: [v.y; LANES],
            z: [v.z; LANES],
        }
    }

    /// The vector in `lane` (0 to 7). Panics on a lane past 7.
    pub fn lane(&self, lane: usize) -> Vec3 {
        Vec3::new(self.x[lane], self.y[lane], self.z[lane])
    }

    /// Panics on a lane past 7.
    pub fn set_lane(&mut self, lane: usize, v: Vec3) {
        self.x[lane] = v.x;
        self.y[lane] = v.y;
        self.z[lane] = v.z;
    }
}

/// Eight boxes as centres and half extents.
///
/// A lane with no box in it is **empty**: its centre is NaN. Every kernel treats an empty lane
/// as a box that is outside everything and adds nothing to a union, so a batch that is not
/// full needs no count beside it.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C, align(32))]
pub struct Aabbx8 {
    pub center: Vec3x8,
    pub half_extents: Vec3x8,
}

impl Aabbx8 {
    /// Eight empty lanes.
    pub const EMPTY: Aabbx8 = Aabbx8 {
        center: Vec3x8::splat(Vec3::new(f32::NAN, f32::NAN, f32::NAN)),
        half_extents: Vec3x8::ZERO,
    };

    /// Every lane set to `aabb`.
    pub const fn splat(aabb: Aabb) -> Aabbx8 {
        Aabbx8 {
            center: Vec3x8::splat(aabb.center),
            half_extents: Vec3x8::splat(aabb.half_extents),
        }
    }

    /// The box in `lane` (0 to 7), or `None` when the lane is empty. Panics on a lane past 7.
    pub fn lane(&self, lane: usize) -> Option<Aabb> {
        let center = self.center.lane(lane);
        if center.x.is_nan() || center.y.is_nan() || center.z.is_nan() {
            return None;
        }
        Some(Aabb {
            center,
            half_extents: self.half_extents.lane(lane),
        })
    }

    /// Panics on a lane past 7.
    pub fn set_lane(&mut self, lane: usize, aabb: Aabb) {
        self.center.set_lane(lane, aabb.center);
        self.half_extents.set_lane(lane, aabb.half_extents);
    }

    /// Empties `lane`. Panics on a lane past 7.
    pub fn clear_lane(&mut self, lane: usize) {
        self.center
            .set_lane(lane, Vec3::new(f32::NAN, f32::NAN, f32::NAN));
        self.half_extents.set_lane(lane, Vec3::ZERO);
    }

    /// A bit per lane that holds a box.
    pub fn occupied(&self) -> u8 {
        let mut bits = 0u8;
        for l in 0..LANES {
            let c = &self.center;
            // NaN is the only value not equal to itself.
            #[allow(clippy::eq_op)]
            let full = c.x[l] == c.x[l] && c.y[l] == c.y[l] && c.z[l] == c.z[l];
            bits |= u8::from(full) << l;
        }
        bits
    }
}

/// The batches `count` boxes take.
pub const fn batches_for(count: usize) -> usize {
    count.div_ceil(LANES)
}

/// Packs `src` into `out`, eight to a batch in order, leaving the unused lanes of the last
/// batch empty. Returns the batches written: [`batches_for`]`(src.len())`, or `out.len()` when
/// that is smaller, in which case the boxes that did not fit are left out.
pub fn pack_aabbs(src: &[Aabb], out: &mut [Aabbx8]) -> usize {
    let mut written = 0;
    for (chunk, batch) in src.chunks(LANES).zip(out.iter_mut()) {
        *batch = Aabbx8::EMPTY;
        for (l, aabb) in chunk.iter().enumerate() {
            batch.set_lane(l, *aabb);
        }
        written += 1;
    }
    written
}

/// Packs world-space bounds into a local frame at `origin`: each box's centre is taken
/// relative to the origin in `f64` and only then rounded to `f32`, as its half extents are. So
/// a box 100 km from the world origin packs as precisely as one beside it. A box with a NaN in
/// it packs as an empty lane. Returns the batches written, as [`pack_aabbs`] does.
///
/// Unlike [`DAabb::relative_to`] this does not assert a range: bounds far from the origin pack
/// with the precision an `f32` has out there, which is what culling a distant thing needs.
pub fn pack_world_aabbs(src: &[DAabb], origin: WorldPos, out: &mut [Aabbx8]) -> usize {
    let mut written = 0;
    for (chunk, batch) in src.chunks(LANES).zip(out.iter_mut()) {
        *batch = Aabbx8::EMPTY;
        for (l, b) in chunk.iter().enumerate() {
            batch.set_lane(l, world_aabb_local(*b, origin));
        }
        written += 1;
    }
    written
}

/// One world-space box in the local frame at `origin`, as [`pack_world_aabbs`] packs it.
pub fn world_aabb_local(b: DAabb, origin: WorldPos) -> Aabb {
    let axis = |min: f64, max: f64, o: f64| {
        (
            ((min + max) * 0.5 - o) as f32,
            // Rounded up one step when the cast rounded down, so the local box never loses a
            // sliver of the world box.
            round_up((max - min) * 0.5),
        )
    };
    let (cx, hx) = axis(b.min.0.x, b.max.0.x, origin.0.x);
    let (cy, hy) = axis(b.min.0.y, b.max.0.y, origin.0.y);
    let (cz, hz) = axis(b.min.0.z, b.max.0.z, origin.0.z);
    Aabb {
        center: Vec3::new(cx, cy, cz),
        half_extents: Vec3::new(hx, hy, hz),
    }
}

/// The smallest `f32` not below `v`, for a finite `v >= 0` in `f32` range; other values cast as
/// they are.
fn round_up(v: f64) -> f32 {
    let f = v as f32;
    if f64::from(f) < v && f.is_finite() {
        f32::from_bits(f.to_bits() + 1)
    } else {
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DVec3;

    fn cube(x: f32, half: f32) -> Aabb {
        Aabb {
            center: Vec3::new(x, 0.0, 0.0),
            half_extents: Vec3::new(half, half, half),
        }
    }

    #[test]
    fn layouts_are_pinned() {
        assert_eq!(std::mem::size_of::<Vec3x8>(), 96);
        assert_eq!(std::mem::align_of::<Vec3x8>(), 32);
        assert_eq!(std::mem::size_of::<Aabbx8>(), 192);
        assert_eq!(std::mem::align_of::<Aabbx8>(), 32);
    }

    #[test]
    fn lanes_read_back_and_empty_lanes_are_none() {
        let mut batch = Aabbx8::EMPTY;
        assert_eq!(batch.occupied(), 0);
        assert!((0..LANES).all(|l| batch.lane(l).is_none()));
        batch.set_lane(3, cube(3.0, 1.0));
        batch.set_lane(7, cube(7.0, 2.0));
        assert_eq!(batch.occupied(), 0b1000_1000);
        assert_eq!(batch.lane(3), Some(cube(3.0, 1.0)));
        assert_eq!(batch.lane(7), Some(cube(7.0, 2.0)));
        assert_eq!(batch.lane(0), None);
        batch.clear_lane(3);
        assert_eq!(batch.occupied(), 0b1000_0000);
        let full = Aabbx8::splat(cube(1.0, 1.0));
        assert_eq!(full.occupied(), 0xff);
        let mut v = Vec3x8::ZERO;
        v.set_lane(5, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(v.lane(5), Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(v.lane(4), Vec3::ZERO);
    }

    #[test]
    fn packing_fills_batches_in_order_and_pads_with_empty_lanes() {
        let boxes: Vec<Aabb> = (0..19).map(|i| cube(i as f32, 0.5)).collect();
        assert_eq!(batches_for(0), 0);
        assert_eq!(batches_for(8), 1);
        assert_eq!(batches_for(19), 3);
        let mut out = [Aabbx8::splat(cube(99.0, 9.0)); 4];
        assert_eq!(pack_aabbs(&boxes, &mut out), 3);
        for (i, b) in boxes.iter().enumerate() {
            assert_eq!(out[i / 8].lane(i % 8), Some(*b));
        }
        assert_eq!(out[2].occupied(), 0b0000_0111);
        // The batch past the last is not touched.
        assert_eq!(out[3], Aabbx8::splat(cube(99.0, 9.0)));
        // An output that is too short takes what fits.
        let mut short = [Aabbx8::EMPTY; 1];
        assert_eq!(pack_aabbs(&boxes, &mut short), 1);
        assert_eq!(short[0].occupied(), 0xff);
        assert_eq!(pack_aabbs(&[], &mut short), 0);
    }

    #[test]
    fn world_bounds_pack_precisely_far_from_the_world_origin() {
        // A 1 m box 100 km out, 3.25 m from the local origin: its local centre is exact, where
        // casting the corners to f32 first would be off by millimetres.
        let origin = WorldPos(DVec3::new(99_000.0, 0.0, -99_000.0));
        let b = DAabb::from_center_half_extents(
            WorldPos(DVec3::new(99_003.25, 1.5, -99_000.125)),
            DVec3::new(0.5, 0.25, 0.125),
        );
        let local = world_aabb_local(b, origin);
        assert_eq!(local.center, Vec3::new(3.25, 1.5, -0.125));
        assert_eq!(local.half_extents, Vec3::new(0.5, 0.25, 0.125));
        let mut out = [Aabbx8::EMPTY; 1];
        assert_eq!(pack_world_aabbs(&[b, b], origin, &mut out), 1);
        assert_eq!(out[0].lane(1), Some(local));
        assert_eq!(out[0].occupied(), 0b11);
        // A NaN box is an empty lane.
        let mut nan = b;
        nan.min.0.x = f64::NAN;
        pack_world_aabbs(&[nan], origin, &mut out);
        assert_eq!(out[0].occupied(), 0);
    }

    #[test]
    fn packed_half_extents_never_round_below_the_world_box() {
        // 0.1 is not an f32: the half extent rounds up, never down.
        let b = DAabb::from_center_half_extents(
            WorldPos(DVec3::new(10.0, 0.0, 0.0)),
            DVec3::new(0.1, 0.3, 0.7),
        );
        let local = world_aabb_local(b, WorldPos::ORIGIN);
        let size = b.size();
        assert!(f64::from(local.half_extents.x) >= size.x * 0.5);
        assert!(f64::from(local.half_extents.y) >= size.y * 0.5);
        assert!(f64::from(local.half_extents.z) >= size.z * 0.5);
        assert!(f64::from(local.half_extents.x) - size.x * 0.5 < 1.0e-8);
        assert_eq!(round_up(0.5), 0.5);
        assert_eq!(round_up(0.0), 0.0);
        assert!(round_up(f64::NAN).is_nan());
        assert_eq!(round_up(f64::INFINITY), f32::INFINITY);
    }
}
