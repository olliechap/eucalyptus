//! Persistent foliage drawn (TERR-18) on whatever adapter is present (lavapipe in CI):
//! `forest_dense`'s cooked cells streamed into `FoliageInstances`, drawn as instance batches
//! and impostors, and checked on numbers that hold on any adapter: batches and instances per
//! cell, draws per mesh and LOD, and which instances are drawn as meshes and which as
//! impostors, each exactly once. Each GPU test returns early when there is no adapter.
//!
//! `forest_dense_whole_world` (16 × 16 cells, about 2.1M instances) and `bench_forest_dense`
//! (GPU time on hardware) are ignored.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use euc_ecs::{World, WorldDesc};
use euc_geometry::{
    batch_draws, select_lod, CullStats, CullStatsReader, CullingFeature, ImpostorFeature,
    ImpostorId, Impostors, InstanceCulling,
};
use euc_geometry_build::impostor::{
    BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, GeometryId, Mat4Ext, MaterialId, MeshData, Renderer, RendererDesc,
    RendererSettings, View, ViewId,
};
use euc_rhi::Device;
use euc_terrain::{FoliageCellData, FoliageInstances};
use euc_terrain_cook::forest::{
    forest_dense, ForestDense, BROADLEAF, BUSH, CONIFER, FERN, FOREST_DENSE_CELLS_PER_SIDE, ROCK,
};
use euc_terrain_render::{
    foliage_ranges, FoliageCounters, FoliageDraw, FoliageFeature, FoliageTypeDraw,
    IMPOSTOR_DISTANCE,
};
use euc_world::CellId;

const SIZE: u32 = 160;
/// The LODs of every type's mesh, finest first: their geometric errors in metres.
const ERRORS: [f32; 3] = [0.0, 0.05, 0.3];
/// Cells a side of the block the regular tests draw.
const BLOCK: u32 = 3;
/// The cull's default projected-error threshold (`geo.error_threshold_px`).
const THRESHOLD_PX: f32 = 1.0;

/// The block's ground and cooked foliage, made once for every test.
fn block() -> &'static (ForestDense, Vec<FoliageCellData>) {
    static BLOCK_FOREST: OnceLock<(ForestDense, Vec<FoliageCellData>)> = OnceLock::new();
    BLOCK_FOREST.get_or_init(|| {
        let forest = forest_dense(BLOCK);
        let cells = forest.cook_foliage().expect("forest_dense cooks");
        (forest, cells)
    })
}

/// A box from `min` to `max` with flat faces and outward normals.
fn boxed(min: [f32; 3], max: [f32; 3]) -> MeshData {
    let mut mesh = MeshData::default();
    let c = [0, 1, 2].map(|i| (min[i] + max[i]) * 0.5);
    let h = [0, 1, 2].map(|i| (max[i] - min[i]) * 0.5);
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    for (n, u, v) in faces {
        let base = mesh.positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = [0, 1, 2].map(|i| c[i] + (n[i] + u[i] * a + v[i] * b) * h[i]);
            mesh.positions.push(p);
            mesh.normals.push(n);
        }
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    mesh
}

/// Each persistent type's stand-in mesh (standing on its origin, so its bounds' centre is
/// above it), whether it has an impostor and its cull distance.
fn kinds() -> [(u16, MeshData, bool, f32); 5] {
    [
        (
            CONIFER,
            boxed([-1.5, 0.0, -1.5], [1.5, 12.0, 1.5]),
            true,
            0.0,
        ),
        (
            BROADLEAF,
            boxed([-3.0, 0.0, -3.0], [3.0, 9.0, 3.0]),
            true,
            0.0,
        ),
        (
            BUSH,
            boxed([-1.0, 0.0, -1.0], [1.0, 1.5, 1.0]),
            false,
            150.0,
        ),
        (FERN, boxed([-0.5, 0.0, -0.5], [0.5, 0.6, 0.5]), false, 60.0),
        (
            ROCK,
            boxed([-0.8, -0.2, -0.6], [0.8, 0.7, 0.6]),
            true,
            900.0,
        ),
    ]
}

