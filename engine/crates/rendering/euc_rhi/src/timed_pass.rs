//! The canned timed pass the GPU probe runs: one full-screen triangle with an arithmetic-heavy
//! fragment shader into an offscreen target, timed with GPU timestamps where the adapter has
//! them and by the wall clock around submit and wait otherwise.
//!
//! It is engine content, not a game's, so every game's probe measures the same work
//! (player-settings: "a canned probe scene in the engine"). The result is scaled to a 1080p
//! frame so a smaller target (for a quick test) still reads on one scale. Player settings
//! turns it into a recommended preset; this module only measures.

use std::time::Duration;
use web_time::Instant;

use crate::command::{ColorAttachment, PassTimestamps, RenderPassDesc};
use crate::pipeline::{
    ColorTarget, GraphicsPipelineDesc, PipelineDesc, PipelineStatus, ShaderLibrary,
};
use crate::types::{Format, TextureDesc, TextureUsage};
use crate::{Device, RhiError};

/// Pixels in a 1920×1080 frame, the scale [`TimedPass::frame_ms`] reports on.
pub const FRAME_PIXELS_1080P: f64 = 1920.0 * 1080.0;

/// What the canned pass draws and for how long.
#[derive(Clone, Debug, PartialEq)]
pub struct TimedPassDesc {
    pub width: u32,
    pub height: u32,
    /// Untimed passes first, so pipeline creation and clocks ramping up are not measured.
    pub warmup_passes: u32,
    /// Timed passes at most.
    pub passes: u32,
    /// Wall-clock budget for the timed passes; at least one always runs.
    pub budget: Duration,
}

impl Default for TimedPassDesc {
    /// 1280×720, two warm-up passes and up to eight timed ones within 300 ms.
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            warmup_passes: 2,
            passes: 8,
            budget: Duration::from_millis(300),
        }
    }
}

/// How the pass was timed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassClock {
    /// GPU timestamps around the pass.
    GpuTimestamps,
    /// The CPU clock around submit and wait, which also counts submission.
    WallClock,
}

/// The canned pass's timing on one device.
#[derive(Clone, Debug, PartialEq)]
pub struct TimedPass {
    /// The adapter's name, which the probe caches the result under.
    pub adapter: String,
    pub width: u32,
    pub height: u32,
    /// Timed passes that ran.
    pub passes: u32,
    /// Median milliseconds of one pass at `width`×`height`.
    pub median_ms: f64,
    pub fastest_ms: f64,
    pub clock: PassClock,
    /// Wall-clock time of the whole probe, warm-up and pipeline included.
    pub elapsed: Duration,
}

impl TimedPass {
    /// The median pass scaled to a 1920×1080 frame, in milliseconds.
    pub fn frame_ms(&self) -> f64 {
        let pixels = f64::from(self.width.max(1)) * f64::from(self.height.max(1));
        self.median_ms * FRAME_PIXELS_1080P / pixels
    }

    /// [`TimedPass::frame_ms`] in whole microseconds, for plain data that compares exactly.
    pub fn frame_us(&self) -> u32 {
        (self.frame_ms() * 1000.0)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32
    }
}

