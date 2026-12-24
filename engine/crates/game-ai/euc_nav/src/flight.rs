//! The space a flyer can be in: a sparse voxel octree over collision (NAV-26).
//!
//! A [`FlightVolume`] is a box of voxels, solid or open, in bricks of 32 by 32 by 32. A brick with
//! nothing solid in it is not stored; a stored one also keeps, for cubes of 2, 4, 8 and 16 voxels,
//! whether anything in them is solid. So the open space divides into the largest aligned open
//! cubes, up to a whole brick, and those are what [`crate::FlightSearch`] searches.
//!
//! Voxels are grown by a clearance when the volume is made, so a flyer whose radius is no more
//! than that is a point here. Everything outside the volume is solid.

use euc_math::{DVec3, Vec3, WorldPos};

use crate::NavError;

/// Voxels along one side of a brick.
pub(crate) const BRICK: i32 = 32;
/// Bit words a stored brick takes: its voxels, then its cubes of 2, 4, 8 and 16.
const WORDS: usize = 1024 + 128 + 16 + 2 + 1;
/// Where each level's bits start in a brick's words.
const LEVEL_AT: [usize; 5] = [0, 1024, 1152, 1168, 1170];
/// The slot of a brick that is all open.
const OPEN: u32 = u32::MAX;
/// How close to a solid voxel's face a point is let, in voxels.
pub(crate) const GAP: f64 = 0.02;
/// A line this close to a voxel's edge counts as touching the voxels past it, in voxels.
const TOUCH: f64 = 1e-6;
/// How far inside the last cube of a line its end is put, in voxels, so that it is in that cube.
const INSIDE: f64 = 1e-9;
/// Widest snap [`FlightVolume::nearest_open`] looks for, in voxels each way.
const MAX_SNAP: i32 = 32;

pub(crate) type Voxel = [i32; 3];

/// The largest aligned open cube round a voxel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cube {
    pub min: Voxel,
    pub size: i32,
}

impl Cube {
    /// `p` moved into the cube, `inset` from its sides.
    pub fn clamp(&self, p: [f64; 3], inset: f64) -> [f64; 3] {
        std::array::from_fn(|i| {
            let (lo, hi) = (f64::from(self.min[i]), f64::from(self.min[i] + self.size));
            p[i].clamp(lo + inset, hi - inset)
        })
    }
}

/// How far a point gets along a line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sweep {
    /// Fraction of the way that is clear; 1 when all of it is.
    pub clear: f64,
    /// The axis of the face it was stopped at.
    pub axis: Option<usize>,
    /// Where it got to, in voxels, clear of the face it was stopped at.
    pub at: [f64; 3],
}

/// Collects solid voxels for a [`FlightVolume`]. `euc_nav_build` fills one from collision
/// triangles; a game with voxels of its own can fill one from those.
#[derive(Clone, Debug)]
pub struct FlightVolumeBuilder {
    origin: WorldPos,
    voxel_m: f32,
    clearance_m: f32,
    size: Voxel,
    bricks: [i32; 3],
    slots: Vec<u32>,
    words: Vec<u32>,
}

