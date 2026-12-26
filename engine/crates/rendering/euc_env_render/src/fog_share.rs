//! How much of the fog each pixel's material takes (ENV-45), for the passes that lay fog and
//! air over the lit scene.
//!
//! A material may take less than all of the fog ([`euc_renderer::GpuScene::set_material_fog`]).
//! While some material does, one pass writes each pixel's share into [`FOG_SHARE`] from the
//! G-buffer's instance ids, and the fog passes read it. In every other frame there is no such
//! pass, and they read one texel of 1.
//!
//! A pixel with no instance id takes all of the fog: the sky, terrain, foliage, impostors and
//! far-off proxies. So does a water surface: it writes depth but no id, so the id under it is that
//! of what it covers, and the pass finds it by the depth the water changed.

use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, SCENE_WGSL, VIEW_WGSL};
use euc_renderer::{
    BuildContext, GraphTextureDesc, InsertionPoint, PassKind, PrepareContext, RenderError,
    RenderGraph, TextureRead, GBUFFER_DEPTH, GBUFFER_IDS,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    ColorTarget, Device, Format, GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle,
    ShaderStages, StoreOp, Texture, TextureDesc, TextureRegion, TextureUsage,
};

use crate::water_gpu::WATER_DEPTH;

/// The share of the fog each pixel takes, at render size.
pub(crate) const FOG_SHARE: &str = "env.fog_share";

/// Reads the share. Its includer binds `fog_share_tex`: the graph's texture, or one texel of 1.
pub(crate) const FOG_SHARE_WGSL: &str = r#"
fn fog_share(px: vec2<i32>) -> f32 {
    let last = vec2<i32>(textureDimensions(fog_share_tex)) - vec2<i32>(1);
    return textureLoad(fog_share_tex, min(px, last), 0).r;
}
"#;

const SHARE_WGSL: &str = r#"
@group(2) @binding(0) var ids_tex: texture_2d<u32>;
@group(2) @binding(1) var depth_tex: texture_2d<f32>;
// The depth before the water drew, 0 where it was not copied; `depth_tex` again with no water.
@group(2) @binding(2) var under_water_tex: texture_2d<f32>;

@fragment
fn fs_fog_share(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(pos.xy);
    let under = textureLoad(under_water_tex, px, 0).x;
    if (under > 0.0 && under != textureLoad(depth_tex, px, 0).x) {
        return vec4<f32>(1.0, 0.0, 0.0, 1.0);
    }
    let id = textureLoad(ids_tex, px, 0).x & 0xfffffffu;
    var share = 1.0;
    if (id != 0u) {
        share = 1.0 - materials[instance_material(id - 1u)].emissive.w;
    }
    return vec4<f32>(share, 0.0, 0.0, 1.0);
}
"#;

/// One texel of 1.
pub(crate) fn all_fog(device: &Device) -> Result<Texture, RenderError> {
    let texture = device.create_texture(&TextureDesc::d2(
        "env.fog_share_all",
        1,
        1,
        Format::R8Unorm,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    ))?;
    device.write_texture(texture, &TextureRegion::full(1, 1), &[255], None)?;
    Ok(texture)
}

/// The share pass, made when the first material asks for it.
pub(crate) struct FogShareGpu {
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
}

impl FogShareGpu {
    pub fn new(ctx: &PrepareContext<'_>) -> Result<Self, RenderError> {
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                FOG_SHARE,
                [
                    BindingType::TEXTURE_2D_UINT,
                    BindingType::TEXTURE_2D_UNFILTERED,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ]
                .into_iter()
                .zip(0..)
                .map(|(ty, slot)| BindGroupLayoutEntry::new(slot, ShaderStages::FRAGMENT, ty))
                .collect(),
            ))?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{FULLSCREEN_WGSL}{SHARE_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new(FOG_SHARE, ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_fog_share"));
        desc.color_targets = vec![ColorTarget::new(Format::R8Unorm)];
        desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        let pipeline = create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        Ok(Self { pipeline, layout })
    }

    /// Adds the pass, before the ones that lay the fog.
    pub fn build(&self, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(size) = graph
            .texture(GBUFFER_IDS)
            .and_then(|ids| graph.texture_desc(ids))
        else {
            return;
        };
        graph.create_texture(
            FOG_SHARE,
            GraphTextureDesc {
                format: Format::R8Unorm,
                mips: 1,
                layers: 1,
                ..size
            },
        );
        let (pipeline, layout) = (self.pipeline, self.layout);
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        graph.add_pass(
            FOG_SHARE,
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let [ids, depth, under] = [GBUFFER_IDS, GBUFFER_DEPTH, WATER_DEPTH].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                if let Some(share) = pass.texture(FOG_SHARE) {
                    pass.color_target(0, share, LoadOp::Clear([1.0; 4]), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(ids), Some(depth), Some(view)) = (
                        ids.and_then(|t| ctx.texture(t)),
                        depth.and_then(|t| ctx.texture(t)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let under = under.and_then(|t| ctx.texture(t)).unwrap_or(depth);
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "env.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(
                        2,
                        FOG_SHARE,
                        layout,
                        [ids, depth, under].map(BindingResource::Texture),
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                    ctx.end_render_pass();
                })
            },
        );
    }
}
