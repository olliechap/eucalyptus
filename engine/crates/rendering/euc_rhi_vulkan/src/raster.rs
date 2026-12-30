//! Render pipelines on Vulkan (RHI-12b): what `wgpu` checks of a pipeline's description against
//! its shaders and the adapter, so nothing invalid reaches the driver, and the fixed-function
//! state it is made with. Viewport and scissor are dynamic; clip space is `wgpu`'s, y up, which a
//! viewport of negative height gives (`render_pass.rs`), so a front face winds as it does there.

use ash::vk;
use euc_rhi::{
    BlendMode, CullMode, DepthState, Format, FrontFace, GraphicsPipelineDesc, PolygonMode,
    PrimitiveTopology, VertexFormat, VertexStepMode,
};
use naga::ScalarKind;

use crate::binding::compare_op;
use crate::caps::{Supported, MAX_COLOR_ATTACHMENTS};
use crate::resources::{sample_flags, vk_format};
use crate::shader::{Interface, Varying};

/// Vertex buffers a pipeline may have, where the adapter allows them: as many as `wgpu` does.
pub(crate) const MAX_VERTEX_BUFFERS: usize = 16;

/// What the pass and the vertex buffers of a draw must match.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Raster {
    pub colors: Vec<Format>,
    pub depth: Option<Format>,
    /// It writes depth, so cannot draw into a read-only target.
    pub writes_depth: bool,
    pub samples: u8,
    pub vertex_buffers: Vec<VertexSlot>,
}

/// One vertex buffer as a pipeline reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct VertexSlot {
    pub stride: u64,
    pub per_instance: bool,
    /// The bytes of one element that its attributes reach; 0 when it has none.
    pub reach: u64,
}

fn vertex_format(format: VertexFormat) -> (vk::Format, ScalarKind, u64) {
    use vk::Format as V;
    use ScalarKind::{Float, Uint};
    match format {
        VertexFormat::Float32 => (V::R32_SFLOAT, Float, 4),
        VertexFormat::Float32x2 => (V::R32G32_SFLOAT, Float, 8),
        VertexFormat::Float32x3 => (V::R32G32B32_SFLOAT, Float, 12),
        VertexFormat::Float32x4 => (V::R32G32B32A32_SFLOAT, Float, 16),
        VertexFormat::Uint32 => (V::R32_UINT, Uint, 4),
        VertexFormat::Uint32x2 => (V::R32G32_UINT, Uint, 8),
        VertexFormat::Uint32x3 => (V::R32G32B32_UINT, Uint, 12),
        VertexFormat::Uint32x4 => (V::R32G32B32A32_UINT, Uint, 16),
        VertexFormat::Unorm8x4 => (V::R8G8B8A8_UNORM, Float, 4),
        VertexFormat::Uint8x4 => (V::R8G8B8A8_UINT, Uint, 4),
        VertexFormat::Uint16x4 => (V::R16G16B16A16_UINT, Uint, 8),
        VertexFormat::Float16x2 => (V::R16G16_SFLOAT, Float, 4),
        VertexFormat::Float16x4 => (V::R16G16B16A16_SFLOAT, Float, 8),
    }
}

/// Whether a target of `format` holds unsigned integers.
pub(crate) fn is_uint(format: Format) -> bool {
    matches!(
        format,
        Format::R16Uint | Format::R32Uint | Format::Rg32Uint | Format::Rgba32Uint
    )
}

