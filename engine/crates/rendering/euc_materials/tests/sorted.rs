//! The draws sorted by material (REND-68): the same picture as recording the whole scene once for
//! each material, from the draws of each material alone.

use std::time::Duration;

use euc_geometry::CullingFeature;
use euc_materials::{
    Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime,
    MaterialSettings, NodeOp, SharedRuntime,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    GeometryId, InstanceDesc, InstanceId, Mat4, MaterialId, MeshData, PipelineKind, Renderer,
    RendererDesc, RendererSettings, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 128;
/// Things in the scene, and materials on them.
const THINGS: usize = 48;
const MATERIALS: usize = 8;

/// How a scene is drawn.
#[derive(Clone, Copy, Debug)]
struct Path {
    culled: bool,
    pipeline: PipelineKind,
    things: usize,
    materials: usize,
}

impl Path {
    fn small(culled: bool, pipeline: PipelineKind) -> Self {
        Self {
            culled,
            pipeline,
            things: THINGS,
            materials: MATERIALS,
        }
    }
}

struct Scene {
    r: Renderer,
    materials: Vec<MaterialId>,
    geometries: Vec<GeometryId>,
    things: Vec<InstanceId>,
}

fn place(i: usize) -> WorldPos {
    let (x, y, z) = (i % 8, i / 8, i * 7 % 5);
    WorldPos(DVec3::new(
        x as f64 - 3.5,
        y as f64 - 2.5,
        -(z as f64) * 3.0,
    ))
}

/// Every fifth thing is inside out.
fn scale(i: usize) -> Vec3 {
    let x = if i.is_multiple_of(5) { -1.0 } else { 1.0 };
    Vec3::new(x, 1.0, 1.0)
}

fn turn(i: usize) -> Quat {
    Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), i as f32 * 0.7)
}

/// Flat colours, a two-sided one and a masked one among them.
fn add_materials(r: &mut Renderer, runtime: &SharedRuntime, count: usize) -> Vec<MaterialId> {
    let mut runtime = runtime.lock().unwrap();
    (0..count)
        .map(|i| {
            let masked = i % 4 == 3;
            let domain = if masked {
                MaterialDomain::Masked
            } else {
                MaterialDomain::Surface
            };
            let mut graph = MaterialGraph::new(domain);
            let part = |n: usize| (i * n % count) as f32 / count as f32 + 0.05;
            let value = [part(1), part(3), part(5), 1.0];
            let colour = graph.add(NodeOp::Color { value });
            graph.connect_output(colour, "out", "base_color");
            let name = format!("m{i}");
            runtime.add_material(Material::new(&name, graph)).unwrap();
            let mut instance = MaterialInstance::new(format!("i{i}"), name);
            instance.two_sided = Some(i % 3 == 1);
            runtime.add_instance(r.scene_mut(), instance).unwrap()
        })
        .collect()
}

/// A cube, a mesh of three LODs that differ in size, an open sheet and a skinned cube.
fn add_geometries(r: &mut Renderer) -> Vec<GeometryId> {
    let device = r.device().clone();
    let meshes = r.scene_mut().meshes_mut();
    let mut skinned = MeshData::cube(0.3);
    skinned.joints = vec![[0; 4]; skinned.positions.len()];
    skinned.weights = vec![[1.0, 0.0, 0.0, 0.0]; skinned.positions.len()];
    let mut upload = |mesh: &MeshData| meshes.upload(&device, mesh).unwrap();
    let cube = upload(&MeshData::cube(0.4));
    let lods = [0.45, 0.35, 0.25].map(|half| upload(&MeshData::cube(half)));
    let sheet = upload(&MeshData::new(
        vec![
            [-0.4, -0.4, 0.0],
            [0.4, -0.4, 0.0],
            [0.4, 0.4, 0.0],
            [-0.4, 0.4, 0.0],
        ],
        vec![0, 1, 2, 0, 2, 3],
    ));
    let skinned = upload(&skinned);
    vec![
        meshes.single(cube).unwrap(),
        meshes
            .add_geometry(&[(lods[0], 0.0), (lods[1], 0.05), (lods[2], 0.1)])
            .unwrap(),
        meshes.single(sheet).unwrap(),
        meshes.single(skinned).unwrap(),
    ]
}

