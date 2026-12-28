//! The ground's colliders (TERR-03, feature `physics`): each leaf tile is a height field in the
//! session's `PhysicsWorld` while its cell is active.
//!
//! The collider is the surface [`crate::Terrain::sample`] reads: the tile's own quantised
//! heights, split along the same diagonal, with its holes, and with each quad's physics material
//! on every query hit. Contacts use one material for the whole tile, its heaviest layer's.
//!
//! **Off the tick thread.** Building a height field and its query tree costs in its quads, so a
//! background job on the world's [`SimJobs`] does it, as `euc_world_physics` does for cooked
//! colliders. The tick thread copies what the job needs, about 50 KB for a tile of 129 samples,
//! and inserts the prepared batch. The cell waits for the job (`staged_ready`). A pool with no
//! workers, or in one of the ordered modes, prepares on the spot, so a test, a replay or a
//! browser build has the same tick every run.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::{Resource, World};
use euc_kernel::{JobDesc, JobHandle, JobMode, JobSystem, TaskPriority};
use euc_math::WorldPos;
use euc_memory::MemTag;
use euc_physics::{
    CollisionLayer, MaterialTable, PhysicsMaterialId, PhysicsWorld, PreparedStaticBatch,
    RegionGrid, SimJobs, StaticBatchId,
};
use euc_physics_format::{
    encode, CookedShape, HeightField, PartShape, StaticBatchData, StaticBatchPart,
};
use euc_world::{CellId, GridDesc};

use crate::{HeightfieldTile, TerrainError, TerrainLayer, TerrainLayerId, MAX_TILE_LAYERS};

const PREPARE_JOB: JobDesc = JobDesc {
    name: "euc.terrain.collider",
    priority: TaskPriority::Background,
    tag: MemTag::Physics,
};

const FREE_JOB: JobDesc = JobDesc {
    name: "euc.terrain.collider_free",
    ..PREPARE_JOB
};

/// How the ground is put into physics: the physics material of each terrain layer, and the
/// collision layer and tag of every tile. Fixed when the `"terrain"` kind is registered.
#[derive(Clone, Debug, Default)]
pub struct TerrainColliders {
    materials: BTreeMap<TerrainLayerId, PhysicsMaterialId>,
    layer: CollisionLayer,
    user_tag: u32,
}

impl TerrainColliders {
    /// Every quad has the default material.
    pub fn new() -> TerrainColliders {
        TerrainColliders::default()
    }

    /// Each layer's material is the one with the lowest id whose `surface` is the layer's
    /// ([`TerrainLayer::surface`]). A layer with a surface that no material has is refused.
    ///
    /// Once any layer has a material, a tile's layer that has none gets the default one, with a
    /// warning that names it.
    pub fn from_layers(
        layers: &[TerrainLayer],
        materials: &MaterialTable,
    ) -> Result<TerrainColliders, TerrainError> {
        let mut out = TerrainColliders::new();
        for layer in layers {
            let id = (0..materials.len() as u16)
                .map(PhysicsMaterialId)
                .find(|id| materials.get(*id).surface.0 == layer.surface)
                .ok_or_else(|| TerrainError::NoSurfaceMaterial {
                    layer: layer.name.clone(),
                    surface: layer.surface,
                })?;
            out.materials.insert(layer.id, id);
        }
        Ok(out)
    }

    /// Gives one layer a material of its own: for two layers that sound alike and grip
    /// differently.
    #[must_use]
    pub fn with_material(mut self, layer: TerrainLayerId, material: PhysicsMaterialId) -> Self {
        self.materials.insert(layer, material);
        self
    }

    /// The collision layer of the ground: 0 unless set.
    #[must_use]
    pub fn on_layer(mut self, layer: CollisionLayer) -> Self {
        self.layer = layer;
        self
    }

    /// The `user_tag` of every hit on the ground: 0 unless set.
    #[must_use]
    pub fn with_user_tag(mut self, tag: u32) -> Self {
        self.user_tag = tag;
        self
    }
}

/// Which cells have their ground in the physics world. The `"terrain"` kind makes it on the
/// first activation, when it was given colliders.
#[derive(Debug, Default)]
pub struct StreamedGround {
    cells: BTreeMap<CellId, (StaticBatchId, usize)>,
    refused: u64,
}

impl Resource for StreamedGround {}

impl StreamedGround {
    /// The cells whose ground is in the physics world, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.cells.keys().copied()
    }

    /// The batch that is `cell`'s ground.
    pub fn batch(&self, cell: CellId) -> Option<StaticBatchId> {
        self.cells.get(&cell).map(|(id, _)| *id)
    }

    /// The memory of every tile's batch in the physics world
    /// ([`PreparedStaticBatch::memory_bytes`]).
    pub fn memory_bytes(&self) -> usize {
        self.cells.values().map(|(_, bytes)| bytes).sum()
    }

    /// Times physics refused a tile's batch, each logged with why. The tile is then ground to
    /// sample and draw that nothing stands on.
    pub fn refused(&self) -> u64 {
        self.refused
    }
}

