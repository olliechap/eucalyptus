//! The visibility buffer geometry produces under the renderer's `visbuffer` pipeline (GEOM-13),
//! on whatever adapter is present (lavapipe in CI). Each test returns early when there is no
//! adapter or the adapter cannot run the pipeline.

#[path = "../../euc_renderer/tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::io::Write;

use common::{neighbourhood_edge, Capture, Frame};
use euc_geometry::{
    build_meshlets, CullStats, CullingFeature, Impostors, InstanceCullData, InstanceCulling,
    Meshlets, VisFrame, VIS_CULL_STORAGE_BUFFERS, VIS_RASTER_LATE_PASS, VIS_RASTER_PASS,
};
use euc_math::{DVec3, WorldPos};
use euc_renderer::test_scene::{uv_sphere, SharedScene};
use euc_renderer::vis::{clusters_of, VertexSource, VisCluster};
use euc_renderer::visbuffer::{
    id_raster_draws, VIS_CLASSIFY_PASS, VIS_RASTER_PASS as RENDERER_RASTER_PASS,
};
use euc_renderer::{
    FrameInput, GeometryId, GpuScene, InstanceDesc, MeshData, PipelineKind, Renderer, RendererDesc,
    RendererSettings, View, ViewId, VisBufferFeature, GBUFFER_ALBEDO, GBUFFER_EMISSIVE,
    GBUFFER_MOTION, GBUFFER_NORMAL,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A renderer on `pipeline` with `culling`, a capture of the G-buffer, and culling's readers.
struct Rig {
    r: Renderer,
    capture: Capture,
    stats: euc_geometry::CullStatsReader,
    vis: euc_geometry::VisReader,
}

impl Rig {
    fn new(device: &Device, pipeline: PipelineKind, culling: CullingFeature) -> Self {
        let desc = RendererDesc {
            settings: RendererSettings {
                pipeline,
                ..RendererSettings::default()
            },
            ..RendererDesc::default()
        };
        let mut r = Renderer::new(device, desc).expect("renderer");
        let capture = Capture::new();
        let (stats, vis) = (culling.stats(), culling.vis_reader());
        r.add_feature(Box::new(culling)).unwrap();
        r.add_feature(Box::new(capture.clone())).unwrap();
        Self {
            r,
            capture,
            stats,
            vis,
        }
    }

    fn frame(&mut self, view: &View) -> Vec<String> {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame")
            .passes
            .clone()
    }

    fn stats(&self) -> CullStats {
        self.stats.read(self.r.device(), ViewId(0)).expect("stats")
    }

    fn records(&self) -> VisFrame {
        self.vis.read(self.r.device(), ViewId(0)).expect("records")
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters(VisBufferFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
    }

    fn cube(&mut self, half: f32) -> GeometryId {
        let device = self.r.device().clone();
        let meshes = self.r.scene_mut().meshes_mut();
        let mesh = meshes.upload(&device, &MeshData::cube(half)).unwrap();
        meshes.single(mesh).unwrap()
    }
}

fn gpu_driven() -> Option<Device> {
    let device = Device::headless_for_test()?;
    device.caps().gpu_driven().then_some(device)
}

/// Whether culling on `device` takes the vis cull, whose records these tests read: the engine's
/// gate (`CullingFeature`'s build) wants [`VIS_CULL_STORAGE_BUFFERS`] storage buffers in a stage
/// and indirect draws with a first instance, which a page at WebGPU's default 8 does not have.
/// Where it is not taken one line says so and what the test does instead (`instead`). In ci
/// (`EUC_REQUIRE_GPU=1`) a device without the web profile must take it, so a native adapter that
/// lost the capability fails instead of passing silently (reviews/p4w-pr914-review.md D1).
fn vis_cull_taken(device: &Device, instead: &str) -> bool {
    let caps = device.caps();
    if caps.indirect_first_instance
        && caps.max_storage_buffers_per_stage >= VIS_CULL_STORAGE_BUFFERS
    {
        return true;
    }
    let test = std::thread::current().name().unwrap_or("?").to_owned();
    let line = format!(
        "{test} {instead}: the vis cull is not taken (indirect_first_instance={}, storage per \
         stage={}, needs {VIS_CULL_STORAGE_BUFFERS})",
        caps.indirect_first_instance, caps.max_storage_buffers_per_stage
    );
    assert!(
        !euc_rhi::gpu_required() || device.web_profile(),
        "{line}; EUC_REQUIRE_GPU=1 requires a native device to take it"
    );
    // Straight to the handle, past the test harness's capture, so a passing run shows it.
    let _ = writeln!(std::io::stderr(), "{line}");
    false
}

/// A GPU-driven device whose culling writes the records, or `None` with a line saying why (the
/// path a page takes is checked by
/// `without_the_record_writing_cull_the_renderer_draws_the_visibility_buffer` and by
/// `culled_visbuffer_matches_culled_deferred_on_the_shared_scene`).
fn vis_culled() -> Option<Device> {
    gpu_driven().filter(|device| vis_cull_taken(device, "skipped"))
}

/// Each slot's records, sorted, from every group.
fn by_slot(frame: &VisFrame) -> BTreeMap<u32, Vec<VisCluster>> {
    let mut slots: BTreeMap<u32, Vec<VisCluster>> = BTreeMap::new();
    for record in frame.records() {
        slots.entry(record.slot).or_default().push(*record);
    }
    for records in slots.values_mut() {
        records.sort_by_key(|r| r.first_index);
    }
    slots
}

/// What the instance cull writes for `slot` at `lod`: [`clusters_of`] its range.
fn expected(scene: &GpuScene, slot: u32, lod: u32) -> Vec<VisCluster> {
    let (_, geometry, _) = scene
        .draw_items()
        .find(|(s, _, _)| *s == slot)
        .expect("drawn slot");
    let range = scene.meshes().lod_range(geometry, lod as usize).unwrap();
    let source = if range.skinned {
        VertexSource::Skinned
    } else {
        VertexSource::Static
    };
    clusters_of(slot, lod, range, source)
}

/// The slots an id raster draws.
fn drawable(scene: &GpuScene) -> Vec<u32> {
    scene
        .draw_items()
        .filter(|(slot, _, flags)| {
            flags & euc_renderer::FLAG_HIDDEN == 0
                && scene
                    .slot_material(*slot)
                    .is_some_and(|m| id_raster_draws(scene.uploaded_material_flags(m)))
        })
        .map(|(slot, _, _)| slot)
        .collect()
}

/// The shared scene's frame 1 through culling on `pipeline`.
fn shared(device: &Device, pipeline: PipelineKind) -> (Frame, Rig, Vec<String>) {
    let mut rig = Rig::new(device, pipeline, CullingFeature::new());
    let shared = SharedScene::build(device, rig.r.scene_mut()).expect("shared scene");
    rig.frame(&SharedScene::view(0));
    shared.pose(rig.r.scene_mut(), 1).unwrap();
    let passes = rig.frame(&SharedScene::view(1));
    (rig.capture.read(device, ViewId(0)), rig, passes)
}

#[test]
fn culled_visbuffer_matches_culled_deferred_on_the_shared_scene() {
    let Some(device) = gpu_driven() else {
        return;
    };
    let (raster, _, _) = shared(&device, PipelineKind::Deferred);
    let (vis, rig, passes) = shared(&device, PipelineKind::VisBuffer);
    assert_eq!(device.take_validation_errors(), Vec::new());
    if !vis_cull_taken(&device, "checks the fallback the caps choose") {
        // A default culling feature under these caps (a page's) takes the fallback: no records,
        // the renderer's own raster, and the same picture (reviews/p4w-pr914-review.md D2).
        assert_eq!(rig.counter("produced"), 0);
        assert!(
            passes.contains(&format!("view0/{RENDERER_RASTER_PASS}")),
            "{passes:?}"
        );
        assert!(
            !passes.contains(&format!("view0/{VIS_RASTER_PASS}")),
            "{passes:?}"
        );
        assert_matches(&raster, &vis);
        return;
    }
    // Culling produces the ids; the renderer classifies them and draws none itself.
    assert_eq!(rig.counter("active"), 1);
    assert_eq!(rig.counter("produced"), 1);
    assert_eq!(rig.counter("clusters"), 0);
    assert!(!passes.contains(&format!("view0/{RENDERER_RASTER_PASS}")));
    for pass in [VIS_RASTER_PASS, VIS_CLASSIFY_PASS] {
        assert!(
            passes.contains(&format!("view0/{pass}")),
            "{pass}: {passes:?}"
        );
    }
    // Every drawable instance is kept here, and has exactly its LOD's records.
    let s = rig.stats();
    assert_eq!((s.frustum_culled, s.occlusion_culled), (0, 0), "{s:?}");
    let frame = rig.records();
    let slots = by_slot(&frame);
    let scene = rig.r.scene();
    assert_eq!(
        slots.keys().copied().collect::<Vec<_>>(),
        drawable(scene),
        "{frame:?}"
    );
    for (slot, records) in &slots {
        assert_eq!(
            records,
            &expected(scene, *slot, records[0].lod),
            "slot {slot}"
        );
    }
    assert_eq!(s.clusters as usize, frame.records().count());
    assert_matches(&raster, &vis);
}

/// A row of LOD'd spheres, one off to the side, and one behind a wall, through culling.
fn lod_row(rig: &mut Rig) -> ([u32; 3], u32, u32, u32) {
    let device = rig.r.device().clone();
    let meshes = rig.r.scene_mut().meshes_mut();
    // 2048, 512 and 128 triangles: 16, 4 and 1 records.
    let lods: Vec<_> = [(32, 32), (16, 16), (8, 8)]
        .into_iter()
        .map(|(rings, segments)| {
            meshes
                .upload(&device, &uv_sphere(0.5, rings, segments))
                .unwrap()
        })
        .collect();
    let sphere = meshes
        .add_geometry(&[(lods[0], 0.0), (lods[1], 0.03), (lods[2], 0.1)])
        .unwrap();
    let wall = rig.cube(1.5);
    let small = rig.cube(0.3);
    let scene = rig.r.scene_mut();
    let mut spawn = |geometry, p: WorldPos| {
        let id = scene.spawn(InstanceDesc::new(geometry, p)).unwrap();
        scene.slot(id).unwrap()
    };
    let row = [
        spawn(sphere, at(-0.9, 0.6, -1.6)),
        spawn(sphere, at(0.0, 1.1, -3.0)),
        spawn(sphere, at(1.6, 2.0, -7.0)),
    ];
    let aside = spawn(sphere, at(0.0, 0.0, 6.0));
    let wall = spawn(wall, at(0.0, -1.0, -4.0));
    let hidden = spawn(small, at(0.0, -1.0, -9.0));
    (row, aside, wall, hidden)
}

#[test]
fn the_records_follow_culling_and_its_lods() {
    let Some(device) = vis_culled() else {
        return;
    };
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    let mut frames = Vec::new();
    for pipeline in [PipelineKind::Deferred, PipelineKind::VisBuffer] {
        let mut rig = Rig::new(&device, pipeline, CullingFeature::new());
        let (row, aside, wall, hidden) = lod_row(&mut rig);
        rig.frame(&view);
        rig.frame(&view);
        let s = rig.stats();
        assert_eq!(
            (s.tested, s.frustum_culled, s.occlusion_culled, s.visible),
            (6, 1, 1, 4),
            "{s:?}"
        );
        // Near, middle and far spheres at LODs 0, 1 and 2.
        assert_eq!(s.lods, [2, 1, 1, 0], "{s:?}");
        if pipeline == PipelineKind::VisBuffer {
            let frame = rig.records();
            let slots = by_slot(&frame);
            assert_eq!(
                slots.keys().copied().collect::<Vec<_>>(),
                vec![row[0], row[1], row[2], wall]
            );
            assert!(!slots.contains_key(&aside) && !slots.contains_key(&hidden));
            let scene = rig.r.scene();
            for (slot, lod) in [(row[0], 0), (row[1], 1), (row[2], 2), (wall, 0)] {
                assert_eq!(slots[&slot], expected(scene, slot, lod), "slot {slot}");
            }
            assert_eq!(slots[&row[0]].len(), 16);
            assert_eq!(s.clusters, 16 + 4 + 1 + 1);
            assert_eq!(s.late_clusters, 0);
            let ids = rig.capture.read(&device, ViewId(0)).ids();
            assert!(ids.iter().any(|&id| id & 0x0fff_ffff == row[2] + 1));
        }
        frames.push(rig.capture.read(&device, ViewId(0)));
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
    assert_matches(&frames[0], &frames[1]);
}

#[test]
fn a_disoccluded_instance_is_in_the_visibility_buffer_the_same_frame() {
    let Some(device) = vis_culled() else {
        return;
    };
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, CullingFeature::new());
    let small = rig.cube(0.3);
    let wall = rig.cube(1.0);
    let scene = rig.r.scene_mut();
    scene
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -3.0)))
        .unwrap();
    let id = scene
        .spawn(InstanceDesc::new(small, at(0.0, 0.0, -8.0)))
        .unwrap();
    let cube = scene.slot(id).unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    rig.frame(&view);
    rig.frame(&view);
    assert_eq!(rig.stats().occlusion_culled, 1);
    assert!(!by_slot(&rig.records()).contains_key(&cube));
    // Three metres right the cube is clear of the wall: the late cull writes its record, and
    // the late raster draws it over the first pass's ids.
    let view = View::perspective(ViewId(0), at(3.0, 0.0, 0.0), 1.0, SIZE, SIZE);
    let passes = rig.frame(&view);
    assert!(passes.contains(&format!("view0/{VIS_RASTER_LATE_PASS}")));
    let s = rig.stats();
    assert_eq!((s.visible, s.late, s.late_clusters), (2, 1, 1), "{s:?}");
    let frame = rig.records();
    assert_eq!(frame.late, [1, 0, 0]);
    let late = *frame.groups[0].last().unwrap();
    assert_eq!(late.slot, cube);
    let ids = rig.capture.read(&device, ViewId(0)).ids();
    assert!(
        ids.iter().any(|&id| id & 0x0fff_ffff == cube + 1),
        "the cube is not drawn"
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn meshlet_and_plain_instances_are_each_drawn_once() {
    let Some(device) = vis_culled() else {
        return;
    };
    let meshlets = Meshlets::new();
    let culling = CullingFeature::new().with_meshlets(meshlets.clone());
    let meshlet_reader = culling.meshlet_reader().unwrap();
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
    let (mesh, bounds) = build_meshlets(uv_sphere(0.5, 16, 32));
    let r_device = rig.r.device().clone();
    let meshes = rig.r.scene_mut().meshes_mut();
    let handle = meshes.upload(&r_device, &mesh).unwrap();
    let by_meshlet = meshes.single(handle).unwrap();
    meshlets.register(by_meshlet, &bounds).unwrap();
    let plain = rig.cube(0.4);
    let scene = rig.r.scene_mut();
    let mut spawn = |geometry, x: f64| {
        let id = scene
            .spawn(InstanceDesc::new(geometry, at(x, 0.0, -3.0)))
            .unwrap();
        scene.slot(id).unwrap()
    };
    let (a, b) = (spawn(by_meshlet, -0.7), spawn(plain, 0.7));
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    rig.frame(&view);
    let s = rig.stats();
    let m = meshlet_reader.read(&device, ViewId(0)).unwrap();
    assert_eq!(device.take_validation_errors(), Vec::new());
    let frame = rig.records();
    let slots = by_slot(&frame);
    // The cube's one record is the instance cull's; the sphere's are the meshlets' survivors.
    assert_eq!(s.clusters, 1, "{s:?}");
    assert_eq!(slots[&b], expected(rig.r.scene(), b, 0));
    assert_eq!(slots[&a].len() as u32, m.stats.visible, "{:?}", m.stats);
    assert!(
        m.stats.visible > 0 && m.stats.cone_culled > 0,
        "{:?}",
        m.stats
    );
    let range = rig.r.scene().meshes().lod_range(by_meshlet, 0).unwrap();
    for record in &slots[&a] {
        let local = record.first_index - range.first_index;
        assert!(bounds
            .iter()
            .any(|m| m.first_index == local && m.triangles == record.triangles));
    }
    assert_eq!(m.groups, frame.groups);
    // Both are in the ids.
    let ids = rig.capture.read(&device, ViewId(0)).ids();
    for slot in [a, b] {
        assert!(
            ids.iter().any(|&id| id & 0x0fff_ffff == slot + 1),
            "slot {slot}"
        );
    }
    // The renderer builds no records of its own.
    assert_eq!(rig.counter("clusters"), 0);
    assert_eq!(rig.counter("produced"), 1);
}

/// The two frames: the same ids but at triangle edges, and the same G-buffer within rounding.
fn assert_matches(raster: &Frame, vis: &Frame) {
    let (w, h) = (raster.width, raster.height);
    assert_eq!((vis.width, vis.height), (w, h));
    let (ids_r, ids_v) = (raster.ids(), vis.ids());
    let differ: Vec<usize> = (0..ids_r.len()).filter(|&i| ids_r[i] != ids_v[i]).collect();
    let inner = differ
        .iter()
        .filter(|&&i| !neighbourhood_edge(&ids_r, w, h, i))
        .count();
    assert_eq!(
        inner,
        0,
        "{} pixels differ, {inner} away from edges",
        differ.len()
    );
    assert!(
        differ.len() * 200 <= ids_r.len(),
        "{} of {} pixels differ",
        differ.len(),
        ids_r.len()
    );
    let same = |i: usize| ids_r[i] == ids_v[i] && !neighbourhood_edge(&ids_r, w, h, i);
    let (depth_r, depth_v) = (raster.depth(), vis.depth());
    let (albedo_r, albedo_v) = (
        &raster.textures[GBUFFER_ALBEDO],
        &vis.textures[GBUFFER_ALBEDO],
    );
    let (normal_r, normal_v) = (
        &raster.textures[GBUFFER_NORMAL],
        &vis.textures[GBUFFER_NORMAL],
    );
    for i in (0..ids_r.len()).filter(|&i| same(i)) {
        assert!((depth_r[i] - depth_v[i]).abs() <= 1e-6, "depth at {i}");
        for c in 0..4 {
            assert!(
                albedo_r[4 * i + c].abs_diff(albedo_v[4 * i + c]) <= 1,
                "albedo at {i}"
            );
        }
        // Half floats: within a few units in the last place.
        for c in 0..4 {
            let at = 8 * i + 2 * c;
            let r = u16::from_le_bytes([normal_r[at], normal_r[at + 1]]);
            let v = u16::from_le_bytes([normal_v[at], normal_v[at + 1]]);
            assert!(
                r.abs_diff(v) <= 8 || (r & 0x7fff) + (v & 0x7fff) <= 8,
                "normal at {i}"
            );
        }
    }
    // Motion within 2e-3, and the emissive alpha's shading-model word bit for bit, as the
    // renderer's own comparison checks them.
    let (motion_r, motion_v) = (
        &raster.textures[GBUFFER_MOTION],
        &vis.textures[GBUFFER_MOTION],
    );
    let (emissive_r, emissive_v) = (
        &raster.textures[GBUFFER_EMISSIVE],
        &vis.textures[GBUFFER_EMISSIVE],
    );
    let half_at = |bytes: &[u8], at: usize| half(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    for i in (0..ids_r.len()).filter(|&i| same(i)) {
        for c in 0..2 {
            let (r, v) = (
                half_at(motion_r, 4 * i + 2 * c),
                half_at(motion_v, 4 * i + 2 * c),
            );
            assert!((r - v).abs() <= 2e-3, "motion at {i}: {r} against {v}");
        }
        assert_eq!(
            emissive_r[8 * i + 6..8 * i + 8],
            emissive_v[8 * i + 6..8 * i + 8],
            "model word at {i}"
        );
    }
}

fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let man = (bits & 0x3ff) as f32;
    sign * match exp {
        0 => man * 2f32.powi(-24),
        31 => f32::INFINITY,
        e => (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

#[test]
fn a_reused_geometry_id_gets_records_for_its_new_mesh() {
    let Some(device) = vis_culled() else {
        return;
    };
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    let mut frames = Vec::new();
    for pipeline in [PipelineKind::Deferred, PipelineKind::VisBuffer] {
        let mut rig = Rig::new(&device, pipeline, CullingFeature::new());
        let cube = rig.cube(0.2);
        let id = rig
            .r
            .scene_mut()
            .spawn(InstanceDesc::new(cube, at(0.0, 0.0, -3.0)))
            .unwrap();
        let slot = rig.r.scene().slot(id).unwrap();
        rig.frame(&view);
        // The cube's geometry goes and a sphere of thousands of triangles takes its id.
        let r_device = rig.r.device().clone();
        let meshes = rig.r.scene_mut().meshes_mut();
        meshes.remove_geometry(cube);
        let mesh = meshes.upload(&r_device, &uv_sphere(0.8, 32, 64)).unwrap();
        assert_eq!(meshes.single(mesh).unwrap(), cube);
        rig.frame(&view);
        if pipeline == PipelineKind::VisBuffer {
            let frame = rig.records();
            assert_eq!(frame.groups[0], expected(rig.r.scene(), slot, 0));
            assert!(frame.groups[0].len() > 1);
        }
        frames.push(rig.capture.read(&device, ViewId(0)));
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
    let covered = |f: &Frame| f.ids().iter().filter(|&&id| id != 0).count();
    assert!(covered(&frames[0]) > 600, "{}", covered(&frames[0]));
    assert_matches(&frames[0], &frames[1]);
}

fn culling_counter(rig: &Rig, name: &str) -> u64 {
    rig.r
        .feature_counters(CullingFeature::NAME)
        .into_iter()
        .find(|(k, _)| *k == name)
        .map_or(0, |(_, v)| v)
}

#[test]
fn per_instance_cpu_work_runs_only_when_the_slots_change() {
    let Some(device) = vis_culled() else {
        return;
    };
    let meshlets = Meshlets::new();
    let culling = CullingFeature::new().with_meshlets(meshlets.clone());
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
    let (mesh, bounds) = build_meshlets(uv_sphere(0.5, 8, 16));
    let r_device = rig.r.device().clone();
    let meshes = rig.r.scene_mut().meshes_mut();
    let handle = meshes.upload(&r_device, &mesh).unwrap();
    let sphere = meshes.single(handle).unwrap();
    meshlets.register(sphere, &bounds).unwrap();
    let cube = rig.cube(0.1);
    let scene = rig.r.scene_mut();
    let mut cubes = Vec::new();
    for k in 0..200 {
        let p = at(
            (k % 20) as f64 * 0.3 - 3.0,
            (k / 20) as f64 * 0.3 - 1.5,
            -6.0,
        );
        cubes.push(scene.spawn(InstanceDesc::new(cube, p)).unwrap());
    }
    scene
        .spawn(InstanceDesc::new(sphere, at(0.0, 0.0, -3.0)))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    let scans = |rig: &Rig| {
        (
            culling_counter(rig, "vis.instance_scans"),
            culling_counter(rig, "meshlet.item_scans"),
        )
    };
    for _ in 0..3 {
        rig.frame(&view);
    }
    assert_eq!(scans(&rig), (1, 1));
    // Moving instances changes nothing on the CPU side.
    rig.r
        .scene_mut()
        .set_transform(
            cubes[0],
            at(0.0, 2.0, -6.0),
            euc_math::Quat::IDENTITY,
            euc_math::Vec3::ONE,
        )
        .unwrap();
    rig.frame(&view);
    assert_eq!(scans(&rig), (1, 1));
    // A new instance does.
    rig.r
        .scene_mut()
        .spawn(InstanceDesc::new(cube, at(0.0, -1.0, -4.0)))
        .unwrap();
    rig.frame(&view);
    assert_eq!(scans(&rig), (2, 2));
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_frozen_view_keeps_its_records() {
    let Some(device) = vis_culled() else {
        return;
    };
    for freeze in [true, false] {
        let mut culling = CullingFeature::new();
        culling.freeze = freeze;
        let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
        let cube = rig.cube(0.5);
        let id = rig
            .r
            .scene_mut()
            .spawn(InstanceDesc::new(cube, at(0.0, 0.0, -3.0)))
            .unwrap();
        let slot = rig.r.scene().slot(id).unwrap();
        rig.frame(&View::perspective(
            ViewId(0),
            WorldPos::ORIGIN,
            1.0,
            SIZE,
            SIZE,
        ));
        assert_eq!(
            by_slot(&rig.records())[&slot],
            expected(rig.r.scene(), slot, 0)
        );
        // Past the cube, it is behind the camera: a frozen view still has its record.
        rig.frame(&View::perspective(
            ViewId(0),
            at(0.0, 0.0, -6.0),
            1.0,
            SIZE,
            SIZE,
        ));
        let records = rig.records();
        assert_eq!(by_slot(&records).contains_key(&slot), freeze, "{records:?}");
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn without_the_record_writing_cull_the_renderer_draws_the_visibility_buffer() {
    let Some(device) = gpu_driven() else {
        return;
    };
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    let mut frames = Vec::new();
    for pipeline in [PipelineKind::Deferred, PipelineKind::VisBuffer] {
        let meshlets = Meshlets::new();
        let culling = CullingFeature::new()
            .with_meshlets(meshlets.clone())
            .without_vis_cull();
        let mut rig = Rig::new(&device, pipeline, culling);
        let (mesh, bounds) = build_meshlets(uv_sphere(0.5, 16, 32));
        let r_device = rig.r.device().clone();
        let meshes = rig.r.scene_mut().meshes_mut();
        let handle = meshes.upload(&r_device, &mesh).unwrap();
        let sphere = meshes.single(handle).unwrap();
        meshlets.register(sphere, &bounds).unwrap();
        let cube = rig.cube(0.4);
        let scene = rig.r.scene_mut();
        scene
            .spawn(InstanceDesc::new(sphere, at(-0.7, 0.0, -3.0)))
            .unwrap();
        scene
            .spawn(InstanceDesc::new(cube, at(0.7, 0.0, -3.0)))
            .unwrap();
        let passes = rig.frame(&view);
        if pipeline == PipelineKind::VisBuffer {
            // Neither the meshlet ids nor any record of culling's: the renderer's raster draws.
            assert_eq!(rig.counter("produced"), 0);
            assert!(passes.contains(&format!("view0/{RENDERER_RASTER_PASS}")));
            assert!(
                !passes.contains(&format!("view0/{VIS_RASTER_PASS}")),
                "{passes:?}"
            );
        }
        frames.push(rig.capture.read(&device, ViewId(0)));
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
    assert_matches(&frames[0], &frames[1]);
}

#[test]
fn draws_stay_inside_their_regions_when_the_records_overflow() {
    let Some(device) = vis_culled() else {
        return;
    };
    let culling = CullingFeature::new().with_record_cap(2);
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
    let r_device = rig.r.device().clone();
    let meshes = rig.r.scene_mut().meshes_mut();
    let mesh = meshes.upload(&r_device, &uv_sphere(0.5, 32, 32)).unwrap();
    let sphere = meshes.single(mesh).unwrap();
    rig.r
        .scene_mut()
        .spawn(InstanceDesc::new(sphere, at(0.0, 0.0, -3.0)))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    rig.frame(&view);
    let s = rig.stats();
    let frame = rig.records();
    assert_eq!(device.take_validation_errors(), Vec::new());
    // The cull meant to write more records than fit; the draws were clamped to the region.
    assert!(s.clusters > 2, "{s:?}");
    assert_eq!(frame.capacity, 2);
    assert_eq!(frame.draws[1], 2, "{:?}", frame.draws);
    for g in 0..3 {
        assert!(
            frame.draws[g * 4 + 1] <= frame.capacity,
            "{:?}",
            frame.draws
        );
        assert!(
            frame.draws[12 + g * 4 + 1] <= frame.capacity,
            "{:?}",
            frame.draws
        );
    }
    // Every id names a record inside the regions.
    let ids = rig.capture.read(&device, ViewId(0)).ids();
    assert!(ids.iter().any(|&id| id != 0));
    for &id in &ids {
        if let Some((cluster, _)) = euc_renderer::vis::decode_vis_id(id) {
            assert!(frame.cluster(cluster).is_some(), "cluster {cluster}");
        }
    }
}

/// GEOM-18: a record space bounded below what the scene could write keeps the culls producing
/// the visibility buffer, inside its bound, and counts what it dropped.
#[test]
fn a_bounded_record_space_keeps_culling_and_counts_what_it_drops() {
    let Some(device) = vis_culled() else {
        return;
    };
    // Four records a group: 192 bytes.
    let bound = 3 * 4 * 16;
    let culling = CullingFeature::new().with_record_bytes(bound);
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
    let r_device = rig.r.device().clone();
    let meshes = rig.r.scene_mut().meshes_mut();
    // 2,048 triangles: 16 records.
    let mesh = meshes.upload(&r_device, &uv_sphere(0.5, 32, 32)).unwrap();
    let sphere = meshes.single(mesh).unwrap();
    rig.r
        .scene_mut()
        .spawn(InstanceDesc::new(sphere, at(0.0, 0.0, -3.0)))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    rig.frame(&view);
    let s = rig.stats();
    let frame = rig.records();
    assert_eq!(device.take_validation_errors(), Vec::new());
    assert_eq!(frame.capacity, 4);
    assert!(3 * frame.capacity as u64 * 16 <= bound);
    assert_eq!(s.clusters, 16, "{s:?}");
    assert_eq!(frame.groups[0].len(), 4);
    assert_eq!(frame.dropped, [12, 0, 0]);
    // Culling still made the ids; the renderer's unculled raster did not take over.
    assert_eq!(rig.counter("produced"), 1);
    assert_eq!(rig.counter("clusters"), 0);
    assert!(rig
        .capture
        .read(&device, ViewId(0))
        .ids()
        .iter()
        .any(|&id| id != 0));
    // Unbounded, nothing is dropped.
    let mut free = Rig::new(&device, PipelineKind::VisBuffer, CullingFeature::new());
    let r_device = free.r.device().clone();
    let meshes = free.r.scene_mut().meshes_mut();
    let mesh = meshes.upload(&r_device, &uv_sphere(0.5, 32, 32)).unwrap();
    let sphere = meshes.single(mesh).unwrap();
    free.r
        .scene_mut()
        .spawn(InstanceDesc::new(sphere, at(0.0, 0.0, -3.0)))
        .unwrap();
    free.frame(&view);
    assert_eq!(free.records().dropped, [0, 0, 0]);
}

/// A sphere drawn by meshlets with `lods` LODs (the finer ones 2,048, 512 and 128 triangles).
fn meshlet_sphere(rig: &mut Rig, meshlets: &Meshlets, lods: usize) -> GeometryId {
    let device = rig.r.device().clone();
    let (finest, bounds) = build_meshlets(uv_sphere(0.5, 32, 32));
    let meshes = rig.r.scene_mut().meshes_mut();
    let mut handles = vec![(meshes.upload(&device, &finest).unwrap(), 0.0)];
    for (k, (rings, segments)) in [(16, 16), (8, 8)].into_iter().take(lods - 1).enumerate() {
        let mesh = meshes
            .upload(&device, &uv_sphere(0.5, rings, segments))
            .unwrap();
        handles.push((mesh, [0.03, 0.1][k]));
    }
    let geometry = meshes.add_geometry(&handles).unwrap();
    meshlets.register(geometry, &bounds).unwrap();
    geometry
}

/// A row of meshlet spheres ahead of the camera.
fn meshlet_row(rig: &mut Rig, geometry: GeometryId, count: usize) -> Vec<u32> {
    let scene = rig.r.scene_mut();
    (0..count)
        .map(|i| {
            let x = (i % 4) as f64 * 1.1 - 1.65;
            let y = (i / 4) as f64 * 1.1 - 1.1;
            let id = scene
                .spawn(InstanceDesc::new(geometry, at(x, y, -4.5)))
                .unwrap();
            scene.slot(id).unwrap()
        })
        .collect()
}

fn sorted(frame: &VisFrame) -> Vec<(u32, u32, u32)> {
    let mut all: Vec<_> = frame
        .records()
        .map(|r| (r.slot, r.first_index, r.triangles))
        .collect();
    all.sort_unstable();
    all
}

/// GEOM-17: with one workgroup a dispatch row, the meshlet cull's work spans many rows and
/// keeps exactly the records one row keeps; past the items bound, instances stay on the
/// instance path and are each still drawn once.
#[test]
fn the_meshlet_cull_spans_dispatch_rows_and_bounds_its_items() {
    let Some(device) = vis_culled() else {
        return;
    };
    let run = |limits: Option<(u32, Option<u64>)>| {
        let meshlets = Meshlets::new();
        let mut culling = CullingFeature::new().with_meshlets(meshlets.clone());
        if let Some((rows, bytes)) = limits {
            culling = culling.with_meshlet_limits(rows, bytes);
        }
        let reader = culling.meshlet_reader().unwrap();
        let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
        let sphere = meshlet_sphere(&mut rig, &meshlets, 1);
        let slots = meshlet_row(&mut rig, sphere, 12);
        let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
        rig.frame(&view);
        assert_eq!(device.take_validation_errors(), Vec::new());
        let m = reader.read(&device, ViewId(0)).unwrap();
        (rig, slots, m.stats)
    };
    let (one_row, slots, stats) = run(None);
    let per = build_meshlets(uv_sphere(0.5, 32, 32)).1.len() as u32;
    // Every meshlet of every instance was tested, across more than one workgroup.
    assert_eq!(stats.tested, per * 12, "{stats:?}");
    assert!(per * 12 > 2 * 64);
    let (rows, _, row_stats) = run(Some((1, None)));
    assert_eq!(row_stats, stats);
    assert_eq!(sorted(&rows.records()), sorted(&one_row.records()));
    // Room for five instances' entries: the other seven take the instance path at their LOD.
    let (bounded, _, bounded_stats) = run(Some((1, Some(5 * 32))));
    assert_eq!(culling_counter(&bounded, "meshlet.left_out"), 7);
    assert_eq!(bounded_stats.tested, per * 5, "{bounded_stats:?}");
    let frame = bounded.records();
    let by = by_slot(&frame);
    for (i, slot) in slots.iter().enumerate() {
        let records = by.get(slot).map_or(0, Vec::len);
        if i >= 5 {
            assert_eq!(
                by[slot],
                expected(bounded.r.scene(), *slot, 0),
                "slot {slot}"
            );
        } else {
            assert!(records > 0, "slot {slot}");
            assert!(records <= per as usize);
        }
    }
    assert_eq!(culling_counter(&one_row, "meshlet.left_out"), 0);
}

/// GEOM-19: a meshlet geometry's instances keep their draw distance range and LOD bias under
/// the visibility buffer. Past its range one draws nothing; one the instance cull picks past
/// LOD 0 for is drawn once, from the instance cull at that LOD.
#[test]
fn meshlet_instances_keep_their_distance_range_and_lod_bias() {
    let Some(device) = vis_culled() else {
        return;
    };
    let meshlets = Meshlets::new();
    let instance_culling = InstanceCulling::new();
    let culling = CullingFeature::new()
        .with_meshlets(meshlets.clone())
        .with_instance_culling(instance_culling.clone());
    let reader = culling.meshlet_reader().unwrap();
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
    let sphere = meshlet_sphere(&mut rig, &meshlets, 3);
    let scene = rig.r.scene_mut();
    let near = scene
        .spawn(InstanceDesc::new(sphere, at(-0.6, 0.0, -2.0)))
        .unwrap();
    let far = scene
        .spawn(InstanceDesc::new(sphere, at(0.6, 0.0, -2.0)))
        .unwrap();
    let (near_slot, far_slot) = (scene.slot(near).unwrap(), scene.slot(far).unwrap());
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    // Both close: both drawn by meshlets at LOD 0.
    rig.frame(&view);
    let by = by_slot(&rig.records());
    assert!(by[&near_slot].iter().all(|r| r.lod == 0) && by[&far_slot].iter().all(|r| r.lod == 0));
    let both = reader.read(&device, ViewId(0)).unwrap().stats.tested;
    // A draw distance of 1 m: the second is past it and draws nothing.
    instance_culling
        .set(far, InstanceCullData::new(0.0, 1.0))
        .unwrap();
    rig.frame(&view);
    let by = by_slot(&rig.records());
    assert!(!by.contains_key(&far_slot), "{by:?}");
    assert!(!by[&near_slot].is_empty());
    let m = reader.read(&device, ViewId(0)).unwrap();
    assert_eq!(m.stats.tested * 2, both, "{:?}", m.stats);
    // A LOD bias of 8 picks the coarsest LOD: the instance cull draws its one record, and the
    // meshlet cull tests none of its meshlets.
    instance_culling
        .set(far, InstanceCullData::new(8.0, 0.0))
        .unwrap();
    rig.frame(&view);
    let frame = rig.records();
    let by = by_slot(&frame);
    assert_eq!(
        by[&far_slot],
        expected(rig.r.scene(), far_slot, 2),
        "{by:?}"
    );
    assert!(by[&near_slot].iter().all(|r| r.lod == 0));
    let m = reader.read(&device, ViewId(0)).unwrap();
    assert_eq!(m.stats.tested * 2, both, "{:?}", m.stats);
    // Both instances are in the ids, each from one cull.
    let ids = rig.capture.read(&device, ViewId(0)).ids();
    for slot in [near_slot, far_slot] {
        assert!(
            ids.iter().any(|&id| id & 0x0fff_ffff == slot + 1),
            "slot {slot}"
        );
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// GEOM-24: a meshlet instance past its impostor distance is handed to the impostor path by the
/// instance cull, so the meshlet cull tests none of its meshlets and it has no records.
#[test]
fn a_meshlet_instance_past_its_impostor_distance_is_handed_over() {
    use euc_geometry_build::impostor::{
        BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
    };
    let Some(device) = vis_culled() else {
        return;
    };
    let meshlets = Meshlets::new();
    let instance_culling = InstanceCulling::new();
    let impostors = Impostors::new();
    let mut culling = CullingFeature::new()
        .with_meshlets(meshlets.clone())
        .with_instance_culling(instance_culling.clone())
        .with_impostors(impostors.clone());
    // GEOM-24's hard switch; the band is GEOM-26's test below.
    culling.imposter_fade_m = 0.0;
    let reader = culling.meshlet_reader().unwrap();
    let stats = culling.stats();
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
    let sphere = meshlet_sphere(&mut rig, &meshlets, 1);
    // A small bake of the sphere: what is drawn does not matter here, only who draws it.
    let mesh = uv_sphere(0.5, 8, 8);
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
    let settings = ImpostorSettings {
        frames: 4,
        atlas_px: 128,
        ..ImpostorSettings::default()
    };
    let bake = ImpostorBake::new(&bake_mesh, &[BakeMaterial::default()], &settings).unwrap();
    let frames = (0..bake.frame_count())
        .map(|i| bake.render_frame(i))
        .collect();
    let kind = impostors
        .register(bake.assemble(frames).unwrap().0)
        .unwrap();
    impostors.set_geometry_impostor(sphere, Some(kind)).unwrap();
    let scene = rig.r.scene_mut();
    let near = scene
        .spawn(InstanceDesc::new(sphere, at(-0.6, 0.0, -2.0)))
        .unwrap();
    let far = scene
        .spawn(InstanceDesc::new(sphere, at(0.6, 0.0, -2.0)))
        .unwrap();
    let (near_slot, far_slot) = (scene.slot(near).unwrap(), scene.slot(far).unwrap());
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    rig.frame(&view);
    let both = reader.read(&device, ViewId(0)).unwrap().stats.tested;
    // The second switches 1 m out: it is 2.1 m away.
    instance_culling
        .set(far, InstanceCullData::NONE.with_impostor(1.0))
        .unwrap();
    rig.frame(&view);
    let by = by_slot(&rig.records());
    assert!(!by.contains_key(&far_slot), "{by:?}");
    assert!(by[&near_slot].iter().all(|r| r.lod == 0));
    let m = reader.read(&device, ViewId(0)).unwrap();
    assert_eq!(m.stats.tested * 2, both, "{:?}", m.stats);
    let s: CullStats = stats.read(&device, ViewId(0)).unwrap();
    assert_eq!(s.impostors, 1, "{s:?}");
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_meshlet_instance_in_the_band_writes_records_with_its_share() {
    use euc_geometry_build::impostor::{
        BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
    };
    use euc_reflect::settings::SettingValue;
    let Some(device) = vis_culled() else {
        return;
    };
    let meshlets = Meshlets::new();
    let instance_culling = InstanceCulling::new();
    let impostors = Impostors::new();
    let mut culling = CullingFeature::new()
        .with_meshlets(meshlets.clone())
        .with_instance_culling(instance_culling.clone())
        .with_impostors(impostors.clone());
    culling.imposter_fade_m = 8.0;
    let mut rig = Rig::new(&device, PipelineKind::VisBuffer, culling);
    let sphere = meshlet_sphere(&mut rig, &meshlets, 1);
    let mesh = uv_sphere(0.5, 8, 8);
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
    let settings = ImpostorSettings {
        frames: 4,
        atlas_px: 128,
        ..ImpostorSettings::default()
    };
    let bake = ImpostorBake::new(&bake_mesh, &[BakeMaterial::default()], &settings).unwrap();
    let frames = (0..bake.frame_count())
        .map(|i| bake.render_frame(i))
        .collect();
    let kind = impostors
        .register(bake.assemble(frames).unwrap().0)
        .unwrap();
    impostors.set_geometry_impostor(sphere, Some(kind)).unwrap();
    let scene = rig.r.scene_mut();
    let near = scene
        .spawn(InstanceDesc::new(sphere, at(-0.6, 0.0, -2.0)))
        .unwrap();
    let far = scene
        .spawn(InstanceDesc::new(sphere, at(0.6, 0.0, -2.0)))
        .unwrap();
    let (near_slot, far_slot) = (scene.slot(near).unwrap(), scene.slot(far).unwrap());
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    // The second's impostor distance is 1 m: it is 2.1 m away, 1.1 m into the 8 m band.
    let data = InstanceCullData::NONE.with_impostor(1.0);
    instance_culling.set(far, data).unwrap();
    rig.frame(&view);
    let distance = at(0.6, 0.0, -2.0).relative_to(WorldPos::ORIGIN).length();
    let fade = data.fade(distance, 8.0);
    assert!(fade > 0);
    let by = by_slot(&rig.records());
    assert!(
        !by[&far_slot].is_empty() && by[&far_slot].iter().all(|r| r.fade == fade),
        "{:?}",
        by[&far_slot]
    );
    assert!(by[&near_slot].iter().all(|r| r.fade == 0));
    let s: CullStats = rig.stats();
    assert_eq!(s.impostors, 1, "{s:?}");
    // A band that ends before it: no records, the impostor alone.
    rig.r
        .apply_settings(&|key| (key == "geo.imposter_fade_m").then_some(SettingValue::Float(1.0)));
    rig.frame(&view);
    let by = by_slot(&rig.records());
    assert!(!by.contains_key(&far_slot), "{by:?}");
    assert_eq!(rig.stats().impostors, 1);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// REND-59: culling's id raster drops the pixels the G-buffer raster does, and what shows
/// through the hole is drawn, not occluded by the wall.
#[test]
fn a_view_fade_takes_the_same_pixels_from_culled_records_and_the_raster() {
    use euc_renderer::{SightFade, ViewFade, FLAG_NEAR_FADE, FLAG_SIGHT_FADE};
    let Some(device) = gpu_driven() else {
        return;
    };
    let fade = ViewFade::near(1.0, 2.5).with_sight(SightFade::to(at(0.0, 0.0, -4.0)));
    let view = View::perspective(ViewId(0), at(0.0, 0.0, 3.0), 1.2, SIZE, SIZE)
        .looking_at(at(0.0, 0.0, 0.0))
        .with_fade(fade);
    let mut ids = Vec::new();
    for pipeline in [PipelineKind::Deferred, PipelineKind::VisBuffer] {
        let mut rig = Rig::new(&device, pipeline, CullingFeature::new());
        let cube = rig.cube(0.5);
        let mut wall = InstanceDesc::new(cube, at(0.0, 0.0, 1.0));
        wall.scale = euc_math::Vec3::new(20.0, 8.0, 0.1);
        wall.flags = FLAG_NEAR_FADE | FLAG_SIGHT_FADE;
        let scene = rig.r.scene_mut();
        let wall = scene.spawn(wall).unwrap();
        let hidden = scene
            .spawn(InstanceDesc::new(cube, at(0.0, 0.0, -4.0)))
            .unwrap();
        // The second frame tests occlusion against the first one's depth.
        rig.frame(&view);
        rig.frame(&view);
        let frame = rig.capture.read(&device, ViewId(0)).ids();
        let count = |id| {
            let slot = rig.r.scene().slot(id).unwrap() + 1;
            frame.iter().filter(|&&i| i & 0x0fff_ffff == slot).count()
        };
        assert!(count(wall) > 500 && count(hidden) > 50, "{pipeline:?}");
        ids.push(frame);
    }
    assert_eq!(ids[0], ids[1]);
    assert_eq!(device.take_validation_errors(), Vec::new());
}
