//! PROC-21: `TerrainSourceWriter` writes whole cells and replaces only what it wrote itself.

use std::collections::BTreeMap;

use euc_terrain::{TerrainLayerId, TILE_RESOLUTION};
use euc_terrain_cook::{
    KeptBecause, KeptPart, SourceLayer, SourceMeta, SourcePart, SourceSamples, SourceSet,
    SourceTile, SourceWrite, SourceWriteRecord, TerrainSourceWriter,
};
use euc_world::{CellId, GridDesc};

const N: u16 = TILE_RESOLUTION;
const Q: i64 = 128;

fn grid() -> GridDesc {
    GridDesc::new(128.0, 3, 3, 64.0).unwrap()
}

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

/// A height at global lattice sample `(gx, gz)`.
fn height(gx: i64, gz: i64, lift: f32) -> f32 {
    ((gx * 7 + gz * 3) % 50) as f32 * 0.25 + (gx as f32) * 0.01 - (gz as f32) * 0.02 + lift
}

/// Heights over cells `x0..x1` by `z0..z1`, edges included.
fn heights(cells: (i64, i64, i64, i64), lift: f32) -> SourceSamples<f32> {
    let (x0, z0, x1, z1) = cells;
    let (x, z) = (x0 * Q, z0 * Q);
    let (w, h) = (((x1 - x0) * Q + 1) as u32, ((z1 - z0) * Q + 1) as u32);
    let mut values = Vec::new();
    for j in 0..i64::from(h) {
        for i in 0..i64::from(w) {
            values.push(height(x + i, z + j, lift));
        }
    }
    SourceSamples {
        resolution: N,
        x,
        z,
        w,
        h,
        values,
    }
}

fn weights(cells: (i64, i64, i64, i64), weight: impl Fn(i64, i64) -> u8) -> SourceSamples<u8> {
    let (x0, z0, x1, z1) = cells;
    let (x, z) = (x0 * Q, z0 * Q);
    let (w, h) = (((x1 - x0) * Q + 1) as u32, ((z1 - z0) * Q + 1) as u32);
    let mut values = Vec::new();
    for j in 0..i64::from(h) {
        for i in 0..i64::from(w) {
            values.push(weight(x + i, z + j));
        }
    }
    SourceSamples {
        resolution: N,
        x,
        z,
        w,
        h,
        values,
    }
}

/// The tile a person would make for `c` by hand from the same function.
fn by_hand(c: CellId, lift: f32) -> SourceTile {
    let (x0, z0) = (i64::from(c.x()) * Q, i64::from(c.y()) * Q);
    SourceTile::from_fn(c, N, |i, j| height(x0 + i as i64, z0 + j as i64, lift))
}

fn empty() -> (SourceSet, BTreeMap<CellId, SourceMeta>) {
    (SourceSet::new(grid(), vec![]).unwrap(), BTreeMap::new())
}

fn writer() -> TerrainSourceWriter {
    TerrainSourceWriter::new(grid(), N, "zone_a").unwrap()
}

#[test]
fn written_heights_cook_to_the_same_bytes_as_tiles_made_by_hand() {
    let (sources, meta) = empty();
    let w = writer().heights(heights((1, 2, 4, 4), 3.0)).unwrap();
    let out = w.write(&sources, &meta, None).unwrap();
    let cells: Vec<CellId> = (2..4)
        .flat_map(|y| (1..4).map(move |x| cell(x, y)))
        .collect();
    assert_eq!(out.report.written, {
        let mut c = cells.clone();
        c.sort();
        c
    });
    let hand = SourceSet::new(grid(), cells.iter().map(|c| by_hand(*c, 3.0)).collect()).unwrap();
    for c in &cells {
        assert_eq!(out.sources.tile(*c), hand.tile(*c));
        let ours = out.sources.cook(*c).unwrap();
        let theirs = hand.cook(*c).unwrap();
        assert_eq!(ours.encode(), theirs.encode(), "cell {c}");
        assert_eq!(
            out.meta[c].procgen_source.as_deref(),
            Some("zone_a"),
            "a written cell names its source"
        );
    }
    assert_eq!(out.record.cells.len(), cells.len());
}

