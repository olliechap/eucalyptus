//! A package read over HTTP range requests (IO-17): the tables first, then range chunks as
//! reads need them, arriving on later frames. The fetcher here answers only when a test
//! delivers, as a browser's `fetch` answers on a later turn of the event loop. Every test here
//! calls libzstd, which Miri cannot run.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use ed25519_dalek::Signer;
use euc_asset_db::AssetId;
use euc_io::package::{HEADER_SIZE, MIN_RANGE_CHUNK};
use euc_io::ranged::{RangeFetcher, RangedBytes, RangedLimits};
use euc_io::{
    sign_package, Io, IoConfig, IoError, IoPriority, IoRequest, LoadingScope, PackageAsset,
    PackageSigner, PackageWriter, RequestStatus, ResidencyManager, VerifyingKey, Vfs,
};

/// Bytes that barely compress, so each asset spans its own chunks.
fn content(len: usize, salt: u8) -> Vec<u8> {
    let mut x = 0x9e37_79b9_7f4a_7c15u64 ^ u64::from(salt);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u8 & 0x3f
        })
        .collect()
}

const MULTI: AssetId = AssetId(1);
const SMALL: AssetId = AssetId(2);
const FAR: AssetId = AssetId(3);

/// A package in 64 KiB range chunks: a multi-block zstd asset, a small one and a raw one.
fn package() -> Vec<u8> {
    let mut writer = PackageWriter::new(3, 0);
    writer.set_zstd_level(3).unwrap();
    writer.set_range_chunk(MIN_RANGE_CHUNK).unwrap();
    for (id, path, len) in [
        (MULTI, "multi.bin", 300_000),
        (SMALL, "small.bin", 500),
        (FAR, "far.bin", 150_000),
    ] {
        writer
            .add(PackageAsset {
                id,
                type_name: "euc.data".into(),
                path: Some(path.into()),
                locality: 0,
                levels: vec![content(len, id.0 as u8)],
            })
            .unwrap();
    }
    writer.finish().unwrap()
}

/// A fetcher whose fetches wait until the test delivers them.
#[derive(Default)]
struct Later {
    asked: Mutex<Vec<Range<u64>>>,
}

impl RangeFetcher for Later {
    fn fetch(&self, range: Range<u64>) {
        self.asked.lock().unwrap().push(range);
    }
}

