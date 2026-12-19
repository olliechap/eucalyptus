//! Persistence hooks (WPART-13): what the player changed in a cell, kept as a [`CellDelta`]
//! when the cell unloads and put back when it loads again.
//!
//! A delta holds three things, all keyed by [`EntityGuid`]:
//!
//! - **removed**: authored entities that are not spawned again. The game despawned them
//!   (a destroyed prop), or took them out of the cell with [`Activation::release_entity`].
//! - **changed**: for an authored entity, a [`Patch`] per component: the fields that differ
//!   from what activation wrote when it spawned the entity.
//! - **added**: entities the cell did not author but owns, given to it with
//!   [`Activation::adopt_entity`], with every reflected component they hold in full.
//! - **removed components**: for an authored entity, the paths of components activation
//!   wrote and the game took away; they are removed again as the entity is spawned
//!   (WPART-36, through [`euc_ecs::World::remove_value`]).
//!
//! Capture is a diff, not a log: when an entity leaves (its cell or its data layer unloads)
//! each component activation wrote is read back and compared with what was written (the
//! **baseline**, kept as bytes while the entity is live). A cell nobody touched has an empty
//! delta, and the same edits give the same delta whatever order they were made in. The work
//! happens as each entity is despawned, so it is sliced by the activation budget like the
//! despawn itself. [`Activation::capture_deltas`] does the same for the cells that are live,
//! without unloading them, for a save.
//!
//! Applying is the reverse and happens as each entity is spawned, before its cell is active:
//! a removed entity is skipped whichever payload, layer or level instance holds it, a changed
//! one is spawned as authored and then patched, and added ones are spawned last.
//!
//! This crate names no component type: components are read and written by their registered
//! paths, and a value is whatever the component holds. A position survives because its
//! component stores a `WorldPos` in `f64`; a component that caches something relative to the
//! local origin is kept out with [`Activation::never_persist`] (module invariant 4).
//!
//! The store ([`CellDeltas`]) is plain data. A save system reads it with `capture_deltas`,
//! writes each cell's [`CellDelta::encode`] bytes wherever it likes, and hands them back with
//! [`Activation::load_deltas`]; this crate sits below the save system and never calls it.
//! Tombstones a save recorded before cells kept their own (a guid with no cell) go in
//! [`CellDeltas::unplaced`]: the first cell found to author one takes it into its delta.
//!
//! # Encoding
//!
//! `CellDelta::encode` is `euc_reflect::encode_versioned` of the delta's value form under the
//! type path [`CELL_DELTA_TYPE_PATH`] at [`CELL_DELTA_VERSION`], so a later layout is loaded
//! through a registered [`euc_reflect::Migration`] ([`cell_delta_migrations`]):
//!
//! ```text
//! CellDelta { removed: [guid], changed: [Entity { guid, components: [Component { path, patch }] }],
//!             added:   [Entity { guid, components: [Component { path, value }] }],
//!             removed_components: [Entity { guid, paths: [path] }] }
//! ```
//!
//! Guids are their 16-hex-digit text, lists ascend by guid and by path, and a patch is
//! `Patch::to_value`. Version 1 had no `removed_components`; its step adds the empty list. A delta has one valid encoding: `decode` refuses bytes that do not
//! encode back to themselves, and never panics.

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::{Entity, EntityGuid, World};
use euc_reflect::{
    decode_versioned, encode_versioned, FromReflect, Migration, MigrationSet, Patch, PatchOp, Path,
    Reflect, ReflectError, TypeInfo, TypeKind, TypeRegistry, Value,
};

use super::Activation;
use crate::{CellId, WorldError, WorldPartition};

/// The version of the delta's layout this build writes. Version 2 added `removed_components`
/// (WPART-36).
pub const CELL_DELTA_VERSION: u16 = 2;
/// The type path a delta is versioned under. It never changes.
pub const CELL_DELTA_TYPE_PATH: &str = "euc_world::CellDelta";

/// What changed in one cell since it was cooked. Empty for a cell nobody touched.
///
/// The maps keep everything in guid and path order, so two deltas with the same content are
/// equal and encode to the same bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellDelta {
    /// Authored entities that are not spawned: destroyed, or released from the cell.
    pub removed: BTreeSet<EntityGuid>,
    /// Authored entities with changed components: per component path, the patch that turns
    /// the authored value into the saved one.
    pub changed: BTreeMap<EntityGuid, BTreeMap<String, Patch>>,
    /// Entities the cell adopted, with their components by path.
    pub added: BTreeMap<EntityGuid, BTreeMap<String, Value>>,
    /// Authored entities the game took components away from: the paths of those components,
    /// removed again when the entity is spawned (WPART-36). Never an entity that is
    /// `removed` or `added`, nor a path it has a patch for.
    pub removed_components: BTreeMap<EntityGuid, BTreeSet<String>>,
}

fn delta_info() -> &'static TypeInfo {
    static INFO: TypeInfo = TypeInfo::leaf("CellDelta", TypeKind::Struct)
        .with_path(CELL_DELTA_TYPE_PATH)
        .with_version(CELL_DELTA_VERSION);
    &INFO
}

