//! Impostor rendering (GEOM-16) on whatever adapter is present (lavapipe in CI): the shader's
//! frame lookup against its CPU twin, an impostor against the mesh it was baked from, depth,
//! the fade, the setting and placements from HLOD-style parts. Each test returns early when
//! there is no adapter.

use std::sync::{Arc, Mutex};

use euc_geometry::{
    placement_frames, ImpostorFeature, ImpostorId, ImpostorPlacement, ImpostorRange, Impostors,
    IMPOSTOR_FRAMES_WGSL,
};
use euc_geometry_build::impostor::{
    BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
};
use euc_geometry_format::impostor::{frames_around, Impostor, ImpostorLayout};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::ready_pipeline;
use euc_renderer::{
    BufferWrite, BuildContext, FrameInput, InsertionPoint, InstanceDesc, MeshData, PassKind,
    PrepareContext, Projection, RenderError, RenderFeature, RenderGraph, Renderer, RendererDesc,
    View, ViewId,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, PipelineDesc, PipelineHandle, ShaderStages,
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
    let device = Device::headless().ok()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let impostors = Impostors::new();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    Some(Rig { r, impostors })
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
        let pipeline = ready_pipeline(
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
    let Ok(device) = Device::headless() else {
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
