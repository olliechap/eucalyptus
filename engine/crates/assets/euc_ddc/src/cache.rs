//! The cache itself: a local folder of hashed entries with a size cap, and an optional shared
//! cache behind it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::key::{hex, CacheKey};
use crate::shared::SharedCache;

/// The on-disk layout version (the `v1` folder), local and shared.
pub const DDC_LAYOUT_VERSION: u32 = 1;

/// Where a project keeps its local cache, relative to the project root.
pub const DDC_DIR: &str = ".eucalyptus/ddc/v1";

const ENTRY_MAGIC: &[u8; 4] = b"MDDC";
const HEADER: usize = 4 + 32 + 8;

/// Shared-cache errors in a row after which a cache stops asking it, so an unplugged share
/// costs a few failed reads and not one per step.
const SHARED_ERROR_LIMIT: u32 = 8;

/// A cache failure.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DdcError {
    #[error("{path}: {reason}")]
    Io { path: String, reason: String },
    /// `ddc.shared_url` names something this build cannot open.
    #[error("shared cache address {url:?}: {reason}")]
    SharedUrl { url: String, reason: String },
}

impl DdcError {
    pub(crate) fn io(path: &Path, err: std::io::Error) -> Self {
        DdcError::Io {
            path: path.display().to_string(),
            reason: err.to_string(),
        }
    }
}

/// Counters since the cache was opened. `hits` and `misses` count what [`DerivedDataCache::get`]
/// returned, wherever the bytes came from; the `shared_*` counters say what the shared cache did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DdcStats {
    pub hits: u64,
    pub misses: u64,
    pub puts: u64,
    /// Local entries whose bytes did not match their hash; they were deleted.
    pub corrupt: u64,
    pub evictions: u64,
    pub entries: u64,
    pub bytes: u64,
    /// Local misses the shared cache answered (they are in `hits` too).
    pub shared_hits: u64,
    /// Local misses the shared cache did not have.
    pub shared_misses: u64,
    /// Entries written to the shared cache.
    pub shared_puts: u64,
    /// Shared entries whose bytes did not match their hash; they were not used.
    pub shared_corrupt: u64,
    /// Shared reads and writes that failed (the share was unreachable or refused the write).
    pub shared_errors: u64,
    /// Bytes read from the shared cache.
    pub bytes_down: u64,
    /// Bytes written to the shared cache.
    pub bytes_up: u64,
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

    /// The counters since `before`, with the current totals (`entries`, `bytes`).
    pub fn since(&self, before: &DdcStats) -> DdcStats {
        DdcStats {
            hits: self.hits - before.hits,
            misses: self.misses - before.misses,
            puts: self.puts - before.puts,
            corrupt: self.corrupt - before.corrupt,
            evictions: self.evictions - before.evictions,
            entries: self.entries,
            bytes: self.bytes,
            shared_hits: self.shared_hits - before.shared_hits,
            shared_misses: self.shared_misses - before.shared_misses,
            shared_puts: self.shared_puts - before.shared_puts,
            shared_corrupt: self.shared_corrupt - before.shared_corrupt,
            shared_errors: self.shared_errors - before.shared_errors,
            bytes_down: self.bytes_down - before.bytes_down,
            bytes_up: self.bytes_up - before.bytes_up,
        }
    }
}

/// One stored entry: magic, the payload's blake3, its length, the payload.
pub(crate) fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut entry = Vec::with_capacity(HEADER + bytes.len());
    entry.extend(ENTRY_MAGIC);
    entry.extend(blake3::hash(bytes).as_bytes());
    entry.extend((bytes.len() as u64).to_le_bytes());
    entry.extend(bytes);
    entry
}

