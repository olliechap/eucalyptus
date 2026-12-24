//! Impostor rendering (GEOM-16) on whatever adapter is present (lavapipe in CI): the shader's
//! frame lookup against its CPU twin, an impostor against the mesh it was baked from, depth,
//! the fade, the setting and placements from HLOD-style parts. Each test returns early when
//! there is no adapter.

use std::sync::{Arc, Mutex};

use euc_geometry::{
    placement_frames, BatchTransform, CullStatsReader, CullingFeature, ImpostorCullStats,
    ImpostorFeature, ImpostorId, ImpostorPlacement, ImpostorRange, ImpostorStatsReader, Impostors,
    InstanceBatch, InstanceCullData, InstanceCulling, IMPOSTOR_FRAMES_WGSL,
};
use euc_geometry_build::impostor::{
    BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
};
use euc_geometry_format::impostor::{
    frames_around, Impostor, ImpostorLayout, ImpostorPlane, PlaneFormat,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::{
    BufferWrite, BuildContext, DebugView, FrameInput, InsertionPoint, InstanceDesc, Mat4Ext,
    MaterialId, MeshData, PassKind, PrepareContext, Projection, RenderError, RenderFeature,
    RenderGraph, Renderer, RendererDesc, View, ViewId, FLAG_CAST_SHADOW,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, DeviceDesc, PipelineDesc, PipelineHandle, ShaderStages,
};

const SIZE: u32 = 128;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A box of `half` extents with flat faces: it looks different from every side.
fn slab(half: [f32; 3]) -> MeshData {
    let mut mesh = MeshData::default();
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
            let p = [0, 1, 2].map(|i| (n[i] + u[i] * a + v[i] * b) * half[i]);
            mesh.positions.push(p);
            mesh.normals.push(n);
        }
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    mesh
}

/// The default material as the baker sees it: the renderer's 0.8 grey, roughness 0.6.
fn bake(mesh: &MeshData, layout: ImpostorLayout) -> Impostor {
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
        layout,
        frames: 16,
        atlas_px: 1024,
        ..ImpostorSettings::default()
    };
    let bake = ImpostorBake::new(&bake_mesh, &[material], &settings).unwrap();
    let frames = (0..bake.frame_count())
        .map(|i| bake.render_frame(i))
        .collect();
    bake.assemble(frames).unwrap().0
}

struct Rig {
    r: Renderer,
    impostors: Impostors,
}

fn rig() -> Option<Rig> {
    rig_with(|f| f, false).map(|(rig, _)| rig)
}

/// A plain rig on a device made from `desc`.
fn rig_on(desc: &DeviceDesc) -> Option<Rig> {
    let device = Device::for_test(Device::headless_with(desc))?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let impostors = Impostors::new();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    Some(Rig { r, impostors })
}

/// A rig whose impostor feature `configure` sets up, after the culling feature with `culling`
/// (which makes the HZB the GPU cull tests against).
fn rig_with(
    configure: impl FnOnce(ImpostorFeature) -> ImpostorFeature,
    culling: bool,
) -> Option<(Rig, ImpostorStatsReader)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    if culling {
        r.add_feature(Box::new(CullingFeature::new())).unwrap();
    }
    let impostors = Impostors::new();
    let feature = configure(ImpostorFeature::new(impostors.clone()));
    let stats = feature.gpu_stats();
    r.add_feature(Box::new(feature)).unwrap();
    Some((Rig { r, impostors }, stats))
}

impl Rig {
    fn image(&mut self, view: &View) -> Vec<u8> {
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(view),
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        self.r.capture(view.id).unwrap().to_rgba8().unwrap()
    }

    fn mesh(&mut self, mesh: &MeshData) -> euc_renderer::GeometryId {
        let device = self.r.device().clone();
        let meshes = self.r.scene_mut().meshes_mut();
        let handle = meshes.upload(&device, mesh).unwrap();
        meshes.single(handle).unwrap()
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters(ImpostorFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
    }
}

/// Pixels that differ from `background`.
fn covered(image: &[u8], background: &[u8]) -> Vec<bool> {
    image
        .as_chunks::<4>()
        .0
        .iter()
        .zip(background.as_chunks::<4>().0)
        .map(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 2))
        .collect()
}

/// Intersection over union of two masks, and the mean absolute difference of red, green and
/// blue over the intersection.
fn compare(a: &[u8], b: &[u8], background: &[u8]) -> (f32, f32, usize) {
    let (ma, mb) = (covered(a, background), covered(b, background));
    let both = ma.iter().zip(&mb).filter(|(x, y)| **x && **y).count();
    let either = ma.iter().zip(&mb).filter(|(x, y)| **x || **y).count();
    let mut diff = 0.0f64;
    for (k, (x, y)) in ma.iter().zip(&mb).enumerate() {
        if *x && *y {
            diff += (0..3)
                .map(|i| f64::from(a[k * 4 + i].abs_diff(b[k * 4 + i])))
                .sum::<f64>()
                / 3.0;
        }
    }
    (
        both as f32 / either.max(1) as f32,
        (diff / both.max(1) as f64) as f32,
        either,
    )
}

#[test]
fn an_impostor_looks_like_its_mesh_from_any_side() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mesh = slab([0.9, 0.5, 0.3]);
    let impostor = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Sphere))
        .unwrap();
    let geometry = rig.mesh(&mesh);
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
    let background = rig.image(&view);
    // Turned and scaled as a placed object would be, at three headings.
    for (k, angle) in [0.5f32, 2.0, 4.0].into_iter().enumerate() {
        let rotation = Quat::from_axis_angle(Vec3::new(0.3, 1.0, 0.1), angle);
        let scale = Vec3::new(1.0, 1.2, 0.9);
        let position = at(0.4, 0.2, -12.0);
        let mut desc = InstanceDesc::new(geometry, position);
        desc.rotation = rotation;
        desc.scale = scale;
        let id = rig.r.scene_mut().spawn(desc).unwrap();
        let drawn = rig.image(&view);
        rig.r.scene_mut().despawn(id);
        rig.impostors
            .set_group(
                1,
                vec![ImpostorPlacement {
                    impostor,
                    position,
                    rotation,
                    scale,
                }],
            )
            .unwrap();
        let faked = rig.image(&view);
        rig.impostors.remove_group(1);
        let (iou, diff, pixels) = compare(&drawn, &faked, &background);
        println!("heading {k}: {pixels} pixels, IoU {iou:.3}, mean difference {diff:.2}");
        assert!(pixels > 400, "{pixels}");
        assert!(iou >= 0.9, "heading {k}: IoU {iou}");
        assert!(diff <= 12.0, "heading {k}: mean difference {diff}");
    }
    assert_eq!(rig.counter("impostor.uploads"), 1);
    assert!(rig.counter("impostor.drawn") >= 3);
}

#[test]
fn an_impostor_writes_depth_and_is_hidden_by_what_is_in_front() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mesh = slab([0.9, 0.5, 0.3]);
    let impostor = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Sphere))
        .unwrap();
    let wall = rig.mesh(&MeshData::cube(1.5));
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
    let background = rig.image(&view);
    rig.impostors
        .set_group(
            7,
            vec![ImpostorPlacement::new(impostor, at(0.0, 0.0, -12.0))],
        )
        .unwrap();
    let alone = rig.image(&view);
    assert!(covered(&alone, &background).iter().filter(|c| **c).count() > 400);
    // A wall in front hides it whole.
    let id = rig
        .r
        .scene_mut()
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -6.0)))
        .unwrap();
    let hidden = rig.image(&view);
    rig.impostors.remove_group(7);
    let wall_only = rig.image(&view);
    assert_eq!(compare(&hidden, &wall_only, &background).1, 0.0);
    assert_eq!(hidden, wall_only);
    // A wall behind it is hidden where the impostor stands.
    rig.r.scene_mut().despawn(id);
    let id = rig
        .r
        .scene_mut()
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -20.0)))
        .unwrap();
    let behind_only = rig.image(&view);
    rig.impostors
        .set_group(
            7,
            vec![ImpostorPlacement::new(impostor, at(0.0, 0.0, -12.0))],
        )
        .unwrap();
    let in_front = rig.image(&view);
    // Where the impostor stands it is drawn as when alone, not the wall.
    let mask = covered(&alone, &background);
    let shape = mask.iter().filter(|c| **c).count();
    let same = mask
        .iter()
        .enumerate()
        .filter(|(k, c)| **c && (0..3).all(|i| in_front[k * 4 + i].abs_diff(alone[k * 4 + i]) <= 3))
        .count();
    assert!(same as f32 >= shape as f32 * 0.9, "{same} of {shape}");
    assert_ne!(in_front, behind_only);
    rig.r.scene_mut().despawn(id);
}

#[test]
fn a_group_fades_by_screen_door_and_the_setting_turns_drawing_off() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mesh = slab([0.9, 0.9, 0.9]);
    let impostor = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Sphere))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
    let background = rig.image(&view);
    rig.impostors
        .set_group(
            3,
            vec![ImpostorPlacement::new(impostor, at(0.0, 0.0, -8.0))],
        )
        .unwrap();
    let count = |image: &[u8]| covered(image, &background).iter().filter(|c| **c).count();
    let whole = count(&rig.image(&view));
    rig.impostors.set_opacity(3, 0.5);
    let half = count(&rig.image(&view));
    rig.impostors.set_opacity(3, 0.0);
    let none = count(&rig.image(&view));
    println!("whole {whole}, half {half}, none {none}");
    assert!(whole > 1000);
    assert!(
        (half as f32) > whole as f32 * 0.3 && (half as f32) < whole as f32 * 0.7,
        "{half} of {whole}"
    );
    assert_eq!(none, 0);
    rig.impostors.set_opacity(3, 1.0);
    assert_eq!(count(&rig.image(&view)), whole);
    let applied = rig
        .r
        .apply_settings(&|key| (key == "geo.imposters").then_some(SettingValue::Bool(false)));
    assert!(applied.iter().any(|k| k == "geo.imposters"));
    assert_eq!(count(&rig.image(&view)), 0);
}

