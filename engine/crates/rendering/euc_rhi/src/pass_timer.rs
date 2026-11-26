//! Per-pass GPU timings on the CPU clock, with frame numbers (RHI-02).
//!
//! [`Device::timed_pass`] hands out a begin and end slot of the device's own timestamp pool for
//! one pass of a frame. [`Device::end_frame`] resolves the frame's slots and starts reading
//! them back without blocking; [`Device::take_resolved_passes`] returns the passes whose
//! readback has landed, in frame and recording order, as nanoseconds on the CPU clock. Once a
//! second the resolve also writes a calibration timestamp, and the CPU clock read at its submit
//! sets the GPU-to-CPU offset, so a pass reads up to one queue latency early.
//!
//! The CPU clock is the device's own monotonic epoch unless [`Device::set_cpu_clock`] gives it
//! the engine's timeline; [`Device::use_profiler_clock`] and [`Device::record_gpu_spans`] put
//! the passes on a diagnostics profiler's timeline. Adapters without timestamps time nothing:
//! `timed_pass` is `None`.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use web_time::Instant;

use crate::command::{ComputePassDesc, PassTimestamps};
use crate::device::{Device, Readback};
use crate::query::TimestampPool;
use crate::queue::QueueKind;

/// Timed passes per frame. Past it, [`Device::timed_pass`] returns `None` for the frame.
pub const MAX_TIMED_PASSES: u32 = 64;

/// How often the GPU-to-CPU offset is measured again, in CPU nanoseconds.
pub const CALIBRATION_INTERVAL_NS: u64 = 1_000_000_000;

/// The slot after every pass's pair.
const CALIBRATION_SLOT: u32 = MAX_TIMED_PASSES * 2;
const POOL_SLOTS: u32 = CALIBRATION_SLOT + 1;

/// One timed pass of a finished frame, on the CPU clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedPass {
    pub name: &'static str,
    pub begin_ns: u64,
    pub end_ns: u64,
    pub frame: u64,
}

pub(crate) type CpuClock = Arc<dyn Fn() -> u64 + Send + Sync>;

