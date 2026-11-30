//! The cooked heightfield tile of one leaf cell.

use euc_math::{OctNormal16, Vec3};
use euc_world::{CellId, CellStaging, StagedSlice, WorldError};

use crate::{TerrainError, TerrainLayerId};

/// Samples per side of a standard tile: 128 quads, the edge samples shared with neighbours.
pub const TILE_RESOLUTION: u16 = 129;
/// Samples per side of a hero-detail tile: four times the standard density.
pub const HERO_TILE_RESOLUTION: u16 = 513;
/// Layers one tile can blend: two RGBA8 weight planes.
pub const MAX_TILE_LAYERS: usize = 8;
/// Finest height step a tile can use: 2^-10 m, just under 1 mm (63 m of range).
pub const MIN_HEIGHT_SCALE_LOG2: i8 = -10;
/// Coarsest height step a tile can use: 1 m (65 km of range).
pub const MAX_HEIGHT_SCALE_LOG2: i8 = 0;

/// The parts of a tile, for [`HeightfieldTile::new`]. `n` is `resolution`, `q` is `n - 1`.
#[derive(Clone, PartialEq, Debug)]
pub struct TileParts {
    /// A slab-0 cell: a leaf cell for a terrain tile, or a cell of a higher level for a far
    /// (HLOD) heightfield, which covers that whole cell at a coarser spacing.
    pub cell: CellId,
    /// [`TILE_RESOLUTION`] or [`HERO_TILE_RESOLUTION`].
    pub resolution: u16,
    /// Metres between samples: the cell's size over `q`.
    pub spacing_m: f32,
    /// The height step is `2^height_scale_log2` metres.
    pub height_scale_log2: i8,
    /// World height of quantised height 0, in height steps.
    pub height_offset_steps: i32,
    /// `n * n` quantised heights, row-major (Z rows).
    pub heights: Vec<u16>,
    /// `n * n` surface normals.
    pub normals: Vec<OctNormal16>,
    /// `2 * n * n` weights: plane 0 (layer slots 0 to 3) then plane 1 (slots 4 to 7).
    pub weights: Vec<[u8; 4]>,
    /// The tile's layers, heaviest first; at most [`MAX_TILE_LAYERS`], no repeats.
    pub layer_ids: Vec<TerrainLayerId>,
    /// `q * q / 8` bytes, bit `qz * q + qx` set where the quad is cut out.
    pub holes: Vec<u8>,
    /// `q * q` layer slots: each quad's dominant layer. All 0 when the tile has no layers.
    pub quad_material: Vec<u8>,
}

/// Cooked heights, normals, layer weights and holes of one leaf cell. Immutable at run time.
///
/// Heights are on a lattice: a sample's world height is `(height_offset_steps + q) * 2^e`
/// metres, exact in `f64`. The cook puts the samples two tiles share on a step both can
/// store, so neighbours decode their shared edge to the same bits (module invariant 3).
#[derive(Clone, PartialEq, Debug)]
pub struct HeightfieldTile {
    cell: CellId,
    resolution: u16,
    spacing_m: f32,
    height_scale_log2: i8,
    height_offset_steps: i32,
    layer_count: u8,
    layer_ids: [TerrainLayerId; MAX_TILE_LAYERS],
    scale_m: f64,
    offset_m: f64,
    inv_spacing: f64,
    // On the heap, or in the cell's arena for a tile a cell streamed in (TERR-29).
    heights: StagedSlice<u16>,
    normals: StagedSlice<OctNormal16>,
    weights: StagedSlice<[u8; 4]>,
    holes: StagedSlice<u8>,
    quad_material: StagedSlice<u8>,
}

/// The surface of a tile at a point inside it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LocalSample {
    pub height_m: f64,
    /// Unit normal of the triangle under the point.
    pub normal: Vec3,
    /// The quad under the point.
    pub quad_x: u16,
    pub quad_z: u16,
}

