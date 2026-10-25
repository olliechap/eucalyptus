//! The particle domain (MAT-07) on the GPU: camera-facing quads from a test-local stage, drawn
//! at `Translucency` by a test-local feature as VFX will, against the CPU twin
//! (`euc_materials::particle::twin`); the fallback while compiling; stage checks; and options
//! that cost no permutations. Each test returns early when there is no adapter.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::rig::{
    at, hit, neighbourhood_edge, ray, settings, test_quads, view, Scene, SIZE, WAIT,
};
use euc_materials::particle::twin;
use euc_materials::{
    particle_inputs_group, particle_inputs_layout_desc, standard_material, InstanceStatus,
    Material, MaterialDomain, MaterialError, MaterialGraph, MaterialInstance, MaterialLibrary,
    MaterialSettings, NodeOp, ParameterDecl, ParameterValue, ParticleBlend, ParticleDraw,
    ParticleLighting, ParticleOptions, ParticleStageId, SharedRuntime, STANDARD_OPAQUE,
};
use euc_math::{Vec3, WorldPos};
use euc_renderer::{
    BuildContext, InsertionPoint, MaterialId, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, ResourceUse, TextureRead, UseKind, View, ViewKind, GBUFFER_DEPTH, SCENE_HDR,
};
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindingResource, Buffer, BufferDesc, BufferUsage,
    LoadOp, StoreOp,
};

/// One particle as the stage reads it.
#[derive(Clone, Copy, Debug)]
struct Particle {
    material: MaterialId,
    options: ParticleOptions,
    centre: Vec3,
    size: f32,
    color: [f32; 4],
    lighting: [f32; 3],
    soft_m: f32,
    emissive: [f32; 3],
}

impl Particle {
    fn bytes(&self) -> Vec<u8> {
        let c = self.centre;
        let l = self.lighting;
        [
            c.x,
            c.y,
            c.z,
            self.size,
            self.color[0],
            self.color[1],
            self.color[2],
            self.color[3],
            l[0],
            l[1],
            l[2],
            self.soft_m,
            0.0,
            0.0,
            0.0,
            0.0,
        ]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
    }
}

#[derive(Default)]
struct Shared {
    particles: Vec<Particle>,
    /// The draws handed out last frame, one per particle.
    draws: Vec<Option<ParticleDraw>>,
}

/// Draws its particles back to front in buffer order at `Translucency`, as VFX does.
struct TestParticles {
    runtime: SharedRuntime,
    stage: Arc<Mutex<Option<ParticleStageId>>>,
    shared: Arc<Mutex<Shared>>,
    on: Arc<AtomicBool>,
    gpu: Option<(BindGroupLayout, BindGroupLayout, Buffer, BindGroup)>,
}