fn device_epoch_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    u64::try_from(epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

struct PendingFrame {
    passes: Vec<(&'static str, u64)>,
    readback: Readback,
    /// The CPU clock at the submit that wrote the calibration slot.
    calibrated_at: Option<u64>,
}

pub(crate) struct PassTimer {
    pool: Option<TimestampPool>,
    /// This frame's passes: pass `i` writes slots `2i` and `2i + 1`.
    open: Vec<(&'static str, u64)>,
    pending: VecDeque<PendingFrame>,
    /// Emptied lists, reused for later frames.
    spare: Vec<Vec<(&'static str, u64)>>,
    /// CPU minus GPU nanoseconds.
    offset_ns: Option<i128>,
    last_calibration: Option<u64>,
    clock: CpuClock,
}

impl Default for PassTimer {
    fn default() -> Self {
        Self {
            pool: None,
            open: Vec::new(),
            pending: VecDeque::new(),
            spare: Vec::new(),
            offset_ns: None,
            last_calibration: None,
            clock: Arc::new(device_epoch_ns),
        }
    }
}

impl Device {
    /// Begin and end timestamps for one pass of `frame`, from the device's pool. Put them in
    /// the pass's `timestamps`; [`Device::end_frame`] resolves them. `None` without timestamp
    /// support or after [`MAX_TIMED_PASSES`] passes this frame.
    pub fn timed_pass(&self, name: &'static str, frame: u64) -> Option<PassTimestamps> {
        if !self.caps().timestamps {
            return None;
        }
        let mut timer = self.pass_timer();
        if timer.pool.is_none() {
            timer.pool = self.create_timestamp_pool(POOL_SLOTS).ok();
        }
        let pool = timer.pool?;
        let index = timer.open.len() as u32;
        if index >= MAX_TIMED_PASSES {
            return None;
        }
        timer.open.push((name, frame));
        Some(PassTimestamps {
            begin: Some(pool.at(index * 2)),
            end: Some(pool.at(index * 2 + 1)),
        })
    }

    /// The clock [`ResolvedPass`] times are on, such as the engine's monotonic timeline. Takes
    /// effect at the next calibration, within a second.
    pub fn set_cpu_clock(&self, clock: impl Fn() -> u64 + Send + Sync + 'static) {
        let mut timer = self.pass_timer();
        timer.clock = Arc::new(clock);
        timer.last_calibration = None;
    }

    /// Now on the clock [`ResolvedPass`] times are on.
    pub fn cpu_clock_ns(&self) -> u64 {
        let clock = Arc::clone(&self.pass_timer().clock);
        clock()
    }

    /// Puts [`ResolvedPass`] times on `profiler`'s clock, so its GPU spans line up with its CPU
    /// zones (DIAG-05).
    pub fn use_profiler_clock(&self, profiler: &euc_diagnostics::TracyProfiler) {
        let clock = profiler.clock();
        self.set_cpu_clock(move || clock.now_ns());
    }

    /// Hands every resolved pass to `profiler` as a GPU span: Tracy GPU zones and `trace.json`
    /// spans. Call it once a frame after [`Device::end_frame`]. Returns how many it recorded.
    pub fn record_gpu_spans(&self, profiler: &euc_diagnostics::TracyProfiler) -> usize {
        let spans: Vec<euc_diagnostics::GpuSpan> = self
            .take_resolved_passes()
            .into_iter()
            .map(|pass| euc_diagnostics::GpuSpan {
                name: pass.name,
                begin_ns: pass.begin_ns,
                end_ns: pass.end_ns,
                frame: pass.frame,
            })
            .collect();
        profiler.record_gpu_spans(&spans);
        spans.len()
    }

    /// Resolves this frame's timed passes and starts reading them back. Called by `end_frame`.
    pub(crate) fn resolve_timed_passes(&self) {
        let (pool, mut passes, clock, calibrate) = {
            let mut timer = self.pass_timer();
            let Some(pool) = timer.pool else {
                return;
            };
            if timer.open.is_empty() {
                return;
            }
            let fresh = timer.spare.pop().unwrap_or_default();
            let passes = std::mem::replace(&mut timer.open, fresh);
            let clock = Arc::clone(&timer.clock);
            let now = clock();
            let calibrate = timer
                .last_calibration
                .is_none_or(|last| now.saturating_sub(last) >= CALIBRATION_INTERVAL_NS);
            (pool, passes, clock, calibrate)
        };
        let slots = passes.len() as u32 * 2;
        let Some((_, resolve, size)) = self.query_resolve(pool) else {
            passes.clear();
            self.pass_timer().spare.push(passes);
            return;
        };
        let bytes = u64::from(size) * 8;
        let mut encoder = self.encoder_labeled(QueueKind::Graphics, "euc_rhi.pass_timings");
        {
            let encoder = &mut encoder;
            if calibrate {
                // An empty pass is the one timestamp every adapter with timestamps can write.
                encoder.begin_compute_pass(&ComputePassDesc {
                    label: "euc_rhi.pass_timings.calibrate".into(),
                    timestamps: Some(PassTimestamps {
                        begin: Some(pool.at(CALIBRATION_SLOT)),
                        end: None,
                    }),
                });
                encoder.end_compute_pass();
                encoder.resolve_timestamps(pool, CALIBRATION_SLOT, 1);
            }
            encoder.resolve_timestamps(pool, 0, slots);
        }
        let calibrated_at = calibrate.then(|| clock());
        let list = encoder.finish();
        // The copy rides in the resolve's own submit, in a slice pinned to the frame's end and
        // placed under the submit lock, so no frame end maps its chunk before the copy is in.
        let mut copy = |raw: &mut wgpu::CommandEncoder, dst: &wgpu::Buffer, at: u64| {
            raw.copy_buffer_to_buffer(&resolve, 0, dst, at, bytes);
        };
        let (serial, slice) = self.shared.timeline.submit_marked_reading(
            [list.raw],
            list.scratch.marks(),
            Some((bytes, &mut copy)),
            &list.scratch.reads,
        );
        self.shared.timeline.return_scratch(list.scratch, serial);
        match slice {
            Some(slice) if serial != 0 => {
                let readback = self.ring_readback(slice, bytes, serial);
                let mut timer = self.pass_timer();
                if calibrate {
                    timer.last_calibration = calibrated_at;
                }
                timer.pending.push_back(PendingFrame {
                    passes,
                    readback,
                    calibrated_at,
                });
            }
            unsent => {
                if let Some(slice) = unsent {
                    self.readback_ring().release(slice.chunk, slice.generation);
                }
                passes.clear();
                self.pass_timer().spare.push(passes);
            }
        }
    }

    /// Timed passes whose readback has landed, oldest frame first and in recording order
    /// within a frame. Does not block; a frame still on the GPU comes in a later call.
    pub fn take_resolved_passes(&self) -> Vec<ResolvedPass> {
        self.poll();
        let period = f64::from(self.caps().timestamp_period_ns);
        let mut out = Vec::new();
        let mut timer = self.pass_timer();
        while let Some(front) = timer.pending.front_mut() {
            let Some(result) = front.readback.try_take() else {
                break;
            };
            let Some(mut frame) = timer.pending.pop_front() else {
                break;
            };
            let Ok(bytes) = result else {
                frame.passes.clear();
                timer.spare.push(frame.passes);
                continue;
            };
            let ns = crate::device::ticks_to_ns(&bytes, period);
            let gpu_ns = |slot: u32| ns.get(slot as usize).copied();
            if let (Some(cpu), Some(gpu)) = (frame.calibrated_at, gpu_ns(CALIBRATION_SLOT)) {
                timer.offset_ns = Some(i128::from(cpu) - gpu as i128);
            }
            let offset = timer.offset_ns.unwrap_or(0);
            let to_cpu = |gpu: f64| u64::try_from((gpu as i128 + offset).max(0)).unwrap_or(0);
            for (index, (name, number)) in frame.passes.iter().enumerate() {
                let (Some(begin), Some(end)) =
                    (gpu_ns(index as u32 * 2), gpu_ns(index as u32 * 2 + 1))
                else {
                    continue;
                };
                if end < begin {
                    continue;
                }
                out.push(ResolvedPass {
                    name,
                    begin_ns: to_cpu(begin),
                    end_ns: to_cpu(end),
                    frame: *number,
                });
            }
            frame.passes.clear();
            timer.spare.push(frame.passes);
        }
        out
    }
}
