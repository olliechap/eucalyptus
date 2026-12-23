//! GPU tests that water culls nothing under it (GEOM-33) on whatever adapter is present
//! (lavapipe in CI): the occlusion pyramid the next frame's culls read is built before the
//! water writes the G-buffer's depth. A scene under a sea or a lake is held to the *dry* run:
//! a fresh renderer with the same scene, settings and frames, and no water. Each test returns
//! early without an adapter.

mod common;

use common::*;

use std::sync::OnceLock;

use euc_env_render::{OCEAN_COPY_PASS, OCEAN_PASS, WATER_PASS};
use euc_env_water::{OceanSettings, WaterBody, WaterBodyId, WaterShape, WaterWorld};
use euc_geometry::{
    build_meshlets, CullStats, CullStatsReader, CullingFeature, ImpostorCullStats, ImpostorFeature,
    ImpostorPlacement, ImpostorStatsReader, Impostors, InstanceCullData, InstanceCulling,
    MeshletReader, MeshletStats, Meshlets, VIS_CULL_STORAGE_BUFFERS,
};
use euc_geometry_build::impostor::{
    BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
};
use euc_geometry_format::impostor::Impostor;
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameReport, GeometryId, InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData,
    Projection, RenderFeature, View, VisBufferFeature,
};
use euc_rhi::Device;

/// Pixels a side of the view.
const PIXELS: u32 = 256;
const FRAMES: usize = 8;
const TICK: u64 = 4_321;
/// The height of everything under the water.
const BED: f64 = -6.0;
/// The group of impostors: this many a side.
const GROUP_SIDE: usize = 16;

// ----- the water -----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Water {
    Dry,
    Sea,
    /// A square 40 m across.
    Lake,
}

impl Water {
    const WET: [Water; 2] = [Water::Sea, Water::Lake];

    /// Draws it, calm at height 0.
    fn pour(self, rig: &Rig) {
        let mut world = WaterWorld::new(60).unwrap();
        let body = match self {
            Water::Dry => return,
            Water::Sea => {
                world.set_ocean(OceanSettings::calm(0.0), 0, 0).unwrap();
                WaterBody::new(WaterShape::Ocean)
            }
            Water::Lake => {
                let shore = [[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]];
                WaterBody::lake(shore.to_vec(), 0.0, 10.0)
            }
        };
        world.insert(WaterBodyId(1), body).unwrap();
        rig.env.draw_water(&world, TICK, 0.0);
    }

    /// The pass that draws it.
    fn pass(self) -> Option<&'static str> {
        match self {
            Water::Dry => None,
            Water::Sea => Some(OCEAN_PASS),
            Water::Lake => Some(WATER_PASS),
        }
    }
}

/// Where `pass` ran in view 0, among the frame's passes.
fn ran_at(report: &FrameReport, pass: &str) -> Option<usize> {
    let name = format!("view0/{pass}");
    report.passes.iter().position(|p| *p == name)
}

// ----- the scene -----