impl RenderFeature for TestParticles {
    fn name(&self) -> &'static str {
        "test.particles"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Translucency, SCENE_HDR, UseKind::Modify),
            ResourceUse::new(InsertionPoint::Translucency, GBUFFER_DEPTH, UseKind::Read),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let stage_layout = device.create_bind_group_layout(&test_quads().layout)?;
        let inputs = device.create_bind_group_layout(&particle_inputs_layout_desc())?;
        let buffer = device.create_buffer(&BufferDesc::new(
            "test.particles",
            64 * 16,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))?;
        let group = device.create_bind_group(&BindGroupDesc::sequential(
            "test.particles",
            stage_layout,
            vec![BindingResource::buffer(buffer)],
        ))?;
        self.gpu = Some((stage_layout, inputs, buffer, group));
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some((_, _, buffer, _)) = self.gpu else {
            return Ok(());
        };
        let shared = self.shared.lock().unwrap();
        let bytes: Vec<u8> = shared.particles.iter().flat_map(Particle::bytes).collect();
        if !bytes.is_empty() {
            ctx.device.write_buffer(buffer, 0, &bytes)?;
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let (Some((_, inputs, _, group)), Some(stage)) = (self.gpu, *self.stage.lock().unwrap())
        else {
            return;
        };
        let mut shared = self.shared.lock().unwrap();
        let draws: Vec<Option<ParticleDraw>> = {
            let mut rt = self.runtime.lock().unwrap();
            shared
                .particles
                .iter()
                .map(|p| rt.particle_draw(p.material, stage))
                .collect()
        };
        shared.draws = draws.clone();
        if !self.on.load(Ordering::Relaxed) {
            return;
        }
        let view_layout = ctx.view_layout;
        graph.add_pass(
            "test.particles",
            InsertionPoint::Translucency,
            PassKind::Raster,
            move |pass| {
                if let Some(t) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, t, LoadOp::Load, StoreOp::Store);
                }
                let depth = pass
                    .texture(GBUFFER_DEPTH)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                Box::new(move |ctx| {
                    let (Some(depth), Some(view)) =
                        (depth.and_then(|t| ctx.texture(t)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "renderer.view",
                            view_layout,
                            vec![BindingResource::buffer(view)],
                        ),
                    );
                    ctx.encoder.set_bind_group(1, group);
                    ctx.encoder
                        .bind_transient(2, &particle_inputs_group(inputs, depth));
                    for (i, draw) in draws.iter().enumerate() {
                        let Some(draw) = draw else {
                            continue;
                        };
                        ctx.encoder.set_pipeline(draw.pipeline);
                        ctx.encoder.set_bind_group(3, draw.bind_group);
                        ctx.encoder.draw(6, 1, 0, i as u32);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }
}

struct Rig {
    s: Scene,
    view: View,
    stage: Arc<Mutex<Option<ParticleStageId>>>,
    shared: Arc<Mutex<Shared>>,
    on: Arc<AtomicBool>,
}

/// The wall, `cube(0.5)` scaled (6, 6, 1) at (0, 0, −2.5), seen at an angle.
fn rig(settings: MaterialSettings) -> Option<Rig> {
    let stage = Arc::new(Mutex::new(None));
    let shared = Arc::new(Mutex::new(Shared::default()));
    let on = Arc::new(AtomicBool::new(true));
    let (st, sh, o) = (stage.clone(), shared.clone(), on.clone());
    let mut s = Scene::new(settings, true, move |runtime| {
        vec![Box::new(TestParticles {
            runtime: runtime.clone(),
            stage: st,
            shared: sh,
            on: o,
            gpu: None,
        }) as Box<dyn RenderFeature>]
    })?;
    let grey = {
        let mut rt = s.runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.add_instance(
            s.r.scene_mut(),
            MaterialInstance::new("wall", STANDARD_OPAQUE),
        )
        .unwrap()
    };
    s.spawn_box(Vec3::new(0.0, 0.0, -2.5), Vec3::new(6.0, 6.0, 1.0), grey);
    Some(Rig {
        s,
        view: view(at(1.2, 0.4, 2.0), at(0.0, 0.0, -1.5)),
        stage,
        shared,
        on,
    })
}

impl Rig {
    fn add_stage(&mut self) -> ParticleStageId {
        let id = self
            .s
            .runtime
            .lock()
            .unwrap()
            .add_particle_stage(test_quads())
            .unwrap();
        *self.stage.lock().unwrap() = Some(id);
        id
    }

    fn material(&mut self, name: &str, options: ParticleOptions) {
        let mut material = Material::new(name, particle_graph());
        material.particle = options;
        self.s
            .runtime
            .lock()
            .unwrap()
            .add_material(material)
            .unwrap();
    }

    fn instance(&mut self, instance: MaterialInstance) -> MaterialId {
        let mut rt = self.s.runtime.lock().unwrap();
        rt.add_instance(self.s.r.scene_mut(), instance).unwrap()
    }

    fn settle(&mut self) -> common::capture::Frame {
        let view = self.view.clone();
        self.s.settle(&view)
    }

    fn render(&mut self) {
        let view = self.view.clone();
        self.s.render(&view);
    }
}

/// `base = VertexColor.rgb`, `opacity = saturate(1 − 2·|uv − 0.5|) · VertexColor.a`,
/// `emissive = emissive_factor`.
fn particle_graph() -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    g.parameters = vec![ParameterDecl::vec3("emissive_factor", [0.0; 3])];
    let colour = g.add(NodeOp::VertexColor);
    g.connect_output(colour, "rgb", "base_color");
    let uv = g.add(NodeOp::TexCoord);
    let half = g.add(NodeOp::Constant {
        value: vec![0.5, 0.5],
    });
    let centred = g.add(NodeOp::Subtract);
    g.connect(uv, "out", centred, "a");
    g.connect(half, "out", centred, "b");
    let length = g.add(NodeOp::Length);
    g.connect(centred, "out", length, "x");
    let two = g.add(NodeOp::Constant { value: vec![2.0] });
    let scaled = g.add(NodeOp::Multiply);
    g.connect(length, "out", scaled, "a");
    g.connect(two, "out", scaled, "b");
    let inverted = g.add(NodeOp::OneMinus);
    g.connect(scaled, "out", inverted, "x");
    let disc = g.add(NodeOp::Saturate);
    g.connect(inverted, "out", disc, "x");
    let opacity = g.add(NodeOp::Multiply);
    g.connect(disc, "out", opacity, "a");
    g.connect(colour, "a", opacity, "b");
    g.connect_output(opacity, "out", "opacity");
    let emissive = g.add(NodeOp::Parameter {
        name: "emissive_factor".into(),
    });
    g.connect_output(emissive, "out", "emissive");
    g
}

fn options(lighting: ParticleLighting, blend: ParticleBlend) -> ParticleOptions {
    ParticleOptions { lighting, blend }
}

/// The ray's hit with a particle's camera-facing quad: its uv and the hit point.
fn quad_uv(view: &View, p: &Particle, (o, d): (Vec3, Vec3)) -> Option<([f32; 2], Vec3)> {
    let right = view.rotation.rotate(Vec3::new(1.0, 0.0, 0.0));
    let up = view.rotation.rotate(Vec3::new(0.0, 1.0, 0.0));
    let back = view.rotation.rotate(Vec3::new(0.0, 0.0, 1.0));
    let denom = d.dot(back);
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (p.centre - o).dot(back) / denom;
    let q = o + d * t;
    let a = (q - p.centre).dot(right) / p.size;
    let b = (q - p.centre).dot(up) / p.size;
    let uv = [a + 0.5, 0.5 - b];
    (uv.iter().all(|c| (0.0..=1.0).contains(c))).then_some((uv, q))
}

/// View depth of a world point: its distance along the camera's forward axis.
fn view_depth(view: &View, point: Vec3) -> f32 {
    let forward = view.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    (point - eye).dot(forward)
}

fn opacity(p: &Particle, uv: [f32; 2]) -> f32 {
    let (x, y) = (uv[0] - 0.5, uv[1] - 0.5);
    (1.0 - 2.0 * (x * x + y * y).sqrt()).clamp(0.0, 1.0) * p.color[3]
}

#[test]
fn particle_golden_matches_the_cpu_twin() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    rig.add_stage();
    let unlit_alpha = options(ParticleLighting::Unlit, ParticleBlend::Alpha);
    let lit_alpha = options(ParticleLighting::Lit, ParticleBlend::Alpha);
    let unlit_add = options(ParticleLighting::Unlit, ParticleBlend::Additive);
    rig.material("p.unlit_alpha", unlit_alpha);
    rig.material("p.lit_alpha", lit_alpha);
    rig.material("p.unlit_add", unlit_add);
    let m1 = rig.instance(MaterialInstance::new("p1", "p.unlit_alpha"));
    let m2 = rig.instance(
        MaterialInstance::new("p2", "p.lit_alpha")
            .with("emissive_factor", ParameterValue::Vec3([0.05, 0.0, 0.0])),
    );
    let m3 = rig.instance(MaterialInstance::new("p3", "p.unlit_add"));
    let particles = vec![
        Particle {
            material: m1,
            options: unlit_alpha,
            centre: Vec3::new(-0.4, 0.0, -1.9),
            size: 1.2,
            color: [0.9, 0.3, 0.1, 0.8],
            lighting: [1.0; 3],
            soft_m: 0.5,
            emissive: [0.0; 3],
        },
        Particle {
            material: m2,
            options: lit_alpha,
            centre: Vec3::new(0.3, 0.1, -1.0),
            size: 1.0,
            color: [0.8, 0.8, 0.8, 1.0],
            lighting: [0.2, 0.4, 0.8],
            soft_m: 0.0,
            emissive: [0.05, 0.0, 0.0],
        },
        Particle {
            material: m3,
            options: unlit_add,
            centre: Vec3::new(0.0, -0.2, -0.5),
            size: 0.8,
            color: [0.2, 0.5, 0.3, 1.0],
            lighting: [1.0; 3],
            soft_m: 0.0,
            emissive: [0.0; 3],
        },
    ];
    rig.shared.lock().unwrap().particles = particles.clone();
    rig.on.store(false, Ordering::Relaxed);
    let pre = rig.settle();
    rig.on.store(true, Ordering::Relaxed);
    let post = rig.settle();
    assert!(
        rig.shared
            .lock()
            .unwrap()
            .draws
            .iter()
            .all(|d| d.is_some_and(|d| !d.fallback)),
        "own pipelines"
    );
    assert_eq!(pre.hdr.len(), (SIZE * SIZE) as usize);

    let (mut covered, mut soft, mut overlap) = (0, 0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            let r = ray(&rig.view, WorldPos::ORIGIN, x, y);
            let scene = hit(&rig.s.boxes, r).map(|(_, point, ..)| view_depth(&rig.view, point));
            let hits: Vec<Option<([f32; 2], Vec3)>> =
                particles.iter().map(|p| quad_uv(&rig.view, p, r)).collect();
            if hits.iter().all(Option::is_none) {
                assert_eq!(
                    pre.hdr[i].map(f32::to_bits),
                    post.hdr[i].map(f32::to_bits),
                    "uncovered pixel ({x}, {y})"
                );
                continue;
            }
            if hits
                .iter()
                .flatten()
                .any(|(uv, _)| uv.iter().any(|c| !(0.05..=0.95).contains(c)))
                || neighbourhood_edge(&pre, x, y)
            {
                continue;
            }
            let mut dst = pre.hdr[i];
            let mut p1_fade = None;
            for (p, h) in particles.iter().zip(&hits) {
                let Some((uv, q)) = h else {
                    continue;
                };
                let fade = twin::soft_fade(scene, view_depth(&rig.view, *q), p.soft_m);
                if p.soft_m > 0.0 {
                    p1_fade = Some(fade);
                }
                let src = twin::shade(
                    p.options,
                    [p.color[0], p.color[1], p.color[2]],
                    p.emissive,
                    opacity(p, *uv),
                    p.lighting,
                    fade,
                );
                dst = twin::over(dst, src);
            }
            covered += 1;
            if p1_fade.is_some_and(|f| f > 0.05 && f < 0.95) {
                soft += 1;
            }
            if hits[2].is_some() && (hits[0].is_some() || hits[1].is_some()) {
                overlap += 1;
            }
            for (c, (&g, &w)) in post.hdr[i].iter().zip(&dst).enumerate() {
                assert!(
                    (g - w).abs() <= 2e-3 + 1e-2 * w.abs(),
                    "({x}, {y}) channel {c}: {g} want {w}"
                );
            }
        }
    }
    println!("covered {covered}, soft band {soft}, P3 overlaps {overlap}");
    assert!(covered >= 150, "{covered} covered pixels");
    assert!(soft >= 30, "{soft} pixels in P1's soft band");
    assert!(overlap >= 30, "{overlap} pixels where P3 overlaps");
}

