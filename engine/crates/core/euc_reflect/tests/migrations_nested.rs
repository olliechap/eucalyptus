//! REFL-05: how a nested versioned type is found, and which version a nested value is read
//! at. No field with a versioned type is skipped silently, when writing or when loading.

use euc_reflect::{
    decode_versioned, encode_versioned, to_binary, FieldInfo, FromReflect, Migration, MigrationSet,
    Reflect, ReflectError, TypeInfo, TypeKind, TypeRegistry, Value, VERSIONED_MAGIC,
};

/// Two types share the short name `Lock`; only `locks::Lock` has a history.
mod locks {
    use euc_reflect::Reflect;

    /// Version 1 was `{ pin: i32 }`; version 2 is a text code.
    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(version = 2, path = "nested::locks::Lock")]
    pub struct Lock {
        pub code: String,
    }
}

mod canals {
    use euc_reflect::Reflect;

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(path = "nested::canals::Lock")]
    pub struct Lock {
        pub depth: i32,
    }
}

/// A lock that is never registered.
mod loose {
    use euc_reflect::Reflect;

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(version = 2, path = "nested::loose::Lock")]
    pub struct Lock {
        pub code: String,
    }
}

type AliasedLock = locks::Lock;

/// Every field spells the lock's type another way. None is the type's path, and with
/// `canals::Lock` registered the short name `Lock` is not unique either.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "nested::Gate")]
struct Gate {
    qualified: locks::Lock,
    from_self: self::locks::Lock,
    from_crate: crate::locks::Lock,
    aliased: AliasedLock,
    canal: canals::Lock,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "nested::Shed")]
struct Shed {
    lock: loose::Lock,
}

/// A case holds a lock and has no history of its own.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "nested::Case")]
struct Case {
    lock: locks::Lock,
}

/// Version 1 was `{ main: Lock }`. Version 2 gained `spare` and `case`, both created by the
/// step with locks in the version 2 layout.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "nested::Vault")]
struct Vault {
    main: locks::Lock,
    spare: locks::Lock,
    case: Case,
}

/// Version 1 was `{ lock: Lock }`; version 2 dropped the lock for a count.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(version = 2, path = "nested::Crate")]
struct Crate {
    count: i32,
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

fn fields(value: &mut Value) -> Result<&mut Vec<(String, Value)>, ReflectError> {
    match value {
        Value::Struct { fields, .. } => Ok(fields),
        other => Err(ReflectError::Migration(format!(
            "expected a struct, found {}",
            other.kind_name()
        ))),
    }
}

fn lock_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    let Some(at) = fields.iter().position(|(n, _)| n == "pin") else {
        return Err(ReflectError::Migration("no field pin".to_string()));
    };
    let Value::I32(pin) = fields.remove(at).1 else {
        return Err(ReflectError::Migration("pin is not a number".to_string()));
    };
    fields.push(("code".to_string(), Value::Str(format!("{pin:04}"))));
    Ok(())
}

fn new_lock(code: &str) -> Value {
    strukt("Lock", vec![("code", Value::Str(code.to_string()))])
}

fn old_lock(pin: i32) -> Value {
    strukt("Lock", vec![("pin", Value::I32(pin))])
}

/// Written when locks were already at version 2.
fn vault_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    fields.push(("spare".to_string(), new_lock("spare")));
    fields.push((
        "case".to_string(),
        strukt("Case", vec![("lock", new_lock("cased"))]),
    ));
    Ok(())
}

fn crate_1_to_2(value: &mut Value) -> Result<(), ReflectError> {
    let fields = fields(value)?;
    fields.retain(|(name, _)| name != "lock");
    fields.push(("count".to_string(), Value::I32(0)));
    Ok(())
}

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register::<locks::Lock>();
    registry.register::<canals::Lock>();
    registry.register::<Gate>();
    registry.register::<Case>();
    registry.register::<Vault>();
    registry.register::<Crate>();
    registry
}

