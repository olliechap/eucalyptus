//! Archetype ECS for Eucalyptus.
//!
//! Table components live in chunked columns. Sparse components use a sparse set. Typed
//! [`QueryState`]s iterate both.
//! Schedules run in registration order, or as a plan of conflict-free waves. A function system
//! ([`World::add_fn_system`]) declares its access through its parameters; a system added with
//! `add_system*` takes `&mut World` and declares reads and writes by name. The waves still run
//! one system at a time on the calling thread: the plan is what a parallel executor will run.
//! `map_parallel` is the data-parallel path and runs on kernel jobs.

// Only `chunk` (aligned column chunks) uses `unsafe`; it allows it locally.
#![deny(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod bundle;
mod chunk;
mod executor;
mod guid;
mod guid_mint;
mod hierarchy;
mod hooks;
mod query;
mod relation;
mod removals;
mod rollback;
mod schedule;
mod storage;
mod system;
mod world_rollback;

#[cfg(feature = "tools")]
pub use agent_surface::{ComponentType, EcsSurface};
pub use bundle::Bundle;
pub use guid::EntityGuid;
use guid::{ComponentHooks, HookVerdict};
pub use guid_mint::{GuidMinter, GuidMinterState};
pub use hooks::HookContext;
pub use query::{
    Access, Added, Changed, ChunkView, QueryData, QueryFilter, QueryIter, QueryState,
    ReadOnlyQueryData, With, Without,
};
pub use relation::{DespawnPolicy, Related, Relation, RelationKind};
pub use removals::Removal;
pub use rollback::{ColumnRestore, ColumnSnapshot, RollbackSet, RollbackSetBuilder};
pub use schedule::{Ambiguity, OrderTarget, ScheduleReport, SetConfig, SystemSet};
use schedule::{Anchor, SetEntry};
pub use system::{
    Commands, EventReader, EventWriter, Fetching, IntoSystem, Local, Pool, Prepared, Query, Res,
    ResMut, RunInfo, SpawnCommands, System, SystemParam,
};
pub use world_rollback::{WorldRestore, WorldRollbackSet, WorldRollbackSetBuilder, WorldSnapshot};

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use euc_memory::MemTag;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use storage::{Archetype, Column, SparseSet, TypedCol};
use thiserror::Error;

static NEXT_WORLD: AtomicU32 = AtomicU32::new(1);

/// A write at `stamp` is visible to a reader whose last tick was `since`.
///
/// The half-range test is the wrapping `u32` rule: a delta in `1..2^31` counts
/// as a newer write, so the counter can pass `u32::MAX`.
pub fn tick_changed(stamp: u32, since: u32) -> bool {
    let delta = stamp.wrapping_sub(since);
    delta > 0 && delta < 0x8000_0000
}

/// A reader's `since` against the current change tick, decided once per read: one rule for
/// [`World::changed`], [`World::value_changed`] and [`World::changed_since`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ChangeWindow {
    /// `since` is at or after the current tick: nothing is newer.
    Nothing,
    /// `since` is at least 2^31 ticks behind, older than the comparison window: every holder
    /// counts as changed, since over-reporting is safe and losing a change is not.
    Everything,
    /// Compare stamps as queries do, by [`tick_changed`] against the truncated `since`.
    Since(u32),
}

impl ChangeWindow {
    fn admits(self, stamp: u32) -> bool {
        match self {
            Self::Nothing => false,
            Self::Everything => true,
            Self::Since(since) => tick_changed(stamp, since),
        }
    }
}

/// The rows of one stamp column that a [`ChangeWindow`] admits, in row order. The scan is a
/// tight loop over the `u32`s with the window's case fixed outside it.
struct StampScan<'a> {
    stamps: &'a [AtomicU32],
    row: usize,
    window: ChangeWindow,
}

impl<'a> StampScan<'a> {
    fn new(stamps: &'a [AtomicU32], window: ChangeWindow) -> Self {
        Self {
            stamps,
            row: 0,
            window,
        }
    }
}

impl Iterator for StampScan<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let rest = self.stamps.get(self.row..)?;
        let found = match self.window {
            ChangeWindow::Nothing => None,
            ChangeWindow::Everything => (!rest.is_empty()).then_some(0),
            ChangeWindow::Since(since) => rest
                .iter()
                .position(|stamp| tick_changed(stamp.load(Ordering::Relaxed), since)),
        };
        let Some(offset) = found else {
            self.row = self.stamps.len();
            return None;
        };
        let row = self.row + offset;
        self.row = row + 1;
        Some(row)
    }
}

pub fn column_chunk_capacity<T>() -> usize {
    storage::chunk_capacity::<T>()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Entity {
    index: u32,
    generation: u32,
}

impl Entity {
    pub fn index(self) -> u32 {
        self.index
    }

    pub fn generation(self) -> u32 {
        self.generation
    }

    pub fn to_bits(self) -> u64 {
        (u64::from(self.generation) << 32) | u64::from(self.index)
    }

    pub fn from_bits(bits: u64) -> Option<Self> {
        let generation = (bits >> 32) as u32;
        if generation == 0 {
            return None;
        }
        Some(Self {
            index: bits as u32,
            generation,
        })
    }

    /// The id agent tools show: `"3v1"` is index 3, generation 1.
    pub fn agent_id(self) -> String {
        format!("{}v{}", self.index, self.generation)
    }

    /// Reads an [`agent_id`](Self::agent_id). `None` for anything else, generation 0 included.
    pub fn from_agent_id(id: &str) -> Option<Self> {
        let (index, generation) = id.split_once('v')?;
        let (index, generation) = (index.parse::<u32>().ok()?, generation.parse::<u32>().ok()?);
        Self::from_bits((u64::from(generation) << 32) | u64::from(index))
    }

    /// Reads an [`agent_id`](Self::agent_id) only in its canonical form, the one `agent_id`
    /// writes: `"+3v1"` and `"03v1"` are refused, as is generation 0. Serde and `Reflect` decode
    /// through this, so a round trip is exact (ECS-21).
    fn from_canonical_agent_id(id: &str) -> Option<Self> {
        Self::from_agent_id(id).filter(|entity| entity.agent_id() == id)
    }
}

/// The form serde and `Reflect` give a malformed `Entity`.
const ENTITY_FORM: &str = "\"<index>v<generation>\", such as \"3v1\"";

/// An `Entity` is its canonical [`agent_id`](Entity::agent_id) text in every serde format, the
/// same form `Reflect` and the agent tools use (ECS-21). A dead entity's id stays legal data: a
/// stale handle that `World::is_alive` tells apart.
impl Serialize for Entity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.agent_id())
    }
}

impl<'de> Deserialize<'de> for Entity {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Entity::from_canonical_agent_id(&text).ok_or_else(|| {
            serde::de::Error::custom(format!("Entity: expected {ENTITY_FORM}, found {text:?}"))
        })
    }
}

/// `Value::Str` of the canonical agent id, under the type name `"Entity"`, which persistent
/// formats look for to map entity references to `EntityGuid` (ECS-21).
impl euc_reflect::Reflect for Entity {
    fn type_name(&self) -> &'static str {
        "Entity"
    }
    fn type_info() -> &'static euc_reflect::TypeInfo {
        static INFO: euc_reflect::TypeInfo =
            euc_reflect::TypeInfo::leaf("Entity", euc_reflect::TypeKind::Primitive);
        &INFO
    }
    fn to_value(&self) -> euc_reflect::Value {
        euc_reflect::Value::Str(self.agent_id())
    }
}

