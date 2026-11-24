//! The server tick loop (KERN-10): the clock it reads and sleeps on, what it reports for each
//! tick, and the summary of a run. [`App::run_server`](crate::App::run_server) drives it.
//!
//! Wall time reaches only these types and `on_tick`. Phase callbacks see tick numbers and the
//! fixed `dt`, as they do under `step_net_ticks`, so a dropped deadline never changes the
//! simulation.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const NS_PER_S: u128 = 1_000_000_000;

/// A monotonic clock a loop reads and sleeps on. Time never decreases.
pub trait LoopClock {
    fn now_ns(&self) -> u64;
    /// Returns once `now_ns() >= deadline_ns`; at once if it already is.
    fn sleep_until(&mut self, deadline_ns: u64);
    /// CPU time the calling thread has used, in nanoseconds, when the clock has a thread clock
    /// (KERN-24): a tick's busy time is then thread CPU time, not wall time. `None` (the
    /// default) measures busy time on [`LoopClock::now_ns`].
    fn thread_cpu_ns(&self) -> Option<u64> {
        None
    }
}

/// Real time: reads the given clock (a server passes `euc_platform::now_ns`, the function the
/// client hands to `App::set_latency_clock`, so the engine keeps one timeline) and sleeps with
/// `std::thread::sleep` until the deadline. No spin: deadlines are absolute, so oversleeping
/// never adds up into drift.
pub struct SystemLoopClock {
    now: Box<dyn Fn() -> u64 + Send>,
    thread_cpu: Option<Box<dyn Fn() -> Option<u64> + Send>>,
}

impl SystemLoopClock {
    pub fn new(now_ns: impl Fn() -> u64 + Send + 'static) -> Self {
        Self {
            now: Box::new(now_ns),
            thread_cpu: None,
        }
    }

    /// Measures each tick's busy time on the given thread clock (a server passes
    /// `euc_platform::time::thread_cpu_ns`), so time the thread spends preempted is not busy.
    /// A tick where it reads `None` falls back to wall time.
    pub fn with_thread_clock(
        mut self,
        thread_cpu_ns: impl Fn() -> Option<u64> + Send + 'static,
    ) -> Self {
        self.thread_cpu = Some(Box::new(thread_cpu_ns));
        self
    }
}

impl LoopClock for SystemLoopClock {
    fn now_ns(&self) -> u64 {
        (self.now)()
    }

    fn sleep_until(&mut self, deadline_ns: u64) {
        loop {
            let now = (self.now)();
            if now >= deadline_ns {
                return;
            }
            std::thread::sleep(Duration::from_nanos(deadline_ns - now));
        }
    }

    fn thread_cpu_ns(&self) -> Option<u64> {
        self.thread_cpu.as_ref().and_then(|clock| clock())
    }
}

/// Time that moves only when told: `sleep_until` jumps to the deadline. For tests, and for
/// sessions that run a server faster than real time. [`ManualLoopClock::handle`] gives a
/// [`ManualTime`] a phase callback can hold to advance it.
pub struct ManualLoopClock {
    time: ManualTime,
    thread_cpu: Option<ManualTime>,
}

impl ManualLoopClock {
    pub fn new(start_ns: u64) -> Self {
        Self {
            time: ManualTime(Arc::new(AtomicU64::new(start_ns))),
            thread_cpu: None,
        }
    }

    pub fn handle(&self) -> ManualTime {
        self.time.clone()
    }

    /// The same clock with a thread clock of its own, starting at 0, which moves only when
    /// [`ManualLoopClock::thread_handle`] advances it: a tick's busy time is then what was
    /// added to it during the tick.
    pub fn with_thread_clock(mut self) -> Self {
        self.thread_cpu = Some(ManualTime(Arc::new(AtomicU64::new(0))));
        self
    }

    /// The thread clock's handle, when it has one.
    pub fn thread_handle(&self) -> Option<ManualTime> {
        self.thread_cpu.clone()
    }
}

impl LoopClock for ManualLoopClock {
    fn now_ns(&self) -> u64 {
        self.time.now_ns()
    }

    fn sleep_until(&mut self, deadline_ns: u64) {
        self.time.0.fetch_max(deadline_ns, Ordering::AcqRel);
    }

