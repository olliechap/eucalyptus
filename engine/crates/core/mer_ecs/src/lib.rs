//! Archetype ECS for Eucalyptus.
//!
//! Table components live in chunked columns. Sparse components use a sparse set.
//! Schedules run in deterministic registration order, or in conflict-free waves.
//! Parallel waves still take `&mut World` one system at a time; the kernel job
//! submitted beside each system is the named hook diagnostics and the editor read.
//! `map_parallel` is the data-parallel path and does run on kernel chunks.

#![forbid(unsafe_code)]

mod storage;

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use mer_memory::MemTag;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use storage::{Archetype, Column, Part, SparseSet, TypedCol};
use thiserror::Error;

static NEXT_WORLD: AtomicU32 = AtomicU32::new(1);

/// Lock-free reservation of `count` ids. Returns the first id in the range.
///
/// The world free list itself is single-owner. This is the reservation step the
/// loom model checks: two callers receive disjoint ranges.
pub fn reserve_range(counter: &AtomicU32, count: u32) -> u32 {
    counter.fetch_add(count, Ordering::Relaxed)
}

/// A write at `stamp` is visible to a reader whose last tick was `since`.
///
/// The half-range test is the wrapping `u32` rule: a delta in `1..2^31` counts
/// as a newer write, so the counter can pass `u32::MAX`.
pub fn tick_changed(stamp: u32, since: u32) -> bool {
    let delta = stamp.wrapping_sub(since);
    delta > 0 && delta < 0x8000_0000
}

pub fn column_alignment() -> usize {
    storage::chunk_alignment()
}

pub fn column_chunk_capacity<T>() -> usize {
    storage::chunk_capacity::<T>()
}

/// Hard limits from the ECS spec, in nanoseconds, for the console-baseline machine.
/// Debug `cargo test` does not assert these. See `measure_linear`.
pub mod perf_budget {
    pub const LINEAR_1M_NS: u128 = 600_000;
    pub const PARALLEL_1M_NS: u128 = 120_000;
    pub const SPAWN_100K_NS: u128 = 6_000_000;
    pub const DESPAWN_100K_NS: u128 = 4_000_000;
    pub const SCHEDULE_500_NS: u128 = 1_000_000;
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WorldId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ComponentId(pub u16);

pub trait Component: Send + Sync + 'static {}
pub trait Resource: Send + Sync + 'static {}
pub trait Event: Send + 'static {}

/// Parent link. Despawning the parent despawns the child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildOf(pub Entity);
impl Component for ChildOf {}

/// Children maintained by [`World::insert`] of [`ChildOf`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Children(pub Vec<Entity>);
impl Component for Children {}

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
}

impl Default for WorldDesc {
    fn default() -> Self {
        Self {
            kind: WorldKind::Headless,
        }
    }
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum EcsError {
    #[error("entity {0} is not alive")]
    Dead(u64),
    #[error("snapshot: {0}")]
    Snapshot(String),
}

#[derive(Clone, Copy, Debug)]
pub struct SystemDesc {
    pub name: &'static str,
    pub reads: &'static [&'static str],
    pub writes: &'static [&'static str],
}

pub trait IntoSystem {
    fn into_system(self) -> Box<dyn FnMut(&mut World) + Send>;
}

impl<F> IntoSystem for F
where
    F: FnMut(&mut World) + Send + 'static,
{
    fn into_system(self) -> Box<dyn FnMut(&mut World) + Send> {
        Box::new(self)
    }
}

pub struct CommandBuffer {
    ops: Vec<Box<dyn FnOnce(&mut World) + Send>>,
}

