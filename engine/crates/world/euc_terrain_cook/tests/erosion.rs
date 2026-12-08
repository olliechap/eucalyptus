//! TERR-25: thermal and hydraulic erosion of the sources, as a brush op and a region edit.

use euc_terrain_cook::forest::forest_document;
use euc_terrain_cook::{
    decode_edits, encode_edits, BrushOp, BrushStroke, ErodeRegion, Erosion, SourceSet, SourceTile,
    StrokeSample, TerrainCookError, TerrainDocument, TerrainEdit, EDIT_LOG_VERSION,
};
use euc_world::{CellId, GridDesc};

const THERMAL: Erosion = Erosion::Thermal {
    iterations: 64,
    talus_slope: 0.8,
};
const HYDRAULIC: Erosion = Erosion::Hydraulic {
    iterations: 48,
    rain_m_per_s: 0.05,
};

/// A world of `side × side` tiles whose heights are `height(x, z)` in world metres, with a
/// hero tile at `hero` if given.
fn world(side: u32, hero: Option<(u32, u32)>, height: impl Fn(f64, f64) -> f64) -> TerrainDocument {
    let forest = forest_document(2);
    let grid = *forest.grid();
    let mut tiles = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let cell = CellId::new(0, x, y, 0).unwrap();
            let resolution = if hero == Some((x, y)) { 513 } else { 129 };
            let min = cell.bounds(&grid).min.0;
            let step = grid.leaf_size_m / f64::from(resolution - 1);
            tiles.push(SourceTile::from_fn(cell, resolution, |i, j| {
                height(min.x + i as f64 * step, min.z + j as f64 * step) as f32
            }));
        }
    }
    TerrainDocument::new(
        SourceSet::new(grid, tiles).unwrap(),
        forest.layers().to_vec(),
        Vec::new(),
        None,
    )
    .unwrap()
}

/// World `x, z` of the corner where cells `(1, 1)` meet `(0, 0)`.
fn corner(doc: &TerrainDocument) -> (f64, f64) {
    let b = CellId::new(0, 1, 1, 0).unwrap().bounds(doc.grid()).min.0;
    (b.x, b.z)
}

/// A sharp cone of height 30 m at `(cx, cz)`.
fn cone(cx: f64, cz: f64) -> impl Fn(f64, f64) -> f64 {
    move |x, z| {
        let d = ((x - cx) * (x - cx) + (z - cz) * (z - cz)).sqrt();
        (30.0 - d * 3.0).max(0.0)
    }
}

fn region(min: [f64; 2], max: [f64; 2], erosion: Erosion, strength: f32) -> TerrainEdit {
    TerrainEdit::Erode(ErodeRegion {
        min,
        max,
        erosion,
        strength,
    })
}

fn erode_stroke(samples: &[(f64, f64)], radius_m: f32, strength: f32) -> TerrainEdit {
    TerrainEdit::Stroke(BrushStroke {
        op: BrushOp::Erode(THERMAL),
        samples: samples
            .iter()
            .map(|&(x, z)| StrokeSample {
                x,
                z,
                pressure: 1.0,
            })
            .collect(),
        radius_m,
        falloff: 0.5,
        strength,
    })
}

fn tile(doc: &TerrainDocument, x: u32, y: u32) -> &SourceTile {
    doc.sources()
        .tile(CellId::new(0, x, y, 0).unwrap())
        .unwrap()
}

fn bits(doc: &TerrainDocument) -> Vec<Vec<u32>> {
    doc.sources()
        .cells()
        .map(|c| {
            doc.sources()
                .tile(c)
                .unwrap()
                .heights
                .iter()
                .map(|h| h.to_bits())
                .collect()
        })
        .collect()
}