impl HeightfieldTile {
    /// Checks the parts and builds the tile.
    pub fn new(parts: TileParts) -> Result<HeightfieldTile, TerrainError> {
        let bad = TerrainError::BadTile;
        if parts.resolution != TILE_RESOLUTION && parts.resolution != HERO_TILE_RESOLUTION {
            return Err(bad("resolution is not 129 or 513"));
        }
        if parts.cell.slab() != 0 {
            return Err(bad("cell is not a slab-0 cell"));
        }
        if !(parts.spacing_m.is_finite() && parts.spacing_m > 0.0) {
            return Err(bad("spacing is not a positive number"));
        }
        if !(MIN_HEIGHT_SCALE_LOG2..=MAX_HEIGHT_SCALE_LOG2).contains(&parts.height_scale_log2) {
            return Err(bad("height scale is out of range"));
        }
        let n = usize::from(parts.resolution);
        let q = n - 1;
        if parts.heights.len() != n * n {
            return Err(bad("wrong number of heights"));
        }
        if parts.normals.len() != n * n {
            return Err(bad("wrong number of normals"));
        }
        if parts.weights.len() != 2 * n * n {
            return Err(bad("wrong number of weights"));
        }
        if parts.holes.len() != q * q / 8 {
            return Err(bad("wrong hole mask size"));
        }
        if parts.quad_material.len() != q * q {
            return Err(bad("wrong number of quad materials"));
        }
        let layer_count = parts.layer_ids.len();
        if layer_count > MAX_TILE_LAYERS {
            return Err(TerrainError::TooManyLayers {
                cell: parts.cell,
                count: layer_count,
            });
        }
        let mut layer_ids = [TerrainLayerId::NONE; MAX_TILE_LAYERS];
        for (slot, id) in parts.layer_ids.iter().enumerate() {
            if *id == TerrainLayerId::NONE {
                return Err(bad("a layer slot holds the unused marker"));
            }
            if parts.layer_ids[..slot].contains(id) {
                return Err(bad("a layer is listed twice"));
            }
            layer_ids[slot] = *id;
        }
        let slot_limit = layer_count.max(1) as u8;
        if parts.quad_material.iter().any(|slot| *slot >= slot_limit) {
            return Err(bad("a quad material names a layer slot the tile lacks"));
        }
        // 2^n built from its exponent bits: exact, and the same as the cook's `step_m`.
        let scale_m = f64::from_bits(((i64::from(parts.height_scale_log2) + 1023) as u64) << 52);
        Ok(HeightfieldTile {
            cell: parts.cell,
            resolution: parts.resolution,
            spacing_m: parts.spacing_m,
            height_scale_log2: parts.height_scale_log2,
            height_offset_steps: parts.height_offset_steps,
            layer_count: layer_count as u8,
            layer_ids,
            scale_m,
            offset_m: f64::from(parts.height_offset_steps) * scale_m,
            inv_spacing: 1.0 / f64::from(parts.spacing_m),
            heights: parts.heights.into(),
            normals: parts.normals.into(),
            weights: parts.weights.into(),
            holes: parts.holes.into(),
            quad_material: parts.quad_material.into(),
        })
    }

    pub fn cell(&self) -> CellId {
        self.cell
    }

    /// Whether the tile's arrays are in its cell's arena (TERR-29), rather than on the heap.
    pub fn in_cell_arena(&self) -> bool {
        self.heights.in_arena()
    }

    /// The bytes of the tile's arrays that are on the heap rather than in a cell's arena: what
    /// terrain's kinds charge to `MemTag::WorldTerrain` while they keep the tile (TERR-33).
    pub fn heap_bytes(&self) -> u64 {
        fn heap<T: Copy>(values: &StagedSlice<T>) -> u64 {
            if values.in_arena() {
                0
            } else {
                std::mem::size_of_val::<[T]>(values) as u64
            }
        }
        heap(&self.heights)
            + heap(&self.normals)
            + heap(&self.weights)
            + heap(&self.holes)
            + heap(&self.quad_material)
    }

