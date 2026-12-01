//! The G-buffer's model word (CHAR-02) on whatever adapter is present (lavapipe here): every
//! word through the real encoder and decoder, standard pixels writing word 0, and the
//! renderer's stand-in lighting shading an unregistered model as a standard dielectric. Each
//! test returns early when there is no adapter.

mod common;

use common::Capture;
use euc_math::{DVec3, WorldPos};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, InstanceDesc, MaterialParams, MeshData, PassKind,
    PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer, RendererDesc, ResourceUse,
    TextureRead, UseKind, View, ViewId, GBUFFER_EMISSIVE, GBUFFER_MODEL_WGSL, MODEL_WORD_MAX,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, ColorTarget, Device, Format, GraphicsPipelineDesc, LoadOp, PipelineDesc,
    PipelineHandle, ShaderStages, StoreOp, Texture, TextureDesc, TextureState, TextureUsage,
};

const FULLSCREEN: &str = r#"
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
"#;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A fullscreen pass at `MaterialResolve` that writes `fragment`'s output into
/// `gbuffer.emissive` through `write_mask`, as a G-buffer encoder of another model would.
struct Stamp {
    fragment: String,
    write_mask: u8,
    pipeline: Option<PipelineHandle>,
}

impl Stamp {
    fn new(fragment: impl Into<String>, write_mask: u8) -> Self {
        Self {
            fragment: fragment.into(),
            write_mask,
            pipeline: None,
        }
    }