/// Every sample two standard tiles share is equal in both.
fn assert_seams_agree(doc: &TerrainDocument, side: u32) {
    for y in 0..side {
        for x in 0..side {
            let a = tile(doc, x, y);
            let n = usize::from(a.resolution);
            if x + 1 < side {
                let b = tile(doc, x + 1, y);
                assert_eq!(a.resolution, b.resolution);
                for j in 0..n {
                    assert_eq!(a.heights[j * n + n - 1], b.heights[j * n], "x seam {x},{y}");
                }
            }
            if y + 1 < side {
                let b = tile(doc, x, y + 1);
                for i in 0..n {
                    assert_eq!(a.heights[(n - 1) * n + i], b.heights[i], "z seam {x},{y}");
                }
            }
        }
    }
}

/// The sum of every distinct sample of a world of standard tiles.
fn volume(doc: &TerrainDocument, side: u32) -> f64 {
    let mut sum = 0.0;
    for y in 0..side {
        for x in 0..side {
            let t = tile(doc, x, y);
            let n = usize::from(t.resolution);
            for j in 0..n {
                for i in 0..n {
                    // The shared column and row belong to the next tile, where there is one.
                    if (i == n - 1 && x + 1 < side) || (j == n - 1 && y + 1 < side) {
                        continue;
                    }
                    sum += f64::from(t.heights[j * n + i]);
                }
            }
        }
    }
    sum
}

fn steepest(doc: &TerrainDocument, side: u32) -> f64 {
    let mut max: f64 = 0.0;
    for y in 0..side {
        for x in 0..side {
            let t = tile(doc, x, y);
            let n = usize::from(t.resolution);
            for j in 0..n {
                for i in 1..n {
                    let d = f64::from(t.heights[j * n + i]) - f64::from(t.heights[j * n + i - 1]);
                    max = max.max(d.abs());
                }
            }
        }
    }
    max
}

#[test]
fn thermal_region_across_tile_edges_relaxes_keeps_material_and_agrees_at_seams() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);
    let mut doc = world(3, None, cone(cx, cz));
    let before_volume = volume(&doc, 3);
    let before_steep = steepest(&doc, 3);
    let receipt = doc
        .apply(region(
            [cx - 60.0, cz - 60.0],
            [cx + 60.0, cz + 60.0],
            THERMAL,
            1.0,
        ))
        .unwrap();
    assert_eq!(receipt.kind, "erode");
    assert_eq!(
        receipt.changed_cells.len(),
        4,
        "{:?}",
        receipt.changed_cells
    );
    assert_seams_agree(&doc, 3);
    let after_volume = volume(&doc, 3);
    assert!(
        (after_volume - before_volume).abs() < before_volume * 1e-5,
        "{before_volume} {after_volume}"
    );
    assert!(steepest(&doc, 3) < before_steep, "the cone did not relax");
    for cell in &receipt.changed_cells {
        assert!(doc.stale_tiles().contains(cell));
    }
}

#[test]
fn nothing_outside_the_rectangle_changes() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);
    let mut doc = world(3, None, cone(cx, cz));
    let before = doc.sources().clone();
    let (min, max) = ([cx - 20.0, cz - 30.0], [cx + 25.0, cz + 15.0]);
    doc.apply(region(min, max, THERMAL, 1.0)).unwrap();
    let grid = *doc.grid();
    for cell in doc.sources().cells() {
        let (a, b) = (
            before.tile(cell).unwrap(),
            doc.sources().tile(cell).unwrap(),
        );
        let o = cell.bounds(&grid).min.0;
        let n = usize::from(a.resolution);
        let step = grid.leaf_size_m / (n - 1) as f64;
        for j in 0..n {
            for i in 0..n {
                let (x, z) = (o.x + i as f64 * step, o.z + j as f64 * step);
                let inside = x >= min[0] && x <= max[0] && z >= min[1] && z <= max[1];
                if !inside {
                    assert_eq!(
                        a.heights[j * n + i].to_bits(),
                        b.heights[j * n + i].to_bits()
                    );
                }
            }
        }
    }
}

