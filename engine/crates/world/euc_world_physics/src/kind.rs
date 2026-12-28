//! The `"static_colliders"` payload kind.
//!
//! **Off the tick thread.** Decoding a payload and preparing its batch (shapes, compounds, the
//! query tree) costs in its colliders, so a background job on the world's
//! [`SimJobs`](euc_physics::SimJobs) does it. The kind answers
//! [`staged_ready`](CellPayloadKind::staged_ready) once the job has ended, and until then the
//! cell spawns nothing. Another job frees the batch when the cell goes. The tick thread copies the
//! payload's bytes for the job, and inserts the prepared batch: about 0.04 ms for 5,000 colliders,
//! whether or not the world has seen their shapes (PHYS-84).
//! A tick thread that waits on the same pool for something else can still be given the job to run
//! while it waits, until such a wait takes jobs by priority (KERN-11d).
//!
//! **Which tick a cell goes live on** depends on when the job ends, as it does on when the reads
//! come back. A pool with no workers, or in one of the ordered modes
//! ([`JobMode`](euc_kernel::JobMode)), prepares on the spot instead, so a test, a replay or a
//! browser build has the same tick every run.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::{Resource, World};
use euc_kernel::{JobDesc, JobHandle, JobMode, JobSystem, TaskPriority};
use euc_math::{DVec3, WorldPos};
use euc_memory::MemTag;
use euc_physics::{PhysicsWorld, PreparedStaticBatch, RegionGrid, SimJobs, StaticBatchId};
use euc_physics_format::decode_static_batch;
use euc_world::{
    Activation, CellId, CellPayloadKind, DataLayerId, GridDesc, WorldError, STATIC_COLLIDERS_KIND,
};

use crate::split::by_region;

const PREPARE_JOB: JobDesc = JobDesc {
    name: "euc.world_physics.prepare",
    priority: TaskPriority::Background,
    tag: MemTag::Physics,
};

const FREE_JOB: JobDesc = JobDesc {
    name: "euc.world_physics.free",
    ..PREPARE_JOB
};

/// The world's pool, if it runs jobs nobody waits for.
fn pool(world: &World) -> Option<&JobSystem> {
    let jobs = &world.resource::<SimJobs>()?.0;
    (jobs.worker_count() > 0 && jobs.mode() == JobMode::Normal).then_some(jobs)
}

/// Drops sets that have left the physics world. Freeing a batch costs in its colliders, so a job
/// does it where one can.
fn free(sets: Vec<ColliderSet>, world: &World) {
    // Now, not when the job gets to them: theirs may be waiting in the same queue.
    sets.iter().for_each(ColliderSet::cancel);
    if !sets.is_empty()
        && let Some(jobs) = pool(world)
    {
        let _ = jobs.spawn(FREE_JOB, move || drop(sets));
    }
}

/// What the active cells have in the physics world. [`StaticCollidersKind`] makes it on the
/// first activation.
#[derive(Debug, Default)]
pub struct StreamedColliders {
    cells: BTreeMap<CellId, CellColliders>,
    refused: u64,
}

#[derive(Debug, Default)]
struct CellColliders {
    batches: Vec<StaticBatchId>,
    bytes: usize,
}

impl Resource for StreamedColliders {}

impl StreamedColliders {
    /// The cells with colliders in the physics world, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.cells.keys().copied()
    }

    /// The batches `cell` has in the physics world, in the order they were loaded.
    pub fn batches(&self, cell: CellId) -> &[StaticBatchId] {
        self.cells.get(&cell).map_or(&[], |c| &c.batches)
    }

    /// The memory of every batch in the physics world ([`PreparedStaticBatch::memory_bytes`]).
    pub fn memory_bytes(&self) -> usize {
        self.cells.values().map(|c| c.bytes).sum()
    }

    /// Times the physics world refused a batch, each logged with why. A data layer whose
    /// colliders are all in the world already, from another layer, is refused every time the
    /// cell's layers change while both are on; anything else is a fault.
    pub fn refused(&self) -> u64 {
        self.refused
    }
}

/// Where a preparing job leaves its batches.
#[derive(Default)]
struct Slot {
    result: Mutex<Option<Result<Vec<PreparedStaticBatch>, String>>>,
    /// The payload was dropped: a job that has not started does nothing.
    cancelled: AtomicBool,
}

enum Batches {
    Preparing(Arc<Slot>, JobHandle),
    Ready(Vec<(PreparedStaticBatch, Option<StaticBatchId>)>),
}

/// One payload's colliders: a cell's base content, or one data layer's.
struct ColliderSet {
    layer: Option<DataLayerId>,
    batches: Batches,
    /// Whether the set should be in the physics world.
    active: bool,
}

