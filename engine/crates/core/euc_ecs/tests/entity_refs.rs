//! ECS-21: components holding `Entity` round-trip through world snapshots, and a restored world
//! hands out exactly the ids the live world would.

use euc_ecs::{Component, EcsError, Entity, World, WorldDesc};
use euc_reflect::{FromReflect, Reflect, Value};
use serde::{Deserialize, Serialize};

/// A reflected component holding entity references.
#[derive(Clone, Debug, PartialEq, Reflect)]
struct Target {
    of: Option<Entity>,
    pack: Vec<Entity>,
}
impl Component for Target {}

/// A serde component holding one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Leash(Entity);
impl Component for Leash {}

fn entity(index: u32, generation: u32) -> Entity {
    Entity::from_bits((u64::from(generation) << 32) | u64::from(index)).unwrap()
}

/// Strings that are not the canonical form, or name generation 0.
const NOT_CANONICAL: [&str; 7] = ["+3v1", "03v1", "3v01", "3v0", "3", "v1", "3v1 "];

#[test]
fn entity_serde_is_the_agent_id() {
    let e = entity(3, 1);
    assert_eq!(ron::to_string(&e).unwrap(), "\"3v1\"");
    assert_eq!(serde_json::to_string(&e).unwrap(), "\"3v1\"");
    assert_eq!(ron::from_str::<Entity>("\"3v1\"").unwrap(), e);
    assert_eq!(serde_json::from_str::<Entity>("\"3v1\"").unwrap(), e);
    let big = entity(u32::MAX, u32::MAX);
    assert_eq!(
        serde_json::from_str::<Entity>(&serde_json::to_string(&big).unwrap()).unwrap(),
        big
    );
    for text in NOT_CANONICAL {
        let err = serde_json::from_str::<Entity>(&serde_json::to_string(text).unwrap())
            .expect_err(text)
            .to_string();
        assert!(
            err.contains("Entity") && err.contains("<index>v<generation>"),
            "{err}"
        );
        assert!(
            ron::from_str::<Entity>(&format!("{text:?}")).is_err(),
            "{text}"
        );
    }
    assert!(
        serde_json::from_str::<Entity>("4294967299").is_err(),
        "a number is refused"
    );
    assert!(
        ron::from_str::<Entity>("4294967299").is_err(),
        "a number is refused"
    );
}

#[test]
fn entity_reflects_as_agent_id() {
    let e = entity(3, 1);
    assert_eq!(e.to_value(), Value::Str("3v1".into()));
    assert_eq!(Entity::type_info().name, "Entity");
    assert_eq!(e.type_name(), "Entity");
    assert_eq!(Entity::from_value(&Value::Str("3v1".into())).unwrap(), e);
    for text in NOT_CANONICAL {
        let err = Entity::from_value(&Value::Str(text.into()))
            .expect_err(text)
            .to_string();
        assert!(err.contains("Entity"), "{err}");
    }
    assert!(Entity::from_value(&Value::I64(4294967299)).is_err());
}

/// A world with entity references, a stale handle and despawns out of index order.
fn referencing_world() -> (World, Vec<Entity>) {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Target>();
    world.register_reflected::<Leash>("Leash");
    let ents: Vec<Entity> = (0..6).map(|_| world.spawn()).collect();
    let stale = ents[5];
    world
        .insert(
            ents[0],
            Target {
                of: Some(ents[1]),
                pack: vec![ents[2], stale, ents[1]],
            },
        )
        .unwrap();
    world
        .insert(
            ents[1],
            Target {
                of: None,
                pack: vec![],
            },
        )
        .unwrap();
    world.insert(ents[2], Leash(ents[0])).unwrap();
    world.insert(ents[3], Leash(stale)).unwrap();
    world.despawn(stale).unwrap();
    world.despawn(ents[4]).unwrap();
    (world, ents)
}

fn assert_same_refs(left: &World, right: &World, ents: &[Entity]) {
    for e in ents {
        assert_eq!(left.is_alive(*e), right.is_alive(*e), "{e:?}");
        assert_eq!(left.get::<Target>(*e), right.get::<Target>(*e), "{e:?}");
        assert_eq!(left.get::<Leash>(*e), right.get::<Leash>(*e), "{e:?}");
    }
}

fn fresh() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Target>();
    world.register_reflected::<Leash>("Leash");
    world
}

