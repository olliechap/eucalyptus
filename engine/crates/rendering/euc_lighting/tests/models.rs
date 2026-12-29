//! Shading models other than the standard one in the lighting resolve (CHAR-02), on whatever
//! adapter is present (lavapipe here): an unregistered model word shades as the standard
//! dielectric, and a registered model's direct-light function replaces the standard BRDF for
//! punctual lights. Each test returns early without an adapter.

use euc_lighting::{AoMethod, GiMethod, LightDesc, LightingFeature, LightingSettings, LIT_HDR};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, InstanceDesc, MaterialParams, MeshData, PassKind,
    PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer, RendererDesc, ResourceUse,
    ShadingModelDesc, UseKind, View, ViewId, GBUFFER_EMISSIVE, GBUFFER_MODEL_WGSL,
};
use euc_rhi::{
    ColorTarget, Device, Format, GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle,
    StoreOp,
};

const SIZE: u32 = 48;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A fullscreen pass at `MaterialResolve` that writes `gb_model_word(id, 0)` into the alpha of
/// `gbuffer.emissive` over every pixel, as another model's G-buffer encoder would.
struct Stamp {
    id: u32,
    pipeline: Option<PipelineHandle>,
}

impl RenderFeature for Stamp {
    fn name(&self) -> &'static str {
        "test.stamp"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::MaterialResolve,
            GBUFFER_EMISSIVE,
            UseKind::Modify,
        )]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let source = format!(
            "{GBUFFER_MODEL_WGSL}
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}}

@fragment
fn fs() -> @location(0) vec4<f32> {{
    return vec4<f32>(0.0, 0.0, 0.0, gb_model_word({}u, 0u));
}}
",
            self.id
        );
        let mut desc = GraphicsPipelineDesc::new("test.stamp", ctx.shaders.stage(&source, "vs"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs"));
        desc.color_targets = vec![ColorTarget {
            write_mask: 0b1000,
            ..ColorTarget::new(Format::Rgba16Float)
        }];
        self.pipeline = Some(create_pipeline(
            ctx.device,
            ctx.shaders,
            PipelineDesc::Graphics(desc),
        )?);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(pipeline) = self.pipeline else {
            return;
        };
        graph.add_pass(
            "test.stamp",
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                if let Some(t) = pass.texture(GBUFFER_EMISSIVE) {
                    pass.color_target(0, t, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        )
    }
}

/// A model that keeps its own scalar in the metallic slot and reflects `slot` × the standard
/// dielectric: a pixel with slot 0 gets no direct light at all.
fn scaled_model(id: u8) -> ShadingModelDesc {
    ShadingModelDesc {
        id,
        name: format!("test{id}"),
        uses_metallic_slot: true,
        param_bits: 0,
        lit_from_behind: false,
        weather: euc_renderer::ModelWeather::DRY,
        extra_gbuffer_bytes: 0,
        wgsl: format!(
            "fn test{id}_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, \
             roughness: f32, slot: f32, param: u32) -> vec3<f32> {{\n    \
             return slot * brdf_cos(n, v, l, base, roughness, 0.0);\n}}\n"
        ),
        direct_entry: format!("test{id}_direct"),
        resources: Vec::new(),
    }
}

/// The lit HDR of a floor and a cube under a sun and a point light, with direct light only.
/// `metallic` is both surfaces' metallic (the slot); `stamp` overwrites every model word;
/// `models` are published to the scene.
fn lit(metallic: f32, stamp: Option<u32>, models: Vec<ShadingModelDesc>) -> Option<Vec<[f32; 4]>> {
    lit_then(metallic, stamp, models, None).map(|(hdr, _)| hdr)
}

/// [`lit`], publishing `later` after the first frame; also gives the handle's
/// `shading_model_error` at the end.
fn lit_then(
    metallic: f32,
    stamp: Option<u32>,
    models: Vec<ShadingModelDesc>,
    later: Option<Vec<ShadingModelDesc>>,
) -> Option<(Vec<[f32; 4]>, Option<String>)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = LightingFeature::new();
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).expect("lighting feature");
    if let Some(id) = stamp {
        r.add_feature(Box::new(Stamp { id, pipeline: None }))
            .expect("stamp");
    }
    lighting.request_capture(&[LIT_HDR]);
    lighting.set_settings(LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        ..LightingSettings::default()
    });
    lighting.set_light(1, LightDesc::directional(Vec3::new(-0.4, -1.0, -0.3), 3.0));
    lighting.set_light(2, LightDesc::point(at(0.0, 1.0, 0.8), 400.0, 5.0));
    r.scene_mut().set_shading_models(models);
    let mesh = r
        .scene_mut()
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .expect("mesh");
    let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
    for (center, size, color) in [
        (Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 1.0, 20.0), 0.6),
        (Vec3::new(0.3, 0.4, -0.3), Vec3::new(0.8, 0.8, 0.8), 0.9),
    ] {
        let scene = r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [color, color * 0.8, color * 0.6, 1.0],
            roughness: 0.4,
            metallic,
            ..MaterialParams::default()
        });
        let mut desc =
            InstanceDesc::new(cube, at(center.x as f64, center.y as f64, center.z as f64));
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).expect("instance");
    }
    let view = View::perspective(ViewId(0), at(-1.0, 1.6, 2.2), 1.0, SIZE, SIZE)
        .looking_at(WorldPos::ORIGIN);
    let mut later = later;
    for _ in 0..3 {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .expect("frame");
        if let Some(models) = later.take() {
            r.scene_mut().set_shading_models(models);
        }
    }
    let hdr = lighting
        .read_capture(r.device(), view.id, LIT_HDR)
        .expect("capture")
        .to_f32()
        .expect("float texels");
    Some((hdr, lighting.shading_model_error()))
}

