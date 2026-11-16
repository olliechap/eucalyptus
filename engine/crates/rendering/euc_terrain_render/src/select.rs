//! CDLOD on the CPU: which patches of terrain to draw at which level of detail, and where a
//! vertex goes as its level blends into the next (Strugar 2010).
//!
//! The terrain around the camera is a window of samples, `(x, z)` whole numbers counted from
//! the window's anchor corner. A **patch** is a square of 16 × 16 quads whose quads are
//! `2^level` samples wide, so every patch is the same grid mesh at a different scale. A
//! level-`L` **node** is 2 × 2 patches of level `L`; nodes form a quadtree.
//!
//! [`morphed_vertex`] is the CPU twin of the vertex shader. A vertex's final position depends
//! only on its sample and its distance from the eye, never on which patch draws it, which is
//! what makes the surface free of cracks where patches of different levels meet.

/// Quads along one side of a patch.
pub const PATCH_QUADS: i32 = 16;
/// Samples along one side of a level-0 node: two patches.
pub const LEAF_NODE_SAMPLES: i32 = 2 * PATCH_QUADS;
/// Most levels of detail. The coarsest quad is then 128 samples wide, one tile, so no
/// triangle ever spans two tiles.
pub const MAX_LOD_LEVELS: usize = 8;
/// Where a level's blend to the next ends, as a fraction of its range: a hair inside, so a
/// vertex the selection put at the range is fully blended whatever the rounding.
const MORPH_END: f32 = 0.999;

/// The distances at which each level of detail ends, and how much of each is spent blending
/// into the next.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LodConfig {
    ranges_m: [f32; MAX_LOD_LEVELS],
    levels: usize,
    morph_ratio: f32,
}

impl Default for LodConfig {
    /// The defaults of `terrain.lod_ranges_m` and `terrain.morph_ratio`.
    fn default() -> Self {
        LodConfig {
            ranges_m: [32.0, 64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0, 0.0],
            levels: 7,
            morph_ratio: 0.3,
        }
    }
}

impl LodConfig {
    /// `ranges_m[level]` is the distance at which that level ends: one to eight finite,
    /// positive, strictly ascending distances. `morph_ratio` is clamped to 0.01 to 1.
    pub fn new(ranges_m: &[f32], morph_ratio: f32) -> Option<LodConfig> {
        if ranges_m.is_empty() || ranges_m.len() > MAX_LOD_LEVELS {
            return None;
        }
        let mut last = 0.0;
        let mut ranges = [0.0; MAX_LOD_LEVELS];
        for (slot, range) in ranges.iter_mut().zip(ranges_m) {
            if !range.is_finite() || *range <= last {
                return None;
            }
            *slot = *range;
            last = *range;
        }
        Some(LodConfig {
            ranges_m: ranges,
            levels: ranges_m.len(),
            morph_ratio: if morph_ratio.is_nan() {
                0.3
            } else {
                morph_ratio.clamp(0.01, 1.0)
            },
        })
    }

    /// Reads the ranges from the text of `terrain.lod_ranges_m`: `"[32, 64, 128]"`.
    pub fn parse(text: &str, morph_ratio: f32) -> Option<LodConfig> {
        let inner = text.trim().strip_prefix('[')?.strip_suffix(']')?;
        let mut ranges = Vec::new();
        for part in inner.split(',') {
            ranges.push(part.trim().parse::<f32>().ok()?);
        }
        LodConfig::new(&ranges, morph_ratio)
    }

    pub fn levels(&self) -> usize {
        self.levels
    }

    pub fn ranges_m(&self) -> &[f32] {
        &self.ranges_m[..self.levels]
    }

    pub fn morph_ratio(&self) -> f32 {
        self.morph_ratio
    }

    /// The same ranges with another blend fraction.
    pub fn with_morph_ratio(mut self, morph_ratio: f32) -> LodConfig {
        if !morph_ratio.is_nan() {
            self.morph_ratio = morph_ratio.clamp(0.01, 1.0);
        }
        self
    }

    /// Distance at which `level` ends. Levels past the last end where the last does.
    pub fn range_m(&self, level: usize) -> f32 {
        self.ranges_m[level.min(self.levels - 1)]
    }

