//! The render feature that draws material instances into the G-buffer.
//!
//! With the runtime's resolve on and the visibility resources ([`euc_renderer::vis`]) in the
//! graph, the same pass first resolves the instances whose resolve pipeline is ready from the
//! visibility buffer, one indirect tile draw per material, then raster-draws the rest.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::gbuffer_uses;
use euc_renderer::vis::{vis_resolve_layout_desc, MATERIAL_BIN_STRIDE};
use euc_renderer::{
    BufferRead, BuildContext, DebugView, DrawTemplate, InsertionPoint, PassKind, PrepareContext,
    RenderError, RenderFeature, RenderGraph, ResourceUse, ScenePipelines, TextureRead, UseKind,
    View, ViewKind, GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION,
    GBUFFER_NORMAL, MATERIAL_BINS, MATERIAL_TILES, VIS_CLUSTERS, VIS_IDS,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindingResource, Device, GpuTimestamp, LoadOp, RhiError,
    StoreOp, TimestampPool,
};

use crate::runtime::{MaterialDraw, SharedRuntime};
use crate::settings::{DEBUG_BINS, HOT_RELOAD, UBER_FALLBACK};
use crate::shader::{scene_layout_desc, view_layout_desc, visible_layout_desc};

/// The material G-buffer pass, at `InsertionPoint::MaterialResolve`.
pub const MATERIAL_PASS: &str = "materials.gbuffer";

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
        }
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
        let mut runtime = self
            .runtime
            .lock()
            .map_err(|_| gpu_error("runtime lock poisoned".into()))?;
        runtime
            .begin_frame(ctx.scene)
            .map_err(|err| gpu_error(err.to_string()))
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow || ctx.debug_view == DebugView::Overdraw {
            return;
        }
        let (Some(pipelines), Some(vis_layout)) = (&self.pipelines, self.vis_layout) else {
            return;
        };
        let (draws, resolve_on) = match self.runtime.lock() {
            Ok(runtime) => (runtime.frame_draws().to_vec(), runtime.resolve_enabled()),
            Err(_) => return,
        };
        if draws.is_empty() {
            return;
        }
        let resolve_mode = resolve_on
            && ctx.device.caps().indirect_first_instance
            && graph.texture(VIS_IDS).is_some()
            && [VIS_CLUSTERS, MATERIAL_BINS, MATERIAL_TILES]
                .iter()
                .all(|name| graph.buffer(name).is_some());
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
        graph.add_pass(
            MATERIAL_PASS,
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                let draw = template.declare(pass);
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
                                ctx.encoder.bind_transient(
                                    0,
                                    &BindGroupDesc::sequential(
                                        "renderer.view",
                                        view_layout,
                                        vec![BindingResource::buffer(view)],
                                    ),
                                );
                                ctx.encoder.set_bind_group(1, scene_group);
                                ctx.encoder.bind_transient(
                                    2,
                                    &BindGroupDesc::sequential(
                                        "materials.vis_resolve",
                                        vis_layout,
                                        vec![
                                            BindingResource::buffer(clusters),
                                            BindingResource::buffer(mesh_buffers[0]),
                                            BindingResource::buffer(mesh_buffers[1]),
                                            BindingResource::buffer(mesh_buffers[2]),
                                            BindingResource::Texture(ids),
                                            BindingResource::buffer(tiles),
                                        ],
                                    ),
                                );
                                ctx.encoder.set_bind_group(3, item.bind_group);
                                ctx.encoder.draw_indirect(
                                    bins,
                                    u64::from(item.material.0) * MATERIAL_BIN_STRIDE,
                                );
                                resolved.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        for item in draws.iter().filter(|d| !resolves(d)) {
                            ctx.encoder.set_bind_group(3, item.bind_group);
                            draw.record(ctx, item.pipelines);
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

    fn settings(&self) -> &'static [&'static str] {
        &[DEBUG_BINS, UBER_FALLBACK, HOT_RELOAD]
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
            ("swaps", c.swaps),
            ("compile_errors", c.compile_errors),
            ("param_bytes", c.param_bytes),
            ("resolved", self.resolved.load(Ordering::Relaxed)),
        ];
        if let Some(clock) = &self.clock {
            out.push(("gpu_us", clock.last_us));
        }
        out
    }
}
