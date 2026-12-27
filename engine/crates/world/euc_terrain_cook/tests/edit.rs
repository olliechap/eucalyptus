//! TERR-12: the editor data model. Strokes, splines and foliage edits on a document, undo and
//! redo, the edit log, cooking the stale region again, and the debug views.

use euc_diagnostics::DebugDraw;
use euc_math::{DVec3, Quat, WorldPos};
use euc_terrain::{
    draw_tiles, DebugGrid, FoliageInstances, FoliagePlacement, SplineRoad, Terrain,
    TerrainDataView, TerrainLayerId,
};
use euc_terrain_cook::forest::{forest_document, FOREST_MEADOW, FOREST_ROAD, FOREST_ROCK};
use euc_terrain_cook::{
    decode_edits, draw_splines, encode_edits, BrushOp, BrushStroke, ScatterExclusion, StrokeSample,
    TerrainCookError, TerrainDocument, TerrainEdit, TerrainPlaced,
};

/// A small deterministic generator for the property tests (splitmix64).
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// A number from `lo` to `hi`.
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn bare(cells_per_side: u32) -> TerrainDocument {
    let forest = forest_document(cells_per_side);
    TerrainDocument::new(
        forest.sources().clone(),
        forest.layers().to_vec(),
        forest.splines().cloned().collect(),
        None,
    )
    .unwrap()
}

