//! Persistent foliage drawn (TERR-18): each active cell's trees, bushes and rocks as one
//! geometry [`InstanceBatch`] a foliage type, and the types that have an impostor drawn as it
//! past `foliage.impostor_distance_m`.
//!
//! [`FoliageFeature`] mirrors the world's [`FoliageInstances`]. When a cell's list arrives (or
//! is replaced: [`FoliageInstances::generation`]) each type's run of instances is spawned as
//! one batch, so the cull and the batcher draw a forest in one instanced draw per mesh and LOD;
//! when the cell goes, its batches are despawned. A type with an impostor hands over per
//! instance at the impostor distance: its batch is drawn to that distance (the instance cull's
//! `max_distance`, on the GPU) and its impostor group from it on ([`ImpostorRange`], tested per
//! placement by the impostor feature's CPU cull), both measured from the bounds' centre
//! ([`foliage_ranges`]). A type's `cull_distance_m` ends both. Impostor groups that no main view
//! can see in range are set to opacity 0 each frame, so the CPU cull skips them whole.
//!
//! Shadows: a type that casts is spawned with `FLAG_CAST_SHADOW`; shadow views test no
//! distance, so the mesh casts at every distance and the impostor groups cast nothing.
//!
//! A client wires it as:
//!
//! ```ignore
//! let impostors = Impostors::new();
//! let culling = InstanceCulling::new();
//! renderer.add_feature(Box::new(CullingFeature::new().with_instance_culling(culling.clone())))?;
//! renderer.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))?;
//! // Meshes and impostors registered; one entry per foliage type of the world.
//! let draw = FoliageDraw::new(types.iter().map(|t| Some(FoliageTypeDraw::new(t, g, m, i))).collect());
//! renderer.add_feature(Box::new(FoliageFeature::new(grid, draw, &impostors, culling)))?;
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::World;
use euc_geometry::{
    BatchTransform, ImpostorId, ImpostorPlacement, ImpostorRange, Impostors, InstanceBatch,
    InstanceCullData, InstanceCulling,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, GeometryId, GpuScene, MaterialId, PrepareContext, Projection, RenderError,
    RenderFeature, RenderGraph, RenderWorld, View, ViewKind, FLAG_CAST_SHADOW,
};
use euc_terrain::{FoliageCellData, FoliageInstance, FoliageInstances, FoliageType, ShadowMode};
use euc_world::{CellId, GridDesc};

/// The setting that sets where trees switch to their impostors (live).
pub const IMPOSTOR_DISTANCE: &str = "foliage.impostor_distance_m";
/// `foliage.impostor_distance_m`'s default, in metres.
pub const DEFAULT_IMPOSTOR_DISTANCE_M: f32 = 400.0;
/// The scope of the feature's impostor groups in a shared [`Impostors`] table
/// ([`Impostors::scoped`]): `"FOLI"`.
pub const FOLIAGE_IMPOSTOR_SCOPE: u32 = u32::from_le_bytes(*b"FOLI");
/// Most foliage types a [`FoliageDraw`] can hold: an impostor group's key keeps the type in
/// the ten bits a level-0, slab-0 cell leaves free ([`impostor_group_key`]).
pub const MAX_FOLIAGE_DRAW_TYPES: usize = 1024;
/// How far a group's box is grown before it is tested against a view, in metres: more than
/// the difference between the CPU test in `f64` and the impostor feature's in `f32`.
const GROUP_BOX_MARGIN_M: f64 = 0.5;

