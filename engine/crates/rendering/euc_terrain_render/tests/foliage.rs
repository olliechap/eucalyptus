//! Persistent foliage drawn (TERR-18) on whatever adapter is present (lavapipe in CI):
//! `forest_dense`'s cooked cells streamed into `FoliageInstances`, drawn as instance batches
//! that switch to impostors per instance on the GPU (GEOM-24), and checked on numbers that
//! hold on any adapter: batches and instances per cell, draws per mesh and LOD, and which
//! instances are drawn as meshes and which as impostors, each exactly once, in main and shadow
//! views. Each GPU test returns early when there is no adapter.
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
    FrameInput, GeometryId, Mat4Ext, MaterialId, MeshData, RenderFeature, RenderWorld, Renderer,
    RendererDesc, RendererSettings, View, ViewId, ViewKind, DRAW_ARGS_STRIDE, DRAW_BINS,
};
use euc_rhi::Device;
use euc_terrain::{FoliageCellData, FoliageInstanceId, FoliageInstances};
use euc_terrain_cook::forest::{
    forest_dense, ForestDense, BROADLEAF, BUSH, CONIFER, FERN, FOREST_DENSE_CELLS_PER_SIDE, ROCK,
};
use euc_terrain_render::{
    foliage_cull, FoliageCounters, FoliageDraw, FoliageFeature, FoliageTypeDraw, IMPOSTOR_DISTANCE,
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
    let device = Device::headless_for_test()?;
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
    let impostors = Impostors::new();
    let mut cull = CullingFeature::new()
        .with_instance_culling(culling.clone())
        .with_impostors(impostors.clone());
    cull.occlusion = false;
    // The twin counts GEOM-24's hard switch, each instance once; the cross-fade band, where an
    // instance is both, is geometry's test (GEOM-25).
    cull.imposter_fade_m = 0.0;
    let stats = cull.stats();
    r.add_feature(Box::new(cull)).unwrap();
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
            impostor_instances: get("foliage.impostor_instances"),
            undrawn: get("foliage.undrawn"),
            spawn_failures: get("foliage.spawn_failures"),
            full_layout: get("foliage.full_layout"),
            spawned_cells: get("foliage.spawned_cells"),
        }
    }
}

/// What the CPU twin expects of one view: the instances the cull keeps as `(geometry, LOD)`,
/// those it hands to the impostor path, and the instances in the frustum and in their cull
/// range.
struct Expected {
    kept: Vec<(GeometryId, u32)>,
    impostors: u64,
    in_range: u64,
}

