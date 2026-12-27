//! The `RenderFeature` API. A feature is a plug-in that adds passes to the render graph at named
//! [`InsertionPoint`]s, for every view, and finds other features' resources by name.
//!
//! The deferred path, debug views and sprites are features in this crate; culling and LODs
//! (`euc_geometry`) and post effects are features in their own crates.
//!
//! # Example
//!
//! A feature that tints the final image after post-processing:
//!
//! ```no_run
//! use euc_renderer::{BuildContext, InsertionPoint, PassKind, RenderFeature, RenderGraph, View, OUTPUT};
//! use euc_rhi::{LoadOp, StoreOp};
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
//!
//! # Order
//!
//! Passes at one insertion point run in the order their features build, and that order decides
//! which write of a shared resource is the last. A feature says how it uses resources it shares
//! with other features at a point with [`RenderFeature::uses`]; the renderer orders features by
//! those uses ([`order_features`]), so they can be added in any order. Features that share
//! nothing keep the order they were added in.

use euc_reflect::settings::SettingValue;
use euc_rhi::{BindGroup, BindGroupLayout, Device, Format, ShaderLibrary};

use crate::deferred::DebugView;
use crate::graph::{InsertionPoint, RenderGraph};
use crate::render_world::RenderWorld;
use crate::scene::GpuScene;
use crate::translucency::TranslucentQueue;
use crate::view::{View, ViewId};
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

/// One finished frame's GPU time: from the first command of the frame's submission to the
/// last ([`crate::Renderer::gpu_frame_time`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuFrameTime {
    /// The frame measured, as in [`PrepareContext::frame`].
    pub frame: u64,
    pub gpu_ms: f64,
}

/// What a feature sees when it is registered and before each frame's graph is built.
pub struct PrepareContext<'a> {
    pub device: &'a Device,
    pub shaders: &'a ShaderLibrary,
    pub scene: &'a mut GpuScene,
    /// What the last [`RenderFeature::extract`] copied out of the ECS.
    pub render_world: &'a RenderWorld,
    /// Group 0 layout: the view uniform buffer.
    pub view_layout: BindGroupLayout,
    pub output_format: Format,
    /// White for the UI and paper-white scene values, in nits, on an HDR output (a float,
    /// scRGB target): `r.post.paper_white`. `None` on an SDR output.
    pub paper_white_nits: Option<f32>,
    /// The renderer's debug view this frame (`r.debug_view`), so a feature can make what a
    /// debug view needs before the views build, such as the virtual texture residency
    /// view's buffer (REND-45).
    pub debug_view: DebugView,
    /// This frame's views as the caller passed them, after the views features added
    /// ([`RenderFeature::extra_views`]), before render scale and jitter; empty
    /// in [`RenderFeature::register`]. For work a feature does once per frame for every view,
    /// such as skipping what no view sees.
    pub views: &'a [View],
    pub frame: u64,
    /// The newest finished frame's whole-frame GPU time, while some enabled feature asks for
    /// it ([`RenderFeature::wants_gpu_frame_time`]) or [`crate::Renderer::set_frame_timing`]
    /// is on, on an adapter with timestamps inside encoders. It is a few frames old: never
    /// this frame's. `None` in [`RenderFeature::register`].
    pub gpu_frame: Option<GpuFrameTime>,
}

/// What a feature sees while it adds passes for one view.
pub struct BuildContext<'a> {
    pub device: &'a Device,
    pub shaders: &'a ShaderLibrary,
    pub scene: &'a GpuScene,
    /// What the last [`RenderFeature::extract`] copied out of the ECS.
    pub render_world: &'a RenderWorld,
    /// Group 0 layout: the view uniform buffer.
    pub view_layout: BindGroupLayout,
    /// Group 1: the GPU scene, current for this frame.
    pub scene_group: BindGroup,
    pub output_format: Format,
    /// As in [`PrepareContext::paper_white_nits`].
    pub paper_white_nits: Option<f32>,
    pub debug_view: DebugView,
    /// The newest pass GPU timings that came back, in milliseconds
    /// ([`crate::Renderer::pass_timings`]); empty when passes are not timed.
    pub pass_timings: &'a [(String, f64)],
    pub frame: u64,
    /// Names of the enabled features, in order.
    pub features: &'a [&'static str],
    /// Resources the enabled features declare [`UseKind::Create`] on ([`RenderFeature::uses`]).
    pub created: &'a [&'static str],
    /// Resources the enabled features declare [`UseKind::Read`] on, sorted.
    pub read: &'a [&'static str],
    /// This view's translucency queue (REND-14). A feature that submits to it declares
    /// [`UseKind::Modify`] on [`crate::translucency::TRANSLUCENT_QUEUE`] at
    /// [`InsertionPoint::Translucency`], so it builds before the renderer's translucency feature
    /// draws the queue.
    pub translucent: &'a TranslucentQueue,
}

