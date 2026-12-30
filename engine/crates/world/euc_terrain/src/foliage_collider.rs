//! Trees and rocks in physics (TERR-44, feature `physics`): while a cell is active, each of its
//! instances whose type has a shape is a part of one static batch in the session's
//! `PhysicsWorld`, where it is drawn, at its scale and turn.
//!
//! **The game gives the shapes**, when it registers the `"foliage"` kind. A cooked list says
//! where a tree is and of which type; how a type is drawn and collides is the game's, so a
//! thicker trunk cooks nothing again.
//!
//! **The batch is always the whole cooked list.** What was removed is taken out after it goes in
//! ([`take_out`]). A batch's handles come from its content, so made from what still stands it
//! would have other handles for who joins late than for who saw the tree fall.
//!
//! **Off the tick thread**, as the ground is: the tick thread copies the instances that are
//! solid, and a job makes the batch.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Resource, World};
use euc_kernel::{JobDesc, TaskPriority};
use euc_math::{Vec3, WorldPos};
use euc_memory::MemTag;
use euc_physics::{
    BodyHandle, CollisionLayer, CookedShapeRef, PhysicsMaterialId, PhysicsWorld,
    PreparedStaticBatch, RegionGrid, StaticBatchId,
};
use euc_physics_format::{
    self as format, ConvexHull, CookedShape, DecodeLimits, PartShape, StaticBatchData,
    StaticBatchPart,
};
use euc_world::{CellId, GridDesc};

use crate::foliage::{encode_scale, FoliageInstance, FoliageInstances};
use crate::prepare::{free, no_collider, Batch, Prepare};
use crate::{
    CollisionClass, FoliageInstanceId, FoliageTier, FoliageType, TerrainError, MAX_FOLIAGE_SCALE,
    MIN_FOLIAGE_SCALE,
};

const PREPARE_JOB: JobDesc = JobDesc {
    name: "euc.terrain.foliage_collider",
    priority: TaskPriority::Background,
    tag: MemTag::Physics,
};

/// The solid part of one foliage type, at scale 1, in the instance's own frame: its foot at the
/// origin, y up.
#[derive(Clone, Debug, PartialEq)]
pub enum FoliageShape {
    /// A capsule from the foot up to `height_m`. Its lower round end is under the ground, so
    /// that nothing catches on it and a slope shows no gap.
    Trunk { radius_m: f32, height_m: f32 },
    /// A ball whose middle is `middle_m` above the foot: a cheap rock.
    Ball { radius_m: f32, middle_m: f32 },
    /// A convex hull.
    Hull(Arc<ConvexHull>),
}

fn bad(why: impl Into<String>) -> TerrainError {
    TerrainError::BadFoliageCollider(why.into())
}

impl FoliageShape {
    /// The hull in a cooked `.mphys`. Refuses every other kind of shape.
    pub fn hull(mphys: &[u8]) -> Result<FoliageShape, TerrainError> {
        match format::decode(mphys, &DecodeLimits::default()) {
            Ok((_, CookedShape::Convex(hull))) => Ok(FoliageShape::Hull(Arc::new(hull))),
            Ok(_) => Err(bad("the cooked shape is not one convex hull")),
            Err(err) => Err(bad(format!("the cooked shape does not decode: {err}"))),
        }
    }

    /// Why no instance can have this shape, if none can.
    fn problem(&self) -> Option<String> {
        // At every scale an instance can have.
        let is_size = |v: f32| v * MIN_FOLIAGE_SCALE > 0.0 && (v * MAX_FOLIAGE_SCALE).is_finite();
        match self {
            FoliageShape::Trunk { radius_m, height_m } => {
                if !is_size(*radius_m) || !is_size(*height_m) {
                    return Some("a trunk's radius and height are finite and above 0".into());
                }
                (!is_size(*height_m - *radius_m))
                    .then(|| "a trunk is taller than its radius".into())
            }
            FoliageShape::Ball { radius_m, middle_m } => {
                if !is_size(*radius_m) {
                    return Some("a ball's radius is finite and above 0".into());
                }
                (*middle_m != 0.0 && !is_size(*middle_m))
                    .then(|| "a ball's middle is finite and not under the foot".into())
            }
            FoliageShape::Hull(hull) => scaled_hull(hull, 1.0).err(),
        }
    }
}

