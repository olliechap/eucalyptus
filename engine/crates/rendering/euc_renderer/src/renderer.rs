//! The renderer: owns the GPU scene, the features and the per-frame graph.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_math::{Quat, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, Buffer, BufferDesc,
    BufferUsage, Device, Format, PipelineHandle, PipelineStatus, QueueKind, ShaderLibrary,
    ShaderStages, Texture, TextureData, TextureState,
};

use crate::deferred::{DebugView, DeferredFeature, DirectDrawFeature, SpriteFeature, OUTPUT};
use crate::feature::{
    order_features, BuildContext, GpuFrameTime, PrepareContext, QualityTier, RenderFeature,
    ResourceUse, UseKind, VIEW_KEEP_FRAMES,
};
use crate::graph::{
    AliasReport, CompileOptions, GraphCache, GraphCacheStats, GraphTextureDesc, PassTimer,
    PendingPassTimings, RenderGraph, ResourcePool,
};
use crate::math::Mat4;
use crate::render_world::RenderWorld;
use crate::scene::{GpuScene, SceneStats};
use crate::settings::{self, RendererSettings};
use crate::translucency::{TranslucencyFeature, TranslucentQueue};
use crate::view::{scaled_size, Projection, View, ViewId, ViewKind, ViewTarget, ViewUniforms};
use crate::visbuffer::VisBufferFeature;
use crate::{FrameContext, RenderError};

/// Distance from the scene origin at which the renderer rebases to the main camera.
pub const REBASE_DISTANCE_M: f64 = 2048.0;

/// Which frame layout draws the game (`r.pipeline`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PipelineKind {
    /// Sprites only.
    Forward2d,
    /// G-buffer, lighting, tonemap.
    #[default]
    Deferred,
    /// The deferred frame with its opaque G-buffer resolved from a visibility buffer
    /// ([`crate::VisBufferFeature`]); the deferred raster where the device cannot run it.
    VisBuffer,
}

impl PipelineKind {
    /// Parses an `r.pipeline` value. `forward3d` is not built yet and gives
    /// [`PipelineKind::Deferred`].
    pub fn parse(value: &str) -> Self {
        match value {
            "forward2d" => PipelineKind::Forward2d,
            "visbuffer" => PipelineKind::VisBuffer,
            _ => PipelineKind::Deferred,
        }
    }

    /// The features this pipeline starts with.
    fn features(self) -> Vec<Box<dyn RenderFeature>> {
        match self {
            PipelineKind::Forward2d => vec![Box::new(SpriteFeature::new())],
            PipelineKind::Deferred => vec![
                Box::new(DirectDrawFeature::new()),
                Box::new(DeferredFeature::new()),
                Box::new(TranslucencyFeature::new()),
            ],
            PipelineKind::VisBuffer => vec![
                Box::new(DirectDrawFeature::new()),
                Box::new(DeferredFeature::new()),
                Box::new(VisBufferFeature::new()),
                Box::new(TranslucencyFeature::new()),
            ],
        }
    }
}

/// How to make a renderer.
#[derive(Clone, Copy, Debug)]
pub struct RendererDesc {
    pub settings: RendererSettings,
    /// Format of each view's [`OUTPUT`].
    pub output_format: Format,
}

impl Default for RendererDesc {
    fn default() -> Self {
        Self {
            settings: RendererSettings::default(),
            output_format: Format::Rgba8UnormSrgb,
        }
    }
}

/// One frame's input.
#[derive(Clone, Debug, Default)]
pub struct FrameInput<'a> {
    pub views: &'a [View],
    /// Seconds since start, passed to shaders.
    pub time: f32,
}

/// What a frame did.
#[derive(Clone, Debug, Default)]
pub struct FrameReport {
    pub frame: u64,
    /// Executed passes, in order, with view prefixes (`view0/renderer.gbuffer`).
    pub passes: Vec<String>,
    /// Passes culled because nothing used their output.
    pub culled: Vec<String>,
    pub barriers: usize,
    /// What aliasing saved: the compiled schedule's report, shared with it (REND-53).
    pub alias: Arc<AliasReport>,
    pub scene: SceneStats,
    /// Submission serial of the frame's command lists.
    pub serial: u64,
    /// Command lists the frame was recorded into: more than one with `r.graph.parallel_record`.
    pub command_lists: usize,
    /// Indirect draws the frame asked for, at most ([`euc_rhi::EncoderStats::indirect_draws`]).
    /// A browser pays for each, empty or not (REND-61).
    pub indirect_draws: u32,
    /// Translucency queue items no pass drew (REND-14): submitted by a feature that builds after
    /// the queue is drawn, or in a view that draws no queue, such as a shadow view.
    pub translucent_late: u64,
    /// The RHI staging ring after the frame ended: what it uploaded and holds (RHI-06).
    pub staging: euc_rhi::StagingStats,
    /// The counters of every enabled feature that reports them
    /// ([`RenderFeature::reports_counters`]), after its `prepare`, in build order: the virtual
    /// texture feature's `vt.*` rows (REND-45), named as the budget rows name them.
    pub counters: Vec<CounterRow>,
    /// Features left out of this frame whole because a pipeline of theirs is still `Pending`
    /// (on a page, until a later poll; RHI-34), with the features that read what they create,
    /// in build order (REND-47). Empty natively and once [`Renderer::ready`]. Material
    /// pipelines are not here: their draws keep the per-domain fallbacks (`fallback_draws`).
    pub pending_features: Vec<&'static str>,
    /// Features that drew this frame with pipelines they are replacing
    /// ([`RenderFeature::rebuilding`]), in build order (the #908 review's H1). They are not held,
    /// but [`Renderer::settled`] waits for them.
    pub rebuilding_features: Vec<&'static str>,
    /// Validation records the frame's command lists wrote to the device's log, summed from
    /// their [`euc_rhi::EncoderStats::validation_errors`] (REND-54); 0 for a correct frame.
    pub validation_records: u32,
}

impl FrameReport {
    /// The value of the counter row named `name` (`vt.fallback_frames`), when a feature reported it.
    pub fn counter(&self, name: &str) -> Option<u64> {
        self.counters.iter().find(|r| r.is(name)).map(|r| r.value)
    }
}

/// One feature counter in a [`FrameReport`]: `<feature>.<counter>`, such as
/// `vt.page_latency_frames`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterRow {
    pub feature: &'static str,
    pub counter: &'static str,
    pub value: u64,
}

impl CounterRow {
    /// The row's name: the feature's name, a dot and the counter's.
    pub fn name(&self) -> String {
        format!("{}.{}", self.feature, self.counter)
    }

    /// Whether the row is named `name`, without allocating.
    pub fn is(&self, name: &str) -> bool {
        name.strip_prefix(self.feature)
            .and_then(|rest| rest.strip_prefix('.'))
            .is_some_and(|rest| rest == self.counter)
    }
}