impl BuildContext<'_> {
    pub fn has_feature(&self, name: &str) -> bool {
        self.features.contains(&name)
    }

    /// True when an enabled feature declares that it creates `resource`, so every feature can
    /// agree before any builds on who makes it this frame.
    pub fn creates(&self, resource: &str) -> bool {
        self.created.contains(&resource)
    }

    /// True when an enabled feature declares that it reads `resource`, so its maker can leave out
    /// what nobody asked for.
    pub fn reads(&self, resource: &str) -> bool {
        self.read.binary_search(&resource).is_ok()
    }
}

/// How a feature's passes use a graph resource at an insertion point, from first to last: at
/// one point and for one resource, every `Fallback` builds before every `Write`, writes before
/// `Modify`, and modifies before `Read`. A `Create` builds before every other use of the
/// resource, at any point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UseKind {
    /// Creates it in the graph while it builds, so features that look it up by name build
    /// after. Made with [`ResourceUse::creates`]; the point is not used.
    Create,
    /// Writes a stand-in another feature's write replaces, such as the deferred path's simple
    /// lighting before full lighting, or its tonemap before post.
    Fallback,
    /// Writes it whole: a cleared target or a full overwrite.
    Write,
    /// Reads what is there and writes on top: a loaded colour target, blending, or a pass
    /// that adds to the G-buffer.
    Modify,
    /// Only reads it.
    Read,
}

/// One resource a feature's passes use at one insertion point ([`RenderFeature::uses`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceUse {
    pub point: InsertionPoint,
    /// The graph name, such as [`crate::SCENE_HDR`].
    pub resource: &'static str,
    pub kind: UseKind,
}

impl ResourceUse {
    pub const fn new(point: InsertionPoint, resource: &'static str, kind: UseKind) -> Self {
        Self {
            point,
            resource,
            kind,
        }
    }

    /// The feature creates `resource` in the graph while it builds.
    pub const fn creates(resource: &'static str) -> Self {
        Self::new(InsertionPoint::PreDepth, resource, UseKind::Create)
    }

    /// Whether a feature with this use builds before one with `later`.
    fn precedes(&self, later: &ResourceUse) -> bool {
        if self.resource != later.resource {
            return false;
        }
        match (self.kind, later.kind) {
            (UseKind::Create, UseKind::Create) => false,
            (UseKind::Create, _) => true,
            (_, UseKind::Create) => false,
            (a, b) => self.point == later.point && a < b,
        }
    }
}

/// The order features build in: a stable topological order of `features` (name and uses, in
/// the order they were added) by their [`ResourceUse`]s. Two features are ordered only when
/// they use the same resource at the same point with different [`UseKind`]s, or one creates a
/// resource the other uses; otherwise the earlier-added one stays first. Uses that contradict
/// each other are an error naming the features and the resources.
pub fn order_features(features: &[(&str, &[ResourceUse])]) -> Result<Vec<usize>, RenderError> {
    let n = features.len();
    let mut after: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indegree = vec![0usize; n];
    let mut why: Vec<(usize, usize, ResourceUse)> = Vec::new();
    for (a, (_, a_uses)) in features.iter().enumerate() {
        for (b, (_, b_uses)) in features.iter().enumerate() {
            if a == b {
                continue;
            }
            let first = a_uses
                .iter()
                .find(|ua| b_uses.iter().any(|ub| ua.precedes(ub)));
            if let Some(use_) = first {
                after[a].push(b);
                indegree[b] += 1;
                why.push((a, b, *use_));
            }
        }
    }
    let mut order = Vec::with_capacity(n);
    let mut done = vec![false; n];
    while order.len() < n {
        // The earliest-added feature nothing still has to precede.
        let Some(next) = (0..n).find(|&i| !done[i] && indegree[i] == 0) else {
            let stuck: Vec<String> = why
                .iter()
                .filter(|(a, b, _)| !done[*a] && !done[*b])
                .map(|(a, b, u)| {
                    let at = if u.kind == UseKind::Create {
                        "created".to_string()
                    } else {
                        format!("at {}", u.point.name())
                    };
                    format!(
                        "{} before {} ({} {at})",
                        features[*a].0, features[*b].0, u.resource
                    )
                })
                .collect();
            return Err(RenderError::FeatureOrder(stuck.join(", ")));
        };
        done[next] = true;
        order.push(next);
        for &b in &after[next] {
            indegree[b] -= 1;
        }
    }
    Ok(order)
}

