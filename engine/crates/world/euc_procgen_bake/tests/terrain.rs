//! PROC-21: a bake's outputs written into terrain's source data. The gate: a baked height
//! field cooks through `euc_terrain_cook` to the same tile bytes as the same samples written
//! into source tiles by hand, and baked placements cook with TERR-08's scatter.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_math::Vec3;
use euc_procgen::{GridRect, ParamValue, ProcGraph};
use euc_procgen_bake::{
    BakeError, BakeOutput, BakeResult, BakeSpec, BakedElements, BakedField, BakedSet, Baker,
    FoliageIssue, OverrideSet, Patch, PatchOp, TerrainBake, TerrainTarget, TerrainWrite,
};
use euc_terrain::{
    FoliageTier, FoliageType, Terrain, TerrainLayerId, FOLIAGE_FLAG_PLACED, TILE_RESOLUTION,
};
use euc_terrain_cook::{
    encode_source_tile, FoliageScatter, KeptBecause, SourceLayer, SourceMeta, SourcePart,
    SourceSet, SourceTile, SourceWriteRecord,
};
use euc_world::{CellId, GridDesc};

/// 8 × 8 cells of 128 m: the world is -512 m to 512 m, terrain samples 1 m apart.
fn world() -> GridDesc {
    GridDesc::new(128.0, 3, 3, 64.0).expect("grid")
}

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).expect("cell")
}

/// The four cells from world -128 m to 128 m, ascending.
fn cells() -> Vec<CellId> {
    vec![cell(3, 3), cell(4, 3), cell(3, 4), cell(4, 4)]
}

fn target(name: &str, pin: euc_procgen::PinRef, terrain: TerrainTarget) -> BakeOutput {
    BakeOutput {
        name: name.into(),
        pin,
        drift_m: 4.0,
        terrain: Some(terrain),
    }
}

/// A bake of the four cells, edges included, at 1 m: heights, the density mask into layer 2,
/// and the trees as foliage (`oak` as `tree_oak`, `pine` by its own name).
fn terrain_spec() -> BakeSpec {
    BakeSpec {
        region: GridRect::new(-128, -128, 257, 257),
        outputs: vec![
            target("height", pin(HEIGHT, "height"), TerrainTarget::Heights),
            target("forest", pin(DENSITY, "mask"), TerrainTarget::Layer(2)),
            target(
                "trees",
                pin(PLACE, "placements"),
                TerrainTarget::Foliage {
                    templates: vec![("oak".into(), "tree_oak".into())],
                },
            ),
        ],
        ..spec()
    }
}

/// The world graph with placements leaning halfway to the ground.
fn leaning_graph() -> ProcGraph {
    let mut graph = graph();
    let place = graph
        .nodes
        .iter_mut()
        .find(|n| n.stable_id.0 == PLACE)
        .expect("place node");
    place.params.set("align_to_normal", ParamValue::Float(0.5));
    graph
}

fn types() -> Vec<FoliageType> {
    vec![
        FoliageType::new(0, "tree_oak", FoliageTier::Persistent, 2.0),
        FoliageType::new(1, "pine", FoliageTier::Persistent, 2.0),
    ]
}

fn bake(spec: &BakeSpec, graph: &ProcGraph, overrides: &OverrideSet, workers: usize) -> BakeResult {
    let registry = registry();
    let runner = runner("terrain", workers);
    Baker::new(&runner, &registry)
        .bake(spec, graph, overrides)
        .expect("bakes")
}

fn empty() -> (SourceSet, BTreeMap<CellId, SourceMeta>) {
    (
        SourceSet::new(world(), vec![]).expect("set"),
        BTreeMap::new(),
    )
}

fn write(
    result: &BakeResult,
    spec: &BakeSpec,
    sources: &SourceSet,
    meta: &BTreeMap<CellId, SourceMeta>,
    types: &[FoliageType],
    previous: Option<&SourceWriteRecord>,
) -> Result<TerrainBake, BakeError> {
    result.write_terrain(
        spec,
        &TerrainWrite {
            grid: world(),
            tile_resolution: TILE_RESOLUTION,
            sources,
            meta,
            foliage_types: types,
            splines: &[],
            previous,
        },
    )
}

fn field(result: &BakeResult, file: &str) -> BakedField {
    BakedField::decode(&result.file(file).expect("baked").bytes).expect("decodes")
}

/// The tile a person would write by hand from a baked field: terrain sample (i, j) of cell
/// (cx, cy) is world (cx · 128 + i − 512, cy · 128 + j − 512), bake sample the same at 1 m.
fn by_hand(c: CellId, field: &BakedField) -> SourceTile {
    let (x0, z0) = (i64::from(c.x()) * 128 - 512, i64::from(c.y()) * 128 - 512);
    SourceTile::from_fn(c, TILE_RESOLUTION, |i, j| {
        field.field.at(x0 + i as i64, z0 + j as i64)
    })
}

