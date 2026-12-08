//! KERN-42: a stack overflow in a job writes a crash report that names the job worker. The test
//! runs this binary again as a child that installs the crash handler and overflows a worker's
//! stack; the parent reads the report.
#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Command;

use euc_kernel::{JobDesc, JobSystem, TaskPriority};
use euc_memory::MemTag;

const CHILD_ENV: &str = "EUC_KERNEL_OVERFLOW_CHILD";
const DIR_ENV: &str = "EUC_KERNEL_OVERFLOW_DIR";
const CHILD: &str = "child_overflows_a_job_worker";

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
fn child_overflows_a_job_worker() {
    if std::env::var(CHILD_ENV).as_deref() != Ok(CHILD) {
        return;
    }
    let dir = PathBuf::from(std::env::var(DIR_ENV).unwrap());
    let _hook = euc_platform::CrashHook::install(dir, "00000000000000c2").unwrap();
    let jobs = JobSystem::new(1);
    let desc = JobDesc {
        name: "overflow",
        priority: TaskPriority::Normal,
        tag: MemTag::Kernel,
    };
    // Not waited on: a wait could run the job on this thread instead of the worker's.
    let _job = jobs.spawn(desc, || {
        std::hint::black_box(overflow(0));
    });
    loop {
        std::thread::park();
    }
}

#[test]
fn a_stack_overflow_in_a_job_writes_a_report_naming_the_worker() {
    let dir = std::env::temp_dir().join(format!("euc_kernel_overflow_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD, "--nocapture", "--test-threads", "1"])
        .env(CHILD_ENV, CHILD)
        .env(DIR_ENV, &dir)
        .spawn()
        .unwrap();
    // Bounded, so a handler that never ends the process fails the test instead of hanging it.
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > std::time::Duration::from_secs(30) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the child did not end within 30 s");
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert!(
        status.signal().is_some(),
        "the child died of the fault: {status}"
    );
    let text = std::fs::read_to_string(dir.join("report.json")).expect("a crash report");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    #[cfg(target_os = "linux")]
    assert_eq!(report["thread"], "euc-worker-0", "{text}");
    #[cfg(not(target_os = "linux"))]
    assert!(report["thread"].is_string(), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
