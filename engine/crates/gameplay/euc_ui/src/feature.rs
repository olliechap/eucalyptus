//! The UI as a renderer feature: draws the frame handed to its [`UiFrameHandle`] over each main
//! view's output at the renderer's `Ui` insertion point, after post-processing, at the
//! output's resolution and in its colour space. The world layer (nameplates) draws first, as
//! its own pass right after post's output, hiding runs the scene's depth puts behind it.

use euc_renderer::{
    BuildContext, InsertionPoint, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, ResourceUse, TextureRead, UseKind, View, ViewKind, GBUFFER_DEPTH, OUTPUT,
};
use euc_rhi::{LoadOp, StoreOp};

use crate::geom::Color;
use crate::gpu::{UiFrameHandle, UiRenderError, UiRenderer};
use crate::tree::ScreenLayer;

/// The UI render feature. Add it to a `euc_renderer::Renderer` and hand it frames through
/// [`UiFeature::handle`]; see the crate docs for the frame loop.
pub struct UiFeature {
    frame: UiFrameHandle,
    gpu: Option<UiRenderer>,
    /// The output's colour when nothing drew it before the UI (a menu-only frame).
    pub clear: Color,
    timing: bool,
    /// The material runtime material quads come from (MAT-18).
    #[cfg(feature = "materials")]
    materials: Option<euc_materials::SharedRuntime>,
}

impl Default for UiFeature {
    fn default() -> Self {
        Self::new()
    }
}

impl UiFeature {
    pub const NAME: &'static str = "ui.render";
    /// The world layer's pass.
    pub const WORLD_PASS: &'static str = "ui.world";

    pub fn new() -> Self {
        Self::with_handle(UiFrameHandle::new())
    }

    /// A feature that reads frames from an existing handle.
    pub fn with_handle(frame: UiFrameHandle) -> Self {
        Self {
            frame,
            gpu: None,
            clear: Color::BLACK,
            timing: false,
            #[cfg(feature = "materials")]
            materials: None,
        }
    }

    /// Draws [`crate::DrawCmd::Material`] quads with their Ui-domain materials from `runtime`,
    /// the runtime the material feature keeps (MAT-18).
    #[cfg(feature = "materials")]
    pub fn with_materials(mut self, runtime: euc_materials::SharedRuntime) -> Self {
        self.materials = Some(runtime);
        self
    }

    /// The handle to submit frames to. Keep a clone before adding the feature.
    pub fn handle(&self) -> UiFrameHandle {
        self.frame.clone()
    }

    /// Times the UI pass with GPU timestamps; [`UiFrameHandle::stats`] reports them a frame
    /// later. Costs a wait on the previous frame, so it is for profiling.
    pub fn with_gpu_timing(mut self, on: bool) -> Self {
        self.timing = on;
        self
    }
}

fn render_error(error: UiRenderError) -> RenderError {
    match error {
        UiRenderError::Rhi(e) => RenderError::Rhi(e),
        other => RenderError::UnknownHandle(other.to_string()),
    }
}

impl RenderFeature for UiFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Draws over the output, clearing it first when nothing has drawn there.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Post, OUTPUT, UseKind::Modify),
            ResourceUse::new(InsertionPoint::Ui, OUTPUT, UseKind::Modify),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let mut gpu = UiRenderer::new(ctx.device, ctx.output_format).map_err(render_error)?;
        gpu.set_gpu_timing(self.timing);
        #[cfg(feature = "materials")]
        if let Some(runtime) = &self.materials {
            gpu.set_materials(runtime.clone()).map_err(render_error)?;
        }
        self.gpu = Some(gpu);
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        match &mut self.gpu {
            Some(gpu) => {
                gpu.set_paper_white(ctx.paper_white_nits);
                gpu.sync(&self.frame).map_err(render_error)
            }
            None => Ok(()),
        }
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        if view.kind != ViewKind::Main {
            return;
        }
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let clear = gpu.clear_value(self.clear);
        if !gpu.layer_is_empty(ScreenLayer::World) {
            let m = view.projection_matrix();
            let projection = [m.cols[2].z, m.cols[3].z, m.cols[2].w, m.cols[3].w];
            // The UI lays out at the output size; the occlusion tap scales to the depth
            // texture's own (render) size.
            if let Ok(draw) = gpu.draw_layers(
                view.output_width,
                view.output_height,
                &[ScreenLayer::World],
                Some(projection),
            ) {
                graph.add_pass(
                    Self::WORLD_PASS,
                    InsertionPoint::Post,
                    PassKind::Raster,
                    move |pass| {
                        if let Some(output) = pass.texture(OUTPUT) {
                            let load = if pass.has_contents(output) {
                                LoadOp::Load
                            } else {
                                LoadOp::Clear(clear)
                            };
                            pass.color_target(0, output, load, StoreOp::Store);
                        }
                        let depth = pass.texture(GBUFFER_DEPTH);
                        if let Some(depth) = depth {
                            pass.read_texture(depth, TextureRead::Sampled);
                        }
                        Box::new(move |ctx| {
                            let depth = depth.and_then(|d| ctx.texture(d));
                            if ctx.begin_render_pass() {
                                match depth {
                                    Some(depth) => draw.record_occluded(ctx.encoder, depth),
                                    None => draw.record(ctx.encoder),
                                }
                                ctx.end_render_pass();
                            }
                        })
                    },
                );
            }
        }
        let screen = [ScreenLayer::Hud, ScreenLayer::Menu, ScreenLayer::Modal];
        let Ok(draw) = gpu.draw_layers(view.output_width, view.output_height, &screen, None) else {
            return;
        };
        graph.add_pass(
            Self::NAME,
            InsertionPoint::Ui,
            PassKind::Raster,
            move |pass| {
                if let Some(output) = pass.texture(OUTPUT) {
                    let load = if pass.has_contents(output) {
                        LoadOp::Load
                    } else {
                        LoadOp::Clear(clear)
                    };
                    pass.color_target(0, output, load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    draw.begin_timing(ctx.encoder);
                    if ctx.begin_render_pass() {
                        draw.record(ctx.encoder);
                        ctx.end_render_pass();
                    }
                    draw.end_timing(ctx.encoder);
                })
            },
        );
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let s = self.frame.stats();
        vec![
            ("instances", u64::from(s.instances)),
            ("draw_calls", u64::from(s.draw_calls)),
            ("page_uploads", s.page_uploads),
            ("image_uploads", s.image_uploads),
            ("instance_uploads", s.instance_uploads),
            ("page_upload_bytes", s.page_upload_bytes),
        ]
    }
}