struct FeatureSlot {
    feature: Box<dyn RenderFeature>,
    enabled: bool,
    uses: Vec<ResourceUse>,
    /// The pipelines the feature made through [`crate::deferred::create_pipeline`] in its
    /// `register` and `prepare` (REND-47).
    pipelines: Vec<PipelineHandle>,
    /// Left out of this frame: a pipeline of its own is `Pending`, or it reads what such a
    /// feature creates. Set after `prepare`.
    held: bool,
}

impl FeatureSlot {
    /// Builds into this frame's graph: enabled and not held back.
    fn live(&self) -> bool {
        self.enabled && !self.held
    }

    /// Adds `handles` to the feature's pipelines, once each.
    fn record(&mut self, handles: Vec<PipelineHandle>) {
        for handle in handles {
            if !self.pipelines.contains(&handle) {
                self.pipelines.push(handle);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Camera {
    position: WorldPos,
    rotation: Quat,
    projection: Projection,
    size: (u32, u32),
    /// The render size the view was drawn at.
    render: [u32; 2],
}

/// The renderer.
pub struct Renderer {
    device: Device,
    shaders: ShaderLibrary,
    scene: GpuScene,
    /// The scene origin when something else owns it ([`Renderer::set_origin`]).
    external_origin: Option<WorldPos>,
    render_world: RenderWorld,
    features: Vec<FeatureSlot>,
    /// The view being built's translucency queue, emptied before each view (REND-14).
    translucent: TranslucentQueue,
    pool: ResourcePool,
    view_layout: BindGroupLayout,
    view_buffers: HashMap<ViewId, Buffer>,
    previous_cameras: HashMap<ViewId, Camera>,
    outputs: HashMap<ViewId, Texture>,
    /// The frame each view was last drawn in; a view not drawn for [`VIEW_KEEP_FRAMES`] frames
    /// is forgotten (REND-46).
    view_frames: HashMap<ViewId, u64>,
    settings: RendererSettings,
    output_format: Format,
    frame: u64,
    last_graph: Option<String>,
    last_report: FrameReport,
    jobs: Option<Arc<JobSystem>>,
    /// Time every pass ([`Renderer::set_pass_timing`]); the GPU timings view times them too.
    pass_timing: bool,
    /// Frames whose pass timings are still on the GPU, oldest first, with their frame number.
    timings_pending: VecDeque<(u64, PendingPassTimings)>,
    /// The pass timer's pool and its slot count, kept across frames.
    timings_pool: Option<(euc_rhi::TimestampPool, u32)>,
    /// The last frame whose timings came back, and its passes' GPU milliseconds.
    pass_timings: Option<(u64, Vec<(String, f64)>)>,
    /// The last frame [`Renderer::wait_pass_timings`] returned, which it does not return again
    /// (REND-52).
    pass_timings_waited: Option<u64>,
    /// Stamp every frame's start and end ([`Renderer::set_frame_timing`]).
    frame_timing: bool,
    /// Two slots, the frame's first and last stamp, kept across frames.
    frame_timer_pool: Option<euc_rhi::TimestampPool>,
    /// Frames whose start and end stamps are still on the GPU, oldest first.
    frame_timings_pending: VecDeque<(u64, euc_rhi::TimestampReadback)>,
    /// The newest frame whose whole-frame GPU time came back.
    gpu_frame: Option<GpuFrameTime>,
    /// Per-frame lists kept from frame to frame (REND-30).
    scratch: FrameScratch,
    /// The last frame's compiled schedule, reused while the graph keeps its shape (REND-11).
    graph_cache: GraphCache,
    /// On a page, until a frame holds nothing and leaves nothing pending: the next frame may
    /// still hold a feature that makes pipelines in its first `prepare` or `build`
    /// ([`Renderer::settled`], REND-47). Natively never.
    unproven: bool,
}

/// What [`Renderer::render`] fills every frame and keeps for the next, so a steady frame reuses
/// it instead of allocating (REND-30).
#[derive(Default)]
struct FrameScratch {
    /// The views and their uniform buffers, as executors see them.
    context: FrameContext,
    /// Enabled features' names, and the resources they create, for [`BuildContext`].
    names: Vec<&'static str>,
    created: Vec<&'static str>,
    /// Resources the live features read, kept likewise.
    read: Vec<&'static str>,
    /// A graph name being looked up.
    name: String,
    /// The frame's views: those features add, then the caller's (LGT-24).
    input: Vec<View>,
    /// Views gone this frame (REND-46).
    gone: Vec<ViewId>,
    /// The report the next frame fills: the one before [`Renderer::last_report`] (REND-56).
    /// `None` until a second frame, so taking the scratch makes no report.
    report: Option<FrameReport>,
    /// A view's uniform bytes, while they are written (REND-56).
    bytes: Vec<u8>,
}

/// Sets `kept` to `names`, reusing its strings: no allocation once the names repeat (REND-56).
fn fill_names<'a>(kept: &mut Vec<String>, names: impl IntoIterator<Item = &'a str>) {
    let mut len = 0;
    for name in names {
        match kept.get_mut(len) {
            Some(kept) => {
                kept.clear();
                kept.push_str(name);
            }
            None => kept.push(name.to_owned()),
        }
        len += 1;
    }
    kept.truncate(len);
}

/// The milliseconds from `start` to `end` ticks: the ticks are subtracted as integers first,
/// since a tick count past 2^53 is not exact as an `f64` (REND-52).
pub(crate) fn ticks_to_ms(start: u64, end: u64, period_ns: f64) -> f64 {
    end.saturating_sub(start) as f64 * period_ns / 1.0e6
}

/// Frames of pass timings in flight at most; an older frame's are dropped unread.
const TIMINGS_IN_FLIGHT: usize = 4;

impl Drop for Renderer {
    /// Frees every GPU resource the renderer made (REND-52), so renderers built and dropped on
    /// one device leave it as it was: each feature forgets every view and then destroys its
    /// own resources ([`RenderFeature::forget_view`], [`RenderFeature::destroy`]), then the view
    /// uniforms and the timer pools go. The graph pool and the GPU scene free theirs as they
    /// drop. Timings still on their way back drop with their own copy.
    fn drop(&mut self) {
        let device = self.device.clone();
        let mut views: Vec<ViewId> = self.view_frames.keys().copied().collect();
        views.sort_unstable();
        for slot in &mut self.features {
            for &view in &views {
                slot.feature.forget_view(&device, view);
            }
            slot.feature.destroy(&device);
        }
        let mut buffers: Vec<(ViewId, Buffer)> = self.view_buffers.drain().collect();
        buffers.sort_unstable_by_key(|(id, _)| *id);
        for (_, buffer) in buffers {
            device.destroy_buffer(buffer);
        }
        self.outputs.clear();
        if let Some((pool, _)) = self.timings_pool.take() {
            self.device.destroy_timestamp_pool(pool);
        }
        if let Some(pool) = self.frame_timer_pool.take() {
            self.device.destroy_timestamp_pool(pool);
        }
    }
}

impl Renderer {
    /// A renderer with the features of `desc.settings.pipeline`.
    pub fn new(device: &Device, desc: RendererDesc) -> Result<Self, RenderError> {
        let view_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "renderer.view",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::ALL,
                BindingType::UniformBuffer,
            )],
        ))?;
        let mut renderer = Self {
            device: device.clone(),
            shaders: ShaderLibrary::new(),
            scene: GpuScene::new(device, desc.settings.max_instances)?,
            external_origin: None,
            render_world: RenderWorld::new(),
            features: Vec::new(),
            translucent: TranslucentQueue::new(),
            pool: ResourcePool::new(),
            view_layout,
            view_buffers: HashMap::new(),
            previous_cameras: HashMap::new(),
            outputs: HashMap::new(),
            view_frames: HashMap::new(),
            settings: desc.settings,
            output_format: desc.output_format,
            frame: 0,
            last_graph: None,
            pass_timing: false,
            timings_pending: VecDeque::new(),
            timings_pool: None,
            pass_timings: None,
            pass_timings_waited: None,
            frame_timing: false,
            frame_timer_pool: None,
            frame_timings_pending: VecDeque::new(),
            gpu_frame: None,
            last_report: FrameReport::default(),
            jobs: None,
            scratch: FrameScratch::default(),
            graph_cache: GraphCache::new(),
            unproven: !device.waits_block(),
        };
        renderer
            .scene
            .set_compact_static(desc.settings.compact_static);
        for feature in desc.settings.pipeline.features() {
            renderer.add_feature(feature)?;
        }
        Ok(renderer)
    }

    /// Records passes on `jobs` from now on, while `r.graph.parallel_record` is on and the pool
    /// has workers; `None` records on the calling thread. Usually the kernel's pool.
    pub fn set_jobs(&mut self, jobs: Option<Arc<JobSystem>>) {
        self.jobs = jobs;
    }

    /// A renderer on a new headless device, for tests and captures.
    pub fn headless(desc: RendererDesc) -> Result<Self, RenderError> {
        let device = Device::headless()?;
        Self::new(&device, desc)
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    /// Hands the scene origin to the caller, or takes it back with `None`.
    ///
    /// By default the renderer keeps the origin near the main camera by itself
    /// (`REBASE_DISTANCE_M`). A game with a streaming world has one local origin for
    /// everything that works in `f32`, owned by world partition's origin policy: it passes
    /// each `OriginShift`'s new origin here, and the scene is rebased to it at the start of the
    /// next [`Renderer::render`], so the frame extracted after a shift is drawn in the new
    /// frame. While an origin is set the renderer never moves it. A non-finite origin is
    /// ignored.
    pub fn set_origin(&mut self, origin: Option<WorldPos>) {
        self.external_origin =
            origin.filter(|o| o.0.x.is_finite() && o.0.y.is_finite() && o.0.z.is_finite());
    }

    /// The origin set by [`Renderer::set_origin`], if any. The origin in use is
    /// [`GpuScene::origin`].
    pub fn external_origin(&self) -> Option<WorldPos> {
        self.external_origin
    }

    pub fn scene(&self) -> &GpuScene {
        &self.scene
    }

    pub fn scene_mut(&mut self) -> &mut GpuScene {
        &mut self.scene
    }

    /// The shader library features compile from.
    pub fn shaders(&self) -> &ShaderLibrary {
        &self.shaders
    }

    pub fn output_format(&self) -> Format {
        self.output_format
    }

    pub fn settings(&self) -> RendererSettings {
        self.settings
    }

    /// The paper white features draw UI white at, in nits: `r.post.paper_white` on a float
    /// (scRGB) output, `None` on an SDR one.
    pub fn paper_white_nits(&self) -> Option<f32> {
        matches!(
            self.output_format.class(),
            euc_rhi::FormatClass::Float16 | euc_rhi::FormatClass::Float32
        )
        .then_some(self.settings.paper_white_nits as f32)
    }

    /// Registers a feature, removing the ones it [`RenderFeature::replaces`], and orders the
    /// features by their [`RenderFeature::uses`] ([`crate::order_features`]), so the order
    /// they are added in does not matter. Uses that contradict another feature's are a
    /// [`RenderError::FeatureOrder`], and nothing changes.
    pub fn add_feature(&mut self, mut feature: Box<dyn RenderFeature>) -> Result<(), RenderError> {
        if self
            .features
            .iter()
            .any(|slot| slot.feature.name() == feature.name())
        {
            return Err(RenderError::DuplicateFeature(feature.name().to_string()));
        }
        let replaced = feature.replaces();
        let uses = feature.uses();
        let kept: Vec<&FeatureSlot> = self
            .features
            .iter()
            .filter(|slot| !replaced.contains(&slot.feature.name()))
            .collect();
        let mut table: Vec<(&str, &[ResourceUse])> = kept
            .iter()
            .map(|slot| (slot.feature.name(), slot.uses.as_slice()))
            .collect();
        table.push((feature.name(), uses.as_slice()));
        order_features(&table)?;
        let paper_white_nits = self.paper_white_nits();
        let mut ctx = PrepareContext {
            device: &self.device,
            shaders: &self.shaders,
            scene: &mut self.scene,
            render_world: &self.render_world,
            view_layout: self.view_layout,
            output_format: self.output_format,
            paper_white_nits,
            debug_view: self.settings.debug_view,
            views: &[],
            frame: self.frame,
            gpu_frame: None,
        };
        // On a page its pipelines may be `Pending`: recorded, and the frame holds it until
        // they settle (REND-47).
        let (registered, pipelines) =
            crate::deferred::recording_pipelines(|| feature.register(&mut ctx));
        registered?;
        self.features
            .retain(|slot| !replaced.contains(&slot.feature.name()));
        self.features.push(FeatureSlot {
            feature,
            enabled: true,
            uses,
            pipelines: Vec::new(),
            held: false,
        });
        if let Some(slot) = self.features.last_mut() {
            slot.record(pipelines);
        }
        let table: Vec<(&str, &[ResourceUse])> = self
            .features
            .iter()
            .map(|slot| (slot.feature.name(), slot.uses.as_slice()))
            .collect();
        let order = order_features(&table)?;
        let mut slots: Vec<Option<FeatureSlot>> = self.features.drain(..).map(Some).collect();
        self.features = order.into_iter().filter_map(|i| slots[i].take()).collect();
        Ok(())
    }

    /// Whether every enabled feature's pipelines have settled (REND-47): always natively, where
    /// a pipeline is `Ready` when made. On a page a pipeline is `Pending` until a later
    /// [`Device::poll`] (RHI-34), and a caller draws and presents its first 3D frame only once
    /// this is true, so a page never shows a partial frame. A pipeline that settled `Failed` is
    /// the error the next [`Self::render`] returns.
    pub fn ready(&self) -> bool {
        self.pending_features().is_empty()
    }

    /// Whether a frame has been whole (REND-47): on a page, a frame has run that held no
    /// feature, left no pipeline pending and had no feature [`RenderFeature::rebuilding`]. A
    /// feature that makes a pipeline in its first `prepare` or `build` is unknown to [`Self::ready`] until that frame, so a page's caller draws off
    /// screen until this is true, and shows only frames after it. It stays true: a feature
    /// pending later is held whole while frames go on (Q6). Natively always true.
    pub fn settled(&self) -> bool {
        !self.unproven
    }

    /// The enabled features with a pipeline still `Pending`, in build order (REND-47): what a
    /// renderer that is not [`Self::ready`] waits for, nameable before any frame runs. Its own
    /// recorded pipelines and those its [`RenderFeature::pipelines`] names count.
    pub fn pending_features(&self) -> Vec<&'static str> {
        let cache = self.device.pipeline_cache();
        let pending = |handle: PipelineHandle| {
            !cache.released(handle) && cache.status(handle) == PipelineStatus::Pending
        };
        self.features
            .iter()
            .filter(|slot| slot.enabled)
            .filter(|slot| {
                slot.pipelines.iter().any(|&h| pending(h))
                    || slot.feature.pipelines().into_iter().any(pending)
            })
            .map(|slot| slot.feature.name())
            .collect()
    }

    /// Holds back every enabled feature with a pipeline still `Pending`, and every feature that
    /// reads what a held one creates, so a frame leaves a feature out whole, never pass by
    /// pass (REND-47). A pipeline that has `Failed` is an error, as when it was made.
    fn hold_pending(&mut self) -> Result<(), RenderError> {
        let cache = self.device.pipeline_cache();
        for slot in &mut self.features {
            slot.held = false;
            // A pipeline the feature gave back (a rebuild after a setting) is no longer its own.
            slot.pipelines.retain(|&handle| !cache.released(handle));
            if !slot.enabled {
                continue;
            }
            // The pipelines it names hold it while pending; one that failed is its owner's to
            // report (the materials runtime refuses a stage whose fallback fails).
            slot.held = slot.feature.pipelines().into_iter().any(|handle| {
                !cache.released(handle) && cache.status(handle) == PipelineStatus::Pending
            });
            for &handle in &slot.pipelines {
                match cache.status(handle) {
                    PipelineStatus::Ready => {}
                    PipelineStatus::Pending => slot.held = true,
                    PipelineStatus::Failed => {
                        return Err(crate::deferred::failed(
                            slot.feature.name(),
                            cache.error(handle),
                        ));
                    }
                }
            }
        }
        // A resource only held features create does not exist this frame: its readers are
        // held too, until nothing changes.
        loop {
            let created_live = |resource: &str, slots: &[FeatureSlot]| {
                slots.iter().filter(|slot| slot.live()).any(|slot| {
                    slot.uses
                        .iter()
                        .any(|u| u.kind == UseKind::Create && u.resource == resource)
                })
            };
            let created_held = |resource: &str, slots: &[FeatureSlot]| {
                slots
                    .iter()
                    .filter(|slot| slot.enabled && slot.held)
                    .any(|slot| {
                        slot.uses
                            .iter()
                            .any(|u| u.kind == UseKind::Create && u.resource == resource)
                    })
            };
            let newly: Vec<usize> = self
                .features
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.live())
                .filter(|(_, slot)| {
                    slot.uses.iter().any(|u| {
                        u.kind != UseKind::Create
                            && created_held(u.resource, &self.features)
                            && !created_live(u.resource, &self.features)
                    })
                })
                .map(|(i, _)| i)
                .collect();
            if newly.is_empty() {
                return Ok(());
            }
            for i in newly {
                self.features[i].held = true;
            }
        }
    }

    /// Removes a feature by name. Returns false when there was none.
    pub fn remove_feature(&mut self, name: &str) -> bool {
        let before = self.features.len();
        self.features.retain(|slot| slot.feature.name() != name);
        before != self.features.len()
    }

    /// Turns a feature on or off without removing it.
    pub fn set_feature_enabled(&mut self, name: &str, enabled: bool) -> bool {
        match self
            .features
            .iter_mut()
            .find(|slot| slot.feature.name() == name)
        {
            Some(slot) => {
                slot.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Feature names with whether each is enabled, in build order: ordered by their
    /// [`RenderFeature::uses`], else in the order they were added.
    pub fn features(&self) -> Vec<(&'static str, bool)> {
        self.features
            .iter()
            .map(|slot| (slot.feature.name(), slot.enabled))
            .collect()
    }

    /// A feature's counters ([`RenderFeature::counters`]).
    pub fn feature_counters(&self, name: &str) -> Vec<(&'static str, u64)> {
        self.features
            .iter()
            .find(|slot| slot.feature.name() == name)
            .map(|slot| slot.feature.counters())
            .unwrap_or_default()
    }

    pub fn set_debug_view(&mut self, view: DebugView) {
        self.settings.debug_view = view;
    }

    pub fn debug_view(&self) -> DebugView {
        self.settings.debug_view
    }

    /// Times every graph pass on the GPU from the next frame on, on adapters with timestamps
    /// inside encoders. Timings come back a few frames later without blocking
    /// ([`Renderer::pass_timings`]); while timing, a frame records into one command list. The
    /// GPU timings debug view times passes whether this is on or not.
    pub fn set_pass_timing(&mut self, on: bool) {
        self.pass_timing = on;
    }

    /// Whether the next frame's passes are timed: [`Renderer::set_pass_timing`] or the GPU
    /// timings view, on an adapter that can.
    pub fn timing_passes(&self) -> bool {
        (self.pass_timing || self.settings.debug_view == DebugView::GpuTimings)
            && self.device.caps().timestamps_in_encoders
    }

    /// The newest frame whose pass timings have come back, with each executed pass's GPU
    /// milliseconds in recording order (names as in [`FrameReport::passes`]).
    pub fn pass_timings(&self) -> Option<(u64, &[(String, f64)])> {
        self.pass_timings
            .as_ref()
            .map(|(frame, passes)| (*frame, passes.as_slice()))
    }

    /// Waits for every frame's timings still on the GPU and returns the newest, once: `None`
    /// when no frame has landed since the last call returned one, so a tool that renders and
    /// waits frame by frame counts each frame once (REND-52). For tools and tests; a frame
    /// loop reads [`Renderer::pass_timings`] instead.
    pub fn wait_pass_timings(&mut self) -> Option<(u64, &[(String, f64)])> {
        if !self.timings_pending.is_empty() {
            let _ = self.device.wait_idle();
            self.take_pass_timings();
        }
        let frame = self.pass_timings.as_ref()?.0;
        if self.pass_timings_waited == Some(frame) {
            return None;
        }
        self.pass_timings_waited = Some(frame);
        self.pass_timings()
    }

    /// Stamps the start and end of every frame's submission from the next frame on, on
    /// adapters with timestamps inside encoders, for [`Renderer::gpu_frame_time`]. Two
    /// timestamps a frame in command lists of their own, so unlike pass timing it does not stop
    /// parallel recording. A feature turns it on for itself through
    /// [`RenderFeature::wants_gpu_frame_time`].
    pub fn set_frame_timing(&mut self, on: bool) {
        self.frame_timing = on;
    }

    /// Whether the next frame is stamped: [`Renderer::set_frame_timing`] or an enabled
    /// feature that wants the frame time, on an adapter that can.
    pub fn timing_frames(&self) -> bool {
        (self.frame_timing
            || self
                .features
                .iter()
                .any(|slot| slot.enabled && slot.feature.wants_gpu_frame_time()))
            && self.device.caps().timestamps_in_encoders
    }

    /// The newest frame whose whole-frame GPU time came back: from the first command of its
    /// submission to the last, so idle gaps inside the frame count and work outside the
    /// renderer's submission does not. Never the current frame; `None` until one lands.
    pub fn gpu_frame_time(&self) -> Option<GpuFrameTime> {
        self.gpu_frame
    }

    /// Waits for every stamped frame still on the GPU and returns the newest frame time. For
    /// tools and tests; a frame loop reads [`Renderer::gpu_frame_time`] instead.
    pub fn wait_gpu_frame_time(&mut self) -> Option<GpuFrameTime> {
        if !self.frame_timings_pending.is_empty() {
            let _ = self.device.wait_idle();
            self.take_frame_timings();
        }
        self.gpu_frame
    }

    /// Takes every landed frame's start and end stamps, oldest first, without blocking.
    fn take_frame_timings(&mut self) {
        if self.frame_timings_pending.is_empty() {
            return;
        }
        self.device.poll();
        while let Some((frame, pending)) = self.frame_timings_pending.front_mut() {
            let period_ns = pending.period_ns();
            let Some(read) = pending.try_take_ticks() else {
                break;
            };
            if let Ok(ticks) = read
                && let [start, end, ..] = ticks[..]
                && end >= start
            {
                self.gpu_frame = Some(GpuFrameTime {
                    frame: *frame,
                    gpu_ms: ticks_to_ms(start, end, period_ns),
                });
            }
            self.frame_timings_pending.pop_front();
        }
    }

    /// One command list that writes `slot` of the frame timer's pool; after the end stamp it
    /// resolves both slots and reads them in the same list, so the frame time rides in the
    /// frame's own submit (RHI-26).
    fn frame_stamp(
        &self,
        pool: euc_rhi::TimestampPool,
        slot: u32,
    ) -> (euc_rhi::CommandList, Option<euc_rhi::TimestampReadback>) {
        let mut encoder = self.device.encoder_labeled(
            QueueKind::Graphics,
            &format!(
                "renderer.frame{}.{}",
                self.frame,
                ["start", "end"][slot as usize]
            ),
        );
        encoder.write_timestamp(euc_rhi::GpuTimestamp { pool, index: slot });
        let read = (slot == 1)
            .then(|| {
                encoder.resolve_timestamps(pool, 0, 2);
                encoder.read_timestamps(pool, 0, 2).ok()
            })
            .flatten();
        (encoder.finish(), read)
    }

    /// The renderer's timestamp pool with room for `passes` passes, and its slot count. It is
    /// kept across frames, grown only when a frame has more passes, and freed when the
    /// renderer drops: reads copy the slots out, so a frame still on its way back never
    /// holds it.
    fn timing_pool(&mut self, passes: u32) -> Option<(euc_rhi::TimestampPool, u32)> {
        let slots = PassTimer::slots(passes);
        if let Some((pool, capacity)) = self.timings_pool
            && capacity >= slots
        {
            return Some((pool, capacity));
        }
        if let Some((old, _)) = self.timings_pool.take() {
            self.device.destroy_timestamp_pool(old);
        }
        let capacity = slots.next_power_of_two().min(4096);
        let pool = self.device.create_timestamp_pool(capacity).ok()?;
        self.timings_pool = Some((pool, capacity));
        Some((pool, capacity))
    }

    /// Takes every landed frame of timings, oldest first, without blocking.
    fn take_pass_timings(&mut self) {
        if self.timings_pending.is_empty() {
            return;
        }
        self.device.poll();
        while let Some((frame, pending)) = self.timings_pending.front_mut() {
            let Some(passes) = pending.try_take() else {
                break;
            };
            self.pass_timings = Some((*frame, passes));
            self.timings_pending.pop_front();
        }
    }

    /// Passes the quality tier to every feature.
    pub fn set_quality(&mut self, tier: QualityTier) {
        for slot in &mut self.features {
            slot.feature.set_quality(tier);
        }
    }

    /// Applies settings by key: the renderer's own runtime ones (`r.debug_view`,
    /// `r.graph.alias_transients`, `r.graph.validate`, `r.graph.parallel_record`,
    /// `r.graph.transient_heap_mb`, `r.scene.compact_static`) and any a
    /// feature declares. Returns the keys something used.
    pub fn apply_settings(&mut self, lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Vec<String> {
        let mut used = Vec::new();
        let read = RendererSettings::from_lookup(lookup);
        for key in [
            settings::DEBUG_VIEW,
            settings::COMPACT_STATIC,
            settings::ALIAS_TRANSIENTS,
            settings::VALIDATE_GRAPH,
            settings::PARALLEL_RECORD,
            settings::TRANSIENT_HEAP_MB,
            settings::PAPER_WHITE,
        ] {
            if lookup(key).is_some() {
                used.push(key.to_string());
            }
        }
        self.settings.debug_view = read.debug_view;
        self.settings.alias_transients = read.alias_transients;
        self.settings.compact_static = read.compact_static;
        self.scene.set_compact_static(read.compact_static);
        self.settings.validate_graph = read.validate_graph;
        self.settings.parallel_record = read.parallel_record;
        self.settings.transient_heap_mb = read.transient_heap_mb;
        self.settings.paper_white_nits = read.paper_white_nits;
        for slot in &mut self.features {
            for key in slot.feature.settings() {
                if let Some(value) = lookup(key)
                    && slot.feature.apply_setting(key, &value)
                {
                    used.push(key.to_string());
                }
            }
        }
        used
    }

    /// Copies the frame out of `world`: clears the render world and runs every enabled
    /// feature's extraction hook. Everything after this reads only the render world, so `world`
    /// may change or be dropped before [`Renderer::render`].
    pub fn extract(&mut self, world: &euc_ecs::World) {
        self.render_world.clear();
        for slot in &mut self.features {
            if slot.enabled {
                slot.feature.extract(world, &mut self.render_world);
                #[allow(deprecated)]
                slot.feature.extract_to_scene(world, &mut self.scene);
            }
        }
    }

    /// What the last [`Renderer::extract`] copied out of the ECS.
    pub fn render_world(&self) -> &RenderWorld {
        &self.render_world
    }

    /// Renders one frame of `input.views` and submits it. The report is
    /// [`Renderer::last_report`], borrowed: the renderer fills it in place each frame, so a
    /// steady frame allocates no report (REND-56). Clone it to keep it past the next frame.
    pub fn render(&mut self, input: &FrameInput<'_>) -> Result<&FrameReport, RenderError> {
        let device = self.device.clone();
        let jobs = self.jobs.clone();
        let zone = |name| jobs.as_ref().map(|jobs| jobs.zone(name));
        let prepare_zone = zone("euc.render.prepare");
        self.take_pass_timings();
        self.take_frame_timings();
        let gpu_frame = self.gpu_frame;
        for slot in &mut self.features {
            if slot.enabled {
                slot.feature
                    .update_scene(&mut self.scene, &self.render_world);
            }
        }
        // Views features add render first, then the caller's (LGT-24).
        let mut frame_views = std::mem::take(&mut self.scratch.input);
        frame_views.clear();
        for slot in &mut self.features {
            if slot.enabled {
                slot.feature
                    .extra_views(input.views, self.frame, &mut frame_views);
            }
        }
        frame_views.extend_from_slice(input.views);
        let input_views = frame_views.as_slice();
        self.forget_gone_views(input_views);
        // Keep GPU positions near the main camera: at the origin its owner chose, else by
        // the renderer's own rule.
        if let Some(origin) = self.external_origin {
            if origin != self.scene.origin() {
                self.scene.rebase(origin);
            }
        } else if let Some(main) = input_views.iter().find(|v| v.kind == ViewKind::Main)
            && main.position.distance(self.scene.origin()) > REBASE_DISTANCE_M
        {
            self.scene.rebase(main.position);
        }
        let scene_stats = self.scene.upload(&device)?;
        let scene_group = self.scene.bind_group(&device)?;
        let paper_white_nits = self.paper_white_nits();
        for slot in &mut self.features {
            if slot.enabled {
                let mut ctx = PrepareContext {
                    device: &device,
                    shaders: &self.shaders,
                    scene: &mut self.scene,
                    render_world: &self.render_world,
                    view_layout: self.view_layout,
                    output_format: self.output_format,
                    paper_white_nits,
                    debug_view: self.settings.debug_view,
                    views: input_views,
                    frame: self.frame,
                    gpu_frame,
                };
                let (prepared, pipelines) =
                    crate::deferred::recording_pipelines(|| slot.feature.prepare(&mut ctx));
                slot.record(pipelines);
                prepared?;
            }
        }
        self.hold_pending()?;
        self.scene.upload_forward_light(&device)?;

        // Render scale and then jitter from the feature that owns them (post's upscaler), then
        // view uniforms with last frame's camera for motion vectors.
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut views = std::mem::take(&mut scratch.context.views);
        views.clear();
        views.extend_from_slice(input_views);
        for view in &mut views {
            let frame = self.frame;
            (view.output_width, view.output_height) = (view.width.max(1), view.height.max(1));
            let usable = |scale: f32| scale.is_finite() && scale > 0.0;
            let mut alloc = None;
            if view.kind != ViewKind::Shadow
                && let Some((index, scale)) = self
                    .features
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, slot)| slot.live())
                    .find_map(|(i, slot)| slot.feature.render_scale(view, frame).map(|s| (i, s)))
                && usable(scale)
            {
                let output = view.output_size();
                [view.width, view.height] = scaled_size(output, scale.min(1.0));
                // Render-size targets at the largest scale this feature may pick (POST-18).
                alloc = self.features[index]
                    .feature
                    .max_render_scale(view, frame)
                    .filter(|max| usable(*max))
                    .map(|max| scaled_size(output, max.min(1.0)));
            }
            let [aw, ah] = alloc.unwrap_or([view.width, view.height]);
            (view.alloc_width, view.alloc_height) = (aw.max(view.width), ah.max(view.height));
            if let Some(jitter) = self
                .features
                .iter_mut()
                .filter(|slot| slot.live())
                .find_map(|slot| slot.feature.jitter(view, frame))
            {
                view.jitter = jitter;
            }
        }
        let origin = self.scene.origin();
        let mut view_buffers = std::mem::take(&mut scratch.context.view_buffers);
        view_buffers.clear();
        for view in &views {
            let buffer = match self.view_buffers.get(&view.id) {
                Some(buffer) => *buffer,
                None => {
                    let buffer = device.create_buffer(&BufferDesc::new(
                        format!("renderer.view{}", view.id.0),
                        ViewUniforms::SIZE,
                        BufferUsage::UNIFORM,
                    ))?;
                    self.view_buffers.insert(view.id, buffer);
                    buffer
                }
            };
            let previous = self.previous_cameras.get(&view.id).map(|camera| {
                let mut prev = view.clone();
                prev.position = camera.position;
                prev.rotation = camera.rotation;
                prev.projection = camera.projection;
                (prev.output_width, prev.output_height) = camera.size;
                prev.view_proj(origin)
            });
            let uniforms = ViewUniforms::new(
                view,
                origin,
                previous,
                self.frame,
                input.time,
                self.settings.debug_view.code(),
            );
            // Last frame's render rectangle, for render-size histories (POST-18).
            let uniforms = match self.previous_cameras.get(&view.id) {
                Some(camera) => uniforms.with_prev_viewport(camera.render),
                None => uniforms,
            };
            // Into a list kept from frame to frame (REND-56).
            let bytes = &mut scratch.bytes;
            bytes.clear();
            uniforms.write_bytes(bytes);
            device.write_buffer(buffer, 0, bytes)?;
            view_buffers.push((view.id, buffer));
        }

        drop(prepare_zone);
        // Build: every live feature adds passes for every view.
        let build_zone = zone("euc.render.build");
        let names = &mut scratch.names;
        names.clear();
        names.extend(
            self.features
                .iter()
                .filter(|slot| slot.live())
                .map(|slot| slot.feature.name()),
        );
        let names = &*names;
        let declared = |names: &mut Vec<&'static str>, kind: UseKind| {
            names.clear();
            names.extend(
                self.features
                    .iter()
                    .filter(|slot| slot.live())
                    .flat_map(|slot| slot.uses.iter())
                    .filter(|u| u.kind == kind)
                    .map(|u| u.resource),
            );
            names.sort_unstable();
            names.dedup();
        };
        let (created, read) = (&mut scratch.created, &mut scratch.read);
        declared(created, UseKind::Create);
        declared(read, UseKind::Read);
        // Last frame's lists and names, so declaring the same graph allocates none (REND-53).
        let mut graph = RenderGraph::reusing(&mut self.graph_cache);
        graph.describe_imports(&device);
        let mut translucent_late = 0;
        for view in &views {
            graph.begin_view(view.id);
            if view.kind != ViewKind::Shadow {
                let output = match view.target {
                    ViewTarget::Offscreen => graph.create_texture(
                        OUTPUT,
                        GraphTextureDesc::new(
                            view.output_width,
                            view.output_height,
                            self.output_format,
                        ),
                    ),
                    ViewTarget::Texture(texture) => {
                        graph.import_texture(OUTPUT, texture, TextureState::Undefined)
                    }
                };
                let final_state = match view.target {
                    ViewTarget::Offscreen => TextureState::CopySrc,
                    ViewTarget::Texture(_) => TextureState::Present,
                };
                graph.export_texture(output, final_state);
            }
            let paper_white_nits = self.paper_white_nits();
            let ctx = BuildContext {
                device: &device,
                shaders: &self.shaders,
                scene: &self.scene,
                render_world: &self.render_world,
                view_layout: self.view_layout,
                scene_group,
                output_format: self.output_format,
                paper_white_nits,
                debug_view: self.settings.debug_view,
                pass_timings: self
                    .pass_timings
                    .as_ref()
                    .map_or(&[], |(_, p)| p.as_slice()),
                frame: self.frame,
                features: names,
                created,
                read,
                translucent: &self.translucent,
            };
            self.translucent.clear();
            for slot in &mut self.features {
                if slot.live() {
                    // Pipelines first made here are recorded too, so `ready` and the next
                    // frame see them (REND-47).
                    let ((), made) = crate::deferred::recording_pipelines(|| {
                        slot.feature.build(view, &mut graph, &ctx)
                    });
                    slot.record(made);
                }
            }
            translucent_late += self.translucent.clear() as u64;
            graph.end_view();
        }
        drop(build_zone);
        let compile_zone = zone("euc.render.compile");
        let options = CompileOptions {
            alias_transients: self.settings.alias_transients,
            validate: self.settings.validate_graph,
            transient_budget_bytes: self.settings.transient_heap_mb as u64 * 1024 * 1024,
        };
        let compiled = graph.compile_cached(&options, &mut self.graph_cache)?;
        compiled.write_json(self.frame, self.last_graph.get_or_insert_with(String::new));
        // Filled in place: last frame but one's report, its lists and pass-name strings reused,
        // so a steady frame makes none of them anew (REND-56).
        let mut report = scratch.report.take().unwrap_or_default();
        report.frame = self.frame;
        fill_names(&mut report.passes, compiled.executed_names());
        fill_names(&mut report.culled, compiled.culled_names());
        report.barriers = compiled.barrier_count();
        report.alias = compiled.alias_report_shared();
        report.scene = scene_stats;
        report.serial = 0;
        report.command_lists = 0;
        report.indirect_draws = 0;
        report.staging = euc_rhi::StagingStats::default();
        report.translucent_late = translucent_late;
        report.counters.clear();
        report.pending_features.clear();
        report.pending_features.extend(
            self.features
                .iter()
                .filter(|slot| slot.enabled && slot.held)
                .map(|slot| slot.feature.name()),
        );
        report.rebuilding_features.clear();
        report.rebuilding_features.extend(
            self.features
                .iter()
                .filter(|slot| slot.enabled && slot.feature.rebuilding())
                .map(|slot| slot.feature.name()),
        );
        report.validation_records = 0;
        for slot in &self.features {
            if slot.live() && slot.feature.reports_counters() {
                let feature = slot.feature.name();
                report
                    .counters
                    .extend(slot.feature.counters().into_iter().map(|(counter, value)| {
                        CounterRow {
                            feature,
                            counter,
                            value,
                        }
                    }));
            }
        }
        drop(compile_zone);
        let execute_zone = zone("euc.render.execute");
        let mut frame_ctx = std::mem::take(&mut scratch.context);
        (frame_ctx.views, frame_ctx.view_buffers) = (views, view_buffers);
        (frame_ctx.frame_index, frame_ctx.time) = (self.frame, input.time);
        frame_ctx.jobs.clone_from(&jobs);
        // A timed frame records into one list: the timer's slots are in recording order.
        let mut timer = if self.timing_passes() {
            self.timing_pool(compiled.executed_names().len() as u32)
                .map(|(pool, slots)| PassTimer::with_pool(pool, slots))
        } else {
            None
        };
        let jobs = self.jobs.as_ref().filter(|jobs| {
            timer.is_none() && self.settings.parallel_record && jobs.worker_count() > 0
        });
        let (executed, lists) = match jobs {
            Some(jobs) => compiled.execute_parallel(
                &device,
                &mut self.pool,
                &frame_ctx,
                jobs,
                jobs.worker_count() + 1,
            )?,
            None => {
                // The label in a string kept from frame to frame (REND-53).
                let label = &mut scratch.name;
                label.clear();
                let _ = write!(label, "renderer.frame{}", self.frame);
                let mut encoder = device.encoder_labeled(QueueKind::Graphics, label);
                let executed = compiled.execute(
                    &device,
                    &mut encoder,
                    &mut self.pool,
                    &frame_ctx,
                    timer.as_mut(),
                )?;
                if let Some(timer) = &mut timer {
                    timer.resolve(&mut encoder);
                }
                (executed, vec![encoder.finish()])
            }
        };
        drop(execute_zone);
        let _submit_zone = zone("euc.render.submit");
        report.command_lists = lists.len();
        // The frame's start and end stamps, in lists of their own around the frame's.
        let frame_pool = if self.timing_frames() {
            if self.frame_timer_pool.is_none() {
                self.frame_timer_pool = device.create_timestamp_pool(2).ok();
            }
            self.frame_timer_pool
        } else {
            None
        };
        let (lists, frame_read) = match frame_pool {
            Some(pool) => {
                let mut stamped = Vec::with_capacity(lists.len() + 2);
                stamped.push(self.frame_stamp(pool, 0).0);
                stamped.extend(lists);
                let (end, read) = self.frame_stamp(pool, 1);
                stamped.push(end);
                (stamped, read)
            }
            None => (lists, None),
        };
        // What the backend refused while the frame was recorded (REND-54): the frame is still
        // submitted and ended, so the renderer's state moves on, and then it fails.
        let mut refused = 0;
        let mut refusal = None;
        for list in &lists {
            let stats = list.stats();
            report.validation_records += stats.validation_errors;
            report.indirect_draws += stats.indirect_draws;
            refused += stats.refused;
            if refusal.is_none() {
                refusal = list.refusal().cloned();
            }
        }
        report.serial = device.queue(QueueKind::Graphics).submit(lists, &[], &[])?;
        if let Some(read) = frame_read {
            if self.frame_timings_pending.len() >= TIMINGS_IN_FLIGHT {
                self.frame_timings_pending.pop_front();
            }
            self.frame_timings_pending.push_back((self.frame, read));
        }
        if let Some(pending) = timer.and_then(|timer| timer.start_read(&device)) {
            if self.timings_pending.len() >= TIMINGS_IN_FLIGHT {
                self.timings_pending.pop_front();
            }
            self.timings_pending.push_back((self.frame, pending));
        }
        self.outputs.clear();
        let name = &mut scratch.name;
        for view in &frame_ctx.views {
            for exported in [OUTPUT, crate::SHADOW_DEPTH] {
                name.clear();
                let _ = write!(name, "view{}/{exported}", view.id.0);
                if let Some(texture) = executed.exported(name) {
                    self.outputs.insert(view.id, texture);
                }
            }
            self.previous_cameras.insert(
                view.id,
                Camera {
                    position: view.position,
                    rotation: view.rotation,
                    projection: view.projection,
                    size: (view.output_width, view.output_height),
                    render: [view.width, view.height],
                },
            );
        }
        let mut executed = executed;
        self.graph_cache.recycle(&mut executed);
        self.pool.recycle(executed);
        scratch.context = frame_ctx;
        scratch.input = frame_views;
        self.scratch = scratch;
        self.pool.end_frame(&device);
        device.end_frame(self.frame);
        report.staging = device.staging().stats();
        self.scene.end_frame();
        self.frame += 1;
        // One way (the #908 review's G1): after the first whole frame a pending feature is held
        // and frames keep drawing.
        if self.unproven
            && report.pending_features.is_empty()
            && self.ready()
            && !self
                .features
                .iter()
                .any(|s| s.enabled && s.feature.rebuilding())
        {
            self.unproven = false;
        }
        // The new report becomes the kept one; the old one's lists wait for the next frame.
        std::mem::swap(&mut self.last_report, &mut report);
        self.scratch.report = Some(report);
        if let Some(refusal) = refusal {
            let euc_rhi::BackendRefusal {
                pass,
                label,
                message,
            } = refusal;
            return Err(RenderError::Refused {
                pass,
                label,
                message,
                refused,
            });
        }
        Ok(&self.last_report)
    }

    /// The last frame's output for `view`: its [`OUTPUT`], or [`crate::SHADOW_DEPTH`] for a
    /// shadow view. Valid until the next [`Self::render`].
    pub fn output(&self, view: ViewId) -> Option<Texture> {
        self.outputs.get(&view).copied()
    }

    /// Reads the last frame's output for `view` back to the CPU (waits for the GPU). A page
    /// refuses the wait with `WouldBlock`; it uses [`Self::start_capture`].
    pub fn capture(&self, view: ViewId) -> Result<TextureData, RenderError> {
        let texture = self.output_or_err(view)?;
        Ok(self.device.read_texture(texture, 0, 0)?)
    }

    /// Starts reading the last frame's output for `view` back without waiting (RHI-35): the
    /// copy rides in a submit of its own, and the readback lands on a later poll
    /// ([`euc_rhi::TextureReadback::try_take`]). It is what a page uses.
    pub fn start_capture(&self, view: ViewId) -> Result<euc_rhi::TextureReadback, RenderError> {
        let texture = self.output_or_err(view)?;
        Ok(self.device.read_texture_async(texture, 0, 0)?)
    }

    fn output_or_err(&self, view: ViewId) -> Result<Texture, RenderError> {
        self.output(view)
            .ok_or_else(|| RenderError::UnknownHandle(format!("no output for view {}", view.0)))
    }

    /// Renders one frame of `views` at time 0 and reads `capture`'s output back.
    pub fn render_and_capture(
        &mut self,
        views: &[View],
        capture: ViewId,
    ) -> Result<TextureData, RenderError> {
        self.render_and_capture_at(views, capture, 0.0)
    }

    /// Renders one frame of `views` at `time` seconds (what features see as the frame time,
    /// for animated materials and effects) and reads `capture`'s output back. Golden shots use
    /// it to capture a fixed moment.
    pub fn render_and_capture_at(
        &mut self,
        views: &[View],
        capture: ViewId,
        time: f32,
    ) -> Result<TextureData, RenderError> {
        self.render(&FrameInput { views, time })?;
        self.capture(capture)
    }

    /// What the renderer's topology cache has done (REND-11).
    pub fn graph_cache_stats(&self) -> GraphCacheStats {
        self.graph_cache.stats()
    }

    /// The last compiled graph as JSON: passes, resources, lifetimes, aliasing and barriers.
    pub fn graph_json(&self) -> Option<&str> {
        self.last_graph.as_deref()
    }

    pub fn last_report(&self) -> &FrameReport {
        &self.last_report
    }

    /// Frames rendered.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// The view uniform layout (group 0).
    pub fn view_layout(&self) -> BindGroupLayout {
        self.view_layout
    }

    /// The graph's transient and history pool: how many textures and buffers it has made.
    pub fn pool(&self) -> &ResourcePool {
        &self.pool
    }

    /// Marks this frame's views drawn, and frees what the renderer and every feature keep for a
    /// view no frame has drawn for [`VIEW_KEEP_FRAMES`] frames (REND-46): its view uniform,
    /// previous camera and graph histories here, and each feature's own through
    /// [`RenderFeature::forget_view`]. The grace keeps a view drawn round-robin.
    fn forget_gone_views(&mut self, views: &[View]) {
        let frame = self.frame;
        for view in views {
            self.view_frames.insert(view.id, frame);
        }
        let mut gone = std::mem::take(&mut self.scratch.gone);
        gone.clear();
        gone.extend(
            self.view_frames
                .iter()
                .filter(|(_, last)| *last + VIEW_KEEP_FRAMES < frame)
                .map(|(id, _)| *id),
        );
        if !gone.is_empty() {
            // In id order, so the destroys queue the same way every run.
            gone.sort_unstable();
            let device = self.device.clone();
            for &id in &gone {
                self.view_frames.remove(&id);
                if let Some(buffer) = self.view_buffers.remove(&id) {
                    device.destroy_buffer(buffer);
                }
                self.previous_cameras.remove(&id);
                self.outputs.remove(&id);
                self.pool.forget_view(&device, id);
                for slot in &mut self.features {
                    slot.feature.forget_view(&device, id);
                }
            }
        }
        self.scratch.gone = gone;
    }

    /// Drops history textures (camera cut).
    pub fn reset_history(&mut self) {
        self.pool.reset_history(&self.device);
        self.previous_cameras.clear();
    }

    /// The previous frame's clip-from-world for `view`, if it was drawn last frame.
    pub fn previous_view_proj(&self, view: &View) -> Option<Mat4> {
        let camera = self.previous_cameras.get(&view.id)?;
        let mut prev = view.clone();
        prev.position = camera.position;
        prev.rotation = camera.rotation;
        prev.projection = camera.projection;
        Some(prev.view_proj(self.scene.origin()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_rows_are_named_feature_dot_counter() {
        let row = |counter, value| CounterRow {
            feature: "vt",
            counter,
            value,
        };
        let report = FrameReport {
            counters: vec![row("page_latency_frames", 1), row("fallback_frames", 0)],
            ..FrameReport::default()
        };
        assert_eq!(report.counters[0].name(), "vt.page_latency_frames");
        assert_eq!(report.counter("vt.page_latency_frames"), Some(1));
        assert_eq!(report.counter("vt.fallback_frames"), Some(0));
        assert_eq!(report.counter("vt.fallback"), None);
        assert_eq!(report.counter("vtfallback_frames"), None);
        assert_eq!(report.counter("fallback_frames"), None);
    }
}
