//! Deltas that are shared, and a capture in two parts (GAME-83): what a save costs the tick
//! does not grow with every cell that ever changed.
//!
//! [`Activation::read_deltas`] is the part that needs the world: a pointer for each stored
//! delta, and the values of the entities that are live. [`DeltaRead::finish`] compares them with
//! what activation wrote, on whatever thread it is called.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

use euc_ecs::{EntityGuid, ValueReader, World};
use euc_reflect::{Patch, Value};

use super::{
    cell_delta_migrations, replace_root, Activation, CellDelta, CellDeltas, PersistCounters,
    PersistShared, TrackedSet,
};
use crate::{CellId, WorldError, WorldPartition};

/// A cell's delta that is shared and not copied, with its bytes once somebody has asked for them.
#[derive(Clone, Debug, Default)]
pub struct SharedDelta(Arc<Shared>);

#[derive(Debug, Default)]
struct Shared {
    delta: CellDelta,
    /// [`CellDelta::encode`] of `delta`.
    bytes: OnceLock<Vec<u8>>,
}

/// Only [`SharedDelta::make_mut`] makes a copy, to change it: the bytes stay behind.
impl Clone for Shared {
    fn clone(&self) -> Self {
        Self {
            delta: self.delta.clone(),
            bytes: OnceLock::new(),
        }
    }
}

impl SharedDelta {
    pub fn new(delta: CellDelta) -> Self {
        Self(Arc::new(Shared {
            delta,
            bytes: OnceLock::new(),
        }))
    }

    /// [`CellDelta::decode`], keeping `bytes` when they are this build's encoding of the delta.
    pub fn decode(bytes: &[u8]) -> Result<Self, WorldError> {
        let (delta, current) = CellDelta::decode_checked(bytes, &cell_delta_migrations())?;
        let shared = Self::new(delta);
        if current {
            let _ = shared.0.bytes.set(bytes.to_vec());
        }
        Ok(shared)
    }

    /// The delta's encoding ([`CellDelta::encode`]), made the first time. A failure is not kept.
    pub fn encoded(&self) -> Result<&[u8], WorldError> {
        if let Some(bytes) = self.0.bytes.get() {
            return Ok(bytes);
        }
        let bytes = self.0.delta.encode()?;
        Ok(self.0.bytes.get_or_init(|| bytes))
    }

    /// Whether the bytes are there already.
    pub fn is_encoded(&self) -> bool {
        self.0.bytes.get().is_some()
    }

    /// The only way to change the delta. It is this holder's own from here on, and its bytes are
    /// forgotten: whoever else shares it keeps what it had.
    pub(super) fn make_mut(&mut self) -> &mut CellDelta {
        let shared = Arc::make_mut(&mut self.0);
        shared.bytes = OnceLock::new();
        &mut shared.delta
    }

    pub(super) fn into_delta(self) -> CellDelta {
        Arc::unwrap_or_clone(self.0).delta
    }
}

impl Deref for SharedDelta {
    type Target = CellDelta;

    fn deref(&self) -> &CellDelta {
        &self.0.delta
    }
}

/// Compares the deltas: whether the bytes are there does not matter.
impl PartialEq for SharedDelta {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.delta == other.0.delta
    }
}

/// What an entity has now for a component of its baseline.
#[derive(Debug)]
pub(super) enum Now {
    Value(Value),
    /// The game took the component away.
    Gone,
    /// The world cannot say: the name is unknown to it, or ambiguous.
    Unreadable,
}

/// One followed entity as the world has it, not yet compared with anything.
#[derive(Debug)]
pub(super) enum EntityRead {
    Dead {
        adopted: bool,
    },
    /// The components of an entity the cell did not author.
    Adopted(BTreeMap<String, Value>),
    Authored {
        baseline: Arc<BTreeMap<String, Vec<u8>>>,
        /// One for each of `baseline`, in its order.
        now: Vec<Now>,
        /// The components saved on every entity that are not in the baseline.
        always: Vec<(String, Value)>,
    },
}

/// The components of `world` that a read has asked for, each found by name once.
pub(super) struct Readers<'w> {
    world: &'w World,
    /// `None` for a name the world cannot read: unknown, or ambiguous.
    by_name: BTreeMap<String, Option<ValueReader<'w>>>,
    /// Every reflected component that is saved, for the entities a cell did not author.
    all: Option<Vec<(&'static str, ValueReader<'w>)>>,
}

impl<'w> Readers<'w> {
    pub(super) fn new(world: &'w World) -> Self {
        Self {
            world,
            by_name: BTreeMap::new(),
            all: None,
        }
    }

    fn get(&mut self, name: &str) -> Option<ValueReader<'w>> {
        if let Some(reader) = self.by_name.get(name) {
            return *reader;
        }
        let reader = self.world.value_reader(name).ok();
        self.by_name.insert(name.to_string(), reader);
        reader
    }

    fn all(&mut self, shared: &PersistShared) -> &[(&'static str, ValueReader<'w>)] {
        let world = self.world;
        self.all.get_or_insert_with(|| {
            let names = world.reflected_names();
            let saved = names.filter(|path| !shared.never.contains(*path));
            saved
                .filter_map(|path| Some((path, world.value_reader(path).ok()?)))
                .collect()
        })
    }
}

