//! `geo.debug_view`: [`GeometryDebugFeature`] draws over each main view's output what culling
//! decided. `lod` tints every drawn instance by the LOD it was drawn at (green, yellow, orange,
//! red from finest); `occlusion` tints drawn instances green and draws the occlusion-culled ones
//! red through everything in front of them, from the lists [`crate::CullingFeature`] writes to
//! draw bins 8 to 15. With `geo.freeze_culling` on, both show the frozen lists. The other values
//! (`clusters`, `density`, `overdraw`, `raster`, `residency`) are not built and draw nothing.
//! Make the feature with [`crate::CullingFeature::debug_feature`] so the two share the setting.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::mesh::{SKINNED_STRIDE, STATIC_STRIDE};
use euc_renderer::shaders::{GBUFFER_WGSL, SCENE_WGSL, VIEW_WGSL};
use euc_renderer::{
    bin_cull, bin_front_face, bin_is_mirrored, bin_is_skinned, bin_is_two_sided, BinPipelines,
    DRAW_BINS,
};
use euc_renderer::{
    draw_stride, BufferRead, BuildContext, InsertionPoint, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, ResourceUse, UseKind, View, ViewKind, DRAW_ARGS, DRAW_ARGS_STRIDE,
    DRAW_COUNTS, DRAW_VISIBLE, GBUFFER_DEPTH, OUTPUT,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    BlendMode, ColorTarget, CompareFunction, DepthState, Format, GraphicsPipelineDesc, IndexFormat,
    LoadOp, PipelineDesc, RasterState, ShaderStages, StoreOp, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexStepMode,
};

/// The setting that picks the geometry debug view.
pub const DEBUG_VIEW: &str = "geo.debug_view";

/// What [`GeometryDebugFeature`] draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GeometryDebugView {
    #[default]
    Off,
    /// Drawn instances tinted by LOD.
    Lod,
    /// Drawn instances green, occlusion-culled ones red.
    Occlusion,
}

impl GeometryDebugView {
    /// The view a `geo.debug_view` value names. Values that are not built are `Off`; an unknown
    /// value is `None`.
    pub fn from_setting(value: &str) -> Option<Self> {
        Some(match value {
            "off" | "clusters" | "density" | "overdraw" | "raster" | "residency" => Self::Off,
            "lod" => Self::Lod,
            "occlusion" => Self::Occlusion,
            _ => return None,
        })
    }

    fn code(self) -> u32 {
        self as u32
    }

    fn from_code(code: u32) -> Self {
        match code {
            1 => Self::Lod,
            2 => Self::Occlusion,
            _ => Self::Off,
        }
    }
}

/// True when culling should list occlusion-culled instances for the debug view.
pub(crate) fn lists_culled(mode: &AtomicU32) -> bool {
    GeometryDebugView::from_code(mode.load(Ordering::Relaxed)) == GeometryDebugView::Occlusion
}

const DEBUG_WGSL: &str = r#"
fn lod_tint(lod: u32) -> vec3<f32> {
    switch (lod) {
        case 0u: { return vec3<f32>(0.1, 0.9, 0.2); }
        case 1u: { return vec3<f32>(0.95, 0.9, 0.1); }
        case 2u: { return vec3<f32>(1.0, 0.5, 0.05); }
        default: { return vec3<f32>(0.95, 0.1, 0.1); }
    }
}

@fragment
fn fs_geo_lod(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(lod_tint(in.ids.y), 0.7);
}

@fragment
fn fs_geo_drawn(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(0.1, 0.9, 0.2, 0.4);
}

@fragment
fn fs_geo_culled(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.05, 0.05, 0.6);
}
"#;

struct DebugGpu {
    /// One pipeline per draw bin for each fragment entry.
    lod: BinPipelines,
    drawn: BinPipelines,
    culled: BinPipelines,
    visible_layout: BindGroupLayout,
}

/// Draws `geo.debug_view` over main views' output at [`InsertionPoint::Debug`].
pub struct GeometryDebugFeature {
    mode: Arc<AtomicU32>,
    gpu: Option<DebugGpu>,
}

