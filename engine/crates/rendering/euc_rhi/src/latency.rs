//! Low-latency present (module spec item 15, "Present and low latency"; RHI-07). A
//! [`LatencyProvider`] is the kernel's [`FramePacingHook`]: the frame loop calls
//! [`FramePacingHook::sleep`] before it samples input, and hands it every latency marker.
//!
//! [`FallbackLatency`] is the vendor-neutral provider, the one `wgpu` can have. It tracks each
//! presented frame's submission serial until the GPU finishes it, which gives the kernel its
//! [`LatencyPoint::GpuDone`] markers ([`FallbackLatency::take_gpu_done`]). When it is on, its sleep
//! first waits until at most one earlier frame is still on the GPU, then waits until that frame
//! is predicted to finish, less the time the CPU takes from input sample to submit, so the new
//! frame reaches the GPU as it goes idle and samples its input as late as it can. Off, it only
//! tracks. Vendor SDKs (Reflex, Anti-Lag 2, XeLL) are separate providers (RHI-14).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use euc_kernel::{FramePacingHook, LatencyPoint};

use crate::caps::LatencyBackend;
use crate::device::Device;

/// The time and sleep the fallback provider runs on. [`SystemClock`] in a game; a test drives
/// its own.
pub trait PacingClock: Send + Sync {
    /// Nanoseconds on the latency markers' timeline.
    fn now_ns(&self) -> u64;
    /// Blocks the calling thread for about `ns`.
    fn sleep_ns(&self, ns: u64);
}

/// The engine's monotonic timeline (`euc_platform::now_ns`, which the client marks latency on)
/// and the thread's sleep.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl PacingClock for SystemClock {
    fn now_ns(&self) -> u64 {
        euc_platform::now_ns()
    }

    /// In a browser build the page's one thread cannot sleep (`std::thread::sleep` panics on
    /// wasm32), and nothing there should ask: the fallback provider cannot be turned on
    /// (RHI-34). So a call is a bug, reported once, and returns at once.
    fn sleep_ns(&self, ns: u64) {
        #[cfg(target_arch = "wasm32")]
        {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                tracing::warn!(
                    "euc_rhi: SystemClock::sleep_ns({ns}) on a page, which cannot sleep"
                );
            });
            debug_assert!(false, "SystemClock::sleep_ns on a page (RHI-34)");
        }
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::sleep(std::time::Duration::from_nanos(ns));
    }
}

/// How far the GPU has got through the submission serials. [`Device`] implements it; a test
/// fakes it.
pub trait GpuProgress: Send + Sync {
    /// The newest serial submitted.
    fn submitted(&self) -> u64;
    /// The newest serial the GPU has finished, checking without blocking.
    fn completed(&self) -> u64;
}

impl GpuProgress for Device {
    fn submitted(&self) -> u64 {
        self.submitted_serial()
    }

    fn completed(&self) -> u64 {
        self.poll();
        self.completed_serial()
    }
}

/// A low-latency provider, selected at device creation (module spec item 15).
pub trait LatencyProvider: FramePacingHook {
    fn backend(&self) -> LatencyBackend;
    fn report(&self) -> LatencyReport;
}

/// What a provider has done, for the agent surface and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatencyReport {
    /// Whether it holds frames (`rhi.low_latency`); off, it only reports GPU-done.
    pub enabled: bool,
    /// Frames it was asked to pace.
    pub frames: u64,
    /// Presented frames the GPU has not finished.
    pub in_flight: u32,
    /// How long the last [`FramePacingHook::sleep`] held its frame.
    pub last_sleep_ns: u64,
    /// Sleeps that gave up after [`MAX_SLEEP_NS`].
    pub timeouts: u64,
    /// The estimated GPU time of one frame, 0 until measured.
    pub gpu_frame_ns: u64,
    /// The estimated CPU time from input sample to present, 0 until measured.
    pub cpu_frame_ns: u64,
}