impl ColliderSet {
    /// Tells a job that has not started that nobody wants its result.
    fn cancel(&self) {
        if let Batches::Preparing(slot, _) = &self.batches {
            slot.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Takes the job's result if it has ended. `Ok(false)` while it runs.
    fn poll(&mut self) -> Result<bool, String> {
        let Batches::Preparing(slot, job) = &self.batches else {
            return Ok(true);
        };
        if !job.is_done() {
            return Ok(false);
        }
        let result = slot
            .result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let batches = result.unwrap_or_else(|| Err("the job preparing them panicked".into()))?;
        self.batches = Batches::Ready(batches.into_iter().map(|b| (b, None)).collect());
        Ok(true)
    }
}

/// The `"static_colliders"` payload kind: a cell's cooked colliders (an `MPSB` static batch,
/// `euc_physics_format`) are in the world's [`PhysicsWorld`] while the cell is active, and a
/// data layer's while the layer is on. Servers load it.
///
/// Every world the cell streams into has its [`PhysicsWorld`] resource before the cell loads:
/// the batch is prepared for that world's regions ([`crate::grid_for`]) and origin. A full
/// [`PhysicsWorld::restore`] to before a cell came or went leaves the two out of step; prediction's
/// restores are of bodies, and touch no batch.
pub struct StaticCollidersKind {
    grid: GridDesc,
    destructible: bool,
    cells: BTreeMap<CellId, Vec<ColliderSet>>,
}

impl std::fmt::Debug for StaticCollidersKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaticCollidersKind")
            .field("grid", &self.grid)
            .field("destructible", &self.destructible)
            .field("staged_cells", &self.cells.len())
            .finish()
    }
}

impl StaticCollidersKind {
    /// The kind for a world laid out as `grid`.
    pub fn new(grid: GridDesc) -> StaticCollidersKind {
        StaticCollidersKind {
            grid,
            destructible: false,
            cells: BTreeMap::new(),
        }
    }

    /// Marks every batch destructible ([`PreparedStaticBatch::destructible`]), in the job, for a
    /// game that takes parts out of its cells. A server and its clients choose the same.
    #[must_use]
    pub fn destructible(mut self) -> StaticCollidersKind {
        self.destructible = true;
        self
    }

    /// Cells with staged colliders, in the physics world or not yet.
    pub fn staged_cells(&self) -> usize {
        self.cells.len()
    }

    /// Brings the physics world to what `cell` should have in it.
    fn apply(&mut self, cell: CellId, world: &mut World) {
        let sets: &mut [ColliderSet] = match self.cells.get_mut(&cell) {
            Some(sets) => sets,
            None => return,
        };
        let mut now = CellColliders::default();
        let mut refused = 0;
        if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
            // Out first: colliders two layers share are refused the second time, and go in when
            // the layer that has them leaves.
            for (_, id) in ready(sets, false) {
                if let Some(id) = id.take()
                    && let Err(err) = physics.remove_static_batch(id)
                {
                    tracing::warn!("cell {cell}'s static colliders were already gone: {err}");
                }
            }
            for (batch, id) in ready(sets, true) {
                if id.is_none() {
                    match physics.insert_static_batch(batch) {
                        Ok(new) => *id = Some(new),
                        Err(err) => {
                            refused += 1;
                            tracing::error!(
                                "physics refused cell {cell}'s static colliders: {err}"
                            );
                        }
                    }
                }
                if let Some(id) = *id {
                    now.batches.push(id);
                    now.bytes += batch.memory_bytes();
                }
            }
        }
        if world.resource::<StreamedColliders>().is_none() {
            world.insert_resource(StreamedColliders::default());
        }
        if let Some(streamed) = world.resource_mut::<StreamedColliders>() {
            streamed.refused += refused;
            if now.batches.is_empty() {
                streamed.cells.remove(&cell);
            } else {
                streamed.cells.insert(cell, now);
            }
        }
    }

    fn set_active(&mut self, cell: CellId, layer: Option<DataLayerId>, active: bool) {
        for set in self.cells.get_mut(&cell).into_iter().flatten() {
            if layer.is_none() || set.layer == layer {
                set.active = active;
            }
        }
    }
}

/// The prepared batches of the sets that are `active`, each with its place in the world.
fn ready(
    sets: &mut [ColliderSet],
    active: bool,
) -> impl Iterator<Item = &mut (PreparedStaticBatch, Option<StaticBatchId>)> {
    sets.iter_mut()
        .filter(move |set| set.active == active)
        .flat_map(|set| match &mut set.batches {
            Batches::Ready(batches) => batches.as_mut_slice(),
            Batches::Preparing(..) => &mut [],
        })
}