fn delta_registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register::<CellDelta>();
    registry
}

/// Version 1 to 2 (WPART-36): an empty `removed_components` list.
fn add_removed_components(value: &mut Value) -> Result<(), ReflectError> {
    match value {
        Value::Struct { fields, .. } => {
            if fields.iter().any(|(name, _)| name == "removed_components") {
                return Err(bad("version 1 has no `removed_components`"));
            }
            fields.push(("removed_components".to_string(), Value::List(Vec::new())));
            Ok(())
        }
        _ => Err(bad("not a delta")),
    }
}

/// The migrations that bring an older [`CellDelta`] layout to [`CELL_DELTA_VERSION`], for
/// [`CellDelta::decode_with`]. A layout change adds its step here in the same change.
pub fn cell_delta_migrations() -> MigrationSet {
    let steps = [Migration::new(
        CELL_DELTA_TYPE_PATH,
        1,
        add_removed_components,
    )];
    let mut set = MigrationSet::new();
    for step in steps {
        // A step is refused only when it repeats another, which review catches.
        let _ = set.add(step);
    }
    set
}

fn structure(name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Struct {
        name: name.to_string(),
        fields: fields
            .into_iter()
            .map(|(field, value)| (field.to_string(), value))
            .collect(),
    }
}

fn bad(why: impl std::fmt::Display) -> ReflectError {
    ReflectError::Binary(format!("cell delta: {why}"))
}

fn list<'a>(value: &'a Value, field: &str) -> Result<&'a [Value], ReflectError> {
    match value.field(field) {
        Some(Value::List(items)) => Ok(items),
        _ => Err(bad(format!("no `{field}` list"))),
    }
}

/// Reads the guid of an entry and checks it follows `last`.
fn next_guid(value: &Value, last: &mut Option<EntityGuid>) -> Result<EntityGuid, ReflectError> {
    let guid = EntityGuid::from_value(value).map_err(|_| bad("a guid is not 16 hex digits"))?;
    if last.is_some_and(|last| guid <= last) {
        return Err(bad("guids are out of order"));
    }
    *last = Some(guid);
    Ok(guid)
}

/// Reads an entity's `components` list as `(path, the value under field)`, ascending by path.
fn components<'a>(
    entity: &'a Value,
    field: &str,
) -> Result<Vec<(&'a str, &'a Value)>, ReflectError> {
    let mut out: Vec<(&str, &Value)> = Vec::new();
    for item in list(entity, "components")? {
        let Some(Value::Str(path)) = item.field("path") else {
            return Err(bad("a component has no path"));
        };
        if path.is_empty() || out.last().is_some_and(|(last, _)| path.as_str() <= *last) {
            return Err(bad("component paths are out of order"));
        }
        let Some(value) = item.field(field) else {
            return Err(bad(format!("a component has no {field}")));
        };
        out.push((path, value));
    }
    Ok(out)
}

impl Reflect for CellDelta {
    fn type_name(&self) -> &'static str {
        "CellDelta"
    }

    fn type_info() -> &'static TypeInfo {
        delta_info()
    }

    fn to_value(&self) -> Value {
        let guid = |guid: &EntityGuid| guid.to_value();
        let changed = self
            .changed
            .iter()
            .map(|(id, patches)| {
                let components = patches
                    .iter()
                    .map(|(path, patch)| {
                        structure(
                            "Component",
                            vec![
                                ("path", Value::Str(path.clone())),
                                ("patch", patch.to_value()),
                            ],
                        )
                    })
                    .collect();
                structure(
                    "Entity",
                    vec![("guid", guid(id)), ("components", Value::List(components))],
                )
            })
            .collect();
        let added = self
            .added
            .iter()
            .map(|(id, values)| {
                let components = values
                    .iter()
                    .map(|(path, value)| {
                        structure(
                            "Component",
                            vec![("path", Value::Str(path.clone())), ("value", value.clone())],
                        )
                    })
                    .collect();
                structure(
                    "Entity",
                    vec![("guid", guid(id)), ("components", Value::List(components))],
                )
            })
            .collect();
        let removed_components = self
            .removed_components
            .iter()
            .map(|(id, paths)| {
                let paths = paths.iter().map(|path| Value::Str(path.clone())).collect();
                structure(
                    "Entity",
                    vec![("guid", guid(id)), ("paths", Value::List(paths))],
                )
            })
            .collect();
        structure(
            "CellDelta",
            vec![
                (
                    "removed",
                    Value::List(self.removed.iter().map(guid).collect()),
                ),
                ("changed", Value::List(changed)),
                ("added", Value::List(added)),
                ("removed_components", Value::List(removed_components)),
            ],
        )
    }
}

