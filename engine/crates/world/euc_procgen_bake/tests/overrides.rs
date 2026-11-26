//! PROC-10's gate: hand overrides survive a re-bake, and the ones that no longer fit are
//! reported, never applied to a guess.

mod common;

use std::collections::BTreeSet;

use common::*;
use euc_procgen::{ParamValue, PinRef};
use euc_procgen_bake::{
    BakeError, BakeResult, BakeSpec, BakedElements, BakedPlacement, BakedSet, Baker, ElementId,
    Issue, LockedElement, OverrideSet, Patch, PatchOp,
};

fn bake(spec: &BakeSpec, graph: &euc_procgen::ProcGraph, overrides: &OverrideSet) -> BakeResult {
    let runner = runner("overrides", 3);
    let registry = registry();
    Baker::new(&runner, &registry)
        .bake(spec, graph, overrides)
        .expect("bakes")
}

fn set(result: &BakeResult, file: &str) -> BakedSet {
    let bytes = &result.file(file).expect("baked").bytes;
    BakedSet::from_ron(std::str::from_utf8(bytes).expect("text")).expect("reads")
}

fn trees(result: &BakeResult) -> Vec<BakedPlacement> {
    match set(result, "trees.procset.ron").elements {
        BakedElements::Placements(items) => items,
        other => panic!("trees are placements, not {}", other.kind()),
    }
}

fn find(items: &[BakedPlacement], id: ElementId) -> Option<&BakedPlacement> {
    items.iter().find(|p| p.id == id)
}

fn ids(items: &[BakedPlacement]) -> BTreeSet<ElementId> {
    items.iter().map(|p| p.id).collect()
}

fn trees_pin() -> PinRef {
    pin(PLACE, "placements")
}

fn patch(item: &BakedPlacement, op: PatchOp) -> Patch {
    Patch {
        pin: trees_pin(),
        element: item.id,
        at: item.pos,
        op,
    }
}

fn reseeded() -> BakeSpec {
    BakeSpec {
        seed: spec().seed + 1,
        ..spec()
    }
}

fn half_density() -> BakeSpec {
    let mut spec = spec();
    spec.exposed.set("density", ParamValue::Float(0.5));
    spec
}

#[test]
fn overrides_survive_a_rebake() {
    let graph = graph();
    let none = OverrideSet::empty("test_zone");
    let base = trees(&bake(&spec(), &graph, &none));
    let other_seed = trees(&bake(&reseeded(), &graph, &none));
    let thinner = trees(&bake(&half_density(), &graph, &none));
    // Elements every one of the three bakes makes.
    let everywhere: Vec<&BakedPlacement> = base
        .iter()
        .filter(|p| ids(&other_seed).contains(&p.id) && ids(&thinner).contains(&p.id))
        .collect();
    assert!(
        everywhere.len() >= 8,
        "only {} shared elements",
        everywhere.len()
    );
    let (moved, deleted, replaced, locked) =
        (everywhere[0], everywhere[2], everywhere[4], everywhere[6]);

    let target = [moved.pos[0] + 1.5, 3.25, moved.pos[2] - 0.75];
    let lock_value = BakedPlacement {
        template: "statue".into(),
        scale: 3.0,
        pos: [locked.pos[0], locked.pos[1] + 0.5, locked.pos[2]],
        ..locked.clone()
    };
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.upsert(patch(
        moved,
        PatchOp::Move {
            pos: target,
            yaw: Some(1.25),
            scale: None,
        },
    ));
    overrides.upsert(patch(deleted, PatchOp::Delete));
    overrides.upsert(patch(
        replaced,
        PatchOp::Replace {
            template: "birch".into(),
        },
    ));
    overrides.upsert(patch(
        locked,
        PatchOp::Lock(LockedElement::Placement(lock_value.clone())),
    ));
    // The file round-trips before it is used.
    let overrides = OverrideSet::from_ron(&overrides.to_ron()).expect("reads");

    for (what, spec, generated) in [
        ("the same inputs", spec(), &base),
        ("a reseed", reseeded(), &other_seed),
        ("a density change", half_density(), &thinner),
    ] {
        let result = bake(&spec, &graph, &overrides);
        let report = result.report();
        assert_eq!(report.applied, 4, "{what}: {:?}", report.issues);
        assert!(report.issues.is_empty(), "{what}: {:?}", report.issues);
        let out = trees(&result);
        let m = find(&out, moved.id).expect("the moved tree is there");
        assert_eq!(m.pos, target, "{what}");
        assert_eq!(m.yaw, 1.25, "{what}");
        assert_eq!(
            m.scale,
            find(generated, moved.id).expect("made").scale,
            "{what}"
        );
        assert!(
            find(&out, deleted.id).is_none(),
            "{what}: the deleted tree is gone"
        );
        let r = find(&out, replaced.id).expect("the replaced tree is there");
        assert_eq!(r.template, "birch", "{what}");
        assert_eq!(
            r.pos,
            find(generated, replaced.id).expect("made").pos,
            "{what}"
        );
        assert_eq!(find(&out, locked.id), Some(&lock_value), "{what}");
        // Nothing else changed: every other generated tree is there as generated.
        let touched = [moved.id, deleted.id, replaced.id, locked.id];
        for tree in generated.iter().filter(|t| !touched.contains(&t.id)) {
            assert_eq!(find(&out, tree.id), Some(tree), "{what}");
        }
        assert_eq!(out.len(), generated.len() - 1, "{what}");
        let output = result
            .manifest
            .outputs
            .iter()
            .find(|o| o.name == "trees")
            .expect("listed");
        assert_eq!(output.patched, 4);
        assert_eq!(output.elements, Some(out.len() as u64));
    }
}