#[test]
fn entity_refs_survive_ron_and_msnp() {
    let (world, ents) = referencing_world();
    assert_eq!(
        world.get::<Leash>(ents[3]),
        Some(&Leash(ents[5])),
        "a stale handle is legal data"
    );
    let ron = world.snapshot_ron().unwrap();
    let msnp = world.snapshot_binary().unwrap();

    let mut from_ron = fresh();
    from_ron.restore_ron(&ron).unwrap();
    assert_same_refs(&world, &from_ron, &ents);
    assert_eq!(
        from_ron.snapshot_ron().unwrap(),
        ron,
        "a second snapshot gives the same bytes"
    );

    let mut from_msnp = fresh();
    from_msnp.restore_binary(&msnp).unwrap();
    assert_same_refs(&world, &from_msnp, &ents);
    assert_eq!(from_msnp.snapshot_ron().unwrap(), ron);
}

#[cfg(feature = "tools")]
#[test]
fn agent_json_matches_for_serde_and_reflect() {
    use euc_ecs::ComponentType;
    let mut world = World::new(WorldDesc::default());
    let serde_type = ComponentType::of::<Leash>("Leash", serde_json::json!({}));
    let reflect_type = ComponentType::reflect::<Target>();
    serde_type.register(&mut world);
    reflect_type.register(&mut world);
    let a = world.spawn();
    let b = world.spawn();
    world.insert(a, Leash(b)).unwrap();
    world
        .insert(
            a,
            Target {
                of: Some(b),
                pack: vec![b],
            },
        )
        .unwrap();
    let id = serde_json::Value::String(b.agent_id());
    assert_eq!(serde_type.get_json(&world, a), Some(id.clone()));
    let reflected = reflect_type.get_json(&world, a).unwrap();
    assert_eq!(reflected["pack"][0], id, "{reflected}");
    assert!(
        reflected
            .to_string()
            .contains(&format!("\"{}\"", b.agent_id())),
        "{reflected}"
    );
}

/// Despawns out of index order, interleaved with spawns.
fn churned_world() -> World {
    let mut world = World::new(WorldDesc::default());
    let ents: Vec<Entity> = (0..8).map(|_| world.spawn()).collect();
    world.despawn(ents[6]).unwrap();
    world.despawn(ents[1]).unwrap();
    let again = world.spawn();
    world.despawn(ents[3]).unwrap();
    world.despawn(again).unwrap();
    world.despawn(ents[7]).unwrap();
    world.despawn(ents[0]).unwrap();
    world
}

/// The ids `reserve_entity` predicts, then the next eight spawns.
fn next_ids(world: &mut World) -> (Vec<Entity>, Vec<Entity>) {
    let reserved: Vec<Entity> = (0..3).map(|_| world.reserve_entity()).collect();
    world.flush_reserved();
    let spawned = (0..8).map(|_| world.spawn()).collect();
    (reserved, spawned)
}

#[test]
fn spawns_after_restore_match_live_world() {
    let live = churned_world();
    let ron = live.snapshot_ron().unwrap();
    assert!(
        ron.contains("free:"),
        "this free list is not ascending: {ron}"
    );
    let msnp = live.snapshot_binary().unwrap();
    let entities = live.snapshot_entities().unwrap();
    let mut live = live;
    let expected = next_ids(&mut live);
    assert_eq!(
        expected.0[0].index(),
        0,
        "the last despawned slot comes back first"
    );

    let mut world = World::new(WorldDesc::default());
    world.restore_ron(&ron).unwrap();
    assert_eq!(next_ids(&mut world), expected, "restore_ron");

    let mut world = World::new(WorldDesc::default());
    world.restore_binary(&msnp).unwrap();
    assert_eq!(next_ids(&mut world), expected, "restore_binary");

    let mut world = World::new(WorldDesc::default());
    world.restore_entities(&entities).unwrap();
    assert_eq!(next_ids(&mut world), expected, "restore_entities");

    let mut world = World::new(WorldDesc::default());
    world.restore_ron_known(&ron).unwrap();
    assert_eq!(next_ids(&mut world), expected, "restore_ron_known");
}

#[test]
fn ascending_or_no_despawns_writes_no_free_list() {
    let mut world = World::new(WorldDesc::default());
    let ents: Vec<Entity> = (0..4).map(|_| world.spawn()).collect();
    assert!(!world.snapshot_ron().unwrap().contains("free"));
    assert!(!world.snapshot_entities().unwrap().contains("free"));
    world.despawn(ents[1]).unwrap();
    world.despawn(ents[3]).unwrap();
    assert!(
        !world.snapshot_ron().unwrap().contains("free"),
        "an ascending free list is what a restore derives"
    );
    let ron = world.snapshot_ron().unwrap();
    let mut live = world;
    let expected = next_ids(&mut live);
    let mut restored = World::new(WorldDesc::default());
    restored.restore_ron(&ron).unwrap();
    assert_eq!(next_ids(&mut restored), expected);
}

