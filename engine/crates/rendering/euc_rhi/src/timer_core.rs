//! The pass timer's backend-neutral half (RHI-02, moved here by RHI-12c): which passes a frame
//! timed, the frames whose times are on their way back, and the offset that puts GPU times on the CPU
//! clock ([`PassTimes`]), with the reading of timestamp bytes ([`ticks`], [`ticks_to_ns`]).
//!
//! Each backend glues it to its own timestamp pool and readback: `euc_rhi` and `euc_rhi_vulkan`
//! have the same calls (`timed_pass`, `take_resolved_passes`) over it. Not used outside the RHI's
//! backends.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

use web_time::Instant;

use crate::RhiError;

/// Timed passes per frame. Past it, [`crate::Device::timed_pass`] returns `None` for the frame.
pub const MAX_TIMED_PASSES: u32 = 64;

/// How often the GPU-to-CPU offset is measured again, in CPU nanoseconds.
pub const CALIBRATION_INTERVAL_NS: u64 = 1_000_000_000;

/// The slot after every pass's pair. Pass `i` writes slots `2i` and `2i + 1`.
pub const CALIBRATION_SLOT: u32 = MAX_TIMED_PASSES * 2;
/// The slots of a timer's pool.
pub const POOL_SLOTS: u32 = CALIBRATION_SLOT + 1;

/// One timed pass of a finished frame, on the CPU clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedPass {
    pub name: &'static str,
    pub begin_ns: u64,
    pub end_ns: u64,
    pub frame: u64,
}

/// The clock resolved passes are on.
pub type CpuClock = Arc<dyn Fn() -> u64 + Send + Sync>;

fn device_epoch_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    u64::try_from(epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// The passes one frame timed: each one's name and frame, in recording order.
pub type TimedPasses = Vec<(&'static str, u64)>;

/// A frame to resolve ([`PassTimes::take_open`]).
pub struct OpenFrame {
    pub passes: TimedPasses,
    pub clock: CpuClock,
    /// The calibration slot must be written too.
    pub calibrate: bool,
}

/// A frame's times, in nanoseconds on the GPU clock.
pub struct Landed {
    /// By slot.
    pub ns: Vec<f64>,
    /// The calibration slot, where the frame wrote it.
    pub calibration: Option<f64>,
}

struct PendingFrame<R> {
    passes: TimedPasses,
    readback: R,
    /// The CPU clock at the submit that wrote the calibration slot.
    calibrated_at: Option<u64>,
}

/// The timer's state, over a backend's readback `R`.
pub struct PassTimes<R> {
    /// This frame's passes.
    open: TimedPasses,
    pending: VecDeque<PendingFrame<R>>,
    /// Emptied lists, reused for later frames.
    spare: Vec<TimedPasses>,
    /// CPU minus GPU nanoseconds.
    offset_ns: Option<i128>,
    last_calibration: Option<u64>,
    clock: CpuClock,
}

impl<R> Default for PassTimes<R> {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            pending: VecDeque::new(),
            spare: Vec::new(),
            offset_ns: None,
            last_calibration: None,
            clock: Arc::new(device_epoch_ns),
        }
    }
}

impl<R> PassTimes<R> {
    /// The begin and end slots of one more pass of this frame; `None` past [`MAX_TIMED_PASSES`].
    pub fn open(&mut self, name: &'static str, frame: u64) -> Option<(u32, u32)> {
        let index = self.open.len() as u32;
        if index >= MAX_TIMED_PASSES {
            return None;
        }
        self.open.push((name, frame));
        Some((index * 2, index * 2 + 1))
    }

    /// Takes effect at the next calibration.
    pub fn set_clock(&mut self, clock: CpuClock) {
        self.clock = clock;
        self.last_calibration = None;
    }

    pub fn clock(&self) -> CpuClock {
        Arc::clone(&self.clock)
    }

    /// This frame's passes, to resolve; `None` when it timed none.
    pub fn take_open(&mut self) -> Option<OpenFrame> {
        if self.open.is_empty() {
            return None;
        }
        let fresh = self.spare.pop().unwrap_or_default();
        let passes = std::mem::replace(&mut self.open, fresh);
        let clock = self.clock();
        let now = clock();
        let calibrate = self
            .last_calibration
            .is_none_or(|last| now.saturating_sub(last) >= CALIBRATION_INTERVAL_NS);
        Some(OpenFrame {
            passes,
            clock,
            calibrate,
        })
    }

