//! The spline writer (PROC-20): splines from a generator written into a world, replacing only
//! what the writer wrote and nobody has changed since.

use euc_math::{DVec3, WorldPos};
use euc_terrain::{
    LaneDesc, LaneDirection, LaneKind, RoadProfile, SplineKind, SplinePoint, SplineRoad,
    TerrainLayerId,
};
use euc_terrain_cook::{
    spline_hash, KeptSpline, KeptSplineBecause, SourceWriteRecord, SplineWriteReport,
    TerrainSplineWriter, WrittenCell,
};
use euc_world::CellId;

/// A straight road from `(x, 0, 0)` to `(x, 0, len)`.
fn road(id: u32, x: f64, len: f64) -> SplineRoad {
    let point = |z: f64| SplinePoint {
        pos: WorldPos(DVec3::new(x, 1.0, z)),
        width_m: 8.0,
        bank_rad: 0.0,
    };
    SplineRoad {
        id,
        kind: SplineKind::Road,
        points: vec![point(0.0), point(len * 0.5), point(len)],
        profile: RoadProfile::flat(0.02),
        lanes: vec![LaneDesc {
            offset_m: 2.0,
            width_m: 3.5,
            direction: LaneDirection::Forward,
            speed_limit_mps: 20.0,
            kind: LaneKind::Car,
        }],
        surface_layer: TerrainLayerId(1),
        shoulder_layer: Some(TerrainLayerId(2)),
        flatten_falloff_m: 6.0,
        priority: 0,
    }
}

fn writer(splines: &[(&str, SplineRoad)]) -> TerrainSplineWriter {
    splines.iter().fold(
        TerrainSplineWriter::new("zone_a").expect("name"),
        |w, (key, spline)| w.spline(key, spline.clone()).expect("spline"),
    )
}

fn ids(splines: &[SplineRoad]) -> Vec<u32> {
    splines.iter().map(|s| s.id).collect()
}

#[test]
fn a_first_write_adds_every_spline_under_new_ids() {
    // Hand splines 3 and 9: new ids start at 10, in key order.
    let hand = vec![road(3, -50.0, 40.0), road(9, -80.0, 40.0)];
    let w = writer(&[
        ("roads/b", road(0, 20.0, 60.0)),
        ("roads/a", road(77, 0.0, 50.0)),
    ]);
    assert_eq!(w.len(), 2);
    let out = w.write(&hand, None).expect("writes");
    assert_eq!(ids(&out.splines), vec![3, 9, 10, 11]);
    assert_eq!(out.splines[0], hand[0]);
    assert_eq!(out.splines[1], hand[1]);
    let mut a = road(10, 0.0, 50.0);
    a.id = 10;
    assert_eq!(out.splines[2], a);
    assert_eq!(out.splines[3].points, road(0, 20.0, 60.0).points);
    assert_eq!(
        out.report,
        SplineWriteReport {
            added: vec![10, 11],
            ..SplineWriteReport::default()
        }
    );
    let keys: Vec<(&str, u32)> = out
        .record
        .splines
        .iter()
        .map(|s| (s.key.as_str(), s.id))
        .collect();
    assert_eq!(keys, vec![("roads/a", 10), ("roads/b", 11)]);
    assert_eq!(out.record.splines[0].hash, spline_hash(&out.splines[2]));
    assert_eq!(out.record.source, "zone_a");

    // An empty world starts at 0.
    let out = writer(&[("k", road(5, 0.0, 10.0))])
        .write(&[], None)
        .expect("writes");
    assert_eq!(ids(&out.splines), vec![0]);
}

