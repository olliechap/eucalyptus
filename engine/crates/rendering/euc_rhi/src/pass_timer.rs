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

use std::sync::Arc;

use crate::command::{ComputePassDesc, PassTimestamps};
use crate::device::{Device, Readback};
use crate::query::TimestampPool;
use crate::queue::QueueKind;
use crate::timer_core::{
    ticks_to_ns, Landed, OpenFrame, PassTimes, ResolvedPass, CALIBRATION_SLOT, POOL_SLOTS,
};

#[derive(Default)]
pub(crate) struct PassTimer {
    pool: Option<TimestampPool>,
    times: PassTimes<Readback>,
}

impl Device {
    /// Begin and end timestamps for one pass of `frame`, from the device's pool. Put them in
    /// the pass's `timestamps`; [`Device::end_frame`] resolves them. `None` without timestamp
    /// support or after [`crate::MAX_TIMED_PASSES`] passes this frame.
    pub fn timed_pass(&self, name: &'static str, frame: u64) -> Option<PassTimestamps> {
        if !self.caps().timestamps {
            return None;
        }
        let mut timer = self.pass_timer();
        if timer.pool.is_none() {
            timer.pool = self.create_timestamp_pool(POOL_SLOTS).ok();
        }
        let pool = timer.pool?;
        let (begin, end) = timer.times.open(name, frame)?;
        Some(PassTimestamps {
            begin: Some(pool.at(begin)),
            end: Some(pool.at(end)),
        })
    }

    /// The clock [`ResolvedPass`] times are on, such as the engine's monotonic timeline. Takes
    /// effect at the next calibration, within a second.
    pub fn set_cpu_clock(&self, clock: impl Fn() -> u64 + Send + Sync + 'static) {
        self.pass_timer().times.set_clock(Arc::new(clock));
    }

    /// Now on the clock [`ResolvedPass`] times are on.
    pub fn cpu_clock_ns(&self) -> u64 {
        let clock = self.pass_timer().times.clock();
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
        let (pool, open) = {
            let mut timer = self.pass_timer();
            let Some(pool) = timer.pool else {
                return;
            };
            let Some(open) = timer.times.take_open() else {
                return;
            };
            (pool, open)
        };
        let OpenFrame {
            passes,
            clock,
            calibrate,
        } = open;
        let slots = passes.len() as u32 * 2;
        let Some((_, resolve, size)) = self.query_resolve(pool) else {
            self.pass_timer().times.dropped(passes);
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
                self.pass_timer()
                    .times
                    .submitted(passes, readback, calibrated_at);
            }
            unsent => {
                if let Some(slice) = unsent {
                    self.readback_ring().release(slice.chunk, slice.generation);
                }
                self.pass_timer().times.dropped(passes);
            }
        }
    }

    /// Timed passes whose readback has landed, oldest frame first and in recording order
    /// within a frame. Does not block; a frame still on the GPU comes in a later call.
    pub fn take_resolved_passes(&self) -> Vec<ResolvedPass> {
        self.poll();
        let period = f64::from(self.caps().timestamp_period_ns);
        self.pass_timer().times.land(|readback| {
            Some(readback.try_take()?.map(|bytes| {
                let ns = ticks_to_ns(&bytes, period);
                let calibration = ns.get(CALIBRATION_SLOT as usize).copied();
                Landed { ns, calibration }
            }))
        })
    }
}