fn bake(mesh: &MeshData) -> Impostor {
    let sections = [BakeSection {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: 0,
    }];
    let bake_mesh = BakeMesh {
        positions: &mesh.positions,
        normals: &mesh.normals,
        indices: &mesh.indices,
        sections: &sections,
        ..BakeMesh::default()
    };
    let material = BakeMaterial {
        base_color: [0.8, 0.8, 0.8, 1.0],
        roughness: 0.6,
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        layout: ImpostorLayout::Hemisphere,
        frames: 4,
        atlas_px: 128,
        ..ImpostorSettings::default()
    };
    let bake = ImpostorBake::new(&bake_mesh, &[material], &settings).unwrap();
    let frames = (0..bake.frame_count())
        .map(|i| bake.render_frame(i))
        .collect();
    bake.assemble(frames).unwrap().0
}

/// The baked impostors of the types that have one, made once.
fn impostors_baked() -> &'static Vec<(u16, Impostor)> {
    static BAKED: OnceLock<Vec<(u16, Impostor)>> = OnceLock::new();
    BAKED.get_or_init(|| {
        kinds()
            .iter()
            .filter(|k| k.2)
            .map(|(t, mesh, _, _)| (*t, bake(mesh)))
            .collect()
    })
}

/// One drawn type as the CPU twin sees it.
struct Kind {
    geometry: GeometryId,
    /// The mesh's bounds' centre and radius.
    centre: Vec3,
    radius: f32,
    impostor: Option<Impostor>,
    draw: FoliageTypeDraw,
}

struct Rig {
    r: Renderer,
    world: World,
    stats: CullStatsReader,
    impostors: Impostors,
    culling: InstanceCulling,
    kinds: Vec<Option<Kind>>,
}