/// The longest one sleep holds a frame, so a hung GPU slows the game instead of stopping it.
pub const MAX_SLEEP_NS: u64 = 100_000_000;
/// How often a sleep checks the GPU while it waits for the queue.
pub const POLL_NS: u64 = 200_000;
/// How much earlier than predicted a frame starts, so a late estimate never idles the GPU.
pub const PACING_MARGIN_NS: u64 = 500_000;
/// Frames tracked at most; older ones are forgotten (a device that never finishes work).
const MAX_TRACKED: usize = 16;

#[derive(Default)]
struct State {
    enabled: bool,
    /// Frames still on the GPU that a frame may sample input with: 1.
    max_queued: usize,
    /// Presented frames the GPU has not finished: frame, serial, present time.
    in_flight: VecDeque<(u64, u64, u64)>,
    /// GPU-done markers not yet taken: frame, time.
    done: Vec<(u64, u64)>,
    last_done_ns: Option<u64>,
    /// The current frame's input sample: frame, time.
    input: Option<(u64, u64)>,
    gpu_ns: Option<u64>,
    cpu_ns: Option<u64>,
    report: LatencyReport,
}

/// One step of an exponential moving average (one eighth of the new sample).
fn smooth(old: Option<u64>, sample: u64) -> u64 {
    match old {
        Some(old) => {
            let old = old as i128;
            (old + (sample as i128 - old) / 8) as u64
        }
        None => sample,
    }
}

/// [`smooth`] with the sample held to twice the estimate, so one hitch (a 200 ms GPU frame, a
/// frame blocked on the device) moves the estimate by an eighth of it, not of the hitch.
fn smooth_clamped(old: Option<u64>, sample: u64) -> u64 {
    let sample = match old {
        Some(old) => sample.min(old.saturating_mul(2).max(POLL_NS)),
        None => sample,
    };
    smooth(old, sample)
}

impl State {
    /// Records every tracked frame the GPU finished by serial `completed`, seen at `now`.
    fn collect(&mut self, completed: u64, now: u64) {
        while let Some(&(frame, serial, presented)) = self.in_flight.front() {
            if serial > completed {
                break;
            }
            self.in_flight.pop_front();
            // Back to back on the GPU, a frame ran from the later of its present and the frame
            // before it finishing.
            let began = self
                .last_done_ns
                .map_or(presented, |done| done.max(presented));
            if self.last_done_ns.is_some() {
                self.gpu_ns = Some(smooth_clamped(self.gpu_ns, now.saturating_sub(began)));
            }
            self.last_done_ns = Some(now);
            self.done.push((frame, now));
        }
        if self.done.len() > MAX_TRACKED {
            let extra = self.done.len() - MAX_TRACKED;
            self.done.drain(..extra);
        }
    }

    /// When the newest frame on the GPU should finish, if it is known.
    fn predicted_free(&self) -> Option<u64> {
        let &(_, _, presented) = self.in_flight.back()?;
        let gpu = self.gpu_ns?;
        // Each frame still on the GPU starts when the one before it finishes.
        let mut free = self.last_done_ns.unwrap_or(presented);
        for &(_, _, presented) in &self.in_flight {
            free = free.max(presented).saturating_add(gpu);
        }
        Some(free)
    }
}

/// The vendor-neutral low-latency provider: a CPU limiter on the GPU's progress.
pub struct FallbackLatency {
    clock: Arc<dyn PacingClock>,
    gpu: Arc<dyn GpuProgress>,
    state: Mutex<State>,
}

impl FallbackLatency {
    /// A provider on `gpu`'s serials and `clock`, off until [`set_enabled`](Self::set_enabled).
    pub fn new(gpu: Arc<dyn GpuProgress>, clock: Arc<dyn PacingClock>) -> Self {
        Self {
            clock,
            gpu,
            state: Mutex::new(State {
                max_queued: 1,
                ..State::default()
            }),
        }
    }