fn one_particle(material: MaterialId) -> Particle {
    Particle {
        material,
        options: ParticleOptions::default(),
        centre: Vec3::new(0.3, 0.1, -1.0),
        size: 1.0,
        color: [0.8, 0.8, 0.8, 1.0],
        lighting: [1.0; 3],
        soft_m: 0.0,
        emissive: [0.0; 3],
    }
}

fn changed(a: &common::capture::Frame, b: &common::capture::Frame) -> usize {
    (0..a.hdr.len()).filter(|&i| a.hdr[i] != b.hdr[i]).count()
}

#[test]
fn particle_fallback_draws_while_compiling() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    let stage = rig.add_stage();
    rig.on.store(false, Ordering::Relaxed);
    let pre = rig.settle();
    rig.on.store(true, Ordering::Relaxed);
    rig.material("p.late", ParticleOptions::default());
    let id = rig.instance(MaterialInstance::new("late", "p.late"));
    let draw = rig
        .s
        .runtime
        .lock()
        .unwrap()
        .particle_draw(id, stage)
        .expect("a draw");
    assert!(draw.fallback, "the fallback while compiling");
    rig.shared.lock().unwrap().particles = vec![one_particle(id)];
    rig.render();
    let frame = rig.s.read();
    assert!(changed(&pre, &frame) > 50, "the fallback draws");
    // The pipeline binds at the next frame's start, and that frame draws with it.
    rig.s.wait();
    rig.render();
    assert_eq!(
        rig.s.runtime.lock().unwrap().counters().particle_fallback,
        0
    );
    let draw = rig
        .s
        .runtime
        .lock()
        .unwrap()
        .particle_draw(id, stage)
        .unwrap();
    assert!(!draw.fallback);

    // With mat.uber_fallback off, add_instance compiles before it returns.
    let Some(mut blocking) = rig_blocking() else {
        return;
    };
    let stage = blocking.add_stage();
    blocking.material("p.now", ParticleOptions::default());
    let id = blocking.instance(MaterialInstance::new("now", "p.now"));
    let draw = blocking
        .s
        .runtime
        .lock()
        .unwrap()
        .particle_draw(id, stage)
        .unwrap();
    assert!(!draw.fallback);
}

