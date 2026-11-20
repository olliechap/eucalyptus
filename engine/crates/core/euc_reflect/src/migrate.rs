//! Versioned types and migrations (REFL-05).
//!
//! A reflected type has a version, `#[reflect(version = N)]`, starting at 1
//! ([`TypeInfo::version`]). When a type changes in a way old data cannot load as it is (a
//! field removed, a field's meaning changed), its version goes up and a [`Migration`] says how
//! to turn a value of the old version into the next one. Migrations work on the [`Value`] tree,
//! one step at a time, and a [`MigrationSet`] runs the chain from the stored version to the
//! current one. A missing step is an error: old data is never loaded by guessing, and fields
//! are never dropped silently (REFL-D3).
//!
//! [`encode_versioned`] and [`decode_versioned`] are the persistent form: the value's binary
//! encoding behind a small header that records the version of the root type and of every
//! versioned type nested in it, so each is migrated on load.
//!
//! ```text
//! magic "MERV", format u8 = 1, type_count u16,
//! type_count × (path_len u16, UTF-8 type path, version u16)     ascending by path, root included
//! body: `to_binary` of the value
//! ```
//!
//! Nested types are found by walking struct fields. A derived field carries its type
//! ([`FieldInfo::field_type`]), so the nested type is known however the source spelt it; it
//! must be in the [`TypeRegistry`], and one that is not is an error. A field described by hand
//! is looked up by its written name, and a name more than one registered type could answer to
//! is an error too. No field with a versioned type is skipped silently, when writing or when
//! loading. On load, a type the file lists at an older version must be met on the walk: a
//! listed type whose value was never found to migrate fails the load.
//!
//! A value inside a container (`Vec<T>`, `Option<T>`) or an enum variant is not reached by the
//! walk, because their `TypeInfo` does not name the element type yet (ECS-21): a change to
//! such a type is migrated by the type that holds the container.

use std::collections::{BTreeMap, BTreeSet};

use crate::registry::{short_name, NameError};
use crate::{
    from_binary, to_binary, FieldInfo, ReflectError, TypeInfo, TypeKind, TypeRegistry, Value,
};

/// The first four bytes of a versioned value.
pub const VERSIONED_MAGIC: [u8; 4] = *b"MERV";
/// The header format [`encode_versioned`] writes.
pub const VERSIONED_FORMAT: u8 = 1;

/// One step of a type's history: turns a value of version `from` into version `from + 1`.
///
/// Migrations are code, registered at startup, and reviewed by a person: they are the only
/// place old data is reinterpreted.
#[derive(Clone, Copy)]
pub struct Migration {
    /// The type's [`TypeInfo::path`].
    pub type_path: &'static str,
    /// The version this step reads. It writes `from + 1`.
    pub from: u16,
    pub apply: fn(&mut Value) -> Result<(), ReflectError>,
    /// Nested values this step creates, as `(type path, version written)`. A step that adds
    /// a field of another versioned type writes that value in the layout the type had when
    /// the step was written, and says so here, so the value is migrated on from there as
    /// the nested type goes on changing. Empty for a step that creates none.
    ///
    /// It applies to the fields the value's chain added, and to everything inside them. A
    /// field that was there before the chain keeps the version the file gives its type, so a
    /// file that also holds an older value of the same type migrates each from the right
    /// version.
    pub writes: &'static [(&'static str, u16)],
}

impl std::fmt::Debug for Migration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Migration({} {} -> {})",
            self.type_path,
            self.from,
            self.from + 1
        )
    }
}

/// The migrations a program knows, by type and version. Owned by whoever loads data (a save
/// loader, the cook, a hot reload); there is no process-wide set, so two worlds or two tests
/// never share one by accident.
#[derive(Clone, Debug, Default)]
pub struct MigrationSet {
    steps: BTreeMap<(&'static str, u16), Migration>,
}

impl MigrationSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a step. Refused when the type already has a step from that version, or when
    /// `from` is 0 (versions start at 1) or `u16::MAX`.
    pub fn add(&mut self, migration: Migration) -> Result<(), ReflectError> {
        if migration.from == 0 || migration.from == u16::MAX {
            return Err(ReflectError::Migration(format!(
                "{} has a migration from version {}, which no type can have",
                migration.type_path, migration.from
            )));
        }
        let key = (migration.type_path, migration.from);
        if self.steps.contains_key(&key) {
            return Err(ReflectError::Migration(format!(
                "{} already has a migration from version {}",
                migration.type_path, migration.from
            )));
        }
        self.steps.insert(key, migration);
        Ok(())
    }