/// `hull` with each point times `scale`, as a `.mphys` that the decoder takes.
fn scaled_hull(hull: &ConvexHull, scale: f32) -> Result<Vec<u8>, String> {
    let shape = CookedShape::Convex(ConvexHull {
        vertices: (hull.vertices.iter())
            .map(|p| p.map(|v| v * scale))
            .collect(),
        triangles: hull.triangles.clone(),
    });
    let bytes = format::encode(&shape, [0; 16]).map_err(|err| err.to_string())?;
    CookedShapeRef::decode(&bytes).map_err(|err| err.to_string())?;
    Ok(bytes)
}

/// Which foliage types are solid, and how. Fixed when the `"foliage"` kind is registered.
///
/// ```
/// use euc_physics::PhysicsMaterialId;
/// use euc_terrain::{FoliageColliders, FoliageShape, FoliageTier, FoliageType, TerrainColliders};
///
/// const PINE: u16 = 0;
/// const BOULDER: u16 = 1;
/// let types = [
///     FoliageType::new(PINE, "pine", FoliageTier::Persistent, 3.0),
///     FoliageType::new(BOULDER, "boulder", FoliageTier::Persistent, 6.0),
/// ];
/// let trunk = FoliageShape::Trunk { radius_m: 0.3, height_m: 9.0 };
/// let rock = FoliageShape::Ball { radius_m: 0.9, middle_m: 0.4 };
/// let trees = FoliageColliders::new()
///     .with_shape(PINE, trunk, PhysicsMaterialId::DEFAULT)?
///     .with_shape(BOULDER, rock, PhysicsMaterialId::DEFAULT)?;
/// // Every solid type has a shape, and no other type has one.
/// trees.check(&types)?;
/// let colliders = TerrainColliders::new().with_foliage(trees);
/// # let _ = colliders;
/// # Ok::<(), euc_terrain::TerrainError>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct FoliageColliders {
    shapes: BTreeMap<u16, (FoliageShape, PhysicsMaterialId)>,
    layer: CollisionLayer,
    user_tag: u32,
}

impl FoliageColliders {
    /// Nothing is solid.
    pub fn new() -> FoliageColliders {
        FoliageColliders::default()
    }

    /// Gives the type `id` ([`FoliageType::id`]) a shape. Refuses a shape that cannot be, and a
    /// type that has one.
    pub fn with_shape(
        mut self,
        id: u16,
        shape: FoliageShape,
        material: PhysicsMaterialId,
    ) -> Result<Self, TerrainError> {
        if let Some(why) = shape.problem() {
            return Err(bad(format!("type {id}: {why}")));
        }
        if self.shapes.insert(id, (shape, material)).is_some() {
            return Err(bad(format!("type {id} has a shape already")));
        }
        Ok(self)
    }

    /// The shape of the type `id`, if it is solid.
    pub(crate) fn shape(&self, id: u16) -> Option<&FoliageShape> {
        self.shapes.get(&id).map(|(shape, _)| shape)
    }

    /// The collision layer of all of them: 0 unless set.
    #[must_use]
    pub fn on_layer(mut self, layer: CollisionLayer) -> Self {
        self.layer = layer;
        self
    }

    /// The `user_tag` of every hit on them: 0 unless set.
    #[must_use]
    pub fn with_user_tag(mut self, tag: u32) -> Self {
        self.user_tag = tag;
        self
    }