impl FlightVolumeBuilder {
    /// A volume of `size` voxels of `voxel_m`, all open, whose lowest corner is `origin`.
    /// `clearance_m` is how much the caller grows what it blocks by: the radius of the largest
    /// flyer that may use the volume. Refuses one of more than `max_bricks` bricks of 32 voxels
    /// a side.
    pub fn new(
        origin: WorldPos,
        size: [u32; 3],
        voxel_m: f32,
        clearance_m: f32,
        max_bricks: usize,
    ) -> Result<Self, NavError> {
        let bad = |what: &str| Err(NavError::BadConfig(what.into()));
        if !(voxel_m.is_finite() && voxel_m > 0.0) {
            return bad("a flight volume's voxel size must be positive");
        }
        if !(clearance_m.is_finite() && clearance_m >= 0.0) {
            return bad("a flight volume's clearance must be 0 or more");
        }
        if !(origin.0.x.is_finite() && origin.0.y.is_finite() && origin.0.z.is_finite()) {
            return bad("a flight volume's origin must be finite");
        }
        if size.contains(&0) {
            return bad("a flight volume must be at least a voxel each way");
        }
        let bricks = size.map(|s| u64::from(s).div_ceil(BRICK as u64));
        let count = bricks
            .iter()
            .try_fold(1u64, |n, &b| n.checked_mul(b))
            .unwrap_or(u64::MAX);
        // Voxel coordinates must fit an i32 with room to add a brick.
        if count > max_bricks.min(1 << 24) as u64 || size.iter().any(|&s| s > 1 << 30) {
            return Err(NavError::TooLarge(format!(
                "a flight volume of {size:?} voxels is {count} bricks; the limit is {max_bricks}"
            )));
        }
        let mut out = Self {
            origin,
            voxel_m,
            clearance_m,
            size: size.map(|s| s as i32),
            bricks: bricks.map(|b| b as i32),
            slots: vec![OPEN; count as usize],
            words: Vec::new(),
        };
        out.block_past_the_end();
        Ok(out)
    }

    /// Blocks the voxels of the last bricks that are past the volume's far sides.
    fn block_past_the_end(&mut self) {
        let full = self.bricks.map(|b| b * BRICK);
        for axis in 0..3 {
            let mut lo = [0; 3];
            lo[axis] = self.size[axis];
            if lo[axis] < full[axis] {
                for z in lo[2]..full[2] {
                    for y in lo[1]..full[1] {
                        for x in lo[0]..full[0] {
                            self.set([x, y, z]);
                        }
                    }
                }
            }
        }
    }

    pub fn size(&self) -> [u32; 3] {
        self.size.map(|s| s as u32)
    }

    /// Makes a voxel solid. One outside the volume is solid already.
    pub fn block(&mut self, voxel: [u32; 3]) {
        if (0..3).all(|i| i64::from(voxel[i]) < i64::from(self.size[i])) {
            self.set(voxel.map(|v| v as i32));
        }
    }

    fn set(&mut self, v: Voxel) {
        let (brick, [x, y, z]) = split(v);
        let slot = &mut self.slots[index(brick, self.bricks)];
        if *slot == OPEN {
            *slot = (self.words.len() / WORDS) as u32;
            self.words.resize(self.words.len() + WORDS, 0);
        }
        let base = *slot as usize * WORDS;
        self.words[base + (z * BRICK + y) as usize] |= 1 << x;
    }

    /// The finished volume.
    pub fn build(mut self) -> FlightVolume {
        for brick in self.words.as_chunks_mut::<WORDS>().0 {
            for level in 1..5 {
                let (below, n) = (level - 1, BRICK >> level);
                for z in 0..n {
                    for y in 0..n {
                        for x in 0..n {
                            let any = (0..8).any(|c| {
                                bit(
                                    brick,
                                    below,
                                    [2 * x + (c & 1), 2 * y + (c >> 1 & 1), 2 * z + (c >> 2)],
                                )
                            });
                            if any {
                                let i = ((z * n + y) * n + x) as usize;
                                brick[LEVEL_AT[level] + i / 32] |= 1 << (i % 32);
                            }
                        }
                    }
                }
            }
        }
        let mut volume = FlightVolume {
            origin: self.origin,
            voxel_m: self.voxel_m,
            clearance_m: self.clearance_m,
            size: self.size,
            bricks: self.bricks,
            slots: self.slots,
            words: self.words,
            first: Vec::new(),
            corners: Vec::new(),
            spaces: Vec::new(),
        };
        volume.find_cubes();
        volume.find_spaces();
        volume
    }
}

/// Where a flyer can be, and what cannot be reached from where.
#[derive(Clone, Debug, PartialEq)]
pub struct FlightVolume {
    origin: WorldPos,
    voxel_m: f32,
    clearance_m: f32,
    size: Voxel,
    bricks: [i32; 3],
    /// Each brick's place in `words`, or [`OPEN`].
    slots: Vec<u32>,
    words: Vec<u32>,
    /// The first open cube of each brick, and one past the last.
    first: Vec<u32>,
    /// The lowest corner of each open cube within its brick, in ascending order per brick.
    corners: Vec<u16>,
    /// The connected space each open cube belongs to.
    spaces: Vec<u32>,
}