    /// The tile with its arrays moved into the cell's arena through `staging`, or left on the
    /// heap when there is none (TERR-29). Its values, and so every sample, are unchanged.
    pub(crate) fn staged(self, staging: &CellStaging<'_>) -> Result<HeightfieldTile, WorldError> {
        fn stage<T: Copy + Send + Sync>(
            staging: &CellStaging<'_>,
            values: StagedSlice<T>,
        ) -> Result<StagedSlice<T>, WorldError> {
            if values.in_arena() {
                return Ok(values);
            }
            staging.stage(values.into_vec())
        }
        Ok(HeightfieldTile {
            heights: stage(staging, self.heights)?,
            normals: stage(staging, self.normals)?,
            weights: stage(staging, self.weights)?,
            holes: stage(staging, self.holes)?,
            quad_material: stage(staging, self.quad_material)?,
            ..self
        })
    }

    /// The tile taken apart again, as [`HeightfieldTile::new`] takes it.
    pub fn into_parts(self) -> TileParts {
        TileParts {
            cell: self.cell,
            resolution: self.resolution,
            spacing_m: self.spacing_m,
            height_scale_log2: self.height_scale_log2,
            height_offset_steps: self.height_offset_steps,
            heights: self.heights.into_vec(),
            normals: self.normals.into_vec(),
            weights: self.weights.into_vec(),
            layer_ids: self.layer_ids[..usize::from(self.layer_count)].to_vec(),
            holes: self.holes.into_vec(),
            quad_material: self.quad_material.into_vec(),
        }
    }

    /// Samples per side: 129 or 513.
    pub fn resolution(&self) -> u16 {
        self.resolution
    }

    /// Quads per side: `resolution - 1`.
    pub fn quads_per_side(&self) -> u16 {
        self.resolution - 1
    }

    /// Metres between samples.
    pub fn spacing_m(&self) -> f32 {
        self.spacing_m
    }

    /// The tile's side in metres.
    pub fn size_m(&self) -> f64 {
        f64::from(self.spacing_m) * f64::from(self.quads_per_side())
    }

    pub fn height_scale_log2(&self) -> i8 {
        self.height_scale_log2
    }

    pub fn height_offset_steps(&self) -> i32 {
        self.height_offset_steps
    }

    /// Metres per quantised height step: a power of two.
    pub fn height_scale_m(&self) -> f64 {
        self.scale_m
    }

    /// World height of quantised height 0.
    pub fn height_offset_m(&self) -> f64 {
        self.offset_m
    }

    /// Quantised heights, row-major (Z rows).
    pub fn heights(&self) -> &[u16] {
        &self.heights
    }

    pub fn normals(&self) -> &[OctNormal16] {
        &self.normals
    }

    /// One weight plane, row-major: plane 0 holds layer slots 0 to 3, plane 1 slots 4 to 7.
    /// Any other plane is empty.
    pub fn weights(&self, plane: usize) -> &[[u8; 4]] {
        let n = self.heights.len();
        match plane {
            0 => &self.weights[..n],
            1 => &self.weights[n..],
            _ => &[],
        }
    }

    /// The tile's layers, heaviest first.
    pub fn layer_ids(&self) -> &[TerrainLayerId] {
        &self.layer_ids[..usize::from(self.layer_count)]
    }

    /// The hole mask: bit `qz * q + qx`, least significant bit first.
    pub fn holes(&self) -> &[u8] {
        &self.holes
    }

    /// Each quad's dominant layer slot, row-major.
    pub fn quad_material(&self) -> &[u8] {
        &self.quad_material
    }

    /// World height of sample `(i, j)`, or `None` outside the tile.
    pub fn height(&self, i: u16, j: u16) -> Option<f64> {
        (i < self.resolution && j < self.resolution).then(|| self.h(usize::from(i), usize::from(j)))
    }

    /// Whether quad `(qx, qz)` is cut out. False outside the tile.
    pub fn is_hole(&self, qx: u16, qz: u16) -> bool {
        let q = usize::from(self.quads_per_side());
        let (qx, qz) = (usize::from(qx), usize::from(qz));
        if qx >= q || qz >= q {
            return false;
        }
        let bit = qz * q + qx;
        self.holes[bit / 8] >> (bit % 8) & 1 == 1
    }