#[test]
fn erosion_across_a_hero_tile_edge_runs_at_the_hero_spacing_and_keeps_shared_samples_equal() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);
    let mut doc = world(2, Some((1, 1)), cone(cx, cz));
    doc.apply(region(
        [cx - 40.0, cz - 40.0],
        [cx + 40.0, cz + 40.0],
        THERMAL,
        1.0,
    ))
    .unwrap();
    let hero = tile(&doc, 1, 1);
    let n = 513;
    let before = world(2, Some((1, 1)), cone(cx, cz));
    let hero_before = tile(&before, 1, 1);
    // A sample between the standard lattice's points moved.
    let moved = (0..n * n).any(|k| {
        let (i, j) = (k % n, k / n);
        (i % 4 != 0 || j % 4 != 0) && hero.heights[k] != hero_before.heights[k]
    });
    assert!(moved, "the hero tile's own samples did not erode");
    // The hero tile's left edge against cell (0, 1)'s right edge, every fourth sample.
    let left = tile(&doc, 0, 1);
    for j in 0..129 {
        assert_eq!(left.heights[j * 129 + 128], hero.heights[j * 4 * n]);
    }
    // Its bottom edge against cell (1, 0)'s top edge.
    let below = tile(&doc, 1, 0);
    for i in 0..129 {
        assert_eq!(below.heights[128 * 129 + i], hero.heights[i * 4]);
    }
}

#[test]
fn hydraulic_region_carves_and_keeps_material() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);
    let mut doc = world(2, None, cone(cx, cz));
    let before = volume(&doc, 2);
    doc.apply(region(
        [cx - 50.0, cz - 50.0],
        [cx + 50.0, cz + 50.0],
        HYDRAULIC,
        1.0,
    ))
    .unwrap();
    assert_seams_agree(&doc, 2);
    let after = volume(&doc, 2);
    assert!((after - before).abs() < before * 1e-4, "{before} {after}");
    // The flanks lose soil (the apex, where no water gathers, keeps it).
    let start = world(2, None, cone(cx, cz));
    let (a, b) = (tile(&start, 1, 1), tile(&doc, 1, 1));
    let lost = (0..129 * 129)
        .filter(|k| a.heights[*k] > 10.0 && a.heights[*k] < 25.0)
        .map(|k| f64::from(a.heights[k] - b.heights[k]))
        .fold(0.0f64, f64::max);
    assert!(lost > 1e-3, "the flanks lost at most {lost} m");
}

#[test]
fn a_stroke_erodes_under_the_brush_undoes_redoes_and_replays_bit_for_bit() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);
    let fresh = || world(3, None, cone(cx, cz));
    let mut doc = fresh();
    let start = bits(&doc);
    let edit = erode_stroke(&[(cx - 4.0, cz), (cx + 4.0, cz + 2.0)], 16.0, 1.0);
    let receipt = doc.apply(edit.clone()).unwrap();
    assert!(!receipt.changed_cells.is_empty());
    let eroded = bits(&doc);
    assert_ne!(eroded, start);
    assert_seams_agree(&doc, 3);

    // The same edit on another document gives the same bits.
    let mut again = fresh();
    again.apply(edit).unwrap();
    assert_eq!(bits(&again), eroded);

    doc.undo().unwrap();
    assert_eq!(bits(&doc), start);
    doc.redo().unwrap();
    assert_eq!(bits(&doc), eroded);

    // A replayed log builds the same sources.
    doc.apply(region(
        [cx - 30.0, cz - 30.0],
        [cx + 10.0, cz + 10.0],
        HYDRAULIC,
        0.5,
    ))
    .unwrap();
    let log = encode_edits(doc.history().map(|(_, e)| e));
    let mut replay = fresh();
    for edit in decode_edits(&log).unwrap() {
        replay.apply(edit).unwrap();
    }
    assert_eq!(bits(&replay), bits(&doc));
}