/// Checks `desc`, with its shaders' interfaces, against what the adapter does.
pub(crate) fn check(
    desc: &GraphicsPipelineDesc,
    limits: &vk::PhysicalDeviceLimits,
    supported: &Supported,
    vertex: &Interface,
    fragment: Option<&Interface>,
) -> Result<Raster, String> {
    if desc.raster.polygon == PolygonMode::Line && !supported.fill_mode_non_solid {
        return Err("line polygon mode is not supported on this adapter".into());
    }
    let vertex_buffers = check_vertex(desc, limits, vertex)?;
    check_varyings(desc, limits, vertex, fragment)?;
    let samples = desc.samples.max(1);
    let depth = desc.depth.as_ref();
    if let Some(depth) = depth {
        check_depth(desc, depth, supported)?;
    }
    // Without a fragment shader nothing has a colour to write, as on `wgpu`.
    let colors = match fragment {
        Some(fragment) => check_colors(desc, limits, supported, fragment)?,
        None => Vec::new(),
    };
    if colors.is_empty() && depth.is_none() {
        return Err("it has no target".into());
    }
    let mut allowed = vk::SampleCountFlags::from_raw(u32::MAX);
    if !colors.is_empty() {
        allowed &= limits.framebuffer_color_sample_counts;
    }
    if depth.is_some() {
        allowed &= limits.framebuffer_depth_sample_counts;
    }
    let flag = sample_flags(samples);
    if flag.is_empty() || !allowed.contains(flag) {
        return Err(format!(
            "{samples} samples are not supported on this adapter"
        ));
    }
    Ok(Raster {
        colors,
        depth: depth.map(|d| d.format),
        writes_depth: depth.is_some_and(|d| d.write),
        samples,
        vertex_buffers,
    })
}

fn check_vertex(
    desc: &GraphicsPipelineDesc,
    limits: &vk::PhysicalDeviceLimits,
    vertex: &Interface,
) -> Result<Vec<VertexSlot>, String> {
    let most = (limits.max_vertex_input_bindings as usize).min(MAX_VERTEX_BUFFERS);
    if desc.vertex_buffers.len() > most {
        return Err(format!(
            "{} vertex buffers; this adapter allows {most}",
            desc.vertex_buffers.len()
        ));
    }
    let mut slots = Vec::with_capacity(desc.vertex_buffers.len());
    let mut given: Vec<(u32, ScalarKind)> = Vec::new();
    for (at, buffer) in desc.vertex_buffers.iter().enumerate() {
        let stride = buffer.stride;
        if stride > u64::from(limits.max_vertex_input_binding_stride) || !stride.is_multiple_of(4) {
            return Err(format!(
                "vertex buffer {at} has a stride of {stride}; at most {}, a multiple of 4",
                limits.max_vertex_input_binding_stride
            ));
        }
        let mut reach = 0;
        for attribute in &buffer.attributes {
            let (_, kind, size) = vertex_format(attribute.format);
            let (location, offset) = (attribute.location, attribute.offset);
            let end = offset.checked_add(size);
            let room = if stride == 0 { u64::MAX } else { stride };
            if offset > u64::from(limits.max_vertex_input_attribute_offset)
                || !offset.is_multiple_of(4)
                || end.is_none_or(|end| end > room)
            {
                return Err(format!(
                    "attribute {location} at {offset} does not fit a stride of {stride}, \
                     at a multiple of 4"
                ));
            }
            if location >= limits.max_vertex_input_attributes {
                return Err(format!(
                    "attribute {location}; this adapter allows {}",
                    limits.max_vertex_input_attributes
                ));
            }
            if given.iter().any(|(l, _)| *l == location) {
                return Err(format!("attribute {location} is given twice"));
            }
            given.push((location, kind));
            reach = reach.max(offset + size);
        }
        slots.push(VertexSlot {
            stride,
            per_instance: buffer.step == VertexStepMode::Instance,
            reach,
        });
    }
    for input in &vertex.inputs {
        let Some((_, kind)) = given.iter().find(|(l, _)| *l == input.location) else {
            return Err(format!(
                "the vertex shader reads location {}, which no buffer has",
                input.location
            ));
        };
        if *kind != input.kind {
            return Err(format!(
                "the vertex shader reads location {} as {:?}; its buffer has {kind:?}",
                input.location, input.kind
            ));
        }
    }
    Ok(slots)
}