    /// The provider for `device`, on the system clock.
    pub fn for_device(device: &Device) -> Self {
        Self::new(Arc::new(device.clone()), Arc::new(SystemClock))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Turns pacing on or off (`rhi.low_latency`). Off, sleeps return at once and GPU-done is
    /// still reported. In a browser build it stays off: the page cannot sleep (RHI-34).
    pub fn set_enabled(&self, on: bool) {
        let on = on && !cfg!(target_arch = "wasm32");
        let mut state = self.state();
        state.enabled = on;
        state.report.enabled = on;
    }

    pub fn enabled(&self) -> bool {
        self.state().enabled
    }

    /// The GPU-done markers seen since the last call, as frame and time, oldest first, for
    /// `euc_kernel::LatencyLog::mark_gpu_done`. Checks the GPU first.
    pub fn take_gpu_done(&self) -> Vec<(u64, u64)> {
        let completed = self.gpu.completed();
        let now = self.clock.now_ns();
        let mut state = self.state();
        state.collect(completed, now);
        std::mem::take(&mut state.done)
    }
}

impl FramePacingHook for FallbackLatency {
    fn sleep(&self, _frame: u64) {
        let start = self.clock.now_ns();
        let deadline = start.saturating_add(MAX_SLEEP_NS);
        let mut timed_out = false;
        // Wait for the queue: at most `max_queued` frames still on the GPU.
        loop {
            let completed = self.gpu.completed();
            let now = self.clock.now_ns();
            let mut state = self.state();
            state.collect(completed, now);
            if !state.enabled || state.in_flight.len() <= state.max_queued {
                break;
            }
            drop(state);
            if now >= deadline {
                timed_out = true;
                break;
            }
            self.clock.sleep_ns(POLL_NS.min(deadline - now));
        }
        // Then start so the frame reaches the GPU as the frame ahead of it finishes.
        let target = {
            let state = self.state();
            match (
                state.enabled && !timed_out,
                state.predicted_free(),
                state.cpu_ns,
            ) {
                (true, Some(free), Some(cpu)) => Some(
                    free.saturating_sub(cpu.saturating_add(PACING_MARGIN_NS))
                        .min(deadline),
                ),
                _ => None,
            }
        };
        // The prediction can be wrong (a hitch skews the estimates), so the wait still watches
        // the GPU and stops as soon as nothing is left on it.
        if let Some(target) = target {
            loop {
                let completed = self.gpu.completed();
                let now = self.clock.now_ns();
                let mut state = self.state();
                state.collect(completed, now);
                if now >= target || state.in_flight.is_empty() {
                    break;
                }
                drop(state);
                self.clock.sleep_ns(POLL_NS.min(target - now));
            }
        }
        let slept = self.clock.now_ns().saturating_sub(start);
        let mut state = self.state();
        state.report.frames += 1;
        state.report.last_sleep_ns = slept;
        state.report.timeouts += u64::from(timed_out);
    }

    fn marker(&self, frame: u64, point: LatencyPoint, t_ns: u64) {
        match point {
            LatencyPoint::InputSample => self.state().input = Some((frame, t_ns)),
            LatencyPoint::Present => {
                let serial = self.gpu.submitted();
                let mut state = self.state();
                if let Some((input_frame, input_ns)) = state.input.take()
                    && input_frame == frame
                {
                    state.cpu_ns =
                        Some(smooth_clamped(state.cpu_ns, t_ns.saturating_sub(input_ns)));
                }
                state.in_flight.push_back((frame, serial, t_ns));
                if state.in_flight.len() > MAX_TRACKED {
                    state.in_flight.pop_front();
                }
            }
            _ => {}
        }
    }
}

impl LatencyProvider for FallbackLatency {
    fn backend(&self) -> LatencyBackend {
        LatencyBackend::Fallback
    }

