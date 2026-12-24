//! The on-disk index cache: each `.meta` file's size, modification time and parsed contents from
//! the last open, so the next open reads only the sidecars that changed.
//!
//! The cache lives at [`CACHE_PATH`] under the content root. Its header is a magic word, a
//! format version and the blake3 hash of its body; a cache that is missing, of another
//! version, cut short or altered is ignored and written again. A sidecar is taken from the
//! cache only when its size and modification time match and it was last changed before the
//! cache was written (a change in the same clock tick as the write is read again). The `.meta`
//! files stay the source of truth: deleting the cache only makes the next open slower.
//!
//! The body is one entry after another, each a path, a stamp and the sidecar as RON text, with
//! lengths in front, little-endian. A refresh of a few paths ([`crate::AssetDb::refresh_paths`])
//! carries the other entries over as text, without parsing them (ADB-12). An entry also holds
//! the metadata the last cook extracted from the source, with the hash of the bytes it came
//! from (ADB-15): an open uses it while the source still has that hash.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::meta::{write_atomic, MetaFile};
use crate::provenance::now_unix_ms;
use crate::record::MetadataMap;
use crate::ContentHash;

/// Where the cache lives, relative to the content root.
pub const CACHE_PATH: &str = ".eucalyptus/assetdb/index.bin";
/// The cache format this build reads and writes.
pub const CACHE_VERSION: u32 = 3;

const MAGIC: &[u8; 8] = b"EUCADBIX";
const HEADER: usize = 8 + 4 + 32;

/// A `.meta` file's size and modification time, in nanoseconds since the Unix epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

    /// This stamp when the file last changed [`RACY_MS`] or more ago, so that any later write
    /// moves the time. Ask right after [`Self::of`], before the file is read.
    pub fn settled(self) -> Option<Self> {
        (self.mtime_ns / 1_000_000 + RACY_MS < now_unix_ms()).then_some(self)
    }
}

/// How coarse a file system's times may be: two writes this close can leave one stamp.
const RACY_MS: u64 = 2_000;

/// One sidecar in the index cache.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub stamp: Stamp,
    /// The parsed sidecar as compact RON.
    meta: String,
    pub extracted: Option<Extracted>,
}

/// The metadata a cook extracted from a source.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Extracted {
    /// The hash of the bytes it came from.
    pub source_hash: ContentHash,
    /// The source's stamp while it had that hash; `None` when it was too fresh to trust.
    pub source: Option<Stamp>,
    /// The metadata as compact RON.
    metadata: String,
}

impl Extracted {
    /// `None` for no metadata, or for metadata RON cannot write.
    pub fn new(
        source_hash: ContentHash,
        source: Option<Stamp>,
        metadata: &MetadataMap,
    ) -> Option<Self> {
        let text = ron::to_string(metadata).ok()?;
        (!metadata.is_empty()).then_some(Self {
            source_hash,
            source,
            metadata: text,
        })
    }

    pub fn metadata(&self) -> Option<MetadataMap> {
        ron::from_str(&self.metadata).ok()
    }
}

impl Entry {
    /// `None` for a sidecar RON cannot write, which is read again at the next open.
    pub fn new(stamp: Stamp, meta: &MetaFile) -> Option<Self> {
        let meta = ron::to_string(meta).ok()?;
        Some(Self {
            stamp,
            meta,
            extracted: None,
        })
    }

    pub fn meta(&self) -> Option<MetaFile> {
        ron::from_str(&self.meta).ok()
    }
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

    /// Whether `stamp`, `entry`'s sidecar's now, says the sidecar has not changed since the
    /// cache was written.
    pub fn is_current(&self, entry: &Entry, stamp: Option<Stamp>) -> bool {
        Some(entry.stamp) == stamp && entry.stamp.mtime_ns < self.written_ns
    }

