//! Small helpers the lighting passes share: layouts, fullscreen pipelines and draws.

use euc_renderer::deferred::create_pipeline;
use euc_renderer::graph::{GraphTexture, PassBuilder, PassContext, TextureRead};
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::RenderError;
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, ColorAttachment, ColorTarget, Device, Format, GraphicsPipelineDesc,
    PassTimestamps, PipelineDesc, PipelineHandle, RenderPassDesc, ShaderLibrary, ShaderStages,
};

use crate::shaders::{BRDF_WGSL, COMMON_WGSL};

/// A bind group layout with bindings numbered in order.
pub(crate) fn layout(
    device: &Device,
    label: &str,
    entries: &[(ShaderStages, BindingType)],
) -> Result<BindGroupLayout, RenderError> {
    let entries = entries
        .iter()
        .enumerate()
        .map(|(i, (stages, ty))| BindGroupLayoutEntry::new(i as u32, *stages, *ty))
        .collect();
    Ok(device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))?)
}

/// A fullscreen-triangle pipeline: the view prelude, [`COMMON_WGSL`], [`BRDF_WGSL`] and then
/// `parts`.
pub(crate) fn fullscreen_pipeline(
    device: &Device,
    shaders: &ShaderLibrary,
    label: &str,
    parts: &[&str],
    entry: &str,
    layouts: Vec<BindGroupLayout>,
    target: Format,
) -> Result<PipelineHandle, RenderError> {
    fullscreen_pipeline_targets(device, shaders, label, parts, entry, layouts, &[target])
}

/// [`fullscreen_pipeline`] writing one colour target per format of `targets`, in order.
pub(crate) fn fullscreen_pipeline_targets(
    device: &Device,
    shaders: &ShaderLibrary,
    label: &str,
    parts: &[&str],
    entry: &str,
    layouts: Vec<BindGroupLayout>,
    targets: &[Format],
) -> Result<PipelineHandle, RenderError> {
    let source = format!(
        "{VIEW_WGSL}{FULLSCREEN_WGSL}{COMMON_WGSL}{BRDF_WGSL}{}",
        parts.concat()
    );
    let mut desc = GraphicsPipelineDesc::new(label, shaders.stage(&source, "vs_fullscreen"));
    desc.fragment = Some(shaders.stage(&source, entry));
    desc.color_targets = targets.iter().map(|f| ColorTarget::new(*f)).collect();
    desc.layouts = layouts;
    create_pipeline(device, shaders, PipelineDesc::Graphics(desc))
}

/// Declares sampled reads of the named textures; `None` for names the graph does not have.
pub(crate) fn sampled(pass: &mut PassBuilder<'_>, names: &[&str]) -> Vec<Option<GraphTexture>> {
    names
        .iter()
        .map(|name| {
            pass.texture(name)
                .map(|t| pass.read_texture(t, TextureRead::Sampled))
        })
        .collect()
}

/// The physical textures of `inputs`, or `None` if one did not resolve.
pub(crate) fn resolve(
    ctx: &PassContext<'_>,
    inputs: &[Option<GraphTexture>],
) -> Option<Vec<BindingResource>> {
    inputs
        .iter()
        .map(|t| t.and_then(|t| ctx.texture(t)).map(BindingResource::Texture))
        .collect()
}

/// Draws a fullscreen triangle into `target` (cleared first) with group 0 the view and then
/// `groups`.
pub(crate) fn draw_fullscreen(
    ctx: &mut PassContext<'_>,
    target: GraphTexture,
    pipeline: PipelineHandle,
    view_layout: BindGroupLayout,
    groups: &[(u32, BindGroupLayout, Vec<BindingResource>)],
    timestamps: Option<PassTimestamps>,
) {
    draw_fullscreen_targets(ctx, &[target], pipeline, view_layout, groups, timestamps);
}

/// [`draw_fullscreen`] into several colour targets, each cleared first.
pub(crate) fn draw_fullscreen_targets(
    ctx: &mut PassContext<'_>,
    targets: &[GraphTexture],
    pipeline: PipelineHandle,
    view_layout: BindGroupLayout,
    groups: &[(u32, BindGroupLayout, Vec<BindingResource>)],
    timestamps: Option<PassTimestamps>,
) {
    let Some(view) = ctx.view_uniforms() else {
        return;
    };
    let Some(color) = targets
        .iter()
        .map(|t| ctx.texture(*t).map(|t| ColorAttachment::clear(t, [0.0; 4])))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    ctx.encoder.begin_render_pass(&RenderPassDesc {
        label: ctx.pass_name().to_string(),
        color,
        depth: None,
        timestamps,
    });
    ctx.encoder.set_pipeline(pipeline);
    ctx.encoder.bind_transient(
        0,
        &BindGroupDesc::sequential(
            "lighting.view",
            view_layout,
            vec![BindingResource::buffer(view)],
        ),
    );
    for (index, layout, resources) in groups {
        ctx.encoder.bind_transient(
            *index,
            &BindGroupDesc::sequential("lighting.pass", *layout, resources.clone()),
        );
    }
    ctx.encoder.draw(3, 1, 0, 0);
    ctx.encoder.end_render_pass();
}

/// Little-endian bytes of `values`.
pub(crate) fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