    /// Number of steps.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The versions of `info` that have no step to the next one, below its current version:
    /// empty when data of every older version can be loaded.
    pub fn missing_steps(&self, info: &TypeInfo) -> Vec<u16> {
        (1..info.version)
            .filter(|from| !self.steps.contains_key(&(info.path, *from)))
            .collect()
    }

    /// The review rule as a check: every registered type above version 1 has its whole chain,
    /// and no step names a type the registry lacks or a version the type has not reached.
    /// Returns one line per problem; empty when the set and the registry agree.
    pub fn check(&self, registry: &TypeRegistry) -> Vec<String> {
        let mut problems = Vec::new();
        for info in registry.iter() {
            for from in self.missing_steps(info) {
                problems.push(format!(
                    "{} is at version {} and has no migration {from} -> {}",
                    info.path,
                    info.version,
                    from + 1
                ));
            }
        }
        for (path, from) in self.steps.keys() {
            match registry.get(path) {
                None => problems.push(format!(
                    "a migration {from} -> {} names {path}, which is not registered",
                    from + 1
                )),
                Some(info) if *from >= info.version => problems.push(format!(
                    "{path} has a migration {from} -> {}, past its version {}",
                    from + 1,
                    info.version
                )),
                Some(_) => {}
            }
        }
        problems
    }

    /// Brings `value`, stored at version `from` of `info`, to the type's current version by
    /// running each step in turn. A value already current is left alone. Nested values are
    /// not touched: [`decode_versioned`] walks those.
    pub fn migrate(
        &self,
        info: &TypeInfo,
        from: u16,
        value: &mut Value,
    ) -> Result<(), ReflectError> {
        self.run_chain(info, from, value, &mut BTreeMap::new())
    }

    /// [`Self::migrate`], noting in `written` the nested values the steps say they created
    /// (the first step to name a type wins).
    fn run_chain(
        &self,
        info: &TypeInfo,
        from: u16,
        value: &mut Value,
        written: &mut BTreeMap<&'static str, u16>,
    ) -> Result<(), ReflectError> {
        if from > info.version {
            return Err(ReflectError::FutureVersion {
                type_name: info.path.to_string(),
                found: from,
                current: info.version,
            });
        }
        if from == 0 {
            return Err(ReflectError::Migration(format!(
                "{} is stored at version 0; versions start at 1",
                info.path
            )));
        }
        for step in from..info.version {
            let Some(migration) = self.steps.get(&(info.path, step)) else {
                return Err(ReflectError::MissingMigration {
                    type_name: info.path.to_string(),
                    from: step,
                    to: step + 1,
                });
            };
            (migration.apply)(value)?;
            for (path, version) in migration.writes {
                written.entry(path).or_insert(*version);
            }
        }
        Ok(())
    }
}

/// The versioned type nested in `field` of `holder`, or `None` for a field that holds none
/// the walk reaches (a primitive, a container, an opaque type).
///
/// A derived field says which type it has ([`FieldInfo::field_type`]), so the type is found
/// by identity however the source spelt it. Such a type must be registered: one that is not
/// would be left out of [`MigrationSet::check`], so it is an error, not a skip.
///
/// A field described by hand has only its written `type_name`. That is looked up as a path,
/// then by its last segment, so `locks::Lock` finds `game::locks::Lock`. A segment that more
/// than one registered type has is an error: the field's type is one of them and nothing
/// says which. A name no registered type has is a field with nothing to migrate.
fn field_type(
    holder: &TypeInfo,
    field: &FieldInfo,
    registry: &TypeRegistry,
) -> Result<Option<&'static TypeInfo>, ReflectError> {
    if let Some(info) = field.field_type() {
        return match info.kind {
            TypeKind::Struct | TypeKind::TupleStruct | TypeKind::Enum => {
                if registry.get(info.path).is_none() {
                    return Err(ReflectError::Migration(format!(
                        "field `{}` of {} has the type {}, which is not registered, so its \
                         version cannot be recorded or migrated",
                        field.name, holder.path, info.path
                    )));
                }
                Ok(Some(info))
            }
            // Containers do not name their element type yet (ECS-21): see the module doc.
            TypeKind::Primitive
            | TypeKind::List
            | TypeKind::Map
            | TypeKind::Option
            | TypeKind::Opaque => Ok(None),
        };
    }
    if let Some(info) = registry.get(field.type_name) {
        return Ok(Some(info));
    }
    match registry.resolve(short_name(field.type_name)) {
        Ok(info) => Ok(Some(info)),
        Err(NameError::Ambiguous { candidates, .. }) => Err(ReflectError::Migration(format!(
            "field `{}` of {} is written as `{}`, which could be any of {}; its version \
             cannot be recorded or migrated",
            field.name,
            holder.path,
            field.type_name,
            candidates.join(", ")
        ))),
        Err(_) => Ok(None),
    }
}

