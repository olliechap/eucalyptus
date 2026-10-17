//! The render feature that draws material instances into the G-buffer.

use std::sync::{Arc, Mutex};

use mer_reflect::settings::SettingValue;
use mer_renderer::deferred::gbuffer_uses;
use mer_renderer::{
    BuildContext, DebugView, DrawTemplate, InsertionPoint, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, ResourceUse, ScenePipelines, UseKind, View, ViewKind,
    GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL,
};
use mer_rhi::{Device, GpuTimestamp, LoadOp, RhiError, StoreOp, TimestampPool};

use crate::runtime::SharedRuntime;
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

    /// Draws material instances into the G-buffer.
    fn uses(&self) -> Vec<ResourceUse> {
        gbuffer_uses(InsertionPoint::MaterialResolve, UseKind::Modify)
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
        let Some(pipelines) = &self.pipelines else {
            return;
        };
        let draws = match self.runtime.lock() {
            Ok(runtime) => runtime.frame_draws().to_vec(),
            Err(_) => return,
        };
        if draws.is_empty() {
            return;
        }
        let template = DrawTemplate::new(ctx.scene, ctx.scene_group, pipelines);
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
                    if ctx.begin_render_pass() {
                        for item in &draws {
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
        ];
        if let Some(clock) = &self.clock {
            out.push(("gpu_us", clock.last_us));
        }
        out
    }
}
