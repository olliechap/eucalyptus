//! Denoisers for the noisy lighting signals. v1 has one: temporal accumulation with
//! depth-checked reprojection, then à-trous wavelet passes with depth and normal edge stops (a
//! simplified SVGF without the variance guide).

use std::collections::HashMap;

use euc_renderer::graph::{InsertionPoint, PassKind, RenderGraph, TextureRead, TextureWrite};
use euc_renderer::{
    BuildContext, PrepareContext, RenderError, View, ViewId, GBUFFER_MOTION, GBUFFER_NORMAL,
};
use euc_rhi::{
    BindGroupLayout, BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, Device, Format,
    LoadOp, PipelineHandle, ShaderStages, StoreOp, TextureRegion,
};

use crate::gpu::{draw_fullscreen, f32_bytes, fullscreen_pipeline, layout, resolve, sampled};
use crate::shaders::{ATROUS_WGSL, TEMPORAL_WGSL};
use crate::timing::GpuTimer;
use crate::{DEPTH_HISTORY, LINEAR_DEPTH};

/// What a signal is, so a denoiser can pick its filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DenoiseSignal {
    Shadow,
    DiffuseIndirect,
    Specular,
    Ao,
}

/// One signal to denoise for one view.
#[derive(Clone, Copy)]
pub struct DenoiseInputs<'a> {
    pub signal: DenoiseSignal,
    /// Graph name of the noisy signal (Rgba16Float).
    pub noisy: &'a str,
    /// Graph name the result is published under.
    pub output: &'a str,
    /// Spatial passes (`r.gi.denoise_passes`).
    pub spatial_passes: u32,
    /// Smallest weight the new frame gets in the temporal blend.
    pub min_blend: f32,
    pub timer: Option<&'a GpuTimer>,
}

/// A denoiser adds passes that read `noisy` and publish `output`. It needs [`LINEAR_DEPTH`],
/// the previous [`DEPTH_HISTORY`] and the G-buffer motion and normals.
pub trait Denoiser: Send {
    fn name(&self) -> &'static str;
    fn supports(&self, signal: DenoiseSignal) -> bool;
    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError>;
    fn add_passes(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        inputs: &DenoiseInputs<'_>,
    );
}

/// Most spatial passes: steps 1, 2, 4, 8, 16 pixels.
pub const MAX_SPATIAL_PASSES: u32 = 5;
/// Longest temporal history in frames.
pub const MAX_HISTORY: f32 = 32.0;
/// Longest history for specular: reflections move with the view, so they keep less.
pub const SPECULAR_MAX_HISTORY: f32 = 16.0;
const PARAM_SLOT: u64 = 256;
const PARAM_SLOTS: u64 = 16;

#[derive(Clone, Copy)]
struct Gpu {
    temporal: PipelineHandle,
    atrous: PipelineHandle,
    temporal_layout: BindGroupLayout,
    atrous_layout: BindGroupLayout,
    params_layout: BindGroupLayout,
}

/// Temporal accumulation and à-trous filtering.
#[derive(Default)]
pub struct TemporalAtrous {
    gpu: Option<Gpu>,
    /// Per view: a uniform buffer of parameter slots, one per pass and signal.
    params: HashMap<ViewId, (Buffer, u64)>,
    /// Slots taken this frame, per view.
    used: HashMap<ViewId, u64>,
}

impl TemporalAtrous {
    pub fn new() -> Self {
        Self::default()
    }

    /// Frees every view's parameter buffer (REND-55).
    pub fn destroy(&mut self, device: &Device) {
        for (_, (buffer, _)) in self.params.drain() {
            device.destroy_buffer(buffer);
        }
        self.used.clear();
    }

    /// Starts a frame: no view has taken a parameter slot yet.
    pub fn begin_frame(&mut self) {
        self.used.clear();
    }

    /// Frees a gone view's parameter buffer (REND-50: on the renderer's grace).
    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some((buffer, _)) = self.params.remove(&view) {
            device.destroy_buffer(buffer);
        }
        self.used.remove(&view);
    }

    fn slot(&mut self, ctx: &BuildContext<'_>, view: ViewId) -> Option<(Buffer, u64)> {
        let buffer = match self.params.get_mut(&view) {
            Some((buffer, last)) => {
                *last = ctx.frame;
                *buffer
            }
            None => {
                let buffer = ctx
                    .device
                    .create_buffer(&BufferDesc::new(
                        "lighting.denoise_params",
                        PARAM_SLOT * PARAM_SLOTS,
                        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                    ))
                    .ok()?;
                self.params.insert(view, (buffer, ctx.frame));
                buffer
            }
        };
        let used = self.used.entry(view).or_insert(0);
        if *used >= PARAM_SLOTS {
            return None;
        }
        let offset = *used * PARAM_SLOT;
        *used += 1;
        Some((buffer, offset))
    }
}

fn param_binding(buffer: Buffer, offset: u64) -> BindingResource {
    BindingResource::Buffer {
        buffer,
        offset,
        size: Some(16),
    }
}

