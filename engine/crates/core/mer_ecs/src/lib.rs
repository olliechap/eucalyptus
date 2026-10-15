//! Milestone 1 slice of `mer_ecs`: generational entities, typed columns, resources, and a schedule.
//!
//! This is a small table, not the archetype storage in the ECS spec. The public operations
//! spawn, insert, read, despawn, and run systems.

#![forbid(unsafe_code)]

use std::any::{Any, TypeId};
use std::collections::HashMap;

use mer_memory::MemTag;
use serde::de::DeserializeOwned;
use serde::Serialize;
use thiserror::Error;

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

pub trait Component: Send + Sync + 'static {}
pub trait Resource: Send + Sync + 'static {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldKind {
    Editor,
    Headless,
}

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

struct Column {
    rows: Vec<Option<Box<dyn Any + Send + Sync>>>,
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

type SystemFn = Box<dyn FnMut(&mut World) + Send>;

pub struct World {
    kind: WorldKind,
    generations: Vec<u32>,
    alive: Vec<bool>,
    free: Vec<u32>,
    columns: HashMap<TypeId, Column>,
    resources: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    systems: Vec<(&'static str, SystemFn)>,
    access: Vec<SystemDesc>,
    deferred: Vec<Box<dyn FnOnce(&mut World) + Send>>,
    change_tick: u64,
    changes: HashMap<TypeId, Vec<u64>>,
    tag: MemTag,
}

impl World {
    pub fn new(desc: WorldDesc) -> Self {
        Self {
            kind: desc.kind,
            generations: Vec::new(),
            alive: Vec::new(),
            free: Vec::new(),
            columns: HashMap::new(),
            resources: HashMap::new(),
            systems: Vec::new(),
            access: Vec::new(),
            deferred: Vec::new(),
            change_tick: 1,
            changes: HashMap::new(),
            tag: MemTag::Ecs,
        }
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

    pub fn alive_count(&self) -> usize {
        self.alive.iter().filter(|alive| **alive).count()
    }

    pub fn tag(&self) -> MemTag {
        self.tag
    }

    pub fn spawn(&mut self) -> Entity {
        if let Some(index) = self.free.pop() {
            let generation = self.generations[index as usize].wrapping_add(1).max(1);
            self.generations[index as usize] = generation;
            self.alive[index as usize] = true;
            Entity { index, generation }
        } else {
            let index = self.generations.len() as u32;
            self.generations.push(1);
            self.alive.push(true);
            for column in self.columns.values_mut() {
                column.rows.push(None);
            }
            for rows in self.changes.values_mut() {
                rows.push(0);
            }
            Entity {
                index,
                generation: 1,
            }
        }
    }

    pub fn despawn(&mut self, entity: Entity) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        self.alive[entity.index as usize] = false;
        for column in self.columns.values_mut() {
            if let Some(row) = column.rows.get_mut(entity.index as usize) {
                *row = None;
            }
        }
        self.free.push(entity.index);
        Ok(())
    }

    pub fn insert<T: Component>(&mut self, entity: Entity, component: T) -> Result<(), EcsError> {
        self.ensure_alive(entity)?;
        let column = self
            .columns
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Column {
                rows: (0..self.generations.len()).map(|_| None).collect(),
            });
        column.rows[entity.index as usize] = Some(Box::new(component));
        self.mark_changed::<T>(entity);
        Ok(())
    }

    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        if !self.is_alive(entity) {
            return None;
        }
        self.columns
            .get(&TypeId::of::<T>())?
            .rows
            .get(entity.index as usize)?
            .as_ref()?
            .downcast_ref::<T>()
    }

    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<&mut T> {
        if !self.is_alive(entity) {
            return None;
        }
        self.mark_changed::<T>(entity);
        self.columns
            .get_mut(&TypeId::of::<T>())?
            .rows
            .get_mut(entity.index as usize)?
            .as_mut()?
            .downcast_mut::<T>()
    }

    pub fn change_tick(&self) -> u64 {
        self.change_tick
    }

