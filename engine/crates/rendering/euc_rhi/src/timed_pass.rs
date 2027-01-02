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
    if crate::page::on_page(device) {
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

/// The most canned passes one submit of a [`TimedPassProbe`] carries (SET-15): the probe's GPU
/// work is spread over frames, so a weak GPU never stalls one frame for the whole probe.
pub const PROBE_PASSES_PER_SUBMIT: u32 = 2;

/// The canned pass started without waiting (SET-14): what a page runs, where
/// [`run_timed_pass`] cannot wait. [`TimedPassProbe::poll`] it once a frame until it answers.
///
/// Its pipeline is made at once. Once it is ready, each poll submits at most
/// [`PROBE_PASSES_PER_SUBMIT`] passes, one submit a poll (SET-15): the warm-up passes first,
/// then, from the next poll on, the timed ones in batches. A batch is timed from its first pass's
/// begin to its last pass's end and divided by its passes, since a browser quantises timestamps
/// (Chrome to 100 µs) and drops a zero-length pass. The last batch's submit resolves and reads
/// every timestamp. `desc.budget` does not apply, since nothing waits. It needs GPU timestamps:
/// a device without them gets [`RhiError::Unsupported`] from [`start_timed_pass`], since a page
/// cannot time the pass by the wall clock without waiting for it.
pub struct TimedPassProbe {
    device: Device,
    width: u32,
    height: u32,
    warmup_passes: u32,
    passes: u32,
    pipeline: crate::PipelineHandle,
    target: Option<crate::Texture>,
    pool: Option<crate::TimestampPool>,
    readback: Option<crate::TimestampReadback>,
    /// Warm-up passes submitted so far.
    warmed: u32,
    /// Timed passes submitted so far, in batches of these sizes.
    batches: Vec<u32>,
    /// The most passes one submit carried.
    most_in_a_submit: u32,
    started: Instant,
    answered: bool,
}

/// Starts the canned pass on `device` without waiting for anything (see [`TimedPassProbe`]).
/// Works natively too; a native caller that can wait gets a steadier answer from
/// [`run_timed_pass`], whose wall-clock budget runs more passes.
pub fn start_timed_pass(device: &Device, desc: &TimedPassDesc) -> Result<TimedPassProbe, RhiError> {
    if let Some(lost) = device.lost_info() {
        return Err(RhiError::DeviceLost(lost.reason));
    }
    if !device.caps().timestamps {
        return Err(RhiError::Unsupported(
            "GPU timestamps: the timed pass cannot be read without waiting otherwise",
        ));
    }
    let library = ShaderLibrary::new();
    let mut pipeline_desc =
        GraphicsPipelineDesc::new("euc_rhi.timed_pass", library.stage(SHADER, "vs"));
    pipeline_desc.fragment = Some(library.stage(SHADER, "fs"));
    pipeline_desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    let pipeline = device
        .pipeline_cache()
        .get_or_create(&PipelineDesc::Graphics(pipeline_desc), &library);
    Ok(TimedPassProbe {
        device: device.clone(),
        width: desc.width.max(1),
        height: desc.height.max(1),
        warmup_passes: desc.warmup_passes,
        passes: desc.passes.max(1),
        pipeline,
        target: None,
        pool: None,
        readback: None,
        warmed: 0,
        batches: Vec::new(),
        most_in_a_submit: 0,
        started: Instant::now(),
        answered: false,
    })
}

/// The timed batches' sizes for `passes` timed passes: [`PROBE_PASSES_PER_SUBMIT`] each, the
/// last one what is left.
pub fn probe_batches(passes: u32) -> Vec<u32> {
    let passes = passes.max(1);
    (0..passes.div_ceil(PROBE_PASSES_PER_SUBMIT))
        .map(|i| (passes - i * PROBE_PASSES_PER_SUBMIT).min(PROBE_PASSES_PER_SUBMIT))
        .collect()
}

/// Milliseconds a pass from each batch's span: `ns` holds a begin and an end a batch, in
/// nanoseconds, and `batches` the passes in each. A span that reads 0 or less (quantised away)
/// is dropped.
pub fn batch_pass_ms(ns: &[f64], batches: &[u32]) -> Vec<f64> {
    ns.as_chunks::<2>()
        .0
        .iter()
        .zip(batches)
        .map(|([begin, end], &n)| (end - begin) / 1.0e6 / f64::from(n.max(1)))
        .filter(|ms| *ms > 0.0 && ms.is_finite())
        .collect()
}

impl TimedPassProbe {
    /// The timing once the GPU has run the passes, `None` before. Never blocks: it polls the
    /// device without waiting, and submits the next passes once their pipeline is ready (on a
    /// page a pipeline settles on a later poll), at most one submit a poll. Answers once; later
    /// calls return `None`.
    pub fn poll(&mut self) -> Option<Result<TimedPass, RhiError>> {
        if self.answered {
            return None;
        }
        self.device.poll();
        let answer = match self.readback.as_mut() {
            None => self.submit_next().err().map(Err),
            Some(readback) => readback
                .try_take()
                .map(|read| read.and_then(|ns| self.timing(&ns))),
        };
        if answer.is_some() {
            self.answered = true;
            self.free();
        }
        answer
    }

    /// The most passes one of its submits carried so far: at most
    /// [`PROBE_PASSES_PER_SUBMIT`].
    pub fn most_passes_in_a_submit(&self) -> u32 {
        self.most_in_a_submit
    }

    /// Submits the next passes once the pipeline is ready; `Ok` while it is still pending.
    fn submit_next(&mut self) -> Result<(), RhiError> {
        let cache = self.device.pipeline_cache();
        match cache.status(self.pipeline) {
            PipelineStatus::Pending => return Ok(()),
            PipelineStatus::Failed => {
                return Err(RhiError::Pipeline(
                    cache
                        .error(self.pipeline)
                        .unwrap_or_else(|| "the timed pass pipeline failed".into()),
                ))
            }
            PipelineStatus::Ready => {}
        }
        let device = &self.device;
        let all = probe_batches(self.passes);
        let slots = all.len() as u32 * 2;
        if self.target.is_none() {
            self.target = Some(device.create_texture(&TextureDesc::d2(
                "euc_rhi.timed_pass.target",
                self.width,
                self.height,
                Format::Rgba8Unorm,
                TextureUsage::COLOR_TARGET,
            ))?);
            self.pool = Some(device.create_timestamp_pool(slots)?);
        }
        let (Some(target), Some(pool)) = (self.target, self.pool) else {
            return Ok(());
        };
        let pipeline = self.pipeline;
        // The warm-up first, a submit of its own, so the timed passes start a frame later.
        if self.warmed < self.warmup_passes {
            let n = (self.warmup_passes - self.warmed).min(PROBE_PASSES_PER_SUBMIT);
            device.submit_with("euc_rhi.timed_pass", |encoder| {
                for _ in 0..n {
                    draw_pass(encoder, target, pipeline, None);
                }
            });
            self.warmed += n;
            self.most_in_a_submit = self.most_in_a_submit.max(n);
            return Ok(());
        }
        let batch = self.batches.len() as u32;
        let n = all[batch as usize];
        let last = batch as usize + 1 == all.len();
        let mut readback = None;
        device.submit_with("euc_rhi.timed_pass", |encoder| {
            for pass in 0..n {
                let timestamps = PassTimestamps {
                    begin: (pass == 0).then(|| pool.at(batch * 2)),
                    end: (pass + 1 == n).then(|| pool.at(batch * 2 + 1)),
                };
                draw_pass(encoder, target, pipeline, Some(timestamps));
            }
            if last {
                encoder.resolve_timestamps(pool, 0, slots);
                readback = Some(encoder.read_timestamps(pool, 0, slots));
            }
        });
        self.batches.push(n);
        self.most_in_a_submit = self.most_in_a_submit.max(n);
        if let Some(readback) = readback {
            self.readback = Some(readback?);
        }
        Ok(())
    }

    /// The timing from the batches' timestamps, in nanoseconds.
    fn timing(&self, ns: &[f64]) -> Result<TimedPass, RhiError> {
        let mut times = batch_pass_ms(ns, &self.batches);
        if times.is_empty() {
            return Err(RhiError::Readback(
                "the timed pass read no time: its timestamps were empty".into(),
            ));
        }
        times.sort_by(f64::total_cmp);
        Ok(TimedPass {
            adapter: self.device.info().name.clone(),
            width: self.width,
            height: self.height,
            passes: self.batches.iter().sum(),
            median_ms: times[times.len() / 2],
            fastest_ms: times[0],
            clock: PassClock::GpuTimestamps,
            elapsed: self.started.elapsed(),
        })
    }

    fn free(&mut self) {
        if let Some(target) = self.target.take() {
            self.device.destroy_texture(target);
        }
        if let Some(pool) = self.pool.take() {
            self.device.destroy_timestamp_pool(pool);
        }
        self.readback = None;
    }
}

/// One canned pass into `target`, between `timestamps` when it is timed.
fn draw_pass(
    encoder: &mut crate::CommandEncoder,
    target: crate::Texture,
    pipeline: crate::PipelineHandle,
    timestamps: Option<PassTimestamps>,
) {
    encoder.begin_render_pass(&RenderPassDesc {
        label: "euc_rhi.timed_pass".into(),
        color: vec![ColorAttachment::clear(target, [0.0; 4])],
        depth: None,
        timestamps,
    });
    encoder.set_pipeline(pipeline);
    encoder.draw(3, 1, 0, 0);
    encoder.end_render_pass();
}

impl Drop for TimedPassProbe {
    /// A probe dropped before it answered frees its target and pool; the GPU keeps them until
    /// the passes it submitted have finished.
    fn drop(&mut self) {
        self.free();
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_submits_its_passes_two_at_a_time() {
        assert_eq!(probe_batches(8), [2, 2, 2, 2]);
        assert_eq!(probe_batches(5), [2, 2, 1]);
        assert_eq!(probe_batches(0), [1]);
        assert!(probe_batches(64)
            .iter()
            .all(|&n| n <= PROBE_PASSES_PER_SUBMIT));
    }

    /// SET-15 L3: passes of 60 µs each read as 0 or 100 µs at Chrome's 100 µs quantum, so
    /// timed one by one a fast GPU reads 0 (dropped) or 100 µs. A batch's span over its passes
    /// keeps a reading in the right range.
    #[test]
    fn a_batch_span_times_passes_shorter_than_the_quantum() {
        let quantum = 100_000.0;
        let quantise = |ns: f64| (ns / quantum).floor() * quantum;
        // Two batches of two 60 µs passes, starting at 1.03 ms and 2.07 ms.
        let mut ns = Vec::new();
        for start in [1_030_000.0, 2_070_000.0] {
            ns.push(quantise(start));
            ns.push(quantise(start + 2.0 * 60_000.0));
        }
        let ms = batch_pass_ms(&ns, &[2, 2]);
        assert_eq!(ms.len(), 2, "no batch was dropped");
        for pass in ms {
            assert!((0.04..=0.1).contains(&pass), "{pass} ms");
        }
        // Timed one by one, the same passes read nothing: both spans fall in one quantum.
        let single = [quantise(1_030_000.0), quantise(1_090_000.0)];
        assert!(batch_pass_ms(&single, &[1]).is_empty());
    }
}
