//! A decode job that holds the last reference to its pool (IO-12): the pool drops on its own
//! worker without joining it. In a file of its own, so its panic counter sees no other test's
//! workers. Calls libzstd, which Miri cannot run.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant};

use euc_asset_db::AssetId;
use euc_io::{
    Io, IoConfig, IoPriority, IoRequest, PackageAsset, PackageMount, PackageReader, PackageWriter,
    ResidencyManager, VerifyMode, Vfs,
};
use euc_kernel::{JobDesc, JobSystem, ProfilerHooks, TaskPriority};

/// Panics on pool workers.
static WORKER_PANICS: AtomicU32 = AtomicU32::new(0);

fn count_worker_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let worker = std::thread::current()
                .name()
                .is_some_and(|name| name.starts_with("euc-worker"));
            if worker {
                WORKER_PANICS.fetch_add(1, Ordering::SeqCst);
            }
            previous(info);
        }));
    });
}

/// Polls until `done` holds, failing after a minute.
fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out waiting for {what}"
        );
        std::thread::yield_now();
    }
}

/// Notes when a decode job has ended, after its captures dropped.
#[derive(Default)]
struct DecodeEnded(AtomicBool);

impl ProfilerHooks for DecodeEnded {
    fn job_end(&self, name: &'static str) {
        if name == "euc.io.decode" {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn dropping_the_pool_first_does_not_join_a_worker_from_itself() {
    count_worker_panics();
    let level: Vec<u8> = (0..400_000u32).map(|n| (n % 251) as u8).collect();
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(3).unwrap();
    writer
        .add(PackageAsset {
            id: AssetId(1),
            type_name: "euc.data".into(),
            path: Some("multi.bin".into()),
            locality: 0,
            levels: vec![level],
        })
        .unwrap();
    let reader =
        PackageReader::from_bytes("t.mpak", writer.finish().unwrap(), VerifyMode::Always).unwrap();
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(PackageMount::new(reader)), 0);

    let jobs = Arc::new(JobSystem::new(1));
    let ended = Arc::new(DecodeEnded::default());
    jobs.set_profiler(Arc::clone(&ended) as Arc<dyn ProfilerHooks>);
    let io = Io::new(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig {
            threads: 2,
            ..IoConfig::default()
        },
    )
    .with_jobs(Arc::clone(&jobs));
    // Hold the pool's only worker.
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let started = Arc::new(AtomicBool::new(false));
    let (inner, flag) = (Arc::clone(&gate), Arc::clone(&started));
    jobs.spawn(
        JobDesc {
            name: "test.gate",
            priority: TaskPriority::Critical,
            tag: euc_memory::MemTag::Untagged,
        },
        move || {
            flag.store(true, Ordering::Release);
            let mut open = inner.0.lock().unwrap();
            while !*open {
                open = inner.1.wait(open).unwrap();
            }
        },
    );
    until("the gate job", || started.load(Ordering::Acquire));
    let handle = io.request(IoRequest::asset(AssetId(1), 0, IoPriority::Visible));
    until("the read to reach the decode stage", || {
        let stats = io.stats();
        stats.queued == 0 && stats.in_flight == 0 && stats.stored_bytes > 0
    });
    // The pool, then the `Io`, then the handle: the queued decode job holds the last
    // references to the pool.
    drop(jobs);
    drop(io);
    drop(handle);
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    until("the decode job to end", || ended.0.load(Ordering::SeqCst));
    assert_eq!(WORKER_PANICS.load(Ordering::SeqCst), 0);
}