#[test]
fn a_rewrite_replaces_only_what_it_wrote_and_keeps_hand_edits() {
    let hand = road(1, -60.0, 30.0);
    let first = writer(&[("a", road(0, 0.0, 50.0)), ("b", road(0, 20.0, 50.0))])
        .write(std::slice::from_ref(&hand), None)
        .expect("writes");
    assert_eq!(ids(&first.splines), vec![1, 2, 3]);

    // A person moves road "a" (id 2) and edits the hand spline.
    let mut world = first.splines.clone();
    world[1].points[1].pos.0.x += 3.0;
    let moved = world[1].clone();
    world[0].priority = 5;
    let edited_hand = world[0].clone();

    // The generator now makes both roads longer.
    let w = writer(&[("a", road(0, 0.0, 70.0)), ("b", road(0, 20.0, 70.0))]);
    let second = w.write(&world, Some(&first.record)).expect("writes");
    assert_eq!(ids(&second.splines), vec![1, 2, 3]);
    assert_eq!(
        second.splines[0], edited_hand,
        "hand splines are never touched"
    );
    assert_eq!(second.splines[1], moved, "a moved road is kept");
    let mut b = road(3, 20.0, 70.0);
    b.id = 3;
    assert_eq!(
        second.splines[2], b,
        "an untouched road is replaced under its id"
    );
    assert_eq!(
        second.report,
        SplineWriteReport {
            replaced: vec![3],
            kept: vec![KeptSpline {
                key: "a".into(),
                id: 2,
                because: KeptSplineBecause::Edited
            }],
            ..SplineWriteReport::default()
        }
    );
    // The record keeps the old hash, so the moved road stays kept on the next write too.
    assert_eq!(second.record.splines[0], first.record.splines[0]);
    let third = w
        .write(&second.splines, Some(&second.record))
        .expect("writes");
    assert_eq!(third.splines[1], moved);
    assert_eq!(third.report.kept.len(), 1);
    assert_eq!(third.report.unchanged, vec![3]);
}

#[test]
fn a_deleted_spline_stays_deleted_and_a_gone_one_is_removed() {
    let first = writer(&[
        ("a", road(0, 0.0, 50.0)),
        ("b", road(0, 20.0, 50.0)),
        ("c", road(0, 40.0, 50.0)),
    ])
    .write(&[], None)
    .expect("writes");
    assert_eq!(ids(&first.splines), vec![0, 1, 2]);

    // A person deletes "a" (0) and edits "c" (2); the generator stops making "b" and "c".
    let mut world: Vec<SplineRoad> = first.splines[1..].to_vec();
    world[1].flatten_falloff_m = 9.0;
    let edited_c = world[1].clone();
    let w = writer(&[("a", road(0, 0.0, 60.0))]);
    let second = w.write(&world, Some(&first.record)).expect("writes");
    assert_eq!(
        second.splines,
        vec![edited_c],
        "only the edited road is left"
    );
    assert_eq!(second.report.removed, vec![1]);
    assert_eq!(
        second.report.kept,
        vec![
            KeptSpline {
                key: "a".into(),
                id: 0,
                because: KeptSplineBecause::Deleted
            },
            KeptSpline {
                key: "c".into(),
                id: 2,
                because: KeptSplineBecause::Edited
            },
        ]
    );
    let owned: Vec<&str> = second
        .record
        .splines
        .iter()
        .map(|s| s.key.as_str())
        .collect();
    assert_eq!(owned, vec!["a", "c"], "\"b\" is no longer owned");

    // Once the generator stops making "a" too, its entry goes; the edited "c" stays kept.
    let third = TerrainSplineWriter::new("zone_a")
        .expect("name")
        .write(&second.splines, Some(&second.record))
        .expect("writes");
    let owned: Vec<&str> = third
        .record
        .splines
        .iter()
        .map(|s| s.key.as_str())
        .collect();
    assert_eq!(owned, vec!["c"]);
    assert_eq!(third.splines, second.splines);
}

#[test]
fn ids_skip_every_id_in_use_and_survive_a_rewrite() {
    let first = writer(&[("a", road(0, 0.0, 50.0)), ("b", road(0, 20.0, 50.0))])
        .write(&[road(4, -40.0, 20.0)], None)
        .expect("writes");
    assert_eq!(ids(&first.splines), vec![4, 5, 6]);
    // "b" (6) is deleted; a new key "aa" sorts between "a" and "b" but takes 7, never 6.
    let world: Vec<SplineRoad> = first.splines[..2].to_vec();
    let second = writer(&[
        ("a", road(0, 0.0, 55.0)),
        ("aa", road(0, 10.0, 55.0)),
        ("b", road(0, 20.0, 55.0)),
    ])
    .write(&world, Some(&first.record))
    .expect("writes");
    assert_eq!(ids(&second.splines), vec![4, 5, 7]);
    assert_eq!(second.report.replaced, vec![5]);
    assert_eq!(second.report.added, vec![7]);
    let keys: Vec<(&str, u32)> = second
        .record
        .splines
        .iter()
        .map(|s| (s.key.as_str(), s.id))
        .collect();
    assert_eq!(keys, vec![("a", 5), ("aa", 7), ("b", 6)]);
}

