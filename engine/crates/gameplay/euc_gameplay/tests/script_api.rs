//! The gameplay framework's script API (SCRIPT-22): damage and attribute functions called
//! through the registry with the world lent as context, as a graph host or a tool calls them.

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::{
    register_script_api, AttributeDef, AttributeSet, AttributeSetDef, DamageTaker, LifeState,
};
use euc_reflect::{CallFrame, ContextSlot, Reflect, Stability, TypeRegistry, Value};

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    register_script_api(&mut registry).unwrap();
    registry
}

fn try_call(
    registry: &TypeRegistry,
    world: &mut World,
    path: &str,
    args: &mut [Value],
) -> Result<Value, String> {
    let info = registry.function(path).unwrap();
    let mut slots = [ContextSlot::new(world)];
    info.call(&mut CallFrame::new(args).with_context(&mut slots))
        .map_err(|e| e.to_string())
}

fn call(registry: &TypeRegistry, world: &mut World, path: &str, args: &mut [Value]) -> Value {
    try_call(registry, world, path, args).unwrap()
}

fn def() -> AttributeSetDef {
    let attr = |name: &str, default: f32| AttributeDef {
        name: name.into(),
        default,
        min: Some(0.0),
        max: Some(100.0),
    };
    AttributeSetDef {
        name: "body".into(),
        attributes: vec![attr("armour", 5.0), attr("health", 80.0)],
    }
}

/// A world with one damage taker (`health` is attribute 1) and one plain entity.
fn world() -> (World, Entity, Entity) {
    let mut world = World::new(WorldDesc::default());
    let taker = world.spawn();
    world.insert(taker, AttributeSet::new(&def())).unwrap();
    world.insert(taker, DamageTaker::default()).unwrap();
    let plain = world.spawn();
    (world, taker, plain)
}

fn set_state(world: &mut World, entity: Entity, state: LifeState) {
    let mut taker = world.get::<DamageTaker>(entity).unwrap().clone();
    taker.state = state;
    world.insert(entity, taker).unwrap();
}

#[test]
fn registers_the_damage_and_attribute_functions() {
    let registry = registry();
    let paths: Vec<String> = registry.functions().map(|f| f.path()).collect();
    assert_eq!(
        paths,
        [
            "euc_gameplay::attributes::base",
            "euc_gameplay::attributes::current",
            "euc_gameplay::damage::health",
            "euc_gameplay::damage::is_alive",
            "euc_gameplay::damage::revive",
        ]
    );
    assert!(registry.functions().all(|f| f.is_callable()));
    assert!(registry
        .functions()
        .all(|f| f.stability() == Stability::Experimental));
    assert!(registry
        .script_types()
        .all(|t| t.stability() == Stability::Experimental));
    let types: Vec<&str> = registry.script_types().map(|t| t.path()).collect();
    assert_eq!(types.len(), 4, "{types:?}");
}

#[test]
fn health_reads_the_damage_takers_attribute() {
    let registry = registry();
    let (mut world, taker, plain) = world();
    let health = call(
        &registry,
        &mut world,
        "euc_gameplay::damage::health",
        &mut [taker.as_value()],
    );
    assert_eq!(health, 80.0f32.as_value());
    let err = try_call(
        &registry,
        &mut world,
        "euc_gameplay::damage::health",
        &mut [plain.as_value()],
    )
    .unwrap_err();
    assert!(err.contains("has no DamageTaker"), "{err}");
}

#[test]
fn is_alive_follows_life_state() {
    let registry = registry();
    let (mut world, taker, plain) = world();
    let alive = |world: &mut World, e: Entity| {
        call(
            &registry,
            world,
            "euc_gameplay::damage::is_alive",
            &mut [e.as_value()],
        )
    };
    assert_eq!(alive(&mut world, taker), true.as_value());
    assert_eq!(alive(&mut world, plain), true.as_value());
    set_state(&mut world, taker, LifeState::Downed);
    assert_eq!(alive(&mut world, taker), false.as_value());
    set_state(&mut world, taker, LifeState::Dead);
    assert_eq!(alive(&mut world, taker), false.as_value());
    world.despawn(plain).unwrap();
    assert_eq!(alive(&mut world, plain), false.as_value());
}

#[test]
fn revive_through_the_registry_revives() {
    let registry = registry();
    let (mut world, taker, plain) = world();
    set_state(&mut world, taker, LifeState::Dead);
    let mut args = [taker.as_value(), 25.0f32.as_value()];
    let out = call(
        &registry,
        &mut world,
        "euc_gameplay::damage::revive",
        &mut args,
    );
    assert_eq!(out, true.as_value());
    assert_eq!(
        world.get::<DamageTaker>(taker).unwrap().state,
        LifeState::Alive
    );
    let health = call(
        &registry,
        &mut world,
        "euc_gameplay::damage::health",
        &mut [taker.as_value()],
    );
    assert_eq!(health, 25.0f32.as_value());
    let mut args = [plain.as_value(), 25.0f32.as_value()];
    let out = call(
        &registry,
        &mut world,
        "euc_gameplay::damage::revive",
        &mut args,
    );
    assert_eq!(out, false.as_value());
}

#[test]
fn attributes_read_by_index() {
    let registry = registry();
    let (mut world, taker, _) = world();
    let mut set = world.get::<AttributeSet>(taker).unwrap().clone();
    set.add_modifier(euc_gameplay::AttributeModifier {
        attribute: euc_gameplay::AttributeId(0),
        op: euc_gameplay::ModOp::Multiply,
        magnitude: 3.0,
        priority: 0,
        source: 1,
    })
    .unwrap();
    world.insert(taker, set).unwrap();
    let mut args = [taker.as_value(), 0u16.as_value()];
    let base = call(
        &registry,
        &mut world,
        "euc_gameplay::attributes::base",
        &mut args,
    );
    assert_eq!(base, 5.0f32.as_value());
    let mut args = [taker.as_value(), 0u16.as_value()];
    let current = call(
        &registry,
        &mut world,
        "euc_gameplay::attributes::current",
        &mut args,
    );
    assert_eq!(current, 15.0f32.as_value());
    let mut args = [taker.as_value(), 2u16.as_value()];
    let err = try_call(
        &registry,
        &mut world,
        "euc_gameplay::attributes::current",
        &mut args,
    )
    .unwrap_err();
    assert!(err.contains("`body` has no attribute 2"), "{err}");
}

#[test]
fn a_missing_attribute_set_is_an_error() {
    let registry = registry();
    let (mut world, _, plain) = world();
    let mut args = [plain.as_value(), 0u16.as_value()];
    let err = try_call(
        &registry,
        &mut world,
        "euc_gameplay::attributes::base",
        &mut args,
    )
    .unwrap_err();
    assert!(err.contains("has no attribute set"), "{err}");
}