impl euc_reflect::FromReflect for Entity {
    fn from_value(value: &euc_reflect::Value) -> Result<Self, euc_reflect::ReflectError> {
        match value {
            euc_reflect::Value::Str(text) => Entity::from_canonical_agent_id(text),
            _ => None,
        }
        .ok_or_else(|| euc_reflect::ReflectError::Type {
            name: "Entity".to_string(),
            expected: ENTITY_FORM.to_string(),
            found: format!("{value:?}"),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WorldId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ComponentId(pub u16);

pub trait Component: Send + Sync + 'static {
    /// False for a component that changes only through insert and remove, so the world sees
    /// every change (`EntityGuid`). `World::get_mut`, `&mut T` in queries and
    /// `World::map_parallel` then fail to build for it. The check runs when the code is
    /// monomorphised, so `cargo build` and `cargo test` report it and `cargo check` does not.
    const MUTABLE: bool = true;

    /// True for a type whose public hooks run (ECS-17). Without it the four hook functions
    /// below are never called, whatever they hold, and `insert` and `remove` pay nothing for
    /// hooks (the check is settled at compile time). Hooks are infallible, see the world
    /// read-only and make structural changes through their [`HookContext::commands`], which
    /// apply once the `insert`, `remove` or `despawn` that ran them returns. A hooked type
    /// cannot go in a [`RollbackSet`]. The module spec's Component hooks section gives the order.
    const HOOKED: bool = false;

    /// After a value is stored on an entity that did not hold one, before `on_insert`.
    fn on_add(_ctx: HookContext<'_>) {}

    /// After every store through `insert`, a replace included.
    fn on_insert(_ctx: HookContext<'_>) {}

    /// Before a stored value is replaced or removed (a despawn included), while it is still
    /// stored.
    fn on_replace(_ctx: HookContext<'_>) {}

    /// Before a value leaves the entity (a remove or a despawn), after `on_replace`, while it
    /// is still stored.
    fn on_remove(_ctx: HookContext<'_>) {}

    /// Engine-internal: set only by `Relation<R>` and `Related<R>` (ECS-13), whose kind joins
    /// the hook table at their first store. Read only for an immutable type, so others pay
    /// nothing.
    #[doc(hidden)]
    const RELATION: Option<fn(&mut World)> = None;
}

/// A post-monomorphisation check that `T` may be written in place.
pub(crate) struct AssertMutable<T>(std::marker::PhantomData<T>);

impl<T: Component> AssertMutable<T> {
    pub(crate) const OK: () = assert!(
        T::MUTABLE,
        "this component is immutable: change it with World::insert or World::remove"
    );
}
pub trait Resource: Send + Sync + 'static {}
pub trait Event: Send + Sync + 'static {}

/// Parent link. Immutable: re-parent with [`World::insert`], unparent with [`World::remove`].
/// Despawning the parent despawns the child. A dead parent, the entity itself or one of its
/// descendants is refused ([`EcsError::Dead`], [`EcsError::HierarchyCycle`]); the same parent
/// again changes nothing. World snapshots carry it.
///
/// ```compile_fail
/// # use euc_ecs::{ChildOf, World, WorldDesc};
/// let mut world = World::new(WorldDesc::default());
/// let child = world.spawn();
/// world.get_mut::<ChildOf>(child);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildOf(pub Entity);
impl Component for ChildOf {
    const MUTABLE: bool = false;
}

/// The children of a parent, maintained by the engine from [`ChildOf`] and sorted by entity
/// index. A parent holds it exactly when it has at least one child. That order exists for
/// determinism only (the despawn cascade follows it); a sibling order users see belongs in a
/// component of its own. Immutable, and a public insert or remove is refused with
/// [`EcsError::EngineMaintained`]: change the hierarchy through `ChildOf`.
///
/// ```compile_fail
/// # use euc_ecs::{Children, World, WorldDesc};
/// let mut world = World::new(WorldDesc::default());
/// let parent = world.spawn();
/// world.get_mut::<Children>(parent);
/// ```
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Children(pub Vec<Entity>);

/// By hand, so `clone_from` keeps the list's buffer: a whole-world rollback copies `Children`
/// that way every frame (ECS-23), and `derive(Clone)` would reallocate.
impl Clone for Children {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }

    fn clone_from(&mut self, source: &Self) {
        self.0.clone_from(&source.0);
    }
}

impl Component for Children {
    const MUTABLE: bool = false;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldKind {
    Editor,
    Headless,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutorMode {
    Deterministic,
    Parallel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleLabel {
    Startup,
    PreTick,
    Tick,
    PostTick,
    Extract,
    Frame,
    Shutdown,
}

pub const SCHEDULES: [ScheduleLabel; 7] = [
    ScheduleLabel::Startup,
    ScheduleLabel::PreTick,
    ScheduleLabel::Tick,
    ScheduleLabel::PostTick,
    ScheduleLabel::Extract,
    ScheduleLabel::Frame,
    ScheduleLabel::Shutdown,
];

pub struct WorldDesc {
    pub kind: WorldKind,
    /// Removal records the world keeps, shared by every tracked component
    /// (`ecs.removal_log_capacity`). Clamped to 64..=1_048_576. Default 65_536 (ECS-19).
    pub removal_log_capacity: u32,
}

impl Default for WorldDesc {
    fn default() -> Self {
        Self {
            kind: WorldKind::Headless,
            removal_log_capacity: removals::DEFAULT_CAPACITY,
        }
    }
}

#[derive(Error, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EcsError {
    #[error("entity {0} is not alive")]
    Dead(u64),
    #[error("snapshot: {0}")]
    Snapshot(String),
    /// A function system whose parameters conflict with each other.
    #[error("system {system} asks for {how}; split it or drop one parameter")]
    SystemConflict {
        system: String,
        ty: String,
        how: String,
    },
    /// No component registered with [`World::register_reflect`] has this path or short name.
    #[error("no reflected component is named {0}")]
    UnknownComponent(String),
    /// No resource registered with [`World::register_reflect_resource`] has this path or short
    /// name.
    #[error("no reflected resource is named {0}")]
    UnknownResource(String),
    /// A short name that more than one reflected type has; `candidates` are their paths, sorted.
    /// Name one by its path (ECS-22).
    #[error("`{name}` names more than one reflected type: {}", candidates.join(", "))]
    AmbiguousName {
        name: String,
        candidates: Vec<String>,
    },
    /// A value that does not fit the component it was given for.
    #[error("{component}: {message}")]
    Reflect { component: String, message: String },
    /// Another live entity holds this guid. `holder` is its `Entity::to_bits`.
    #[error("guid {guid:016x} already belongs to entity {holder}")]
    DuplicateGuid { guid: u64, holder: u64 },
    /// The entity already holds a different guid. Remove it first to change identity.
    #[error("entity {entity} already has guid {guid:016x}; remove it before assigning another")]
    GuidAlreadySet { entity: u64, guid: u64 },
    /// `EntityGuid(0)` is reserved.
    #[error("guid {0:016x} is reserved")]
    ReservedGuid(u64),
    /// The parent is the child itself or one of its descendants. Both are `Entity::to_bits`.
    #[error("entity {parent} cannot be the parent of {child}: it is the child or a descendant")]
    HierarchyCycle { child: u64, parent: u64 },
    /// The engine maintains this component; it cannot be inserted or removed.
    #[error("{0} is maintained by the engine and cannot be inserted or removed")]
    EngineMaintained(&'static str),
    /// A relation's target is its source (ECS-13). `entity` is `Entity::to_bits`.
    #[error("entity {entity} cannot relate to itself through {relation}")]
    RelationToSelf { relation: &'static str, entity: u64 },
    /// A despawn that would leave a live `Forbid` source relating to an entity it removes
    /// (ECS-13); nothing changed. `target` and `source_entity` are `Entity::to_bits` (not
    /// `source`, which `thiserror` reserves for an error's cause).
    #[error(
        "entity {source_entity} relates to {target} through {relation}, which forbids despawning it"
    )]
    DespawnForbidden {
        relation: &'static str,
        target: u64,
        source_entity: u64,
    },
    /// The guid minter has minted its last counter value; its owner takes a new minter id.
    #[error("guid minter {minter_id} is exhausted; take a new minter id")]
    GuidMinterExhausted { minter_id: u32 },
    /// A minter id above `GuidMinter::MAX_MINTER_ID` or a counter past `GuidMinter::COUNTER_END`.
    #[error("guid minter {minter_id} with next {next} is out of range")]
    InvalidGuidMinter { minter_id: u32, next: u64 },
    /// Records after `since` may have been dropped: the log overflowed, the world was restored,
    /// or tracking started after `since`. Records are complete from change tick `horizon`. The
    /// reader resyncs from the world and continues with its `now`, not with `horizon` (ECS-19).
    #[error(
        "removal records are complete only after change tick {horizon}; resync from the world and continue from now"
    )]
    RemovalsLost { horizon: u64 },
    /// This world does not track removals of the component, or does not know the id.
    #[error(
        "removals of component {0:?} are not tracked; call World::track_removals at bind time"
    )]
    RemovalsUntracked(ComponentId),
    /// Conflicting systems that nothing orders, in a schedule a Deterministic world refuses to
    /// run (ECS-12e): order each pair, or [`World::allow_ambiguity`] where the order does not
    /// matter. The same pairs as [`World::schedule_report`]'s `ambiguities`.
    #[error("schedule {schedule:?} has systems that nothing orders: {}; order each pair or allow it with World::allow_ambiguity", ambiguity_list(pairs))]
    Ambiguous {
        schedule: ScheduleLabel,
        pairs: Vec<Ambiguity>,
    },
    /// Systems ordered in a cycle, in a schedule a Deterministic world refuses to run
    /// (ECS-12e). Each cycle by name, as [`World::schedule_report`]'s `cycles`.
    #[error("schedule {schedule:?} has order cycles: {}", cycle_list(cycles))]
    OrderCycle {
        schedule: ScheduleLabel,
        cycles: Vec<Vec<&'static str>>,
    },
}

/// The pairs of an [`EcsError::Ambiguous`], as its message names them.
fn ambiguity_list(pairs: &[Ambiguity]) -> String {
    pairs
        .iter()
        .map(|pair| {
            format!(
                "{} and {} (on {})",
                pair.first,
                pair.second,
                pair.on.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The cycles of an [`EcsError::OrderCycle`], as its message names them.
fn cycle_list(cycles: &[Vec<&'static str>]) -> String {
    cycles
        .iter()
        .map(|cycle| cycle.join(" -> "))
        .collect::<Vec<_>>()
        .join("; ")
}

/// A copy of `name` that lives until the process exits, one per distinct text (SCRIPT-15).
///
/// A world keeps the names it is given (components, reflected types, resources, systems) and
/// hands them back as `&'static str`. Names a plugin library passes point into that library,
/// which is unmapped when it unloads, so the world stores this copy instead: it is on the heap,
/// which a library's unload does not touch. Names are registered once per type or system, so
/// the copies are bounded by the distinct names the process has seen. A world reaches this
/// function through [`Interners`], which [`World::new`] fills, so a plugin library that
/// registers into the host's world uses the host's set, not its own copy of it (SCRIPT-23).
fn intern(name: &'static str) -> &'static str {
    static NAMES: std::sync::Mutex<std::collections::BTreeSet<&'static str>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut names = NAMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(found) = names.get(name) {
        return found;
    }
    let copy: &'static str = Box::leak(Box::from(name));
    names.insert(copy);
    copy
}

/// [`intern`] for a system's access list: a copy of `names` whose every name is interned, so
/// it stays readable after the code that registered it is unloaded (SCRIPT-17). One copy per
/// distinct list, as [`intern`] keeps one per distinct name.
fn intern_list(names: &'static [&'static str]) -> &'static [&'static str] {
    static LISTS: std::sync::Mutex<std::collections::BTreeSet<&'static [&'static str]>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    if names.is_empty() {
        return &[];
    }
    let mut lists = LISTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(found) = lists.get(names) {
        return found;
    }
    let copy: &'static [&'static str] =
        Box::leak(names.iter().map(|name| intern(name)).collect::<Box<[_]>>());
    lists.insert(copy);
    copy
}

/// Where a world makes its copies of the names, access lists and type descriptions it is given
/// (SCRIPT-15, SCRIPT-17): [`intern`], [`intern_list`] and [`euc_reflect::detached`], as the
/// copy of this crate that ran [`World::new`] compiled them (SCRIPT-23).
///
/// Each of those keeps its copies in a set that is a static of the crate that holds it. A plugin
/// library links its own copy of `euc_ecs` and `euc_reflect`, so had its registration called
/// them directly, every load of the library would start from an empty set and leak one more
/// copy of everything it registers. Registration calls through the world's pointers instead,
/// which name the host's functions when the host made the world, so copies are shared across
/// loads and bounded by the distinct descriptions the process has seen. Only registration reads
/// them; no tick does.
///
/// A world a library makes with its own `World::new` holds that library's functions, like its
/// systems' closures and vtables, so it must not outlive the library.
#[derive(Clone, Copy)]
struct Interners {
    name: fn(&'static str) -> &'static str,
    list: fn(&'static [&'static str]) -> &'static [&'static str],
    type_info: fn(&'static euc_reflect::TypeInfo) -> &'static euc_reflect::TypeInfo,
}

impl Interners {
    /// This copy of the crate's own functions.
    const OWN: Self = Self {
        name: intern,
        list: intern_list,
        type_info: euc_reflect::detached,
    };

    /// A copy of `desc` that holds only interned names (SCRIPT-15, SCRIPT-17).
    fn desc(self, desc: SystemDesc) -> SystemDesc {
        SystemDesc {
            name: (self.name)(desc.name),
            reads: (self.list)(desc.reads),
            writes: (self.list)(desc.writes),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SystemDesc {
    pub name: &'static str,
    pub reads: &'static [&'static str],
    pub writes: &'static [&'static str],
}

/// A one-shot change to apply to a world later.
pub(crate) type WorldOp = Box<dyn FnOnce(&mut World) + Send>;

pub struct CommandBuffer {
    ops: Vec<WorldOp>,
}

impl CommandBuffer {
    pub fn new() -> Self {
        Self { ops: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn push(&mut self, op: impl FnOnce(&mut World) + Send + 'static) {
        self.ops.push(Box::new(op));
    }

    pub fn apply(self, world: &mut World) {
        for op in self.ops {
            op(world);
        }
    }
}

impl Default for CommandBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
struct Location {
    archetype: u32,
    row: u32,
}

struct CompReg {
    id: ComponentId,
    name: &'static str,
    type_id: TypeId,
    /// `std::any::type_name`, for registration panic messages only.
    type_name: &'static str,
    sparse: bool,
    size: usize,
    align: usize,
}

/// One RON string per entity index, `None` where the entity has no value.
type Rows = Vec<Option<String>>;
type PullFn = Box<dyn Fn(&World) -> Rows + Send + Sync>;
/// Decodes a column's rows against a snapshot of `entities` entities without touching the
/// world, so a restore checks every row before it changes anything (ECS-31).
type DecodeFn = Box<dyn Fn(&[Option<String>], usize) -> Result<Staged, EcsError> + Send + Sync>;
/// A decoded column, inserted into the restored world's live entities.
type Staged = Box<dyn FnOnce(&mut World) -> Result<(), EcsError>>;

/// A component registered with [`World::register_reflect`], read and written as a `Value`.
pub(crate) struct ReflectReg {
    name: &'static str,
    /// The world's own copy ([`euc_reflect::detached`]), or a built-in type's description.
    info: euc_reflect::TypeRef,
    get: fn(&World, Entity) -> Option<euc_reflect::Value>,
    set: fn(&mut World, Entity, &euc_reflect::Value) -> Result<(), EcsError>,
    /// Removes the component through [`World::remove`], so hooks, removal records and the
    /// `Children` guard apply as for a typed removal (ECS-28).
    remove: fn(&mut World, Entity) -> Result<(), EcsError>,
    stamp: fn(&World, Entity) -> Option<u32>,
}

/// A reflected component found by name once, to read from many entities
/// ([`World::value_reader`]). [`World::get_value`] looks through every registered type each time.
#[derive(Clone, Copy)]
pub struct ValueReader<'w> {
    world: &'w World,
    reg: &'w ReflectReg,
}

impl ValueReader<'_> {
    /// `entity`'s component as a reflected value, or `None` when it has none or is not alive.
    pub fn read(&self, entity: Entity) -> Option<euc_reflect::Value> {
        (self.reg.get)(self.world, entity)
    }
}

/// A resource registered with [`World::register_reflect_resource`].
struct ResourceReg {
    name: &'static str,
    /// The world's own copy ([`euc_reflect::detached`]).
    info: euc_reflect::TypeRef,
    get: fn(&World) -> Option<euc_reflect::Value>,
}

struct Codec {
    name: &'static str,
    pull: PullFn,
    decode: DecodeFn,
    /// Presentation state (ECS-24): in snapshots, out of [`World::state_view_ron`] and
    /// [`World::state_hash`].
    cosmetic: bool,
}

type SystemFn = Box<dyn FnMut(&mut World) + Send>;

/// How a system runs.
enum Body {
    /// Added with `add_system*`: takes the world and declares access by name.
    Legacy(SystemFn),
    /// Added with `add_fn_system*`: a function system, or an exclusive one when `access` is
    /// `None`.
    Boxed(Box<dyn system::RunSystem>),
}

/// Reserves entity ids through `&World`: what [`World::reserve_entity`] and
/// [`SpawnCommands::spawn`] share.
/// It is `Sync` where the world is not, so jobs can share one.
#[derive(Clone, Copy)]
pub struct EntityReserver<'w> {
    free: &'w [u32],
    generations: &'w [u32],
    reserved: &'w AtomicU32,
}

impl<'w> EntityReserver<'w> {
    fn of(world: &'w World) -> Self {
        Self {
            free: &world.free,
            generations: &world.generations,
            reserved: &world.reserved,
        }
    }

    pub(crate) fn new(free: &'w [u32], generations: &'w [u32], reserved: &'w AtomicU32) -> Self {
        Self {
            free,
            generations,
            reserved,
        }
    }

    /// The id the `n`th spawn after the last flush will get: free slots from the end of the
    /// free list, then new indices.
    pub fn reserve(&self) -> Entity {
        // Relaxed: the count only has to give every caller its own `n`. Nothing else is
        // published through it; the flush that reads it back has `&mut World`, and getting that
        // borrow already orders it after every reservation.
        let n = self.reserved.fetch_add(1, Ordering::Relaxed) as usize;
        match self.free.len().checked_sub(n + 1) {
            Some(slot) => {
                let index = self.free[slot];
                Entity {
                    index,
                    generation: self.generations[index as usize].wrapping_add(1).max(1),
                }
            }
            None => Entity {
                index: (self.generations.len() + n - self.free.len()) as u32,
                generation: 1,
            },
        }
    }
}

/// A function system taken out of the world for one parallel segment (ECS-12d).
struct WaveSlot {
    index: usize,
    name: &'static str,
    tick: u32,
    priority: euc_kernel::TaskPriority,
    /// Out of the slot only while its job runs it; back before a panic leaves the segment.
    body: Option<Box<dyn system::RunSystem>>,
    nanos: u128,
    /// The run returned (it did not panic).
    done: bool,
}

/// Runs `f`; a panic inside it panics again with the system's name in front.
fn named_panic<R>(name: &str, f: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a non-text panic".to_owned());
            panic!("system {name} panicked: {message}");
        }
    }
}

/// A schedule's systems in order and packed into waves, for one executor mode (ECS-33). The
/// order and waves depend only on each system's label, name, anchors, access and kind, all set
/// when it is pushed, so a plan stands until the schedule version moves.
struct Plan {
    label: ScheduleLabel,
    mode: ExecutorMode,
    /// The set a [`World::run_set`] plan is restricted to (ECS-12b); `None` for a full run.
    set: Option<SystemSet>,
    /// [`World::schedule_version`] when it was planned.
    version: u64,
    order: Vec<usize>,
    waves: Vec<Vec<usize>>,
    /// The waves by system name, for [`World::last_plan`].
    names: Vec<Vec<&'static str>>,
    /// Parallel mode's steps and segments, which the executor runs by (ECS-12d); the waves
    /// stay the diagnostic view.
    ready: executor::ReadyPlan,
}

/// The lists one schedule run fills and empties, kept in the world between runs so a warm run
/// reuses their capacity (ECS-33). A run that panics leaves fresh ones behind.
#[derive(Default)]
struct RunLists {
    ran: Vec<(usize, SyncItem)>,
    sync: Vec<SyncItem>,
    slots: Vec<WaveSlot>,
    /// A segment's predecessor counts and ready queue (ECS-12d).
    waiting: Vec<u32>,
    queue: Vec<u32>,
}

/// The schedule as [`executor::ReadyPlan::build`] reads it.
struct PlanEdges<'a> {
    world: &'a World,
    graph: &'a schedule::Graph,
    members: Option<&'a [bool]>,
    node_of: Vec<Option<usize>>,
}

impl<'a> PlanEdges<'a> {
    fn new(world: &'a World, graph: &'a schedule::Graph, members: Option<&'a [bool]>) -> Self {
        let mut node_of = vec![None; world.systems.len()];
        for node in 0..graph.node_count() {
            if let Some(index) = graph.system_of(node) {
                node_of[index] = Some(node);
            }
        }
        Self {
            world,
            graph,
            members,
            node_of,
        }
    }
}

impl executor::Edges for PlanEdges<'_> {
    fn function_system(&self, index: usize) -> bool {
        self.world.is_function_system(index)
    }
    fn conflict(&self, a: usize, b: usize) -> bool {
        self.world.pair_conflict(a, b)
    }
    fn nodes(&self) -> usize {
        self.graph.node_count()
    }
    fn node_of(&self, index: usize) -> Option<usize> {
        self.node_of.get(index).copied().flatten()
    }
    fn preds(&self, node: usize) -> &[usize] {
        self.graph.preds(node)
    }
    fn member(&self, node: usize) -> Option<usize> {
        self.graph
            .system_of(node)
            .filter(|index| self.members.is_none_or(|members| members[*index]))
    }
}

/// What a schedule run applies at its sync point, in system order.
enum SyncItem {
    Ops(Vec<WorldOp>),
    Apply(usize),
}
type RunIf = Box<dyn Fn(&World) -> bool + Send>;

struct SystemEntry {
    desc: SystemDesc,
    label: ScheduleLabel,
    /// Where it is ordered: before or after systems and sets, any number (ECS-12a).
    anchors: Vec<Anchor>,
    /// The sets it was added in with [`System::in_set`].
    sets: Vec<SystemSet>,
    run_if: Option<RunIf>,
    body: Body,
    /// A function system's parameter access; `None` for systems that take the world.
    access: Option<query::Access>,
    /// Added with `add_fn_system*` (`Body::Boxed`), recorded at push: the planner reads this,
    /// not `body`, which a run swaps out while the system runs (ECS-33).
    boxed: bool,
    /// The kernel priority of its job in a parallel run (ECS-12d).
    priority: euc_kernel::TaskPriority,
    nanos: u128,
}

#[derive(Default)]
struct EventQueues {
    read: Vec<(TypeId, Box<dyn Any + Send + Sync>)>,
    write: Vec<(TypeId, Box<dyn Any + Send + Sync>)>,
}

impl EventQueues {
    fn send<T: Event>(&mut self, event: T) {
        self.write.push((TypeId::of::<T>(), Box::new(event)));
    }

    /// Last run's events of type `T`, in the order they were sent.
    fn iter<T: Event>(&self) -> impl Iterator<Item = &T> + '_ {
        self.read.iter().filter_map(|(ty, value)| {
            if *ty == TypeId::of::<T>() {
                value.downcast_ref::<T>()
            } else {
                None
            }
        })
    }

    fn copied<T: Event + Clone>(&self) -> Vec<T> {
        self.read
            .iter()
            .filter_map(|(ty, value)| {
                if *ty == TypeId::of::<T>() {
                    value.downcast_ref::<T>().cloned()
                } else {
                    None
                }
            })
            .collect()
    }

    fn flip(&mut self) {
        self.read.clear();
        std::mem::swap(&mut self.read, &mut self.write);
    }
}

