//! The crash handler writes diagnostics' report format (PLAT-02). Each case runs this test binary
//! again as a child that installs the handler and then crashes, and the parent reads the report.

#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use euc_diagnostics::{CrashKind, CrashReport};
use euc_platform::CrashHook;

const CHILD_ENV: &str = "EUC_PLATFORM_CRASH_CHILD";
const DIR_ENV: &str = "EUC_PLATFORM_CRASH_DIR";

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("euc_platform_crash_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Runs `child` in a child process with the handler installed in `dir`.
/// Runs `child` and waits for it, at most 30 s, so a handler that never ends the process fails
/// the test instead of hanging it.
fn run_child(child: &str, dir: &Path) -> std::process::ExitStatus {
    run_child_bounded(child, dir)
}

/// In the child: install, then run `crash`. In the parent (no env var), do nothing.
fn as_child(name: &str, crash: impl FnOnce() + Send + 'static) {
    if std::env::var(CHILD_ENV).as_deref() != Ok(name) {
        return;
    }
    let dir = PathBuf::from(std::env::var(DIR_ENV).unwrap());
    let _hook = CrashHook::install(dir, "00000000000000b1").unwrap();
    std::thread::Builder::new()
        .name("crashing".into())
        .spawn(crash)
        .unwrap()
        .join()
        .ok();
}

fn only_report(dir: &Path) -> CrashReport {
    let reports = euc_diagnostics::find_crash_reports(dir).unwrap();
    assert_eq!(reports.len(), 1, "one report in {}", dir.display());
    reports.into_iter().next().unwrap().1
}

#[test]
fn child_segfaults() {
    as_child("child_segfaults", || {
        // SAFETY: raising a signal is how the test crashes on purpose.
        unsafe { libc::raise(libc::SIGSEGV) };
    });
}

#[test]
fn crash_in_child_writes_report() {
    let dir = temp("segv");
    let status = run_child("child_segfaults", &dir);
    assert_eq!(
        status.signal(),
        Some(libc::SIGSEGV),
        "the child died of the signal: {status}"
    );
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Signal(libc::SIGSEGV));
    assert_eq!(report.build_id, "00000000000000b1");
    assert_eq!(report.thread, "crashing");
    assert!(report.message.starts_with("SIGSEGV"));
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    assert!(!report.frames.is_empty(), "a stack was captured");
    assert!(report.frames.iter().all(|frame| frame.starts_with("0x")));
    assert!(report.time_unix_ms > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// TELE-06: the report names the executable by file name only, with its build id and where
/// its code is loaded, and the crash's own frames fall inside it. The child runs from a copy
/// under a folder named like a user's, which must not reach the report.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn the_report_names_the_executable_without_its_folder() {
    let dir = temp("modules");
    let home = dir.join("home").join("jane.doe").join("games");
    std::fs::create_dir_all(&home).unwrap();
    let exe = home.join("crash-fixture");
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let reports = dir.join("reports");
    let status = run_copy(&exe, &reports);
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    let text = std::fs::read_to_string(reports.join("report.json")).unwrap();
    assert!(
        !text.contains("jane.doe"),
        "no folder in the report: {text}"
    );
    let report = only_report(&reports);
    assert_eq!(report.modules.len(), 1);
    let module = &report.modules[0];
    assert_eq!(module.name, "crash-fixture");
    assert!(!module.name.contains('/'));
    assert!(module.id.as_bytes().len() >= 8, "a build id: {}", module.id);
    assert!(module.size > 0);
    let inside = report
        .frames
        .iter()
        .filter_map(|frame| u64::from_str_radix(frame.trim_start_matches("0x"), 16).ok())
        .filter(|addr| module.offset_of(*addr).is_some())
        .count();
    assert!(inside > 0, "some frame is in the executable: {report:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs the copied test binary as the `child_segfaults` child. Another test spawning a child at
/// the same moment can hold the copy's write descriptor between its fork and exec, and the
/// kernel then refuses to run the copy (`ETXTBSY`); that passes in moments, so it is retried
/// (the known flake under load, PLAT-20).
fn run_copy(exe: &Path, reports: &Path) -> std::process::ExitStatus {
    let mut tries = 0;
    loop {
        let started = Command::new(exe)
            .args([
                "--exact",
                "child_segfaults",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(CHILD_ENV, "child_segfaults")
            .env(DIR_ENV, reports)
            .status();
        match started {
            Err(err) if err.raw_os_error() == Some(libc::ETXTBSY) && tries < 200 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            started => return started.unwrap(),
        }
    }
}

/// Writes through a null pointer. Never inlined, so the fault is inside this function.
#[inline(never)]
fn fixture_null_write(at: *mut u8) {
    // SAFETY: none; this is the crash the test is about.
    unsafe { at.write_volatile(1) };
    std::hint::black_box(at);
}

#[test]
fn child_writes_through_null() {
    // The parent reads where the function is from the child, which may be loaded elsewhere.
    as_child("child_writes_through_null", || {
        fixture_null_write(std::hint::black_box(std::ptr::null_mut()));
    });
}

/// TELE-06: a real fault's frame, minus the module's base, is the faulting function's offset
/// in the file. The offset is the same in every run, wherever the image was loaded, so the
/// parent finds it from its own copy of the function.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_faulting_frame_rebases_to_the_functions_offset() {
    let dir = temp("null");
    let status = run_child("child_writes_through_null", &dir);
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    let report = only_report(&dir);
    let module = &report.modules[0];
    let addrs: Vec<u64> = report
        .frames
        .iter()
        .map(|frame| u64::from_str_radix(frame.trim_start_matches("0x"), 16).unwrap())
        .collect();
    // The handler's frames, then libc's signal trampoline (outside the executable), then the
    // instruction that faulted.
    let trampoline = addrs
        .iter()
        .position(|addr| module.offset_of(*addr).is_none())
        .expect("the handler was entered through libc");
    let fault = module
        .offset_of(addrs[trampoline + 1])
        .expect("the fault is in the executable");
    // This process's own base and the function's address give the function's offset.
    let me = fixture_null_write as *const () as usize as u64;
    let own_base = own_load_bias();
    let function = me - own_base;
    assert!(
        (function..function + 64).contains(&fault),
        "the fault at offset {fault:#x} is in fixture_null_write at {function:#x}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// This process's load bias, from `/proc/self/maps`: the lowest mapping of the executable,
/// which is the bias for a position-independent executable (its first segment is at 0).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn own_load_bias() -> u64 {
    let exe = std::env::current_exe().unwrap();
    let exe = exe.to_string_lossy();
    std::fs::read_to_string("/proc/self/maps")
        .unwrap()
        .lines()
        .filter(|line| line.ends_with(exe.as_ref()))
        .filter_map(|line| u64::from_str_radix(line.split('-').next()?, 16).ok())
        .min()
        .expect("the executable is mapped")
}

#[test]
fn child_aborts() {
    as_child("child_aborts", || std::process::abort());
}

#[test]
fn abort_writes_report() {
    let dir = temp("abrt");
    let status = run_child("child_aborts", &dir);
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    assert_eq!(only_report(&dir).kind, CrashKind::Signal(libc::SIGABRT));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn child_panics() {
    as_child("child_panics", || panic!("the reactor is on fire"));
}

#[test]
fn panic_writes_report() {
    let dir = temp("panic");
    run_child("child_panics", &dir);
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Panic);
    assert!(
        report.message.starts_with("the reactor is on fire at "),
        "{}",
        report.message
    );
    assert!(report.message.contains("crash.rs"));
    assert_eq!(report.thread, "crashing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn child_expects_panics() {
    as_child("child_expects_panics", || {
        // Recovered: no report.
        let caught = euc_platform::catch_expected(|| -> u32 { panic!("a recovered loss") });
        caught.expect_err("it panicked").recovered();
        // Not recovered after all: the held report is written and the panic goes on.
        let resumed = std::panic::catch_unwind(|| {
            let caught = euc_platform::catch_expected(|| -> u32 { panic!("not a loss") });
            caught.expect_err("it panicked").resume()
        });
        assert!(resumed.is_err());
        // A panic the call catches itself is reported as any caught panic is.
        let value = euc_platform::catch_expected(|| {
            let _ = std::panic::catch_unwind(|| panic!("caught inside"));
            5
        });
        assert_eq!(value.ok(), Some(5));
    });
}

#[test]
fn an_expected_panic_that_is_recovered_writes_no_report() {
    // RHI-30: a recovered device loss is not a crash.
    let dir = temp("expected");
    let status = run_child("child_expects_panics", &dir);
    assert!(status.success(), "{status}");
    let mut messages: Vec<String> = euc_diagnostics::find_crash_reports(&dir)
        .unwrap()
        .into_iter()
        .map(|(_, report)| {
            assert_eq!(report.kind, CrashKind::Panic);
            report.message
        })
        .collect();
    messages.sort();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(messages[0].starts_with("caught inside at "), "{messages:?}");
    assert!(messages[1].starts_with("not a loss at "), "{messages:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- two threads crashing together (batch5-ruling-b B3a) ----------

/// Runs `child` in a copy of this test binary and gives up on it if it does not end within 30 s:
/// it is killed and the test fails. The poll is a hang guard only; the asserts are on what the
/// child left.
fn run_child_bounded(child: &str, dir: &Path) -> std::process::ExitStatus {
    let mut process = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", child, "--nocapture", "--test-threads", "1"])
        .env(CHILD_ENV, child)
        .env(DIR_ENV, dir)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = process.try_wait().unwrap() {
            return status;
        }
        if started.elapsed() > std::time::Duration::from_secs(30) {
            process.kill().unwrap();
            process.wait().unwrap();
            panic!("{child} did not end within 30 s");
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A pipe's reading and writing ends.
fn pipe() -> (i32, i32) {
    let mut ends = [0i32; 2];
    // SAFETY: `pipe` writes two descriptors into the array.
    assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);
    (ends[0], ends[1])
}

/// Blocks for the handler's next "entered" byte.
fn next_entry(fd: i32) -> u8 {
    let mut byte = 0u8;
    // SAFETY: one byte into a live local.
    let n = unsafe { libc::read(fd, (&raw mut byte).cast(), 1) };
    assert_eq!(n, 1, "the handler's entered byte");
    byte
}

/// Starts a named thread that raises `signal`.
fn crash_on_a_thread(name: &str, signal: i32) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // SAFETY: raising a signal is how the test crashes on purpose.
            unsafe { libc::raise(signal) };
        })
        .unwrap()
}

/// In the child: `first` crashes and is held in the handler before it builds its report; only
/// once it is in does `second` crash; and only once `second` has lost and slept a turn of its
/// wait is `first` let go, when `release` is set. A `second` that raises without waiting never
/// reports that sleep, so it ends the process before `first` is let go. Each step waits on a byte the handler writes, so nothing here
/// depends on timing. A child that sees the wrong byte exits instead of dying of a signal.
fn two_threads_crash(wait_ms: u64, release: bool) {
    let (entered, entered_w) = pipe();
    let (hold, release_w) = pipe();
    euc_platform::set_crash_test_gate(euc_platform::CrashTestGate {
        entered_fd: entered_w,
        hold_fd: hold,
        nested_signal: 0,
        wait_ms,
    });
    let first = crash_on_a_thread("first", libc::SIGSEGV);
    if next_entry(entered) != b'W' {
        eprintln!("the first thread in did not win");
        std::process::exit(3);
    }
    let _second = crash_on_a_thread("second", libc::SIGBUS);
    if next_entry(entered) != b'L' {
        eprintln!("the second thread in did not lose");
        std::process::exit(4);
    }
    if next_entry(entered) != b'S' {
        eprintln!("the second thread did not wait");
        std::process::exit(5);
    }
    if release {
        // SAFETY: one byte from a live local.
        unsafe { libc::write(release_w, (&raw const release).cast(), 1) };
    }
    // The process ends under this join: of `first`'s raise, or of `second`'s after its wait.
    let _ = first.join();
}

#[test]
fn child_two_threads_crash_together() {
    // A minute's wait: the only way this child ends is `first` finishing its report.
    as_child("child_two_threads_crash_together", || {
        two_threads_crash(60_000, true)
    });
}

#[test]
fn a_second_crashing_thread_waits_for_the_first_threads_report() {
    let dir = temp("two_threads");
    let status = run_child_bounded("child_two_threads_crash_together", &dir);
    assert_eq!(
        status.signal(),
        Some(libc::SIGSEGV),
        "the child died of the first thread's signal: {status}"
    );
    // Exactly one report, whole (it parses), and the first thread's.
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Signal(libc::SIGSEGV));
    assert_eq!(report.thread, "first");
    assert_eq!(report.build_id, "00000000000000b1");
    assert!(report.message.starts_with("SIGSEGV"));
    assert!(report.time_unix_ms > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn child_first_thread_is_stuck() {
    as_child("child_first_thread_is_stuck", || {
        two_threads_crash(50, false)
    });
}

#[test]
fn a_stuck_first_thread_cannot_hang_the_process() {
    let dir = temp("stuck");
    // `first` is never let go, so the child can end only when `second`'s wait runs out.
    let status = run_child_bounded("child_first_thread_is_stuck", &dir);
    assert_eq!(
        status.signal(),
        Some(libc::SIGBUS),
        "the waiting thread ended the process with its own signal: {status}"
    );
    let reports = euc_diagnostics::find_crash_reports(&dir).unwrap();
    assert!(reports.is_empty(), "the stuck thread wrote nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn child_faults_again_while_reporting() {
    as_child("child_faults_again_while_reporting", || {
        // `first` crashes with SIGSEGV, and its handler then executes an illegal instruction
        // once the report is built, as a bug in the handler would. A waiter would wait a minute;
        // the parent gives the child 30 s. `first` is not the thread that installed the
        // handler, so the handler runs on that thread's own signal stack, which here, like the
        // one std gives every thread, has room for one kernel signal frame and the handler but
        // not a second frame: a nested handler overflowed it and the child died of SIGSEGV.
        euc_platform::set_crash_test_gate(euc_platform::CrashTestGate {
            entered_fd: -1,
            hold_fd: -1,
            nested_signal: libc::SIGILL,
            wait_ms: 60_000,
        });
        let _ = crash_on_a_tight_signal_stack("first", libc::SIGSEGV).join();
    });
}

/// The bytes a thread's signal stack gives the handler beyond one kernel signal frame.
const HANDLER_ROOM: usize = 3072;

/// Starts a named thread that raises `signal` on a signal stack of one kernel signal frame and
/// [`HANDLER_ROOM`] bytes, so a second signal frame on it cannot fit.
fn crash_on_a_tight_signal_stack(name: &str, signal: i32) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let size = signal_frame_bytes() + HANDLER_ROOM;
            let stack: &'static mut [u8] = Box::leak(vec![0u8; size].into_boxed_slice());
            let alt = libc::stack_t {
                ss_sp: stack.as_mut_ptr().cast(),
                ss_flags: 0,
                ss_size: size,
            };
            // SAFETY: the stack is leaked, so it outlives the thread; `sigaltstack` only records
            // it for this thread. Raising a signal is how the test crashes on purpose.
            unsafe {
                assert_eq!(libc::sigaltstack(&alt, std::ptr::null_mut()), 0);
                libc::raise(signal);
            }
        })
        .unwrap()
}

/// The size of one kernel signal frame on this machine: the kernel's `AT_MINSIGSTKSZ` on Linux,
/// which grows with the CPU's register state, else `MINSIGSTKSZ`.
fn signal_frame_bytes() -> usize {
    #[cfg(target_os = "linux")]
    {
        // Linux's auxv tag for the minimum signal stack size (uapi `auxvec.h`, x86-64 and arm64).
        const AT_MINSIGSTKSZ: libc::c_ulong = 51;
        // SAFETY: `getauxval` reads the process's auxiliary vector; 0 means the tag is absent.
        let bytes = unsafe { libc::getauxval(AT_MINSIGSTKSZ) } as usize;
        if bytes > 0 {
            return bytes;
        }
    }
    libc::MINSIGSTKSZ
}

#[test]
fn a_fault_inside_the_handler_ends_the_process_at_once() {
    let dir = temp("nested");
    let status = run_child_bounded("child_faults_again_while_reporting", &dir);
    assert_eq!(
        status.signal(),
        Some(libc::SIGILL),
        "the nested fault's signal, without waiting: {status}"
    );
    let reports = euc_diagnostics::find_crash_reports(&dir).unwrap_or_default();
    assert!(
        reports.is_empty(),
        "the report the fault interrupted is not written"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- stack overflows on every thread (PLAT-20) ----------

/// Recurses until the thread's stack runs out. Each frame keeps a kilobyte live, so the
/// overflow comes fast and cannot be turned into a loop.
#[allow(unconditional_recursion)]
#[inline(never)]
fn overflow(depth: u64) -> u64 {
    let mut pad = [0u8; 1024];
    pad[0] = depth as u8;
    std::hint::black_box(&mut pad);
    overflow(depth + 1).wrapping_add(u64::from(pad[1]))
}

#[test]
fn child_overflows_a_guarded_thread() {
    // The hook is installed on another thread; this one only went through `spawn_guarded`.
    as_child("child_overflows_a_guarded_thread", || {
        let _ = euc_platform::spawn_guarded(
            std::thread::Builder::new().name("overflowing".into()),
            || overflow(0),
        )
        .unwrap()
        .join();
    });
}

#[test]
fn a_stack_overflow_on_a_guarded_thread_is_reported() {
    let dir = temp("overflow_guarded");
    let status = run_child_bounded("child_overflows_a_guarded_thread", &dir);
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Signal(libc::SIGSEGV));
    #[cfg(target_os = "linux")]
    assert_eq!(report.thread, "overflowing");
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    assert!(!report.frames.is_empty(), "a stack was captured");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A thread no Rust code started: `pthread_create` with a C entry point, so it has no
/// alternate stack from std. It guards itself when `arg` is not null, then overflows.
extern "C" fn foreign_thread(arg: *mut libc::c_void) -> *mut libc::c_void {
    #[cfg(target_os = "linux")]
    // SAFETY: PR_SET_NAME reads a NUL-terminated name of at most 16 bytes.
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"foreign".as_ptr(), 0, 0, 0)
    };
    if !arg.is_null() {
        euc_platform::guard_current_thread().unwrap();
    }
    std::hint::black_box(overflow(0));
    std::ptr::null_mut()
}

/// Runs [`foreign_thread`] and waits for it; the process dies while it waits.
fn run_foreign_thread(guard: bool) {
    // SAFETY: `pthread_create` writes the new thread's id into the zeroed id; the entry point
    // matches the C signature and its argument is only compared with null.
    unsafe {
        let mut thread: libc::pthread_t = std::mem::zeroed();
        let arg = if guard {
            std::ptr::dangling_mut::<libc::c_void>()
        } else {
            std::ptr::null_mut()
        };
        assert_eq!(
            libc::pthread_create(&mut thread, std::ptr::null(), foreign_thread, arg),
            0
        );
        libc::pthread_join(thread, std::ptr::null_mut());
    }
}

#[test]
fn child_overflows_a_foreign_thread_that_guards_itself() {
    as_child(
        "child_overflows_a_foreign_thread_that_guards_itself",
        || run_foreign_thread(true),
    );
}

#[test]
fn a_stack_overflow_on_a_foreign_thread_that_guards_itself_is_reported() {
    let dir = temp("overflow_foreign");
    let status = run_child_bounded("child_overflows_a_foreign_thread_that_guards_itself", &dir);
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Signal(libc::SIGSEGV));
    #[cfg(target_os = "linux")]
    assert_eq!(report.thread, "foreign");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn child_overflows_an_unguarded_foreign_thread() {
    as_child("child_overflows_an_unguarded_foreign_thread", || {
        run_foreign_thread(false)
    });
}

/// What a foreign thread gets without the call: the kernel cannot run the handler on the
/// overflowed stack, so the process ends of the fault with no report. This pins the
/// documented behaviour, so a change to it is seen.
#[test]
fn a_stack_overflow_on_an_unguarded_foreign_thread_ends_the_process_without_a_report() {
    let dir = temp("overflow_unguarded");
    let status = run_child_bounded("child_overflows_an_unguarded_foreign_thread", &dir);
    assert!(
        matches!(status.signal(), Some(libc::SIGSEGV | libc::SIGBUS)),
        "{status}"
    );
    let reports = euc_diagnostics::find_crash_reports(&dir).unwrap_or_default();
    assert!(reports.is_empty(), "no report: {reports:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// MCP-23 C16: installing the stop flag (SIGINT, SIGTERM) after the crash handler leaves the
/// crash handler's signals alone, so a crash is still reported.
#[test]
fn child_segfaults_with_the_stop_flag() {
    as_child("child_segfaults_with_the_stop_flag", || {
        euc_platform::install_stop_signals().unwrap();
        // SAFETY: raising a signal is how the test crashes on purpose.
        unsafe { libc::raise(libc::SIGSEGV) };
    });
}

#[test]
fn a_crash_is_still_reported_with_the_stop_flag_installed() {
    let dir = temp("segv_stop");
    let status = run_child("child_segfaults_with_the_stop_flag", &dir);
    assert_eq!(status.signal(), Some(libc::SIGSEGV), "{status}");
    assert_eq!(only_report(&dir).kind, CrashKind::Signal(libc::SIGSEGV));
    let _ = std::fs::remove_dir_all(&dir);
}

/// SIGTERM and SIGINT, with the flag installed, set it instead of ending the process.
#[test]
fn a_stop_signal_sets_the_flag() {
    if std::env::var(CHILD_ENV).is_ok() {
        return;
    }
    euc_platform::install_stop_signals().unwrap();
    // SAFETY: raising a signal whose handler only stores to an atomic.
    unsafe { libc::raise(libc::SIGTERM) };
    assert_eq!(
        euc_platform::stop_requested(),
        Some(euc_platform::StopSignal::Terminate)
    );
    // SAFETY: as above.
    unsafe { libc::raise(libc::SIGINT) };
    assert_eq!(
        euc_platform::stop_requested(),
        Some(euc_platform::StopSignal::Interrupt)
    );
}