/// What the vertex shader hands the fragment shader.
fn check_varyings(
    desc: &GraphicsPipelineDesc,
    limits: &vk::PhysicalDeviceLimits,
    vertex: &Interface,
    fragment: Option<&Interface>,
) -> Result<(), String> {
    // Four components a location, one location for the position and, with points, one for a size.
    let points = desc.raster.topology == PrimitiveTopology::PointList;
    let most = (limits.max_vertex_output_components / 4)
        .min(limits.max_fragment_input_components / 4)
        .saturating_sub(1 + u32::from(points));
    let inputs = fragment.map_or(&[][..], |f| &f.inputs[..]);
    // The fragment shader's other built-in values count among its inputs
    // (VUID-RuntimeSpirv-Location-06272), one location for all of them.
    let read = most.saturating_sub(u32::from(fragment.is_some_and(|f| f.reads_built_in)));
    let too_far = |of: &[Varying], most| of.iter().find(|v| v.location >= most).copied();
    let over = too_far(&vertex.outputs, most).map(|v| (v, most));
    if let Some((over, most)) = over.or_else(|| too_far(inputs, read).map(|v| (v, read))) {
        return Err(format!(
            "location {} between the shaders; this adapter allows {most}",
            over.location
        ));
    }
    for input in inputs {
        let location = input.location;
        let Some(output) = vertex.outputs.iter().find(|o| o.location == location) else {
            return Err(format!(
                "the fragment shader reads location {location}, which the vertex shader does not \
                 write"
            ));
        };
        if output != input {
            return Err(format!(
                "the fragment shader reads location {location} as {input:?}; the vertex shader \
                 writes {output:?}"
            ));
        }
    }
    if fragment.is_some_and(|f| f.writes_depth) && desc.depth.is_none() {
        return Err("the fragment shader writes depth, and there is no depth target".into());
    }
    Ok(())
}

fn check_depth(
    desc: &GraphicsPipelineDesc,
    depth: &DepthState,
    supported: &Supported,
) -> Result<(), String> {
    let target = vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT;
    if !depth.format.is_depth() || !supported.features(depth.format).contains(target) {
        return Err(format!("{:?} is no depth target", depth.format));
    }
    let triangles = matches!(
        desc.raster.topology,
        PrimitiveTopology::TriangleList | PrimitiveTopology::TriangleStrip
    );
    if biased(depth) && !triangles {
        return Err(format!(
            "a depth bias needs triangles, not {:?}",
            desc.raster.topology
        ));
    }
    Ok(())
}

fn check_colors(
    desc: &GraphicsPipelineDesc,
    limits: &vk::PhysicalDeviceLimits,
    supported: &Supported,
    fragment: &Interface,
) -> Result<Vec<Format>, String> {
    let targets = &desc.color_targets;
    let most = limits.max_color_attachments.min(MAX_COLOR_ATTACHMENTS) as usize;
    if targets.len() > most {
        return Err(format!(
            "{} colour targets; this adapter allows {most}",
            targets.len()
        ));
    }
    if let Some(over) = fragment
        .outputs
        .iter()
        .find(|o| o.location >= limits.max_fragment_output_attachments)
    {
        return Err(format!(
            "the fragment shader writes location {}; this adapter allows {}",
            over.location, limits.max_fragment_output_attachments
        ));
    }
    for (location, target) in (0u32..).zip(targets) {
        let format = target.format;
        let features = supported.features(format);
        if !features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT) {
            return Err(format!("{format:?} is no colour target on this adapter"));
        }
        if target.blend.is_some()
            && !features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND)
        {
            return Err(format!("{format:?} does not blend on this adapter"));
        }
        if target.write_mask & !0xf != 0 {
            return Err(format!(
                "target {location} writes channels that do not exist"
            ));
        }
        let differs =
            (target.blend, target.write_mask) != (targets[0].blend, targets[0].write_mask);
        if differs && !supported.independent_blend {
            return Err("this adapter blends every target alike".into());
        }
        if target.write_mask == 0 {
            continue;
        }
        let Some(output) = fragment.outputs.iter().find(|o| o.location == location) else {
            return Err(format!(
                "the fragment shader does not write location {location}, a target"
            ));
        };
        let kind = if is_uint(format) {
            ScalarKind::Uint
        } else {
            ScalarKind::Float
        };
        let by_alpha = matches!(
            target.blend,
            Some(BlendMode::Alpha | BlendMode::Premultiplied)
        );
        let needed = if by_alpha { 4 } else { format.channels() };
        if output.kind != kind || output.components < needed {
            return Err(format!(
                "the fragment shader writes {} of {:?} to location {location}; {format:?} takes \
                 {needed} of {kind:?}",
                output.components, output.kind
            ));
        }
    }
    Ok(targets.iter().map(|t| t.format).collect())
}

