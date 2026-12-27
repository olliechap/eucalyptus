//! The render feature that draws material instances into the G-buffer.
//!
//! With the runtime's resolve on and the visibility resources ([`euc_renderer::vis`]) in the
//! graph, the same pass first resolves the instances whose resolve pipeline is ready from the
//! visibility buffer, one indirect tile draw per material, then raster-draws the rest.
//!
//! Then the decals (MAT-07): `materials.decal` draws the runtime's decal runs into
//! `gbuffer.albedo` and `gbuffer.emissive` and two transient accumulators, and when a run writes
//! the normal or roughness/metallic, `materials.decal_copy` and `materials.decal_merge` composite
//! the accumulators over `gbuffer.normal`. A future pass that writes the G-buffer at
//! `MaterialResolve` is added before `materials.decal`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::gbuffer_uses;
use euc_renderer::deferred::{create_pipeline, GBUFFER_MODEL_WGSL};
use euc_renderer::material_sort::MaterialSort;
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::vis::{vis_resolve_layout_desc, MATERIAL_BIN_STRIDE};
use euc_renderer::{
    visbuffer_active, BufferRead, BufferWrite, BuildContext, DebugView, DrawTemplate,
    GraphTextureDesc, InsertionPoint, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, ResourceUse, ScenePipelines, TextureRead, TextureWrite, UseKind, View, ViewKind,
    GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL,
    MATERIAL_BINS, MATERIAL_TILES, VIS_CLUSTERS, VIS_IDS,
};
use euc_renderer_vt::VT_FEEDBACK;
use euc_rhi::{
    BindGroupLayout, BindingResource, ColorTarget, Device, Format, GpuTimestamp,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, RhiError, StoreOp, TextureRegion,
    TimestampPool,
};

use crate::decal::{decal_layout_desc, decal_merge_layout_desc, Decals};
use crate::runtime::{DecalRun, MaterialDraw, SharedRuntime};
use crate::settings::{ANISOTROPY, DEBUG_BINS, HOT_RELOAD, UBER_FALLBACK};
use crate::shader::{scene_layout_desc, view_layout_desc, visible_layout_desc, DECAL_MERGE_WGSL};

/// The material G-buffer pass, at `InsertionPoint::MaterialResolve`.
pub const MATERIAL_PASS: &str = "materials.gbuffer";
/// The decal pass, after [`MATERIAL_PASS`].
pub const DECAL_PASS: &str = "materials.decal";
/// Copies `gbuffer.normal` for the merge to read.
pub const DECAL_COPY_PASS: &str = "materials.decal_copy";
/// Composites the decal accumulators over `gbuffer.normal`.
pub const DECAL_MERGE_PASS: &str = "materials.decal_merge";
/// The transient accumulators and the copy, sized like `gbuffer.normal`.
pub const DECAL_NORMAL: &str = "materials.decal.normal";
pub const DECAL_SURFACE: &str = "materials.decal.surface";
pub const DECAL_NORMAL_SRC: &str = "materials.decal.normal_src";

/// Views timed per frame when timestamps are on.
const TIMED_VIEWS: u32 = 8;

/// GPU time of the material pass, from timestamps around it.
struct PassClock {
    pool: TimestampPool,
    /// Timestamps written this frame.
    written: Arc<Mutex<u32>>,
    /// Last frame's total, in microseconds.
    last_us: u64,
}

impl PassClock {
    fn new(device: &Device) -> Option<Self> {
        if !device.caps().timestamps_in_encoders {
            return None;
        }
        Some(Self {
            pool: device.create_timestamp_pool(TIMED_VIEWS * 2).ok()?,
            written: Arc::new(Mutex::new(0)),
            last_us: 0,
        })
    }

    /// Reads last frame's timestamps. Blocks until that frame is done on the GPU.
    fn read(&mut self, device: &Device) {
        let Ok(mut written) = self.written.lock() else {
            return;
        };
        if *written == 0 {
            return;
        }
        if let Ok(times) = device.read_timestamps(self.pool, 0, *written) {
            let ns: f64 = times
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[begin, end]| (end - begin).max(0.0))
                .sum();
            self.last_us = (ns / 1000.0).round() as u64;
        }
        *written = 0;
    }
}