fn split(v: Voxel) -> ([i32; 3], [i32; 3]) {
    (v.map(|c| c >> 5), v.map(|c| c & (BRICK - 1)))
}

fn index(at: [i32; 3], dims: [i32; 3]) -> usize {
    (at[2] as usize * dims[1] as usize + at[1] as usize) * dims[0] as usize + at[0] as usize
}

/// True when the cube of `2^level` voxels at `c`, in cubes, has anything solid in it.
fn bit(brick: &[u32], level: usize, c: [i32; 3]) -> bool {
    let n = BRICK >> level;
    let i = ((c[2] * n + c[1]) * n + c[0]) as usize;
    brick[LEVEL_AT[level] + i / 32] >> (i % 32) & 1 != 0
}

fn corner_key(c: [i32; 3]) -> u16 {
    ((c[2] << 10) | (c[1] << 5) | c[0]) as u16
}

impl FlightVolume {
    pub fn voxel_size_m(&self) -> f32 {
        self.voxel_m
    }

    /// The largest radius of a flyer that may use the volume.
    pub fn clearance_m(&self) -> f32 {
        self.clearance_m
    }

    /// The lowest and highest corners.
    pub fn bounds(&self) -> (WorldPos, WorldPos) {
        let far = self.size.map(f64::from);
        (self.origin, self.world(far))
    }

    /// Open cubes a path can go through: what a search counts in.
    pub fn open_cubes(&self) -> usize {
        self.corners.len()
    }

    /// Bytes its arrays take.
    pub fn memory_bytes(&self) -> usize {
        4 * (self.slots.len() + self.words.len() + self.first.len() + self.spaces.len())
            + 2 * self.corners.len()
    }

    /// `p` in voxels from the lowest corner.
    pub(crate) fn local(&self, p: WorldPos) -> [f64; 3] {
        let v = f64::from(self.voxel_m);
        let o = self.origin.0;
        [(p.0.x - o.x) / v, (p.0.y - o.y) / v, (p.0.z - o.z) / v]
    }

    pub(crate) fn world(&self, p: [f64; 3]) -> WorldPos {
        let v = f64::from(self.voxel_m);
        let o = self.origin.0;
        WorldPos(DVec3::new(o.x + p[0] * v, o.y + p[1] * v, o.z + p[2] * v))
    }

    fn contains(&self, v: Voxel) -> bool {
        (0..3).all(|i| v[i] >= 0 && v[i] < self.size[i])
    }

    fn brick(&self, at: [i32; 3]) -> Option<&[u32]> {
        let slot = self.slots[index(at, self.bricks)];
        (slot != OPEN).then(|| {
            let base = slot as usize * WORDS;
            &self.words[base..base + WORDS]
        })
    }

    pub(crate) fn open_voxel(&self, v: Voxel) -> bool {
        if !self.contains(v) {
            return false;
        }
        let (at, c) = split(v);
        self.brick(at).is_none_or(|b| !bit(b, 0, c))
    }

    /// The largest open cube that holds the voxel; `None` when it is solid.
    pub(crate) fn cube(&self, v: Voxel) -> Option<Cube> {
        if !self.contains(v) {
            return None;
        }
        let (at, c) = split(v);
        let size = match self.brick(at) {
            None => BRICK,
            Some(b) => (0..5)
                .rev()
                .find(|&l| !bit(b, l, c.map(|c| c >> l)))
                .map(|l| 1 << l)?,
        };
        Some(Cube {
            min: v.map(|c| c & !(size - 1)),
            size,
        })
    }

    /// The number of an open cube.
    pub(crate) fn cube_id(&self, cube: &Cube) -> u32 {
        let (at, c) = split(cube.min);
        let b = index(at, self.bricks);
        let (lo, hi) = (self.first[b] as usize, self.first[b + 1] as usize);
        let i = self.corners[lo..hi].partition_point(|&k| k < corner_key(c));
        debug_assert_eq!(self.corners.get(lo + i), Some(&corner_key(c)));
        (lo + i) as u32
    }

