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
fn run_child(child: &str, dir: &Path) -> std::process::ExitStatus {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", child, "--nocapture", "--test-threads", "1"])
        .env(CHILD_ENV, child)
        .env(DIR_ENV, dir)
        .status()
        .unwrap()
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
