//! A package read over HTTP range requests (IO-17): the tables first, then range chunks as
//! reads need them, arriving on later frames. The fetcher here answers only when a test
//! delivers, as a browser's `fetch` answers on a later turn of the event loop. Every test here
//! calls libzstd, which Miri cannot run.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use ed25519_dalek::Signer;
use euc_asset_db::AssetId;
use euc_io::package::{
    PackageDigest, PackageHeader, FLAG_BLOCK_LEAVES, HEADER_SIZE, MIN_RANGE_CHUNK,
};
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
    package_with(false)
}

/// [`package`], with the block hash table when `leaves` (IO-22).
fn package_with(leaves: bool) -> Vec<u8> {
    let mut writer = PackageWriter::new(3, 0);
    writer.set_zstd_level(3).unwrap();
    writer.set_range_chunk(MIN_RANGE_CHUNK).unwrap();
    writer.set_block_leaves(leaves);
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

fn test_key() -> TestKey {
    TestKey(ed25519_dalek::SigningKey::from_bytes(&[9; 32]))
}

/// `file`, signed with `key`.
fn signed(file: &[u8], key: &TestKey) -> Vec<u8> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "euc-io-ranged-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("signed.mpak");
    std::fs::write(&path, file).unwrap();
    sign_package(&path, key).unwrap();
    let file = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    file
}

fn header_of(file: &[u8]) -> PackageHeader {
    PackageHeader::read(&file[..HEADER_SIZE as usize]).unwrap()
}

/// The header's flags are bytes 6..8, its Merkle root bytes 62..94.
const FLAGS_AT: usize = 6;
const ROOT_AT: usize = 62;

/// Where a package's block hash table starts: right after the block table.
fn leaves_off(file: &[u8]) -> usize {
    let header = header_of(file);
    (header.block_off + u64::from(header.block_count) * 24) as usize
}

/// The verified mount refuses before anything is fetched, and says why.
fn refused(file: &[u8], key: &VerifyingKey) -> String {
    let (bytes, later) = ranged(file);
    let error = Vfs::new()
        .mount_package_ranged_verified(bytes, key)
        .unwrap_err()
        .to_string();
    assert!(later.take().is_empty(), "nothing fetched: {error}");
    error
}

/// IO-22: a signed package with its block hash table mounts verified over HTTP: the signature
/// is checked from the tables already held, before anything is fetched, and every asset then
/// reads through range fetches.
#[test]
#[cfg_attr(miri, ignore)]
fn a_signed_package_with_leaves_mounts_verified_over_http() {
    let key = test_key();
    let trusted = VerifyingKey::from_bytes(key.public_key()).unwrap();
    let file = signed(&package_with(true), &key);
    let (bytes, later) = ranged(&file);
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged_verified(Arc::clone(&bytes), &trusted)
        .unwrap();
    assert!(later.take().is_empty(), "nothing fetched to mount");
    let io = inline_io(vfs);
    for (id, len) in [(MULTI, 300_000), (SMALL, 500), (FAR, 150_000)] {
        read_through(&io, &bytes, &later, &file, id);
        let scope = LoadingScope::begin("test");
        let read = io.request(IoRequest::asset(id, 0, IoPriority::Visible));
        assert_eq!(read.wait(&scope).unwrap(), content(len, id.0 as u8));
    }

    // Another key's signature is refused.
    let other = VerifyingKey::from_bytes(
        TestKey(ed25519_dalek::SigningKey::from_bytes(&[4; 32])).public_key(),
    )
    .unwrap();
    let error = refused(&file, &other);
    assert!(error.contains("signature does not match"), "{error}");
}