fn too_deep() -> ReflectError {
    ReflectError::Binary("versioned value nests too deep".into())
}

/// Collects the versions of `info` and of every versioned type nested in its fields.
fn collect_versions(
    info: &'static TypeInfo,
    registry: &TypeRegistry,
    out: &mut BTreeMap<&'static str, u16>,
    depth: u32,
) -> Result<(), ReflectError> {
    if depth > 64 {
        return Err(too_deep());
    }
    if out.insert(info.path, info.version).is_some() {
        return Ok(());
    }
    for field in info.fields {
        if let Some(nested) = field_type(info, field, registry)? {
            collect_versions(nested, registry, out, depth + 1)?;
        }
    }
    Ok(())
}

/// Encodes `value`, a value of the type `info`, with the versions needed to migrate it later.
/// A field whose nested type cannot be told (see the module doc) is an error.
pub fn encode_versioned(
    info: &'static TypeInfo,
    value: &Value,
    registry: &TypeRegistry,
) -> Result<Vec<u8>, ReflectError> {
    let mut versions = BTreeMap::new();
    collect_versions(info, registry, &mut versions, 0)?;
    let Ok(count) = u16::try_from(versions.len()) else {
        return Err(ReflectError::Binary("more than 65,535 nested types".into()));
    };
    let mut out = Vec::new();
    out.extend_from_slice(&VERSIONED_MAGIC);
    out.push(VERSIONED_FORMAT);
    out.extend_from_slice(&count.to_le_bytes());
    for (path, version) in &versions {
        let Ok(len) = u16::try_from(path.len()) else {
            return Err(ReflectError::Binary(format!(
                "type path {path} is too long"
            )));
        };
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&version.to_le_bytes());
    }
    out.extend_from_slice(&to_binary(value));
    Ok(out)
}

/// Decodes a value written by [`encode_versioned`] as the type `info`, migrating the root and
/// every nested versioned type to the versions this build has. Bad bytes, a version newer than
/// this build and a missing migration are errors; no input panics.
pub fn decode_versioned(
    bytes: &[u8],
    info: &'static TypeInfo,
    registry: &TypeRegistry,
    migrations: &MigrationSet,
) -> Result<Value, ReflectError> {
    let bad = |why: &str| ReflectError::Binary(format!("versioned value: {why}"));
    if bytes.len() < 7 || bytes[..4] != VERSIONED_MAGIC {
        return Err(bad("the magic is not MERV"));
    }
    if bytes[4] != VERSIONED_FORMAT {
        return Err(bad("unknown header format"));
    }
    let count = u16::from_le_bytes([bytes[5], bytes[6]]);
    let mut at = 7usize;
    let mut stored: BTreeMap<&str, u16> = BTreeMap::new();
    let mut last: Option<&str> = None;
    for _ in 0..count {
        let Some(len) = bytes.get(at..at + 2) else {
            return Err(bad("the type table is cut short"));
        };
        let len = usize::from(u16::from_le_bytes([len[0], len[1]]));
        at += 2;
        let (Some(raw), Some(version)) =
            (bytes.get(at..at + len), bytes.get(at + len..at + len + 2))
        else {
            return Err(bad("the type table is cut short"));
        };
        at += len + 2;
        let Ok(path) = std::str::from_utf8(raw) else {
            return Err(bad("a type path is not UTF-8"));
        };
        if last.is_some_and(|last| path <= last) {
            return Err(bad("the type table is out of order"));
        }
        last = Some(path);
        stored.insert(path, u16::from_le_bytes([version[0], version[1]]));
    }
    let Some(root_version) = stored.get(info.path).copied() else {
        return Err(ReflectError::Type {
            name: info.path.to_string(),
            expected: info.path.to_string(),
            found: "a value of another type".to_string(),
        });
    };
    let mut value = from_binary(&bytes[at..])?;
    let mut walk = Walk {
        stored: &stored,
        registry,
        migrations,
        walked: BTreeSet::new(),
    };
    walk.migrate_tree(info, root_version, &mut value, None, 0)?;
    // Every type the file lists at another version than this build's must have been met on
    // the walk, where its chain ran. One that was not would load as it was stored.
    for (path, version) in &stored {
        let Some(listed) = registry.get(path) else {
            continue;
        };
        if *version == listed.version || walk.walked.contains(listed.path) {
            continue;
        }
        if *version > listed.version {
            return Err(ReflectError::FutureVersion {
                type_name: listed.path.to_string(),
                found: *version,
                current: listed.version,
            });
        }
        return Err(ReflectError::Migration(format!(
            "{} is stored at version {version}, below this build's {}, and no value of it \
             was found to migrate",
            listed.path, listed.version
        )));
    }
    Ok(value)
}

