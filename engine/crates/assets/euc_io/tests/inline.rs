//! An IO service with no IO threads (IO-16): a browser build has none, so its reads are served
//! on the thread that submits, waits for or resumes them, from memory mounts. Every test here
//! calls libzstd, which Miri cannot run.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_io::{
    Io, IoConfig, IoError, IoPriority, IoRequest, LoadingScope, MemoryMount, PackageAsset,
    PackageMount, PackageReader, PackageWriter, RequestStatus, ResidencyManager, VerifyMode, Vfs,
};
use euc_kernel::JobSystem;

/// Bytes that compress, over several 64 KiB blocks.
fn content(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| b"position normal uv0 tangent "[i % 28] ^ (i / 997) as u8)
        .collect()
}

const MULTI: AssetId = AssetId(1);
const SMALL: AssetId = AssetId(2);

/// A package held in memory, as a browser build holds the one it fetched, with a multi-block
/// zstd asset and a small one, and a memory mount's file above it.
fn inline_io() -> Io {
    let mut writer = PackageWriter::new(3, 0);
    writer.set_zstd_level(3).unwrap();
    for (id, path, len) in [(MULTI, "multi.bin", 300_000), (SMALL, "small.bin", 500)] {
        writer
            .add(PackageAsset {
                id,
                type_name: "euc.data".into(),
                path: Some(path.into()),
                locality: 0,
                levels: vec![content(len)],
            })
            .unwrap();
    }
    let bytes: Arc<[u8]> = writer.finish().unwrap().into();
    let reader = PackageReader::from_shared("content.mpak", bytes, VerifyMode::FirstRead).unwrap();
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(PackageMount::new(reader)), euc_io::priority::BASE);
    let boot = MemoryMount::new("boot");
    boot.insert("boot.txt", b"hello".to_vec());
    vfs.mount(Box::new(boot), euc_io::priority::DEV_LOOSE);
    Io::inline(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    )
}

#[test]
fn a_memory_mounts_reads_complete_with_no_io_threads() {
    // A job pool the inline service never hands decodes to: no thread but this one serves it.
    let io = inline_io().with_jobs(Arc::new(JobSystem::new(2)));
    let scope = LoadingScope::begin("test");
    let multi = io.request(IoRequest::asset(MULTI, 0, IoPriority::Critical));
    // Served before `request` returned, on this thread: nothing else could have finished it.
    assert_eq!(multi.status(), RequestStatus::Done);
    let small = io.request(IoRequest::path("small.bin", IoPriority::Background));
    assert_eq!(small.status(), RequestStatus::Done);
    let boot = io.request(IoRequest::path("boot.txt", IoPriority::Near));
    assert_eq!(boot.status(), RequestStatus::Done);
    assert_eq!(multi.wait(&scope).unwrap(), content(300_000));
    assert_eq!(small.take_bytes().unwrap(), content(500));
    assert_eq!(boot.wait(&scope).unwrap(), b"hello");
    let missing = io.request(IoRequest::path("nowhere.bin", IoPriority::Critical));
    assert!(matches!(missing.status(), RequestStatus::Failed(_)));

    let stats = io.stats();
    assert_eq!((stats.submitted, stats.completed, stats.failed), (4, 3, 1));
    assert!(stats.decodes >= 1, "{stats:?}");
    assert_eq!(stats.io_thread_decodes, stats.decodes, "{stats:?}");
    assert_eq!((stats.queued, stats.in_flight), (0, 0));
    assert_eq!((stats.unclaimed_bytes, stats.stored_bytes), (0, 0));
}

#[test]
fn an_inline_read_that_cannot_start_is_an_error_not_a_wait() {
    let io = inline_io();
    let scope = LoadingScope::begin("test");
    io.pause();
    let low = io.request(IoRequest::asset(SMALL, 0, IoPriority::Background));
    let high = io.request(IoRequest::asset(MULTI, 0, IoPriority::Critical));
    assert_eq!(low.status(), RequestStatus::Queued);
    let err = high.wait(&scope).unwrap_err();
    assert!(matches!(err, IoError::Unsupported(_)), "{err:?}");
    assert_eq!(high.status(), RequestStatus::Queued);

    // Resuming serves them here, in the scheduler's order: the Critical read first.
    io.resume();
    assert_eq!(high.completion_index(), Some(0));
    assert_eq!(low.completion_index(), Some(1));
    assert_eq!(high.wait(&scope).unwrap().len(), 300_000);
    assert_eq!(low.wait(&scope).unwrap(), content(500));
}
