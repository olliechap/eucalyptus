//! The wall clock for every target: [`Instant`] and [`SystemTime`] are std's own on native, and
//! read the page's `performance.now()` and `Date.now()` in a browser build (wasm32), where
//! std's panic. Client code that measures real time uses these, so it runs in a browser too.
//! Sim code still reads time from `euc_kernel` (README rule 7).

pub use web_time::{Duration, Instant, SystemTime, SystemTimeError, UNIX_EPOCH};

/// CPU time the calling thread has used, in nanoseconds: user and system time together, which
/// keeps counting only while the thread runs, so a sleep or a preemption adds nothing. A server
/// tick's busy time reads it (KERN-24). `None` where the platform has no thread clock (a
/// browser, and Unix systems other than Linux, Android, macOS and iOS) or the call fails.
pub fn thread_cpu_ns() -> Option<u64> {
    thread_clock::cpu_ns()
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios"
))]
mod thread_clock {
    pub fn cpu_ns() -> Option<u64> {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `clock_gettime` writes one `timespec` through the pointer, which points at a
        // live, initialised local of that type for the whole call; `CLOCK_THREAD_CPUTIME_ID`
        // is a clock every one of these systems defines. It reads no other memory.
        let failed = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } != 0;
        if failed {
            return None;
        }
        let secs = u64::try_from(ts.tv_sec).ok()?;
        let nanos = u64::try_from(ts.tv_nsec).ok()?;
        Some(secs.saturating_mul(1_000_000_000).saturating_add(nanos))
    }
}

#[cfg(windows)]
mod thread_clock {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

    pub fn cpu_ns() -> Option<u64> {
        let zero = || FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero(), zero(), zero(), zero());
        // SAFETY: `GetCurrentThread` returns a pseudo-handle for the calling thread that needs
        // no closing and stays valid for the call. `GetThreadTimes` writes one `FILETIME`
        // through each of the four pointers, which point at live, initialised locals of that
        // type for the whole call, and reads nothing else.
        let ok = unsafe {
            GetThreadTimes(
                GetCurrentThread(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        } != 0;
        if !ok {
            return None;
        }
        // FILETIME counts 100 ns intervals.
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Some(
            ticks(kernel)
                .saturating_add(ticks(user))
                .saturating_mul(100),
        )
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    windows
)))]
mod thread_clock {
    pub fn cpu_ns() -> Option<u64> {
        None
    }
}

// The one test needs a native thread clock; a browser build has none.
#[cfg(all(test, any(target_os = "linux", target_os = "macos", windows)))]
mod tests {
    use super::*;

    /// The thread clock moves while the thread works and never goes back, on this thread and
    /// on another.
    #[test]
    fn the_thread_clock_counts_this_threads_work() {
        let before = thread_cpu_ns().expect("this platform has a thread clock");
        // Busy work the optimiser cannot drop, until the clock has moved: no wall-clock bound.
        let mut x = 0u64;
        let mut after = before;
        while after == before {
            for i in 0..100_000u64 {
                x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i));
            }
            after = thread_cpu_ns().unwrap();
        }
        assert!(after > before);
        let other = std::thread::spawn(|| {
            let a = thread_cpu_ns().unwrap();
            let b = thread_cpu_ns().unwrap();
            assert!(b >= a);
        });
        other.join().unwrap();
        assert!(thread_cpu_ns().unwrap() >= after);
        std::hint::black_box(x);
    }
}