#[test]
fn placements_from_hlod_parts_are_culled_by_the_view() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mesh = slab([0.5, 1.0, 0.5]);
    let impostor = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Hemisphere))
        .unwrap();
    let origin = at(1000.0, 0.0, -2000.0);
    // As world partition's `HlodImpostor`: metres from the cell's origin, x y z w, scale.
    let ahead = ImpostorPlacement::from_parts(
        impostor,
        origin,
        [-1000.0, 0.0, 1990.0],
        [0.0, 0.0, 0.0, 2.0],
        [1.0, 1.0, 1.0],
    );
    assert_eq!(ahead.position, at(0.0, 0.0, -10.0));
    assert_eq!(ahead.rotation, Quat::IDENTITY);
    let behind = ImpostorPlacement::from_parts(
        impostor,
        origin,
        [-1000.0, 0.0, 2010.0],
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
    );
    rig.impostors.set_group(9, vec![ahead, behind]).unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.6, SIZE, SIZE);
    rig.image(&view);
    // Two frames: the one ahead drawn twice, the one behind culled twice.
    assert_eq!(rig.counter("impostor.drawn"), 2);
    assert_eq!(rig.counter("impostor.culled"), 2);
    // Refusals.
    assert!(rig
        .impostors
        .set_group(10, vec![ImpostorPlacement::new(ImpostorId(99), origin)])
        .is_err());
    let mut flat = ahead;
    flat.scale = Vec3::new(1.0, 0.0, 1.0);
    assert!(rig.impostors.set_group(10, vec![flat]).is_err());
    assert!(rig.impostors.register(Impostor::default()).is_err());
    // Removing the impostor removes its placements.
    rig.impostors.remove(impostor);
    assert_eq!(rig.impostors.placement_count(), 0);
}

#[test]
fn a_ranged_group_draws_only_its_placements_in_range() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mesh = slab([0.5, 1.0, 0.5]);
    let impostor = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Hemisphere))
        .unwrap();
    // A row ahead of the camera, 5 m apart; the slab's bounds' centre is its position.
    let row: Vec<_> = (1..=10)
        .map(|i| ImpostorPlacement::new(impostor, at(0.0, 0.0, -5.0 * i as f64)))
        .collect();
    let range = ImpostorRange {
        min_distance: 12.5,
        max_distance: 32.5,
        shadows: false,
    };
    // A scope of its own: its key 9 is not scope 0's.
    let ranged = rig.impostors.scoped(3);
    ranged.set_group(9, row.clone()).unwrap();
    ranged.set_range(9, range).unwrap();
    let expected = row
        .iter()
        .filter(|p| range.in_range(p.position.relative_to(WorldPos::ORIGIN).length()))
        .count() as u64;
    assert_eq!(expected, 4);
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.6, SIZE, SIZE);
    rig.image(&view);
    // Two frames.
    assert_eq!(rig.counter("impostor.drawn"), 2 * expected);
    assert_eq!(rig.counter("impostor.distance_culled"), 2 * (10 - expected));
    assert_eq!(rig.counter("impostor.culled"), 0);
    // An orthographic main view tests no distance, so a ranged group is left to the mesh.
    let mut ortho = view.clone();
    ortho.projection = Projection::Orthographic {
        height: 20.0,
        near: 0.1,
        far: 100.0,
    };
    rig.image(&ortho);
    assert_eq!(rig.counter("impostor.drawn"), 2 * expected);
    // Lifting the range draws the whole row.
    ranged.set_range(9, ImpostorRange::ALL).unwrap();
    rig.image(&view);
    assert_eq!(rig.counter("impostor.drawn"), 2 * expected + 20);
}

#[test]
fn the_cpu_twin_turns_the_camera_into_the_objects_space() {
    let mesh = slab([0.5, 1.0, 0.5]);
    let impostor = bake(&mesh, ImpostorLayout::Sphere);
    // Turned a quarter about +Y, a camera down +Z sees the object's −X side... from +Z the
    // object's local direction to the camera is −X.
    let mut placement = ImpostorPlacement::new(ImpostorId(0), WorldPos::ORIGIN);
    placement.rotation =
        Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), std::f32::consts::FRAC_PI_2);
    let got = placement_frames(&impostor, &placement, at(0.0, 0.0, 10.0));
    let want = frames_around(impostor.layout, impostor.frames, [-1.0, 0.0, 0.0]);
    for (g, w) in got.iter().zip(&want) {
        assert_eq!((g.x, g.y), (w.x, w.y));
        assert!((g.weight - w.weight).abs() < 1e-4);
    }
}

/// Runs `impostor_frames` for every direction of a buffer, as the vertex shader does.
const TWIN_WGSL: &str = r#"
@group(0) @binding(0) var<storage, read> directions: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;

@compute @workgroup_size(64)
fn twin(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= arrayLength(&directions)) {
        return;
    }
    let d = directions[gid.x];
    let frames = impostor_frames(u32(d.w) & 1u, u32(d.w) >> 1u, d.xyz);
    for (var k = 0u; k < 3u; k = k + 1u) {
        out[gid.x * 3u + k] = vec4<f32>(frames[k], 0.0);
    }
}
"#;

#[derive(Default)]
struct TwinState {
    directions: Vec<[f32; 4]>,
    out: Option<Buffer>,
}

struct TwinFeature {
    state: Arc<Mutex<TwinState>>,
    gpu: Option<(PipelineHandle, BindGroupLayout)>,
}

impl RenderFeature for TwinFeature {
    fn name(&self) -> &'static str {
        "test.impostor_frames"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "test.impostor_frames",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
            ],
        ))?;
        let source = format!("{IMPOSTOR_FRAMES_WGSL}{TWIN_WGSL}");
        let pipeline = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.impostor_frames".into(),
                shader: ctx.shaders.stage(&source, "twin"),
                layouts: vec![layout],
                push_constant_bytes: 0,
            }),
        )?;
        self.gpu = Some((pipeline, layout));
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some((pipeline, layout)) = self.gpu else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        let n = state.directions.len() as u64;
        let input = ctx
            .device
            .create_buffer(&BufferDesc::new(
                "test.directions",
                n * 16,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
            .unwrap();
        let bytes: Vec<u8> = state
            .directions
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        ctx.device.write_buffer(input, 0, &bytes).unwrap();
        let out = ctx
            .device
            .create_buffer(&BufferDesc::new(
                "test.frames",
                n * 48,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC,
            ))
            .unwrap();
        state.out = Some(out);
        graph.import_buffer("test.frames", out, AccessScope::SHADER_READ);
        graph.add_pass(
            "test.impostor_frames",
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let target = pass
                    .buffer("test.frames")
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                pass.side_effect();
                Box::new(move |ctx| {
                    let Some(out) = target.and_then(|b| ctx.buffer(b)) else {
                        return;
                    };
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("test.impostor_frames"));
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "test.impostor_frames",
                            layout,
                            vec![BindingResource::buffer(input), BindingResource::buffer(out)],
                        ),
                    );
                    ctx.encoder.dispatch((n as u32).div_ceil(64), 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
    }
}

/// Module rule 1: the shader's frame lookup is the CPU's, over directions all around, for both
/// layouts and two grid sizes, away from the grid lines where rounding may pick either side.
#[test]
fn the_shader_picks_the_frames_its_cpu_twin_picks() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let state = Arc::new(Mutex::new(TwinState::default()));
    let mut cases = Vec::new();
    let mut seed = 0x2545_f491_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    for layout in [ImpostorLayout::Sphere, ImpostorLayout::Hemisphere] {
        for frames in [12u16, 7] {
            for _ in 0..1000 {
                let d = [next(), next(), next()];
                cases.push((layout, frames, d));
            }
        }
    }
    state.lock().unwrap().directions = cases
        .iter()
        .map(|(layout, frames, d)| {
            [
                d[0],
                d[1],
                d[2],
                (*layout as u32 | u32::from(*frames) << 1) as f32,
            ]
        })
        .collect();
    r.add_feature(Box::new(TwinFeature {
        state: state.clone(),
        gpu: None,
    }))
    .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 16, 16);
    r.render(&FrameInput {
        views: std::slice::from_ref(&view),
        time: 0.0,
    })
    .expect("frame");
    let out = state.lock().unwrap().out.unwrap();
    let bytes = device.read_buffer(out, 0, cases.len() as u64 * 48).unwrap();
    let words: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let mut compared = 0;
    for (i, (layout, frames, d)) in cases.iter().enumerate() {
        let want = frames_around(*layout, *frames, *d);
        // Skip directions within a hair of a grid line or diagonal.
        let g = euc_geometry_format::impostor::direction_to_grid(*layout, *d);
        let last = f32::from(*frames - 1);
        let (gx, gy) = (g[0] * last, g[1] * last);
        let edge = [gx.fract(), gy.fract(), (gx.fract() - gy.fract()).abs()]
            .iter()
            .any(|f| f.min(1.0 - f) < 1e-3 || *f < 1e-3);
        if edge {
            continue;
        }
        compared += 1;
        for (k, w) in want.iter().enumerate() {
            let got = &words[(i * 3 + k) * 4..][..3];
            assert_eq!(
                (got[0] as u16, got[1] as u16),
                (w.x, w.y),
                "case {i} {layout:?} {frames} {d:?}"
            );
            assert!(
                (got[2] - w.weight).abs() < 1e-4,
                "case {i}: weight {} against {}",
                got[2],
                w.weight
            );
        }
    }
    assert!(compared > 2500, "{compared}");
    assert_eq!(device.take_validation_errors(), Vec::new());
}

// ----- shadows (GEOM-22) -----

const SHADOW: u32 = 128;
const SHADOW_EXTENT: f32 = 4.0;
const SHADOW_DEPTH_M: f32 = 40.0;

/// A shadow view `distance` metres from `target` against `travel` (the way the light goes),
/// looking at it.
fn shadow_view(target: WorldPos, travel: Vec3, distance: f32) -> View {
    let t = travel * (1.0 / travel.length());
    let eye = target.offset(t * -distance);
    View::shadow(ViewId(1), eye, SHADOW_EXTENT, SHADOW_DEPTH_M, SHADOW).looking_at(target)
}

impl Rig {
    /// The shadow view's depth as metres from the light; `None` where nothing was drawn.
    fn shadow_depths(&mut self, shadow: &View) -> Vec<Option<f32>> {
        let main = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: &[main.clone(), shadow.clone()],
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        let data = self.r.capture(shadow.id).unwrap();
        data.to_f32()
            .unwrap()
            .iter()
            .map(|t| (t[0] > 0.0).then(|| (1.0 - t[0]) * SHADOW_DEPTH_M))
            .collect()
    }
}