/// IO-23: a reserved header byte past the last known field is signed, so changing it refuses
/// the verified mount over HTTP before anything is fetched.
#[test]
#[cfg_attr(miri, ignore)]
fn a_changed_reserved_header_byte_refuses_the_verified_mount_over_http() {
    let key = test_key();
    let trusted = VerifyingKey::from_bytes(key.public_key()).unwrap();
    let file = signed(&package_with(true), &key);
    for at in [euc_io::package::HEADER_FIELDS_END as usize, 4095] {
        let mut changed = file.clone();
        changed[at] = 1;
        let error = refused(&changed, &trusted);
        assert!(
            error.contains("signature does not match"),
            "byte {at}: {error}"
        );
    }
}

/// IO-22 C6, C11: no downgrade. A verified mount over HTTP refuses an unsigned package, a
/// signed one without leaves ("re-cook"), and one whose leaves, root or flag were changed.
#[test]
#[cfg_attr(miri, ignore)]
fn a_verified_ranged_mount_refuses_a_package_it_cannot_check() {
    let key = test_key();
    let trusted = VerifyingKey::from_bytes(key.public_key()).unwrap();
    let error = refused(&package_with(true), &trusted);
    assert!(error.contains("not signed"), "{error}");
    // Signed before IO-22, or cooked without leaves: re-cook. Signing now refuses such a
    // package (IO-25), so its flag and a signature are set by hand, as an old signer set them.
    let mut old = package();
    let flags = u16::from_le_bytes([old[FLAGS_AT], old[FLAGS_AT + 1]]) | 2;
    old[FLAGS_AT..FLAGS_AT + 2].copy_from_slice(&flags.to_le_bytes());
    old[94..158].fill(0x5a);
    let error = refused(&old, &trusted);
    assert!(error.contains("no block hash table: re-cook it"), "{error}");
    // Unverified, both mount.
    Vfs::new().mount_package_ranged(ranged(&old).0).unwrap();
    Vfs::new()
        .mount_package_ranged(ranged(&package_with(true)).0)
        .unwrap();

    let file = signed(&package_with(true), &key);
    let at = leaves_off(&file);
    // A changed leaf no longer hashes to the root.
    let mut leaf = file.clone();
    leaf[at + 33] ^= 1;
    let error = refused(&leaf, &trusted);
    assert!(error.contains("does not match the Merkle root"), "{error}");
    // The leaf and the root changed together: the signature covers both.
    let header = header_of(&leaf);
    let mut root = euc_asset_db::ContentHash::hasher();
    root.field(b"euc.mpak merkle v1");
    root.update(&leaf[at..at + header.block_count as usize * 32]);
    leaf[ROOT_AT..ROOT_AT + 32].copy_from_slice(&root.finish().0);
    assert_eq!(header_of(&leaf).merkle_root, root_of(&leaf, at));
    let error = refused(&leaf, &trusted);
    assert!(error.contains("signature does not match"), "{error}");
    // Bit 3 cleared: the verified mount refuses it, and its signature no longer matches.
    let mut cleared = file.clone();
    cleared[FLAGS_AT] &= !(FLAG_BLOCK_LEAVES as u8);
    assert_eq!(header_of(&cleared).flags & FLAG_BLOCK_LEAVES, 0);
    let error = refused(&cleared, &trusted);
    assert!(error.contains("re-cook"), "{error}");
    let whole = euc_io::PackageReader::from_bytes("t", cleared, euc_io::VerifyMode::Never).unwrap();
    assert!(euc_io::verify_package_signature(&whole, &trusted).is_err());
}

fn root_of(file: &[u8], at: usize) -> [u8; 32] {
    let mut root = euc_asset_db::ContentHash::hasher();
    root.field(b"euc.mpak merkle v1");
    root.update(&file[at..at + header_of(file).block_count as usize * 32]);
    root.finish().0
}