impl TrackedSet {
    /// Reads `guid`'s entity as it is now. `None` when it is not followed. The only part of a
    /// capture that needs the world.
    pub(super) fn read(
        &self,
        shared: &PersistShared,
        readers: &mut Readers<'_>,
        guid: u64,
    ) -> Option<EntityRead> {
        let tracked = self.by_guid.get(&guid)?;
        let entity = tracked.entity;
        if !readers.world.is_alive(entity) {
            return Some(EntityRead::Dead {
                adopted: tracked.adopted,
            });
        }
        if tracked.adopted {
            let mut values = BTreeMap::new();
            for (path, reader) in readers.all(shared) {
                if let Some(value) = reader.read(entity) {
                    values.insert(path.to_string(), value);
                }
            }
            return Some(EntityRead::Adopted(values));
        }
        let now = tracked
            .baseline
            .keys()
            .map(|path| match readers.get(path) {
                Some(reader) => reader.read(entity).map_or(Now::Gone, Now::Value),
                None => Now::Unreadable,
            })
            .collect();
        let mut always = Vec::new();
        for path in &shared.always {
            if tracked.baseline.contains_key(path) || shared.never.contains(path) {
                continue;
            }
            let reader = readers.get(path);
            if let Some(value) = reader.and_then(|reader| reader.read(entity)) {
                always.push((path.clone(), value));
            }
        }
        Some(EntityRead::Authored {
            baseline: Arc::clone(&tracked.baseline),
            now,
            always,
        })
    }
}

impl EntityRead {
    /// Puts what was read of the entity `id` into `delta`: its patches against the baseline, or
    /// its full components when it was adopted. An entity that was no longer alive is recorded as
    /// removed.
    pub(super) fn apply(
        self,
        id: EntityGuid,
        delta: &mut CellDelta,
        counters: &mut PersistCounters,
    ) {
        let (baseline, now, always) = match self {
            Self::Dead { adopted } => {
                delta.changed.remove(&id);
                delta.removed_components.remove(&id);
                if adopted {
                    // It was never authored here, so there is nothing to keep from coming back.
                    delta.added.remove(&id);
                } else {
                    delta.removed.insert(id);
                    counters.removals_recorded += 1;
                }
                return;
            }
            Self::Adopted(values) => {
                counters.entities_captured += 1;
                delta.added.insert(id, values);
                return;
            }
            Self::Authored {
                baseline,
                now,
                always,
            } => (baseline, now, always),
        };
        counters.entities_captured += 1;
        let mut patches = BTreeMap::new();
        // A removal of a component activation has since taken away too (a layer that added
        // it went) cannot be seen now: it is kept, for when the layer brings it back.
        let mut removed: BTreeSet<String> = delta
            .removed_components
            .get(&id)
            .map(|kept| {
                kept.iter()
                    .filter(|path| !baseline.contains_key(*path))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for ((path, before), now) in baseline.iter().zip(now) {
            // A component the game removed is recorded by path and taken away again on load
            // (WPART-36).
            let now = match now {
                Now::Value(now) => now,
                Now::Gone => {
                    removed.insert(path.clone());
                    continue;
                }
                Now::Unreadable => continue,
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
        for (path, now) in always {
            patches.insert(path, replace_root(now));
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
    }
}

#[derive(Debug)]
struct LiveRead {
    cell: CellId,
    /// What the cell was loaded with, and what has left it since.
    delta: SharedDelta,
    /// Ascending by guid.
    entities: Vec<(EntityGuid, EntityRead)>,
}

/// Every cell's delta as of one tick ([`Activation::read_deltas`]), read but not yet compared.
/// What the world does later is not in it. Owned and `Send`: finish it anywhere.
#[derive(Debug)]
pub struct DeltaRead {
    stored: CellDeltas,
    live: Vec<LiveRead>,
}

impl DeltaRead {
    /// What [`Activation::capture_deltas`] gives.
    pub fn finish(self) -> CellDeltas {
        let mut out = self.stored;
        for LiveRead {
            cell,
            mut delta,
            entities,
        } in self.live
        {
            if !entities.is_empty() {
                let delta = delta.make_mut();
                // A capture is a read: its work is not counted.
                let mut counters = PersistCounters::default();
                for (id, read) in entities {
                    read.apply(id, delta, &mut counters);
                }
            }
            out.set_shared(cell, delta);
        }
        out
    }
}

impl Activation {
    /// The part of [`Self::capture_deltas`] that needs the world: a pointer for each cell that is
    /// not live, and the values of every entity a live cell follows. The rest, which is most of
    /// the work, is [`DeltaRead::finish`].
    pub fn read_deltas(&self, world: &World) -> DeltaRead {
        let mut live = Vec::new();
        let mut readers = Readers::new(world);
        if self.persist.enabled {
            for (cell, state) in &self.cells {
                let persist = &state.persist;
                let guids = persist.tracked.by_guid.keys();
                let entities = guids.filter_map(|guid| {
                    let read = persist.tracked.read(&self.persist, &mut readers, *guid)?;
                    Some((EntityGuid(*guid), read))
                });
                live.push(LiveRead {
                    cell: *cell,
                    delta: persist.delta.clone(),
                    entities: entities.collect(),
                });
            }
        }
        DeltaRead {
            stored: self.persist.store.clone(),
            live,
        }
    }
}

impl<B: AsRef<[u8]>> WorldPartition<B> {
    /// [`Activation::read_deltas`].
    pub fn read_deltas(&self, world: &World) -> DeltaRead {
        self.activation.read_deltas(world)
    }
}