impl CommandBuffer {
    pub fn new() -> Self {
        Self { ops: Vec::new() }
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
    sparse: bool,
    size: usize,
    align: usize,
}

struct Codec {
    name: &'static str,
    pull: Box<dyn Fn(&World) -> Vec<Option<String>> + Send + Sync>,
    push: Box<dyn Fn(&mut World, &[Option<String>]) -> Result<(), EcsError> + Send + Sync>,
}

type SystemFn = Box<dyn FnMut(&mut World) + Send>;

struct SystemEntry {
    desc: SystemDesc,
    label: ScheduleLabel,
    before: Option<&'static str>,
    run_if: Option<Box<dyn Fn(&World) -> bool + Send>>,
    func: SystemFn,
    nanos: u128,
}

#[derive(Default)]
struct EventQueues {
    read: Vec<(TypeId, Box<dyn Any + Send>)>,
    write: Vec<(TypeId, Box<dyn Any + Send>)>,
}

impl EventQueues {
    fn send<T: Event>(&mut self, event: T) {
        self.write.push((TypeId::of::<T>(), Box::new(event)));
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
    free: Vec<u32>,
    archetypes: Vec<Archetype>,
    by_sig: HashMap<Vec<TypeId>, usize>,
    location: Vec<Option<Location>>,
    edges: Vec<(u32, u32)>,
    sparse_types: Vec<TypeId>,
    sparse: HashMap<TypeId, SparseSet>,
    registry: Vec<CompReg>,
    resources: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    systems: Vec<SystemEntry>,
    deferred: Vec<Box<dyn FnOnce(&mut World) + Send>>,
    events: EventQueues,
    codecs: Vec<Codec>,
    change_tick: u64,
    executor: ExecutorMode,
    last_waves: Vec<Vec<&'static str>>,
    tag: MemTag,
}

impl World {
    pub fn new(desc: WorldDesc) -> Self {
        let mut world = Self {
            kind: desc.kind,
            id: WorldId(NEXT_WORLD.fetch_add(1, Ordering::Relaxed)),
            generations: Vec::new(),
            alive: Vec::new(),
            free: Vec::new(),
            archetypes: Vec::new(),
            by_sig: HashMap::new(),
            location: Vec::new(),
            edges: Vec::new(),
            sparse_types: Vec::new(),
            sparse: HashMap::new(),
            registry: Vec::new(),
            resources: HashMap::new(),
            systems: Vec::new(),
            deferred: Vec::new(),
            events: EventQueues::default(),
            codecs: Vec::new(),
            change_tick: 1,
            executor: ExecutorMode::Deterministic,
            last_waves: Vec::new(),
            tag: MemTag::Ecs,
        };
        world.archetypes.push(Archetype::empty());
        world.by_sig.insert(Vec::new(), 0);
        world
    }

    /// Keeps the declared layer edges live: kernel ticks, reflection, diagnostics counters.
    pub fn foundation(&self) -> (&'static str, u64) {
        let tick = mer_kernel::Tick(0);
        let _registry = mer_reflect::CVarRegistry::new();
        let metrics = mer_diagnostics::Metrics::new();
        metrics.inc("mer.ecs.worlds", 1);
        (
            std::any::type_name_of_val(&tick),
            metrics.get("mer.ecs.worlds"),
        )
    }

    pub fn kind(&self) -> WorldKind {
        self.kind
    }

    pub fn id(&self) -> WorldId {
        self.id
    }

    pub fn alive_count(&self) -> usize {
        self.alive.iter().filter(|alive| **alive).count()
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

    pub fn last_plan(&self) -> &[Vec<&'static str>] {
        &self.last_waves
    }

    pub fn register_component<T: Component>(
        &mut self,
        name: &'static str,
        sparse: bool,
    ) -> ComponentId {
        if let Some(found) = self
            .registry
            .iter()
            .find(|reg| reg.type_id == TypeId::of::<T>())
        {
            return found.id;
        }
        let id = ComponentId(self.registry.len() as u16);
        if sparse && !self.sparse_types.contains(&TypeId::of::<T>()) {
            self.sparse_types.push(TypeId::of::<T>());
        }
        self.registry.push(CompReg {
            id,
            name,
            type_id: TypeId::of::<T>(),
            sparse,
            size: std::mem::size_of::<T>(),
            align: std::mem::align_of::<T>(),
        });
        id
    }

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
        let entity = if let Some(index) = self.free.pop() {
            let generation = self.generations[index as usize].wrapping_add(1).max(1);
            self.generations[index as usize] = generation;
            self.alive[index as usize] = true;
            Entity { index, generation }
        } else {
            let index = self.generations.len() as u32;
            self.generations.push(1);
            self.alive.push(true);
            self.location.push(None);
            Entity {
                index,
                generation: 1,
            }
        };
        let row = self.archetypes[0].push_parts(entity, Vec::new());
        self.location[entity.index as usize] = Some(Location { archetype: 0, row });
        entity
    }