/// Draws every ready material instance into the G-buffer after the renderer's G-buffer pass.
/// Its uses put it after `renderer.deferred`'s G-buffer clear in any add order. It shares its
/// [`crate::MaterialRuntime`] with the game and tools through a [`SharedRuntime`].
pub struct MaterialFeature {
    runtime: SharedRuntime,
    pipelines: Option<ScenePipelines>,
    timestamps: bool,
    clock: Option<PassClock>,
    gpu_timing_supported: bool,
    /// Group 2 of resolve pipelines (`vis_resolve_layout_desc`).
    vis_layout: Option<BindGroupLayout>,
    /// Resolve draws recorded in the current or last rendered frame; reset in `prepare`.
    resolved: Arc<AtomicU64>,
    /// Sorts each view's draws by material, so a material records its own alone (REND-68).
    /// `None` where the device cannot, or [`Self::without_sort`] says not to.
    sort: Option<MaterialSort>,
    sorts: bool,
    /// Indirect draws the material pass has recorded, at the most, in the current or last
    /// rendered frame; reset in `prepare`.
    raster_draws: Arc<AtomicU64>,
    /// Group 2 of decal pipelines (`decal_layout_desc`).
    decal_layout: Option<BindGroupLayout>,
    /// The decal merge pipeline and its group 2.
    merge: Option<(PipelineHandle, BindGroupLayout)>,
    /// The `visbuffer` pipeline ran in the last frame built.
    visbuffer: bool,
    /// The resolve was turned on for it, not by the caller.
    auto_resolve: bool,
}

impl MaterialFeature {
    pub const NAME: &'static str = "materials.surface";

    pub fn new(runtime: SharedRuntime) -> Self {
        Self {
            runtime,
            pipelines: None,
            timestamps: false,
            clock: None,
            gpu_timing_supported: false,
            vis_layout: None,
            resolved: Arc::new(AtomicU64::new(0)),
            sort: None,
            sorts: true,
            raster_draws: Arc::new(AtomicU64::new(0)),
            decal_layout: None,
            merge: None,
            visbuffer: false,
            auto_resolve: false,
        }
    }

    /// The runtime's decal table.
    pub fn decals(&self) -> Decals {
        self.runtime
            .lock()
            .map(|runtime| runtime.decals())
            .unwrap_or_default()
    }

    /// Records every draw of the scene for each material, as a device that cannot sort them
    /// does. For tests that compare the two.
    #[doc(hidden)]
    pub fn without_sort(mut self) -> Self {
        self.sorts = false;
        self
    }

    /// Times the material pass with GPU timestamps where the adapter writes them inside
    /// encoders. Reading them waits for the previous frame, so it is for profiling only.
    pub fn with_timestamps(mut self, on: bool) -> Self {
        self.timestamps = on;
        self
    }

    pub fn runtime(&self) -> SharedRuntime {
        self.runtime.clone()
    }

    /// Microseconds the material pass took on the GPU last frame, when timed.
    pub fn gpu_us(&self) -> Option<u64> {
        self.clock.as_ref().map(|c| c.last_us)
    }
}

fn gpu_error(message: String) -> RenderError {
    RenderError::Rhi(RhiError::Device(format!("materials: {message}")))
}