#[test]
fn zero_strength_flat_ground_and_ground_within_the_talus_change_nothing() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);
    let mut doc = world(2, None, cone(cx, cz));
    let r = doc.apply(erode_stroke(&[(cx, cz)], 20.0, 0.0)).unwrap();
    assert!(r.changed_cells.is_empty());
    let mut flat = world(2, None, |_, _| 12.5);
    let r = flat
        .apply(region(
            [cx - 50.0, cz - 50.0],
            [cx + 50.0, cz + 50.0],
            THERMAL,
            1.0,
        ))
        .unwrap();
    assert!(r.changed_cells.is_empty());
    let mut gentle = world(2, None, |x, z| 0.1 * x + 0.05 * z);
    let r = gentle
        .apply(region(
            [cx - 50.0, cz - 50.0],
            [cx + 50.0, cz + 50.0],
            THERMAL,
            1.0,
        ))
        .unwrap();
    assert!(r.changed_cells.is_empty());
}

#[test]
fn bad_erosions_are_refused_with_nothing_changed() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);
    let mut doc = world(2, None, cone(cx, cz));
    let start = bits(&doc);
    let rect = ([cx - 10.0, cz - 10.0], [cx + 10.0, cz + 10.0]);
    let bad = [
        region(rect.0, rect.1, THERMAL, 1.5),
        region(rect.0, rect.1, THERMAL, f32::NAN),
        region(rect.1, rect.0, THERMAL, 1.0),
        region([f64::NAN, 0.0], rect.1, THERMAL, 1.0),
        region(
            rect.0,
            rect.1,
            Erosion::Thermal {
                iterations: 0,
                talus_slope: 1.0,
            },
            1.0,
        ),
        region(
            rect.0,
            rect.1,
            Erosion::Thermal {
                iterations: 8,
                talus_slope: f32::NAN,
            },
            1.0,
        ),
        region(
            rect.0,
            rect.1,
            Erosion::Hydraulic {
                iterations: 8,
                rain_m_per_s: 2.0,
            },
            1.0,
        ),
    ];
    for edit in bad {
        let err = doc.apply(edit.clone()).unwrap_err();
        assert!(
            matches!(err, TerrainCookError::BadEdit(_)),
            "{edit:?}: {err:?}"
        );
    }
    assert_eq!(bits(&doc), start);
    assert_eq!(doc.history().len(), 0);
}

#[test]
fn an_erosion_over_more_than_a_million_samples_is_refused() {
    let mut doc = world(9, None, |_, _| 0.0);
    let grid: GridDesc = *doc.grid();
    let a = CellId::new(0, 0, 0, 0).unwrap().bounds(&grid).min.0;
    let b = CellId::new(0, 8, 8, 0).unwrap().bounds(&grid).max.0;
    let err = doc
        .apply(region([a.x, a.z], [b.x, b.z], THERMAL, 1.0))
        .unwrap_err();
    assert_eq!(
        err,
        TerrainCookError::BadEdit("the erosion covers more than 1,050,625 samples")
    );
    // Eight by eight tiles fit.
    let c = CellId::new(0, 7, 7, 0).unwrap().bounds(&grid).max.0;
    doc.apply(region([a.x, a.z], [c.x, c.z], THERMAL, 1.0))
        .unwrap();
}

#[test]
fn the_log_is_version_1_without_erosion_and_2_with_it() {
    let plain = TerrainEdit::Stroke(BrushStroke {
        op: BrushOp::Smooth,
        samples: vec![StrokeSample {
            x: 1.0,
            z: 2.0,
            pressure: 1.0,
        }],
        radius_m: 4.0,
        falloff: 0.5,
        strength: 0.5,
    });
    let log = encode_edits([&plain]);
    assert_eq!(&log[4..6], &1u16.to_le_bytes());
    assert_eq!(decode_edits(&log).unwrap(), vec![plain.clone()]);

    let erode = region([1.0, 2.0], [3.0, 4.0], HYDRAULIC, 0.25);
    let brush = erode_stroke(&[(5.0, 6.0)], 8.0, 0.75);
    let edits = vec![plain, erode, brush];
    let log = encode_edits(&edits);
    assert_eq!(&log[4..6], &EDIT_LOG_VERSION.to_le_bytes());
    assert_eq!(EDIT_LOG_VERSION, 2);
    assert_eq!(decode_edits(&log).unwrap(), edits);

    // Erosion in a log that says version 1 is refused, as is a version from the future.
    let mut old = log.clone();
    old[4..6].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(
        decode_edits(&old).unwrap_err(),
        TerrainCookError::EditLogDecode("erosion in a version-1 log")
    );
    let mut future = log.clone();
    future[4..6].copy_from_slice(&3u16.to_le_bytes());
    assert!(decode_edits(&future).is_err());
    // A bad erosion kind.
    let lone = encode_edits([&region([0.0; 2], [1.0; 2], THERMAL, 1.0)]);
    let mut bad = lone.clone();
    bad[4 + 2 + 4 + 1 + 32] = 9;
    assert_eq!(
        decode_edits(&bad).unwrap_err(),
        TerrainCookError::EditLogDecode("unknown erosion kind")
    );
}