/// How one foliage type is drawn: its mesh (a GPU scene geometry, with its LODs), material
/// and impostor, and the distance and shadows of its [`FoliageType`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageTypeDraw {
    pub geometry: GeometryId,
    pub material: MaterialId,
    /// The type's baked impostor, registered with the feature's [`Impostors`]. It must be baked
    /// from the geometry's LOD-0 mesh, so both measure distance from the same centre.
    pub impostor: Option<ImpostorId>,
    /// Not drawn from this distance on, in metres; 0 is no limit.
    pub cull_distance_m: f32,
    pub cast_shadows: bool,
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
    /// At most [`MAX_FOLIAGE_DRAW_TYPES`] entries; later ones are not drawn.
    pub fn new(types: Vec<Option<FoliageTypeDraw>>) -> FoliageDraw {
        FoliageDraw { types }
    }

    pub fn get(&self, type_index: u16) -> Option<&FoliageTypeDraw> {
        let i = usize::from(type_index);
        if i >= MAX_FOLIAGE_DRAW_TYPES {
            return None;
        }
        self.types.get(i).and_then(Option::as_ref)
    }
}

/// Where a type is drawn as its mesh and as its impostor, `impostor_distance_m` being
/// `foliage.impostor_distance_m`. A type with an impostor whose cull distance is past the
/// impostor distance (or unlimited) is drawn as its mesh to the impostor distance and as its
/// impostor from there to its cull distance; any other type is drawn as its mesh to its cull
/// distance and has no impostor range. The two ranges meet end to end, so at every distance
/// exactly one is drawn.
pub fn foliage_ranges(
    draw: &FoliageTypeDraw,
    impostor_distance_m: f32,
) -> (InstanceCullData, Option<ImpostorRange>) {
    let cull = if draw.cull_distance_m.is_finite() {
        draw.cull_distance_m.max(0.0)
    } else {
        0.0
    };
    let d = impostor_distance_m;
    let switches = d.is_finite() && d > 0.0 && (cull <= 0.0 || d < cull);
    if draw.impostor.is_some() && switches {
        (
            InstanceCullData::new(0.0, d),
            Some(ImpostorRange {
                min_distance: d,
                max_distance: cull,
                shadows: false,
            }),
        )
    } else {
        (InstanceCullData::new(0.0, cull), None)
    }
}

/// The key of the impostor group of `type_index` in the level-0, slab-0 `cell`: the type in
/// the ten high bits the cell's level and slab leave at zero.
pub fn impostor_group_key(cell: CellId, type_index: u16) -> u64 {
    (u64::from(type_index & 0x3FF) << 54) | cell.to_bits()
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
    /// Impostor groups, one per cell and type drawn as an impostor past the distance.
    pub impostor_groups: u64,
    /// Placements in those groups.
    pub impostor_placements: u64,
    /// Of the groups, those no main view of the last frame could see in range (opacity 0).
    pub groups_skipped: u64,
    /// Resident instances of types the table does not draw.
    pub undrawn: u64,
    /// Batches the scene refused (full, or an unknown geometry or material), since the start.
    pub spawn_failures: u64,
    /// Cells spawned since the start, a replaced list included.
    pub spawned_cells: u64,
}

/// One type's impostor group in a cell.
struct GroupDraw {
    key: u64,
    range: ImpostorRange,
    /// The box of the placements' bounds' centres, in world metres.
    min: DVec3,
    max: DVec3,
    shown: bool,
    placements: u64,
}

/// One type's batch in a cell.
struct TypeDraw {
    type_index: u16,
    batch: InstanceBatch,
    group: Option<GroupDraw>,
}

/// One drawn cell.
struct CellDraw {
    generation: u64,
    data: Arc<FoliageCellData>,
    types: Vec<TypeDraw>,
    undrawn: u64,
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
    /// The impostor distance changed: every drawn cell's ranges are set again.
    ranges_dirty: bool,
    spawn_failures: u64,
    spawned_cells: u64,
}

impl FoliageFeature {
    pub const NAME: &'static str = "terrain.foliage";