    pub fn changed<T: Component>(&self, entity: Entity, since: u64) -> bool {
        self.changes
            .get(&TypeId::of::<T>())
            .and_then(|rows| rows.get(entity.index as usize))
            .copied()
            .unwrap_or(0)
            > since
    }

    pub fn defer(&mut self, op: impl FnOnce(&mut World) + Send + 'static) {
        self.deferred.push(Box::new(op));
    }

    pub fn entities_with<T: Component>(&self) -> Vec<Entity> {
        let Some(column) = self.columns.get(&TypeId::of::<T>()) else {
            return Vec::new();
        };
        column
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                if row.is_none() {
                    return None;
                }
                let entity = Entity {
                    index: index as u32,
                    generation: self.generations[index],
                };
                self.is_alive(entity).then_some(entity)
            })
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
        self.access.push(desc);
        self.systems.push((desc.name, Box::new(system)));
    }

    pub fn conflicts(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        for (index, left) in self.access.iter().enumerate() {
            for right in self.access.iter().skip(index + 1) {
                let overlap = left
                    .writes
                    .iter()
                    .any(|write| right.reads.contains(write) || right.writes.contains(write))
                    || right
                        .writes
                        .iter()
                        .any(|write| left.reads.contains(write) || left.writes.contains(write));
                if overlap {
                    out.push((left.name, right.name));
                }
            }
        }
        out
    }

    pub fn run_schedule(&mut self) {
        self.change_tick = self.change_tick.saturating_add(1);
        let len = self.systems.len();
        for index in 0..len {
            let (_, system) = &mut self.systems[index];
            // Split the system out so it can borrow the world. Systems are not re-entrant.
            let mut extracted = std::mem::replace(system, Box::new(|_| {}));
            extracted(self);
            self.systems[index].1 = extracted;
        }
        self.flush_deferred();
    }

    /// Deterministic schedule. The job system is the executor hook; order stays the registration order.
    pub fn run_schedule_deterministic(&mut self, jobs: &mer_kernel::JobSystem) {
        let _ = jobs.worker_count();
        self.run_schedule();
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
        let snap = EntitySnap {
            generations: self.generations.clone(),
            alive: self.alive.clone(),
        };
        ron::to_string(&snap).map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    pub fn restore_entities(&mut self, text: &str) -> Result<(), EcsError> {
        let snap: EntitySnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        self.generations = snap.generations;
        self.alive = snap.alive;
        self.free = self
            .alive
            .iter()
            .enumerate()
            .filter_map(|(index, alive)| if *alive { None } else { Some(index as u32) })
            .collect();
        self.columns.clear();
        self.changes.clear();
        Ok(())
    }

    pub fn snapshot_column<T: Component + Serialize>(
        &self,
        type_name: &str,
    ) -> Result<String, EcsError> {
        let rows = match self.columns.get(&TypeId::of::<T>()) {
            Some(column) => column
                .rows
                .iter()
                .map(|row| {
                    row.as_ref()
                        .and_then(|value| value.downcast_ref::<T>())
                        .map(|value| ron::to_string(value).unwrap_or_default())
                })
                .collect(),
            None => Vec::new(),
        };
        ron::to_string(&ColumnSnap {
            type_name: type_name.to_string(),
            rows,
        })
        .map_err(|err| EcsError::Snapshot(err.to_string()))
    }

    pub fn restore_column<T: Component + DeserializeOwned>(
        &mut self,
        text: &str,
    ) -> Result<(), EcsError> {
        let snap: ColumnSnap =
            ron::from_str(text).map_err(|err| EcsError::Snapshot(err.to_string()))?;
        for (index, row) in snap.rows.into_iter().enumerate() {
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
                ron::from_str(&encoded).map_err(|err| EcsError::Snapshot(err.to_string()))?;
            self.insert(entity, value)?;
        }
        Ok(())
    }

    pub fn system_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.systems.iter().map(|(name, _)| *name)
    }

    fn flush_deferred(&mut self) {
        let ops = std::mem::take(&mut self.deferred);
        for op in ops {
            op(self);
        }
    }

    fn mark_changed<T: Component>(&mut self, entity: Entity) {
        let len = self.generations.len();
        let rows = self
            .changes
            .entry(TypeId::of::<T>())
            .or_insert_with(|| vec![0; len]);
        if rows.len() < len {
            rows.resize(len, 0);
        }
        if let Some(slot) = rows.get_mut(entity.index as usize) {
            *slot = self.change_tick.max(1);
        }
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
}

