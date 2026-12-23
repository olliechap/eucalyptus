//! The particle domain (MAT-07) on the GPU: camera-facing quads from a test-local stage, drawn
//! at `Translucency` by a test-local feature as VFX will, against the CPU twin
//! (`euc_materials::particle::twin`); the fallback while compiling; stage checks; and options
//! that cost no permutations. Each test returns early when there is no adapter.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::rig::{
    at, hit, lit_test_quads, neighbourhood_edge, pixel_test_quads, ray, settings, test_quads,
    test_quads_callable, view, Scene, SIZE, WAIT,
};
use euc_materials::particle::twin;
use euc_materials::{
    particle_inputs_group, particle_inputs_layout_desc, particle_lit_inputs_group,
    particle_lit_inputs_layout_desc, standard_material, InstanceStatus, Material, MaterialDomain,
    MaterialError, MaterialGraph, MaterialInstance, MaterialLibrary, MaterialSettings, NodeOp,
    ParameterDecl, ParameterValue, ParticleBlend, ParticleDraw, ParticleInputs, ParticleLighting,
    ParticleOptions, ParticleStageId, ParticleVertexStage, SharedRuntime, STANDARD_OPAQUE,
};
use euc_math::{Vec3, WorldPos};
use euc_renderer::forward_light::twin::fog_apply;
use euc_renderer::{
    BuildContext, ForwardDirectional, ForwardFog, ForwardFogReads, ForwardLight, ForwardLightReads,
    InsertionPoint, MaterialId, PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph,
    ResourceUse, TextureRead, UseKind, View, ViewKind, FORWARD_FOG, FORWARD_FOG_VOLUME,
    GBUFFER_DEPTH, SCENE_HDR,
};
use euc_rhi::{
    AccessScope, BindGroup, BindGroupDesc, BindGroupLayout, BindingResource, Buffer, BufferDesc,
    BufferUsage, Format, LoadOp, StoreOp, Texture, TextureDesc, TextureDimension, TextureRegion,
    TextureState, TextureUsage,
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
    /// A fog of this constant in-scatter (rgb) and transmittance (a) in front of everything
    /// beyond a centimetre, published as the environment would (ENV-19).
    fog: Option<[f32; 4]>,
    /// The way to a white directional light of 1, the only light there is, when set.
    to_light: Option<Vec3>,
}

/// The test fog's volume: 4³ texels, all one value.
const FOG_TEXELS: u32 = 4;

/// An `f32` as half-float bits (normal values; truncates).
fn half_bits(v: f32) -> u16 {
    if v == 0.0 {
        return 0;
    }
    let b = v.to_bits();
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    (((b >> 16) & 0x8000) | ((exp as u32) << 10) | ((b >> 13) & 0x3ff)) as u16
}

/// Draws its particles back to front in buffer order at `Translucency`, as VFX does.
struct TestParticles {
    runtime: SharedRuntime,
    stage: Arc<Mutex<Option<ParticleStageId>>>,
    shared: Arc<Mutex<Shared>>,
    on: Arc<AtomicBool>,
    gpu: Option<Gpu>,
}