fn migrations() -> MigrationSet {
    let mut set = MigrationSet::new();
    set.add(Migration::new("nested::locks::Lock", 1, lock_1_to_2))
        .unwrap();
    set.add(
        Migration::new("nested::Vault", 1, vault_1_to_2)
            .writes(&[("nested::Case", 1), ("nested::locks::Lock", 2)]),
    )
    .unwrap();
    set.add(Migration::new("nested::Crate", 1, crate_1_to_2))
        .unwrap();
    set
}

/// A versioned value as an older build would have written it.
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

fn message(error: &ReflectError) -> String {
    error.to_string()
}

fn gate() -> Gate {
    let lock = |code: &str| locks::Lock {
        code: code.to_string(),
    };
    Gate {
        qualified: lock("a"),
        from_self: lock("b"),
        from_crate: lock("c"),
        aliased: lock("d"),
        canal: canals::Lock { depth: 3 },
    }
}

#[test]
fn the_derive_records_each_fields_type_however_it_is_spelt() {
    let info = Gate::type_info();
    let written: Vec<&str> = info.fields.iter().map(|f| f.type_name).collect();
    assert_eq!(
        written,
        [
            "locks::Lock",
            "self::locks::Lock",
            "crate::locks::Lock",
            "AliasedLock",
            "canals::Lock"
        ]
    );
    let paths: Vec<&str> = info
        .fields
        .iter()
        .map(|f| f.field_type().expect("a derived field").path)
        .collect();
    assert_eq!(
        paths,
        [
            "nested::locks::Lock",
            "nested::locks::Lock",
            "nested::locks::Lock",
            "nested::locks::Lock",
            "nested::canals::Lock"
        ]
    );
    // A field described by hand has no type of its own to give.
    assert!(FieldInfo::new("lock", "Lock").field_type().is_none());
}

#[test]
fn a_qualified_or_shared_name_is_still_recorded_when_writing() {
    let gate = gate();
    let bytes = encode_versioned(Gate::type_info(), &gate.to_value(), &registry()).unwrap();
    assert_eq!(
        bytes,
        written_now(
            &[
                ("nested::Gate", 1, 1),
                ("nested::canals::Lock", 1, 1),
                ("nested::locks::Lock", 2, 4)
            ],
            &gate.to_value()
        )
    );
}

#[test]
fn a_qualified_or_shared_name_is_still_migrated_when_loading() {
    let old = strukt(
        "Gate",
        vec![
            ("qualified", old_lock(1)),
            ("from_self", old_lock(2)),
            ("from_crate", old_lock(3)),
            ("aliased", old_lock(4)),
            ("canal", strukt("Lock", vec![("depth", Value::I32(3))])),
        ],
    );
    let bytes = stored(
        &[
            ("nested::Gate", 1),
            ("nested::canals::Lock", 1),
            ("nested::locks::Lock", 1),
        ],
        &old,
    );
    let value = decode_versioned(&bytes, Gate::type_info(), &registry(), &migrations()).unwrap();
    let gate = Gate::from_value(&value).unwrap();
    assert_eq!(
        [
            gate.qualified.code.as_str(),
            gate.from_self.code.as_str(),
            gate.from_crate.code.as_str(),
            gate.aliased.code.as_str()
        ],
        ["0001", "0002", "0003", "0004"]
    );
    assert_eq!(gate.canal.depth, 3);
    // Without the lock's step the load fails: it is not loaded as it was stored.
    let error =
        decode_versioned(&bytes, Gate::type_info(), &registry(), &MigrationSet::new()).unwrap_err();
    assert!(
        matches!(
            &error,
            ReflectError::MissingMigration { type_name, from: 1, to: 2 }
                if type_name == "nested::locks::Lock"
        ),
        "{error:?}"
    );
}

