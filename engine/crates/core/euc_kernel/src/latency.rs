//! Latency markers (module spec item 12): when each frame sampled input, started and ended its
//! simulation, submitted its render and presented, in nanoseconds from a clock the caller owns
//! (the client uses `euc_platform::now_ns`). The kernel never reads a clock here; it is given
//! each time.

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
}

impl LatencyPoint {
    pub const ALL: [LatencyPoint; 6] = [
        LatencyPoint::InputSample,
        LatencyPoint::SimStart,
        LatencyPoint::SimEnd,
        LatencyPoint::LateLatch,
        LatencyPoint::RenderSubmit,
        LatencyPoint::Present,
    ];
}

/// One frame's markers. A point the frame did not pass (no input this frame, a headless app
/// that never presents) is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatencyMarkers {
    /// Which marker set this is, counting from 1. 0 means no frame has been marked yet.
    pub frame: u64,
    times: [Option<u64>; 6],
}

/// The spans [`LatencyMarkers::metrics`] reports, as `(metric name, from, to)`.
pub const LATENCY_SPANS: [(&str, LatencyPoint, LatencyPoint); 6] = [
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
    pub fn metrics(&self) -> [(&'static str, Option<u64>); 6] {
        LATENCY_SPANS.map(|(name, from, to)| (name, self.between(from, to).map(|ns| ns / 1_000)))
    }
}

/// The frame being marked and the last one finished. A frame finishes when it presents, or
/// when a point comes round again (the next frame's input sample, or a headless app's next
/// sim start).
#[derive(Clone, Debug, Default)]
pub struct LatencyLog {
    current: LatencyMarkers,
    last: LatencyMarkers,
    frames: u64,
}

impl LatencyLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `point` at `t_ns`.
    pub fn mark(&mut self, point: LatencyPoint, t_ns: u64) {
        let started = self.current.frame != 0;
        if started
            && self.current.times[point as usize..]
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
        if point == LatencyPoint::Present {
            self.finish();
        }
    }

    fn finish(&mut self) {
        self.last = std::mem::take(&mut self.current);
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
                Some(6_000)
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
}
