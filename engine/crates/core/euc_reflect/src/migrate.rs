//! Versioned types and migrations (REFL-05, REFL-14).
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
//! magic "MERV", format u8 = 2, type_count u16,
//! type_count × (path_len u16, UTF-8 type path, version u16, count u32)
//!                                         ascending by path, root included
//! body: `to_binary` of the value
//! ```
//!
//! `count` is how many values of the type the body holds. Format 1, which every file written
//! before REFL-14 has, is the same without `count`, and still loads.
//!
//! **What the walks reach.** A struct, tuple struct or enum is a node: its type is listed,
//! and on load its chain runs. From a node the walks follow every field of a struct or tuple
//! struct, every field of the enum variant a value holds, and the elements of lists
//! (`Vec<T>`, `[T; N]`) and options ([`TypeInfo::element_type`]) to any depth. Primitives,
//! opaque types and maps hold nothing the walks can see. The type table lists every node type
//! reachable from the root by type, so it does not depend on which lists are empty.
//!
//! A derived field carries its type ([`FieldInfo::field_type`]), so the nested type is known
//! however the source spelt it; a node type it reaches must be in the [`TypeRegistry`], and
//! one that is not is an error ([`TypeRegistry::register_nested`] registers a whole tree). A
//! derived field whose type names a generic parameter of its holder cannot be recorded and is
//! an error. A field described by hand gives its type with [`FieldInfo::with_type_info`];
//! without it, its written name is matched against the registered paths by whole trailing
//! segments, and more than one match is an error. No field is skipped silently, when writing
//! or when loading.
//!
//! **Which version a nested value is read at.** A value the file held is at the version the
//! file's table gives its type: one build wrote every value of a type at one version. A value
//! a step created is at the version the step says it wrote, in [`Migration::writes_fields`]
//! for the field it wrote or [`Migration::writes`] for the type. In a format 2 file a value
//! whose type the file does not list can only have been created by a step, and one whose type
//! is above version 1 and that no step names fails the load.
//!
//! **The check after the walk.** For each type the file lists below this build's version, the
//! values of it the walk met that the file held are counted; fewer than the file's `count`
//! fails the load unless a step that ran names the type in `drops`. Format 1 files have no
//! counts and keep REFL-05's rule: some value of the type met, or the type dropped.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    from_binary, to_binary, FieldInfo, ReflectError, TypeInfo, TypeKind, TypeRegistry, Value,
};

/// The first four bytes of a versioned value.
pub const VERSIONED_MAGIC: [u8; 4] = *b"MERV";
/// The header format [`encode_versioned`] writes. [`decode_versioned`] reads it and format 1.
pub const VERSIONED_FORMAT: u8 = 2;
/// The header format written before REFL-14: no `count` per type.
const FORMAT_1: u8 = 1;

/// A struct's or a variant's field values, by name.
type FieldValues = Vec<(String, Value)>;
/// Versions by type path.
type Versions = BTreeMap<&'static str, u16>;
/// The version a nested value is read at, the versions under it (`None`: the file's), and
/// whether the file held the value.
type ReadAt<'n> = (u16, Option<&'n Versions>, bool);

/// The versions of the types inside one field a step wrote, as `(type path, version)`.
pub type FieldWrites = &'static [(&'static str, u16)];