pub struct World {
    kind: WorldKind,
    id: WorldId,
    generations: Vec<u32>,
    alive: Vec<bool>,
    live: usize,
    free: Vec<u32>,
    /// Ids handed out by [`World::reserve_entity`] since the last flush (ECS-06).
    reserved: AtomicU32,
    archetypes: Vec<Archetype>,
    by_sig: BTreeMap<Vec<TypeId>, usize>,
    location: Vec<Option<Location>>,
    edges: Vec<(u32, u32)>,
    sparse_types: Vec<TypeId>,
    sparse: BTreeMap<TypeId, SparseSet>,
    registry: Vec<CompReg>,
    resources: BTreeMap<TypeId, Box<dyn Any + Send + Sync>>,
    systems: Vec<SystemEntry>,
    /// Every set a schedule names, with its configuration (ECS-12a).
    set_entries: Vec<SetEntry>,
    /// [`World::add_to_set`]'s memberships by system name, resolved at plan time.
    memberships: Vec<(ScheduleLabel, &'static str, SystemSet)>,
    /// [`World::chain`]'s chains by system name, resolved at plan time.
    chains: Vec<(ScheduleLabel, Vec<&'static str>)>,
    /// Pairs [`World::allow_ambiguity`] declared, each name pair sorted.
    allowed_ambiguities: Vec<(&'static str, &'static str)>,
    deferred: Vec<WorldOp>,
    events: EventQueues,
    codecs: Vec<Codec>,
    /// One per relation kind in the hook table, in `NAME` order (ECS-43).
    relation_codecs: Vec<Codec>,
    reflected: Vec<ReflectReg>,
    reflected_resources: Vec<ResourceReg>,
    /// Advances once per `Tick` schedule run and once per query iteration. Atomic so a
    /// read-only query can advance it through `&World`.
    change_tick: AtomicU64,
    executor: ExecutorMode,
    /// The pool parallel waves run on; without one they run on the calling thread.
    jobs: Option<Arc<euc_kernel::JobSystem>>,
    /// Each schedule's order and waves (ECS-33), planned once and kept until a system is added.
    plans: Vec<Plan>,
    /// The plan [`Self::last_plan`] shows: the last schedule run's label, mode and, for a
    /// [`Self::run_set`], set.
    last_run: Option<(ScheduleLabel, ExecutorMode, Option<SystemSet>)>,
    /// Bumped by every change to the systems a plan reads: each push, and any future remove,
    /// replace or relabel. A cached plan stands while it is unchanged (ECS-33).
    schedule_version: u64,
    /// Lists a schedule run fills and empties, kept so a warm run reuses them (ECS-33).
    run_lists: RunLists,
    /// The lists a function system's run splits the world into, kept so a warm run reuses
    /// them (ECS-35).
    pool_buffers: system::PoolBuffers,
    tag: MemTag,
    /// Bumped when the table list is rebuilt, so cached query matches start again.
    archetype_epoch: u64,
    /// `EntityGuid → Entity` for the guids this world's entities carry (ECS-09), kept by the
    /// `EntityGuid` hooks.
    guids: BTreeMap<u64, Entity>,
    /// The component hook table, in registration order. Only immutable types are hooked, so
    /// `insert` and `remove` of a mutable component never read it.
    hooks: Vec<(TypeId, ComponentHooks)>,
    /// What public hooks queued, applied after the operation that ran them (ECS-17).
    hook_commands: CommandBuffer,
    /// Set while [`World::flush_hook_commands`] applies them, so nested operations leave the
    /// queue to it.
    flushing_hooks: bool,
    /// Set while a snapshot restore inserts: public hooks do not run.
    hooks_muted: bool,
    /// Removal records (ECS-19), from the first `track_removals`; `None` costs one branch per
    /// remove and despawn.
    removals: Option<Box<removals::RemovalLog>>,
    /// Reused by [`World::restore_columns`], so a steady-state restore allocates nothing.
    rollback_scratch: rollback::Scratch,
    removal_capacity: usize,
    /// Bumped by every restore that changes the allocator (ECS-23), so a holder of `Entity`
    /// values outside the world can tell that an id it holds may now name another entity.
    timeline: u64,
    /// The copies' interners, the host's when the host made this world (SCRIPT-23).
    interners: Interners,
    /// Set once a relation kind joins the hook table (ECS-13), so a world without one pays one
    /// branch per despawned entity.
    relation_kinds: bool,
    /// Set once a `Forbid` kind joins the hook table: only then does a despawn walk first.
    forbid_kinds: bool,
}

impl World {
    pub fn new(desc: WorldDesc) -> Self {
        let mut world = Self {
            kind: desc.kind,
            id: WorldId(NEXT_WORLD.fetch_add(1, Ordering::Relaxed)),
            generations: Vec::new(),
            alive: Vec::new(),
            live: 0,
            free: Vec::new(),
            reserved: AtomicU32::new(0),
            archetypes: Vec::new(),
            by_sig: BTreeMap::new(),
            location: Vec::new(),
            edges: Vec::new(),
            sparse_types: Vec::new(),
            sparse: BTreeMap::new(),
            registry: Vec::new(),
            resources: BTreeMap::new(),
            systems: Vec::new(),
            set_entries: Vec::new(),
            memberships: Vec::new(),
            chains: Vec::new(),
            allowed_ambiguities: Vec::new(),
            deferred: Vec::new(),
            events: EventQueues::default(),
            codecs: Vec::new(),
            relation_codecs: Vec::new(),
            reflected: Vec::new(),
            reflected_resources: Vec::new(),
            change_tick: AtomicU64::new(1),
            executor: ExecutorMode::Deterministic,
            jobs: None,
            plans: Vec::new(),
            last_run: None,
            schedule_version: 0,
            run_lists: RunLists::default(),
            pool_buffers: system::PoolBuffers::default(),
            tag: MemTag::Ecs,
            archetype_epoch: 0,
            guids: BTreeMap::new(),
            hooks: Vec::new(),
            hook_commands: CommandBuffer::new(),
            flushing_hooks: false,
            hooks_muted: false,
            removals: None,
            rollback_scratch: rollback::Scratch::default(),
            removal_capacity: removals::clamp_capacity(desc.removal_log_capacity),
            timeline: 0,
            interners: Interners::OWN,
            relation_kinds: false,
            forbid_kinds: false,
        };
        // By `TypeId`, so no `ComponentId` is allocated and no world's ids shift.
        world.hook::<EntityGuid>(guid::GUID_HOOKS);
        world.hook::<ChildOf>(hierarchy::CHILD_OF_HOOKS);
        world.hook::<Children>(hierarchy::CHILDREN_HOOKS);
        world.archetypes.push(Archetype::empty());
        world.by_sig.insert(Vec::new(), 0);
        world
    }

    pub fn kind(&self) -> WorldKind {
        self.kind
    }

    pub fn id(&self) -> WorldId {
        self.id
    }

    pub fn alive_count(&self) -> usize {
        self.live
    }

    /// Every live entity, in index order.
    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.alive
            .iter()
            .zip(&self.generations)
            .enumerate()
            .filter(|(_, (alive, _))| **alive)
            .map(|(index, (_, generation))| Entity {
                index: index as u32,
                generation: *generation,
            })
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    pub fn archetype_count(&self) -> usize {
        self.archetypes.len()
    }

    pub fn archetype_edge_count(&self) -> usize {
        self.edges.len()
    }

    pub fn executor(&self) -> ExecutorMode {
        self.executor
    }

    pub fn set_executor(&mut self, mode: ExecutorMode) {
        self.executor = mode;
    }

    /// The kernel job pool that [`ExecutorMode::Parallel`] runs each wave's function systems on
    /// at once (ECS-04). Without one, a wave's systems run one after another on the caller.
    pub fn set_job_system(&mut self, jobs: Arc<euc_kernel::JobSystem>) {
        self.jobs = Some(jobs);
    }

    /// The waves of the last schedule run, by system name, read from that run's cached plan.
    /// After a system is added the plan no longer stands, so this is empty until the next run.
    /// After an exclusive system runs a schedule from inside another, it shows the outer run's.
    pub fn last_plan(&self) -> &[Vec<&'static str>] {
        self.last_run
            .and_then(|(label, mode, set)| self.cached_plan(label, mode, set))
            .map_or(&[], |plan| &plan.names)
    }

    /// Register a component. Storage is fixed the first time a type is registered or stored:
    /// asking for sparse storage after values already sit in tables keeps table storage.
    pub fn register_component<T: Component>(
        &mut self,
        name: &'static str,
        sparse: bool,
    ) -> ComponentId {
        let ty = TypeId::of::<T>();
        if let Some(found) = self.registry.iter().find(|reg| reg.type_id == ty) {
            assert!(
                found.name == name,
                "component `{}` is registered as `{}`; it cannot also be registered as `{name}`",
                std::any::type_name::<T>(),
                found.name,
            );
            return found.id;
        }
        if let Some(found) = self.registry.iter().find(|reg| reg.name == name) {
            panic!(
                "component name `{name}` is registered for `{}`; `{}` cannot also use it",
                found.type_name,
                std::any::type_name::<T>(),
            );
        }
        let sparse = sparse && !self.archetypes.iter().any(|arch| arch.contains(ty));
        let id = ComponentId(self.registry.len() as u16);
        if sparse && !self.sparse_types.contains(&TypeId::of::<T>()) {
            self.sparse_types.push(TypeId::of::<T>());
        }
        self.registry.push(CompReg {
            id,
            name: (self.interners.name)(name),
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
            sparse,
            size: std::mem::size_of::<T>(),
            align: std::mem::align_of::<T>(),
        });
        id
    }

    /// The name `id` was registered under. This name, and those [`Self::reflected_names`],
    /// [`Self::system_names`], [`Self::system_timings`] and [`Self::conflicts`] return, are the
    /// world's own copies, so they stay readable after the code that registered them (a plugin
    /// library) is unloaded (SCRIPT-15).
    pub fn component_name(&self, id: ComponentId) -> Option<&'static str> {
        self.registry
            .iter()
            .find(|reg| reg.id == id)
            .map(|reg| reg.name)
    }

    pub fn component_is_sparse(&self, id: ComponentId) -> bool {
        self.registry
            .iter()
            .find(|reg| reg.id == id)
            .is_some_and(|reg| reg.sparse)
    }

    pub fn component_size(&self, id: ComponentId) -> Option<usize> {
        self.registry
            .iter()
            .find(|reg| reg.id == id)
            .map(|reg| reg.size)
    }

    pub fn component_align(&self, id: ComponentId) -> Option<usize> {
        self.registry
            .iter()
            .find(|reg| reg.id == id)
            .map(|reg| reg.align)
    }

    pub fn spawn(&mut self) -> Entity {
        self.flush_reserved();
        self.spawn_now()
    }

    /// An entity id for an entity that comes alive at the next flush (the next sync point, or
    /// the next spawn, despawn or insert). Takes `&self`, so systems running at once reserve
    /// without a lock; ids follow reservation order, so a single-threaded run always gets the
    /// same ones (ECS-06).
    pub fn reserve_entity(&self) -> Entity {
        EntityReserver::of(self).reserve()
    }

    /// What [`Self::reserve_entity`] reserves through, to share with jobs.
    /// Ids follow the order jobs call it in, so a system that hands it to several jobs gets ids
    /// in finish order; within one system, reserve on one thread. Systems reserve through
    /// [`SpawnCommands`], which runs spawning systems one wave apart (ECS-26).
    pub fn entity_reserver(&self) -> EntityReserver<'_> {
        EntityReserver::of(self)
    }

    /// Brings every reserved entity alive, in reservation order.
    pub fn flush_reserved(&mut self) {
        let count = std::mem::take(self.reserved.get_mut());
        for _ in 0..count {
            // `spawn_now` takes free slots and new indices in the order `EntityReserver` predicted.
            self.spawn_now();
        }
    }

    fn spawn_now(&mut self) -> Entity {
        let entity = if let Some(index) = self.free.pop() {
            let generation = self.generations[index as usize].wrapping_add(1).max(1);
            self.generations[index as usize] = generation;
            self.alive[index as usize] = true;
            self.live += 1;
            Entity { index, generation }
        } else {
            let index = self.generations.len() as u32;
            self.generations.push(1);
            self.alive.push(true);
            self.live += 1;
            self.location.push(None);
            Entity {
                index,
                generation: 1,
            }
        };
        let row = self.archetypes[0].push_bare(entity);
        self.location[entity.index as usize] = Some(Location { archetype: 0, row });
        entity
    }

    pub fn despawn(&mut self, entity: Entity) -> Result<(), EcsError> {
        // A despawn frees a slot, which would move the ids already reserved.
        self.flush_reserved();
        // A refused despawn changes nothing after the flush (ECS-13).
        if self.forbid_kinds {
            self.check_forbid(entity)?;
        }
        let outcome = self.despawn_cascade(entity);
        // After the whole cascade, so no hook's commands run in the middle of it (ECS-17).
        self.flush_hook_commands();
        outcome
    }