impl RenderFeature for MaterialFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// The runtime's pinned fallbacks, made when a stage is added, which may be before this
    /// feature is (REND-47; the #908 review's F2).
    fn pipelines(&self) -> Vec<euc_rhi::PipelineHandle> {
        self.runtime
            .lock()
            .map(|runtime| runtime.pinned_pipelines())
            .unwrap_or_default()
    }

    /// Draws material instances into the G-buffer, reading the visibility buffer when a
    /// producer made one.
    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::MaterialResolve, UseKind::Modify);
        for name in [VIS_IDS, VIS_CLUSTERS, MATERIAL_BINS, MATERIAL_TILES] {
            uses.push(ResourceUse::new(
                InsertionPoint::MaterialResolve,
                name,
                UseKind::Read,
            ));
        }
        // Materials that sample a virtual texture write its feedback (REND-39), so the
        // virtual texture feature, which creates the buffer, builds first.
        uses.push(ResourceUse::new(
            InsertionPoint::MaterialResolve,
            VT_FEEDBACK,
            UseKind::Write,
        ));
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        // Material pipelines name the renderer's layouts by their entries; check they agree.
        let device = ctx.device;
        let checks = [
            ("view", ctx.view_layout, view_layout_desc()),
            ("scene", ctx.scene.layout(), scene_layout_desc()),
        ];
        let pipelines =
            ScenePipelines::new(device, ctx.shaders, ctx.view_layout, ctx.scene.layout())?;
        for (name, handle, expected) in
            checks
                .into_iter()
                .chain([("visible", pipelines.draw_layout, visible_layout_desc())])
        {
            let actual = device.bind_group_layout_desc(handle);
            if actual.map(|d| d.entries) != Some(expected.entries) {
                return Err(gpu_error(format!(
                    "the renderer's {name} layout differs from the material template's"
                )));
            }
        }
        self.pipelines = Some(pipelines);
        self.vis_layout = Some(device.create_bind_group_layout(&vis_resolve_layout_desc())?);
        self.decal_layout = Some(device.create_bind_group_layout(&decal_layout_desc())?);
        let merge_layout = device.create_bind_group_layout(&decal_merge_layout_desc())?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_MODEL_WGSL}{DECAL_MERGE_WGSL}");
        let mut desc = GraphicsPipelineDesc::new(
            DECAL_MERGE_PASS,
            ctx.shaders.stage(&source, "vs_decal_merge"),
        );
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_decal_merge"));
        desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
        desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), merge_layout];
        let merge = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        self.merge = Some((merge, merge_layout));
        if self.sorts {
            self.sort = MaterialSort::new(ctx)?;
        }
        if self.timestamps {
            self.clock = PassClock::new(device);
            self.gpu_timing_supported = self.clock.is_some();
        }
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if let Some(clock) = &mut self.clock {
            clock.read(ctx.device);
        }
        self.resolved.store(0, Ordering::Relaxed);
        self.raster_draws.store(0, Ordering::Relaxed);
        let mut runtime = self
            .runtime
            .lock()
            .map_err(|_| gpu_error("runtime lock poisoned".into()))?;
        // The `vt_residency` view draws virtual texture materials' debug variants (REND-45).
        runtime.set_vt_residency(ctx.debug_view == DebugView::VtResidency);
        runtime
            .begin_frame(ctx.scene)
            .map_err(|err| gpu_error(err.to_string()))?;
        if let Some(sort) = &mut self.sort {
            let materials = runtime.frame_draws().iter().map(|draw| draw.material);
            sort.sync(ctx.device, ctx.scene, materials)?;
        }
        Ok(())
    }

    /// Frees the sort's tables (REND-52).
    fn destroy(&mut self, device: &Device) {
        if let Some(mut sort) = self.sort.take() {
            sort.destroy(device);
        }
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        self.follow_visbuffer(ctx);
        let mut sort = self.sort.take();
        self.build_with(sort.as_mut(), view, graph, ctx);
        self.sort = sort;
    }

    fn settings(&self) -> &'static [&'static str] {
        &[DEBUG_BINS, UBER_FALLBACK, HOT_RELOAD, ANISOTROPY]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.runtime
            .lock()
            .map(|mut runtime| runtime.apply_setting(key, value))
            .unwrap_or(false)
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let Ok(runtime) = self.runtime.lock() else {
            return Vec::new();
        };
        let c = runtime.counters();
        let mut out = vec![
            ("materials", u64::from(c.materials)),
            ("instances", u64::from(c.instances)),
            ("drawn", u64::from(c.drawn)),
            ("fallback", u64::from(c.fallback)),
            ("modules", u64::from(c.modules)),
            ("pso.hits", c.pso_hits),
            ("pso.misses", c.pso_misses),
            ("pso.compiles", c.pso_compiles),
            ("swaps", c.swaps),
            ("compile_errors", c.compile_errors),
            ("param_bytes", c.param_bytes),
            ("resolved", self.resolved.load(Ordering::Relaxed)),
            ("raster.draws", self.raster_draws.load(Ordering::Relaxed)),
            (
                "sort.tables",
                self.sort.as_ref().map_or(0, MaterialSort::writes),
            ),
            ("decals", u64::from(c.decals)),
            ("decals.drawn", u64::from(c.decals_drawn)),
            ("decals.pending", u64::from(c.decals_pending)),
            ("decals.invalid", u64::from(c.decals_invalid)),
            ("particle.stages", u64::from(c.particle_stages)),
            ("particle.fallback", u64::from(c.particle_fallback)),
            ("terrain.stages", u64::from(c.terrain_stages)),
            ("terrain.fallback", u64::from(c.terrain_fallback)),
            ("volume.stages", u64::from(c.volume_stages)),
            ("volume.fallback", u64::from(c.volume_fallback)),
            ("foliage.stages", u64::from(c.foliage_stages)),
            ("foliage.fallback", u64::from(c.foliage_fallback)),
            ("post.drawn", u64::from(c.post_drawn)),
            ("post.pending", u64::from(c.post_pending)),
            ("ui.targets", u64::from(c.ui_targets)),
            ("ui.drawn", u64::from(c.ui_drawn)),
            ("ui.pending", u64::from(c.ui_pending)),
        ];
        if let Some(clock) = &self.clock {
            out.push(("gpu_us", clock.last_us));
        }
        out
    }
}

