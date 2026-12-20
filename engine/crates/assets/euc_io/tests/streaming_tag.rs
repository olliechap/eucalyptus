//! IO-38: streamed payload bytes are charged to `MemTag::Streaming`. The decode jobs run under
//! it, and so do the IO threads, which flush their counters when they exit. Its own binary, so
//! `EucAllocator` is the process's allocator; one test, so nothing else in the process charges
//! `Streaming` meanwhile. Every read here calls libzstd, which Miri cannot run.

use std::sync::{mpsc, Arc};
use std::time::Duration;

use euc_asset_db::AssetId;
use euc_io::{
    Io, IoConfig, IoPriority, IoRequest, LoadingScope, PackageAsset, PackageMount, PackageReader,
    PackageWriter, ResidencyManager, VerifyMode, Vfs,
};
use euc_kernel::{JobDesc, JobSystem, TaskPriority};
use euc_memory::{flush_thread_counters, tag_stats, EucAllocator, MemTag, TagStats};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

const WAIT: Duration = Duration::from_secs(60);
const LEVEL: AssetId = AssetId(1);
/// The level's decoded size: past `LARGE_ALLOCATION` (64 KiB), so its buffer carries its tag
/// in a header and its free charges that tag, whichever thread frees it.
const LEVEL_BYTES: usize = 1 << 20;

/// Bytes that compress like cooked content.
fn content(len: usize) -> Vec<u8> {
    let mut state = 7u32;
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

fn package() -> Vec<u8> {
    let mut writer = PackageWriter::new(38, 1);
    writer.set_zstd_level(3).unwrap();
    writer
        .add(PackageAsset {
            id: LEVEL,
            type_name: "euc.data".into(),
            path: Some("level.bin".into()),
            locality: 0,
            levels: vec![content(LEVEL_BYTES)],
        })
        .unwrap();
    writer.finish().unwrap()
}

/// An `Io` with one IO thread over the package, decoding on `jobs` when given.
fn io_over(bytes: Vec<u8>, jobs: Option<Arc<JobSystem>>) -> Io {
    let vfs = Arc::new(Vfs::new());
    let reader = PackageReader::from_bytes("io38.mpak", bytes, VerifyMode::Always).unwrap();
    vfs.mount(Box::new(PackageMount::new(reader)), 0);
    let io = Io::new(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig {
            threads: 1,
            ..IoConfig::default()
        },
    );
    match jobs {
        Some(jobs) => io.with_jobs(jobs),
        None => io,
    }
}

/// Has the pool's only worker add its counters to the totals, after every job it ran before.
fn flush_worker(jobs: &JobSystem) {
    assert_eq!(jobs.worker_count(), 1);
    let (done, flushed) = mpsc::channel();
    jobs.spawn(
        JobDesc {
            name: "io38.flush",
            priority: TaskPriority::Background,
            tag: MemTag::Untagged,
        },
        move || {
            flush_thread_counters();
            done.send(()).unwrap();
        },
    );
    flushed.recv_timeout(WAIT).expect("the flush job ran");
}

fn streaming() -> TagStats {
    tag_stats(MemTag::Streaming)
}

fn untagged() -> TagStats {
    tag_stats(MemTag::Untagged)
}

/// Reads the level through `io`, checks it, and checks that while it is held its bytes are
/// live under `Streaming`, not `Untagged`, and that freeing it on this (untagged) thread
/// gives them back to `Streaming`. Returns `Streaming`'s allocations once the level is read.
fn read_and_hold(io: &Io, expect: &[u8], flush: impl Fn()) -> u64 {
    flush();
    flush_thread_counters();
    let (streaming_before, untagged_before) = (streaming(), untagged());
    let handle = io.request(IoRequest::asset(LEVEL, 0, IoPriority::Visible));
    let level = handle
        .wait_timeout(&LoadingScope::begin("io38"), WAIT)
        .unwrap();
    assert_eq!(level, expect);
    flush();
    flush_thread_counters();
    let (streaming_held, untagged_held) = (streaming(), untagged());
    assert!(
        streaming_held.allocations > streaming_before.allocations,
        "the read allocated nothing under Streaming: {streaming_before:?} then {streaming_held:?}"
    );
    // Small blocks crossing tags move a few kilobytes either way; the level is a megabyte.
    let slack = (LEVEL_BYTES / 4) as i64;
    let held = streaming_held.live_bytes - streaming_before.live_bytes;
    assert!(
        held >= LEVEL_BYTES as i64 - slack,
        "the held level is not live under Streaming: {held} B more"
    );
    let untagged_held_bytes = untagged_held.live_bytes - untagged_before.live_bytes;
    assert!(
        untagged_held_bytes < slack,
        "the held level is live under Untagged: {untagged_held_bytes} B more"
    );
    drop(level);
    drop(handle);
    flush_thread_counters();
    let freed = streaming_held.live_bytes - streaming().live_bytes;
    assert!(
        freed >= LEVEL_BYTES as i64 - slack,
        "freeing the level on an untagged thread gave Streaming back only {freed} B"
    );
    streaming_held.allocations
}

#[test]
#[cfg_attr(miri, ignore)]
fn streamed_levels_are_charged_to_streaming() {
    let bytes = package();
    let reader = PackageReader::from_bytes("io38.mpak", bytes.clone(), VerifyMode::Always).unwrap();
    assert!(
        reader.level_block_count(LEVEL, 0) > 1,
        "the level spans blocks"
    );
    let expect = reader.read_level(LEVEL, 0).unwrap();
    drop(reader);

    // Decoded on a one-worker pool: the decode jobs allocate the level under `Streaming`.
    let jobs = Arc::new(JobSystem::new(1));
    let io = io_over(bytes.clone(), Some(Arc::clone(&jobs)));
    read_and_hold(&io, &expect, || flush_worker(&jobs));
    let stats = io.stats();
    assert_eq!(
        (stats.decodes, stats.io_thread_decodes),
        (1, 0),
        "{stats:?}"
    );
    drop(io);

    // Decoded on the IO thread alone: the thread allocates it under `Streaming`, and what it
    // still holds back reaches the totals when it exits.
    let io = io_over(bytes, None);
    let read = read_and_hold(&io, &expect, || {});
    let stats = io.stats();
    assert_eq!(
        (stats.decodes, stats.io_thread_decodes),
        (1, 1),
        "{stats:?}"
    );
    let before_exit = streaming().allocations;
    assert!(before_exit >= read);
    // Joins the IO thread. After its last flush it made a small allocation under `Streaming`
    // (the read's result list) and nothing that flushes again, so only its exit flush counts it.
    drop(io);
    assert!(
        streaming().allocations > before_exit,
        "the IO thread did not flush its counters when it exited"
    );
}