#[test]
fn a_writer_replaces_only_what_it_wrote_and_keeps_hand_edits() {
    let (sources, meta) = empty();
    let first = TerrainSourceWriter::new(grid(), N, "zone_a")
        .unwrap()
        .heights(heights((0, 0, 3, 1), 0.0))
        .unwrap()
        .layer(
            TerrainLayerId(4),
            weights((0, 0, 3, 1), |x, _| (x % 256) as u8),
        )
        .unwrap()
        .write(&sources, &meta, None)
        .unwrap();
    // A person sculpts cell (1, 0) and repaints layer 4 in cell (2, 0), and paints a layer of
    // their own into cell (0, 0).
    let mut tiles: Vec<SourceTile> = first
        .sources
        .cells()
        .map(|c| first.sources.tile(c).unwrap().clone())
        .collect();
    tiles[1].heights[500] += 2.0;
    tiles[2].layers[0].weights[7] ^= 1;
    tiles[0].layers.push(SourceLayer {
        id: TerrainLayerId(9),
        weights: vec![200; usize::from(N) * usize::from(N)],
    });
    let edited = SourceWrite {
        sources: SourceSet::new(grid(), tiles.clone()).unwrap(),
        ..first.clone()
    };

    let second = TerrainSourceWriter::new(grid(), N, "zone_a")
        .unwrap()
        .heights(heights((0, 0, 3, 1), 5.0))
        .unwrap()
        .layer(
            TerrainLayerId(4),
            weights((0, 0, 3, 1), |x, z| ((x + z) % 256) as u8),
        )
        .unwrap()
        .write(&edited.sources, &edited.meta, Some(&first.record))
        .unwrap();
    assert_eq!(
        second.report.kept,
        vec![
            KeptPart {
                cell: cell(1, 0),
                part: SourcePart::Heights,
                because: KeptBecause::Edited
            },
            KeptPart {
                cell: cell(2, 0),
                part: SourcePart::Layer(TerrainLayerId(4)),
                because: KeptBecause::Edited
            },
        ]
    );
    assert_eq!(
        second.report.written,
        vec![cell(0, 0), cell(1, 0), cell(2, 0)]
    );
    // The sculpt and the repaint are as the person left them; the rest is the new bake.
    let t = |c| second.sources.tile(c).unwrap();
    assert_eq!(t(cell(1, 0)).heights, tiles[1].heights);
    assert_eq!(t(cell(2, 0)).layers[0].weights, tiles[2].layers[0].weights);
    assert_eq!(t(cell(0, 0)).heights, by_hand(cell(0, 0), 5.0).heights);
    assert_eq!(t(cell(2, 0)).heights, by_hand(cell(2, 0), 5.0).heights);
    assert_ne!(t(cell(1, 0)).layers[0].weights, tiles[1].layers[0].weights);
    // The person's own layer is untouched.
    assert_eq!(t(cell(0, 0)).layers[1], tiles[0].layers[1]);
    // The edited parts stay recorded as the writer's old bytes, so a third write keeps them too.
    let third = TerrainSourceWriter::new(grid(), N, "zone_a")
        .unwrap()
        .heights(heights((0, 0, 3, 1), 9.0))
        .unwrap()
        .write(&second.sources, &second.meta, Some(&second.record))
        .unwrap();
    assert_eq!(
        third.sources.tile(cell(1, 0)).unwrap().heights,
        tiles[1].heights
    );
}

#[test]
fn parts_the_record_does_not_name_are_kept_but_new_layers_are_added() {
    let hand = SourceSet::new(grid(), vec![by_hand(cell(0, 0), 1.0)]).unwrap();
    let out = writer()
        .heights(heights((0, 0, 2, 1), 0.0))
        .unwrap()
        .layer(TerrainLayerId(2), weights((0, 0, 2, 1), |_, _| 128))
        .unwrap()
        .write(&hand, &BTreeMap::new(), None)
        .unwrap();
    assert_eq!(
        out.report.kept,
        vec![KeptPart {
            cell: cell(0, 0),
            part: SourcePart::Heights,
            because: KeptBecause::NotWritten
        }]
    );
    let t = out.sources.tile(cell(0, 0)).unwrap();
    assert_eq!(t.heights, by_hand(cell(0, 0), 1.0).heights);
    assert_eq!(t.layers.len(), 1, "a layer the tile did not have is added");
    assert_eq!(
        out.meta.get(&cell(0, 0)),
        None,
        "only written heights name a source"
    );
    // A hand-made layer is not the writer's.
    let painted = SourceSet::new(grid(), vec![t.clone()]).unwrap();
    let again = writer()
        .layer(TerrainLayerId(2), weights((0, 0, 1, 1), |_, _| 3))
        .unwrap()
        .write(&painted, &BTreeMap::new(), None)
        .unwrap();
    assert_eq!(again.report.kept[0].because, KeptBecause::NotWritten);
    // A layer for a cell with no tile, and no heights to make one.
    assert_eq!(
        again.report.kept.len(),
        1,
        "cell (0, 0) only: (1, 0) is not covered"
    );
    let none = writer()
        .layer(TerrainLayerId(2), weights((3, 3, 4, 4), |_, _| 3))
        .unwrap()
        .write(&painted, &BTreeMap::new(), None)
        .unwrap();
    assert_eq!(none.report.kept[0].because, KeptBecause::NoTile);
}