#[test]
fn a_patch_whose_element_is_gone_is_an_orphan_with_the_nearest_suggestion() {
    let graph = graph();
    let none = OverrideSet::empty("test_zone");
    let base = trees(&bake(&spec(), &graph, &none));
    let thinner = trees(&bake(&half_density(), &graph, &none));
    let gone: Vec<&BakedPlacement> = base
        .iter()
        .filter(|p| !ids(&thinner).contains(&p.id))
        .collect();
    assert!(!gone.is_empty());
    let lost = gone[0];
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.upsert(patch(
        lost,
        PatchOp::Move {
            pos: lost.pos,
            yaw: Some(0.5),
            scale: None,
        },
    ));
    let result = bake(&half_density(), &graph, &overrides);
    let report = result.report();
    assert_eq!(report.applied, 0);
    assert_eq!(report.orphans().count(), 1);
    let issue = &report.issues[0];
    assert_eq!((issue.element, issue.op.as_str()), (lost.id, "move"));
    let Issue::Orphan {
        nearest: Some(nearest),
    } = &issue.issue
    else {
        panic!("an orphan with a suggestion, not {:?}", issue.issue);
    };
    // The suggestion is the nearest tree along the ground, ties to the lower id.
    let distance = |p: &BakedPlacement| {
        let (dx, dz) = (p.pos[0] - lost.pos[0], p.pos[2] - lost.pos[2]);
        (dx * dx + dz * dz).sqrt()
    };
    let best = thinner
        .iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)).then(a.id.cmp(&b.id)))
        .expect("trees");
    assert_eq!(nearest.element, best.id);
    assert_eq!(nearest.at, best.pos);
    assert_eq!(nearest.distance_m, distance(best));
    // The bake is otherwise the bake with no overrides.
    assert_eq!(trees(&result), thinner);
    // And the manifest written to disk says so.
    let text = std::str::from_utf8(&result.file("bake.manifest.ron").expect("there").bytes)
        .expect("text")
        .to_string();
    assert!(text.contains("Orphan"), "{text}");
}

