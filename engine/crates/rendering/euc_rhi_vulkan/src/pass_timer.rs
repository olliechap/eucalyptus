//! Per-pass GPU timings on the CPU clock (RHI-12c), with `euc_rhi`'s calls over its own
//! [`PassTimes`]. A frame's end reads what the frame's lists last wrote to the timer's slots, after
//! the work of every queue, in one submit, which once a second also takes the calibration time.

use std::sync::Arc;

use euc_rhi::timer_core::{
    ticks_to_ns, Landed, OpenFrame, PassTimes, CALIBRATION_SLOT, POOL_SLOTS,
};
use euc_rhi::{PassTimestamps, QueueKind, ResolvedPass, RhiError, TimestampPool};

use crate::device::Device;
use crate::readback::KeptRead;

#[derive(Default)]
pub(crate) struct PassTimer {
    pool: Option<TimestampPool>,
    times: PassTimes<KeptRead>,
}

impl Device {
    fn pass_timer(&self) -> std::sync::MutexGuard<'_, PassTimer> {
        self.shared
            .pass_timer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Begin and end timestamps for one pass of `frame`, from the device's pool. Put them in the
    /// pass's `timestamps`; [`Device::end_frame`] resolves them. `None` without timestamp support or
    /// after [`euc_rhi::MAX_TIMED_PASSES`] passes this frame.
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

    /// Hands every resolved pass to `profiler` as a GPU span. Call it once a frame after
    /// [`Device::end_frame`]. Returns how many it recorded.
    pub fn record_gpu_spans(&self, profiler: &euc_diagnostics::TracyProfiler) -> usize {
        let passes = self.take_resolved_passes();
        let span = |pass: &ResolvedPass| euc_diagnostics::GpuSpan {
            name: pass.name,
            begin_ns: pass.begin_ns,
            end_ns: pass.end_ns,
            frame: pass.frame,
        };
        let spans: Vec<euc_diagnostics::GpuSpan> = passes.iter().map(span).collect();
        profiler.record_gpu_spans(&spans);
        spans.len()
    }

    /// Starts reading this frame's timed passes back. Called by `end_frame`.
    pub(crate) fn read_timed_passes(&self) {
        let (pool, open) = {
            let mut timer = self.pass_timer();
            let Some(pool) = timer.pool else { return };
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
        match self.submit_timer_read(pool, passes.len() as u32 * 2, calibrate, &*clock) {
            Ok((read, calibrated_at)) => {
                self.pass_timer()
                    .times
                    .submitted(passes, read, calibrated_at);
            }
            Err(_) => self.pass_timer().times.dropped(passes),
        }
    }

    /// Submits a read of the pool's first `slots`, after every pass timed so far. A calibration
    /// writes its own slot first and reads the pool whole; with it comes the CPU clock at the
    /// submit.
    fn submit_timer_read(
        &self,
        pool: TimestampPool,
        slots: u32,
        calibrate: bool,
        clock: &dyn Fn() -> u64,
    ) -> Result<(KeptRead, Option<u64>), RhiError> {
        let mut encoder = self.encoder_labeled(QueueKind::Graphics, "euc_rhi.pass_timings");
        if calibrate {
            encoder.write_timestamp(pool.at(CALIBRATION_SLOT));
        }
        let slots = if calibrate { POOL_SLOTS } else { slots };
        let read = encoder.read_written(pool, slots)?;
        let list = encoder.finish();
        let at = calibrate.then(clock);
        self.queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])?;
        Ok((read.keep(), at))
    }

    /// Timed passes whose readback has landed, oldest frame first and in recording order within a
    /// frame. Does not block; a frame still on the GPU comes in a later call.
    pub fn take_resolved_passes(&self) -> Vec<ResolvedPass> {
        self.poll();
        let period = f64::from(self.caps().timestamp_period_ns);
        self.pass_timer().times.land(|read| {
            let bytes = self.take_kept(read)?;
            Some(bytes.map(|bytes| {
                let ns = ticks_to_ns(&bytes, period);
                // There only in the read of a frame that calibrated.
                let calibration = ns.get(CALIBRATION_SLOT as usize).copied();
                Landed { ns, calibration }
            }))
        })
    }
}
