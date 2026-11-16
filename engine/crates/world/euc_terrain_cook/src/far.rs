//! Far (HLOD) heightfields: one 129² tile over each cell of a higher level, cooked from the
//! same sources as the leaf tiles (TERR-02). They are the `"terrain_hlod"` payloads.

use std::collections::{BTreeMap, BTreeSet};

use euc_terrain::{HeightfieldTile, TerrainLayerId, MAX_TILE_LAYERS, TILE_RESOLUTION};
use euc_world::{CellId, GridDesc};

use crate::{SourceLayer, SourceSet, SourceTile, TerrainCookError, FINE};

impl SourceSet {
    /// Cooks the far heightfields of `level` (1 to the grid's top level): one tile for every
    /// cell of that level with a source tile under it, ascending. A far tile has a sample
    /// every `2^level` leaf samples, taken where the leaf tiles have theirs.
    ///
    /// Far tiles of one level go through the same cook as leaf tiles, so neighbours decode
    /// their shared edge to the same bits. A far tile's heights are its own rounding of the
    /// sources, a height step or so from the leaf tiles' at the same places. Where a leaf
    /// cell has no source the far tile has holes. Only the eight heaviest layers of the
    /// cells under a far tile are kept.
    pub fn cook_far(&self, level: u8) -> Result<Vec<HeightfieldTile>, TerrainCookError> {
        let bad = |reason: &str| TerrainCookError::BadGrid(reason.to_string());
        if level == 0 || level > self.grid.top_level() || level > 7 {
            return Err(bad(
                "far heightfields are for levels 1 to the grid's top, at most 7",
            ));
        }
        // The same world with cells of this level as its leaves.
        let far_grid = GridDesc::new(
            self.grid.cell_size_m(level),
            self.grid.levels - level,
            self.grid.size_log2() - level,
            self.grid.slab_height_m,
        )
        .map_err(|err| TerrainCookError::BadGrid(err.to_string()))?;
        let cells: BTreeSet<(u32, u32)> = self
            .tiles
            .keys()
            .map(|cell| (cell.x() >> level, cell.y() >> level))
            .collect();
        let mut sources = Vec::with_capacity(cells.len());
        for (x, y) in cells {
            if let Some(tile) = self.far_source(level, x, y) {
                sources.push(tile);
            }
        }
        let cooked = SourceSet::new(far_grid, sources)?.cook_all()?;
        cooked
            .into_iter()
            .map(|tile| {
                let mut parts = tile.into_parts();
                let cell = CellId::new(level, parts.cell.x(), parts.cell.y(), 0)
                    .ok_or_else(|| bad("a far cell does not fit a cell id"))?;
                parts.cell = cell;
                HeightfieldTile::new(parts)
                    .map_err(|source| TerrainCookError::Tile { cell, source })
            })
            .collect()
    }