    fn despawn_cascade(&mut self, entity: Entity) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        // `Children` is a hooked type, so an entity that holds none has no kids (ECS-45).
        let kids = if self.may_hold_hooked(entity) {
            let kids = self
                .get::<Children>(entity)
                .map(|children| children.0.clone())
                .unwrap_or_default();
            // While the entity is alive and still holds its components, so a hook can read them.
            self.run_remove_hooks(entity);
            kids
        } else {
            Vec::new()
        };
        // After the hooks, before the entity is marked dead and before the cascade (ECS-19).
        if self.removals.is_some() {
            self.record_despawn(entity);
        }
        // Relation sources, kind by kind in `NAME` order, taken while the entity is alive.
        let dying = if self.relation_kinds {
            self.dying_sources(entity)
        } else {
            Vec::new()
        };
        self.alive[entity.index as usize] = false;
        self.live -= 1;
        // The one ordered cascade (ECS-13): the hierarchy first, as kind `ChildOf`, then each
        // relation kind's policy in `NAME` order, sources in index order, depth-first.
        for kid in kids {
            if self.is_alive(kid) {
                let _ = self.despawn_cascade(kid);
            }
        }
        if !dying.is_empty() {
            self.apply_policies(entity, dying);
        }
        self.remove_from_storage(entity);
        Ok(())
    }

    pub fn insert<T: Component>(&mut self, entity: Entity, component: T) -> Result<(), EcsError> {
        self.flush_reserved();
        // A relation kind joins the hook table at its first store (ECS-13); gone at compile
        // time for every other type.
        if !T::MUTABLE
            && let Some(register) = T::RELATION
        {
            register(self);
        }
        // Only an immutable type can be hooked (`World::hook`), so for every mutable component
        // this branch is gone at compile time and its insert pays nothing for hooks.
        if !T::MUTABLE
            && !T::HOOKED
            && let Some(hook) = self.hook_for(TypeId::of::<T>())
        {
            return self.insert_hooked(entity, component, hook);
        }
        // Likewise gone at compile time for a type without public hooks (ECS-17).
        if T::HOOKED {
            return self.insert_public(entity, component);
        }
        self.insert_inner(entity, component)
    }

    /// [`Self::insert`] for a hooked type: check, then on_remove of the old value, store, then
    /// on_insert of the new one. The hook's bookkeeping changes only once the store can no
    /// longer fail.
    #[inline(never)]
    fn insert_hooked<T: Component>(
        &mut self,
        entity: Entity,
        component: T,
        hook: ComponentHooks,
    ) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        if let Some(check) = hook.check
            && check(self, entity, &component)? == HookVerdict::Skip
        {
            return Ok(());
        }
        if let Some(on_remove) = hook.on_remove
            && self.get::<T>(entity).is_some()
        {
            on_remove(self, entity);
        }
        self.insert_inner(entity, component)?;
        if let Some(on_insert) = hook.on_insert {
            on_insert(self, entity);
        }
        Ok(())
    }

    pub fn remove<T: Component>(&mut self, entity: Entity) -> Result<(), EcsError> {
        // `Children` is the engine's: the hierarchy changes through `ChildOf` (ECS-16).
        if !T::MUTABLE && TypeId::of::<T>() == TypeId::of::<Children>() {
            return Err(EcsError::EngineMaintained("Children"));
        }
        // `Related<R>` is the engine's too: relations change through `Relation<R>` (ECS-13).
        if !T::MUTABLE
            && let Some(register) = T::RELATION
        {
            register(self);
            if self
                .hook_for(TypeId::of::<T>())
                .and_then(|hook| hook.relation)
                .is_some_and(|entry| entry.reverse)
            {
                return Err(EcsError::EngineMaintained(std::any::type_name::<T>()));
            }
        }
        if T::HOOKED {
            return self.remove_public::<T>(entity);
        }
        self.remove_inner::<T>(entity)
    }

    /// [`Self::remove`] without the `Children` guard, for the engine's own upkeep.
    pub(crate) fn remove_inner<T: Component>(&mut self, entity: Entity) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        let ty = TypeId::of::<T>();
        // As in `insert`: a mutable component is never hooked.
        if !T::MUTABLE
            && let Some(on_remove) = self.hook_for(ty).and_then(|hook| hook.on_remove)
            && self.get::<T>(entity).is_some()
        {
            on_remove(self, entity);
        }
        // After the hook and before storage, only when the entity holds `T` (ECS-19).
        if self.removals.is_some() && self.holds(entity, ty) {
            self.record_removal(entity, ty);
        }
        if self.is_sparse::<T>() {
            if let Some(set) = self.sparse.get_mut(&ty) {
                set.remove(entity.index);
            }
            return Ok(());
        }
        if !self.has_table::<T>(entity) {
            return Ok(());
        }
        let loc = self.loc(entity).expect("location");
        let old = loc.archetype as usize;
        let new_id = match self.archetypes[old].removed_to(ty) {
            Some(id) => id,
            None => self.first_move_without(old, ty),
        };
        let (from, to) = self.two_tables(old, new_id);
        let (swapped, row, value) = from.move_row_removing::<T>(loc.row as usize, to);
        self.moved_row(entity, loc, swapped, new_id, row);
        // Last: a panic in its `Drop` then leaves every table and location whole.
        drop(value);
        Ok(())
    }

    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        if !self.is_alive(entity) {
            return None;
        }
        if self.is_sparse::<T>() {
            return self.sparse.get(&TypeId::of::<T>())?.get(entity.index);
        }
        let loc = self.loc(entity)?;
        self.archetypes[loc.archetype as usize].get(loc.row as usize)
    }

    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<&mut T> {
        let () = AssertMutable::<T>::OK;
        self.write_in_place(entity)
    }

    /// [`Self::get_mut`] without the mutability check, for the engine's own upkeep of an
    /// immutable type it maintains (`Related<R>`, ECS-13): stamps the value changed.
    pub(crate) fn write_in_place<T: Component>(&mut self, entity: Entity) -> Option<&mut T> {
        if !self.is_alive(entity) || self.get::<T>(entity).is_none() {
            return None;
        }
        self.mark::<T>(entity);
        if self.is_sparse::<T>() {
            return self
                .sparse
                .get_mut(&TypeId::of::<T>())?
                .get_mut(entity.index);
        }
        let loc = self.loc(entity)?;
        self.archetypes[loc.archetype as usize].get_mut(loc.row as usize)
    }

    pub fn change_tick(&self) -> u64 {
        self.change_tick.load(Ordering::Relaxed)
    }

    /// Returns the change tick it was at and moves it on by one, as a query iteration does.
    ///
    /// A reader that polls for changes calls it before each pass and keeps the result as its next
    /// `since`, so every write is reported exactly once, by the pass after it:
    ///
    /// ```ignore
    /// let now = world.advance_change_tick();
    /// for entity in world.changed_since(id, last) { /* … */ }
    /// last = now;
    /// ```
    pub fn advance_change_tick(&self) -> u64 {
        self.change_tick.fetch_add(1, Ordering::Relaxed)
    }

    /// How a stamp compares with a reader's `since`, decided once per read (ECS-11).
    fn change_window(&self, since: u64) -> ChangeWindow {
        let now = self.change_tick();
        if since >= now {
            ChangeWindow::Nothing
        } else if now - since >= 1 << 31 {
            ChangeWindow::Everything
        } else {
            ChangeWindow::Since(since as u32)
        }
    }

    /// Whether `entity`'s `T` was inserted or written after change tick `since`.
    ///
    /// A `since` at least 2^31 change ticks behind [`Self::change_tick`] is older than the
    /// comparison window, so every holder counts as changed; a `since` at or after it matches
    /// nothing.
    pub fn changed<T: Component>(&self, entity: Entity, since: u64) -> bool {
        let window = self.change_window(since);
        self.component_stamp::<T>(entity)
            .is_some_and(|stamp| window.admits(stamp))
    }

    /// The id registered under exactly `name` in this world, the name given to
    /// [`Self::register_component`] (not `std::any::type_name`); for a reflected type, its
    /// path. Ids are per world (registration order), so a consumer resolves them per world by
    /// name. A bind-time lookup, not for per-tick use.
    pub fn component_id(&self, name: &str) -> Option<ComponentId> {
        self.registry
            .iter()
            .find(|reg| reg.name == name)
            .map(|reg| reg.id)
    }

    /// The id `T` is registered under in this world, whatever its name. For a consumer that
    /// binds a type it knows and keeps the world's existing registration when there is one.
    pub fn component_id_of<T: Component>(&self) -> Option<ComponentId> {
        let ty = TypeId::of::<T>();
        self.registry
            .iter()
            .find(|reg| reg.type_id == ty)
            .map(|reg| reg.id)
    }

    /// The live entities whose `component` was inserted or written after change tick `since`.
    ///
    /// Order is storage order, the module spec's deterministic iteration order: archetypes in
    /// creation order and rows in table order, or a sparse component's dense order. The same
    /// world history gives the same order; it is not stable across a snapshot restore, so a
    /// consumer that needs a canonical order sorts by its own key. An unknown id yields nothing.
    ///
    /// The walk visits only the entities holding the component and reads one stamp each. It
    /// allocates nothing and does not move the change tick; see [`Self::advance_change_tick`]
    /// for the reader loop. The tick rule is [`Self::changed`]'s. A stamp untouched for more
    /// than 2^31 change ticks can wrap and be reported again, since the clamp pass is not built.
    /// Removals are not changes: a removed value has no row.
    pub fn changed_since(
        &self,
        component: ComponentId,
        since: u64,
    ) -> impl Iterator<Item = Entity> + '_ {
        let window = self.change_window(since);
        let reg = self
            .registry
            .get(usize::from(component.0))
            .filter(|reg| reg.id == component);
        let ty = reg.map(|reg| reg.type_id);
        let sparse = ty.filter(|ty| self.sparse_types.contains(ty));
        let table = ty.filter(|_| sparse.is_none() && window != ChangeWindow::Nothing);
        let set = sparse
            .filter(|_| window != ChangeWindow::Nothing)
            .and_then(|ty| self.sparse.get(&ty));
        let tables = self
            .archetypes
            .iter()
            .filter_map(move |arch| {
                let ty = table?;
                if !arch.contains(ty) {
                    return None;
                }
                arch.changed_column(ty)
                    .map(|changed| (arch.entities.as_slice(), changed))
            })
            .flat_map(move |(entities, changed)| {
                StampScan::new(changed, window).map(move |row| entities[row])
            });
        let sparse = set.into_iter().flat_map(move |set| {
            let (dense, changed) = set.dense_and_changed();
            StampScan::new(changed, window).map(move |slot| {
                let index = dense[slot];
                Entity {
                    index,
                    generation: self.generations[index as usize],
                }
            })
        });
        tables.chain(sparse).inspect(move |entity| {
            debug_assert!(self.is_alive(*entity), "storage holds only live entities");
        })
    }

    pub fn defer(&mut self, op: impl FnOnce(&mut World) + Send + 'static) {
        self.deferred.push(Box::new(op));
    }

    pub fn send_event<T: Event>(&mut self, event: T) {
        self.events.send(event);
    }

    pub fn read_events<T: Event + Clone>(&self) -> Vec<T> {
        self.events.copied()
    }

    /// Last run's events of type `T`, in the order they were sent, without copying them out:
    /// a system that must not allocate reads them here (BEH-20).
    pub fn events<T: Event>(&self) -> impl Iterator<Item = &T> + '_ {
        self.events.iter()
    }

    /// A typed query over this world. See [`QueryState`].
    pub fn query<D: QueryData>(&mut self) -> QueryState<D, ()> {
        QueryState::new(self)
    }

    pub fn query_filtered<D: QueryData, F: QueryFilter>(&mut self) -> QueryState<D, F> {
        QueryState::new(self)
    }

    #[deprecated(note = "use `world.query::<Entity>()` with `With<T>`")]
    pub fn entities_with<T: Component>(&self) -> Vec<Entity> {
        self.entities_holding::<T>()
    }

    #[deprecated(note = "use `world.query::<Entity>()` with `(With<A>, With<B>)`")]
    pub fn entities_with_both<A: Component, B: Component>(&self) -> Vec<Entity> {
        self.entities_holding::<A>()
            .into_iter()
            .filter(|entity| self.get::<B>(*entity).is_some())
            .collect()
    }

    fn entities_holding<T: Component>(&self) -> Vec<Entity> {
        let mut out = Vec::new();
        if self.is_sparse::<T>() {
            if let Some(set) = self.sparse.get(&TypeId::of::<T>()) {
                for index in set.dense_indices() {
                    let entity = Entity {
                        index: *index,
                        generation: self.generations.get(*index as usize).copied().unwrap_or(0),
                    };
                    if self.is_alive(entity) {
                        out.push(entity);
                    }
                }
            }
            return out;
        }
        for arch in &self.archetypes {
            if !arch.contains(TypeId::of::<T>()) {
                continue;
            }
            out.extend(arch.entities.iter().copied());
        }
        out
    }

    pub fn insert_resource<R: Resource>(&mut self, resource: R) {
        self.resources.insert(TypeId::of::<R>(), Box::new(resource));
    }

    pub fn resource<R: Resource>(&self) -> Option<&R> {
        self.resources.get(&TypeId::of::<R>())?.downcast_ref()
    }

    pub fn resource_mut<R: Resource>(&mut self) -> Option<&mut R> {
        self.resources.get_mut(&TypeId::of::<R>())?.downcast_mut()
    }

    /// Takes a resource out of the world.
    pub fn remove_resource<R: Resource>(&mut self) -> Option<R> {
        let boxed = self.resources.remove(&TypeId::of::<R>())?;
        boxed.downcast().ok().map(|r| *r)
    }

    pub fn add_system(
        &mut self,
        name: &'static str,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.add_system_with(
            SystemDesc {
                name,
                reads: &[],
                writes: &[],
            },
            system,
        );
    }

    pub fn add_system_with(
        &mut self,
        desc: SystemDesc,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(
            desc,
            ScheduleLabel::Tick,
            (Vec::new(), Vec::new()),
            None,
            Body::Legacy(Box::new(system)),
            None,
        );
    }

    /// Adds a `Tick` system that runs before the one named `before`.
    pub fn add_system_before(
        &mut self,
        before: &'static str,
        desc: SystemDesc,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(
            desc,
            ScheduleLabel::Tick,
            (
                vec![Anchor::Before(OrderTarget::System(before))],
                Vec::new(),
            ),
            None,
            Body::Legacy(Box::new(system)),
            None,
        );
    }

    /// Adds a `Tick` system that runs after the one named `after`, even when that system was
    /// added later or has systems ordered before it.
    pub fn add_system_after(
        &mut self,
        after: &'static str,
        desc: SystemDesc,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(
            desc,
            ScheduleLabel::Tick,
            (vec![Anchor::After(OrderTarget::System(after))], Vec::new()),
            None,
            Body::Legacy(Box::new(system)),
            None,
        );
    }

    /// Adds a `Tick` system that runs after the one named `after` and before the one named
    /// `before`, whatever order the three were added in (NETC-13: netcode's server systems
    /// between `physics.sync_in`, `physics.step` and `physics.sync_out`).
    pub fn add_system_between(
        &mut self,
        after: &'static str,
        before: &'static str,
        desc: SystemDesc,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(
            desc,
            ScheduleLabel::Tick,
            (
                vec![
                    Anchor::Before(OrderTarget::System(before)),
                    Anchor::After(OrderTarget::System(after)),
                ],
                Vec::new(),
            ),
            None,
            Body::Legacy(Box::new(system)),
            None,
        );
    }

    pub fn add_scheduled_system(
        &mut self,
        label: ScheduleLabel,
        desc: SystemDesc,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(
            desc,
            label,
            (Vec::new(), Vec::new()),
            None,
            Body::Legacy(Box::new(system)),
            None,
        );
    }

    pub fn add_system_when(
        &mut self,
        desc: SystemDesc,
        when: impl Fn(&World) -> bool + Send + 'static,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(
            desc,
            ScheduleLabel::Tick,
            (Vec::new(), Vec::new()),
            Some(Box::new(when)),
            Body::Legacy(Box::new(system)),
            None,
        );
    }

    /// Adds a function system to `Tick`: a function whose parameters ([`Query`], [`Res`],
    /// [`ResMut`], [`Commands`], [`EventReader`], [`EventWriter`], [`Local`]) declare what it
    /// reads and writes, or an exclusive `FnMut(&mut World)` that conflicts with every other
    /// system. Refused when two parameters conflict, naming the system and the type.
    pub fn add_fn_system<M>(&mut self, system: impl IntoSystem<M>) -> Result<(), EcsError> {
        self.add_fn_system_to(ScheduleLabel::Tick, system)
    }

    pub fn add_fn_system_to<M>(
        &mut self,
        label: ScheduleLabel,
        system: impl IntoSystem<M>,
    ) -> Result<(), EcsError> {
        let mut system = system.into_system();
        system.check()?;
        system.body.init(self);
        self.push_system(
            SystemDesc {
                name: system.name,
                reads: &[],
                writes: &[],
            },
            label,
            (system.anchors, system.sets),
            None,
            Body::Boxed(system.body),
            system.access,
        );
        if let Some(entry) = self.systems.last_mut() {
            entry.priority = system.priority;
        }
        Ok(())
    }

    pub fn conflicts(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        for (index, left) in self.systems.iter().enumerate() {
            for right_index in (index + 1)..self.systems.len() {
                if self.pair_conflict(index, right_index) {
                    out.push((left.desc.name, self.systems[right_index].desc.name));
                }
            }
        }
        out
    }

    /// Run the `Tick` schedule once with the current [`ExecutorMode`].
    pub fn run_schedule(&mut self) {
        self.run_label(ScheduleLabel::Tick);
    }

    pub fn run_label(&mut self, label: ScheduleLabel) {
        if label == ScheduleLabel::Tick {
            self.advance_change_tick();
        }
        let mode = self.executor;
        self.execute(label, mode, None);
    }

    /// Runs `set`'s members in `label`, in the order a full run gives them, at the world's
    /// executor mode, with one sync point at the end. Does not advance the change tick for
    /// `Tick` (the caller's re-simulation owns the tick); events flip as after a full run.
    ///
    /// A member is a system put in `set` or in a set nested in it, at any depth (ECS-12b). The
    /// restricted plan is the full run's order with the other systems left out, packed into
    /// waves by the same rule, so a member never runs before a member it follows in a full run;
    /// a non-member between two members still passes its order on. The plan is cached beside
    /// the full run's, so a warm run allocates nothing. A set `label` has never named runs
    /// nothing and still syncs and flips events.
    pub fn run_set(&mut self, label: ScheduleLabel, set: SystemSet) {
        let mode = self.executor;
        // The world's own copy of the name, so a cached plan never holds a library's.
        let named = self
            .set_entries
            .iter()
            .find(|entry| entry.label == label && entry.set == set)
            .map(|entry| entry.set);
        match named {
            Some(set) => self.execute(label, mode, Some(set)),
            None => {
                let empty = Plan {
                    label,
                    mode,
                    set: None,
                    version: self.schedule_version,
                    order: Vec::new(),
                    waves: Vec::new(),
                    names: Vec::new(),
                    ready: executor::ReadyPlan::default(),
                };
                self.execute_plan(&empty, mode);
            }
        }
    }

    pub fn run_fixed_ticks(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.run_schedule();
        }
    }

    pub fn map_parallel<T, F>(&mut self, jobs: &euc_kernel::JobSystem, deterministic: bool, f: F)
    where
        T: Component + Clone + Send + 'static,
        F: Fn(T) -> T + Send + Sync + 'static,
    {
        let () = AssertMutable::<T>::OK;
        let values: Vec<(Entity, T)> = self
            .entities_holding::<T>()
            .into_iter()
            .filter_map(|entity| self.get::<T>(entity).cloned().map(|value| (entity, value)))
            .collect();
        let mapped = jobs.for_each_chunk(values, 8, deterministic, move |chunk| {
            chunk
                .into_iter()
                .map(|(entity, value)| (entity, f(value)))
                .collect()
        });
        for (entity, value) in mapped {
            let _ = self.insert(entity, value);
        }
    }

    /// Removes `entity`'s `component` by name, as [`Self::set_value`] writes it, and returns
    /// the value it held: `Ok(None)` when the entity had none, which changes nothing. An error
    /// when the name is unknown or ambiguous, as for [`Self::reflected_info`], or when the
    /// entity is dead. The removal goes through [`Self::remove`], so hooks and removal records
    /// see it as a typed removal (ECS-28).
    pub fn remove_value(
        &mut self,
        entity: Entity,
        component: &str,
    ) -> Result<Option<euc_reflect::Value>, EcsError> {
        let reg = self.reflected_reg(component)?;
        let (get, remove) = (reg.get, reg.remove);
        self.ensure_alive(entity)?;
        let Some(value) = get(self, entity) else {
            return Ok(None);
        };
        remove(self, entity)?;
        Ok(Some(value))
    }

    /// A snapshot is the world as of the last flush: reservations not yet flushed, deferred
    /// operations and queued events are not in it, so take it at a sync point. It keeps entity
    /// ids exactly (an `Entity` inside a component is stored as its id and never remapped) and
    /// the free list's order, so a restored world hands out the ids the live one would (ECS-21).
    pub fn snapshot_entities(&self) -> Result<String, EcsError> {
        ron::to_string(&EntitySnap {
            generations: self.generations.clone(),
            alive: self.alive.clone(),
            free: self.free_for_snapshot(),
        })
        .map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    pub fn restore_entities(&mut self, text: &str) -> Result<(), EcsError> {
        let snap: EntitySnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        self.restore_entity_state(snap.generations, snap.alive, snap.free)
    }

    pub fn snapshot_column<T: Component + Serialize>(
        &self,
        type_name: &str,
    ) -> Result<String, EcsError> {
        ron::to_string(&ColumnSnap {
            type_name: type_name.to_string(),
            rows: self.rows_ron::<T>(),
        })
        .map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    pub fn restore_column<T: Component + DeserializeOwned>(
        &mut self,
        text: &str,
    ) -> Result<(), EcsError> {
        let snap: ColumnSnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        decode_rows::<T>(&snap.rows, self.generations.len())?(self)
    }

    pub fn register_reflected<T>(&mut self, name: &'static str)
    where
        T: Component + Serialize + DeserializeOwned + Clone,
    {
        if name == guid::GUID_COLUMN || name == hierarchy::CHILD_OF_COLUMN {
            debug_assert!(false, "the component name `{name}` is reserved");
            return;
        }
        self.assert_not_a_relation_kind(name);
        let name = (self.interners.name)(name);
        self.register_component::<T>(name, self.is_sparse::<T>());
        if self.codecs.iter().any(|codec| codec.name == name) {
            return;
        }
        self.codecs.push(Codec {
            name,
            pull: Box::new(|world| world.rows_ron::<T>()),
            decode: Box::new(decode_rows::<T>),
            cosmetic: false,
        });
    }

    /// Registers a component that derives `Reflect` under its type path, `TypeInfo::path`, so
    /// [`Self::get_value`], [`Self::set_value`], the agent surface and snapshots read and write
    /// it by path, or by its short name while no other reflected type has it (ECS-07, ECS-22).
    /// Its snapshot rows hold the reflection binary codec as hex, in a column keyed by the path.
    ///
    /// Replication's `bind` registers a type under `Replicated::NAME`, the same path, so the two
    /// run in either order and give one id and one name: after a `bind` this adds only the
    /// snapshot codec and the reflected entry.
    pub fn register_reflect<T: Component + euc_reflect::FromReflect>(&mut self) {
        let info = T::type_info();
        let name = (self.interners.name)(info.path);
        // `EntityGuid` is built in: every world reads it by name and snapshots it as a fixed
        // column, so registering it changes nothing. Its short name is reserved for it, and
        // `ChildOf`'s for the hierarchy.
        if info.short_name() == guid::GUID_COLUMN {
            debug_assert!(
                TypeId::of::<T>() == TypeId::of::<EntityGuid>(),
                "the component name `EntityGuid` is reserved"
            );
            return;
        }
        if info.short_name() == hierarchy::CHILD_OF_COLUMN {
            debug_assert!(false, "the component name `ChildOf` is reserved");
            return;
        }
        self.assert_not_a_relation_kind(name);
        self.register_component::<T>(name, self.is_sparse::<T>());
        if self.reflected.iter().any(|reg| reg.name == name) {
            return;
        }
        self.reflected.push(ReflectReg {
            name,
            info: euc_reflect::TypeRef::to((self.interners.type_info)(T::type_info())),
            get: |world, entity| world.get::<T>(entity).map(euc_reflect::Reflect::to_value),
            set: |world, entity, value| {
                let component = T::from_value(value).map_err(|err| EcsError::Reflect {
                    component: T::type_info().path.to_string(),
                    message: err.to_string(),
                })?;
                world.insert(entity, component)
            },
            remove: |world, entity| world.remove::<T>(entity),
            stamp: |world, entity| world.component_stamp::<T>(entity),
        });
        if self.codecs.iter().any(|codec| codec.name == name) {
            return;
        }
        self.codecs.push(Codec {
            name,
            pull: Box::new(|world| world.rows_reflect::<T>()),
            decode: Box::new(decode_rows_reflect::<T>),
            cosmetic: false,
        });
    }

    /// A relation kind's name is its snapshot column's (ECS-43), so no component's column may
    /// have it, whichever is registered first ([`Self::register_relation`] checks the other way).
    fn assert_not_a_relation_kind(&self, name: &str) {
        assert!(
            self.relation_part(name).is_none(),
            "component name `{name}` is taken by a relation kind in this world"
        );
    }

    /// [`Self::register_reflected`] for a component that is presentation state (ECS-24), such
    /// as a camera's lag or its frame's view: it stays in [`Self::snapshot_ron`], so hot reload
    /// and agent sessions restore it and agents read it, and it is left out of
    /// [`Self::state_view_ron`] and [`Self::state_hash`], so a hash cannot see frame times.
    pub fn register_reflected_cosmetic<T>(&mut self, name: &'static str)
    where
        T: Component + Serialize + DeserializeOwned + Clone,
    {
        self.register_reflected::<T>(name);
        self.mark_cosmetic(name);
    }

    /// [`Self::register_reflect`] for a component that is presentation state, as
    /// [`Self::register_reflected_cosmetic`].
    pub fn register_reflect_cosmetic<T: Component + euc_reflect::FromReflect>(&mut self) {
        self.register_reflect::<T>();
        self.mark_cosmetic(T::type_info().path);
    }

    fn mark_cosmetic(&mut self, name: &str) {
        if let Some(codec) = self.codecs.iter_mut().find(|codec| codec.name == name) {
            codec.cosmetic = true;
        }
    }

    /// Whether the snapshot column `name` is a cosmetic component's (ECS-24).
    pub fn is_cosmetic(&self, name: &str) -> bool {
        self.codecs
            .iter()
            .any(|codec| codec.cosmetic && codec.name == name)
    }

    /// The snapshot names of the cosmetic components, in registration order.
    pub fn cosmetic_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.codecs
            .iter()
            .filter(|codec| codec.cosmetic)
            .map(|codec| codec.name)
    }

    /// Starts at 0 and rises by one each time [`Self::register_reflect`] or
    /// [`Self::register_reflect_resource`] adds an entry. Registrations are append-only, so a
    /// reader that caches resolved names (UI bindings) resolves again when this moves: a short
    /// name unique before may be ambiguous after (ECS-22).
    pub fn reflected_epoch(&self) -> u64 {
        (self.reflected.len() + self.reflected_resources.len()) as u64
    }

    /// The paths of the components registered with [`Self::register_reflect`], in order.
    pub fn reflected_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.reflected.iter().map(|reg| reg.name)
    }

    /// The type info of the reflected component `name` names: its path, or its short name while
    /// no other reflected component has it. `UnknownComponent` or `AmbiguousName` otherwise.
    /// It is the world's own copy ([`euc_reflect::detached`]), nested types and all, so it stays
    /// readable after the code that registered it (a plugin library) is unloaded (SCRIPT-17).
    pub fn reflected_info(&self, name: &str) -> Result<&'static euc_reflect::TypeInfo, EcsError> {
        self.reflected_reg(name).map(|reg| reg.info.get())
    }

    /// The path of the reflected component `name` names, by the rule of
    /// [`Self::reflected_info`]. A caller on a hot path resolves once and looks up by the path.
    pub fn reflected_path(&self, name: &str) -> Result<&'static str, EcsError> {
        self.reflected_reg(name).map(|reg| reg.name)
    }

    /// The reflected component `name` names ([`euc_reflect::resolve_name`]), or the built-in
    /// `EntityGuid`, which every world reads and writes by name without registering it.
    fn reflected_reg(&self, name: &str) -> Result<&ReflectReg, EcsError> {
        if name == guid::GUID_COLUMN {
            return Ok(&guid::GUID_REFLECT);
        }
        let path = euc_reflect::resolve_name(name, self.reflected.iter().map(|reg| reg.name))
            .map_err(|err| name_error(err, EcsError::UnknownComponent))?;
        Ok(self
            .reflected
            .iter()
            .find(|reg| reg.name == path)
            .expect("resolve_name returns a registered path"))
    }

    fn resource_reg(&self, name: &str) -> Result<&ResourceReg, EcsError> {
        let path =
            euc_reflect::resolve_name(name, self.reflected_resources.iter().map(|reg| reg.name))
                .map_err(|err| name_error(err, EcsError::UnknownResource))?;
        Ok(self
            .reflected_resources
            .iter()
            .find(|reg| reg.name == path)
            .expect("resolve_name returns a registered path"))
    }

    /// Rewrites the reflected rows of a [`Self::snapshot_ron`] snapshot: `f` gets each column
    /// named in `columns` (snapshotted by [`Self::register_reflect`]) whose every row decodes as
    /// a reflected value, with its values in entity order, and may change them in place. Other
    /// columns pass through untouched. A hot reload
    /// migrates component state this way before restoring it.
    pub fn map_reflected_snapshot(
        text: &str,
        columns: &[&str],
        mut f: impl FnMut(&str, &mut [euc_reflect::Value]) -> Result<(), EcsError>,
    ) -> Result<String, EcsError> {
        let mut snap: WorldSnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        for column in &mut snap.columns {
            if !columns.contains(&column.type_name.as_str()) {
                continue;
            }
            let decoded: Option<Vec<euc_reflect::Value>> = column
                .rows
                .iter()
                .flatten()
                .map(|hex| {
                    let bytes = decode_hex(hex)?;
                    euc_reflect::from_binary(&bytes).ok()
                })
                .collect();
            let Some(mut values) = decoded else {
                continue;
            };
            f(&column.type_name, &mut values)?;
            let mut values = values.into_iter();
            for row in column.rows.iter_mut().flatten() {
                if let Some(value) = values.next() {
                    *row = euc_reflect::to_binary(&value)
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect();
                }
            }
        }
        ron::to_string(&snap).map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    /// Whether `entity`'s reflected `component` was written after tick `since`, as
    /// [`Self::changed`] answers for a type: by name, for readers that only know the name (UI
    /// bindings). `Ok(false)` when the entity has none; an error when the name is unknown or
    /// ambiguous, as for [`Self::reflected_info`].
    pub fn value_changed(
        &self,
        entity: Entity,
        component: &str,
        since: u64,
    ) -> Result<bool, EcsError> {
        let window = self.change_window(since);
        let reg = self.reflected_reg(component)?;
        Ok((reg.stamp)(self, entity).is_some_and(|stamp| window.admits(stamp)))
    }

    /// Registers a resource that derives `Reflect` under its type path, so
    /// [`Self::resource_value`] reads it by path, or by short name while no other reflected
    /// resource has it (ECS-22). Resources carry no change ticks, so a reader compares values.
    pub fn register_reflect_resource<R: Resource + euc_reflect::Reflect>(&mut self) {
        let name = R::type_info().path;
        if self.reflected_resources.iter().any(|reg| reg.name == name) {
            return;
        }
        let name = (self.interners.name)(name);
        self.reflected_resources.push(ResourceReg {
            name,
            info: euc_reflect::TypeRef::to((self.interners.type_info)(R::type_info())),
            get: |world| world.resource::<R>().map(euc_reflect::Reflect::to_value),
        });
    }

    /// The reflected resource `name` names, as a value: its path, or its short name while no
    /// other reflected resource has it. `Ok(None)` when it is not in the world;
    /// `UnknownResource` or `AmbiguousName` when the name is wrong.
    pub fn resource_value(&self, name: &str) -> Result<Option<euc_reflect::Value>, EcsError> {
        let reg = self.resource_reg(name)?;
        Ok((reg.get)(self))
    }

    /// The type info of the reflected resource `name` names, by the rule of
    /// [`Self::resource_value`]: the world's own copy, as [`Self::reflected_info`] gives.
    pub fn reflected_resource_info(
        &self,
        name: &str,
    ) -> Result<&'static euc_reflect::TypeInfo, EcsError> {
        self.resource_reg(name).map(|reg| reg.info.get())
    }

    /// The path of the reflected resource `name` names, by the rule of [`Self::resource_value`].
    pub fn reflected_resource_path(&self, name: &str) -> Result<&'static str, EcsError> {
        self.resource_reg(name).map(|reg| reg.name)
    }

    /// `entity`'s `component` as a reflected value. `Ok(None)` when the entity has none; an
    /// error when the name is unknown or ambiguous, as for [`Self::reflected_info`].
    pub fn get_value(
        &self,
        entity: Entity,
        component: &str,
    ) -> Result<Option<euc_reflect::Value>, EcsError> {
        Ok(self.value_reader(component)?.read(entity))
    }

    /// The reflected component `name` names, found once to be read from many entities. The errors
    /// are those of [`Self::get_value`].
    pub fn value_reader(&self, name: &str) -> Result<ValueReader<'_>, EcsError> {
        Ok(ValueReader {
            world: self,
            reg: self.reflected_reg(name)?,
        })
    }

    /// Sets `entity`'s `component` from a reflected value, inserting it if the entity has none.
    pub fn set_value(
        &mut self,
        entity: Entity,
        component: &str,
        value: &euc_reflect::Value,
    ) -> Result<(), EcsError> {
        let set = self.reflected_reg(component)?.set;
        self.ensure_alive(entity)?;
        set(self, entity, value)
    }

    /// A snapshot is the world as of the last flush: reservations not yet flushed, deferred
    /// operations and queued events are not in it, so take it at a sync point. It keeps entity
    /// ids exactly (an `Entity` inside a component is stored as its id and never remapped) and
    /// the free list's order, so a restored world hands out the ids the live one would (ECS-21).
    pub fn snapshot_ron(&self) -> Result<String, EcsError> {
        self.snapshot_ron_of(true)
    }

    /// The world's simulation state as text (ECS-24): [`Self::snapshot_ron`] without the
    /// columns of cosmetic components. It is the one state view every state hash reads:
    /// [`Self::state_hash`], agent sessions and `euc_verify`'s determinism checker. A world with
    /// no cosmetic component gives its snapshot's text.
    pub fn state_view_ron(&self) -> Result<String, EcsError> {
        self.snapshot_ron_of(false)
    }

    /// FNV-1a 64 over [`Self::state_view_ron`]: equal hashes mean equal simulation state, and
    /// two worlds that differ only in cosmetic components hash the same (ECS-24).
    pub fn state_hash(&self) -> Result<u64, EcsError> {
        let text = self.state_view_ron()?;
        Ok(text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        }))
    }

    fn snapshot_ron_of(&self, cosmetic: bool) -> Result<String, EcsError> {
        // The built-in guid column comes first, and only while a live entity holds a guid, so
        // the bytes depend on the world's state and not on when its first guid arrived. The
        // `ChildOf` column follows by the same rule (ECS-16), then one per relation kind in
        // `NAME` order (ECS-43).
        let columns = self
            .guid_column()
            .into_iter()
            .chain(self.child_of_column())
            .chain(self.relation_columns())
            .chain(
                self.codecs
                    .iter()
                    .filter(|codec| cosmetic || !codec.cosmetic)
                    .map(|codec| ColumnSnap {
                        type_name: codec.name.to_string(),
                        rows: (codec.pull)(self),
                    }),
            )
            .collect();
        ron::to_string(&WorldSnap {
            generations: self.generations.clone(),
            alive: self.alive.clone(),
            free: self.free_for_snapshot(),
            columns,
        })
        .map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    pub fn restore_ron(&mut self, text: &str) -> Result<(), EcsError> {
        let snap: WorldSnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        // The guid column is checked before anything changes, so a bad one leaves the world as
        // it was.
        let guids = self.check_guid_column(&snap)?;
        let links = Self::check_child_of_column(&snap)?;
        let mut staged = self.stage_relations(&snap)?;
        // Every column has a codec, checked before anything changes too (ECS-22), and every
        // row decodes before anything changes (ECS-31).
        for column in &snap.columns {
            self.check_column_known(&column.type_name)?;
        }
        let entities = snap.generations.len();
        for column in &snap.columns {
            if let Some(index) = self.codec_index(&column.type_name) {
                staged.push((self.codecs[index].decode)(&column.rows, entities)?);
            }
        }
        self.restore_entity_state(snap.generations, snap.alive, snap.free)?;
        self.restore_guids(guids)?;
        self.restore_child_of(links)?;
        // A restore runs no public hooks (ECS-17).
        self.with_hooks_muted(|world| staged.into_iter().try_for_each(|apply| apply(world)))
    }

    /// Like [`Self::restore_ron`], but a column whose name no registered component or relation
    /// kind has is skipped and named in the result rather than failing the restore. Returns how many
    /// columns were restored and the names skipped. A hot reload restores this way after a
    /// game drops a component type.
    pub fn restore_ron_known(&mut self, text: &str) -> Result<(usize, Vec<String>), EcsError> {
        let snap: WorldSnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        let guids = self.check_guid_column(&snap)?;
        let links = Self::check_child_of_column(&snap)?;
        let mut staged = self.stage_relations(&snap)?;
        let has_links = snap
            .columns
            .iter()
            .any(|column| column.type_name == hierarchy::CHILD_OF_COLUMN);
        let entities = snap.generations.len();
        let mut skipped = Vec::new();
        for column in snap.columns {
            if column.type_name == guid::GUID_COLUMN
                || column.type_name == hierarchy::CHILD_OF_COLUMN
                || self.relation_part(&column.type_name).is_some()
            {
                continue;
            }
            match self.codec_index(&column.type_name) {
                Some(index) => staged.push((self.codecs[index].decode)(&column.rows, entities)?),
                None => skipped.push(column.type_name),
            }
        }
        self.restore_entity_state(snap.generations, snap.alive, snap.free)?;
        let mut restored = 0;
        if !guids.is_empty() {
            self.restore_guids(guids)?;
            restored += 1;
        }
        if has_links {
            self.restore_child_of(links)?;
            restored += 1;
        }
        restored += staged.len();
        // A restore runs no public hooks (ECS-17).
        self.with_hooks_muted(|world| staged.into_iter().try_for_each(|apply| apply(world)))?;
        Ok((restored, skipped))
    }

    /// The names snapshots key component columns by, in registration order. A name a plugin
    /// library registered lives in that library, so it is borrowed from the world, which drops
    /// the plugin's columns before the library unloads (SCRIPT-13).
    pub fn snapshot_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.codecs.iter().map(|codec| codec.name)
    }

    /// Uncompressed `MSNP` snapshot. zstd is not a dependency; its licence is not chosen.
    pub fn snapshot_binary(&self) -> Result<Vec<u8>, EcsError> {
        let ron = self.snapshot_ron()?;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MSNP");
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&self.schema_hash().to_le_bytes());
        bytes.extend_from_slice(&self.change_tick().to_le_bytes());
        bytes.extend_from_slice(&(self.alive_count() as u32).to_le_bytes());
        let payload = ron.as_bytes();
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(payload);
        Ok(bytes)
    }

    pub fn restore_binary(&mut self, bytes: &[u8]) -> Result<(), EcsError> {
        if bytes.len() < 4 + 2 + 8 + 8 + 4 + 4 || &bytes[0..4] != b"MSNP" {
            return Err(EcsError::Snapshot("bad MSNP header".into()));
        }
        let version = u16::from_le_bytes(bytes[4..6].try_into().unwrap());
        if version != 1 {
            return Err(EcsError::Snapshot(format!("version {version}")));
        }
        let len = u32::from_le_bytes(bytes[26..30].try_into().unwrap()) as usize;
        let payload = bytes
            .get(30..30usize.saturating_add(len))
            .ok_or_else(|| EcsError::Snapshot("truncated".into()))?;
        let text =
            std::str::from_utf8(payload).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        self.restore_ron(text)
    }

    pub fn system_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.systems.iter().map(|system| system.desc.name)
    }

    /// The description of the system `name` names: its name and the components it says it
    /// reads and writes, as the world's own copies (SCRIPT-17), so they stay readable after
    /// the code that registered the system (a plugin library) is unloaded. `None` when no
    /// system has the name; the first one when several do.
    pub fn system_desc(&self, name: &str) -> Option<SystemDesc> {
        self.systems
            .iter()
            .find(|system| system.desc.name == name)
            .map(|system| system.desc)
    }

    pub fn system_timings(&self) -> Vec<(&'static str, u128)> {
        self.systems
            .iter()
            .map(|system| (system.desc.name, system.nanos))
            .collect()
    }

    /// The `Tick` schedule as JSON: each system with what it reads and writes and its sets,
    /// the waves, every conflicting pair, and the schedule report's ambiguities, anchors that
    /// name nothing and order cycles (ECS-12a).
    pub fn system_graph_json(&self) -> String {
        let graph = self.schedule_graph(ScheduleLabel::Tick);
        let order = graph.order();
        let waves = self.pack(&graph, &order, self.executor);
        let mut systems = String::from("[");
        for (at, index) in graph.systems.iter().enumerate() {
            let system = &self.systems[*index];
            if at > 0 {
                systems.push(',');
            }
            let sets: Vec<&str> = self.sets_of(*index).iter().map(|set| set.name()).collect();
            systems.push_str(&format!(
                "{{\"name\":\"{}\",\"reads\":{},\"writes\":{},\"sets\":{}}}",
                system.desc.name,
                json_list(system.desc.reads),
                json_list(system.desc.writes),
                json_list(&sets)
            ));
        }
        systems.push(']');
        let mut wave_json = String::from("[");
        for (index, wave) in waves.iter().enumerate() {
            if index > 0 {
                wave_json.push(',');
            }
            let names: Vec<&str> = wave
                .iter()
                .map(|system| self.systems[*system].desc.name)
                .collect();
            wave_json.push_str(&json_list(&names));
        }
        wave_json.push(']');
        let mut conflicts = String::from("[");
        for (index, (left, right)) in self.conflicts().iter().enumerate() {
            if index > 0 {
                conflicts.push(',');
            }
            conflicts.push_str(&format!("[\"{left}\",\"{right}\"]"));
        }
        conflicts.push(']');
        let report = self.schedule_report(ScheduleLabel::Tick);
        let ambiguities: Vec<String> = report
            .ambiguities
            .iter()
            .map(|pair| {
                format!(
                    "{{\"first\":\"{}\",\"second\":\"{}\",\"on\":{}}}",
                    pair.first,
                    pair.second,
                    json_list(&pair.on)
                )
            })
            .collect();
        let unresolved: Vec<String> = report
            .unresolved
            .iter()
            .map(|(from, target)| match target {
                OrderTarget::System(name) => {
                    format!("{{\"from\":\"{from}\",\"system\":\"{name}\"}}")
                }
                OrderTarget::Set(set) => {
                    format!("{{\"from\":\"{from}\",\"set\":\"{}\"}}", set.name())
                }
            })
            .collect();
        let cycles: Vec<String> = report.cycles.iter().map(|cycle| json_list(cycle)).collect();
        format!(
            "{{\"systems\":{systems},\"waves\":{wave_json},\"conflicts\":{conflicts},\"ambiguities\":[{}],\"unresolved\":[{}],\"cycles\":[{}]}}",
            ambiguities.join(","),
            unresolved.join(","),
            cycles.join(",")
        )
    }

    /// Conflicting pairs as edges, with each `Tick` set drawn as a cluster of its members.
    pub fn system_graph_dot(&self) -> String {
        let mut out = String::from("digraph systems {\n");
        let mut clusters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (index, system) in self.systems.iter().enumerate() {
            if system.label != ScheduleLabel::Tick {
                continue;
            }
            for set in self.sets_of(index) {
                clusters
                    .entry(set.name())
                    .or_default()
                    .push(system.desc.name);
            }
        }
        for (set, members) in &clusters {
            out.push_str(&format!(
                "  subgraph \"cluster_{set}\" {{\n    label=\"{set}\";\n"
            ));
            for member in members {
                out.push_str(&format!("    \"{member}\";\n"));
            }
            out.push_str("  }\n");
        }
        for (left, right) in self.conflicts() {
            out.push_str(&format!("  \"{left}\" -> \"{right}\";\n"));
        }
        out.push_str("}\n");
        out
    }

    pub fn agent_surface(&self) -> String {
        format!(
            "{{\"alive\":{},\"archetypes\":{},\"edges\":{},\"graph\":{}}}",
            self.alive_count(),
            self.archetypes.len(),
            self.edges.len(),
            self.system_graph_json()
        )
    }

    fn push_system(
        &mut self,
        desc: SystemDesc,
        label: ScheduleLabel,
        (anchors, sets): (Vec<Anchor>, Vec<SystemSet>),
        run_if: Option<RunIf>,
        body: Body,
        access: Option<query::Access>,
    ) {
        // The anchors, sets and the access's type names are the world's own copies too: a
        // library plugin's system names them from the library (SCRIPT-17).
        let interners = self.interners;
        let anchors: Vec<Anchor> = anchors
            .into_iter()
            .map(|anchor| self.intern_anchor(anchor))
            .collect();
        let sets: Vec<SystemSet> = sets.into_iter().map(|set| self.intern_set(set)).collect();
        // A set first named here gets its heap key before the system joins.
        for set in &sets {
            self.note_set(label, *set);
        }
        for anchor in &anchors {
            if let Anchor::Before(OrderTarget::Set(set)) | Anchor::After(OrderTarget::Set(set)) =
                anchor
            {
                self.note_set(label, *set);
            }
        }
        self.schedule_version += 1;
        self.systems.push(SystemEntry {
            desc: interners.desc(desc),
            label,
            anchors,
            sets,
            run_if,
            boxed: matches!(body, Body::Boxed(_)),
            priority: euc_kernel::TaskPriority::Normal,
            body,
            access: access.map(|access| access.interned(interners.name)),
            nanos: 0,
        });
    }

    /// The plan for `label` in `mode` (restricted to `set`, if any) while it still stands.
    fn cached_plan(
        &self,
        label: ScheduleLabel,
        mode: ExecutorMode,
        set: Option<SystemSet>,
    ) -> Option<&Plan> {
        self.plans.iter().find(|plan| {
            plan.label == label
                && plan.mode == mode
                && plan.set == set
                && plan.version == self.schedule_version
        })
    }

    /// Takes `label`'s plan in `mode` out of the cache, or plans it if none stands. A run inside
    /// a system's run (an exclusive system running a schedule) whose plan the outer run holds
    /// plans its own copy.
    fn take_plan(
        &mut self,
        label: ScheduleLabel,
        mode: ExecutorMode,
        set: Option<SystemSet>,
    ) -> Plan {
        let version = self.schedule_version;
        self.plans.retain(|plan| plan.version == version);
        if let Some(at) = self
            .plans
            .iter()
            .position(|plan| plan.label == label && plan.mode == mode && plan.set == set)
        {
            return self.plans.swap_remove(at);
        }
        self.plan(label, mode, set)
    }

    /// `label`'s order and waves in `mode`, planned from the systems as they stand; with `set`,
    /// only its members' (ECS-12b).
    fn plan(&self, label: ScheduleLabel, mode: ExecutorMode, set: Option<SystemSet>) -> Plan {
        let graph = self.schedule_graph(label);
        // A Deterministic world refuses a schedule its graph leaves unsaid (ECS-12e), once a
        // plan: the plan is cached until the schedule changes, so a run checks nothing.
        if mode == ExecutorMode::Deterministic
            && let Err(error) = self.check_graph(label, &graph)
        {
            panic!("{error}");
        }
        let mut order = graph.order();
        let members = set.map(|set| self.set_members(label, set));
        if let Some(members) = &members {
            order.retain(|index| members[*index]);
        }
        let waves = self.pack_members(&graph, &order, mode, members.as_deref());
        let names = waves
            .iter()
            .map(|wave| {
                wave.iter()
                    .map(|index| self.systems[*index].desc.name)
                    .collect()
            })
            .collect();
        let ready = if mode == ExecutorMode::Parallel {
            executor::ReadyPlan::build(&PlanEdges::new(self, &graph, members.as_deref()), &order)
        } else {
            executor::ReadyPlan::default()
        };
        Plan {
            label,
            mode,
            set,
            version: self.schedule_version,
            order,
            waves,
            names,
            ready,
        }
    }

    /// Puts a plan taken by [`Self::take_plan`] back, unless a system was added since or a run
    /// inside this one put the same schedule's plan back first.
    fn keep_plan(&mut self, plan: Plan) {
        if plan.version == self.schedule_version
            && self.cached_plan(plan.label, plan.mode, plan.set).is_none()
        {
            self.plans.push(plan);
        }
    }

    /// How many plans the cache holds for `label` in `mode`, current or not.
    #[cfg(test)]
    fn plans_held(&self, label: ScheduleLabel, mode: ExecutorMode) -> usize {
        self.plans
            .iter()
            .filter(|plan| plan.label == label && plan.mode == mode && plan.set.is_none())
            .count()
    }

    /// The order and waves the next run of `label` in `mode` uses, then a fresh plan's, for the
    /// plan-cache test.
    #[cfg(test)]
    fn plan_against_fresh(
        &mut self,
        label: ScheduleLabel,
        mode: ExecutorMode,
    ) -> [(Vec<usize>, Vec<Vec<usize>>); 2] {
        let cached = self.take_plan(label, mode, None);
        let fresh = self.plan(label, mode, None);
        let out = [
            (cached.order.clone(), cached.waves.clone()),
            (fresh.order, fresh.waves),
        ];
        self.keep_plan(cached);
        out
    }

    fn execute(&mut self, label: ScheduleLabel, mode: ExecutorMode, set: Option<SystemSet>) {
        let plan = self.take_plan(label, mode, set);
        let outcome = catch_unwind(AssertUnwindSafe(|| self.execute_plan(&plan, mode)));
        self.keep_plan(plan);
        self.last_run = Some((label, mode, set));
        if let Err(payload) = outcome {
            std::panic::resume_unwind(payload);
        }
    }

    fn execute_plan(&mut self, plan: &Plan, mode: ExecutorMode) {
        let Plan {
            order,
            waves,
            ready: ready_plan,
            ..
        } = plan;
        let head = SyncItem::Ops(std::mem::take(&mut self.deferred));
        let mut lists = std::mem::take(&mut self.run_lists);
        let ran = &mut lists.ran;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            if mode == ExecutorMode::Parallel {
                // The ready queue (ECS-12d): whole-world systems alone, function systems in
                // segments, each starting once what it follows has finished.
                for step in &ready_plan.steps {
                    match *step {
                        executor::Step::Alone(index) => self.run_alone(index, ran),
                        executor::Step::Segment(at) => {
                            self.run_segment(
                                &ready_plan.segments[at],
                                ran,
                                &mut lists.slots,
                                &mut lists.waiting,
                                &mut lists.queue,
                            );
                        }
                    }
                }
                return;
            }
            for wave in waves {
                for &index in wave {
                    self.run_alone(index, ran);
                }
            }
        }));
        // The sync point applies in schedule order, however the waves packed and whatever ran
        // at once, so both executor modes leave the same world.
        // Each system runs at most once a run, so the keys are distinct and an unstable sort
        // (which never allocates) gives the same order.
        let position = |index: usize| order.iter().position(|o| *o == index);
        lists
            .ran
            .sort_unstable_by_key(|(index, _)| position(*index));
        let mut sync = std::mem::take(&mut lists.sync);
        sync.push(head);
        sync.extend(lists.ran.drain(..).map(|(_, item)| item));
        if let Err(payload) = outcome {
            // A system panicked (ECS-26): every body is back in its slot, and the panicking
            // run's own buffer is dropped. What the systems that finished buffered stays
            // pending, in schedule order, and applies at the start of the next sync point;
            // entities reserved during the run come alive then too.
            self.keep_pending(sync);
            std::panic::resume_unwind(payload);
        }
        self.apply_sync(&mut sync);
        lists.sync = sync;
        self.run_lists = lists;
        self.flip_events();
    }

    /// Puts `sync`'s items back on the deferred list, in order, ahead of anything deferred
    /// since, for the next sync point: an exclusive system's changes as they are, and a
    /// function system's buffered commands moved out of its state into changes that own them
    /// (ECS-26). Moving them out keeps the next run's commands behind them, and a panic in
    /// that run cannot drop them (PR #706 re-review, R1).
    fn keep_pending(&mut self, sync: impl IntoIterator<Item = SyncItem>) {
        let mut pending: Vec<WorldOp> = Vec::new();
        for item in sync {
            match item {
                SyncItem::Ops(ops) => pending.extend(ops),
                SyncItem::Apply(index) => {
                    if let Body::Boxed(system) = &mut self.systems[index].body {
                        system.take_buffered(&mut pending);
                    }
                }
            }
        }
        pending.append(&mut self.deferred);
        self.deferred = pending;
    }

    /// Applies what function system `index` buffered, putting its body back even if a command
    /// panics.
    fn apply_buffered(&mut self, index: usize) {
        let mut body = std::mem::replace(
            &mut self.systems[index].body,
            Body::Legacy(Box::new(|_| {})),
        );
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            if let Body::Boxed(system) = &mut body {
                system.apply(self);
            }
        }));
        self.systems[index].body = body;
        if let Err(payload) = outcome {
            std::panic::resume_unwind(payload);
        }
    }

    /// A function system with declared access: one a parallel wave may run on a job.
    fn is_function_system(&self, index: usize) -> bool {
        let system = &self.systems[index];
        system.boxed && system.access.is_some()
    }

    /// Runs system `index` on this thread, unless its condition says no, and records what it
    /// leaves for the sync point.
    fn run_alone(&mut self, index: usize, ran: &mut Vec<(usize, SyncItem)>) {
        if self.invoke(index) {
            let item = match self.systems[index].body {
                Body::Legacy(_) => SyncItem::Ops(std::mem::take(&mut self.deferred)),
                Body::Boxed(_) => SyncItem::Apply(index),
            };
            ran.push((index, item));
        }
    }

    /// Runs a segment of function systems on the job pool (ECS-12d): each starts once every
    /// system it must follow has finished. Their access is claimed from one pool split off the
    /// world, so they run with no `unsafe`.
    ///
    /// Every body taken out for the segment goes back before a panic leaves it (ECS-26).
    fn run_segment(
        &mut self,
        segment: &executor::Segment,
        ran: &mut Vec<(usize, SyncItem)>,
        slots: &mut Vec<WaveSlot>,
        waiting: &mut Vec<u32>,
        queue: &mut Vec<u32>,
    ) {
        slots.clear();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            for &index in &segment.systems {
                // Ticks go out in schedule order, as one after another would give them, so the
                // order the jobs finish in never changes a stamp.
                let tick = self.stamp_now();
                self.advance_change_tick();
                let body = std::mem::replace(
                    &mut self.systems[index].body,
                    Body::Legacy(Box::new(|_| {})),
                );
                let Body::Boxed(body) = body else {
                    unreachable!("a segment holds only function systems");
                };
                slots.push(WaveSlot {
                    index,
                    name: self.systems[index].desc.name,
                    tick,
                    priority: self.systems[index].priority,
                    body: Some(body),
                    nanos: 0,
                    done: false,
                });
            }
            // Structural changes wait for the sync point, so what reads the whole world reads
            // the same at the segment's start as before any system in it.
            for slot in slots.iter_mut() {
                if let Some(body) = slot.body.as_mut() {
                    body.update(self);
                }
            }
            let jobs = self.jobs.clone();
            executor::run_segment(self, segment, slots, waiting, queue, jobs.as_deref());
        }));
        for slot in slots.drain(..) {
            let mut body = slot
                .body
                .expect("every body is back in its slot when the segment ends");
            // A system whose run did not return drops what it buffered; one that finished
            // keeps it for the sync point, even when another system panicked.
            if slot.done {
                ran.push((slot.index, SyncItem::Apply(slot.index)));
            } else {
                body.discard();
            }
            let system = &mut self.systems[slot.index];
            system.body = Body::Boxed(body);
            system.nanos = system.nanos.saturating_add(slot.nanos);
        }
        if let Err(payload) = outcome {
            std::panic::resume_unwind(payload);
        }
    }

    /// Whether system `index`'s run condition lets it run.
    /// The condition is back in place before a panic in it leaves (ECS-26).
    fn allowed(&mut self, index: usize) -> bool {
        let pred = self.systems[index].run_if.take();
        let allow = catch_unwind(AssertUnwindSafe(|| match &pred {
            Some(pred) => pred(self),
            None => true,
        }));
        self.systems[index].run_if = pred;
        allow.unwrap_or_else(|payload| std::panic::resume_unwind(payload))
    }

    /// The sync point: each system's buffered changes, in system order and then in the order
    /// they were made.
    ///
    /// When a command panics, its system's body is back in place first (ECS-26), and what had
    /// not applied stays pending for the next sync point: the rest of an exclusive system's
    /// changes and the later systems' (see [`World::keep_pending`]).
    fn apply_sync(&mut self, sync: &mut Vec<SyncItem>) {
        // Entities reserved during the run come alive before any command names them.
        self.flush_reserved();
        let mut items = sync.drain(..);
        while let Some(item) = items.next() {
            let outcome = match item {
                // An item that panics part-way drops the rest of itself (one system's changes
                // are applied whole or up to the panic, never later); the items after it stay
                // pending (ECS-26).
                SyncItem::Ops(ops) => catch_unwind(AssertUnwindSafe(|| {
                    for op in ops {
                        op(self);
                    }
                })),
                SyncItem::Apply(index) => {
                    catch_unwind(AssertUnwindSafe(|| self.apply_buffered(index)))
                }
            };
            if outcome.is_err() {
                self.keep_pending(items.by_ref());
            }
            if let Err(payload) = outcome {
                std::panic::resume_unwind(payload);
            }
            // A change applied here may defer more; it runs at this point too. If one of those
            // panics, what it left stays ahead of the items after it (PR #706 re-review, R2).
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.flush_deferred())) {
                let leftover = std::mem::take(&mut self.deferred);
                self.keep_pending(items.by_ref());
                let mut pending = leftover;
                pending.append(&mut self.deferred);
                self.deferred = pending;
                std::panic::resume_unwind(payload);
            }
        }
    }

    /// Runs system `index` unless its condition says no; true when it ran.
    fn invoke(&mut self, index: usize) -> bool {
        if !self.allowed(index) {
            return false;
        }
        let start = euc_kernel::Stopwatch::start();
        let mut body = std::mem::replace(
            &mut self.systems[index].body,
            Body::Legacy(Box::new(|_| {})),
        );
        let name = self.systems[index].desc.name;
        let deferred_before = self.deferred.len();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            named_panic(name, || match &mut body {
                Body::Legacy(func) => func(self),
                Body::Boxed(system) => {
                    // Each function system run writes at its own tick, so a later run's
                    // `Changed` sees it.
                    let tick = self.stamp_now();
                    self.advance_change_tick();
                    system.run(self, tick);
                }
            })
        }));
        // A run that panicked drops what it buffered or deferred, so half a run never applies
        // later; what it changed in the world directly stays (ECS-26).
        if outcome.is_err() {
            match &mut body {
                Body::Boxed(system) => system.discard(),
                Body::Legacy(_) => self.deferred.truncate(deferred_before),
            }
        }
        // The body goes back before a panic leaves (ECS-26), so a caller that catches it and
        // runs the schedule again runs this system, not a no-op.
        self.systems[index].body = body;
        if let Err(payload) = outcome {
            std::panic::resume_unwind(payload);
        }
        self.systems[index].nanos = self.systems[index]
            .nanos
            .saturating_add(start.elapsed().as_nanos());
        true
    }

    /// Waves for `order` (a topological order). Deterministic mode runs one system a wave.
    /// Parallel mode puts each system, in order, in the wave one past the latest wave that holds
    /// one of its ordering predecessors or a system before it in `order` whose access conflicts
    /// with it (ECS-32): never earlier, so a system never runs before what it must follow, and
    /// conflicting systems keep their order across waves, which makes the modes agree. A system
    /// that takes the whole world counts as conflicting with every earlier system.
    fn pack(
        &self,
        graph: &schedule::Graph,
        order: &[usize],
        mode: ExecutorMode,
    ) -> Vec<Vec<usize>> {
        self.pack_members(graph, order, mode, None)
    }

    /// [`Self::pack`] of the systems `members` marks (by global index), with `order` already
    /// filtered to them (ECS-12b). A system left out is placed as a set's virtual node is: it
    /// takes no wave and passes its predecessors' floor on.
    fn pack_members(
        &self,
        graph: &schedule::Graph,
        order: &[usize],
        mode: ExecutorMode,
        members: Option<&[bool]>,
    ) -> Vec<Vec<usize>> {
        if mode == ExecutorMode::Deterministic {
            return order.iter().copied().map(|index| vec![index]).collect();
        }
        // For each placed node, the first wave its successors may take: one past a system's
        // wave, and for a set's virtual node the latest of its predecessors' (ECS-12a), so an
        // order through a set binds as a direct one does.
        let mut floor: Vec<Option<usize>> = vec![None; graph.node_count()];
        let mut wave_of: BTreeMap<usize, usize> = BTreeMap::new();
        let mut waves: Vec<Vec<usize>> = Vec::new();
        let mut at = 0;
        for node in graph.placement() {
            let after_predecessor = graph
                .preds(node)
                .iter()
                .filter_map(|first| floor[*first])
                .max();
            let Some(index) = graph
                .system_of(node)
                .filter(|index| members.is_none_or(|members| members[*index]))
            else {
                floor[node] = Some(after_predecessor.unwrap_or(0));
                continue;
            };
            // A system that takes the whole world (an `add_system*` or exclusive system) keeps
            // its schedule order against every earlier system: it may spawn or despawn at once,
            // which no declared name shows. Such a wave runs one system at a time anyway, so
            // this costs no parallelism (PR #706 review, B1).
            let whole_world = !self.is_function_system(index);
            let after_conflict = order[..at]
                .iter()
                .filter(|other| {
                    whole_world
                        || !self.is_function_system(**other)
                        || self.pair_conflict(index, **other)
                })
                .filter_map(|other| wave_of.get(other))
                .map(|w| w + 1);
            let wave = after_predecessor
                .into_iter()
                .chain(after_conflict)
                .max()
                .unwrap_or(0);
            if wave == waves.len() {
                waves.push(Vec::new());
            }
            waves[wave].push(index);
            wave_of.insert(index, wave);
            floor[node] = Some(wave + 1);
            at += 1;
        }
        waves
    }

    fn pair_conflict(&self, left: usize, right: usize) -> bool {
        let (l, r) = (&self.systems[left], &self.systems[right]);
        // By the kind recorded at push, not `body`, which a run swaps out (ECS-33).
        match (l.boxed, r.boxed) {
            // Two function systems conflict where their parameters do.
            (true, true) => {
                return match (&l.access, &r.access) {
                    (Some(a), Some(b)) => a.conflict_with(b).is_some(),
                    // An exclusive system conflicts with everything.
                    _ => true,
                };
            }
            // A system that takes the world conflicts with every function system.
            (true, false) | (false, true) => return true,
            (false, false) => {}
        }
        let a = &l.desc;
        let b = &r.desc;
        let hit = |writes: &[&str], reads: &[&str], other_writes: &[&str]| {
            writes
                .iter()
                .any(|write| reads.contains(write) || other_writes.contains(write))
        };
        hit(a.writes, b.reads, b.writes) || hit(b.writes, a.reads, a.writes)
    }

    /// Applies the deferred changes in order. If one panics, the ones after it stay deferred,
    /// ahead of anything deferred since (ECS-26).
    fn flush_deferred(&mut self) {
        let mut ops = std::mem::take(&mut self.deferred).into_iter();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            for op in ops.by_ref() {
                op(self);
            }
        }));
        if let Err(payload) = outcome {
            let mut rest: Vec<WorldOp> = ops.collect();
            rest.append(&mut self.deferred);
            self.deferred = rest;
            std::panic::resume_unwind(payload);
        }
    }

    fn flip_events(&mut self) {
        self.events.flip();
    }

    fn insert_inner<T: Component>(&mut self, entity: Entity, value: T) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        let ty = TypeId::of::<T>();
        if self.is_sparse::<T>() {
            let stamp = self.stamp_now();
            let set = self
                .sparse
                .entry(ty)
                .or_insert_with(|| SparseSet::new(Box::new(TypedCol::<T>::new())));
            set.insert(entity.index, value, stamp);
            return Ok(());
        }
        if self.has_table::<T>(entity) {
            let loc = self.loc(entity).expect("location");
            self.archetypes[loc.archetype as usize].set(loc.row as usize, value);
            self.mark::<T>(entity);
            return Ok(());
        }
        let loc = self.loc(entity).expect("location");
        let old = loc.archetype as usize;
        let new_id = match self.archetypes[old].added_to(ty) {
            Some(id) => id,
            None => self.first_move_with::<T>(old),
        };
        let now = self.stamp_now();
        let (from, to) = self.two_tables(old, new_id);
        let (swapped, row) = from.move_row_adding(loc.row as usize, to, value, now);
        self.moved_row(entity, loc, swapped, new_id, row);
        Ok(())
    }

    /// The table for `old`'s components and `T`, built if it is new and remembered in `old`.
    #[cold]
    #[inline(never)]
    fn first_move_with<T: Component>(&mut self, old: usize) -> usize {
        let ty = TypeId::of::<T>();
        let mut signature = self.archetypes[old].signature.clone();
        if let Err(pos) = signature.binary_search(&ty) {
            signature.insert(pos, ty);
        }
        let new_id = self.ensure_with::<T>(signature);
        self.note_edge(old as u32, new_id as u32);
        self.archetypes[old].note_added_to(ty, new_id);
        new_id
    }

    /// The table for `old`'s components less `ty`, built if it is new and remembered in `old`.
    #[cold]
    #[inline(never)]
    fn first_move_without(&mut self, old: usize, ty: TypeId) -> usize {
        let mut signature = self.archetypes[old].signature.clone();
        if let Ok(pos) = signature.binary_search(&ty) {
            signature.remove(pos);
        }
        let new_id = if signature.is_empty() {
            0
        } else {
            self.ensure_existing(signature)
        };
        self.note_edge(old as u32, new_id as u32);
        self.archetypes[old].note_removed_to(ty, new_id);
        new_id
    }

    /// Two different tables, both writable.
    fn two_tables(&mut self, from: usize, to: usize) -> (&mut Archetype, &mut Archetype) {
        let [from, to] = self
            .archetypes
            .get_disjoint_mut([from, to])
            .expect("a move changes the table");
        (from, to)
    }

    /// Records that `entity` moved from `old` to row `row` of table `new_id`, and `swapped`
    /// into the place it left.
    fn moved_row(
        &mut self,
        entity: Entity,
        old: Location,
        swapped: Option<Entity>,
        new_id: usize,
        row: u32,
    ) {
        if let Some(swapped) = swapped {
            self.location[swapped.index as usize] = Some(old);
        }
        self.location[entity.index as usize] = Some(Location {
            archetype: new_id as u32,
            row,
        });
    }

    fn ensure_with<T: Component>(&mut self, signature: Vec<TypeId>) -> usize {
        if let Some(&id) = self.by_sig.get(&signature) {
            return id;
        }
        let added = TypeId::of::<T>();
        let mut columns = Vec::new();
        for ty in &signature {
            if *ty == added {
                columns.push((*ty, Box::new(TypedCol::<T>::new()) as Box<dyn Column>));
            } else {
                let proto = self.prototype(*ty).expect("column prototype");
                columns.push((*ty, proto));
            }
        }
        self.install(signature, columns)
    }

    fn ensure_existing(&mut self, signature: Vec<TypeId>) -> usize {
        if let Some(&id) = self.by_sig.get(&signature) {
            return id;
        }
        let mut columns = Vec::new();
        for ty in &signature {
            let proto = self.prototype(*ty).expect("column prototype");
            columns.push((*ty, proto));
        }
        self.install(signature, columns)
    }

    fn install(
        &mut self,
        signature: Vec<TypeId>,
        columns: Vec<(TypeId, Box<dyn Column>)>,
    ) -> usize {
        let id = self.archetypes.len();
        let mut arch = Archetype::with_signature(signature.clone());
        for (ty, column) in columns {
            arch.add_column(ty, column);
        }
        self.by_sig.insert(signature, id);
        self.archetypes.push(arch);
        id
    }

    fn prototype(&self, ty: TypeId) -> Option<Box<dyn Column>> {
        self.archetypes.iter().find_map(|arch| arch.prototype(ty))
    }

    fn note_edge(&mut self, from: u32, to: u32) {
        if from != to && !self.edges.iter().any(|edge| edge.0 == from && edge.1 == to) {
            self.edges.push((from, to));
        }
    }

    fn remove_from_storage(&mut self, entity: Entity) {
        for ty in &self.sparse_types {
            if let Some(set) = self.sparse.get_mut(ty) {
                set.remove(entity.index);
            }
        }
        if let Some(loc) = self.location[entity.index as usize].take() {
            let swapped = self.archetypes[loc.archetype as usize].drop_row(loc.row as usize);
            if let Some(swapped) = swapped {
                self.location[swapped.index as usize] = Some(loc);
            }
        }
        // A slot at the last generation is retired, never reused, so no id is ever handed out
        // twice (module rule 3, ECS-27). It stays dead and off the free list for good.
        if !is_retired(self.generations[entity.index as usize]) {
            self.free.push(entity.index);
        }
    }

    fn has_table<T: Component>(&self, entity: Entity) -> bool {
        let Some(loc) = self.loc(entity) else {
            return false;
        };
        self.archetypes[loc.archetype as usize].contains(TypeId::of::<T>())
    }

    fn is_sparse<T: Component>(&self) -> bool {
        self.sparse_types.contains(&TypeId::of::<T>())
    }

    pub(crate) fn sparse_type_ids(&self) -> &[TypeId] {
        &self.sparse_types
    }

    pub(crate) fn archetype_epoch(&self) -> u64 {
        self.archetype_epoch
    }

    pub(crate) fn archetype_tables(&self) -> &[Archetype] {
        &self.archetypes
    }

    pub(crate) fn query_parts(&self) -> (&[Archetype], &BTreeMap<TypeId, SparseSet>, &[TypeId]) {
        (&self.archetypes, &self.sparse, &self.sparse_types)
    }

    pub(crate) fn query_parts_mut(
        &mut self,
    ) -> (
        &mut [Archetype],
        &mut BTreeMap<TypeId, SparseSet>,
        &[TypeId],
    ) {
        (&mut self.archetypes, &mut self.sparse, &self.sparse_types)
    }

    /// A live entity's archetype and row.
    pub(crate) fn locate(&self, entity: Entity) -> Option<(usize, usize)> {
        if !self.is_alive(entity) {
            return None;
        }
        let loc = self.loc(entity)?;
        Some((loc.archetype as usize, loc.row as usize))
    }

    fn loc(&self, entity: Entity) -> Option<Location> {
        self.location.get(entity.index as usize).copied().flatten()
    }

    /// True until `entity` is despawned. A stale handle to a reused slot is not alive.
    pub fn is_alive(&self, entity: Entity) -> bool {
        self.alive
            .get(entity.index as usize)
            .copied()
            .unwrap_or(false)
            && self.generations.get(entity.index as usize).copied() == Some(entity.generation)
    }

    fn ensure_alive(&self, entity: Entity) -> Result<(), EcsError> {
        if self.is_alive(entity) {
            Ok(())
        } else {
            Err(EcsError::Dead(entity.to_bits()))
        }
    }

    fn mark<T: Component>(&mut self, entity: Entity) {
        let stamp = self.stamp_now();
        if self.is_sparse::<T>() {
            if let Some(set) = self.sparse.get_mut(&TypeId::of::<T>()) {
                set.set_stamp(entity.index, stamp);
            }
            return;
        }
        if let Some(loc) = self.loc(entity) {
            self.archetypes[loc.archetype as usize].set_stamp::<T>(loc.row as usize, stamp);
        }
    }

    fn component_stamp<T: Component>(&self, entity: Entity) -> Option<u32> {
        if !self.is_alive(entity) {
            return None;
        }
        if self.is_sparse::<T>() {
            return self.sparse.get(&TypeId::of::<T>())?.stamp(entity.index);
        }
        let loc = self.loc(entity)?;
        self.archetypes[loc.archetype as usize].stamp::<T>(loc.row as usize)
    }

    pub(crate) fn stamp_now(&self) -> u32 {
        let tick = self.change_tick() as u32;
        if tick == 0 {
            1
        } else {
            tick
        }
    }

    fn rows_ron<T: Component + Serialize>(&self) -> Vec<Option<String>> {
        let mut rows = vec![None; self.generations.len()];
        if self.is_sparse::<T>() {
            if let Some(set) = self.sparse.get(&TypeId::of::<T>()) {
                for index in set.dense_indices() {
                    if let Some(value) = set.get::<T>(*index) {
                        rows[*index as usize] = ron::to_string(value).ok();
                    }
                }
            }
            return rows;
        }
        for arch in &self.archetypes {
            if !arch.contains(TypeId::of::<T>()) {
                continue;
            }
            arch.for_each::<T>(|entity, value| {
                if let Some(slot) = rows.get_mut(entity.index as usize) {
                    *slot = ron::to_string(value).ok();
                }
            });
        }
        rows
    }

    fn rows_reflect<T: Component + euc_reflect::Reflect>(&self) -> Vec<Option<String>> {
        let mut rows = vec![None; self.generations.len()];
        for entity in self.entities() {
            if let Some(value) = self.get::<T>(entity) {
                let bytes = euc_reflect::to_binary(&value.to_value());
                rows[entity.index as usize] =
                    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect());
            }
        }
        rows
    }

    /// The free list a snapshot writes: `None` when it is the dead, unretired indices in
    /// ascending order, which is what a restore derives, so worlds that never needed it keep
    /// their bytes (ECS-21). The free list is always a permutation of the dead indices whose
    /// slots are not retired (ECS-27), so ascending is the test.
    fn free_for_snapshot(&self) -> Option<Vec<u32>> {
        (!self.free.windows(2).all(|pair| pair[0] < pair[1])).then(|| self.free.clone())
    }

    /// Every restore's first change. It checks first, so a refusal leaves the world as it was:
    /// no reservations may be pending here, because the commands holding them would write into
    /// whichever entity the restored world later gives those ids; and a snapshot's free list
    /// must be a permutation of its dead indices whose slots are not retired (ECS-27).
    fn restore_entity_state(
        &mut self,
        generations: Vec<u32>,
        alive: Vec<bool>,
        free: Option<Vec<u32>>,
    ) -> Result<(), EcsError> {
        if *self.reserved.get_mut() != 0 {
            return Err(EcsError::Snapshot(
                "reservations pending: flush or drop them before restoring".into(),
            ));
        }
        if generations.len() != alive.len() {
            return Err(EcsError::Snapshot("entity header mismatch".into()));
        }
        if let Some(free) = &free {
            check_free_list(free, &alive, &generations)?;
        }
        // The checks passed: removal records from before the restore describe another world.
        self.reset_removals();
        *self.reserved.get_mut() = 0;
        let same_slots = self.generations == generations && self.alive == alive;
        let old_free = std::mem::take(&mut self.free);
        // Every hook forgets its state; the restore's own inserts rebuild it.
        for at in 0..self.hooks.len() {
            if let Some(reset) = self.hooks[at].1.reset {
                reset(self);
            }
        }
        self.generations = generations;
        self.alive = alive;
        self.live = self.alive.iter().filter(|alive| **alive).count();
        self.free = free.unwrap_or_else(|| {
            self.alive
                .iter()
                .zip(&self.generations)
                .enumerate()
                .filter_map(|(index, (alive, generation))| {
                    (!*alive && !is_retired(*generation)).then_some(index as u32)
                })
                .collect()
        });
        // Every restore that changes the allocator starts a new timeline (ECS-23).
        if !same_slots || self.free != old_free {
            self.timeline += 1;
        }
        self.archetypes.clear();
        self.archetype_epoch += 1;
        self.archetypes.push(Archetype::empty());
        self.by_sig.clear();
        self.by_sig.insert(Vec::new(), 0);
        self.edges.clear();
        self.location.clear();
        self.location.resize(self.generations.len(), None);
        for set in self.sparse.values_mut() {
            set.clear();
        }
        for index in 0..self.generations.len() {
            if !self.alive[index] {
                continue;
            }
            let entity = Entity {
                index: index as u32,
                generation: self.generations[index],
            };
            let row = self.archetypes[0].push_bare(entity);
            self.location[index] = Some(Location { archetype: 0, row });
        }
        Ok(())
    }

    fn codec_index(&self, name: &str) -> Option<usize> {
        self.codecs.iter().position(|codec| codec.name == name)
    }

    /// A column `restore_ron` can restore: a built-in one, or one a registered codec has. An
    /// unknown name that ends registered paths (a snapshot keyed by short name, from before
    /// ECS-22) is refused naming them; there is no fallback.
    fn check_column_known(&self, name: &str) -> Result<(), EcsError> {
        if name == guid::GUID_COLUMN
            || name == hierarchy::CHILD_OF_COLUMN
            || self.relation_part(name).is_some()
            || self.codecs.iter().any(|codec| codec.name == name)
        {
            return Ok(());
        }
        let suffix = format!("::{name}");
        let mut paths: Vec<&str> = self
            .codecs
            .iter()
            .map(|codec| codec.name)
            .filter(|path| path.ends_with(&suffix))
            .collect();
        if paths.is_empty() {
            return Err(EcsError::Snapshot(format!("unknown {name}")));
        }
        paths.sort_unstable();
        let has: Vec<String> = paths.iter().map(|path| format!("`{path}`")).collect();
        Err(EcsError::Snapshot(format!(
            "unknown column `{name}`: reflected columns are keyed by type path (ECS-22); this \
             world has {}",
            has.join(", ")
        )))
    }

    fn schema_hash(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325u64;
        let guid_column = (!self.guids.is_empty()).then_some(guid::GUID_COLUMN);
        let child_of_column = self.has_hierarchy().then_some(hierarchy::CHILD_OF_COLUMN);
        for name in guid_column
            .into_iter()
            .chain(child_of_column)
            .chain(self.relation_column_names())
            .chain(self.codecs.iter().map(|codec| codec.name))
        {
            for byte in name.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            hash ^= 0xff;
        }
        hash
    }
}

