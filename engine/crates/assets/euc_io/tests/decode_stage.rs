//! The decode stage for game reads (IO-12): IO threads read and check hashes, kernel jobs
//! decode at the module spec's priorities, and `io.max_in_flight_mb` admits a read only when
//! its sizes from the TOC fit. Every test here calls libzstd, which Miri cannot run.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use euc_asset_db::AssetId;
use euc_io::package::Codec;
use euc_io::{
    Io, IoConfig, IoError, IoPriority, IoRequest, IoSource, LoadingScope, PackageAsset,
    PackageMount, PackageReader, PackageWriter, RequestHandle, RequestStatus, ResidencyManager,
    VerifyMode, Vfs,
};
use euc_kernel::{JobDesc, JobMode, JobSystem, ProfilerHooks, TaskPriority};

const WAIT: Duration = Duration::from_secs(60);

/// Bytes that compress like cooked content.
fn content(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (state >> 16).is_multiple_of(5) {
                (state >> 24) as u8
            } else {
                b"position normal uv0 tangent "[i % 28]
            }
        })
        .collect()
}

/// Bytes zstd cannot shrink, so their blocks stay raw.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn asset(id: u128, path: &str, levels: Vec<Vec<u8>>) -> PackageAsset {
    PackageAsset {
        id: AssetId(id),
        type_name: "euc.data".into(),
        path: Some(path.into()),
        locality: 0,
        levels,
    }
}

const MULTI: AssetId = AssetId(1);
const ONE: AssetId = AssetId(2);
const RAW: AssetId = AssetId(3);
const BIG: AssetId = AssetId(4);
const HELD: AssetId = AssetId(5);

/// A multi-block zstd level, a one-block zstd level, a raw level, a 2 MiB level that
/// compresses well, and a 600 KiB one.
fn assets() -> Vec<PackageAsset> {
    vec![
        asset(1, "multi.bin", vec![content(400_000, 1)]),
        asset(2, "one.bin", vec![content(20_000, 2)]),
        asset(3, "raw.bin", vec![noise(100_000, 3)]),
        asset(4, "big.bin", vec![content(2 << 20, 4)]),
        asset(5, "held.bin", vec![content(600 << 10, 5)]),
    ]
}

fn pack(assets: Vec<PackageAsset>) -> Vec<u8> {
    let mut writer = PackageWriter::new(9, 1);
    writer.set_zstd_level(9).unwrap();
    for asset in assets {
        writer.add(asset).unwrap();
    }
    writer.finish().unwrap()
}

fn reader(bytes: Vec<u8>) -> PackageReader {
    PackageReader::from_bytes("t.mpak", bytes, VerifyMode::Always).unwrap()
}

fn io_over(bytes: Vec<u8>, config: IoConfig, jobs: Option<Arc<JobSystem>>) -> Io {
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(PackageMount::new(reader(bytes))), 0);
    let io = Io::new(vfs, Arc::new(ResidencyManager::new([1 << 40; 7])), config);
    match jobs {
        Some(jobs) => io.with_jobs(jobs),
        None => io,
    }
}

fn config() -> IoConfig {
    IoConfig {
        threads: 2,
        ..IoConfig::default()
    }
}

fn wait(handle: &RequestHandle) -> Result<Vec<u8>, IoError> {
    handle.wait_timeout(&LoadingScope::begin("test"), WAIT)
}

/// Polls until `done` holds, failing after a minute.
fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::yield_now();
    }
}

/// Holds a pool's only worker until opened.
struct Gate(Arc<(Mutex<bool>, std::sync::Condvar)>);

impl Gate {
    fn hold(jobs: &JobSystem) -> Self {
        let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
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
        Gate(gate)
    }

    fn open(&self) {
        *self.0 .0.lock().unwrap() = true;
        self.0 .1.notify_all();
    }
}

fn range(id: AssetId, offset: u64, len: u64) -> IoRequest {
    IoRequest {
        source: IoSource::AssetRange { id, offset, len },
        ..IoRequest::asset(id, 0, IoPriority::Visible)
    }
}