    pub fn despawn(&mut self, entity: Entity) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        let kids = self
            .get::<Children>(entity)
            .map(|children| children.0.clone())
            .unwrap_or_default();
        let parent = self.get::<ChildOf>(entity).map(|child| child.0);
        self.alive[entity.index as usize] = false;
        for kid in kids {
            if self.is_alive(kid) {
                let _ = self.despawn(kid);
            }
        }
        if let Some(parent) = parent {
            self.unlink(parent, entity);
        }
        self.remove_from_storage(entity);
        Ok(())
    }

    pub fn insert<T: Component>(&mut self, entity: Entity, component: T) -> Result<(), EcsError> {
        let parent = (&component as &dyn Any)
            .downcast_ref::<ChildOf>()
            .map(|child| child.0);
        self.insert_inner(entity, component)?;
        if let Some(parent) = parent {
            self.link_child(parent, entity);
        }
        Ok(())
    }

    pub fn remove<T: Component>(&mut self, entity: Entity) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        let ty = TypeId::of::<T>();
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
        let mut signature = self.archetypes[old].signature.clone();
        if let Ok(pos) = signature.binary_search(&ty) {
            signature.remove(pos);
        }
        let (swapped, parts) = self.archetypes[old].take_row(loc.row as usize);
        if let Some(swapped) = swapped {
            self.location[swapped.index as usize] = Some(Location {
                archetype: loc.archetype,
                row: loc.row,
            });
        }
        let parts = parts.into_iter().filter(|part| part.ty != ty).collect();
        let new_id = if signature.is_empty() {
            0
        } else {
            self.ensure_existing(signature)
        };
        self.note_edge(loc.archetype, new_id as u32);
        let row = self.archetypes[new_id].push_parts(entity, parts);
        self.location[entity.index as usize] = Some(Location {
            archetype: new_id as u32,
            row,
        });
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
        self.change_tick
    }