/// IO-22 C11: in an unsigned package with leaves, a block changed with its 32-bit hash
/// rewritten to match still opens (its leaf is unchanged) and passes the 32-bit check, but
/// fails its leaf on every read: the chunk is dropped and fetched again, and checked again.
#[test]
#[cfg_attr(miri, ignore)]
fn a_block_that_passes_its_xxh3_but_not_its_leaf_is_refused_and_fetched_again() {
    let good = package_with(true);
    let whole =
        euc_io::PackageReader::from_bytes("all", good.clone(), euc_io::VerifyMode::Never).unwrap();
    let span = whole.level_span(FAR, 0).unwrap();
    let index = whole
        .blocks()
        .iter()
        .position(|block| block.offset == span.start)
        .unwrap();
    let block = whole.blocks()[index];
    let mut forged = good.clone();
    forged[block.offset as usize + 10] ^= 0x10;
    let stored = &forged[block.offset as usize..(block.offset + u64::from(block.csize)) as usize];
    let hash = xxh3_32(stored);
    let hash_at = header_of(&good).block_off as usize + index * 24 + 20;
    forged[hash_at..hash_at + 4].copy_from_slice(&hash.to_le_bytes());

    let (bytes, later) = ranged(&forged);
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");
    for _ in 0..2 {
        let read = io.request(IoRequest::asset(FAR, 0, IoPriority::Visible));
        assert_ne!(deliver(&bytes, &later, &forged), 0, "fetched (again)");
        io.pump();
        let err = read.wait(&scope).unwrap_err();
        assert!(
            matches!(err, IoError::Corrupt { block, .. } if block == index as u32),
            "{err}"
        );
    }
    // The other assets read.
    for id in [MULTI, SMALL] {
        read_through(&io, &bytes, &later, &forged, id);
    }
}

/// The 32-bit block hash the package format stores: xxh3-64's low half.
fn xxh3_32(bytes: &[u8]) -> u32 {
    xxhash_rust::xxh3::xxh3_64(bytes) as u32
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

/// IO-20: an index without a start set has no trailer, so its bytes are as before.
#[test]
fn a_dependency_index_without_a_start_set_keeps_its_bytes() {
    use euc_io::ranged::DependencyIndex;
    let mut index = DependencyIndex::default();
    index
        .assets
        .insert("a.scene".into(), vec![AssetId::from_path("a.scene")]);
    let bytes = index.encode();
    // count, then "a.scene": length, 7 bytes, one id.
    assert_eq!(bytes.len(), 4 + 4 + 7 + 4 + 16);
    assert_eq!(DependencyIndex::decode(&bytes).unwrap(), index);
}

/// IO-20: the start set round-trips in its trailer.
#[test]
fn a_dependency_index_with_a_start_set_round_trips() {
    use euc_io::ranged::DependencyIndex;
    let mut index = DependencyIndex::default();
    let (a, b) = (AssetId::from_path("a.scene"), AssetId::from_path("b.png"));
    index.assets.insert("a.scene".into(), vec![a, b]);
    index.start = vec![a, b];
    let bytes = index.encode();
    assert_eq!(bytes.len(), 4 + 4 + 7 + 4 + 32 + 4 + 32);
    assert_eq!(DependencyIndex::decode(&bytes).unwrap(), index);
}

/// IO-20: an empty trailer, a short one or bytes after it are malformed.
#[test]
fn a_bad_start_set_trailer_is_refused() {
    use euc_io::ranged::DependencyIndex;
    let mut index = DependencyIndex::default();
    let a = AssetId::from_path("a.scene");
    index.assets.insert("a.scene".into(), vec![a]);
    index.start = vec![a];
    let good = index.encode();
    let mut extra = good.clone();
    extra.push(0);
    let mut empty = DependencyIndex {
        start: Vec::new(),
        ..index.clone()
    }
    .encode();
    empty.extend_from_slice(&0u32.to_le_bytes());
    for bad in [&good[..good.len() - 1], &extra[..], &empty[..]] {
        assert!(DependencyIndex::decode(bad).is_err(), "{} bytes", bad.len());
    }
}

/// One release of the test package (IO-24): `build` its build id, `salt` its contents, with the
/// block hash table. `raw` stores every block raw, so two releases of different contents are
/// laid out alike and their lengths match.
fn release(build: u128, salt: u8, raw: bool) -> Vec<u8> {
    let mut writer = PackageWriter::new(build, 0);
    writer.set_zstd_level(if raw { 0 } else { 3 }).unwrap();
    writer.set_range_chunk(MIN_RANGE_CHUNK).unwrap();
    writer.set_block_leaves(true);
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
                levels: vec![content(len, id.0 as u8 ^ salt)],
            })
            .unwrap();
    }
    writer.finish().unwrap()
}