/// A sphere of `radius`, `rings` by `2 * rings` quads.
fn sphere(radius: f32, rings: u32) -> MeshData {
    let around = 2 * rings;
    let mut positions = Vec::new();
    for ring in 0..=rings {
        let down = ring as f32 / rings as f32 * std::f32::consts::PI;
        for i in 0..=around {
            let a = i as f32 / around as f32 * std::f32::consts::TAU;
            positions.push([
                radius * down.sin() * a.cos(),
                radius * down.cos(),
                radius * down.sin() * a.sin(),
            ]);
        }
    }
    let mut indices = Vec::new();
    for ring in 0..rings {
        for i in 0..around {
            let a = ring * (around + 1) + i;
            let b = a + around + 1;
            indices.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    MeshData::new(positions, indices)
}

/// A 1 m cube as an impostor, baked once for every renderer.
fn baked() -> Impostor {
    static BAKED: OnceLock<Impostor> = OnceLock::new();
    let bake = || {
        let mesh = MeshData::cube(0.5);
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
            frames: 8,
            atlas_px: 512,
            ..ImpostorSettings::default()
        };
        let bake = ImpostorBake::new(&bake_mesh, &[material], &settings).unwrap();
        let frames = (0..bake.frame_count())
            .map(|i| bake.render_frame(i))
            .collect();
        bake.assemble(frames).unwrap().0
    };
    BAKED.get_or_init(bake).clone()
}

/// How a run is set up.
#[derive(Clone, Copy, Debug)]
struct Setup {
    two_pass: bool,
    visbuffer: bool,
}

const SETUPS: [Setup; 4] = [
    Setup {
        two_pass: true,
        visbuffer: false,
    },
    Setup {
        two_pass: false,
        visbuffer: false,
    },
    Setup {
        two_pass: true,
        visbuffer: true,
    },
    Setup {
        two_pass: false,
        visbuffer: true,
    },
];

fn two_pass(rig: &mut Rig, on: bool) {
    let used = rig
        .r
        .apply_settings(&|key| (key == "geo.two_pass_occlusion").then_some(SettingValue::Bool(on)));
    assert_eq!(used, ["geo.two_pass_occlusion"]);
}

/// The renderer with a bed of every kind of thing culling tests, and what reads the culls back.
struct Bed {
    rig: Rig,
    cull: CullStatsReader,
    impostors: ImpostorStatsReader,
    meshlets: MeshletReader,
}

impl Bed {
    /// Everything is centred at [`BED`], in the view of [`above`] and clear of the rest.
    fn new(device: &Device, setup: Setup) -> Self {
        let (impostors, table, meshlets) =
            (Impostors::new(), InstanceCulling::new(), Meshlets::new());
        let culling = CullingFeature::new()
            .with_meshlets(meshlets.clone())
            .with_instance_culling(table.clone())
            .with_impostors(impostors.clone());
        let cull = culling.stats();
        let meshlet_reader = culling.meshlet_reader().unwrap();
        let drawing = ImpostorFeature::new(impostors.clone());
        let impostor_reader = drawing.gpu_stats();
        let mut before: Vec<Box<dyn RenderFeature>> = Vec::new();
        if setup.visbuffer {
            before.push(Box::new(VisBufferFeature::new()));
        }
        before.push(Box::new(culling));
        before.push(Box::new(drawing));
        let mut rig = Rig::around(device, before, Vec::new());
        two_pass(&mut rig, setup.two_pass);
        rig.even_sky([500.0; 3]);

        let red = rig.material(MaterialParams {
            base_color: [0.8, 0.1, 0.1, 1.0],
            ..MaterialParams::default()
        });
        rig.add_box(at(3.0, BED, -3.0), Vec3::ONE, red);
        // Two slabs that switch to their impostor: one past the cross-fade band, one inside it.
        let kind = impostors.register(baked()).unwrap();
        let slab = upload(&mut rig, &MeshData::cube(0.5));
        impostors.set_geometry_impostor(slab, Some(kind)).unwrap();
        for (x, switch_m) in [(1.5, 2.0), (4.0, 9.0)] {
            let id = spawn(&mut rig, slab, at(x, BED, 3.0), red);
            table
                .set(id, InstanceCullData::NONE.with_impostor(switch_m))
                .unwrap();
        }
        let (mesh, bounds) = build_meshlets(sphere(0.5, 12));
        let ball = upload(&mut rig, &mesh);
        meshlets.register(ball, &bounds).unwrap();
        spawn(&mut rig, ball, at(-3.0, BED, 3.0), red);
        let along = |i: usize| -3.0 + 0.3 * (i as f64 - 0.5 * (GROUP_SIDE - 1) as f64);
        let group = (0..GROUP_SIDE * GROUP_SIDE)
            .map(|i| ImpostorPlacement {
                impostor: kind,
                position: at(along(i % GROUP_SIDE), BED, along(i / GROUP_SIDE)),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(0.2, 0.2, 0.2),
            })
            .collect();
        impostors.set_group(1, group).unwrap();
        Self {
            rig,
            cull,
            impostors: impostor_reader,
            meshlets: meshlet_reader,
        }
    }

    fn shoot(&mut self, view: &View) -> Shot {
        let report = self.rig.frame(std::slice::from_ref(view));
        let mut frame = self.rig.read(view.id);
        let device = self.rig.r.device();
        Shot {
            cull: self.cull.read(device, view.id),
            impostors: self.impostors.read(device, view.id),
            meshlets: self.meshlets.read(device, view.id).map(|f| f.stats),
            ids: frame.bytes.swap_remove(3),
            albedo: frame.bytes.swap_remove(0),
            depth: frame.depth,
            report,
        }
    }
}

fn upload(rig: &mut Rig, mesh: &MeshData) -> GeometryId {
    let device = rig.r.device().clone();
    let meshes = rig.r.scene_mut().meshes_mut();
    let handle = meshes.upload(&device, mesh).unwrap();
    meshes.single(handle).unwrap()
}

fn spawn(rig: &mut Rig, geometry: GeometryId, position: WorldPos, by: MaterialId) -> InstanceId {
    let mut desc = InstanceDesc::new(geometry, position);
    desc.material = by;
    rig.r.scene_mut().spawn(desc).unwrap()
}

/// What one frame culled and drew.
struct Shot {
    cull: Option<CullStats>,
    impostors: Option<ImpostorCullStats>,
    meshlets: Option<MeshletStats>,
    albedo: Vec<u8>,
    ids: Vec<u8>,
    depth: Vec<f32>,
    report: FrameReport,
}

impl Shot {
    /// Pixels drawn in the picture's quarter toward `-x` and `-z`, which holds the group alone.
    fn group_pixels(&self) -> usize {
        let (side, half) = (PIXELS as usize, PIXELS as usize / 2);
        (0..half * half)
            .filter(|i| self.depth[i / half * side + i % half] > 0.0)
            .count()
    }
}

/// Straight down from `eye`.
fn down_at(eye: [f64; 3]) -> View {
    View {
        width: PIXELS,
        height: PIXELS,
        ..down_from(eye[0], eye[1], eye[2])
    }
}

/// From 6 m above the water.
fn above() -> View {
    down_at([0.0, 6.0, 0.0])
}

/// One frame a view of the bed under `water`.
fn run(device: &Device, setup: Setup, water: Water, views: &[View]) -> Vec<Shot> {
    let mut bed = Bed::new(device, setup);
    water.pour(&bed.rig);
    let shots = views.iter().map(|view| bed.shoot(view)).collect();
    bed.rig.no_errors();
    shots
}

/// Every way a frame of a run under water differs from the dry run's.
fn differences(name: &str, wet: &[Shot], dry: &[Shot]) -> Vec<String> {
    assert_eq!(wet.len(), dry.len());
    let mut wrong = Vec::new();
    for (i, (wet, dry)) in wet.iter().zip(dry).enumerate() {
        let frame = i + 1;
        if wet.cull != dry.cull {
            wrong.push(format!("frame {frame}: {:?}, dry {:?}", wet.cull, dry.cull));
        }
        if wet.impostors != dry.impostors {
            wrong.push(format!(
                "frame {frame}: {:?}, dry {:?}",
                wet.impostors, dry.impostors
            ));
        }
        if wet.meshlets != dry.meshlets {
            wrong.push(format!(
                "frame {frame}: {:?}, dry {:?}",
                wet.meshlets, dry.meshlets
            ));
        }
        for (target, a, b) in [
            ("albedo", &wet.albedo, &dry.albedo),
            ("ids", &wet.ids, &dry.ids),
        ] {
            assert_eq!(a.len(), b.len());
            let off = a.iter().zip(b).filter(|(a, b)| a != b).count();
            if off > 0 {
                wrong.push(format!("frame {frame}: {off} bytes of {target} differ"));
            }
        }
    }
    wrong
        .into_iter()
        .map(|line| format!("{name}, {line}"))
        .collect()
}

fn assert_same(wrong: &[String]) {
    assert!(wrong.is_empty(), "not the dry run's:\n{}", wrong.join("\n"));
}

/// Whether `device` takes every path the counts are written for: instances switched on the GPU
/// and the visibility buffer's cull. A page at WebGPU's defaults may not, and is held to the dry
/// run alone; a native device must where `EUC_REQUIRE_GPU=1`.
fn counts_hold_on(device: &Device) -> bool {
    let caps = device.caps();
    let takes = caps.gpu_driven() && caps.max_storage_buffers_per_stage >= VIS_CULL_STORAGE_BUFFERS;
    if device.web_profile() || !takes {
        assert!(
            device.web_profile() || !euc_rhi::gpu_required(),
            "EUC_REQUIRE_GPU=1 requires a native device to cull on the GPU"
        );
        eprintln!("held to the dry run alone, without the native counts");
        return false;
    }
    true
}

// ----- the tests -----

#[test]
fn what_lies_under_water_is_drawn() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let counted = counts_hold_on(&device);
    let views = vec![above(); FRAMES];
    let mut wrong = Vec::new();
    for setup in SETUPS {
        let dry = run(&device, setup, Water::Dry, &views);
        if counted {
            println!(
                "{setup:?}, dry: {:?} {:?} {:?}, {} pixels of the group",
                dry[1].cull,
                dry[1].impostors,
                dry[1].meshlets,
                dry[1].group_pixels()
            );
        }
        let wet = Water::WET.map(|water| (water, run(&device, setup, water, &views)));
        for (water, shots) in &wet {
            let name = format!("{setup:?} under {water:?}");
            for shot in shots {
                assert!(ran_at(&shot.report, water.pass().unwrap()).is_some());
            }
            // Every run is made before any is judged, so a failure tells of all of them.
            wrong.extend(differences(&name, shots, &dry));
        }
        if !counted {
            continue;
        }
        for (i, shot) in dry.iter().enumerate() {
            let name = format!("{setup:?}, dry, frame {}", i + 1);
            let c = shot.cull.expect("the instance cull ran");
            assert_eq!(
                [c.tested, c.visible, c.impostors, c.occlusion_culled, c.late],
                [4, 3, 2, 0, 0],
                "{name}: {c:?}"
            );
            let g = shot.impostors.expect("the impostor cull ran");
            assert_eq!(
                [g.tested, g.drawn, g.occlusion_culled],
                [256, 256, 0],
                "{name}: {g:?}"
            );
            let m = shot.meshlets.expect("the meshlet cull ran");
            assert!(m.visible > 0, "{name}: {m:?}");
            let pixels = shot.group_pixels();
            assert!(pixels >= 1_000, "{name}: {pixels} pixels of the group");
        }
    }
    assert_same(&wrong);
}

