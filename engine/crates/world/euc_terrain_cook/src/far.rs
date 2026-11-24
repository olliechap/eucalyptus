//! Far (HLOD) heightfields: one 129² tile over each cell of a higher level, cooked from the
//! same sources as the leaf tiles (TERR-02). They are the `"terrain_hlod"` payloads.

use std::borrow::Cow;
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
        let far_grid = far_grid(&self.grid, level)?;
        let cells: BTreeSet<(u32, u32)> = self
            .tiles
            .keys()
            .map(|cell| (cell.x() >> level, cell.y() >> level))
            .collect();
        let exists = |cx: i64, cy: i64| self.tile_at(cx, cy).is_some();
        let mut fetch = |cell: CellId| {
            self.tiles
                .get(&cell)
                .map(Cow::Borrowed)
                .ok_or(TerrainCookError::NoSource(cell))
        };
        let mut sources = Vec::with_capacity(cells.len());
        for (x, y) in cells {
            if let Some(tile) = far_source(level, x, y, &exists, &mut fetch)? {
                sources.push(tile);
            }
        }
        let cooked = SourceSet::new(far_grid, sources)?.cook_all()?;
        cooked
            .into_iter()
            .map(|tile| far_tile(tile, level))
            .collect()
    }
}

/// The world with the cells of `level` (1 to the grid's top level, at most 7) as its leaves:
/// the grid a far source tile belongs to.
pub(crate) fn far_grid(grid: &GridDesc, level: u8) -> Result<GridDesc, TerrainCookError> {
    if level == 0 || level > grid.top_level() || level > 7 {
        return Err(TerrainCookError::BadGrid(
            "far heightfields are for levels 1 to the grid's top, at most 7".to_string(),
        ));
    }
    GridDesc::new(
        grid.cell_size_m(level),
        grid.levels - level,
        grid.size_log2() - level,
        grid.slab_height_m,
    )
    .map_err(|err| TerrainCookError::BadGrid(err.to_string()))
}

/// A tile cooked on the far grid, given the cell of `level` it covers.
pub(crate) fn far_tile(
    tile: HeightfieldTile,
    level: u8,
) -> Result<HeightfieldTile, TerrainCookError> {
    let mut parts = tile.into_parts();
    let cell = CellId::new(level, parts.cell.x(), parts.cell.y(), 0).ok_or_else(|| {
        TerrainCookError::BadGrid("a far cell does not fit a cell id".to_string())
    })?;
    parts.cell = cell;
    HeightfieldTile::new(parts).map_err(|source| TerrainCookError::Tile { cell, source })
}

/// The leaf cells, inclusive on both axes, whose sources the far source over cell `(x, y)` of
/// `level` reads: the cells under it and the ring one cell wide around them. A sample on a
/// leaf edge is owned by the greater neighbour, or by the lesser one where the greater has no
/// source, and the far tile's last row and column lie on its neighbours' first.
pub(crate) fn far_source_leaves(level: u8, x: u32, y: u32) -> ([i64; 2], [i64; 2]) {
    let range = |v: u32| [(i64::from(v) << level) - 1, (i64::from(v) + 1) << level];
    (range(x), range(y))
}