impl Scene {
    fn new(path: Path, sorted: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let desc = RendererDesc {
            settings: RendererSettings {
                pipeline: path.pipeline,
                ..RendererSettings::default()
            },
            ..RendererDesc::default()
        };
        let mut r = Renderer::new(&device, desc).expect("renderer");
        if path.culled {
            r.add_feature(Box::new(CullingFeature::new())).unwrap();
        }
        let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
            .expect("runtime")
            .shared();
        let feature = MaterialFeature::new(runtime.clone());
        let feature = if sorted {
            feature
        } else {
            feature.without_sort()
        };
        r.add_feature(Box::new(feature)).unwrap();
        let materials = add_materials(&mut r, &runtime, path.materials);
        let geometries = add_geometries(&mut r);
        let mut scene = Self {
            r,
            materials,
            geometries,
            things: Vec::new(),
        };
        for i in 0..path.things {
            scene.spawn(i);
        }
        // The first frames put the materials' flags on the GPU, and last frame's depth. The first
        // on the visibility buffer asks for its resolves too, so wait again: under the WebGPU
        // profile it draws other LODs than the raster that stands in for them.
        for _ in 0..3 {
            runtime.lock().unwrap().wait_idle(Duration::from_secs(120));
            scene.picture();
        }
        Some(scene)
    }

    fn spawn(&mut self, i: usize) {
        let kind = i * 5 % self.geometries.len();
        let mut desc = InstanceDesc::new(self.geometries[kind], place(i));
        desc.material = self.materials[i % self.materials.len()];
        desc.rotation = turn(i);
        desc.scale = scale(i);
        let scene = self.r.scene_mut();
        let thing = scene.spawn(desc).unwrap();
        if kind == 3 {
            scene.set_skin(thing, &[Mat4::IDENTITY]).unwrap();
        }
        self.things.push(thing);
    }

    fn picture(&mut self) -> Vec<u8> {
        let eye = WorldPos(DVec3::new(0.0, 0.0, 7.0));
        let view = View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN);
        self.r
            .render_and_capture(std::slice::from_ref(&view), view.id)
            .expect("frame")
            .to_rgba8()
            .expect("rgba8")
    }

    fn counter(&self, name: &str) -> u64 {
        let counters = self.r.feature_counters(MaterialFeature::NAME);
        counters
            .iter()
            .find(|(n, _)| *n == name)
            .expect("counter")
            .1
    }

    /// Changes what a sorted table is made from, one thing of each kind.
    fn change(&mut self, step: usize) {
        let (things, materials) = (&self.things, &self.materials);
        let scene = self.r.scene_mut();
        match step {
            0 => scene.set_material(things[9], materials[6]).unwrap(),
            1 => {
                let flipped = Vec3::new(-scale(17).x, 1.0, 1.0);
                scene
                    .set_transform(things[17], place(17), turn(17), flipped)
                    .unwrap();
            }
            2 => scene.set_geometry(things[20], self.geometries[1]).unwrap(),
            3 => {
                scene.despawn(things[3]);
            }
            4 => self.spawn(3),
            _ => unreachable!(),
        }
    }
}

fn compare(path: Path) {
    let (Some(mut sorted), Some(mut whole)) = (Scene::new(path, true), Scene::new(path, false))
    else {
        return;
    };
    let first = sorted.picture();
    assert!(first == whole.picture(), "{path:?}");
    let colours: std::collections::HashSet<&[u8; 4]> = first.as_chunks().0.iter().collect();
    assert!(
        colours.len() > MATERIALS,
        "{path:?}: {} colours",
        colours.len()
    );

    // Nothing changed, so the table stood.
    let tables = sorted.counter("sort.tables");
    sorted.picture();
    whole.picture();
    assert_eq!(sorted.counter("sort.tables"), tables, "{path:?}");

    for step in 0..5 {
        sorted.change(step);
        whole.change(step);
        assert!(
            sorted.picture() == whole.picture(),
            "{path:?}, change {step}"
        );
        assert_eq!(
            sorted.counter("sort.tables"),
            tables + step as u64 + 1,
            "{path:?}, change {step}"
        );
        // The history a change leaves is the same too.
        assert!(
            sorted.picture() == whole.picture(),
            "{path:?}, after {step}"
        );
    }

    // At most a draw for each LOD of each thing, whatever the number of materials.
    let (few, many) = (
        sorted.counter("raster.draws"),
        whole.counter("raster.draws"),
    );
    println!("{path:?}: {few} draws sorted, {many} whole");
    assert!(few <= 2 * THINGS as u64, "{path:?}: {few} draws");
    assert!(many > 2 * few, "{path:?}: {many} against {few}");
}