#[test]
fn an_eye_that_moves_agrees_with_the_dry_scene() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let step = |i: usize| i as f64;
    let sideways: Vec<View> = (0..FRAMES)
        .map(|i| down_at([0.1 * step(i), 6.0, 0.0]))
        .collect();
    // From 2 m over the surface to 1.5 m under it.
    let sinking: Vec<View> = (0..FRAMES)
        .map(|i| down_at([0.0, 2.0 - 0.5 * step(i), 0.0]))
        .collect();
    let mut wrong = Vec::new();
    for (path, views) in [("sideways", sideways), ("sinking", sinking)] {
        for setup in SETUPS {
            let dry = run(&device, setup, Water::Dry, &views);
            for water in Water::WET {
                let wet = run(&device, setup, water, &views);
                assert!(ran_at(&wet[0].report, water.pass().unwrap()).is_some());
                let name = format!("{path}, {setup:?} under {water:?}");
                wrong.extend(differences(&name, &wet, &dry));
            }
        }
    }
    assert_same(&wrong);
}

/// The sea does not draw in an orthographic view; a lake does.
#[test]
fn an_orthographic_lake_hides_nothing() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let flat = View {
        projection: Projection::Orthographic {
            height: 13.0,
            near: 0.1,
            far: 400.0,
        },
        ..above()
    };
    let views = vec![flat; FRAMES];
    let mut wrong = Vec::new();
    for setup in SETUPS {
        let dry = run(&device, setup, Water::Dry, &views);
        let wet = run(&device, setup, Water::Lake, &views);
        for shot in &wet {
            assert!(ran_at(&shot.report, WATER_PASS).is_some());
        }
        wrong.extend(differences(&format!("{setup:?}"), &wet, &dry));
    }
    assert_same(&wrong);
}