#[test]
fn restore_refuses_a_bad_free_list() {
    let world = churned_world();
    let snapshot = world.snapshot_ron().unwrap();
    let entities = world.snapshot_entities().unwrap();
    // RON writes the optional field as `free:Some([..])`.
    let with_free = |text: &str, list: &[u32]| {
        let at = text.find("free:Some([").unwrap() + "free:Some([".len();
        let end = at + text[at..].find(']').unwrap();
        let joined: Vec<String> = list.iter().map(u32::to_string).collect();
        format!("{}{}{}", &text[..at], joined.join(","), &text[end..])
    };
    let at = snapshot.find("free:Some([").unwrap() + "free:Some([".len();
    let end = at + snapshot[at..].find(']').unwrap();
    let good = &snapshot[at..end];
    let mut dead: Vec<u32> = good.split(',').map(|n| n.parse().unwrap()).collect();
    let alive_index = (0..8).find(|i| !dead.contains(i)).unwrap();
    let repeat = {
        let mut list = dead.clone();
        list[1] = list[0];
        list
    };
    let alive = {
        let mut list = dead.clone();
        list[0] = alive_index;
        list
    };
    let missing = dead[1..].to_vec();
    let past_end = {
        let mut list = dead.clone();
        list[0] = 99;
        list
    };
    dead.reverse();
    let reversed_is_fine = dead;
    for (what, list, ok) in [
        ("a repeat", repeat, false),
        ("an alive index", alive, false),
        ("a missing dead index", missing, false),
        ("one past the end", past_end, false),
        ("another permutation", reversed_is_fine, true),
    ] {
        let joined: Vec<String> = list.iter().map(u32::to_string).collect();
        let text = format!(
            "{}{}{}",
            &snapshot[..at],
            joined.join(","),
            &snapshot[end..]
        );
        let mut target = World::new(WorldDesc::default());
        let marker = target.spawn();
        let before = target.snapshot_ron().unwrap();
        let result = target.restore_ron(&text);
        if ok {
            result.unwrap();
            World::new(WorldDesc::default())
                .restore_entities(&with_free(&entities, &list))
                .unwrap();
            continue;
        }
        assert!(
            matches!(&result, Err(EcsError::Snapshot(msg)) if msg.contains("free list")),
            "{what}: {result:?}"
        );
        assert!(target.is_alive(marker), "{what}");
        assert_eq!(target.snapshot_ron().unwrap(), before, "{what}: unchanged");
        let mut entities_target = World::new(WorldDesc::default());
        assert!(
            entities_target
                .restore_entities(&with_free(&entities, &list))
                .is_err(),
            "{what}: restore_entities"
        );
    }
}

#[test]
fn snapshot_is_as_of_the_last_flush() {
    let mut world = World::new(WorldDesc::default());
    let a = world.spawn();
    world.despawn(a).unwrap();
    let pending = world.reserve_entity();
    let ron = world.snapshot_ron().unwrap();
    let mut restored = World::new(WorldDesc::default());
    restored.restore_ron(&ron).unwrap();
    assert_eq!(
        restored.reserve_entity(),
        pending,
        "the restored world is the world before the reservation, so it hands out the id again"
    );
}

#[test]
fn restore_refuses_pending_reservations() {
    let mut source = World::new(WorldDesc::default());
    source.spawn();
    let ron = source.snapshot_ron().unwrap();
    let msnp = source.snapshot_binary().unwrap();
    let entities = source.snapshot_entities().unwrap();

    let mut target = World::new(WorldDesc::default());
    let kept = target.spawn();
    let pending = target.reserve_entity();
    let before = target.snapshot_ron().unwrap();
    let results = [
        target.restore_ron(&ron),
        target.restore_binary(&msnp),
        target.restore_entities(&entities),
        target.restore_ron_known(&ron).map(|_| ()),
    ];
    for result in results {
        assert!(
            matches!(&result, Err(EcsError::Snapshot(msg)) if msg.contains("reservations pending")),
            "{result:?}"
        );
    }
    assert_eq!(target.snapshot_ron().unwrap(), before, "unchanged");
    assert!(target.is_alive(kept));
    target.flush_reserved();
    assert!(
        target.is_alive(pending),
        "the reservation still comes alive"
    );
    target.restore_ron(&ron).unwrap();
}
