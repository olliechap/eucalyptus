//! REFL-05's gate: a type's history as registered migrations, and old data loaded through
//! them. The fixture is a door that changed twice and holds a lock that changed once.

use euc_reflect::{
    decode_versioned, encode_versioned, to_binary, FromReflect, Migration, MigrationSet, Reflect,
    ReflectError, TypeRegistry, Value, VERSIONED_MAGIC,
};

/// Version 1 was `{ open: bool, hp: i32 }`.
/// Version 2 changed the meaning of open: `{ openness: f32, hp: i32 }`.
/// Version 3 dropped `hp` for `armour` (a tenth of it) and gained a lock.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 3, path = "fixture::Door")]
struct Door {
    openness: f32,
    armour: i32,
    lock: Lock,
    /// Added later with a default: old data loads without a migration.
    #[reflect(default)]
    creaks: bool,
}

/// Version 1 was `{ pin: i32 }`; version 2 is a text code and a count of tries.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "fixture::Lock")]
struct Lock {
    code: String,
    tries: i32,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "fixture::Plain")]
struct Plain {
    n: i32,
}

fn fields(value: &mut Value) -> Result<&mut Vec<(String, Value)>, ReflectError> {
    match value {
        Value::Struct { fields, .. } => Ok(fields),
        other => Err(ReflectError::Migration(format!(
            "expected a struct, found {}",
            other.kind_name()
        ))),
    }
}

fn take(fields: &mut Vec<(String, Value)>, name: &str) -> Result<Value, ReflectError> {
    let at = fields
        .iter()
        .position(|(n, _)| n == name)
        .ok_or_else(|| ReflectError::Migration(format!("no field {name}")))?;
    Ok(fields.remove(at).1)
}

fn door_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    let open = take(fields, "open")?;
    let openness = if open == Value::Bool(true) { 1.0 } else { 0.0 };
    fields.insert(0, ("openness".to_string(), Value::F32(openness)));
    Ok(())
}

fn door_2_to_3(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    let Value::I32(hp) = take(fields, "hp")? else {
        return Err(ReflectError::Migration("hp is not a number".to_string()));
    };
    fields.push(("armour".to_string(), Value::I32(hp / 10)));
    // A door from before locks gets an unlocked one, written at the lock's first version: the
    // lock's own migration brings it up to date.
    fields.push((
        "lock".to_string(),
        Value::Struct {
            name: "Lock".to_string(),
            fields: vec![("pin".to_string(), Value::I32(0))],
        },
    ));
    Ok(())
}

fn lock_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    let Value::I32(pin) = take(fields, "pin")? else {
        return Err(ReflectError::Migration("pin is not a number".to_string()));
    };
    fields.push(("code".to_string(), Value::Str(format!("{pin:04}"))));
    fields.push(("tries".to_string(), Value::I32(0)));
    Ok(())
}

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register::<Door>();
    registry.register::<Lock>();
    registry.register::<Plain>();
    registry
}

fn migrations() -> MigrationSet {
    type Step = fn(&mut Value) -> Result<(), ReflectError>;
    type Writes = &'static [(&'static str, u16)];
    let steps: [(&str, u16, Step, Writes); 3] = [
        ("fixture::Door", 1, door_1_to_2, &[]),
        // The step that gave doors a lock was written when locks were at version 1.
        ("fixture::Door", 2, door_2_to_3, &[("fixture::Lock", 1)]),
        ("fixture::Lock", 1, lock_1_to_2, &[]),
    ];
    let mut set = MigrationSet::new();
    for (type_path, from, apply, writes) in steps {
        set.add(Migration::new(type_path, from, apply).writes(writes))
            .unwrap();
    }
    set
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

