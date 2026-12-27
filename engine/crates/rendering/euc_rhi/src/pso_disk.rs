//! The on-disk pipeline cache (`.mpso`, RHI-05): the keys of pipelines that compiled on this
//! machine, plus `wgpu`'s driver cache blob where the backend has one (Vulkan today).
//!
//! The file is versioned and checksummed, and records the adapter and driver it was written on.
//! A bad magic, an unknown version, a short file or a checksum mismatch drops the whole file. A
//! different adapter or driver drops only the blob and keeps the keys, so prewarm rebuilds it.
//! Writes are atomic (temporary file and rename), so a crash leaves the old file or the new one.
//!
//! Driver blobs are never shipped in packages or read from another machine: only the file this
//! machine wrote at its own `rhi.pso_cache_path` is loaded. The one `unsafe` call here,
//! in [`driver_cache`], relies on that.
//!
//! Layout, little-endian:
//!
//! | Offset | Field |
//! |---|---|
//! | 0 | magic `MPSO` |
//! | 4 | format version `u16` |
//! | 6 | backend `u8`, reserved `u8` |
//! | 8 | adapter vendor `u32` |
//! | 12 | adapter device `u32` |
//! | 16 | driver hash `u64` (driver, driver info, `wgpu` cache key, pointer width) |
//! | 24 | key count `u32` |
//! | 28 | blob length `u32` |
//! | 32 | sorted `PipelineKey`s, `u64` each |
//! | … | driver blob, exactly as `wgpu::PipelineCache::get_data` returned it |
//! | end − 8 | FNV-1a 64 checksum of everything before it |

use std::hash::Hasher;
use std::path::{Path, PathBuf};

use crate::pipeline::{PipelineKey, StableHasher};

const MAGIC: &[u8; 4] = b"MPSO";
/// Bumped whenever the layout above changes; an older file is dropped.
pub(crate) const FORMAT_VERSION: u16 = 1;
const HEADER_BYTES: usize = 32;
const CHECKSUM_BYTES: usize = 8;

/// What a file must match for its driver blob to be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    pub backend: u8,
    pub vendor: u32,
    pub device: u32,
    pub driver: u64,
}

impl Fingerprint {
    pub(crate) fn of(info: &wgpu::AdapterInfo) -> Self {
        let mut hasher = StableHasher::default();
        for part in [
            info.driver.as_str(),
            "\0",
            info.driver_info.as_str(),
            "\0",
            wgpu::util::pipeline_cache_key(info)
                .as_deref()
                .unwrap_or(""),
        ] {
            hasher.write(part.as_bytes());
        }
        hasher.write(&(usize::BITS as u16).to_le_bytes());
        Self {
            backend: info.backend as u8,
            vendor: info.vendor,
            device: info.device,
            driver: hasher.finish(),
        }
    }
}

/// Why a cache file, or its driver blob, was not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PsoCacheDrop {
    /// The file could not be read (other than not existing).
    Unreadable(String),
    /// Not an `.mpso` file, or cut short.
    Malformed,
    /// Written by another format version.
    Version(u16),
    /// The checksum does not match: the file was damaged.
    Checksum,
    /// Written on another adapter or driver: the keys are kept, the blob is not.
    DriverChanged,
    /// The last launch that handed this blob to the driver never presented a frame (its crash
    /// marker was left behind): the keys are kept, the blob is not.
    CrashMarker,
}

/// What the cache found on disk when the device opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PsoDiskReport {
    pub path: PathBuf,
    /// Pipeline keys read from the file.
    pub loaded_keys: u32,
    /// Bytes of driver blob handed to the backend.
    pub blob_bytes: u64,
    /// Whether the device keeps a driver-level cache (`wgpu`'s pipeline cache, Vulkan only).
    pub driver_cache: bool,
    /// Set when the file or its blob was dropped.
    pub dropped: Option<PsoCacheDrop>,
}

/// Bytes `wgpu::PipelineCache::get_data` returned on this machine, read back from our own file
/// after its magic, version, checksum and fingerprint all matched. Only [`decode`] makes one.
pub(crate) struct VerifiedBlob(Vec<u8>);

