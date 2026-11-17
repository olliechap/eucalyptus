//! WPART-11, cook side: cooked levels and instance lists are written one way, read back, and
//! checked as the running world will expand them.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_reflect::{Patch, PatchOp, Path, Value};
use euc_world::{
    derive_instance_guid, InstanceList, InstanceTransform, LevelPayload, WorldError,
    INSTANCE_LIST_MAGIC, LEVEL_MAGIC, MAX_INSTANCE_DEPTH,
};
use euc_world_cook::{
    check_instances, EntityPayloadError, InstanceDesc, InstanceError, InstanceListBuilder,
    InstanceOverride, LevelBuilder,
};

const HUT: AssetId = AssetId(0x1001);
const CAMP: AssetId = AssetId(0x1002);

fn number(value: i32) -> Value {
    Value::Struct {
        name: "Prop".to_string(),
        fields: vec![("serial".to_string(), Value::I32(value))],
    }
}

fn set_serial(value: i32) -> Patch {
    Patch::new(vec![PatchOp::Set {
        path: Path::root().field("serial"),
        value: Value::I32(value),
    }])
}

fn at(x: f64, z: f64) -> InstanceTransform {
    InstanceTransform::at(WorldPos(DVec3::new(x, 0.0, z)))
}

fn instance(guid: u64, level: AssetId, transform: InstanceTransform) -> InstanceDesc {
    InstanceDesc {
        guid,
        level,
        transform,
        overrides: Vec::new(),
    }
}

/// A hut: three props with local guids 1 to 3.
fn hut() -> Vec<u8> {
    let mut level = LevelBuilder::new();
    for local in 1..=3u64 {
        level
            .entities
            .add_value(local, "test.Prop", &number(local as i32));
    }
    level.finish().unwrap()
}

/// A camp: one prop (local guid 1) and two huts (local guids 10 and 11).
fn camp() -> Vec<u8> {
    let mut level = LevelBuilder::new();
    level.entities.add_value(1, "test.Prop", &number(100));
    level.instances.add(instance(10, HUT, at(5.0, 0.0)));
    level.instances.add(instance(11, HUT, at(-5.0, 0.0)));
    level.finish().unwrap()
}

fn levels() -> BTreeMap<AssetId, Vec<u8>> {
    BTreeMap::from([(HUT, hut()), (CAMP, camp())])
}

#[test]
fn a_level_and_a_list_read_back_what_was_written() {
    let bytes = camp();
    assert_eq!(bytes[..4], LEVEL_MAGIC);
    let level = LevelPayload::parse(&bytes).unwrap();
    assert_eq!(level.entities().len(), 1);
    assert_eq!(level.entities().guid(0), Some(1));
    assert_eq!(level.instances().len(), 2);
    assert!(!level.instances().is_empty());
    let first = level.instances().get(0).unwrap();
    assert_eq!((first.guid, first.level), (10, HUT));
    assert_eq!(first.transform, at(5.0, 0.0));
    assert_eq!(first.override_count(), 0);
    assert!(level.instances().get(2).is_none());

    let turned = InstanceTransform {
        position: WorldPos(DVec3::new(1.5e6, -20.25, 3.0)),
        rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.75),
        scale: 2.5,
    };
    let mut list = InstanceListBuilder::new();
    list.add(InstanceDesc {
        guid: 0xAB,
        level: CAMP,
        transform: turned,
        overrides: vec![
            InstanceOverride {
                path: vec![10, 2],
                type_path: "test.Prop".to_string(),
                patch: set_serial(77),
            },
            InstanceOverride {
                path: vec![1],
                type_path: "test.Prop".to_string(),
                patch: set_serial(55),
            },
        ],
    });
    list.add(instance(0x05, HUT, at(1.0, 2.0)));
    assert_eq!(list.len(), 2);
    assert!(!list.is_empty());
    assert_eq!(list.levels().into_iter().collect::<Vec<_>>(), [HUT, CAMP]);
    let bytes = list.finish().unwrap();
    assert_eq!(bytes[..4], INSTANCE_LIST_MAGIC);
    let parsed = InstanceList::parse(&bytes).unwrap();
    let records: Vec<_> = parsed.iter().collect();
    assert_eq!(records.len(), 2);
    // Ascending by guid.
    assert_eq!(records[0].guid, 0x05);
    assert_eq!(records[1].guid, 0xAB);
    assert_eq!(records[1].transform, turned);
    let overrides: Vec<_> = records[1].overrides().collect();
    assert_eq!(overrides.len(), 2);
    // Ascending by path: [1] before [10, 2].
    assert_eq!(overrides[0].path().collect::<Vec<_>>(), [1]);
    assert_eq!(overrides[1].path().collect::<Vec<_>>(), [10, 2]);
    assert_eq!(overrides[1].type_path, "test.Prop");
    let patch = Patch::from_value(&euc_reflect::from_binary(overrides[1].patch).unwrap()).unwrap();
    assert_eq!(patch, set_serial(77));

    // An empty list and an empty level are the headers alone.
    let empty = InstanceListBuilder::new().finish().unwrap();
    assert_eq!(empty.len(), 16);
    assert!(InstanceList::parse(&empty).unwrap().is_empty());
    let empty = LevelBuilder::new().finish().unwrap();
    assert_eq!(empty.len(), 24 + 16);
    assert!(LevelPayload::parse(&empty).unwrap().entities().is_empty());
}