#[test]
fn partly_covered_cells_and_other_resolutions_are_left_alone() {
    let (sources, meta) = empty();
    // Cell (0, 0) whole, and one column into cell (1, 0) beyond its shared edge.
    let mut s = heights((0, 0, 1, 1), 0.0);
    s.w += 1;
    s.values = (0..s.h)
        .flat_map(|j| (0..s.w).map(move |i| height(i64::from(i), i64::from(j), 0.0)))
        .collect();
    let out = writer()
        .heights(s)
        .unwrap()
        .write(&sources, &meta, None)
        .unwrap();
    assert_eq!(out.report.written, vec![cell(0, 0)]);
    assert_eq!(out.report.partly_covered, vec![cell(1, 0)]);
    assert!(out.sources.tile(cell(1, 0)).is_none());

    let hero = SourceTile::from_fn(cell(0, 0), 513, |_, _| 1.0);
    let set = SourceSet::new(grid(), vec![hero.clone()]).unwrap();
    let out = writer()
        .heights(heights((0, 0, 1, 1), 0.0))
        .unwrap()
        .write(&set, &meta, None)
        .unwrap();
    assert_eq!(out.report.kept[0].because, KeptBecause::Resolution);
    assert_eq!(out.sources.tile(cell(0, 0)), Some(&hero));
}

#[test]
fn zero_layers_take_no_slot_and_a_ninth_layer_is_refused() {
    let (sources, meta) = empty();
    let mut w = writer().heights(heights((0, 0, 2, 1), 0.0)).unwrap();
    // Layer 1 has weight only in cell (1, 0).
    w = w
        .layer(
            TerrainLayerId(1),
            weights((0, 0, 2, 1), |x, _| u8::from(x > Q) * 90),
        )
        .unwrap();
    let first = w.write(&sources, &meta, None).unwrap();
    assert!(first.sources.tile(cell(0, 0)).unwrap().layers.is_empty());
    assert_eq!(first.sources.tile(cell(1, 0)).unwrap().layers.len(), 1);
    // The next bake moves the layer out of cell (1, 0): the writer takes its own layer out.
    let second = TerrainSourceWriter::new(grid(), N, "zone_a")
        .unwrap()
        .layer(TerrainLayerId(1), weights((0, 0, 2, 1), |_, _| 0))
        .unwrap()
        .write(&first.sources, &first.meta, Some(&first.record))
        .unwrap();
    assert!(second.sources.tile(cell(1, 0)).unwrap().layers.is_empty());
    assert_eq!(second.report.written, vec![cell(1, 0)]);
    assert!(second
        .record
        .cells
        .iter()
        .all(|c| c.layers.is_empty() && c.heights.is_some()));

    // Eight weighted layers by hand: a ninth from the writer is kept out.
    let mut tile = by_hand(cell(0, 0), 0.0);
    for id in 10..18 {
        tile.layers.push(SourceLayer {
            id: TerrainLayerId(id),
            weights: vec![1; usize::from(N) * usize::from(N)],
        });
    }
    let full = SourceSet::new(grid(), vec![tile]).unwrap();
    let out = writer()
        .layer(TerrainLayerId(1), weights((0, 0, 1, 1), |_, _| 50))
        .unwrap()
        .write(&full, &meta, None)
        .unwrap();
    assert_eq!(out.report.kept[0].because, KeptBecause::TooManyLayers);
    assert_eq!(out.sources.tile(cell(0, 0)).unwrap().layers.len(), 8);
}