impl VerifiedBlob {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

/// A decoded file.
pub(crate) struct Loaded {
    pub keys: Vec<PipelineKey>,
    pub blob: Option<VerifiedBlob>,
    /// `Some(DriverChanged)` when the blob was dropped for another adapter or driver.
    pub dropped: Option<PsoCacheDrop>,
}

pub(crate) fn encode(fingerprint: Fingerprint, keys: &[PipelineKey], blob: &[u8]) -> Vec<u8> {
    let mut keys = keys.to_vec();
    keys.sort_unstable();
    keys.dedup();
    // A blob too large for the length field is left out; the keys still rebuild it.
    let blob = if u32::try_from(blob.len()).is_ok() {
        blob
    } else {
        &[]
    };
    let mut out = Vec::with_capacity(HEADER_BYTES + keys.len() * 8 + blob.len() + CHECKSUM_BYTES);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&[fingerprint.backend, 0]);
    out.extend_from_slice(&fingerprint.vendor.to_le_bytes());
    out.extend_from_slice(&fingerprint.device.to_le_bytes());
    out.extend_from_slice(&fingerprint.driver.to_le_bytes());
    out.extend_from_slice(&(keys.len() as u32).to_le_bytes());
    out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
    for key in &keys {
        out.extend_from_slice(&key.0.to_le_bytes());
    }
    out.extend_from_slice(blob);
    let sum = checksum(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

/// Reads a file written by [`encode`]. `Err` drops the whole file; a fingerprint other than
/// `expected` keeps the keys and drops the blob.
pub(crate) fn decode(bytes: &[u8], expected: Fingerprint) -> Result<Loaded, PsoCacheDrop> {
    if bytes.len() < HEADER_BYTES + CHECKSUM_BYTES || &bytes[..4] != MAGIC {
        return Err(PsoCacheDrop::Malformed);
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != FORMAT_VERSION {
        return Err(PsoCacheDrop::Version(version));
    }
    let (body, sum) = bytes.split_at(bytes.len() - CHECKSUM_BYTES);
    if checksum(body) != u64::from_le_bytes(sum.try_into().map_err(|_| PsoCacheDrop::Malformed)?) {
        return Err(PsoCacheDrop::Checksum);
    }
    let u32_at =
        |at: usize| u32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
    let u64_at = |at: usize| {
        let mut word = [0; 8];
        word.copy_from_slice(&body[at..at + 8]);
        u64::from_le_bytes(word)
    };
    let found = Fingerprint {
        backend: body[6],
        vendor: u32_at(8),
        device: u32_at(12),
        driver: u64_at(16),
    };
    let count = u32_at(24) as usize;
    let blob_len = u32_at(28) as usize;
    let keys_end = count
        .checked_mul(8)
        .and_then(|n| n.checked_add(HEADER_BYTES))
        .ok_or(PsoCacheDrop::Malformed)?;
    if keys_end.checked_add(blob_len) != Some(body.len()) {
        return Err(PsoCacheDrop::Malformed);
    }
    let keys = (0..count)
        .map(|i| PipelineKey(u64_at(HEADER_BYTES + i * 8)))
        .collect();
    let (blob, dropped) = if found != expected {
        (None, Some(PsoCacheDrop::DriverChanged))
    } else if blob_len == 0 {
        (None, None)
    } else {
        (Some(VerifiedBlob(body[keys_end..].to_vec())), None)
    };
    Ok(Loaded {
        keys,
        blob,
        dropped,
    })
}

/// Rewrites the checksum in a file's last 8 bytes to match the rest, so a fuzzer's mutations
/// reach the parsing behind the checksum. Short files are left as they are.
#[cfg(any(test, feature = "fuzzing"))]
fn reseal(bytes: &mut [u8]) {
    if let Some(at) = bytes.len().checked_sub(CHECKSUM_BYTES) {
        let sum = checksum(&bytes[..at]);
        bytes[at..].copy_from_slice(&sum.to_le_bytes());
    }
}

/// The fingerprint the fuzz seeds and the tests' files carry.
#[cfg(any(test, feature = "fuzzing"))]
const FUZZ_PRINT: Fingerprint = Fingerprint {
    backend: 1,
    vendor: 0x10de,
    device: 0x2684,
    driver: 0xfeed,
};

/// The fuzz target's entry (RHI-20, `engine/fuzz`): decodes `bytes` as given, then again with
/// the checksum resealed, against the seeds' fingerprint. Neither may panic.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn fuzz_decode(bytes: &[u8]) {
    let _ = decode(bytes, FUZZ_PRINT);
    let mut sealed = bytes.to_vec();
    reseal(&mut sealed);
    if let Ok(loaded) = decode(&sealed, FUZZ_PRINT) {
        // What decode accepts must survive its own encoder.
        let blob = loaded.blob.as_ref().map_or(&[][..], |b| b.0.as_slice());
        assert!(decode(&encode(FUZZ_PRINT, &loaded.keys, blob), FUZZ_PRINT).is_ok());
    }
}

/// The seed files under `engine/fuzz/seeds/pso_decode/`, by name.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn fuzz_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let keys: Vec<PipelineKey> = (1..=6).map(|k| PipelineKey(k * 0x9e37_79b9)).collect();
    let other = Fingerprint {
        driver: 0xbeef,
        ..FUZZ_PRINT
    };
    // decode does not need sorted keys, though encode writes them sorted: swap two and reseal.
    let mut unsorted = encode(FUZZ_PRINT, &keys[..3], &[]);
    let (a, b) = (HEADER_BYTES, HEADER_BYTES + 8);
    for i in 0..8 {
        unsorted.swap(a + i, b + i);
    }
    reseal(&mut unsorted);
    vec![
        (
            "keys_and_blob.mpso",
            encode(FUZZ_PRINT, &keys, b"driver pipeline cache blob"),
        ),
        ("keys_only.mpso", encode(FUZZ_PRINT, &keys, &[])),
        ("empty.mpso", encode(FUZZ_PRINT, &[], &[])),
        (
            "other_driver.mpso",
            encode(other, &keys, b"blob from another driver"),
        ),
        ("unsorted_keys.mpso", unsorted),
    ]
}

fn checksum(bytes: &[u8]) -> u64 {
    let mut hasher = StableHasher::default();
    hasher.write(bytes);
    hasher.finish()
}

/// Reads the file at `path`. A missing file is an empty cache, not a drop.
pub(crate) fn load(path: &Path, expected: Fingerprint) -> Result<Option<Loaded>, PsoCacheDrop> {
    match std::fs::read(path) {
        Ok(bytes) => decode(&bytes, expected).map(Some),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(PsoCacheDrop::Unreadable(err.to_string())),
    }
}

/// The crash marker beside a cache file: `pipelines.mpso` → `pipelines.mpso.loading`. It is
/// written, durably, before a blob is handed to the driver and removed once a frame has presented
/// (or the cache closes without a panic), so a driver that crashes on its own blob skips it on
/// the next launch. Two instances sharing one cache file share the marker too: the second can
/// take the first's live marker for a crash and drop the blob, which costs only a recompile.
pub(crate) fn marker_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".loading");
    PathBuf::from(name)
}

