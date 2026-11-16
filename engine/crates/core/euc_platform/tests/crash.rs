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
    let status = Command::new(&exe)
        .args([
            "--exact",
            "child_segfaults",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD_ENV, "child_segfaults")
        .env(DIR_ENV, &reports)
        .status()
        .unwrap();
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