impl FromReflect for CellDelta {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        let mut delta = CellDelta::default();
        let mut last = None;
        for item in list(value, "removed")? {
            delta.removed.insert(next_guid(item, &mut last)?);
        }
        let mut last = None;
        for entity in list(value, "changed")? {
            let guid = next_guid(entity.field("guid").unwrap_or(&Value::Unit), &mut last)?;
            if delta.removed.contains(&guid) {
                return Err(bad("an entity is both removed and changed"));
            }
            let mut patches = BTreeMap::new();
            for (path, patch) in components(entity, "patch")? {
                let patch = Patch::from_value(patch).map_err(bad)?;
                if patch.is_empty() {
                    return Err(bad("an empty patch"));
                }
                patches.insert(path.to_string(), patch);
            }
            if patches.is_empty() {
                return Err(bad("a changed entity with no patch"));
            }
            delta.changed.insert(guid, patches);
        }
        let mut last = None;
        for entity in list(value, "added")? {
            let guid = next_guid(entity.field("guid").unwrap_or(&Value::Unit), &mut last)?;
            if delta.changed.contains_key(&guid) {
                return Err(bad("an entity is both changed and added"));
            }
            let values = components(entity, "value")?
                .into_iter()
                .map(|(path, value)| (path.to_string(), value.clone()))
                .collect();
            delta.added.insert(guid, values);
        }
        let mut last = None;
        for entity in list(value, "removed_components")? {
            let guid = next_guid(entity.field("guid").unwrap_or(&Value::Unit), &mut last)?;
            let mut paths = BTreeSet::new();
            for path in list(entity, "paths")? {
                let Value::Str(path) = path else {
                    return Err(bad("a removed component's path is not text"));
                };
                if path.is_empty() || paths.last().is_some_and(|last: &String| path <= last) {
                    return Err(bad("removed component paths are out of order"));
                }
                paths.insert(path.clone());
            }
            delta.removed_components.insert(guid, paths);
        }
        Ok(delta)
    }
}

impl CellDelta {
    /// Whether the delta says nothing: the cell is as cooked.
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty()
            && self.changed.is_empty()
            && self.added.is_empty()
            && self.removed_components.is_empty()
    }

    /// What is wrong with a delta built by hand, or `None`. A delta this crate captured, or
    /// one [`Self::decode`] returned, always passes.
    pub fn problem(&self) -> Option<String> {
        if self.removed.iter().any(|guid| guid.0 == 0)
            || self.changed.keys().any(|guid| guid.0 == 0)
            || self.added.keys().any(|guid| guid.0 == 0)
            || self.removed_components.keys().any(|guid| guid.0 == 0)
        {
            return Some("guid 0 is reserved".into());
        }
        for (guid, patches) in &self.changed {
            if self.removed.contains(guid) {
                return Some(format!("entity {guid} is both removed and changed"));
            }
            if self.added.contains_key(guid) {
                return Some(format!("entity {guid} is both changed and added"));
            }
            if patches.is_empty() || patches.values().any(Patch::is_empty) {
                return Some(format!("entity {guid} has an empty patch"));
            }
            if patches.keys().any(String::is_empty) {
                return Some(format!("entity {guid} has an empty component path"));
            }
        }
        for (guid, values) in &self.added {
            if values.keys().any(String::is_empty) {
                return Some(format!("entity {guid} has an empty component path"));
            }
        }
        for (guid, paths) in &self.removed_components {
            if self.removed.contains(guid) {
                return Some(format!(
                    "entity {guid} is both removed and has removed components"
                ));
            }
            if self.added.contains_key(guid) {
                return Some(format!(
                    "entity {guid} is both added and has removed components"
                ));
            }
            if paths.is_empty() || paths.iter().any(String::is_empty) {
                return Some(format!("entity {guid} has an empty removed component"));
            }
            if let Some(patches) = self.changed.get(guid)
                && let Some(path) = paths.iter().find(|path| patches.contains_key(*path))
            {
                return Some(format!(
                    "entity {guid}'s component `{path}` is both patched and removed"
                ));
            }
        }
        None
    }

    /// The delta's bytes: the same for the same content, on every machine.
    pub fn encode(&self) -> Result<Vec<u8>, WorldError> {
        if let Some(problem) = self.problem() {
            return Err(WorldError::BadDelta(problem));
        }
        encode_versioned(delta_info(), &self.to_value(), &delta_registry())
            .map_err(|err| WorldError::BadDelta(err.to_string()))
    }

    /// Reads [`Self::encode`]'s bytes with [`cell_delta_migrations`]. Damaged bytes and bytes
    /// that are not the one encoding of their content are [`WorldError::BadDelta`]; bytes from
    /// a newer build are [`WorldError::DeltaTooNew`]. No input panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, WorldError> {
        Self::decode_with(bytes, &cell_delta_migrations())
    }

    /// [`Self::decode`] with the caller's migrations.
    pub fn decode_with(bytes: &[u8], migrations: &MigrationSet) -> Result<Self, WorldError> {
        let fail = |err: &dyn std::fmt::Display| WorldError::BadDelta(err.to_string());
        let registry = delta_registry();
        let value =
            decode_versioned(bytes, delta_info(), &registry, migrations).map_err(|e| match e {
                ReflectError::FutureVersion { found, current, .. } => WorldError::DeltaTooNew {
                    found,
                    supported: current,
                },
                e => fail(&e),
            })?;
        let delta = Self::from_value(&value).map_err(|e| fail(&e))?;
        if let Some(problem) = delta.problem() {
            return Err(WorldError::BadDelta(problem));
        }
        if delta.to_value() != value {
            return Err(WorldError::BadDelta(
                "the value holds more than a delta".into(),
            ));
        }
        // Bytes already at this version must be the one encoding of what they hold. Bytes a
        // migration brought forward are not compared: they were written by an older layout.
        let current = encode_versioned(delta_info(), &value, &registry).map_err(|e| fail(&e))?;
        let header = current.len() - euc_reflect::to_binary(&value).len();
        if bytes.get(..header) == current.get(..header) && delta.encode()? != bytes {
            return Err(WorldError::BadDelta(
                "the bytes are not the canonical encoding".into(),
            ));
        }
        Ok(delta)
    }
}

