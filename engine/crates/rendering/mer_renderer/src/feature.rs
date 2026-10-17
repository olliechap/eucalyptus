//! The `RenderFeature` API. A feature is a plug-in that adds passes to the render graph at named
//! [`InsertionPoint`]s, for every view, and finds other features' resources by name.
//!
//! The deferred path, debug views and sprites are features in this crate; culling and LODs
//! (`mer_geometry`) and post effects are features in their own crates.
//!
//! # Example
//!
//! A feature that tints the final image after post-processing:
//!
//! ```no_run
//! use mer_renderer::{BuildContext, InsertionPoint, PassKind, RenderFeature, RenderGraph, View, OUTPUT};
//! use mer_rhi::{LoadOp, StoreOp};
//!
//! struct Fade;
//!
//! impl RenderFeature for Fade {
//!     fn name(&self) -> &'static str {
//!         "example.fade"
//!     }
//!
//!     fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
//!         graph.add_pass("example.fade", InsertionPoint::Post, PassKind::Raster, |pass| {
//!             // Loads the image the tonemapper wrote and draws over it.
//!             if let Some(output) = pass.texture(OUTPUT) {
//!                 pass.color_target(0, output, LoadOp::Load, StoreOp::Store);
//!             }
//!             Box::new(|ctx| {
//!                 if ctx.begin_render_pass() {
//!                     // ctx.encoder.set_pipeline(..); ctx.encoder.draw(3, 1, 0, 0);
//!                     ctx.end_render_pass();
//!                 }
//!             })
//!         });
//!     }
//! }
//! ```
//!
//! Register it with [`crate::Renderer::add_feature`].

use mer_reflect::settings::SettingValue;
use mer_rhi::{BindGroup, BindGroupLayout, Device, Format, ShaderLibrary};

use crate::deferred::DebugView;
use crate::graph::RenderGraph;
use crate::scene::GpuScene;
use crate::view::View;
use crate::RenderError;

/// Quality tiers features scale with (`r.quality`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum QualityTier {
    Low,
    Medium,
    #[default]
    High,
    Ultra,
    Cinematic,
}

/// What a feature sees when it is registered and before each frame's graph is built.
pub struct PrepareContext<'a> {
    pub device: &'a Device,
    pub shaders: &'a ShaderLibrary,
    pub scene: &'a mut GpuScene,
    /// Group 0 layout: the view uniform buffer.
    pub view_layout: BindGroupLayout,
    pub output_format: Format,
    pub frame: u64,
}

/// What a feature sees while it adds passes for one view.
pub struct BuildContext<'a> {
    pub device: &'a Device,
    pub shaders: &'a ShaderLibrary,
    pub scene: &'a GpuScene,
    /// Group 0 layout: the view uniform buffer.
    pub view_layout: BindGroupLayout,
    /// Group 1: the GPU scene, current for this frame.
    pub scene_group: BindGroup,
    pub output_format: Format,
    pub debug_view: DebugView,
    pub frame: u64,
    /// Names of the enabled features, in order.
    pub features: &'a [&'static str],
}

impl BuildContext<'_> {
    pub fn has_feature(&self, name: &str) -> bool {
        self.features.contains(&name)
    }
}

/// A renderer plug-in. Only [`RenderFeature::name`] and [`RenderFeature::build`] are required.
pub trait RenderFeature: Send {
    /// Unique, dotted: `renderer.deferred`, `geometry.culling`.
    fn name(&self) -> &'static str;

    /// Once, when added: create pipelines and persistent resources.
    fn register(&mut self, _ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        Ok(())
    }

    /// Copies what the feature needs from the ECS world into the GPU scene or its own state.
    fn extract(&mut self, _world: &mer_ecs::World, _scene: &mut GpuScene) {}

    /// Once per frame, after the GPU scene upload and before any view is built.
    fn prepare(&mut self, _ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        Ok(())
    }

    /// Sub-pixel jitter in pixels for `view` this frame, asked before the view uniforms are
    /// written. The first enabled feature that answers sets [`View::jitter`] for the frame.
    /// Post's temporal anti-aliasing owns the sequence.
    fn jitter(&mut self, _view: &View, _frame: u64) -> Option<[f32; 2]> {
        None
    }

    /// Adds this feature's passes for `view`.
    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>);

    /// Setting keys this feature reads.
    fn settings(&self) -> &'static [&'static str] {
        &[]
    }

    /// Applies one setting. Returns true when the feature used it.
    fn apply_setting(&mut self, _key: &str, _value: &SettingValue) -> bool {
        false
    }

    /// Follows the quality preset.
    fn set_quality(&mut self, _tier: QualityTier) {}

    /// Features this one replaces; they are removed when it is added.
    fn replaces(&self) -> &'static [&'static str] {
        &[]
    }

    /// Counters for tests and overlays, such as culling results.
    fn counters(&self) -> Vec<(&'static str, u64)> {
        Vec::new()
    }
}
