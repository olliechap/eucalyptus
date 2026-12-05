//! Components that derive `Reflect`, read and written by name (ECS-07).

use euc_ecs::{Component, EcsError, World, WorldDesc};
use euc_reflect::{Reflect, Value};

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Health {
    current: i32,
    max: i32,
}
impl Component for Health {}

#[derive(Clone, Debug, PartialEq, Reflect)]
enum Stance {
    Standing,
    Crouched { depth: f32 },
}
impl Component for Stance {}

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Health>();
    world.register_reflect::<Stance>();
    world
}

#[test]
fn reflect_round_trip_through_world() {
    let mut world = world();
    assert_eq!(
        world.reflected_names().collect::<Vec<_>>(),
        ["reflect::Health", "reflect::Stance"]
    );
    let entity = world.spawn();
    world
        .insert(
            entity,
            Health {
                current: 3,
                max: 10,
            },
        )
        .unwrap();
    let value = world.get_value(entity, "Health").unwrap().unwrap();
    assert_eq!(
        value,
        Health {
            current: 3,
            max: 10
        }
        .to_value()
    );

    let healed = Health {
        current: 10,
        max: 10,
    }
    .to_value();
    world.set_value(entity, "Health", &healed).unwrap();
    assert_eq!(
        world.get::<Health>(entity),
        Some(&Health {
            current: 10,
            max: 10
        })
    );

    // Setting a component the entity lacks inserts it.
    let crouched = Stance::Crouched { depth: 0.5 }.to_value();
    world.set_value(entity, "Stance", &crouched).unwrap();
    assert_eq!(
        world.get::<Stance>(entity),
        Some(&Stance::Crouched { depth: 0.5 })
    );
    assert_eq!(
        world.get_value(entity, "Nothing"),
        Err(EcsError::UnknownComponent("Nothing".into()))
    );
}

#[test]
fn set_value_rejects_wrong_shape() {
    let mut world = world();
    let entity = world.spawn();
    let err = world
        .set_value(entity, "Health", &Value::I32(4))
        .unwrap_err();
    assert!(
        matches!(&err, EcsError::Reflect { component, .. } if component == "reflect::Health"),
        "{err}"
    );
    assert!(
        world.get::<Health>(entity).is_none(),
        "nothing was inserted"
    );
    let missing_field = Value::Struct {
        name: "Health".into(),
        fields: vec![("current".into(), Value::I32(1))],
    };
    assert!(world.set_value(entity, "Health", &missing_field).is_err());
    assert!(matches!(
        world.set_value(entity, "Mana", &Value::I32(1)),
        Err(EcsError::UnknownComponent(name)) if name == "Mana"
    ));
    world.despawn(entity).unwrap();
    let healthy = Health { current: 1, max: 1 }.to_value();
    assert!(matches!(
        world.set_value(entity, "Health", &healthy),
        Err(EcsError::Dead(_))
    ));
}

#[test]
fn snapshot_includes_registered_reflect_components() {
    let mut world = world();
    let a = world.spawn();
    let b = world.spawn();
    world.insert(a, Health { current: 2, max: 5 }).unwrap();
    world.insert(b, Stance::Standing).unwrap();
    world.insert(b, Health { current: 5, max: 5 }).unwrap();
    let bytes = world.snapshot_binary().unwrap();
    let text = world.snapshot_ron().unwrap();
    assert!(text.contains("Health") && text.contains("Stance"));

    let mut restored = self::world();
    restored.restore_binary(&bytes).unwrap();
    assert_eq!(
        restored.get::<Health>(a),
        Some(&Health { current: 2, max: 5 })
    );
    assert_eq!(
        restored.get::<Health>(b),
        Some(&Health { current: 5, max: 5 })
    );
    assert_eq!(restored.get::<Stance>(b), Some(&Stance::Standing));
    assert_eq!(restored.snapshot_binary().unwrap(), bytes);

    // A world that registers nothing reflected snapshots exactly as before.
    let plain = World::new(WorldDesc::default());
    assert!(!plain.snapshot_ron().unwrap().contains("Health"));
}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Score {
    points: i32,
}
impl euc_ecs::Resource for Score {}

#[test]
fn value_changed_and_resources_by_name() {
    let mut world = world();
    let entity = world.spawn();
    world
        .insert(
            entity,
            Health {
                current: 3,
                max: 10,
            },
        )
        .unwrap();
    let before = world.change_tick() - 1;
    assert!(world.value_changed(entity, "Health", before).unwrap());
    assert!(!world.value_changed(entity, "Stance", before).unwrap());
    assert!(world.value_changed(entity, "Nope", before).is_err());
    world.run_schedule();
    let since = world.change_tick() - 1;
    assert!(!world.value_changed(entity, "Health", since).unwrap());
    world
        .set_value(
            entity,
            "Health",
            &Health {
                current: 4,
                max: 10,
            }
            .to_value(),
        )
        .unwrap();
    assert!(world.value_changed(entity, "Health", since).unwrap());

    world.register_reflect_resource::<Score>();
    assert_eq!(world.resource_value("Score"), Ok(None));
    world.insert_resource(Score { points: 7 });
    assert_eq!(
        world.resource_value("Score"),
        Ok(Some(Score { points: 7 }.to_value()))
    );
    assert_eq!(
        world.reflected_resource_info("Score").unwrap().name,
        "Score"
    );
    assert_eq!(
        world.resource_value("Health"),
        Err(EcsError::UnknownResource("Health".into()))
    );
}

#[test]
fn remove_value_by_path_then_restore() {
    let mut world = world();
    let entity = world.spawn();
    let health = Health { current: 4, max: 9 };
    world.insert(entity, health.clone()).unwrap();
    world
        .set_value(entity, "Stance", &Stance::Standing.to_value())
        .unwrap();

    // By full path: the removed value comes back, and only that component goes.
    let removed = world.remove_value(entity, "reflect::Health").unwrap();
    assert_eq!(removed, Some(health.to_value()));
    assert!(world.get::<Health>(entity).is_none());
    assert_eq!(world.get::<Stance>(entity), Some(&Stance::Standing));
    assert_eq!(world.get_value(entity, "Health").unwrap(), None);

    // Removing again changes nothing.
    assert_eq!(world.remove_value(entity, "Health").unwrap(), None);

    // Restored from the value it returned.
    world
        .set_value(entity, "Health", removed.as_ref().unwrap())
        .unwrap();
    assert_eq!(world.get::<Health>(entity), Some(&health));

    // By short name too.
    assert_eq!(
        world.remove_value(entity, "Stance").unwrap(),
        Some(Stance::Standing.to_value())
    );
    assert!(world.get::<Stance>(entity).is_none());

    assert!(matches!(
        world.remove_value(entity, "Mana"),
        Err(EcsError::UnknownComponent(name)) if name == "Mana"
    ));
    world.despawn(entity).unwrap();
    assert!(matches!(
        world.remove_value(entity, "Health"),
        Err(EcsError::Dead(_))
    ));
}

#[test]
fn remove_value_then_snapshot_round_trip() {
    let mut world = world();
    let entity = world.spawn();
    world.insert(entity, Health { current: 1, max: 1 }).unwrap();
    let before = world.snapshot_ron().unwrap();
    world.remove_value(entity, "Health").unwrap();
    let after = world.snapshot_ron().unwrap();
    assert_ne!(before, after, "the snapshot no longer holds the component");
    world.restore_ron(&before).unwrap();
    assert_eq!(
        world.get::<Health>(entity),
        Some(&Health { current: 1, max: 1 })
    );
}