    /// Draws the foliage of `grid`'s cells with `draw`'s meshes and impostors. Batches get
    /// their cull data in `culling`, the table the [`euc_geometry::CullingFeature`] was given
    /// with `with_instance_culling`; impostor groups go into `impostors`' table, the one an
    /// [`euc_geometry::ImpostorFeature`] draws, in [`FOLIAGE_IMPOSTOR_SCOPE`].
    pub fn new(
        grid: GridDesc,
        draw: FoliageDraw,
        impostors: &Impostors,
        culling: InstanceCulling,
    ) -> FoliageFeature {
        FoliageFeature {
            grid,
            draw,
            impostors: impostors.scoped(FOLIAGE_IMPOSTOR_SCOPE),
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
            for t in &cell.types {
                c.batches += 1;
                c.instances += t.batch.len() as u64;
                if let Some(g) = &t.group {
                    c.impostor_groups += 1;
                    c.impostor_placements += g.placements;
                    c.groups_skipped += u64::from(!g.shown);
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
                let data = FoliageCellData {
                    cell,
                    instances: instances.cell(cell).to_vec(),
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
        for t in drawn.types {
            if let Some(g) = &t.group {
                self.impostors.remove_group(g.key);
            }
            t.batch.despawn(scene, Some(&self.culling));
        }
    }

    fn spawn(&mut self, scene: &mut GpuScene, generation: u64, data: Arc<FoliageCellData>) {
        let cell = data.cell;
        let origin = cell_origin(cell, &self.grid);
        let mut types = Vec::new();
        let mut undrawn = 0u64;
        for run in data.instances.chunk_by(|a, b| a.type_index == b.type_index) {
            let type_index = run[0].type_index;
            let Some(draw) = self.draw.get(type_index).copied() else {
                undrawn += run.len() as u64;
                continue;
            };
            let transforms: Vec<BatchTransform> =
                run.iter().map(|i| transform(origin, i)).collect();
            let flags = if draw.cast_shadows {
                FLAG_CAST_SHADOW
            } else {
                0
            };
            let (cull, _) = foliage_ranges(&draw, self.impostor_distance_m);
            let batch = match InstanceBatch::spawn(
                scene,
                draw.geometry,
                draw.material,
                flags,
                &transforms,
                Some((&self.culling, cull)),
            ) {
                Ok(batch) => batch,
                Err(_) => {
                    self.spawn_failures += 1;
                    undrawn += run.len() as u64;
                    continue;
                }
            };
            types.push(TypeDraw {
                type_index,
                batch,
                group: None,
            });
        }
        self.cells.insert(
            cell,
            CellDraw {
                generation,
                data,
                types,
                undrawn,
            },
        );
        self.spawned_cells += 1;
        self.apply_ranges(scene, cell);
    }

    /// Sets `cell`'s batches' cull data and its impostor groups for the current impostor
    /// distance: groups made, ranged or removed as the type's ranges say.
    fn apply_ranges(&mut self, scene: &GpuScene, cell: CellId) {
        let Some(drawn) = self.cells.get_mut(&cell) else {
            return;
        };
        let origin = cell_origin(cell, &self.grid);
        let runs: BTreeMap<u16, &[FoliageInstance]> = drawn
            .data
            .instances
            .chunk_by(|a, b| a.type_index == b.type_index)
            .map(|run| (run[0].type_index, run))
            .collect();
        for t in &mut drawn.types {
            let Some(draw) = self.draw.get(t.type_index).copied() else {
                continue;
            };
            let (cull, range) = foliage_ranges(&draw, self.impostor_distance_m);
            // Valid by construction: finite and not negative.
            let _ = self.culling.set_many(&t.batch.instances, cull);
            let key = impostor_group_key(cell, t.type_index);
            match (draw.impostor, range) {
                (Some(impostor), Some(range)) => {
                    if let Some(g) = &mut t.group {
                        if self.impostors.set_range(key, range).is_ok() {
                            g.range = range;
                        }
                        continue;
                    }
                    let run = runs.get(&t.type_index).copied().unwrap_or(&[]);
                    let centre = scene
                        .meshes()
                        .geometry(draw.geometry)
                        .map_or(Vec3::ZERO, |g| g.sphere.0);
                    let mut min = DVec3::new(f64::MAX, f64::MAX, f64::MAX);
                    let mut max = DVec3::new(f64::MIN, f64::MIN, f64::MIN);
                    let placements: Vec<ImpostorPlacement> = run
                        .iter()
                        .map(|i| {
                            let tr = transform(origin, i);
                            let c = tr.position.offset(tr.rotation.rotate(Vec3::new(
                                centre.x * tr.scale.x,
                                centre.y * tr.scale.y,
                                centre.z * tr.scale.z,
                            )));
                            min = DVec3::new(min.x.min(c.0.x), min.y.min(c.0.y), min.z.min(c.0.z));
                            max = DVec3::new(max.x.max(c.0.x), max.y.max(c.0.y), max.z.max(c.0.z));
                            ImpostorPlacement {
                                impostor,
                                position: tr.position,
                                rotation: tr.rotation,
                                scale: tr.scale,
                            }
                        })
                        .collect();
                    let count = placements.len() as u64;
                    if count == 0
                        || self.impostors.set_group(key, placements).is_err()
                        || self.impostors.set_range(key, range).is_err()
                    {
                        self.impostors.remove_group(key);
                        continue;
                    }
                    t.group = Some(GroupDraw {
                        key,
                        range,
                        min,
                        max,
                        shown: true,
                        placements: count,
                    });
                }
                _ => {
                    if t.group.take().is_some() {
                        self.impostors.remove_group(key);
                    }
                }
            }
        }
    }

    /// Shows the impostor groups some main perspective view of `views` can see in range and
    /// sets the rest to opacity 0, so the impostor feature skips them without a test each.
    pub fn show_groups(&mut self, views: &[View]) {
        let eyes: Vec<DVec3> = views
            .iter()
            .filter(|v| {
                v.kind != ViewKind::Shadow
                    && matches!(v.projection, Projection::Perspective { .. })
            })
            .map(|v| v.position.0)
            .collect();
        for drawn in self.cells.values_mut() {
            for t in &mut drawn.types {
                let Some(g) = &mut t.group else {
                    continue;
                };
                let shown = eyes.iter().any(|eye| group_in_range(g, *eye));
                if shown != g.shown {
                    self.impostors
                        .set_opacity(g.key, if shown { 1.0 } else { 0.0 });
                    g.shown = shown;
                }
            }
        }
    }
}

/// Whether some point of `g`'s box (grown by the margin) is in its range from `eye`.
fn group_in_range(g: &GroupDraw, eye: DVec3) -> bool {
    let m = GROUP_BOX_MARGIN_M;
    let (lo, hi) = (
        [g.min.x - m, g.min.y - m, g.min.z - m],
        [g.max.x + m, g.max.y + m, g.max.z + m],
    );
    let e = [eye.x, eye.y, eye.z];
    let mut near = 0.0f64;
    let mut far = 0.0f64;
    for i in 0..3 {
        let below = (lo[i] - e[i]).max(0.0);
        let above = (e[i] - hi[i]).max(0.0);
        near += (below + above).powi(2);
        far += (e[i] - lo[i]).abs().max((hi[i] - e[i]).abs()).powi(2);
    }
    let (near, far) = (near.sqrt(), far.sqrt());
    far >= f64::from(g.range.min_distance)
        && (g.range.max_distance <= 0.0 || near < f64::from(g.range.max_distance))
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
                self.apply_ranges(scene, cell);
            }
        }
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.show_groups(ctx.views);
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
            ("foliage.impostor_groups", c.impostor_groups),
            ("foliage.impostor_placements", c.impostor_placements),
            ("foliage.groups_skipped", c.groups_skipped),
            ("foliage.undrawn", c.undrawn),
            ("foliage.spawn_failures", c.spawn_failures),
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
        }
    }