/// The reads `io_threads_never_decode` makes, with the bytes each must give: whole levels of
/// every kind, a range, and a pair of ranges the scheduler coalesces.
fn read_everything(io: &Io, expect: &PackageReader) {
    for id in [MULTI, ONE, RAW] {
        let handle = io.request(IoRequest::asset(id, 0, IoPriority::Visible));
        assert_eq!(
            wait(&handle).unwrap(),
            expect.read_level(id, 0).unwrap(),
            "{id}"
        );
    }
    let handle = io.request(range(MULTI, 70_000, 100_000));
    assert_eq!(
        wait(&handle).unwrap(),
        expect.read_range(MULTI, 70_000, 100_000).unwrap()
    );
    // A path range through the package reads only its part.
    let handle = io.request(IoRequest {
        source: IoSource::Path {
            path: "multi.bin".into(),
            offset: 30_000,
            len: Some(150_000),
        },
        ..IoRequest::path("multi.bin", IoPriority::Visible)
    });
    assert_eq!(
        wait(&handle).unwrap(),
        expect.read_range(MULTI, 30_000, 150_000).unwrap()
    );
    io.pause();
    let pair = [
        io.request(range(MULTI, 10_000, 5_000)),
        io.request(range(MULTI, 200_000, 9_000)),
    ];
    io.resume();
    assert_eq!(
        wait(&pair[0]).unwrap(),
        expect.read_range(MULTI, 10_000, 5_000).unwrap()
    );
    assert_eq!(
        wait(&pair[1]).unwrap(),
        expect.read_range(MULTI, 200_000, 9_000).unwrap()
    );
    assert!(io.stats().coalesced >= 1, "the pair shared one read");
}

#[test]
#[cfg_attr(miri, ignore)]
fn io_threads_never_decode() {
    let bytes = pack(assets());
    let expect = reader(bytes.clone());
    assert!(expect.level_block_count(MULTI, 0) > 1);
    assert_eq!(expect.level_block_count(ONE, 0), 1);
    assert!(expect.blocks().iter().any(|b| b.codec == Codec::Raw as u8));

    // A usable pool: every compressed read decodes on a job.
    let io = io_over(bytes.clone(), config(), Some(Arc::new(JobSystem::new(4))));
    read_everything(&io, &expect);
    let stats = io.stats();
    // MULTI, ONE, the range, the path range and the coalesced pair; the raw level needs no
    // decode.
    assert_eq!(stats.decodes, 5, "{stats:?}");
    assert_eq!(stats.io_thread_decodes, 0);
    assert_eq!((stats.stored_bytes, stats.unclaimed_bytes), (0, 0));
    drop(io);

    // No pool, a pool without workers, a shuffle pool: the IO threads decode, and nothing hangs.
    let fallbacks = [
        None,
        Some(Arc::new(JobSystem::new(0))),
        Some(Arc::new(JobSystem::with_mode(
            2,
            JobMode::Shuffle { seed: 7 },
        ))),
    ];
    for jobs in fallbacks {
        let io = io_over(bytes.clone(), config(), jobs);
        read_everything(&io, &expect);
        let stats = io.stats();
        assert_eq!(stats.decodes, 5, "{stats:?}");
        assert_eq!(stats.io_thread_decodes, stats.decodes);
    }
}

/// Records each decode job's priority.
#[derive(Default)]
struct Priorities(Mutex<Vec<TaskPriority>>);