/// The stage's group 1 and its buffer, and both group 2 layouts.
#[derive(Clone, Copy)]
struct Gpu {
    inputs: BindGroupLayout,
    lit_inputs: BindGroupLayout,
    buffer: Buffer,
    group: BindGroup,
    fog: Buffer,
    fog_volume: Texture,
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
        let lit_inputs = device.create_bind_group_layout(&particle_lit_inputs_layout_desc())?;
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
        let fog = device.create_buffer(&BufferDesc::new(
            "test.fog",
            ForwardFog::BYTES,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        let mut desc = TextureDesc::d2(
            "test.fog_volume",
            FOG_TEXELS,
            FOG_TEXELS,
            Format::Rgba16Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        desc.dimension = TextureDimension::D3;
        desc.extent = [FOG_TEXELS; 3];
        let fog_volume = device.create_texture(&desc)?;
        self.gpu = Some(Gpu {
            inputs,
            lit_inputs,
            buffer,
            group,
            fog,
            fog_volume,
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(Gpu {
            buffer,
            fog,
            fog_volume,
            ..
        }) = self.gpu
        else {
            return Ok(());
        };
        let shared = self.shared.lock().unwrap();
        if let Some(to_light) = shared.to_light {
            ctx.scene.set_forward_light(ForwardLight {
                directional: vec![ForwardDirectional {
                    direction: to_light * -1.0,
                    color: [1.0; 3],
                }],
                ..ForwardLight::default()
            });
        }
        if let Some(value) = shared.fog {
            // Every depth past the far distance: the whole of the constant, no fade.
            let grid = ForwardFog {
                dims: [FOG_TEXELS; 3],
                tile_px: 16,
                far_m: 0.01,
            };
            ctx.device.write_buffer(fog, 0, &grid.to_bytes())?;
            let texel: Vec<u8> = value
                .iter()
                .flat_map(|v| half_bits(*v).to_le_bytes())
                .collect();
            let mut region = TextureRegion::full(FOG_TEXELS, FOG_TEXELS);
            region.extent[2] = FOG_TEXELS;
            ctx.device
                .write_texture(fog_volume, &region, &texel.repeat(64), None)?;
        }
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
        let (Some(gpu), Some(stage)) = (self.gpu, *self.stage.lock().unwrap()) else {
            return;
        };
        // No feature publishes forward lighting here: the lit group binds the fallbacks.
        let bindings = ctx.scene.forward_bindings();
        let mut shared = self.shared.lock().unwrap();
        let draws: Vec<Option<ParticleDraw>> = {
            let mut rt = self.runtime.lock().unwrap();
            shared
                .particles
                .iter()
                .map(|p| rt.particle_draw(p.material, stage, true))
                .collect()
        };
        shared.draws = draws.clone();
        if !self.on.load(Ordering::Relaxed) {
            return;
        }
        if shared.fog.is_some() {
            graph.import_buffer(FORWARD_FOG, gpu.fog, AccessScope::UNIFORM);
            graph.import_texture(FORWARD_FOG_VOLUME, gpu.fog_volume, TextureState::ShaderRead);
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
                // Particle pipelines match the translucency queue's pass: the scene depth is
                // the read-only depth attachment, and sampled too (VFX-26).
                let depth = pass.texture(GBUFFER_DEPTH).map(|t| {
                    pass.depth_test(t);
                    pass.read_texture(t, TextureRead::Sampled)
                });
                let fog = ForwardFogReads::declare(pass);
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
                    ctx.encoder.set_bind_group(1, gpu.group);
                    let mut bound = None;
                    for (i, draw) in draws.iter().enumerate() {
                        let Some(draw) = draw else {
                            continue;
                        };
                        if bound != Some(draw.inputs) {
                            let fog = fog.entries(ctx, &bindings);
                            let group2 = match draw.inputs {
                                ParticleInputs::Depth => {
                                    particle_inputs_group(gpu.inputs, depth, fog)
                                }
                                ParticleInputs::ForwardLit => particle_lit_inputs_group(
                                    gpu.lit_inputs,
                                    depth,
                                    ForwardLightReads::default().entries(ctx, &bindings),
                                    fog,
                                ),
                                ParticleInputs::ForwardVolume => {
                                    unreachable!("the test stage has no volume entries")
                                }
                            };
                            ctx.encoder.bind_transient(2, &group2);
                            bound = Some(draw.inputs);
                        }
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
        self.add_stage_of(test_quads())
    }

    fn add_stage_of(&mut self, stage: ParticleVertexStage) -> ParticleStageId {
        let id = self
            .s
            .runtime
            .lock()
            .unwrap()
            .add_particle_stage(stage)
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
    particles_against_the_twin(None);
}

/// ENV-19: every blend takes the fog in front of it, `(T·c + a·S, a)`, the twin's shade with
/// the fog applied; the wall behind, which no environment fogs here, is unchanged.
#[test]
fn particles_take_the_fog_in_front_of_them() {
    particles_against_the_twin(Some([0.25, 0.5, 0.125, 0.5]));
}

fn particles_against_the_twin(fog: Option<[f32; 4]>) {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    rig.shared.lock().unwrap().fog = fog;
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
                let src = fog.map_or(src, |f| fog_apply(src, f));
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
        .particle_draw(id, stage, true)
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
        .particle_draw(id, stage, true)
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
        .particle_draw(id, stage, true)
        .unwrap();
    assert!(!draw.fallback);
}

#[test]
fn lit_fallback_draws_while_compiling() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    let stage = rig.add_stage_of(lit_test_quads());
    rig.on.store(false, Ordering::Relaxed);
    let pre = rig.settle();
    rig.on.store(true, Ordering::Relaxed);
    let lit = options(ParticleLighting::Lit, ParticleBlend::Alpha);
    rig.material("p.lit_late", lit);
    rig.material("p.unlit_late", ParticleOptions::default());
    let lit_id = rig.instance(MaterialInstance::new("lit_late", "p.lit_late"));
    let unlit_id = rig.instance(MaterialInstance::new("unlit_late", "p.unlit_late"));
    let draw_of = |rig: &Rig, id| {
        rig.s
            .runtime
            .lock()
            .unwrap()
            .particle_draw(id, stage, true)
            .expect("a draw")
    };
    let draw = draw_of(&rig, lit_id);
    assert!(draw.fallback, "the lit fallback while compiling");
    assert_eq!(draw.inputs, ParticleInputs::ForwardLit);
    let unlit = draw_of(&rig, unlit_id);
    assert_eq!(unlit.inputs, ParticleInputs::Depth);
    rig.shared.lock().unwrap().particles = vec![Particle {
        options: lit,
        ..one_particle(lit_id)
    }];
    rig.render();
    let frame = rig.s.read();
    assert!(changed(&pre, &frame) > 50, "the lit fallback draws");
    assert_eq!(rig.s.r.device().take_validation_errors(), Vec::new());

    rig.s.wait();
    rig.render();
    let draw = draw_of(&rig, lit_id);
    assert!(!draw.fallback);
    assert_eq!(draw.inputs, ParticleInputs::ForwardLit);
    let unlit = draw_of(&rig, unlit_id);
    assert!(!unlit.fallback);
    assert_eq!(unlit.inputs, ParticleInputs::Depth);
    rig.render();
    let own = rig.s.read();
    assert!(changed(&pre, &own) > 50, "the lit pipeline draws");
    assert_eq!(rig.s.r.device().take_validation_errors(), Vec::new());

    // A stage without a lit entry binds the depth-only group 2 for both.
    let Some(mut plain) = rig_blocking() else {
        return;
    };
    let stage = plain.add_stage();
    plain.material("p.lit", lit);
    plain.material("p.unlit", ParticleOptions::default());
    for (name, material) in [("lit", "p.lit"), ("unlit", "p.unlit")] {
        let id = plain.instance(MaterialInstance::new(name, material));
        let draw = plain
            .s
            .runtime
            .lock()
            .unwrap()
            .particle_draw(id, stage, true)
            .unwrap();
        assert_eq!(draw.inputs, ParticleInputs::Depth, "{name}");
    }
}

/// `test_quads` reading a flipbook from the particle's `lighting` lanes: x the frame a, y the
/// frame b and z the blend, on a 4 × 2 grid; it lights nothing.
fn flip_test_quads() -> ParticleVertexStage {
    let mut stage = test_quads_callable();
    stage.name = "test_flip".into();
    stage.wgsl.push_str(
        r#"
fn test_frame_origin(frame: f32, size: vec2<f32>) -> vec2<f32> {
    let row = floor(frame / 4.0);
    return vec2<f32>(frame - row * 4.0, row) * size;
}

@vertex
fn vs_test_flip(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> ParticleVarying {
    var out = test_quad(vi, ii);
    let p = test_particles[ii];
    let size = vec2<f32>(0.25, 0.5);
    let local = out.uv;
    out.uv = test_frame_origin(p.lighting_soft.x, size) + local * size;
    out.uv1 = test_frame_origin(p.lighting_soft.y, size) + local * size;
    out.misc = vec4<f32>(p.lighting_soft.w, 0.0, 0.0, p.lighting_soft.z);
    out.frame_size = size;
    out.lighting = vec3<f32>(1.0);
    return out;
}
"#,
    );
    stage.entry = "vs_test_flip".into();
    stage
}

/// The flipbook test's 64 × 32 Rgba8Unorm atlas of 4 × 2 frames of 16 px: frame 0's red is
/// the local u ramp, frame 1's green the local v ramp, everything else 0 with alpha 1.
fn atlas_texels() -> Vec<[u8; 4]> {
    let mut texels = vec![[0, 0, 0, 255]; 64 * 32];
    for y in 0..16 {
        for x in 0..16 {
            let ramp = |i: usize| ((i as f32 + 0.5) / 16.0 * 255.0).round() as u8;
            texels[y * 64 + x][0] = ramp(x);
            texels[y * 64 + 16 + x][1] = ramp(y);
        }
    }
    texels
}

/// A bilinear, repeating read of `texels` (`width` × `height`, unorm) at `uv`.
fn bilinear(texels: &[[u8; 4]], width: usize, height: usize, uv: [f32; 2]) -> [f32; 4] {
    let x = uv[0] * width as f32 - 0.5;
    let y = uv[1] * height as f32 - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let at = |i: f32, j: f32| {
        let i = (i as i64).rem_euclid(width as i64) as usize;
        let j = (j as i64).rem_euclid(height as i64) as usize;
        texels[j * width + i].map(|c| f32::from(c) / 255.0)
    };
    let (a, b, c, d) = (
        at(x0, y0),
        at(x0 + 1.0, y0),
        at(x0, y0 + 1.0),
        at(x0 + 1.0, y0 + 1.0),
    );
    std::array::from_fn(|k| {
        let top = a[k] + (b[k] - a[k]) * fx;
        let bottom = c[k] + (d[k] - c[k]) * fx;
        top + (bottom - top) * fy
    })
}

fn upload(rig: &Rig, name: &str, width: u32, height: u32, texels: &[[u8; 4]]) {
    use euc_rhi::{Format, TextureDesc, TextureUsage};
    let device = rig.s.r.device().clone();
    let desc = TextureDesc::d2(
        name,
        width,
        height,
        Format::Rgba8Unorm,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    );
    let bytes: Vec<u8> = texels.iter().flatten().copied().collect();
    let texture = device
        .create_texture_with_levels(&desc, &[bytes.as_slice()])
        .unwrap();
    rig.s.runtime.lock().unwrap().add_texture(name, texture);
}

#[test]
fn standard_flipbook_blends_frames_and_follows_motion() {
    use euc_materials::{
        standard_particle_flipbook_material, TextureRef, STANDARD_PARTICLE_FLIPBOOK,
    };
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    rig.add_stage_of(flip_test_quads());
    let atlas = atlas_texels();
    // rg (0.75, 0.5): half a frame along +u per frame, before motion_strength.
    let motion = vec![[191, 128, 0, 255]; 64 * 32];
    upload(&rig, "test.atlas", 64, 32, &atlas);
    upload(&rig, "test.motion", 64, 32, &motion);
    let strength = 0.2;
    let (off, on) = {
        let mut rt = rig.s.runtime.lock().unwrap();
        rt.add_material(standard_particle_flipbook_material())
            .unwrap();
        let instance = |name: &str, motion_vectors: bool| {
            let mut i = MaterialInstance::new(name, STANDARD_PARTICLE_FLIPBOOK)
                .with(
                    "base_color_map",
                    ParameterValue::Texture(TextureRef::Named("test.atlas".into())),
                )
                .with(
                    "motion_map",
                    ParameterValue::Texture(TextureRef::Named("test.motion".into())),
                )
                .with("motion_strength", ParameterValue::Float(strength));
            i.static_switches
                .insert("motion_vectors".into(), motion_vectors);
            i
        };
        let off = rt
            .add_instance(rig.s.r.scene_mut(), instance("flip.off", false))
            .unwrap();
        let on = rt
            .add_instance(rig.s.r.scene_mut(), instance("flip.on", true))
            .unwrap();
        (off, on)
    };
    let blend = 0.25;
    let particle = |material| Particle {
        material,
        options: ParticleOptions::default(),
        centre: Vec3::new(0.2, 0.1, -0.8),
        size: 1.6,
        color: [1.0; 4],
        lighting: [0.0, 1.0, blend],
        soft_m: 0.0,
        emissive: [0.0; 3],
    };
    let sample = |uv: [f32; 2]| bilinear(&atlas, 64, 32, uv);
    let motion_at = |uv: [f32; 2]| {
        let m = bilinear(&motion, 64, 32, uv);
        [
            (m[0] * 2.0 - 1.0) * strength * 0.25,
            (m[1] * 2.0 - 1.0) * strength * 0.5,
        ]
    };
    // At least 1.5 texels inside its frame.
    let inside = |uv: [f32; 2]| {
        let (x, y) = (uv[0] * 64.0, uv[1] * 32.0);
        let (lx, ly) = (x - (x / 16.0).floor() * 16.0, y - (y / 16.0).floor() * 16.0);
        (1.5..=14.5).contains(&lx) && (1.5..=14.5).contains(&ly)
    };
    for (material, motion_vectors) in [(off, false), (on, true)] {
        rig.shared.lock().unwrap().particles = vec![particle(material)];
        let frame = rig.settle();
        assert!(
            rig.shared.lock().unwrap().draws[0].is_some_and(|d| !d.fallback),
            "own pipeline"
        );
        let p = particle(material);
        let (mut compared, mut apart) = (0, 0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let r = ray(&rig.view, WorldPos::ORIGIN, x, y);
                let Some((local, _)) = quad_uv(&rig.view, &p, r) else {
                    continue;
                };
                let uv0 = [local[0] * 0.25, local[1] * 0.5];
                let uv1 = [0.25 + local[0] * 0.25, local[1] * 0.5];
                let linear: [f32; 4] = {
                    let (a, b) = (sample(uv0), sample(uv1));
                    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * blend)
                };
                let (from, to) = if motion_vectors {
                    let (m0, m1) = (motion_at(uv0), motion_at(uv1));
                    (
                        [uv0[0] - m0[0] * blend, uv0[1] - m0[1] * blend],
                        [
                            uv1[0] + m1[0] * (1.0 - blend),
                            uv1[1] + m1[1] * (1.0 - blend),
                        ],
                    )
                } else {
                    (uv0, uv1)
                };
                if !(inside(uv0) && inside(uv1) && inside(from) && inside(to)) {
                    continue;
                }
                let want: [f32; 4] = {
                    let (a, b) = (sample(from), sample(to));
                    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * blend)
                };
                let got = frame.hdr[(y * SIZE + x) as usize];
                for c in 0..3 {
                    assert!(
                        (got[c] - want[c]).abs() <= 2e-3 + 1e-2 * want[c].abs(),
                        "motion {motion_vectors} ({x}, {y}) channel {c}: {} want {}",
                        got[c],
                        want[c]
                    );
                }
                compared += 1;
                if (0..3).any(|c| (got[c] - linear[c]).abs() > 0.01) {
                    apart += 1;
                }
            }
        }
        println!("motion {motion_vectors}: compared {compared}, apart from linear {apart}");
        assert!(compared >= 150, "{compared} compared pixels");
        if motion_vectors {
            assert!(apart * 10 >= compared * 9, "{apart} of {compared} differ");
        }
    }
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
    assert_eq!(rt.particle_draw(wall, stage, true), None);
    assert_eq!(rt.particle_draw(id, ParticleStageId(99), true), None);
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
    let Some(device) = Device::headless_for_test() else {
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

/// The #908 review's G4. A stage whose fallback fails is refused and its pinned pipelines are
/// given back: natively at the add, and on a page, where the add's blocking compile is still
/// `Pending`, at the poll that fails it. Nothing draws with a refused stage.
#[test]
fn a_failed_stage_gives_back_its_pipelines_natively_and_on_a_page() {
    // Its shader parses, but its layout hides binding 0 from the vertex stage that reads it,
    // so only the pipeline fails (on a page, at a later poll).
    let broken = || {
        let mut stage = test_quads();
        stage.name = "broken".into();
        stage.layout = euc_rhi::BindGroupLayoutDesc::new(
            "test.particles",
            vec![euc_rhi::BindGroupLayoutEntry::new(
                0,
                euc_rhi::ShaderStages::FRAGMENT,
                euc_rhi::BindingType::STORAGE_READ,
            )],
        );
        stage
    };
    // Natively the add refuses it and keeps none of its pipelines.
    let Some(rig) = rig(settings()) else {
        return;
    };
    {
        let mut rt = rig.s.runtime.lock().unwrap();
        let before = rt.pinned_pipelines().len();
        assert!(rt.add_particle_stage(broken()).is_err());
        assert_eq!(
            rt.pinned_pipelines().len(),
            before,
            "a refused add keeps nothing"
        );
        // A native add settles at once: no frame checks a stage (the #908 review's H2).
        rt.add_particle_stage(test_quads()).unwrap();
        assert_eq!(rt.counters().unsettled_stages, 0);
    }
    // On a page the add takes it while it compiles; the poll that fails it refuses it. A
    // fresh rig, so the native one's failed pipeline is not a cache hit.
    let Some(mut rig) = self::rig(settings()) else {
        return;
    };
    rig.material("p", ParticleOptions::default());
    let id = rig.instance(MaterialInstance::new("p.i", "p"));
    rig.s.r.device().simulate_page(true);
    let before = rig.s.runtime.lock().unwrap().pinned_pipelines().len();
    let added = rig.s.runtime.lock().unwrap().add_particle_stage(broken());
    let stage = match added {
        Ok(stage) => stage,
        Err(err) => panic!("a page's blocking compile is pending at the add: {err:?}"),
    };
    *rig.stage.lock().unwrap() = Some(stage);
    assert!(rig.s.runtime.lock().unwrap().pinned_pipelines().len() > before);
    assert_eq!(rig.s.runtime.lock().unwrap().counters().unsettled_stages, 1);
    rig.render();
    rig.render();
    let mut rt = rig.s.runtime.lock().unwrap();
    assert_eq!(
        rt.pinned_pipelines().len(),
        before,
        "the refused stage keeps nothing"
    );
    assert_eq!(
        rt.particle_draw(id, stage, true),
        None,
        "nothing draws with a refused stage"
    );
    assert_eq!(
        rt.counters().unsettled_stages,
        0,
        "a refused stage is not checked again"
    );
}

/// `base = VertexColor.rgb` and the `tilt` parameter as the normal, lit at each pixel (VFX-17).
fn tilted_material(name: &str) -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    g.parameters = vec![ParameterDecl::vec3("tilt", [0.0, 0.0, 1.0])];
    let colour = g.add(NodeOp::VertexColor);
    g.connect_output(colour, "rgb", "base_color");
    let tilt = g.add(NodeOp::Parameter {
        name: "tilt".into(),
    });
    g.connect_output(tilt, "out", "normal");
    let mut material = Material::new(name, g);
    material.particle.lighting = ParticleLighting::LitPerPixel;
    material
}

/// VFX-17: per pixel takes the material, the stage and the caller, and changing the caller's
/// mind compiles nothing.
#[test]
fn a_draw_is_per_pixel_when_the_material_the_stage_and_the_caller_say_so() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    let plain = rig.add_stage_of(lit_test_quads());
    let pixel = rig.add_stage_of(pixel_test_quads());
    {
        let mut rt = rig.s.runtime.lock().unwrap();
        rt.add_material(tilted_material("p.px")).unwrap();
    }
    rig.material(
        "p.lit",
        options(ParticleLighting::Lit, ParticleBlend::Alpha),
    );
    let px = rig.instance(MaterialInstance::new("px", "p.px"));
    let lit = rig.instance(MaterialInstance::new("lit", "p.lit"));
    // The fallback is lit per vertex.
    let draw = |rig: &Rig, id, stage, allow| {
        let mut rt = rig.s.runtime.lock().unwrap();
        rt.particle_draw(id, stage, allow).expect("a draw")
    };
    let early = draw(&rig, px, pixel, true);
    assert!(early.fallback && !early.per_pixel, "{early:?}");
    rig.settle();
    let counters = |rig: &Rig| {
        let c = rig.s.runtime.lock().unwrap().counters();
        (c.pso_compiles, c.pso_misses, c.pso_live)
    };
    let before = counters(&rig);
    for (id, stage, allow, want) in [
        (px, pixel, true, true),
        (px, pixel, false, false),
        (px, plain, true, false),
        (lit, pixel, true, false),
    ] {
        let d = draw(&rig, id, stage, allow);
        assert!(!d.fallback, "{d:?}");
        assert_eq!(d.per_pixel, want, "{d:?}");
        assert_eq!(d.inputs, ParticleInputs::ForwardLit, "{d:?}");
    }
    let (on, off) = (draw(&rig, px, pixel, true), draw(&rig, px, pixel, false));
    assert_ne!(on.pipeline, off.pipeline);
    assert_eq!(on.bind_group, off.bind_group);
    assert_eq!(counters(&rig), before, "it compiled a pipeline");
}

/// VFX-17: an error in a stage's pixel part names the part and its line.
#[test]
fn an_error_in_a_pixel_part_names_it() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    let mut stage = pixel_test_quads();
    let part = stage.pixel.as_mut().unwrap();
    part.wgsl = format!("\nfn oops() -> f32 {{ return nothing; }}\n{}", part.wgsl);
    // Only a per-pixel material's module has the part, so the stage itself is good.
    rig.add_stage_of(stage);
    rig.material(
        "p.lit",
        options(ParticleLighting::Lit, ParticleBlend::Alpha),
    );
    rig.instance(MaterialInstance::new("lit", "p.lit"));
    {
        let mut rt = rig.s.runtime.lock().unwrap();
        rt.add_material(tilted_material("p.px")).unwrap();
    }
    rig.instance(MaterialInstance::new("px", "p.px"));
    rig.settle();
    let rt = rig.s.runtime.lock().unwrap();
    assert_eq!(rt.status("lit"), Some(InstanceStatus::Ready));
    let Some(InstanceStatus::Failed(diagnostics)) = rt.status("px") else {
        panic!("{:?}", rt.status("px"));
    };
    let d = &diagnostics[0];
    assert_eq!(
        d.include.as_deref(),
        Some("particle_stage.test_quads_turned_pixel"),
        "{d:?}"
    );
    assert_eq!(d.line, Some(2), "{d:?}");
}

/// VFX-17's handedness: +X leans to increasing `u` and +Y to decreasing `v`, whichever way the
/// quad is turned and with `u` flipped.
#[test]
fn a_tilted_normal_follows_the_quads_u_and_v() {
    let Some(mut rig) = rig(settings()) else {
        return;
    };
    rig.add_stage_of(pixel_test_quads());
    {
        let mut rt = rig.s.runtime.lock().unwrap();
        rt.add_material(tilted_material("p.px")).unwrap();
    }
    let id = rig.instance(MaterialInstance::new("px", "p.px"));
    // On a pixel's centre ray, so the pixel sees the quad's middle.
    let (x, y) = (SIZE / 2, SIZE / 2);
    let (eye, ray_dir) = ray(&rig.view, WorldPos::ORIGIN, x, y);
    let color = [0.9, 0.5, 0.2, 1.0];
    let axis = |v: Vec3| rig.view.rotation.rotate(v);
    let (right, up, back) = (
        axis(Vec3::new(1.0, 0.0, 0.0)),
        axis(Vec3::new(0.0, 1.0, 0.0)),
        axis(Vec3::new(0.0, 0.0, 1.0)),
    );
    for roll in [0.0f32, 1.0] {
        for flip in [0.0f32, 1.0] {
            rig.shared.lock().unwrap().particles = vec![Particle {
                centre: eye + ray_dir * 1.5,
                color,
                lighting: [roll, flip, 0.0],
                ..one_particle(id)
            }];
            // Where the quad's u increases and its v decreases.
            let quarter = roll == 1.0;
            let u = if quarter { up } else { right } * (1.0 - 2.0 * flip);
            let v = if quarter { right * -1.0 } else { up };
            for (tilt, toward) in [([0.6, 0.0, 0.8], u), ([0.0, 0.6, 0.8], v)] {
                rig.s
                    .runtime
                    .lock()
                    .unwrap()
                    .set_parameter("px", "tilt", ParameterValue::Vec3(tilt))
                    .unwrap();
                let n = toward * 0.6 + back * 0.8;
                let mut seen = Vec::new();
                for side in [1.0, -1.0] {
                    let l = toward * (0.6 * side) + back * 0.8;
                    rig.shared.lock().unwrap().to_light = Some(l);
                    let got = rig.settle().hdr[(y * SIZE + x) as usize];
                    let draw = rig.shared.lock().unwrap().draws[0].unwrap();
                    assert!(draw.per_pixel, "{draw:?}");
                    for c in 0..3 {
                        let want = color[c] * n.dot(l).max(0.0) / std::f32::consts::PI;
                        assert!(
                            (got[c] - want).abs() <= 2e-3 + 1e-2 * want,
                            "roll {roll} flip {flip} tilt {tilt:?} side {side}: {got:?}, \
                             channel {c} want {want}"
                        );
                    }
                    seen.push(got[0]);
                }
                println!("roll {roll} flip {flip} tilt {tilt:?}: {seen:?}");
                assert!(seen[0] > 3.0 * seen[1], "{seen:?}");
            }
        }
    }
    assert_eq!(rig.s.r.device().take_validation_errors(), Vec::new());
}