    /// Samples along one side of a node of the coarsest level.
    pub fn top_node_samples(&self) -> i32 {
        LEAF_NODE_SAMPLES << (self.levels - 1)
    }

    /// How far a vertex `distance_m` from the eye has blended from `level` to the next: 0
    /// until the last `morph_ratio` of the level's band, 1 from just inside its range on.
    pub fn morph(&self, level: usize, distance_m: f32) -> f32 {
        let end = self.range_m(level);
        let previous = if level == 0 {
            0.0
        } else {
            self.range_m(level - 1)
        };
        let start = end - (end - previous) * self.morph_ratio;
        let end = end * MORPH_END;
        ((distance_m - start) / (end - start).max(1e-6)).clamp(0.0, 1.0)
    }
}

/// A square of terrain to draw: 16 × 16 quads of `2^level` samples each, from sample
/// `(x, z)` of the window.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Patch {
    pub x: i32,
    pub z: i32,
    pub level: u32,
}

impl Patch {
    /// Samples along one side.
    pub fn size(&self) -> i32 {
        PATCH_QUADS << self.level
    }
}

/// What [`select_patches`] reads about the terrain.
pub trait PatchSource {
    /// Lowest and highest height, in metres, of the terrain over the square of samples from
    /// `(x, z)` with `size` samples a side, or `None` where it has none. May be loose
    /// (lower and higher than the truth), never tight.
    fn height_bounds(&self, x: i32, z: i32, size: i32) -> Option<(f32, f32)>;

    /// Whether a box (minimum and maximum corner, metres from the anchor) may be in view.
    fn visible(&self, _min: [f32; 3], _max: [f32; 3]) -> bool {
        true
    }
}

/// Square of the distance from `eye` to the nearest point of the box.
fn distance_squared_to_box(eye: [f32; 3], min: [f32; 3], max: [f32; 3]) -> f32 {
    let mut sum = 0.0;
    for axis in 0..3 {
        let d = (min[axis] - eye[axis]).max(0.0).max(eye[axis] - max[axis]);
        sum += d * d;
    }
    sum
}

struct Selection<'a, S: PatchSource> {
    cfg: &'a LodConfig,
    spacing_m: f32,
    eye: [f32; 3],
    source: &'a S,
    out: &'a mut Vec<Patch>,
}

impl<S: PatchSource> Selection<'_, S> {
    fn bounds(&self, x: i32, z: i32, size: i32) -> Option<([f32; 3], [f32; 3])> {
        let (low, high) = self.source.height_bounds(x, z, size)?;
        let s = self.spacing_m;
        Some((
            [x as f32 * s, low, z as f32 * s],
            [(x + size) as f32 * s, high, (z + size) as f32 * s],
        ))
    }

    fn within(&self, bounds: ([f32; 3], [f32; 3]), range_m: f32) -> bool {
        distance_squared_to_box(self.eye, bounds.0, bounds.1) <= range_m * range_m
    }

    fn emit(&mut self, x: i32, z: i32, level: usize) {
        if let Some((min, max)) = self.bounds(x, z, PATCH_QUADS << level)
            && self.source.visible(min, max)
        {
            self.out.push(Patch {
                x,
                z,
                level: level as u32,
            });
        }
    }

    /// Covers the node at `(x, z)` of `level`, or returns false if it is beyond that level's
    /// range and the caller must cover it more coarsely.
    fn select(&mut self, x: i32, z: i32, level: usize) -> bool {
        let size = LEAF_NODE_SAMPLES << level;
        let Some(bounds) = self.bounds(x, z, size) else {
            // No terrain here: nothing to cover.
            return true;
        };
        if !self.within(bounds, self.cfg.range_m(level)) {
            return false;
        }
        let half = size / 2;
        let quarters = [(x, z), (x + half, z), (x, z + half), (x + half, z + half)];
        let finer = level > 0 && self.within(bounds, self.cfg.range_m(level - 1));
        for (qx, qz) in quarters {
            // A quarter the finer level does not reach is one patch of this level.
            if !finer || !self.select(qx, qz, level - 1) {
                self.emit(qx, qz, level);
            }
        }
        true
    }
}