    #[test]
    fn ranges_hand_over_at_the_impostor_distance() {
        for cull in [0.0, 1500.0] {
            let (mesh, imp) = foliage_ranges(&draw(true, cull), 400.0);
            let imp = imp.unwrap();
            assert_eq!(mesh.max_distance, 400.0);
            assert_eq!((imp.min_distance, imp.max_distance), (400.0, cull));
            assert!(!imp.shadows, "the mesh casts at every distance");
            // Exactly one of the two at every distance to the cull distance.
            for d in [0.0, 399.9, 400.0, 400.1, 1000.0, 1499.9] {
                assert!(mesh.in_range(d) != imp.in_range(d), "{cull}: {d} m");
            }
            if cull > 0.0 {
                assert!(!mesh.in_range(cull) && !imp.in_range(cull));
            }
        }
    }

    #[test]
    fn a_type_without_an_impostor_is_drawn_to_its_cull_distance() {
        let (mesh, imp) = foliage_ranges(&draw(false, 250.0), 400.0);
        assert_eq!((mesh, imp), (InstanceCullData::new(0.0, 250.0), None));
        // An impostor that would only start past the cull distance is never drawn.
        let (mesh, imp) = foliage_ranges(&draw(true, 300.0), 400.0);
        assert_eq!((mesh, imp), (InstanceCullData::new(0.0, 300.0), None));
        let (mesh, imp) = foliage_ranges(&draw(false, 0.0), 400.0);
        assert_eq!((mesh, imp), (InstanceCullData::NONE, None));
        // From a type: its cull distance and shadows.
        let mut ty = FoliageType::new("fern", FoliageTier::Persistent, 0.8);
        ty.cull_distance_m = 120.0;
        ty.shadows = ShadowMode::None;
        let d = FoliageTypeDraw::new(&ty, GeometryId(4), MaterialId::DEFAULT, None);
        assert_eq!((d.cull_distance_m, d.cast_shadows), (120.0, false));
        ty.shadows = ShadowMode::Near;
        assert!(FoliageTypeDraw::new(&ty, GeometryId(4), MaterialId::DEFAULT, None).cast_shadows);
    }