#[test]
fn the_bytes_do_not_depend_on_the_order_of_the_cook() {
    let descs: Vec<InstanceDesc> = (1..30u64)
        .map(|g| InstanceDesc {
            guid: g * 13,
            level: if g % 2 == 0 { HUT } else { CAMP },
            transform: at(g as f64, -(g as f64)),
            overrides: (1..=(g % 4))
                .map(|o| InstanceOverride {
                    path: vec![o, g],
                    type_path: format!("test.C{}", o % 2),
                    patch: set_serial((g * o) as i32),
                })
                .collect(),
        })
        .collect();
    let mut forward = LevelBuilder::new();
    let mut backward = LevelBuilder::new();
    for desc in &descs {
        forward.instances.add(desc.clone());
        forward
            .entities
            .add_value(desc.guid, "test.Prop", &number(1));
    }
    for desc in descs.iter().rev() {
        let mut reversed = desc.clone();
        reversed.overrides.reverse();
        backward
            .entities
            .add_value(desc.guid, "test.Prop", &number(1));
        backward.instances.add(reversed.clone());
        // Adding the same instance twice is fine.
        backward.instances.add(reversed);
    }
    assert_eq!(forward.finish().unwrap(), backward.finish().unwrap());
    assert_eq!(
        forward.instances.finish().unwrap(),
        backward.instances.finish().unwrap()
    );
}

#[test]
fn bad_instances_are_refused_by_the_writer() {
    let refuse = |desc: InstanceDesc| {
        let mut list = InstanceListBuilder::new();
        list.add(desc);
        list.finish().unwrap_err()
    };
    assert_eq!(
        refuse(instance(0, HUT, at(0.0, 0.0))),
        InstanceError::ZeroGuid
    );
    assert_eq!(
        refuse(instance(4, AssetId::NONE, at(0.0, 0.0))),
        InstanceError::NoLevel(4)
    );
    for (transform, word) in [
        (at(f64::NAN, 0.0), "position"),
        (
            InstanceTransform {
                rotation: Quat {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 2.0,
                },
                ..at(0.0, 0.0)
            },
            "rotation",
        ),
        (
            InstanceTransform {
                scale: 0.0,
                ..at(0.0, 0.0)
            },
            "scale",
        ),
        (
            InstanceTransform {
                scale: f32::INFINITY,
                ..at(0.0, 0.0)
            },
            "scale",
        ),
    ] {
        match refuse(instance(4, HUT, transform)) {
            InstanceError::BadTransform { guid: 4, problem } => {
                assert!(problem.contains(word), "{problem}")
            }
            other => panic!("{other:?}"),
        }
    }
    let with = |path: Vec<u64>, type_path: &str| InstanceDesc {
        overrides: vec![InstanceOverride {
            path,
            type_path: type_path.to_string(),
            patch: set_serial(1),
        }],
        ..instance(4, HUT, at(0.0, 0.0))
    };
    for path in [
        vec![],
        vec![1, 0],
        vec![1; usize::from(MAX_INSTANCE_DEPTH) + 1],
    ] {
        assert_eq!(
            refuse(with(path, "test.Prop")),
            InstanceError::BadOverridePath { guid: 4 }
        );
    }
    assert_eq!(
        refuse(with(vec![1], "")),
        InstanceError::EmptyTypePath { guid: 4 }
    );
    let mut twice = with(vec![1], "test.Prop");
    twice.overrides.push(InstanceOverride {
        path: vec![1],
        type_path: "test.Prop".to_string(),
        patch: set_serial(2),
    });
    assert_eq!(
        refuse(twice),
        InstanceError::OverrideConflict {
            guid: 4,
            type_path: "test.Prop".to_string()
        }
    );

    // The same guid with different values, whatever order they come in.
    let mut list = InstanceListBuilder::new();
    list.add(instance(9, HUT, at(0.0, 0.0)));
    list.add(instance(7, HUT, at(0.0, 0.0)));
    list.add(instance(9, HUT, at(1.0, 0.0)));
    list.add(instance(7, CAMP, at(0.0, 0.0)));
    assert_eq!(
        list.finish().unwrap_err(),
        InstanceError::InstanceConflict(7)
    );

    // A level's entities are checked as an entity payload is.
    let mut level = LevelBuilder::new();
    level.entities.add_entity(0);
    assert_eq!(
        level.finish().unwrap_err(),
        InstanceError::Entities(EntityPayloadError::ZeroGuid)
    );
}