/// Coverage IoU of two shadow depths, the mean distance from the light of the second minus the
/// first where both cover, and the share of those texels where the second is nearer the light
/// than the first by more than `texels` shadow texels.
fn compare_depths(a: &[Option<f32>], b: &[Option<f32>], texels: f32) -> (f32, f32, f32, usize) {
    let texel = SHADOW_EXTENT / SHADOW as f32;
    let (mut both, mut either, mut nearer) = (0usize, 0usize, 0usize);
    let mut diff = 0.0f64;
    for (x, y) in a.iter().zip(b) {
        if x.is_some() || y.is_some() {
            either += 1;
        }
        if let (Some(x), Some(y)) = (x, y) {
            both += 1;
            diff += f64::from(y - x);
            if y - x < -texels * texel {
                nearer += 1;
            }
        }
    }
    (
        both as f32 / either.max(1) as f32,
        (diff / both.max(1) as f64) as f32,
        nearer as f32 / both.max(1) as f32,
        either,
    )
}

#[test]
fn an_impostor_casts_the_shadow_its_mesh_casts() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mesh = slab([0.9, 0.5, 0.3]);
    let impostor = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Sphere))
        .unwrap();
    let geometry = rig.mesh(&mesh);
    let position = at(0.4, 0.2, -12.0);
    let rotation = Quat::from_axis_angle(Vec3::new(0.3, 1.0, 0.1), 2.0);
    let scale = Vec3::new(1.0, 1.2, 0.9);
    // From above, low from the side, and from below the horizon's other side.
    for (k, travel) in [
        Vec3::new(-0.2, -1.0, -0.1),
        Vec3::new(1.0, -0.4, 0.3),
        Vec3::new(-0.5, -0.7, 0.8),
    ]
    .into_iter()
    .enumerate()
    {
        let view = shadow_view(position, travel, 15.0);
        let mut desc = InstanceDesc::new(geometry, position);
        desc.rotation = rotation;
        desc.scale = scale;
        let id = rig.r.scene_mut().spawn(desc).unwrap();
        let cast = rig.shadow_depths(&view);
        rig.r.scene_mut().despawn(id);
        rig.impostors
            .set_group(
                1,
                vec![ImpostorPlacement {
                    impostor,
                    position,
                    rotation,
                    scale,
                }],
            )
            .unwrap();
        let faked = rig.shadow_depths(&view);
        rig.impostors.remove_group(1);
        let (iou, mean, nearer, texels) = compare_depths(&cast, &faked, 1.0);
        println!(
            "light {k}: {texels} texels, IoU {iou:.3}, mean {mean:.3} m further, {:.1}% nearer",
            nearer * 100.0
        );
        assert!(texels > 1_000, "{texels}");
        assert!(iou >= 0.9, "light {k}: IoU {iou}");
        // Behind the mesh's surface by about the bias, never far in front of it: the impostor
        // shadows what the mesh shadows and does not shadow its own lit side.
        assert!((0.0..=0.15).contains(&mean), "light {k}: mean {mean}");
        assert!(nearer <= 0.05, "light {k}: {nearer}");
    }
    assert!(rig.counter("impostor.shadow_drawn") >= 6);
}

#[test]
fn an_impostors_shadow_fades_and_the_settings_turn_it_off() {
    let Some(mut rig) = rig() else {
        return;
    };
    let mesh = slab([0.9, 0.9, 0.9]);
    let impostor = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Sphere))
        .unwrap();
    let position = at(0.0, 0.0, -8.0);
    let view = shadow_view(position, Vec3::new(-0.3, -1.0, -0.2), 15.0);
    // One placement in the shadow view, one far outside it.
    rig.impostors
        .set_group(
            3,
            vec![
                ImpostorPlacement::new(impostor, position),
                ImpostorPlacement::new(impostor, at(60.0, 0.0, -8.0)),
            ],
        )
        .unwrap();
    let count = |depths: &[Option<f32>]| depths.iter().filter(|d| d.is_some()).count();
    let whole = count(&rig.shadow_depths(&view));
    assert_eq!(rig.counter("impostor.shadow_drawn"), 2);
    assert_eq!(rig.counter("impostor.shadow_culled"), 2);
    rig.impostors.set_opacity(3, 0.5);
    let half = count(&rig.shadow_depths(&view));
    rig.impostors.set_opacity(3, 0.0);
    let none = count(&rig.shadow_depths(&view));
    println!("whole {whole}, half {half}, none {none}");
    assert!(whole > 2_000, "{whole}");
    assert!(
        (half as f32) > whole as f32 * 0.3 && (half as f32) < whole as f32 * 0.7,
        "{half} of {whole}"
    );
    assert_eq!(none, 0);
    rig.impostors.set_opacity(3, 1.0);
    let main = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
    let lit = rig.image(&main);
    // Shadows off: no shadow, and the main view's image as it was.
    let set = |rig: &mut Rig, key: &'static str, on: bool| {
        let applied = rig
            .r
            .apply_settings(&|k| (k == key).then_some(SettingValue::Bool(on)));
        assert!(applied.iter().any(|k| k == key));
    };
    set(&mut rig, "geo.imposter_shadows", false);
    assert_eq!(count(&rig.shadow_depths(&view)), 0);
    assert_eq!(rig.image(&main), lit);
    assert!(!rig
        .r
        .last_report()
        .passes
        .iter()
        .any(|p| p.ends_with("geometry.impostors.shadow")));
    set(&mut rig, "geo.imposter_shadows", true);
    assert_eq!(count(&rig.shadow_depths(&view)), whole);
    // Impostors off: neither.
    set(&mut rig, "geo.imposters", false);
    assert_eq!(count(&rig.shadow_depths(&view)), 0);
}

// GPU culling of placements (GEOM-23).

/// `n` placements of `kinds` on a grid around the camera, some behind it, each turned and
/// scaled its own way, from `z0` metres on.
fn field(kinds: &[ImpostorId], n: usize, z0: f64) -> Vec<ImpostorPlacement> {
    (0..n)
        .map(|i| {
            let x = (i % 20) as f64 * 3.0 - 28.5;
            let z = z0 - (i / 20) as f64 * 3.0;
            let y = (i % 7) as f64 * 0.25 - 0.75;
            let s = 0.8 + (i % 5) as f32 * 0.1;
            ImpostorPlacement {
                impostor: kinds[i % kinds.len()],
                position: at(x, y, z),
                rotation: Quat::from_axis_angle(Vec3::new(0.1, 1.0, 0.2), i as f32 * 0.7),
                scale: Vec3::new(s, s * 1.1, s * 0.9),
            }
        })
        .collect()
}

/// Two impostors of differing shape and layout, baked once for every rig of a test.
fn two_impostors() -> [Impostor; 2] {
    [
        bake(&slab([0.9, 0.5, 0.3]), ImpostorLayout::Sphere),
        bake(&slab([0.5, 1.0, 0.5]), ImpostorLayout::Hemisphere),
    ]
}

/// The CPU path's rig and the GPU path's, each with `baked` registered and the same groups: a
/// 400-placement field, and a 200-placement field drawn from 20 m to 45 m (scope 5).
fn both_paths(baked: &[Impostor; 2]) -> Option<[(Rig, ImpostorStatsReader); 2]> {
    let cpu = rig_with(|f| f.with_gpu_cull_min(u32::MAX), false)?;
    let gpu = rig_with(|f| f.with_gpu_cull_min(0), false)?;
    let range = ImpostorRange {
        min_distance: 20.0,
        max_distance: 45.0,
        shadows: false,
    };
    for (rig, _) in [&cpu, &gpu] {
        let kinds: Vec<ImpostorId> = baked
            .iter()
            .map(|b| rig.impostors.register(b.clone()).unwrap())
            .collect();
        rig.impostors.set_group(1, field(&kinds, 400, 6.0)).unwrap();
        let ranged = rig.impostors.scoped(5);
        ranged.set_group(1, field(&kinds, 200, -1.5)).unwrap();
        ranged.set_range(1, range).unwrap();
    }
    Some([cpu, gpu])
}

impl Rig {
    fn counters(&self) -> std::collections::BTreeMap<&'static str, u64> {
        self.r
            .feature_counters(ImpostorFeature::NAME)
            .into_iter()
            .collect()
    }
}

