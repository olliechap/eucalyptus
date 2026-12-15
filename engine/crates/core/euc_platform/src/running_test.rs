//! The tests running in this process, for a crash to name (VER-59).
//!
//! When a test binary dies on a signal, cargo prints only the binary, and libtest's output
//! names the tests that finished, not the ones running. A test that may crash records itself
//! here: [`enter`] for a test that knows its name (`euc_verify_harness`'s `#[euc_test]`), and
//! [`enter_this_thread`] for a plain `#[test]`, keyed by the thread's name, which libtest
//! gives each test's thread (`euc_rhi`'s `Device::headless_for_test` and `for_test`, and
//! `euc_client`'s `Client::headless_for_test`, call it; a test that makes its device another
//! way is not named).
//!
//! The table is a fixed static, written without allocating. On Unix the first record installs
//! a fatal-signal hook (`SIGSEGV`, `SIGBUS`, `SIGILL`, `SIGFPE`, `SIGABRT`) that writes one
//! line per test still running to standard error with `write(2)` alone, then chains to the
//! action it replaced: std's stack-overflow handler, [`CrashHook`](crate::CrashHook)'s
//! handler when that was installed first, or the default. It runs on the alternate signal stack
//! the thread has (PLAT-20). The crash handler writes the same lines when it is installed after
//! the hook, and the lines are written once per process whichever runs first. Elsewhere the
//! table is kept and nothing is written.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

/// Tests recorded at once; a test past them is not recorded (counted in [`dropped`]).
pub const RUNNING_TEST_SLOTS: usize = 64;
/// Bytes of a test's name kept; a longer name is cut.
pub const RUNNING_TEST_NAME_BYTES: usize = 192;

const FREE: u8 = 0;
const WRITING: u8 = 1;
const LIVE: u8 = 2;

struct Slot {
    state: AtomicU8,
    len: AtomicUsize,
    name: [AtomicU8; RUNNING_TEST_NAME_BYTES],
}

impl Slot {
    const fn new() -> Self {
        Self {
            state: AtomicU8::new(FREE),
            len: AtomicUsize::new(0),
            name: [const { AtomicU8::new(0) }; RUNNING_TEST_NAME_BYTES],
        }
    }
}

static TABLE: [Slot; RUNNING_TEST_SLOTS] = [const { Slot::new() }; RUNNING_TEST_SLOTS];
static DROPPED: AtomicUsize = AtomicUsize::new(0);

/// A test recorded as running until this is dropped.
#[must_use = "the test is recorded only while this lives"]
pub struct RunningTest {
    slot: Option<usize>,
}

impl Drop for RunningTest {
    fn drop(&mut self) {
        if let Some(slot) = self.slot {
            TABLE[slot].state.store(FREE, Ordering::Release);
        }
    }
}

/// Records `name` as running until the returned guard drops, and on Unix installs the hook
/// that names it if the process dies of a fatal signal. Allocates nothing.
pub fn enter(name: &str) -> RunningTest {
    #[cfg(all(unix, not(miri)))]
    hook::install();
    for (i, slot) in TABLE.iter().enumerate() {
        if slot
            .state
            .compare_exchange(FREE, WRITING, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            let bytes = &name.as_bytes()[..name.len().min(RUNNING_TEST_NAME_BYTES)];
            for (cell, &b) in slot.name.iter().zip(bytes) {
                cell.store(b, Ordering::Relaxed);
            }
            slot.len.store(bytes.len(), Ordering::Relaxed);
            slot.state.store(LIVE, Ordering::Release);
            return RunningTest { slot: Some(i) };
        }
    }
    DROPPED.fetch_add(1, Ordering::Relaxed);
    RunningTest { slot: None }
}

thread_local! {
    static THIS_THREAD: RefCell<Option<RunningTest>> = const { RefCell::new(None) };
}

/// Records the current thread's name as a running test until the thread ends, once per
/// thread: libtest names each test's thread after the test. A thread with no name, or the
/// main thread, records nothing.
pub fn enter_this_thread() {
    let _ = THIS_THREAD.try_with(|held| {
        let mut held = held.borrow_mut();
        if held.is_some() {
            return;
        }
        let thread = std::thread::current();
        if let Some(name) = thread.name().filter(|n| *n != "main") {
            *held = Some(enter(name));
        }
    });
}