/// A versioned value as an older build would have written it: the header with the versions
/// given, then the value.
fn stored(versions: &[(&str, u16)], value: &Value) -> Vec<u8> {
    let mut versions = versions.to_vec();
    versions.sort();
    let mut out = Vec::new();
    out.extend_from_slice(&VERSIONED_MAGIC);
    // Header format 1: how a build before REFL-14 wrote it.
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

/// A versioned value as this build writes it: header format 2, each type with its version
/// and how many values of it the body holds.
fn written_now(versions: &[(&str, u16, u32)], value: &Value) -> Vec<u8> {
    let mut versions = versions.to_vec();
    versions.sort();
    let mut out = Vec::new();
    out.extend_from_slice(&VERSIONED_MAGIC);
    out.push(2);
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

fn load(bytes: &[u8]) -> Result<Door, ReflectError> {
    let value = decode_versioned(bytes, Door::type_info(), &registry(), &migrations())?;
    Door::from_value(&value)
}

#[test]
fn the_derive_carries_the_version() {
    assert_eq!(Door::type_info().version, 3);
    assert_eq!(Lock::type_info().version, 2);
    assert_eq!(Plain::type_info().version, 1);
    assert_eq!(i32::type_info().version, 1);
}

#[test]
fn a_v1_door_loads_through_both_steps() {
    let v1 = strukt(
        "Door",
        vec![("open", Value::Bool(true)), ("hp", Value::I32(250))],
    );
    let door = load(&stored(&[("fixture::Door", 1)], &v1)).unwrap();
    assert_eq!(
        door,
        Door {
            openness: 1.0,
            armour: 25,
            lock: Lock {
                code: "0000".to_string(),
                tries: 0
            },
            creaks: false,
        }
    );
}

#[test]
fn a_v2_door_loads_through_the_last_step() {
    let v2 = strukt(
        "Door",
        vec![("openness", Value::F32(0.25)), ("hp", Value::I32(99))],
    );
    let door = load(&stored(&[("fixture::Door", 2)], &v2)).unwrap();
    assert_eq!((door.openness, door.armour), (0.25, 9));
    assert_eq!(door.lock.code, "0000");
}

#[test]
fn a_current_door_with_an_old_lock_migrates_only_the_lock() {
    let old_lock = strukt("Lock", vec![("pin", Value::I32(42))]);
    let v3 = strukt(
        "Door",
        vec![
            ("openness", Value::F32(0.5)),
            ("armour", Value::I32(7)),
            ("lock", old_lock),
        ],
    );
    let door = load(&stored(&[("fixture::Door", 3), ("fixture::Lock", 1)], &v3)).unwrap();
    assert_eq!(
        door,
        Door {
            openness: 0.5,
            armour: 7,
            lock: Lock {
                code: "0042".to_string(),
                tries: 0
            },
            // The field added with a default is absent in old data and loads as the default.
            creaks: false,
        }
    );
}

#[test]
fn current_data_round_trips_untouched() {
    let door = Door {
        openness: 0.75,
        armour: 3,
        lock: Lock {
            code: "9".to_string(),
            tries: 2,
        },
        creaks: true,
    };
    let registry = registry();
    let bytes = encode_versioned(Door::type_info(), &door.to_value(), &registry).unwrap();
    // The header lists the door and the lock nested in it, by path.
    assert_eq!(
        bytes,
        written_now(
            &[("fixture::Door", 3, 1), ("fixture::Lock", 2, 1)],
            &door.to_value()
        )
    );
    // No migrations are needed, so none need be registered.
    let value =
        decode_versioned(&bytes, Door::type_info(), &registry, &MigrationSet::new()).unwrap();
    assert_eq!(Door::from_value(&value).unwrap(), door);
    // A type with no nested types lists itself alone.
    let plain =
        encode_versioned(Plain::type_info(), &Plain { n: 1 }.to_value(), &registry).unwrap();
    assert_eq!(
        plain,
        written_now(&[("fixture::Plain", 1, 1)], &Plain { n: 1 }.to_value())
    );
}

#[test]
fn a_missing_step_is_an_error_not_a_guess() {
    let v1 = strukt(
        "Door",
        vec![("open", Value::Bool(false)), ("hp", Value::I32(10))],
    );
    let bytes = stored(&[("fixture::Door", 1)], &v1);
    let mut only_first = MigrationSet::new();
    only_first
        .add(Migration::new("fixture::Door", 1, door_1_to_2))
        .unwrap();
    assert_eq!(
        decode_versioned(&bytes, Door::type_info(), &registry(), &only_first)
            .unwrap_err()
            .to_string(),
        "no migration fixture::Door 2 -> 3"
    );
    // The same for a nested type.
    let old_lock = strukt("Lock", vec![("pin", Value::I32(1))]);
    let v3 = strukt(
        "Door",
        vec![
            ("openness", Value::F32(0.0)),
            ("armour", Value::I32(0)),
            ("lock", old_lock),
        ],
    );
    let bytes = stored(&[("fixture::Door", 3), ("fixture::Lock", 1)], &v3);
    assert_eq!(
        decode_versioned(&bytes, Door::type_info(), &registry(), &MigrationSet::new())
            .unwrap_err()
            .to_string(),
        "no migration fixture::Lock 1 -> 2"
    );
}

#[test]
fn data_from_a_newer_build_is_refused() {
    let value = strukt("Door", vec![("anything", Value::I32(1))]);
    for versions in [
        vec![("fixture::Door", 4)],
        vec![("fixture::Door", 3), ("fixture::Lock", 9)],
    ] {
        let mut value = value.clone();
        if versions.len() == 2 {
            value = strukt(
                "Door",
                vec![
                    ("openness", Value::F32(0.0)),
                    ("armour", Value::I32(0)),
                    ("lock", strukt("Lock", vec![])),
                ],
            );
        }
        let err = load(&stored(&versions, &value)).unwrap_err();
        assert!(matches!(err, ReflectError::FutureVersion { .. }), "{err:?}");
    }
    let text = load(&stored(&[("fixture::Door", 4)], &value))
        .unwrap_err()
        .to_string();
    assert_eq!(
        text,
        "fixture::Door is stored at version 4, newer than this build's 3"
    );
}

#[test]
fn a_value_of_another_type_or_version_zero_is_refused() {
    let plain = Plain { n: 1 }.to_value();
    let bytes = stored(&[("fixture::Plain", 1)], &plain);
    assert!(matches!(
        decode_versioned(&bytes, Door::type_info(), &registry(), &migrations()),
        Err(ReflectError::Type { .. })
    ));
    let zero = stored(&[("fixture::Door", 0)], &plain);
    assert!(matches!(
        decode_versioned(&zero, Door::type_info(), &registry(), &migrations()),
        Err(ReflectError::Migration(_))
    ));
}

#[test]
fn a_migration_that_fails_stops_the_load() {
    // A v2 door whose hp is text: the step reports it.
    let v2 = strukt(
        "Door",
        vec![
            ("openness", Value::F32(0.0)),
            ("hp", Value::Str("lots".to_string())),
        ],
    );
    assert_eq!(
        load(&stored(&[("fixture::Door", 2)], &v2))
            .unwrap_err()
            .to_string(),
        "migration: hp is not a number"
    );
}

#[test]
fn the_set_refuses_a_second_step_from_the_same_version() {
    let mut set = migrations();
    assert_eq!(set.len(), 3);
    assert!(!set.is_empty());
    let again = Migration::new("fixture::Door", 1, door_1_to_2);
    assert_eq!(format!("{again:?}"), "Migration(fixture::Door 1 -> 2)");
    assert!(matches!(set.add(again), Err(ReflectError::Migration(_))));
    for from in [0, u16::MAX] {
        let bad = Migration::new("fixture::Door", from, door_1_to_2);
        assert!(set.add(bad).is_err());
    }
    assert_eq!(set.len(), 3);
}

#[test]
fn the_check_finds_a_version_bump_without_its_migration() {
    let registry = registry();
    assert!(migrations().check(&registry).is_empty());
    assert!(migrations().missing_steps(Door::type_info()).is_empty());
    // Nothing registered: every bumped type is reported, step by step.
    let none = MigrationSet::new();
    assert_eq!(none.missing_steps(Door::type_info()), [1, 2]);
    assert_eq!(none.missing_steps(Plain::type_info()), [0u16; 0]);
    assert_eq!(
        none.check(&registry),
        [
            "fixture::Door is at version 3 and has no migration 1 -> 2",
            "fixture::Door is at version 3 and has no migration 2 -> 3",
            "fixture::Lock is at version 2 and has no migration 1 -> 2",
        ]
    );
    // A step for a type that is not registered, and one past a type's version.
    let mut stray = migrations();
    stray
        .add(Migration::new("fixture::Gone", 1, lock_1_to_2))
        .unwrap();
    stray
        .add(Migration::new("fixture::Plain", 1, lock_1_to_2))
        .unwrap();
    assert_eq!(
        stray.check(&registry),
        [
            "a migration 1 -> 2 names fixture::Gone, which is not registered",
            "fixture::Plain has a migration 1 -> 2, past its version 1",
        ]
    );
}

#[test]
fn damaged_bytes_never_panic() {
    let door = Door {
        openness: 0.75,
        armour: 3,
        lock: Lock {
            code: "1234".to_string(),
            tries: 2,
        },
        creaks: true,
    };
    let registry = registry();
    let migrations = migrations();
    let good = encode_versioned(Door::type_info(), &door.to_value(), &registry).unwrap();
    for len in 0..good.len() {
        assert!(
            decode_versioned(&good[..len], Door::type_info(), &registry, &migrations).is_err(),
            "length {len}"
        );
    }
    // A small generator, so the test needs nothing outside this crate.
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut refused = 0;
    for _ in 0..20_000 {
        let mut bytes = good.clone();
        for _ in 0..1 + next() % 4 {
            let at = (next() % bytes.len() as u64) as usize;
            bytes[at] = next() as u8;
        }
        match decode_versioned(&bytes, Door::type_info(), &registry, &migrations) {
            // Whatever decodes either is a door or is refused by `from_value`.
            Ok(value) => {
                let _ = Door::from_value(&value);
            }
            Err(_) => refused += 1,
        }
    }
    assert!(refused > 5_000, "{refused}");
}