/// Writes the file at `path` atomically.
pub(crate) fn store(path: &Path, bytes: &[u8]) -> Result<(), String> {
    euc_platform::write_atomic(path, bytes).map_err(|err| err.to_string())
}

/// `wgpu`'s driver-level cache for this device, seeded from `blob` when there is one. `None`
/// when the device lacks `Features::PIPELINE_CACHE` (everything but Vulkan today).
#[allow(unsafe_code)]
pub(crate) fn driver_cache(
    device: &wgpu::Device,
    info: &wgpu::AdapterInfo,
    blob: Option<&VerifiedBlob>,
) -> Option<wgpu::PipelineCache> {
    if !device.features().contains(wgpu::Features::PIPELINE_CACHE)
        || wgpu::util::pipeline_cache_key(info).is_none()
    {
        return None;
    }
    let desc = wgpu::PipelineCacheDescriptor {
        label: Some("euc_rhi pipeline cache"),
        data: blob.map(|blob| blob.0.as_slice()),
        fallback: true,
    };
    // SAFETY: `create_pipeline_cache` requires `data` to have come from `PipelineCache::get_data`
    // on an adapter with the same `pipeline_cache_key`. A `VerifiedBlob` holds only bytes this
    // module stored verbatim from `get_data`, read back from this machine's own cache file after
    // its magic, format version, checksum and fingerprint (backend, vendor, device, and a hash of
    // the driver, driver info and `pipeline_cache_key`) matched. Writes are temp file and rename,
    // so a torn write never verifies. `fallback: true` makes `wgpu` start an empty cache from data
    // it rejects, and wgpu-core and the Vulkan driver check their own headers too. Not covered:
    // someone deliberately rewriting the user's own cache folder, which `wgpu` leaves to the
    // application, as every other user-writable file is.
    Some(unsafe { device.create_pipeline_cache(&desc) })
}

