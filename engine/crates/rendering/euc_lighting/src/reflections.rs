//! The screen-space reflection pass (LGT-04): one ray per pixel at render size into
//! [`SSR_TRACE`], which the denoiser then turns into [`crate::REFLECTIONS`].

use euc_renderer::graph::{HistoryTexture, InsertionPoint, PassKind, RenderGraph, TextureRead};
use euc_renderer::{GBUFFER_MOTION, GBUFFER_NORMAL};
use euc_rhi::{BindGroupLayout, BindingResource, Buffer, PipelineHandle, Sampler, Texture};

use crate::gpu::{draw_fullscreen, f32_bytes, resolve, sampled};
use crate::timing::GpuTimer;
use crate::{LINEAR_DEPTH, SSR_TRACE};

/// Where SSR's "history valid" flag sits in the view's pass-params buffer. SSGI's is at 0, so
/// each is right whichever of the two runs.
pub(crate) const SSR_PARAMS_OFFSET: u64 = 256;

/// What the SSR pass binds.
#[derive(Clone, Copy)]
pub(crate) struct SsrPass {
    pub pipeline: PipelineHandle,
    pub view_layout: BindGroupLayout,
    /// Depth, normal, motion, HDR history.
    pub textures_layout: BindGroupLayout,
    /// The lighting uniform, the probes, the pass params.
    pub data_layout: BindGroupLayout,
    pub uniform: Buffer,
    pub probes: Buffer,
    pub pass_params: Buffer,
    /// The sky cubemap (or a black stand-in) and its sampler.
    pub sky_cube: Texture,
    pub sampler: Sampler,
    /// The view's capture block and the capture array (LGT-17).
    pub captures: Buffer,
    pub capture_cubes: Texture,
}

/// Adds `lighting.ssr`, which writes [`SSR_TRACE`] (already created by the caller) from the
/// linear depth, the G-buffer and last frame's lit HDR.
pub(crate) fn add_ssr_pass(
    graph: &mut RenderGraph,
    ssr: SsrPass,
    hdr_history: HistoryTexture,
    timer: GpuTimer,
) {
    graph.add_pass(
        "lighting.ssr",
        InsertionPoint::Lighting,
        PassKind::Raster,
        move |pass| {
            let mut inputs = sampled(pass, &[LINEAR_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION]);
            inputs.push(Some(
                pass.read_texture(hdr_history.previous, TextureRead::Sampled),
            ));
            let target = crate::feature::target(pass, SSR_TRACE);
            Box::new(move |ctx| {
                let valid = ctx.resources.history_valid(hdr_history.previous);
                let flag = if valid { 1.0 } else { 0.0 };
                ctx.encoder.update_buffer(
                    ssr.pass_params,
                    SSR_PARAMS_OFFSET,
                    &f32_bytes(&[flag, 0.0, 0.0, 0.0]),
                );
                let (Some(target), Some(resources)) = (target, resolve(ctx, &inputs)) else {
                    return;
                };
                let stamps = timer.pass(ctx.pass_name());
                draw_fullscreen(
                    ctx,
                    target,
                    ssr.pipeline,
                    ssr.view_layout,
                    &[
                        (1, ssr.textures_layout, resources),
                        (
                            2,
                            ssr.data_layout,
                            vec![
                                BindingResource::buffer(ssr.uniform),
                                BindingResource::buffer(ssr.probes),
                                BindingResource::Buffer {
                                    buffer: ssr.pass_params,
                                    offset: SSR_PARAMS_OFFSET,
                                    size: Some(16),
                                },
                                BindingResource::Texture(ssr.sky_cube),
                                BindingResource::Sampler(ssr.sampler),
                                BindingResource::buffer(ssr.captures),
                                BindingResource::Texture(ssr.capture_cubes),
                            ],
                        ),
                    ],
                    stamps,
                );
            })
        },
    );
}