    /// The dominant layer of quad `(qx, qz)`; `None` outside the tile or with no layers.
    pub fn quad_layer(&self, qx: u16, qz: u16) -> Option<TerrainLayerId> {
        let q = usize::from(self.quads_per_side());
        let (qx, qz) = (usize::from(qx), usize::from(qz));
        if qx >= q || qz >= q || self.layer_count == 0 {
            return None;
        }
        Some(self.layer_ids[usize::from(self.quad_material[qz * q + qx])])
    }

    /// World height at `(x_m, z_m)` metres from the cell's minimum corner. Points outside the
    /// tile read its nearest edge.
    pub fn height_at_local(&self, x_m: f64, z_m: f64) -> f64 {
        self.sample_local(x_m, z_m).height_m
    }

    /// The surface at `(x_m, z_m)` metres from the cell's minimum corner. Points outside the
    /// tile read its nearest edge.
    pub fn sample_local(&self, x_m: f64, z_m: f64) -> LocalSample {
        self.sample_grid(x_m * self.inv_spacing, z_m * self.inv_spacing)
    }

    /// The surface at `(gx, gz)` in sample units: `gx = 1.5` is halfway between samples 1 and
    /// 2 along X. Points outside the tile read its nearest edge; NaN reads sample 0.
    pub fn sample_grid(&self, gx: f64, gz: f64) -> LocalSample {
        let last_quad = i64::from(self.resolution) - 2;
        // `as i64` rounds towards zero, saturates and maps NaN to 0. After the clamp that is
        // the floor, without a call into libm.
        let i = (gx as i64).clamp(0, last_quad);
        let j = (gz as i64).clamp(0, last_quad);
        let fx = nan_to_zero(gx - i as f64).clamp(0.0, 1.0);
        let fz = nan_to_zero(gz - j as f64).clamp(0.0, 1.0);
        let (i, j) = (i as usize, j as usize);
        let h10 = self.h(i + 1, j);
        let h01 = self.h(i, j + 1);
        // Two triangles, split along the diagonal from (i + 1, j) to (i, j + 1).
        let (height_m, rise_x, rise_z) = if fx + fz <= 1.0 {
            let h00 = self.h(i, j);
            let (dx, dz) = (h10 - h00, h01 - h00);
            (h00 + fx * dx + fz * dz, dx, dz)
        } else {
            let h11 = self.h(i + 1, j + 1);
            let (dx, dz) = (h11 - h01, h11 - h10);
            (h11 - (1.0 - fx) * dx - (1.0 - fz) * dz, dx, dz)
        };
        let (sx, sz) = (rise_x * self.inv_spacing, rise_z * self.inv_spacing);
        let inv_len = 1.0 / (sx * sx + 1.0 + sz * sz).sqrt();
        LocalSample {
            height_m,
            normal: Vec3::new(
                (-sx * inv_len) as f32,
                inv_len as f32,
                (-sz * inv_len) as f32,
            ),
            quad_x: i as u16,
            quad_z: j as u16,
        }
    }

    #[inline]
    fn h(&self, i: usize, j: usize) -> f64 {
        let q = self.heights[j * usize::from(self.resolution) + i];
        self.offset_m + f64::from(q) * self.scale_m
    }

    pub(crate) fn layer_id_slots(&self) -> &[TerrainLayerId; MAX_TILE_LAYERS] {
        &self.layer_ids
    }

    pub(crate) fn all_weights(&self) -> &[[u8; 4]] {
        &self.weights
    }
}

