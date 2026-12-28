//! Persistent foliage drawn (TERR-18): each active cell's trees, bushes and rocks as one
//! geometry [`InstanceBatch`] a foliage type, and the types that have an impostor drawn as it
//! past `foliage.impostor_distance_m`.
//!
//! [`FoliageFeature`] mirrors the world's [`FoliageInstances`]. When a cell's list arrives (or
//! is replaced: [`FoliageInstances::generation`]) each type's run of instances is spawned as
//! one batch, so the cull and the batcher draw a forest in one instanced draw per mesh and LOD;
//! when the cell goes, its batches are despawned. A type with an impostor switches per
//! instance on the GPU (GEOM-24): its batch's cull data has the impostor distance
//! ([`InstanceCullData::imposter_distance`]) and its geometry is mapped to its impostor
//! ([`Impostors::set_geometry_impostor`]), so the instance cull draws an instance as its mesh
//! nearer than the distance and hands it to the impostor feature from it on, both measured
//! from the bounds' centre ([`foliage_cull`]). A type's `cull_distance_m` ends both. No CPU
//! work per instance or per cell happens per frame.
//!
//! Shadows: a type that casts is spawned with `FLAG_CAST_SHADOW`; shadow views switch at the
//! same distance from the frame's first main perspective view, so a far tree casts its
//! impostor's shadow and a near one its mesh's.
//!
//! A client wires it as:
//!
//! ```ignore
//! let impostors = Impostors::new();
//! let culling = InstanceCulling::new();
//! renderer.add_feature(Box::new(
//!     CullingFeature::new().with_instance_culling(culling.clone()).with_impostors(impostors.clone()),
//! ))?;
//! renderer.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))?;
//! // Meshes and impostors registered; one entry per foliage type of the world.
//! let draw = FoliageDraw::new(types.iter().map(|t| Some(FoliageTypeDraw::new(t, g, m, i))).collect());
//! renderer.add_feature(Box::new(FoliageFeature::new(grid, draw, &impostors, culling)))?;
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::World;
use euc_geometry::{
    BatchTransform, ImpostorId, Impostors, InstanceBatch, InstanceCullData, InstanceCulling,
};
use euc_math::{CellFrame, DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, GeometryId, GpuScene, MaterialId, PrepareContext, RenderError, RenderFeature,
    RenderGraph, RenderWorld, StaticCellId, View, FLAG_CAST_SHADOW, FLAG_NEAR_FADE,
    FLAG_SIGHT_FADE, FLAG_USER_ALL,
};
use euc_terrain::{FoliageCellData, FoliageInstance, FoliageInstances, FoliageType, ShadowMode};
use euc_world::{CellId, GridDesc};

/// The setting that sets where trees switch to their impostors (live).
pub const IMPOSTOR_DISTANCE: &str = "foliage.impostor_distance_m";
/// `foliage.impostor_distance_m`'s default, in metres.
pub const DEFAULT_IMPOSTOR_DISTANCE_M: f32 = 400.0;
/// How one foliage type is drawn: its mesh (a GPU scene geometry, with its LODs), material
/// and impostor, and the distance and shadows of its [`FoliageType`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageTypeDraw {
    pub geometry: GeometryId,
    pub material: MaterialId,
    /// The type's baked impostor, registered with the feature's [`Impostors`]. It must be baked
    /// from the geometry's LOD-0 mesh, so both measure distance from the same centre. The
    /// geometry is drawn as it wherever the GPU scene has the geometry with an impostor
    /// distance, so two types with one geometry share one impostor.
    pub impostor: Option<ImpostorId>,
    /// Not drawn from this distance on, in metres; 0 is no limit.
    pub cull_distance_m: f32,
    pub cast_shadows: bool,
    /// [`FLAG_NEAR_FADE`] and [`FLAG_SIGHT_FADE`], or 0: how the type fades near the camera or
    /// in its way ([`View::fade`]). Other bits are ignored. Set it on trees and bushes a camera
    /// can end up inside.
    pub fade_flags: u32,
    /// The game's own flags ([`euc_renderer::FLAG_USER_0`] to `FLAG_USER_2`), or 0. Other bits
    /// are ignored.
    pub user_flags: u32,
}