fn rig(forest: &ForestDense, max_instances: u32) -> Option<Rig> {
    let device = Device::headless().ok()?;
    let desc = RendererDesc {
        settings: RendererSettings {
            max_instances,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    let mut r = Renderer::new(&device, desc).expect("renderer");
    let culling = InstanceCulling::new();
    // Without occlusion every instance in the frustum and in range is kept, so the CPU can
    // say which are.
    let mut cull = CullingFeature::new().with_instance_culling(culling.clone());
    cull.occlusion = false;
    let stats = cull.stats();
    r.add_feature(Box::new(cull)).unwrap();
    let impostors = Impostors::new();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    let types = &forest.scatter_types();
    let mut table: Vec<Option<Kind>> = (0..types.len()).map(|_| None).collect();
    let baked = impostors_baked();
    for (t, mesh, has_impostor, cull_distance) in kinds() {
        let scene = r.scene_mut();
        let lods: Vec<_> = ERRORS
            .iter()
            .map(|e| (scene.meshes_mut().upload(&device, &mesh).unwrap(), *e))
            .collect();
        let geometry = scene.meshes_mut().add_geometry(&lods).unwrap();
        let (centre, radius) = mesh.bounding_sphere();
        let impostor = has_impostor.then(|| {
            baked
                .iter()
                .find(|(k, _)| *k == t)
                .map(|(_, i)| i.clone())
                .unwrap()
        });
        let id: Option<ImpostorId> = impostor
            .as_ref()
            .map(|i| impostors.register(i.clone()).unwrap());
        let mut ty = types[usize::from(t)].clone();
        ty.cull_distance_m = cull_distance;
        let draw = FoliageTypeDraw::new(&ty, geometry, MaterialId::DEFAULT, id);
        table[usize::from(t)] = Some(Kind {
            geometry,
            centre,
            radius,
            impostor,
            draw,
        });
    }
    let draw = FoliageDraw::new(table.iter().map(|k| k.as_ref().map(|k| k.draw)).collect());
    r.add_feature(Box::new(FoliageFeature::new(
        forest.grid,
        draw,
        &impostors,
        culling.clone(),
    )))
    .unwrap();
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(FoliageInstances::default());
    Some(Rig {
        r,
        world,
        stats,
        impostors,
        culling,
        kinds: table,
    })
}

/// The types of `forest_dense`'s scatter, by index.
trait ScatterTypes {
    fn scatter_types(&self) -> Vec<euc_terrain::FoliageType>;
}

impl ScatterTypes for ForestDense {
    fn scatter_types(&self) -> Vec<euc_terrain::FoliageType> {
        self.scatter.types().to_vec()
    }
}

impl Rig {
    fn foliage(&mut self) -> &mut FoliageInstances {
        self.world.resource_mut::<FoliageInstances>().unwrap()
    }

    fn set_distance(&mut self, metres: f64) {
        let used = self.r.apply_settings(&|key| {
            (key == IMPOSTOR_DISTANCE).then_some(SettingValue::Int(metres as i64))
        });
        assert!(used.iter().any(|k| k == IMPOSTOR_DISTANCE));
    }

    /// Extracts and renders one frame of `view`; its cull stats.
    fn frame(&mut self, view: &View) -> CullStats {
        self.r.extract(&self.world);
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        self.stats.read(self.r.device(), view.id).expect("stats")
    }

    fn counters(&self) -> FoliageCounters {
        let c = self.r.feature_counters(FoliageFeature::NAME);
        let get = |name: &str| c.iter().find(|(k, _)| *k == name).map_or(0, |(_, v)| *v);
        FoliageCounters {
            cells: get("foliage.cells"),
            batches: get("foliage.batches"),
            instances: get("foliage.instances"),
            impostor_groups: get("foliage.impostor_groups"),
            impostor_placements: get("foliage.impostor_placements"),
            groups_skipped: get("foliage.groups_skipped"),
            undrawn: get("foliage.undrawn"),
            spawn_failures: get("foliage.spawn_failures"),
            spawned_cells: get("foliage.spawned_cells"),
        }
    }

    fn impostors_drawn(&self) -> u64 {
        self.r
            .feature_counters(ImpostorFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == "impostor.drawn")
            .map_or(0, |(_, v)| v)
    }
}

/// What the CPU twin expects of one view: the instances the cull keeps as `(geometry, LOD)`,
/// the impostor placements drawn, and the instances in the frustum and in their cull range.
struct Expected {
    kept: Vec<(GeometryId, u32)>,
    impostors: u64,
    in_range: u64,
    both: u64,
}

fn expected(
    rig: &Rig,
    forest: &ForestDense,
    cells: &[&FoliageCellData],
    view: &View,
    d: f32,
) -> Expected {
    let origin = WorldPos::ORIGIN;
    let planes = view.view_proj(origin).frustum_planes();
    let inside = |c: Vec3, r: f32| {
        planes
            .iter()
            .all(|q| q[0] * c.x + q[1] * c.y + q[2] * c.z + q[3] >= -r)
    };
    let eye = view.position.relative_to(origin);
    let mut out = Expected {
        kept: Vec::new(),
        impostors: 0,
        in_range: 0,
        both: 0,
    };
    for data in cells {
        let b = data.cell.bounds(&forest.grid);
        let cell_origin = WorldPos(DVec3::new(
            (b.min.0.x + b.max.0.x) * 0.5,
            0.0,
            (b.min.0.z + b.max.0.z) * 0.5,
        ));
        for i in &data.instances {
            let Some(kind) = rig
                .kinds
                .get(usize::from(i.type_index))
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let (mesh_range, impostor_range) = foliage_ranges(&kind.draw, d);
            let s = i.scale();
            let position = cell_origin.offset(i.position()).relative_to(origin);
            let rotation = i.rotation();
            let centre = position + rotation.rotate(kind.centre * s);
            let distance = (centre - eye).length();
            let mesh = inside(centre, kind.radius * s) && mesh_range.in_range(distance);
            if mesh {
                let ppm = view.pixels_per_metre(distance - kind.radius * s);
                let lod = select_lod(&ERRORS, ppm, THRESHOLD_PX) as u32;
                out.kept.push((kind.geometry, lod));
            }
            let mut impostor = false;
            // The impostor's sphere is a little larger than the mesh's (the bake pads it), so
            // at a frustum plane one can be in and the other out.
            let mut impostor_inside = false;
            if let (Some(imp), Some(range)) = (&kind.impostor, impostor_range) {
                let c = Vec3::new(
                    imp.bounds.center[0],
                    imp.bounds.center[1],
                    imp.bounds.center[2],
                );
                let ic = position + rotation.rotate(c * s);
                impostor_inside = inside(ic, imp.bounds.radius * s);
                impostor = impostor_inside && range.in_range((ic - eye).length());
            }
            out.impostors += u64::from(impostor);
            out.both += u64::from(mesh && impostor);
            // In the frustum as whichever stands at this distance, and in the cull range.
            let cull = kind.draw.cull_distance_m;
            let shown_inside = if mesh_range.in_range(distance) || impostor_range.is_none() {
                inside(centre, kind.radius * s)
            } else {
                impostor_inside
            };
            out.in_range += u64::from(shown_inside && (cull <= 0.0 || distance < cull));
        }
    }
    out
}

/// A camera 2 m above the ground at `(x, z)`, looking level towards `(tx, tz)`.
fn standing(forest: &ForestDense, x: f64, z: f64, tx: f64, tz: f64) -> View {
    let terrain = forest.terrain();
    let at = |x: f64, z: f64| {
        let h = terrain.sample(WorldPos(DVec3::new(x, 0.0, z))).height_m;
        WorldPos(DVec3::new(x, h + 2.0, z))
    };
    let eye = at(x, z);
    let target = WorldPos(DVec3::new(tx, eye.0.y, tz));
    View::perspective(ViewId(0), eye, 1.2, SIZE, SIZE).looking_at(target)
}

/// Types with any instance in `data`.
fn types_in(data: &FoliageCellData) -> BTreeSet<u16> {
    data.instances.iter().map(|i| i.type_index).collect()
}

#[test]
fn each_cell_spawns_one_batch_a_type_and_despawns_when_it_leaves() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    rig.set_distance(100.0);
    for data in cells {
        rig.foliage().insert(data.clone());
    }
    let [x0, z0] = forest.origin();
    let view = standing(forest, x0 + 10.0, z0 + 10.0, x0 + 300.0, z0 + 300.0);
    rig.frame(&view);
    let total: usize = cells.iter().map(|c| c.instances.len()).sum();
    let batches: usize = cells.iter().map(|c| types_in(c).len()).sum();
    // Every persistent type has a mesh; the trees and the rock have impostors.
    let groups: usize = cells
        .iter()
        .map(|c| {
            types_in(c)
                .iter()
                .filter(|t| [CONIFER, BROADLEAF, ROCK].contains(t))
                .count()
        })
        .sum();
    let c = rig.counters();
    assert_eq!(c.cells, cells.len() as u64);
    assert_eq!(c.batches, batches as u64);
    assert_eq!(c.instances, total as u64);
    assert_eq!(c.undrawn, 0);
    assert_eq!(c.spawn_failures, 0);
    assert_eq!(rig.r.scene().len() as usize, total);
    assert_eq!(
        rig.culling.len(),
        total,
        "every instance has a draw distance"
    );
    assert_eq!(c.impostor_groups, groups as u64);
    let tree_count: usize = cells
        .iter()
        .flat_map(|c| &c.instances)
        .filter(|i| [CONIFER, BROADLEAF, ROCK].contains(&i.type_index))
        .count();
    assert_eq!(c.impostor_placements, tree_count as u64);
    assert_eq!(rig.impostors.placement_count(), tree_count);
    // The first three cells leave.
    let gone: Vec<CellId> = cells.iter().take(3).map(|c| c.cell).collect();
    for cell in &gone {
        rig.foliage().remove(*cell);
    }
    rig.frame(&view);
    let left: usize = cells.iter().skip(3).map(|c| c.instances.len()).sum();
    let c = rig.counters();
    assert_eq!(c.cells, cells.len() as u64 - 3);
    assert_eq!(c.instances, left as u64);
    assert_eq!(rig.r.scene().len() as usize, left);
    assert_eq!(rig.culling.len(), left);
    let left_trees: usize = cells
        .iter()
        .skip(3)
        .flat_map(|c| &c.instances)
        .filter(|i| [CONIFER, BROADLEAF, ROCK].contains(&i.type_index))
        .count();
    assert_eq!(rig.impostors.placement_count(), left_trees);
    // All of them leave.
    *rig.foliage() = FoliageInstances::default();
    rig.frame(&view);
    assert_eq!(rig.counters().cells, 0);
    assert_eq!(rig.r.scene().len(), 0);
    assert_eq!(rig.impostors.placement_count(), 0);
    assert!(rig.culling.is_empty());
}

#[test]
fn a_replaced_list_is_drawn_afresh() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    let data = &cells[4];
    rig.foliage().insert(data.clone());
    let [x0, z0] = forest.origin();
    let view = standing(forest, x0 + 10.0, z0 + 10.0, x0 + 300.0, z0 + 300.0);
    rig.frame(&view);
    assert_eq!(rig.counters().instances, data.instances.len() as u64);
    // The same cell's list put in again, with its first type gone (a felled stand).
    let first = data.instances[0].type_index;
    let mut fewer = data.clone();
    fewer.instances.retain(|i| i.type_index != first);
    rig.foliage().insert(fewer.clone());
    rig.frame(&view);
    let c = rig.counters();
    assert_eq!(c.spawned_cells, 2);
    assert_eq!(c.instances, fewer.instances.len() as u64);
    assert_eq!(c.batches, types_in(&fewer).len() as u64);
    assert_eq!(rig.r.scene().len() as usize, fewer.instances.len());
    // A frame with nothing new spawns nothing.
    rig.frame(&view);
    assert_eq!(rig.counters().spawned_cells, 2);
}