#[test]
fn a_nested_type_that_is_not_registered_is_an_error_both_ways() {
    let shed = Shed {
        lock: loose::Lock {
            code: "x".to_string(),
        },
    };
    let registry = registry();
    let error = encode_versioned(Shed::type_info(), &shed.to_value(), &registry).unwrap_err();
    let text = message(&error);
    assert!(
        text.contains("`lock`")
            && text.contains("nested::Shed")
            && text.contains("nested::loose::Lock")
            && text.contains("not registered"),
        "{text}"
    );
    let bytes = stored(&[("nested::Shed", 1)], &shed.to_value());
    let error = decode_versioned(&bytes, Shed::type_info(), &registry, &migrations()).unwrap_err();
    assert!(message(&error).contains("not registered"), "{error:?}");
}

/// A type described by hand: its fields carry only the type's name as written.
fn by_hand(written: &'static str) -> &'static TypeInfo {
    let fields: &'static [FieldInfo] = Box::leak(Box::new([FieldInfo::new("lock", written)]));
    Box::leak(Box::new(
        TypeInfo::leaf("Chest", TypeKind::Struct)
            .with_path("nested::Chest")
            .with_fields(fields),
    ))
}

#[test]
fn a_hand_written_field_resolves_by_whole_trailing_segments() {
    let mut registry = TypeRegistry::new();
    registry.register::<locks::Lock>();
    let old = strukt("Chest", vec![("lock", old_lock(7))]);
    let current = strukt("Chest", vec![("lock", new_lock("0007"))]);
    for written in [
        "nested::locks::Lock",
        "locks::Lock",
        "Lock",
        "crate::locks::Lock",
        "self::Lock",
        "super::super::locks::Lock",
    ] {
        let info = by_hand(written);
        assert_eq!(
            encode_versioned(info, &current, &registry).unwrap(),
            written_now(
                &[("nested::Chest", 1, 1), ("nested::locks::Lock", 2, 1)],
                &current
            ),
            "{written}"
        );
        let bytes = stored(&[("nested::Chest", 1), ("nested::locks::Lock", 1)], &old);
        assert_eq!(
            decode_versioned(&bytes, info, &registry, &migrations()).unwrap(),
            current,
            "{written}"
        );
    }
    // A written path whose segments do not end a registered path names no registered type,
    // even when its last segment is one's short name: `other::Lock` is not `locks::Lock`.
    for written in [
        "other::Lock",
        "nested::other::Lock",
        "ocks::Lock",
        "Vec<locks::Lock>",
    ] {
        let info = by_hand(written);
        assert_eq!(
            encode_versioned(info, &current, &registry).unwrap(),
            written_now(&[("nested::Chest", 1, 1)], &current),
            "{written}"
        );
        let bytes = stored(&[("nested::Chest", 1)], &current);
        assert_eq!(
            decode_versioned(&bytes, info, &registry, &migrations()).unwrap(),
            current,
            "{written}"
        );
    }
}

#[test]
fn a_hand_written_field_can_give_its_type_itself() {
    // With the type given, the written name is not consulted: it may be anything, and a
    // second registered `Lock` does not make it ambiguous.
    let fields: &'static [FieldInfo] = Box::leak(Box::new([
        FieldInfo::new("lock", "Lock").with_type_info(<locks::Lock as Reflect>::type_info)
    ]));
    let info: &'static TypeInfo = Box::leak(Box::new(
        TypeInfo::leaf("Chest", TypeKind::Struct)
            .with_path("nested::Chest")
            .with_fields(fields),
    ));
    let old = strukt("Chest", vec![("lock", old_lock(7))]);
    let bytes = stored(&[("nested::Chest", 1), ("nested::locks::Lock", 1)], &old);
    assert_eq!(
        decode_versioned(&bytes, info, &registry(), &migrations()).unwrap(),
        strukt("Chest", vec![("lock", new_lock("0007"))])
    );
}