impl FoliageTypeDraw {
    /// `ty` drawn with `geometry`, `material` and `impostor`: its cull distance, and shadows
    /// unless its [`ShadowMode`] is `None`. `Near` casts as `All` does until shadow views test
    /// distance.
    pub fn new(
        ty: &FoliageType,
        geometry: GeometryId,
        material: MaterialId,
        impostor: Option<ImpostorId>,
    ) -> FoliageTypeDraw {
        FoliageTypeDraw {
            geometry,
            material,
            impostor,
            cull_distance_m: ty.cull_distance_m,
            cast_shadows: ty.shadows != ShadowMode::None,
            fade_flags: 0,
            user_flags: 0,
        }
    }
}

/// A world's foliage types as drawn, by type index. A type with no entry, or past the end, is
/// not drawn (ground cover, or a type whose mesh is not loaded).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoliageDraw {
    pub types: Vec<Option<FoliageTypeDraw>>,
}

impl FoliageDraw {
    pub fn new(types: Vec<Option<FoliageTypeDraw>>) -> FoliageDraw {
        FoliageDraw { types }
    }

    pub fn get(&self, type_index: u16) -> Option<&FoliageTypeDraw> {
        self.types
            .get(usize::from(type_index))
            .and_then(Option::as_ref)
    }
}

/// A type's cull data, `impostor_distance_m` being `foliage.impostor_distance_m`: drawn to its
/// cull distance, and a type with an impostor whose cull distance is past the impostor distance
/// (or unlimited) is drawn as its impostor from the impostor distance on
/// ([`InstanceCullData::draws_mesh`] and [`InstanceCullData::draws_impostor`]: exactly one of
/// the two at every distance to the cull distance).
pub fn foliage_cull(draw: &FoliageTypeDraw, impostor_distance_m: f32) -> InstanceCullData {
    let cull = if draw.cull_distance_m.is_finite() {
        draw.cull_distance_m.max(0.0)
    } else {
        0.0
    };
    let d = impostor_distance_m;
    let switches = d.is_finite() && d > 0.0 && (cull <= 0.0 || d < cull);
    let cull_data = InstanceCullData::new(0.0, cull);
    if draw.impostor.is_some() && switches {
        cull_data.with_impostor(d)
    } else {
        cull_data
    }
}

/// The point a cell's instance offsets are from: its centre on the ground plane at height 0.
fn cell_origin(cell: CellId, grid: &GridDesc) -> WorldPos {
    let b = cell.bounds(grid);
    WorldPos(DVec3::new(
        (b.min.0.x + b.max.0.x) * 0.5,
        0.0,
        (b.min.0.z + b.max.0.z) * 0.5,
    ))
}

/// The frame of `cell`'s GPU-scene static cell (TERR-34): the cell's ground square, and a
/// vertical range around the middle of its instances' heights that holds them all.
fn static_frame(cell: CellId, grid: &GridDesc, instances: &[FoliageInstance]) -> CellFrame {
    let b = cell.bounds(grid);
    let (lo, hi) = instances
        .iter()
        .map(|i| f64::from(i.position().y))
        .fold((f64::MAX, f64::MIN), |(lo, hi), y| (lo.min(y), hi.max(y)));
    let (mid, half) = if lo <= hi {
        ((lo + hi) * 0.5, (hi - lo) * 0.5)
    } else {
        (0.0, 0.0)
    };
    let origin = WorldPos(DVec3::new(b.min.0.x, mid, b.min.0.z));
    let size = (b.max.0.x - b.min.0.x).max(b.max.0.z - b.min.0.z);
    // A metre over, so the highest and lowest instances sit inside the open range.
    CellFrame::new(origin, size)
        .and_then(|f| f.with_vertical_half_range(half + 1.0))
        .expect("a grid cell has a finite origin and a positive size")
}

fn transform(origin: WorldPos, instance: &FoliageInstance) -> BatchTransform {
    let s = instance.scale();
    BatchTransform {
        position: origin.offset(instance.position()),
        rotation: instance.rotation(),
        scale: Vec3::new(s, s, s),
    }
}

/// Counts of what the feature draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FoliageCounters {
    /// Cells drawn.
    pub cells: u64,
    /// Instance batches in the GPU scene, one per cell and drawn type.
    pub batches: u64,
    /// Instances in those batches.
    pub instances: u64,
    /// Of those, the instances drawn as their impostor past the impostor distance.
    pub impostor_instances: u64,
    /// Resident instances of types the table does not draw.
    pub undrawn: u64,
    /// Batches the scene refused (full, or an unknown geometry or material), since the start.
    pub spawn_failures: u64,
    /// Instances in the full scene layout rather than the compact static one, of a type or at
    /// a place a compact record cannot hold (TERR-34). Foliage should keep it at 0.
    pub full_layout: u64,
    /// Cells spawned since the start, a replaced list included.
    pub spawned_cells: u64,
}