impl Priorities {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<TaskPriority>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl ProfilerHooks for Priorities {
    fn job_begin(&self, name: &'static str, priority: TaskPriority) {
        if name == "euc.io.decode" {
            self.lock().push(priority);
        }
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn decode_priority_follows_the_request() {
    let bytes = pack(assets());
    let want = [
        (IoPriority::Critical, TaskPriority::High),
        (IoPriority::Visible, TaskPriority::High),
        (IoPriority::Near, TaskPriority::Background),
        (IoPriority::Prefetch, TaskPriority::Background),
        (IoPriority::Background, TaskPriority::Background),
    ];
    for (priority, decode) in want {
        // A fresh pool for each read, so the read has exactly one decode job.
        let jobs = Arc::new(JobSystem::new(2));
        let seen = Arc::new(Priorities::default());
        jobs.set_profiler(Arc::clone(&seen) as Arc<dyn ProfilerHooks>);
        let io = io_over(bytes.clone(), config(), Some(jobs));
        let handle = io.request(IoRequest::asset(ONE, 0, priority));
        wait(&handle).unwrap();
        drop(io);
        assert_eq!(*seen.lock(), [decode], "{priority:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn admission_counts_decoded_size() {
    let config = IoConfig {
        threads: 2,
        max_in_flight_bytes: 1 << 20,
        ..IoConfig::default()
    };
    let io = io_over(pack(assets()), config, Some(Arc::new(JobSystem::new(2))));
    let held = io.request(IoRequest::asset(HELD, 0, IoPriority::Visible));
    until("the held read", || held.status() == RequestStatus::Done);
    assert_eq!(io.stats().unclaimed_bytes, 600 << 10);

    let big = io.request(IoRequest::asset(BIG, 0, IoPriority::Visible));
    // 600 KiB held plus its stored bytes and 2 MiB decoded do not fit in 1 MiB.
    assert_eq!(
        big.wait_timeout(&LoadingScope::begin("test"), Duration::from_millis(50)),
        Err(IoError::Timeout)
    );
    assert_eq!(big.status(), RequestStatus::Queued);
    assert_eq!(io.stats().queued, 1);

    // Claimed: nothing is held, so it runs alone.
    assert_eq!(held.take_bytes().unwrap().len(), 600 << 10);
    assert_eq!(wait(&big).unwrap().len(), 2 << 20);
    let stats = io.stats();
    assert_eq!(
        (stats.stored_bytes, stats.unclaimed_bytes),
        (0, 0),
        "{stats:?}"
    );
}

#[test]
#[cfg_attr(miri, ignore)]
fn critical_reads_pass_a_full_decode_stage() {
    let config = IoConfig {
        threads: 2,
        max_in_flight_bytes: 1 << 20,
        ..IoConfig::default()
    };
    let jobs = Arc::new(JobSystem::new(1));
    let io = io_over(pack(assets()), config, Some(Arc::clone(&jobs)));
    // Fill the decoded counter past the limit.
    let held = io.request(IoRequest::asset(BIG, 0, IoPriority::Visible));
    until("the held read", || held.status() == RequestStatus::Done);
    let gate = Gate::hold(&jobs);

    let critical = io.request(IoRequest::asset(MULTI, 0, IoPriority::Critical));
    let visible = io.request(IoRequest::asset(ONE, 0, IoPriority::Visible));
    until("the critical read's admission", || {
        io.stats().stored_bytes > 0
    });
    // Admission charges and marks a read in flight under one lock, so once the charge shows,
    // so does `InFlight`.
    assert_eq!(visible.status(), RequestStatus::Queued);
    assert_eq!(critical.status(), RequestStatus::InFlight);

    gate.open();
    assert_eq!(wait(&critical).unwrap().len(), 400_000);
    assert_eq!(
        visible.status(),
        RequestStatus::Queued,
        "still over the limit"
    );
    drop(held);
    assert_eq!(wait(&visible).unwrap().len(), 20_000);
    assert!(critical.completion_index() < visible.completion_index());
}

#[test]
fn a_cancel_right_after_admission_is_kept() {
    // A cancel once the read is charged must take the in-flight path: before admission marked
    // the read `InFlight` under its lock, a cancel in that gap saw `Queued`, found nothing to
    // remove from the queue, and was dropped, and the read's bytes stayed unclaimed for good.
    let jobs = Arc::new(JobSystem::new(1));
    let io = io_over(pack(assets()), config(), Some(Arc::clone(&jobs)));
    let gate = Gate::hold(&jobs);
    let read = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    until("the read's admission", || io.stats().stored_bytes > 0);
    assert_eq!(read.status(), RequestStatus::InFlight);
    read.cancel();
    assert_eq!(read.status(), RequestStatus::Cancelled);
    gate.open();
    until("the read to finish", || {
        let stats = io.stats();
        stats.in_flight == 0 && stats.stored_bytes == 0
    });
    let stats = io.stats();
    assert_eq!(stats.cancelled, 1);
    assert_eq!(stats.completed, 0);
    assert_eq!(stats.unclaimed_bytes, 0, "a cancelled read holds no bytes");
    assert_eq!(read.take_bytes(), None);
}

/// Recomputes block `index`'s stored hash after its bytes changed.
fn rehash(bytes: &mut [u8], index: usize) {
    let block_off = u64::from_le_bytes(bytes[38..46].try_into().unwrap()) as usize;
    let entry = block_off + index * 24;
    let offset = u64::from_le_bytes(bytes[entry..entry + 8].try_into().unwrap()) as usize;
    let csize = u32::from_le_bytes(bytes[entry + 8..entry + 12].try_into().unwrap()) as usize;
    let hash = xxhash_rust::xxh3::xxh3_64(&bytes[offset..offset + csize]) as u32;
    bytes[entry + 20..entry + 24].copy_from_slice(&hash.to_le_bytes());
}

#[test]
#[cfg_attr(miri, ignore)]
fn decode_error_fails_one_request() {
    let mut bytes = pack(assets());
    let good = reader(bytes.clone());
    // MULTI's blocks come first: break the frames of its blocks 2 and 5.
    assert!(good.level_block_count(MULTI, 0) >= 6);
    for index in [2usize, 5] {
        let block = good.blocks()[index];
        assert_eq!(block.codec, Codec::Zstd as u8);
        let start = block.offset as usize;
        for byte in &mut bytes[start + 8..start + block.csize as usize - 4] {
            *byte = byte.wrapping_mul(31).wrapping_add(7);
        }
        rehash(&mut bytes, index);
    }
    let io = io_over(bytes, config(), Some(Arc::new(JobSystem::new(4))));
    let broken = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    assert_eq!(
        wait(&broken),
        Err(IoError::Corrupt {
            package: "t.mpak".into(),
            block: 2
        })
    );
    let next = io.request(IoRequest::asset(ONE, 0, IoPriority::Visible));
    assert_eq!(wait(&next).unwrap(), good.read_level(ONE, 0).unwrap());
    let stats = io.stats();
    assert_eq!((stats.stored_bytes, stats.unclaimed_bytes), (0, 0));
}

#[test]
#[cfg_attr(miri, ignore)]
fn cancel_during_decode_releases_its_bytes() {
    let jobs = Arc::new(JobSystem::new(1));
    let io = io_over(pack(assets()), config(), Some(Arc::clone(&jobs)));
    let gate = Gate::hold(&jobs);
    let handle = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    until("the read to reach the decode stage", || {
        let stats = io.stats();
        stats.queued == 0 && stats.in_flight == 0 && stats.stored_bytes > 0
    });
    handle.cancel();
    gate.open();
    until("the decode to end", || io.stats().stored_bytes == 0);
    assert_eq!(handle.status(), RequestStatus::Cancelled);
    assert_eq!(io.stats().unclaimed_bytes, 0);
}

#[test]
#[cfg_attr(miri, ignore)]
fn dropping_io_cancels_reads_in_the_decode_stage() {
    let jobs = Arc::new(JobSystem::new(1));
    let io = io_over(pack(assets()), config(), Some(Arc::clone(&jobs)));
    let gate = Gate::hold(&jobs);
    let handle = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    until("the read to reach the decode stage", || {
        let stats = io.stats();
        stats.queued == 0 && stats.in_flight == 0 && stats.stored_bytes > 0
    });
    drop(io);
    assert_eq!(handle.status(), RequestStatus::Cancelled);
    assert_eq!(wait(&handle), Err(IoError::Cancelled));
    gate.open();
}

#[test]
#[cfg_attr(miri, ignore)]
fn io_dropped_on_its_pools_only_worker_returns() {
    let jobs = Arc::new(JobSystem::new(1));
    let io = io_over(pack(assets()), config(), Some(Arc::clone(&jobs)));
    let gate = Gate::hold(&jobs);
    let handle = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    until("the read to reach the decode stage", || {
        let stats = io.stats();
        stats.queued == 0 && stats.in_flight == 0 && stats.stored_bytes > 0
    });
    // Runs before the queued decode job, on the pool's only worker.
    let dropper = jobs.spawn(
        JobDesc {
            name: "test.drop_io",
            priority: TaskPriority::Critical,
            tag: euc_memory::MemTag::Untagged,
        },
        move || drop(io),
    );
    gate.open();
    until("the drop to return", || dropper.is_done());
    assert!(!dropper.panicked());
    assert_eq!(wait(&handle), Err(IoError::Cancelled));
}

/// Counts the decode stage's jobs (not the per-block jobs inside them).
#[derive(Default)]
struct DecodeJobs(std::sync::atomic::AtomicU64);

impl ProfilerHooks for DecodeJobs {
    fn job_begin(&self, name: &'static str, _priority: TaskPriority) {
        if name == "euc.io.decode" {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// Installs a [`DecodeJobs`] on `jobs`.
fn count_decode_jobs(jobs: &JobSystem) -> Arc<DecodeJobs> {
    let count = Arc::new(DecodeJobs::default());
    jobs.set_profiler(Arc::clone(&count) as Arc<dyn ProfilerHooks>);
    count
}

/// Each decode job takes at most one read: as many jobs ran as reads went through the stage.
/// A job that looped through its queue fails this whatever the timing.
fn one_read_per_job(io: &Io, count: &DecodeJobs) {
    let (jobs, reads) = (count.0.load(Ordering::SeqCst), io.stats().device_reads);
    assert!(jobs >= reads, "{jobs} decode jobs for {reads} reads");
}

#[test]
#[cfg_attr(miri, ignore)]
fn visible_decode_is_not_held_behind_a_background_backlog() {
    let mut all = assets();
    all.extend(backlog_assets(50));
    let bytes = pack(all);
    let expect = reader(bytes.clone());
    assert_eq!(expect.level_block_count(MULTI, 0), 7);
    let config = IoConfig {
        threads: 2,
        max_in_flight_bytes: u64::MAX,
        ..IoConfig::default()
    };
    let jobs = Arc::new(JobSystem::new(2));
    let count = count_decode_jobs(&jobs);
    let io = io_over(bytes, config, Some(Arc::clone(&jobs)));
    let gates = [Gate::hold(&jobs), Gate::hold(&jobs)];
    let source = |n: u128| (AssetId(100 + n % 50), 65_530, 16);
    let backlog: Vec<RequestHandle> = (0..2_000u128)
        .map(|n| {
            let (id, offset, len) = source(n);
            io.request(IoRequest {
                source: IoSource::AssetRange { id, offset, len },
                ..IoRequest::asset(id, 0, IoPriority::Background)
            })
        })
        .collect();
    let staged = || {
        let stats = io.stats();
        stats.queued == 0 && stats.in_flight == 0
    };
    until("the backlog to reach the decode stage", staged);
    let visible = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    until("the visible read to reach the decode stage", staged);
    gates.iter().for_each(Gate::open);
    assert_eq!(
        wait(&visible).unwrap(),
        expect.read_level(MULTI, 0).unwrap()
    );
    for handle in &backlog {
        wait(handle).unwrap();
    }
    one_read_per_job(&io, &count);
    // The regression it guards against finished it near 2,000. On a busy machine scheduling
    // moves it a long way, so the bound is half the backlog.
    let at = visible.completion_index().unwrap();
    assert!(at <= 1_000, "the visible read finished at {at} of 2001");
}

/// Assets of three blocks each, for many small ranges that each decode two blocks.
fn backlog_assets(count: u128) -> Vec<PackageAsset> {
    (0..count)
        .map(|n| {
            let id = 100 + n;
            asset(id, &format!("b{n}.bin"), vec![content(140_000, id as u32)])
        })
        .collect()
}

#[test]
#[cfg_attr(miri, ignore)]
fn decode_backlog_is_bounded() {
    let bytes = pack(backlog_assets(50));
    let expect = reader(bytes.clone());
    assert_eq!(expect.level_block_count(AssetId(100), 0), 3);
    let config = IoConfig {
        threads: 2,
        max_in_flight_bytes: u64::MAX,
        ..IoConfig::default()
    };
    for workers in [1, 4] {
        backlog_on(&bytes, &expect, config, workers);
    }
}

fn backlog_on(bytes: &[u8], expect: &PackageReader, config: IoConfig, workers: usize) {
    let jobs = Arc::new(JobSystem::new(workers));
    let count = count_decode_jobs(&jobs);
    let io = io_over(bytes.to_vec(), config, Some(Arc::clone(&jobs)));
    let gates: Vec<Gate> = (0..workers).map(|_| Gate::hold(&jobs)).collect();
    // Ranges across the first block boundary of each asset in turn: two blocks each.
    let source = |n: u128| (AssetId(100 + n % 50), 65_530, 16);
    let handles: Vec<RequestHandle> = (0..5_000u128)
        .map(|n| {
            let (id, offset, len) = source(n);
            io.request(IoRequest {
                source: IoSource::AssetRange { id, offset, len },
                ..IoRequest::asset(id, 0, IoPriority::Background)
            })
        })
        .collect();
    until("every read to reach the decode stage", || {
        let stats = io.stats();
        stats.queued == 0 && stats.in_flight == 0
    });
    gates.iter().for_each(Gate::open);
    for (n, handle) in handles.iter().enumerate() {
        let (id, offset, len) = source(n as u128);
        assert_eq!(
            wait(handle).unwrap(),
            expect.read_range(id, offset, len).unwrap(),
            "read {n} on {workers} workers"
        );
    }
    one_read_per_job(&io, &count);
    // First in, first out within a class: the first read is not left to the end. On one
    // worker it finishes first or second. On four, the OS schedules the workers, and on a busy
    // machine others finish hundreds of reads while the first one's worker waits for a CPU, so
    // the bound is half the backlog; a job that looped through it finished the first read near
    // the end (3,998th of 4,000).
    let first = handles[0].completion_index().unwrap();
    let most = if workers == 1 { 1 } else { 2_500 };
    assert!(
        first <= most,
        "the first read finished at {first} on {workers} workers"
    );
}

#[test]
#[cfg_attr(miri, ignore)]
fn admission_charges_under_one_lock() {
    const HUGE: AssetId = AssetId(9);
    let mut all = assets();
    all.push(asset(9, "huge.bin", vec![content(900 << 10, 9)]));
    let config = IoConfig {
        threads: 4,
        critical_reserve_pct: 0,
        max_in_flight_bytes: 1 << 20,
        ..IoConfig::default()
    };
    let jobs = Arc::new(JobSystem::new(1));
    let io = io_over(pack(all), config, Some(Arc::clone(&jobs)));
    let gate = Gate::hold(&jobs);
    io.pause();
    let handles: Vec<RequestHandle> = (0..4)
        .map(|_| io.request(IoRequest::asset(HUGE, 0, IoPriority::Visible)))
        .collect();
    io.resume();
    until("one read to reach the decode stage", || {
        let stats = io.stats();
        stats.in_flight == 0 && stats.stored_bytes > 0
    });
    // 900 KiB each against 1 MiB: one runs alone, and its charge holds the other three.
    let stats = io.stats();
    assert_eq!(stats.queued, 3, "{stats:?}");
    gate.open();
    for handle in &handles {
        assert_eq!(wait(handle).unwrap().len(), 900 << 10);
    }
}