#[derive(Serialize, Deserialize)]
struct EntitySnap {
    generations: Vec<u32>,
    alive: Vec<bool>,
    /// The free list, written only when it is not the dead indices in ascending order (ECS-21).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    free: Option<Vec<u32>>,
}

/// Whether a slot at `generation` is retired: it reached the last generation, so it is never
/// reused (ECS-27).
fn is_retired(generation: u32) -> bool {
    generation == u32::MAX
}

/// A snapshot's free list must hold each of its dead, unretired indices exactly once (ECS-21,
/// ECS-27). `generations` has `alive`'s length, checked before.
fn check_free_list(free: &[u32], alive: &[bool], generations: &[u32]) -> Result<(), EcsError> {
    let bad = |what: String| EcsError::Snapshot(format!("free list: {what}"));
    let dead = alive
        .iter()
        .zip(generations)
        .filter(|(alive, generation)| !**alive && !is_retired(**generation))
        .count();
    if free.len() != dead {
        return Err(bad(format!(
            "{} entries for {dead} dead, unretired entities",
            free.len()
        )));
    }
    let mut seen = vec![false; alive.len()];
    for &index in free {
        match alive.get(index as usize) {
            None => return Err(bad(format!("index {index} past the entities"))),
            Some(true) => return Err(bad(format!("index {index} is alive"))),
            Some(false) if is_retired(generations[index as usize]) => {
                return Err(bad(format!("index {index} is retired")));
            }
            Some(false) if seen[index as usize] => return Err(bad(format!("index {index} twice"))),
            Some(false) => seen[index as usize] = true,
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct ColumnSnap {
    type_name: String,
    rows: Vec<Option<String>>,
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}

#[derive(Serialize, Deserialize)]
struct WorldSnap {
    generations: Vec<u32>,
    alive: Vec<bool>,
    /// As [`EntitySnap::free`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    free: Option<Vec<u32>>,
    columns: Vec<ColumnSnap>,
}

pub struct WorldSet {
    worlds: Vec<World>,
}

impl WorldSet {
    pub fn new() -> Self {
        Self { worlds: Vec::new() }
    }

    pub fn add(&mut self, world: World) -> WorldId {
        let id = world.id();
        self.worlds.push(world);
        id
    }

    pub fn get(&self, id: WorldId) -> Option<&World> {
        self.worlds.iter().find(|world| world.id() == id)
    }

    pub fn get_mut(&mut self, id: WorldId) -> Option<&mut World> {
        self.worlds.iter_mut().find(|world| world.id() == id)
    }
}

impl Default for WorldSet {
    fn default() -> Self {
        Self::new()
    }
}

fn json_list(items: &[&str]) -> String {
    let mut out = String::from("[");
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(item);
        out.push('"');
    }
    out.push(']');
    out
}

/// A reflected-name lookup's error as the world reports it: `unknown` for a name no type has.
fn name_error(err: euc_reflect::NameError, unknown: fn(String) -> EcsError) -> EcsError {
    match err {
        euc_reflect::NameError::Ambiguous { name, candidates } => {
            EcsError::AmbiguousName { name, candidates }
        }
        euc_reflect::NameError::Unknown(name) => unknown(name),
        // `NameError` is non-exhaustive; a new kind reads as the name being unknown.
        other => unknown(other.to_string()),
    }
}

#[cfg(test)]
mod bundle_tests;
#[cfg(test)]
mod tests;

/// A column's rows by entity index, checked against `entities` and decoded, without the world.
fn decoded_rows<T: Component>(
    rows: &[Option<String>],
    entities: usize,
    decode: impl Fn(&str) -> Result<T, EcsError>,
) -> Result<Staged, EcsError> {
    if rows.len() > entities && rows[entities..].iter().any(Option::is_some) {
        return Err(EcsError::Snapshot("row past entities".into()));
    }
    let values = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| row.as_deref().map(|row| (index, row)))
        .map(|(index, row)| Ok((index as u32, decode(row)?)))
        .collect::<Result<Vec<(u32, T)>, EcsError>>()?;
    Ok(Box::new(move |world: &mut World| {
        for (index, value) in values {
            let entity = Entity {
                index,
                generation: world.generations[index as usize],
            };
            if world.is_alive(entity) {
                world.insert(entity, value)?;
            }
        }
        Ok(())
    }))
}

fn decode_rows<T: Component + DeserializeOwned>(
    rows: &[Option<String>],
    entities: usize,
) -> Result<Staged, EcsError> {
    decoded_rows::<T>(rows, entities, |row| {
        ron::from_str(row).map_err(|err| EcsError::Snapshot(err.to_string()))
    })
}

fn decode_rows_reflect<T: Component + euc_reflect::FromReflect>(
    rows: &[Option<String>],
    entities: usize,
) -> Result<Staged, EcsError> {
    let bad = |what: String| EcsError::Snapshot(format!("{}: {what}", T::type_info().name));
    decoded_rows::<T>(rows, entities, |hex| {
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|at| {
                hex.get(at..at + 2)
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    .ok_or_else(|| bad("bad hex".into()))
            })
            .collect::<Result<Vec<u8>, EcsError>>()?;
        let value = euc_reflect::from_binary(&bytes).map_err(|err| bad(err.to_string()))?;
        T::from_value(&value).map_err(|err| bad(err.to_string()))
    })
}
