//! A package read over HTTP range requests (IO-17): the tables first, then range chunks as
//! reads need them, arriving on later frames. The fetcher here answers only when a test
//! delivers, as a browser's `fetch` answers on a later turn of the event loop. Every test here
//! calls libzstd, which Miri cannot run.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use ed25519_dalek::Signer;
use euc_asset_db::AssetId;
use euc_io::package::{HEADER_SIZE, MIN_RANGE_CHUNK};
use euc_io::ranged::{RangeFetcher, RangedBytes};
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