/// The pyramid still hides what is behind something solid, under water too.
#[test]
fn the_seabed_still_hides() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    if !device.caps().gpu_driven() {
        return;
    }
    for on in [true, false] {
        let culling = CullingFeature::new();
        let stats = culling.stats();
        let mut rig = Rig::around(&device, vec![Box::new(culling)], Vec::new());
        two_pass(&mut rig, on);
        rig.add_box(
            at(0.0, -3.0, 0.0),
            Vec3::new(4.0, 0.5, 4.0),
            MaterialId::DEFAULT,
        );
        rig.add_box(
            at(0.0, BED, 0.0),
            Vec3::new(0.5, 0.5, 0.5),
            MaterialId::DEFAULT,
        );
        Water::Sea.pour(&rig);
        let view = above();
        for frame in 1..=FRAMES {
            let report = rig.frame(std::slice::from_ref(&view));
            assert!(ran_at(&report, OCEAN_PASS).is_some());
            let s = stats.read(&device, view.id).unwrap();
            let want = if frame == 1 { [2, 0, 0] } else { [1, 1, 0] };
            assert_eq!(
                [s.visible, s.occlusion_culled, s.late],
                want,
                "two passes {on}, frame {frame}: {s:?}"
            );
        }
        rig.no_errors();
    }
}

#[test]
fn the_pyramid_is_built_before_the_water() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    for culling_first in [true, false] {
        for on in [true, false] {
            let culling: Vec<Box<dyn RenderFeature>> = vec![Box::new(CullingFeature::new())];
            let mut rig = if culling_first {
                Rig::around(&device, culling, Vec::new())
            } else {
                Rig::around(&device, Vec::new(), culling)
            };
            two_pass(&mut rig, on);
            rig.add_box(at(0.0, BED, 0.0), Vec3::ONE, MaterialId::DEFAULT);
            Water::Sea.pour(&rig);
            let report = rig.frame(&[above()]);
            let name = format!("culling first {culling_first}, two passes {on}");
            let late = ran_at(&report, "renderer.gbuffer_late");
            assert_eq!(late.is_some(), on, "{name}: {:?}", report.passes);
            let order: Vec<usize> = ["geometry.hzb", OCEAN_COPY_PASS, OCEAN_PASS]
                .into_iter()
                .map(|pass| {
                    ran_at(&report, pass)
                        .unwrap_or_else(|| panic!("{name}: no {pass} in {:?}", report.passes))
                })
                .collect();
            assert!(
                late.into_iter().chain(order).is_sorted_by(|a, b| a < b),
                "{name}: {:?}",
                report.passes
            );
            rig.no_errors();
        }
    }
}