/// Draws the block from a corner looking across it with the impostor distance at `d`, and
/// checks the frame against the CPU twin. Returns the twin's numbers.
fn check_view(
    rig: &mut Rig,
    forest: &ForestDense,
    cells: &[FoliageCellData],
    view: &View,
    d: f32,
) -> Expected {
    let refs: Vec<&FoliageCellData> = cells.iter().collect();
    let want = expected(rig, forest, &refs, view, d);
    let before = rig.impostors_drawn();
    let s = rig.frame(view);
    let drawn = rig.impostors_drawn() - before;
    assert_eq!(want.both, 0, "no instance is drawn as both");
    assert_eq!(
        want.kept.len() as u64 + want.impostors,
        want.in_range,
        "every instance in range is drawn as one or the other"
    );
    assert_eq!(s.visible as usize, want.kept.len(), "{s:?}");
    assert_eq!(drawn, want.impostors);
    let draws = batch_draws(&want.kept);
    assert_eq!(s.draws as usize, draws.len(), "{s:?} against {draws:?}");
    assert!(s.draws <= 5 * 3, "one draw per mesh and LOD: {s:?}");
    want
}

#[test]
fn every_instance_is_drawn_once_as_mesh_or_impostor() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    rig.set_distance(100.0);
    for data in cells {
        rig.foliage().insert(data.clone());
    }
    let [x0, z0] = forest.origin();
    let view = standing(forest, x0 + 10.0, z0 + 10.0, x0 + 300.0, z0 + 300.0);
    rig.frame(&view);
    let want = check_view(&mut rig, forest, cells, &view, 100.0);
    assert!(want.kept.len() > 500, "meshes near: {}", want.kept.len());
    assert!(want.impostors > 200, "impostors far: {}", want.impostors);
    println!(
        "block {BLOCK}×{BLOCK}: {} meshes, {} impostors, {} in range",
        want.kept.len(),
        want.impostors,
        want.in_range
    );
}