/// The deltas of a world: one per cell that has any, and the tombstones no cell has taken
/// yet. Plain data for a save system to write and read back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellDeltas {
    /// By cell; never holds an empty delta after [`Self::set`].
    cells: BTreeMap<CellId, CellDelta>,
    /// Destroyed authored entities whose cell is not known: a save from before cells kept
    /// their own tombstones lists them globally. The cell that authors one takes it into its
    /// `removed` when it next activates.
    pub unplaced: BTreeSet<EntityGuid>,
}

impl CellDeltas {
    pub fn new() -> Self {
        Self::default()
    }

    /// The delta of `cell`, if it has one.
    pub fn get(&self, cell: CellId) -> Option<&CellDelta> {
        self.cells.get(&cell)
    }

    /// Sets the delta of `cell`; an empty one clears it.
    pub fn set(&mut self, cell: CellId, delta: CellDelta) {
        if delta.is_empty() {
            self.cells.remove(&cell);
        } else {
            self.cells.insert(cell, delta);
        }
    }

    /// Takes the delta of `cell` out.
    pub fn take(&mut self, cell: CellId) -> Option<CellDelta> {
        self.cells.remove(&cell)
    }

    /// The cells with a delta, ascending by id.
    pub fn iter(&self) -> impl Iterator<Item = (CellId, &CellDelta)> + '_ {
        self.cells.iter().map(|(cell, delta)| (*cell, delta))
    }

    /// Number of cells with a delta.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Whether no cell has a delta and no tombstone is unplaced.
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.unplaced.is_empty()
    }
}

/// Counters of the persistence hooks since the [`Activation`] was made.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PersistCounters {
    /// Authored entities not spawned because a delta lists them as removed.
    pub removed_skipped: u64,
    /// Unplaced tombstones taken into the delta of the cell that authors them.
    pub tombstones_placed: u64,
    /// Component patches applied to an entity as it was spawned.
    pub patches_applied: u64,
    /// Patches and added components left out because they no longer fit: the component is
    /// gone from the entity or the world, or its layout changed. The cell still activates.
    pub patches_dropped: u64,
    /// Added entities spawned from a delta.
    pub added_spawned: u64,
    /// Entities read back as they left: one count per entity and capture.
    pub entities_captured: u64,
    /// Entities found destroyed and recorded as removed.
    pub removals_recorded: u64,
    /// Components found taken away from an authored entity and recorded (WPART-36).
    pub component_removals_recorded: u64,
    /// Recorded component removals applied to an entity as it was spawned or rewritten.
    pub component_removals_applied: u64,
}

/// What activation needs of persistence that is not per cell.
#[derive(Debug, Default)]
pub(super) struct PersistShared {
    pub(super) enabled: bool,
    /// Component paths saved on an authored entity even when the cook gave it none.
    always: BTreeSet<String>,
    /// Component paths never saved and never patched.
    never: BTreeSet<String>,
    /// Deltas of the cells that are not live.
    pub(super) store: CellDeltas,
    pub(super) counters: PersistCounters,
}

/// One live entity persistence follows.
#[derive(Debug)]
struct Tracked {
    entity: Entity,
    /// What activation wrote, per component path, as `to_binary`. Empty for an adopted
    /// entity, which is saved in full.
    baseline: BTreeMap<String, Vec<u8>>,
    adopted: bool,
}

/// The live entities of a cell and what each was spawned with.
#[derive(Debug, Default)]
struct TrackedSet {
    by_guid: BTreeMap<u64, Tracked>,
    /// Entity bits to guid.
    by_entity: BTreeMap<u64, u64>,
}

/// A live cell's persistence state: the delta it was loaded with, kept up to date as
/// entities leave, and the entities it follows.
#[derive(Debug, Default)]
pub(super) struct CellPersist {
    pub(super) delta: CellDelta,
    tracked: TrackedSet,
    /// The last added entity spawned from the delta, so the pass resumes across ticks.
    added_done: Option<EntityGuid>,
}

fn replace_root(value: Value) -> Patch {
    Patch::new(vec![PatchOp::Replace {
        path: Path::root(),
        value,
    }])
}

