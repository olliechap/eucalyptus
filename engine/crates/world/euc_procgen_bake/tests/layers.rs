//! PROC-23: field deltas and lock regions survive a re-bake bit for bit (the gate).

mod common;

use common::*;
use euc_procgen::{GridRect, ParamValue, PinRef};
use euc_procgen_bake::{
    BakeError, BakeFiles, BakeResult, BakeSpec, BakedElements, BakedField, BakedPlacement,
    BakedSet, Baker, FieldDelta, FieldKind, Held, Issue, Layer, LayerProblem, LockRegion,
    LockedElement, OverrideSet, Patch, PatchOp,
};

const DELTA: &str = "test_zone.height.delta.procfield";
const HELD: &str = "test_zone.height.lock0.procfield";
/// Where the sculpt is, and the locked parts of the height field and of the trees.
const SCULPT: GridRect = GridRect::new(-12, -12, 24, 20);
const HEIGHT_LOCK: GridRect = GridRect::new(20, -20, 16, 12);
const TREE_LOCK: GridRect = GridRect::new(-30, 0, 24, 30);

fn bake(spec: &BakeSpec, overrides: &OverrideSet, files: &BakeFiles) -> BakeResult {
    let registry = registry();
    let runner = runner("layers", 3);
    Baker::new(&runner, &registry)
        .bake_with(spec, &graph(), overrides, files)
        .expect("bakes")
}

fn height(result: &BakeResult) -> BakedField {
    BakedField::decode(&result.file("height.procfield").expect("baked").bytes).expect("reads")
}

fn trees(result: &BakeResult) -> Vec<BakedPlacement> {
    let text = std::str::from_utf8(&result.file("trees.procset.ron").expect("baked").bytes)
        .expect("text")
        .to_string();
    match BakedSet::from_ron(&text).expect("reads").elements {
        BakedElements::Placements(items) => items,
        _ => panic!("placements"),
    }
}

fn trees_set(result: &BakeResult) -> BakedSet {
    let text = std::str::from_utf8(&result.file("trees.procset.ron").expect("baked").bytes)
        .expect("text")
        .to_string();
    BakedSet::from_ron(&text).expect("reads")
}

fn sculpt(x: i64, z: i64) -> f32 {
    ((x - SCULPT.x) * (z - SCULPT.z)) as f32 * 0.03125 - 1.5
}

/// A sculpt on the height field, a lock on a corner of it and a lock on some trees, made on
/// the first bake; and the files they need.
fn layers(base: &BakeResult) -> (OverrideSet, BakeFiles) {
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.set_delta(FieldDelta {
        pin: pin(HEIGHT, "height"),
        file: DELTA.into(),
    });
    let (lock, held) =
        LockRegion::of_field(pin(HEIGHT, "height"), HEIGHT_LOCK, &height(base), HELD)
            .expect("inside");
    overrides.lock(lock);
    overrides.lock(LockRegion::of_set(
        pin(PLACE, "placements"),
        TREE_LOCK,
        &trees_set(base),
    ));
    let files = BakeFiles::new()
        .with(DELTA, field_file(FieldKind::Height, 1.0, SCULPT, sculpt))
        .with(HELD, held.encode());
    (overrides, files)
}

/// The bake after an upstream edit: another seed and a taller height field.
fn edited_spec() -> (BakeSpec, euc_procgen::ProcGraph) {
    let mut spec = spec();
    spec.seed ^= 0xdead_beef;
    let mut graph = graph();
    graph.nodes[0]
        .params
        .set("amplitude_m", ParamValue::Float(17.0));
    (spec, graph)
}

fn in_tree_lock(tree: &BakedPlacement) -> bool {
    let (x1, z1) = TREE_LOCK.end();
    tree.pos[0] >= TREE_LOCK.x as f64
        && tree.pos[0] < x1 as f64
        && tree.pos[2] >= TREE_LOCK.z as f64
        && tree.pos[2] < z1 as f64
}