#[test]
fn gpu_and_cpu_paths_draw_the_same_image() {
    let baked = two_impostors();
    let Some([(mut cpu, _), (mut gpu, _)]) = both_paths(&baked) else {
        return;
    };
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    let a = cpu.image(&view);
    let b = gpu.image(&view);
    assert_eq!(cpu.counter("impostor.gpu_placements"), 0);
    assert_eq!(gpu.counter("impostor.gpu_placements"), 600);
    assert!(
        gpu.counter("impostor.drawn") == 0,
        "nothing on the CPU path"
    );
    let background = {
        let (mut empty, _) = rig_with(|f| f, false).unwrap();
        empty.image(&view)
    };
    let shown = covered(&a, &background).iter().filter(|c| **c).count();
    println!("{shown} pixels of impostors");
    assert!(shown > 2_000, "{shown}");
    assert!(a == b, "the GPU path's image differs from the CPU path's");
    // A shadow view over part of the field: the same depth, texel for texel.
    let shadow = shadow_view(at(1.5, 0.0, -9.0), Vec3::new(-0.3, -1.0, -0.2), 20.0);
    let da = cpu.shadow_depths(&shadow);
    let db = gpu.shadow_depths(&shadow);
    let cast = da.iter().filter(|d| d.is_some()).count();
    println!("{cast} shadow texels");
    assert!(cast > 1_000, "{cast}");
    assert!(
        da == db,
        "the GPU path's shadow differs from the CPU path's"
    );
    assert_eq!(gpu.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn the_gpu_cull_keeps_what_the_cpu_cull_keeps() {
    let baked = two_impostors();
    let Some([(mut cpu, _), (mut gpu, stats)]) = both_paths(&baked) else {
        return;
    };
    let read = |rig: &Rig, view: &View| -> ImpostorCullStats {
        stats.read(rig.r.device(), view.id).expect("stats")
    };
    // A main perspective view: the CPU path's counts over its two frames, against one GPU
    // frame's.
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    cpu.image(&view);
    gpu.image(&view);
    let c = cpu.counters();
    let g = read(&gpu, &view);
    println!("main: {g:?}");
    assert_eq!(u64::from(g.drawn) * 2, c["impostor.drawn"]);
    assert_eq!(u64::from(g.frustum_culled) * 2, c["impostor.culled"]);
    assert_eq!(
        u64::from(g.distance_culled) * 2,
        c["impostor.distance_culled"]
    );
    assert_eq!(g.tested, 600);
    assert_eq!(g.occlusion_culled, 0, "no culling feature, no HZB");
    assert!(
        g.drawn > 50 && g.frustum_culled > 50 && g.distance_culled > 20,
        "{g:?}"
    );
    // A shadow view: the ranged group casts nothing, the other is culled to the view.
    let shadow = shadow_view(at(1.5, 0.0, -9.0), Vec3::new(-0.3, -1.0, -0.2), 20.0);
    cpu.shadow_depths(&shadow);
    gpu.shadow_depths(&shadow);
    let c = cpu.counters();
    let g = read(&gpu, &shadow);
    println!("shadow: {g:?}");
    assert_eq!(g.tested, 400);
    assert_eq!(u64::from(g.drawn) * 2, c["impostor.shadow_drawn"]);
    assert_eq!(u64::from(g.frustum_culled) * 2, c["impostor.shadow_culled"]);
    assert_eq!(g.distance_culled, 0);
    assert!(g.drawn > 0 && g.frustum_culled > 0, "{g:?}");
    // An orthographic main view draws no ranged group.
    let mut ortho = view.clone();
    ortho.projection = Projection::Orthographic {
        height: 40.0,
        near: 0.1,
        far: 200.0,
    };
    gpu.image(&ortho);
    assert_eq!(read(&gpu, &ortho).tested, 400);
    // A group faded out is not tested at all.
    gpu.impostors.set_opacity(1, 0.0);
    gpu.image(&view);
    let g = read(&gpu, &view);
    assert_eq!(g.tested, 200);
    assert_eq!(
        gpu.counter("impostor.gpu_group_uploads"),
        2,
        "fades write nothing"
    );
}

#[test]
fn occluded_placements_are_not_drawn() {
    let baked = two_impostors();
    for occlusion in [true, false] {
        let Some((mut rig, stats)) = rig_with(
            |f| {
                let f = f.with_gpu_cull_min(0);
                if occlusion {
                    f
                } else {
                    f.without_occlusion()
                }
            },
            true,
        ) else {
            return;
        };
        let kind = rig.impostors.register(baked[0].clone()).unwrap();
        // A wall 5 m ahead that fills the view, and 60 placements behind it.
        let wall = rig.mesh(&MeshData::cube(6.0));
        rig.r
            .scene_mut()
            .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -11.0)))
            .unwrap();
        let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.6, SIZE, SIZE);
        let wall_only = rig.image(&view);
        let placements: Vec<_> = (0..60)
            .map(|i| {
                ImpostorPlacement::new(
                    kind,
                    at(
                        (i % 6) as f64 - 2.5,
                        (i / 6 % 2) as f64 - 0.5,
                        -20.0 - (i / 12) as f64,
                    ),
                )
            })
            .collect();
        rig.impostors.set_group(4, placements).unwrap();
        // Frame 1 has no HZB of the impostors' frame yet; by frame 3 it has.
        let hidden = rig.image(&view);
        rig.image(&view);
        let s = stats.read(rig.r.device(), view.id).expect("stats");
        println!("occlusion {occlusion}: {s:?}");
        assert_eq!(s.tested, 60);
        assert_eq!(s.frustum_culled, 0);
        if occlusion {
            assert_eq!((s.occlusion_culled, s.drawn), (60, 0));
        } else {
            assert_eq!((s.occlusion_culled, s.drawn), (0, 60));
        }
        // Either way the wall hides them.
        assert!(hidden == wall_only);
        assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
    }
}

#[test]
fn the_pool_is_written_only_when_groups_change() {
    let baked = two_impostors();
    let Some((mut rig, stats)) = rig_with(|f| f.with_gpu_cull_min(100), false) else {
        return;
    };
    let kinds: Vec<ImpostorId> = baked
        .iter()
        .map(|b| rig.impostors.register(b.clone()).unwrap())
        .collect();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    let uploads = |rig: &Rig| rig.counter("impostor.gpu_group_uploads");
    rig.impostors.set_group(1, field(&kinds, 300, 6.0)).unwrap();
    // A small group stays on the CPU path.
    rig.impostors.set_group(2, field(&kinds, 40, -6.0)).unwrap();
    rig.image(&view);
    rig.image(&view);
    assert_eq!(uploads(&rig), 1);
    assert_eq!(rig.counter("impostor.gpu_placements"), 300);
    assert!(
        rig.counter("impostor.drawn") > 0,
        "the small group drew on the CPU path"
    );
    // Fades and ranges change no placement.
    rig.impostors.set_opacity(1, 0.5);
    rig.impostors
        .set_range(
            1,
            ImpostorRange {
                min_distance: 10.0,
                max_distance: 0.0,
                shadows: true,
            },
        )
        .unwrap();
    rig.image(&view);
    assert_eq!(uploads(&rig), 1);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    assert!(s.distance_culled > 0, "the range applies: {s:?}");
    // New placements write that group alone; another group writes itself.
    rig.impostors.set_group(1, field(&kinds, 300, 3.0)).unwrap();
    rig.impostors.set_group(3, field(&kinds, 250, 6.0)).unwrap();
    rig.image(&view);
    assert_eq!(uploads(&rig), 3);
    assert_eq!(rig.counter("impostor.gpu_placements"), 550);
    // A removed group leaves the pool; one that grows past the minimum joins it.
    rig.impostors.remove_group(1);
    rig.impostors.set_group(2, field(&kinds, 120, 6.0)).unwrap();
    rig.image(&view);
    assert_eq!(uploads(&rig), 4);
    assert_eq!(rig.counter("impostor.gpu_placements"), 370);
    // Removing an impostor rewrites the groups that place it: group 3 keeps 125 placements,
    // and group 2, down to 60, leaves the pool for the CPU path.
    rig.impostors.remove(kinds[1]);
    rig.image(&view);
    assert_eq!(uploads(&rig), 5);
    assert_eq!(rig.counter("impostor.gpu_placements"), 125);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn a_group_past_the_pools_bound_stays_on_the_cpu_path() {
    let baked = two_impostors();
    let Some((mut rig, stats)) = rig_with(|f| f.with_gpu_cull_min(0).with_pool_entries(500), false)
    else {
        return;
    };
    let kind = rig.impostors.register(baked[0].clone()).unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, SIZE, SIZE);
    rig.impostors
        .set_group(1, field(&[kind], 300, 6.0))
        .unwrap();
    rig.impostors
        .set_group(2, field(&[kind], 300, 6.0))
        .unwrap();
    rig.image(&view);
    assert_eq!(rig.counter("impostor.gpu_placements"), 300);
    assert_eq!(rig.counter("impostor.gpu_overflow"), 1);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    // The two groups are the same field: each path draws the same share of it.
    assert_eq!(u64::from(s.drawn) * 2, rig.counter("impostor.drawn"));
    // Once the first leaves, the second fits.
    rig.impostors.remove_group(1);
    rig.image(&view);
    assert_eq!(rig.counter("impostor.gpu_overflow"), 0);
    assert_eq!(rig.counter("impostor.gpu_placements"), 300);
}

#[test]
fn a_forest_of_placements_culls_on_the_gpu() {
    // 100 groups of 1,000 placements over a square kilometre, drawn past 50 m as foliage's
    // impostors are; the GPU's counts against the CPU path's.
    let impostor = bake(&slab([0.5, 1.0, 0.5]), ImpostorLayout::Hemisphere);
    let range = ImpostorRange {
        min_distance: 50.0,
        max_distance: 600.0,
        shadows: false,
    };
    let mut rigs = Vec::new();
    for min in [u32::MAX, 0] {
        let Some((rig, stats)) = rig_with(|f| f.with_gpu_cull_min(min), false) else {
            return;
        };
        let kind = rig.impostors.register(impostor.clone()).unwrap();
        for g in 0..100u64 {
            let (gx, gz) = (
                (g % 10) as f64 * 100.0 - 500.0,
                (g / 10) as f64 * 100.0 - 500.0,
            );
            let placements = (0..1000)
                .map(|i| {
                    let (x, z) = ((i % 32) as f64 * 3.1, (i / 32) as f64 * 3.1);
                    ImpostorPlacement::new(kind, at(gx + x, 0.0, gz + z))
                })
                .collect();
            rig.impostors.set_group(g, placements).unwrap();
            rig.impostors.set_range(g, range).unwrap();
        }
        rigs.push((rig, stats));
    }
    let view = View::perspective(ViewId(0), at(3.0, 2.0, 7.0), 1.0, SIZE, SIZE);
    for (rig, _) in &mut rigs {
        rig.image(&view);
    }
    let c = rigs[0].0.counters();
    let (gpu, stats) = &rigs[1];
    let g = stats.read(gpu.r.device(), view.id).unwrap();
    println!("forest: {g:?}");
    assert_eq!(g.tested, 100_000);
    assert_eq!(gpu.counter("impostor.gpu_placements"), 100_000);
    assert_eq!(u64::from(g.drawn) * 2, c["impostor.drawn"]);
    assert_eq!(u64::from(g.frustum_culled) * 2, c["impostor.culled"]);
    assert_eq!(
        u64::from(g.distance_culled) * 2,
        c["impostor.distance_culled"]
    );
    assert!(g.drawn > 1_000, "{g:?}");
}

// GPU scene instances drawn as their impostor past an impostor distance (GEOM-24).

/// A rig whose culling feature hands instances past their impostor distance to the impostor
/// feature: the instance cull data table and the cull's stats. No occlusion, so the CPU can
/// say what each view keeps.
fn switch_rig() -> Option<(Rig, CullStatsReader, InstanceCulling)> {
    switch_rig_with_band(0.0)
}

/// [`switch_rig`] with a cross-fade band of `band_m` (GEOM-25); 0 is GEOM-24's hard switch.
fn switch_rig_with_band(band_m: f32) -> Option<(Rig, CullStatsReader, InstanceCulling)> {
    let device = Device::headless_for_test()?;
    if !device.caps().gpu_driven() {
        return None;
    }
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let impostors = Impostors::new();
    let culling = InstanceCulling::new();
    let mut cull = CullingFeature::new()
        .with_instance_culling(culling.clone())
        .with_impostors(impostors.clone());
    cull.occlusion = false;
    cull.imposter_fade_m = band_m;
    let stats = cull.stats();
    r.add_feature(Box::new(cull)).unwrap();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    Some((Rig { r, impostors }, stats, culling))
}

