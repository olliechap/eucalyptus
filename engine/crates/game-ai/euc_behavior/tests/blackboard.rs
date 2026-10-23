//! Typed blackboards (BEH-02): a property test against a `BTreeMap` model, change bits once per
//! change, and layout checks.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_behavior::*;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};

fn layout() -> Arc<BbLayout> {
    let keys = [
        ("alert", BbType::Bool),
        ("ammo", BbType::I32),
        ("count", BbType::U32),
        ("distance", BbType::F32),
        ("heading", BbType::Vec3),
        ("goal", BbType::Pos),
        ("target", BbType::Entity),
    ];
    // Enough keys to need two words of change bits.
    let mut defs: Vec<BbKeyDef> = keys
        .iter()
        .map(|(n, t)| BbKeyDef {
            name: (*n).into(),
            ty: *t,
        })
        .collect();
    for i in 0..70 {
        defs.push(BbKeyDef {
            name: format!("extra{i}"),
            ty: BbType::F32,
        });
    }
    Arc::new(BbLayout::cook(&defs).unwrap())
}

fn random_value(ty: BbType, rng: &mut Rng, world: &mut World) -> BbDyn {
    // A few values per type, so repeats (no change) are common.
    let pick = rng.range_u32(0..3);
    match ty {
        BbType::Bool => BbDyn::Bool(pick == 1),
        BbType::I32 => BbDyn::I32(pick as i32 - 1),
        BbType::U32 => BbDyn::U32(pick * 7),
        BbType::F32 => BbDyn::F32(pick as f32 * 0.5),
        BbType::Vec3 => BbDyn::Vec3(Vec3::new(pick as f32, 0.0, -1.0)),
        BbType::Pos => BbDyn::Pos(WorldPos(DVec3::new(1e7 + f64::from(pick), 2.0, 3.0))),
        BbType::Entity => BbDyn::Entity((pick > 0).then(|| world.spawn())),
    }
}

#[test]
fn matches_a_btreemap_model() {
    let layout = layout();
    let mut world = World::new(WorldDesc::default());
    for seed in 0..32u64 {
        let mut rng = Rng::stream(seed, StreamId(2));
        let mut bb = Blackboard::new(layout.clone());
        let mut model: BTreeMap<u16, BbDyn> = (0..layout.len() as u16)
            .map(|i| (i, BbDyn::zero(layout.ty(i).unwrap())))
            .collect();
        let mut expected_changes: BTreeMap<u16, u32> = BTreeMap::new();
        let mut seen_changes: BTreeMap<u16, u32> = BTreeMap::new();
        for step in 0..400u64 {
            bb.begin_tick(step);
            let k = rng.range_u32(0..layout.len() as u32) as u16;
            match rng.range_u32(0..4) {
                0..=1 => {
                    let v = random_value(layout.ty(k).unwrap(), &mut rng, &mut world);
                    let changed = bb.set_dyn(k, v).unwrap();
                    let differs = model[&k] != v;
                    assert_eq!(changed, differs, "seed {seed} step {step}: key {k}");
                    if differs {
                        *expected_changes.entry(k).or_default() += 1;
                        model.insert(k, v);
                    }
                }
                2 => assert_eq!(bb.get_dyn(k), Some(model[&k])),
                _ => {
                    // An observer drains changes now and then; each change shows once.
                    for c in bb.take_changes().iter() {
                        *seen_changes.entry(c).or_default() += 1;
                    }
                }
            }
        }
        for c in bb.take_changes().iter() {
            *seen_changes.entry(c).or_default() += 1;
        }
        for (k, v) in &model {
            assert_eq!(bb.get_dyn(*k), Some(*v));
        }
        // A key that changed twice between drains reports once, so seen <= expected, and every
        // key that changed is seen.
        for (k, n) in &expected_changes {
            let s = seen_changes.get(k).copied().unwrap_or(0);
            assert!(s >= 1 && s <= *n, "key {k}: changed {n}, seen {s}");
        }
        assert!(seen_changes
            .keys()
            .all(|k| expected_changes.contains_key(k)));
        assert!(bb.take_changes().is_empty());
    }
}

#[test]
fn change_bits_fire_once_per_change() {
    let layout = layout();
    let mut bb = Blackboard::new(layout.clone());
    let ammo = layout.key::<i32>("ammo").unwrap();
    let extra = layout.key::<f32>("extra69").unwrap();
    bb.begin_tick(5);
    assert!(bb.set(ammo, 30));
    assert!(!bb.set(ammo, 30), "the same value is no change");
    assert!(bb.set(extra, 1.5));
    let c = bb.take_changes();
    assert!(c.contains(ammo.index()) && c.contains(extra.index()));
    assert_eq!(c.iter().count(), 2);
    assert!(bb.take_changes().is_empty(), "once");
    bb.begin_tick(9);
    bb.set(ammo, 29);
    assert!(bb.changed_since(9).contains(ammo.index()));
    assert!(!bb.changed_since(9).contains(extra.index()));
    assert!(bb.changed_since(5).contains(extra.index()));
    assert_eq!(bb.get(ammo), 29);
    // Typed keys check their type against the layout.
    assert!(layout.key::<bool>("ammo").is_err());
    assert!(layout.key::<i32>("missing").is_err());
}

#[test]
fn layouts_refuse_duplicates_and_pack_offsets() {
    let dup = [
        BbKeyDef {
            name: "a".into(),
            ty: BbType::F32,
        },
        BbKeyDef {
            name: "a".into(),
            ty: BbType::Bool,
        },
    ];
    assert!(BbLayout::cook(&dup).is_err());
    let l = layout();
    assert_eq!(l.size(), 1 + 4 + 4 + 4 + 12 + 24 + 8 + 70 * 4);
    let mut bb = Blackboard::new(l.clone());
    let goal = l.key::<WorldPos>("goal").unwrap();
    let far = WorldPos(DVec3::new(123_456_789.25, -4.0, 0.5));
    bb.set(goal, far);
    assert_eq!(bb.get(goal), far, "world positions keep f64 precision");
    let mut w = World::new(WorldDesc::default());
    let e = w.spawn();
    let target = l.key::<Option<euc_ecs::Entity>>("target").unwrap();
    assert_eq!(bb.get(target), None);
    bb.set(target, Some(e));
    assert_eq!(bb.get(target), Some(e));
}

#[test]
fn a_squad_blackboard_is_a_blackboard_on_the_squad() {
    let layout = layout();
    let mut w = World::new(WorldDesc::default());
    let squad = w.spawn();
    let mut bb = Blackboard::new(layout.clone());
    bb.set(layout.key::<bool>("alert").unwrap(), true);
    w.insert(squad, bb).unwrap();
    let read = w.get::<Blackboard>(squad).unwrap();
    assert!(read.get(layout.key::<bool>("alert").unwrap()));
}
