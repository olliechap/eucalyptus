//! The hang watchdog (PLAT-03): if the main thread does not check in for the timeout, a report
//! of kind `Hang` names every marked thread's last zone. The game keeps running, and the
//! watchdog reports a stall once, until the next check-in.
//!
//! Its thread is one of the platform's own (the platform spec's thread table, "Crash
//! watchdog"; README section 8.2 lists it too), so it is not a kernel job: it has to keep
//! watching while every worker is stuck.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Milliseconds on some steady clock. The real one is [`crate::now_ns`]; tests inject theirs.
pub type WatchdogClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Every marked thread's name and its last zone, for hang reports.
static ZONES: Mutex<Vec<(String, &'static str)>> = Mutex::new(Vec::new());

/// Records that this thread is now in `zone`, for the next hang report. The kernel or the
/// profiler calls it at coarse points (a frame phase, a job's name); it takes a lock, so it is
/// not for tight loops.
///
/// Only a thread's first call allocates (its name's copy); later calls find it and store the
/// zone, so the kernel can mark each frame phase without allocating per frame (PLAT-22).
pub fn mark_zone(zone: &'static str) {
    let current = std::thread::current();
    let name = current.name().unwrap_or("unnamed");
    let mut zones = ZONES.lock().unwrap_or_else(|p| p.into_inner());
    match zones.iter_mut().find(|(thread, _)| thread == name) {
        Some(entry) => entry.1 = zone,
        None => zones.push((name.to_string(), zone)),
    }
}

struct Inner {
    timeout_ms: u64,
    clock: WatchdogClock,
    last_check_in: AtomicU64,
    /// Set once a stall is reported, cleared by the next check-in.
    reported: AtomicBool,
    fired: AtomicU32,
    stop: AtomicBool,
}

impl Inner {
    fn poll(&self) -> bool {
        let now = (self.clock)();
        // Acquire pairs with `check_in`'s release, so a check-in is seen before its stall is.
        let last = self.last_check_in.load(Ordering::Acquire);
        if now.saturating_sub(last) < self.timeout_ms || self.reported.swap(true, Ordering::AcqRel)
        {
            return false;
        }
        self.fired.fetch_add(1, Ordering::Relaxed);
        let frames: Vec<String> = ZONES
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(thread, zone)| format!("{thread}: {zone}"))
            .collect();
        let message = format!(
            "the main thread has not checked in for {} ms (timeout {} ms)",
            now.saturating_sub(last),
            self.timeout_ms
        );
        crate::crash::write_hang_report(&message, &frames);
        true
    }
}

/// Watches the main thread's heartbeat. Dropping it stops its thread.
pub struct Watchdog {
    inner: Arc<Inner>,
    thread: Option<JoinHandle<()>>,
}

impl Watchdog {
    /// Starts the watchdog thread on the real clock. Reports go where the installed
    /// [`crate::CrashHook`] writes; without one a stall is only counted.
    pub fn start(timeout_ms: u32) -> Self {
        let clock: WatchdogClock = Arc::new(|| crate::now_ns() / 1_000_000);
        let mut watchdog = Self::with_clock(timeout_ms, clock);
        let inner = Arc::clone(&watchdog.inner);
        // Checks four times per timeout, so a stall is reported within 1.25 timeouts.
        let period = Duration::from_millis((u64::from(timeout_ms) / 4).clamp(1, 1_000));
        watchdog.thread = std::thread::Builder::new()
            .name("euc-watchdog".into())
            .spawn(move || {
                // PLAT-20: an overflow on this thread is reported too.
                let _ = crate::guard_current_thread();
                while !inner.stop.load(Ordering::Relaxed) {
                    std::thread::sleep(period);
                    inner.poll();
                }
            })
            .ok();
        watchdog
    }

    /// A watchdog on `clock` with no thread: [`Self::poll`] checks it. For tests and for
    /// callers that drive it from a loop of their own.
    pub fn with_clock(timeout_ms: u32, clock: WatchdogClock) -> Self {
        let now = clock();
        Self {
            inner: Arc::new(Inner {
                timeout_ms: u64::from(timeout_ms.max(1)),
                clock,
                last_check_in: AtomicU64::new(now),
                reported: AtomicBool::new(false),
                fired: AtomicU32::new(0),
                stop: AtomicBool::new(false),
            }),
            thread: None,
        }
    }

    /// The main thread's heartbeat: the kernel calls it each frame.
    pub fn check_in(&self) {
        let now = (self.inner.clock)();
        self.inner.last_check_in.store(now, Ordering::Release);
        self.inner.reported.store(false, Ordering::Release);
    }

    /// Checks once; true when this call reported a stall.
    pub fn poll(&self) -> bool {
        self.inner.poll()
    }

    /// Stalls reported so far.
    pub fn fired(&self) -> u32 {
        self.inner.fired.load(Ordering::Relaxed)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manual(timeout_ms: u32) -> (Watchdog, Arc<AtomicU64>) {
        let time = Arc::new(AtomicU64::new(1_000));
        let read = Arc::clone(&time);
        let clock: WatchdogClock = Arc::new(move || read.load(Ordering::Relaxed));
        (Watchdog::with_clock(timeout_ms, clock), time)
    }

    #[test]
    fn watchdog_fires_after_timeout() {
        let (watchdog, time) = manual(500);
        time.store(1_499, Ordering::Relaxed);
        assert!(!watchdog.poll(), "not yet");
        time.store(1_500, Ordering::Relaxed);
        mark_zone("test.stuck");
        assert!(watchdog.poll(), "500 ms without a check-in");
        time.store(9_000, Ordering::Relaxed);
        assert!(!watchdog.poll(), "one report per stall");
        assert_eq!(watchdog.fired(), 1);
    }

    #[test]
    fn check_in_resets() {
        let (watchdog, time) = manual(500);
        for step in 1..=10 {
            time.store(1_000 + step * 400, Ordering::Relaxed);
            watchdog.check_in();
            assert!(!watchdog.poll());
        }
        time.store(1_000 + 10 * 400 + 600, Ordering::Relaxed);
        assert!(watchdog.poll());
        watchdog.check_in();
        time.fetch_add(600, Ordering::Relaxed);
        assert!(
            watchdog.poll(),
            "a new stall after a check-in is reported again"
        );
        assert_eq!(watchdog.fired(), 2);
    }

    #[test]
    fn the_thread_stops_on_drop() {
        let watchdog = Watchdog::start(40);
        watchdog.check_in();
        drop(watchdog);
    }
}