/// The checked-in seeds of the fuzz target `target` match what this build writes, and its entry
/// survives them. `EUC_FUZZ_BLESS=1` rewrites them; a plain run never writes into the repository.
#[cfg(test)]
pub(crate) fn check_seeds(target: &str, seeds: &[(&str, Vec<u8>)], entry: fn(&[u8])) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fuzz/seeds")
        .join(target);
    let bless = std::env::var_os("EUC_FUZZ_BLESS").is_some();
    for (name, bytes) in seeds {
        entry(bytes);
        let path = dir.join(name);
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        let on_disk = std::fs::read(&path)
            .unwrap_or_else(|err| panic!("{}: {err}; run with EUC_FUZZ_BLESS=1", path.display()));
        assert!(
            on_disk == *bytes,
            "{name} is stale; run with EUC_FUZZ_BLESS=1"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRINT: Fingerprint = FUZZ_PRINT;

    #[test]
    fn fuzz_seeds_are_current() {
        check_seeds("pso_decode", &fuzz_seeds(), fuzz_decode);
    }

    #[test]
    fn the_fuzz_entry_survives_its_seeds_mutated() {
        let mut rng = 0x2545_f491_4f6c_dd1d_u64;
        for (_, seed) in fuzz_seeds() {
            for _ in 0..2_000 {
                let mut bytes = seed.clone();
                for _ in 0..1 + (rng % 4) {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    let at = (rng as usize) % bytes.len();
                    bytes[at] = (rng >> 32) as u8;
                }
                fuzz_decode(&bytes);
                fuzz_decode(&bytes[..(rng as usize) % bytes.len()]);
            }
        }
    }

    fn keys() -> Vec<PipelineKey> {
        vec![
            PipelineKey(3),
            PipelineKey(1),
            PipelineKey(2),
            PipelineKey(1),
        ]
    }

    #[test]
    fn a_file_round_trips_with_sorted_unique_keys() {
        let bytes = encode(PRINT, &keys(), b"driver blob");
        let loaded = decode(&bytes, PRINT).unwrap();
        assert_eq!(
            loaded.keys,
            vec![PipelineKey(1), PipelineKey(2), PipelineKey(3)]
        );
        assert_eq!(
            loaded.blob.as_ref().map(|b| b.0.as_slice()),
            Some(&b"driver blob"[..])
        );
        assert_eq!(loaded.dropped, None);
        let empty = decode(&encode(PRINT, &[], &[]), PRINT).unwrap();
        assert!(empty.keys.is_empty() && empty.blob.is_none());
    }

    #[test]
    fn damage_drops_the_whole_file() {
        let bytes = encode(PRINT, &keys(), b"driver blob");
        for at in [4, 9, 24, 40, bytes.len() - 12, bytes.len() - 1] {
            let mut bad = bytes.clone();
            bad[at] ^= 0x40;
            let err = decode(&bad, PRINT).err();
            assert!(
                matches!(err, Some(PsoCacheDrop::Checksum | PsoCacheDrop::Version(_))),
                "byte {at}: {err:?}"
            );
        }
        assert_eq!(
            decode(&bytes[..bytes.len() - 3], PRINT).err(),
            Some(PsoCacheDrop::Checksum)
        );
        assert_eq!(decode(b"MPSO", PRINT).err(), Some(PsoCacheDrop::Malformed));
        assert_eq!(decode(&[0; 64], PRINT).err(), Some(PsoCacheDrop::Malformed));
        // A key count that disagrees with the length fails even with a matching checksum.
        let mut lying = bytes[..bytes.len() - CHECKSUM_BYTES].to_vec();
        lying[24] += 1;
        let sum = checksum(&lying);
        lying.extend_from_slice(&sum.to_le_bytes());
        assert_eq!(decode(&lying, PRINT).err(), Some(PsoCacheDrop::Malformed));
    }

    #[test]
    fn short_and_random_bytes_never_panic() {
        let bytes = encode(PRINT, &keys(), b"driver blob");
        for len in 0..bytes.len() {
            assert!(decode(&bytes[..len], PRINT).is_err(), "{len} bytes");
        }
        // A fixed xorshift stream, so a failure reproduces.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..2_000 {
            let len = (next() % 256) as usize;
            let mut random: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            if round % 2 == 0 && len >= 6 {
                // Get past the magic and version checks to reach the length checks.
                random[..4].copy_from_slice(MAGIC);
                random[4..6].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
            }
            let _ = decode(&random, PRINT);
        }
        // Lengths that overflow are caught, even under a valid checksum.
        let mut huge = bytes[..HEADER_BYTES].to_vec();
        huge[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        huge[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        let sum = checksum(&huge);
        huge.extend_from_slice(&sum.to_le_bytes());
        assert_eq!(decode(&huge, PRINT).err(), Some(PsoCacheDrop::Malformed));
    }

    #[test]
    fn another_version_is_dropped() {
        let mut bytes = encode(PRINT, &keys(), &[]);
        bytes[4..6].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
        assert_eq!(
            decode(&bytes, PRINT).err(),
            Some(PsoCacheDrop::Version(FORMAT_VERSION + 1))
        );
    }

    #[test]
    fn another_driver_keeps_keys_and_drops_the_blob() {
        let bytes = encode(PRINT, &keys(), b"driver blob");
        for other in [
            Fingerprint {
                driver: 0xbeef,
                ..PRINT
            },
            Fingerprint { device: 1, ..PRINT },
            Fingerprint { vendor: 1, ..PRINT },
            Fingerprint {
                backend: 2,
                ..PRINT
            },
        ] {
            let loaded = decode(&bytes, other).unwrap();
            assert_eq!(loaded.keys.len(), 3);
            assert!(loaded.blob.is_none());
            assert_eq!(loaded.dropped, Some(PsoCacheDrop::DriverChanged));
        }
    }

    #[test]
    fn the_driver_string_changes_the_fingerprint() {
        let mut info = wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
        info.vendor = 0x10de;
        info.device = 0x2684;
        info.driver = "driver".into();
        info.driver_info = "1.0".into();
        let before = Fingerprint::of(&info);
        assert_eq!(before, Fingerprint::of(&info));
        info.driver_info = "1.1".into();
        assert_ne!(before.driver, Fingerprint::of(&info).driver);
    }

    #[test]
    fn a_missing_file_is_empty_and_writes_are_atomic() {
        let dir = std::env::temp_dir().join(format!("euc_rhi_pso_{}", std::process::id()));
        let path = dir.join("nested").join("pipelines.mpso");
        assert!(load(&path, PRINT).unwrap().is_none());
        store(&path, &encode(PRINT, &keys(), &[])).unwrap();
        assert_eq!(load(&path, PRINT).unwrap().unwrap().keys.len(), 3);
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != "pipelines.mpso")
            .collect();
        assert!(leftovers.is_empty(), "no temporary file stays behind");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