fn digest(file: &[u8]) -> PackageDigest {
    euc_io::PackageReader::from_bytes("d", file.to_vec(), euc_io::VerifyMode::Never)
        .unwrap()
        .digest()
        .unwrap()
}

/// `file`'s tables over HTTP, pinned to `pin`, with a fetcher that counts what it is asked.
fn pinned(file: &[u8], pin: PackageDigest) -> (Arc<RangedBytes>, Arc<Later>) {
    let later = Arc::new(Later::default());
    let header = header_of(file);
    let tables: Arc<[u8]> = file[..header.table_len() as usize].into();
    let bytes = RangedBytes::new(
        "content.0123456789abcdef.mpak",
        file.len() as u64,
        tables,
        Box::new(Arc::clone(&later)),
    )
    .unwrap()
    .with_pin(pin);
    assert_eq!(bytes.pin(), Some(pin));
    (Arc::new(bytes), later)
}

/// The error is [`IoError::WrongPackage`] naming `pin`, `found` and `build`.
fn assert_wrong(err: &IoError, pin: PackageDigest, found: PackageDigest, build: u128) {
    match err {
        IoError::WrongPackage {
            expected,
            found: got,
            build_id,
            ..
        } => {
            assert_eq!(*expected, pin.to_hex());
            assert_eq!(*got, found.to_hex());
            assert_eq!(*build_id, build);
            let text = err.to_string();
            assert!(
                text.contains(&pin.to_hex())
                    && text.contains(&found.to_hex())
                    && text.contains(&format!("{build:032x}"))
                    && text.contains("is not the package this build expects"),
                "{text}"
            );
        }
        other => panic!("not WrongPackage: {other}"),
    }
}

/// IO-24 rollback: v1 and v2, both validly signed with the same key and both with leaves; the
/// page pins v2. Served v1, every route refuses it with `WrongPackage` naming both digests and
/// v1's build: over HTTP with nothing fetched past the tables, from memory, and through the
/// verified mount with the right key (a valid signature is not enough when pinned). Without a
/// pin, v1 mounts: the threat the pin closes.
#[test]
#[cfg_attr(miri, ignore)]
fn a_pinned_page_refuses_an_older_signed_release_on_every_route() {
    let key = test_key();
    let trusted = VerifyingKey::from_bytes(key.public_key()).unwrap();
    let v1 = signed(&release(1, 0, false), &key);
    let v2 = signed(&release(2, 0x40, false), &key);
    let (d1, d2) = (digest(&v1), digest(&v2));
    assert_ne!(d1, d2);

    // Over HTTP: the reader, the unverified mount and the verified mount.
    let (bytes, later) = pinned(&v1, d2);
    let err = euc_io::PackageReader::from_ranged(Arc::clone(&bytes)).unwrap_err();
    assert_wrong(&err, d2, d1, 1);
    let err = Vfs::new()
        .mount_package_ranged(Arc::clone(&bytes))
        .unwrap_err();
    assert_wrong(&err, d2, d1, 1);
    let err = Vfs::new()
        .mount_package_ranged_verified(Arc::clone(&bytes), &trusted)
        .unwrap_err();
    assert_wrong(&err, d2, d1, 1);
    assert!(later.take().is_empty(), "nothing fetched past the tables");
    assert_eq!(bytes.stats().fetches, 0);

    // From memory.
    let whole = euc_io::PackageReader::from_shared(
        "content.mpak",
        v1.clone().into(),
        euc_io::VerifyMode::Never,
    )
    .unwrap();
    assert_wrong(&whole.check_pin(&d2).unwrap_err(), d2, d1, 1);

    // Without a pin, the older release mounts verified: the signature alone allows it.
    let (bytes, _) = ranged(&v1);
    Vfs::new()
        .mount_package_ranged_verified(bytes, &trusted)
        .unwrap();

    // The pinned release mounts, verified or not, and reads.
    let (bytes, later) = pinned(&v2, d2);
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged_verified(Arc::clone(&bytes), &trusted)
        .unwrap();
    assert!(later.take().is_empty(), "nothing fetched to mount");
    let io = inline_io(vfs);
    read_through(&io, &bytes, &later, &v2, SMALL);
    let scope = LoadingScope::begin("test");
    let read = io.request(IoRequest::asset(SMALL, 0, IoPriority::Visible));
    assert_eq!(
        read.wait(&scope).unwrap(),
        content(500, SMALL.0 as u8 ^ 0x40)
    );
}