fn nan_to_zero(v: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tile whose quantised height at `(i, j)` is `f(i, j)`, with a 2^-4 m step.
    pub(crate) fn tile_from(
        cell: CellId,
        resolution: u16,
        f: impl Fn(usize, usize) -> u16,
    ) -> HeightfieldTile {
        let n = usize::from(resolution);
        let q = n - 1;
        let mut heights = Vec::with_capacity(n * n);
        for j in 0..n {
            for i in 0..n {
                heights.push(f(i, j));
            }
        }
        HeightfieldTile::new(TileParts {
            cell,
            resolution,
            spacing_m: 128.0 / q as f32,
            height_scale_log2: -4,
            height_offset_steps: -160,
            heights,
            normals: vec![OctNormal16::encode(Vec3::Y); n * n],
            weights: vec![[0; 4]; 2 * n * n],
            layer_ids: vec![TerrainLayerId(3), TerrainLayerId(1)],
            holes: vec![0; q * q / 8],
            quad_material: vec![0; q * q],
        })
        .unwrap()
    }

    fn cell() -> CellId {
        CellId::new(0, 5, 9, 0).unwrap()
    }

    fn parts() -> TileParts {
        let n = 129usize;
        TileParts {
            cell: cell(),
            resolution: 129,
            spacing_m: 1.0,
            height_scale_log2: -10,
            height_offset_steps: 0,
            heights: vec![0; n * n],
            normals: vec![OctNormal16::default(); n * n],
            weights: vec![[0; 4]; 2 * n * n],
            layer_ids: vec![],
            holes: vec![0; 2048],
            quad_material: vec![0; 128 * 128],
        }
    }

    #[test]
    fn heights_decode_on_the_lattice() {
        let tile = tile_from(cell(), 129, |i, j| (i + 2 * j) as u16);
        assert_eq!(tile.height_scale_m(), 0.0625);
        assert_eq!(tile.height_offset_m(), -10.0);
        assert_eq!(tile.height(0, 0), Some(-10.0));
        assert_eq!(tile.height(128, 128), Some(-10.0 + 384.0 * 0.0625));
        assert_eq!(tile.height(129, 0), None);
        assert_eq!(tile.size_m(), 128.0);
    }

    #[test]
    fn sampling_at_a_sample_returns_its_height() {
        let tile = tile_from(cell(), 129, |i, j| ((i * 7 + j * 13) % 500) as u16);
        for (i, j) in [(0u16, 0u16), (1, 0), (0, 1), (64, 77), (128, 128), (128, 0)] {
            let got = tile.sample_grid(f64::from(i), f64::from(j)).height_m;
            assert_eq!(Some(got), tile.height(i, j), "({i}, {j})");
        }
    }

    #[test]
    fn sampling_is_the_two_triangles_of_the_quad() {
        // One quad with corners 0, 16, 32 and 160 steps: h00 = 0, h10 = 1, h01 = 2, h11 = 10 m
        // above the offset.
        let tile = tile_from(cell(), 129, |i, j| match (i, j) {
            (1, 0) => 16,
            (0, 1) => 32,
            (1, 1) => 160,
            _ => 0,
        });
        let at = |x: f64, z: f64| tile.sample_grid(x, z).height_m + 10.0;
        // Lower triangle (h00, h10, h01) is the plane x + 2z.
        assert_eq!(at(0.25, 0.25), 0.75);
        // The diagonal belongs to both triangles.
        assert_eq!(at(0.5, 0.5), 1.5);
        // Upper triangle (h10, h11, h01): 10 - 8(1 - x) - 9(1 - z).
        assert_eq!(at(0.75, 0.75), 10.0 - 2.0 - 2.25);
        // Bilinear interpolation would give 3.25 at the centre, not the diagonal's 1.5.
        let lower = tile.sample_grid(0.25, 0.25).normal;
        let expect = Vec3::new(-1.0, 1.0, -2.0);
        let len = expect.length();
        assert!((lower.x - expect.x / len).abs() < 1e-6);
        assert!((lower.y - expect.y / len).abs() < 1e-6);
        assert!((lower.z - expect.z / len).abs() < 1e-6);
    }

    #[test]
    fn sampling_never_reads_outside_the_tile() {
        let tile = tile_from(cell(), 129, |i, j| (i + j) as u16);
        let corner = tile.height(128, 128).unwrap();
        assert_eq!(tile.sample_grid(1e30, 1e30).height_m, corner);
        assert_eq!(tile.sample_grid(f64::INFINITY, 128.0).height_m, corner);
        assert_eq!(tile.sample_grid(-5.0, -1e300).height_m, -10.0);
        assert_eq!(tile.sample_grid(f64::NAN, f64::NAN).height_m, -10.0);
        let s = tile.sample_grid(200.0, 3.5);
        assert_eq!((s.quad_x, s.quad_z), (127, 3));
    }

    #[test]
    fn local_metres_scale_by_the_spacing() {
        let tile = tile_from(cell(), 513, |i, _| i as u16);
        // 0.25 m spacing: 10 m along X is sample 40.
        assert_eq!(tile.height_at_local(10.0, 3.0), -10.0 + 40.0 * 0.0625);
    }

    #[test]
    fn holes_and_quad_layers_read_by_quad() {
        let mut p = parts();
        p.layer_ids = vec![TerrainLayerId(7), TerrainLayerId(2)];
        p.holes[0] = 0b10;
        p.holes[2047] = 0x80;
        p.quad_material[128 + 3] = 1;
        let tile = HeightfieldTile::new(p).unwrap();
        assert!(tile.is_hole(1, 0));
        assert!(!tile.is_hole(0, 0));
        assert!(tile.is_hole(127, 127));
        assert!(!tile.is_hole(128, 0));
        assert_eq!(tile.quad_layer(3, 1), Some(TerrainLayerId(2)));
        assert_eq!(tile.quad_layer(0, 0), Some(TerrainLayerId(7)));
        assert_eq!(tile.quad_layer(128, 0), None);
        assert_eq!(tile.layer_ids(), &[TerrainLayerId(7), TerrainLayerId(2)]);
        assert_eq!(tile.weights(0).len(), 129 * 129);
        assert_eq!(tile.weights(1).len(), 129 * 129);
        assert!(tile.weights(2).is_empty());
    }

    #[test]
    fn new_refuses_parts_that_do_not_make_a_tile() {
        let ok = parts();
        assert!(HeightfieldTile::new(ok.clone()).is_ok());
        type Change = Box<dyn Fn(&mut TileParts)>;
        let cases: Vec<(&str, Change)> = vec![
            ("resolution", Box::new(|p| p.resolution = 128)),
            (
                "slab",
                Box::new(|p| p.cell = CellId::new(0, 0, 0, 3).unwrap()),
            ),
            ("spacing", Box::new(|p| p.spacing_m = 0.0)),
            ("spacing nan", Box::new(|p| p.spacing_m = f32::NAN)),
            ("scale low", Box::new(|p| p.height_scale_log2 = -11)),
            ("scale high", Box::new(|p| p.height_scale_log2 = 1)),
            ("heights", Box::new(|p| p.heights.truncate(5))),
            ("normals", Box::new(|p| p.normals.push(OctNormal16(0)))),
            ("weights", Box::new(|p| p.weights.truncate(129 * 129))),
            ("holes", Box::new(|p| p.holes.push(0))),
            ("quads", Box::new(|p| p.quad_material.push(0))),
            ("material", Box::new(|p| p.quad_material[9] = 1)),
            (
                "unused marker",
                Box::new(|p| p.layer_ids = vec![TerrainLayerId::NONE]),
            ),
            (
                "repeat",
                Box::new(|p| p.layer_ids = vec![TerrainLayerId(1), TerrainLayerId(1)]),
            ),
        ];
        for (name, change) in cases {
            let mut p = ok.clone();
            change(&mut p);
            assert!(
                matches!(HeightfieldTile::new(p), Err(TerrainError::BadTile(_))),
                "{name}"
            );
        }
        // A cell of a higher level is a far heightfield, and a tile comes apart as it was made.
        let mut far = ok.clone();
        far.cell = CellId::new(3, 2, 1, 0).unwrap();
        far.spacing_m = 8.0;
        let tile = HeightfieldTile::new(far.clone()).unwrap();
        assert_eq!(tile.size_m(), 1024.0);
        assert_eq!(tile.into_parts(), far);
        let mut p = ok;
        p.layer_ids = (0..9).map(TerrainLayerId).collect();
        assert_eq!(
            HeightfieldTile::new(p),
            Err(TerrainError::TooManyLayers {
                cell: cell(),
                count: 9
            })
        );
    }
}