    fn thread_cpu_ns(&self) -> Option<u64> {
        self.thread_cpu.as_ref().map(ManualTime::now_ns)
    }
}

/// A shared handle on a [`ManualLoopClock`]'s time.
#[derive(Clone, Debug)]
pub struct ManualTime(Arc<AtomicU64>);

impl ManualTime {
    pub fn now_ns(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    /// Moves time forward by `ns`, stopping at `u64::MAX`.
    pub fn advance(&self, ns: u64) {
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |now| {
                Some(now.saturating_add(ns))
            });
    }
}

/// One server tick, as `on_tick` sees it after `AgentSync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickReport {
    pub tick: crate::Tick,
    /// The clock reading as `NetReceive` began, which decided that the tick was due.
    pub start_ns: u64,
    /// `start_ns` minus this tick's deadline.
    pub late_ns: u64,
    /// The tick's work, `NetReceive` start to `AgentSync` end: thread CPU time when the clock
    /// has a thread clock ([`LoopClock::thread_cpu_ns`], `cpu_time`), else wall time.
    pub busy_ns: u64,
    /// `NetReceive` start to `AgentSync` end on the loop's clock: wall time, which includes
    /// time the thread was preempted.
    pub wall_ns: u64,
    /// `busy_ns` is thread CPU time.
    pub cpu_time: bool,
    /// Deadlines dropped just before this tick, so the loop catches up at most
    /// `kernel.max_catchup_ticks` ticks.
    pub dropped: u64,
    /// `wall_ns` was longer than one period, so the next tick starts late.
    pub overran: bool,
    /// `busy_ns` was longer than `kernel.server_tick_budget_ms`. It only reports.
    pub over_budget: bool,
}

/// What one [`App::run_server`](crate::App::run_server) call ran.
#[derive(Clone, Debug)]
pub struct ServerRunSummary {
    pub ticks: u64,
    pub dropped: u64,
    pub overruns: u64,
    pub over_budget: u64,
    pub max_busy_ns: u64,
    /// [`ServerRunSummary::busy_percentile`] at 0.99, over the whole run.
    pub p99_busy_ns: u64,
    pub max_late_ns: u64,
    busy: BusyHistogram,
}

impl ServerRunSummary {
    pub(crate) fn new() -> Self {
        Self {
            ticks: 0,
            dropped: 0,
            overruns: 0,
            over_budget: 0,
            max_busy_ns: 0,
            p99_busy_ns: 0,
            max_late_ns: 0,
            busy: BusyHistogram::new(),
        }
    }

    pub(crate) fn record(&mut self, report: &TickReport) {
        self.ticks += 1;
        self.dropped = self.dropped.saturating_add(report.dropped);
        self.overruns += u64::from(report.overran);
        self.over_budget += u64::from(report.over_budget);
        self.max_busy_ns = self.max_busy_ns.max(report.busy_ns);
        self.max_late_ns = self.max_late_ns.max(report.late_ns);
        self.busy.record(report.busy_ns);
    }

    pub(crate) fn finish(mut self) -> Self {
        self.p99_busy_ns = self.busy_percentile(0.99);
        self
    }

    /// The busy time at quantile `q` (0 to 1) over the whole run: the upper edge of the
    /// histogram bucket holding that rank, at most 6.25% over the true value and clamped to
    /// `max_busy_ns`, so it never under-reports. 0 when no tick ran.
    pub fn busy_percentile(&self, q: f64) -> u64 {
        self.busy.percentile(q).min(self.max_busy_ns)
    }
}

/// Bits of the first octave: values under 2^10 ns (about 1 µs) share bucket 0.
const LOW_BITS: u32 = 10;
/// Values of 2^36 ns (about 69 s) and over share the last bucket.
const HIGH_BITS: u32 = 36;
/// Sub-buckets per power of two: each is at most 1/16 (6.25%) of its lower edge wide.
const SUB_BITS: u32 = 4;
const SUBS: usize = 1 << SUB_BITS;
const BUCKETS: usize = 2 + (HIGH_BITS - LOW_BITS) as usize * SUBS;

/// A log-linear histogram of busy times, held inline: its size does not depend on the run's
/// length, and recording allocates nothing.
#[derive(Clone)]
struct BusyHistogram {
    counts: [u64; BUCKETS],
    total: u64,
}