impl TrackedSet {
    /// Reads `guid`'s entity back into `delta`: its patches against the baseline, or its
    /// full components when it was adopted. An entity that is no longer alive is recorded
    /// as removed. Returns whether the entity was alive.
    fn capture(
        &self,
        shared: &PersistShared,
        counters: &mut PersistCounters,
        world: &World,
        guid: u64,
        delta: &mut CellDelta,
    ) -> bool {
        let Some(tracked) = self.by_guid.get(&guid) else {
            return false;
        };
        let id = EntityGuid(guid);
        if !world.is_alive(tracked.entity) {
            delta.changed.remove(&id);
            delta.removed_components.remove(&id);
            if tracked.adopted {
                // It was never authored here, so there is nothing to keep from coming back.
                delta.added.remove(&id);
            } else {
                delta.removed.insert(id);
                counters.removals_recorded += 1;
            }
            return false;
        }
        counters.entities_captured += 1;
        if tracked.adopted {
            let mut values = BTreeMap::new();
            for path in world.reflected_names() {
                if shared.never.contains(path) {
                    continue;
                }
                if let Ok(Some(value)) = world.get_value(tracked.entity, path) {
                    values.insert(path.to_string(), value);
                }
            }
            delta.added.insert(id, values);
            return true;
        }
        let mut patches = BTreeMap::new();
        // A removal of a component activation has since taken away too (a layer that added
        // it went) cannot be seen now: it is kept, for when the layer brings it back.
        let mut removed: BTreeSet<String> = delta
            .removed_components
            .get(&id)
            .map(|kept| {
                kept.iter()
                    .filter(|path| !tracked.baseline.contains_key(*path))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for (path, before) in &tracked.baseline {
            // A component the game removed is recorded by path and taken away again on load
            // (WPART-36).
            let now = match world.get_value(tracked.entity, path) {
                Ok(Some(now)) => now,
                Ok(None) => {
                    removed.insert(path.clone());
                    continue;
                }
                Err(_) => continue,
            };
            if euc_reflect::to_binary(&now) == *before {
                continue;
            }
            let Ok(before) = euc_reflect::from_binary(before) else {
                continue;
            };
            let patch = Patch::diff(&before, &now);
            if !patch.is_empty() {
                patches.insert(path.clone(), patch);
            }
        }
        for path in &shared.always {
            if tracked.baseline.contains_key(path) || shared.never.contains(path) {
                continue;
            }
            if let Ok(Some(now)) = world.get_value(tracked.entity, path) {
                patches.insert(path.clone(), replace_root(now));
            }
        }
        if patches.is_empty() {
            delta.changed.remove(&id);
        } else {
            delta.changed.insert(id, patches);
        }
        if removed.is_empty() {
            delta.removed_components.remove(&id);
        } else {
            let before = delta.removed_components.get(&id);
            counters.component_removals_recorded += removed
                .iter()
                .filter(|path| before.is_none_or(|before| !before.contains(*path)))
                .count() as u64;
            delta.removed_components.insert(id, removed);
        }
        true
    }

    fn forget(&mut self, guid: u64) {
        if let Some(tracked) = self.by_guid.remove(&guid) {
            self.by_entity.remove(&tracked.entity.to_bits());
        }
    }
}

/// Applies `patch` to `entity`'s component `path`. A patch that does not fit is dropped.
fn apply_patch(
    counters: &mut PersistCounters,
    world: &mut World,
    entity: Entity,
    path: &str,
    patch: &Patch,
) {
    let applied = (|| {
        // A component the entity lacks can only be set whole.
        let mut value = world.get_value(entity, path).ok()?.unwrap_or(Value::Unit);
        patch.apply(&mut value).ok()?;
        world.set_value(entity, path, &value).ok()
    })();
    match applied {
        Some(()) => counters.patches_applied += 1,
        None => counters.patches_dropped += 1,
    }
}

/// Takes the component `path` away from `entity` again, as the delta records. A component the
/// entity does not have is already gone; one the world no longer knows is dropped.
fn apply_removal(counters: &mut PersistCounters, world: &mut World, entity: Entity, path: &str) {
    match world.remove_value(entity, path) {
        Ok(_) => counters.component_removals_applied += 1,
        Err(_) => counters.patches_dropped += 1,
    }
}

impl CellPersist {
    /// A cell's state as it starts to activate: the delta the store holds for it.
    pub(super) fn begin(shared: &mut PersistShared, cell: CellId) -> Self {
        Self {
            delta: shared.store.take(cell).unwrap_or_default(),
            ..Self::default()
        }
    }

    /// Whether the authored entity `guid` is not to be spawned, from any source. An unplaced
    /// tombstone for it is taken into this cell's delta.
    pub(super) fn suppressed(&mut self, shared: &mut PersistShared, guid: u64) -> bool {
        if !shared.enabled {
            return false;
        }
        let id = EntityGuid(guid);
        if shared.store.unplaced.remove(&id) {
            self.delta.removed.insert(id);
            self.delta.changed.remove(&id);
            self.delta.removed_components.remove(&id);
            shared.counters.tombstones_placed += 1;
        }
        if self.delta.removed.contains(&id) {
            shared.counters.removed_skipped += 1;
            return true;
        }
        false
    }

    /// Activation spawned `entity` for `guid` and wrote the components `paths`: what it
    /// wrote becomes the baseline, and the delta's patches for the entity are applied.
    pub(super) fn spawned<'p>(
        &mut self,
        shared: &mut PersistShared,
        world: &mut World,
        entity: Entity,
        guid: u64,
        paths: impl Iterator<Item = &'p str>,
    ) {
        if !shared.enabled {
            return;
        }
        self.tracked.forget(guid);
        let mut baseline = BTreeMap::new();
        for path in paths {
            if shared.never.contains(path) {
                continue;
            }
            if let Ok(Some(value)) = world.get_value(entity, path) {
                baseline.insert(path.to_string(), euc_reflect::to_binary(&value));
            }
        }
        self.tracked.by_entity.insert(entity.to_bits(), guid);
        self.tracked.by_guid.insert(
            guid,
            Tracked {
                entity,
                baseline,
                adopted: false,
            },
        );
        if let Some(patches) = self.delta.changed.get(&EntityGuid(guid)) {
            for (path, patch) in patches {
                if shared.never.contains(path) {
                    continue;
                }
                apply_patch(&mut shared.counters, world, entity, path, patch);
            }
        }
        if let Some(paths) = self.delta.removed_components.get(&EntityGuid(guid)) {
            for path in paths {
                // Only what activation wrote: a component the entity was not given now is
                // not taken from it.
                if shared.never.contains(path)
                    || !self.tracked.by_guid[&guid].baseline.contains_key(path)
                {
                    continue;
                }
                apply_removal(&mut shared.counters, world, entity, path);
            }
        }
    }

    /// Activation is about to overwrite components of `guid`'s entity (a layer's override
    /// arriving or leaving) or to spawn it again: what the player changed is read back
    /// first, so [`Self::rewritten`] or [`Self::spawned`] can put it on top again.
    pub(super) fn before_write(&mut self, shared: &mut PersistShared, world: &World, guid: u64) {
        if !shared.enabled {
            return;
        }
        let mut counters = shared.counters;
        self.tracked
            .capture(shared, &mut counters, world, guid, &mut self.delta);
        shared.counters = counters;
    }

    /// Activation wrote `paths` on `guid`'s entity: those values are the baseline now, and
    /// the player's changes to them are applied again.
    pub(super) fn rewritten<'p>(
        &mut self,
        shared: &mut PersistShared,
        world: &mut World,
        guid: u64,
        paths: impl Iterator<Item = &'p str>,
    ) {
        if !shared.enabled {
            return;
        }
        let Some(tracked) = self.tracked.by_guid.get_mut(&guid) else {
            return;
        };
        let entity = tracked.entity;
        if tracked.adopted || !world.is_alive(entity) {
            return;
        }
        let patches = self.delta.changed.get(&EntityGuid(guid));
        let removals = self.delta.removed_components.get(&EntityGuid(guid));
        for path in paths {
            if shared.never.contains(path) {
                continue;
            }
            let value = match world.get_value(entity, path) {
                Ok(Some(value)) => value,
                // Activation took the component away (a layer that added it went, WPART-36):
                // it is not the player's to have removed.
                Ok(None) => {
                    tracked.baseline.remove(path);
                    continue;
                }
                Err(_) => continue,
            };
            tracked
                .baseline
                .insert(path.to_string(), euc_reflect::to_binary(&value));
            if let Some(patch) = patches.and_then(|patches| patches.get(path)) {
                apply_patch(&mut shared.counters, world, entity, path, patch);
            }
            if removals.is_some_and(|removals| removals.contains(path)) {
                apply_removal(&mut shared.counters, world, entity, path);
            }
        }
    }