/// One load's walk over the value tree.
struct Walk<'a> {
    /// The file's type table.
    stored: &'a BTreeMap<&'a str, u16>,
    registry: &'a TypeRegistry,
    migrations: &'a MigrationSet,
    /// The types a value of which the walk met and brought to the current version.
    walked: BTreeSet<&'static str>,
}

impl Walk<'_> {
    /// Migrates `value` (a value of `info` stored at `from`), then the versioned types in its
    /// fields. The node goes first: its steps put nested values where the current layout has
    /// them, still at their own stored versions, and the walk then finds them there.
    ///
    /// `by_step` is `None` for a value the file held. For a value a migration step created,
    /// it is that step's chain's `writes`: nothing under such a value was in the file, so the
    /// file's type table says nothing about it.
    fn migrate_tree(
        &mut self,
        info: &'static TypeInfo,
        from: u16,
        value: &mut Value,
        by_step: Option<&BTreeMap<&'static str, u16>>,
        depth: u32,
    ) -> Result<(), ReflectError> {
        if depth > 64 {
            return Err(too_deep());
        }
        // The fields the value has before its chain runs: one that is there only afterwards
        // was created by a step.
        let before: BTreeSet<String> = match value {
            Value::Struct { fields, .. } if from < info.version => {
                fields.iter().map(|(name, _)| name.clone()).collect()
            }
            _ => BTreeSet::new(),
        };
        let mut written = BTreeMap::new();
        self.migrations.run_chain(info, from, value, &mut written)?;
        self.walked.insert(info.path);
        if info.kind != TypeKind::Struct {
            return Ok(());
        }
        let Value::Struct { fields, .. } = value else {
            return Ok(());
        };
        for field in info.fields {
            let Some(nested) = field_type(info, field, self.registry)? else {
                continue;
            };
            let Some((_, nested_value)) = fields.iter_mut().find(|(name, _)| name == field.name)
            else {
                continue;
            };
            // What the value's surroundings say about the type: the file's table, or, under
            // a value a step created, that step's `writes`.
            let around = match by_step {
                Some(writes) => writes.get(nested.path),
                None => self.stored.get(nested.path),
            };
            let here = written.get(nested.path);
            let created = from < info.version && !before.contains(field.name);
            // A field this node's chain created is at the version the chain says it wrote,
            // even when the file lists the type for a value somewhere else. A field that was
            // there before is at the version its surroundings give. Each falls back to the
            // other (a step may move a value to a new name, or replace one in place), and
            // failing both the value is taken to be current.
            let (nested_from, nested_by_step) = match (created, here, around) {
                (true, Some(version), _) | (false, Some(version), None) => {
                    (*version, Some(&written))
                }
                (_, _, Some(version)) => (*version, by_step),
                (_, None, None) => (nested.version, by_step),
            };
            self.migrate_tree(nested, nested_from, nested_value, nested_by_step, depth + 1)?;
        }
        Ok(())
    }
}
