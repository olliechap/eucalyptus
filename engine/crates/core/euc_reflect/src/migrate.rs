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
//! Nested types are found by walking struct fields whose type is in the [`TypeRegistry`].
//! A value inside a container (`Vec<T>`, `Option<T>`) or an enum variant is not reached that
//! way, because their `TypeInfo` does not name the element type yet (ECS-21): a change to
//! such a type is migrated by the type that holds the container.

use std::collections::BTreeMap;

use crate::{from_binary, to_binary, ReflectError, TypeInfo, TypeKind, TypeRegistry, Value};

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

/// The registered type a field's `type_name` names: its path, or its short name while only
/// one registered type has it.
fn field_type(registry: &TypeRegistry, type_name: &str) -> Option<&'static TypeInfo> {
    registry
        .get(type_name)
        .or_else(|| registry.resolve(type_name).ok())
}

/// Collects the versions of `info` and of every registered struct type nested in its fields.
fn collect_versions(
    info: &'static TypeInfo,
    registry: &TypeRegistry,
    out: &mut BTreeMap<&'static str, u16>,
    depth: u32,
) {
    if depth > 64 || out.insert(info.path, info.version).is_some() {
        return;
    }
    for field in info.fields {
        if let Some(nested) = field_type(registry, field.type_name) {
            collect_versions(nested, registry, out, depth + 1);
        }
    }
}

/// Encodes `value`, a value of the type `info`, with the versions needed to migrate it later.
pub fn encode_versioned(
    info: &'static TypeInfo,
    value: &Value,
    registry: &TypeRegistry,
) -> Result<Vec<u8>, ReflectError> {
    let mut versions = BTreeMap::new();
    collect_versions(info, registry, &mut versions, 0);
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
    migrate_tree(
        info,
        root_version,
        &mut value,
        &stored,
        registry,
        migrations,
        0,
    )?;
    Ok(value)
}

/// Migrates `value` (a value of `info` stored at `from`), then the registered struct types
/// in its fields. The node goes first: its steps put nested values where the current layout
/// has them, still at their own stored versions, and the walk then finds them there.
fn migrate_tree(
    info: &'static TypeInfo,
    from: u16,
    value: &mut Value,
    stored: &BTreeMap<&str, u16>,
    registry: &TypeRegistry,
    migrations: &MigrationSet,
    depth: u32,
) -> Result<(), ReflectError> {
    if depth > 64 {
        return Err(ReflectError::Binary(
            "versioned value nests too deep".into(),
        ));
    }
    let mut written = BTreeMap::new();
    migrations.run_chain(info, from, value, &mut written)?;
    if info.kind != TypeKind::Struct {
        return Ok(());
    }
    let Value::Struct { fields, .. } = value else {
        return Ok(());
    };
    for field in info.fields {
        let Some(nested) = field_type(registry, field.type_name) else {
            continue;
        };
        let Some((_, nested_value)) = fields.iter_mut().find(|(name, _)| name == field.name) else {
            continue;
        };
        // The file says what version a nested value is at. One the file does not list was
        // created by this node's migration, which says what it wrote; failing both, the
        // value is taken to be current.
        let nested_from = stored
            .get(nested.path)
            .or_else(|| written.get(nested.path))
            .copied()
            .unwrap_or(nested.version);
        migrate_tree(
            nested,
            nested_from,
            nested_value,
            stored,
            registry,
            migrations,
            depth + 1,
        )?;
    }
    Ok(())
}
