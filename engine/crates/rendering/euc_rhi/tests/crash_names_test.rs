//! VER-59: a plain `#[test]` GPU test that dies of a fatal signal after
//! `Device::headless_for_test` is named on standard error, so a crash in a test binary says
//! which test was running. The crash runs in a child process: this binary run again for the
//! one child test.
#![cfg(unix)]
#![allow(unsafe_code)]

use std::os::unix::process::ExitStatusExt;
use std::process::Command;

const CHILD_ENV: &str = "EUC_RHI_CRASH_NAMES_CHILD";
const LINE: &str = "euc: the process died of a fatal signal while this test was running: ";

#[test]
fn a_gpu_test_that_segfaults() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let _device = euc_rhi::Device::headless_for_test();
    // SAFETY: raising a signal is how the test crashes on purpose.
    unsafe { libc::raise(libc::SIGSEGV) };
}

#[test]
fn a_crashing_gpu_test_is_named() {
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_gpu_test_that_segfaults",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD_ENV, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.signal(),
        Some(libc::SIGSEGV),
        "{}: {stderr}",
        out.status
    );
    let named: Vec<&str> = stderr
        .lines()
        .filter_map(|line| line.strip_prefix(LINE))
        .collect();
    assert_eq!(named, ["a_gpu_test_that_segfaults"], "{stderr}");
}