fn rig_blocking() -> Option<Rig> {
    rig(MaterialSettings {
        uber_fallback: false,
        ..settings()
    })
}

#[test]
fn particle_stages_are_checked() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    rig.material("p", ParticleOptions::default());
    let id = rig.instance(MaterialInstance::new("p.i", "p"));
    let mut rt = rig.s.runtime.lock().unwrap();
    assert_eq!(rt.status("p.i"), Some(InstanceStatus::NoPass));
    let refused =
        |rt: &mut euc_materials::MaterialRuntime, stage| match rt.add_particle_stage(stage) {
            Err(MaterialError::Format(message)) => message,
            other => panic!("{other:?}"),
        };
    let mut bad = test_quads();
    bad.name = "Bad-Name".into();
    assert!(refused(&mut rt, bad).contains("Bad-Name"));
    let mut grouped = test_quads();
    grouped.name = "grouped".into();
    grouped
        .wgsl
        .push_str("\n@group(3) @binding(9) var<uniform> nope: vec4<f32>;\n");
    assert!(refused(&mut rt, grouped).contains("@group(3)"));
    let mut broken = test_quads();
    broken.name = "broken".into();
    broken
        .wgsl
        .push_str("\nfn oops() -> f32 { return nothing; }\n");
    match rt.add_particle_stage(broken) {
        Err(MaterialError::InvalidGraph { diagnostics }) => {
            let d = &diagnostics[0];
            assert_eq!(d.include.as_deref(), Some("particle_stage.broken"), "{d:?}");
            assert!(d.line.is_some(), "{d:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(rt.particle_stage("broken"), None);
    let stage = rt.add_particle_stage(test_quads()).unwrap();
    assert!(refused(&mut rt, test_quads()).contains("registered"));
    assert_eq!(rt.counters().particle_stages, 1);
    // Not a particle instance, or not a stage.
    let wall = rt.material_id("wall").unwrap();
    assert_eq!(rt.particle_draw(wall, stage), None);
    assert_eq!(rt.particle_draw(id, ParticleStageId(99)), None);
    rt.wait_idle(WAIT);
    drop(rt);
    rig.render();
    assert_eq!(
        rig.s.runtime.lock().unwrap().status("p.i"),
        Some(InstanceStatus::Ready)
    );
}

#[test]
fn particle_options_add_no_permutations() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    rig.add_stage();
    rig.material(
        "p.a",
        options(ParticleLighting::Unlit, ParticleBlend::Alpha),
    );
    rig.material(
        "p.b",
        options(ParticleLighting::Lit, ParticleBlend::Additive),
    );
    let mut rt = rig.s.runtime.lock().unwrap();
    let (a, b) = (rt.material("p.a").unwrap(), rt.material("p.b").unwrap());
    let ca = a.graph.compile(&Default::default()).unwrap();
    let cb = b.graph.compile(&Default::default()).unwrap();
    assert_eq!(ca.hash, cb.hash);
    let manifest = rt.pso_manifest().unwrap();
    let record = |label: &str| {
        manifest
            .records
            .iter()
            .find(|r| r.label == label)
            .unwrap_or_else(|| panic!("{label}"))
            .clone()
    };
    let ra = record("materials.p.a.particle.test_quads");
    let rb = record("materials.p.b.particle.test_quads");
    assert_eq!(ra.spec, rb.spec);
    assert_eq!(
        manifest
            .records
            .iter()
            .filter(|r| r.label.contains(".particle."))
            .count(),
        3,
        "two materials and the fallback"
    );
    drop(rt);
    let mut library = MaterialLibrary::new(settings());
    for name in ["p.a", "p.b"] {
        let material = rig
            .s
            .runtime
            .lock()
            .unwrap()
            .material(name)
            .unwrap()
            .clone();
        library.add_material(material).unwrap();
    }
    let report = library.permutation_report();
    for row in &report.materials {
        assert_eq!(row.count, 1, "{}", row.material);
    }
}

/// Lit particles' path (VFX-07): the renderer's forward lighting composes with the particle
/// forward template in one fragment pipeline, at group 2 beside the scene depth.
#[test]
fn forward_light_composes_with_the_particle_forward_template() {
    use euc_renderer::shaders::{FORWARD_LIGHT_WGSL, VIEW_WGSL};
    use euc_rhi::{
        BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, ColorTarget, Device, Format,
        GraphicsPipelineDesc, PipelineDesc, PipelineStatus, ShaderLibrary, ShaderStages,
    };
    let Ok(device) = Device::headless() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let entry = r#"
@vertex
fn vs_test(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u), f32(i >> 1u), 0.5, 1.0);
}

