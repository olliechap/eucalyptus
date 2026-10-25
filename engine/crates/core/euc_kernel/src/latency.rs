//! Latency markers (module spec item 12): when each frame sampled input, started and ended its
//! simulation, submitted its render and presented, in nanoseconds from a clock the caller owns
//! (the client uses `euc_platform::now_ns`). The kernel never reads a clock here; it is given
//! each time.
//!
//! A [`FramePacingHook`] (the RHI's low-latency provider) sees every marker as it is recorded
//! and may hold a frame's start before it samples input ([`LatencyLog::pace`]). The kernel owns
//! the trait so the RHI, in a higher layer, can register one without the kernel depending on it.

use std::sync::Arc;

/// A point in a frame's life, in the order a frame passes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LatencyPoint {
    InputSample = 0,
    SimStart = 1,
    SimEnd = 2,
    /// Look input re-sampled for the camera just before `Extract` (input's late latch).
    LateLatch = 3,
    RenderSubmit = 4,
    Present = 5,
    /// The GPU finished the frame's work. It usually arrives after the frame presented, so it
    /// is recorded with [`LatencyLog::mark_gpu_done`] on the frame it belongs to.
    GpuDone = 6,
}

impl LatencyPoint {
    pub const ALL: [LatencyPoint; 7] = [
        LatencyPoint::InputSample,
        LatencyPoint::SimStart,
        LatencyPoint::SimEnd,
        LatencyPoint::LateLatch,
        LatencyPoint::RenderSubmit,
        LatencyPoint::Present,
        LatencyPoint::GpuDone,
    ];
}

/// Frame pacing the kernel calls into: before a frame samples input, and at each latency marker.
/// The RHI's low-latency provider implements it (rendering/rhi.md, "Present and low latency").
pub trait FramePacingHook: Send + Sync {
    /// Called before frame `frame` samples input. It may block the calling thread to hold the
    /// frame's start, so the frame reaches the GPU when the GPU is free.
    fn sleep(&self, frame: u64);
    /// `point` was recorded for frame `frame` at `t_ns`, on the log's clock.
    fn marker(&self, frame: u64, point: LatencyPoint, t_ns: u64);
}

/// One frame's markers. A point the frame did not pass (no input this frame, a headless app
/// that never presents) is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatencyMarkers {
    /// Which marker set this is, counting from 1. 0 means no frame has been marked yet.
    pub frame: u64,
    times: [Option<u64>; 7],
}

/// The spans [`LatencyMarkers::metrics`] reports, as `(metric name, from, to)`.
pub const LATENCY_SPANS: [(&str, LatencyPoint, LatencyPoint); 7] = [
    (
        "euc.kernel.latency.input_to_sim_us",
        LatencyPoint::InputSample,
        LatencyPoint::SimStart,
    ),
    (
        "euc.kernel.latency.sim_us",
        LatencyPoint::SimStart,
        LatencyPoint::SimEnd,
    ),
    (
        "euc.kernel.latency.sim_to_submit_us",
        LatencyPoint::SimEnd,
        LatencyPoint::RenderSubmit,
    ),
    (
        "euc.kernel.latency.submit_to_present_us",
        LatencyPoint::RenderSubmit,
        LatencyPoint::Present,
    ),
    (
        "euc.kernel.latency.input_to_present_us",
        LatencyPoint::InputSample,
        LatencyPoint::Present,
    ),
    (
        "euc.kernel.latency.input_to_latch_us",
        LatencyPoint::InputSample,
        LatencyPoint::LateLatch,
    ),
    (
        "euc.kernel.latency.submit_to_gpu_done_us",
        LatencyPoint::RenderSubmit,
        LatencyPoint::GpuDone,
    ),
];

impl LatencyMarkers {
    pub fn get(&self, point: LatencyPoint) -> Option<u64> {
        self.times[point as usize]
    }

    /// Nanoseconds from `from` to `to`, when the frame passed both.
    pub fn between(&self, from: LatencyPoint, to: LatencyPoint) -> Option<u64> {
        Some(self.get(to)?.saturating_sub(self.get(from)?))
    }