/// The names recorded as running now, for tests and diagnostics (this one allocates).
pub fn running_tests() -> Vec<String> {
    let mut out = Vec::new();
    for slot in &TABLE {
        if slot.state.load(Ordering::Acquire) == LIVE {
            let len = slot.len.load(Ordering::Relaxed);
            let bytes: Vec<u8> = slot.name[..len]
                .iter()
                .map(|b| b.load(Ordering::Relaxed))
                .collect();
            out.push(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    out
}

/// Tests that found the table full and were not recorded.
pub fn dropped() -> usize {
    DROPPED.load(Ordering::Relaxed)
}

/// Writes one line per running test to standard error, once per process: what the hook and the
/// crash handler call. Async-signal-safe: atomics, a stack buffer and `write(2)`.
#[cfg(unix)]
pub(crate) fn write_running() {
    hook::write_running();
}

#[cfg(unix)]
mod hook {
    use super::{Ordering, LIVE, RUNNING_TEST_NAME_BYTES, TABLE};
    use std::cell::UnsafeCell;
    use std::mem::MaybeUninit;
    use std::sync::atomic::AtomicBool;
    use std::sync::Once;

    const SIGNALS: [libc::c_int; 5] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
    ];

    const PREFIX: &[u8] = b"euc: the process died of a fatal signal while this test was running: ";

    /// The actions the hook replaced, written once before the hook is installed and only read
    /// after.
    struct Previous(UnsafeCell<[MaybeUninit<libc::sigaction>; 5]>);

    // SAFETY: written once inside `INSTALL` before any handler that reads it is installed;
    // read-only afterwards.
    unsafe impl Sync for Previous {}

    static PREVIOUS: Previous = Previous(UnsafeCell::new([const { MaybeUninit::uninit() }; 5]));
    static INSTALL: Once = Once::new();
    static WRITTEN: AtomicBool = AtomicBool::new(false);

    #[cfg_attr(miri, allow(dead_code))]
    pub(super) fn install() {
        INSTALL.call_once(|| {
            for (i, &signal) in SIGNALS.iter().enumerate() {
                // SAFETY: `PREVIOUS` is only written here, once, before the handler that reads
                // it is installed; `sigaction` is given a zeroed struct with a valid
                // `SA_SIGINFO` handler and writes the old action into `PREVIOUS[i]`.
                unsafe {
                    let previous = &mut (*PREVIOUS.0.get())[i];
                    let mut action: libc::sigaction = std::mem::zeroed();
                    action.sa_sigaction = handle
                        as extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void)
                        as *const () as usize;
                    action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                    // Block every crash signal while the handler runs, as `CrashHook` does, so a
                    // second fault on another thread waits rather than interleaving its output.
                    libc::sigemptyset(&mut action.sa_mask);
                    for &blocked in &SIGNALS {
                        libc::sigaddset(&mut action.sa_mask, blocked);
                    }
                    let mut old: libc::sigaction = std::mem::zeroed();
                    libc::sigaction(signal, std::ptr::null(), &mut old);
                    previous.write(old);
                    libc::sigaction(signal, &action, std::ptr::null_mut());
                }
            }
        });
    }

    fn write_all(bytes: &[u8]) {
        let mut written = 0;
        while written < bytes.len() {
            let rest = &bytes[written..];
            // SAFETY: `rest` is a live slice, and `write` is async-signal-safe.
            let n = unsafe { libc::write(libc::STDERR_FILENO, rest.as_ptr().cast(), rest.len()) };
            if n <= 0 {
                return;
            }
            written += n as usize;
        }
    }

    pub(super) fn write_running() {
        if WRITTEN.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut line = [0u8; PREFIX.len() + RUNNING_TEST_NAME_BYTES + 1];
        line[..PREFIX.len()].copy_from_slice(PREFIX);
        for slot in &TABLE {
            if slot.state.load(Ordering::Acquire) != LIVE {
                continue;
            }
            let len = slot
                .len
                .load(Ordering::Relaxed)
                .min(RUNNING_TEST_NAME_BYTES);
            for (out, cell) in line[PREFIX.len()..].iter_mut().zip(&slot.name[..len]) {
                *out = cell.load(Ordering::Relaxed);
            }
            line[PREFIX.len() + len] = b'\n';
            write_all(&line[..PREFIX.len() + len + 1]);
        }
    }

    extern "C" fn handle(
        signal: libc::c_int,
        info: *mut libc::siginfo_t,
        context: *mut libc::c_void,
    ) {
        write_running();
        let Some(i) = SIGNALS.iter().position(|&s| s == signal) else {
            return;
        };
        // SAFETY: `PREVIOUS[i]` was written before this handler was installed.
        let previous = unsafe { (*PREVIOUS.0.get())[i].assume_init_ref() };
        let target = previous.sa_sigaction;
        if target == libc::SIG_DFL || target == libc::SIG_IGN {
            // SAFETY: putting the default action back and raising again are async-signal-safe;
            // the process then ends of the signal as it would have without the hook.
            unsafe {
                libc::signal(signal, libc::SIG_DFL);
                libc::raise(signal);
            }
            return;
        }
        // SAFETY: `target` is the handler the replaced action named, called with the shape its
        // flags declare and the arguments this handler was given.
        unsafe {
            if previous.sa_flags & libc::SA_SIGINFO != 0 {
                let f: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
                    std::mem::transmute(target);
                f(signal, info, context);
            } else {
                let f: extern "C" fn(libc::c_int) = std::mem::transmute(target);
                f(signal);
            }
        }
        // A handler that returned after putting the default back (std's, for a fault that is
        // not a stack overflow) expects the fault to happen again; a raised signal would not,
        // so raise it again. Blocked while this handler runs, it is delivered on return.
        // SAFETY: reading the current action and raising are async-signal-safe.
        unsafe {
            let mut now: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut now);
            if now.sa_sigaction == libc::SIG_DFL {
                libc::raise(signal);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_is_recorded_while_its_guard_lives() {
        let name = "running_test::tests::recorded_while_its_guard_lives";
        let guard = enter(name);
        assert!(running_tests().iter().any(|n| n == name));
        drop(guard);
        assert!(!running_tests().iter().any(|n| n == name));
    }

    #[test]
    fn a_long_name_is_cut_and_a_thread_records_once() {
        let long = format!("running_test::{}", "x".repeat(400));
        let _guard = enter(&long);
        assert!(running_tests()
            .iter()
            .any(|n| n.len() == RUNNING_TEST_NAME_BYTES && long.starts_with(n.as_str())));
        std::thread::Builder::new()
            .name("running_test::a_named_thread".into())
            .spawn(|| {
                enter_this_thread();
                enter_this_thread();
                let mine = running_tests()
                    .into_iter()
                    .filter(|n| n == "running_test::a_named_thread")
                    .count();
                assert_eq!(mine, 1);
            })
            .unwrap()
            .join()
            .unwrap();
        // The thread's record ends with the thread.
        assert!(!running_tests()
            .iter()
            .any(|n| n == "running_test::a_named_thread"));
    }
}
