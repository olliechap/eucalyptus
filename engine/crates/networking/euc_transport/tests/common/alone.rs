//! Running an allocation-counting test alone, in a binary of its own with `harness = false`, so
//! libtest does no bookkeeping around it.
//!
//! A test whose measured code runs on its own thread counts only that thread
//! (`CountingAllocator::measure`, TRAN-30) and needs nothing else here. `batched_io_alloc` also
//! counts the server's IO thread, so it reads the process-wide count and uses the thread check
//! below, which works only on Linux: it checks that the process holds exactly the threads the
//! test made around the window, waiting before it, since Tracy's threads name themselves only
//! once they run, and checking strictly after.

/// The process's live threads on Linux, leaving out Tracy's (`Tracy Profiler` and its workers,
/// started by the profiler client the dev-dependencies link), which allocate through Tracy's own
/// allocator, never the Rust global one; `None` where the platform does not say.
pub fn live_threads() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        let tasks = std::fs::read_dir("/proc/self/task").ok()?;
        Some(
            tasks
                .flatten()
                .filter(|task| {
                    let name =
                        std::fs::read_to_string(task.path().join("comm")).unwrap_or_default();
                    !name.starts_with("Tracy ")
                })
                .count(),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Fails unless the process holds `want` threads, where the platform says. Call it outside the
/// counted window: it allocates.
pub fn assert_threads(want: usize, when: &str) {
    if let Some(live) = live_threads() {
        assert_eq!(
            live, want,
            "{when}: {live} threads, want {want}; another thread would share the count"
        );
    }
}

/// Waits, for at most about 5 s, until the process holds `want` threads, then checks as
/// [`assert_threads`] does. Call it before the counted window: threads started before `main`
/// (Tracy's) name themselves only once they run, so for a moment after `main` starts one can
/// still carry the binary's name and be counted. The check after the window stays strict.
pub fn wait_for_threads(want: usize, when: &str) {
    for _ in 0..500 {
        if live_threads().is_none_or(|live| live == want) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_threads(want, when);
}

/// Runs one counting test as the binary's only work, printing its name and result.
pub fn run(name: &str, test: fn()) {
    println!("running 1 test (harness = false)");
    test();
    println!("test {name} ... ok");
}