    /// Calls `f` with each open cube that shares a face with `cube`, and the axis of the face.
    pub(crate) fn neighbours(&self, cube: &Cube, mut f: impl FnMut(Cube, usize)) {
        for axis in 0..3 {
            for next in [cube.min[axis] - 1, cube.min[axis] + cube.size] {
                let mut v = cube.min;
                v[axis] = next;
                self.face(v, axis, cube.size, &mut |c| f(c, axis));
            }
        }
    }

    /// The open cubes that touch the square of `size` voxels across at `v`, on the near side of
    /// the cubes past it.
    fn face(&self, v: Voxel, axis: usize, size: i32, f: &mut dyn FnMut(Cube)) {
        if !self.contains(v) {
            return;
        }
        // The aligned cube of this size that the square is a side of.
        let (at, c) = split(v);
        let level = size.trailing_zeros() as usize;
        let brick = self.brick(at);
        let open = match brick {
            None => true,
            Some(_) if level == 5 => false,
            Some(b) => !bit(b, level, c.map(|c| c >> level)),
        };
        if open {
            if let Some(cube) = self.cube(v) {
                f(cube);
            }
            return;
        }
        if size == 1 {
            return;
        }
        let half = size / 2;
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        for (da, db) in [(0, 0), (half, 0), (0, half), (half, half)] {
            let mut q = v;
            q[a] += da;
            q[b] += db;
            self.face(q, axis, half, f);
        }
    }

    fn find_cubes(&mut self) {
        let mut corners = Vec::new();
        let mut first = Vec::with_capacity(self.slots.len() + 1);
        for slot in &self.slots {
            first.push(corners.len() as u32);
            if *slot == OPEN {
                corners.push(0);
                continue;
            }
            let base = *slot as usize * WORDS;
            let brick = &self.words[base..base + WORDS];
            for z in 0..BRICK {
                for y in 0..BRICK {
                    for x in 0..BRICK {
                        // A corner of the largest open cube round it, and of no larger one.
                        let c = [x, y, z];
                        let level = (0..5).rev().find(|&l| !bit(brick, l, c.map(|c| c >> l)));
                        if level.is_some_and(|l| c.iter().all(|c| c & ((1 << l) - 1) == 0)) {
                            corners.push(corner_key(c));
                        }
                    }
                }
            }
        }
        first.push(corners.len() as u32);
        self.corners = corners;
        self.first = first;
    }

    /// Numbers the spaces that open cubes join into.
    fn find_spaces(&mut self) {
        const NONE: u32 = u32::MAX;
        let mut spaces = vec![NONE; self.corners.len()];
        let mut stack = Vec::new();
        let mut count = 0;
        for b in 0..self.slots.len() {
            let b_i = b as i32;
            let at = [
                b_i % self.bricks[0],
                b_i / self.bricks[0] % self.bricks[1],
                b_i / self.bricks[0] / self.bricks[1],
            ];
            for i in self.first[b]..self.first[b + 1] {
                if spaces[i as usize] != NONE {
                    continue;
                }
                let k = i32::from(self.corners[i as usize]);
                let c = [k & 31, k >> 5 & 31, k >> 10];
                let start = std::array::from_fn(|i| at[i] * BRICK + c[i]);
                spaces[i as usize] = count;
                stack.extend(self.cube(start));
                while let Some(cube) = stack.pop() {
                    self.neighbours(&cube, |n, _| {
                        let space = &mut spaces[self.cube_id(&n) as usize];
                        if *space == NONE {
                            *space = count;
                            stack.push(n);
                        }
                    });
                }
                count += 1;
            }
        }
        self.spaces = spaces;
    }

    pub(crate) fn space_of_voxel(&self, v: Voxel) -> Option<u32> {
        let cube = self.cube(v)?;
        Some(self.spaces[self.cube_id(&cube) as usize])
    }

    /// The connected open space a point is in; `None` when it is solid or outside. Two points
    /// can be flown between exactly when they are in one space.
    pub fn space(&self, p: WorldPos) -> Option<u32> {
        self.space_of_voxel(voxel_of(self.local(p))?)
    }