impl std::fmt::Debug for BusyHistogram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BusyHistogram")
            .field("total", &self.total)
            .finish_non_exhaustive()
    }
}

impl BusyHistogram {
    fn new() -> Self {
        Self {
            counts: [0; BUCKETS],
            total: 0,
        }
    }

    fn bucket(ns: u64) -> usize {
        if ns < 1 << LOW_BITS {
            return 0;
        }
        if ns >= 1 << HIGH_BITS {
            return BUCKETS - 1;
        }
        let octave = 63 - ns.leading_zeros();
        let sub = ((ns - (1 << octave)) >> (octave - SUB_BITS)) as usize;
        1 + (octave - LOW_BITS) as usize * SUBS + sub
    }

    /// The smallest value past bucket `index`; `u64::MAX` for the last.
    fn upper_edge(index: usize) -> u64 {
        if index == 0 {
            return 1 << LOW_BITS;
        }
        if index == BUCKETS - 1 {
            return u64::MAX;
        }
        let octave = LOW_BITS + ((index - 1) / SUBS) as u32;
        let sub = ((index - 1) % SUBS) as u64;
        (1u64 << octave) + ((sub + 1) << (octave - SUB_BITS))
    }

    fn record(&mut self, ns: u64) {
        self.counts[Self::bucket(ns)] += 1;
        self.total += 1;
    }

    fn percentile(&self, q: f64) -> u64 {
        if self.total == 0 {
            return 0;
        }
        let q = if q.is_finite() {
            q.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let rank = ((q * self.total as f64).ceil() as u64).clamp(1, self.total);
        let mut seen = 0;
        for (index, count) in self.counts.iter().enumerate() {
            seen += count;
            if seen >= rank {
                return Self::upper_edge(index);
            }
        }
        u64::MAX
    }
}

/// Slot `slot`'s deadline: `origin + ⌊slot × 10⁹ / hz⌋`, exact at any rate, never an
/// accumulated truncated period.
pub(crate) fn deadline(origin: u64, hz: u32, slot: u64) -> u64 {
    let offset = u128::from(slot) * NS_PER_S / u128::from(hz);
    origin.saturating_add(u64::try_from(offset).unwrap_or(u64::MAX))
}

/// The last slot whose deadline is at or before `now`: the largest `s` with
/// `⌊s × 10⁹ / hz⌋ ≤ now − origin`, which is `⌊((now − origin + 1) × hz − 1) / 10⁹⌋`.
pub(crate) fn last_due_slot(origin: u64, hz: u32, now: u64) -> u64 {
    let elapsed = u128::from(now.saturating_sub(origin));
    let slot = ((elapsed + 1) * u128::from(hz) - 1) / NS_PER_S;
    u64::try_from(slot).unwrap_or(u64::MAX)
}

/// Whether `busy_ns` is longer than one period at `hz`, without rounding the period.
pub(crate) fn longer_than_period(busy_ns: u64, hz: u32) -> bool {
    u128::from(busy_ns) * u128::from(hz) > NS_PER_S
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_buckets_are_contiguous_and_tight() {
        for index in 1..BUCKETS - 1 {
            let lower = BusyHistogram::upper_edge(index - 1);
            let upper = BusyHistogram::upper_edge(index);
            assert_eq!(BusyHistogram::bucket(lower), index, "{index}");
            assert_eq!(BusyHistogram::bucket(upper - 1), index, "{index}");
            assert!((upper - lower) * 16 <= lower, "{index}: wider than 6.25%");
        }
        assert_eq!(BusyHistogram::bucket(0), 0);
        assert_eq!(BusyHistogram::bucket(u64::MAX), BUCKETS - 1);
    }

    #[test]
    fn last_due_slot_matches_the_deadlines() {
        for hz in [10, 60, 120, 128, 144, 240] {
            for slot in 0..2_000 {
                let at = deadline(0, hz, slot);
                assert_eq!(last_due_slot(0, hz, at), slot, "{hz} Hz slot {slot}");
                if at > 0 {
                    assert_eq!(
                        last_due_slot(0, hz, at - 1),
                        slot - 1,
                        "{hz} Hz slot {slot}"
                    );
                }
            }
        }
    }
}
