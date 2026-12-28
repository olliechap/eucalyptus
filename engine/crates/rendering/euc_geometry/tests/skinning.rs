//! Compute skinning (GEOM-04) on whatever adapter is present (lavapipe in CI): the compute pass
//! against the renderer's vertex skinning, dual quaternions against their CPU oracle, the
//! `geo.skinning_method` setting, and one dispatch for a crowd. Each test returns early when
//! there is no adapter.

use std::sync::{Arc, Mutex};

use euc_geometry::{
    skin_normal_dq, skin_point_dq, skin_tangent, skin_tangent_dq, skin_vertex_rows, MorphTarget,
    MorphTargets, SkinSource, SkinWeights, SkinnedVertex, Skinning, SkinningFeature,
    SkinningMethod, SKIN_PASS,
};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::SCENE_WGSL;
use euc_renderer::{
    BufferWrite, BuildContext, FrameInput, InsertionPoint, InstanceDesc, InstanceId, Mat4,
    MeshData, PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, PipelineDesc, PipelineHandle, ShaderStages,
};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

/// A bar 2 m tall: rings of four vertices at seven heights, blending from joint 0 at the bottom
/// to joint 1 at the top. Weights sum to one and name joints the pose has, as the renderer's
/// vertex skinning assumes.
fn bar() -> MeshData {
    let mut mesh = MeshData::default();
    for ring in 0..7 {
        let y = ring as f32 / 3.0;
        let w = (ring as f32 / 6.0).clamp(0.0, 1.0);
        for (x, z) in [(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)] {
            mesh.positions.push([x, y, z]);
            mesh.uvs.push([x + 0.5, y * 0.5]);
            mesh.joints.push([0, 1, 0, 0]);
            mesh.weights.push([1.0 - w, w, 0.0, 0.0]);
            // U runs along +X; the sign alternates so the skinned sign is checked.
            mesh.tangents
                .push([1.0, 0.0, 0.0, if ring % 2 == 0 { 1.0 } else { -1.0 }]);
        }
    }
    for ring in 0..6u32 {
        for side in 0..4 {
            let a = ring * 4 + side;
            let b = ring * 4 + (side + 1) % 4;
            mesh.indices.extend([a, a + 4, b, b, a + 4, b + 4]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh
}

/// Joint 1 bends and twists about the bar's middle; joint 0 shifts and grows a little.
fn pose(angle: f32) -> [Transform; 2] {
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    let rotation = Quat::from_axis_angle(Vec3::new(0.3, 1.0, 0.6).normalize_or_zero(), angle);
    [
        Transform {
            translation: Vec3::new(0.1, 0.0, 0.05),
            rotation: Quat::from_axis_angle(Vec3::Y, angle * 0.25),
            scale: Vec3::new(1.1, 1.1, 1.1),
        },
        Transform {
            translation: pivot - rotation.rotate(pivot),
            rotation,
            scale: Vec3::ONE,
        },
    ]
}

fn matrices(pose: &[Transform]) -> Vec<Mat4> {
    pose.iter()
        .map(|t| euc_renderer::math::instance_matrix(t, Vec3::ZERO))
        .collect()
}

/// The renderer's vertex skinning (`skin_point` and `skin_normal` from its scene shader) run in
/// compute over one instance's vertices: the reference the compute pass must match.
const REFERENCE_WGSL: &str = r#"
@group(0) @binding(0) var<storage, read> source: array<u32>;
@group(0) @binding(1) var<storage, read_write> out: array<f32>;
@group(0) @binding(2) var<uniform> job: vec4<u32>;

@compute @workgroup_size(64)
fn reference(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= job.z) {
        return;
    }
    let s = (job.y + i) * 20u;
    let p = bitcast<vec3<f32>>(vec3<u32>(source[s], source[s + 1u], source[s + 2u]));
    let n = bitcast<vec3<f32>>(vec3<u32>(source[s + 3u], source[s + 4u], source[s + 5u]));
    let joints = vec4<u32>(source[s + 8u] & 0xffffu, source[s + 8u] >> 16u, source[s + 9u] & 0xffffu, source[s + 9u] >> 16u);
    let w = bitcast<vec4<f32>>(vec4<u32>(source[s + 10u], source[s + 11u], source[s + 12u], source[s + 13u]));
    let base = instance_palette(job.x);
    let now = skin_point(base, joints, w, p, false);
    let before = skin_point(base, joints, w, p, true);
    let normal = normalize(skin_normal(base, joints, w, n));
    let o = i * 12u;
    out[o] = now.x; out[o + 1u] = now.y; out[o + 2u] = now.z;
    out[o + 3u] = normal.x; out[o + 4u] = normal.y; out[o + 5u] = normal.z;
    out[o + 8u] = before.x; out[o + 9u] = before.y; out[o + 10u] = before.z;
}
"#;

#[derive(Default)]
struct ReferenceState {
    instance: Option<(InstanceId, u32, u32)>,
    out: Option<Buffer>,
}

/// Runs [`REFERENCE_WGSL`] for one instance every frame.
struct ReferenceFeature {
    state: Arc<Mutex<ReferenceState>>,
    gpu: Option<(PipelineHandle, BindGroupLayout, Buffer)>,
}

impl RenderFeature for ReferenceFeature {
    fn name(&self) -> &'static str {
        "test.vertex_skinning"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let compute = ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "test.vertex_skinning",
            vec![
                BindGroupLayoutEntry::new(0, compute, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, compute, BindingType::STORAGE_RW),
                BindGroupLayoutEntry::new(2, compute, BindingType::UniformBuffer),
            ],
        ))?;
        let source = format!("{SCENE_WGSL}{REFERENCE_WGSL}");
        let pipeline = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.vertex_skinning".into(),
                shader: ctx.shaders.stage(&source, "reference"),
                layouts: vec![layout, ctx.scene.layout()],
                push_constant_bytes: 0,
            }),
        )?;
        let job = device.create_buffer(&BufferDesc::new(
            "test.vertex_skinning.job",
            16,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        self.gpu = Some((pipeline, layout, job));
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let mut state = self.state.lock().unwrap();
        let Some((instance, first, count)) = state.instance else {
            return Ok(());
        };
        let Some((_, _, job)) = self.gpu else {
            return Ok(());
        };
        if state.out.is_none() {
            state.out = Some(ctx.device.create_buffer(&BufferDesc::new(
                "test.vertex_skinning.out",
                count as u64 * 48,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC,
            ))?);
        }
        let slot = ctx.scene.slot(instance).unwrap();
        let words: Vec<u8> = [slot, first, count, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        ctx.device.write_buffer(job, 0, &words)?;
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let state = self.state.lock().unwrap();
        let (Some((pipeline, layout, job)), Some(out), Some((_, _, count))) =
            (self.gpu, state.out, state.instance)
        else {
            return;
        };
        let source = ctx.scene.meshes().skinned_vertices();
        let scene_group = ctx.scene_group;
        graph.import_buffer("test.vertex_skinning.out", out, AccessScope::VERTEX);
        graph.add_pass(
            "test.vertex_skinning",
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: false },
            move |pass| {
                if let Some(b) = pass.buffer("test.vertex_skinning.out") {
                    pass.write_buffer(b, BufferWrite::Storage);
                }
                pass.side_effect();
                Box::new(move |ctx| {
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("test.vertex_skinning"));
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "test.vertex_skinning",
                            layout,
                            vec![
                                BindingResource::buffer(source),
                                BindingResource::buffer(out),
                                BindingResource::buffer(job),
                            ],
                        ),
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.encoder.dispatch(count.div_ceil(64), 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
    }
}

fn floats(device: &Device, buffer: Buffer, count: u32) -> Vec<[f32; 12]> {
    let bytes = device.read_buffer(buffer, 0, count as u64 * 48).unwrap();
    let f: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    f.as_chunks::<12>().0.to_vec()
}

fn near(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
}

fn v3(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

struct Setup {
    r: Renderer,
    skinning: Skinning,
    instance: InstanceId,
    geometry: euc_renderer::GeometryId,
    mesh: MeshData,
}

/// A renderer with the skinning feature, and one bar instance it skins (also drawn by the
/// renderer's own vertex-skinned bin).
fn setup(reference: Option<Arc<Mutex<ReferenceState>>>) -> Option<Setup> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = SkinningFeature::default();
    let skinning = feature.skinning();
    r.add_feature(Box::new(feature)).unwrap();
    let mesh = bar();
    let scene = r.scene_mut();
    let handle = scene.meshes_mut().upload(&device, &mesh).unwrap();
    let geometry = scene.meshes_mut().single(handle).unwrap();
    let instance = scene
        .spawn(InstanceDesc::new(geometry, at(0.0, -1.0, 0.0)))
        .unwrap();
    let source = SkinSource::new(scene, handle, &mesh).unwrap();
    assert_eq!((source.vertex_count, source.joints), (28, 2));
    skinning.add(instance, source);
    if let Some(state) = reference {
        state.lock().unwrap().instance = Some((instance, source.first_vertex, source.vertex_count));
        r.add_feature(Box::new(ReferenceFeature { state, gpu: None }))
            .unwrap();
    }
    Some(Setup {
        r,
        skinning,
        instance,
        geometry,
        mesh,
    })
}

fn frame(r: &mut Renderer) {
    r.render(&FrameInput {
        views: &[camera()],
        time: 0.0,
    })
    .expect("frame");
}

#[test]
fn compute_skinning_matches_vertex_skinning() {
    let reference = Arc::new(Mutex::new(ReferenceState::default()));
    let Some(mut s) = setup(Some(reference.clone())) else {
        return;
    };
    let device = s.r.device().clone();
    for angle in [0.4f32, -0.9, 1.3] {
        s.skinning
            .set_pose(s.r.scene_mut(), s.instance, &matrices(&pose(angle)))
            .unwrap();
        frame(&mut s.r);
        let skinned = s.skinning.read(&device, s.instance).unwrap();
        let out = reference.lock().unwrap().out.unwrap();
        let expected = floats(&device, out, s.mesh.positions.len() as u32);
        assert_eq!(skinned.len(), expected.len());
        for (i, (got, want)) in skinned.iter().zip(&expected).enumerate() {
            let pos = [want[0], want[1], want[2]];
            let normal = [want[3], want[4], want[5]];
            let previous = [want[8], want[9], want[10]];
            assert!(
                near(got.position, pos, 1e-4),
                "vertex {i} at {angle}: {got:?} {want:?}"
            );
            assert!(near(got.normal, normal, 1e-4), "normal {i} at {angle}");
            assert!(
                near(got.previous, previous, 1e-4),
                "previous {i} at {angle}"
            );
            assert_eq!(got.uv, s.mesh.uvs[i]);
            let t = s.mesh.tangents[i];
            let weights = SkinWeights {
                joints: s.mesh.joints[i],
                weights: s.mesh.weights[i],
            };
            let along = skin_tangent(Vec3::new(t[0], t[1], t[2]), &pose(angle), weights);
            assert!(
                near(
                    [got.tangent[0], got.tangent[1], got.tangent[2]],
                    v3(along),
                    1e-4
                ),
                "tangent {i} at {angle}: {:?} {along:?}",
                got.tangent
            );
            assert_eq!(got.tangent[3], t[3], "the bitangent sign stays");
        }
    }
    let report = s.r.last_report();
    assert_eq!(
        report
            .passes
            .iter()
            .filter(|p| p.ends_with(SKIN_PASS))
            .count(),
        1,
        "{:?}",
        report.passes
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// The CPU's skin from palette rows (CHAR-48) is the pass's, by both methods.
#[test]
fn cpu_rows_match_the_pass() {
    let Some(mut s) = setup(None) else {
        return;
    };
    let device = s.r.device().clone();
    let mut rows = vec![[0.0; 12]];
    s.skinning.palette_rows(s.instance, &mut rows);
    assert_eq!(rows, Vec::<[f32; 12]>::new(), "the bind pose has none");
    let mut apart = 0.0f32;
    // The last pose's second joint is scaled unevenly too, so its rows are no rotation.
    for (angle, uneven) in [(0.5, false), (1.4, false), (3.0, false), (1.4, true)] {
        let mut both = Vec::new();
        let mut joints = pose(angle);
        if uneven {
            joints[1].scale = Vec3::new(1.3, 1.0, 0.8);
        }
        for method in [SkinningMethod::Linear, SkinningMethod::DualQuat] {
            s.skinning.set_method(method);
            s.skinning
                .set_pose(s.r.scene_mut(), s.instance, &matrices(&joints))
                .unwrap();
            frame(&mut s.r);
            s.skinning.palette_rows(s.instance, &mut rows);
            assert_eq!(rows.len(), 2);
            let drawn = s.skinning.read(&device, s.instance).unwrap();
            for (i, got) in drawn.iter().enumerate() {
                let bind = SkinnedVertex {
                    position: s.mesh.positions[i],
                    normal: s.mesh.normals[i],
                    uv: s.mesh.uvs[i],
                    previous: s.mesh.positions[i],
                    tangent: s.mesh.tangents[i],
                };
                let (joints, weights) = (s.mesh.joints[i], s.mesh.weights[i]);
                let [p, n, t] = skin_vertex_rows(&bind, joints, weights, &rows, method);
                let why = format!("{method:?} at {angle}, uneven {uneven}, vertex {i}");
                assert!(near(got.position, v3(p), 1e-4), "{why}: {got:?} {p:?}");
                assert!(near(got.normal, v3(n), 1e-4), "{why}: {got:?} {n:?}");
                let [x, y, z, _] = got.tangent;
                assert!(near([x, y, z], v3(t), 1e-4), "{why}: {got:?} {t:?}");
            }
            both.push(drawn);
        }
        for (a, b) in both[0].iter().zip(&both[1]) {
            let off = |k: usize| (a.position[k] - b.position[k]).abs();
            apart = apart.max(off(0)).max(off(1)).max(off(2));
        }
    }
    assert!(apart > 0.02, "the methods differ: {apart} m");
    // What the pass leaves alone: no weight, and a joint past the palette.
    let vertex = SkinnedVertex {
        position: [1.0, 2.0, 3.0],
        normal: [0.0, 1.0, 0.0],
        uv: [0.0; 2],
        previous: [0.0; 3],
        tangent: [1.0, 0.0, 0.0, 1.0],
    };
    for method in [SkinningMethod::Linear, SkinningMethod::DualQuat] {
        let bind = skin_vertex_rows(&vertex, [0; 4], [0.0; 4], &rows, method);
        assert_eq!(
            bind.map(v3),
            [[1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
        );
    }
    let lost = skin_vertex_rows(
        &vertex,
        [9; 4],
        [1.0, 0.0, 0.0, 0.0],
        &rows,
        SkinningMethod::DualQuat,
    );
    assert_eq!(v3(lost[0]), vertex.position);
}

#[test]
fn dual_quaternion_skinning_matches_its_cpu_oracle() {
    let Some(mut s) = setup(None) else {
        return;
    };
    let device = s.r.device().clone();
    // The setting reaches the pass.
    let changed = s.r.apply_settings(&|key| {
        (key == "geo.skinning_method").then(|| SettingValue::Text("dualquat".into()))
    });
    assert!(
        changed.iter().any(|k| k == "geo.skinning_method"),
        "{changed:?}"
    );
    assert_eq!(s.skinning.method(), SkinningMethod::DualQuat);
    let (first, second) = (pose(0.5), pose(1.4));
    for p in [&first, &second] {
        s.skinning
            .set_pose(s.r.scene_mut(), s.instance, &matrices(p))
            .unwrap();
        frame(&mut s.r);
    }
    let skinned = s.skinning.read(&device, s.instance).unwrap();
    for (i, v) in skinned.iter().enumerate() {
        let weights = SkinWeights {
            joints: s.mesh.joints[i],
            weights: s.mesh.weights[i],
        };
        let p = Vec3::new(
            s.mesh.positions[i][0],
            s.mesh.positions[i][1],
            s.mesh.positions[i][2],
        );
        let n = Vec3::new(
            s.mesh.normals[i][0],
            s.mesh.normals[i][1],
            s.mesh.normals[i][2],
        );
        assert!(
            near(v.position, v3(skin_point_dq(p, &second, weights)), 1e-4),
            "vertex {i}: {v:?}"
        );
        assert!(
            near(v.previous, v3(skin_point_dq(p, &first, weights)), 1e-4),
            "previous {i}"
        );
        assert!(
            near(v.normal, v3(skin_normal_dq(n, &second, weights)), 1e-4),
            "normal {i}"
        );
        let t = s.mesh.tangents[i];
        let along = skin_tangent_dq(Vec3::new(t[0], t[1], t[2]), &second, weights);
        assert!(
            near([v.tangent[0], v.tangent[1], v.tangent[2]], v3(along), 1e-4),
            "tangent {i}"
        );
        assert_eq!(v.tangent[3], t[3]);
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_crowd_skins_in_one_dispatch_and_bounds_follow_the_pose() {
    let Some(mut s) = setup(None) else {
        return;
    };
    let device = s.r.device().clone();
    let geometry = s.geometry;
    let source = s.skinning.source(s.instance).unwrap();
    let scene = s.r.scene_mut();
    let mut crowd = vec![s.instance];
    for k in 1..64 {
        let instance = scene
            .spawn(InstanceDesc::new(
                geometry,
                at(k as f64 * 0.5 - 16.0, -1.0, -6.0),
            ))
            .unwrap();
        s.skinning.add(instance, source);
        crowd.push(instance);
    }
    for (k, instance) in crowd.iter().enumerate() {
        s.skinning
            .set_pose(
                s.r.scene_mut(),
                *instance,
                &matrices(&pose(k as f32 * 0.05)),
            )
            .unwrap();
    }
    frame(&mut s.r);
    let stats = s.skinning.stats();
    assert_eq!((stats.instances, stats.vertices), (64, 64 * 28));
    let report = s.r.last_report();
    assert_eq!(
        report
            .passes
            .iter()
            .filter(|p| p.ends_with(SKIN_PASS))
            .count(),
        1
    );
    // Every skinned vertex lies in its instance's posed sphere.
    for instance in &crowd {
        let (centre, radius) = s.skinning.local_bounds(*instance).unwrap();
        for v in s.skinning.read(&device, *instance).unwrap() {
            let p = Vec3::new(v.position[0], v.position[1], v.position[2]);
            assert!((p - centre).length() <= radius + 1e-4);
        }
    }
    // Removed instances stop being skinned.
    for instance in &crowd[32..] {
        s.skinning.remove(*instance);
    }
    frame(&mut s.r);
    assert_eq!(s.skinning.stats().instances, 32);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// An instance drawn another way gives its skinned vertices back and takes them again, and
/// instances of one mesh share its morph deltas.
#[test]
fn a_released_instance_holds_no_vertices_and_morphs_are_shared() {
    let Some(mut s) = setup(None) else {
        return;
    };
    let device = s.r.device().clone();
    let source = s.skinning.source(s.instance).unwrap();
    let place = InstanceDesc::new(s.geometry, at(0.5, -1.0, -6.0));
    let second = s.r.scene_mut().spawn(place).unwrap();
    s.skinning.add_released(second, source);
    frame(&mut s.r);
    assert_eq!(s.skinning.stats().instances, 1);
    assert!(s.skinning.read(&device, second).is_err());

    s.skinning.set_source(second, source);
    let targets = Arc::new(MorphTargets {
        targets: vec![MorphTarget {
            name: "wide".into(),
            positions: vec![[1.0, 0.0, 0.0]; source.vertex_count as usize],
            normals: Vec::new(),
        }],
    });
    for instance in [s.instance, second] {
        s.skinning.set_shared_morphs(instance, &targets).unwrap();
    }
    s.skinning.set_morph_weights(second, &[0.5]).unwrap();
    frame(&mut s.r);
    let stats = s.skinning.stats();
    assert_eq!((stats.instances, stats.morph_sets), (2, 1));
    let first_x = |i| s.skinning.read(&device, i).unwrap()[0].position[0];
    assert!((first_x(second) - first_x(s.instance)).abs() > 0.4);

    // A released instance keeps its targets; removing the last user frees the deltas.
    s.skinning.remove(s.instance);
    s.skinning.release(second);
    frame(&mut s.r);
    let stats = s.skinning.stats();
    assert_eq!((stats.instances, stats.morph_sets), (0, 1));
    s.skinning.remove(second);
    frame(&mut s.r);
    let stats = s.skinning.stats();
    assert_eq!((stats.instances, stats.morph_sets), (0, 0));
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// Vertices given for a frame (CHAR-11) replace the skinned ones in that frame alone, the rest
/// of the mesh is skinned and morphed as without them, and what does not fit is refused.
#[test]
fn given_vertices_last_one_frame_and_leave_the_rest_skinned() {
    let Some(mut s) = setup(None) else {
        return;
    };
    let device = s.r.device().clone();
    // A different delta at each vertex, so a job reading another vertex's shows.
    let targets = MorphTargets {
        targets: (0..2)
            .map(|t| MorphTarget {
                name: format!("t{t}"),
                positions: (0..28).map(|i| [i as f32 * 0.01, 0.0, t as f32]).collect(),
                normals: vec![[0.1, 0.0, 0.0]; 28],
            })
            .collect(),
    };
    s.skinning.set_morphs(s.instance, &targets).unwrap();
    s.skinning
        .set_morph_weights(s.instance, &[0.5, 0.25])
        .unwrap();
    s.skinning
        .set_pose(s.r.scene_mut(), s.instance, &matrices(&pose(0.6)))
        .unwrap();
    // Twice, so last frame's pose and weights are this one's.
    frame(&mut s.r);
    frame(&mut s.r);
    let skinned = s.skinning.read(&device, s.instance).unwrap();
    let whole = s.skinning.stats();
    assert_eq!((whole.vertices, whole.deformed), (28, 0));

    let given: Vec<SkinnedVertex> = (0..28)
        .map(|i| SkinnedVertex {
            position: [i as f32, 1.0, 2.0],
            normal: [0.0, 0.0, 1.0],
            uv: [0.25, 0.5],
            previous: [i as f32, 3.0, 4.0],
            tangent: [1.0, 0.0, 0.0, -1.0],
        })
        .collect();
    for (first, count) in [(5, 9), (0, 4), (20, 8), (0, 28)] {
        let end = first + count;
        let run = &given[first..end];
        s.skinning
            .set_deformed(s.instance, first as u32, run)
            .unwrap();
        frame(&mut s.r);
        let got = s.skinning.read(&device, s.instance).unwrap();
        assert_eq!(&got[first..end], run);
        assert_eq!(got[..first], skinned[..first], "before {first}");
        assert_eq!(got[end..], skinned[end..], "after {end}");
        let stats = s.skinning.stats();
        assert_eq!(
            (stats.instances, stats.vertices, stats.deformed),
            (1, 28 - count as u32, count as u32)
        );
        assert_eq!(stats.morph_targets, if count == 28 { 0 } else { 2 });
        // Nothing given for the next frame: all of it is skinned.
        frame(&mut s.r);
        assert_eq!(s.skinning.read(&device, s.instance).unwrap(), skinned);
        assert_eq!(s.skinning.stats(), whole);
    }

    // Refused, and an earlier push for the same frame goes with it.
    let push = |first: u32, run: &[SkinnedVertex]| s.skinning.set_deformed(s.instance, first, run);
    let mut broken = given.clone();
    broken[3].normal[1] = f32::NAN;
    for (first, run) in [(1, &given[..]), (u32::MAX, &given[..1]), (0, &broken[..])] {
        push(4, &given[..2]).unwrap();
        let refused = push(first, run);
        assert!(
            matches!(refused, Err(RenderError::BadMesh(_))),
            "{refused:?}"
        );
        frame(&mut s.r);
        assert_eq!(s.skinning.stats(), whole);
    }
    // Two pushes for one frame: the last one is drawn.
    push(0, &given[..6]).unwrap();
    push(3, &given[3..5]).unwrap();
    frame(&mut s.r);
    assert_eq!(s.skinning.stats().deformed, 2);
    // A push does not outlive a frame that leaves its instance out, or a change of mesh.
    push(4, &given[..2]).unwrap();
    s.skinning.set_skipped(s.instance, true);
    frame(&mut s.r);
    s.skinning.set_skipped(s.instance, false);
    frame(&mut s.r);
    assert_eq!(s.skinning.stats(), whole);
    let source = s.skinning.source(s.instance).unwrap();
    let shorter = SkinSource {
        vertex_count: 20,
        ..source
    };
    push(4, &given[..2]).unwrap();
    s.skinning.set_source(s.instance, shorter);
    frame(&mut s.r);
    let stats = s.skinning.stats();
    assert_eq!((stats.vertices, stats.deformed), (20, 0));
    push(4, &given[..2]).unwrap();
    s.skinning.release(s.instance);
    s.skinning.set_source(s.instance, shorter);
    frame(&mut s.r);
    assert_eq!(s.skinning.stats().deformed, 0);

    // The extra sphere joins the pose's until it is taken away.
    let posed = s.skinning.local_bounds(s.instance).unwrap();
    let far = (Vec3::new(9.0, 0.0, 0.0), 0.5);
    s.skinning.set_extra_bounds(s.instance, Some(far));
    let (centre, radius) = s.skinning.local_bounds(s.instance).unwrap();
    for (c, r) in [posed, far] {
        assert!((c - centre).length() + r <= radius * (1.0 + 1e-6));
    }
    s.skinning.set_extra_bounds(s.instance, None);
    assert_eq!(s.skinning.local_bounds(s.instance), Some(posed));
    assert_eq!(device.take_validation_errors(), Vec::new());
}