    #[test]
    fn group_keys_hold_cell_and_type() {
        let a = CellId::new(0, 511, 512, 0).unwrap();
        let b = CellId::new(0, 512, 511, 0).unwrap();
        let keys = [
            impostor_group_key(a, 0),
            impostor_group_key(a, 1),
            impostor_group_key(b, 0),
            impostor_group_key(b, 1023),
        ];
        for (i, x) in keys.iter().enumerate() {
            for y in &keys[i + 1..] {
                assert_ne!(x, y);
            }
        }
        assert_eq!(impostor_group_key(a, 0), a.to_bits());
        assert_eq!(impostor_group_key(b, 1023) >> 54, 1023);
        let table = FoliageDraw::new(vec![Some(draw(true, 0.0)); MAX_FOLIAGE_DRAW_TYPES + 1]);
        assert!(table.get(1023).is_some());
        assert!(table.get(1024).is_none(), "past the keys' ten bits");
    }

    #[test]
    fn a_group_is_shown_when_some_point_of_its_box_is_in_range() {
        let g = GroupDraw {
            key: 0,
            range: ImpostorRange {
                min_distance: 400.0,
                max_distance: 1000.0,
                shadows: false,
            },
            min: DVec3::new(0.0, 0.0, 0.0),
            max: DVec3::new(100.0, 10.0, 100.0),
            shown: true,
            placements: 1,
        };
        // Inside the box and 300 m from its far corner: all inside the impostor distance.
        assert!(!group_in_range(&g, DVec3::new(50.0, 5.0, 50.0)));
        // 400 m out, the far side is in range.
        assert!(group_in_range(&g, DVec3::new(-350.0, 5.0, 50.0)));
        // Past the cull distance.
        assert!(!group_in_range(&g, DVec3::new(-1001.0, 5.0, 50.0)));
        assert!(group_in_range(&g, DVec3::new(-999.0, 5.0, 50.0)));
    }
}
