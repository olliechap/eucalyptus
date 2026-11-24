//! The volume domain (MAT-16) on whatever adapter is present (lavapipe in CI), through a
//! compute stage of the test's own: environment's volumetric fog, the domain's first caller, is
//! not built yet. The stage evaluates a material at a row of points and marches a ray, and the
//! numbers are compared with `volume::twin`. Each test returns early without an adapter.

use std::time::Duration;

use euc_materials::volume::twin::{self, Integration, Medium};
use euc_materials::{
    shader::view_layout_desc, Material, MaterialDomain, MaterialFeature, MaterialGraph,
    MaterialInstance, MaterialRuntime, MaterialSettings, NodeOp, SharedRuntime, ValueType,
    VolumeDispatch, VolumeStage, VolumeStageId,
};
use euc_math::WorldPos;
use euc_renderer::{FrameInput, MaterialId, Renderer, RendererDesc, View, ViewId};
use euc_rhi::{
    BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    BufferDesc, BufferUsage, ComputePassDesc, Device, ShaderStages,
};

const WAIT: Duration = Duration::from_secs(120);
/// Points the stage evaluates, then one march.
const POINTS: u32 = 8;
const STEPS: u32 = 16;
const TIME: f32 = 2.0;
const STEP_M: f32 = 1.5;
const LIGHT: f32 = 3.0;

const STAGE_WGSL: &str = r#"
@group(1) @binding(0) var<storage, read_write> volume_out: array<vec4<f32>>;
// x: time, y: the march's step in metres, z: the light on every step.
@group(2) @binding(0) var<uniform> volume_in: vec4<f32>;

@compute @workgroup_size(8)
fn cs_volume_test(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= 8u) {
        return;
    }
    let p = vec3<f32>(f32(i) * 0.5, 1.0, -f32(i) * 0.25);
    let m = mat_volume_medium(p, volume_in.x);
    volume_out[i * 2u] = vec4<f32>(m.density, m.albedo);
    volume_out[i * 2u + 1u] = vec4<f32>(m.emission, 0.0);
    if (i == 0u) {
        var acc = mat_volume_begin();
        for (var k = 0u; k < 16u; k = k + 1u) {
            let q = vec3<f32>((f32(k) + 0.5) * volume_in.y, 1.0, 0.0);
            mat_volume_add(&acc, mat_volume_medium(q, volume_in.x), vec3<f32>(volume_in.z), volume_in.y);
        }
        volume_out[16u] = vec4<f32>(acc.radiance, acc.transmittance);
    }
}
"#;

fn stage() -> VolumeStage {
    VolumeStage {
        name: "test".into(),
        wgsl: STAGE_WGSL.into(),
        entry: "cs_volume_test".into(),
        layout: BindGroupLayoutDesc::new(
            "test.volume_out",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::COMPUTE,
                BindingType::STORAGE_RW,
            )],
        ),
        inputs_layout: BindGroupLayoutDesc::new(
            "test.volume_in",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::COMPUTE,
                BindingType::UniformBuffer,
            )],
        ),
    }
}

struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
    stage: VolumeStageId,
}