/// A row of 24 slabs ahead of the camera, 3 m apart from 4 m out, each turned and scaled its
/// own way.
fn slab_row() -> Vec<BatchTransform> {
    (0..24)
        .map(|i| BatchTransform {
            position: at(
                if i % 2 == 0 { -1.2 } else { 1.2 },
                0.0,
                -4.0 - 3.0 * i as f64,
            ),
            rotation: Quat::from_axis_angle(Vec3::new(0.1, 1.0, 0.2), i as f32 * 0.9),
            scale: Vec3::new(1.0, 1.1, 0.9) * (0.9 + (i % 3) as f32 * 0.1),
        })
        .collect()
}

/// How many of `row` (slabs, whose bounds' centre is their position) a view keeps as meshes
/// and as impostors with `data`, from the CPU: the frustum, then the switch.
fn twin(row: &[BatchTransform], view: &View, radius: f32, data: InstanceCullData) -> (u32, u32) {
    let planes = view.view_proj(WorldPos::ORIGIN).frustum_planes();
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    let (mut meshes, mut impostors) = (0, 0);
    for t in row {
        let c = t.position.relative_to(WorldPos::ORIGIN);
        let r = radius * t.scale.x.max(t.scale.y).max(t.scale.z);
        if planes
            .iter()
            .any(|q| q[0] * c.x + q[1] * c.y + q[2] * c.z + q[3] < -r)
        {
            continue;
        }
        let d = (c - eye).length();
        meshes += u32::from(data.draws_mesh(d));
        impostors += u32::from(data.draws_impostor(d));
    }
    (meshes, impostors)
}

#[test]
fn instances_switch_to_their_impostor_at_one_distance() {
    let Some((mut rig, stats, culling)) = switch_rig() else {
        return;
    };
    let mesh = slab([0.5, 1.0, 0.5]);
    let kind = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Hemisphere))
        .unwrap();
    let geometry = rig.mesh(&mesh);
    rig.impostors
        .set_geometry_impostor(geometry, Some(kind))
        .unwrap();
    let row = slab_row();
    let data = InstanceCullData::NONE.with_impostor(30.0);
    let batch = InstanceBatch::spawn(
        rig.r.scene_mut(),
        geometry,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &row,
        Some((&culling, data)),
    )
    .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.8, SIZE, SIZE);
    let radius = (0.5f32 * 0.5 + 1.0 + 0.5 * 0.5).sqrt();
    let switched = rig.image(&view);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    let (meshes, impostors) = twin(&row, &view, radius, data);
    println!("switch at 30 m: {meshes} meshes, {impostors} impostors; {s:?}");
    assert!(meshes >= 4 && impostors >= 4, "{meshes} {impostors}");
    // Each instance in the frustum drawn once, as its mesh nearer than 30 m and its impostor
    // from 30 m on.
    assert_eq!((s.visible, s.impostors), (meshes, impostors), "{s:?}");
    // The same picture as meshes to 30 m and the CPU path's impostors from 30 m on.
    culling
        .set_many(&batch.instances, InstanceCullData::new(0.0, 30.0))
        .unwrap();
    let placements = row
        .iter()
        .map(|t| ImpostorPlacement {
            impostor: kind,
            position: t.position,
            rotation: t.rotation,
            scale: t.scale,
        })
        .collect();
    rig.impostors.set_group(1, placements).unwrap();
    rig.impostors
        .set_range(
            1,
            ImpostorRange {
                min_distance: 30.0,
                max_distance: 0.0,
                shadows: false,
            },
        )
        .unwrap();
    let by_groups = rig.image(&view);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    assert_eq!((s.visible, s.impostors), (meshes, 0));
    let background = {
        let (mut empty, _) = rig_with(|f| f, false).unwrap();
        empty.image(&view)
    };
    let (iou, diff, pixels) = compare(&switched, &by_groups, &background);
    println!("against the CPU path: {pixels} pixels, IoU {iou:.4}, mean difference {diff:.3}");
    assert!(iou >= 0.99, "IoU {iou}");
    assert!(diff <= 1.0, "mean difference {diff}");
    rig.impostors.remove_group(1);
    culling.set_many(&batch.instances, data).unwrap();
    // An orthographic main view draws meshes, as it tests no distance.
    let mut ortho = view.clone();
    ortho.projection = Projection::Orthographic {
        height: 20.0,
        near: 0.1,
        far: 200.0,
    };
    rig.image(&ortho);
    let s = stats.read(rig.r.device(), ortho.id).unwrap();
    assert_eq!(s.impostors, 0);
    assert!(s.visible > 0);
    // `geo.imposters` off: nothing would draw an impostor, so every instance is a mesh.
    rig.r
        .apply_settings(&|key| (key == "geo.imposters").then_some(SettingValue::Bool(false)));
    rig.image(&view);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    assert_eq!((s.visible, s.impostors), (meshes + impostors, 0));
    rig.r
        .apply_settings(&|key| (key == "geo.imposters").then_some(SettingValue::Bool(true)));
    // Without the geometry's impostor the instances stay meshes; with it they switch again.
    rig.impostors.set_geometry_impostor(geometry, None).unwrap();
    rig.image(&view);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    assert_eq!((s.visible, s.impostors), (meshes + impostors, 0));
    rig.impostors
        .set_geometry_impostor(geometry, Some(kind))
        .unwrap();
    rig.image(&view);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    assert_eq!((s.visible, s.impostors), (meshes, impostors));
    assert!(rig
        .impostors
        .set_geometry_impostor(geometry, Some(ImpostorId(99)))
        .is_err());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn a_far_instance_casts_its_impostors_shadow() {
    let Some((mut rig, stats, culling)) = switch_rig() else {
        return;
    };
    let mesh = slab([0.5, 1.0, 0.5]);
    let kind = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Hemisphere))
        .unwrap();
    let geometry = rig.mesh(&mesh);
    rig.impostors
        .set_geometry_impostor(geometry, Some(kind))
        .unwrap();
    let data = InstanceCullData::NONE.with_impostor(20.0);
    // Two slabs side by side, 3 m apart, under a shadow view from above: one 10 m from the
    // main view's camera, one 40 m.
    let near = BatchTransform::at(at(0.0, 0.0, -10.0));
    let far = BatchTransform::at(at(0.0, 0.0, -40.0));
    let mut both = Vec::new();
    for t in [near, far] {
        both.push(
            InstanceBatch::spawn(
                rig.r.scene_mut(),
                geometry,
                MaterialId::DEFAULT,
                FLAG_CAST_SHADOW,
                &[t],
                Some((&culling, data)),
            )
            .unwrap(),
        );
    }
    let main = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.8, SIZE, SIZE);
    let shadow = View::shadow(ViewId(1), at(0.0, 30.0, -25.0), 40.0, 60.0, 512)
        .looking_at(at(0.0, 0.0, -25.0));
    let frame = |rig: &mut Rig, views: &[View]| {
        for _ in 0..2 {
            rig.r
                .render(&FrameInput { views, time: 0.0 })
                .expect("frame");
        }
    };
    frame(&mut rig, &[main.clone(), shadow.clone()]);
    let s = stats.read(rig.r.device(), shadow.id).unwrap();
    // The far one casts its impostor's shadow, the near one its mesh's.
    assert_eq!((s.visible, s.impostors), (1, 1), "{s:?}");
    let with_main = rig.r.capture(shadow.id).unwrap().to_f32().unwrap();
    let cast = |depths: &[[f32; 4]]| depths.iter().filter(|t| t[0] > 0.0).count();
    // Alone, a shadow view has no main view to measure from: both cast their meshes.
    frame(&mut rig, std::slice::from_ref(&shadow));
    let s = stats.read(rig.r.device(), shadow.id).unwrap();
    assert_eq!((s.visible, s.impostors), (2, 0), "{s:?}");
    let alone = rig.r.capture(shadow.id).unwrap().to_f32().unwrap();
    println!(
        "shadow texels: {} with the main view, {} alone",
        cast(&with_main),
        cast(&alone)
    );
    // The impostor's shadow covers about what the mesh's does.
    let (a, b) = (cast(&with_main) as f32, cast(&alone) as f32);
    assert!(a > 50.0 && (a - b).abs() <= b * 0.1, "{a} against {b}");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

// The mesh and impostor cross-fade (GEOM-25).

/// [`twin`] with a cross-fade band: instances in the band count as a mesh and an impostor.
fn twin_with_band(
    row: &[BatchTransform],
    view: &View,
    radius: f32,
    data: InstanceCullData,
    band_m: f32,
) -> (u32, u32, u32) {
    let planes = view.view_proj(WorldPos::ORIGIN).frustum_planes();
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    let (mut meshes, mut impostors, mut fading) = (0, 0, 0);
    for t in row {
        let c = t.position.relative_to(WorldPos::ORIGIN);
        let r = radius * t.scale.x.max(t.scale.y).max(t.scale.z);
        if planes
            .iter()
            .any(|q| q[0] * c.x + q[1] * c.y + q[2] * c.z + q[3] < -r)
        {
            continue;
        }
        let d = (c - eye).length();
        let fade = data.fade(d, band_m);
        meshes += u32::from(data.draws_mesh(d) || fade > 0);
        impostors += u32::from(data.draws_impostor(d));
        fading += u32::from(fade > 0);
    }
    (meshes, impostors, fading)
}