fn tiles(set: &SourceSet) -> Vec<SourceTile> {
    set.cells()
        .map(|c| set.tile(c).expect("tile").clone())
        .collect()
}

#[test]
fn a_foliage_table_out_of_place_is_refused() {
    let spec = terrain_spec();
    let result = bake(&spec, &graph(), &OverrideSet::empty("test_zone"), 1);
    let (sources, meta) = empty();
    let mut moved = types();
    moved.reverse();
    let refused = write(&result, &spec, &sources, &meta, &moved, None).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("\"pine\" has id 1 and is at place 0"),
        "{refused}"
    );
}

#[test]
fn a_baked_height_field_cooks_like_the_same_samples_by_hand() {
    let mut spec = terrain_spec();
    spec.outputs.retain(|o| o.name == "height");
    let result = bake(&spec, &graph(), &OverrideSet::empty("test_zone"), 4);
    let (sources, meta) = empty();
    let out = write(&result, &spec, &sources, &meta, &types(), None).expect("writes");
    assert_eq!(out.report.written, cells());
    assert!(out.report.partly_covered.is_empty(), "{:?}", out.report);
    assert!(out.report.kept.is_empty());

    let height = field(&result, "height.procfield");
    let hand = SourceSet::new(
        world(),
        cells().iter().map(|c| by_hand(*c, &height)).collect(),
    )
    .expect("hand set");
    for c in cells() {
        assert_eq!(
            out.sources.tile(c).expect("written").heights,
            hand.tile(c).expect("hand").heights
        );
        assert_eq!(
            out.sources.cook(c).expect("cooks").encode(),
            hand.cook(c).expect("cooks").encode(),
            "cell {c}"
        );
        assert_eq!(out.meta[&c].procgen_source.as_deref(), Some("test_zone"));
    }
    // The ground varies: the gate is not passed by a flat field.
    let h = &out.sources.tile(cell(3, 3)).expect("tile").heights;
    assert!(h.iter().any(|v| *v != h[0]));
}

#[test]
fn a_baked_mask_writes_one_layer_and_keeps_the_others() {
    let mut spec = terrain_spec();
    spec.outputs.retain(|o| o.name == "forest");
    let result = bake(&spec, &graph(), &OverrideSet::empty("test_zone"), 2);
    // Hand-made tiles with a hand-painted layer 9.
    let n = usize::from(TILE_RESOLUTION);
    let hand: Vec<SourceTile> = cells()
        .into_iter()
        .map(|c| {
            let mut t = SourceTile::from_fn(c, TILE_RESOLUTION, |i, j| (i + j) as f32 * 0.1);
            t.layers.push(SourceLayer {
                id: TerrainLayerId(9),
                weights: (0..n * n).map(|k| (k % 200) as u8).collect(),
            });
            t
        })
        .collect();
    let sources = SourceSet::new(world(), hand.clone()).expect("set");
    let out = write(&result, &spec, &sources, &BTreeMap::new(), &types(), None).expect("writes");
    assert!(out.report.kept.is_empty());
    let mask = field(&result, "forest.procfield");
    for (c, before) in cells().into_iter().zip(&hand) {
        let t = out.sources.tile(c).expect("tile");
        assert_eq!(t.heights, before.heights, "heights are the person's");
        assert_eq!(t.layers[0], before.layers[0], "layer 9 is the person's");
        let (x0, z0) = (i64::from(c.x()) * 128 - 512, i64::from(c.y()) * 128 - 512);
        let want: Vec<u8> = (0..n * n)
            .map(|k| {
                let v = mask.field.at(x0 + (k % n) as i64, z0 + (k / n) as i64);
                (v.clamp(0.0, 1.0) * 255.0).round() as u8
            })
            .collect();
        assert_eq!(t.layers[1].id, TerrainLayerId(2));
        assert_eq!(t.layers[1].weights, want);
        assert!(!out.meta.contains_key(&c), "a layer alone names no source");
    }
}