/// IO-24: a package without leaves cannot be pinned, so a pinned open over HTTP refuses it
/// before anything is fetched.
#[test]
#[cfg_attr(miri, ignore)]
fn a_package_without_leaves_cannot_be_pinned_over_http() {
    let plain = package();
    let (bytes, later) = pinned(&plain, digest(&release(2, 0, false)));
    let err = euc_io::PackageReader::from_ranged(bytes)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("has no block hash table, so it cannot be pinned: re-cook it"),
        "{err}"
    );
    assert!(later.take().is_empty());
}

/// IO-24 mixed build: one package's tables (v2, pinned) with some chunks served from another
/// build (v1) of the same layout and length, as a CDN mid-deploy could. Every read touching a
/// v1 chunk fails `Corrupt` at every read, before it decodes, and its chunk is fetched again;
/// reads of v2's chunks succeed.
#[test]
#[cfg_attr(miri, ignore)]
fn chunks_from_another_build_fail_at_every_read() {
    let v1 = release(1, 0, true);
    let v2 = release(2, 0x40, true);
    assert_eq!(v1.len(), v2.len(), "laid out alike");
    let v2_header = header_of(&v2);
    assert_eq!(header_of(&v1).data_off, v2_header.data_off);
    let reader =
        euc_io::PackageReader::from_bytes("v2", v2.clone(), euc_io::VerifyMode::Never).unwrap();
    let far = reader.level_span(FAR, 0).unwrap();
    let far_block = reader
        .blocks()
        .iter()
        .position(|block| block.offset == far.start)
        .unwrap() as u32;
    // The CDN serves v1's bytes for FAR's chunks and v2's for the rest.
    let mixed: Vec<u8> = (0..v2.len())
        .map(|at| {
            if far.contains(&(at as u64)) {
                v1[at]
            } else {
                v2[at]
            }
        })
        .collect();
    assert_ne!(
        mixed[far.start as usize..far.end as usize],
        v2[far.start as usize..far.end as usize]
    );

    let (bytes, later) = pinned(&v2, digest(&v2));
    let vfs = Arc::new(Vfs::new());
    vfs.mount_package_ranged(Arc::clone(&bytes)).unwrap();
    let io = inline_io(vfs);
    let scope = LoadingScope::begin("test");
    for _ in 0..3 {
        let read = io.request(IoRequest::asset(FAR, 0, IoPriority::Visible));
        assert_ne!(deliver(&bytes, &later, &mixed), 0, "fetched (again)");
        io.pump();
        let err = read.wait(&scope).unwrap_err();
        assert!(
            matches!(err, IoError::Corrupt { block, .. } if block == far_block),
            "{err}"
        );
    }
    for (id, len) in [(MULTI, 300_000), (SMALL, 500)] {
        read_through(&io, &bytes, &later, &mixed, id);
        let read = io.request(IoRequest::asset(id, 0, IoPriority::Visible));
        assert_eq!(read.wait(&scope).unwrap(), content(len, id.0 as u8 ^ 0x40));
    }
}