#[test]
fn the_impostor_distance_setting_moves_the_switch() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    rig.set_distance(100.0);
    for data in cells {
        rig.foliage().insert(data.clone());
    }
    let [x0, z0] = forest.origin();
    let view = standing(forest, x0 + 10.0, z0 + 10.0, x0 + 300.0, z0 + 300.0);
    rig.frame(&view);
    let near = check_view(&mut rig, forest, cells, &view, 100.0);
    rig.set_distance(200.0);
    rig.frame(&view);
    let far = check_view(&mut rig, forest, cells, &view, 200.0);
    assert!(far.kept.len() > near.kept.len(), "more meshes at 200 m");
    assert!(far.impostors < near.impostors, "fewer impostors at 200 m");
    // Past the forest every tree is a mesh and no group is drawn.
    rig.set_distance(4000.0);
    rig.frame(&view);
    let all = check_view(&mut rig, forest, cells, &view, 4000.0);
    assert_eq!(all.impostors, 0);
}

#[test]
fn groups_wholly_inside_the_distance_are_skipped() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    rig.set_distance(250.0);
    for data in cells {
        rig.foliage().insert(data.clone());
    }
    // In the middle of the block: the middle cell's groups are wholly inside 250 m.
    let [x0, z0] = forest.origin();
    let mid = forest.side_m() * 0.5;
    let view = standing(
        forest,
        x0 + mid,
        z0 + mid,
        x0 + mid + 100.0,
        z0 + mid + 100.0,
    );
    rig.frame(&view);
    let c = rig.counters();
    assert!(c.groups_skipped > 0, "{c:?}");
    assert!(c.groups_skipped < c.impostor_groups, "{c:?}");
    // Skipping changes nothing that is drawn.
    check_view(&mut rig, forest, cells, &view, 250.0);
}

/// The whole `forest_dense` world's cooked cells, from its worst view: in the middle, at eye
/// height, looking along the diagonal.
fn whole_world() -> (ForestDense, Vec<FoliageCellData>) {
    let forest = forest_dense(FOREST_DENSE_CELLS_PER_SIDE);
    let cells = forest.cook_foliage().expect("forest_dense cooks");
    (forest, cells)
}