    /// Each of [`LATENCY_SPANS`] in microseconds, `None` where the frame missed a point.
    pub fn metrics(&self) -> [(&'static str, Option<u64>); 7] {
        LATENCY_SPANS.map(|(name, from, to)| (name, self.between(from, to).map(|ns| ns / 1_000)))
    }
}

/// How many finished frames wait for their [`LatencyPoint::GpuDone`]: the GPU can be this many
/// frames behind the CPU and still have its finish recorded.
pub const GPU_DONE_DEPTH: usize = 4;

/// The frame being marked and the last one finished. A frame finishes when it presents, or
/// when a point comes round again (the next frame's input sample, or a headless app's next
/// sim start). [`LatencyPoint::GpuDone`] never finishes a frame: the GPU finishes a frame after
/// it presented, often after later frames did, so the log keeps the last
/// [`GPU_DONE_DEPTH`] submitted frames until their GPU-done comes, and
/// [`last_gpu_done`](Self::last_gpu_done) is the newest frame with every marker.
#[derive(Clone, Default)]
pub struct LatencyLog {
    current: LatencyMarkers,
    last: LatencyMarkers,
    /// Finished frames that submitted and wait for their GPU-done, oldest first.
    waiting: std::collections::VecDeque<LatencyMarkers>,
    gpu_done: LatencyMarkers,
    frames: u64,
    hook: Option<Arc<dyn FramePacingHook>>,
}

impl std::fmt::Debug for LatencyLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LatencyLog")
            .field("current", &self.current)
            .field("last", &self.last)
            .field("gpu_done", &self.gpu_done)
            .field("frames", &self.frames)
            .field("hook", &self.hook.is_some())
            .finish()
    }
}