    /// What activation wrote for `guid`'s component `path`: the value without the player's
    /// changes. `None` when the entity or the component is not followed.
    pub(super) fn authored(&self, guid: u64, path: &str) -> Option<Value> {
        let bytes = self.tracked.by_guid.get(&guid)?.baseline.get(path)?;
        euc_reflect::from_binary(bytes).ok()
    }

    /// `entity` is about to be despawned because its cell or layer is going: it is read
    /// back into the delta and no longer followed. One the game already despawned is
    /// recorded as removed.
    pub(super) fn retire(&mut self, shared: &mut PersistShared, world: &World, entity: Entity) {
        if !shared.enabled {
            return;
        }
        let Some(guid) = self.tracked.by_entity.get(&entity.to_bits()).copied() else {
            return;
        };
        self.before_write(shared, world, guid);
        self.tracked.forget(guid);
    }

    /// Stops following `entity` because the game took it out of the cell: its authored copy
    /// is not spawned again.
    fn release(&mut self, shared: &PersistShared, entity: Entity) {
        if !shared.enabled {
            return;
        }
        let Some(guid) = self.tracked.by_entity.get(&entity.to_bits()).copied() else {
            return;
        };
        let id = EntityGuid(guid);
        let adopted = self
            .tracked
            .by_guid
            .get(&guid)
            .is_some_and(|tracked| tracked.adopted);
        self.tracked.forget(guid);
        self.delta.changed.remove(&id);
        self.delta.added.remove(&id);
        self.delta.removed_components.remove(&id);
        if !adopted {
            self.delta.removed.insert(id);
        }
    }