/// Runs the canned pass on `device`. Blocks for at most about `desc.budget` past the
/// warm-up. Fails when the device cannot build the pass, and on a page, where it cannot wait:
/// there it returns [`RhiError::WouldBlock`] before making anything, and logs no validation
/// error, since asking is not a mistake (the settings probe asks on every first launch).
pub fn run_timed_pass(device: &Device, desc: &TimedPassDesc) -> Result<TimedPass, RhiError> {
    if device.page().on_page() {
        return Err(RhiError::WouldBlock(
            "nothing: the timed pass waits for the GPU, so a page has none",
        ));
    }
    let started = Instant::now();
    let (width, height) = (desc.width.max(1), desc.height.max(1));
    let library = ShaderLibrary::new();
    let mut pipeline_desc =
        GraphicsPipelineDesc::new("euc_rhi.timed_pass", library.stage(SHADER, "vs"));
    pipeline_desc.fragment = Some(library.stage(SHADER, "fs"));
    pipeline_desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    let cache = device.pipeline_cache();
    let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(pipeline_desc), &library);
    // On a WebGPU page a new pipeline is `Pending` until a later poll reads its error scopes
    // (RHI-34); only `Failed` is an error here.
    if cache.status(pipeline) == PipelineStatus::Failed {
        return Err(RhiError::Pipeline(
            cache
                .error(pipeline)
                .unwrap_or_else(|| "the timed pass pipeline failed".into()),
        ));
    }
    let target = device.create_texture(&TextureDesc::d2(
        "euc_rhi.timed_pass.target",
        width,
        height,
        Format::Rgba8Unorm,
        TextureUsage::COLOR_TARGET,
    ))?;
    let pool = if device.caps().timestamps {
        device.create_timestamp_pool(2).ok()
    } else {
        None
    };
    let pass = |timed: bool| {
        let timestamps = pool.filter(|_| timed).map(|pool| PassTimestamps {
            begin: Some(pool.at(0)),
            end: Some(pool.at(1)),
        });
        device.submit_with("euc_rhi.timed_pass", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "euc_rhi.timed_pass".into(),
                color: vec![ColorAttachment::clear(target, [0.0; 4])],
                depth: None,
                timestamps,
            });
            encoder.set_pipeline(pipeline);
            encoder.draw(3, 1, 0, 0);
            encoder.end_render_pass();
            if let (true, Some(pool)) = (timed, pool) {
                encoder.resolve_timestamps(pool, 0, 2);
            }
        });
    };
    let result = (|| {
        for _ in 0..desc.warmup_passes {
            pass(false);
        }
        device.wait_idle()?;
        let mut times = Vec::new();
        let mut clock = PassClock::WallClock;
        let timing = Instant::now();
        while times.len() < desc.passes.max(1) as usize
            && (times.is_empty() || timing.elapsed() < desc.budget)
        {
            let before = Instant::now();
            pass(true);
            device.wait_idle()?;
            let wall_ms = before.elapsed().as_secs_f64() * 1000.0;
            let gpu_ms = match pool {
                Some(pool) => device
                    .read_timestamps(pool, 0, 2)
                    .ok()
                    .map(|ns| (ns[1] - ns[0]) / 1.0e6)
                    .filter(|ms| *ms > 0.0 && ms.is_finite()),
                None => None,
            };
            match gpu_ms {
                Some(ms) => {
                    clock = PassClock::GpuTimestamps;
                    times.push(ms);
                }
                None => times.push(wall_ms),
            }
        }
        times.sort_by(f64::total_cmp);
        Ok::<_, RhiError>((times, clock))
    })();
    device.destroy_texture(target);
    if let Some(pool) = pool {
        device.destroy_timestamp_pool(pool);
    }
    let (times, clock) = result?;
    Ok(TimedPass {
        adapter: device.info().name.clone(),
        width,
        height,
        passes: times.len() as u32,
        median_ms: times[times.len() / 2],
        fastest_ms: times[0],
        clock,
        elapsed: started.elapsed(),
    })
}

/// Runs the canned pass on the best adapter, or `None` when the machine has none.
pub fn run_timed_pass_headless(desc: &TimedPassDesc) -> Result<Option<TimedPass>, RhiError> {
    match Device::headless() {
        Ok(device) => run_timed_pass(&device, desc).map(Some),
        Err(RhiError::NoAdapter) => Ok(None),
        Err(err) => Err(err),
    }
}

/// A full-screen triangle; each pixel runs 64 rounds of a hash and trigonometry, so the pass
/// costs arithmetic rather than bandwidth, and the result depends on every round.
const SHADER: &str = r#"
@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    var p = at.xy * 0.001;
    var acc = vec3<f32>(0.0);
    for (var i = 0u; i < 64u; i = i + 1u) {
        let h = fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.547);
        p = vec2<f32>(cos(p.y * 1.3 + h), sin(p.x * 1.7 - h)) + vec2<f32>(h, 1.0 - h);
        acc = acc + vec3<f32>(h, fract(p.x), fract(p.y)) * 0.015625;
    }
    return vec4<f32>(acc, 1.0);
}
"#;