impl MaterialFeature {
    /// Turns the resolve on while the `visbuffer` pipeline runs (REND-06), from the next frame,
    /// and off again when it stops, unless it was on before.
    fn follow_visbuffer(&mut self, ctx: &BuildContext<'_>) {
        let active = visbuffer_active(ctx);
        if active == self.visbuffer {
            return;
        }
        let Ok(mut runtime) = self.runtime.lock() else {
            return;
        };
        self.visbuffer = active;
        if active && !runtime.resolve_enabled() {
            runtime.set_resolve(true);
            self.auto_resolve = true;
        } else if !active && self.auto_resolve {
            runtime.set_resolve(false);
            self.auto_resolve = false;
        }
    }

    /// The passes of one view.
    fn build_with(
        &self,
        sort: Option<&mut MaterialSort>,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
    ) {
        if view.kind == ViewKind::Shadow || ctx.debug_view == DebugView::Overdraw {
            return;
        }
        let (Some(pipelines), Some(vis_layout)) = (&self.pipelines, self.vis_layout) else {
            return;
        };
        let (draws, resolve_on, decals, decal_buffers) = match self.runtime.lock() {
            Ok(runtime) => (
                runtime.frame_draws().to_vec(),
                runtime.resolve_enabled(),
                runtime.frame_decals().to_vec(),
                runtime.decal_buffers(),
            ),
            Err(_) => return,
        };
        if !draws.is_empty() {
            self.build_surfaces(sort, draws, resolve_on, pipelines, vis_layout, graph, ctx);
        }
        if let Some(buffers) = decal_buffers
            && !decals.is_empty()
        {
            self.build_decals(decals, buffers, pipelines.view_layout, graph, ctx);
        }
    }

