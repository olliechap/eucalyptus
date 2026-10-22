//! The local derived-data cache: cooked bytes on disk, addressed by a [`CacheKey`] built from
//! everything a cook step reads (source hash, processor name and version, settings, target).
//! Entries are checked against their hash on every read; a bad entry is deleted and counts as
//! a miss. When the cache passes its size cap, least recently used entries go first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use euc_asset_db::{write_atomic, ContentHash, ContentHasher};

use crate::AssetError;

/// The on-disk layout version (the `v1` folder).
pub const DDC_LAYOUT_VERSION: u32 = 1;

const ENTRY_MAGIC: &[u8; 4] = b"MDDC";
const HEADER: usize = 4 + 32 + 8;

/// Where a project keeps its cache, relative to the project root.
pub const DDC_DIR: &str = ".eucalyptus/ddc/v1";

/// A cache key. Paths and timestamps never go in; two machines with the same inputs get the
/// same key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CacheKey(pub ContentHash);

impl CacheKey {
    /// Starts a key for one processor at one version.
    pub fn builder(processor: &str, version: u32) -> CacheKeyBuilder {
        let mut hasher = ContentHash::hasher();
        hasher.field(b"euc.ddc key v1");
        hasher.field(processor.as_bytes());
        hasher.field(&version.to_le_bytes());
        CacheKeyBuilder(hasher)
    }

    pub fn to_hex(&self) -> String {
        self.0.to_hex()
    }
}

/// Adds inputs to a [`CacheKey`]. Each input is a named, length-prefixed field.
pub struct CacheKeyBuilder(ContentHasher);

impl CacheKeyBuilder {
    pub fn input(mut self, name: &str, bytes: &[u8]) -> Self {
        self.0.field(name.as_bytes());
        self.0.field(bytes);
        self
    }

    pub fn hash(self, name: &str, hash: ContentHash) -> Self {
        self.input(name, &hash.0)
    }

    pub fn finish(self) -> CacheKey {
        CacheKey(self.0.finish())
    }
}

/// Counters since the cache was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DdcStats {
    pub hits: u64,
    pub misses: u64,
    pub puts: u64,
    /// Entries whose bytes did not match their hash; they were deleted.
    pub corrupt: u64,
    pub evictions: u64,
    pub entries: u64,
    pub bytes: u64,
}

impl DdcStats {
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f64 / total as f64
        }
    }
}

struct Inner {
    stats: DdcStats,
    /// Key -> entry size, for the size total.
    sizes: BTreeMap<CacheKey, u64>,
}

/// The on-disk cache.
pub struct DerivedDataCache {
    root: PathBuf,
    max_bytes: u64,
    inner: Mutex<Inner>,
}

impl DerivedDataCache {
    /// Opens (or creates) the cache in `<project_root>/.eucalyptus/ddc/v1`.
    pub fn open_project(project_root: &Path, max_bytes: u64) -> Result<Self, AssetError> {
        Self::open(&project_root.join(DDC_DIR), max_bytes)
    }