impl LatencyLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `point` at `t_ns`. [`LatencyPoint::GpuDone`] goes to the oldest frame that
    /// submitted and has no GPU-done yet, as [`mark_gpu_done`](Self::mark_gpu_done) does.
    pub fn mark(&mut self, point: LatencyPoint, t_ns: u64) {
        if point == LatencyPoint::GpuDone {
            let submitted = |m: &LatencyMarkers| {
                m.frame != 0
                    && m.get(LatencyPoint::RenderSubmit).is_some()
                    && m.get(LatencyPoint::GpuDone).is_none()
            };
            let frame = self
                .waiting
                .front()
                .or(Some(&self.current).filter(|m| submitted(m)))
                .map(|m| m.frame);
            if let Some(frame) = frame {
                self.mark_gpu_done(frame, t_ns);
            }
            return;
        }
        let started = self.current.frame != 0;
        if started
            && self.current.times[point as usize..LatencyPoint::GpuDone as usize]
                .iter()
                .any(Option::is_some)
        {
            self.finish();
        }
        if self.current.frame == 0 {
            self.frames += 1;
            self.current.frame = self.frames;
        }
        self.current.times[point as usize] = Some(t_ns);
        let frame = self.current.frame;
        if point == LatencyPoint::Present {
            self.finish();
        }
        if let Some(hook) = &self.hook {
            hook.marker(frame, point, t_ns);
        }
    }

    /// Records that the GPU finished frame `frame` at `t_ns`: the frame being marked, or one of
    /// the last [`GPU_DONE_DEPTH`] finished frames that submitted. Frames older than it stop
    /// waiting, since the GPU finishes in order. It never finishes a frame. Returns whether it
    /// was recorded.
    pub fn mark_gpu_done(&mut self, frame: u64, t_ns: u64) -> bool {
        const AT: usize = LatencyPoint::GpuDone as usize;
        if frame == 0 {
            return false;
        }
        if self.current.frame == frame {
            self.current.times[AT] = Some(t_ns);
            self.waiting.clear();
        } else if let Some(i) = self.waiting.iter().position(|m| m.frame == frame) {
            let mut markers = self.waiting.drain(..=i).next_back().unwrap_or_default();
            markers.times[AT] = Some(t_ns);
            if self.last.frame == frame {
                self.last.times[AT] = Some(t_ns);
            }
            self.gpu_done = markers;
        } else {
            return false;
        }
        if let Some(hook) = &self.hook {
            hook.marker(frame, LatencyPoint::GpuDone, t_ns);
        }
        true
    }

    /// The newest frame the GPU finished, with all its markers. Its frame is 0 before the
    /// first GPU-done.
    pub fn last_gpu_done(&self) -> &LatencyMarkers {
        &self.gpu_done
    }

    /// Hands every marker from now on to `hook`, and lets [`pace`](Self::pace) call it. `None`
    /// takes it away.
    pub fn set_pacing_hook(&mut self, hook: Option<Arc<dyn FramePacingHook>>) {
        self.hook = hook;
    }

    /// The frame the next marker that starts a frame belongs to.
    pub fn next_frame(&self) -> u64 {
        self.frames + 1
    }

    /// Lets the pacing hook hold the next frame's start; call it before the frame samples input.
    /// Without a hook it returns at once.
    pub fn pace(&self) {
        if let Some(hook) = &self.hook {
            hook.sleep(self.next_frame());
        }
    }

    fn finish(&mut self) {
        self.last = std::mem::take(&mut self.current);
        if self.last.get(LatencyPoint::GpuDone).is_some() {
            self.gpu_done = self.last;
        } else if self.last.get(LatencyPoint::RenderSubmit).is_some() {
            self.waiting.push_back(self.last);
            if self.waiting.len() > GPU_DONE_DEPTH {
                self.waiting.pop_front();
            }
        }
    }

    /// The last finished frame's markers.
    pub fn last(&self) -> &LatencyMarkers {
        &self.last
    }

    /// The markers of the frame being marked so far.
    pub fn current(&self) -> &LatencyMarkers {
        &self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_recorded_in_order() {
        let mut log = LatencyLog::new();
        for (i, point) in LatencyPoint::ALL.into_iter().enumerate() {
            log.mark(point, 1_000 * (i as u64 + 1));
        }
        let last = *log.last();
        assert_eq!(last.frame, 1);
        let times: Vec<Option<u64>> = LatencyPoint::ALL.map(|p| last.get(p)).to_vec();
        assert_eq!(
            times,
            [
                Some(1_000),
                Some(2_000),
                Some(3_000),
                Some(4_000),
                Some(5_000),
                Some(6_000),
                Some(7_000)
            ]
        );
        assert_eq!(
            last.between(LatencyPoint::InputSample, LatencyPoint::Present),
            Some(5_000)
        );
        assert_eq!(
            last.between(LatencyPoint::SimEnd, LatencyPoint::LateLatch),
            Some(1_000)
        );
        assert_eq!(log.current().frame, 0, "presenting finished the frame");
        assert_eq!(
            last.between(LatencyPoint::RenderSubmit, LatencyPoint::GpuDone),
            Some(2_000)
        );

        log.mark(LatencyPoint::InputSample, 7_000);
        assert_eq!(log.current().frame, 2);
        assert_eq!(log.last().frame, 1);
    }

    #[test]
    fn missing_marker_is_none() {
        // A headless app marks only its sim: each sim start finishes the frame before it.
        let mut log = LatencyLog::new();
        log.mark(LatencyPoint::SimStart, 10_000);
        log.mark(LatencyPoint::SimEnd, 14_000);
        log.mark(LatencyPoint::SimStart, 20_000);
        let last = log.last();
        assert_eq!(last.frame, 1);
        assert_eq!(last.get(LatencyPoint::InputSample), None);
        assert_eq!(last.get(LatencyPoint::Present), None);
        assert_eq!(
            last.between(LatencyPoint::InputSample, LatencyPoint::Present),
            None
        );
        let metrics = last.metrics();
        assert_eq!(metrics[1], ("euc.kernel.latency.sim_us", Some(4)));
        assert_eq!(metrics[4], ("euc.kernel.latency.input_to_present_us", None));
    }

    /// Records what a pacing hook is told, and counts its sleeps.
    #[derive(Default)]
    struct Recorder {
        seen: std::sync::Mutex<Vec<(u64, LatencyPoint, u64)>>,
        sleeps: std::sync::Mutex<Vec<u64>>,
    }

    impl FramePacingHook for Recorder {
        fn sleep(&self, frame: u64) {
            self.sleeps.lock().unwrap().push(frame);
        }
        fn marker(&self, frame: u64, point: LatencyPoint, t_ns: u64) {
            self.seen.lock().unwrap().push((frame, point, t_ns));
        }
    }

    #[test]
    fn gpu_done_lands_on_its_frame_after_present() {
        let mut log = LatencyLog::new();
        let frame = |log: &mut LatencyLog, t: u64| {
            log.mark(LatencyPoint::InputSample, t);
            log.mark(LatencyPoint::RenderSubmit, t + 100);
            log.mark(LatencyPoint::Present, t + 200);
        };
        frame(&mut log, 1_000);
        frame(&mut log, 2_000);
        // Frame 1 finishes on the GPU after frame 2 presented: it still lands on frame 1.
        assert!(log.mark_gpu_done(1, 2_500));
        assert_eq!(log.last_gpu_done().frame, 1);
        assert_eq!(
            log.last_gpu_done()
                .between(LatencyPoint::RenderSubmit, LatencyPoint::GpuDone),
            Some(1_400)
        );
        assert_eq!(log.last().get(LatencyPoint::GpuDone), None);
        assert!(log.mark_gpu_done(2, 2_600));
        assert_eq!(log.last().get(LatencyPoint::GpuDone), Some(2_600));
        assert_eq!(log.last_gpu_done().frame, 2);
        assert!(!log.mark_gpu_done(1, 2_700), "frame 1 was already done");
        // A GPU-done never starts or finishes a frame.
        assert_eq!(log.current().frame, 0);
        log.mark(LatencyPoint::InputSample, 3_000);
        log.mark(LatencyPoint::RenderSubmit, 3_100);
        assert!(log.mark_gpu_done(3, 3_150));
        assert_eq!(log.current().get(LatencyPoint::GpuDone), Some(3_150));
        log.mark(LatencyPoint::Present, 3_200);
        assert_eq!(log.last().frame, 3);
        assert_eq!(log.last_gpu_done().get(LatencyPoint::Present), Some(3_200));
        // The plain mark finds the oldest frame still waiting on the GPU.
        frame(&mut log, 4_000);
        frame(&mut log, 5_000);
        log.mark(LatencyPoint::GpuDone, 5_500);
        assert_eq!(log.last_gpu_done().frame, 4);
        assert_eq!(log.last().get(LatencyPoint::GpuDone), None);
        // A frame further behind than the depth is forgotten.
        for i in 0..=GPU_DONE_DEPTH as u64 {
            frame(&mut log, 6_000 + 1_000 * i);
        }
        assert!(!log.mark_gpu_done(6, 20_000));
        assert!(log.mark_gpu_done(7, 20_000));
    }

    #[test]
    fn the_pacing_hook_sees_markers_in_order_and_sleeps_first() {
        let hook = Arc::new(Recorder::default());
        let mut log = LatencyLog::new();
        log.set_pacing_hook(Some(hook.clone()));
        for f in 0..2u64 {
            log.pace();
            let t = f * 10_000;
            log.mark(LatencyPoint::InputSample, t);
            log.mark(LatencyPoint::SimStart, t + 1);
            log.mark(LatencyPoint::RenderSubmit, t + 2);
            log.mark(LatencyPoint::Present, t + 3);
            log.mark_gpu_done(f + 1, t + 4);
        }
        assert_eq!(*hook.sleeps.lock().unwrap(), [1, 2]);
        let seen = hook.seen.lock().unwrap();
        let points: Vec<LatencyPoint> = seen.iter().take(5).map(|s| s.1).collect();
        assert_eq!(
            points,
            [
                LatencyPoint::InputSample,
                LatencyPoint::SimStart,
                LatencyPoint::RenderSubmit,
                LatencyPoint::Present,
                LatencyPoint::GpuDone
            ]
        );
        assert!(seen.windows(2).all(|w| (w[0].0, w[0].2) < (w[1].0, w[1].2)));
        assert_eq!(seen.last().unwrap().0, 2);
    }
}
