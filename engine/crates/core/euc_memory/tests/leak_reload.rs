//! Leak sampling at rate 1 across a library reload (MEM-05). Every allocation walks its stack
//! through the unwinder, which takes the loader's lock to find each frame's object, while
//! another thread loads and unloads a library, as a plugin hot reload does. The test passes if
//! nothing deadlocks; a watchdog fails it after a minute.

#![cfg(target_os = "linux")]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use euc_memory::{EucAllocator, LeakTracker};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

const RELOADS: usize = 200;
const ALLOCATING_THREADS: usize = 4;

#[test]
fn sampling_every_allocation_survives_library_reloads() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        eprintln!("leak sampling deadlocked against dlopen/dlclose");
        std::process::abort();
    });

    LeakTracker::set_sample_rate(1);
    let stop = Arc::new(AtomicBool::new(false));
    let workers: Vec<_> = (0..ALLOCATING_THREADS)
        .map(|n| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut kept = Vec::new();
                let mut made = 0usize;
                while !stop.load(Ordering::Relaxed) {
                    kept.push(vec![n as u8; 64 + made % 512]);
                    if kept.len() > 256 {
                        kept.clear();
                    }
                    made += 1;
                }
                made
            })
        })
        .collect();

    // A library this process has not mapped, so each `dlopen` really loads it and each
    // `dlclose` unloads it; `libm` is already mapped by every Rust binary (MEM-12).
    let loaded = |name: &std::ffi::CStr| {
        // SAFETY: RTLD_NOLOAD only looks up a library already loaded; nothing runs.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD) };
        if !handle.is_null() {
            // SAFETY: the lookup took a reference, given back here.
            unsafe { libc::dlclose(handle) };
        }
        !handle.is_null()
    };
    let candidates = [
        c"libz.so.1",
        c"libresolv.so.2",
        c"libutil.so.1",
        c"libanl.so.1",
        c"libcrypt.so.1",
    ];
    let fresh: Vec<&std::ffi::CStr> = candidates.into_iter().filter(|n| !loaded(n)).collect();
    let mut real_loads = 0;
    for name in fresh.iter().cycle().take(RELOADS) {
        let was_loaded = loaded(name);
        // SAFETY: system libraries whose constructors do nothing unusual; the handle is closed
        // before the next load.
        let handle: *mut c_void = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) };
        if !handle.is_null() {
            if !was_loaded {
                real_loads += 1;
            }
            // A load allocates in the host too, as a reload's registration does.
            let names: Vec<String> = (0..32).map(|n| format!("symbol{n}")).collect();
            drop(names);
            // SAFETY: `handle` came from `dlopen` above and is closed once.
            unsafe { libc::dlclose(handle) };
        }
    }

    stop.store(true, Ordering::Relaxed);
    assert!(
        real_loads > 0,
        "no dlopen loaded a library that was not already mapped (tried {candidates:?})"
    );
    let made: usize = workers.into_iter().map(|w| w.join().unwrap()).sum();
    assert!(made > 0);
    let stats = LeakTracker::stats();
    assert!(stats.taken > 0, "{stats:?}");
    LeakTracker::set_sample_rate(0);
    assert_eq!(LeakTracker::stats().live_samples, 0);
}