#[test]
fn a_write_is_the_same_bytes_twice_and_a_second_write_is_unchanged() {
    let (sources, meta) = empty();
    let make = || {
        writer()
            .heights(heights((0, 0, 3, 3), 2.0))
            .unwrap()
            .layer(
                TerrainLayerId(3),
                weights((0, 0, 3, 3), |x, z| ((x ^ z) & 255) as u8),
            )
            .unwrap()
    };
    let a = make().write(&sources, &meta, None).unwrap();
    let b = make().write(&sources, &meta, None).unwrap();
    assert_eq!(a.record, b.record);
    assert_eq!(a.record.to_ron(), b.record.to_ron());
    for c in a.sources.cells() {
        assert_eq!(a.sources.tile(c), b.sources.tile(c));
    }
    let again = make().write(&a.sources, &a.meta, Some(&a.record)).unwrap();
    assert!(again.report.written.is_empty());
    assert_eq!(again.report.unchanged.len(), 9);
    assert_eq!(again.record, a.record);
}

#[test]
fn the_record_round_trips_and_bad_records_and_samples_are_refused() {
    let (sources, meta) = empty();
    let out = writer()
        .heights(heights((0, 0, 2, 2), 0.0))
        .unwrap()
        .layer(TerrainLayerId(7), weights((0, 0, 2, 2), |_, _| 9))
        .unwrap()
        .write(&sources, &meta, None)
        .unwrap();
    let text = out.record.to_ron();
    assert_eq!(SourceWriteRecord::from_ron(&text).unwrap(), out.record);
    assert_eq!(
        SourceWriteRecord::from_ron(&SourceWriteRecord::empty("zone_a").to_ron()).unwrap(),
        SourceWriteRecord::empty("zone_a")
    );
    // Damaged records.
    let hash = out.record.cells[0].heights.clone().unwrap();
    for bad in [
        text.replace("version: 1", "version: 2"),
        text.replace("zone_a", "zone a"),
        text.replacen(&hash, &hash[..63], 1),
        text.replacen(&hash, &hash.to_uppercase(), 1),
        text.replace("(7, ", "(65535, "),
        text.replacen("cell: (0, 0)", "cell: (1, 1)", 1),
        text.replace("layers:", "colours:"),
    ] {
        assert!(SourceWriteRecord::from_ron(&bad).is_err(), "{bad}");
    }
    // Another writer's record.
    let other = TerrainSourceWriter::new(grid(), N, "zone_b").unwrap();
    assert!(other
        .write(&out.sources, &out.meta, Some(&out.record))
        .is_err());
    // Bad writers and samples.
    assert!(TerrainSourceWriter::new(grid(), 130, "zone_a").is_err());
    assert!(TerrainSourceWriter::new(grid(), N, "").is_err());
    assert!(TerrainSourceWriter::new(grid(), N, "a\"b").is_err());
    let mut s = heights((0, 0, 1, 1), 0.0);
    s.values.pop();
    assert!(writer().heights(s).is_err());
    let mut s = heights((0, 0, 1, 1), 0.0);
    s.values[3] = f32::NAN;
    assert!(writer().heights(s).is_err());
    let mut s = heights((0, 0, 1, 1), 0.0);
    s.resolution = 513;
    assert!(writer().heights(s).is_err());
    assert!(writer()
        .heights(heights((0, 0, 1, 1), 0.0))
        .unwrap()
        .heights(heights((0, 0, 1, 1), 0.0))
        .is_err());
    assert!(writer()
        .layer(TerrainLayerId::NONE, weights((0, 0, 1, 1), |_, _| 1))
        .is_err());
    assert!(writer()
        .layer(TerrainLayerId(1), weights((0, 0, 1, 1), |_, _| 1))
        .unwrap()
        .layer(TerrainLayerId(1), weights((0, 0, 1, 1), |_, _| 1))
        .is_err());
    // Sources of another grid.
    let wide = GridDesc::new(128.0, 3, 4, 64.0).unwrap();
    let w = writer();
    assert!(w
        .write(&SourceSet::new(wide, vec![]).unwrap(), &meta, None)
        .is_err());
    assert_eq!(
        writer()
            .heights(heights((0, 0, 2, 1), 0.0))
            .unwrap()
            .covered_cells(),
        vec![cell(0, 0), cell(1, 0)]
    );
}