/// What the job needs of a tile and its world, copied on the tick thread.
struct Source {
    /// Samples per side.
    samples: u32,
    size_m: f32,
    height_step: f32,
    heights: Vec<u16>,
    holes: Vec<u8>,
    quads: Vec<u8>,
    /// Each layer slot's material, slot 0 being the tile's heaviest layer.
    materials: [PhysicsMaterialId; MAX_TILE_LAYERS],
    /// The cell's middle, at the height of quantised height 0.
    origin: [f64; 3],
    layer: CollisionLayer,
    user_tag: u32,
    regions: Option<RegionGrid>,
    /// The physics world's origin, when it has no regions.
    world_origin: WorldPos,
}

/// Builds a tile's height field and prepares its batch: all the work that grows with the tile.
fn prepare(from: Source) -> Result<PreparedStaticBatch, String> {
    let holes = from.holes.iter().any(|byte| *byte != 0).then(|| {
        // The tile's mask and the format's have the same bit order, in bytes and in words.
        let words = from.holes.chunks(4);
        words
            .map(|b| (0..4).fold(0, |w, i| w | u32::from(*b.get(i).unwrap_or(&0)) << (8 * i)))
            .collect()
    });
    let material = |slot: u8| from.materials[usize::from(slot)].0;
    let first = material(from.quads.first().copied().unwrap_or(0));
    let (whole, materials) = if from.quads.iter().all(|slot| material(*slot) == first) {
        (first, None)
    } else {
        let quads = from.quads.iter().map(|slot| material(*slot));
        (material(0), Some(quads.collect()))
    };
    let field = HeightField {
        rows: from.samples,
        cols: from.samples,
        scale: [from.size_m, 1.0, from.size_m],
        height_min: 0.0,
        height_step: from.height_step,
        heights: from.heights,
        holes,
        materials,
    };
    let shape = encode(&CookedShape::HeightField(field), [0; 16]).map_err(|e| e.to_string())?;
    let data = StaticBatchData {
        origin: from.origin,
        shapes: vec![shape],
        parts: vec![StaticBatchPart {
            shape: PartShape::Cooked(0),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: whole,
            layer: from.layer.index(),
            user_tag: from.user_tag,
        }],
    };
    match &from.regions {
        None => PreparedStaticBatch::prepare_at(&data, from.world_origin)
            .map_err(|err| format!("no collider for the tile: {err}")),
        Some(regions) => PreparedStaticBatch::prepare(&data, Some(regions)).map_err(|err| {
            format!(
                "no collider for the tile: {err} (`physics.region_size_m` is {} m here, and must \
                 be a whole number of the world's leaf cells, counted from its corner)",
                regions.size_m
            )
        }),
    }
}

/// Where a preparing job leaves its batch.
#[derive(Default)]
struct Slot {
    result: Mutex<Option<Result<PreparedStaticBatch, String>>>,
    /// The tile was dropped: a job that has not started does nothing.
    cancelled: AtomicBool,
}

enum Batch {
    Preparing(Arc<Slot>, JobHandle),
    Ready(PreparedStaticBatch),
}

impl Batch {
    /// Takes the job's result if it has ended. `Ok(false)` while it runs.
    fn poll(&mut self) -> Result<bool, String> {
        let Batch::Preparing(slot, job) = self else {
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
        let batch = result.unwrap_or_else(|| Err("the job preparing it panicked".into()))?;
        *self = Batch::Ready(batch);
        Ok(true)
    }
}

/// The world's pool, if it runs jobs nobody waits for.
fn pool(world: &World) -> Option<&JobSystem> {
    let jobs = &world.resource::<SimJobs>()?.0;
    (jobs.worker_count() > 0 && jobs.mode() == JobMode::Normal).then_some(jobs)
}

/// Drops a batch that is not in the physics world, on a job where one can.
fn free(batch: Batch, world: &World) {
    if let Batch::Preparing(slot, _) = &batch {
        // Now, not when the job gets to it: the tile's own may be waiting in the same queue.
        slot.cancelled.store(true, Ordering::Relaxed);
    }
    if let Some(jobs) = pool(world) {
        let _ = jobs.spawn(FREE_JOB, move || drop(batch));
    }
}

/// The `"terrain"` kind's half that puts its tiles in physics.
pub(crate) struct Ground {
    colliders: TerrainColliders,
    /// Batches of tiles that are loaded and not yet active.
    staged: BTreeMap<CellId, Batch>,
    /// Batches in the physics world. The world has them too; the clone here is dropped last, on
    /// a job.
    live: BTreeMap<CellId, (StaticBatchId, PreparedStaticBatch)>,
    /// Layers without a material that were warned of.
    warned: BTreeSet<TerrainLayerId>,
}

impl std::fmt::Debug for Ground {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ground")
            .field("colliders", &self.colliders)
            .field("staged_cells", &self.staged.len())
            .field("live_cells", &self.live.len())
            .finish()
    }
}