impl Rig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                param_buffer_mb: 16,
                ..MaterialSettings::default()
            },
        )
        .expect("runtime")
        .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        let stage = runtime
            .lock()
            .unwrap()
            .add_volume_stage(stage())
            .expect("stage");
        Some(Self { r, runtime, stage })
    }

    fn material(&mut self, name: &str, graph: MaterialGraph) -> MaterialId {
        let mut runtime = self.runtime.lock().unwrap();
        runtime.add_material(Material::new(name, graph)).unwrap();
        runtime
            .add_instance(
                self.r.scene_mut(),
                MaterialInstance::new(format!("{name}.i"), name),
            )
            .unwrap()
    }

    /// Waits for pipelines and runs two frames, which bind the instances.
    fn settle(&mut self) {
        self.runtime.lock().unwrap().wait_idle(WAIT);
        let view = View::perspective(ViewId(0), WorldPos::default(), 1.0, 8, 8);
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
        }
    }

    fn dispatch(&mut self, material: Option<MaterialId>) -> VolumeDispatch {
        self.runtime
            .lock()
            .unwrap()
            .volume_dispatch(material, self.stage)
            .expect("dispatch")
    }

    /// Runs the stage with `dispatch`: the media at the points and the march.
    fn run(&self, dispatch: VolumeDispatch) -> (Vec<Medium>, Integration) {
        let device = self.r.device().clone();
        let out = device
            .create_buffer(&BufferDesc::new(
                "test.volume_out",
                (u64::from(POINTS) * 2 + 1) * 16,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC,
            ))
            .unwrap();
        let input: Vec<u8> = [TIME, STEP_M, LIGHT, 0.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let inputs = device
            .create_buffer_init(
                &BufferDesc::new("test.volume_in", 16, BufferUsage::UNIFORM),
                &input,
            )
            .unwrap();
        // A view of zeros: the stage's material reads no view.
        let view = device
            .create_buffer_init(
                &BufferDesc::new("test.view", 1024, BufferUsage::UNIFORM),
                &[0u8; 1024],
            )
            .unwrap();
        let s = stage();
        let layouts = [
            view_layout_desc(),
            s.layout.clone(),
            s.inputs_layout.clone(),
        ]
        .map(|desc| device.create_bind_group_layout(&desc).unwrap());
        device.submit_with("test.volume", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new("test.volume"));
            encoder.set_pipeline(dispatch.pipeline);
            for (group, (layout, buffer)) in layouts.iter().zip([view, out, inputs]).enumerate() {
                encoder.bind_transient(
                    group as u32,
                    &BindGroupDesc::sequential(
                        "test.volume",
                        *layout,
                        vec![BindingResource::buffer(buffer)],
                    ),
                );
            }
            encoder.set_bind_group(3, dispatch.bind_group);
            encoder.dispatch(1, 1, 1);
            encoder.end_compute_pass();
        });
        let bytes = device
            .read_buffer(out, 0, (u64::from(POINTS) * 2 + 1) * 16)
            .unwrap();
        let v: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let media = (0..POINTS as usize)
            .map(|i| {
                let a = &v[i * 8..i * 8 + 8];
                Medium {
                    density: a[0],
                    albedo: [a[1], a[2], a[3]],
                    emission: [a[4], a[5], a[6]],
                }
            })
            .collect();
        let m = &v[POINTS as usize * 8..];
        (
            media,
            Integration {
                radiance: [m[0], m[1], m[2]],
                transmittance: m[3],
            },
        )
    }
}

/// Density 0.05 + 0.1 × x, an albedo of (0.2, 0.4, 1.5) (kept to 1), emission
/// (0.5 × y, 0, time / 8).
fn graph() -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Volume);
    let p = g.add(NodeOp::WorldPosition);
    let x = g.add(NodeOp::Swizzle { mask: "x".into() });
    let y = g.add(NodeOp::Swizzle { mask: "y".into() });
    g.connect(p, "out", x, "x");
    g.connect(p, "out", y, "x");
    let k = g.add(NodeOp::Constant { value: vec![0.1] });
    let scaled = g.add(NodeOp::Multiply);
    g.connect(x, "out", scaled, "a");
    g.connect(k, "out", scaled, "b");
    let base = g.add(NodeOp::Constant { value: vec![0.05] });
    let density = g.add(NodeOp::Add);
    g.connect(scaled, "out", density, "a");
    g.connect(base, "out", density, "b");
    g.connect_output(density, "out", "density");
    let albedo = g.add(NodeOp::Color {
        value: [0.2, 0.4, 1.5, 1.0],
    });
    g.connect_output(albedo, "out", "base_color");
    let half = g.add(NodeOp::Constant { value: vec![0.5] });
    let red = g.add(NodeOp::Multiply);
    g.connect(y, "out", red, "a");
    g.connect(half, "out", red, "b");
    let time = g.add(NodeOp::Time);
    let eighth = g.add(NodeOp::Constant { value: vec![0.125] });
    let blue = g.add(NodeOp::Multiply);
    g.connect(time, "out", blue, "a");
    g.connect(eighth, "out", blue, "b");
    let zero = g.add(NodeOp::Constant { value: vec![0.0] });
    let emission = g.add(NodeOp::Combine);
    g.connect(red, "out", emission, "x");
    g.connect(zero, "out", emission, "y");
    g.connect(blue, "out", emission, "z");
    g.connect_output(emission, "out", "emissive");
    g
}