#[test]
fn instances_cross_fade_over_the_band() {
    const BAND: f32 = 8.0;
    let Some((mut rig, stats, culling)) = switch_rig_with_band(BAND) else {
        return;
    };
    let mesh = slab([0.5, 1.0, 0.5]);
    let kind = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Hemisphere))
        .unwrap();
    let geometry = rig.mesh(&mesh);
    rig.impostors
        .set_geometry_impostor(geometry, Some(kind))
        .unwrap();
    let radius = (0.5f32 * 0.5 + 1.0 + 0.5 * 0.5).sqrt();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.8, SIZE, SIZE);

    // The row: the instances in the band are drawn by both paths, the rest by one.
    let row = slab_row();
    let data = InstanceCullData::NONE.with_impostor(30.0);
    let batch = InstanceBatch::spawn(
        rig.r.scene_mut(),
        geometry,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &row,
        Some((&culling, data)),
    )
    .unwrap();
    rig.image(&view);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    let (meshes, impostors, fading) = twin_with_band(&row, &view, radius, data, BAND);
    println!("band of {BAND} m: {meshes} meshes, {impostors} impostors, {fading} in both; {s:?}");
    assert!(fading >= 2, "{fading} in the band");
    assert_eq!((s.visible, s.impostors), (meshes, impostors), "{s:?}");
    // `geo.imposter_fade_m` 0 is the hard switch.
    rig.r
        .apply_settings(&|key| (key == "geo.imposter_fade_m").then_some(SettingValue::Float(0.0)));
    rig.image(&view);
    let s = stats.read(rig.r.device(), view.id).unwrap();
    let (meshes, impostors) = twin(&row, &view, radius, data);
    assert_eq!((s.visible, s.impostors), (meshes, impostors), "{s:?}");
    rig.r.apply_settings(&|key| {
        (key == "geo.imposter_fade_m").then_some(SettingValue::Float(f64::from(BAND)))
    });
    for id in &batch.instances {
        rig.r.scene_mut().despawn(*id);
    }

    // One large slab, its mesh red and its impostor grey, at three places in the band. Where
    // both its mesh alone and its impostor alone cover a pixel, the cross-fade covers it too,
    // with the mesh's share of those pixels falling across the band as the fade says.
    let red = rig
        .r
        .scene_mut()
        .add_material(euc_renderer::MaterialParams {
            base_color: [0.9, 0.05, 0.05, 1.0],
            ..euc_renderer::MaterialParams::default()
        });
    let background = {
        let (mut empty, _) = rig_with(|f| f, false).unwrap();
        empty.image(&view)
    };
    let mut last_share = 1.0;
    for past in [1.0f64, 4.0, 7.0] {
        let d = 30.0 + past;
        let one = [BatchTransform {
            position: at(0.0, 0.0, -d),
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.6),
            scale: Vec3::new(4.0, 4.0, 4.0),
        }];
        let slab = InstanceBatch::spawn(
            rig.r.scene_mut(),
            geometry,
            red,
            FLAG_CAST_SHADOW,
            &one,
            Some((&culling, data)),
        )
        .unwrap();
        let mut picture = |cull: InstanceCullData| {
            culling.set_many(&slab.instances, cull).unwrap();
            rig.image(&view)
        };
        let both = picture(data);
        let mesh_only = picture(InstanceCullData::NONE);
        let impostor_only = picture(InstanceCullData::NONE.with_impostor(1.0));
        let (m, i, b) = (
            covered(&mesh_only, &background),
            covered(&impostor_only, &background),
            covered(&both, &background),
        );
        let is_red = |image: &[u8], k: usize| {
            let p = &image[k * 4..k * 4 + 4];
            i32::from(p[0]) > i32::from(p[1]) + 40
        };
        let shared: Vec<usize> = (0..m.len()).filter(|k| m[*k] && i[*k]).collect();
        let gaps = shared.iter().filter(|k| !b[**k]).count();
        let mesh_px = shared.iter().filter(|k| is_red(&both, **k)).count();
        let share = mesh_px as f32 / shared.len().max(1) as f32;
        let fade = data.fade(d as f32, BAND);
        let want = 1.0 - fade as f32 / 16.0;
        println!(
            "{past} m into the band: fade {fade}, {} shared pixels, {gaps} gaps, mesh share {share:.3} (want {want:.3})",
            shared.len()
        );
        assert!(shared.len() > 300, "{} shared pixels", shared.len());
        assert_eq!(gaps, 0, "pixels neither path drew");
        // Every red pixel of the cross-fade is one the mesh alone covers, and the mesh alone is
        // red where it covers.
        assert!((0..m.len()).all(|k| !is_red(&both, k) || m[k]));
        assert!(shared.iter().all(|k| is_red(&mesh_only, *k)));
        assert!(shared.iter().all(|k| !is_red(&impostor_only, *k)));
        assert!(
            (share - want).abs() <= 0.08,
            "mesh share {share}, want {want}"
        );
        assert!(share < last_share);
        last_share = share;
        for id in &slab.instances {
            rig.r.scene_mut().despawn(*id);
        }
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

// The cross-fade in shadow views and under `visbuffer` (GEOM-26).

