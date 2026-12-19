//! Heightmap import (APIPE-11): a 16-bit heightmap's samples, one texel per lattice sample,
//! as heights a [`TerrainSourceWriter`](crate::TerrainSourceWriter) writes into whole cells.
//!
//! `euc_asset_pipeline::decode_heightmap` reads the file (a 16-bit greyscale PNG or a
//! little-endian `u16` RAW); this crate takes its plain samples, so the world crates link no
//! image decoder. Import writes source tiles, not cooked output: there is no cook step or cache
//! key of its own.

use euc_terrain::{HERO_TILE_RESOLUTION, TILE_RESOLUTION};
use euc_world::GridDesc;

use crate::{SourceSamples, TerrainCookError, MAX_SOURCE_HEIGHT_M};

/// The largest heightmap side: 128 leaf cells of 129 samples (`128 · 128 + 1`), or 32 hero
/// cells of 513. At this size the samples are about 0.5 GiB of `u16` and the heights 1 GiB
/// of `f32`.
pub const MAX_HEIGHTMAP_SIDE: u32 = 16_385;

fn refuse(reason: String) -> TerrainCookError {
    TerrainCookError::Heightmap(reason)
}

/// A heightmap's `width × height` samples (row by row, top row first) as source heights on
/// the level-0 lattice of `grid` for tiles of `resolution` (129, or 513 for hero tiles), with
/// texel `(0, 0)` at lattice sample `origin` (x, z).
///
/// Texel `(x, y)` is lattice sample `(origin.0 + x, origin.1 + y)`: image x is +x, and image
/// rows go toward +z, so row 0 is `origin.1`. One texel is one sample, `leaf_size_m /
/// (resolution − 1)` apart (1 m for 128 m cells at 129); nothing is resampled. A heightmap
/// fills its cells exactly at `k · (resolution − 1) + 1` texels a side (1025, 2049, 4097, … at
/// 129; `k · 512 + 1` at 513). A value `v` is `min_m + v / 65535 · (max_m − min_m)` metres,
/// computed in `f64` and rounded once, so 0 is exactly `min_m` and 65535 exactly `max_m`.
///
/// A heightmap that covers some cells only in part (1024² at 129, say) is accepted: the writer
/// leaves the cells at its edge alone and lists them in its report's `partly_covered`.
///
/// Refused: a resolution other than 129 or 513; a zero side, or one past
/// [`MAX_HEIGHTMAP_SIDE`]; a sample count other than `width × height`; a range that is not
/// finite, is flat or inverted (`min_m >= max_m`), or reaches past
/// [`MAX_SOURCE_HEIGHT_M`]; a sample off the grid's lattice; and a heightmap that wholly covers
/// no cell.
///
/// From file to source tiles, keeping a person's sculpting on a re-import (the writer's record
/// is kept beside the heightmap):
///
/// ```
/// use euc_terrain_cook::{heightmap_samples, SourceSet, TerrainSourceWriter};
/// use euc_world::GridDesc;
/// use std::collections::BTreeMap;
///
/// let grid = GridDesc::new(128.0, 3, 3, 64.0).unwrap();
/// // The samples `euc_asset_pipeline::decode_heightmap` returns for `terrain/island.png`:
/// // here a 257² ramp, which fills four cells.
/// let (width, height) = (257, 257);
/// let samples: Vec<u16> = (0..width * height).map(|i| (i % width * 200) as u16).collect();
/// let heights =
///     heightmap_samples(&grid, 129, (0, 0), width, height, &samples, -20.0, 300.0).unwrap();
/// let writer = TerrainSourceWriter::new(grid, 129, "heightmap:terrain/island.png")
///     .unwrap()
///     .heights(heights)
///     .unwrap();
/// // `previous` is the record read back from `terrain/island.png.terrain.ron`, if any.
/// let sources = SourceSet::new(grid, Vec::new()).unwrap();
/// let write = writer.write(&sources, &BTreeMap::new(), None).unwrap();
/// assert_eq!(write.report.written.len(), 4);
/// // Then: `write_source_dir_in_content(content, dir, &write.sources, &write.meta)`, and
/// // `write.record.to_ron()` saved as `terrain/island.png.terrain.ron`.
/// let _record_text = write.record.to_ron();
/// ```
#[allow(clippy::too_many_arguments)]
pub fn heightmap_samples(
    grid: &GridDesc,
    resolution: u16,
    origin: (i64, i64),
    width: u32,
    height: u32,
    samples: &[u16],
    min_m: f32,
    max_m: f32,
) -> Result<SourceSamples<f32>, TerrainCookError> {
    if resolution != TILE_RESOLUTION && resolution != HERO_TILE_RESOLUTION {
        return Err(refuse(format!(
            "tiles of {resolution} samples; a heightmap is for tiles of {TILE_RESOLUTION} or \
             {HERO_TILE_RESOLUTION}"
        )));
    }
    if width == 0 || height == 0 || width > MAX_HEIGHTMAP_SIDE || height > MAX_HEIGHTMAP_SIDE {
        return Err(refuse(format!(
            "{width}x{height} is not 1 to {MAX_HEIGHTMAP_SIDE} samples a side"
        )));
    }
    if samples.len() as u64 != u64::from(width) * u64::from(height) {
        return Err(refuse(format!(
            "{} samples do not fill {width}x{height}",
            samples.len()
        )));
    }
    if !min_m.is_finite() || !max_m.is_finite() {
        return Err(refuse(format!(
            "the range {min_m} to {max_m} m is not finite"
        )));
    }
    if min_m >= max_m {
        return Err(refuse(format!(
            "the range {min_m} to {max_m} m is flat or inverted; the lowest comes first"
        )));
    }
    if min_m < -MAX_SOURCE_HEIGHT_M || max_m > MAX_SOURCE_HEIGHT_M {
        return Err(refuse(format!(
            "the range {min_m} to {max_m} m reaches past {MAX_SOURCE_HEIGHT_M} m"
        )));
    }
    grid.validate()
        .map_err(|err| TerrainCookError::BadGrid(err.to_string()))?;
    let q = i64::from(resolution) - 1;
    let last = i64::from(grid.cells_per_side(0)) * q;
    let (x0, z0) = origin;
    let (x1, z1) = (x0 + i64::from(width) - 1, z0 + i64::from(height) - 1);
    if x0 < 0 || z0 < 0 || x1 > last || z1 > last {
        return Err(refuse(format!(
            "samples {x0} to {x1} by {z0} to {z1} reach off the grid's lattice, 0 to {last} a side"
        )));
    }
    // A whole cell needs a multiple of `q` from the origin's next cell edge to `q` past it.
    let covers_one = |start: i64, end: i64| {
        let first = start.div_euclid(q) + i64::from(start.rem_euclid(q) != 0);
        (first + 1) * q <= end
    };
    if !covers_one(x0, x1) || !covers_one(z0, z1) {
        return Err(refuse(format!(
            "{width}x{height} at ({x0}, {z0}) wholly covers no cell of {resolution} samples"
        )));
    }
    let (lo, span) = (f64::from(min_m), f64::from(max_m) - f64::from(min_m));
    let values = samples
        .iter()
        .map(|&v| (lo + f64::from(v) / 65535.0 * span) as f32)
        .collect();
    Ok(SourceSamples {
        resolution,
        x: x0,
        z: z0,
        w: width,
        h: height,
        values,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use euc_world::CellId;

    use super::*;
    use crate::{KeptBecause, SourcePart, SourceSet, TerrainSourceWriter};

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 3, 64.0).unwrap()
    }

    fn reason(err: TerrainCookError) -> String {
        err.to_string()
    }

    /// A `w × h` heightmap whose texel `(x, y)` is `x * 97 + y * 31`, wrapping.
    fn ramp(w: u32, h: u32) -> Vec<u16> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x * 97 + y * 31) as u16))
            .collect()
    }

    fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    #[test]
    fn the_mapping_ends_are_exact() {
        let g = grid();
        let samples = [0u16, 65535, 32768, 1];
        let at = |lo: f32, hi: f32| {
            let mut big = vec![0u16; 129 * 129];
            big[..4].copy_from_slice(&samples);
            heightmap_samples(&g, 129, (0, 0), 129, 129, &big, lo, hi)
                .unwrap()
                .values[..4]
                .to_vec()
        };
        let v = at(-20.0, 300.0);
        assert_eq!(v[0], -20.0);
        assert_eq!(v[1], 300.0);
        // Pinned bits: 32768 / 65535 of 320 m above -20 m, and one step of it.
        assert_eq!(v[2].to_bits(), 140.002_44_f32.to_bits(), "{}", v[2]);
        assert_eq!(v[3].to_bits(), (-19.995_117_f32).to_bits(), "{}", v[3]);
        let v = at(0.1, 0.3);
        assert_eq!((v[0], v[1]), (0.1, 0.3));
    }

    #[test]
    fn each_texel_is_its_lattice_sample_in_every_cell() {
        let g = grid();
        let (w, h) = (257, 257);
        let map = ramp(w, h);
        let heights = heightmap_samples(&g, 129, (0, 0), w, h, &map, 0.0, 65535.0).unwrap();
        let write = TerrainSourceWriter::new(g, 129, "heightmap:t.png")
            .unwrap()
            .heights(heights)
            .unwrap()
            .write(
                &SourceSet::new(g, Vec::new()).unwrap(),
                &BTreeMap::new(),
                None,
            )
            .unwrap();
        assert_eq!(
            write.report.written,
            [cell(0, 0), cell(1, 0), cell(0, 1), cell(1, 1)]
        );
        assert!(write.report.partly_covered.is_empty());
        for c in [cell(0, 0), cell(1, 0), cell(0, 1), cell(1, 1)] {
            let tile = write.sources.tile(c).unwrap();
            for j in 0..129usize {
                for i in 0..129usize {
                    let (x, z) = (c.x() as usize * 128 + i, c.y() as usize * 128 + j);
                    assert_eq!(
                        tile.heights[j * 129 + i],
                        f32::from(map[z * w as usize + x]),
                        "cell {c} sample ({i}, {j})"
                    );
                }
            }
        }
    }

    #[test]
    fn an_origin_lands_in_its_cells_and_partial_cells_are_left() {
        let g = grid();
        // 129² at (256, 128) is exactly cell (2, 1).
        let map = ramp(129, 129);
        let heights = heightmap_samples(&g, 129, (256, 128), 129, 129, &map, 0.0, 1.0).unwrap();
        let write = TerrainSourceWriter::new(g, 129, "heightmap:a.png")
            .unwrap()
            .heights(heights)
            .unwrap()
            .write(
                &SourceSet::new(g, Vec::new()).unwrap(),
                &BTreeMap::new(),
                None,
            )
            .unwrap();
        assert_eq!(write.report.written, [cell(2, 1)]);
        // 1024² at the origin wholly covers 7 x 7 cells and touches the eighth row and column.
        let map = ramp(1024, 1024);
        let heights = heightmap_samples(&g, 129, (0, 0), 1024, 1024, &map, 0.0, 1.0).unwrap();
        let write = TerrainSourceWriter::new(g, 129, "heightmap:b.png")
            .unwrap()
            .heights(heights)
            .unwrap()
            .write(
                &SourceSet::new(g, Vec::new()).unwrap(),
                &BTreeMap::new(),
                None,
            )
            .unwrap();
        assert_eq!(write.report.written.len(), 49);
        assert_eq!(write.report.partly_covered.len(), 15);
        assert!(write
            .report
            .partly_covered
            .iter()
            .all(|c| c.x() == 7 || c.y() == 7));
    }

    #[test]
    fn bad_heightmaps_are_refused() {
        let g = grid();
        let map = ramp(129, 129);
        let call = |res: u16, origin: (i64, i64), w: u32, h: u32, s: &[u16], lo: f32, hi: f32| {
            reason(heightmap_samples(&g, res, origin, w, h, s, lo, hi).unwrap_err())
        };
        let ok = |res, origin, w, h, s| call(res, origin, w, h, s, 0.0, 1.0);
        assert!(ok(130, (0, 0), 129, 129, &map).contains("tiles of 130 samples"));
        assert!(ok(129, (0, 0), 0, 129, &[]).contains("0x129 is not 1 to 16385"));
        assert!(ok(129, (0, 0), 16_386, 1, &[]).contains("16386x1"));
        assert!(ok(129, (0, 0), 129, 128, &map).contains("16641 samples do not fill 129x128"));
        for (lo, hi) in [(f32::NAN, 1.0), (0.0, f32::INFINITY)] {
            assert!(call(129, (0, 0), 129, 129, &map, lo, hi).contains("not finite"));
        }
        for (lo, hi) in [(1.0, 1.0), (2.0, 1.0)] {
            assert!(call(129, (0, 0), 129, 129, &map, lo, hi).contains("flat or inverted"));
        }
        let far = MAX_SOURCE_HEIGHT_M * 2.0;
        assert!(call(129, (0, 0), 129, 129, &map, 0.0, far).contains("reaches past"));
        assert!(call(129, (0, 0), 129, 129, &map, -far, 0.0).contains("reaches past"));
        // Off the lattice: 8 cells of 128 end at 1024.
        assert!(ok(129, (-1, 0), 129, 129, &map).contains("off the grid's lattice, 0 to 1024"));
        assert!(ok(129, (896, 897), 129, 129, &map).contains("off the grid"));
        // On the grid, but no whole cell: offset by one sample.
        assert!(ok(129, (1, 0), 129, 129, &map).contains("wholly covers no cell"));
        let small = ramp(100, 100);
        assert!(ok(129, (0, 0), 100, 100, &small).contains("wholly covers no cell"));
    }

    #[test]
    fn a_reimport_keeps_a_sculpted_cell() {
        let g = grid();
        let writer = |map: &[u16]| {
            TerrainSourceWriter::new(g, 129, "heightmap:t.png")
                .unwrap()
                .heights(heightmap_samples(&g, 129, (0, 0), 257, 257, map, 0.0, 100.0).unwrap())
                .unwrap()
        };
        let first = writer(&ramp(257, 257))
            .write(
                &SourceSet::new(g, Vec::new()).unwrap(),
                &BTreeMap::new(),
                None,
            )
            .unwrap();
        // A person sculpts cell (1, 1).
        let mut tiles: Vec<_> = first
            .sources
            .cells()
            .map(|c| first.sources.tile(c).unwrap().clone())
            .collect();
        let sculpted = tiles.iter_mut().find(|t| t.cell == cell(1, 1)).unwrap();
        sculpted.heights[129 * 64 + 64] += 5.0;
        let sculpted = sculpted.heights.clone();
        let edited = SourceSet::new(g, tiles).unwrap();
        // The heightmap changes everywhere and is imported again.
        let changed: Vec<u16> = ramp(257, 257).iter().map(|v| v.wrapping_add(7)).collect();
        let again = writer(&changed)
            .write(&edited, &first.meta, Some(&first.record))
            .unwrap();
        assert_eq!(again.report.written, [cell(0, 0), cell(1, 0), cell(0, 1)]);
        assert_eq!(again.report.kept.len(), 1);
        assert_eq!(again.report.kept[0].cell, cell(1, 1));
        assert_eq!(again.report.kept[0].part, SourcePart::Heights);
        assert_eq!(again.report.kept[0].because, KeptBecause::Edited);
        assert_eq!(again.sources.tile(cell(1, 1)).unwrap().heights, sculpted);
    }

    #[test]
    fn imported_terrain_cooks_to_the_mapped_heights() {
        let g = grid();
        let map = ramp(257, 257);
        let (lo, hi) = (-20.0f32, 300.0f32);
        let heights = heightmap_samples(&g, 129, (0, 0), 257, 257, &map, lo, hi).unwrap();
        let write = TerrainSourceWriter::new(g, 129, "heightmap:t.png")
            .unwrap()
            .heights(heights)
            .unwrap()
            .write(
                &SourceSet::new(g, Vec::new()).unwrap(),
                &BTreeMap::new(),
                None,
            )
            .unwrap();
        // Through the files a project keeps, as the doc example does.
        let dir = std::env::temp_dir().join(format!("euc-heightmap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sources_dir = dir.join("terrain");
        crate::write_source_dir_in_content(&dir, &sources_dir, &write.sources, &write.meta)
            .unwrap();
        let (read, _) = crate::read_source_dir(&sources_dir, g).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        for c in [cell(0, 0), cell(1, 1)] {
            let tile = read.cook(c).unwrap();
            let step = tile.height_scale_m();
            for (i, j) in [(0u16, 0u16), (17, 90), (128, 128), (64, 3)] {
                let (x, z) = (
                    c.x() as usize * 128 + usize::from(i),
                    c.y() as usize * 128 + usize::from(j),
                );
                let want = f64::from(lo)
                    + f64::from(map[z * 257 + x]) / 65535.0 * (f64::from(hi) - f64::from(lo));
                let got = tile.height(i, j).unwrap();
                assert!(
                    (got - want).abs() <= step,
                    "cell {c} ({i}, {j}): {got} against {want}, step {step}"
                );
            }
        }
    }
}
