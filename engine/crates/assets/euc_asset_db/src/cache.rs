//! The on-disk index cache: each `.meta` file's size, modification time and parsed contents from
//! the last open, so the next open reads only the sidecars that changed.
//!
//! The cache lives at [`CACHE_PATH`] under the content root. Its header is a magic word, a
//! format version and the blake3 hash of its body; a cache that is missing, of another
//! version, cut short or altered is ignored and written again. A sidecar is taken from the
//! cache only when its size and modification time match and it was last changed before the
//! cache was written (a change in the same clock tick as the write is read again). The `.meta`
//! files stay the source of truth: deleting the cache only makes the next open slower.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::meta::{write_atomic, MetaFile};

/// Where the cache lives, relative to the content root.
pub const CACHE_PATH: &str = ".eucalyptus/assetdb/index.bin";
/// The cache format this build reads and writes.
pub const CACHE_VERSION: u32 = 1;

const MAGIC: &[u8; 8] = b"EUCADBIX";
const HEADER: usize = 8 + 4 + 32;

/// A `.meta` file's size and modification time, in nanoseconds since the Unix epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub size: u64,
    pub mtime_ns: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let since = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let mtime_ns = u64::try_from(since.as_nanos()).ok()?;
        Some(Self {
            size: meta.len(),
            mtime_ns,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub stamp: Stamp,
    pub meta: MetaFile,
}

/// The cache as read: entries by the `.meta` file's path relative to the content root, and when
/// the cache file itself was written.
#[derive(Debug, Default)]
pub(crate) struct IndexCache {
    pub entries: BTreeMap<String, Entry>,
    written_ns: u64,
}

/// How an open used the cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenStats {
    /// Sidecars taken from the cache.
    pub cached: usize,
    /// Sidecars read from disk: new, changed, or with no usable cache.
    pub read: usize,
    /// The cache was there and whole.
    pub cache_valid: bool,
}

impl IndexCache {
    /// The cache under `content_root`, or an empty one when it is missing or unusable.
    pub fn load(content_root: &Path) -> (Self, bool) {
        let path = content_root.join(CACHE_PATH);
        let (Ok(bytes), Some(stamp)) = (std::fs::read(&path), Stamp::of(&path)) else {
            return (Self::default(), false);
        };
        match decode(&bytes) {
            Some(entries) => (
                Self {
                    entries,
                    written_ns: stamp.mtime_ns,
                },
                true,
            ),
            None => (Self::default(), false),
        }
    }

    /// The cached sidecar at `rel` when `stamp` says it has not changed since the cache was
    /// written.
    pub fn get(&self, rel: &str, stamp: Stamp) -> Option<&MetaFile> {
        let entry = self.entries.get(rel)?;
        (entry.stamp == stamp && stamp.mtime_ns < self.written_ns).then_some(&entry.meta)
    }

    /// Writes `entries` as the cache under `content_root`. A cache that cannot be written is
    /// left out; the next open reads every sidecar.
    pub fn save(content_root: &Path, entries: &BTreeMap<String, Entry>) {
        save_with(
            content_root,
            &content_root.join(CACHE_PATH),
            MAGIC,
            CACHE_VERSION,
            entries,
        );
    }
}

fn decode(bytes: &[u8]) -> Option<BTreeMap<String, Entry>> {
    decode_with(bytes, MAGIC, CACHE_VERSION)
}

/// Where the source-hash cache lives, relative to the content root (ADB-06).
pub const SOURCE_HASH_CACHE_PATH: &str = ".eucalyptus/assetdb/sources.bin";
/// The source-hash cache format this build reads and writes.
pub const SOURCE_HASH_CACHE_VERSION: u32 = 1;

const SOURCE_MAGIC: &[u8; 8] = b"EUCADBSH";

/// A source file's size, modification time and blake3 hash from the last
/// [`crate::AssetDb::refresh_source_hashes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceEntry {
    pub stamp: Stamp,
    pub hash: crate::ContentHash,
}

/// The source-hash cache as read: entries by the source's path relative to the content root.
/// The same rules as the index cache: a missing, other-version, cut or altered file is ignored,
/// and an entry is used only when the file's size and time match and it last changed before
/// the cache was written.
#[derive(Debug, Default)]
pub(crate) struct SourceHashCache {
    pub entries: BTreeMap<String, SourceEntry>,
    written_ns: u64,
}

impl SourceHashCache {
    pub fn load(content_root: &Path) -> Self {
        let path = content_root.join(SOURCE_HASH_CACHE_PATH);
        let (Ok(bytes), Some(stamp)) = (std::fs::read(&path), Stamp::of(&path)) else {
            return Self::default();
        };
        match decode_with(&bytes, SOURCE_MAGIC, SOURCE_HASH_CACHE_VERSION) {
            Some(entries) => Self {
                entries,
                written_ns: stamp.mtime_ns,
            },
            None => Self::default(),
        }
    }

    /// The cached hash of the source at `rel` when `stamp` says it has not changed since.
    pub fn get(&self, rel: &str, stamp: Stamp) -> Option<crate::ContentHash> {
        let entry = self.entries.get(rel)?;
        (entry.stamp == stamp && stamp.mtime_ns < self.written_ns).then_some(entry.hash)
    }

    pub fn save(content_root: &Path, entries: &BTreeMap<String, SourceEntry>) {
        save_with(
            content_root,
            &content_root.join(SOURCE_HASH_CACHE_PATH),
            SOURCE_MAGIC,
            SOURCE_HASH_CACHE_VERSION,
            entries,
        );
    }
}

/// Writes a cache at `path` in the content folder `root`. A cache that would land outside the
/// folder, through a linked folder, or over a link is left out (ADB-10), like any cache that
/// cannot be written.
fn save_with<T: Serialize>(root: &Path, path: &Path, magic: &[u8; 8], version: u32, value: &T) {
    if crate::content_write_target(root, path).is_err() {
        return;
    }
    let Ok(body) = ron::to_string(value) else {
        return;
    };
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return;
    }
    let mut bytes = Vec::with_capacity(HEADER + body.len());
    bytes.extend_from_slice(magic);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(blake3::hash(body.as_bytes()).as_bytes());
    bytes.extend_from_slice(body.as_bytes());
    let _ = write_atomic(path, &bytes);
}

fn decode_with<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    magic: &[u8; 8],
    expected: u32,
) -> Option<T> {
    if bytes.len() < HEADER || &bytes[..8] != magic {
        return None;
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    let body = &bytes[HEADER..];
    if version != expected || blake3::hash(body).as_bytes() != &bytes[12..HEADER] {
        return None;
    }
    ron::from_str(std::str::from_utf8(body).ok()?).ok()
}