#[test]
fn baked_placements_cook_with_the_terrain_scatter() {
    let spec = terrain_spec();
    let graph = leaning_graph();
    let plain = bake(&spec, &graph, &OverrideSet::empty("test_zone"), 2);
    let text = std::str::from_utf8(&plain.file("trees.procset.ron").expect("baked").bytes)
        .expect("text")
        .to_string();
    let BakedElements::Placements(trees) = BakedSet::from_ron(&text).expect("reads").elements
    else {
        panic!("placements");
    };
    assert!(trees.len() > 100, "{} trees", trees.len());
    assert!(trees.iter().any(|t| t.up != [0.0, 1.0, 0.0]), "some lean");
    // A person moves one tree and deletes another.
    let (moved, deleted) = (&trees[3], &trees[10]);
    let to = [moved.pos[0] + 1.5, moved.pos[1], moved.pos[2] - 0.5];
    let mut overrides = OverrideSet::empty("test_zone");
    for (tree, op) in [
        (
            moved,
            PatchOp::Move {
                pos: to,
                yaw: None,
                scale: None,
            },
        ),
        (deleted, PatchOp::Delete),
    ] {
        overrides.upsert(Patch {
            pin: pin(PLACE, "placements"),
            element: tree.id,
            at: tree.pos,
            op,
        });
    }
    let result = bake(&spec, &graph, &overrides, 2);
    let (sources, meta) = empty();
    let out = write(&result, &spec, &sources, &meta, &types(), None).expect("writes");
    assert!(out.foliage_issues.is_empty());
    assert_eq!(out.foliage.len(), trees.len() - 1);
    assert!(out
        .foliage
        .iter()
        .any(|p| p.position.0.x == to[0] && p.position.0.z == to[2]));
    assert!(!out
        .foliage
        .iter()
        .any(|p| p.position.0.x == deleted.pos[0] && p.position.0.z == deleted.pos[2]));
    // Each placement keeps its template's type, position, scale, and its up and yaw.
    let by_pos = |x: f64, z: f64| {
        out.foliage
            .iter()
            .find(|p| p.position.0.x == x && p.position.0.z == z)
    };
    for tree in trees
        .iter()
        .filter(|t| t.id != moved.id && t.id != deleted.id)
    {
        let p = by_pos(tree.pos[0], tree.pos[2]).expect("written");
        let want = if tree.template == "oak" { 0 } else { 1 };
        assert_eq!(p.type_index, want);
        assert_eq!(p.scale, tree.scale);
        let up = p.rotation.rotate(Vec3::Y);
        let want_up = Vec3::new(tree.up[0], tree.up[1], tree.up[2]);
        assert!((up - want_up).length() < 1e-5, "{up:?} {want_up:?}");
    }

    // The ground and the trees cook together: every placement in the four cells is an
    // instance of its cell, marked as placed.
    let mut terrain = Terrain::new(world());
    for tile in out.sources.cook_all().expect("cooks") {
        terrain.insert_tile(tile).expect("inserts");
    }
    let scatter = FoliageScatter::new(world(), types(), vec![], 9)
        .expect("scatter")
        .with_placements(out.foliage.clone())
        .expect("placements");
    let inside = |c: CellId, x: f64, z: f64| {
        let (x0, z0) = (
            f64::from(c.x()) * 128.0 - 512.0,
            f64::from(c.y()) * 128.0 - 512.0,
        );
        x >= x0 && x < x0 + 128.0 && z >= z0 && z < z0 + 128.0
    };
    let mut cooked = 0;
    for c in cells() {
        let list = scatter.cook_cell(&terrain, c).expect("cooks");
        let want = out
            .foliage
            .iter()
            .filter(|p| inside(c, p.position.0.x, p.position.0.z))
            .count();
        assert_eq!(list.instances.len(), want, "cell {c}");
        assert!(list
            .instances
            .iter()
            .all(|i| i.flags & FOLIAGE_FLAG_PLACED != 0));
        cooked += want;
    }
    assert!(cooked > 100);

    // A world without the pine type: those placements are reported, the oaks still written.
    let oaks = &types()[..1];
    let out = write(&result, &spec, &sources, &meta, oaks, None).expect("writes");
    let pines = out
        .foliage_issues
        .iter()
        .filter(
            |i| matches!(i, FoliageIssue::UnknownTemplate { template, .. } if template == "pine"),
        )
        .count();
    assert!(pines > 0);
    assert_eq!(out.foliage.len() + pines, trees.len() - 1);
}