fn bits(hdr: &[[f32; 4]]) -> Vec<[u32; 3]> {
    hdr.iter()
        .map(|c| [c[0].to_bits(), c[1].to_bits(), c[2].to_bits()])
        .collect()
}

fn luminance(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

#[test]
fn unknown_model_shades_as_dielectric_standard() {
    let Some(dielectric) = lit(0.0, None, Vec::new()) else {
        return;
    };
    let metal = lit(1.0, None, Vec::new()).unwrap();
    assert_ne!(
        bits(&dielectric),
        bits(&metal),
        "metallic 1 must look different"
    );
    // Id 5 is not registered: its metallic slot reads 0 and it shades as the standard model.
    let unknown = lit(1.0, Some(5), Vec::new()).unwrap();
    assert_eq!(bits(&unknown), bits(&dielectric));
    // Registering another model changes nothing for id 5.
    let unknown = lit(1.0, Some(5), vec![scaled_model(3)]).unwrap();
    assert_eq!(bits(&unknown), bits(&dielectric));
}

#[test]
fn registered_model_replaces_the_direct_brdf() {
    let Some(standard) = lit(0.0, None, vec![scaled_model(3)]) else {
        return;
    };
    // Slot 1: the model reflects exactly the standard dielectric.
    let full = lit(1.0, Some(3), vec![scaled_model(3)]).unwrap();
    // Slot 0: no direct light, so only the (equal) indirect light remains.
    let none = lit(0.0, Some(3), vec![scaled_model(3)]).unwrap();
    let mut darker = 0;
    for i in 0..standard.len() {
        let (s, f, n) = (
            luminance(standard[i]),
            luminance(full[i]),
            luminance(none[i]),
        );
        assert!(
            (f - s).abs() <= 1e-3 * s.max(1e-2),
            "pixel {i}: slot 1 {f} against standard {s}"
        );
        assert!(n <= s + 1e-4, "pixel {i}: slot 0 {n} above standard {s}");
        darker += usize::from(n < 0.8 * s);
    }
    assert!(
        darker > standard.len() / 3,
        "{darker} pixels lost direct light"
    );
}

/// A model whose WGSL does not compile.
fn broken_model(id: u8) -> ShadingModelDesc {
    ShadingModelDesc {
        wgsl: format!("fn test{id}_direct(n: vec3<f32>) -> vec3<f32> {{ return nope; }}\n"),
        ..scaled_model(id)
    }
}

#[test]
fn a_model_that_does_not_build_keeps_the_last_good_resolve() {
    let Some((standard, error)) = lit_then(0.0, Some(3), Vec::new(), None) else {
        return;
    };
    assert_eq!(error, None);
    // Broken from the start: lighting runs on the standard resolve, where id 3 shades as the
    // standard dielectric, and says why.
    let (hdr, error) = lit_then(0.0, Some(3), vec![broken_model(3)], None).unwrap();
    assert_eq!(bits(&hdr), bits(&standard));
    assert!(
        error.is_some_and(|e| e.contains("lighting.resolve")),
        "no error reported"
    );
    // Broken after a good table: the good resolve stays, so slot 0 still gets no direct light.
    let (good, _) = lit_then(0.0, Some(3), vec![scaled_model(3)], None).unwrap();
    let (kept, error) = lit_then(
        0.0,
        Some(3),
        vec![scaled_model(3)],
        Some(vec![broken_model(3)]),
    )
    .unwrap();
    assert!(error.is_some());
    assert_eq!(bits(&kept), bits(&good));
    // A good table again clears the error.
    let (_, error) = lit_then(
        0.0,
        Some(3),
        vec![broken_model(3)],
        Some(vec![scaled_model(3)]),
    )
    .unwrap();
    assert_eq!(error, None);
}