    fn adopt(&mut self, shared: &PersistShared, entity: Entity, guid: EntityGuid) {
        if !shared.enabled {
            return;
        }
        self.tracked.forget(guid.0);
        self.tracked.by_entity.insert(entity.to_bits(), guid.0);
        self.tracked.by_guid.insert(
            guid.0,
            Tracked {
                entity,
                baseline: BTreeMap::new(),
                adopted: true,
            },
        );
        // Listed at once, so a cell that fails before it is captured still knows of it.
        self.delta.added.entry(guid).or_default();
    }

    /// The next added entity of the delta that has not been spawned, with its components.
    pub(super) fn next_added(&mut self) -> Option<(EntityGuid, Vec<(String, Value)>)> {
        use std::ops::Bound::{Excluded, Unbounded};
        let range = match self.added_done {
            Some(done) => (Excluded(done), Unbounded),
            None => (Unbounded, Unbounded),
        };
        let (guid, values) = self.delta.added.range(range).next()?;
        self.added_done = Some(*guid);
        let values = values
            .iter()
            .map(|(path, value)| (path.clone(), value.clone()))
            .collect();
        Some((*guid, values))
    }

    /// Whether the delta has added entities [`Self::next_added`] has not handed out.
    pub(super) fn has_added_left(&self) -> bool {
        match self.added_done {
            Some(done) => self
                .delta
                .added
                .keys()
                .next_back()
                .is_some_and(|last| *last > done),
            None => !self.delta.added.is_empty(),
        }
    }

    /// An added entity was spawned from the delta as `entity`.
    pub(super) fn added_spawned(
        &mut self,
        shared: &mut PersistShared,
        entity: Entity,
        guid: EntityGuid,
    ) {
        self.adopt(shared, entity, guid);
        shared.counters.added_spawned += 1;
    }

    /// The cell is gone: what is left of its delta goes back to the store. Entities still
    /// followed were never despawned through the cell, so they are read back first.
    pub(super) fn finish(mut self, shared: &mut PersistShared, world: &World, cell: CellId) {
        if !shared.enabled {
            return;
        }
        let left: Vec<u64> = self.tracked.by_guid.keys().copied().collect();
        for guid in left {
            self.before_write(shared, world, guid);
        }
        shared.store.set(cell, self.delta);
    }

    /// The delta as it would be if the cell unloaded now.
    fn snapshot(&self, shared: &PersistShared, world: &World) -> CellDelta {
        let mut delta = self.delta.clone();
        // A snapshot is a read: its work is not counted.
        let mut counters = PersistCounters::default();
        for guid in self.tracked.by_guid.keys() {
            self.tracked
                .capture(shared, &mut counters, world, *guid, &mut delta);
        }
        delta
    }
}

impl PersistShared {
    pub(super) fn dropped_component(&mut self) {
        self.counters.patches_dropped += 1;
    }
}

fn live_cells_error(what: &str) -> WorldError {
    WorldError::BadDelta(format!(
        "{what} while cells are live: do it before the first update, or after every cell has unloaded"
    ))
}

impl Activation {
    /// Turns the persistence hooks on: from now on every entity a cell spawns is followed
    /// and every cell that unloads leaves a [`CellDelta`]. Refused while cells are live,
    /// because their entities were spawned without a baseline. Off by default: a world
    /// that is never saved pays nothing.
    pub fn enable_persistence(&mut self) -> Result<(), WorldError> {
        if self.persist.enabled {
            return Ok(());
        }
        if !self.cells.is_empty() {
            return Err(live_cells_error("persistence cannot be turned on"));
        }
        self.persist.enabled = true;
        Ok(())
    }

    pub fn persistence_enabled(&self) -> bool {
        self.persist.enabled
    }

    /// Saves the component `type_path` on an authored entity even when the cook gave the
    /// entity none: a marker or a state the game adds in play. It is saved whole.
    pub fn always_persist(&mut self, type_path: &str) {
        self.persist.always.insert(type_path.to_string());
    }

    /// Keeps the component `type_path` out of every delta: it is neither captured nor
    /// patched. For a component that holds a handle, a cache, or anything relative to the
    /// local origin.
    pub fn never_persist(&mut self, type_path: &str) {
        self.persist.never.insert(type_path.to_string());
    }

    /// Replaces the stored deltas with `deltas`, as a load does, and turns persistence on.
    /// Refused while cells are live (unload the world first: a delta is applied as its cell
    /// activates) and when a delta is malformed.
    pub fn load_deltas(&mut self, deltas: CellDeltas) -> Result<(), WorldError> {
        if !self.cells.is_empty() {
            return Err(live_cells_error("deltas cannot be loaded"));
        }
        for (cell, delta) in deltas.iter() {
            if let Some(problem) = delta.problem() {
                return Err(WorldError::BadDelta(format!("cell {cell:?}: {problem}")));
            }
        }
        if deltas.unplaced.iter().any(|guid| guid.0 == 0) {
            return Err(WorldError::BadDelta("guid 0 is reserved".into()));
        }
        self.persist.store = deltas;
        self.persist.enabled = true;
        Ok(())
    }