/// The source of the far tile over cell `(x, y)` of `level`, as a leaf tile of the far grid,
/// or `None` if no leaf sample lies in it. `exists` says whether a leaf cell (any `i64`
/// coordinates) has a source; `fetch` gives one that does. The tiles are fetched one at a
/// time, in ascending `(y, x)` order, and only those of [`far_source_leaves`].
pub(crate) fn far_source<'a>(
    level: u8,
    x: u32,
    y: u32,
    exists: &dyn Fn(i64, i64) -> bool,
    fetch: &mut dyn FnMut(CellId) -> Result<Cow<'a, SourceTile>, TerrainCookError>,
) -> Result<Option<SourceTile>, TerrainCookError> {
    let n = usize::from(TILE_RESOLUTION);
    let quads = n - 1;
    // Fine lattice units between far samples: a leaf sample is four units. Every far sample
    // is a sample of every leaf tile that touches it, standard or hero.
    let step = 4i64 << level;
    let (x0, y0) = (
        (i64::from(x) * FINE) << level,
        (i64::from(y) * FINE) << level,
    );
    // The owner of a fine-lattice point: of the leaf tiles that hold it, the one with the
    // greatest (y, x), as `SourceSet::point` has it.
    let owner = |px: i64, py: i64| -> Option<(i64, i64)> {
        let (cx, cy) = (px.div_euclid(FINE), py.div_euclid(FINE));
        let on_x = px.rem_euclid(FINE) == 0;
        let on_y = py.rem_euclid(FINE) == 0;
        for ty in [Some(cy), on_y.then_some(cy - 1)].into_iter().flatten() {
            for tx in [Some(cx), on_x.then_some(cx - 1)].into_iter().flatten() {
                if exists(tx, ty) {
                    return Some((tx, ty));
                }
            }
        }
        None
    };
    // The far sample indices along one axis that lie in leaf cell `c`'s closed extent.
    let indices = |c: i64, origin: i64| -> Option<(usize, usize)> {
        let (low, high) = (c * FINE - origin, (c + 1) * FINE - origin);
        let first = (low + step - 1).div_euclid(step).max(0);
        let last = high.div_euclid(step).min(quads as i64);
        (first <= last).then_some((first as usize, last as usize))
    };
    let mut heights = vec![f32::NAN; n * n];
    let mut layers: BTreeMap<TerrainLayerId, Vec<u8>> = BTreeMap::new();
    let (xs, ys) = far_source_leaves(level, x, y);
    for cy in ys[0]..=ys[1] {
        for cx in xs[0]..=xs[1] {
            if !exists(cx, cy) {
                continue;
            }
            let (Ok(ux), Ok(uy)) = (u32::try_from(cx), u32::try_from(cy)) else {
                continue;
            };
            let Some(cell) = CellId::new(0, ux, uy, 0) else {
                continue;
            };
            let (Some((i0, i1)), Some((j0, j1))) = (indices(cx, x0), indices(cy, y0)) else {
                continue;
            };
            let mut owned = Vec::new();
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let (px, py) = (x0 + i as i64 * step, y0 + j as i64 * step);
                    if owner(px, py) == Some((cx, cy)) {
                        owned.push((i, j, px - cx * FINE, py - cy * FINE));
                    }
                }
            }
            if owned.is_empty() {
                continue;
            }
            let tile = fetch(cell)?;
            let res = usize::from(tile.resolution);
            let tile_step = FINE / (res as i64 - 1);
            for (i, j, lx, ly) in owned {
                let at = (ly / tile_step) as usize * res + (lx / tile_step) as usize;
                heights[j * n + i] = tile.heights[at];
                for layer in &tile.layers {
                    if layer.weights[at] > 0 {
                        layers.entry(layer.id).or_insert_with(|| vec![0; n * n])[j * n + i] =
                            layer.weights[at];
                    }
                }
            }
        }
    }
    // Samples over no leaf tile are corners of hole quads only: any height will do, and the
    // first of the tile's own (row by row) keeps its range small.
    let Some(fill) = heights.iter().copied().find(|h| !h.is_nan()) else {
        return Ok(None);
    };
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
            holes[qz * quads + qx] = !exists(leaf_x, leaf_y);
        }
    }
    let mut layers: Vec<SourceLayer> = layers
        .into_iter()
        .map(|(id, weights)| SourceLayer { id, weights })
        .collect();
    if layers.len() > MAX_TILE_LAYERS {
        let total = |layer: &SourceLayer| layer.weights.iter().map(|w| u64::from(*w)).sum::<u64>();
        layers.sort_by(|a, b| total(b).cmp(&total(a)).then(a.id.cmp(&b.id)));
        layers.truncate(MAX_TILE_LAYERS);
    }
    let Some(cell) = CellId::new(0, x, y, 0) else {
        return Ok(None);
    };
    Ok(Some(SourceTile {
        // A leaf cell of the far grid.
        cell,
        resolution: TILE_RESOLUTION,
        heights,
        layers,
        holes,
    }))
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

    /// TERR-02's far source, a point at a time over the whole set: the reference the
    /// tile-at-a-time build is held to.
    fn reference_far_source(set: &SourceSet, level: u8, x: u32, y: u32) -> Option<SourceTile> {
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
                let point = set.point(x0 + i as i64 * step, y0 + j as i64 * step);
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
                holes[qz * quads + qx] = set.tile_at(leaf_x, leaf_y).is_none();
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

    #[test]
    fn far_sources_built_a_tile_at_a_time_match_the_point_by_point_reference() {
        let mut worlds = vec![sources()];
        // A hero tile, a ragged edge and more than eight layers under one far cell.
        let mut tiles = Vec::new();
        for cy in 2..7u32 {
            for cx in 1..7u32 {
                if (cx + cy) % 5 == 0 {
                    continue;
                }
                let res = if (cx, cy) == (3, 4) { 513 } else { 129 };
                let scale = f64::from(res - 1) / 128.0;
                let mut tile = SourceTile::from_fn(cell(cx, cy), res, |i, j| {
                    ground(
                        f64::from(cx * 128) + i as f64 / scale,
                        f64::from(cy * 128) + j as f64 / scale,
                    ) + (i * 7 + j * 3) as f32 * 0.001
                });
                let n = usize::from(res);
                for layer in 0..3u16 {
                    tile.layers.push(SourceLayer {
                        id: TerrainLayerId((cx * 3 + cy) as u16 % 11 + layer),
                        weights: (0..n * n)
                            .map(|k| ((k * 13 + usize::from(layer) * 41) % 256) as u8)
                            .collect(),
                    });
                }
                tiles.push(tile);
            }
        }
        worlds.push(SourceSet::new(grid(), tiles).unwrap());
        for set in &worlds {
            for level in 1..=2u8 {
                let cells: BTreeSet<(u32, u32)> = set
                    .cells()
                    .map(|c| (c.x() >> level, c.y() >> level))
                    .collect();
                let exists = |cx: i64, cy: i64| set.tile_at(cx, cy).is_some();
                let mut fetch = |cell: CellId| Ok(Cow::Borrowed(set.tile(cell).unwrap()));
                for (x, y) in cells {
                    let got = far_source(level, x, y, &exists, &mut fetch).unwrap();
                    assert_eq!(
                        got,
                        reference_far_source(set, level, x, y),
                        "level {level} ({x}, {y})"
                    );
                }
            }
        }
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