/// Whether `entry` is whole: the magic, the length and the hash all match.
pub(crate) fn entry_ok(entry: &[u8]) -> bool {
    entry.len() >= HEADER
        && &entry[..4] == ENTRY_MAGIC
        && entry[36..44] == ((entry.len() - HEADER) as u64).to_le_bytes()
        && blake3::hash(&entry[HEADER..]).as_bytes()[..] == entry[4..36]
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `entry` to `path` through a temporary file and a rename, so a reader never sees half
/// an entry. The temporary name carries the process id, a counter and the entry's hash: two
/// machines that share a folder and a process id only ever collide on identical bytes.
pub(crate) fn write_entry(path: &Path, entry: &[u8]) -> Result<(), DdcError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| DdcError::io(parent, e))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".tmp{}-{}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed),
        hex(entry.get(4..12).unwrap_or_default())
    ));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, entry).map_err(|e| DdcError::io(path, e))?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            // Another writer may have put the same key there first.
            if path.is_file() {
                Ok(())
            } else {
                Err(DdcError::io(path, e))
            }
        }
    }
}

pub(crate) fn entry_path(entries: &Path, key: &CacheKey) -> PathBuf {
    let hex = key.to_hex();
    entries.join(&hex[..2]).join(hex)
}

struct Inner {
    stats: DdcStats,
    /// Key -> entry size, for the size total.
    sizes: BTreeMap<CacheKey, u64>,
}

struct Shared {
    cache: Arc<dyn SharedCache>,
    write: bool,
    /// Errors in a row; at [`SHARED_ERROR_LIMIT`] the shared cache is left alone.
    errors: AtomicU32,
}

/// The cache: local entries on disk, and an optional shared cache read on a local miss.
pub struct DerivedDataCache {
    root: PathBuf,
    max_bytes: u64,
    inner: Mutex<Inner>,
    shared: Option<Shared>,
}

impl DerivedDataCache {
    /// Opens (or creates) the cache in `<project_root>/.eucalyptus/ddc/v1`.
    pub fn open_project(project_root: &Path, max_bytes: u64) -> Result<Self, DdcError> {
        Self::open(&project_root.join(DDC_DIR), max_bytes)
    }

    /// Opens (or creates) a cache folder and totals what is in it.
    pub fn open(root: &Path, max_bytes: u64) -> Result<Self, DdcError> {
        let entries = root.join("entries");
        std::fs::create_dir_all(&entries).map_err(|e| DdcError::io(&entries, e))?;
        let mut sizes = BTreeMap::new();
        for shard in std::fs::read_dir(&entries).map_err(|e| DdcError::io(&entries, e))? {
            let Ok(shard) = shard else { continue };
            let Ok(files) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let Some(key) = name.to_str().and_then(CacheKey::parse) else {
                    continue;
                };
                if let Ok(meta) = file.metadata() {
                    sizes.insert(key, meta.len());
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
            shared: None,
        })
    }

    /// Puts a shared cache behind this one. A local miss reads through to it and keeps what it
    /// finds; with `write`, everything this cache stores or serves is written to it as well.
    /// Leave `write` off on developer and agent machines, so a broken toolchain cannot poison
    /// the cache everyone reads (`ddc.shared_write`).
    pub fn with_shared(mut self, cache: Arc<dyn SharedCache>, write: bool) -> Self {
        self.shared = Some(Shared {
            cache,
            write,
            errors: AtomicU32::new(0),
        });
        self
    }

    /// The shared cache's description and whether this cache writes to it.
    pub fn shared(&self) -> Option<(String, bool)> {
        self.shared.as_ref().map(|s| (s.cache.describe(), s.write))
    }

