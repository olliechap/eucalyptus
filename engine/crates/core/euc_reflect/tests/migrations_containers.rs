//! REFL-14: the versioned walk reaches values inside `Option<T>`, `Vec<T>`, arrays and enum
//! variants, a step says which fields it wrote, and drops are judged per value.

use euc_reflect::{
    decode_versioned, encode_versioned, to_binary, FromReflect, Migration, MigrationSet, Reflect,
    ReflectError, TypeKind, TypeRegistry, Value, VERSIONED_FORMAT, VERSIONED_MAGIC,
};

/// Version 1 was `{ pins: i32 }`; version 2 is a text code.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Lock")]
struct Lock {
    code: String,
}

/// A type with one version.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Tag")]
struct Tag {
    text: String,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Spare")]
struct Spare {
    spare: Option<Lock>,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Ring")]
struct Ring {
    locks: Vec<Lock>,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Pair")]
struct Pair {
    pair: [Lock; 2],
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Latch")]
enum Latch {
    Open,
    Shut { lock: Lock },
    Twin(Lock, Lock),
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Gatehouse")]
struct Gatehouse {
    latch: Latch,
}

/// Version 1 was `On { lock }`; version 2 added `level`.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Signal")]
enum Signal {
    Off,
    On { lock: Lock, level: i32 },
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Board")]
struct Board {
    signals: Vec<Signal>,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Deep")]
struct Deep {
    deep: Vec<Option<Vec<Lock>>>,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "boxes::Node")]
struct Node {
    lock: Lock,
    kids: Vec<Node>,
}

/// Version 1 was `{ lock: Lock, spare: Lock }`; version 2's step replaced `lock` in place
/// with a fresh lock in the version 2 layout.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Vault")]
struct Vault {
    lock: Lock,
    spare: Lock,
}

/// Version 1 was `{ lock: Lock }`; version 2's step added `extras`, two fresh locks.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Store")]
struct Store {
    lock: Lock,
    extras: Vec<Lock>,
}

/// Version 1 was `{ name: String }`; version 2's step added a lock (`made`).
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Shed")]
struct Shed {
    name: String,
    made: Lock,
}

/// Version 1 was `{ name: String }`; version 2's step added a tag.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Hut")]
struct Hut {
    name: String,
    tag: Tag,
}

/// Version 1 was `{ lock: Lock }`; version 2's step moved the lock into a list.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Cellar")]
struct Cellar {
    locks: Vec<Lock>,
}

/// Version 1 was `{ keep: Lock, lose: Lock }`; version 2 lost `lose`.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "boxes::Loft")]
struct Loft {
    keep: Lock,
}

fn strukt(name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Struct {
        name: name.to_string(),
        fields: fields
            .into_iter()
            .map(|(n, v)| (n.to_string(), v))
            .collect(),
    }
}

fn some(value: Value) -> Value {
    Value::Enum {
        variant: "Some".into(),
        payload: Box::new(value),
    }
}

fn variant(name: &str, payload: Value) -> Value {
    Value::Enum {
        variant: name.into(),
        payload: Box::new(payload),
    }
}

fn old_lock(pins: i32) -> Value {
    strukt("Lock", vec![("pins", Value::I32(pins))])
}

fn new_lock(code: &str) -> Value {
    strukt("Lock", vec![("code", Value::Str(code.into()))])
}

fn lock(code: &str) -> Lock {
    Lock { code: code.into() }
}

fn fields(value: &mut Value) -> Result<&mut Vec<(String, Value)>, ReflectError> {
    match value {
        Value::Struct { fields, .. } => Ok(fields),
        Value::Enum { payload, .. } => match payload.as_mut() {
            Value::Struct { fields, .. } => Ok(fields),
            other => Err(ReflectError::Migration(format!(
                "expected fields, found {}",
                other.kind_name()
            ))),
        },
        other => Err(ReflectError::Migration(format!(
            "expected fields, found {}",
            other.kind_name()
        ))),
    }
}

fn lock_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    let Some(at) = fields.iter().position(|(n, _)| n == "pins") else {
        return Err(ReflectError::Migration("a version 1 lock has pins".into()));
    };
    let Value::I32(pins) = fields.remove(at).1 else {
        return Err(ReflectError::Migration("pins is not a number".into()));
    };
    fields.push(("code".into(), Value::Str(format!("{pins:04}"))));
    Ok(())
}

fn signal_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    if matches!(value, Value::Enum { variant, .. } if variant == "On") {
        fields(value)?.push(("level".into(), Value::I32(1)));
    }
    Ok(())
}

fn vault_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    for (name, field) in fields.iter_mut() {
        if name == "lock" {
            *field = new_lock("reset");
        }
    }
    Ok(())
}

fn store_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    fields(value)?.push((
        "extras".into(),
        Value::List(vec![new_lock("x1"), new_lock("x2")]),
    ));
    Ok(())
}

fn shed_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    fields(value)?.push(("made".into(), new_lock("made")));
    Ok(())
}

fn hut_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    fields(value)?.push((
        "tag".into(),
        strukt("Tag", vec![("text", Value::Str("new".into()))]),
    ));
    Ok(())
}