impl Later {
    fn take(&self) -> Vec<Range<u64>> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

/// Answers every fetch asked so far from `file`, as one frame's worth of responses.
fn deliver(ranged: &RangedBytes, later: &Later, file: &[u8]) -> usize {
    let asked = later.take();
    for range in &asked {
        ranged.deliver(
            range.start,
            Ok(file[range.start as usize..range.end as usize].to_vec()),
        );
    }
    asked.len()
}

fn ranged(file: &[u8]) -> (Arc<RangedBytes>, Arc<Later>) {
    let later = Arc::new(Later::default());
    let header = euc_io::package::PackageHeader::read(&file[..HEADER_SIZE as usize]).unwrap();
    let tables: Arc<[u8]> = file[..header.table_len() as usize].into();
    let bytes = RangedBytes::new(
        "content.mpak",
        file.len() as u64,
        tables,
        Box::new(Arc::clone(&later)),
    )
    .unwrap();
    (Arc::new(bytes), later)
}

fn inline_io(vfs: Arc<Vfs>) -> Io {
    Io::inline(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    )
}

#[test]
#[cfg_attr(miri, ignore)]
fn reads_complete_on_a_later_frame_once_their_chunks_are_in() {
    let file = package();
    let (bytes, later) = ranged(&file);
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");

    let multi = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    let small = io.request(IoRequest::asset(SMALL, 0, IoPriority::Visible));
    assert_eq!(multi.status(), RequestStatus::InFlight, "parked");
    assert!(matches!(multi.wait(&scope), Err(IoError::Pending { .. })));
    let stats = io.stats();
    assert_eq!(stats.parked, 2);
    assert!(stats.fetch_bytes_in_flight > 0);
    // The IO overlay shows the bytes in flight.
    let page = euc_io::IoOverlay::from_io(&io);
    assert_eq!(page.fetch_bytes_in_flight, stats.fetch_bytes_in_flight);
    assert!(
        page.lines()
            .iter()
            .any(|l| l.starts_with("fetching ") && l.ends_with("2 reads waiting")),
        "{:?}",
        page.lines()
    );
    // Only the chunks the reads need were asked for, each once however often a read retries.
    assert_eq!(io.pump(), 2);
    let asked = later.asked.lock().unwrap().clone();
    let whole =
        euc_io::PackageReader::from_bytes("all", file.clone(), euc_io::VerifyMode::Never).unwrap();
    let far = whole.level_chunks(FAR, 0).unwrap().unwrap();
    let asked_chunks: std::collections::BTreeSet<u64> = asked
        .iter()
        .map(|r| bytes.header().chunks_for(r.start, 1).unwrap().start)
        .collect();
    assert_eq!(asked_chunks.len(), asked.len(), "no chunk asked twice");
    assert!(
        far.clone().filter(|c| !asked_chunks.contains(c)).count() >= 1,
        "the unread asset's chunks {far:?} were not all fetched: {asked_chunks:?}"
    );

    // The next frame: the chunks arrive, and the pump completes both reads.
    deliver(&bytes, &later, &file);
    assert_eq!(io.pump(), 2);
    assert_eq!(multi.wait(&scope).unwrap(), content(300_000, 1));
    assert_eq!(small.wait(&scope).unwrap(), content(500, 2));
    let stats = io.stats();
    assert_eq!((stats.parked, stats.fetch_bytes_in_flight), (0, 0));
    assert!(stats.fetched_bytes > 0);
    // Nothing was fetched for the asset nobody read.
    assert!(stats.fetched_bytes < file.len() as u64 - bytes.header().table_len());

    // Once in, a read completes at once, and nothing is fetched again.
    let again = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    assert_eq!(again.wait(&scope).unwrap(), content(300_000, 1));
    assert!(later.take().is_empty());
}

#[test]
#[cfg_attr(miri, ignore)]
fn a_threaded_service_parks_and_pumps_the_same() {
    let file = package();
    let (bytes, later) = ranged(&file);
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = Io::new(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    );
    let far = io.request(IoRequest::asset(FAR, 0, IoPriority::Visible));
    // Wait until an IO thread has tried it and parked it.
    while io.stats().parked == 0 {
        std::thread::yield_now();
    }
    deliver(&bytes, &later, &file);
    io.pump();
    let scope = LoadingScope::begin("test");
    assert_eq!(far.wait(&scope).unwrap(), content(150_000, 3));
}

#[test]
#[cfg_attr(miri, ignore)]
fn a_bad_chunk_fails_its_hash_and_is_fetched_again() {
    let file = package();
    let (bytes, later) = ranged(&file);
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");

    let read = io.request(IoRequest::asset(FAR, 0, IoPriority::Visible));
    // A chunk that comes back changed inside the asset's first block fails its hash check.
    let whole =
        euc_io::PackageReader::from_bytes("all", file.clone(), euc_io::VerifyMode::Never).unwrap();
    let first = whole.level_span(FAR, 0).unwrap().start + 10;
    for range in later.take() {
        let mut chunk = file[range.start as usize..range.end as usize].to_vec();
        if range.contains(&first) {
            chunk[(first - range.start) as usize] ^= 0x10;
        }
        bytes.deliver(range.start, Ok(chunk));
    }
    io.pump();
    assert!(matches!(read.wait(&scope), Err(IoError::Corrupt { .. })));
    // The bad chunk was dropped: the next read fetches it again and checks it again.
    let read = io.request(IoRequest::asset(FAR, 0, IoPriority::Visible));
    assert_ne!(deliver(&bytes, &later, &file), 0, "fetched again");
    io.pump();
    assert_eq!(read.wait(&scope).unwrap(), content(150_000, 3));

    // A fetch that fails, or answers the wrong length, fails the read with why.
    let (bytes, later) = ranged(&file);
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let read = io.request(IoRequest::asset(SMALL, 0, IoPriority::Visible));
    for range in later.take() {
        bytes.deliver(range.start, Err("HTTP 503".into()));
    }
    io.pump();
    let err = read.wait(&scope).unwrap_err();
    assert!(err.to_string().contains("HTTP 503"), "{err}");
    let read = io.request(IoRequest::asset(SMALL, 0, IoPriority::Visible));
    for range in later.take() {
        bytes.deliver(range.start, Ok(vec![0; 10]));
    }
    io.pump();
    let err = read.wait(&scope).unwrap_err();
    assert!(err.to_string().contains("came back 10 bytes"), "{err}");
}

#[test]
fn a_package_without_range_chunks_or_its_tables_is_refused() {
    let mut writer = PackageWriter::new(3, 0);
    writer
        .add(PackageAsset {
            id: SMALL,
            type_name: "euc.data".into(),
            path: Some("small.bin".into()),
            locality: 0,
            levels: vec![vec![1; 10]],
        })
        .unwrap();
    let plain = writer.finish().unwrap();
    let fetcher = || Box::new(Arc::new(Later::default())) as Box<dyn RangeFetcher>;
    let err =
        RangedBytes::new("p", plain.len() as u64, plain.clone().into(), fetcher()).unwrap_err();
    assert!(err.to_string().contains("no range chunks"), "{err}");
    let file = package();
    let short: Arc<[u8]> = file[..HEADER_SIZE as usize].into();
    let err = RangedBytes::new("p", file.len() as u64, short, fetcher()).unwrap_err();
    assert!(err.to_string().contains("tables end"), "{err}");
}

struct TestKey(ed25519_dalek::SigningKey);

impl PackageSigner for TestKey {
    fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

/// A ranged reader cannot check the Merkle root, and the signed tables hold only a 32-bit
/// non-cryptographic hash a block, so a verified ranged mount refuses until IO-22 signs per-block
/// hashes (`reviews/p4w-pr969-review.md` R1), signed package or not.
#[test]
#[cfg_attr(miri, ignore)]
fn a_verified_ranged_mount_refuses_until_blocks_have_signed_hashes() {
    let dir = std::env::temp_dir().join(format!("euc-io-ranged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("signed.mpak");
    std::fs::write(&path, package()).unwrap();
    let key = TestKey(ed25519_dalek::SigningKey::from_bytes(&[9; 32]));
    let verifying = VerifyingKey::from_bytes(key.public_key()).unwrap();
    sign_package(&path, &key).unwrap();
    let file = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let (bytes, later) = ranged(&file);
    let error = Vfs::new()
        .mount_package_ranged_verified(Arc::clone(&bytes), &verifying)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("ranged verified mount needs per-block signed hashes"),
        "{error}"
    );
    assert!(later.take().is_empty(), "nothing fetched");
    // Unverified, it mounts.
    Vfs::new().mount_package_ranged(bytes).unwrap();
}

/// The package's length comes from the server, so one the tables do not bear out is refused
/// before anything is fetched: a made-up length would ask for chunks without end
/// (`reviews/p4w-pr969-review.md` R2).
#[test]
#[cfg_attr(miri, ignore)]
fn a_length_the_tables_do_not_bear_out_is_refused() {
    let file = package();
    let header = euc_io::package::PackageHeader::read(&file[..HEADER_SIZE as usize]).unwrap();
    let tables: Arc<[u8]> = file[..header.table_len() as usize].into();
    let open = |len: u64| {
        RangedBytes::new(
            "content.mpak",
            len,
            Arc::clone(&tables),
            Box::new(Later::default()),
        )
    };
    let bytes = open(file.len() as u64).unwrap();
    assert_eq!(bytes.data_end(), file.len() as u64);
    for len in [
        u64::MAX / 2,
        u64::MAX,
        file.len() as u64 + u64::from(MIN_RANGE_CHUNK),
        file.len() as u64 - 1,
    ] {
        let error = open(len).unwrap_err().to_string();
        assert!(error.contains("its blocks end at"), "{len}: {error}");
    }
}

fn limited(file: &[u8], limits: RangedLimits) -> (Arc<RangedBytes>, Arc<Later>) {
    let later = Arc::new(Later::default());
    let header = euc_io::package::PackageHeader::read(&file[..HEADER_SIZE as usize]).unwrap();
    let tables: Arc<[u8]> = file[..header.table_len() as usize].into();
    let bytes = RangedBytes::new(
        "content.mpak",
        file.len() as u64,
        tables,
        Box::new(Arc::clone(&later)),
    )
    .unwrap()
    .with_limits(limits);
    (Arc::new(bytes), later)
}

/// Reads `id` to the end, answering each frame's fetches, and ends the frame; returns the
/// frames it waited.
fn read_through(io: &Io, bytes: &RangedBytes, later: &Later, file: &[u8], id: AssetId) -> usize {
    request_through(
        io,
        bytes,
        later,
        file,
        IoRequest::asset(id, 0, IoPriority::Visible),
    )
}

fn request_through(
    io: &Io,
    bytes: &RangedBytes,
    later: &Later,
    file: &[u8],
    request: IoRequest,
) -> usize {
    let scope = LoadingScope::begin("test");
    let read = io.request(request.clone());
    for frame in 0..64 {
        match read.status() {
            RequestStatus::Done => {
                // The frame ends.
                io.pump();
                return frame;
            }
            RequestStatus::InFlight | RequestStatus::Queued => {}
            other => panic!("{other:?}: {:?}", read.wait(&scope)),
        }
        deliver(bytes, later, file);
        io.pump();
    }
    panic!("{request:?} never came in");
}

/// IO-21: past the budget, the chunks no waiting read needs are dropped, least recently used
/// first (not first fetched), and a read of a dropped chunk fetches it again. The overlay shows
/// what is held against the budget.
#[test]
#[cfg_attr(miri, ignore)]
fn chunks_past_the_budget_are_dropped_least_recently_used_first() {
    let file = package();
    let whole =
        euc_io::PackageReader::from_bytes("all", file.clone(), euc_io::VerifyMode::Never).unwrap();
    let small_chunks = whole.level_chunks(SMALL, 0).unwrap().unwrap();
    let far_chunks = whole.level_chunks(FAR, 0).unwrap().unwrap();
    let multi_chunks = whole.level_chunks(MULTI, 0).unwrap().unwrap();
    // The layout this test needs: SMALL in one chunk, FAR in the chunks after it, MULTI's
    // first chunk shared with neither.
    assert_eq!(small_chunks.end - small_chunks.start, 1);
    assert_eq!(far_chunks.start, small_chunks.end);
    assert!(multi_chunks.start < small_chunks.start);
    let held_bytes = |chunks: &[u64]| -> u64 {
        chunks
            .iter()
            .map(|c| {
                let r = whole.header().chunk_range(*c, file.len() as u64).unwrap();
                r.end - r.start
            })
            .sum()
    };
    // SMALL's and FAR's chunks, and not one more.
    let first: Vec<u64> = small_chunks.clone().chain(far_chunks.clone()).collect();
    let budget = held_bytes(&first);
    let (bytes, later) = limited(
        &file,
        RangedLimits {
            budget_bytes: budget,
            max_fetches: 8,
        },
    );
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");
    let is_in = |c: u64| {
        let r = bytes.header().chunk_range(c, file.len() as u64).unwrap();
        bytes.has(r.start, r.end - r.start)
    };

    // SMALL is fetched first, FAR after it; then SMALL is used again.
    read_through(&io, &bytes, &later, &file, SMALL);
    read_through(&io, &bytes, &later, &file, FAR);
    assert_eq!(bytes.stats().evictions, 0, "within the budget");
    let again = io.request(IoRequest::asset(SMALL, 0, IoPriority::Visible));
    assert_eq!(again.wait(&scope).unwrap(), content(500, 2));
    // MULTI's first chunk does not fit: the least recently used chunk, FAR's first, goes,
    // not SMALL's, which was fetched first.
    let head = IoRequest {
        source: euc_io::IoSource::AssetRange {
            id: MULTI,
            offset: 0,
            len: 1000,
        },
        ..IoRequest::asset(MULTI, 0, IoPriority::Visible)
    };
    request_through(&io, &bytes, &later, &file, head);
    let stats = bytes.stats();
    assert!(stats.bytes_fetched <= budget, "{stats:?}");
    assert_eq!(stats.bytes_budget, budget);
    assert!(stats.evictions >= 1, "{stats:?}");
    assert!(is_in(multi_chunks.start));
    assert!(is_in(small_chunks.start), "SMALL was used after FAR");
    assert!(
        !is_in(far_chunks.start),
        "FAR's first chunk was the least recently used"
    );

    let page = euc_io::IoOverlay::from_io(&io);
    let line = page
        .lines()
        .into_iter()
        .find(|l| l.starts_with("fetching "))
        .unwrap();
    assert!(
        line.contains("MB held") && line.contains("dropped"),
        "{line}"
    );
    assert!(!line.contains("OVER"), "{line}");

    // A dropped chunk is fetched again when read, and checked again.
    let fetches = bytes.stats().fetches;
    let frames = read_through(&io, &bytes, &later, &file, FAR);
    assert!(
        frames > 0 && bytes.stats().fetches > fetches,
        "fetched again"
    );
    let read = io.request(IoRequest::asset(FAR, 0, IoPriority::Visible));
    assert_eq!(read.wait(&scope).unwrap(), content(150_000, 3));
    assert!(bytes.stats().bytes_fetched <= budget);
}

/// IO-21: a read's chunks are never dropped while it waits for the rest, even with a budget
/// smaller than the read, so it completes; once it has, the held bytes come back under budget.
/// Fetches in flight never pass the cap (review N2).
#[test]
#[cfg_attr(miri, ignore)]
fn a_waiting_read_keeps_its_chunks_and_fetches_are_capped() {
    let file = package();
    let chunk = u64::from(MIN_RANGE_CHUNK);
    let (bytes, later) = limited(
        &file,
        RangedLimits {
            budget_bytes: chunk,
            max_fetches: 2,
        },
    );
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");
    let read = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    let mut frames = 0;
    let mut over = false;
    while read.status() != RequestStatus::Done {
        assert!(later.asked.lock().unwrap().len() <= 2, "at most 2 fetches");
        assert!(bytes.stats().bytes_in_flight <= 2 * chunk);
        deliver(&bytes, &later, &file);
        over |= bytes.stats().bytes_fetched > chunk;
        io.pump();
        frames += 1;
        assert!(frames < 32, "the read never completed: {:?}", bytes.stats());
    }
    assert!(over, "held past the budget while the read waited");
    assert!(frames >= 3, "5 chunks 2 at a time take 3 frames: {frames}");
    assert_eq!(read.wait(&scope).unwrap(), content(300_000, 1));
    // Done: the next chunk in brings the held bytes back under the budget.
    read_through(&io, &bytes, &later, &file, SMALL);
    assert!(bytes.stats().bytes_fetched <= chunk, "{:?}", bytes.stats());
}

/// IO-21: a cancelled read stops keeping its chunks once it has not asked for them for
/// `WAIT_HOLD_FRAMES` frames.
#[test]
#[cfg_attr(miri, ignore)]
fn a_cancelled_reads_hold_runs_out() {
    let file = package();
    let chunk = u64::from(MIN_RANGE_CHUNK);
    let (bytes, later) = limited(
        &file,
        RangedLimits {
            budget_bytes: chunk,
            max_fetches: 2,
        },
    );
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let read = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    deliver(&bytes, &later, &file);
    read.cancel();
    assert!(
        bytes.stats().bytes_fetched > chunk,
        "held for the waiting read"
    );
    for _ in 0..=euc_io::ranged::WAIT_HOLD_FRAMES {
        io.pump();
    }
    // The hold ran out: the next chunk in drops the old ones.
    read_through(&io, &bytes, &later, &file, SMALL);
    assert!(bytes.stats().bytes_fetched <= chunk, "{:?}", bytes.stats());
}

/// A fetcher that delivers inside `fetch`, as a fetch answered from a cache might.
struct Now {
    file: Vec<u8>,
    bytes: std::sync::OnceLock<std::sync::Weak<RangedBytes>>,
}

impl RangeFetcher for Now {
    fn fetch(&self, range: Range<u64>) {
        if let Some(bytes) = self.bytes.get().and_then(std::sync::Weak::upgrade) {
            bytes.deliver(
                range.start,
                Ok(self.file[range.start as usize..range.end as usize].to_vec()),
            );
        }
    }
}

/// IO-21 review F2: a waiting read keeps its chunks from before its fetches start, so a fetch
/// delivered at once cannot drop the read's other chunks, even with a one-chunk budget.
#[test]
#[cfg_attr(miri, ignore)]
fn a_read_keeps_its_chunks_from_before_its_fetches_start() {
    let file = package();
    let chunk = u64::from(MIN_RANGE_CHUNK);
    let header = euc_io::package::PackageHeader::read(&file[..HEADER_SIZE as usize]).unwrap();
    let now = Arc::new(Now {
        file: file.clone(),
        bytes: std::sync::OnceLock::new(),
    });
    let bytes = Arc::new(
        RangedBytes::new(
            "content.mpak",
            file.len() as u64,
            file[..header.table_len() as usize].into(),
            Box::new(Arc::clone(&now)),
        )
        .unwrap()
        .with_limits(RangedLimits {
            budget_bytes: chunk,
            max_fetches: 8,
        }),
    );
    let _ = now.bytes.set(Arc::downgrade(&bytes));
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");
    let read = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    // Every chunk arrived inside the first ask and was kept for the read: the retry completes.
    io.pump();
    assert_eq!(read.wait(&scope).unwrap(), content(300_000, 1));
    assert_eq!(bytes.stats().evictions, 0, "{:?}", bytes.stats());
    io.pump();
    assert!(
        bytes.stats().bytes_fetched <= chunk,
        "back within the budget once read"
    );
}

/// IO-21 review F3: a read that fails stops keeping its chunks at once, not after
/// `WAIT_HOLD_FRAMES`.
#[test]
#[cfg_attr(miri, ignore)]
fn a_failed_read_stops_keeping_its_chunks() {
    let file = package();
    let chunk = u64::from(MIN_RANGE_CHUNK);
    let (bytes, later) = limited(
        &file,
        RangedLimits {
            budget_bytes: chunk,
            max_fetches: 8,
        },
    );
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");
    let read = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    let asked = later.take();
    assert!(asked.len() > 2);
    for (n, range) in asked.iter().enumerate() {
        let answer = if n + 1 == asked.len() {
            Err("HTTP 503".to_string())
        } else {
            Ok(file[range.start as usize..range.end as usize].to_vec())
        };
        bytes.deliver(range.start, answer);
    }
    assert!(
        bytes.stats().bytes_fetched > chunk,
        "held for the waiting read"
    );
    io.pump();
    assert!(read
        .wait(&scope)
        .unwrap_err()
        .to_string()
        .contains("HTTP 503"));
    // The next frame's end drops what the failed read held.
    io.pump();
    assert!(bytes.stats().bytes_fetched <= chunk, "{:?}", bytes.stats());

    // A block that fails its hash releases the read the same way.
    let (bytes, later) = limited(
        &file,
        RangedLimits {
            budget_bytes: chunk,
            max_fetches: 8,
        },
    );
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let read = io.request(IoRequest::asset(MULTI, 0, IoPriority::Visible));
    for range in later.take() {
        let mut chunk_bytes = file[range.start as usize..range.end as usize].to_vec();
        let last = chunk_bytes.len() - 1;
        chunk_bytes[last / 2] ^= 0x40;
        bytes.deliver(range.start, Ok(chunk_bytes));
    }
    io.pump();
    assert!(matches!(read.wait(&scope), Err(IoError::Corrupt { .. })));
    io.pump();
    assert!(bytes.stats().bytes_fetched <= chunk, "{:?}", bytes.stats());
}

/// IO-21 review F4: an asset range of many blocks, larger than the budget, completes and the
/// held bytes come back within the budget once it is read (the range read keeps its span and
/// lets it go when it copies it).
#[test]
#[cfg_attr(miri, ignore)]
fn a_range_read_larger_than_the_budget_completes_and_lets_its_chunks_go() {
    let file = package();
    let chunk = u64::from(MIN_RANGE_CHUNK);
    let (bytes, later) = limited(
        &file,
        RangedLimits {
            budget_bytes: chunk,
            max_fetches: 2,
        },
    );
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let range = IoRequest {
        source: euc_io::IoSource::AssetRange {
            id: MULTI,
            offset: 1000,
            len: 250_000,
        },
        ..IoRequest::asset(MULTI, 0, IoPriority::Visible)
    };
    let frames = request_through(&io, &bytes, &later, &file, range.clone());
    assert!(frames >= 2, "fetched 2 at a time: {frames}");
    let read = io.request(range);
    let scope = LoadingScope::begin("test");
    let got = read.wait(&scope);
    let expected = content(300_000, 1)[1000..251_000].to_vec();
    match got {
        Ok(bytes) => assert_eq!(bytes, expected),
        // Dropped since: fetched again on later frames.
        Err(IoError::Pending { .. }) => {}
        Err(e) => panic!("{e}"),
    }
    io.pump();
    assert!(bytes.stats().bytes_fetched <= chunk, "{:?}", bytes.stats());
}

/// IO-21 review F4: asking for a chunk that is in marks it used, so it outlives a chunk used
/// less recently.
#[test]
#[cfg_attr(miri, ignore)]
fn asking_for_a_chunk_that_is_in_marks_it_used() {
    let file = package();
    let chunk = u64::from(MIN_RANGE_CHUNK);
    let (bytes, later) = limited(
        &file,
        RangedLimits {
            budget_bytes: 2 * chunk,
            max_fetches: 8,
        },
    );
    let at = |index: u64| {
        bytes
            .header()
            .chunk_range(index, file.len() as u64)
            .unwrap()
    };
    let ask = |index: u64| {
        let r = at(index);
        bytes.want(r.start, r.end - r.start)
    };
    assert!(!ask(0));
    deliver(&bytes, &later, &file);
    assert!(!ask(1));
    deliver(&bytes, &later, &file);
    assert!(ask(0), "chunk 0 is in, and is now the most recently used");
    assert!(!ask(2));
    deliver(&bytes, &later, &file);
    let has = |index: u64| {
        let r = at(index);
        bytes.has(r.start, r.end - r.start)
    };
    assert!(has(0) && has(2), "the used chunk and the newest are kept");
    assert!(!has(1), "the least recently used went");
}