    /// Opens (or creates) a cache folder and totals what is in it.
    pub fn open(root: &Path, max_bytes: u64) -> Result<Self, AssetError> {
        let entries = root.join("entries");
        std::fs::create_dir_all(&entries).map_err(|e| ddc_err(&entries, e))?;
        let mut sizes = BTreeMap::new();
        for shard in std::fs::read_dir(&entries).map_err(|e| ddc_err(&entries, e))? {
            let Ok(shard) = shard else { continue };
            let Ok(files) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let Some(hash) = name.to_str().and_then(ContentHash::parse) else {
                    continue;
                };
                if let Ok(meta) = file.metadata() {
                    sizes.insert(CacheKey(hash), meta.len());
                }
            }
        }
        let stats = DdcStats {
            entries: sizes.len() as u64,
            bytes: sizes.values().sum(),
            ..DdcStats::default()
        };
        Ok(Self {
            root: root.to_path_buf(),
            max_bytes: max_bytes.max(1),
            inner: Mutex::new(Inner { stats, sizes }),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    fn path(&self, key: &CacheKey) -> PathBuf {
        let hex = key.to_hex();
        self.root.join("entries").join(&hex[..2]).join(hex)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn contains(&self, key: &CacheKey) -> bool {
        self.lock().sizes.contains_key(key)
    }

    /// The bytes stored under `key`, checked against their hash.
    pub fn get(&self, key: &CacheKey) -> Option<Vec<u8>> {
        let path = self.path(key);
        let found = std::fs::read(&path).ok().map(|bytes| {
            let ok = bytes.len() >= HEADER
                && &bytes[..4] == ENTRY_MAGIC
                && u64::from_le_bytes(bytes[36..44].try_into().expect("8")) as usize
                    == bytes.len() - HEADER
                && ContentHash::of(&bytes[HEADER..]).0[..] == bytes[4..36];
            (ok, bytes)
        });
        let mut inner = self.lock();
        match found {
            Some((true, mut bytes)) => {
                inner.stats.hits += 1;
                drop(inner);
                // Recency for eviction; best effort.
                if let Ok(file) = std::fs::File::options().append(true).open(&path) {
                    // Eviction reads file times, which are wall-clock by nature.
                    #[allow(clippy::disallowed_methods)]
                    let _ = file.set_modified(SystemTime::now());
                }
                Some(bytes.split_off(HEADER))
            }
            Some((false, _)) => {
                inner.stats.corrupt += 1;
                inner.stats.misses += 1;
                if let Some(size) = inner.sizes.remove(key) {
                    inner.stats.bytes -= size.min(inner.stats.bytes);
                    inner.stats.entries -= 1;
                }
                let _ = std::fs::remove_file(&path);
                None
            }
            None => {
                inner.stats.misses += 1;
                None
            }
        }
    }

    /// Stores bytes under `key`, then trims the cache if it is over its cap.
    pub fn put(&self, key: &CacheKey, bytes: &[u8]) -> Result<(), AssetError> {
        let path = self.path(key);
        let mut entry = Vec::with_capacity(HEADER + bytes.len());
        entry.extend(ENTRY_MAGIC);
        entry.extend(ContentHash::of(bytes).0);
        entry.extend((bytes.len() as u64).to_le_bytes());
        entry.extend(bytes);
        write_atomic(&path, &entry).map_err(|e| AssetError::Ddc(e.to_string()))?;
        let over = {
            let mut inner = self.lock();
            let size = entry.len() as u64;
            if let Some(old) = inner.sizes.insert(*key, size) {
                inner.stats.bytes -= old.min(inner.stats.bytes);
            } else {
                inner.stats.entries += 1;
            }
            inner.stats.bytes += size;
            inner.stats.puts += 1;
            inner.stats.bytes > self.max_bytes
        };
        if over {
            self.trim(self.max_bytes * 9 / 10);
        }
        Ok(())
    }

    /// Deletes least recently used entries until the cache holds at most `target` bytes.
    /// Returns how many were deleted.
    pub fn trim(&self, target: u64) -> usize {
        let keys: Vec<(CacheKey, u64)> = self.lock().sizes.iter().map(|(k, s)| (*k, *s)).collect();
        let mut aged: Vec<(SystemTime, CacheKey, u64)> = keys
            .into_iter()
            .map(|(key, size)| {
                let when = std::fs::metadata(self.path(&key))
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (when, key, size)
            })
            .collect();
        aged.sort();
        let mut removed = 0;
        for (_, key, size) in aged {
            let mut inner = self.lock();
            if inner.stats.bytes <= target {
                break;
            }
            if std::fs::remove_file(self.path(&key)).is_ok() || !self.path(&key).exists() {
                inner.sizes.remove(&key);
                inner.stats.bytes -= size.min(inner.stats.bytes);
                inner.stats.entries -= 1;
                inner.stats.evictions += 1;
                removed += 1;
            }
        }
        removed
    }

    pub fn stats(&self) -> DdcStats {
        self.lock().stats
    }
}

fn ddc_err(path: &Path, e: std::io::Error) -> AssetError {
    AssetError::Ddc(format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-ddc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn keys_cover_every_input() {
        let base = || CacheKey::builder("mesh", 1).hash("source", ContentHash::of(b"a"));
        let key = base().input("target", b"pc").finish();
        assert_eq!(key, base().input("target", b"pc").finish());
        assert_ne!(key, base().input("target", b"pc2").finish());
        assert_ne!(
            key,
            CacheKey::builder("mesh", 2)
                .hash("source", ContentHash::of(b"a"))
                .input("target", b"pc")
                .finish()
        );
        assert_ne!(
            CacheKey::builder("m", 1).input("ab", b"c").finish(),
            CacheKey::builder("m", 1).input("a", b"bc").finish()
        );
    }

    #[test]
    fn hits_misses_corruption_and_the_size_cap() {
        let dir = scratch("cap");
        let ddc = DerivedDataCache::open(&dir, 10_000).unwrap();
        let key = |n: u32| {
            CacheKey::builder("t", 1)
                .input("n", &n.to_le_bytes())
                .finish()
        };
        assert_eq!(ddc.get(&key(0)), None);
        ddc.put(&key(0), b"cooked").unwrap();
        assert_eq!(ddc.get(&key(0)).as_deref(), Some(b"cooked".as_slice()));
        let stats = ddc.stats();
        assert_eq!(
            (stats.hits, stats.misses, stats.puts, stats.entries),
            (1, 1, 1, 1)
        );

        // A reopened cache sees the entry.
        let again = DerivedDataCache::open(&dir, 10_000).unwrap();
        assert_eq!(again.stats().entries, 1);
        assert!(again.get(&key(0)).is_some());

        // A flipped byte is caught, deleted and counted.
        let path = ddc.path(&key(0));
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(ddc.get(&key(0)), None);
        assert_eq!(ddc.stats().corrupt, 1);
        assert!(!path.exists());

        // Over the cap, the oldest entries go first.
        for n in 1..=12 {
            ddc.put(&key(n), &[n as u8; 1000]).unwrap();
            let when =
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + u64::from(n));
            let file = std::fs::File::options()
                .append(true)
                .open(ddc.path(&key(n)))
                .unwrap();
            file.set_modified(when).unwrap();
        }
        let stats = ddc.stats();
        assert!(stats.bytes <= 10_000, "{stats:?}");
        assert!(stats.evictions > 0);
        assert!(ddc.get(&key(12)).is_some(), "the newest stays");
        assert!(ddc.get(&key(1)).is_none(), "the oldest went");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