    /// `materials.gbuffer`: the resolve draws, then the raster draws.
    #[allow(clippy::too_many_arguments)]
    fn build_surfaces(
        &self,
        sort: Option<&mut MaterialSort>,
        draws: Vec<MaterialDraw>,
        resolve_on: bool,
        pipelines: &ScenePipelines,
        vis_layout: BindGroupLayout,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
    ) {
        let resolve_mode = resolve_on
            && ctx.device.caps().indirect_first_instance
            && graph.texture(VIS_IDS).is_some()
            && [VIS_CLUSTERS, MATERIAL_BINS, MATERIAL_TILES]
                .iter()
                .all(|name| graph.buffer(name).is_some());
        let nothing = sort.as_ref().is_some_and(|sort| sort.nothing_to_draw());
        // The draws of each material alone, for those the resolve leaves.
        let table = match sort {
            Some(sort) if draws.iter().any(|d| !resolve_mode || d.resolve.is_none()) => sort.build(
                ctx.device,
                graph,
                ctx.scene.capacity(),
                InsertionPoint::MaterialResolve,
            ),
            _ => None,
        };
        let raster_draws = self.raster_draws.clone();
        let template = DrawTemplate::new(ctx.scene, ctx.scene_group, pipelines);
        let meshes = ctx.scene.meshes();
        let mesh_buffers = [
            meshes.static_vertices(),
            meshes.skinned_vertices(),
            meshes.indices(),
        ];
        let scene_group = ctx.scene_group;
        let view_layout = pipelines.view_layout;
        let resolved = self.resolved.clone();
        let timer = self.clock.as_ref().map(|c| (c.pool, c.written.clone()));
        let writes_vt = draws.iter().any(|d| d.virtual_textures);
        graph.add_pass(
            MATERIAL_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                let draw = template.declare(pass);
                let sorted = table.map(|table| (template.declare_sorted(pass), table));
                let targets = [
                    GBUFFER_ALBEDO,
                    GBUFFER_NORMAL,
                    GBUFFER_EMISSIVE,
                    GBUFFER_MOTION,
                    GBUFFER_IDS,
                ];
                for (slot, name) in targets.iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Load, StoreOp::Store);
                    }
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                // The resolve and raster draws of materials with a virtual texture write
                // feedback into the buffer the virtual texture feature reads after them.
                if writes_vt && let Some(feedback) = pass.buffer(VT_FEEDBACK) {
                    pass.write_buffer(feedback, BufferWrite::Storage);
                }
                let vis = resolve_mode.then(|| {
                    let ids = pass.texture(VIS_IDS)?;
                    let mut read = |name: &str, usage: BufferRead| {
                        pass.buffer(name).map(|b| pass.read_buffer(b, usage))
                    };
                    let clusters = read(VIS_CLUSTERS, BufferRead::Storage)?;
                    let tiles = read(MATERIAL_TILES, BufferRead::Storage)?;
                    let bins = read(MATERIAL_BINS, BufferRead::Indirect)?;
                    let ids = pass.read_texture(ids, TextureRead::Sampled);
                    Some((ids, clusters, tiles, bins))
                });
                let vis = vis.flatten();
                Box::new(move |ctx| {
                    let first = timer.as_ref().and_then(|(_, written)| {
                        let mut n = written.lock().ok()?;
                        (*n + 2 <= TIMED_VIEWS * 2).then(|| {
                            *n += 2;
                            *n - 2
                        })
                    });
                    if let (Some((pool, _)), Some(index)) = (&timer, first) {
                        ctx.encoder
                            .write_timestamp(GpuTimestamp { pool: *pool, index });
                    }
                    // Resolved this frame: the instances drawn from the visibility buffer.
                    let resources = vis.and_then(|(ids, clusters, tiles, bins)| {
                        Some((
                            ctx.texture(ids)?,
                            ctx.buffer(clusters)?,
                            ctx.buffer(tiles)?,
                            ctx.buffer(bins)?,
                            ctx.view_uniforms()?,
                        ))
                    });
                    let bins_size = resources
                        .and_then(|(.., bins, _)| ctx.device.buffer_desc(bins))
                        .map_or(0, |d| d.size);
                    let resolves = |item: &MaterialDraw| {
                        item.resolve.is_some()
                            && resources.is_some()
                            && (u64::from(item.material.0) + 1) * MATERIAL_BIN_STRIDE <= bins_size
                    };
                    if ctx.begin_render_pass() {
                        if let Some((ids, clusters, tiles, bins, view)) = resources {
                            for item in draws.iter().filter(|d| resolves(d)) {
                                let Some(pipeline) = item.resolve else {
                                    continue;
                                };
                                ctx.encoder.set_pipeline(pipeline);
                                ctx.bind_sequential(
                                    0,
                                    "renderer.view",
                                    view_layout,
                                    [BindingResource::buffer(view)],
                                );
                                ctx.encoder.set_bind_group(1, scene_group);
                                ctx.bind_sequential(
                                    2,
                                    "materials.vis_resolve",
                                    vis_layout,
                                    [
                                        BindingResource::buffer(clusters),
                                        BindingResource::buffer(mesh_buffers[0]),
                                        BindingResource::buffer(mesh_buffers[1]),
                                        BindingResource::buffer(mesh_buffers[2]),
                                        BindingResource::Texture(ids),
                                        BindingResource::buffer(tiles),
                                    ],
                                );
                                ctx.encoder.set_bind_group(3, item.bind_group);
                                ctx.encoder.draw_indirect(
                                    bins,
                                    u64::from(item.material.0) * MATERIAL_BIN_STRIDE,
                                );
                                resolved.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        for item in draws.iter().filter(|d| !nothing && !resolves(d)) {
                            ctx.encoder.set_bind_group(3, item.bind_group);
                            let recorded = match &sorted {
                                Some((sorted, table)) => {
                                    let runs = table.runs(item.material);
                                    sorted.record_runs(ctx, item.pipelines, runs)
                                }
                                None => {
                                    draw.record(ctx, item.pipelines);
                                    draw.most_draws()
                                }
                            };
                            raster_draws.fetch_add(u64::from(recorded), Ordering::Relaxed);
                        }
                        ctx.end_render_pass();
                    }
                    if let (Some((pool, _)), Some(index)) = (&timer, first) {
                        ctx.encoder.write_timestamp(GpuTimestamp {
                            pool: *pool,
                            index: index + 1,
                        });
                        ctx.encoder.resolve_timestamps(*pool, index, 2);
                    }
                })
            },
        );
    }

    /// `materials.decal`, then `materials.decal_copy` and `materials.decal_merge` when a run
    /// writes the normal or roughness/metallic.
    fn build_decals(
        &self,
        runs: Vec<DecalRun>,
        buffers: crate::runtime::DecalBuffers,
        view_layout: BindGroupLayout,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
    ) {
        let (Some(decal_layout), Some((merge, merge_layout))) = (self.decal_layout, self.merge)
        else {
            return;
        };
        let Some(size) = graph
            .texture(GBUFFER_NORMAL)
            .and_then(|t| graph.texture_desc(t))
        else {
            return;
        };
        // The G-buffer's allocation and the rectangle drawn in it (POST-18).
        let [w, h] = size.drawn_size();
        let like_gbuffer = |format: Format| GraphTextureDesc {
            format,
            mips: 1,
            layers: 1,
            ..size
        };
        let needs_merge = runs.iter().any(|r| r.needs_merge);
        graph.create_texture(DECAL_NORMAL, like_gbuffer(Format::Rgba16Float));
        graph.create_texture(DECAL_SURFACE, like_gbuffer(Format::Rgba8Unorm));
        let scene_group = ctx.scene_group;
        graph.add_pass(
            DECAL_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                let targets = [
                    (GBUFFER_ALBEDO, LoadOp::Load),
                    (GBUFFER_EMISSIVE, LoadOp::Load),
                    (DECAL_NORMAL, LoadOp::Clear([0.0; 4])),
                    (DECAL_SURFACE, LoadOp::Clear([0.0; 4])),
                ];
                for (slot, (name, load)) in targets.into_iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, load, StoreOp::Store);
                    }
                }
                let reads = [GBUFFER_DEPTH, GBUFFER_NORMAL, GBUFFER_IDS].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                Box::new(move |ctx| {
                    let [Some(depth), Some(normal), Some(ids)] =
                        reads.map(|t| t.and_then(|t| ctx.texture(t)))
                    else {
                        return;
                    };
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(
                        2,
                        "materials.decal",
                        decal_layout,
                        [
                            BindingResource::buffer(buffers.records),
                            BindingResource::buffer(buffers.order),
                            BindingResource::Texture(depth),
                            BindingResource::Texture(normal),
                            BindingResource::Texture(ids),
                        ],
                    );
                    for run in &runs {
                        ctx.encoder.set_pipeline(run.pipeline);
                        ctx.encoder.set_bind_group(3, run.bind_group);
                        ctx.encoder.draw(36, run.count, 0, run.first);
                    }
                    ctx.end_render_pass();
                })
            },
        );
        if !needs_merge {
            return;
        }
        graph.create_texture(DECAL_NORMAL_SRC, like_gbuffer(Format::Rgba16Float));
        graph.add_pass(
            DECAL_COPY_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Copy,
            move |pass| {
                let src = pass
                    .texture(GBUFFER_NORMAL)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                let dst = pass
                    .texture(DECAL_NORMAL_SRC)
                    .map(|t| pass.write_texture(t, TextureWrite::Copy));
                Box::new(move |ctx| {
                    if let (Some(src), Some(dst)) = (
                        src.and_then(|t| ctx.texture(t)),
                        dst.and_then(|t| ctx.texture(t)),
                    ) {
                        let region = TextureRegion::full(w, h);
                        ctx.encoder.copy_texture(src, &region, dst, &region);
                    }
                })
            },
        );
        graph.add_pass(
            DECAL_MERGE_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                if let Some(t) = pass.texture(GBUFFER_NORMAL) {
                    pass.color_target(0, t, LoadOp::Load, StoreOp::Store);
                }
                let reads = [
                    DECAL_NORMAL_SRC,
                    DECAL_NORMAL,
                    DECAL_SURFACE,
                    GBUFFER_EMISSIVE,
                ]
                .map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Sampled))
                });
                Box::new(move |ctx| {
                    let [Some(src), Some(normal), Some(surface), Some(emissive)] =
                        reads.map(|t| t.and_then(|t| ctx.texture(t)))
                    else {
                        return;
                    };
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(merge);
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(
                        2,
                        "materials.decal_merge",
                        merge_layout,
                        [
                            BindingResource::Texture(src),
                            BindingResource::Texture(normal),
                            BindingResource::Texture(surface),
                            BindingResource::Texture(emissive),
                        ],
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                    ctx.end_render_pass();
                })
            },
        );
    }
}