#[test]
fn a_hand_written_field_two_types_could_answer_to_is_an_error_both_ways() {
    // Both locks are registered, so `Lock` names neither one.
    let registry = registry();
    for written in ["Lock", "self::Lock"] {
        let info = by_hand(written);
        let value = strukt("Chest", vec![("lock", new_lock("1"))]);
        let error = encode_versioned(info, &value, &registry).unwrap_err();
        let text = message(&error);
        assert!(
            text.contains("nested::canals::Lock, nested::locks::Lock") && text.contains(written),
            "{text}"
        );
        let bytes = stored(&[("nested::Chest", 1)], &value);
        let error = decode_versioned(&bytes, info, &registry, &migrations()).unwrap_err();
        assert_eq!(message(&error), text);
    }
    // One more segment, or the whole path, names one type.
    for written in ["locks::Lock", "nested::locks::Lock"] {
        let info = by_hand(written);
        let value = strukt("Chest", vec![("lock", new_lock("1"))]);
        assert_eq!(
            encode_versioned(info, &value, &registry).unwrap(),
            written_now(
                &[("nested::Chest", 1, 1), ("nested::locks::Lock", 2, 1)],
                &value
            ),
            "{written}"
        );
    }
}

/// A newtype around a lock, and a holder of one.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "nested::Sealed")]
struct Sealed(locks::Lock, i32);

#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "nested::Yard")]
struct Yard {
    sealed: Sealed,
}

#[test]
fn a_tuple_struct_is_walked_like_a_struct() {
    let mut registry = registry();
    registry.register::<Sealed>();
    registry.register::<Yard>();
    let old_sealed = strukt("Sealed", vec![("0", old_lock(9)), ("1", Value::I32(4))]);
    let sealed = Sealed(
        locks::Lock {
            code: "0009".to_string(),
        },
        4,
    );
    // Writing lists the lock inside the tuple struct, as root and as a field.
    assert_eq!(
        encode_versioned(Sealed::type_info(), &sealed.to_value(), &registry).unwrap(),
        written_now(
            &[("nested::Sealed", 1, 1), ("nested::locks::Lock", 2, 1)],
            &sealed.to_value()
        )
    );
    // As the root.
    let bytes = stored(
        &[("nested::Sealed", 1), ("nested::locks::Lock", 1)],
        &old_sealed,
    );
    let value = decode_versioned(&bytes, Sealed::type_info(), &registry, &migrations()).unwrap();
    assert_eq!(Sealed::from_value(&value).unwrap(), sealed);
    // As a field of a struct.
    let old_yard = strukt("Yard", vec![("sealed", old_sealed)]);
    let bytes = stored(
        &[
            ("nested::Sealed", 1),
            ("nested::Yard", 1),
            ("nested::locks::Lock", 1),
        ],
        &old_yard,
    );
    let value = decode_versioned(&bytes, Yard::type_info(), &registry, &migrations()).unwrap();
    assert_eq!(Yard::from_value(&value).unwrap(), Yard { sealed });
}

/// A generic holder: the derive cannot record what `inner` is.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "nested::Holder")]
struct Holder<T> {
    count: i32,
    inner: T,
}

/// A type that holds itself through a container, beside a lock.
#[derive(Clone, Debug, PartialEq, Reflect)]
#[reflect(path = "nested::Tree")]
struct Tree {
    kids: Vec<Self>,
    lock: locks::Lock,
}