/// A BLAKE3 of every changed tile's height bits, the tiles in cell order and each tile's
/// samples in its own order.
fn changed_hash(doc: &TerrainDocument, changed: &[CellId]) -> String {
    let mut cells = changed.to_vec();
    cells.sort();
    let mut hasher = blake3::Hasher::new();
    for cell in cells {
        for h in &doc.sources().tile(cell).unwrap().heights {
            hasher.update(&h.to_bits().to_le_bytes());
        }
    }
    hasher.finalize().to_hex().to_string()
}

/// TERR-36: an erosion gives the same bits on every machine (TERR-25's Goal), so the bits of
/// one thermal region, one hydraulic region and one eroding stroke on this file's fixed worlds
/// are pinned here. A run on another machine (VER-23: ARM, Windows) that disagrees has found a
/// platform difference in the erosion, not a reason to re-pin.
#[test]
fn erosion_bits_are_pinned() {
    let probe = world(1, None, |_, _| 0.0);
    let (cx, cz) = corner(&probe);

    // One thermal region across a tile edge.
    let mut thermal = world(3, None, cone(cx, cz));
    let receipt = thermal
        .apply(region(
            [cx - 60.0, cz - 60.0],
            [cx + 60.0, cz + 60.0],
            THERMAL,
            1.0,
        ))
        .unwrap();
    assert_eq!(receipt.changed_cells.len(), 4);
    let thermal = changed_hash(&thermal, &receipt.changed_cells);

    // One hydraulic region over the cone.
    let mut hydraulic = world(2, None, cone(cx, cz));
    let receipt = hydraulic
        .apply(region(
            [cx - 50.0, cz - 50.0],
            [cx + 50.0, cz + 50.0],
            HYDRAULIC,
            1.0,
        ))
        .unwrap();
    assert!(!receipt.changed_cells.is_empty());
    let hydraulic = changed_hash(&hydraulic, &receipt.changed_cells);

    // One eroding stroke across a hero tile's edge.
    let mut stroke = world(2, Some((1, 1)), cone(cx, cz));
    let receipt = stroke
        .apply(erode_stroke(
            &[(cx - 6.0, cz + 3.0), (cx + 6.0, cz + 5.0)],
            16.0,
            1.0,
        ))
        .unwrap();
    assert!(receipt
        .changed_cells
        .contains(&CellId::new(0, 1, 1, 0).unwrap()));
    assert!(receipt
        .changed_cells
        .contains(&CellId::new(0, 0, 1, 0).unwrap()));
    let stroke = changed_hash(&stroke, &receipt.changed_cells);

    assert_eq!(
        (thermal.as_str(), hydraulic.as_str(), stroke.as_str()),
        (
            "a3111832d5d3b328d6d54de03d1a28e8391b2e4dedebce003c75e9ac67f42244",
            "b6573b54eeb918288aa652aebc7380f4ef7a521f775dac17b5262c95f5e9032f",
            "60202e9732a187fac16c14732b94d1237a0a24e51372deebeb8762511719b12e",
        ),
        "the erosion's output bits moved. Re-pin only with a person's approval: an erosion must \
         give the same bits on every machine, so a replayed or collaborator's log builds the \
         same world (TERR-25, TERR-36)"
    );
}