/// One type's batch in a cell.
struct TypeDraw {
    type_index: u16,
    batch: InstanceBatch,
    /// The batch switches to the type's impostor.
    switches: bool,
}

/// One drawn cell.
struct CellDraw {
    generation: u64,
    types: Vec<TypeDraw>,
    undrawn: u64,
    /// The cell's GPU-scene static cell, which holds every type's instances (TERR-34). `None`
    /// when the scene had no room for one, and the batches are ordinary instances.
    static_cell: Option<StaticCellId>,
    /// Of the cell's instances, those in the full scene layout.
    full_layout: u64,
}

/// The persistent foliage render feature: see the module documentation. It adds no pass of
/// its own; geometry's culling and impostor features draw what it places.
pub struct FoliageFeature {
    grid: GridDesc,
    draw: FoliageDraw,
    impostors: Impostors,
    culling: InstanceCulling,
    impostor_distance_m: f32,
    cells: BTreeMap<CellId, CellDraw>,
    /// From the last extract: lists to spawn (with their generation) and cells to drop.
    pending: BTreeMap<CellId, Option<(u64, Arc<FoliageCellData>)>>,
    /// The impostor distance changed: every drawn cell's cull data is set again.
    ranges_dirty: bool,
    spawn_failures: u64,
    spawned_cells: u64,
}

impl FoliageFeature {
    pub const NAME: &'static str = "terrain.foliage";

    /// Draws the foliage of `grid`'s cells with `draw`'s meshes and impostors. Batches get
    /// their cull data in `culling`, the table the [`euc_geometry::CullingFeature`] was given
    /// with `with_instance_culling`; each type's geometry is mapped to its impostor in
    /// `impostors`, the table the culling feature was given with `with_impostors` and an
    /// [`euc_geometry::ImpostorFeature`] draws. A type whose impostor is not registered there
    /// is drawn as its mesh alone.
    pub fn new(
        grid: GridDesc,
        draw: FoliageDraw,
        impostors: &Impostors,
        culling: InstanceCulling,
    ) -> FoliageFeature {
        for t in draw.types.iter().flatten() {
            if let Some(impostor) = t.impostor {
                let _ = impostors.set_geometry_impostor(t.geometry, Some(impostor));
            }
        }
        FoliageFeature {
            grid,
            draw,
            impostors: impostors.clone(),
            culling,
            impostor_distance_m: DEFAULT_IMPOSTOR_DISTANCE_M,
            cells: BTreeMap::new(),
            pending: BTreeMap::new(),
            ranges_dirty: false,
            spawn_failures: 0,
            spawned_cells: 0,
        }
    }

    /// The distance trees switch to their impostors at, in metres.
    pub fn impostor_distance_m(&self) -> f32 {
        self.impostor_distance_m
    }

    /// The instances of `cell`'s batch of `type_index`, for tools and tests.
    pub fn batch(&self, cell: CellId, type_index: u16) -> Option<&InstanceBatch> {
        self.cells
            .get(&cell)?
            .types
            .iter()
            .find(|t| t.type_index == type_index)
            .map(|t| &t.batch)
    }

    pub fn counters(&self) -> FoliageCounters {
        let mut c = FoliageCounters {
            cells: self.cells.len() as u64,
            spawn_failures: self.spawn_failures,
            spawned_cells: self.spawned_cells,
            ..FoliageCounters::default()
        };
        for cell in self.cells.values() {
            c.undrawn += cell.undrawn;
            c.full_layout += cell.full_layout;
            for t in &cell.types {
                c.batches += 1;
                c.instances += t.batch.len() as u64;
                if t.switches {
                    c.impostor_instances += t.batch.len() as u64;
                }
            }
        }
        c
    }