fn cellar_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    let Some(at) = fields.iter().position(|(n, _)| n == "lock") else {
        return Err(ReflectError::Migration(
            "a version 1 cellar has a lock".into(),
        ));
    };
    let (_, lock) = fields.remove(at);
    fields.push(("locks".into(), Value::List(vec![lock])));
    Ok(())
}

fn loft_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    fields(value)?.retain(|(name, _)| name != "lose");
    Ok(())
}

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register_nested::<Spare>();
    registry.register_nested::<Ring>();
    registry.register_nested::<Pair>();
    registry.register_nested::<Gatehouse>();
    registry.register_nested::<Board>();
    registry.register_nested::<Deep>();
    registry.register_nested::<Node>();
    registry.register_nested::<Vault>();
    registry.register_nested::<Store>();
    registry.register_nested::<Shed>();
    registry.register_nested::<Hut>();
    registry.register_nested::<Cellar>();
    registry.register_nested::<Loft>();
    registry
}

fn base_migrations() -> MigrationSet {
    let mut set = MigrationSet::new();
    set.add(Migration::new("boxes::Lock", 1, lock_1_to_2))
        .unwrap();
    set.add(Migration::new("boxes::Signal", 1, signal_1_to_2))
        .unwrap();
    set.add(Migration::new("boxes::Hut", 1, hut_1_to_2))
        .unwrap();
    set.add(Migration::new("boxes::Cellar", 1, cellar_1_to_2))
        .unwrap();
    set
}

/// Every step, each saying what it wrote and dropped.
fn migrations() -> MigrationSet {
    let mut set = base_migrations();
    set.add(
        Migration::new("boxes::Vault", 1, vault_1_to_2)
            .writes_fields(&[("lock", &[("boxes::Lock", 2)])])
            .drops(&["boxes::Lock"]),
    )
    .unwrap();
    set.add(
        Migration::new("boxes::Store", 1, store_1_to_2)
            .writes_fields(&[("extras", &[("boxes::Lock", 2)])]),
    )
    .unwrap();
    set.add(Migration::new("boxes::Shed", 1, shed_1_to_2).writes(&[("boxes::Lock", 2)]))
        .unwrap();
    set.add(Migration::new("boxes::Loft", 1, loft_1_to_2).drops(&["boxes::Lock"]))
        .unwrap();
    set
}