/// Frames a view may go undrawn before the renderer and every feature free what they keep for
/// it ([`RenderFeature::forget_view`], REND-46). The same as the graph pool keeps an unused
/// transient or history ([`crate::graph::POOL_KEEP_FRAMES`]), so a gone view's own state and
/// its graph histories go together. A view drawn round-robin at least once every this many
/// frames (a cube capture's six faces one a frame, two split-screen views alternating) keeps
/// its state and history.
pub const VIEW_KEEP_FRAMES: u64 = crate::graph::POOL_KEEP_FRAMES;

/// A renderer plug-in. Only [`RenderFeature::name`] and [`RenderFeature::build`] are required.
pub trait RenderFeature: Send {
    /// Unique, dotted: `renderer.deferred`, `geometry.culling`.
    fn name(&self) -> &'static str;

    /// Render scale for `view` this frame, in (0, 1], asked before [`RenderFeature::jitter`].
    /// The first enabled feature that answers sets the view's render size; no answer means
    /// native. Never asked for shadow views.
    fn render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        None
    }

    /// The largest render scale `view` may take while this feature sets it, in (0, 1], asked
    /// with [`RenderFeature::render_scale`] (same feature, same frame). Render-size textures
    /// are allocated at that scale ([`View::render_desc`]) and the frame draws in a rectangle
    /// of them, so a scale that changes every frame (dynamic resolution) allocates nothing. No
    /// answer allocates at this frame's render size.
    fn max_render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        None
    }

    /// True while the feature reads [`PrepareContext::gpu_frame`] (dynamic resolution): the
    /// renderer then stamps the start and end of every frame's submission. Asked once a frame.
    fn wants_gpu_frame_time(&self) -> bool {
        false
    }

    /// Fixed pipelines the feature did not make through [`crate::deferred::create_pipeline`]
    /// in its `register` or `prepare`, such as ones made before it was added, that count toward
    /// [`crate::Renderer::ready`] as its own (REND-47): the materials feature's pinned
    /// fallbacks. Asked each frame and by `ready`. While one is `Pending` the feature is held;
    /// one that `Failed` is the feature's own to report, not the frame's error.
    fn pipelines(&self) -> Vec<euc_rhi::PipelineHandle> {
        Vec::new()
    }

    /// Whether the feature is drawing with pipelines it is replacing, until the replacements
    /// settle (the #908 review's G2): the deferred and lighting features after the shading-model
    /// table changes. It never holds the feature, but [`crate::Renderer::settled`] waits for it,
    /// so a page's first shown frame has the table the native one has.
    fn rebuilding(&self) -> bool {
        false
    }

    /// Once, when added: create pipelines and persistent resources.
    fn register(&mut self, _ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        Ok(())
    }

    /// Copies what the feature needs from the ECS world into owned records in `out`, its slot
    /// of the frame's [`RenderWorld`]. The only hook that sees the `World`: `prepare` and
    /// `build` read the records back from their context.
    fn extract(&mut self, _world: &euc_ecs::World, _out: &mut RenderWorld) {}

    /// The extraction hook before REND-03, which wrote into the GPU scene. Runs after
    /// [`RenderFeature::extract`]; kept for one release.
    #[deprecated(note = "extract into the RenderWorld with `extract` and read it in `prepare`")]
    fn extract_to_scene(&mut self, _world: &euc_ecs::World, _scene: &mut GpuScene) {}

    /// Once per frame, before the GPU scene upload: changes scene instances to match the render
    /// world, such as spawning what extract found, so they draw this frame.
    fn update_scene(&mut self, _scene: &mut GpuScene, _render_world: &RenderWorld) {}

    /// Once per frame, before [`Self::prepare`]: views this feature adds to the frame, such as
    /// the faces of a cube it renders (lighting's run-time reflection captures, LGT-24).
    /// `views` are the caller's; what is pushed to `out` renders before them in the same frame
    /// and every feature sees it as any other view, in [`PrepareContext::views`] too.
    fn extra_views(&mut self, _views: &[View], _frame: u64, _out: &mut Vec<View>) {}

    /// A view the renderer drew is gone: no frame has drawn it for [`VIEW_KEEP_FRAMES`]
    /// frames (REND-46). Destroy what the feature keeps for `view` (its uniforms, targets and
    /// histories) and forget it; if the view is drawn again later it is new. Called once per
    /// gone view, before this frame's [`Self::prepare`], on every feature, enabled or not, so
    /// a feature may get a view it never saw. A feature that keys nothing by view need not
    /// answer.
    fn forget_view(&mut self, _device: &Device, _view: ViewId) {}

    /// The renderer is being dropped (REND-52): destroy every GPU resource the feature made
    /// and still holds (its buffers, textures, views, samplers and bind groups). Called once,
    /// on every feature, enabled or not, after [`Self::forget_view`] for each view the renderer
    /// still knew. The feature is not used again. A feature that holds no GPU resource need not
    /// answer.
    fn destroy(&mut self, _device: &Device) {}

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

    /// The resources this feature's passes share with other features, per insertion point, so
    /// the renderer can order it among them ([`order_features`]). Asked once, when it is added.
    /// Resources only this feature touches need not be listed.
    fn uses(&self) -> Vec<ResourceUse> {
        Vec::new()
    }

    /// Features this one replaces; they are removed when it is added.
    fn replaces(&self) -> &'static [&'static str] {
        &[]
    }

    /// Counters for tests and overlays, such as culling results.
    fn counters(&self) -> Vec<(&'static str, u64)> {
        Vec::new()
    }

    /// True when [`Self::counters`] go into every [`crate::FrameReport`] as rows named
    /// `<feature>.<counter>` ([`crate::CounterRow`]), read after the feature's `prepare`.
    /// Off by default: a feature whose counters are budget rows turns it on (REND-45).
    fn reports_counters(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InsertionPoint::{Lighting, Post};
    use UseKind::{Fallback, Modify, Read, Write};

    fn order(features: &[(&str, &[ResourceUse])]) -> Vec<String> {
        order_features(features)
            .unwrap()
            .into_iter()
            .map(|i| features[i].0.to_string())
            .collect()
    }

    #[test]
    fn features_order_by_their_uses_whatever_order_they_were_added_in() {
        let fallback = [
            ResourceUse::new(Lighting, "hdr", Fallback),
            ResourceUse::new(Post, "hdr", Read),
            ResourceUse::new(Post, "out", Fallback),
        ];
        let lighting = [ResourceUse::new(Lighting, "hdr", Write)];
        let sky = [ResourceUse::new(Lighting, "hdr", Modify)];
        let post = [
            ResourceUse::new(Post, "hdr", Read),
            ResourceUse::new(Post, "out", Write),
        ];
        let loner: [ResourceUse; 0] = [];
        let right: Vec<(&str, &[ResourceUse])> = vec![
            ("deferred", &fallback),
            ("lighting", &lighting),
            ("sky", &sky),
            ("post", &post),
        ];
        assert_eq!(order(&right), ["deferred", "lighting", "sky", "post"]);
        // In any order they are added, the fallback builds before lighting, lighting before the
        // sky over it, and the fallback tonemap before post. Post shares nothing with lighting
        // or the sky at one point, so it may build on either side of them.
        let check = |features: Vec<(&str, &[ResourceUse])>| {
            let got = order(&features);
            let at = |name: &str| got.iter().position(|n| n == name).unwrap();
            assert!(at("deferred") < at("lighting"), "{got:?}");
            assert!(at("lighting") < at("sky"), "{got:?}");
            assert!(at("deferred") < at("post"), "{got:?}");
            got
        };
        let mut wrong = right.clone();
        wrong.reverse();
        check(wrong);
        check(vec![right[2], right[3], right[0], right[1]]);
        check(vec![right[1], right[2], right[3], right[0]]);
        // A feature that shares nothing keeps its place.
        let got = check(vec![
            ("loner", &loner[..]),
            right[3],
            right[2],
            right[1],
            right[0],
        ]);
        assert_eq!(got[0], "loner");
        // A feature that creates a resource builds before every use of it, at any point.
        let maker = [ResourceUse::creates("hdr")];
        let late_user = [ResourceUse::new(
            InsertionPoint::Translucency,
            "hdr",
            Modify,
        )];
        let made: Vec<(&str, &[ResourceUse])> = vec![("user", &late_user), ("maker", &maker)];
        assert_eq!(order(&made), ["maker", "user"]);
        // The same resource at different points does not order anything.
        let early = [ResourceUse::new(InsertionPoint::PreDepth, "hdr", Write)];
        let late = [ResourceUse::new(Post, "hdr", Read)];
        let apart: Vec<(&str, &[ResourceUse])> = vec![("late", &late), ("early", &early)];
        assert_eq!(order(&apart), ["late", "early"]);
    }

    #[test]
    fn contradicting_uses_are_an_error() {
        let a = [
            ResourceUse::new(Lighting, "x", Write),
            ResourceUse::new(Lighting, "y", Read),
        ];
        let b = [
            ResourceUse::new(Lighting, "x", Read),
            ResourceUse::new(Lighting, "y", Write),
        ];
        let err = order_features(&[("a", &a), ("b", &b)]).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("a before b (x at lighting)"), "{text}");
        assert!(text.contains("b before a (y at lighting)"), "{text}");
    }
}