#[test]
fn a_spacing_change_that_keeps_an_id_in_another_place_is_drifted_not_applied() {
    let none = OverrideSet::empty("test_zone");
    let base = trees(&bake(&spec(), &graph(), &none));
    let wider = trees(&bake(&spec(), &graph_with_spacing(5.0), &none));
    let ground = |a: [f64; 3], b: [f64; 3]| {
        let (dx, dz) = (a[0] - b[0], a[2] - b[2]);
        (dx * dx + dz * dz).sqrt()
    };
    // Ids both lattices use: near the origin they name nearby places, further out not.
    let shared: Vec<(&BakedPlacement, &BakedPlacement)> = base
        .iter()
        .filter_map(|a| find(&wider, a.id).map(|b| (a, b)))
        .collect();
    let far = shared
        .iter()
        .find(|(a, b)| ground(a.pos, b.pos) > 4.0)
        .expect("an id that names another place");
    let near = shared
        .iter()
        .find(|(a, b)| ground(a.pos, b.pos) <= 4.0)
        .expect("an id that names a nearby place");
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.upsert(patch(far.0, PatchOp::Delete));
    overrides.upsert(patch(near.0, PatchOp::Delete));
    let result = bake(&spec(), &graph_with_spacing(5.0), &overrides);
    let report = result.report();
    assert_eq!(report.applied, 1, "{:?}", report.issues);
    assert_eq!(report.issues.len(), 1);
    let Issue::Drifted {
        generated_at,
        distance_m,
        nearest,
    } = &report.issues[0].issue
    else {
        panic!("drifted, not {:?}", report.issues[0].issue);
    };
    assert_eq!(report.issues[0].element, far.0.id);
    assert_eq!(*generated_at, far.1.pos);
    assert_eq!(*distance_m, ground(far.0.pos, far.1.pos));
    // The suggestion is another element, never the drifted one.
    assert_ne!(nearest.as_ref().expect("a suggestion").element, far.0.id);
    let out = trees(&result);
    assert_eq!(
        find(&out, far.0.id),
        Some(far.1),
        "the drifted patch was not applied"
    );
    assert!(find(&out, near.0.id).is_none(), "the near one was");
}

#[test]
fn a_lock_keeps_an_element_generation_no_longer_makes() {
    let graph = graph();
    let none = OverrideSet::empty("test_zone");
    let base = trees(&bake(&spec(), &graph, &none));
    let thinner = trees(&bake(&half_density(), &graph, &none));
    let lost = base
        .iter()
        .find(|p| !ids(&thinner).contains(&p.id))
        .expect("one goes");
    let mut overrides = OverrideSet::empty("test_zone");
    overrides.upsert(patch(
        lost,
        PatchOp::Lock(LockedElement::Placement(lost.clone())),
    ));
    let result = bake(&half_density(), &graph, &overrides);
    let report = result.report();
    assert_eq!(report.applied, 1);
    assert_eq!(report.issues.len(), 1);
    assert_eq!(report.issues[0].issue, Issue::LockedOrphan);
    assert_eq!(report.orphans().count(), 0, "a held lock is not an orphan");
    let out = trees(&result);
    assert_eq!(find(&out, lost.id), Some(lost));
    assert_eq!(out.len(), thinner.len() + 1);
    // The file is still in canonical order: it reads back as the pin it was made from.
    let file = set(&result, "trees.procset.ron");
    assert_eq!(
        BakedSet::from_pin(&file.to_pin().expect("valid")).expect("set"),
        file
    );
}