#[test]
fn a_write_is_the_same_twice_and_a_second_write_is_unchanged() {
    let w = writer(&[
        ("x/2", road(0, 30.0, 40.0)),
        ("x/1", road(0, 10.0, 40.0)),
        ("x/3", road(0, 50.0, 40.0)),
    ]);
    let hand = [road(0, -30.0, 40.0)];
    let one = w.write(&hand, None).expect("writes");
    let two = w.write(&hand, None).expect("writes");
    assert_eq!(one.splines, two.splines);
    assert_eq!(one.record.to_ron(), two.record.to_ron());
    let again = w.write(&one.splines, Some(&one.record)).expect("writes");
    assert_eq!(again.splines, one.splines);
    assert_eq!(again.record, one.record);
    assert_eq!(
        again.report,
        SplineWriteReport {
            unchanged: vec![1, 2, 3],
            ..SplineWriteReport::default()
        }
    );
}

#[test]
fn splines_and_cells_share_one_record_and_old_records_read_as_before() {
    // A record without splines has PROC-21's text.
    let mut record = SourceWriteRecord::empty("zone_a");
    record.cells.push(WrittenCell {
        cell: CellId::new(0, 1, 2, 0).expect("cell"),
        heights: Some("ab".repeat(32)),
        layers: vec![(TerrainLayerId(3), "cd".repeat(32))],
    });
    let text = record.to_ron();
    assert!(!text.contains("splines"), "{text}");
    assert_eq!(SourceWriteRecord::from_ron(&text).expect("reads"), record);

    // Writing splines keeps the cells; the text round trips.
    let out = writer(&[("a", road(0, 0.0, 30.0))])
        .write(&[], Some(&record))
        .expect("writes");
    assert_eq!(out.record.cells, record.cells);
    let text = out.record.to_ron();
    assert!(text.contains("splines: ["), "{text}");
    assert_eq!(
        SourceWriteRecord::from_ron(&text).expect("reads"),
        out.record
    );
    assert_eq!(
        SourceWriteRecord::from_ron(&text).expect("reads").to_ron(),
        text
    );
}

#[test]
fn bad_keys_splines_and_records_are_refused() {
    let w = TerrainSplineWriter::new("zone_a").expect("name");
    assert!(TerrainSplineWriter::new("").is_err());
    assert!(TerrainSplineWriter::new("a\"b").is_err());
    assert!(w.clone().spline("", road(0, 0.0, 10.0)).is_err());
    assert!(w.clone().spline("a b", road(0, 0.0, 10.0)).is_err());
    assert!(w
        .clone()
        .spline(&"k".repeat(257), road(0, 0.0, 10.0))
        .is_err());
    let one = w.clone().spline("k", road(0, 0.0, 10.0)).expect("spline");
    assert!(one.clone().spline("k", road(0, 5.0, 10.0)).is_err());
    let mut short = road(0, 0.0, 10.0);
    short.points.truncate(1);
    assert!(w.clone().spline("s", short).is_err());

    // Repeated world ids and another writer's record.
    assert!(one
        .write(&[road(2, 0.0, 5.0), road(2, 9.0, 5.0)], None)
        .is_err());
    assert!(one
        .write(&[], Some(&SourceWriteRecord::empty("zone_b")))
        .is_err());
    // No id left to give.
    assert!(one.write(&[road(u32::MAX, 0.0, 5.0)], None).is_err());

    // Records: repeated or unordered keys, repeated ids, bad hashes, bad keys.
    let hash = "0".repeat(64);
    let record = |splines: &str| {
        format!("(version: 1, source: \"zone_a\", cells: [], splines: [{splines}])")
    };
    let entry =
        |key: &str, id: u32, hash: &str| format!("(key: \"{key}\", id: {id}, hash: \"{hash}\"),");
    let good = record(&(entry("a", 1, &hash) + &entry("b", 2, &hash)));
    assert_eq!(
        SourceWriteRecord::from_ron(&good)
            .expect("reads")
            .splines
            .len(),
        2
    );
    for bad in [
        record(&(entry("b", 1, &hash) + &entry("a", 2, &hash))),
        record(&(entry("a", 1, &hash) + &entry("a", 2, &hash))),
        record(&(entry("a", 1, &hash) + &entry("b", 1, &hash))),
        record(&entry("a", 1, "xyz")),
        record(&entry("a", 1, &"A".repeat(64))),
        record(&entry("", 1, &hash)),
        record(&entry("a b", 1, &hash)),
    ] {
        assert!(SourceWriteRecord::from_ron(&bad).is_err(), "{bad}");
    }
}