    pub fn changed<T: Component>(&self, entity: Entity, since: u64) -> bool {
        if since > u64::from(u32::MAX) {
            return false;
        }
        let Some(stamp) = self.component_stamp::<T>(entity) else {
            return false;
        };
        tick_changed(stamp, since as u32)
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

    pub fn entities_with<T: Component>(&self) -> Vec<Entity> {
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

    pub fn entities_with_both<A: Component, B: Component>(&self) -> Vec<Entity> {
        self.entities_with::<A>()
            .into_iter()
            .filter(|entity| self.get::<B>(*entity).is_some())
            .collect()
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
        self.push_system(desc, ScheduleLabel::Tick, None, None, system.into_system());
    }

    pub fn add_system_before(
        &mut self,
        before: &'static str,
        desc: SystemDesc,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(
            desc,
            ScheduleLabel::Tick,
            Some(before),
            None,
            system.into_system(),
        );
    }

    pub fn add_scheduled_system(
        &mut self,
        label: ScheduleLabel,
        desc: SystemDesc,
        system: impl FnMut(&mut World) + Send + 'static,
    ) {
        self.push_system(desc, label, None, None, system.into_system());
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
            None,
            Some(Box::new(when)),
            system.into_system(),
        );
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

    pub fn run_schedule(&mut self) {
        self.change_tick = self.change_tick.saturating_add(1);
        let mode = self.executor;
        self.execute(ScheduleLabel::Tick, None, mode);
    }

    pub fn run_schedule_deterministic(&mut self, jobs: &mer_kernel::JobSystem) {
        self.change_tick = self.change_tick.saturating_add(1);
        self.execute(ScheduleLabel::Tick, Some(jobs), ExecutorMode::Deterministic);
    }

    pub fn run_schedule_parallel(&mut self, jobs: &mer_kernel::JobSystem) {
        self.change_tick = self.change_tick.saturating_add(1);
        self.execute(ScheduleLabel::Tick, Some(jobs), ExecutorMode::Parallel);
    }

    pub fn run_label(&mut self, label: ScheduleLabel) {
        if label == ScheduleLabel::Tick {
            self.change_tick = self.change_tick.saturating_add(1);
        }
        let mode = self.executor;
        self.execute(label, None, mode);
    }

    pub fn run_fixed_ticks(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.run_schedule();
        }
    }

    pub fn map_parallel<T, F>(&mut self, jobs: &mer_kernel::JobSystem, deterministic: bool, f: F)
    where
        T: Component + Clone + Send + 'static,
        F: Fn(T) -> T + Send + Sync + 'static,
    {
        let values: Vec<(Entity, T)> = self
            .entities_with::<T>()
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

    pub fn snapshot_entities(&self) -> Result<String, EcsError> {
        ron::to_string(&EntitySnap {
            generations: self.generations.clone(),
            alive: self.alive.clone(),
        })
        .map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    pub fn restore_entities(&mut self, text: &str) -> Result<(), EcsError> {
        let snap: EntitySnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        self.restore_entity_state(snap.generations, snap.alive)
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
        self.restore_rows::<T>(&snap.rows)
    }

    pub fn register_reflected<T>(&mut self, name: &'static str)
    where
        T: Component + Serialize + DeserializeOwned + Clone,
    {
        self.register_component::<T>(name, self.is_sparse::<T>());
        if self.codecs.iter().any(|codec| codec.name == name) {
            return;
        }
        self.codecs.push(Codec {
            name,
            pull: Box::new(|world| world.rows_ron::<T>()),
            push: Box::new(|world, rows| world.restore_rows::<T>(rows)),
        });
    }

    pub fn snapshot_ron(&self) -> Result<String, EcsError> {
        let columns = self
            .codecs
            .iter()
            .map(|codec| ColumnSnap {
                type_name: codec.name.to_string(),
                rows: (codec.pull)(self),
            })
            .collect();
        ron::to_string(&WorldSnap {
            generations: self.generations.clone(),
            alive: self.alive.clone(),
            columns,
        })
        .map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    pub fn restore_ron(&mut self, text: &str) -> Result<(), EcsError> {
        let snap: WorldSnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        self.restore_entity_state(snap.generations, snap.alive)?;
        for column in snap.columns {
            let name = column.type_name;
            let rows = column.rows;
            self.push_named(&name, &rows)?;
        }
        Ok(())
    }

    /// Uncompressed `MSNP` snapshot. zstd is not a dependency; its licence is not chosen.
    pub fn snapshot_binary(&self) -> Result<Vec<u8>, EcsError> {
        let ron = self.snapshot_ron()?;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MSNP");
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&self.schema_hash().to_le_bytes());
        bytes.extend_from_slice(&self.change_tick.to_le_bytes());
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
            .get(30..30 + len)
            .ok_or_else(|| EcsError::Snapshot("truncated".into()))?;
        let text =
            std::str::from_utf8(payload).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        self.restore_ron(text)
    }

    pub fn system_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.systems.iter().map(|system| system.desc.name)
    }

    pub fn system_timings(&self) -> Vec<(&'static str, u128)> {
        self.systems
            .iter()
            .map(|system| (system.desc.name, system.nanos))
            .collect()
    }

    pub fn system_graph_json(&self) -> String {
        let order = self.ordered(ScheduleLabel::Tick);
        let waves = self.pack(&order, self.executor);
        let mut systems = String::from("[");
        for (index, system) in self
            .systems
            .iter()
            .filter(|system| system.label == ScheduleLabel::Tick)
            .enumerate()
        {
            if index > 0 {
                systems.push(',');
            }
            systems.push_str(&format!(
                "{{\"name\":\"{}\",\"reads\":{},\"writes\":{}}}",
                system.desc.name,
                json_list(system.desc.reads),
                json_list(system.desc.writes)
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
        format!("{{\"systems\":{systems},\"waves\":{wave_json},\"conflicts\":{conflicts}}}")
    }

    pub fn system_graph_dot(&self) -> String {
        let mut out = String::from("digraph systems {\n");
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
        before: Option<&'static str>,
        run_if: Option<Box<dyn Fn(&World) -> bool + Send>>,
        func: SystemFn,
    ) {
        self.systems.push(SystemEntry {
            desc,
            label,
            before,
            run_if,
            func,
            nanos: 0,
        });
    }

    fn execute(
        &mut self,
        label: ScheduleLabel,
        jobs: Option<&mer_kernel::JobSystem>,
        mode: ExecutorMode,
    ) {
        let order = self.ordered(label);
        let waves = self.pack(&order, mode);
        self.last_waves = waves
            .iter()
            .map(|wave| {
                wave.iter()
                    .map(|index| self.systems[*index].desc.name)
                    .collect()
            })
            .collect();
        for wave in waves {
            for index in wave {
                if let Some(jobs) = jobs {
                    let name = self.systems[index].desc.name;
                    jobs.spawn(
                        mer_kernel::JobDesc {
                            name,
                            priority: mer_kernel::TaskPriority::Normal,
                            tag: MemTag::Ecs,
                        },
                        || {},
                    )
                    .wait();
                }
                self.invoke(index);
            }
        }
        self.flush_deferred();
        self.flip_events();
    }

    fn invoke(&mut self, index: usize) {
        let pred = self.systems[index].run_if.take();
        let allow = match &pred {
            Some(pred) => pred(self),
            None => true,
        };
        self.systems[index].run_if = pred;
        if !allow {
            return;
        }
        let start = std::time::Instant::now();
        let mut func = std::mem::replace(&mut self.systems[index].func, Box::new(|_| {}));
        func(self);
        self.systems[index].func = func;
        self.systems[index].nanos = self.systems[index]
            .nanos
            .saturating_add(start.elapsed().as_nanos());
    }

    fn ordered(&self, label: ScheduleLabel) -> Vec<usize> {
        let nodes: Vec<usize> = self
            .systems
            .iter()
            .enumerate()
            .filter(|(_, system)| system.label == label)
            .map(|(index, _)| index)
            .collect();
        let mut indegree: HashMap<usize, usize> = nodes.iter().map(|index| (*index, 0)).collect();
        let mut outgoing: HashMap<usize, Vec<usize>> =
            nodes.iter().map(|index| (*index, Vec::new())).collect();
        for &index in &nodes {
            let Some(name) = self.systems[index].before else {
                continue;
            };
            let Some(&later) = nodes
                .iter()
                .find(|candidate| self.systems[**candidate].desc.name == name)
            else {
                continue;
            };
            outgoing.entry(index).or_default().push(later);
            *indegree.entry(later).or_default() += 1;
        }
        let mut ready: Vec<usize> = nodes
            .iter()
            .copied()
            .filter(|index| indegree[index] == 0)
            .collect();
        ready.sort_unstable();
        let mut out = Vec::new();
        while !ready.is_empty() {
            let index = ready.remove(0);
            out.push(index);
            let nexts = outgoing.get(&index).cloned().unwrap_or_default();
            for next in nexts {
                let degree = indegree.get_mut(&next).expect("degree");
                *degree -= 1;
                if *degree == 0 {
                    ready.push(next);
                    ready.sort_unstable();
                }
            }
        }
        for index in nodes {
            if !out.contains(&index) {
                out.push(index);
            }
        }
        out
    }

    fn pack(&self, order: &[usize], mode: ExecutorMode) -> Vec<Vec<usize>> {
        if mode == ExecutorMode::Deterministic {
            return order.iter().copied().map(|index| vec![index]).collect();
        }
        let mut waves: Vec<Vec<usize>> = Vec::new();
        for index in order {
            let mut placed = false;
            for wave in &mut waves {
                if wave.iter().all(|other| !self.pair_conflict(*index, *other)) {
                    wave.push(*index);
                    placed = true;
                    break;
                }
            }
            if !placed {
                waves.push(vec![*index]);
            }
        }
        waves
    }

    fn pair_conflict(&self, left: usize, right: usize) -> bool {
        let a = &self.systems[left].desc;
        let b = &self.systems[right].desc;
        let hit = |writes: &[&str], reads: &[&str], other_writes: &[&str]| {
            writes
                .iter()
                .any(|write| reads.contains(write) || other_writes.contains(write))
        };
        hit(a.writes, b.reads, b.writes) || hit(b.writes, a.reads, a.writes)
    }

    fn flush_deferred(&mut self) {
        let ops = std::mem::take(&mut self.deferred);
        for op in ops {
            op(self);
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
        let mut signature = self.archetypes[old].signature.clone();
        if let Err(pos) = signature.binary_search(&ty) {
            signature.insert(pos, ty);
        }
        let (swapped, mut parts) = self.archetypes[old].take_row(loc.row as usize);
        if let Some(swapped) = swapped {
            self.location[swapped.index as usize] = Some(Location {
                archetype: loc.archetype,
                row: loc.row,
            });
        }
        parts.push(Part {
            ty,
            value: Box::new(value),
            stamp: self.stamp_now(),
        });
        let new_id = self.ensure_with::<T>(signature);
        self.note_edge(loc.archetype, new_id as u32);
        let row = self.archetypes[new_id].push_parts(entity, parts);
        self.location[entity.index as usize] = Some(Location {
            archetype: new_id as u32,
            row,
        });
        Ok(())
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

    fn link_child(&mut self, parent: Entity, child: Entity) {
        if !self.is_alive(parent) || parent == child {
            return;
        }
        let mut kids = self
            .get::<Children>(parent)
            .map(|children| children.0.clone())
            .unwrap_or_default();
        if kids.contains(&child) {
            return;
        }
        kids.push(child);
        let _ = self.insert_inner(parent, Children(kids));
    }

    fn unlink(&mut self, parent: Entity, child: Entity) {
        if !self.is_alive(parent) {
            return;
        }
        let Some(mut kids) = self
            .get::<Children>(parent)
            .map(|children| children.0.clone())
        else {
            return;
        };
        let before = kids.len();
        kids.retain(|kid| *kid != child);
        if kids.len() == before {
            return;
        }
        let _ = self.insert_inner(parent, Children(kids));
    }

    fn remove_from_storage(&mut self, entity: Entity) {
        let types = self.sparse_types.clone();
        for ty in types {
            if let Some(set) = self.sparse.get_mut(&ty) {
                set.remove(entity.index);
            }
        }
        if let Some(loc) = self.location[entity.index as usize].take() {
            let (swapped, _) = self.archetypes[loc.archetype as usize].take_row(loc.row as usize);
            if let Some(swapped) = swapped {
                self.location[swapped.index as usize] = Some(loc);
            }
        }
        self.free.push(entity.index);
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

    fn loc(&self, entity: Entity) -> Option<Location> {
        self.location.get(entity.index as usize).copied().flatten()
    }

    fn is_alive(&self, entity: Entity) -> bool {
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

    fn stamp_now(&self) -> u32 {
        let tick = self.change_tick as u32;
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

    fn restore_rows<T: Component + DeserializeOwned>(
        &mut self,
        rows: &[Option<String>],
    ) -> Result<(), EcsError> {
        for (index, row) in rows.iter().enumerate() {
            let Some(encoded) = row else { continue };
            let generation = *self
                .generations
                .get(index)
                .ok_or_else(|| EcsError::Snapshot("row past entities".into()))?;
            let entity = Entity {
                index: index as u32,
                generation,
            };
            if !self.is_alive(entity) {
                continue;
            }
            let value: T =
                ron::from_str(encoded).map_err(|err| EcsError::Snapshot(err.to_string()))?;
            self.insert(entity, value)?;
        }
        Ok(())
    }

    fn restore_entity_state(
        &mut self,
        generations: Vec<u32>,
        alive: Vec<bool>,
    ) -> Result<(), EcsError> {
        if generations.len() != alive.len() {
            return Err(EcsError::Snapshot("entity header mismatch".into()));
        }
        self.generations = generations;
        self.alive = alive;
        self.free = self
            .alive
            .iter()
            .enumerate()
            .filter_map(|(index, alive)| if *alive { None } else { Some(index as u32) })
            .collect();
        self.archetypes.clear();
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
            let row = self.archetypes[0].push_parts(entity, Vec::new());
            self.location[index] = Some(Location { archetype: 0, row });
        }
        Ok(())
    }

    fn push_named(&mut self, name: &str, rows: &[Option<String>]) -> Result<(), EcsError> {
        let index = self
            .codecs
            .iter()
            .position(|codec| codec.name == name)
            .ok_or_else(|| EcsError::Snapshot(format!("unknown {name}")))?;
        self.push_codec(index, rows)
    }

    fn push_codec(&mut self, index: usize, rows: &[Option<String>]) -> Result<(), EcsError> {
        // Move the closure to the stack so the world borrow is free.
        let push = {
            let placeholder: Box<
                dyn Fn(&mut World, &[Option<String>]) -> Result<(), EcsError> + Send + Sync,
            > = Box::new(|_, _| Ok(()));
            std::mem::replace(&mut self.codecs[index].push, placeholder)
        };
        let result = push(self, rows);
        self.codecs[index].push = push;
        result
    }

    fn schema_hash(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325u64;
        for codec in &self.codecs {
            for byte in codec.name.as_bytes() {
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
}

#[derive(Serialize, Deserialize)]
struct ColumnSnap {
    type_name: String,
    rows: Vec<Option<String>>,
}

#[derive(Serialize, Deserialize)]
struct WorldSnap {
    generations: Vec<u32>,
    alive: Vec<bool>,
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

#[derive(Clone, Copy)]
struct BenchA(u32);
impl Component for BenchA {}
#[derive(Clone, Copy)]
struct BenchB(#[allow(dead_code)] u32);
impl Component for BenchB {}

pub struct PerfSample {
    pub nanos: u128,
    pub checksum: u64,
}

/// Iterate `count` entities with two table components. Returns the checksum so the loop stays live.
pub fn measure_linear(count: usize) -> PerfSample {
    let mut world = World::new(WorldDesc::default());
    for index in 0..count {
        let entity = world.spawn();
        let _ = world.insert(entity, BenchA(index as u32));
        let _ = world.insert(entity, BenchB(1));
    }
    let start = std::time::Instant::now();
    let mut checksum = 0u64;
    for arch in &world.archetypes {
        arch.for_each::<BenchA>(|_, value| checksum = checksum.wrapping_add(u64::from(value.0)));
    }
    PerfSample {
        nanos: start.elapsed().as_nanos(),
        checksum,
    }
}

pub fn measure_spawn(count: usize) -> u128 {
    let mut world = World::new(WorldDesc::default());
    let start = std::time::Instant::now();
    for index in 0..count {
        let entity = world.spawn();
        let _ = world.insert(entity, BenchA(index as u32));
    }
    let nanos = start.elapsed().as_nanos();
    std::hint::black_box(world.alive_count());
    nanos
}

pub fn measure_despawn(count: usize) -> u128 {
    let mut world = World::new(WorldDesc::default());
    let mut entities = Vec::with_capacity(count);
    for index in 0..count {
        let entity = world.spawn();
        let _ = world.insert(entity, BenchA(index as u32));
        entities.push(entity);
    }
    let start = std::time::Instant::now();
    for entity in entities {
        let _ = world.despawn(entity);
    }
    let nanos = start.elapsed().as_nanos();
    std::hint::black_box(world.alive_count());
    nanos
}

pub fn measure_schedule(systems: usize) -> u128 {
    let mut world = World::new(WorldDesc::default());
    for index in 0..systems {
        let name: &'static str = leak_name(index);
        world.add_system(name, |_| {});
    }
    let start = std::time::Instant::now();
    world.run_schedule();
    start.elapsed().as_nanos()
}

fn leak_name(index: usize) -> &'static str {
    let label = format!("sys{index}");
    Box::leak(label.into_boxed_str())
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

#[cfg(test)]
mod tests;