/// Chooses the patches to draw for an eye at `eye` (metres from the window's anchor corner)
/// over a window of `window_samples` samples a side, a whole number of coarsest nodes, and
/// appends them to `out`.
///
/// Every part of the terrain within the coarsest level's range is covered by exactly one
/// patch; a patch of level `L > 0` lies wholly beyond the range of level `L - 1`.
pub fn select_patches<S: PatchSource>(
    cfg: &LodConfig,
    spacing_m: f32,
    eye: [f32; 3],
    window_samples: i32,
    source: &S,
    out: &mut Vec<Patch>,
) {
    let top = cfg.levels() - 1;
    let node = cfg.top_node_samples();
    let mut selection = Selection {
        cfg,
        spacing_m,
        eye,
        source,
        out,
    };
    let mut z = 0;
    while z + node <= window_samples {
        let mut x = 0;
        while x + node <= window_samples {
            selection.select(x, z, top);
            x += node;
        }
        z += node;
    }
}

/// Where the vertex at sample `(x, z)`, drawn by a patch of `level`, ends up: metres from
/// the anchor. `height` gives the terrain height at a sample, or `None` where there is none.
///
/// The vertex blends towards the vertex it merges with on the next level's grid, by how far
/// its distance from the eye is through its level's blend zone. Once fully blended it is
/// that coarser vertex, and blends on from there by that vertex's own distance. So two
/// patches that share a sample put it in the same place whatever their levels.
pub fn morphed_vertex(
    cfg: &LodConfig,
    spacing_m: f32,
    eye: [f32; 3],
    level: u32,
    x: i32,
    z: i32,
    height: &impl Fn(i32, i32) -> Option<f32>,
) -> Option<[f32; 3]> {
    let (mut x, mut z) = (x, z);
    let mut pos = [x as f32 * spacing_m, height(x, z)?, z as f32 * spacing_m];
    // The coarsest level has nothing to blend into.
    for level in level as usize..cfg.levels() - 1 {
        let (dx, dy, dz) = (pos[0] - eye[0], pos[1] - eye[1], pos[2] - eye[2]);
        let k = cfg.morph(level, (dx * dx + dy * dy + dz * dz).sqrt());
        if k <= 0.0 {
            break;
        }
        // The vertex of the next level's grid this one merges into.
        let mask = !((2 << level) - 1);
        let (cx, cz) = (x & mask, z & mask);
        let Some(coarse_height) = height(cx, cz) else {
            break;
        };
        let coarse = [cx as f32 * spacing_m, coarse_height, cz as f32 * spacing_m];
        if k < 1.0 {
            for axis in 0..3 {
                pos[axis] += (coarse[axis] - pos[axis]) * k;
            }
            break;
        }
        (x, z, pos) = (cx, cz, coarse);
    }
    Some(pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};
    use std::collections::BTreeSet;

    const TILE: i32 = 128;

    /// Hills over a window of `cells` × `cells` tiles, with some tiles missing.
    struct Hills {
        cells: i32,
        missing: BTreeSet<(i32, i32)>,
        amplitude: f32,
        /// A box nothing outside of which is visible, if any.
        view_box: Option<([f32; 3], [f32; 3])>,
    }

    impl Hills {
        fn resident(&self, cx: i32, cz: i32) -> bool {
            (0..self.cells).contains(&cx)
                && (0..self.cells).contains(&cz)
                && !self.missing.contains(&(cx, cz))
        }

        /// Height at a sample: a sample on a tile edge belongs to any resident tile it
        /// touches.
        fn height(&self, x: i32, z: i32) -> Option<f32> {
            let touches = |v: i32| {
                let cell = v.div_euclid(TILE);
                if v.rem_euclid(TILE) == 0 {
                    [Some(cell), Some(cell - 1)]
                } else {
                    [Some(cell), None]
                }
            };
            let any = touches(x).into_iter().flatten().any(|cx| {
                touches(z)
                    .into_iter()
                    .flatten()
                    .any(|cz| self.resident(cx, cz))
            });
            any.then(|| {
                let (fx, fz) = (x as f32 * 0.013, z as f32 * 0.017);
                self.amplitude * ((fx.sin() + fz.cos()) * 0.5 + (fx * 3.1 + fz * 2.3).sin() * 0.2)
            })
        }
    }

    impl PatchSource for Hills {
        fn height_bounds(&self, x: i32, z: i32, size: i32) -> Option<(f32, f32)> {
            let mut any = false;
            for cz in z.div_euclid(TILE)..=(z + size - 1).div_euclid(TILE) {
                for cx in x.div_euclid(TILE)..=(x + size - 1).div_euclid(TILE) {
                    any |= self.resident(cx, cz);
                }
            }
            // Loose bounds: the whole terrain's.
            any.then_some((-self.amplitude, self.amplitude))
        }

        fn visible(&self, min: [f32; 3], max: [f32; 3]) -> bool {
            self.view_box.is_none_or(|(lo, hi)| {
                (0..3).all(|axis| max[axis] >= lo[axis] && min[axis] <= hi[axis])
            })
        }
    }

    fn hills(rng: &mut Rng, cells: i32, amplitude: f32) -> Hills {
        let mut missing = BTreeSet::new();
        for cz in 0..cells {
            for cx in 0..cells {
                if rng.chance(0.1) {
                    missing.insert((cx, cz));
                }
            }
        }
        Hills {
            cells,
            missing,
            amplitude,
            view_box: None,
        }
    }

    /// Four levels: nodes of 32, 64, 128 and 256 samples.
    fn four_levels() -> LodConfig {
        LodConfig::new(&[40.0, 90.0, 200.0, 420.0], 0.3).unwrap()
    }

    fn select(cfg: &LodConfig, eye: [f32; 3], terrain: &Hills) -> Vec<Patch> {
        let mut out = Vec::new();
        select_patches(cfg, 1.0, eye, terrain.cells * TILE, terrain, &mut out);
        out
    }

    #[test]
    fn ranges_parse_from_the_settings_text() {
        let cfg = LodConfig::parse("[32, 64, 128, 256, 512, 1024, 2048]", 0.3).unwrap();
        assert_eq!(cfg, LodConfig::default());
        assert_eq!(cfg.levels(), 7);
        assert_eq!(cfg.top_node_samples(), 2048);
        assert_eq!(cfg.range_m(3), 256.0);
        assert_eq!(cfg.range_m(99), 2048.0);
        assert_eq!(
            LodConfig::parse(" [ 16.5,40 ] ", 2.0)
                .unwrap()
                .morph_ratio(),
            1.0
        );
        for bad in [
            "",
            "32, 64",
            "[]",
            "[32, x]",
            "[64, 32]",
            "[32, 32]",
            "[0, 5]",
            "[-1]",
            "[inf]",
            "[NaN]",
            "[1,2,3,4,5,6,7,8,9]",
        ] {
            assert!(LodConfig::parse(bad, 0.3).is_none(), "{bad}");
        }
        assert_eq!(
            LodConfig::default()
                .with_morph_ratio(f32::NAN)
                .morph_ratio(),
            0.3
        );
    }

    #[test]
    fn morph_is_zero_before_the_zone_and_one_at_the_range() {
        let cfg = LodConfig::new(&[100.0, 200.0], 0.25).unwrap();
        // Level 0 blends over the last quarter of 0..100.
        assert_eq!(cfg.morph(0, 0.0), 0.0);
        assert_eq!(cfg.morph(0, 75.0), 0.0);
        assert!((cfg.morph(0, 87.5) - 0.5).abs() < 0.01);
        assert_eq!(cfg.morph(0, 100.0), 1.0);
        assert_eq!(cfg.morph(0, 99.95), 1.0);
        assert_eq!(cfg.morph(0, 1e9), 1.0);
        // Level 1 over the last quarter of 100..200.
        assert_eq!(cfg.morph(1, 175.0), 0.0);
        assert_eq!(cfg.morph(1, 200.0), 1.0);
    }

    #[test]
    fn patches_cover_the_terrain_in_range_exactly_once() {
        let mut rng = Rng::stream(0x7E44_0401, StreamId::from_name("cdlod_select"));
        let cfg = four_levels();
        for _ in 0..40 {
            let terrain = hills(&mut rng, 8, 30.0);
            let eye = [
                rng.f32() * 1024.0,
                rng.f32() * 120.0 - 40.0,
                rng.f32() * 1024.0,
            ];
            let patches = select(&cfg, eye, &terrain);
            // Count the patches over each 16 × 16 block of samples.
            let blocks = (terrain.cells * TILE / PATCH_QUADS) as usize;
            let mut cover = vec![0u8; blocks * blocks];
            for patch in &patches {
                assert_eq!(patch.x % patch.size(), 0);
                assert_eq!(patch.z % patch.size(), 0);
                for bz in patch.z / PATCH_QUADS..(patch.z + patch.size()) / PATCH_QUADS {
                    for bx in patch.x / PATCH_QUADS..(patch.x + patch.size()) / PATCH_QUADS {
                        cover[bz as usize * blocks + bx as usize] += 1;
                    }
                }
            }
            // A block is covered when its tile is resident and its coarsest node reaches
            // into the last range.
            let node = cfg.top_node_samples();
            for bz in 0..blocks as i32 {
                for bx in 0..blocks as i32 {
                    let (x, z) = (bx * PATCH_QUADS, bz * PATCH_QUADS);
                    let resident = terrain.resident(x / TILE, z / TILE);
                    let (nx, nz) = (x / node * node, z / node * node);
                    let near = terrain.height_bounds(nx, nz, node).is_some_and(|(lo, hi)| {
                        distance_squared_to_box(
                            eye,
                            [nx as f32, lo, nz as f32],
                            [(nx + node) as f32, hi, (nz + node) as f32],
                        ) <= 420.0 * 420.0
                    });
                    let want = u8::from(resident && near);
                    assert_eq!(
                        cover[bz as usize * blocks + bx as usize],
                        want,
                        "({x}, {z})"
                    );
                }
            }
        }
    }

    #[test]
    fn a_patch_is_no_coarser_or_finer_than_its_distance_allows() {
        let mut rng = Rng::stream(0x7E44_0402, StreamId::from_name("cdlod_select"));
        let cfg = four_levels();
        let mut levels = BTreeSet::new();
        for _ in 0..40 {
            let terrain = hills(&mut rng, 8, 20.0);
            let eye = [rng.f32() * 1024.0, rng.f32() * 60.0, rng.f32() * 1024.0];
            for patch in select(&cfg, eye, &terrain) {
                let level = patch.level as usize;
                levels.insert(level);
                let (lo, hi) = (-20.0, 20.0);
                let nearest = distance_squared_to_box(
                    eye,
                    [patch.x as f32, lo, patch.z as f32],
                    [
                        (patch.x + patch.size()) as f32,
                        hi,
                        (patch.z + patch.size()) as f32,
                    ],
                )
                .sqrt();
                // Beyond the finer level's range: its vertices never need more detail.
                if level > 0 {
                    assert!(nearest > cfg.range_m(level - 1), "{patch:?} at {nearest}");
                }
                // Its node is within its own level's range.
                let node = LEAF_NODE_SAMPLES << level;
                let (nx, nz) = (patch.x / node * node, patch.z / node * node);
                let node_nearest = distance_squared_to_box(
                    eye,
                    [nx as f32, lo, nz as f32],
                    [(nx + node) as f32, hi, (nz + node) as f32],
                )
                .sqrt();
                assert!(node_nearest <= cfg.range_m(level), "{patch:?}");
            }
        }
        assert_eq!(levels.len(), 4);
    }

    #[test]
    fn patches_out_of_view_are_dropped() {
        let mut terrain = Hills {
            cells: 4,
            missing: BTreeSet::new(),
            amplitude: 5.0,
            view_box: None,
        };
        let cfg = four_levels();
        let eye = [256.0, 10.0, 256.0];
        let all = select(&cfg, eye, &terrain);
        // Only what touches x >= 256 is in view.
        terrain.view_box = Some(([256.0, -100.0, 0.0], [1e6, 100.0, 1e6]));
        let seen = select(&cfg, eye, &terrain);
        assert!(seen.len() < all.len() && !seen.is_empty());
        for patch in &all {
            let in_view = patch.x + patch.size() >= 256;
            assert_eq!(seen.contains(patch), in_view, "{patch:?}");
        }
    }

    /// The samples on the border of a patch, at the patch's own spacing.
    fn border(patch: &Patch) -> Vec<(i32, i32)> {
        let step = 1 << patch.level;
        let mut out = Vec::new();
        for i in 0..=PATCH_QUADS {
            let along = i * step;
            out.push((patch.x + along, patch.z));
            out.push((patch.x + along, patch.z + patch.size()));
            out.push((patch.x, patch.z + along));
            out.push((patch.x + patch.size(), patch.z + along));
        }
        out
    }

    #[test]
    fn neighbouring_patches_share_their_edge_vertices_after_morphing() {
        let mut rng = Rng::stream(0x7E44_0403, StreamId::from_name("cdlod_select"));
        let mut mixed_edges = 0;
        for case in 0..30 {
            // Tall hills, so heights matter to the distances, and now and then ranges far
            // shorter than the nodes, which is where blending by patch level would crack.
            let cfg = match case % 3 {
                0 => four_levels(),
                1 => LodConfig::new(&[20.0, 45.0, 100.0, 300.0], 0.6).unwrap(),
                _ => LodConfig::new(&[60.0, 130.0, 250.0], 0.15).unwrap(),
            };
            let cells = if cfg.levels() == 4 { 6 } else { 5 };
            let terrain = hills(&mut rng, cells, 60.0);
            let side = (cells * TILE) as f32;
            let eye = [rng.f32() * side, rng.f32() * 150.0 - 50.0, rng.f32() * side];
            let patches = select(&cfg, eye, &terrain);
            let height = |x: i32, z: i32| terrain.height(x, z);
            let place = |patch: &Patch, x: i32, z: i32| {
                morphed_vertex(&cfg, 1.0, eye, patch.level, x, z, &height)
                    .expect("a patch's vertices are on resident tiles")
                    .map(f32::to_bits)
            };
            // Where each patch puts its border vertices.
            let placed: Vec<BTreeSet<[u32; 3]>> = patches
                .iter()
                .map(|p| border(p).into_iter().map(|(x, z)| place(p, x, z)).collect())
                .collect();
            for (a, patch) in patches.iter().enumerate() {
                for (x, z) in border(patch) {
                    let here = place(patch, x, z);
                    for (b, other) in patches.iter().enumerate() {
                        // Every patch that is no finer and touches this sample...
                        let touches = a != b
                            && other.level >= patch.level
                            && (other.x..=other.x + other.size()).contains(&x)
                            && (other.z..=other.z + other.size()).contains(&z);
                        if !touches {
                            continue;
                        }
                        // ...has a border vertex in exactly the same place.
                        assert!(
                            placed[b].contains(&here),
                            "case {case}: {patch:?} and {other:?} disagree at ({x}, {z})"
                        );
                        mixed_edges += usize::from(other.level > patch.level);
                    }
                }
            }
        }
        // The cases did put patches of different levels side by side.
        assert!(mixed_edges > 2_000, "{mixed_edges}");
    }

    #[test]
    fn a_vertex_far_inside_its_level_does_not_move() {
        let terrain = Hills {
            cells: 4,
            missing: BTreeSet::new(),
            amplitude: 10.0,
            view_box: None,
        };
        let cfg = four_levels();
        let height = |x: i32, z: i32| terrain.height(x, z);
        let eye = [100.0, 12.0, 100.0];
        // An odd sample right under the eye stays where it is.
        let near = morphed_vertex(&cfg, 1.0, eye, 0, 101, 103, &height).unwrap();
        assert_eq!(near, [101.0, terrain.height(101, 103).unwrap(), 103.0]);
        // The same kind of sample far away has merged all the way up to the coarsest grid.
        let far = morphed_vertex(&cfg, 1.0, eye, 0, 421, 103, &height).unwrap();
        assert_eq!(far, [416.0, terrain.height(416, 96).unwrap(), 96.0]);
        // Off the terrain there is no vertex.
        assert_eq!(morphed_vertex(&cfg, 1.0, eye, 0, 600, 5, &height), None);
    }
}