impl GeometryDebugFeature {
    pub const NAME: &'static str = "geometry.debug";

    pub(crate) fn new(mode: Arc<AtomicU32>) -> Self {
        Self { mode, gpu: None }
    }

    pub fn view(&self) -> GeometryDebugView {
        GeometryDebugView::from_code(self.mode.load(Ordering::Relaxed))
    }

    pub fn set_view(&self, view: GeometryDebugView) {
        self.mode.store(view.code(), Ordering::Relaxed);
    }
}

fn vertex_layout(skinned: bool) -> VertexBufferLayout {
    let attr = |location, format, offset| VertexAttribute {
        location,
        format,
        offset,
    };
    let mut attributes = vec![
        attr(0, VertexFormat::Float32x3, 0),
        attr(1, VertexFormat::Float32x3, 12),
        attr(2, VertexFormat::Float32x2, 24),
    ];
    if skinned {
        attributes.push(attr(3, VertexFormat::Uint16x4, 32));
        attributes.push(attr(4, VertexFormat::Float32x4, 40));
    }
    VertexBufferLayout {
        stride: if skinned {
            SKINNED_STRIDE
        } else {
            STATIC_STRIDE
        },
        step: VertexStepMode::Vertex,
        attributes,
    }
}

impl RenderFeature for GeometryDebugFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Debug, OUTPUT, UseKind::Modify),
            ResourceUse::new(InsertionPoint::Debug, GBUFFER_DEPTH, UseKind::Read),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let visible_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "geometry.debug.visible",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::VERTEX,
                BindingType::STORAGE_READ,
            )],
        ))?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}{DEBUG_WGSL}");
        let layouts = vec![ctx.view_layout, ctx.scene.layout(), visible_layout];
        let output = ctx.output_format;
        let make = |fragment: &str, compare: CompareFunction| {
            let mut out = Vec::with_capacity(DRAW_BINS as usize);
            for bin in 0..DRAW_BINS {
                let skinned = bin_is_skinned(bin);
                let vertex = if skinned { "vs_skinned" } else { "vs_static" };
                let mirrored = if bin_is_mirrored(bin) {
                    ".mirrored"
                } else {
                    ""
                };
                let sides = if bin_is_two_sided(bin) {
                    ".two_sided"
                } else {
                    ""
                };
                let mut desc = GraphicsPipelineDesc::new(
                    format!("geometry.debug.{fragment}.{vertex}{mirrored}{sides}"),
                    ctx.shaders.stage(&source, vertex),
                );
                desc.fragment = Some(ctx.shaders.stage(&source, fragment));
                desc.vertex_buffers = vec![vertex_layout(skinned)];
                desc.raster = RasterState {
                    cull: bin_cull(bin),
                    front_face: bin_front_face(bin),
                    ..RasterState::default()
                };
                // Reads the G-buffer depth: drawn surfaces match it exactly.
                desc.depth = Some(DepthState {
                    format: Format::Depth32Float,
                    write: false,
                    compare,
                    bias: 0,
                    bias_slope_scale: 0.0,
                });
                desc.color_targets = vec![ColorTarget::blended(output, BlendMode::Alpha)];
                desc.layouts = layouts.clone();
                out.push(create_pipeline(
                    device,
                    ctx.shaders,
                    PipelineDesc::Graphics(desc),
                )?);
            }
            Ok::<_, RenderError>(std::array::from_fn(|i| out[i]))
        };
        self.gpu = Some(DebugGpu {
            lod: make("fs_geo_lod", CompareFunction::GreaterEqual)?,
            drawn: make("fs_geo_drawn", CompareFunction::GreaterEqual)?,
            culled: make("fs_geo_culled", CompareFunction::Always)?,
            visible_layout,
        });
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let mode = self.view();
        if view.kind != ViewKind::Main || mode == GeometryDebugView::Off {
            return;
        }
        // It draws into the output against the G-buffer depth, so both must be one size: under
        // render scale (POST-03) the view is left undrawn.
        if [view.width, view.height] != view.output_size() {
            return;
        }
        let Some(gpu) = &self.gpu else { return };
        // `(bin, pipelines)`: bins from `DRAW_BINS` on are the occlusion-culled lists.
        let draws: Vec<(u32, BinPipelines)> = match mode {
            GeometryDebugView::Lod => (0..DRAW_BINS).map(|bin| (bin, gpu.lod)).collect(),
            _ => (0..DRAW_BINS)
                .map(|bin| (bin, gpu.drawn))
                .chain((DRAW_BINS..2 * DRAW_BINS).map(|bin| (bin, gpu.culled)))
                .collect(),
        };
        let capacity = ctx.scene.capacity();
        let vertices = [
            ctx.scene.meshes().static_vertices(),
            ctx.scene.meshes().skinned_vertices(),
        ];
        let indices = ctx.scene.meshes().indices();
        let (view_layout, scene_group, visible_layout) =
            (ctx.view_layout, ctx.scene_group, gpu.visible_layout);
        graph.add_pass(
            Self::NAME,
            InsertionPoint::Debug,
            PassKind::Raster,
            move |pass| {
                // Each bin's draws start at `bin * stride` (GEOM-30): the arguments' entries over
                // the counts' bins, the scene's capacity without them.
                let size = |name: &str| {
                    pass.buffer(name)
                        .and_then(|b| pass.buffer_desc(b))
                        .map(|d| d.size)
                };
                let bins = size(DRAW_COUNTS).map_or(DRAW_BINS, |s| (s / 4) as u32);
                let stride = size(DRAW_ARGS).map_or(capacity, |s| draw_stride(s, bins));
                let mut read =
                    |name: &str, usage| pass.buffer(name).map(|b| pass.read_buffer(b, usage));
                let lists = (
                    read(DRAW_ARGS, BufferRead::Indirect),
                    read(DRAW_COUNTS, BufferRead::Indirect),
                    read(DRAW_VISIBLE, BufferRead::Storage),
                );
                if let Some(output) = pass.texture(OUTPUT) {
                    pass.color_target(0, output, LoadOp::Load, StoreOp::Store);
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(args), Some(counts), Some(visible), Some(view)) = (
                        lists.0.and_then(|b| ctx.buffer(b)),
                        lists.1.and_then(|b| ctx.buffer(b)),
                        lists.2.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    // Only the bins the lists hold.
                    for (bin, pipelines) in draws.iter().filter(|(bin, _)| *bin < bins) {
                        let skinned = bin_is_skinned(*bin) as usize;
                        ctx.encoder
                            .set_pipeline(pipelines[(*bin % DRAW_BINS) as usize]);
                        ctx.bind_sequential(
                            0,
                            "geometry.debug.view",
                            view_layout,
                            [BindingResource::buffer(view)],
                        );
                        ctx.encoder.set_bind_group(1, scene_group);
                        ctx.bind_sequential(
                            2,
                            "geometry.debug.visible",
                            visible_layout,
                            [BindingResource::buffer(visible)],
                        );
                        ctx.encoder.set_vertex_buffer(0, vertices[skinned], 0);
                        ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                        ctx.encoder.draw_indexed_indirect_count(
                            args,
                            *bin as u64 * stride as u64 * DRAW_ARGS_STRIDE,
                            counts,
                            *bin as u64 * 4,
                            stride,
                        );
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &[DEBUG_VIEW]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        if key != DEBUG_VIEW {
            return false;
        }
        match value.as_str().and_then(GeometryDebugView::from_setting) {
            Some(view) => {
                self.set_view(view);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_value_names_a_view() {
        for value in [
            "off",
            "clusters",
            "density",
            "overdraw",
            "raster",
            "residency",
        ] {
            assert_eq!(
                GeometryDebugView::from_setting(value),
                Some(GeometryDebugView::Off)
            );
        }
        assert_eq!(
            GeometryDebugView::from_setting("lod"),
            Some(GeometryDebugView::Lod)
        );
        let occlusion = GeometryDebugView::from_setting("occlusion").unwrap();
        assert_eq!(GeometryDebugView::from_code(occlusion.code()), occlusion);
        assert_eq!(GeometryDebugView::from_setting("bvh"), None);
    }
}