impl Denoiser for TemporalAtrous {
    fn name(&self) -> &'static str {
        "lighting.temporal_atrous"
    }

    fn supports(&self, signal: DenoiseSignal) -> bool {
        matches!(
            signal,
            DenoiseSignal::DiffuseIndirect | DenoiseSignal::Ao | DenoiseSignal::Specular
        )
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let f = ShaderStages::FRAGMENT;
        let tex = BindingType::TEXTURE_2D_UNFILTERED;
        let temporal_layout = layout(device, "lighting.temporal", &[(f, tex); 5])?;
        let atrous_layout = layout(device, "lighting.atrous", &[(f, tex); 3])?;
        let params_layout = layout(
            device,
            "lighting.denoise_params",
            &[(f, BindingType::UniformBuffer)],
        )?;
        let view = ctx.view_layout;
        self.gpu = Some(Gpu {
            temporal: fullscreen_pipeline(
                device,
                ctx.shaders,
                "lighting.temporal",
                &[TEMPORAL_WGSL],
                "fs_temporal",
                vec![view, temporal_layout, params_layout],
                Format::Rgba16Float,
            )?,
            atrous: fullscreen_pipeline(
                device,
                ctx.shaders,
                "lighting.atrous",
                &[ATROUS_WGSL],
                "fs_atrous",
                vec![view, atrous_layout, params_layout],
                Format::Rgba16Float,
            )?,
            temporal_layout,
            atrous_layout,
            params_layout,
        });
        Ok(())
    }

    fn add_passes(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        inputs: &DenoiseInputs<'_>,
    ) {
        let Some(gpu) = self.gpu else { return };
        let (w, h) = (view.width, view.height);
        let desc = view.render_desc(Format::Rgba16Float);
        let history = graph.history_texture(view.id, &format!("{}.history", inputs.output), desc);
        let view_layout = ctx.view_layout;
        let output = inputs.output.to_string();
        let noisy = inputs.noisy.to_string();
        let min_blend = inputs.min_blend.clamp(0.01, 1.0);
        let timer = inputs.timer.cloned();
        // Specular clips its history to the new frame's neighbourhood; the others do not.
        let (max_history, clip) = if inputs.signal == DenoiseSignal::Specular {
            (SPECULAR_MAX_HISTORY, 1.0)
        } else {
            (MAX_HISTORY, 0.0)
        };
        let depth_previous = format!("{DEPTH_HISTORY}.previous");

        let Some((params, offset)) = self.slot(ctx, view.id) else {
            return;
        };
        let temporal_timer = timer.clone();
        graph.add_pass(
            &format!("{output}.temporal"),
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let previous = pass.read_texture(history.previous, TextureRead::Sampled);
                let mut inputs = sampled(pass, &[&noisy]);
                inputs.push(Some(previous));
                inputs.extend(sampled(
                    pass,
                    &[LINEAR_DEPTH, &depth_previous, GBUFFER_MOTION],
                ));
                let target =
                    pass.color_target(0, history.current, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                Box::new(move |ctx| {
                    let valid = ctx.resources.history_valid(history.previous);
                    let values = [min_blend, max_history, if valid { 1.0 } else { 0.0 }, clip];
                    ctx.encoder
                        .update_buffer(params, offset, &f32_bytes(&values));
                    let Some(resources) = resolve(ctx, &inputs) else {
                        return;
                    };
                    let stamps = temporal_timer
                        .as_ref()
                        .and_then(|t| t.pass(ctx.pass_name()));
                    draw_fullscreen(
                        ctx,
                        target,
                        gpu.temporal,
                        view_layout,
                        &[
                            (1, gpu.temporal_layout, resources),
                            (2, gpu.params_layout, vec![param_binding(params, offset)]),
                        ],
                        stamps,
                    );
                })
            },
        );

        let passes = inputs.spatial_passes.min(MAX_SPATIAL_PASSES);
        if passes == 0 {
            let out = graph.create_texture(&output, desc);
            let source = format!("{output}.history.current");
            graph.add_pass(
                &format!("{output}.copy"),
                InsertionPoint::Lighting,
                PassKind::Copy,
                move |pass| {
                    let src = pass
                        .texture(&source)
                        .map(|t| pass.read_texture(t, TextureRead::Copy));
                    let dst = pass.write_texture(out, TextureWrite::Copy);
                    Box::new(move |ctx| {
                        if let (Some(src), Some(dst)) =
                            (src.and_then(|t| ctx.texture(t)), ctx.texture(dst))
                        {
                            let region = TextureRegion::full(w, h);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    })
                },
            );
            return;
        }
        let mut input_name = format!("{output}.history.current");
        for i in 0..passes {
            let last = i + 1 == passes;
            let target_name = if last {
                output.clone()
            } else {
                format!("{output}.atrous{i}")
            };
            graph.create_texture(&target_name, desc);
            let Some((params, offset)) = self.slot(ctx, view.id) else {
                return;
            };
            let step = (1u32 << i) as f32;
            ctx.device
                .write_buffer(params, offset, &f32_bytes(&[step, 0.0, 0.0, 0.0]))
                .ok();
            let source = input_name.clone();
            let target_lookup = target_name.clone();
            let timer = timer.clone();
            graph.add_pass(
                &format!("{output}.atrous{i}"),
                InsertionPoint::Lighting,
                PassKind::Raster,
                move |pass| {
                    let inputs = sampled(pass, &[&source, LINEAR_DEPTH, GBUFFER_NORMAL]);
                    let target = pass
                        .texture(&target_lookup)
                        .map(|t| pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store));
                    Box::new(move |ctx| {
                        let (Some(target), Some(resources)) = (target, resolve(ctx, &inputs))
                        else {
                            return;
                        };
                        let stamps = timer.as_ref().and_then(|t| t.pass(ctx.pass_name()));
                        draw_fullscreen(
                            ctx,
                            target,
                            gpu.atrous,
                            view_layout,
                            &[
                                (1, gpu.atrous_layout, resources),
                                (2, gpu.params_layout, vec![param_binding(params, offset)]),
                            ],
                            stamps,
                        );
                    })
                },
            );
            input_name = target_name;
        }
    }
}
