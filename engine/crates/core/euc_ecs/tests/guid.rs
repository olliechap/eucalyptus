//! `EntityGuid` and its index (ECS-09): the world keeps `EntityGuid → Entity` through its hook
//! table as guids are inserted, removed, despawned and restored; guids are immutable, refused
//! when taken, already set or 0; and snapshots carry them as a built-in column that depends only
//! on state.

use euc_ecs::{
    ChildOf, Commands, Component, EcsError, Entity, EntityGuid, Res, Resource, World, WorldDesc,
};
use euc_math::{Rng, StreamId};
use euc_reflect::{FromReflect, Reflect, Value};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Hit(i32);
impl Component for Hit {}

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Hp {
    value: i32,
}
impl Component for Hp {}

fn new_world() -> World {
    World::new(WorldDesc::default())
}

/// A world registering the fixture components, as a game would.
fn game_world() -> World {
    let mut world = new_world();
    world.register_reflected::<Hit>("Hit");
    world.register_reflect::<Hp>();
    world
}

fn hex(value: &Value) -> String {
    euc_reflect::to_binary(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The index, read back through `guid_entity`, equals a scan of the live entities holding guids.
fn assert_index_matches_scan(world: &World, known: &[EntityGuid]) {
    let mut held = Vec::new();
    for entity in world.entities() {
        if let Some(guid) = world.get::<EntityGuid>(entity) {
            assert_eq!(world.guid_entity(*guid), Some(entity), "{guid} not indexed");
            held.push(*guid);
        }
    }
    for guid in known {
        if !held.contains(guid) {
            assert_eq!(
                world.guid_entity(*guid),
                None,
                "{guid} indexed but not held"
            );
        }
    }
}

#[test]
fn guid_index_follows_insert_remove_despawn() {
    for sparse in [false, true] {
        let mut world = new_world();
        if sparse {
            world.register_component::<EntityGuid>("EntityGuid", true);
        }
        let (a, b) = (world.spawn(), world.spawn());
        let (ga, gb) = (EntityGuid(0xA), EntityGuid(0xB));
        world.assign_guid(a, ga).unwrap();
        world.insert(b, gb).unwrap();
        assert_eq!(world.guid_entity(ga), Some(a));
        assert_eq!(world.guid_entity(gb), Some(b));

        world.remove::<EntityGuid>(b).unwrap();
        assert_eq!(world.guid_entity(gb), None);
        // Removing from an entity with no guid is fine and touches nothing.
        world.remove::<EntityGuid>(b).unwrap();
        assert_eq!(world.guid_entity(ga), Some(a));
        // A removed guid is free for another entity.
        world.assign_guid(b, gb).unwrap();
        assert_eq!(world.guid_entity(gb), Some(b));

        world.despawn(a).unwrap();
        assert_eq!(world.guid_entity(ga), None);

        // Despawning a parent despawns its child, and the child's guid goes with it.
        let parent = world.spawn();
        let child = world.spawn();
        world.insert(child, ChildOf(parent)).unwrap();
        world.assign_guid(parent, EntityGuid(0xD)).unwrap();
        world.assign_guid(child, EntityGuid(0xC)).unwrap();
        world.despawn(parent).unwrap();
        assert_eq!(world.guid_entity(EntityGuid(0xC)), None);
        assert_eq!(world.guid_entity(EntityGuid(0xD)), None);

        // A reused slot, with a new generation, does not inherit the old entity's guid.
        let reused = world.spawn();
        assert_eq!(world.get::<EntityGuid>(reused), None);
        world.assign_guid(reused, EntityGuid(0xC)).unwrap();
        assert_eq!(world.guid_entity(EntityGuid(0xC)), Some(reused));
        assert_index_matches_scan(&world, &[ga, gb, EntityGuid(0xC), EntityGuid(0xD)]);
    }
}

#[test]
fn duplicate_guid_refused() {
    let mut world = new_world();
    let (a, b) = (world.spawn(), world.spawn());
    world.assign_guid(a, EntityGuid(7)).unwrap();
    let refused = || EcsError::DuplicateGuid {
        guid: 7,
        holder: a.to_bits(),
    };
    assert_eq!(world.assign_guid(b, EntityGuid(7)), Err(refused()));
    assert_eq!(world.insert(b, EntityGuid(7)), Err(refused()));
    assert_eq!(
        world.set_value(b, "EntityGuid", &EntityGuid(7).to_value()),
        Err(refused())
    );
    // Nothing was stored, the index is unchanged, and `holder` names the holder.
    assert_eq!(world.get::<EntityGuid>(b), None);
    assert_eq!(world.guid_entity(EntityGuid(7)), Some(a));
    assert_eq!(Entity::from_bits(a.to_bits()), Some(a));
}

#[test]
fn guid_survives_snapshot_round_trip() {
    let mut world = game_world();
    let mut placed = Vec::new();
    for i in 0..5u64 {
        let entity = world.spawn();
        world.insert(entity, Hit(i as i32)).unwrap();
        if i != 2 {
            let guid = EntityGuid(u64::MAX - i);
            world.assign_guid(entity, guid).unwrap();
            placed.push((guid, entity));
        }
    }
    let ron = world.snapshot_ron().unwrap();
    let binary = world.snapshot_binary().unwrap();
    for binary_restore in [false, true] {
        for crowded in [false, true] {
            let mut target = game_world();
            let other = EntityGuid(0x55);
            if crowded {
                // A world that already holds other guids: the index is replaced, not merged.
                for _ in 0..7 {
                    target.spawn();
                }
                let e = target.spawn();
                target.assign_guid(e, other).unwrap();
            }
            if binary_restore {
                target.restore_binary(&binary).unwrap();
            } else {
                target.restore_ron(&ron).unwrap();
            }
            for (guid, entity) in &placed {
                assert_eq!(target.guid_entity(*guid), Some(*entity));
                assert_eq!(target.get::<EntityGuid>(*entity), Some(guid));
            }
            assert_eq!(target.guid_entity(other), None);
            // The restored index refuses duplicates as the original did.
            let extra = target.spawn();
            assert!(matches!(
                target.assign_guid(extra, placed[0].0),
                Err(EcsError::DuplicateGuid { .. })
            ));
        }
    }
    let (restored, skipped) = game_world().restore_ron_known(&ron).unwrap();
    // The guid column, Hit and Hp.
    assert_eq!((restored, skipped.len()), (3, 0));
}

#[test]
fn same_guid_same_entity_is_a_no_op() {
    let mut world = game_world();
    let e = world.spawn();
    world.assign_guid(e, EntityGuid(3)).unwrap();
    world.insert(e, Hit(1)).unwrap();
    world.run_schedule();
    let since = world.change_tick();
    world.run_schedule();
    world.assign_guid(e, EntityGuid(3)).unwrap();
    world.insert(e, EntityGuid(3)).unwrap();
    world
        .set_value(e, "EntityGuid", &EntityGuid(3).to_value())
        .unwrap();
    assert!(!world.changed::<EntityGuid>(e, since));
    assert!(!world.value_changed(e, "EntityGuid", since).unwrap());
    // A mutable component stored again does count, so the check above means something.
    world.insert(e, Hit(1)).unwrap();
    assert!(world.changed::<Hit>(e, since));
    assert_eq!(world.guid_entity(EntityGuid(3)), Some(e));
}

#[test]
fn guid_reassignment_refused_until_removed() {
    let mut world = new_world();
    let e = world.spawn();
    world.assign_guid(e, EntityGuid(1)).unwrap();
    let refused = || EcsError::GuidAlreadySet {
        entity: e.to_bits(),
        guid: 1,
    };
    assert_eq!(world.assign_guid(e, EntityGuid(2)), Err(refused()));
    assert_eq!(world.insert(e, EntityGuid(2)), Err(refused()));
    assert_eq!(
        world.set_value(e, "EntityGuid", &EntityGuid(2).to_value()),
        Err(refused())
    );
    assert_eq!(world.get::<EntityGuid>(e), Some(&EntityGuid(1)));
    assert_eq!(world.guid_entity(EntityGuid(2)), None);
    world.remove::<EntityGuid>(e).unwrap();
    world.assign_guid(e, EntityGuid(2)).unwrap();
    assert_eq!(world.guid_entity(EntityGuid(1)), None);
    assert_eq!(world.guid_entity(EntityGuid(2)), Some(e));
}

#[test]
fn reserved_guid_zero_refused() {
    let mut world = new_world();
    let e = world.spawn();
    assert_eq!(
        world.assign_guid(e, EntityGuid(0)),
        Err(EcsError::ReservedGuid(0))
    );
    assert_eq!(
        world.insert(e, EntityGuid(0)),
        Err(EcsError::ReservedGuid(0))
    );
    assert_eq!(
        world.set_value(e, "EntityGuid", &EntityGuid(0).to_value()),
        Err(EcsError::ReservedGuid(0))
    );
    assert_eq!(world.get::<EntityGuid>(e), None);
    assert_eq!(world.guid_entity(EntityGuid(0)), None);
    assert_eq!(
        "0000000000000000".parse::<EntityGuid>(),
        Err(EcsError::ReservedGuid(0))
    );
}

#[test]
fn refused_or_dead_insert_leaves_index_untouched() {
    let mut world = new_world();
    let (a, b) = (world.spawn(), world.spawn());
    world.assign_guid(a, EntityGuid(1)).unwrap();
    world.despawn(b).unwrap();
    assert!(matches!(
        world.assign_guid(b, EntityGuid(2)),
        Err(EcsError::Dead(_))
    ));
    assert_eq!(world.guid_entity(EntityGuid(2)), None);
    // A failed check (duplicate, already set, reserved) changes nothing either.
    let c = world.spawn();
    for guid in [EntityGuid(1), EntityGuid(0)] {
        assert!(world.assign_guid(c, guid).is_err());
    }
    assert_eq!(world.get::<EntityGuid>(c), None);
    assert!(world.assign_guid(a, EntityGuid(9)).is_err());
    assert_eq!(world.guid_entity(EntityGuid(9)), None);
    assert_eq!(world.guid_entity(EntityGuid(1)), Some(a));
    assert_index_matches_scan(&world, &[EntityGuid(1), EntityGuid(2), EntityGuid(9)]);
}

#[test]
fn guid_index_matches_scan() {
    let mut rng = Rng::stream(9, StreamId::from_name("guid_index"));
    let mut world = game_world();
    let mut live: Vec<Entity> = Vec::new();
    let pool: Vec<EntityGuid> = (1..=40).map(EntityGuid).collect();
    let mut saved: Option<String> = None;
    for _ in 0..10_000 {
        let pick = |rng: &mut Rng, len: usize| rng.range_u32(0..len as u32) as usize;
        match rng.range_u32(0..9) {
            0 => live.push(world.spawn()),
            1 if !live.is_empty() => {
                let e = live[pick(&mut rng, live.len())];
                let guid = pool[pick(&mut rng, pool.len())];
                let _ = world.assign_guid(e, guid);
            }
            2 if !live.is_empty() => {
                let e = live[pick(&mut rng, live.len())];
                let _ = world.insert(e, pool[pick(&mut rng, pool.len())]);
            }
            3 if !live.is_empty() => {
                let e = live[pick(&mut rng, live.len())];
                world.remove::<EntityGuid>(e).unwrap();
            }
            4 if !live.is_empty() => {
                let e = live.swap_remove(pick(&mut rng, live.len()));
                world.despawn(e).unwrap();
            }
            5 if live.len() >= 2 => {
                // Parent one live entity under another, so a later despawn cascades.
                let (a, b) = (
                    live[pick(&mut rng, live.len())],
                    live[pick(&mut rng, live.len())],
                );
                if a != b && world.get::<ChildOf>(b).is_none() && world.get::<ChildOf>(a).is_none()
                {
                    world.insert(a, ChildOf(b)).unwrap();
                }
            }
            6 => {
                let reserved = world.reserve_entity();
                world.flush_reserved();
                live.push(reserved);
            }
            7 => saved = Some(world.snapshot_ron().unwrap()),
            8 => {
                if let Some(text) = &saved {
                    world.restore_ron(text).unwrap();
                }
            }
            _ => {}
        }
        live.retain(|e| world.is_alive(*e));
        for e in world.entities() {
            if !live.contains(&e) {
                live.push(e);
            }
        }
        assert_index_matches_scan(&world, &pool);
    }
}

/// The snapshot of this fixture before ECS-09, from `main` at the REFL-04 merge, with the
/// reflected column keyed by its path since ECS-22.
const BEFORE_ECS09: &str = r#"(generations:[1,1,1],alive:[true,false,true],columns:[(type_name:"Hit",rows:[Some("(1)"),None,Some("(-3)")]),(type_name:"guid::Hp",rows:[None,None,Some("06020000004870010000000500000076616c75650228000000")])])"#;

fn fixture(guids: bool) -> World {
    let mut world = game_world();
    let a = world.spawn();
    let b = world.spawn();
    let c = world.spawn();
    world.insert(a, Hit(1)).unwrap();
    world.insert(c, Hit(-3)).unwrap();
    world.insert(c, Hp { value: 40 }).unwrap();
    world.despawn(b).unwrap();
    if guids {
        world.assign_guid(a, EntityGuid(0x11)).unwrap();
        world.assign_guid(c, EntityGuid(0x33)).unwrap();
    }
    world
}

#[test]
fn worlds_without_guids_snapshot_unchanged() {
    let world = fixture(false);
    assert_eq!(world.snapshot_ron().unwrap(), BEFORE_ECS09);
    assert!(!world.snapshot_names().any(|name| name == "EntityGuid"));
}

#[test]
fn snapshot_bytes_independent_of_guid_history() {
    // Guids arriving before the game's registrations, or after, give the same bytes.
    let mut early = new_world();
    let e = early.spawn();
    early.assign_guid(e, EntityGuid(5)).unwrap();
    early.register_reflected::<Hit>("Hit");
    early.register_reflect::<Hp>();
    early.insert(e, Hit(2)).unwrap();
    let mut late = game_world();
    let e = late.spawn();
    late.insert(e, Hit(2)).unwrap();
    late.assign_guid(e, EntityGuid(5)).unwrap();
    assert_eq!(
        early.snapshot_binary().unwrap(),
        late.snapshot_binary().unwrap()
    );
    let ron = late.snapshot_ron().unwrap();
    assert!(ron.contains(r#"columns:[(type_name:"EntityGuid""#), "{ron}");

    // A world whose guids were all removed snapshots like one that never had any.
    let mut cleared = fixture(true);
    for e in cleared.entities().collect::<Vec<_>>() {
        cleared.remove::<EntityGuid>(e).unwrap();
    }
    assert_eq!(
        cleared.snapshot_binary().unwrap(),
        fixture(false).snapshot_binary().unwrap()
    );

    // Snapshot, restore, snapshot is byte-identical.
    let world = fixture(true);
    let first = world.snapshot_binary().unwrap();
    let mut again = game_world();
    again.restore_binary(&first).unwrap();
    assert_eq!(again.snapshot_binary().unwrap(), first);
}

#[test]
fn restore_refuses_bad_guid_column_untouched() {
    let good = fixture(true).snapshot_ron().unwrap();
    let row = |guid: u64| hex(&EntityGuid(guid).to_value());
    let (r11, r33) = (row(0x11), row(0x33));
    let bad = [
        // The same guid on two entities.
        good.replace(&r33, &r11),
        // The reserved 0.
        good.replace(&r33, &hex(&Value::Str("0000000000000000".into()))),
        // A row that is not a guid.
        good.replace(&r33, &hex(&Value::I64(5))),
        good.replace(&r33, "zz"),
    ];
    for text in bad {
        assert_ne!(text, good);
        let mut world = fixture(false);
        let keep = world.spawn();
        world.assign_guid(keep, EntityGuid(0x99)).unwrap();
        let before = world.snapshot_ron().unwrap();
        assert!(world.restore_ron(&text).is_err(), "{text}");
        assert!(world.restore_ron_known(&text).is_err(), "{text}");
        assert_eq!(world.snapshot_ron().unwrap(), before);
        assert_eq!(world.guid_entity(EntityGuid(0x99)), Some(keep));
    }
}

#[test]
fn entity_guid_by_name_in_any_world() {
    let mut world = new_world();
    let e = world.spawn();
    let guid = EntityGuid(0xff);
    world.set_value(e, "EntityGuid", &guid.to_value()).unwrap();
    assert_eq!(world.get_value(e, "EntityGuid"), Ok(Some(guid.to_value())));
    assert_eq!(world.guid_entity(guid), Some(e));
    assert_eq!(
        world.reflected_info("EntityGuid").map(|info| info.name),
        Ok("EntityGuid")
    );
    assert!(!world.reflected_names().any(|name| name == "EntityGuid"));
    // Registering it adds no column: it is built in.
    let mut registered = fixture(false);
    registered.register_reflect::<EntityGuid>();
    assert_eq!(registered.snapshot_ron().unwrap(), BEFORE_ECS09);

    // The text form round-trips through `Value`, `Display` and `FromStr`.
    assert_eq!(guid.to_value(), Value::Str("00000000000000ff".into()));
    assert_eq!(guid.to_string(), "00000000000000ff");
    assert_eq!(EntityGuid::from_value(&guid.to_value()).unwrap(), guid);
    assert_eq!("00000000000000ff".parse::<EntityGuid>(), Ok(guid));
    assert_eq!("00000000000000FF".parse::<EntityGuid>(), Ok(guid));
    let max = EntityGuid(u64::MAX);
    assert_eq!(max.to_string().parse::<EntityGuid>(), Ok(max));
    assert_eq!(EntityGuid::from_value(&max.to_value()).unwrap(), max);
    for bad in [
        "ff",
        "00000000000000FF",
        "000000000000000g",
        "+0000000000000ff",
    ] {
        assert!(
            EntityGuid::from_value(&Value::Str(bad.into())).is_err(),
            "{bad}"
        );
    }
    for bad in ["ff", "000000000000000g", "+000000000000000f", ""] {
        assert!(bad.parse::<EntityGuid>().is_err(), "{bad}");
    }
    assert!(EntityGuid::from_value(&Value::I64(5)).is_err());
}

struct Target(Entity);
impl Resource for Target {}

fn take_guid(mut commands: Commands, target: Res<Target>) {
    commands.insert(target.0, EntityGuid(7));
}

#[test]
fn deferred_duplicate_insert_is_dropped() {
    let mut world = new_world();
    let (a, b) = (world.spawn(), world.spawn());
    world.assign_guid(a, EntityGuid(7)).unwrap();
    world.insert_resource(Target(b));
    world.add_fn_system(take_guid).unwrap();
    world.run_schedule();
    assert_eq!(world.get::<EntityGuid>(b), None);
    assert_eq!(world.guid_entity(EntityGuid(7)), Some(a));
}

// ---------- minting and derivation (ECS-18) ----------

use euc_ecs::{GuidMinter, GuidMinterState};

fn g(bits: u64) -> EntityGuid {
    EntityGuid(bits)
}

/// The review's golden vectors (`reviews/ecs18-expansion-review.md` 3.6), computed outside this
/// implementation. A mismatch is a bug to report, never a value to paste in.
#[test]
fn derive_golden_vectors() {
    let rows: [(u64, u64, u64); 8] = [
        (0x0000000000000001, 0x0000000000000001, 0x6b03d402047cfa21),
        (0x0123456789abcdef, 0x0000000000000001, 0x1505489670133bfa),
        (0x0000000000000001, 0x0123456789abcdef, 0x17737b890416180e),
        (0x800005000000002a, 0x0000000000000007, 0x30c56d3db25349f1),
        (0x7fffffffffffffff, 0x7fffffffffffffff, 0x3197c4d41a66e32a),
        (0xffffffffffffffff, 0x7fffffffffffffff, 0x583d6080143fb384),
        (0x0123456789abcdef, 0x00000000000000a1, 0x4116541eaceaf360),
        (0x4116541eaceaf360, 0x00000000000000b2, 0x29e727d0b94e8db5),
    ];
    for (instance, local, want) in rows {
        assert_eq!(
            EntityGuid::derive(g(instance), g(local)),
            g(want),
            "derive({instance:016x}, {local:016x})"
        );
    }
}

#[test]
fn derive_never_sets_runtime_bit_or_zero() {
    let mut rng = Rng::stream(18, StreamId::from_name("guid_derive"));
    for _ in 0..100_000 {
        let instance = g(rng.next_u64());
        let local = g(rng.next_u64());
        let derived = EntityGuid::derive(instance, local);
        assert!(!derived.is_runtime() && derived.0 != 0, "{derived}");
    }
}

#[test]
fn derive_is_not_commutative_and_nests() {
    let (a, b, c) = (g(0x0123456789abcdef), g(0xa1), g(0xb2));
    assert_ne!(EntityGuid::derive(a, b), EntityGuid::derive(b, a));
    let inner = EntityGuid::derive(a, b);
    assert_eq!(inner, g(0x4116541eaceaf360));
    assert_eq!(EntityGuid::derive(inner, c), g(0x29e727d0b94e8db5));
    assert_ne!(EntityGuid::derive(inner, c), EntityGuid::derive(a, c));
}

#[test]
fn minter_is_deterministic_and_resumes_from_state() {
    let mut first = GuidMinter::new(5).unwrap();
    let mut second = GuidMinter::new(5).unwrap();
    let a: Vec<EntityGuid> = (0..10).map(|_| first.mint().unwrap()).collect();
    let b: Vec<EntityGuid> = (0..10).map(|_| second.mint().unwrap()).collect();
    assert_eq!(a, b);
    assert_eq!(a[0], g(EntityGuid::RUNTIME_BIT | (5 << 40)));
    assert_eq!(a[9], g(EntityGuid::RUNTIME_BIT | (5 << 40) | 9));
    let mut resumed = GuidMinter::from_state(first.state()).unwrap();
    let next = resumed.mint().unwrap();
    assert_eq!(next, first.mint().unwrap());
    assert!(!a.contains(&next));
    assert_eq!(resumed.minter_id(), 5);
}

#[test]
fn minter_resumes_from_reserved_mark_without_reissue() {
    let mut minter = GuidMinter::new(7).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..3 {
        assert!(seen.insert(minter.mint().unwrap()));
    }
    // Before minting further the owner persists a mark a block ahead, then crashes mid-block.
    let mark = GuidMinterState {
        minter_id: 7,
        next: minter.state().next + 16,
    };
    for _ in 0..5 {
        assert!(seen.insert(minter.mint().unwrap()));
    }
    let mut after_crash = GuidMinter::from_state(mark).unwrap();
    for _ in 0..100 {
        assert!(
            seen.insert(after_crash.mint().unwrap()),
            "no guid is issued twice"
        );
    }
}

#[test]
fn minter_refuses_to_wrap() {
    let last = GuidMinter::COUNTER_END - 1;
    let mut minter = GuidMinter::from_state(GuidMinterState {
        minter_id: GuidMinter::MAX_MINTER_ID,
        next: last,
    })
    .unwrap();
    assert_eq!(
        minter.mint().unwrap(),
        g(u64::MAX),
        "the last valid runtime guid"
    );
    let state = minter.state();
    assert_eq!(
        minter.mint(),
        Err(EcsError::GuidMinterExhausted {
            minter_id: GuidMinter::MAX_MINTER_ID
        })
    );
    assert_eq!(minter.state(), state, "a refused mint changes nothing");
    assert!(minter.mint().is_err());
}

#[test]
fn exhausted_state_round_trips_and_refuses() {
    let exhausted = GuidMinterState {
        minter_id: 3,
        next: GuidMinter::COUNTER_END,
    };
    let text = ron::to_string(&exhausted).unwrap();
    let back: GuidMinterState = ron::from_str(&text).unwrap();
    assert_eq!(back, exhausted);
    let mut minter = GuidMinter::from_state(back).unwrap();
    assert_eq!(
        minter.mint(),
        Err(EcsError::GuidMinterExhausted { minter_id: 3 })
    );
    assert_eq!(minter.state(), exhausted);
}

#[test]
fn minter_rejects_bad_ids_and_states() {
    let too_big = GuidMinter::MAX_MINTER_ID + 1;
    assert_eq!(
        GuidMinter::new(too_big).unwrap_err(),
        EcsError::InvalidGuidMinter {
            minter_id: too_big,
            next: 0
        }
    );
    let past_end = GuidMinterState {
        minter_id: 1,
        next: GuidMinter::COUNTER_END + 1,
    };
    assert_eq!(
        GuidMinter::from_state(past_end).unwrap_err(),
        EcsError::InvalidGuidMinter {
            minter_id: 1,
            next: GuidMinter::COUNTER_END + 1
        }
    );
    assert!(GuidMinter::new(0).is_ok() && GuidMinter::new(GuidMinter::MAX_MINTER_ID).is_ok());
}

#[test]
fn authored_from_bits_clears_runtime_bit_and_refuses_zero() {
    assert_eq!(EntityGuid::authored_from_bits(0), None);
    assert_eq!(
        EntityGuid::authored_from_bits(EntityGuid::RUNTIME_BIT),
        None
    );
    assert_eq!(
        EntityGuid::authored_from_bits(u64::MAX),
        Some(g(u64::MAX >> 1))
    );
    assert_eq!(EntityGuid::authored_from_bits(42), Some(g(42)));
    assert!(!EntityGuid::authored_from_bits(u64::MAX)
        .unwrap()
        .is_runtime());
}

#[test]
fn minted_guids_never_collide_with_authored() {
    let mut world = World::new(WorldDesc::default());
    let mut minter = GuidMinter::new(0).unwrap();
    let mut rng = Rng::stream(18, StreamId::from_name("guid_authored"));
    for _ in 0..200 {
        let minted = minter.mint().unwrap();
        assert!(minted.is_runtime());
        let authored = EntityGuid::authored_from_bits(rng.next_u64()).unwrap();
        let derived = EntityGuid::derive(authored, g(1));
        assert!(!authored.is_runtime() && !derived.is_runtime());
        for guid in [minted, authored, derived] {
            let entity = world.spawn();
            world.assign_guid(entity, guid).unwrap();
        }
    }
}

#[test]
fn remove_value_by_name_unindexes_the_guid() {
    // ECS-28: removing by name runs the guid's hook like a typed removal.
    let mut world = World::new(WorldDesc::default());
    let e = world.spawn();
    world.assign_guid(e, EntityGuid(5)).unwrap();
    assert_eq!(world.guid_entity(EntityGuid(5)), Some(e));
    assert_eq!(
        world.remove_value(e, "EntityGuid").unwrap(),
        Some(EntityGuid(5).to_value())
    );
    assert_eq!(world.guid_entity(EntityGuid(5)), None);
    assert!(world.get::<EntityGuid>(e).is_none());
}