impl Ground {
    pub(crate) fn new(colliders: TerrainColliders) -> Ground {
        Ground {
            colliders,
            staged: BTreeMap::new(),
            live: BTreeMap::new(),
            warned: BTreeSet::new(),
        }
    }

    fn materials(&mut self, tile: &HeightfieldTile) -> [PhysicsMaterialId; MAX_TILE_LAYERS] {
        let mut out = [PhysicsMaterialId::DEFAULT; MAX_TILE_LAYERS];
        for (slot, id) in out.iter_mut().zip(tile.layer_ids()) {
            if let Some(material) = self.colliders.materials.get(id) {
                *slot = *material;
            } else if !self.colliders.materials.is_empty() && self.warned.insert(*id) {
                tracing::warn!(
                    "terrain layer {} has no physics material: its ground has the default one",
                    id.0
                );
            }
        }
        out
    }

    /// Starts making `tile`'s batch, or makes it when there is no pool to do it.
    pub(crate) fn stage(
        &mut self,
        tile: &HeightfieldTile,
        grid: &GridDesc,
        world: &World,
    ) -> Result<(), String> {
        let physics = world.resource::<PhysicsWorld>().ok_or(
            "the ground has colliders here, and the world has no PhysicsWorld to put them in",
        )?;
        let cell = tile.cell();
        let middle = cell.bounds(grid).center().0;
        let source = Source {
            samples: u32::from(tile.resolution()),
            size_m: tile.size_m() as f32,
            height_step: tile.height_scale_m() as f32,
            heights: tile.heights().to_vec(),
            holes: tile.holes().to_vec(),
            quads: tile.quad_material().to_vec(),
            materials: self.materials(tile),
            origin: [middle.x, tile.height_offset_m(), middle.z],
            layer: self.colliders.layer,
            user_tag: self.colliders.user_tag,
            regions: physics.region_grid().copied(),
            world_origin: physics.origin(),
        };
        let batch = match pool(world) {
            None => Batch::Ready(prepare(source)?),
            Some(jobs) => {
                let slot = Arc::new(Slot::default());
                let to = Arc::clone(&slot);
                let job = jobs.spawn(PREPARE_JOB, move || {
                    if !to.cancelled.load(Ordering::Relaxed) {
                        let result = prepare(source);
                        *to.result.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
                    }
                });
                Batch::Preparing(slot, job)
            }
        };
        if let Some(old) = self.staged.insert(cell, batch) {
            free(old, world);
        }
        Ok(())
    }

    /// Whether the cell's batch is ready to go in. It does not block.
    pub(crate) fn poll(&mut self, cell: CellId) -> Result<bool, String> {
        self.staged.get_mut(&cell).map_or(Ok(true), Batch::poll)
    }

    /// Puts the cell's staged batch into the physics world, in place of the one it has.
    pub(crate) fn activate(&mut self, cell: CellId, world: &mut World) {
        let Some(mut batch) = self.staged.remove(&cell) else {
            return;
        };
        self.deactivate(cell, world);
        let inserted = match (batch.poll(), &batch) {
            (Ok(_), Batch::Ready(ready)) => match world.resource_mut::<PhysicsWorld>() {
                Some(physics) => physics
                    .insert_static_batch(ready)
                    .map(|id| (id, ready.clone()))
                    .map_err(|err| err.to_string()),
                None => Err("the PhysicsWorld is gone".into()),
            },
            (Err(err), _) => Err(err),
            (Ok(_), Batch::Preparing(..)) => Err("it is not prepared yet".into()),
        };
        if world.resource::<StreamedGround>().is_none() {
            world.insert_resource(StreamedGround::default());
        }
        match inserted {
            Ok((id, ready)) => {
                if let Some(ground) = world.resource_mut::<StreamedGround>() {
                    ground.cells.insert(cell, (id, ready.memory_bytes()));
                }
                self.live.insert(cell, (id, ready));
            }
            Err(err) => {
                tracing::error!("cell {cell}'s ground is not in physics: {err}");
                if let Some(ground) = world.resource_mut::<StreamedGround>() {
                    ground.refused += 1;
                }
                free(batch, world);
            }
        }
    }

    /// Takes the cell's batch out of the physics world.
    pub(crate) fn deactivate(&mut self, cell: CellId, world: &mut World) {
        let Some((id, batch)) = self.live.remove(&cell) else {
            return;
        };
        if let Some(physics) = world.resource_mut::<PhysicsWorld>()
            && let Err(err) = physics.remove_static_batch(id)
        {
            tracing::warn!("cell {cell}'s ground was already out of physics: {err}");
        }
        if let Some(ground) = world.resource_mut::<StreamedGround>() {
            ground.cells.remove(&cell);
        }
        free(Batch::Ready(batch), world);
    }

    /// Drops the batch staged for the cell.
    pub(crate) fn unstage(&mut self, cell: CellId, world: &World) {
        if let Some(batch) = self.staged.remove(&cell) {
            free(batch, world);
        }
    }
}