/// [`switch_rig_with_band`] on the renderer's `pipeline`.
fn switch_rig_on(
    pipeline: euc_renderer::PipelineKind,
    band_m: f32,
) -> Option<(
    Rig,
    CullStatsReader,
    InstanceCulling,
    euc_geometry::VisReader,
)> {
    let device = Device::headless_for_test()?;
    if !device.caps().gpu_driven() {
        return None;
    }
    let desc = RendererDesc {
        settings: euc_renderer::RendererSettings {
            pipeline,
            ..euc_renderer::RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    let mut r = Renderer::new(&device, desc).expect("renderer");
    let impostors = Impostors::new();
    let culling = InstanceCulling::new();
    let mut cull = CullingFeature::new()
        .with_instance_culling(culling.clone())
        .with_impostors(impostors.clone());
    cull.occlusion = false;
    cull.imposter_fade_m = band_m;
    let (stats, vis) = (cull.stats(), cull.vis_reader());
    r.add_feature(Box::new(cull)).unwrap();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    Some((Rig { r, impostors }, stats, culling, vis))
}

impl Rig {
    /// A shadow view's raw depth (reverse-Z, 0 where nothing was drawn), rendered with the main
    /// view whose camera the switch is measured from.
    fn raw_shadow(&mut self, main: &View, shadow: &View) -> Vec<f32> {
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: &[main.clone(), shadow.clone()],
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        let data = self.r.capture(shadow.id).unwrap();
        data.to_f32().unwrap().iter().map(|t| t[0]).collect()
    }
}

#[test]
fn shadows_cross_fade_over_the_band() {
    const BAND: f32 = 8.0;
    let Some((mut rig, stats, culling)) = switch_rig_with_band(BAND) else {
        return;
    };
    let mesh = slab([0.5, 1.0, 0.5]);
    let kind = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Hemisphere))
        .unwrap();
    let geometry = rig.mesh(&mesh);
    rig.impostors
        .set_geometry_impostor(geometry, Some(kind))
        .unwrap();
    let main = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.8, SIZE, SIZE);

    // The row from above: every slab in the shadow view, each drawn as the main view's camera
    // says, the band's as both; the fading meshes are one more draw of their own.
    let row = slab_row();
    let data = InstanceCullData::NONE.with_impostor(30.0);
    let batch = InstanceBatch::spawn(
        rig.r.scene_mut(),
        geometry,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &row,
        Some((&culling, data)),
    )
    .unwrap();
    let above = View::shadow(ViewId(1), at(0.0, 50.0, -38.0), 90.0, 100.0, 256)
        .looking_at(at(0.0, 0.0, -38.0));
    let (mut meshes, mut impostors, mut fading) = (0, 0, 0);
    for t in &row {
        let d = t.position.relative_to(WorldPos::ORIGIN).length();
        let fade = data.fade(d, BAND);
        meshes += u32::from(data.draws_mesh(d) || fade > 0);
        impostors += u32::from(data.draws_impostor(d));
        fading += u32::from(fade > 0);
    }
    rig.raw_shadow(&main, &above);
    let s = stats.read(rig.r.device(), above.id).unwrap();
    println!("shadow view, band of {BAND} m: {meshes} meshes, {impostors} impostors, {fading} in both; {s:?}");
    assert!(fading >= 2, "{fading} in the band");
    assert_eq!(s.frustum_culled, 0, "{s:?}");
    assert_eq!((s.visible, s.impostors), (meshes, impostors), "{s:?}");
    // One batched draw of the solid meshes and one of the fading ones.
    assert_eq!(s.draws, 2, "{s:?}");
    rig.r
        .apply_settings(&|key| (key == "geo.imposter_fade_m").then_some(SettingValue::Float(0.0)));
    rig.raw_shadow(&main, &above);
    let s = stats.read(rig.r.device(), above.id).unwrap();
    assert_eq!(
        (s.visible, s.impostors, s.draws),
        (meshes - fading, impostors, 1),
        "{s:?}"
    );
    for id in &batch.instances {
        rig.r.scene_mut().despawn(*id);
    }

    // One large slab under a slanted light, 1, 4 and 7 m into the band, against its mesh's
    // shadow alone and its impostor's alone.
    let place = |rig: &mut Rig, d: f64| {
        let one = [BatchTransform {
            position: at(0.0, 0.0, -d),
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.6),
            scale: Vec3::new(3.0, 3.0, 3.0),
        }];
        let light = Vec3::new(0.3, -1.0, 0.2);
        let target = at(0.0, 0.0, -d);
        let eye = target.offset(light * (-30.0 / light.length()));
        let shadow = View::shadow(ViewId(1), eye, 10.0, 60.0, SHADOW).looking_at(target);
        let slab = InstanceBatch::spawn(
            rig.r.scene_mut(),
            geometry,
            MaterialId::DEFAULT,
            FLAG_CAST_SHADOW,
            &one,
            Some((&culling, data)),
        )
        .unwrap();
        (slab, shadow)
    };
    let band = |rig: &mut Rig, m: f32| {
        rig.r.apply_settings(&|key| {
            (key == "geo.imposter_fade_m").then_some(SettingValue::Float(f64::from(m)))
        });
    };
    band(&mut rig, BAND);
    let mut last_share = 1.0;
    for past in [1.0f64, 4.0, 7.0] {
        let d = 30.0 + past;
        let (slab, shadow) = place(&mut rig, d);
        let depth = |rig: &mut Rig, cull: InstanceCullData| {
            culling.set_many(&slab.instances, cull).unwrap();
            rig.raw_shadow(&main, &shadow)
        };
        let both = depth(&mut rig, data);
        let mesh_only = depth(&mut rig, InstanceCullData::NONE);
        let impostor_only = depth(&mut rig, InstanceCullData::NONE.with_impostor(1.0));
        let shared: Vec<usize> = (0..both.len())
            .filter(|k| mesh_only[*k] > 0.0 && impostor_only[*k] > 0.0)
            .collect();
        let gaps = shared.iter().filter(|k| both[**k] <= 0.0).count();
        // Each texel holds one of the two shadows' depths, or nothing where neither casts.
        let foreign = (0..both.len())
            .filter(|k| {
                let b = both[*k];
                b.to_bits() != mesh_only[*k].to_bits() && b.to_bits() != impostor_only[*k].to_bits()
            })
            .count();
        // Where the two depths differ, the texel says which path drew it.
        let split: Vec<usize> = shared
            .iter()
            .copied()
            .filter(|k| mesh_only[*k] != impostor_only[*k])
            .collect();
        let mesh_texels = split.iter().filter(|k| both[**k] == mesh_only[**k]).count();
        let share = mesh_texels as f32 / split.len().max(1) as f32;
        let fade = data.fade(d as f32, BAND);
        let want = 1.0 - fade as f32 / 16.0;
        println!(
            "{past} m into the band: fade {fade}, {} shared texels ({} told apart), {gaps} gaps, {foreign} foreign, mesh share {share:.3} (want {want:.3})",
            shared.len(),
            split.len()
        );
        assert!(split.len() > 300, "{} texels told apart", split.len());
        assert_eq!(gaps, 0, "texels neither path drew");
        assert_eq!(foreign, 0, "texels holding neither path's depth");
        assert!(
            (share - want).abs() <= 0.08,
            "mesh share {share}, want {want}"
        );
        assert!(share < last_share);
        last_share = share;
        for id in &slab.instances {
            rig.r.scene_mut().despawn(*id);
        }
    }

    // Outside the band nothing changes: before it the mesh's shadow, past it the impostor's,
    // bit for bit; with the band at 0, the impostor's from the distance on.
    let outside = |rig: &mut Rig, d: f64, m: f32| {
        band(rig, m);
        let (slab, shadow) = place(rig, d);
        let depth = |rig: &mut Rig, cull: InstanceCullData| {
            culling.set_many(&slab.instances, cull).unwrap();
            rig.raw_shadow(&main, &shadow)
        };
        let both = depth(rig, data);
        let mesh_only = depth(rig, InstanceCullData::NONE);
        let impostor_only = depth(rig, InstanceCullData::NONE.with_impostor(1.0));
        for id in &slab.instances {
            rig.r.scene_mut().despawn(*id);
        }
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        (bits(&both), bits(&mesh_only), bits(&impostor_only))
    };
    let (both, mesh_only, _) = outside(&mut rig, 29.0, BAND);
    assert!(both == mesh_only, "before the band: the mesh's shadow");
    let (both, _, impostor_only) = outside(&mut rig, 30.0 + f64::from(BAND) + 1.0, BAND);
    assert!(
        both == impostor_only,
        "past the band: the impostor's shadow"
    );
    let (both, _, impostor_only) = outside(&mut rig, 31.0, 0.0);
    assert!(both == impostor_only, "band 0: the impostor's shadow");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn the_visibility_buffer_cross_fades_over_the_band() {
    const BAND: f32 = 8.0;
    let Some((mut rig, stats, culling, vis)) =
        switch_rig_on(euc_renderer::PipelineKind::VisBuffer, BAND)
    else {
        return;
    };
    // The records come from the vis cull, which a page at WebGPU's default 8 storage buffers
    // a stage does not take. One line says so; in ci (`EUC_REQUIRE_GPU=1`) a native device must
    // take it (reviews/p4w-pr914-review.md D1).
    let caps = rig.r.device().caps();
    let needs = euc_geometry::VIS_CULL_STORAGE_BUFFERS;
    if !caps.indirect_first_instance || caps.max_storage_buffers_per_stage < needs {
        let line = format!(
            "the_visibility_buffer_cross_fades_over_the_band skipped: the vis cull is not taken \
             (indirect_first_instance={}, storage per stage={}, needs {needs})",
            caps.indirect_first_instance, caps.max_storage_buffers_per_stage
        );
        assert!(
            !euc_rhi::gpu_required() || rig.r.device().web_profile(),
            "{line}; EUC_REQUIRE_GPU=1 requires a native device to take it"
        );
        let _ = std::io::Write::write_fmt(&mut std::io::stderr(), format_args!("{line}\n"));
        return;
    }
    let mesh = slab([0.5, 1.0, 0.5]);
    let kind = rig
        .impostors
        .register(bake(&mesh, ImpostorLayout::Hemisphere))
        .unwrap();
    let geometry = rig.mesh(&mesh);
    rig.impostors
        .set_geometry_impostor(geometry, Some(kind))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.8, SIZE, SIZE);
    let background = rig.image(&view);
    let red = rig
        .r
        .scene_mut()
        .add_material(euc_renderer::MaterialParams {
            base_color: [0.9, 0.05, 0.05, 1.0],
            ..euc_renderer::MaterialParams::default()
        });
    let data = InstanceCullData::NONE.with_impostor(30.0);
    let mut last_share = 1.0;
    for past in [1.0f64, 4.0, 7.0] {
        let d = 30.0 + past;
        let one = [BatchTransform {
            position: at(0.0, 0.0, -d),
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.6),
            scale: Vec3::new(4.0, 4.0, 4.0),
        }];
        let slab = InstanceBatch::spawn(
            rig.r.scene_mut(),
            geometry,
            red,
            FLAG_CAST_SHADOW,
            &one,
            Some((&culling, data)),
        )
        .unwrap();
        let slot = rig.r.scene().slot(slab.instances[0]).unwrap();
        let fade = data.fade(d as f32, BAND);
        let picture = |rig: &mut Rig, cull: InstanceCullData| {
            culling.set_many(&slab.instances, cull).unwrap();
            rig.image(&view)
        };
        let both = picture(&mut rig, data);
        // The slab's records carry its share, and it is handed over too.
        let records = vis.read(rig.r.device(), view.id).unwrap();
        let shares: Vec<u32> = records
            .records()
            .filter(|r| r.slot == slot)
            .map(|r| r.fade)
            .collect();
        assert!(
            !shares.is_empty() && shares.iter().all(|f| *f == fade),
            "{shares:?}, want {fade}"
        );
        let s = stats.read(rig.r.device(), view.id).unwrap();
        assert_eq!((s.visible, s.impostors), (1, 1), "{s:?}");
        let mesh_only = picture(&mut rig, InstanceCullData::NONE);
        let impostor_only = picture(&mut rig, InstanceCullData::NONE.with_impostor(1.0));
        let (m, i, b) = (
            covered(&mesh_only, &background),
            covered(&impostor_only, &background),
            covered(&both, &background),
        );
        let is_red = |image: &[u8], k: usize| {
            let p = &image[k * 4..k * 4 + 4];
            i32::from(p[0]) > i32::from(p[1]) + 40
        };
        let shared: Vec<usize> = (0..m.len()).filter(|k| m[*k] && i[*k]).collect();
        let gaps = shared.iter().filter(|k| !b[**k]).count();
        let mesh_px = shared.iter().filter(|k| is_red(&both, **k)).count();
        let share = mesh_px as f32 / shared.len().max(1) as f32;
        let want = 1.0 - fade as f32 / 16.0;
        println!(
            "visbuffer, {past} m into the band: fade {fade}, {} shared pixels, {gaps} gaps, mesh share {share:.3} (want {want:.3})",
            shared.len()
        );
        assert!(shared.len() > 300, "{} shared pixels", shared.len());
        assert_eq!(gaps, 0, "pixels neither path drew");
        assert!((0..m.len()).all(|k| !is_red(&both, k) || m[k]));
        assert!(shared.iter().all(|k| is_red(&mesh_only, *k)));
        assert!(shared.iter().all(|k| !is_red(&impostor_only, *k)));
        assert!(
            (share - want).abs() <= 0.08,
            "mesh share {share}, want {want}"
        );
        assert!(share < last_share);
        last_share = share;
        // With the band at 0 the records carry no share and the slab is the impostor alone.
        rig.r.apply_settings(&|key| {
            (key == "geo.imposter_fade_m").then_some(SettingValue::Float(0.0))
        });
        culling.set_many(&slab.instances, data).unwrap();
        let hard = rig.image(&view);
        let s = stats.read(rig.r.device(), view.id).unwrap();
        assert_eq!((s.visible, s.impostors), (0, 1), "{s:?}");
        let records = vis.read(rig.r.device(), view.id).unwrap();
        assert!(records.records().all(|r| r.slot != slot));
        assert!(hard == impostor_only, "band 0: the impostor alone");
        rig.r.apply_settings(&|key| {
            (key == "geo.imposter_fade_m").then_some(SettingValue::Float(f64::from(BAND)))
        });
        for id in &slab.instances {
            rig.r.scene_mut().despawn(*id);
        }
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

// A view no longer drawn (REND-51).