/// What `view` draws of `cells` with the impostor distance at `d`. A shadow view tests no
/// range and keeps only casters; it switches at the distance from `eye`, the frame's main
/// view's camera.
fn expected(
    rig: &Rig,
    forest: &ForestDense,
    cells: &[&FoliageCellData],
    view: &View,
    eye: WorldPos,
    d: f32,
) -> Expected {
    let origin = WorldPos::ORIGIN;
    let shadow = view.kind == ViewKind::Shadow;
    let planes = view.view_proj(origin).frustum_planes();
    let inside = |c: Vec3, r: f32| {
        planes
            .iter()
            .all(|q| q[0] * c.x + q[1] * c.y + q[2] * c.z + q[3] >= -r)
    };
    let view_eye = view.position.relative_to(origin);
    let eye = eye.relative_to(origin);
    let mut out = Expected {
        kept: Vec::new(),
        impostors: 0,
        in_range: 0,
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
            if shadow && !kind.draw.cast_shadows {
                continue;
            }
            let cull = foliage_cull(&kind.draw, d);
            let s = i.scale();
            let position = cell_origin.offset(i.position()).relative_to(origin);
            let centre = position + i.rotation().rotate(kind.centre * s);
            if !inside(centre, kind.radius * s) {
                continue;
            }
            // The switch: from the camera in a main view, from the main view's in a shadow
            // view, which tests no range.
            let distance = (centre - if shadow { eye } else { view_eye }).length();
            let (mesh, impostor) = if shadow {
                let far = cull.imposter_distance > 0.0 && distance >= cull.imposter_distance;
                (!far, far)
            } else {
                (cull.draws_mesh(distance), cull.draws_impostor(distance))
            };
            if mesh {
                let at = (centre - view_eye).length();
                let ppm = view.pixels_per_metre(at - kind.radius * s);
                let lod = select_lod(&ERRORS, ppm, THRESHOLD_PX) as u32;
                out.kept.push((kind.geometry, lod));
            }
            out.impostors += u64::from(impostor);
            out.in_range += u64::from(mesh || impostor);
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
    let tree_count: usize = cells
        .iter()
        .flat_map(|c| &c.instances)
        .filter(|i| [CONIFER, BROADLEAF, ROCK].contains(&i.type_index))
        .count();
    assert!(groups > 0);
    assert_eq!(c.impostor_instances, tree_count as u64);
    // No placements: the instances switch on the GPU, their geometries mapped to impostors.
    assert_eq!(rig.impostors.placement_count(), 0);
    for kind in rig.kinds.iter().flatten() {
        assert_eq!(
            rig.impostors.geometry_impostor(kind.geometry),
            kind.draw.impostor
        );
    }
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
    assert_eq!(c.impostor_instances, left_trees as u64);
    // All of them leave.
    *rig.foliage() = FoliageInstances::default();
    rig.frame(&view);
    assert_eq!(rig.counters().cells, 0);
    assert_eq!(rig.r.scene().len(), 0);
    assert_eq!(rig.counters().impostor_instances, 0);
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

#[test]
fn a_felled_tree_is_no_longer_drawn() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    let data = &cells[4];
    rig.foliage().insert(data.clone());
    let [x0, z0] = forest.origin();
    let view = standing(forest, x0 + 10.0, z0 + 10.0, x0 + 300.0, z0 + 300.0);
    rig.frame(&view);
    let all = data.instances.len() as u64;
    assert_eq!(rig.counters().instances, all);
    // Two trees felled (TERR-10): the cell is drawn again without them; ids are unchanged.
    for index in [0, 7] {
        let id = FoliageInstanceId {
            cell: data.cell,
            index,
        };
        let key = rig.foliage().removal(id).unwrap().key;
        assert_eq!(rig.foliage().mark_removed(data.cell, key), 1);
    }
    rig.frame(&view);
    let c = rig.counters();
    assert_eq!(c.spawned_cells, 2);
    assert_eq!(c.instances, all - 2);
    assert_eq!(rig.r.scene().len() as u64, all - 2);
    // Nothing new: nothing spawned.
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
    let want = expected(rig, forest, &refs, view, view.position, d);
    let s = rig.frame(view);
    assert_eq!(s.visible as usize, want.kept.len(), "{s:?}");
    assert_eq!(u64::from(s.impostors), want.impostors, "{s:?}");
    // Every instance in the frustum and in range is drawn once, as one or the other.
    assert_eq!(u64::from(s.visible + s.impostors), want.in_range, "{s:?}");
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
    // Past the forest every tree is a mesh.
    rig.set_distance(4000.0);
    rig.frame(&view);
    let all = check_view(&mut rig, forest, cells, &view, 4000.0);
    assert_eq!(all.impostors, 0);
}

/// A shadow view over the middle of the block with the main view: far casters cast their
/// impostors. It crashed lavapipe until GEOM-27 (a uniform load in a branch no lane takes).
#[test]
fn far_trees_cast_their_impostors_shadow() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    rig.set_distance(100.0);
    for data in cells {
        rig.foliage().insert(data.clone());
    }
    let [x0, z0] = forest.origin();
    let main = standing(forest, x0 + 10.0, z0 + 10.0, x0 + 300.0, z0 + 300.0);
    // A shadow view over the middle of the block, from above.
    let mid = forest.side_m() * 0.5;
    let target = WorldPos(DVec3::new(x0 + mid, 0.0, z0 + mid));
    let shadow = View::shadow(
        ViewId(1),
        target.offset(Vec3::new(30.0, 400.0, 20.0)),
        forest.side_m() as f32,
        1000.0,
        256,
    )
    .looking_at(target);
    let refs: Vec<&FoliageCellData> = cells.iter().collect();
    let want = expected(&rig, forest, &refs, &shadow, main.position, 100.0);
    rig.r.extract(&rig.world);
    for _ in 0..2 {
        rig.r
            .render(&FrameInput {
                views: &[main.clone(), shadow.clone()],
                time: 0.0,
            })
            .expect("frame");
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
    let s = rig.stats.read(rig.r.device(), shadow.id).expect("stats");
    println!(
        "shadow: {} meshes, {} impostors; {s:?}",
        want.kept.len(),
        want.impostors
    );
    // Near casters cast their meshes, far ones their impostors, measured from the main view.
    assert_eq!(s.visible as usize, want.kept.len(), "{s:?}");
    assert_eq!(u64::from(s.impostors), want.impostors, "{s:?}");
    assert!(want.impostors > 100 && want.kept.len() > 100);
    // Without a main view, a shadow view keeps every caster's mesh.
    for _ in 0..2 {
        rig.r
            .render(&FrameInput {
                views: std::slice::from_ref(&shadow),
                time: 0.0,
            })
            .expect("frame");
    }
    let s = rig.stats.read(rig.r.device(), shadow.id).expect("stats");
    assert_eq!(s.impostors, 0);
    assert_eq!(s.visible as u64, want.in_range, "{s:?}");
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
    let started = std::time::Instant::now();
    rig.r.extract(&rig.world);
    let frame = rig.r.render(&FrameInput {
        views: std::slice::from_ref(&view),
        time: 0.0,
    });
    let spawned = started.elapsed();
    let c = rig.counters();
    let compact = rig.r.scene().compact_len();
    let counts = format!(
        "forest_dense({FOREST_DENSE_CELLS_PER_SIDE}): {total} instances in {} cells, {} batches, \
         {compact} compact, full_layout {}, {} switching to impostors; first frame {spawned:?}",
        c.cells, c.batches, c.full_layout, c.impostor_instances,
    );
    println!("{counts}");
    // The counts and the compact layout first, whichever way the frame went.
    assert!(total >= 2_000_000, "{total}");
    assert_eq!(c.spawn_failures, 0);
    assert_eq!(c.instances as usize, total);
    assert_eq!(rig.r.scene().len() as usize, total);
    // TERR-34: every instance in the compact static layout, so the scene's tables fit a
    // 128 MiB storage binding (lavapipe's and WebGPU's).
    assert_eq!(c.full_layout, 0);
    assert_eq!(compact as usize, total);
    assert_eq!(rig.r.scene().static_cell_count() as u64, c.cells);
    // The cull binds its draw arguments whole, `DRAW_BINS` a slot of the scene's capacity. Two
    // outcomes only: past the device's limit the frame fails naming it (the cull's prepare,
    // TERR-34), and within it the frame draws.
    let caps = rig.r.device().caps();
    let (limit_name, limit) = if caps.max_buffer_size < caps.max_storage_buffer_binding_size {
        ("max_buffer_size", caps.max_buffer_size)
    } else {
        (
            "max_storage_buffer_binding_size",
            caps.max_storage_buffer_binding_size,
        )
    };
    let need = u64::from(rig.r.scene().capacity()) * u64::from(DRAW_BINS) * DRAW_ARGS_STRIDE;
    let errors = rig.r.device().take_validation_errors();
    if need > limit {
        // Removed by GEOM-30: forest_dense must draw on lavapipe.
        let err = match frame {
            Ok(_) => {
                panic!("{counts}: drawn without error past {limit_name} {limit} B (need {need} B)")
            }
            Err(e) => e.to_string(),
        };
        assert!(
            err.contains("geometry.draw_args")
                && err.contains(&format!("{need} B"))
                && err.contains(&format!("{limit_name} {limit} B")),
            "{err}"
        );
        assert_eq!(errors, Vec::new(), "nothing reached the backend");
        println!("refused: geometry.draw_args {need} B > {limit_name} {limit} B");
        return;
    }
    if let Err(e) = frame {
        panic!("{counts}: not drawn within {limit_name} {limit} B (need {need} B): {e}");
    }
    assert_eq!(errors, Vec::new());
    let s = rig.stats.read(rig.r.device(), view.id).expect("stats");
    println!("drawn: cull {s:?}");
    assert!(s.visible > 0 && s.draws <= 5 * 3, "{s:?}");
}

/// TERR-34, in debug on the 3 x 3 block: each cell's foliage spawns into a static cell of its
/// own, every instance in the compact layout and inside that cell's frame.
#[test]
fn foliage_instances_are_compact() {
    let (forest, cells) = block();
    let Some(mut rig) = rig(forest, 1 << 20) else {
        return;
    };
    // A feature of the test's own, so its batches and static cells can be read.
    let draw = FoliageDraw::new(
        rig.kinds
            .iter()
            .map(|k| k.as_ref().map(|k| k.draw))
            .collect(),
    );
    let mut feature =
        FoliageFeature::new(forest.grid, draw, &rig.impostors, InstanceCulling::new());
    let mut instances = FoliageInstances::default();
    for data in cells {
        instances.insert(data.clone());
    }
    feature.sync(Some(&instances));
    feature.update_scene(rig.r.scene_mut(), &RenderWorld::new());
    let c = feature.counters();
    let total: usize = cells.iter().map(|c| c.instances.len()).sum();
    assert_eq!(c.instances as usize, total);
    assert_eq!((c.spawn_failures, c.full_layout), (0, 0));
    let scene = rig.r.scene();
    assert_eq!(scene.compact_len() as usize, total);
    assert_eq!(scene.static_cell_count() as usize, cells.len());
    let mut indices = BTreeSet::new();
    for data in cells {
        let static_cell = feature.static_cell(data.cell).expect("a static cell");
        let frame = scene.static_cell_frame(static_cell).unwrap();
        assert_eq!(
            scene.static_cell_len(static_cell),
            Some(data.instances.len() as u32)
        );
        let mut index = None;
        for t in types_in(data) {
            for &id in &feature.batch(data.cell, t).unwrap().instances {
                assert_eq!(scene.is_compact(id), Some(true));
                let record = scene.static_instance(id).unwrap();
                assert!(frame.contains(scene.pose(id).unwrap().0));
                assert_eq!(*index.get_or_insert(record.cell()), record.cell());
            }
        }
        assert!(
            indices.insert(index.unwrap()),
            "one static cell a foliage cell"
        );
    }
    // A cell that leaves takes its static cell and its instances with it.
    instances.remove(cells[0].cell);
    feature.sync(Some(&instances));
    feature.update_scene(rig.r.scene_mut(), &RenderWorld::new());
    let scene = rig.r.scene();
    assert_eq!(scene.static_cell_count() as usize, cells.len() - 1);
    assert_eq!(scene.len() as usize, total - cells[0].instances.len());
}

/// GPU milliseconds of the cull, the G-buffer and the impostors per frame over the whole
/// `forest_dense` world from its worst view, at 1440p (the budget's internal resolution).
#[test]
#[ignore = "a benchmark"]
fn bench_forest_dense() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    const NAME: &str = "euc_terrain::bench_forest_dense";
    let Some(device) = Device::headless_for_test() else {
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