@fragment
fn fs_test(@builtin(position) clip: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec3<f32>(0.0, 1.0, -2.0);
    let n = vec3<f32>(0.0, 0.0, 1.0);
    let lit = fwd_direct(p, n, n, clip.xy, vec3<f32>(0.5), 0.5, 0.0);
    let pixel = fwd_pixel_of(p);
    let fade = fwd_soft_fade(vec2<i32>(clip.xy), 2.0, 0.1);
    let sum = lit.diffuse + lit.specular + fwd_ambient_irradiance(p, n) + vec3<f32>(pixel, fade);
    return vec4<f32>(sum, 1.0);
}
"#;
    let source = format!(
        "{VIEW_WGSL}{FORWARD_LIGHT_WGSL}{}{entry}",
        euc_materials::shader::FORWARD_WGSL
    );
    let layout = |label: &str, entries| {
        device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))
            .unwrap()
    };
    let empty = layout("test.empty", Vec::new());
    let mut group2 = vec![BindGroupLayoutEntry::new(
        1,
        ShaderStages::VERTEX_FRAGMENT,
        BindingType::DEPTH_2D,
    )];
    group2.extend(euc_renderer::forward_light_layout_entries(
        ShaderStages::VERTEX_FRAGMENT,
    ));
    let group2 = layout("test.particle_forward", group2);
    let library = ShaderLibrary::new();
    let mut desc =
        GraphicsPipelineDesc::new("test.particle_forward", library.stage(&source, "vs_test"));
    desc.fragment = Some(library.stage(&source, "fs_test"));
    desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
    desc.layouts = vec![r.view_layout(), empty, group2];
    let cache = device.pipeline_cache();
    let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
    assert_eq!(
        cache.status(pipeline),
        PipelineStatus::Ready,
        "{:?}",
        cache.error(pipeline)
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}
