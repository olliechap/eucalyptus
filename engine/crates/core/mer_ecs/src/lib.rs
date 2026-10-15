//! Milestone 1 slice of `mer_ecs`: generational entities, typed columns, resources, and a schedule.
//!
//! This is a small table, not the archetype storage in the ECS spec. The public operations
//! spawn, insert, read, despawn, and run systems.

#![forbid(unsafe_code)]

use std::any::{Any, TypeId};
use std::collections::HashMap;

use mer_memory::MemTag;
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
        Some(Self { index: bits as u32, generation })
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
        Self { kind: WorldKind::Headless }
    }
}

struct Column {
    rows: Vec<Option<Box<dyn Any + Send + Sync>>>,
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum EcsError {
    #[error("entity {0} is not alive")]
    Dead(u64),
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
            tag: MemTag::Ecs,
        }
    }

    /// Keeps the declared layer edges live: kernel ticks, reflection, diagnostics counters.
    pub fn foundation(&self) -> (&'static str, u64) {
        let tick = mer_kernel::Tick(0);
        let _registry = mer_reflect::CVarRegistry::new();
        let metrics = mer_diagnostics::Metrics::new();
        metrics.inc("mer.ecs.worlds", 1);
        (std::any::type_name_of_val(&tick), metrics.get("mer.ecs.worlds"))
    }

    pub fn kind(&self) -> WorldKind {
        self.kind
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
            Entity { index, generation: 1 }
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
        let column = self.columns.entry(TypeId::of::<T>()).or_insert_with(|| Column {
            rows: (0..self.generations.len()).map(|_| None).collect(),
        });
        column.rows[entity.index as usize] = Some(Box::new(component));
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
        self.columns
            .get_mut(&TypeId::of::<T>())?
            .rows
            .get_mut(entity.index as usize)?
            .as_mut()?
            .downcast_mut::<T>()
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
                let entity = Entity { index: index as u32, generation: self.generations[index] };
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

    pub fn add_system(&mut self, name: &'static str, system: impl FnMut(&mut World) + Send + 'static) {
        self.systems.push((name, Box::new(system)));
    }

    pub fn run_schedule(&mut self) {
        let len = self.systems.len();
        for index in 0..len {
            let (_, system) = &mut self.systems[index];
            // Split the system out so it can borrow the world. Systems are not re-entrant.
            let mut extracted = std::mem::replace(system, Box::new(|_| {}));
            extracted(self);
            self.systems[index].1 = extracted;
        }
    }

    pub fn system_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.systems.iter().map(|(name, _)| *name)
    }

    fn is_alive(&self, entity: Entity) -> bool {
        self.alive.get(entity.index as usize).copied().unwrap_or(false)
            && self.generations.get(entity.index as usize).copied() == Some(entity.generation)
    }

    fn ensure_alive(&self, entity: Entity) -> Result<(), EcsError> {
        if self.is_alive(entity) { Ok(()) } else { Err(EcsError::Dead(entity.to_bits())) }
    }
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
        let mut world = World::new(WorldDesc { kind: WorldKind::Editor });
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
                let velocity = world.get::<Velocity>(entity).copied().unwrap_or(Velocity(0.0));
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
}