#[test]
fn a_generic_field_is_refused_both_ways_and_self_is_recorded() {
    let mut registry = registry();
    registry.register::<Holder<locks::Lock>>();
    registry.register::<Tree>();
    let info = Holder::<locks::Lock>::type_info();
    // A field that names no parameter is recorded as usual; the generic one is marked.
    let (count, inner) = (&info.fields[0], &info.fields[1]);
    assert_eq!(count.field_type().map(|t| t.path), Some("i32"));
    assert!(!count.type_unrecorded);
    assert!(inner.type_unrecorded && inner.field_type().is_none());

    let holder = Holder {
        count: 1,
        inner: locks::Lock {
            code: "x".to_string(),
        },
    };
    let error = encode_versioned(info, &holder.to_value(), &registry).unwrap_err();
    let text = message(&error);
    assert!(
        text.contains("`inner`")
            && text.contains("nested::Holder")
            && text.contains("a generic field cannot be versioned"),
        "{text}"
    );
    // Loading refuses it too: the old lock is not passed through unmigrated.
    let old = strukt(
        "Holder",
        vec![("count", Value::I32(1)), ("inner", old_lock(3))],
    );
    for versions in [
        &[("nested::Holder", 1)][..],
        &[("nested::Holder", 1), ("nested::locks::Lock", 1)][..],
    ] {
        let error =
            decode_versioned(&stored(versions, &old), info, &registry, &migrations()).unwrap_err();
        assert_eq!(message(&error), text);
    }

    // `Self` in a type with no parameters is the type: `Vec<Self>` is recorded as the
    // container it is, and the type still writes and loads.
    let tree = Tree::type_info();
    assert!(tree.fields.iter().all(|field| !field.type_unrecorded));
    assert_eq!(
        tree.fields[0].field_type().map(|t| t.kind),
        Some(TypeKind::List)
    );
    let value = Tree {
        kids: vec![],
        lock: locks::Lock {
            code: "0005".to_string(),
        },
    };
    assert_eq!(
        encode_versioned(tree, &value.to_value(), &registry).unwrap(),
        written_now(
            &[("nested::Tree", 1, 1), ("nested::locks::Lock", 2, 1)],
            &value.to_value()
        )
    );
    let old = strukt(
        "Tree",
        vec![("kids", Value::List(vec![])), ("lock", old_lock(5))],
    );
    let bytes = stored(&[("nested::Tree", 1), ("nested::locks::Lock", 1)], &old);
    let loaded = decode_versioned(&bytes, tree, &registry, &migrations()).unwrap();
    assert_eq!(Tree::from_value(&loaded).unwrap(), value);
}

#[test]
fn a_listed_type_below_its_version_that_no_value_was_found_for_is_refused() {
    // A plain type lists a lock at version 1, and nothing on the walk is a lock.
    let value = strukt("Case", vec![]);
    let info: &'static TypeInfo = Box::leak(Box::new(
        TypeInfo::leaf("Empty", TypeKind::Struct).with_path("nested::Empty"),
    ));
    let bytes = stored(&[("nested::Empty", 1), ("nested::locks::Lock", 1)], &value);
    let error = decode_versioned(&bytes, info, &registry(), &migrations()).unwrap_err();
    let text = message(&error);
    assert!(
        text.contains("nested::locks::Lock")
            && text.contains("version 1")
            && text.contains("no value of it was found"),
        "{text}"
    );
    // The same holds for a newer version than this build has.
    let bytes = stored(&[("nested::Empty", 1), ("nested::locks::Lock", 3)], &value);
    let error = decode_versioned(&bytes, info, &registry(), &migrations()).unwrap_err();
    assert!(
        matches!(
            error,
            ReflectError::FutureVersion {
                found: 3,
                current: 2,
                ..
            }
        ),
        "{error:?}"
    );
    // A listed type at its current version, or one this build does not know, is no trouble.
    let bytes = stored(
        &[
            ("nested::Empty", 1),
            ("nested::gone::Lock", 1),
            ("nested::locks::Lock", 2),
        ],
        &value,
    );
    assert!(decode_versioned(&bytes, info, &registry(), &migrations()).is_ok());
}

#[test]
fn a_step_that_removes_the_only_value_of_an_old_type_is_refused() {
    // The crate's step drops its lock and does not say so. The file still lists the lock at
    // version 1 and no lock is left to migrate, so the load is refused, not passed with a
    // type unmigrated.
    let old = strukt("Crate", vec![("lock", old_lock(5))]);
    let bytes = stored(&[("nested::Crate", 1), ("nested::locks::Lock", 1)], &old);
    let error =
        decode_versioned(&bytes, Crate::type_info(), &registry(), &migrations()).unwrap_err();
    let text = message(&error);
    assert!(
        text.contains("no value of it was found") && text.contains("`drops`"),
        "{text}"
    );
}

