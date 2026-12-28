//! One canonical name per reflected type (ECS-22): the world keys reflected components and
//! resources by path, and accepts a short name only while it is unambiguous.

use euc_ecs::{Component, EcsError, EntityGuid, Resource, World, WorldDesc};
use euc_reflect::{FromReflect, Reflect, Value};

mod a {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Health {
        pub current: i32,
    }
    impl euc_ecs::Component for Health {}

    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Settings {
        pub volume: i32,
    }
    impl euc_ecs::Resource for Settings {}
}

mod b {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Health {
        pub current: i32,
    }
    impl euc_ecs::Component for Health {}

    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Settings {
        pub volume: i32,
    }
    impl euc_ecs::Resource for Settings {}
}

/// A type whose whole path is another type's short name.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "game::Mana")]
struct Mana {
    points: i32,
}
impl Component for Mana {}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Stamina {
    points: i32,
}
impl Component for Stamina {}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Score {
    points: i32,
}
impl Resource for Score {}

const A: &str = "type_paths::a::Health";
const B: &str = "type_paths::b::Health";

fn ambiguous(name: &str, candidates: &[&str]) -> EcsError {
    EcsError::AmbiguousName {
        name: name.into(),
        candidates: candidates.iter().map(|c| c.to_string()).collect(),
    }
}

#[test]
fn short_name_lookup_unique_and_ambiguous() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Stamina>();
    world.register_reflect::<b::Health>();
    world.register_reflect::<a::Health>();
    world.register_reflect_resource::<Score>();
    let e = world.spawn();
    let since = world.change_tick() - 1;

    // A unique short name reaches the type, for every lookup and for `set_value`.
    let value = Stamina { points: 4 }.to_value();
    world.set_value(e, "Stamina", &value).unwrap();
    assert_eq!(world.get_value(e, "Stamina"), Ok(Some(value.clone())));
    assert_eq!(world.get_value(e, "type_paths::Stamina"), Ok(Some(value)));
    assert_eq!(world.value_changed(e, "Stamina", since), Ok(true));
    assert_eq!(
        world.reflected_info("Stamina").unwrap().path,
        "type_paths::Stamina"
    );
    assert_eq!(world.reflected_path("Stamina"), Ok("type_paths::Stamina"));
    world.insert_resource(Score { points: 2 });
    assert_eq!(
        world.resource_value("Score"),
        Ok(Some(Score { points: 2 }.to_value()))
    );
    assert_eq!(
        world.reflected_resource_info("Score").unwrap().name,
        "Score"
    );
    assert_eq!(
        world.reflected_resource_path("Score"),
        Ok("type_paths::Score")
    );

    // Two `Health`s: each is reached by its path, and the short name is refused everywhere,
    // naming both paths sorted.
    world
        .set_value(e, A, &a::Health { current: 1 }.to_value())
        .unwrap();
    world
        .set_value(e, B, &b::Health { current: 2 }.to_value())
        .unwrap();
    assert_eq!(world.get::<a::Health>(e), Some(&a::Health { current: 1 }));
    assert_eq!(world.get::<b::Health>(e), Some(&b::Health { current: 2 }));
    assert_eq!(
        world.get_value(e, "Health"),
        Err(ambiguous("Health", &[A, B]))
    );
    assert_eq!(
        world.value_changed(e, "Health", since),
        Err(ambiguous("Health", &[A, B]))
    );
    assert_eq!(
        world.reflected_info("Health").err(),
        Some(ambiguous("Health", &[A, B]))
    );
    assert_eq!(
        world.reflected_path("Health"),
        Err(ambiguous("Health", &[A, B]))
    );
    assert_eq!(
        world.set_value(e, "Health", &a::Health { current: 9 }.to_value()),
        Err(ambiguous("Health", &[A, B]))
    );
    assert_eq!(
        ambiguous("Health", &[A, B]).to_string(),
        format!("`Health` names more than one reflected type: {A}, {B}")
    );
    // Distinct ids and names.
    let (ia, ib) = (
        world.component_id(A).unwrap(),
        world.component_id(B).unwrap(),
    );
    assert_ne!(ia, ib);
    assert_eq!(world.component_id("Health"), None);

    // Unknown names say so.
    assert_eq!(
        world.get_value(e, "Nope"),
        Err(EcsError::UnknownComponent("Nope".into()))
    );
    assert_eq!(
        world.resource_value("Nope"),
        Err(EcsError::UnknownResource("Nope".into()))
    );
}

/// A hand-written impl whose path is its name, `Mana`: the short name of `game::Mana` too.
#[derive(Clone, Debug, PartialEq)]
struct BareMana(i32);
impl Component for BareMana {}
impl Reflect for BareMana {
    fn type_name(&self) -> &'static str {
        "Mana"
    }
    fn type_info() -> &'static euc_reflect::TypeInfo {
        static INFO: euc_reflect::TypeInfo =
            euc_reflect::TypeInfo::leaf("Mana", euc_reflect::TypeKind::Primitive);
        &INFO
    }
    fn to_value(&self) -> Value {
        Value::I32(self.0)
    }
}