#[test]
fn a_sculpted_delta_and_a_locked_region_survive_an_upstream_edit() {
    let none = OverrideSet::empty("test_zone");
    let base = bake(&spec(), &none, &BakeFiles::new());
    let (overrides, files) = layers(&base);
    let held_height = height(&base).crop(HEIGHT_LOCK).expect("inside");
    let held_trees: Vec<BakedPlacement> = trees(&base).into_iter().filter(in_tree_lock).collect();
    assert!(held_trees.len() >= 3, "the lock holds some trees");

    let (spec2, graph2) = edited_spec();
    let registry = registry();
    let edit_runner = runner("layers_edit", 2);
    let baker = Baker::new(&edit_runner, &registry);
    let generated = baker.bake(&spec2, &graph2, &none).expect("bakes");
    let kept = baker
        .bake_with(&spec2, &graph2, &overrides, &files)
        .expect("bakes");
    // Every layer applied; a reseed can move a held tree's twin out of the region, and it is
    // dropped so ids stay unique.
    let dropped: Vec<_> = kept
        .report()
        .layers
        .iter()
        .map(|issue| match issue.issue {
            LayerProblem::DroppedTwin { element } => element,
            ref other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kept.report().layers_applied, 3);

    let (gen_h, kept_h) = (height(&generated), height(&kept));
    assert_ne!(
        gen_h.field.get(25, -15),
        held_height.field.get(25, -15),
        "generation moved"
    );
    let rect = gen_h.field.rect();
    for z in rect.z..rect.end().1 {
        for x in rect.x..rect.end().0 {
            let g = gen_h.field.get(x, z).expect("in");
            let want = if HEIGHT_LOCK.contains(x, z) {
                held_height.field.get(x, z).expect("held")
            } else if SCULPT.contains(x, z) {
                g + sculpt(x, z)
            } else {
                g
            };
            assert_eq!(
                kept_h.field.get(x, z).expect("in").to_bits(),
                want.to_bits(),
                "{x}, {z}"
            );
        }
    }

    let kept_trees = trees(&kept);
    let inside: Vec<&BakedPlacement> = kept_trees.iter().filter(|t| in_tree_lock(t)).collect();
    assert_eq!(inside.len(), held_trees.len());
    for (a, b) in inside.iter().zip(&held_trees) {
        assert_eq!(**a, *b, "held bit for bit");
    }
    let generated_trees = trees(&generated);
    let outside_gen: Vec<&BakedPlacement> = generated_trees
        .iter()
        .filter(|t| !in_tree_lock(t))
        .collect();
    let outside_kept: Vec<&BakedPlacement> =
        kept_trees.iter().filter(|t| !in_tree_lock(t)).collect();
    for id in &dropped {
        assert!(held_trees.iter().any(|h| h.id == *id));
        assert!(outside_gen.iter().any(|g| g.id == *id));
    }
    let twins = held_trees
        .iter()
        .filter(|h| outside_gen.iter().any(|g| g.id == h.id))
        .count();
    assert_eq!(twins, dropped.len());
    assert_eq!(outside_kept.len() + twins, outside_gen.len());
    assert_eq!(kept.manifest.outputs[0].layers, 2);
    assert_eq!(kept.manifest.outputs[2].layers, 1);

    // The inputs are in the manifest, and the bake is the same for any worker count.
    let names: Vec<&str> = kept
        .manifest
        .inputs
        .iter()
        .map(|i| i.path.as_str())
        .collect();
    assert_eq!(names, [DELTA, HELD]);
    let runner = runner("layers_double", 4);
    assert!(Baker::new(&runner, &registry)
        .double_cook_with(&spec2, &graph2, &overrides, &files)
        .expect("cooks"));
}

#[test]
fn a_locked_region_holds_elements_and_drops_twins() {
    let none = OverrideSet::empty("test_zone");
    let base = bake(&spec(), &none, &BakeFiles::new());
    let all = trees(&base);
    let outside = all.iter().find(|t| !in_tree_lock(t)).expect("one").clone();
    let mut lock = LockRegion::of_set(pin(PLACE, "placements"), TREE_LOCK, &trees_set(&base));
    // A held element with the id of a generated one elsewhere: that one is dropped.
    let Held::Elements(held) = &mut lock.held else {
        panic!("elements")
    };
    held.push(LockedElement::Placement(BakedPlacement {
        pos: [-20.0, 0.0, 10.0],
        ..outside.clone()
    }));
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.lock(lock.clone());
    let result = bake(&spec(), &overrides, &BakeFiles::new());
    assert_eq!(
        result.report().layers,
        [euc_procgen_bake::LayerIssue {
            pin: pin(PLACE, "placements"),
            layer: Layer::Lock { rect: TREE_LOCK },
            issue: LayerProblem::DroppedTwin {
                element: outside.id
            },
        }]
    );
    let kept = trees(&result);
    assert_eq!(kept.iter().filter(|t| t.id == outside.id).count(), 1);
    assert!(kept
        .iter()
        .any(|t| t.id == outside.id && t.pos == [-20.0, 0.0, 10.0]));

    // A held element outside the rectangle: the region is not applied.
    let Held::Elements(held) = &mut lock.held else {
        panic!("elements")
    };
    if let Some(LockedElement::Placement(p)) = held.last_mut() {
        p.pos = [40.0, 0.0, -20.0];
    }
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.lock(lock);
    let result = bake(&spec(), &overrides, &BakeFiles::new());
    assert!(matches!(
        result.report().layers[..],
        [euc_procgen_bake::LayerIssue {
            issue: LayerProblem::Mismatch(_),
            ..
        }]
    ));
    assert_eq!(trees(&result), all);
}

#[test]
fn a_patch_inside_a_locked_region_is_reported() {
    let none = OverrideSet::empty("test_zone");
    let base = bake(&spec(), &none, &BakeFiles::new());
    let tree = trees(&base).into_iter().find(in_tree_lock).expect("one");
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.lock(LockRegion::of_set(
        pin(PLACE, "placements"),
        TREE_LOCK,
        &trees_set(&base),
    ));
    overrides.upsert(Patch {
        pin: pin(PLACE, "placements"),
        element: tree.id,
        at: tree.pos,
        op: PatchOp::Delete,
    });
    let result = bake(&spec(), &overrides, &BakeFiles::new());
    assert_eq!(result.report().issues.len(), 1);
    assert_eq!(result.report().issues[0].issue, Issue::InsideLock);
    assert!(trees(&result).contains(&tree), "the region holds it");
}

#[test]
fn layers_that_do_not_fit_are_reported() {
    let none = OverrideSet::empty("test_zone");
    let base = bake(&spec(), &none, &BakeFiles::new());
    let height_pin = pin(HEIGHT, "height");
    let tree_pin = pin(PLACE, "placements");
    let problems = |overrides: &OverrideSet, files: &BakeFiles| -> Vec<(PinRef, LayerProblem)> {
        let result = bake(&spec(), overrides, files);
        assert_eq!(
            result.file("height.procfield"),
            base.file("height.procfield")
        );
        result
            .report()
            .layers
            .iter()
            .map(|i| (i.pin.clone(), i.issue.clone()))
            .collect()
    };
    let delta = |pin: &PinRef, file: &str| {
        let mut set = OverrideSet::empty("test_zone");
        set.set_delta(FieldDelta {
            pin: pin.clone(),
            file: file.into(),
        });
        set
    };
    let file = |kind, res, rect| field_file(kind, res, rect, |_, _| 1.0);
    let ok_rect = GridRect::new(0, 0, 4, 4);

    let files = BakeFiles::new().with("d.procfield", file(FieldKind::Height, 1.0, ok_rect));
    assert_eq!(
        problems(&delta(&tree_pin, "d.procfield"), &files),
        [(tree_pin.clone(), LayerProblem::WrongKind)]
    );
    assert_eq!(
        problems(&delta(&pin(99, "x"), "d.procfield"), &files),
        [(pin(99, "x"), LayerProblem::NoSuchOutput)]
    );
    for (bad, outside) in [
        (file(FieldKind::Mask, 1.0, ok_rect), false),
        (file(FieldKind::Height, 0.5, ok_rect), false),
        (
            file(FieldKind::Height, 1.0, GridRect::new(500, 500, 4, 4)),
            true,
        ),
    ] {
        let found = problems(
            &delta(&height_pin, "d.procfield"),
            &BakeFiles::new().with("d.procfield", bad),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(
            matches!(found[0].1, LayerProblem::OutsideRegion),
            outside,
            "{found:?}"
        );
    }

    // A held field over another rectangle, elements on a field, a field on a set.
    let mut set = OverrideSet::empty("test_zone");
    set.lock(LockRegion {
        pin: height_pin.clone(),
        rect: GridRect::new(0, 0, 5, 5),
        held: Held::Field("d.procfield".into()),
    });
    set.lock(LockRegion {
        pin: height_pin.clone(),
        rect: GridRect::new(10, 10, 2, 2),
        held: Held::Elements(vec![]),
    });
    set.lock(LockRegion {
        pin: tree_pin.clone(),
        rect: ok_rect,
        held: Held::Field("d.procfield".into()),
    });
    let found = problems(&set, &files);
    assert!(matches!(found[0].1, LayerProblem::Mismatch(_)), "{found:?}");
    assert_eq!(found[1].1, LayerProblem::WrongKind);
    assert_eq!(found[2], (tree_pin, LayerProblem::WrongKind));
}

#[test]
fn a_mask_delta_is_held_to_zero_to_one() {
    let mut spec = spec();
    spec.outputs.push(euc_procgen_bake::BakeOutput {
        name: "density".into(),
        pin: pin(DENSITY, "mask"),
        drift_m: 4.0,
        terrain: None,
    });
    let none = OverrideSet::empty("test_zone");
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.set_delta(FieldDelta {
        pin: pin(DENSITY, "mask"),
        file: "paint.procfield".into(),
    });
    let rect = GridRect::new(-8, -8, 16, 16);
    let files = BakeFiles::new().with(
        "paint.procfield",
        field_file(
            FieldKind::Mask,
            1.0,
            rect,
            |x, _| if x < 0 { -5.0 } else { 5.0 },
        ),
    );
    let mask = |r: &BakeResult| {
        BakedField::decode(&r.file("density.procfield").expect("baked").bytes).expect("reads")
    };
    let before = mask(&bake(&spec, &none, &BakeFiles::new()));
    let after = mask(&bake(&spec, &overrides, &files));
    assert_eq!(after.field.get(-3, 0), Some(0.0));
    assert_eq!(after.field.get(3, 0), Some(1.0));
    assert_eq!(after.field.get(20, 0), before.field.get(20, 0));
}

#[test]
fn a_bake_without_layers_keeps_its_step_key() {
    // A bake with no sources or layers has PROC-10's inputs: the override file's text and the
    // manifest's are what PROC-10 wrote, and nothing else is an input.
    let none = OverrideSet::empty("test_zone");
    assert_eq!(
        none.to_ron(),
        "(\n    version: 1,\n    bake: \"test_zone\",\n    patches: [],\n)\n"
    );
    let result = bake(
        &spec(),
        &none,
        &BakeFiles::new().with("x.procfield", vec![0]),
    );
    let text = std::str::from_utf8(
        &result
            .file(euc_procgen_bake::MANIFEST_FILE)
            .expect("baked")
            .bytes,
    )
    .expect("text")
    .to_string();
    for key in ["inputs", "layers", "layers_applied", "deltas", "locks"] {
        assert!(!text.contains(key), "{key} in {text}");
    }
    // And the same bake through `bake` (no files) is a cache hit on the same runner.
    let registry = registry();
    let runner = runner("layers_key", 2);
    let baker = Baker::new(&runner, &registry);
    let first = baker.bake(&spec(), &graph(), &none).expect("bakes");
    let again = baker
        .bake_with(
            &spec(),
            &graph(),
            &none,
            &BakeFiles::new().with("x.procfield", vec![0]),
        )
        .expect("bakes");
    assert!(!first.cache_hit && again.cache_hit);
}

#[test]
fn a_bad_override_file_with_layers_is_refused() {
    let height_pin = pin(HEIGHT, "height");
    let delta = |file: &str| FieldDelta {
        pin: height_pin.clone(),
        file: file.into(),
    };
    let mut two = OverrideSet::empty("test_zone");
    two.deltas = vec![delta("a.procfield"), delta("b.procfield")];
    assert!(two.check().is_err());
    for bad in [
        "",
        "a.ron",
        "../a.procfield",
        "dir/a.procfield",
        "A.procfield",
        ".procfield",
    ] {
        let mut set = OverrideSet::empty("test_zone");
        set.deltas = vec![delta(bad)];
        assert!(set.check().is_err(), "{bad}");
    }
    let lock = |rect| LockRegion {
        pin: height_pin.clone(),
        rect,
        held: Held::Field("h.procfield".into()),
    };
    let mut overlap = OverrideSet::empty("test_zone");
    overlap.locks = vec![
        lock(GridRect::new(0, 0, 4, 4)),
        lock(GridRect::new(3, 3, 4, 4)),
    ];
    assert!(overlap.check().is_err());
    let mut replaced = OverrideSet::empty("test_zone");
    replaced.lock(lock(GridRect::new(0, 0, 4, 4)));
    replaced.lock(lock(GridRect::new(3, 3, 4, 4)));
    assert_eq!(
        replaced.locks.len(),
        1,
        "a new region replaces the one it overlaps"
    );
    for rect in [
        GridRect::new(0, 0, 0, 4),
        GridRect::new(i64::MAX - 1, 0, 4, 4),
    ] {
        let mut set = OverrideSet::empty("test_zone");
        set.locks = vec![lock(rect)];
        assert!(set.check().is_err(), "{rect:?}");
    }

    // A layer file that is missing or damaged stops the bake.
    let registry = registry();
    let runner = runner("layers_bad", 1);
    let baker = Baker::new(&runner, &registry);
    let mut one = OverrideSet::empty("test_zone");
    one.set_delta(delta("a.procfield"));
    let error = baker.bake(&spec(), &graph(), &one).expect_err("missing");
    assert!(matches!(error, BakeError::Input(_)), "{error}");
    let error = baker
        .bake_with(
            &spec(),
            &graph(),
            &one,
            &BakeFiles::new().with("a.procfield", vec![0; 50]),
        )
        .expect_err("damaged");
    assert!(matches!(error, BakeError::Input(_)), "{error}");
}

#[test]
fn an_override_file_with_layers_round_trips_as_format_2() {
    let none = OverrideSet::empty("test_zone");
    let base = bake(&spec(), &none, &BakeFiles::new());
    let (overrides, _) = layers(&base);
    let text = overrides.to_ron();
    assert!(text.starts_with("(\n    version: 2,"), "{text}");
    let back = OverrideSet::from_ron(&text).expect("reads");
    assert_eq!(back.to_ron(), text);
    assert_eq!(back, overrides.canonical());
    assert_eq!(back.files(), [DELTA, HELD]);
    // An older engine refuses it by version; this one refuses a newer one.
    assert!(OverrideSet::from_ron(&text.replacen("version: 2", "version: 3", 1)).is_err());
}