    /// Whether the shared cache failed [`SHARED_ERROR_LIMIT`] times in a row and is being left
    /// alone until the cache is reopened.
    pub fn shared_offline(&self) -> bool {
        self.shared
            .as_ref()
            .is_some_and(|s| s.errors.load(Ordering::Relaxed) >= SHARED_ERROR_LIMIT)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    fn path(&self, key: &CacheKey) -> PathBuf {
        entry_path(&self.root.join("entries"), key)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the local cache holds `key`.
    pub fn contains(&self, key: &CacheKey) -> bool {
        self.lock().sizes.contains_key(key)
    }

    /// The shared cache, unless there is none or it is offline.
    fn live_shared(&self) -> Option<&Shared> {
        self.shared
            .as_ref()
            .filter(|s| s.errors.load(Ordering::Relaxed) < SHARED_ERROR_LIMIT)
    }

    fn shared_result<T>(&self, shared: &Shared, result: Result<T, DdcError>) -> Option<T> {
        match result {
            Ok(value) => {
                shared.errors.store(0, Ordering::Relaxed);
                Some(value)
            }
            Err(_) => {
                shared.errors.fetch_add(1, Ordering::Relaxed);
                self.lock().stats.shared_errors += 1;
                None
            }
        }
    }

    /// The bytes stored under `key`, checked against their hash. A local miss asks the shared
    /// cache, and a shared hit is kept locally.
    pub fn get(&self, key: &CacheKey) -> Option<Vec<u8>> {
        let path = self.path(key);
        let found = std::fs::read(&path)
            .ok()
            .map(|entry| (entry_ok(&entry), entry));
        let mut inner = self.lock();
        match found {
            Some((true, mut entry)) => {
                inner.stats.hits += 1;
                drop(inner);
                // Recency for eviction; best effort.
                if let Ok(file) = std::fs::File::options().append(true).open(&path) {
                    // Eviction reads file times, which are wall-clock by nature.
                    #[allow(clippy::disallowed_methods)]
                    let _ = file.set_modified(SystemTime::now());
                }
                self.write_back(key, &entry);
                Some(entry.split_off(HEADER))
            }
            Some((false, _)) => {
                inner.stats.corrupt += 1;
                if let Some(size) = inner.sizes.remove(key) {
                    inner.stats.bytes -= size.min(inner.stats.bytes);
                    inner.stats.entries -= 1;
                }
                drop(inner);
                let _ = std::fs::remove_file(&path);
                self.get_shared(key)
            }
            None => {
                drop(inner);
                self.get_shared(key)
            }
        }
    }

    /// A local miss: the shared cache's entry if it has a whole one, kept locally.
    fn get_shared(&self, key: &CacheKey) -> Option<Vec<u8>> {
        // `None`: not asked or the read failed; `Some(None)`: asked, and it has no entry.
        let asked = self
            .live_shared()
            .map(|shared| self.shared_result(shared, shared.cache.get(key)));
        let Some(Some(Some(mut entry))) = asked else {
            let mut inner = self.lock();
            inner.stats.misses += 1;
            if matches!(asked, Some(Some(None))) {
                inner.stats.shared_misses += 1;
            }
            return None;
        };
        if !entry_ok(&entry) {
            // A reader never deletes from the shared cache; a writer's next put replaces it.
            let mut inner = self.lock();
            inner.stats.shared_corrupt += 1;
            inner.stats.misses += 1;
            return None;
        }
        {
            let mut inner = self.lock();
            inner.stats.hits += 1;
            inner.stats.shared_hits += 1;
            inner.stats.bytes_down += entry.len() as u64;
        }
        // Keeping it locally is best effort: the bytes are good either way.
        let _ = self.store_local(key, &entry);
        Some(entry.split_off(HEADER))
    }

    /// A writer's local hit: the shared cache gets the entry if it has none, so turning
    /// `ddc.shared_write` on fills the shared cache from a warm local one.
    fn write_back(&self, key: &CacheKey, entry: &[u8]) {
        let Some(shared) = self.live_shared().filter(|s| s.write) else {
            return;
        };
        if self.shared_result(shared, shared.cache.contains(key)) == Some(false) {
            self.put_shared(shared, key, entry);
        }
    }

    fn put_shared(&self, shared: &Shared, key: &CacheKey, entry: &[u8]) {
        if self
            .shared_result(shared, shared.cache.put(key, entry))
            .is_some()
        {
            let mut inner = self.lock();
            inner.stats.shared_puts += 1;
            inner.stats.bytes_up += entry.len() as u64;
        }
    }

    fn store_local(&self, key: &CacheKey, entry: &[u8]) -> Result<(), DdcError> {
        write_entry(&self.path(key), entry)?;
        let over = {
            let mut inner = self.lock();
            let size = entry.len() as u64;
            if let Some(old) = inner.sizes.insert(*key, size) {
                inner.stats.bytes -= old.min(inner.stats.bytes);
            } else {
                inner.stats.entries += 1;
            }
            inner.stats.bytes += size;
            inner.stats.bytes > self.max_bytes
        };
        if over {
            self.trim(self.max_bytes * 9 / 10);
        }
        Ok(())
    }

    /// Stores bytes under `key`, then trims the local cache if it is over its cap. A cache that
    /// writes to the shared cache stores them there too; a failed shared write is counted
    /// (`shared_errors`) and does not fail the put.
    pub fn put(&self, key: &CacheKey, bytes: &[u8]) -> Result<(), DdcError> {
        let entry = frame(bytes);
        self.store_local(key, &entry)?;
        self.lock().stats.puts += 1;
        if let Some(shared) = self.live_shared().filter(|s| s.write) {
            self.put_shared(shared, key, &entry);
        }
        Ok(())
    }

    /// The cached bytes for `key`, or `cook`'s output, stored. The flag is true for a hit.
    pub fn get_or_cook<E: From<DdcError>>(
        &self,
        key: &CacheKey,
        cook: impl FnOnce() -> Result<Vec<u8>, E>,
    ) -> Result<(Vec<u8>, bool), E> {
        if let Some(bytes) = self.get(key) {
            return Ok((bytes, true));
        }
        let bytes = cook()?;
        self.put(key, &bytes)?;
        Ok((bytes, false))
    }

    /// Deletes least recently used local entries until the cache holds at most `target` bytes.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::FolderShare;

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-ddc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn key(n: u32) -> CacheKey {
        CacheKey::builder("t", 1)
            .input("n", &n.to_le_bytes())
            .finish()
    }

    #[test]
    fn hits_misses_corruption_and_the_size_cap() {
        let dir = scratch("cap");
        let ddc = DerivedDataCache::open(&dir, 10_000).unwrap();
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

    fn pair(name: &str, write: bool) -> (DerivedDataCache, PathBuf, PathBuf) {
        let local = scratch(&format!("{name}-local"));
        let share = scratch(&format!("{name}-share"));
        std::fs::create_dir_all(&share).unwrap();
        let shared = Arc::new(FolderShare::open(&share, write).unwrap());
        let ddc = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(shared, write);
        (ddc, local, share)
    }

    #[test]
    fn a_writer_fills_the_shared_cache_and_a_reader_reads_through() {
        let (writer, writer_dir, share) = pair("fill-w", true);
        writer.put(&key(1), b"one").unwrap();
        let stats = writer.stats();
        assert_eq!((stats.puts, stats.shared_puts), (1, 1));
        assert!(stats.bytes_up > 3);

        // Another machine: an empty local cache, the same share, read only.
        let local = scratch("fill-r-local");
        let reader = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share, false).unwrap()), false);
        assert_eq!(reader.get(&key(1)).as_deref(), Some(b"one".as_slice()));
        assert_eq!(reader.get(&key(2)), None);
        let stats = reader.stats();
        assert_eq!(
            (
                stats.hits,
                stats.misses,
                stats.shared_hits,
                stats.shared_misses
            ),
            (1, 1, 1, 1)
        );
        // The hit was kept locally: the next read does not touch the share.
        std::fs::remove_dir_all(&share).unwrap();
        assert_eq!(reader.get(&key(1)).as_deref(), Some(b"one".as_slice()));
        assert_eq!(reader.stats().shared_hits, 1);
        for dir in [writer_dir, local] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_reader_never_writes_to_the_shared_cache() {
        let (reader, local, share) = pair("policy", false);
        reader.put(&key(1), b"mine").unwrap();
        assert_eq!(reader.get(&key(1)).as_deref(), Some(b"mine".as_slice()));
        assert_eq!(reader.stats().shared_puts, 0);
        assert!(
            !share.join("v1").exists(),
            "a read-only machine leaves the share as it found it"
        );
        for dir in [local, share] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_corrupt_shared_entry_is_a_miss_and_is_not_kept() {
        let (writer, writer_dir, share) = pair("corrupt-w", true);
        writer.put(&key(1), b"good bytes").unwrap();
        let path = entry_path(&share.join("v1/entries"), &key(1));
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, bytes).unwrap();

        let local = scratch("corrupt-r-local");
        let reader = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share, false).unwrap()), false);
        assert_eq!(reader.get(&key(1)), None);
        let stats = reader.stats();
        assert_eq!(
            (stats.shared_corrupt, stats.misses, stats.entries),
            (1, 1, 0)
        );
        assert!(path.exists(), "a reader does not delete from the share");
        // The writer's next put replaces it.
        writer.put(&key(1), b"good bytes").unwrap();
        assert_eq!(
            reader.get(&key(1)).as_deref(),
            Some(b"good bytes".as_slice())
        );
        for dir in [writer_dir, local, share] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_writers_local_hit_backfills_the_shared_cache() {
        let local = scratch("backfill-local");
        let share = scratch("backfill-share");
        std::fs::create_dir_all(&share).unwrap();
        // Warm the local cache with no shared cache.
        DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .put(&key(1), b"warm")
            .unwrap();
        let writer = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share, true).unwrap()), true);
        assert_eq!(writer.get(&key(1)).as_deref(), Some(b"warm".as_slice()));
        assert_eq!(writer.stats().shared_puts, 1);
        assert!(share.join("v1/entries").is_dir());
        // A second hit finds it there and does not write again.
        writer.get(&key(1)).unwrap();
        assert_eq!(writer.stats().shared_puts, 1);
        for dir in [local, share] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// A share that fails: every call is an error.
    struct Broken;

    impl SharedCache for Broken {
        fn describe(&self) -> String {
            "broken".into()
        }
        fn get(&self, _: &CacheKey) -> Result<Option<Vec<u8>>, DdcError> {
            Err(DdcError::Io {
                path: "broken".into(),
                reason: "unplugged".into(),
            })
        }
        fn contains(&self, _: &CacheKey) -> Result<bool, DdcError> {
            self.get(&CacheKey([0; 32])).map(|_| false)
        }
        fn put(&self, _: &CacheKey, _: &[u8]) -> Result<(), DdcError> {
            self.get(&CacheKey([0; 32])).map(|_| ())
        }
    }

    #[test]
    fn an_unreachable_shared_cache_degrades_to_local() {
        let local = scratch("offline");
        let ddc = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(Broken), true);
        // Puts and gets still work locally, and each failure is counted.
        ddc.put(&key(0), b"local").unwrap();
        assert_eq!(ddc.get(&key(100)), None);
        assert!(!ddc.shared_offline());
        for n in 1..20 {
            ddc.put(&key(n), b"local").unwrap();
        }
        assert!(ddc.shared_offline());
        let errors = ddc.stats().shared_errors;
        assert_eq!(errors, u64::from(SHARED_ERROR_LIMIT));
        // Offline, the share is not asked again.
        assert_eq!(ddc.get(&key(0)).as_deref(), Some(b"local".as_slice()));
        assert_eq!(ddc.get(&key(200)), None);
        assert_eq!(ddc.stats().shared_errors, errors);
        let _ = std::fs::remove_dir_all(local);
    }

    #[test]
    fn get_or_cook_cooks_once() {
        let dir = scratch("goc");
        let ddc = DerivedDataCache::open(&dir, 1 << 20).unwrap();
        let mut runs = 0;
        for expect_hit in [false, true] {
            let (bytes, hit) = ddc
                .get_or_cook::<DdcError>(&key(5), || {
                    runs += 1;
                    Ok(b"five".to_vec())
                })
                .unwrap();
            assert_eq!((bytes.as_slice(), hit), (b"five".as_slice(), expect_hit));
        }
        assert_eq!(runs, 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
