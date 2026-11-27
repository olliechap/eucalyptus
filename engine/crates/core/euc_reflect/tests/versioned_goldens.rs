//! REFL-14: bytes `encode_versioned` wrote before REFL-14 (header format 1, on `main` at
//! d636759) still load. The hex below was written by that build and is not regenerated.

use euc_reflect::{
    decode_versioned, encode_versioned, FromReflect, Migration, MigrationSet, Reflect,
    ReflectError, TypeRegistry, Value,
};

/// The lock as it is now. Version 1 was `{ pins: i32 }`.
mod now {
    use euc_reflect::Reflect;

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(version = 2, path = "golden::Lock")]
    pub struct Lock {
        pub pins: i32,
        pub keyed: bool,
    }

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(path = "golden::Hinge")]
    pub enum Hinge {
        Left,
        Right { lock: Lock },
    }

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(version = 3, path = "golden::Door")]
    pub struct Door {
        pub name: String,
        pub lock: Lock,
        pub spare: Option<Lock>,
        pub keys: Vec<Lock>,
        pub pair: [Lock; 2],
        pub hinge: Hinge,
    }
}

/// The same door when its lock was at version 1.
mod then {
    use euc_reflect::Reflect;

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(version = 1, path = "golden::Lock")]
    pub struct Lock {
        pub pins: i32,
    }

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(path = "golden::Hinge")]
    pub enum Hinge {
        Left,
        Right { lock: Lock },
    }

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(version = 3, path = "golden::Door")]
    pub struct Door {
        pub name: String,
        pub lock: Lock,
        pub spare: Option<Lock>,
        pub keys: Vec<Lock>,
        pub pair: [Lock; 2],
        pub hinge: Hinge,
    }
}

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register::<now::Lock>();
    registry.register::<now::Hinge>();
    registry.register::<now::Door>();
    registry
}

fn now_door() -> now::Door {
    let lock = |pins: i32, keyed: bool| now::Lock { pins, keyed };
    now::Door {
        name: "front".into(),
        lock: lock(5, true),
        spare: Some(lock(6, false)),
        keys: vec![lock(7, true), lock(8, false)],
        pair: [lock(9, true), lock(10, true)],
        hinge: now::Hinge::Right {
            lock: lock(11, false),
        },
    }
}

fn then_door() -> then::Door {
    let lock = |pins: i32| then::Lock { pins };
    then::Door {
        name: "back".into(),
        lock: lock(5),
        spare: Some(lock(6)),
        keys: vec![lock(7), lock(8)],
        pair: [lock(9), lock(10)],
        hinge: then::Hinge::Right { lock: lock(11) },
    }
}

/// Hex, possibly over several lines, as bytes.
fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn lock_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let Value::Struct { fields, .. } = value else {
        return Err(ReflectError::Migration("a lock is a struct".into()));
    };
    fields.push(("keyed".into(), Value::Bool(false)));
    Ok(())
}

fn migrations() -> MigrationSet {
    let mut set = MigrationSet::new();
    set.add(Migration::new("golden::Lock", 1, lock_1_to_2))
        .unwrap();
    set
}

/// A door whose locks were all written by the current build loads as it was written, with
/// or without the lock's step.
#[test]
fn format_1_bytes_of_current_values_load_the_same() {
    let bytes = unhex(include_str!("goldens/door_now_pre_refl14.hex"));
    assert_eq!(bytes[4], 1, "header format 1");
    for set in [MigrationSet::new(), migrations()] {
        let value = decode_versioned(&bytes, now::Door::type_info(), &registry(), &set).unwrap();
        assert_eq!(value, now_door().to_value());
    }
    // The same door written today is format 2 and loads the same.
    let again =
        encode_versioned(now::Door::type_info(), &now_door().to_value(), &registry()).unwrap();
    assert_eq!(again[4], 2);
    let value = decode_versioned(&again, now::Door::type_info(), &registry(), &migrations());
    assert_eq!(value.unwrap(), now_door().to_value());
}

/// A door written when the lock was at version 1. Before REFL-14 only the `lock` field was
/// migrated: the locks in `spare`, `keys`, `pair` and the hinge loaded in the version 1 layout
/// (`{ pins }`, no `keyed`), which `now::Door::from_value` then refused. Now every lock is
/// migrated; the fields the old reader migrated decode to what they did.
#[test]
fn format_1_bytes_of_old_values_load_with_every_lock_migrated() {
    let bytes = unhex(include_str!("goldens/door_then_pre_refl14.hex"));
    assert_eq!(bytes[4], 1, "header format 1");
    let value =
        decode_versioned(&bytes, now::Door::type_info(), &registry(), &migrations()).unwrap();
    let door = now::Door::from_value(&value).unwrap();
    let lock = |pins: i32| now::Lock { pins, keyed: false };
    assert_eq!(
        door,
        now::Door {
            name: "back".into(),
            lock: lock(5),
            spare: Some(lock(6)),
            keys: vec![lock(7), lock(8)],
            pair: [lock(9), lock(10)],
            hinge: now::Hinge::Right { lock: lock(11) },
        }
    );
    // The value as `then` wrote it, before the walk.
    assert_eq!(
        euc_reflect::from_binary(
            &bytes[bytes.len() - euc_reflect::to_binary(&then_door().to_value()).len()..]
        )
        .unwrap(),
        then_door().to_value()
    );
    // Without the lock's step it is refused, as before.
    assert!(matches!(
        decode_versioned(
            &bytes,
            now::Door::type_info(),
            &registry(),
            &MigrationSet::new()
        ),
        Err(ReflectError::MissingMigration { .. })
    ));
}