#[test]
fn patches_of_the_wrong_kind_or_for_another_output_are_reported() {
    let graph = graph();
    let none = OverrideSet::empty("test_zone");
    let base = bake(&spec(), &graph, &none);
    let BakedElements::Points(points) = set(&base, "points.procset.ron").elements else {
        panic!("points");
    };
    let BakedElements::Splines(roads) = set(&base, "roads.procset.ron").elements else {
        panic!("splines");
    };
    let tree = &trees(&base)[0];
    let point = &points[0];
    let mut overrides = OverrideSet::empty("test_zone");
    let at_point = [point.x, 0.0, point.z];
    // A replace on a point: points have no template.
    overrides.upsert(Patch {
        pin: pin(SCATTER, "points"),
        element: point.id,
        at: at_point,
        op: PatchOp::Replace {
            template: "x".into(),
        },
    });
    // A move on a spline.
    overrides.upsert(Patch {
        pin: pin(LINES, "splines"),
        element: roads[0].id,
        at: roads[0].points[0].pos,
        op: PatchOp::Move {
            pos: [0.0; 3],
            yaw: None,
            scale: None,
        },
    });
    // A delete on a spline is fine.
    overrides.upsert(Patch {
        pin: pin(LINES, "splines"),
        element: roads[1].id,
        at: roads[1].points[0].pos,
        op: PatchOp::Delete,
    });
    // Any patch on a field.
    overrides.upsert(Patch {
        pin: pin(HEIGHT, "height"),
        element: ElementId(1),
        at: [0.0; 3],
        op: PatchOp::Delete,
    });
    // A pin the bake does not write.
    overrides.upsert(Patch {
        pin: pin(DENSITY, "mask"),
        element: ElementId(2),
        at: [0.0; 3],
        op: PatchOp::Delete,
    });
    // A move out of the region.
    overrides.upsert(patch(
        tree,
        PatchOp::Move {
            pos: [1000.0, 0.0, 0.0],
            yaw: None,
            scale: None,
        },
    ));
    let result = bake(&spec(), &graph, &overrides);
    let report = result.report();
    let issues: Vec<(PinRef, &Issue)> = report
        .issues
        .iter()
        .map(|i| (i.pin.clone(), &i.issue))
        .collect();
    assert_eq!(
        issues,
        [
            (pin(HEIGHT, "height"), &Issue::WrongKind),
            (pin(DENSITY, "mask"), &Issue::NoSuchOutput),
            (pin(SCATTER, "points"), &Issue::WrongKind),
            (pin(PLACE, "placements"), &Issue::OutsideRegion),
            (pin(LINES, "splines"), &Issue::WrongKind),
        ]
    );
    assert_eq!(report.applied, 1);
    let BakedElements::Splines(after) = set(&result, "roads.procset.ron").elements else {
        panic!("splines");
    };
    assert_eq!(after, roads[..1]);
    assert_eq!(trees(&result), trees(&base));
}

#[test]
fn a_bad_override_file_is_refused() {
    let runner = runner("bad_overrides", 1);
    let registry = registry();
    let baker = Baker::new(&runner, &registry);
    let other = OverrideSet::empty("another_zone");
    assert!(matches!(
        baker.bake(&spec(), &graph(), &other),
        Err(BakeError::Overrides(_))
    ));
    let delete = Patch {
        pin: trees_pin(),
        element: ElementId(9),
        at: [0.0; 3],
        op: PatchOp::Delete,
    };
    let mut twice = OverrideSet::empty("test_zone");
    twice.patches = vec![delete.clone(), delete.clone()];
    assert!(matches!(
        baker.bake(&spec(), &graph(), &twice),
        Err(BakeError::Overrides(_))
    ));
    assert!(OverrideSet::from_ron(&twice.to_ron()).is_err());
    let mut wrong_lock = OverrideSet::empty("test_zone");
    wrong_lock.patches = vec![Patch {
        op: PatchOp::Lock(LockedElement::Placement(BakedPlacement {
            id: ElementId(10),
            template: "x".into(),
            pos: [0.0; 3],
            yaw: 0.0,
            scale: 1.0,
            up: [0.0, 1.0, 0.0],
        })),
        ..delete.clone()
    }];
    assert!(wrong_lock.check().is_err());
    let mut bad_move = OverrideSet::empty("test_zone");
    bad_move.patches = vec![Patch {
        op: PatchOp::Move {
            pos: [f64::NAN, 0.0, 0.0],
            yaw: None,
            scale: None,
        },
        ..delete
    }];
    assert!(bad_move.check().is_err());
    assert!(OverrideSet::from_ron("(version: 1, bake: \"Bad Name\")").is_err());
    assert!(OverrideSet::from_ron("(version: 3, bake: \"zone\")").is_err());
}