    fn report(&self) -> LatencyReport {
        let state = self.state();
        LatencyReport {
            in_flight: state.in_flight.len() as u32,
            gpu_frame_ns: state.gpu_ns.unwrap_or(0),
            cpu_frame_ns: state.cpu_ns.unwrap_or(0),
            ..state.report
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use euc_kernel::LatencyLog;

    use super::*;

    const MS: u64 = 1_000_000;
    const CPU: u64 = 2 * MS;
    const GPU: u64 = 10 * MS;

    #[derive(Default)]
    struct FakeClock(AtomicU64);

    impl PacingClock for FakeClock {
        fn now_ns(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
        fn sleep_ns(&self, ns: u64) {
            self.0.fetch_add(ns.max(1), Ordering::SeqCst);
        }
    }

    /// A GPU that never finishes anything: a pacer that waits on it would wait to its deadline.
    #[cfg(target_family = "wasm")]
    struct StuckGpu;

    #[cfg(target_family = "wasm")]
    impl GpuProgress for StuckGpu {
        fn submitted(&self) -> u64 {
            8
        }
        fn completed(&self) -> u64 {
            0
        }
    }

    /// RHI-34 C6: in a browser build pacing cannot be turned on, so `sleep` returns at once
    /// even with frames stuck on the GPU, and never reaches `SystemClock::sleep_ns` (whose
    /// `debug_assert` would fail the test).
    #[cfg(target_family = "wasm")]
    #[wasm_bindgen_test::wasm_bindgen_test]
    fn a_browser_never_paces() {
        let provider = FallbackLatency::new(Arc::new(StuckGpu), Arc::new(SystemClock));
        provider.set_enabled(true);
        assert!(!provider.enabled());
        for frame in 1..=4 {
            provider.sleep(frame);
        }
        let report = provider.report();
        assert_eq!(report.frames, 4);
        assert_eq!(report.timeouts, 0);
        assert!(report.last_sleep_ns < MAX_SLEEP_NS, "{report:?}");
    }

    /// A GPU that runs each submission after the one before it, for `gpu(index)` nanoseconds.
    struct FakeGpu {
        clock: Arc<FakeClock>,
        /// Start and end of each submission, serial 1 first.
        runs: Mutex<Vec<(u64, u64)>>,
        gpu: Box<dyn Fn(usize) -> u64 + Send + Sync>,
    }

    impl FakeGpu {
        fn submit(&self) {
            let now = self.clock.now_ns();
            let mut runs = self.runs.lock().unwrap();
            let start = runs.last().map_or(now, |&(_, end)| end.max(now));
            let length = (self.gpu)(runs.len());
            runs.push((start, start + length));
        }
        fn unfinished(&self) -> usize {
            let now = self.clock.now_ns();
            self.runs
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.1 > now)
                .count()
        }
    }

    impl GpuProgress for FakeGpu {
        fn submitted(&self) -> u64 {
            self.runs.lock().unwrap().len() as u64
        }
        fn completed(&self) -> u64 {
            let now = self.clock.now_ns();
            let runs = self.runs.lock().unwrap();
            runs.iter().take_while(|r| r.1 <= now).count() as u64
        }
    }

    struct Run {
        /// Input sample to the frame starting on the GPU, per frame.
        input_to_gpu: Vec<u64>,
        /// When each frame sampled input.
        starts: Vec<u64>,
        /// Unfinished submissions right after each submit, this one included.
        unfinished: Vec<usize>,
        elapsed: u64,
        log: LatencyLog,
        provider: Arc<FallbackLatency>,
    }

    /// 60 frames of [`CPU`] work on a [`GPU`]-bound game. The device holds the CPU at three
    /// frames in flight, as `rhi.max_frames_in_flight` does.
    fn run(paced: bool) -> Run {
        run_with(paced, 60, CPU, |_| GPU)
    }

    /// `frames` frames of `cpu` work each on a GPU that takes `gpu(frame)`.
    fn run_with(
        paced: bool,
        frames: usize,
        cpu: u64,
        gpu: impl Fn(usize) -> u64 + Send + Sync + 'static,
    ) -> Run {
        let clock = Arc::new(FakeClock::default());
        let gpu = Arc::new(FakeGpu {
            clock: clock.clone(),
            runs: Mutex::new(Vec::new()),
            gpu: Box::new(gpu),
        });
        let provider = Arc::new(FallbackLatency::new(gpu.clone(), clock.clone()));
        provider.set_enabled(paced);
        let mut log = LatencyLog::new();
        log.set_pacing_hook(Some(provider.clone()));
        let mut input_to_gpu = Vec::new();
        let mut starts = Vec::new();
        let mut unfinished = Vec::new();
        for _ in 0..frames {
            log.pace();
            let input = clock.now_ns();
            starts.push(input);
            log.mark(LatencyPoint::InputSample, input);
            clock.sleep_ns(cpu);
            while gpu.unfinished() >= 3 {
                clock.sleep_ns(POLL_NS);
            }
            log.mark(LatencyPoint::RenderSubmit, clock.now_ns());
            gpu.submit();
            unfinished.push(gpu.unfinished());
            input_to_gpu.push(gpu.runs.lock().unwrap().last().unwrap().0 - input);
            log.mark(LatencyPoint::Present, clock.now_ns());
            for (frame, t) in provider.take_gpu_done() {
                log.mark_gpu_done(frame, t);
            }
        }
        Run {
            input_to_gpu,
            starts,
            unfinished,
            elapsed: clock.now_ns(),
            log,
            provider,
        }
    }

    #[test]
    fn fallback_provider_limits_frames_in_flight() {
        let free = run(false);
        let paced = run(true);
        // Unpaced, the CPU runs ahead until the device stops it: three frames queued, and
        // input waits behind them.
        assert_eq!(free.unfinished[20..].iter().max(), Some(&3));
        assert!(free.input_to_gpu[20..].iter().all(|&ns| ns > 20 * MS));
        // Paced, a frame submits while at most the one ahead of it is still on the GPU, and
        // reaches the GPU soon after it sampled input.
        assert!(
            paced.unfinished.iter().all(|&n| n <= 2),
            "{:?}",
            paced.unfinished
        );
        let late = &paced.input_to_gpu[20..];
        assert!(late.iter().all(|&ns| ns < CPU + 3 * MS), "{late:?}");
        // The GPU stays busy: pacing costs no frame rate.
        assert!(
            paced.elapsed < free.elapsed + 2 * GPU,
            "{} {}",
            paced.elapsed,
            free.elapsed
        );
        let report = paced.provider.report();
        assert!(report.enabled);
        assert_eq!(report.frames, 60);
        assert_eq!(report.timeouts, 0);
        assert!(report.gpu_frame_ns.abs_diff(GPU) < MS, "{report:?}");
        assert!(report.cpu_frame_ns.abs_diff(CPU) < MS, "{report:?}");
        assert!(report.last_sleep_ns > 0, "{report:?}");
        let report = free.provider.report();
        assert!(!report.enabled);
        assert_eq!(report.last_sleep_ns, 0);
    }

    #[test]
    fn markers_appear_in_order() {
        for paced in [false, true] {
            let run = run(paced);
            let done = run.log.last_gpu_done();
            assert!(done.frame >= 55, "paced {paced}: {done:?}");
            let times: Vec<u64> = [
                LatencyPoint::InputSample,
                LatencyPoint::RenderSubmit,
                LatencyPoint::Present,
                LatencyPoint::GpuDone,
            ]
            .map(|p| done.get(p).expect("marked"))
            .to_vec();
            assert!(
                times.windows(2).all(|w| w[0] <= w[1]),
                "paced {paced}: {times:?}"
            );
            // The GPU-done is the frame's own: at least one GPU frame after it submitted.
            let gpu = done
                .between(LatencyPoint::RenderSubmit, LatencyPoint::GpuDone)
                .unwrap();
            assert!(gpu >= GPU, "paced {paced}: {gpu}");
        }
    }

    /// Frame times from the starts, from frame `from` on.
    fn frame_times(run: &Run, from: usize) -> Vec<u64> {
        run.starts[from..].windows(2).map(|w| w[1] - w[0]).collect()
    }

    #[test]
    fn one_gpu_hitch_does_not_hold_the_frame_rate_down() {
        const HITCH: usize = 30;
        let gpu = |i: usize| if i == HITCH { 200 * MS } else { 5 * MS };
        let free = run_with(false, 120, CPU, gpu);
        let paced = run_with(true, 120, CPU, gpu);
        // A few frames after the hitch, paced frames are back at the GPU's 5 ms.
        let after = frame_times(&paced, HITCH + 6);
        assert!(after.iter().all(|&t| t < 6 * MS), "{after:?}");
        assert!(
            paced.elapsed < free.elapsed + 10 * MS,
            "{} {}",
            paced.elapsed,
            free.elapsed
        );
        // A CPU-bound game (5 ms CPU, 1 ms GPU) keeps its CPU rate through a hitch.
        let gpu = |i: usize| if i == HITCH { 200 * MS } else { MS };
        let free = run_with(false, 120, 5 * MS, gpu);
        let paced = run_with(true, 120, 5 * MS, gpu);
        let after = frame_times(&paced, HITCH + 6);
        assert!(after.iter().all(|&t| t < 6 * MS), "{after:?}");
        assert!(
            paced.elapsed < free.elapsed + 10 * MS,
            "{} {}",
            paced.elapsed,
            free.elapsed
        );
    }

    #[test]
    fn a_hung_gpu_times_the_sleep_out() {
        struct Hung;
        impl GpuProgress for Hung {
            fn submitted(&self) -> u64 {
                5
            }
            fn completed(&self) -> u64 {
                0
            }
        }
        let clock = Arc::new(FakeClock::default());
        let provider = FallbackLatency::new(Arc::new(Hung), clock.clone());
        provider.set_enabled(true);
        for frame in 1..=3 {
            provider.marker(frame, LatencyPoint::Present, clock.now_ns());
        }
        provider.sleep(4);
        let report = provider.report();
        assert_eq!(report.timeouts, 1);
        assert!(clock.now_ns() >= MAX_SLEEP_NS && clock.now_ns() < MAX_SLEEP_NS + MS);
        assert_eq!(provider.take_gpu_done(), []);
    }

    /// A GPU with five submissions that finishes none.
    struct Stuck;
    impl GpuProgress for Stuck {
        fn submitted(&self) -> u64 {
            5
        }
        fn completed(&self) -> u64 {
            0
        }
    }

    #[test]
    fn times_at_the_end_of_the_clock_saturate() {
        // The deadline: a sleep that starts ten nanoseconds before the clock's end.
        let clock = Arc::new(FakeClock(AtomicU64::new(u64::MAX - 10)));
        let provider = FallbackLatency::new(Arc::new(Stuck), clock.clone());
        provider.set_enabled(true);
        for frame in 1..=3 {
            provider.marker(frame, LatencyPoint::Present, clock.now_ns());
        }
        provider.sleep(4);
        assert_eq!(provider.report().timeouts, 1);
        assert_eq!(clock.now_ns(), u64::MAX);

        // The prediction: a frame presented at the clock's end, and a CPU estimate as large.
        let clock = Arc::new(FakeClock::default());
        let provider = FallbackLatency::new(Arc::new(Stuck), clock.clone());
        provider.set_enabled(true);
        {
            let mut state = provider.state();
            state.in_flight.push_back((1, 1, u64::MAX - 5));
            state.gpu_ns = Some(10);
            state.cpu_ns = Some(u64::MAX);
            assert_eq!(state.predicted_free(), Some(u64::MAX));
        }
        provider.sleep(2);
        assert_eq!(provider.report().timeouts, 0);
        assert_eq!(clock.now_ns(), 0, "a start time of zero is already here");
    }
}