#[test]
fn a_rebake_after_a_seed_change_keeps_a_sculpted_cell() {
    let spec = terrain_spec();
    let first = bake(&spec, &graph(), &OverrideSet::empty("test_zone"), 2);
    let (sources, meta) = empty();
    let one = write(&first, &spec, &sources, &meta, &types(), None).expect("writes");
    // A person sculpts cell (3, 3) and paints over layer 2 in cell (4, 4).
    let mut edited = tiles(&one.sources);
    edited[0].heights[1000] += 3.0;
    let forest = edited[3]
        .layers
        .iter_mut()
        .find(|l| l.id == TerrainLayerId(2))
        .expect("layer 2");
    forest.weights[42] = forest.weights[42].wrapping_add(1);
    let edited_set = SourceSet::new(world(), edited.clone()).expect("set");

    let reseeded = BakeSpec {
        seed: 0xbeef,
        ..spec.clone()
    };
    let second = bake(&reseeded, &graph(), &OverrideSet::empty("test_zone"), 2);
    let two = write(
        &second,
        &reseeded,
        &edited_set,
        &one.meta,
        &types(),
        Some(&one.record),
    )
    .expect("writes");
    let kept: Vec<(CellId, SourcePart, KeptBecause)> = two
        .report
        .kept
        .iter()
        .map(|k| (k.cell, k.part, k.because))
        .collect();
    assert_eq!(
        kept,
        vec![
            (cell(3, 3), SourcePart::Heights, KeptBecause::Edited),
            (
                cell(4, 4),
                SourcePart::Layer(TerrainLayerId(2)),
                KeptBecause::Edited
            ),
        ]
    );
    let t = |c| two.sources.tile(c).expect("tile");
    assert_eq!(t(cell(3, 3)).heights, edited[0].heights, "the sculpt stays");
    let new_height = field(&second, "height.procfield");
    for c in [cell(4, 3), cell(3, 4), cell(4, 4)] {
        assert_eq!(
            t(c).heights,
            by_hand(c, &new_height).heights,
            "cell {c} re-baked"
        );
    }
    assert_eq!(
        t(cell(4, 4))
            .layers
            .iter()
            .find(|l| l.id == TerrainLayerId(2))
            .expect("layer 2")
            .weights,
        edited[3]
            .layers
            .iter()
            .find(|l| l.id == TerrainLayerId(2))
            .expect("layer 2")
            .weights,
        "the paint stays"
    );
    // The record still names the edited parts by the bake's old bytes, so they stay kept.
    let text = two.record.to_ron();
    assert_eq!(
        SourceWriteRecord::from_ron(&text).expect("reads"),
        two.record
    );
}

#[test]
fn a_lattice_that_misses_terrain_s_is_refused() {
    let spec = BakeSpec {
        resolution_m: 2.0,
        region: GridRect::new(-64, -64, 129, 129),
        ..terrain_spec()
    };
    let result = bake(&spec, &graph(), &OverrideSet::empty("test_zone"), 1);
    let (sources, meta) = empty();
    let err = write(&result, &spec, &sources, &meta, &types(), None).expect_err("refused");
    assert!(matches!(err, BakeError::Terrain(_)), "{err:?}");
}

#[test]
fn targets_that_do_not_fit_their_pin_are_refused() {
    let registry = registry();
    let runner = runner("misfit", 1);
    let baker = Baker::new(&runner, &registry);
    let overrides = OverrideSet::empty("test_zone");
    for (pin, terrain) in [
        (pin(DENSITY, "mask"), TerrainTarget::Heights),
        (pin(HEIGHT, "height"), TerrainTarget::Layer(1)),
        (
            pin(SCATTER, "points"),
            TerrainTarget::Foliage { templates: vec![] },
        ),
    ] {
        let spec = BakeSpec {
            outputs: vec![target("out", pin, terrain)],
            ..terrain_spec()
        };
        let err = baker
            .bake(&spec, &graph(), &overrides)
            .expect_err("refused");
        assert!(matches!(err, BakeError::Spec(_)), "{err:?}");
    }
    // Another bake's files.
    let spec = terrain_spec();
    let result = bake(&spec, &graph(), &overrides, 1);
    let other = BakeSpec {
        name: "elsewhere".into(),
        ..spec
    };
    let (sources, meta) = empty();
    assert!(write(&result, &other, &sources, &meta, &types(), None).is_err());
}

#[test]
fn the_terrain_write_is_the_same_bytes_for_any_worker_count() {
    let spec = terrain_spec();
    let graph = leaning_graph();
    let (sources, meta) = empty();
    let mut seen: Option<(String, Vec<Vec<u8>>, Vec<_>)> = None;
    for workers in [1, 6] {
        let result = bake(&spec, &graph, &OverrideSet::empty("test_zone"), workers);
        let out = write(&result, &spec, &sources, &meta, &types(), None).expect("writes");
        let files: Vec<Vec<u8>> = out
            .sources
            .cells()
            .flat_map(|c| {
                let f = encode_source_tile(out.sources.tile(c).expect("tile"), &out.meta[&c])
                    .expect("encodes");
                [f.height, f.weights, f.meta.into_bytes()]
            })
            .collect();
        let now = (out.record.to_ron(), files, out.foliage.clone());
        match &seen {
            None => seen = Some(now),
            Some(first) => assert!(*first == now, "{workers} workers differ"),
        }
    }
}