/// The lock's step, and the crate's step declaring that it drops the lock.
fn migrations_with_a_declared_drop() -> MigrationSet {
    let mut set = MigrationSet::new();
    set.add(Migration::new("nested::locks::Lock", 1, lock_1_to_2))
        .unwrap();
    set.add(Migration::new("nested::Crate", 1, crate_1_to_2).drops(&["nested::locks::Lock"]))
        .unwrap();
    set
}

#[test]
fn a_step_that_says_it_drops_a_type_may_remove_its_only_value() {
    let old = strukt("Crate", vec![("lock", old_lock(5))]);
    let bytes = stored(&[("nested::Crate", 1), ("nested::locks::Lock", 1)], &old);
    let value = decode_versioned(
        &bytes,
        Crate::type_info(),
        &registry(),
        &migrations_with_a_declared_drop(),
    )
    .unwrap();
    assert_eq!(Crate::from_value(&value).unwrap(), Crate { count: 0 });
    // The declaration excuses only the type it names.
    let bytes = stored(
        &[
            ("nested::Crate", 1),
            ("nested::Vault", 1),
            ("nested::locks::Lock", 1),
        ],
        &old,
    );
    let error = decode_versioned(
        &bytes,
        Crate::type_info(),
        &registry(),
        &migrations_with_a_declared_drop(),
    )
    .unwrap_err();
    assert!(message(&error).contains("nested::Vault"), "{error:?}");
}

#[test]
fn a_declared_drop_counts_only_when_its_step_ran() {
    // The crate is already at version 2, so its step does not run. A lock listed at version
    // 1 with no value to migrate is refused although a registered step declares the drop.
    let current = strukt("Crate", vec![("count", Value::I32(3))]);
    let bytes = stored(
        &[("nested::Crate", 2), ("nested::locks::Lock", 1)],
        &current,
    );
    let error = decode_versioned(
        &bytes,
        Crate::type_info(),
        &registry(),
        &migrations_with_a_declared_drop(),
    )
    .unwrap_err();
    assert!(
        message(&error).contains("no value of it was found"),
        "{error:?}"
    );
}

#[test]
fn a_value_a_step_created_is_read_at_the_version_the_step_wrote() {
    // The file holds an old lock in `main`, so it lists locks at version 1. The vault's step
    // then adds `spare` and `case`, with locks in the version 2 layout: those are read at
    // 2, as the step says, and only `main` goes through the lock's migration.
    let old = strukt("Vault", vec![("main", old_lock(12))]);
    let bytes = stored(&[("nested::Vault", 1), ("nested::locks::Lock", 1)], &old);
    let value = decode_versioned(&bytes, Vault::type_info(), &registry(), &migrations()).unwrap();
    assert_eq!(
        Vault::from_value(&value).unwrap(),
        Vault {
            main: locks::Lock {
                code: "0012".to_string()
            },
            spare: locks::Lock {
                code: "spare".to_string()
            },
            case: Case {
                lock: locks::Lock {
                    code: "cased".to_string()
                }
            },
        }
    );
}

#[test]
fn a_current_value_with_old_nested_values_reads_each_at_the_files_version() {
    // No step runs on the vault, so every lock in it is at the file's version.
    let stored_vault = strukt(
        "Vault",
        vec![
            ("main", old_lock(1)),
            ("spare", old_lock(2)),
            ("case", strukt("Case", vec![("lock", old_lock(3))])),
        ],
    );
    let bytes = stored(
        &[
            ("nested::Case", 1),
            ("nested::Vault", 2),
            ("nested::locks::Lock", 1),
        ],
        &stored_vault,
    );
    let value = decode_versioned(&bytes, Vault::type_info(), &registry(), &migrations()).unwrap();
    let vault = Vault::from_value(&value).unwrap();
    assert_eq!(
        [
            vault.main.code.as_str(),
            vault.spare.code.as_str(),
            vault.case.lock.code.as_str()
        ],
        ["0001", "0002", "0003"]
    );
}