/// What `graph()` says at `p`, through the twin's clamps.
fn medium_at(p: [f32; 3]) -> Medium {
    twin::sample(
        0.05 + 0.1 * p[0],
        [0.2, 0.4, 1.5],
        [0.5 * p[1], 0.0, TIME * 0.125],
    )
}

fn close(a: f32, b: f32, what: &str) {
    assert!(
        (a - b).abs() <= 1e-5 * b.abs().max(1.0),
        "{what}: {a} against {b}"
    );
}

#[test]
fn a_volume_material_matches_the_twin_at_points_and_along_a_march() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("no adapter: skipped");
        return;
    };
    let id = rig.material("haze", graph());
    rig.settle();
    let dispatch = rig.dispatch(Some(id));
    assert!(!dispatch.fallback);
    let (media, march) = rig.run(dispatch);
    for (i, got) in media.iter().enumerate() {
        let f = i as f32;
        let want = medium_at([f * 0.5, 1.0, -f * 0.25]);
        close(got.density, want.density, &format!("density {i}"));
        for c in 0..3 {
            close(got.albedo[c], want.albedo[c], &format!("albedo {i}"));
            close(got.emission[c], want.emission[c], &format!("emission {i}"));
        }
    }
    let mut want = Integration::default();
    for k in 0..STEPS {
        let q = [(k as f32 + 0.5) * STEP_M, 1.0, 0.0];
        want.add(medium_at(q), [LIGHT; 3], STEP_M);
    }
    close(march.transmittance, want.transmittance, "transmittance");
    for c in 0..3 {
        close(march.radiance[c], want.radiance[c], "radiance");
    }
    assert!(
        want.transmittance < 0.2 && want.radiance[2] > 1.0,
        "{want:?}"
    );
}

#[test]
fn standard_volume_dispatches_for_no_material_and_for_one_that_fails() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // The graph checks pass; the device refuses the module.
    rig.runtime
        .lock()
        .unwrap()
        .set_include(
            "broken",
            "fn broken(x: vec3<f32>) -> vec3<f32> { return no_such_value; }",
        )
        .unwrap();
    let mut g = MaterialGraph::new(MaterialDomain::Volume);
    let p = g.add(NodeOp::WorldPosition);
    let call = g.add(NodeOp::Custom {
        include: "broken".into(),
        function: "broken".into(),
        inputs: vec![("x".into(), ValueType::Vec3)],
        output: ValueType::Vec3,
    });
    g.connect(p, "out", call, "x");
    g.connect_output(call, "out", "emissive");
    let broken = rig.material("broken", g);
    rig.settle();
    let standard = twin::sample(0.02, [0.9; 3], [0.0; 3]);
    for (material, fallback) in [(None, false), (Some(broken), true)] {
        let dispatch = rig.dispatch(material);
        assert_eq!(dispatch.fallback, fallback);
        let (media, _) = rig.run(dispatch);
        for got in media {
            close(got.density, standard.density, "density");
            assert_eq!(got.emission, [0.0; 3]);
            close(got.albedo[0], 0.9, "albedo");
        }
    }
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!((counters.volume_stages, counters.volume_fallback), (1, 1));
}