    /// Mirrors `instances`: queues the lists that arrived or were replaced and the cells that
    /// left, for the next [`RenderFeature::update_scene`]. `None` is a world with no foliage.
    pub fn sync(&mut self, instances: Option<&FoliageInstances>) {
        let mut pending = BTreeMap::new();
        let mut resident = Vec::new();
        if let Some(instances) = instances {
            for cell in instances.cells() {
                let Some(generation) = instances.generation(cell) else {
                    continue;
                };
                resident.push(cell);
                if self.cells.get(&cell).map(|c| c.generation) == Some(generation) {
                    continue;
                }
                // Queued at the last extract and not spawned yet: the same list.
                if let Some(Some((queued, data))) = self.pending.get(&cell)
                    && *queued == generation
                {
                    pending.insert(cell, Some((generation, data.clone())));
                    continue;
                }
                // Only live instances: a felled tree (TERR-10) is a new generation without it.
                let data = FoliageCellData {
                    cell,
                    instances: instances.live(cell).map(|(_, i)| *i).collect(),
                };
                pending.insert(cell, Some((generation, Arc::new(data))));
            }
        }
        for &cell in self.cells.keys() {
            if resident.binary_search(&cell).is_err() {
                pending.insert(cell, None);
            }
        }
        self.pending = pending;
    }

    fn despawn(&mut self, scene: &mut GpuScene, cell: CellId) {
        let Some(drawn) = self.cells.remove(&cell) else {
            return;
        };
        match drawn.static_cell {
            // The cell's instances go with it; only their cull data is dropped one by one.
            Some(static_cell) => {
                for t in &drawn.types {
                    self.culling.remove(&t.batch.instances);
                }
                scene.remove_static_cell(static_cell);
            }
            None => {
                for t in drawn.types {
                    t.batch.despawn(scene, Some(&self.culling));
                }
            }
        }
    }

    /// The GPU-scene static cell `cell`'s foliage spawns into, if the scene has room for one.
    pub fn static_cell(&self, cell: CellId) -> Option<StaticCellId> {
        self.cells.get(&cell)?.static_cell
    }

    fn spawn(&mut self, scene: &mut GpuScene, generation: u64, data: Arc<FoliageCellData>) {
        let cell = data.cell;
        let origin = cell_origin(cell, &self.grid);
        let mut types = Vec::new();
        let mut undrawn = 0u64;
        let mut full_layout = 0u64;
        // One static cell for every type: the instances never move, and most fit the compact
        // record. Without room for a cell they spawn as ordinary instances.
        let static_cell = scene
            .add_static_cell(static_frame(cell, &self.grid, &data.instances))
            .ok();
        for run in data.instances.chunk_by(|a, b| a.type_index == b.type_index) {
            let type_index = run[0].type_index;
            let Some(draw) = self.draw.get(type_index).copied() else {
                undrawn += run.len() as u64;
                continue;
            };
            let transforms: Vec<BatchTransform> =
                run.iter().map(|i| transform(origin, i)).collect();
            let mut flags = (draw.fade_flags & (FLAG_NEAR_FADE | FLAG_SIGHT_FADE))
                | (draw.user_flags & FLAG_USER_ALL);
            if draw.cast_shadows {
                flags |= FLAG_CAST_SHADOW;
            }
            let cull = foliage_cull(&draw, self.impostor_distance_m);
            let culling = Some((&self.culling, cull));
            let spawned = match static_cell {
                Some(c) => InstanceBatch::spawn_static(
                    scene,
                    c,
                    draw.geometry,
                    draw.material,
                    flags,
                    &transforms,
                    culling,
                ),
                None => InstanceBatch::spawn(
                    scene,
                    draw.geometry,
                    draw.material,
                    flags,
                    &transforms,
                    culling,
                ),
            };
            let batch = match spawned {
                Ok(batch) => {
                    full_layout += batch
                        .instances
                        .iter()
                        .filter(|id| scene.is_compact(**id) == Some(false))
                        .count() as u64;
                    batch
                }
                Err(_) => {
                    self.spawn_failures += 1;
                    undrawn += run.len() as u64;
                    continue;
                }
            };
            types.push(TypeDraw {
                type_index,
                batch,
                switches: cull.imposter_distance > 0.0,
            });
        }
        self.cells.insert(
            cell,
            CellDraw {
                generation,
                types,
                undrawn,
                static_cell,
                full_layout,
            },
        );
        self.spawned_cells += 1;
    }

    /// Sets `cell`'s batches' cull data for the current impostor distance.
    fn apply_ranges(&mut self, cell: CellId) {
        let Some(drawn) = self.cells.get_mut(&cell) else {
            return;
        };
        for t in &mut drawn.types {
            let Some(draw) = self.draw.get(t.type_index).copied() else {
                continue;
            };
            let cull = foliage_cull(&draw, self.impostor_distance_m);
            // Valid by construction: finite and not negative.
            let _ = self.culling.set_many(&t.batch.instances, cull);
            t.switches = cull.imposter_distance > 0.0;
        }
    }