    /// True when a flyer can be at `p`.
    pub fn is_open(&self, p: WorldPos) -> bool {
        voxel_of(self.local(p)).is_some_and(|v| self.open_voxel(v))
    }

    /// True when a flyer can go straight from `a` to `b`. A line that touches the edge or the
    /// corner of a solid voxel does not get past it.
    pub fn line_of_sight(&self, a: WorldPos, b: WorldPos) -> bool {
        self.sweep(self.local(a), self.local(b)).clear >= 1.0
    }

    /// How much of the straight way from `a` to `b` is clear, from 0 to 1.
    pub fn clear_fraction(&self, a: WorldPos, b: WorldPos) -> f32 {
        self.sweep(self.local(a), self.local(b)).clear as f32
    }

    /// The highest a flyer can go straight up from `p`, no more than `height_m` above it; `None`
    /// when `p` is solid.
    pub fn rise(&self, p: WorldPos, height_m: f32) -> Option<WorldPos> {
        let from = self.local(p);
        self.open_voxel(voxel_of(from)?).then_some(())?;
        let mut to = from;
        to[1] += f64::from(height_m.max(0.0)) / f64::from(self.voxel_m);
        Some(self.world(self.sweep(from, to).at))
    }

    /// The open point nearest to `p`, no more than `max_m` away, in the given space if one is
    /// given; `p` itself when it will do. Down counts double, so a point on a floor finds the
    /// air above it, not the air below.
    pub fn nearest_open(&self, p: WorldPos, max_m: f32, space: Option<u32>) -> Option<WorldPos> {
        let from = self.local(p);
        let centre = voxel_of(from)?;
        let wanted = |v: Voxel| match space {
            Some(s) => self.space_of_voxel(v) == Some(s),
            None => self.open_voxel(v),
        };
        if wanted(centre) {
            return Some(self.world(self.settle(from)));
        }
        let max = f64::from(max_m.max(0.0)) / f64::from(self.voxel_m);
        let reach = (max.ceil() as i32).min(MAX_SNAP);
        let mut best: Option<(f64, [f64; 3])> = None;
        for ring in 1..=reach {
            // Nothing in this ring is nearer than one voxel less than its number.
            if best.is_some_and(|(d, _)| d <= f64::from(ring - 1)) {
                break;
            }
            for dz in -ring..=ring {
                for dy in -ring..=ring {
                    let side = dz.abs() == ring || dy.abs() == ring;
                    let step = if side { 1 } else { 2 * ring };
                    let mut dx = -ring;
                    while dx <= ring {
                        let v = [centre[0] + dx, centre[1] + dy, centre[2] + dz];
                        dx += step;
                        let q = Cube { min: v, size: 1 }.clamp(from, GAP);
                        let mut d = [q[0] - from[0], q[1] - from[1], q[2] - from[2]];
                        if (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > max {
                            continue;
                        }
                        if d[1] < 0.0 {
                            d[1] *= 2.0;
                        }
                        let far = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                        if best.is_none_or(|(b, _)| far < b) && wanted(v) {
                            best = Some((far, q));
                        }
                    }
                }
            }
        }
        best.map(|(_, q)| self.world(q))
    }

    /// `p`, in an open voxel, moved off any solid voxel's face it is against.
    pub(crate) fn settle(&self, mut p: [f64; 3]) -> [f64; 3] {
        let Some(v) = voxel_of(p) else { return p };
        for i in 0..3 {
            let (lo, hi) = (f64::from(v[i]), f64::from(v[i] + 1));
            let mut n = v;
            if p[i] < lo + GAP {
                n[i] -= 1;
                if !self.open_voxel(n) {
                    p[i] = lo + GAP;
                }
            } else if p[i] > hi - GAP {
                n[i] += 1;
                if !self.open_voxel(n) {
                    p[i] = hi - GAP;
                }
            }
        }
        p
    }

    /// Goes from `a` towards `b`, in voxels, until something solid is in the way. It crosses an
    /// open cube at a time, so far lines through open air are cheap.
    pub(crate) fn sweep(&self, a: [f64; 3], b: [f64; 3]) -> Sweep {
        let stopped = |clear: f64, axis, at| Sweep { clear, axis, at };
        let Some(mut v) = voxel_of(a) else {
            return stopped(0.0, None, a);
        };
        if voxel_of(b).is_none() {
            return stopped(0.0, None, a);
        }
        let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let mut t = 0.0f64;
        // Each step leaves a cube for one ahead of it, so a line crosses a bounded number.
        let steps = 8 + 2 * (self.size[0] + self.size[1] + self.size[2]) as usize;
        for _ in 0..steps {
            let Some(cube) = self.cube(v) else {
                return stopped(t, None, a);
            };
            let mut exit: Option<(f64, usize)> = None;
            for i in 0..3 {
                let face = match d[i] {
                    x if x > 0.0 => cube.min[i] + cube.size,
                    x if x < 0.0 => cube.min[i],
                    _ => continue,
                };
                let at = ((f64::from(face) - a[i]) / d[i]).max(t);
                if exit.is_none_or(|(e, _)| at < e) {
                    exit = Some((at, i));
                }
            }
            let Some((out, axis)) = exit.filter(|(out, _)| *out < 1.0) else {
                return stopped(1.0, None, self.settle(cube.clamp(b, INSIDE)));
            };
            let p: [f64; 3] = std::array::from_fn(|i| a[i] + d[i] * out);
            // The voxels the crossing touches: two along any axis it is at an edge of.
            let mut touched = [[0i32; 2]; 3];
            let mut ahead = v;
            for i in 0..3 {
                let near = p[i].round();
                if i == axis {
                    let face = if d[i] > 0.0 {
                        cube.min[i] + cube.size
                    } else {
                        cube.min[i]
                    };
                    touched[i] = [face - 1, face];
                    ahead[i] = if d[i] > 0.0 { face } else { face - 1 };
                } else if (p[i] - near).abs() < TOUCH {
                    let face = near as i32;
                    touched[i] = [face - 1, face];
                    ahead[i] = match d[i] {
                        x if x > 0.0 => face,
                        x if x < 0.0 => face - 1,
                        _ => p[i].floor() as i32,
                    };
                } else {
                    ahead[i] = p[i].floor() as i32;
                    touched[i] = [ahead[i]; 2];
                }
            }
            for z in touched[2] {
                for y in touched[1] {
                    for x in touched[0] {
                        if !self.open_voxel([x, y, z]) {
                            let mut at = cube.clamp(p, INSIDE);
                            at[axis] = cube.clamp(p, GAP)[axis];
                            return stopped(out, Some(axis), self.settle(at));
                        }
                    }
                }
            }
            (v, t) = (ahead, out);
        }
        stopped(t, None, a)
    }

    /// Moves a flyer from `from` by `by` metres, sliding along what it meets. Returns where it
    /// ends, and whether anything was in its way. It never ends in, or passes through, a solid.
    pub(crate) fn slide(&self, from: WorldPos, by: Vec3) -> (WorldPos, bool) {
        let mut at = self.local(from);
        if !voxel_of(at).is_some_and(|v| self.open_voxel(v)) {
            return (from, true);
        }
        let v = f64::from(self.voxel_m);
        let mut left = [f64::from(by.x), f64::from(by.y), f64::from(by.z)].map(|c| c / v);
        let mut hit = false;
        for _ in 0..3 {
            let to = std::array::from_fn(|i| at[i] + left[i]);
            let s = self.sweep(at, to);
            if s.clear >= 1.0 {
                return (self.world(s.at), hit);
            }
            hit = true;
            let Some(axis) = s.axis else { break };
            at = s.at;
            left = left.map(|c| c * (1.0 - s.clear));
            left[axis] = 0.0;
        }
        (self.world(at), hit)
    }
}

/// The voxel a point is in; `None` for one that is not finite or absurdly far off.
pub(crate) fn voxel_of(p: [f64; 3]) -> Option<Voxel> {
    p.iter()
        .all(|c| c.abs() < 1e9)
        .then(|| p.map(|c| c.floor() as i32))
}