    /// Writes `gb_model_word(id, param)` into alpha only, over every pixel.
    fn word(id: u32, param: u32) -> Self {
        Self::new(
            format!(
                "@fragment\nfn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{\n    return vec4<f32>(0.0, 0.0, 0.0, gb_model_word({id}u, {param}u));\n}}\n"
            ),
            0b1000,
        )
    }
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
        let source = format!("{GBUFFER_MODEL_WGSL}{FULLSCREEN}{}", self.fragment);
        let mut desc = GraphicsPipelineDesc::new("test.stamp", ctx.shaders.stage(&source, "vs"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs"));
        desc.color_targets = vec![ColorTarget {
            write_mask: self.write_mask,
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

/// Decodes `gbuffer.emissive` at `PostOpaque` with the shared WGSL decode into a texture of its
/// own: id, param, red and blue.
struct Decode {
    target: Texture,
    pipeline: Option<(PipelineHandle, BindGroupLayout)>,
}

const DECODE_WGSL: &str = r#"
@group(0) @binding(0) var emissive: texture_2d<f32>;

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let e = textureLoad(emissive, vec2<i32>(pos.xy), 0);
    return vec4<f32>(f32(gb_model_id(e)), f32(gb_model_param(e)), e.r, e.b);
}
"#;

impl RenderFeature for Decode {
    fn name(&self) -> &'static str {
        "test.decode"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::PostOpaque,
            GBUFFER_EMISSIVE,
            UseKind::Read,
        )]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.decode",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::FRAGMENT,
                    BindingType::TEXTURE_2D_UNFILTERED,
                )],
            ))?;
        let source = format!("{GBUFFER_MODEL_WGSL}{FULLSCREEN}{DECODE_WGSL}");
        let mut desc = GraphicsPipelineDesc::new("test.decode", ctx.shaders.stage(&source, "vs"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs"));
        desc.color_targets = vec![ColorTarget::new(Format::Rgba32Float)];
        desc.layouts = vec![layout];
        let pipeline = create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        self.pipeline = Some((pipeline, layout));
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some((pipeline, layout)) = self.pipeline else {
            return;
        };
        graph.import_texture("test.decoded", self.target, TextureState::Undefined);
        graph.add_pass(
            "test.decode",
            InsertionPoint::PostOpaque,
            PassKind::Raster,
            move |pass| {
                let src = pass
                    .texture(GBUFFER_EMISSIVE)
                    .map(|t| pass.read_texture(t, TextureRead::Sampled));
                if let Some(t) = pass.texture("test.decoded") {
                    pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(src) = src.and_then(|t| ctx.texture(t)) else {
                        return;
                    };
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.encoder.bind_transient(
                            0,
                            &BindGroupDesc::sequential(
                                "test.decode",
                                layout,
                                vec![BindingResource::Texture(src)],
                            ),
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        )
    }
}

#[test]
fn model_word_round_trips_through_the_gbuffer() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (w, h) = (64u32, 32u32);
    assert_eq!(w * h, MODEL_WORD_MAX + 1);
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    // Every word, one a pixel, with emissive colour beside it.
    r.add_feature(Box::new(Stamp::new(
        "@fragment\nfn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {\n    let i = u32(pos.y) * 64u + u32(pos.x);\n    return vec4<f32>(1.5, 0.25, 3.0, gb_model_word(i & 15u, i >> 4u));\n}\n",
        0b1111,
    )))
    .expect("stamp");
    let target = device
        .create_texture(&TextureDesc::d2(
            "test.decoded",
            w,
            h,
            Format::Rgba32Float,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .expect("target");
    r.add_feature(Box::new(Decode {
        target,
        pipeline: None,
    }))
    .expect("decode");
    let view = View::perspective(ViewId(0), at(0.0, 0.0, 3.0), 1.0, w, h);
    r.render(&FrameInput {
        views: &[view],
        time: 0.0,
    })
    .expect("frame");
    let decoded = device
        .read_texture(target, 0, 0)
        .expect("readback")
        .to_f32()
        .expect("floats");
    for (i, texel) in decoded.iter().enumerate() {
        let i = i as u32;
        assert_eq!(
            [texel[0], texel[1]],
            [(i & 15) as f32, (i >> 4) as f32],
            "word {i}"
        );
        assert_eq!([texel[2], texel[3]], [1.5, 3.0], "word {i}'s colour");
    }
}

fn scene(metallic: f32, stamp: Option<(u32, u32)>) -> Option<(Renderer, Capture, View)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    if let Some((id, param)) = stamp {
        r.add_feature(Box::new(Stamp::word(id, param)))
            .expect("stamp");
    }
    let capture = Capture::new();
    r.add_feature(Box::new(capture.clone())).expect("capture");
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(MaterialParams {
        base_color: [0.8, 0.5, 0.3, 1.0],
        roughness: 0.35,
        metallic,
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
    desc.material = material;
    scene.spawn(desc).unwrap();
    let view =
        View::perspective(ViewId(0), at(1.4, 1.1, 1.8), 1.0, 64, 64).looking_at(WorldPos::ORIGIN);
    r.render(&FrameInput {
        views: std::slice::from_ref(&view),
        time: 0.0,
    })
    .expect("frame");
    Some((r, capture, view))
}

#[test]
fn standard_pixels_write_word_zero() {
    let Some((r, capture, view)) = scene(0.5, None) else {
        return;
    };
    let frame = capture.read(r.device(), view.id);
    let emissive = &frame.textures[GBUFFER_EMISSIVE];
    let drawn = frame.depth().iter().filter(|d| **d > 0.0).count();
    assert!(drawn > 500, "only {drawn} pixels drawn");
    for (i, texel) in emissive.as_chunks::<8>().0.iter().enumerate() {
        let alpha = u16::from_le_bytes([texel[6], texel[7]]);
        assert_eq!(alpha, 0x0000, "pixel {i}'s model word is {alpha:#06x}");
    }
}

#[test]
fn unknown_model_shades_as_dielectric_standard() {
    // An unregistered id reads metallic 0 through gb_metallic and the standard BRDF.
    let Some((r, unknown, view)) = scene(1.0, Some((5, 3))) else {
        return;
    };
    let unknown = unknown.read(r.device(), view.id).hdr();
    let (r, dielectric, view) = scene(0.0, None).unwrap();
    let dielectric = dielectric.read(r.device(), view.id).hdr();
    let (r, metal, view) = scene(1.0, None).unwrap();
    let metal = metal.read(r.device(), view.id).hdr();
    assert_eq!(unknown.len(), dielectric.len());
    let differs = metal
        .iter()
        .zip(&dielectric)
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        differs > 500,
        "metal and dielectric differ at only {differs} pixels"
    );
    for (i, (a, b)) in unknown.iter().zip(&dielectric).enumerate() {
        assert_eq!(a[..3], b[..3], "pixel {i}");
    }
}