    /// The frame was submitted: `readback` brings its times.
    pub fn submitted(&mut self, passes: TimedPasses, readback: R, calibrated_at: Option<u64>) {
        if calibrated_at.is_some() {
            self.last_calibration = calibrated_at;
        }
        self.pending.push_back(PendingFrame {
            passes,
            readback,
            calibrated_at,
        });
    }

    /// The frame could not be read: its list goes back.
    pub fn dropped(&mut self, mut passes: TimedPasses) {
        passes.clear();
        self.spare.push(passes);
    }

    /// The passes of every frame whose times `take` gives, oldest first, up to the first frame it
    /// gives `None` for. A frame it fails is left out.
    pub fn land(
        &mut self,
        mut take: impl FnMut(&mut R) -> Option<Result<Landed, RhiError>>,
    ) -> Vec<ResolvedPass> {
        let mut out = Vec::new();
        while let Some(front) = self.pending.front_mut() {
            let Some(result) = take(&mut front.readback) else {
                break;
            };
            let Some(frame) = self.pending.pop_front() else {
                break;
            };
            if let Ok(landed) = result {
                if let (Some(cpu), Some(gpu)) = (frame.calibrated_at, landed.calibration) {
                    self.offset_ns = Some(i128::from(cpu) - gpu as i128);
                }
                let offset = self.offset_ns.unwrap_or(0);
                let to_cpu = |gpu: f64| u64::try_from((gpu as i128 + offset).max(0)).unwrap_or(0);
                for ((name, number), [begin, end]) in
                    frame.passes.iter().zip(landed.ns.as_chunks::<2>().0)
                {
                    if end < begin {
                        continue;
                    }
                    out.push(ResolvedPass {
                        name,
                        begin_ns: to_cpu(*begin),
                        end_ns: to_cpu(*end),
                        frame: *number,
                    });
                }
            }
            self.dropped(frame.passes);
        }
        out
    }
}

/// Resolved timestamp bytes as their little-endian `u64` ticks.
pub fn ticks(bytes: &[u8]) -> Vec<u64> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u64::from_le_bytes(*b))
        .collect()
}

/// Resolved timestamp bytes (little-endian `u64` ticks) as nanoseconds.
pub fn ticks_to_ns(bytes: &[u8], period_ns: f64) -> Vec<f64> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u64::from_le_bytes(*b) as f64 * period_ns)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_land_in_order_on_the_cpu_clock() {
        let mut times = PassTimes::<Option<Vec<f64>>>::default();
        times.set_clock(Arc::new(|| 5_000));
        assert!(times.take_open().is_none());
        for (frame, landed) in [(1, Some(vec![100.0, 300.0, 400.0, 350.0])), (2, None)] {
            assert_eq!(times.open("a", frame), Some((0, 1)));
            assert_eq!(times.open("b", frame), Some((2, 3)));
            let open = times.take_open().unwrap();
            assert_eq!(open.calibrate, frame == 1, "once an interval");
            let at = open.calibrate.then(|| (open.clock)());
            times.submitted(open.passes, landed, at);
        }
        let mut land = || {
            times.land(|r| {
                r.take().map(|ns| {
                    Ok(Landed {
                        ns,
                        calibration: Some(1_000.0),
                    })
                })
            })
        };
        // "b" ended before it began: a slot nothing wrote this frame.
        let a = ResolvedPass {
            name: "a",
            begin_ns: 4_100,
            end_ns: 4_300,
            frame: 1,
        };
        assert_eq!(land(), [a]);
        assert!(land().is_empty(), "frame 2 is still out");
    }

    #[test]
    fn a_frame_times_at_most_64_passes() {
        let mut times = PassTimes::<()>::default();
        let given = (0..100).filter(|_| times.open("p", 0).is_some()).count();
        assert_eq!(given, MAX_TIMED_PASSES as usize);
    }

    #[test]
    fn ticks_are_little_endian_words() {
        let bytes: Vec<u8> = [3u64, 1 << 40]
            .iter()
            .flat_map(|t| t.to_le_bytes())
            .collect();
        assert_eq!(ticks(&bytes), [3, 1 << 40]);
        assert_eq!(ticks_to_ns(&bytes, 2.0), [6.0, (1u64 << 41) as f64]);
    }
}