/// One step of a type's history: turns a value of version `from` into version `from + 1`.
///
/// Migrations are code, registered at startup, and reviewed by a person: they are the only
/// place old data is reinterpreted.
///
/// Built with [`Migration::new`] and the `writes`, `writes_fields` and `drops` builders;
/// `#[non_exhaustive]`, so a new field does not break the migrations games have written.
///
/// ```
/// use euc_reflect::{Migration, ReflectError, Value};
/// fn crate_1_to_2(_value: &mut Value) -> Result<(), ReflectError> {
///     Ok(())
/// }
/// const STEP: Migration = Migration::new("game::Crate", 1, crate_1_to_2)
///     .writes(&[("game::Label", 1)])
///     .writes_fields(&[("lid", &[("game::Lock", 2)])])
///     .drops(&["game::Seal"]);
/// assert_eq!((STEP.from, STEP.drops), (1, &["game::Seal"][..]));
/// ```
#[derive(Clone, Copy)]
#[non_exhaustive]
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
    /// version. A field the step replaces in place is named in [`Self::writes_fields`]
    /// instead, which says exactly which field holds what.
    pub writes: &'static [(&'static str, u16)],
    /// The fields of the holder this step wrote whole, created or replaced in place, each
    /// with the versions of the types inside it: `("lock", &[("game::Lock", 1)])`. The
    /// field's value, and everything inside it (list and option elements, enum payloads,
    /// nested fields), is read at these versions, and a type inside it that is not named is
    /// read at version 1 when that is its only version, or fails the load. For an enum, the
    /// fields are those of the variant the step leaves. When two steps of one chain name the
    /// same field, the later one wins: it wrote the field last.
    ///
    /// A field a step only moves (renames, or puts into a list) is not named anywhere: it
    /// holds a value the file held, at the file's version. A field a step replaces in place
    /// removed the value the file held there, so the step names that value's type in
    /// [`Self::drops`] as well.
    pub writes_fields: &'static [(&'static str, FieldWrites)],
    /// The types of nested values this step removes, by path. Loading refuses a file whose
    /// values of a type at an older version were not all found to migrate, because a value
    /// the walk could not reach looks the same as one that is gone. A step that drops values
    /// of a versioned type on purpose names the type here, and the load then accepts that
    /// fewer of them are left. Only a step that ran counts.
    pub drops: &'static [&'static str],
}

impl Migration {
    /// A step for the type at `type_path` from version `from` to `from + 1`, which creates
    /// and drops no nested values.
    pub const fn new(
        type_path: &'static str,
        from: u16,
        apply: fn(&mut Value) -> Result<(), ReflectError>,
    ) -> Self {
        Self {
            type_path,
            from,
            apply,
            writes: &[],
            writes_fields: &[],
            drops: &[],
        }
    }

    /// Names the nested values the step creates (see the `writes` field).
    pub const fn writes(mut self, writes: &'static [(&'static str, u16)]) -> Self {
        self.writes = writes;
        self
    }

    /// Names the fields the step wrote whole (see the `writes_fields` field).
    pub const fn writes_fields(mut self, fields: &'static [(&'static str, FieldWrites)]) -> Self {
        self.writes_fields = fields;
        self
    }

    /// Names the types of the nested values the step removes (see the `drops` field).
    pub const fn drops(mut self, drops: &'static [&'static str]) -> Self {
        self.drops = drops;
        self
    }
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

/// What the steps of one chain said they did.
#[derive(Default)]
struct ChainNotes {
    /// `writes`: the first step to name a type wins.
    written: Versions,
    /// `writes_fields`: the last step to name a field wins.
    fields: BTreeMap<&'static str, FieldWrites>,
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
    /// no step names a type the registry lacks or a version the type has not reached, and
    /// every type a step says it wrote is registered at a version it has reached. Returns one
    /// line per problem; empty when the set and the registry agree.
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
        for ((path, from), step) in &self.steps {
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
            let wrote = step.writes.iter().map(|entry| ("", entry)).chain(
                step.writes_fields
                    .iter()
                    .flat_map(|(field, types)| types.iter().map(move |entry| (*field, entry))),
            );
            for (field, (written, version)) in wrote {
                let place = if field.is_empty() {
                    String::new()
                } else {
                    format!(" in field `{field}`")
                };
                match registry.get(written) {
                    None => problems.push(format!(
                        "the migration {path} {from} -> {} says it wrote {written}{place}, \
                         which is not registered",
                        from + 1
                    )),
                    Some(info) if *version == 0 || *version > info.version => {
                        problems.push(format!(
                            "the migration {path} {from} -> {} says it wrote {written}{place} \
                             at version {version}, which it does not have (it is at {})",
                            from + 1,
                            info.version
                        ))
                    }
                    Some(_) => {}
                }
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
        self.run_chain(
            info,
            from,
            value,
            &mut ChainNotes::default(),
            &mut BTreeSet::new(),
        )
    }

    /// [`Self::migrate`], noting in `notes` the nested values the steps say they wrote and in
    /// `dropped` the types they say they removed.
    fn run_chain(
        &self,
        info: &TypeInfo,
        from: u16,
        value: &mut Value,
        notes: &mut ChainNotes,
        dropped: &mut BTreeSet<&'static str>,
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
                notes.written.entry(path).or_insert(*version);
            }
            for (field, types) in migration.writes_fields {
                notes.fields.insert(field, types);
            }
            dropped.extend(migration.drops);
        }
        Ok(())
    }
}