fn worst_view(forest: &ForestDense, width: u32, height: u32) -> View {
    let [x0, z0] = forest.origin();
    let mid = forest.side_m() * 0.5;
    let mut view = standing(forest, x0 + mid, z0 + mid, x0 + 2.0 * mid, z0 + 2.0 * mid);
    view.width = width;
    view.height = height;
    view
}

#[test]
#[ignore = "about 2.1M instances: run in release"]
fn forest_dense_whole_world() {
    let (forest, cells) = whole_world();
    let total: usize = cells.iter().map(|c| c.instances.len()).sum();
    let Some(mut rig) = rig(&forest, 4 << 20) else {
        return;
    };
    for data in &cells {
        rig.foliage().insert(data.clone());
    }
    let view = worst_view(&forest, SIZE, SIZE);
    // The GPU scene grows in powers of two, 48 bytes a slot in its largest buffer: an adapter
    // whose storage bindings are smaller (lavapipe's 128 MiB) spawns the world but cannot draw
    // it (a renderer limit: Still open in TERR-18).
    let binding = u64::from((total as u32).next_power_of_two()) * 48;
    let limit = rig.r.device().caps().max_storage_buffer_binding_size;
    let started = std::time::Instant::now();
    rig.r.extract(&rig.world);
    let frame = rig.r.render(&FrameInput {
        views: std::slice::from_ref(&view),
        time: 0.0,
    });
    let spawned = started.elapsed();
    let c = rig.counters();
    println!(
        "forest_dense({FOREST_DENSE_CELLS_PER_SIDE}): {total} instances in {} cells, {} batches, \
         {} impostor groups ({} placements, {} skipped); first frame {spawned:?}",
        c.cells, c.batches, c.impostor_groups, c.impostor_placements, c.groups_skipped,
    );
    assert!(total >= 2_000_000, "{total}");
    assert_eq!(c.instances as usize, total);
    assert_eq!(rig.r.scene().len() as usize, total);
    assert_eq!(c.spawn_failures, 0);
    if binding > limit {
        println!(
            "not drawn: the scene needs a {binding}-byte storage binding, the adapter allows {limit}"
        );
        assert!(frame.is_err());
        return;
    }
    frame.expect("frame");
    let s = rig.stats.read(rig.r.device(), view.id).expect("stats");
    println!("cull {s:?}; impostors drawn {}", rig.impostors_drawn());
    assert!(s.visible > 0 && s.draws <= 5 * 3, "{s:?}");
}

/// GPU milliseconds of the cull, the G-buffer and the impostors per frame over the whole
/// `forest_dense` world from its worst view, at 1440p (the budget's internal resolution).
#[test]
#[ignore = "a benchmark"]
fn bench_forest_dense() {
    const NAME: &str = "euc_terrain::bench_forest_dense";
    let Ok(device) = Device::headless() else {
        println!("{NAME}: not measured: no GPU adapter");
        return;
    };
    let info = device.info();
    if info.is_software() {
        println!(
            "{NAME}: not measured: {} is a software rasteriser",
            info.name
        );
        return;
    }
    if device.caps().timestamp_period_ns <= 0.0 || !device.caps().timestamps_in_encoders {
        println!("{NAME}: not measured: no timestamps inside encoders");
        return;
    }
    let (forest, cells) = whole_world();
    let Some(mut rig) = rig(&forest, 4 << 20) else {
        return;
    };
    for data in &cells {
        rig.foliage().insert(data.clone());
    }
    let view = worst_view(&forest, 2560, 1440);
    rig.r.set_pass_timing(true);
    let mut samples = Vec::new();
    for f in 0..8 + euc_verify_harness::bench::sample_count() {
        rig.r.extract(&rig.world);
        rig.r
            .render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: f as f32 / 60.0,
            })
            .expect("frame");
        if f >= 8
            && let Some((_, passes)) = rig.r.wait_pass_timings()
        {
            let ms: f64 = passes
                .iter()
                .filter(|(name, _)| {
                    [
                        "/geometry.cull",
                        "/geometry.cull_late",
                        "/renderer.gbuffer",
                        "/renderer.gbuffer_late",
                        "/geometry.impostors",
                    ]
                    .iter()
                    .any(|p| name.ends_with(p))
                })
                .map(|(_, ms)| ms)
                .sum();
            samples.push(ms);
        }
    }
    euc_verify_harness::bench::record(NAME, "ms", &samples);
}