fn stroke(op: BrushOp, samples: &[(f64, f64)], radius_m: f32, strength: f32) -> TerrainEdit {
    TerrainEdit::Stroke(BrushStroke {
        op,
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

fn random_stroke(rng: &mut Mix, side_m: f64) -> TerrainEdit {
    let layers = [TerrainLayerId(0), FOREST_ROCK, FOREST_MEADOW, FOREST_ROAD];
    let op = match rng.next() % 7 {
        0 => BrushOp::Raise,
        1 => BrushOp::Lower,
        2 => BrushOp::Smooth,
        3 => BrushOp::Flatten {
            height_m: rng.range(20.0, 120.0) as f32,
        },
        4 => BrushOp::Paint {
            layer: layers[(rng.next() % 4) as usize],
        },
        5 => BrushOp::Hole { cut: true },
        _ => BrushOp::Hole { cut: false },
    };
    let n = 1 + (rng.next() % 4) as usize;
    let samples = (0..n)
        .map(|_| StrokeSample {
            x: rng.range(-20.0, side_m + 20.0),
            z: rng.range(-20.0, side_m + 20.0),
            pressure: rng.range(0.0, 1.0) as f32,
        })
        .collect();
    let strength = match op {
        BrushOp::Raise | BrushOp::Lower => rng.range(0.0, 10.0),
        _ => rng.range(0.0, 1.0),
    } as f32;
    TerrainEdit::Stroke(BrushStroke {
        op,
        samples,
        radius_m: rng.range(0.5, 40.0) as f32,
        falloff: rng.range(0.0, 1.0) as f32,
        strength,
    })
}

fn same_sources(a: &TerrainDocument, b: &TerrainDocument) -> bool {
    a.sources().cells().eq(b.sources().cells())
        && a.sources()
            .cells()
            .all(|cell| a.sources().tile(cell) == b.sources().tile(cell))
}

#[test]
fn random_strokes_then_undo_give_the_sources_back_bit_for_bit() {
    let original = bare(2);
    let mut doc = original.clone();
    let mut rng = Mix(12);
    let mut applied = 0;
    for _ in 0..300 {
        match doc.apply(random_stroke(&mut rng, 256.0)) {
            Ok(_) => applied += 1,
            // A paint that would make a ninth layer: refused, nothing changed.
            Err(TerrainCookError::TooManyLayers { .. }) => {}
            Err(err) => panic!("{err}"),
        }
        // Undo now and then, so undo meets every kind of state.
        if rng.next().is_multiple_of(5) && doc.undo().is_some() {
            applied -= 1;
        }
    }
    assert!(applied > 150, "{applied}");
    assert!(!same_sources(&doc, &original));
    while doc.undo().is_some() {}
    assert!(same_sources(&doc, &original));
}

#[test]
fn redo_gives_the_same_sources_as_the_first_apply() {
    let mut doc = bare(2);
    let mut rng = Mix(5);
    for _ in 0..20 {
        let _ = doc.apply(random_stroke(&mut rng, 256.0));
    }
    let after = doc.clone();
    let count = doc.history().len();
    for _ in 0..count {
        doc.undo().unwrap();
    }
    assert_eq!(doc.redo_list().len(), count);
    for _ in 0..count {
        doc.redo().unwrap().unwrap();
    }
    assert!(same_sources(&doc, &after));
    // The edits keep their numbers through undo and redo.
    let ids: Vec<u64> = doc.history().map(|(id, _)| id.0).collect();
    let before: Vec<u64> = after.history().map(|(id, _)| id.0).collect();
    assert_eq!(ids, before);
    // A new edit clears the redo list.
    doc.undo().unwrap();
    doc.apply(stroke(BrushOp::Raise, &[(10.0, 10.0)], 4.0, 1.0))
        .unwrap();
    assert_eq!(doc.redo_list().len(), 0);
    assert_eq!(doc.redo().unwrap(), None);
}

#[test]
fn a_raise_lifts_the_ground_under_the_brush_and_only_there() {
    let mut doc = bare(2);
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    let at = |x: f64, z: f64| WorldPos(DVec3::new(x, 0.0, z));
    let (centre, far) = (at(64.0, 64.0), at(200.0, 200.0));
    let (h0, f0) = (
        terrain.sample(centre).height_m,
        terrain.sample(far).height_m,
    );
    let receipt = doc
        .apply(stroke(BrushOp::Raise, &[(64.0, 64.0)], 10.0, 5.0))
        .unwrap();
    assert_eq!(receipt.kind, "stroke");
    assert_eq!(receipt.changed_cells.len(), 1);
    assert!(receipt.stale_tiles >= 1);
    let report = doc.recook(&mut terrain, &mut foliage).unwrap();
    assert!(report.tiles.contains(&receipt.changed_cells[0]));
    assert!(doc.stale_tiles().is_empty());
    let h1 = terrain.sample(centre).height_m;
    assert!((h1 - h0 - 5.0).abs() < 0.01, "{h0} -> {h1}");
    assert_eq!(terrain.sample(far).height_m, f0);
}

#[test]
fn the_stale_region_cooks_to_the_same_tiles_as_a_full_cook() {
    let mut doc = bare(3);
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    let mut rng = Mix(99);
    for round in 0..4 {
        for _ in 0..5 {
            let _ = doc.apply(random_stroke(&mut rng, 384.0));
        }
        if round == 2 {
            // Move the road too.
            let mut road: SplineRoad = doc.splines().next().unwrap().clone();
            for p in &mut road.points {
                p.pos.0.z += 30.0;
            }
            doc.apply(TerrainEdit::PlaceSpline(road)).unwrap();
        }
        doc.recook(&mut terrain, &mut foliage).unwrap();
        for tile in doc.cook_all_tiles().unwrap() {
            assert_eq!(
                terrain.tile(tile.cell()),
                Some(&tile),
                "round {round}, cell {}",
                tile.cell()
            );
        }
    }
}

#[test]
fn removing_the_road_gives_back_the_ground_as_authored() {
    let mut doc = bare(2);
    let no_road = TerrainDocument::new(
        doc.sources().clone(),
        doc.layers().to_vec(),
        Vec::new(),
        None,
    )
    .unwrap();
    let with_road = doc.cook_all_tiles().unwrap();
    let receipt = doc.apply(TerrainEdit::RemoveSpline { id: 1 }).unwrap();
    assert!(receipt.stale_tiles > 0);
    assert_eq!(
        doc.cook_all_tiles().unwrap(),
        no_road.cook_all_tiles().unwrap()
    );
    assert_ne!(doc.cook_all_tiles().unwrap(), with_road);
    doc.undo().unwrap();
    assert_eq!(doc.cook_all_tiles().unwrap(), with_road);
    // A spline that is not there, or with a layer not in the table, is refused.
    assert!(matches!(
        doc.apply(TerrainEdit::RemoveSpline { id: 42 }),
        Err(TerrainCookError::BadEdit(_))
    ));
    let mut bad = doc.splines().next().unwrap().clone();
    bad.id = 9;
    bad.surface_layer = TerrainLayerId(12);
    assert!(matches!(
        doc.apply(TerrainEdit::PlaceSpline(bad)),
        Err(TerrainCookError::BadEdit(_))
    ));
    assert_eq!(doc.splines().len(), 1);
}

#[test]
fn a_ninth_layer_is_refused_and_nothing_changes() {
    let forest = forest_document(1);
    let mut layers = forest.layers().to_vec();
    for id in 4..12 {
        layers.push(euc_terrain::TerrainLayer::new(
            TerrainLayerId(id),
            "extra",
            [0.5, 0.5, 0.5],
        ));
    }
    let mut doc = TerrainDocument::new(forest.sources().clone(), layers, Vec::new(), None).unwrap();
    let cell = doc.sources().cells().next().unwrap();
    let min = cell.bounds(doc.grid()).min.0;
    // Paint new layers one by one in different places until the tile would hold nine.
    let mut painted = 0;
    let mut refused = None;
    for (k, id) in (4..12).enumerate() {
        if refused.is_some() {
            break;
        }
        let x = min.x + 6.0 + 15.0 * k as f64;
        let edit = stroke(
            BrushOp::Paint {
                layer: TerrainLayerId(id),
            },
            &[(x, min.z + 10.0)],
            4.0,
            0.5,
        );
        let before = doc.clone();
        match doc.apply(edit) {
            Ok(_) => painted += 1,
            Err(err) => {
                assert!(same_sources(&doc, &before));
                assert_eq!(doc.history().len(), before.history().len());
                refused = Some(err);
            }
        }
    }
    let used = doc
        .sources()
        .tile(cell)
        .unwrap()
        .layers
        .iter()
        .filter(|l| l.weights.iter().any(|w| *w != 0))
        .count();
    assert_eq!(used, 8, "painted {painted}");
    assert!(matches!(
        refused,
        Some(TerrainCookError::TooManyLayers { count: 9, .. })
    ));
}

#[test]
fn bad_strokes_are_refused_with_nothing_changed() {
    let mut doc = bare(1);
    let before = doc.clone();
    let mut edit = |f: &dyn Fn(&mut BrushStroke)| {
        let TerrainEdit::Stroke(mut s) = stroke(BrushOp::Raise, &[(10.0, 10.0)], 4.0, 1.0) else {
            unreachable!()
        };
        f(&mut s);
        doc.apply(TerrainEdit::Stroke(s))
    };
    for bad in [
        edit(&|s| s.samples.clear()),
        edit(&|s| s.radius_m = 0.0),
        edit(&|s| s.radius_m = 1e6),
        edit(&|s| s.falloff = 2.0),
        edit(&|s| s.strength = 100.0),
        edit(&|s| s.samples[0].x = f64::NAN),
        edit(&|s| s.samples[0].pressure = 1.5),
        edit(&|s| s.op = BrushOp::Smooth),
        edit(&|s| {
            s.op = BrushOp::Flatten {
                height_m: f32::INFINITY,
            }
        }),
        edit(&|s| {
            s.op = BrushOp::Paint {
                layer: TerrainLayerId(77),
            }
        }),
    ]
    .into_iter()
    .enumerate()
    {
        // Smoothing at strength 1 is allowed; only it may pass.
        if bad.0 == 7 {
            assert!(bad.1.is_ok());
            continue;
        }
        assert!(
            matches!(bad.1, Err(TerrainCookError::BadEdit(_))),
            "{}",
            bad.0
        );
    }
    doc.undo().unwrap();
    assert!(same_sources(&doc, &before));
}

#[test]
fn holes_are_cut_and_filled() {
    let mut doc = bare(1);
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    let cell = doc.sources().cells().next().unwrap();
    let min = cell.bounds(doc.grid()).min.0;
    let (x, z) = (min.x + 40.0, min.z + 40.0);
    doc.apply(stroke(BrushOp::Hole { cut: true }, &[(x, z)], 3.0, 1.0))
        .unwrap();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    assert!(terrain.sample(WorldPos(DVec3::new(x, 0.0, z))).hole);
    let grid = DebugGrid::over([x - 8.0, z - 8.0], [x + 8.0, z + 8.0], 1.0).unwrap();
    let mut values = Vec::new();
    terrain.debug_grid(TerrainDataView::Holes, &grid, None, &mut values);
    let holes = values.iter().filter(|v| **v == 1.0).count();
    // A 3 m brush cuts about π·3² ≈ 28 quads of 1 m².
    assert!((20..=40).contains(&holes), "{holes}");
    let mut draw = DebugDraw::new();
    let origin = WorldPos(DVec3::new(min.x, 0.0, min.z));
    let lines = draw_tiles(
        &terrain,
        [x - 8.0, z - 8.0],
        [x + 8.0, z + 8.0],
        true,
        origin,
        &mut draw,
    );
    // The outline is 4 × 16 lines; each hole is two more.
    assert_eq!(lines, 64 + 2 * terrain_holes(&terrain, cell));
    doc.apply(stroke(BrushOp::Hole { cut: false }, &[(x, z)], 6.0, 1.0))
        .unwrap();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    assert!(!terrain.sample(WorldPos(DVec3::new(x, 0.0, z))).hole);
}

fn terrain_holes(terrain: &Terrain, cell: euc_world::CellId) -> usize {
    let tile = terrain.tile(cell).unwrap();
    let q = tile.quads_per_side();
    (0..q)
        .flat_map(|qz| (0..q).map(move |qx| (qx, qz)))
        .filter(|&(qx, qz)| tile.is_hole(qx, qz))
        .count()
}

#[test]
fn the_edit_log_round_trips_and_replays_to_the_same_document() {
    let original = forest_document(1);
    let mut doc = original.clone();
    let mut rng = Mix(3);
    for _ in 0..10 {
        let _ = doc.apply(random_stroke(&mut rng, 128.0));
    }
    let mut road = doc.splines().next().unwrap().clone();
    road.id = 2;
    road.shoulder_layer = Some(FOREST_MEADOW);
    road.lanes.push(euc_terrain::LaneDesc {
        offset_m: 1.5,
        width_m: 3.0,
        direction: euc_terrain::LaneDirection::Backward,
        speed_limit_mps: 13.0,
        kind: euc_terrain::LaneKind::Bike,
    });
    doc.apply(TerrainEdit::PlaceSpline(road)).unwrap();
    doc.apply(TerrainEdit::RemoveSpline { id: 1 }).unwrap();
    doc.apply(TerrainEdit::PlaceFoliage(vec![FoliagePlacement {
        type_index: 1,
        position: WorldPos(DVec3::new(30.0, 70.0, 40.0)),
        rotation: Quat::IDENTITY,
        scale: 1.5,
    }]))
    .unwrap();
    doc.apply(TerrainEdit::EraseFoliage(ScatterExclusion {
        min: [0.0, 0.0],
        max: [10.0, 10.0],
    }))
    .unwrap();
    let edits: Vec<TerrainEdit> = doc.history().map(|(_, e)| e.clone()).collect();
    let bytes = encode_edits(&edits);
    assert_eq!(&bytes[..4], b"MTED");
    assert_eq!(decode_edits(&bytes).unwrap(), edits);
    // Replayed on the original, the log gives the same document.
    let mut replay = original.clone();
    for edit in decode_edits(&bytes).unwrap() {
        replay.apply(edit).unwrap();
    }
    assert!(same_sources(&replay, &doc));
    assert!(replay.splines().eq(doc.splines()));
    assert_eq!(replay.foliage(), doc.foliage());
    // Damaged logs are refused, never a panic.
    for cut in 0..bytes.len() {
        assert!(decode_edits(&bytes[..cut]).is_err(), "cut at {cut}");
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(decode_edits(&extra).is_err());
    let mut rng = Mix(8);
    for _ in 0..2000 {
        let mut damaged = bytes.clone();
        let at = (rng.next() % damaged.len() as u64) as usize;
        damaged[at] ^= 1 << (rng.next() % 8);
        let _ = decode_edits(&damaged);
    }
    // A count far larger than the bytes left does not allocate.
    let mut huge = b"MTED".to_vec();
    huge.extend_from_slice(&1u16.to_le_bytes());
    huge.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_edits(&huge).is_err());
}

#[test]
fn foliage_edits_cook_the_same_as_a_whole_world_cook_and_undo() {
    let mut doc = forest_document(2);
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    let total = foliage.len();
    assert!(total > 1000, "{total}");
    let tree = FoliagePlacement {
        type_index: 1,
        position: WorldPos(DVec3::new(100.0, 70.0, 100.0)),
        rotation: Quat::IDENTITY,
        scale: 2.0,
    };
    let receipt = doc.apply(TerrainEdit::PlaceFoliage(vec![tree])).unwrap();
    assert!(receipt.stale_foliage > 0);
    assert_eq!(receipt.stale_tiles, 0);
    doc.recook(&mut terrain, &mut foliage).unwrap();
    let zone = ScatterExclusion {
        min: [140.0, 140.0],
        max: [170.0, 170.0],
    };
    doc.apply(TerrainEdit::EraseFoliage(zone)).unwrap();
    let report = doc.recook(&mut terrain, &mut foliage).unwrap();
    assert!(report.tiles.is_empty() && !report.foliage.is_empty());
    // The region cook equals a whole-world cook of the edited document.
    let whole = doc
        .foliage_scatter()
        .unwrap()
        .unwrap()
        .cook_all(&terrain)
        .unwrap();
    for data in &whole {
        assert_eq!(
            foliage.cell(data.cell),
            data.instances.as_slice(),
            "{}",
            data.cell
        );
    }
    // Nothing grows in the erased square.
    let grid = DebugGrid::over(zone.min, zone.max, 10.0).unwrap();
    let mut values = Vec::new();
    terrain.debug_grid(
        TerrainDataView::Density(None),
        &grid,
        Some(&foliage),
        &mut values,
    );
    assert_eq!(values, vec![0.0; 9]);
    // Undo both: the foliage is what it was.
    doc.undo().unwrap();
    doc.undo().unwrap();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    assert_eq!(foliage.len(), total);
    // An erase with corners the wrong way round is refused.
    assert!(doc
        .apply(TerrainEdit::EraseFoliage(ScatterExclusion {
            min: [10.0, 10.0],
            max: [0.0, 0.0],
        }))
        .is_err());
    // A document without foliage refuses foliage edits.
    assert!(bare(1)
        .apply(TerrainEdit::PlaceFoliage(vec![tree]))
        .is_err());
}

#[test]
fn debug_views_read_the_cooked_ground() {
    let mut doc = forest_document(2);
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    let grid = DebugGrid::over([-64.0, 0.0], [256.0, 256.0], 8.0).unwrap();
    assert_eq!((grid.columns, grid.rows), (40, 32));
    let mut heights = Vec::new();
    terrain.debug_grid(TerrainDataView::Height, &grid, None, &mut heights);
    assert_eq!(heights.len(), grid.len());
    for row in 0..grid.rows {
        for column in 0..grid.columns {
            let [x, z] = grid.point(column, row);
            let v = heights[(row * grid.columns + column) as usize];
            if x < 0.0 {
                assert!(v.is_nan(), "no tile west of the forest");
            } else {
                let s = terrain.sample(WorldPos(DVec3::new(x, 0.0, z)));
                assert_eq!(v, s.height_m as f32);
            }
        }
    }
    // Weights: where the road runs, the road layer is heavy; layers read 0 to 1.
    let mut weights = Vec::new();
    terrain.debug_grid(
        TerrainDataView::Weight(FOREST_ROAD),
        &grid,
        None,
        &mut weights,
    );
    assert!(weights
        .iter()
        .filter(|v| !v.is_nan())
        .all(|v| (0.0..=1.0).contains(v)));
    assert!(weights.iter().any(|v| *v > 0.9));
    let mut layers = Vec::new();
    terrain.debug_grid(TerrainDataView::Layer, &grid, None, &mut layers);
    assert!(layers.contains(&f32::from(FOREST_ROAD.0)));
    let mut slopes = Vec::new();
    terrain.debug_grid(TerrainDataView::Slope, &grid, None, &mut slopes);
    assert!(slopes
        .iter()
        .filter(|v| !v.is_nan())
        .all(|v| (0.0..90.0).contains(v)));
    // Density over the whole forest is its instances over its area.
    let whole = DebugGrid::over([0.0, 0.0], [256.0, 256.0], 64.0).unwrap();
    let mut density = Vec::new();
    terrain.debug_grid(
        TerrainDataView::Density(None),
        &whole,
        Some(&foliage),
        &mut density,
    );
    let counted: f64 = density.iter().map(|d| f64::from(*d) * 64.0 * 64.0).sum();
    assert!((counted - foliage.len() as f64).abs() < 1.0, "{counted}");
    // Spline lines: three lines (centre and edges) every 4 m of road.
    let mut draw = DebugDraw::new();
    let roads = doc.road_curves().unwrap();
    let n = draw_splines(&roads, WorldPos(DVec3::new(0.0, 0.0, 0.0)), &mut draw);
    let length = roads[0].length_m();
    assert!(n > 0 && n.is_multiple_of(3));
    assert!((n / 3) as f32 >= length / 4.5, "{n} lines for {length} m");
    // Too many points, or a bad box, is no grid.
    assert!(DebugGrid::over([0.0, 0.0], [1e5, 1e5], 0.25).is_none());
    assert!(DebugGrid::over([1.0, 0.0], [0.0, 1.0], 1.0).is_none());
    assert!(DebugGrid::over([0.0, 0.0], [1.0, 1.0], 0.0).is_none());
}

/// The middle cell of a 3 × 3 document: the hero tile of `forest_hero_document`.
fn hero_cell(doc: &TerrainDocument) -> euc_world::CellId {
    doc.sources().cells().nth(4).unwrap()
}

#[test]
fn undo_keeps_only_what_a_stroke_touched_and_puts_it_back_exactly() {
    let mut doc = euc_terrain_cook::forest::forest_hero_document();
    let centre = hero_cell(&doc);
    assert_eq!(doc.sources().tile(centre).unwrap().resolution, 513);
    let b = centre.bounds(doc.grid());
    let (cx, cz) = ((b.min.0.x + b.max.0.x) * 0.5, (b.min.0.z + b.max.0.z) * 0.5);
    let tile_bytes = {
        let t = doc.sources().tile(centre).unwrap();
        t.heights.len() * 4 + t.layers.iter().map(|l| l.weights.len()).sum::<usize>()
    };
    let original = doc.clone();
    let edits = [
        stroke(BrushOp::Raise, &[(cx, cz), (cx + 3.0, cz + 1.0)], 4.0, 2.0),
        stroke(
            BrushOp::Paint { layer: FOREST_ROCK },
            &[(cx - 5.0, cz)],
            3.0,
            0.7,
        ),
        stroke(BrushOp::Smooth, &[(cx + 2.0, cz - 2.0)], 5.0, 0.8),
        stroke(
            BrushOp::Hole { cut: true },
            &[(cx + 6.0, cz + 6.0)],
            2.0,
            1.0,
        ),
        stroke(
            BrushOp::Flatten { height_m: 10.0 },
            &[(cx, cz + 8.0)],
            3.0,
            0.5,
        ),
    ];
    let mut states = vec![doc.clone()];
    for edit in edits {
        let before = doc.undo_bytes();
        doc.apply(edit).unwrap();
        let kept = doc.undo_bytes() - before;
        // A first hole cut keeps nothing but that the tile had no holes.
        assert!(
            doc.history().len() == states.len(),
            "the stroke is in the history"
        );
        assert!(
            kept * 50 < tile_bytes,
            "a small stroke keeps {kept} of the hero tile's {tile_bytes} bytes"
        );
        states.push(doc.clone());
    }
    // Undo walks back through every state bit for bit; redo walks forward again.
    for want in states.iter().rev().skip(1) {
        doc.undo().unwrap();
        assert!(same_sources(&doc, want));
    }
    assert!(same_sources(&doc, &original));
    for want in states.iter().skip(1) {
        doc.redo().unwrap();
        assert!(same_sources(&doc, want));
    }
    // A stroke over the whole tile keeps the tile.
    let wide = stroke(BrushOp::Raise, &[(cx, cz)], 200.0, 1.0);
    let before = doc.undo_bytes();
    doc.apply(wide).unwrap();
    assert!(doc.undo_bytes() - before >= tile_bytes);
    doc.undo().unwrap();
    assert!(same_sources(&doc, states.last().unwrap()));
}

#[test]
fn a_paint_that_adds_a_layer_undoes_to_the_prior_layer_list() {
    let mut doc = bare(1);
    let cell = doc.sources().cells().next().unwrap();
    let min = cell.bounds(doc.grid()).min.0;
    // Paint each of the forest's layers once: a layer the tile lacks is added by the stroke.
    for layer in [FOREST_ROCK, FOREST_MEADOW, FOREST_ROAD, TerrainLayerId(0)] {
        let before = doc.clone();
        doc.apply(stroke(
            BrushOp::Paint { layer },
            &[(min.x + 20.0, min.z + 20.0)],
            6.0,
            1.0,
        ))
        .unwrap();
        doc.undo().unwrap();
        assert!(same_sources(&doc, &before));
        doc.redo().unwrap();
    }
}

/// TERR-43: what a document holds is written from its state, past what its history remembers, and
/// played back it is the same.
#[test]
fn what_is_placed_is_written_from_the_state_and_played_back() {
    let mut doc = forest_document(2);
    let mut road = doc.splines().next().unwrap().clone();
    road.id = 40;
    doc.apply(TerrainEdit::PlaceSpline(road)).unwrap();
    let tree = |n: usize| FoliagePlacement {
        type_index: 0,
        position: WorldPos(DVec3::new(
            20.0 + (n % 90) as f64,
            0.0,
            30.0 + (n / 90) as f64,
        )),
        rotation: Quat::IDENTITY,
        scale: 1.0,
    };
    let zone = |x: f64| ScatterExclusion {
        min: [x, 30.0],
        max: [x + 2.0, 32.0],
    };
    // More trees than one edit holds, a zone erased among them and one of them put back.
    for some in (0..5_000).map(tree).collect::<Vec<_>>().chunks(1_000) {
        doc.apply(TerrainEdit::PlaceFoliage(some.to_vec())).unwrap();
    }
    doc.apply(TerrainEdit::EraseFoliage(zone(25.0))).unwrap();
    doc.apply(TerrainEdit::PlaceFoliage(vec![tree(6)])).unwrap();
    // The history forgets all of that.
    for _ in 0..300 {
        doc.apply(TerrainEdit::EraseFoliage(zone(300.0))).unwrap();
    }
    let log = encode_edits(&doc.placed_edits());
    let placed = TerrainPlaced::replay(decode_edits(&log).unwrap()).unwrap();
    assert!(placed.splines.iter().eq(doc.splines()));
    let foliage = doc.foliage().unwrap();
    assert!(foliage.placements.len() > 4_096);
    assert_eq!(placed.placements, foliage.placements);
    assert_eq!(placed.exclusions, foliage.exclusions);

    // A session's whole log is played as the document played it, but for its strokes.
    let edits = vec![
        TerrainEdit::PlaceFoliage(vec![tree(0), tree(1), tree(80)]),
        TerrainEdit::EraseFoliage(zone(19.0)),
        TerrainEdit::PlaceSpline(doc.splines().next().unwrap().clone()),
        TerrainEdit::RemoveSpline {
            id: doc.splines().next().unwrap().id,
        },
    ];
    let left = TerrainPlaced::replay(edits).unwrap();
    assert_eq!(left.placements, [tree(80)]);
    assert!(left.splines.is_empty());
    for refused in [
        stroke(BrushOp::Raise, &[(10.0, 10.0)], 5.0, 1.0),
        TerrainEdit::RemoveSpline { id: 9 },
    ] {
        TerrainPlaced::replay(vec![refused]).unwrap_err();
    }
}