#[test]
fn damaged_bytes_never_panic_the_readers() {
    let mut list = InstanceListBuilder::new();
    list.add(InstanceDesc {
        overrides: vec![InstanceOverride {
            path: vec![10, 2],
            type_path: "test.Prop".to_string(),
            patch: set_serial(3),
        }],
        ..instance(3, CAMP, at(1.0, 1.0))
    });
    list.add(instance(8, HUT, at(2.0, 2.0)));
    let list = list.finish().unwrap();
    let level = camp();

    // Every truncation is refused.
    for cut in 0..list.len() {
        assert!(
            InstanceList::parse(&list[..cut]).is_err(),
            "list cut at {cut}"
        );
    }
    for cut in 0..level.len() {
        assert!(
            LevelPayload::parse(&level[..cut]).is_err(),
            "level cut at {cut}"
        );
    }
    // Trailing bytes too.
    let mut longer = list.clone();
    longer.push(0);
    assert!(InstanceList::parse(&longer).is_err());

    // Any single byte changed: read or refused, never a panic, and what reads can be walked.
    let mut rng = Rng::stream(0x1157_0001, StreamId(1));
    for round in 0..20_000 {
        let source = if round % 2 == 0 { &list } else { &level };
        let mut bytes = source.clone();
        for _ in 0..rng.range_u32(1..4) {
            let at = rng.range_u32(0..bytes.len() as u32) as usize;
            bytes[at] = rng.next_u32() as u8;
        }
        if round % 2 == 0 {
            if let Ok(parsed) = InstanceList::parse(&bytes) {
                for record in parsed.iter() {
                    assert_eq!(record.overrides().count(), record.override_count());
                }
            }
        } else if let Ok(parsed) = LevelPayload::parse(&bytes) {
            for index in 0..parsed.entities().len() {
                let _ = parsed.entities().components(index).count();
            }
            for record in parsed.instances().iter() {
                let _ = record.overrides().count();
            }
        }
    }
    assert!(InstanceList::parse(b"MLVL").is_err());
    assert!(LevelPayload::parse(&list).is_err());
    assert!(InstanceList::parse(&level).is_err());
}

#[test]
fn check_instances_lists_what_the_world_will_hold() {
    let mut list = InstanceListBuilder::new();
    list.add(InstanceDesc {
        overrides: vec![
            // A prop of the camp itself, and a prop of the hut nested as local instance 11.
            InstanceOverride {
                path: vec![1],
                type_path: "test.Prop".to_string(),
                patch: set_serial(5),
            },
            InstanceOverride {
                path: vec![11, 3],
                type_path: "test.Prop".to_string(),
                patch: set_serial(6),
            },
        ],
        ..instance(0x500, CAMP, at(100.0, 100.0))
    });
    list.add(instance(0x600, HUT, at(0.0, 0.0)));
    let bytes = list.finish().unwrap();
    let check = check_instances(&bytes, &levels(), &[1, 2, 3]).unwrap();

    // Two instances in the cell, and the camp's two nested huts with derived guids.
    let hut_a = derive_instance_guid(0x500, 10);
    let hut_b = derive_instance_guid(0x500, 11);
    let mut instances = vec![0x500, 0x600, hut_a, hut_b];
    instances.sort_unstable();
    assert_eq!(check.instance_guids, instances);
    // 1 camp prop + 2 × 3 nested hut props + 3 props of the hut placed directly.
    let mut entities = vec![derive_instance_guid(0x500, 1)];
    for hut in [hut_a, hut_b, 0x600] {
        for local in 1..=3 {
            entities.push(derive_instance_guid(hut, local));
        }
    }
    entities.sort_unstable();
    assert_eq!(check.entity_guids, entities);
    assert_eq!(check.entity_guids.len(), 10);
    // No derived guid is a level's local guid, or another's.
    let mut all = check.entity_guids.clone();
    all.dedup();
    assert_eq!(all.len(), 10);
    assert!(all.iter().all(|guid| *guid > 3));
    assert_eq!(check.levels.into_iter().collect::<Vec<_>>(), [HUT, CAMP]);
}