#[derive(Serialize, serde::Deserialize)]
struct EntitySnap {
    generations: Vec<u32>,
    alive: Vec<bool>,
}

#[derive(Serialize, serde::Deserialize)]
struct ColumnSnap {
    type_name: String,
    rows: Vec<Option<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Position(f32);
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Velocity(f32);
    impl Component for Position {}
    impl Component for Velocity {}

    struct Step(u32);
    impl Resource for Step {}

    #[test]
    fn spawn_insert_query_and_despawn() {
        let mut world = World::new(WorldDesc {
            kind: WorldKind::Editor,
        });
        let entity = world.spawn();
        world.insert(entity, Position(1.0)).unwrap();
        world.insert(entity, Velocity(0.5)).unwrap();
        assert_eq!(world.get::<Position>(entity).copied(), Some(Position(1.0)));
        world.despawn(entity).unwrap();
        assert!(world.get::<Position>(entity).is_none());
        assert!(world.insert(entity, Position(0.0)).is_err());
        let reused = world.spawn();
        assert_ne!(reused.generation(), entity.generation());
        assert!(Entity::from_bits(entity.to_bits()).is_some());
    }

    #[test]
    fn schedule_moves_positions() {
        let mut world = World::new(WorldDesc::default());
        let entity = world.spawn();
        world.insert(entity, Position(0.0)).unwrap();
        world.insert(entity, Velocity(2.0)).unwrap();
        world.insert_resource(Step(0));
        world.add_system("move", |world| {
            let entities = world.entities_with::<Velocity>();
            for entity in entities {
                let velocity = world
                    .get::<Velocity>(entity)
                    .copied()
                    .unwrap_or(Velocity(0.0));
                if let Some(position) = world.get_mut::<Position>(entity) {
                    position.0 += velocity.0;
                }
            }
            if let Some(step) = world.resource_mut::<Step>() {
                step.0 += 1;
            }
        });
        world.run_schedule();
        assert_eq!(world.get::<Position>(entity).copied(), Some(Position(2.0)));
        assert_eq!(world.resource::<Step>().map(|step| step.0), Some(1));
        assert_eq!(world.system_names().collect::<Vec<_>>(), vec!["move"]);
    }

    #[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Hit(i32);
    impl Component for Hit {}

    #[test]
    fn commands_changes_conflicts_and_snapshots() {
        let mut world = World::new(WorldDesc::default());
        let entity = world.spawn();
        world.insert(entity, Hit(1)).unwrap();
        assert!(world.changed::<Hit>(entity, 0));
        world.add_system_with(
            SystemDesc {
                name: "spawn",
                reads: &[],
                writes: &["Hit"],
            },
            |world| {
                world.defer(|world| {
                    let _ = world.spawn();
                })
            },
        );
        world.add_system_with(
            SystemDesc {
                name: "read",
                reads: &["Hit"],
                writes: &[],
            },
            |_| {},
        );
        assert_eq!(world.conflicts(), vec![("spawn", "read")]);
        world.run_schedule();
        assert_eq!(world.entities_with::<Hit>().len(), 1);
        let column = world.snapshot_column::<Hit>("Hit").unwrap();
        let entities = world.snapshot_entities().unwrap();
        let mut fresh = World::new(WorldDesc::default());
        fresh.restore_entities(&entities).unwrap();
        fresh.restore_column::<Hit>(&column).unwrap();
        let restored = fresh.entities_with::<Hit>();
        assert_eq!(fresh.get::<Hit>(restored[0]).copied(), Some(Hit(1)));
        let jobs = mer_kernel::JobSystem::new(0);
        world.map_parallel(&jobs, true, |hit: Hit| Hit(hit.0 + 1));
        assert_eq!(world.get::<Hit>(entity).copied(), Some(Hit(2)));
    }
}