    /// Every cell's delta as of now, for a save: the stored ones, and for each live cell
    /// what it would leave if it unloaded this tick. Nothing is unloaded or changed. The
    /// live cells are read in full in this call, so take it where a save's cost is
    /// acceptable. Empty when persistence is off.
    pub fn capture_deltas(&self, world: &World) -> CellDeltas {
        let mut out = self.persist.store.clone();
        if !self.persist.enabled {
            return out;
        }
        for (cell, live) in &self.cells {
            out.set(*cell, live.persist.snapshot(&self.persist, world));
        }
        out
    }

    /// The deltas of the cells that are not live, and the unplaced tombstones.
    pub fn stored_deltas(&self) -> &CellDeltas {
        &self.persist.store
    }

    pub fn persist_counters(&self) -> PersistCounters {
        self.persist.counters
    }

    /// Takes `entity` out of the cell that spawned or adopted it: the cell no longer
    /// despawns it when it unloads, and its authored copy is not spawned again (the delta
    /// lists it as removed). The entity lives on as the game's; a vehicle driven out of
    /// its cell is the case. Returns the cell it left, or `None` when no cell has it.
    pub fn release_entity(&mut self, world: &World, entity: Entity) -> Option<CellId> {
        let guid = world.get::<EntityGuid>(entity).map(|guid| guid.0);
        for (cell, live) in &mut self.cells {
            let mut found = false;
            if let Some(at) = live.entities.iter().position(|e| *e == entity) {
                live.entities.remove(at);
                found = true;
            }
            for layer in live.layers.values_mut() {
                if let Some(at) = layer.entities.iter().position(|e| *e == entity) {
                    layer.entities.remove(at);
                    found = true;
                }
            }
            for interior in live.interiors.values_mut() {
                if let Some(at) = interior.entities.iter().position(|e| *e == entity) {
                    interior.entities.remove(at);
                    found = true;
                }
            }
            if !found {
                continue;
            }
            // A layer's override of it has nothing to put back any more.
            if let Some(guid) = guid {
                live.overridden.remove(&guid);
            }
            live.persist.release(&self.persist, entity);
            return Some(*cell);
        }
        None
    }

    /// Gives `entity` to `cell`: it is despawned when the cell unloads, saved in full in
    /// the cell's delta (`added`) and spawned again when the cell loads. For an entity
    /// spawned in play that belongs to a place (a dropped item), or one released from
    /// another cell and parked here. The cell must be active, and the entity alive, with
    /// an [`EntityGuid`], and in no cell.
    pub fn adopt_entity(
        &mut self,
        world: &World,
        cell: CellId,
        entity: Entity,
    ) -> Result<(), WorldError> {
        let refuse = |why: &str| Err(WorldError::BadDelta(format!("cannot adopt: {why}")));
        if !world.is_alive(entity) {
            return refuse("the entity is not alive");
        }
        let Some(guid) = world.get::<EntityGuid>(entity).copied() else {
            return refuse("the entity has no EntityGuid");
        };
        let owned = self.cells.values().any(|live| {
            live.entities.contains(&entity)
                || live
                    .layers
                    .values()
                    .any(|layer| layer.entities.contains(&entity))
                || live
                    .interiors
                    .values()
                    .any(|interior| interior.entities.contains(&entity))
        });
        if owned {
            return refuse("a cell already has the entity");
        }
        let Some(live) = self
            .cells
            .get_mut(&cell)
            .filter(|live| live.activated && !live.deactivating)
        else {
            return refuse("the cell is not active");
        };
        live.entities.push(entity);
        live.persist.adopt(&self.persist, entity, guid);
        Ok(())
    }
}

impl<B: AsRef<[u8]>> WorldPartition<B> {
    /// [`Activation::enable_persistence`].
    pub fn enable_persistence(&mut self) -> Result<(), WorldError> {
        self.activation.enable_persistence()
    }

    /// [`Activation::always_persist`].
    pub fn always_persist(&mut self, type_path: &str) {
        self.activation.always_persist(type_path);
    }

    /// [`Activation::never_persist`].
    pub fn never_persist(&mut self, type_path: &str) {
        self.activation.never_persist(type_path);
    }

    /// [`Activation::load_deltas`].
    pub fn load_deltas(&mut self, deltas: CellDeltas) -> Result<(), WorldError> {
        self.activation.load_deltas(deltas)
    }

    /// [`Activation::capture_deltas`].
    pub fn capture_deltas(&self, world: &World) -> CellDeltas {
        self.activation.capture_deltas(world)
    }

    /// [`Activation::release_entity`].
    pub fn release_entity(&mut self, world: &World, entity: Entity) -> Option<CellId> {
        self.activation.release_entity(world, entity)
    }

    /// [`Activation::adopt_entity`].
    pub fn adopt_entity(
        &mut self,
        world: &World,
        cell: CellId,
        entity: Entity,
    ) -> Result<(), WorldError> {
        self.activation.adopt_entity(world, cell, entity)
    }
}
