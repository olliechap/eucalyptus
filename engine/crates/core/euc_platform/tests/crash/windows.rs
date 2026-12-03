// The Windows cases: a vectored exception handler and the C runtime's SIGABRT (PLAT-21).
// Included by `tests/crash.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_diagnostics::{CrashKind, CrashReport};
use euc_platform::CrashHook;

const CHILD_ENV: &str = "EUC_PLATFORM_CRASH_CHILD";
const DIR_ENV: &str = "EUC_PLATFORM_CRASH_DIR";

/// `EXCEPTION_ACCESS_VIOLATION`, the exit code of a process that dies of one.
const ACCESS_VIOLATION: u32 = 0xC000_0005;
/// The C runtime's `SIGABRT`.
const SIGABRT: i32 = 22;

unsafe extern "C" {
    fn abort() -> !;
}

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("euc_platform_crash_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// In the child: install, then run `crash` on a thread named `crashing`. In the parent (no env
/// var), do nothing.
fn as_child(name: &str, crash: impl FnOnce() + Send + 'static) {
    if std::env::var(CHILD_ENV).as_deref() != Ok(name) {
        return;
    }
    let dir = PathBuf::from(std::env::var(DIR_ENV).unwrap());
    let _hook = CrashHook::install(dir, "00000000000000b1").unwrap();
    euc_platform::spawn_guarded(std::thread::Builder::new().name("crashing".into()), crash)
        .unwrap()
        .join()
        .ok();
}

/// Runs `child` and waits for it, at most 30 s, so a handler that never ends the process fails
/// the test instead of hanging it.
fn run_child(child: &str, dir: &Path) -> std::process::ExitStatus {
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

fn only_report(dir: &Path) -> CrashReport {
    let reports = euc_diagnostics::find_crash_reports(dir).unwrap();
    assert_eq!(reports.len(), 1, "one report in {}", dir.display());
    reports.into_iter().next().unwrap().1
}

#[inline(never)]
fn fixture_null_write(at: *mut u8) {
    // SAFETY: none: writing through a null pointer is how the test crashes on purpose.
    unsafe { std::ptr::write_volatile(at, 1) };
}

#[test]
fn child_access_violation() {
    as_child("child_access_violation", || {
        fixture_null_write(std::hint::black_box(std::ptr::null_mut()))
    });
}

#[test]
fn an_access_violation_writes_a_report_and_the_child_dies_of_it() {
    let dir = temp("access_violation");
    let status = run_child("child_access_violation", &dir);
    assert_eq!(
        status.code().map(|code| code as u32),
        Some(ACCESS_VIOLATION),
        "the child died of the access violation: {status}"
    );
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Exception(ACCESS_VIOLATION));
    assert_eq!(report.build_id, "00000000000000b1");
    assert_eq!(report.thread, "crashing");
    assert!(
        report.message.starts_with("EXCEPTION_ACCESS_VIOLATION"),
        "{}",
        report.message
    );
    assert!(!report.frames.is_empty(), "a stack was captured");
    assert!(report.frames.iter().all(|frame| frame.starts_with("0x")));
    assert!(report.time_unix_ms > 1_600_000_000_000, "{}", report.time_unix_ms);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn child_panics() {
    as_child("child_panics", || panic!("the reactor is on fire"));
}

#[test]
fn a_panic_writes_a_report_with_a_stack() {
    let dir = temp("panic");
    // The panic ends only its thread, which the child joins: the hook writes the report and
    // the process goes on, as on Unix. So the child's exit status says nothing here.
    run_child("child_panics", &dir);
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Panic);
    assert!(
        report.message.starts_with("the reactor is on fire at "),
        "{}",
        report.message
    );
    assert!(report.message.contains("crash/windows.rs"), "{}", report.message);
    assert_eq!(report.thread, "crashing");
    assert!(!report.frames.is_empty(), "a stack was captured");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn child_aborts() {
    // SAFETY: the C runtime's `abort` raises SIGABRT, which is how the test crashes on purpose.
    as_child("child_aborts", || unsafe { abort() });
}

#[test]
fn a_c_abort_writes_a_report_and_the_child_still_aborts() {
    let dir = temp("abort");
    let status = run_child("child_aborts", &dir);
    // The C runtime's abort ends the process with exit code 3.
    assert_eq!(status.code(), Some(3), "{status}");
    let report = only_report(&dir);
    assert_eq!(report.kind, CrashKind::Signal(SIGABRT));
    assert!(report.message.starts_with("SIGABRT"), "{}", report.message);
    assert_eq!(report.thread, "crashing");
    let _ = std::fs::remove_dir_all(&dir);
}