#[test]
fn sorted_draws_match_the_whole_scene_from_the_cpus_lists() {
    compare(Path::small(false, PipelineKind::Deferred));
}

#[test]
fn sorted_draws_match_the_whole_scene_from_the_culls_lists() {
    compare(Path::small(true, PipelineKind::Deferred));
}

/// The masked materials, which the visibility buffer leaves to the raster.
#[test]
fn sorted_draws_match_the_whole_scene_beside_the_visibility_buffer() {
    compare(Path::small(true, PipelineKind::VisBuffer));
}

/// Two cameras in one frame: each view's lists are sorted apart.
#[test]
fn sorted_draws_match_the_whole_scene_in_two_views_of_one_frame() {
    let path = Path::small(true, PipelineKind::Deferred);
    let (Some(mut sorted), Some(mut whole)) = (Scene::new(path, true), Scene::new(path, false))
    else {
        return;
    };
    let mut pictures = Vec::new();
    for read in [0, 1] {
        let views = [(0, 0.0, 7.0), (1, 4.0, 3.0)].map(|(id, x, z)| {
            let eye = WorldPos(DVec3::new(x, 0.0, z));
            View::perspective(ViewId(id), eye, 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
        });
        let [a, b] = [&mut sorted, &mut whole].map(|scene| {
            let captured = scene.r.render_and_capture(&views, views[read].id);
            captured.expect("frame").to_rgba8().expect("rgba8")
        });
        assert!(a == b, "view {read}");
        pictures.push(a);
    }
    assert!(pictures[0] != pictures[1]);
}

/// Materials on nothing at all record no draws.
#[test]
fn materials_on_nothing_record_no_draws() {
    let path = Path {
        things: 0,
        ..Path::small(true, PipelineKind::Deferred)
    };
    let Some(mut scene) = Scene::new(path, true) else {
        return;
    };
    scene.picture();
    assert_eq!(scene.counter("raster.draws"), 0);
}

/// The size a game reported: 400 things with 63 materials. Prints what a frame takes each way:
/// `cargo test -p euc_materials --release --test sorted -- --ignored --nocapture`.
#[test]
#[ignore = "prints timings"]
fn bench_many_materials() {
    let _alone = euc_verify_harness::bench::exclusive();
    for culled in [false, true] {
        for sorted in [false, true] {
            let path = Path {
                things: 400,
                materials: 63,
                ..Path::small(culled, PipelineKind::Deferred)
            };
            let Some(mut scene) = Scene::new(path, sorted) else {
                return;
            };
            let mut ms: Vec<f64> = (0..15)
                .map(|_| {
                    let start = std::time::Instant::now();
                    scene.picture();
                    start.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            println!(
                "culled {culled}, sorted {sorted}: {} draws, {:.1} ms (middle of 15)",
                scene.counter("raster.draws"),
                ms[7]
            );
        }
    }
}

/// What a frame costs when a thing comes or goes in each, which makes the table again.
#[test]
#[ignore = "prints timings"]
fn bench_things_that_come_and_go() {
    let _alone = euc_verify_harness::bench::exclusive();
    for things in [400, 10_000] {
        let path = Path {
            things,
            materials: 16,
            ..Path::small(true, PipelineKind::Deferred)
        };
        let Some(mut scene) = Scene::new(path, true) else {
            return;
        };
        for changing in [false, true] {
            let mut ms: Vec<f64> = (0..15)
                .map(|i| {
                    let start = std::time::Instant::now();
                    if changing {
                        scene.r.scene_mut().despawn(scene.things[i]);
                        scene.spawn(i);
                    }
                    scene.picture();
                    start.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            println!("{things} things, changing {changing}: {:.1} ms", ms[7]);
        }
    }
}