/// REND-51: the impostor feature's per-view GPU cull parameters and statistics go with a view
/// the renderer has stopped drawing. Two views then one, three times: after the grace the
/// device's live textures and buffers are back at the one-view counts. With `forget_view`
/// emptied, the second view's buffers stay and the counts climb.
#[test]
fn a_view_no_longer_drawn_frees_its_impostor_buffers() {
    let baked = two_impostors();
    let Some((mut rig, _stats)) = rig_with(|f| f.with_gpu_cull_min(0), false) else {
        return;
    };
    let kinds: Vec<ImpostorId> = baked
        .iter()
        .map(|b| rig.impostors.register(b.clone()).unwrap())
        .collect();
    rig.impostors.set_group(1, field(&kinds, 400, 6.0)).unwrap();
    let first = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.6, SIZE, SIZE);
    let second = View::perspective(ViewId(7), at(0.5, 0.2, 0.0), 0.6, SIZE, SIZE);
    let frame = |rig: &mut Rig, both: bool| {
        let views = if both {
            vec![first.clone(), second.clone()]
        } else {
            vec![first.clone()]
        };
        rig.r
            .render(&FrameInput {
                views: &views,
                time: 0.0,
            })
            .expect("frame");
    };
    let live = |rig: &Rig| {
        let device = rig.r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers)
    };
    for _ in 0..=euc_renderer::VIEW_KEEP_FRAMES + 1 {
        frame(&mut rig, false);
    }
    let one = live(&rig);
    for round in 0..3 {
        frame(&mut rig, true);
        let both = live(&rig);
        assert!(
            both.1 > one.1,
            "round {round}: two views {both:?} against one {one:?}"
        );
        for _ in 0..euc_renderer::VIEW_KEEP_FRAMES + 2 {
            frame(&mut rig, false);
        }
        assert_eq!(
            live(&rig),
            one,
            "round {round}: back to the one-view counts"
        );
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// `impostor`'s planes block-compressed as the cook does: BC7 and BC5, or ETC2 RGBA8 and EAC
/// RG11 (APIPE-50c).
fn compressed(impostor: &Impostor, etc2: bool) -> Impostor {
    use euc_asset_pipeline::{
        bc4_encode_block, bc7_encode_block, eac11_encode_block, eac_encode_block,
        etc2_rgb_encode_block,
    };
    let mut out = impostor.clone();
    let sizes: Vec<usize> = (0..impostor.level_count())
        .map(|l| impostor.atlas_px(l) as usize)
        .collect();
    let encode = |plane: &mut ImpostorPlane, format: PlaneFormat| {
        for (level, px) in plane.levels.iter_mut().zip(&sizes) {
            let px = *px;
            let mut bytes = Vec::with_capacity(px * px);
            for by in 0..px / 4 {
                for bx in 0..px / 4 {
                    let t: [[u8; 4]; 16] = std::array::from_fn(|i| {
                        let at = ((by * 4 + i / 4) * px + bx * 4 + i % 4) * 4;
                        level[at..at + 4].try_into().unwrap()
                    });
                    let to11 = |v: u8| ((u32::from(v) * 2047 + 127) / 255) as u16;
                    match format {
                        PlaneFormat::Bc7 => bytes.extend(bc7_encode_block(&t)),
                        PlaneFormat::Bc5 => {
                            bytes.extend(bc4_encode_block(&t.map(|p| p[0])));
                            bytes.extend(bc4_encode_block(&t.map(|p| p[1])));
                        }
                        PlaneFormat::Etc2Rgba8 => {
                            bytes.extend(eac_encode_block(&t.map(|p| p[3])));
                            bytes.extend(etc2_rgb_encode_block(&t));
                        }
                        PlaneFormat::EacRg11 => {
                            bytes.extend(eac11_encode_block(&t.map(|p| to11(p[0]))));
                            bytes.extend(eac11_encode_block(&t.map(|p| to11(p[1]))));
                        }
                        PlaneFormat::Rgba8 => unreachable!(),
                    }
                }
            }
            *level = bytes;
        }
        plane.format = format;
    };
    let (colour, normal) = if etc2 {
        (PlaneFormat::Etc2Rgba8, PlaneFormat::EacRg11)
    } else {
        (PlaneFormat::Bc7, PlaneFormat::Bc5)
    };
    encode(&mut out.albedo, colour);
    encode(&mut out.normal, normal);
    encode(&mut out.surface, colour);
    out
}

/// One impostor placed in front of the camera, as `rig` draws it.
fn draw_one(rig: &mut Rig, impostor: Impostor) -> Vec<u8> {
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
    let id = rig.impostors.register(impostor).unwrap();
    rig.impostors
        .set_group(
            1,
            vec![ImpostorPlacement {
                impostor: id,
                position: at(0.4, 0.2, -12.0),
                rotation: Quat::from_axis_angle(Vec3::new(0.3, 1.0, 0.1), 2.0),
                scale: Vec3::new(1.0, 1.2, 0.9),
            }],
        )
        .unwrap();
    let image = rig.image(&view);
    rig.impostors.remove_group(1);
    image
}

/// APIPE-50c: an impostor whose planes are in a compression family the device lacks (ETC2 on
/// lavapipe, BC on a device made without BC) is decoded to RGBA8 on upload and draws as the
/// uncompressed impostor does; where the device has the family it uploads as it is.
#[test]
fn compressed_impostors_draw_on_a_device_with_or_without_their_family() {
    let mesh = slab([0.9, 0.5, 0.3]);
    let plain = bake(&mesh, ImpostorLayout::Sphere);
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
    // ETC2 on the default device (native where it has ETC2; lavapipe has none, so decoded),
    // ETC2 on a device made without ETC2 (always decoded), and BC on a device made without BC.
    for (etc2, without) in [(true, false), (true, true), (false, true)] {
        let desc = DeviceDesc {
            compressed_textures: !(without && !etc2),
            etc2_textures: !(without && etc2),
            ..DeviceDesc::for_test()
        };
        let Some(mut rig) = rig_on(&desc) else {
            return;
        };
        let background = rig.image(&view);
        let reference = draw_one(&mut rig, plain.clone());
        let packed = compressed(&plain, etc2);
        let format = euc_rhi::Format::Etc2Rgba8UnormSrgb;
        let native = if etc2 {
            rig.r.device().caps().supports(format)
        } else {
            rig.r.device().caps().texture_compression_bc
        };
        let drawn = draw_one(&mut rig, packed);
        let (iou, diff, pixels) = compare(&reference, &drawn, &background);
        println!(
            "etc2 {etc2}, family withheld {without}, native {native}: {pixels} pixels, IoU \
             {iou:.3}, mean difference {diff:.2}"
        );
        assert!(pixels > 400, "{pixels}");
        assert!(iou >= 0.97, "IoU {iou}");
        assert!(diff <= 4.0, "mean difference {diff}");
        assert_eq!(rig.counter("impostor.uploads"), 2);
    }
}

/// APIPE-50c: the CPU decode's cost on the render thread for an impostor at the default 2048
/// atlas: three planes, every level, as `decode_plane_level` runs on upload when the device
/// lacks the planes' family. Run it by hand optimised:
/// `cargo test --release -p euc_geometry --test impostor measure_impostor_cpu_decode -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times the decode on the wall clock; not sim code.
fn measure_impostor_cpu_decode() {
    use euc_geometry::impostor::decode_plane_level;
    // Alone in this process for the whole measurement (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut levels = Vec::new();
    let mut px = 2048u32;
    while px >= 4 {
        let bytes: Vec<u8> = (0..(px / 4) * (px / 4) * 2)
            .flat_map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed.to_le_bytes()
            })
            .collect();
        levels.push((px, bytes));
        px /= 2;
    }
    for (name, planes) in [
        (
            "ETC2",
            [
                PlaneFormat::Etc2Rgba8,
                PlaneFormat::EacRg11,
                PlaneFormat::Etc2Rgba8,
            ],
        ),
        ("BC", [PlaneFormat::Bc7, PlaneFormat::Bc5, PlaneFormat::Bc7]),
    ] {
        let mut times = Vec::new();
        for _ in 0..3 {
            let started = std::time::Instant::now();
            for format in planes {
                for (px, bytes) in &levels {
                    std::hint::black_box(decode_plane_level(format, *px, bytes));
                }
            }
            times.push(started.elapsed().as_secs_f64());
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{name} impostor, 2048 atlas, three planes: decode median {:.3} s",
            times[1]
        );
    }
}

// Group tints (CHAR-26).

/// The linear value of an sRGB-encoded byte.
fn srgb_to_linear(byte: u8) -> f64 {
    let c = f64::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

impl Rig {
    fn debug_image(&mut self, view: &View, debug: DebugView) -> Vec<u8> {
        self.r.set_debug_view(debug);
        let image = self.image(view);
        self.r.set_debug_view(DebugView::None);
        image
    }
}

/// `Albedo`, `Normals` and `Depth` of the main view.
fn tint_captures(rig: &mut Rig, view: &View) -> [Vec<u8>; 3] {
    [
        rig.debug_image(view, DebugView::Albedo),
        rig.debug_image(view, DebugView::Normals),
        rig.debug_image(view, DebugView::Depth),
    ]
}

#[test]
fn a_group_tint_multiplies_its_albedo_and_nothing_else() {
    for gpu in [false, true] {
        let Some((mut rig, _)) = rig_with(
            |f| f.with_gpu_cull_min(if gpu { 1 } else { u32::MAX }),
            false,
        ) else {
            return;
        };
        let mesh = slab([0.9, 0.9, 0.9]);
        let impostor = rig
            .impostors
            .register(bake(&mesh, ImpostorLayout::Sphere))
            .unwrap();
        let position = at(0.0, 0.0, -8.0);
        let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 0.4, SIZE, SIZE);
        let shadow = shadow_view(position, Vec3::new(-0.3, -1.0, -0.2), 15.0);
        let background = rig.debug_image(&view, DebugView::Albedo);
        // Errors: a key not set, and components that are not finite or are negative.
        assert!(rig.impostors.set_tint(5, [1.0; 3]).is_err());
        assert_eq!(rig.impostors.tint(5), None);
        let placements = vec![
            ImpostorPlacement::new(impostor, position),
            ImpostorPlacement::new(impostor, at(1.5, 0.5, -9.0)),
        ];
        rig.impostors.set_group(5, placements.clone()).unwrap();
        assert_eq!(rig.impostors.tint(5), Some([1.0; 3]));
        assert!(rig.impostors.set_tint(5, [f32::NAN, 1.0, 1.0]).is_err());
        assert!(rig.impostors.set_tint(5, [1.0, -0.5, 1.0]).is_err());
        let plain = tint_captures(&mut rig, &view);
        let plain_shadow = rig.shadow_depths(&shadow);
        // White is bit-identical to no call.
        rig.impostors.set_tint(5, [1.0; 3]).unwrap();
        assert_eq!(tint_captures(&mut rig, &view), plain, "gpu {gpu}");
        assert_eq!(rig.shadow_depths(&shadow), plain_shadow, "gpu {gpu}");
        // A colour: the same pixels, normals, depth and shadow; the albedo times the tint.
        let tint = [0.5, 0.25, 1.0];
        rig.impostors.set_tint(5, tint).unwrap();
        assert_eq!(rig.impostors.tint(5), Some(tint));
        let tinted = tint_captures(&mut rig, &view);
        assert_eq!(tinted[1], plain[1], "normals, gpu {gpu}");
        assert_eq!(tinted[2], plain[2], "depth, gpu {gpu}");
        assert_eq!(rig.shadow_depths(&shadow), plain_shadow, "gpu {gpu}");
        let (a, b) = (
            covered(&plain[0], &background),
            covered(&tinted[0], &background),
        );
        assert_eq!(a, b, "covered pixels, gpu {gpu}");
        let n = a.iter().filter(|c| **c).count();
        assert!(n > 500, "{n}");
        for (c, t) in tint.iter().enumerate() {
            let mean = |image: &[u8]| {
                a.iter()
                    .enumerate()
                    .filter(|(_, c)| **c)
                    .map(|(k, _)| srgb_to_linear(image[k * 4 + c]))
                    .sum::<f64>()
                    / n as f64
            };
            let (was, got) = (mean(&plain[0]), mean(&tinted[0]));
            println!("gpu {gpu}, channel {c}: {was:.4} to {got:.4} at tint {t}");
            assert!(
                (got - was * f64::from(*t)).abs() <= 1.0 / 255.0,
                "channel {c}: {got} against {was} × {t}, gpu {gpu}"
            );
        }
        // A new set_group keeps the tint.
        rig.impostors.set_group(5, placements).unwrap();
        assert_eq!(rig.impostors.tint(5), Some(tint));
    }
}