/// The type the walks follow for `field` of `holder`: its own description, or `None` for a
/// field with nothing they can reach.
///
/// A derived field says which type it has ([`FieldInfo::field_type`]), so the type is found
/// by identity however the source spelt it. A derived field whose type the derive could not
/// record (it names a generic parameter of its holder) is an error: nothing says what it
/// holds, and it is never guessed from its name.
///
/// A field described by hand without [`FieldInfo::with_type_info`] has only its written
/// `type_name`. That is matched against the registered paths by whole trailing segments, so
/// `locks::Lock` finds `game::locks::Lock` and `other::Lock` does not. More than one match is
/// an error: the field's type is one of them and nothing says which. No match is a field
/// with nothing to migrate.
fn field_type(
    holder: &TypeInfo,
    field: &FieldInfo,
    registry: &TypeRegistry,
) -> Result<Option<&'static TypeInfo>, ReflectError> {
    if field.type_unrecorded {
        return Err(ReflectError::Migration(format!(
            "field `{}` of {} is written as `{}`, which names a generic parameter of its \
             holder: a generic field cannot be versioned, because nothing records what it holds",
            field.name, holder.path, field.type_name
        )));
    }
    if let Some(info) = field.field_type() {
        return Ok(Some(info));
    }
    let mut written = field.type_name;
    while let Some(rest) = ["crate::", "self::", "super::"]
        .iter()
        .find_map(|prefix| written.strip_prefix(prefix))
    {
        written = rest;
    }
    // The registered paths that end with the written segments, whole segments only.
    let mut matches = registry.iter().filter(|info| {
        info.path
            .strip_suffix(written)
            .is_some_and(|before| before.is_empty() || before.ends_with("::"))
    });
    let Some(first) = matches.next() else {
        return Ok(None);
    };
    let others: Vec<&str> = matches.map(|info| info.path).collect();
    if others.is_empty() {
        return Ok(Some(first));
    }
    Err(ReflectError::Migration(format!(
        "field `{}` of {} is written as `{}`, which could be any of {}, {}; its version \
         cannot be recorded or migrated",
        field.name,
        holder.path,
        field.type_name,
        first.path,
        others.join(", ")
    )))
}

/// A struct, tuple struct or enum: a type the table lists and the walk migrates.
fn is_node(info: &TypeInfo) -> bool {
    matches!(
        info.kind,
        TypeKind::Struct | TypeKind::TupleStruct | TypeKind::Enum
    )
}

/// A node type met under `field` of `holder` must be registered: one that is not would be
/// left out of [`MigrationSet::check`], so it is an error, not a skip.
fn check_registered(
    holder: &TypeInfo,
    field: &FieldInfo,
    info: &TypeInfo,
    registry: &TypeRegistry,
) -> Result<(), ReflectError> {
    if registry.get(info.path).is_some() {
        return Ok(());
    }
    Err(ReflectError::Migration(format!(
        "field `{}` of {} has the type {}, which is not registered, so its version cannot be \
         recorded or migrated",
        field.name, holder.path, info.path
    )))
}