fn biased(depth: &DepthState) -> bool {
    depth.bias != 0 || depth.bias_slope_scale != 0.0
}

/// The blend state of `mode`, factor for factor as `euc_rhi` gives it to `wgpu`.
fn blend(mode: BlendMode) -> vk::PipelineColorBlendAttachmentState {
    use vk::BlendFactor as F;
    let state = |color: (F, F), alpha: (F, F), op| {
        vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(true)
            .src_color_blend_factor(color.0)
            .dst_color_blend_factor(color.1)
            .color_blend_op(op)
            .src_alpha_blend_factor(alpha.0)
            .dst_alpha_blend_factor(alpha.1)
            .alpha_blend_op(op)
    };
    let add = vk::BlendOp::ADD;
    let over = (F::ONE, F::ONE_MINUS_SRC_ALPHA);
    let both = (F::ONE, F::ONE);
    match mode {
        BlendMode::Alpha => state((F::SRC_ALPHA, F::ONE_MINUS_SRC_ALPHA), over, add),
        BlendMode::Premultiplied => state(over, over, add),
        BlendMode::Additive => state(both, both, add),
        BlendMode::Multiply => state((F::DST_COLOR, F::ZERO), (F::ZERO, F::ONE), add),
        BlendMode::Max => state(both, both, vk::BlendOp::MAX),
    }
}