impl FromReflect for BareMana {
    fn from_value(value: &Value) -> Result<Self, euc_reflect::ReflectError> {
        i32::from_value(value).map(Self)
    }
}

#[test]
fn an_exact_path_wins_over_another_types_short_name() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Mana>();
    assert_eq!(world.reflected_path("Mana"), Ok("game::Mana"));
    world.register_reflect::<BareMana>();
    assert_eq!(world.reflected_path("Mana"), Ok("Mana"));
    assert_eq!(world.reflected_path("game::Mana"), Ok("game::Mana"));
}

#[test]
fn two_modules_settings_resources() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect_resource::<a::Settings>();
    world.register_reflect_resource::<b::Settings>();
    world.insert_resource(a::Settings { volume: 1 });
    world.insert_resource(b::Settings { volume: 2 });
    let (pa, pb) = ("type_paths::a::Settings", "type_paths::b::Settings");
    assert_eq!(
        world.resource_value(pa),
        Ok(Some(a::Settings { volume: 1 }.to_value()))
    );
    assert_eq!(
        world.resource_value(pb),
        Ok(Some(b::Settings { volume: 2 }.to_value()))
    );
    assert_eq!(world.reflected_resource_path(pb), Ok(pb));
    assert_eq!(
        world.resource_value("Settings"),
        Err(ambiguous("Settings", &[pa, pb]))
    );
}

#[test]
fn restore_refuses_short_keyed_columns() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<a::Health>();
    let e = world.spawn();
    world.insert(e, a::Health { current: 5 }).unwrap();
    world.assign_guid(e, euc_ecs::EntityGuid(7)).unwrap();
    let text = world.snapshot_ron().unwrap();
    assert!(text.contains(&format!("type_name:\"{A}\"")), "{text}");

    // A snapshot from before ECS-22 keyed the column by the short name.
    let old = text.replace(&format!("\"{A}\""), "\"Health\"");
    let mut target = World::new(WorldDesc::default());
    target.register_reflect::<a::Health>();
    let other = target.spawn();
    target.insert(other, a::Health { current: 1 }).unwrap();
    let before = target.snapshot_ron().unwrap();
    let refused = target.restore_ron(&old).unwrap_err();
    assert_eq!(
        refused,
        EcsError::Snapshot(format!(
            "unknown column `Health`: reflected columns are keyed by type path (ECS-22); this \
             world has `{A}`"
        ))
    );
    // Nothing changed: entities, guids and columns.
    assert_eq!(target.snapshot_ron().unwrap(), before);
    assert_eq!(target.guid_entity(euc_ecs::EntityGuid(7)), None);
    // The binary form is refused the same way: the same header around the old payload.
    let good = world.snapshot_binary().unwrap();
    let mut bytes = good[..26].to_vec();
    bytes.extend_from_slice(&(old.len() as u32).to_le_bytes());
    bytes.extend_from_slice(old.as_bytes());
    let refused = target.restore_binary(&bytes).unwrap_err().to_string();
    assert!(
        refused.contains(&format!("this world has `{A}`")),
        "{refused}"
    );
    assert_eq!(target.snapshot_ron().unwrap(), before);
    // A column no path ends in keeps the plain message.
    let unknown = text.replace(&format!("\"{A}\""), "\"Shield\"");
    assert_eq!(
        target.restore_ron(&unknown),
        Err(EcsError::Snapshot("unknown Shield".into()))
    );
    assert_eq!(target.snapshot_ron().unwrap(), before);
    // `restore_ron_known` skips and names it, as before.
    let (_, skipped) = target.restore_ron_known(&old).unwrap();
    assert_eq!(skipped, ["Health"]);
}

/// GAME-83: a reader found once gives what [`World::get_value`] gives, for every entity and name.
#[test]
fn a_value_reader_reads_what_get_value_does() {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Stamina>();
    world.register_reflect::<a::Health>();
    world.register_reflect::<b::Health>();
    let whole = world.spawn();
    world.insert(whole, Stamina { points: 3 }).unwrap();
    world.insert(whole, a::Health { current: 1 }).unwrap();
    world.insert(whole, EntityGuid(77)).unwrap();
    let (bare, dead) = (world.spawn(), world.spawn());
    world.insert(dead, Stamina { points: 9 }).unwrap();
    world.despawn(dead).unwrap();

    for name in ["type_paths::Stamina", "Stamina", A, B, "EntityGuid"] {
        let reader = world.value_reader(name).unwrap();
        for entity in [whole, bare, dead] {
            assert_eq!(Ok(reader.read(entity)), world.get_value(entity, name));
        }
        assert_eq!(reader.read(whole).is_some(), name != B, "{name}");
        assert_eq!((reader.read(bare), reader.read(dead)), (None, None));
    }
    for name in ["Nope", "Health"] {
        let refused = world.value_reader(name).err();
        assert!(refused.is_some());
        assert_eq!(refused, world.get_value(whole, name).err());
    }
}