    /// Drops the entries [`Self::is_current`] refuses whatever their stamp, those that changed
    /// in the clock tick the cache was written in or later: written again with a later time,
    /// they would look settled.
    pub fn keep_settled(&mut self) {
        let written_ns = self.written_ns;
        self.entries.retain(|_, e| e.stamp.mtime_ns < written_ns);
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
pub const SOURCE_HASH_CACHE_VERSION: u32 = 2;

const SOURCE_MAGIC: &[u8; 8] = b"EUCADBSH";

/// A source file's size, modification time and blake3 hash from the last
/// [`crate::AssetDb::refresh_source_hashes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

    /// [`IndexCache::keep_settled`] for source hashes.
    pub fn keep_settled(&mut self) {
        let written_ns = self.written_ns;
        self.entries.retain(|_, e| e.stamp.mtime_ns < written_ns);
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
fn save_with<T: Body>(
    root: &Path,
    path: &Path,
    magic: &[u8; 8],
    version: u32,
    entries: &BTreeMap<String, T>,
) {
    if crate::content_write_target(root, path).is_err() {
        return;
    }
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return;
    }
    let mut bytes = vec![0; HEADER];
    for (rel, entry) in entries {
        put_text(&mut bytes, rel);
        entry.put(&mut bytes);
    }
    let hash = blake3::hash(&bytes[HEADER..]);
    bytes[..8].copy_from_slice(magic);
    bytes[8..12].copy_from_slice(&version.to_le_bytes());
    bytes[12..HEADER].copy_from_slice(hash.as_bytes());
    let _ = write_atomic(path, &bytes);
}

fn decode_with<T: Body>(
    bytes: &[u8],
    magic: &[u8; 8],
    expected: u32,
) -> Option<BTreeMap<String, T>> {
    if bytes.len() < HEADER || &bytes[..8] != magic {
        return None;
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    let mut body = &bytes[HEADER..];
    if version != expected || blake3::hash(body).as_bytes() != &bytes[12..HEADER] {
        return None;
    }
    let mut entries = BTreeMap::new();
    while !body.is_empty() {
        entries.insert(take_text(&mut body)?, T::take(&mut body)?);
    }
    Some(entries)
}

/// What a cache holds for one path.
trait Body: Sized {
    fn put(&self, out: &mut Vec<u8>);
    /// Reads what [`Self::put`] wrote from the front of `body`; `None` when it is not that.
    fn take(body: &mut &[u8]) -> Option<Self>;
}

impl Body for Stamp {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.size.to_le_bytes());
        out.extend_from_slice(&self.mtime_ns.to_le_bytes());
    }

    fn take(body: &mut &[u8]) -> Option<Self> {
        Some(Self {
            size: u64::from_le_bytes(take_array(body)?),
            mtime_ns: u64::from_le_bytes(take_array(body)?),
        })
    }
}

impl Body for Entry {
    fn put(&self, out: &mut Vec<u8>) {
        self.stamp.put(out);
        put_text(out, &self.meta);
        out.push(self.extracted.is_some().into());
        if let Some(extracted) = &self.extracted {
            extracted.put(out);
        }
    }

    fn take(body: &mut &[u8]) -> Option<Self> {
        Some(Self {
            stamp: Stamp::take(body)?,
            meta: take_text(body)?,
            extracted: match take_array(body)? {
                [0] => None,
                [1] => Some(Extracted::take(body)?),
                _ => return None,
            },
        })
    }
}

impl Body for Extracted {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.source_hash.0);
        // No file has the all-ones time an untrusted stamp is written as.
        self.source.unwrap_or(UNTRUSTED).put(out);
        put_text(out, &self.metadata);
    }

    fn take(body: &mut &[u8]) -> Option<Self> {
        Some(Self {
            source_hash: ContentHash(take_array(body)?),
            source: Some(Stamp::take(body)?).filter(|stamp| *stamp != UNTRUSTED),
            metadata: take_text(body)?,
        })
    }
}

const UNTRUSTED: Stamp = Stamp {
    size: u64::MAX,
    mtime_ns: u64::MAX,
};

impl Body for SourceEntry {
    fn put(&self, out: &mut Vec<u8>) {
        self.stamp.put(out);
        out.extend_from_slice(&self.hash.0);
    }

    fn take(body: &mut &[u8]) -> Option<Self> {
        Some(Self {
            stamp: Stamp::take(body)?,
            hash: crate::ContentHash(take_array(body)?),
        })
    }
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u64).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn take_text(body: &mut &[u8]) -> Option<String> {
    let len = usize::try_from(u64::from_le_bytes(take_array(body)?)).ok()?;
    let text = body.split_off(..len)?;
    Some(std::str::from_utf8(text).ok()?.to_string())
}

fn take_array<const N: usize>(body: &mut &[u8]) -> Option<[u8; N]> {
    body.split_off(..N)?.try_into().ok()
}