#[test]
fn check_instances_refuses_what_would_not_expand_cleanly() {
    let one = |desc: InstanceDesc| {
        let mut list = InstanceListBuilder::new();
        list.add(desc);
        list.finish().unwrap()
    };
    let camp_at = one(instance(0x500, CAMP, at(0.0, 0.0)));

    // A level that is not there, directly or nested.
    let only_camp = BTreeMap::from([(CAMP, camp())]);
    assert!(matches!(
        check_instances(&camp_at, &only_camp, &[]),
        Err(InstanceError::Expansion(WorldError::BadInstances(text))) if text.contains("not among")
    ));
    // A level that does not read.
    let broken = BTreeMap::from([(CAMP, camp()), (HUT, b"junk".to_vec())]);
    assert!(matches!(
        check_instances(&camp_at, &broken, &[]),
        Err(InstanceError::Expansion(WorldError::BadInstances(_)))
    ));

    // A placed object that has the guid of the instance, or of one of its entities.
    assert_eq!(
        check_instances(&camp_at, &levels(), &[0x500]),
        Err(InstanceError::DuplicateGuid(0x500))
    );
    let prop = derive_instance_guid(0x500, 1);
    assert_eq!(
        check_instances(&camp_at, &levels(), &[7, prop]),
        Err(InstanceError::DuplicateGuid(prop))
    );

    // An override that names nothing: a wrong entity, a wrong component, a wrong nesting.
    for (path, type_path) in [
        (vec![2], "test.Prop"),
        (vec![1], "test.Other"),
        (vec![12, 1], "test.Prop"),
    ] {
        let list = one(InstanceDesc {
            overrides: vec![InstanceOverride {
                path,
                type_path: type_path.to_string(),
                patch: set_serial(1),
            }],
            ..instance(0x500, CAMP, at(0.0, 0.0))
        });
        assert!(matches!(
            check_instances(&list, &levels(), &[]),
            Err(InstanceError::UnusedOverride { .. })
        ));
    }

    // Nesting: a chain of levels four deep is fine, five is refused, and so is a level
    // that places itself.
    let chain = |depth: u128| {
        let mut all = BTreeMap::new();
        for d in 1..=depth {
            let mut level = LevelBuilder::new();
            level.entities.add_value(1, "test.Prop", &number(d as i32));
            if d < depth {
                level
                    .instances
                    .add(instance(9, AssetId(0x2000 + d + 1), at(1.0, 0.0)));
            }
            all.insert(AssetId(0x2000 + d), level.finish().unwrap());
        }
        all
    };
    let top = one(instance(0x700, AssetId(0x2001), at(0.0, 0.0)));
    let four = check_instances(&top, &chain(4), &[]).unwrap();
    assert_eq!(four.instance_guids.len(), 4);
    assert_eq!(four.entity_guids.len(), 4);
    let deepest = derive_instance_guid(derive_instance_guid(derive_instance_guid(0x700, 9), 9), 9);
    assert!(four.instance_guids.contains(&deepest));
    assert!(four
        .entity_guids
        .contains(&derive_instance_guid(deepest, 1)));
    assert_eq!(
        check_instances(&top, &chain(5), &[]),
        Err(InstanceError::Expansion(WorldError::InstanceDepth(
            MAX_INSTANCE_DEPTH
        )))
    );
    let mut selfish = LevelBuilder::new();
    selfish
        .instances
        .add(instance(1, AssetId(0x3000), at(0.0, 0.0)));
    let loops = BTreeMap::from([(AssetId(0x3000), selfish.finish().unwrap())]);
    assert_eq!(
        check_instances(
            &one(instance(5, AssetId(0x3000), at(0.0, 0.0))),
            &loops,
            &[]
        ),
        Err(InstanceError::Expansion(WorldError::InstanceDepth(
            MAX_INSTANCE_DEPTH
        )))
    );
    assert!(matches!(
        check_instances(b"nope", &levels(), &[]),
        Err(InstanceError::Unreadable(_))
    ));
}