/// What preparing a payload needs, taken from the world on the tick thread.
#[derive(Clone, Copy)]
struct Target {
    cell: CellId,
    grid: GridDesc,
    regions: Option<RegionGrid>,
    /// The physics world's origin, when it has no regions.
    origin: WorldPos,
    destructible: bool,
}

/// Decodes and prepares a payload: all the work that grows with its colliders.
fn prepare(bytes: &[u8], to: &Target) -> Result<Vec<PreparedStaticBatch>, String> {
    let data = decode_static_batch(bytes).map_err(|err| err.to_string())?;
    let [x, y, z] = data.origin;
    let origin = WorldPos(DVec3::new(x, y, z));
    if !to.cell.bounds(&to.grid).contains_point(origin) {
        return Err("the colliders are for another cell".into());
    }
    if data.parts.is_empty() {
        return Ok(Vec::new());
    }
    let batches: Vec<PreparedStaticBatch> = match &to.regions {
        None => vec![PreparedStaticBatch::prepare_at(&data, to.origin).map_err(|e| e.to_string())?],
        Some(regions) => by_region(data, regions)?
            .iter()
            .map(|data| PreparedStaticBatch::prepare(data, Some(regions)))
            .collect::<Result<_, _>>()
            .map_err(|err| {
                // The cook keeps colliders inside the regions it is told of (PHYS-61).
                format!(
                    "{err} (physics regions are {} m here: a world cooked for another \
                     `physics.region_size_m` must be cooked again)",
                    regions.size_m
                )
            })?,
    };
    Ok(if to.destructible {
        batches.into_iter().map(|b| b.destructible()).collect()
    } else {
        batches
    })
}

impl CellPayloadKind for StaticCollidersKind {
    fn name(&self) -> &'static str {
        STATIC_COLLIDERS_KIND
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        world: &mut World,
    ) -> Result<(), WorldError> {
        let refuse = |reason: String| WorldError::PayloadDecode {
            cell,
            kind: STATIC_COLLIDERS_KIND,
            reason,
        };
        let Some(physics) = world.resource::<PhysicsWorld>() else {
            return Err(refuse(
                "the world has no PhysicsWorld to put them in".into(),
            ));
        };
        let target = Target {
            cell,
            grid: self.grid,
            regions: physics.region_grid().copied(),
            origin: physics.origin(),
            destructible: self.destructible,
        };
        let batches = match pool(world) {
            None => {
                let batches = prepare(bytes, &target).map_err(refuse)?;
                Batches::Ready(batches.into_iter().map(|b| (b, None)).collect())
            }
            Some(jobs) => {
                let slot = Arc::new(Slot::default());
                let (to, bytes) = (Arc::clone(&slot), bytes.to_vec());
                let job = jobs.spawn(PREPARE_JOB, move || {
                    if !to.cancelled.load(Ordering::Relaxed) {
                        let result = prepare(&bytes, &target);
                        *to.result.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
                    }
                });
                Batches::Preparing(slot, job)
            }
        };
        self.cells.entry(cell).or_default().push(ColliderSet {
            layer,
            batches,
            active: false,
        });
        Ok(())
    }

    fn staged_ready(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        _world: &mut World,
    ) -> Result<bool, WorldError> {
        let mut done = true;
        for set in self.cells.get_mut(&cell).into_iter().flatten() {
            if layer.is_none() || set.layer == layer {
                done &= set.poll().map_err(|reason| WorldError::PayloadDecode {
                    cell,
                    kind: STATIC_COLLIDERS_KIND,
                    reason,
                })?;
            }
        }
        Ok(done)
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        self.set_active(cell, None, true);
        self.apply(cell, world);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        self.set_active(cell, None, false);
        self.apply(cell, world);
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        // Out of the physics world already: `on_deactivate` came first for an active cell.
        free(self.cells.remove(&cell).unwrap_or_default(), world);
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(layer), true);
        self.apply(cell, world);
    }

    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(layer), false);
        self.apply(cell, world);
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        if let Some(sets) = self.cells.get_mut(&cell) {
            free(
                sets.extract_if(.., |set| set.layer == Some(layer))
                    .collect(),
                world,
            );
        }
    }
}

/// Registers the `"static_colliders"` payload kind for a world laid out as `grid`.
pub fn register_static_colliders(
    activation: &mut Activation,
    grid: GridDesc,
) -> Result<(), WorldError> {
    activation.register_payload_kind(Box::new(StaticCollidersKind::new(grid)))
}