/// Every field a node type can hold: a struct's, and every variant's of an enum.
fn all_fields(info: &'static TypeInfo) -> impl Iterator<Item = &'static FieldInfo> {
    info.fields
        .iter()
        .chain(info.variants.iter().flat_map(|variant| variant.fields))
}

/// The field descriptions and the field values of a node's value: a struct's fields, or the
/// fields of the variant an enum value holds. `None` for a unit variant, a variant the type
/// does not have and a value that does not match the type, which hold nothing to walk.
fn node_fields<'v>(
    info: &'static TypeInfo,
    value: &'v Value,
) -> Option<(&'static [FieldInfo], &'v FieldValues)> {
    match (info.kind, value) {
        // A tuple struct's value is a struct too, with its fields named `0`, `1`, ...
        (TypeKind::Struct | TypeKind::TupleStruct, Value::Struct { fields, .. }) => {
            Some((info.fields, fields))
        }
        (TypeKind::Enum, Value::Enum { variant, payload }) => {
            let described = info.variants.iter().find(|v| v.name == variant)?;
            match payload.as_ref() {
                Value::Struct { fields, .. } => Some((described.fields, fields)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// [`node_fields`] for changing the values.
fn node_fields_mut<'v>(
    info: &'static TypeInfo,
    value: &'v mut Value,
) -> Option<(&'static [FieldInfo], &'v mut FieldValues)> {
    match (info.kind, value) {
        (TypeKind::Struct | TypeKind::TupleStruct, Value::Struct { fields, .. }) => {
            Some((info.fields, fields))
        }
        (TypeKind::Enum, Value::Enum { variant, payload }) => {
            let described = info.variants.iter().find(|v| v.name == *variant)?;
            match payload.as_mut() {
                Value::Struct { fields, .. } => Some((described.fields, fields)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The elements of a list or option value of the container type `info`, with their type.
fn elements_mut<'v>(
    info: &'static TypeInfo,
    value: &'v mut Value,
) -> Option<(&'static TypeInfo, Vec<&'v mut Value>)> {
    let element = info.element_type()?;
    match (info.kind, value) {
        (TypeKind::List, Value::List(items)) => Some((element, items.iter_mut().collect())),
        (TypeKind::Option, Value::Enum { variant, payload }) if variant == "Some" => {
            Some((element, vec![payload.as_mut()]))
        }
        _ => None,
    }
}

/// [`elements_mut`] for reading.
fn elements<'v>(
    info: &'static TypeInfo,
    value: &'v Value,
) -> Option<(&'static TypeInfo, Vec<&'v Value>)> {
    let element = info.element_type()?;
    match (info.kind, value) {
        (TypeKind::List, Value::List(items)) => Some((element, items.iter().collect())),
        (TypeKind::Option, Value::Enum { variant, payload }) if variant == "Some" => {
            Some((element, vec![payload.as_ref()]))
        }
        _ => None,
    }
}

fn too_deep() -> ReflectError {
    ReflectError::Binary("versioned value nests too deep".into())
}

/// Deepest a type nests in the type table's walk.
const MAX_TYPE_DEPTH: u32 = 64;
/// Deepest the value walks go: past any value `from_binary` returns, which counts each node,
/// list and option as a level, so it never refuses a value that decoded.
const MAX_VALUE_DEPTH: u32 = 256;

/// Collects the versions of `info` and of every node type reachable from it.
fn collect_versions(
    info: &'static TypeInfo,
    registry: &TypeRegistry,
    out: &mut Versions,
    depth: u32,
) -> Result<(), ReflectError> {
    if depth > MAX_TYPE_DEPTH {
        return Err(too_deep());
    }
    if out.insert(info.path, info.version).is_some() {
        return Ok(());
    }
    if let Some(element) = info.element_type() {
        collect_slot(info, None, element, registry, out, depth + 1)?;
    }
    for field in all_fields(info) {
        if let Some(nested) = field_type(info, field, registry)? {
            collect_slot(info, Some(field), nested, registry, out, depth + 1)?;
        }
    }
    Ok(())
}

/// [`collect_versions`] for what a field (or a container root's element) of `holder` holds.
fn collect_slot(
    holder: &'static TypeInfo,
    field: Option<&FieldInfo>,
    info: &'static TypeInfo,
    registry: &TypeRegistry,
    out: &mut Versions,
    depth: u32,
) -> Result<(), ReflectError> {
    if depth > MAX_TYPE_DEPTH {
        return Err(too_deep());
    }
    if is_node(info) {
        if let Some(field) = field {
            check_registered(holder, field, info, registry)?;
        }
        return collect_versions(info, registry, out, depth);
    }
    if let Some(element) = info.element_type() {
        return collect_slot(holder, field, element, registry, out, depth + 1);
    }
    Ok(())
}

/// Counts the values of each node type in `value`, a value of `info`, walking it as
/// [`decode_versioned`] does.
fn count_values(
    info: &'static TypeInfo,
    value: &Value,
    registry: &TypeRegistry,
    counts: &mut BTreeMap<&'static str, u64>,
    depth: u32,
) -> Result<(), ReflectError> {
    if depth > MAX_VALUE_DEPTH {
        return Err(too_deep());
    }
    if is_node(info) {
        *counts.entry(info.path).or_default() += 1;
        let Some((described, fields)) = node_fields(info, value) else {
            return Ok(());
        };
        for field in described {
            let Some(nested) = field_type(info, field, registry)? else {
                continue;
            };
            if let Some((_, nested_value)) = fields.iter().find(|(name, _)| name == field.name) {
                count_values(nested, nested_value, registry, counts, depth + 1)?;
            }
        }
    } else if let Some((element, items)) = elements(info, value) {
        for item in items {
            count_values(element, item, registry, counts, depth + 1)?;
        }
    }
    Ok(())
}

/// Encodes `value`, a value of the type `info`, with the versions needed to migrate it later.
/// A field whose nested type cannot be told (see the module doc) is an error. The same value
/// always gives the same bytes.
pub fn encode_versioned(
    info: &'static TypeInfo,
    value: &Value,
    registry: &TypeRegistry,
) -> Result<Vec<u8>, ReflectError> {
    let mut versions = BTreeMap::new();
    collect_versions(info, registry, &mut versions, 0)?;
    let mut counts = BTreeMap::new();
    count_values(info, value, registry, &mut counts, 0)?;
    if !is_node(info) {
        // A container at the root is listed, as format 1 listed it, and is one value.
        counts.insert(info.path, 1);
    }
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
        let values = counts.get(path).copied().unwrap_or(0);
        let Ok(values) = u32::try_from(values) else {
            return Err(ReflectError::Binary(format!(
                "more than 4,294,967,295 values of {path}"
            )));
        };
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&values.to_le_bytes());
    }
    out.extend_from_slice(&to_binary(value));
    Ok(out)
}

/// One type in a file's table.
#[derive(Clone, Copy)]
struct Stored {
    version: u16,
    /// How many values of it the body holds; `None` in format 1.
    count: Option<u32>,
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
    let format = bytes[4];
    if format != VERSIONED_FORMAT && format != FORMAT_1 {
        return Err(bad("unknown header format"));
    }
    let count = u16::from_le_bytes([bytes[5], bytes[6]]);
    let tail = if format == FORMAT_1 { 2 } else { 6 };
    let mut at = 7usize;
    let mut stored: BTreeMap<&str, Stored> = BTreeMap::new();
    let mut last: Option<&str> = None;
    for _ in 0..count {
        let Some(len) = bytes.get(at..at + 2) else {
            return Err(bad("the type table is cut short"));
        };
        let len = usize::from(u16::from_le_bytes([len[0], len[1]]));
        at += 2;
        let (Some(raw), Some(rest)) = (
            bytes.get(at..at + len),
            bytes.get(at + len..at + len + tail),
        ) else {
            return Err(bad("the type table is cut short"));
        };
        at += len + tail;
        let Ok(path) = std::str::from_utf8(raw) else {
            return Err(bad("a type path is not UTF-8"));
        };
        if last.is_some_and(|last| path <= last) {
            return Err(bad("the type table is out of order"));
        }
        last = Some(path);
        let version = u16::from_le_bytes([rest[0], rest[1]]);
        let count =
            (format != FORMAT_1).then(|| u32::from_le_bytes([rest[2], rest[3], rest[4], rest[5]]));
        stored.insert(path, Stored { version, count });
    }
    let Some(root) = stored.get(info.path).copied() else {
        return Err(ReflectError::Type {
            name: info.path.to_string(),
            expected: info.path.to_string(),
            found: "a value of another type".to_string(),
        });
    };
    let mut value = from_binary(&bytes[at..])?;
    let mut walk = Walk {
        stored: &stored,
        format,
        registry,
        migrations,
        walked: BTreeSet::new(),
        from_file: BTreeMap::new(),
        dropped: BTreeSet::new(),
    };
    walk.migrate_node(info, root.version, &mut value, None, true, 0)?;
    if format == FORMAT_1 {
        walk.check_format_1()?;
    } else {
        walk.check_counts()?;
    }
    Ok(value)
}

/// What a field's surroundings say about the versions of the values in it.
struct FieldVersions<'n> {
    /// The holder's chain created the field (its name is new after the chain).
    created: bool,
    /// The holder's chain's `writes`.
    written: &'n Versions,
    /// The holder's chain's `writes_fields` entry for this field, if any.
    entry: Option<&'n Versions>,
    /// `None` for a value the file held; for a value a step created, that step's chain's
    /// versions, since nothing under such a value was in the file.
    by_step: Option<&'n Versions>,
}

/// One load's walk over the value tree.
struct Walk<'a> {
    /// The file's type table.
    stored: &'a BTreeMap<&'a str, Stored>,
    format: u8,
    registry: &'a TypeRegistry,
    migrations: &'a MigrationSet,
    /// The types a value of which the walk met and brought to the current version.
    walked: BTreeSet<&'static str>,
    /// Per type, the values the walk met that the file held, read at the file's version.
    from_file: BTreeMap<&'static str, u64>,
    /// The types the steps that ran say they dropped.
    dropped: BTreeSet<&'static str>,
}

impl Walk<'_> {
    /// Migrates `value` (a value of the node type `info` stored at `from`), then everything
    /// it holds. The node goes first: its steps put nested values where the current layout
    /// has them, still at their own stored versions, and the walk then finds them there.
    ///
    /// `by_step` is `None` for a value the file held (see [`FieldVersions::by_step`]);
    /// `in_file` says the value is one the file held, read at the file's version.
    fn migrate_node(
        &mut self,
        info: &'static TypeInfo,
        from: u16,
        value: &mut Value,
        by_step: Option<&Versions>,
        in_file: bool,
        depth: u32,
    ) -> Result<(), ReflectError> {
        if depth > MAX_VALUE_DEPTH {
            return Err(too_deep());
        }
        // The fields the value has before its chain runs, with the variant they belong to:
        // one that is there only afterwards was created by a step.
        let before: Option<(Option<String>, BTreeSet<String>)> = (from < info.version).then(|| {
            let variant = match &*value {
                Value::Enum { variant, .. } => Some(variant.clone()),
                _ => None,
            };
            let names = match &*value {
                Value::Struct { fields, .. } => fields.iter().map(|(n, _)| n.clone()).collect(),
                Value::Enum { payload, .. } => match payload.as_ref() {
                    Value::Struct { fields, .. } => fields.iter().map(|(n, _)| n.clone()).collect(),
                    _ => BTreeSet::new(),
                },
                _ => BTreeSet::new(),
            };
            (variant, names)
        });
        let mut notes = ChainNotes::default();
        self.migrations
            .run_chain(info, from, value, &mut notes, &mut self.dropped)?;
        self.walked.insert(info.path);
        if in_file {
            *self.from_file.entry(info.path).or_default() += 1;
        }
        let entries: BTreeMap<&'static str, Versions> = notes
            .fields
            .iter()
            .map(|(field, types)| (*field, types.iter().copied().collect()))
            .collect();

        if !is_node(info) {
            // A container at the root: its elements were in the file.
            let around = FieldVersions {
                created: false,
                written: &notes.written,
                entry: None,
                by_step,
            };
            return self.walk_slot(info, None, info, value, &around, depth + 1);
        }
        let variant_now = match &*value {
            Value::Enum { variant, .. } => Some(variant.clone()),
            _ => None,
        };
        let Some((described, fields)) = node_fields_mut(info, value) else {
            return Ok(());
        };
        for field in described {
            let Some(nested) = field_type(info, field, self.registry)? else {
                continue;
            };
            let Some((_, nested_value)) = fields.iter_mut().find(|(name, _)| name == field.name)
            else {
                continue;
            };
            let created = before.as_ref().is_some_and(|(variant, names)| {
                *variant != variant_now || !names.contains(field.name)
            });
            let around = FieldVersions {
                created,
                written: &notes.written,
                entry: entries.get(field.name),
                by_step,
            };
            self.walk_slot(info, Some(field), nested, nested_value, &around, depth + 1)?;
        }
        Ok(())
    }

    /// Walks what a field of `holder` holds: a node is migrated, a list's or an option's
    /// elements are walked in turn.
    fn walk_slot(
        &mut self,
        holder: &'static TypeInfo,
        field: Option<&FieldInfo>,
        info: &'static TypeInfo,
        value: &mut Value,
        around: &FieldVersions<'_>,
        depth: u32,
    ) -> Result<(), ReflectError> {
        if depth > MAX_VALUE_DEPTH {
            return Err(too_deep());
        }
        if is_node(info) {
            if let Some(field) = field {
                check_registered(holder, field, info, self.registry)?;
            }
            let (from, by_step, in_file) = self.version_of(holder, field, info, around)?;
            return self.migrate_node(info, from, value, by_step, in_file, depth + 1);
        }
        if let Some((element, items)) = elements_mut(info, value) {
            for item in items {
                self.walk_slot(holder, field, element, item, around, depth + 1)?;
            }
        }
        Ok(())
    }

    /// The version a value of the node type `info` in a field of `holder` is read at, the
    /// versions under it, and whether the file held it.
    fn version_of<'n>(
        &self,
        holder: &TypeInfo,
        field: Option<&FieldInfo>,
        info: &'static TypeInfo,
        around: &FieldVersions<'n>,
    ) -> Result<ReadAt<'n>, ReflectError> {
        let field_name = field.map_or("", |field| field.name);
        // A field the holder's chain wrote whole is at the versions the step gave, and so is
        // everything under it.
        if let Some(entry) = around.entry {
            return match entry.get(info.path) {
                Some(version) => Ok((*version, Some(entry), false)),
                None if info.version == 1 => Ok((1, Some(entry), false)),
                None => Err(ReflectError::Migration(format!(
                    "a step of {} wrote field `{field_name}` and does not say which version \
                     of {} it wrote there; name it in `writes_fields`",
                    holder.path, info.path
                ))),
            };
        }
        // What the value's surroundings say about the type: the file's table, or, under a
        // value a step created, that step's versions.
        let around_version = match around.by_step {
            Some(writes) => writes.get(info.path).copied(),
            None => self.stored.get(info.path).map(|stored| stored.version),
        };
        let here = around.written.get(info.path).copied();
        // A field this node's chain created is at the version the chain says it wrote, even
        // when the file lists the type for a value somewhere else. A field that was there
        // before is at the version its surroundings give. Each falls back to the other (a step
        // may move a value to a new name).
        match (around.created, here, around_version) {
            (true, Some(version), _) | (false, Some(version), None) => {
                Ok((version, Some(around.written), false))
            }
            (_, _, Some(version)) => Ok((version, around.by_step, around.by_step.is_none())),
            // Nothing says: format 1 takes the value to be current, as it always did. In
            // format 2 the file lists every type it held, so a step created this value, and
            // only a type with one version can be read without its step saying which.
            (_, None, None) if self.format == FORMAT_1 || info.version == 1 => {
                Ok((info.version, around.by_step, false))
            }
            (_, None, None) => Err(ReflectError::Migration(format!(
                "field `{field_name}` of {} holds a {} that a step created without saying which \
                 version it wrote; name it in the step's `writes` or `writes_fields`",
                holder.path, info.path
            ))),
        }
    }

    /// REFL-05's rule, for format 1: every type the file lists at another version than this
    /// build's must have been met on the walk, where its chain ran, or be one a step that ran
    /// says it dropped. Any other would load as it was stored.
    fn check_format_1(&self) -> Result<(), ReflectError> {
        for (path, stored) in self.stored {
            let Some(listed) = self.registry.get(path) else {
                continue;
            };
            let version = stored.version;
            if version == listed.version
                || self.walked.contains(listed.path)
                || self.dropped.contains(listed.path)
            {
                continue;
            }
            if version > listed.version {
                return Err(ReflectError::FutureVersion {
                    type_name: listed.path.to_string(),
                    found: version,
                    current: listed.version,
                });
            }
            return Err(ReflectError::Migration(format!(
                "{} is stored at version {version}, below this build's {}, and no value of it \
                 was found to migrate; a step that removes its values names it in `drops`",
                listed.path, listed.version
            )));
        }
        Ok(())
    }

    /// Format 2, judged per value: every value of a type the file lists below this build's
    /// version was met and migrated, unless a step that ran says it dropped values of it.
    fn check_counts(&self) -> Result<(), ReflectError> {
        for (path, stored) in self.stored {
            let Some(listed) = self.registry.get(path) else {
                continue;
            };
            let version = stored.version;
            if version > listed.version {
                return Err(ReflectError::FutureVersion {
                    type_name: listed.path.to_string(),
                    found: version,
                    current: listed.version,
                });
            }
            let held = u64::from(stored.count.unwrap_or(0));
            let met = self.from_file.get(listed.path).copied().unwrap_or(0);
            if version == listed.version || met >= held || self.dropped.contains(listed.path) {
                continue;
            }
            return Err(ReflectError::Migration(format!(
                "{} is stored at version {version}, below this build's {}; the file holds {held} \
                 values of it and {met} were found to migrate; a step that removes values of it \
                 names it in `drops`",
                listed.path, listed.version
            )));
        }
        Ok(())
    }
}