    /// The impostor table the types' geometries are mapped in.
    pub fn impostors(&self) -> &Impostors {
        &self.impostors
    }
}

impl RenderFeature for FoliageFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn extract(&mut self, world: &World, _out: &mut RenderWorld) {
        self.sync(world.resource::<FoliageInstances>());
    }

    fn update_scene(&mut self, scene: &mut GpuScene, _render_world: &RenderWorld) {
        for (cell, change) in std::mem::take(&mut self.pending) {
            self.despawn(scene, cell);
            if let Some((generation, data)) = change {
                self.spawn(scene, generation, data);
            }
        }
        if std::mem::take(&mut self.ranges_dirty) {
            let cells: Vec<CellId> = self.cells.keys().copied().collect();
            for cell in cells {
                self.apply_ranges(cell);
            }
        }
    }

    fn prepare(&mut self, _ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        Ok(())
    }

    fn build(&mut self, _view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {}

    fn settings(&self) -> &'static [&'static str] {
        &[IMPOSTOR_DISTANCE]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        if key != IMPOSTOR_DISTANCE {
            return false;
        }
        let Some(d) = value.as_f64() else {
            return false;
        };
        let d = d.clamp(50.0, 4000.0) as f32;
        if d != self.impostor_distance_m {
            self.impostor_distance_m = d;
            self.ranges_dirty = true;
        }
        true
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let c = self.counters();
        vec![
            ("foliage.cells", c.cells),
            ("foliage.batches", c.batches),
            ("foliage.instances", c.instances),
            ("foliage.impostor_instances", c.impostor_instances),
            ("foliage.undrawn", c.undrawn),
            ("foliage.spawn_failures", c.spawn_failures),
            ("foliage.full_layout", c.full_layout),
            ("foliage.spawned_cells", c.spawned_cells),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_terrain::FoliageTier;

    fn draw(impostor: bool, cull: f32) -> FoliageTypeDraw {
        FoliageTypeDraw {
            geometry: GeometryId(1),
            material: MaterialId::DEFAULT,
            impostor: impostor.then_some(ImpostorId(0)),
            cull_distance_m: cull,
            cast_shadows: true,
            fade_flags: 0,
            user_flags: 0,
        }
    }

    #[test]
    fn the_cull_data_hands_over_at_the_impostor_distance() {
        for cull in [0.0, 1500.0] {
            let data = foliage_cull(&draw(true, cull), 400.0);
            assert_eq!((data.max_distance, data.imposter_distance), (cull, 400.0));
            // Exactly one of the two at every distance to the cull distance.
            for d in [0.0, 399.9, 400.0, 400.1, 1000.0, 1499.9] {
                assert!(
                    data.draws_mesh(d) != data.draws_impostor(d),
                    "{cull}: {d} m"
                );
                assert_eq!(data.draws_impostor(d), d >= 400.0, "{cull}: {d} m");
            }
            if cull > 0.0 {
                assert!(!data.draws_mesh(cull) && !data.draws_impostor(cull));
            }
        }
    }

    #[test]
    fn a_type_without_an_impostor_is_drawn_to_its_cull_distance() {
        assert_eq!(
            foliage_cull(&draw(false, 250.0), 400.0),
            InstanceCullData::new(0.0, 250.0)
        );
        // An impostor that would only start past the cull distance is never drawn.
        assert_eq!(
            foliage_cull(&draw(true, 300.0), 400.0),
            InstanceCullData::new(0.0, 300.0)
        );
        assert_eq!(
            foliage_cull(&draw(false, 0.0), 400.0),
            InstanceCullData::NONE
        );
        // From a type: its cull distance and shadows.
        let mut ty = FoliageType::new(0, "fern", FoliageTier::Persistent, 0.8);
        ty.cull_distance_m = 120.0;
        ty.shadows = ShadowMode::None;
        let d = FoliageTypeDraw::new(&ty, GeometryId(4), MaterialId::DEFAULT, None);
        assert_eq!((d.cull_distance_m, d.cast_shadows), (120.0, false));
        ty.shadows = ShadowMode::Near;
        assert!(FoliageTypeDraw::new(&ty, GeometryId(4), MaterialId::DEFAULT, None).cast_shadows);
    }
}