/// A format 2 file as an older build of these types would have written it.
fn stored(versions: &[(&str, u16, u32)], value: &Value) -> Vec<u8> {
    let mut versions = versions.to_vec();
    versions.sort();
    let mut out = Vec::new();
    out.extend_from_slice(&VERSIONED_MAGIC);
    out.push(VERSIONED_FORMAT);
    out.extend_from_slice(&(versions.len() as u16).to_le_bytes());
    for (path, version, count) in versions {
        out.extend_from_slice(&(path.len() as u16).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
    }
    out.extend_from_slice(&to_binary(value));
    out
}

/// The same in header format 1, as a build before REFL-14 wrote it.
fn stored_1(versions: &[(&str, u16)], value: &Value) -> Vec<u8> {
    let mut versions = versions.to_vec();
    versions.sort();
    let mut out = Vec::new();
    out.extend_from_slice(&VERSIONED_MAGIC);
    out.push(1);
    out.extend_from_slice(&(versions.len() as u16).to_le_bytes());
    for (path, version) in versions {
        out.extend_from_slice(&(path.len() as u16).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&version.to_le_bytes());
    }
    out.extend_from_slice(&to_binary(value));
    out
}

fn load<T: FromReflect>(bytes: &[u8], migrations: &MigrationSet) -> Result<T, ReflectError> {
    let value = decode_versioned(bytes, T::type_info(), &registry(), migrations)?;
    T::from_value(&value)
}

fn save<T: Reflect>(value: &T) -> Vec<u8> {
    encode_versioned(T::type_info(), &value.to_value(), &registry()).unwrap()
}

#[test]
fn a_container_names_its_element_type() {
    assert_eq!(
        Vec::<Lock>::type_info().element_type().map(|t| t.path),
        Some("boxes::Lock")
    );
    assert_eq!(
        <[Lock; 2]>::type_info().element_type().map(|t| t.path),
        Some("boxes::Lock")
    );
    assert_eq!(
        Option::<Tag>::type_info().element_type().map(|t| t.path),
        Some("boxes::Tag")
    );
    let deep = Vec::<Option<Vec<Lock>>>::type_info();
    assert_eq!(deep.kind, TypeKind::List);
    let inner = deep.element_type().unwrap();
    assert_eq!(inner.kind, TypeKind::Option);
    assert_eq!(
        inner.element_type().unwrap().element_type().unwrap().path,
        "boxes::Lock"
    );
    // One description per element type, compared by the element's path.
    assert_ne!(Vec::<Lock>::type_info(), Vec::<Tag>::type_info());
    assert_eq!(Vec::<Lock>::type_info(), Vec::<Lock>::type_info());
    assert!(i32::type_info().element_type().is_none());
    assert!(Lock::type_info().element_type().is_none());
    // `Debug` names the element by path, and a type that is not a container is printed as
    // it was before.
    assert!(format!("{:?}", Vec::<Lock>::type_info()).contains("element_path: \"boxes::Lock\""));
    assert!(!format!("{:?}", Lock::type_info()).contains("element"));
}

#[test]
fn an_old_value_in_an_option_loads_migrated_and_is_listed_when_written() {
    let old = strukt("Spare", vec![("spare", some(old_lock(7)))]);
    let bytes = stored(&[("boxes::Spare", 1, 1), ("boxes::Lock", 1, 1)], &old);
    let spare: Spare = load(&bytes, &migrations()).unwrap();
    assert_eq!(spare.spare, Some(lock("0007")));
    // An old build's file (format 1) lists the lock too and loads the same.
    let bytes = stored_1(&[("boxes::Spare", 1), ("boxes::Lock", 1)], &old);
    assert_eq!(load::<Spare>(&bytes, &migrations()).unwrap(), spare);
    // Without the lock's step the load fails; the lock is not loaded as it was stored.
    let error = load::<Spare>(&bytes, &MigrationSet::new()).unwrap_err();
    assert!(
        matches!(error, ReflectError::MissingMigration { .. }),
        "{error}"
    );
    // Written, the lock is listed, with how many there are.
    assert_eq!(
        save(&spare),
        stored(
            &[("boxes::Spare", 1, 1), ("boxes::Lock", 2, 1)],
            &spare.to_value()
        )
    );
    let none = Spare { spare: None };
    assert_eq!(
        save(&none),
        stored(
            &[("boxes::Spare", 1, 1), ("boxes::Lock", 2, 0)],
            &none.to_value()
        )
    );
}

#[test]
fn an_old_value_in_a_vec_loads_migrated_and_is_listed_when_written() {
    let old = strukt(
        "Ring",
        vec![(
            "locks",
            Value::List(vec![old_lock(1), old_lock(2), old_lock(3)]),
        )],
    );
    let bytes = stored(&[("boxes::Ring", 1, 1), ("boxes::Lock", 1, 3)], &old);
    let ring: Ring = load(&bytes, &migrations()).unwrap();
    assert_eq!(ring.locks, [lock("0001"), lock("0002"), lock("0003")]);
    assert_eq!(
        save(&ring),
        stored(
            &[("boxes::Ring", 1, 1), ("boxes::Lock", 2, 3)],
            &ring.to_value()
        )
    );
    assert_eq!(
        load::<Ring>(&save(&ring), &MigrationSet::new()).unwrap(),
        ring
    );
}

#[test]
fn an_old_value_in_an_array_loads_migrated_and_is_listed_when_written() {
    let old = strukt(
        "Pair",
        vec![("pair", Value::List(vec![old_lock(4), old_lock(5)]))],
    );
    let bytes = stored(&[("boxes::Pair", 1, 1), ("boxes::Lock", 1, 2)], &old);
    let pair: Pair = load(&bytes, &migrations()).unwrap();
    assert_eq!(pair.pair, [lock("0004"), lock("0005")]);
    assert_eq!(
        save(&pair),
        stored(
            &[("boxes::Pair", 1, 1), ("boxes::Lock", 2, 2)],
            &pair.to_value()
        )
    );
}

#[test]
fn an_old_value_in_an_enum_variant_loads_migrated_and_is_listed_when_written() {
    let shut = strukt(
        "Gatehouse",
        vec![(
            "latch",
            variant("Shut", strukt("Shut", vec![("lock", old_lock(6))])),
        )],
    );
    let bytes = stored(
        &[
            ("boxes::Gatehouse", 1, 1),
            ("boxes::Latch", 1, 1),
            ("boxes::Lock", 1, 1),
        ],
        &shut,
    );
    let house: Gatehouse = load(&bytes, &migrations()).unwrap();
    assert_eq!(house.latch, Latch::Shut { lock: lock("0006") });
    // A tuple variant, with the enum as the root.
    let twin = variant(
        "Twin",
        strukt("Twin", vec![("0", old_lock(8)), ("1", old_lock(9))]),
    );
    let bytes = stored(&[("boxes::Latch", 1, 1), ("boxes::Lock", 1, 2)], &twin);
    let latch: Latch = load(&bytes, &migrations()).unwrap();
    assert_eq!(latch, Latch::Twin(lock("0008"), lock("0009")));
    // A unit variant holds nothing to migrate.
    let open = variant("Open", Value::Unit);
    let bytes = stored(&[("boxes::Latch", 1, 1), ("boxes::Lock", 1, 0)], &open);
    assert_eq!(load::<Latch>(&bytes, &migrations()).unwrap(), Latch::Open);
    // Written, the enum and the lock in its variants are listed.
    assert_eq!(
        save(&latch),
        stored(
            &[("boxes::Latch", 1, 1), ("boxes::Lock", 2, 2)],
            &latch.to_value()
        )
    );
    assert_eq!(
        save(&Latch::Open),
        stored(
            &[("boxes::Latch", 1, 1), ("boxes::Lock", 2, 0)],
            &Latch::Open.to_value()
        )
    );
}

#[test]
fn an_enum_held_in_a_container_migrates_and_walks_its_payload() {
    let on = |pins: i32| variant("On", strukt("On", vec![("lock", old_lock(pins))]));
    let old = strukt(
        "Board",
        vec![(
            "signals",
            Value::List(vec![on(1), variant("Off", Value::Unit), on(2)]),
        )],
    );
    let bytes = stored(
        &[
            ("boxes::Board", 1, 1),
            ("boxes::Signal", 1, 3),
            ("boxes::Lock", 1, 2),
        ],
        &old,
    );
    let board: Board = load(&bytes, &migrations()).unwrap();
    assert_eq!(
        board.signals,
        [
            Signal::On {
                lock: lock("0001"),
                level: 1
            },
            Signal::Off,
            Signal::On {
                lock: lock("0002"),
                level: 1
            },
        ]
    );
    assert_eq!(
        load::<Board>(&save(&board), &MigrationSet::new()).unwrap(),
        board
    );
}

#[test]
fn a_value_nested_in_containers_of_containers_is_reached() {
    let old = strukt(
        "Deep",
        vec![(
            "deep",
            Value::List(vec![
                some(Value::List(vec![old_lock(1), old_lock(2)])),
                variant("None", Value::Unit),
                some(Value::List(vec![])),
                some(Value::List(vec![old_lock(3)])),
            ]),
        )],
    );
    let bytes = stored(&[("boxes::Deep", 1, 1), ("boxes::Lock", 1, 3)], &old);
    let deep: Deep = load(&bytes, &migrations()).unwrap();
    assert_eq!(
        deep.deep,
        [
            Some(vec![lock("0001"), lock("0002")]),
            None,
            Some(vec![]),
            Some(vec![lock("0003")]),
        ]
    );
    assert_eq!(
        save(&deep),
        stored(
            &[("boxes::Deep", 1, 1), ("boxes::Lock", 2, 3)],
            &deep.to_value()
        )
    );
}

#[test]
fn an_unregistered_element_type_is_an_error_both_ways() {
    let mut registry = TypeRegistry::new();
    registry.register::<Ring>();
    let ring = Ring {
        locks: vec![lock("1")],
    };
    let error = encode_versioned(Ring::type_info(), &ring.to_value(), &registry).unwrap_err();
    assert_eq!(
        error.to_string(),
        "migration: field `locks` of boxes::Ring has the type boxes::Lock, which is \
         not registered, so its version cannot be recorded or migrated"
    );
    let bytes = stored(
        &[("boxes::Ring", 1, 1), ("boxes::Lock", 2, 1)],
        &ring.to_value(),
    );
    let loaded = decode_versioned(&bytes, Ring::type_info(), &registry, &migrations());
    assert_eq!(loaded.unwrap_err().to_string(), error.to_string());
}

fn tree(depth: u32, at: &mut i32, old: bool) -> Value {
    *at += 1;
    let lock = if old {
        old_lock(*at)
    } else {
        new_lock(&format!("{:04}", *at))
    };
    let kids = if depth == 0 {
        vec![]
    } else {
        vec![tree(depth - 1, at, old), tree(depth - 1, at, old)]
    };
    strukt("Node", vec![("lock", lock), ("kids", Value::List(kids))])
}

#[test]
fn a_self_holding_type_is_listed_once_and_walked_to_its_depth() {
    // A spine twenty nodes deep, each with a leaf beside it: 41 nodes.
    fn spine(depth: u32, at: &mut i32, old: bool) -> Value {
        *at += 1;
        let lock = if old {
            old_lock(*at)
        } else {
            new_lock(&format!("{:04}", *at))
        };
        let kids = if depth == 0 {
            vec![]
        } else {
            vec![tree(0, at, old), spine(depth - 1, at, old)]
        };
        strukt("Node", vec![("lock", lock), ("kids", Value::List(kids))])
    }
    let old = spine(20, &mut 0, true);
    let current = spine(20, &mut 0, false);
    let bytes = stored(&[("boxes::Node", 1, 41), ("boxes::Lock", 1, 41)], &old);
    let value = decode_versioned(&bytes, Node::type_info(), &registry(), &migrations()).unwrap();
    assert_eq!(value, current);
    let node = Node::from_value(&value).unwrap();
    assert_eq!(
        save(&node),
        stored(&[("boxes::Node", 1, 41), ("boxes::Lock", 2, 41)], &current)
    );
    // A bushy tree too.
    let old = tree(5, &mut 0, true);
    let bytes = stored(&[("boxes::Node", 1, 63), ("boxes::Lock", 1, 63)], &old);
    let value = decode_versioned(&bytes, Node::type_info(), &registry(), &migrations()).unwrap();
    assert_eq!(value, tree(5, &mut 0, false));
}

#[test]
fn a_step_that_replaces_a_value_in_place_names_its_field_and_is_read_at_that_version() {
    let old = strukt("Vault", vec![("lock", old_lock(1)), ("spare", old_lock(2))]);
    let bytes = stored(&[("boxes::Vault", 1, 1), ("boxes::Lock", 1, 2)], &old);
    let vault: Vault = load(&bytes, &migrations()).unwrap();
    // The replaced lock is read at the version the step wrote, so it is not run through the
    // lock's step again; the spare the file held is.
    assert_eq!(
        vault,
        Vault {
            lock: lock("reset"),
            spare: lock("0002")
        }
    );
    // Replacing the lock removed the one the file held there, which the step says in
    // `drops`; without that the load is short of a lock.
    let mut undropped = base_migrations();
    undropped
        .add(
            Migration::new("boxes::Vault", 1, vault_1_to_2)
                .writes_fields(&[("lock", &[("boxes::Lock", 2)])]),
        )
        .unwrap();
    let error = load::<Vault>(&bytes, &undropped).unwrap_err();
    assert!(error.to_string().contains("holds 2 values"), "{error}");
    // Without `writes_fields` the replaced lock is read at the file's version, which it is
    // not in: REFL-05's first limit.
    let mut unnamed = base_migrations();
    unnamed
        .add(Migration::new("boxes::Vault", 1, vault_1_to_2))
        .unwrap();
    let error = load::<Vault>(&bytes, &unnamed).unwrap_err();
    assert!(
        error.to_string().contains("version 1 lock has pins"),
        "{error}"
    );
}

#[test]
fn a_field_a_step_wrote_is_read_at_the_versions_it_names_inside_containers() {
    let old = strukt("Store", vec![("lock", old_lock(3))]);
    let bytes = stored(&[("boxes::Store", 1, 1), ("boxes::Lock", 1, 1)], &old);
    let store: Store = load(&bytes, &migrations()).unwrap();
    assert_eq!(
        store,
        Store {
            lock: lock("0003"),
            extras: vec![lock("x1"), lock("x2")],
        }
    );
    // A step that wrote a field and does not name the versioned type inside it is refused.
    let mut vague = base_migrations();
    vague
        .add(
            Migration::new("boxes::Store", 1, store_1_to_2)
                .writes_fields(&[("extras", &[("boxes::Tag", 1)])]),
        )
        .unwrap();
    let error = load::<Store>(&bytes, &vague).unwrap_err();
    assert_eq!(
        error.to_string(),
        "migration: a step of boxes::Store wrote field `extras` and does not say which \
         version of boxes::Lock it wrote there; name it in `writes_fields`"
    );
}

#[test]
fn a_created_value_above_version_1_that_no_step_names_is_refused() {
    let old = strukt("Shed", vec![("name", Value::Str("tools".into()))]);
    let mut unnamed = base_migrations();
    unnamed
        .add(Migration::new("boxes::Shed", 1, shed_1_to_2))
        .unwrap();
    // The file had no lock, so the lock the step made is in no layout the file names.
    let bytes = stored(&[("boxes::Shed", 1, 1)], &old);
    let error = load::<Shed>(&bytes, &unnamed).unwrap_err();
    assert_eq!(
        error.to_string(),
        "migration: field `made` of boxes::Shed holds a boxes::Lock that a step created \
         without saying which version it wrote; name it in the step's `writes` or `writes_fields`"
    );
    // Named, it loads.
    let shed: Shed = load(&bytes, &migrations()).unwrap();
    assert_eq!(shed.made, lock("made"));
    // A format 1 file keeps the old rule and takes the value to be current.
    let bytes = stored_1(&[("boxes::Shed", 1)], &old);
    assert_eq!(load::<Shed>(&bytes, &unnamed).unwrap(), shed);
}

#[test]
fn a_created_value_at_version_1_needs_no_name() {
    let old = strukt("Hut", vec![("name", Value::Str("hut".into()))]);
    let bytes = stored(&[("boxes::Hut", 1, 1)], &old);
    let hut: Hut = load(&bytes, &migrations()).unwrap();
    assert_eq!(hut.tag, Tag { text: "new".into() });
}

#[test]
fn a_value_moved_into_a_container_is_read_at_the_files_version() {
    let old = strukt("Cellar", vec![("lock", old_lock(12))]);
    let bytes = stored(&[("boxes::Cellar", 1, 1), ("boxes::Lock", 1, 1)], &old);
    let cellar: Cellar = load(&bytes, &migrations()).unwrap();
    assert_eq!(cellar.locks, [lock("0012")]);
}

#[test]
fn a_vanished_value_is_refused_even_when_another_of_its_type_was_met() {
    let old = strukt("Loft", vec![("keep", old_lock(1)), ("lose", old_lock(2))]);
    let mut undeclared = base_migrations();
    undeclared
        .add(Migration::new("boxes::Loft", 1, loft_1_to_2))
        .unwrap();
    let bytes = stored(&[("boxes::Loft", 1, 1), ("boxes::Lock", 1, 2)], &old);
    let error = load::<Loft>(&bytes, &undeclared).unwrap_err();
    assert_eq!(
        error.to_string(),
        "migration: boxes::Lock is stored at version 1, below this build's 2; the file \
         holds 2 values of it and 1 were found to migrate; a step that removes values of it \
         names it in `drops`"
    );
    // Format 1 has no counts: one lock met is enough, as it was.
    let bytes = stored_1(&[("boxes::Loft", 1), ("boxes::Lock", 1)], &old);
    assert_eq!(
        load::<Loft>(&bytes, &undeclared).unwrap().keep,
        lock("0001")
    );
}

#[test]
fn a_declared_drop_excuses_the_shortfall() {
    let old = strukt("Loft", vec![("keep", old_lock(1)), ("lose", old_lock(2))]);
    let bytes = stored(&[("boxes::Loft", 1, 1), ("boxes::Lock", 1, 2)], &old);
    assert_eq!(
        load::<Loft>(&bytes, &migrations()).unwrap().keep,
        lock("0001")
    );
    // A file that is short of values for no reason is refused: the count says two locks, the
    // body holds one.
    let one = strukt("Ring", vec![("locks", Value::List(vec![old_lock(1)]))]);
    let bytes = stored(&[("boxes::Ring", 1, 1), ("boxes::Lock", 1, 2)], &one);
    let error = load::<Ring>(&bytes, &migrations()).unwrap_err();
    assert!(error.to_string().contains("holds 2 values"), "{error}");
}

#[test]
fn a_type_with_no_values_in_the_file_needs_no_drop() {
    let old = strukt("Spare", vec![("spare", variant("None", Value::Unit))]);
    let bytes = stored(&[("boxes::Spare", 1, 1), ("boxes::Lock", 1, 0)], &old);
    assert_eq!(
        load::<Spare>(&bytes, &migrations()).unwrap(),
        Spare { spare: None }
    );
    // Format 1 cannot tell that from a value it missed, and refuses, as it did.
    let bytes = stored_1(&[("boxes::Spare", 1), ("boxes::Lock", 1)], &old);
    let error = load::<Spare>(&bytes, &migrations()).unwrap_err();
    assert!(error.to_string().contains("no value of it"), "{error}");
}

fn nothing(_: &mut Value) -> Result<(), ReflectError> {
    Ok(())
}

#[test]
fn the_check_reports_bad_writes() {
    assert!(
        migrations().check(&registry()).is_empty(),
        "{:?}",
        migrations().check(&registry())
    );
    let mut set = migrations();
    set.add(
        Migration::new("boxes::Signal", 2, nothing)
            .writes(&[("boxes::Gone", 1)])
            .writes_fields(&[("lock", &[("boxes::Lock", 3), ("boxes::Tag", 0)])]),
    )
    .unwrap();
    assert_eq!(
        set.check(&registry()),
        [
            "boxes::Signal has a migration 2 -> 3, past its version 2",
            "the migration boxes::Signal 2 -> 3 says it wrote boxes::Gone, which is not registered",
            "the migration boxes::Signal 2 -> 3 says it wrote boxes::Lock in field `lock` at \
             version 3, which it does not have (it is at 2)",
            "the migration boxes::Signal 2 -> 3 says it wrote boxes::Tag in field `lock` at \
             version 0, which it does not have (it is at 1)",
        ]
    );
}

#[test]
fn register_nested_registers_a_three_level_type() {
    // Board holds signals in a list, a signal holds a lock in a variant.
    let mut registry = TypeRegistry::new();
    registry.register_nested::<Board>();
    let paths: Vec<&str> = registry.iter().map(|t| t.path).collect();
    assert_eq!(paths, ["boxes::Board", "boxes::Lock", "boxes::Signal"]);
    // Through containers of containers, and a type that holds itself, once each.
    let mut registry = TypeRegistry::new();
    registry.register_nested::<Deep>();
    registry.register_nested::<Node>();
    let paths: Vec<&str> = registry.iter().map(|t| t.path).collect();
    assert_eq!(paths, ["boxes::Deep", "boxes::Lock", "boxes::Node"]);
    // And what it registers is enough to write.
    let board = Board {
        signals: vec![Signal::On {
            lock: lock("a"),
            level: 2,
        }],
    };
    assert!(encode_versioned(Board::type_info(), &board.to_value(), &registry).is_err());
    let mut registry = TypeRegistry::new();
    registry.register_nested::<Board>();
    assert!(encode_versioned(Board::type_info(), &board.to_value(), &registry).is_ok());
}

#[test]
fn the_same_value_gives_the_same_bytes() {
    let board = Board {
        signals: vec![
            Signal::Off,
            Signal::On {
                lock: lock("q"),
                level: 3,
            },
        ],
    };
    let first = save(&board);
    assert_eq!(first, save(&board.clone()));
    let again = Board::from_value(
        &decode_versioned(
            &first,
            Board::type_info(),
            &registry(),
            &MigrationSet::new(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(save(&again), first);
}

/// A small seeded generator, so the damage is the same on every run.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn damaged_format_2_bytes_never_panic() {
    let old = strukt(
        "Board",
        vec![(
            "signals",
            Value::List(vec![
                variant("On", strukt("On", vec![("lock", old_lock(1))])),
                variant("Off", Value::Unit),
            ]),
        )],
    );
    let good = stored(
        &[
            ("boxes::Board", 1, 1),
            ("boxes::Signal", 1, 2),
            ("boxes::Lock", 1, 1),
        ],
        &old,
    );
    let (registry, migrations) = (registry(), migrations());
    let decode = |bytes: &[u8]| decode_versioned(bytes, Board::type_info(), &registry, &migrations);
    assert!(decode(&good).is_ok());
    for len in 0..good.len() {
        assert!(decode(&good[..len]).is_err(), "length {len}");
    }
    let mut rng = Xorshift(0x5EED_1234_ABCD_0014);
    let mut refused = 0;
    for _ in 0..20_000 {
        let mut bytes = good.clone();
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(bytes.len());
            bytes[at] = rng.next() as u8;
        }
        if decode(&bytes).is_err() {
            refused += 1;
        }
    }
    assert!(refused > 1_000, "{refused}");
}