    /// Holds the shapes against the world's types, and names the type that is wrong: a solid
    /// tree or rock without a shape, a shape for a type that is not one, or a hull that is over
    /// physics' largest at the top of the type's scale range. Call it in a test or at the start;
    /// nothing does it for you, and a type without a shape is not solid.
    pub fn check(&self, types: &[FoliageType]) -> Result<(), TerrainError> {
        for id in self.shapes.keys() {
            if !types.iter().any(|t| t.id == *id) {
                return Err(bad(format!("there is no type {id}, and it has a shape")));
            }
        }
        for t in types {
            let is_solid =
                t.tier == FoliageTier::Persistent && t.collision == CollisionClass::Solid;
            match self.shapes.get(&t.id) {
                None if is_solid => {
                    return Err(bad(format!("{:?} is solid and has no shape", t.name)));
                }
                Some(_) if !is_solid => {
                    return Err(bad(format!(
                        "{:?} has a shape, and is not a solid type of the persistent tier",
                        t.name
                    )));
                }
                Some((FoliageShape::Hull(hull), _)) => {
                    let top = scale_of(encode_scale(t.scale_range.1));
                    let points = hull.vertices.iter().map(|p| p.map(|v| v * top));
                    format::check_hull(points, None)
                        .map_err(|err| bad(format!("{:?} at scale {top}: {err}", t.name)))?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn scale_of(code: u8) -> f32 {
    let mut instance = FoliageInstance::new(0, [0.0; 3], euc_math::Quat::IDENTITY, 1.0);
    instance.scale_code = code;
    instance.scale()
}

/// What the job needs, copied on the tick thread.
struct Source {
    colliders: Arc<FoliageColliders>,
    /// The solid instances, each with its index in the cell's list, ascending.
    solid: Vec<(u32, FoliageInstance)>,
    cell: CellId,
    /// The cell's middle at height 0, which an instance's offset counts from.
    origin: WorldPos,
    regions: Option<RegionGrid>,
    /// The physics world's origin, when it has no regions.
    world_origin: WorldPos,
}

/// What the job makes.
struct Made {
    /// `None` when every instance was left out.
    batch: Option<Result<PreparedStaticBatch, String>>,
    /// Each part's index in the cell's list, ascending.
    parts: Vec<u32>,
    /// Instances left out, each logged.
    left_out: u64,
}

/// The cell's batch as data, each part's index in the list, and how many were left out.
fn parts_of(from: &Source) -> (StaticBatchData, Vec<u32>, u64) {
    let origin = from.origin.0;
    let mut data = StaticBatchData {
        origin: [origin.x, origin.y, origin.z],
        shapes: Vec::new(),
        parts: Vec::with_capacity(from.solid.len()),
    };
    let mut indices = Vec::with_capacity(from.solid.len());
    let mut left_out = 0;
    // The place in `data.shapes` of each hull, by type and scale code.
    let mut hulls: BTreeMap<(u16, u8), Option<u32>> = BTreeMap::new();
    for (index, tree) in &from.solid {
        let Some((shape, material)) = from.colliders.shapes.get(&tree.type_index) else {
            continue;
        };
        let scale = tree.scale();
        // The shape, and how far up the instance's own axis its middle is.
        let (shape, up) = match shape {
            FoliageShape::Trunk { radius_m, height_m } => {
                let half_height = (height_m - radius_m) * scale / 2.0;
                let radius = radius_m * scale;
                let capsule = PartShape::Capsule {
                    half_height,
                    radius,
                };
                (capsule, half_height)
            }
            FoliageShape::Ball { radius_m, middle_m } => {
                (PartShape::Ball(radius_m * scale), middle_m * scale)
            }
            FoliageShape::Hull(hull) => {
                let place = hulls
                    .entry((tree.type_index, tree.scale_code))
                    .or_insert_with(|| match hull_that_fits(hull, scale) {
                        Ok(bytes) => {
                            data.shapes.push(bytes);
                            Some(data.shapes.len() as u32 - 1)
                        }
                        Err(why) => {
                            tracing::error!(
                                "cell {}: instances of foliage type {} at scale {scale} are not \
                                 solid, instance {index} the first of them: {why}",
                                from.cell,
                                tree.type_index
                            );
                            None
                        }
                    });
                let Some(place) = place else {
                    left_out += 1;
                    continue;
                };
                (PartShape::Cooked(*place), 0.0)
            }
        };
        let turn = tree.rotation();
        let at = tree.position() + turn.rotate(Vec3::new(0.0, up, 0.0));
        data.parts.push(StaticBatchPart {
            shape,
            translation: [at.x, at.y, at.z],
            rotation: [turn.x, turn.y, turn.z, turn.w],
            material: material.0,
            layer: from.colliders.layer.index(),
            user_tag: from.colliders.user_tag,
        });
        indices.push(*index);
    }
    (data, indices, left_out)
}

/// [`scaled_hull`], if physics takes a hull of that size.
fn hull_that_fits(hull: &ConvexHull, scale: f32) -> Result<Vec<u8>, String> {
    let points = hull.vertices.iter().map(|p| p.map(|v| v * scale));
    format::check_hull(points, None).map_err(|err| err.to_string())?;
    scaled_hull(hull, scale)
}

impl Prepare for Source {
    type Made = Made;

    fn prepare(self) -> Result<Made, String> {
        Ok(prepare(&self))
    }
}

/// Makes the cell's batch: all the work that grows with its trees.
fn prepare(from: &Source) -> Made {
    let (data, parts, left_out) = parts_of(from);
    let batch = (!parts.is_empty()).then(|| {
        let regions = from.regions.as_ref();
        let batch = match regions {
            Some(regions) => PreparedStaticBatch::prepare(&data, Some(regions)),
            None => PreparedStaticBatch::prepare_at(&data, from.world_origin),
        };
        // Any tree can be felled, so the first cut costs what a later one does.
        batch
            .map(PreparedStaticBatch::destructible)
            .map_err(|err| no_collider("the trees and rocks", &err, regions))
    });
    Made {
        batch,
        parts,
        left_out,
    }
}

/// One active cell's trees and rocks in physics.
#[derive(Debug)]
struct Live {
    id: StaticBatchId,
    /// The world has it too; this clone is dropped last, on a job.
    batch: PreparedStaticBatch,
    /// Each part's index in the cell's list, ascending.
    parts: Vec<u32>,
    /// The list it was made from ([`FoliageInstances::list`]).
    list: Option<u64>,
}

/// The resource that says which trees and rocks are in physics. The `"foliage"` kind makes it on
/// the first activation of a cell that has some, when it was given shapes.
///
/// An axe: what a ray meets, if it is a tree or a rock, is gone at once, and stays gone when its
/// cell or a save loads again.
///
/// ```
/// use euc_ecs::World;
/// use euc_physics::{PhysicsWorld, QueryFilter, Ray};
/// use euc_terrain::{remove_foliage, FoliageInstance, FoliageInstances, StreamedFoliage};
/// use euc_world::Activation;
///
/// /// The felled instance, for the game to drop logs or a falling tree where it stood.
/// fn chop(world: &mut World, activation: &mut Activation, ray: &Ray) -> Option<FoliageInstance> {
///     let hit = (world.resource::<PhysicsWorld>()?.query()).raycast(ray, &QueryFilter::default())?;
///     let id = (world.resource::<StreamedFoliage>()?).instance_of(hit.body, hit.part)?;
///     let trees = world.resource::<FoliageInstances>()?;
///     let (tree, removal) = (*trees.instance(id)?, trees.removal(id)?);
///     remove_foliage(world, activation, removal).ok()?;
///     Some(tree)
/// }
/// ```
#[derive(Debug, Default)]
pub struct StreamedFoliage {
    cells: BTreeMap<CellId, Live>,
    /// The cell of each batch's body, by the handle's bits.
    bodies: BTreeMap<u64, CellId>,
    refused: u64,
}

impl Resource for StreamedFoliage {}

impl StreamedFoliage {
    /// The cells that have trees or rocks in the physics world, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.cells.keys().copied()
    }

    /// The batch that is `cell`'s trees and rocks.
    pub fn batch(&self, cell: CellId) -> Option<StaticBatchId> {
        self.cells.get(&cell).map(|live| live.id)
    }

    /// The tree or rock that a query hit names by its `body` and `part`: a ray's, a sweep's or an
    /// overlap's. `None` for anything else. It answers for one that was removed too, since a hit
    /// may be a tick old ([`FoliageInstances::is_removed`]).
    ///
    /// [`FoliageInstances::removal`] then gives the event that [`crate::remove_foliage`] takes.
    pub fn instance_of(&self, body: BodyHandle, part: u32) -> Option<FoliageInstanceId> {
        let cell = *self.bodies.get(&body.to_bits())?;
        let index = *self.cells.get(&cell)?.parts.get(part as usize)?;
        Some(FoliageInstanceId { cell, index })
    }

    /// The memory of every cell's batch in the physics world
    /// ([`PreparedStaticBatch::memory_bytes`]).
    pub fn memory_bytes(&self) -> usize {
        self.cells.values().map(|l| l.batch.memory_bytes()).sum()
    }

    /// Batches and instances that did not go in, and parts that did not come out, each logged
    /// with why. Such a tree is drawn, and nothing meets it, or the other way round.
    pub fn refused(&self) -> u64 {
        self.refused
    }
}

fn refuse(world: &mut World, count: u64) {
    streamed(world).refused += count;
}

fn streamed(world: &mut World) -> &mut StreamedFoliage {
    if world.resource::<StreamedFoliage>().is_none() {
        world.insert_resource(StreamedFoliage::default());
    }
    world
        .resource_mut::<StreamedFoliage>()
        .expect("it was just put in")
}

/// The `"foliage"` kind's half that puts its lists in physics.
pub(crate) struct Trees {
    grid: GridDesc,
    colliders: Arc<FoliageColliders>,
    /// Batches of lists that are loaded and not yet active. A list with nothing solid has none.
    staged: BTreeMap<CellId, Batch<Made>>,
}

impl std::fmt::Debug for Trees {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Trees")
            .field("colliders", &self.colliders)
            .field("staged_cells", &self.staged.len())
            .finish_non_exhaustive()
    }
}

impl Trees {
    /// `None` when `colliders` has no shape.
    pub(crate) fn new(grid: GridDesc, colliders: FoliageColliders) -> Option<Trees> {
        (!colliders.shapes.is_empty()).then(|| Trees {
            grid,
            colliders: Arc::new(colliders),
            staged: BTreeMap::new(),
        })
    }

    /// Starts making the batch of `cell`'s `list`, which is in the order of its types, or makes it
    /// when there is no pool to do it.
    pub(crate) fn stage(
        &mut self,
        cell: CellId,
        list: &[FoliageInstance],
        world: &World,
    ) -> Result<(), String> {
        self.unstage(cell, world);
        let mut solid = Vec::new();
        for id in self.colliders.shapes.keys() {
            let start = list.partition_point(|tree| tree.type_index < *id);
            let run = &list[start..];
            let run = &run[..run.partition_point(|tree| tree.type_index == *id)];
            solid.extend((start as u32..).zip(run.iter().copied()));
        }
        if solid.is_empty() {
            return Ok(());
        }
        let physics = world.resource::<PhysicsWorld>().ok_or(
            "trees and rocks have colliders here, and the world has no PhysicsWorld to put them in",
        )?;
        let middle = cell.bounds(&self.grid).center().0;
        let source = Source {
            colliders: Arc::clone(&self.colliders),
            solid,
            cell,
            origin: WorldPos(euc_math::DVec3::new(middle.x, 0.0, middle.z)),
            regions: physics.region_grid().copied(),
            world_origin: physics.origin(),
        };
        let batch = Batch::start(PREPARE_JOB, source, world)?;
        self.staged.insert(cell, batch);
        Ok(())
    }

    /// Whether the cell's batch is ready to go in, or never will be. It does not block.
    pub(crate) fn is_ready(&mut self, cell: CellId) -> bool {
        // A job that panicked is an error every time it is asked, and `activate` reports it.
        (self.staged.get_mut(&cell)).is_none_or(|batch| batch.poll().unwrap_or(true))
    }

    /// Puts the cell's staged batch into the physics world, in place of the one it has.
    pub(crate) fn activate(&mut self, cell: CellId, world: &mut World) {
        let staged = self.staged.remove(&cell);
        // Also when the new list has nothing solid.
        deactivate(cell, world);
        let Some(mut batch) = staged else {
            return;
        };
        let made = match batch.poll() {
            Ok(true) => match batch {
                Batch::Ready(made) => Ok(made),
                Batch::Preparing(..) => Err("it is not prepared".into()),
            },
            Ok(false) => {
                free(batch, world);
                Err("it is not prepared yet".into())
            }
            Err(err) => Err(err),
        };
        let inserted = made.and_then(|made: Made| {
            refuse(world, made.left_out);
            let Some(batch) = made.batch else {
                return Ok(None);
            };
            let batch = batch?;
            let physics =
                (world.resource_mut::<PhysicsWorld>()).ok_or("the PhysicsWorld is gone")?;
            let inserted = physics.insert_static_batch(&batch);
            let id = inserted.map_err(|err| err.to_string())?;
            Ok(Some((id, batch, made.parts)))
        });
        match inserted {
            Ok(None) => {}
            Ok(Some((id, batch, parts))) => {
                let instances = world.resource::<FoliageInstances>();
                let list = instances.and_then(|instances| instances.list(cell));
                let foliage = streamed(world);
                foliage.bodies.insert(batch.body().to_bits(), cell);
                let live = Live {
                    id,
                    batch,
                    parts,
                    list,
                };
                foliage.cells.insert(cell, live);
            }
            Err(err) => {
                tracing::error!("cell {cell}'s trees and rocks are not in physics: {err}");
                refuse(world, 1);
            }
        }
    }

    /// Drops the batch staged for the cell.
    pub(crate) fn unstage(&mut self, cell: CellId, world: &World) {
        if let Some(batch) = self.staged.remove(&cell) {
            free(batch, world);
        }
    }
}

/// Takes the cell's batch out of the physics world.
pub(crate) fn deactivate(cell: CellId, world: &mut World) {
    let Some(foliage) = world.resource_mut::<StreamedFoliage>() else {
        return;
    };
    let Some(live) = foliage.cells.remove(&cell) else {
        return;
    };
    foliage.bodies.remove(&live.batch.body().to_bits());
    if let Some(physics) = world.resource_mut::<PhysicsWorld>()
        && let Err(err) = physics.remove_static_batch(live.id)
    {
        tracing::warn!("cell {cell}'s trees and rocks were already out of physics: {err}");
    }
    free(Batch::Ready(live), world);
}

/// Takes the parts of `cell`'s instances at `indices` out of physics. Those that are not solid
/// have none.
pub(crate) fn take_out(world: &mut World, cell: CellId, indices: &[u32]) {
    if indices.is_empty() {
        return;
    }
    let list = world
        .resource::<FoliageInstances>()
        .and_then(|instances| instances.list(cell));
    let Some(live) = world
        .resource::<StreamedFoliage>()
        .and_then(|foliage| foliage.cells.get(&cell))
    else {
        return;
    };
    // A tool's new list numbers its trees another way than the batch does.
    if live.list != list {
        tracing::warn!("cell {cell} has another list than its colliders were made from");
        return refuse(world, 1);
    }
    let swaps: Vec<_> = indices
        .iter()
        .filter_map(|index| live.parts.binary_search(index).ok())
        .map(|part| (live.batch.part_collider(part as u32), &[][..]))
        .collect();
    if swaps.is_empty() {
        return;
    }
    let taken = match world.resource_mut::<PhysicsWorld>() {
        Some(physics) => physics
            .replace_statics_with_compounds(&swaps)
            .map_err(|err| err.to_string()),
        None => Err("the PhysicsWorld is gone".into()),
    };
    if let Err(err) = taken {
        let count = swaps.len();
        tracing::error!("{count} removed trees or rocks of cell {cell} are still solid: {err}");
        refuse(world, count as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{DVec3, Quat};

    #[test]
    fn hulls_of_one_scale_are_shared() {
        let hull = ConvexHull {
            vertices: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            triangles: vec![[0, 2, 1], [0, 3, 2], [0, 1, 3], [1, 2, 3]],
        };
        let shape = FoliageShape::Hull(Arc::new(hull));
        let colliders = FoliageColliders::new()
            .with_shape(4, shape, PhysicsMaterialId::DEFAULT)
            .unwrap();
        let rock = |n: u32| {
            let scale = [0.7, 1.0, 1.3, 2.0][n as usize % 4];
            let instance = FoliageInstance::new(4, [n as f32; 3], Quat::IDENTITY, scale);
            (n, instance)
        };
        let source = Source {
            colliders: Arc::new(colliders),
            solid: (0..300).map(rock).collect(),
            cell: CellId::new(0, 1, 1, 0).unwrap(),
            origin: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
            regions: None,
            world_origin: WorldPos::ORIGIN,
        };
        let (data, indices, left_out) = parts_of(&source);
        assert_eq!((data.shapes.len(), data.parts.len(), left_out), (4, 300, 0));
        assert_eq!(indices, (0..300).collect::<Vec<_>>());
        // Any of them can be taken out for what a later one costs.
        assert!(prepare(&source).batch.unwrap().unwrap().is_destructible());
    }
}