/// Makes the pipeline [`check`] passed as `raster`.
///
/// # Safety
/// `stages` are of `desc`'s shaders, live modules of `raw` whose entry points fit `layout`, a live
/// layout of `raw`; `raster` is what [`check`] gave for them and `raw`'s adapter.
pub(crate) unsafe fn create(
    raw: &ash::Device,
    desc: &GraphicsPipelineDesc,
    raster: &Raster,
    layout: vk::PipelineLayout,
    stages: &[vk::PipelineShaderStageCreateInfo<'_>],
    depth24_stencil8: vk::Format,
) -> Result<vk::Pipeline, String> {
    let mut bindings = Vec::new();
    let mut attributes = Vec::new();
    for (at, buffer) in (0u32..).zip(&desc.vertex_buffers) {
        bindings.push(
            vk::VertexInputBindingDescription::default()
                .binding(at)
                .stride(buffer.stride as u32)
                .input_rate(match buffer.step {
                    VertexStepMode::Vertex => vk::VertexInputRate::VERTEX,
                    VertexStepMode::Instance => vk::VertexInputRate::INSTANCE,
                }),
        );
        for attribute in &buffer.attributes {
            attributes.push(
                vk::VertexInputAttributeDescription::default()
                    .binding(at)
                    .location(attribute.location)
                    .format(vertex_format(attribute.format).0)
                    .offset(attribute.offset as u32),
            );
        }
    }
    let input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(&attributes);
    let assembly =
        vk::PipelineInputAssemblyStateCreateInfo::default().topology(match desc.raster.topology {
            PrimitiveTopology::TriangleList => vk::PrimitiveTopology::TRIANGLE_LIST,
            PrimitiveTopology::TriangleStrip => vk::PrimitiveTopology::TRIANGLE_STRIP,
            PrimitiveTopology::LineList => vk::PrimitiveTopology::LINE_LIST,
            PrimitiveTopology::LineStrip => vk::PrimitiveTopology::LINE_STRIP,
            PrimitiveTopology::PointList => vk::PrimitiveTopology::POINT_LIST,
        });
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let mut rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(match desc.raster.polygon {
            PolygonMode::Fill => vk::PolygonMode::FILL,
            PolygonMode::Line => vk::PolygonMode::LINE,
        })
        .cull_mode(match desc.raster.cull {
            CullMode::None => vk::CullModeFlags::NONE,
            CullMode::Front => vk::CullModeFlags::FRONT,
            CullMode::Back => vk::CullModeFlags::BACK,
        })
        .front_face(match desc.raster.front_face {
            FrontFace::Ccw => vk::FrontFace::COUNTER_CLOCKWISE,
            FrontFace::Cw => vk::FrontFace::CLOCKWISE,
        })
        .line_width(1.0);
    let mut depth_stencil = vk::PipelineDepthStencilStateCreateInfo::default();
    if let Some(depth) = &desc.depth {
        depth_stencil = depth_stencil
            .depth_test_enable(true)
            .depth_write_enable(depth.write)
            .depth_compare_op(compare_op(depth.compare));
        if biased(depth) {
            rasterization = rasterization
                .depth_bias_enable(true)
                .depth_bias_constant_factor(depth.bias as f32)
                .depth_bias_slope_factor(depth.bias_slope_scale);
        }
    }
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(sample_flags(raster.samples));
    // Empty, as `raster.colors` is, when there is no fragment shader.
    let blends: Vec<_> = desc.color_targets[..raster.colors.len()]
        .iter()
        .map(|target| {
            let state = target.blend.map(blend).unwrap_or_default();
            state.color_write_mask(vk::ColorComponentFlags::from_raw(u32::from(
                target.write_mask,
            )))
        })
        .collect();
    let color = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blends);
    let dynamics = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamics);
    let formats: Vec<_> = raster
        .colors
        .iter()
        .map(|format| vk_format(*format, depth24_stencil8))
        .collect();
    let mut rendering =
        vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
    if let Some(depth) = raster.depth {
        let format = vk_format(depth, depth24_stencil8);
        rendering = rendering.depth_attachment_format(format);
        if depth.has_stencil() {
            rendering = rendering.stencil_attachment_format(format);
        }
    }
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(stages)
        .vertex_input_state(&input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth_stencil)
        .color_blend_state(&color)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    // SAFETY: the caller's contract: the stages are a vertex shader and at most one fragment shader
    // (VUID-VkGraphicsPipelineCreateInfo-pStages-06896, -06897) whose resources and push constants
    // the layout has (-layout-07987, -07988, -07990, -07991). `check` passed the rest: bindings and
    // attributes are within the limits, each location once, and every input has one of its kind
    // (VUID-VkVertexInputBindingDescription-binding-00618, -stride-00619,
    // VUID-VkVertexInputAttributeDescription-location-00620, -offset-00622, -format-00623: the
    // formats are ones every adapter reads vertices from,
    // VUID-VkPipelineVertexInputStateCreateInfo-pVertexAttributeDescriptions-00617,
    // VUID-VkGraphicsPipelineCreateInfo-Input-07904, -08733); each fragment input has an output of
    // its type (VUID-RuntimeSpirv-OpEntryPoint-08743, -07754, -maintenance4-06817); formats are
    // ones the adapter renders to, and blends to where it does (VUID-VkGraphicsPipelineCreateInfo-
    // renderPass-06582, -06062, -06585, -06587), as many as there are blend states (-06055), alike
    // unless `independentBlend` is on (VUID-VkPipelineColorBlendStateCreateInfo-pAttachments-00605);
    // lines need `fillModeNonSolid`, which is on where the adapter has it (VUID-
    // VkPipelineRasterizationStateCreateInfo-polygonMode-01507). Dynamic rendering is on
    // (-dynamicRendering-06576), and viewport and scissor are dynamic, one of each.
    let made = unsafe { raw.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) };
    match made {
        Ok(pipelines) => Ok(pipelines[0]),
        // A failed call leaves null in the place of its only pipeline.
        Err((_, err)) => Err(format!("vkCreateGraphicsPipelines: {err}")),
    }
}