    /// The source of the far tile over cell `(x, y)` of `level`, as a leaf tile of the far
    /// grid, or `None` if no leaf sample lies in it.
    fn far_source(&self, level: u8, x: u32, y: u32) -> Option<SourceTile> {
        let n = usize::from(TILE_RESOLUTION);
        let quads = n - 1;
        // Fine lattice units between far samples: a leaf sample is four units.
        let step = 4i64 << level;
        let (x0, y0) = (
            (i64::from(x) * FINE) << level,
            (i64::from(y) * FINE) << level,
        );
        let mut heights = vec![f32::NAN; n * n];
        let mut layers: BTreeMap<TerrainLayerId, Vec<u8>> = BTreeMap::new();
        let mut known = None;
        for j in 0..n {
            for i in 0..n {
                let point = self.point(x0 + i as i64 * step, y0 + j as i64 * step);
                let Some((owner, oi, oj)) = point.holders[0] else {
                    continue;
                };
                let at = oj * usize::from(owner.resolution) + oi;
                heights[j * n + i] = owner.heights[at];
                known = known.or(Some(owner.heights[at]));
                for layer in &owner.layers {
                    if layer.weights[at] > 0 {
                        layers.entry(layer.id).or_insert_with(|| vec![0; n * n])[j * n + i] =
                            layer.weights[at];
                    }
                }
            }
        }
        // Samples over no leaf tile are corners of hole quads only: any height will do, and
        // one of the tile's own keeps its range small.
        let fill = known?;
        for height in &mut heights {
            if height.is_nan() {
                *height = fill;
            }
        }
        // A far quad lies inside one leaf cell: it is a hole where that cell has no source.
        let per_leaf = quads >> level;
        let mut holes = vec![false; quads * quads];
        for qz in 0..quads {
            for qx in 0..quads {
                let leaf_x = (i64::from(x) << level) + (qx / per_leaf) as i64;
                let leaf_y = (i64::from(y) << level) + (qz / per_leaf) as i64;
                holes[qz * quads + qx] = self.tile_at(leaf_x, leaf_y).is_none();
            }
        }
        let mut layers: Vec<SourceLayer> = layers
            .into_iter()
            .map(|(id, weights)| SourceLayer { id, weights })
            .collect();
        if layers.len() > MAX_TILE_LAYERS {
            let total =
                |layer: &SourceLayer| layer.weights.iter().map(|w| u64::from(*w)).sum::<u64>();
            layers.sort_by(|a, b| total(b).cmp(&total(a)).then(a.id.cmp(&b.id)));
            layers.truncate(MAX_TILE_LAYERS);
        }
        Some(SourceTile {
            // A leaf cell of the far grid.
            cell: CellId::new(0, x, y, 0)?,
            resolution: TILE_RESOLUTION,
            heights,
            layers,
            holes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_terrain::{SamplePrecision, Terrain};

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    /// Height of the ground at a leaf lattice point, in metres.
    fn ground(gx: f64, gz: f64) -> f32 {
        (20.0 * ((gx * 0.004).sin() + (gz * 0.006).cos()) + gx * 0.02) as f32
    }

    /// Leaf sources over cells 4..8 on both axes but (6, 5), each with one layer.
    fn sources() -> SourceSet {
        let mut tiles = Vec::new();
        for cy in 4..8u32 {
            for cx in 4..8u32 {
                if (cx, cy) == (6, 5) {
                    continue;
                }
                let mut tile = SourceTile::from_fn(cell(cx, cy), 129, |i, j| {
                    ground(
                        f64::from(cx * 128) + i as f64,
                        f64::from(cy * 128) + j as f64,
                    )
                });
                tile.layers.push(SourceLayer {
                    id: TerrainLayerId(cx as u16),
                    weights: vec![200; 129 * 129],
                });
                tiles.push(tile);
            }
        }
        SourceSet::new(grid(), tiles).unwrap()
    }

    #[test]
    fn far_tiles_follow_the_ground_at_their_spacing() {
        let set = sources();
        let far = set.cook_far(1).unwrap();
        // Level-1 cells (2..4, 2..4) cover the leaves.
        let cells: Vec<CellId> = far.iter().map(|t| t.cell()).collect();
        assert_eq!(
            cells,
            vec![
                CellId::new(1, 2, 2, 0).unwrap(),
                CellId::new(1, 3, 2, 0).unwrap(),
                CellId::new(1, 2, 3, 0).unwrap(),
                CellId::new(1, 3, 3, 0).unwrap(),
            ]
        );
        for tile in &far {
            assert_eq!(tile.resolution(), 129);
            assert_eq!(tile.spacing_m(), 2.0);
            let (x0, z0) = (tile.cell().x() * 256, tile.cell().y() * 256);
            for (i, j) in [(0u16, 0u16), (5, 9), (64, 64), (128, 128), (127, 3)] {
                // Not over the missing leaf (6, 5): x 768..896, z 640..768.
                let (gx, gz) = (x0 + u32::from(i) * 2, z0 + u32::from(j) * 2);
                if (768..=896).contains(&gx) && (640..=768).contains(&gz) {
                    continue;
                }
                let want = f64::from(ground(f64::from(gx), f64::from(gz)));
                let got = tile.height(i, j).unwrap();
                assert!(
                    (got - want).abs() <= tile.height_scale_m(),
                    "{} ({i}, {j})",
                    tile.cell()
                );
            }
        }
        // The layers of the two leaf columns under the far tile are kept, and the layer of
        // the next column, whose tiles own the samples on the shared edge.
        assert_eq!(far[0].layer_ids().len(), 3);
    }

    #[test]
    fn far_tiles_share_their_edges_and_have_holes_over_missing_leaves() {
        let set = sources();
        let far = set.cook_far(1).unwrap();
        let (west, east) = (&far[0], &far[1]);
        for j in 0..129u16 {
            assert_eq!(
                west.height(128, j).unwrap().to_bits(),
                east.height(0, j).unwrap().to_bits()
            );
        }
        let (north, south) = (&far[0], &far[2]);
        for i in 0..129u16 {
            assert_eq!(
                north.height(i, 128).unwrap().to_bits(),
                south.height(i, 0).unwrap().to_bits()
            );
        }
        // Leaf (6, 5) is a quarter of far cell (3, 2): its quads 0..64 along X and 64..128
        // along Z.
        let holed = &far[1];
        assert!(holed.is_hole(0, 64) && holed.is_hole(63, 127) && holed.is_hole(30, 100));
        assert!(!holed.is_hole(64, 64) && !holed.is_hole(0, 63) && !holed.is_hole(100, 20));
        assert_eq!(
            holed.holes().iter().map(|b| b.count_ones()).sum::<u32>(),
            64 * 64
        );
        assert!(far[0].holes().iter().all(|b| *b == 0));
    }

    #[test]
    fn a_coarser_level_covers_more_with_fewer_tiles_and_feeds_sampling() {
        let set = sources();
        let far = set.cook_far(2).unwrap();
        assert_eq!(far.len(), 1);
        assert_eq!(far[0].cell(), CellId::new(2, 1, 1, 0).unwrap());
        assert_eq!(far[0].spacing_m(), 4.0);
        let mut terrain = Terrain::new(grid());
        terrain
            .insert_far_tile(far.into_iter().next().unwrap())
            .unwrap();
        // World (-300, -100) is lattice point (724, 924), over a leaf that has a source.
        let sample = terrain.sample(euc_math::WorldPos(euc_math::DVec3::new(
            -300.0, 0.0, -100.0,
        )));
        assert_eq!(sample.precision, SamplePrecision::Hlod(4.0));
        assert!((sample.height_m - f64::from(ground(724.0, 924.0))).abs() < 0.05);
        assert!(!sample.hole);
    }

    #[test]
    fn levels_outside_the_grid_are_refused() {
        let set = sources();
        for level in [0, 3, 9] {
            assert!(matches!(
                set.cook_far(level),
                Err(TerrainCookError::BadGrid(_))
            ));
        }
        let empty = SourceSet::new(grid(), vec![]).unwrap();
        assert!(empty.cook_far(1).unwrap().is_empty());
    }
}
