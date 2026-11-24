//! The resource store: where results too large to return inline go (captures, traces, dumps),
//! addressed by `euc://` URIs and read back in pages.
//!
//! A resource is named by the blake3 hash of its bytes, so storing the same bytes twice gives
//! the same URI and takes no more space. The store holds at most its cap in bytes
//! (`mcp.resource_store_max_mb`); storing past it drops the resources stored or read longest
//! ago. A store on disk keeps each resource in a file of its own under one directory, which it
//! empties when opened and removes when the last handle drops, so resources live as long as the
//! server that made them. Each file is named by its kind and hash, so two kinds with one hash
//! never share a file, and a page is read by seeking to it, never by reading the whole file
//! (MCP-31). A live store holds a lock on its directory's [`LOCK_FILE`], so another server's
//! [`Resources::sweep_stale`] never removes it.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Every resource URI starts with this.
pub const RESOURCE_SCHEME: &str = "euc://";
/// `mcp.inline_result_max_bytes`' default: the most a tool result may carry inline.
pub const DEFAULT_INLINE_MAX_BYTES: usize = 32 * 1024;
/// `mcp.resource_store_max_mb`'s default.
pub const DEFAULT_STORE_MAX_MB: u64 = 8192;
/// The directory under a project root that holds each server's store, one directory each.
pub const RESOURCE_DIR: &str = ".eucalyptus/resources";
/// The file in a store's directory that a live store holds locked (MCP-31).
pub const LOCK_FILE: &str = ".lock";

/// One stored resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceInfo {
    /// `euc://<kind>/<hash>`.
    pub uri: String,
    /// What made it, for people and lists: such as `result of asset_preview`.
    pub name: String,
    pub mime: String,
    pub bytes: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// The resource alone is larger than the whole store may hold.
    TooLarge {
        bytes: u64,
        max: u64,
    },
    Io(String),
}

impl std::fmt::Display for ResourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResourceError::TooLarge { bytes, max } => write!(
                f,
                "a {bytes}-byte resource does not fit a store of {max} bytes (mcp.resource_store_max_mb)"
            ),
            ResourceError::Io(err) => write!(f, "resource store: {err}"),
        }
    }
}

impl std::error::Error for ResourceError {}

struct Entry {
    info: ResourceInfo,
    /// The bytes, for a store in memory.
    data: Option<Arc<Vec<u8>>>,
    /// Larger is more recent.
    used: u64,
}

struct Store {
    /// Where the files go; `None` keeps the bytes in memory.
    dir: Option<PathBuf>,
    /// The store's [`LOCK_FILE`], held locked while the store lives.
    _lock: Option<fs::File>,
    max_bytes: u64,
    entries: BTreeMap<String, Entry>,
    total: u64,
    clock: u64,
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

impl Store {
    /// `euc://<kind>/<hash>`'s file: the kind, hex-encoded so any kind is a safe and distinct
    /// name, then the hash. Not the URI's last segment alone, which two kinds can share.
    fn file(&self, uri: &str) -> Option<PathBuf> {
        let (kind, hash) = uri.strip_prefix(RESOURCE_SCHEME)?.rsplit_once('/')?;
        let kind: String = kind.bytes().map(|b| format!("{b:02x}")).collect();
        Some(self.dir.as_ref()?.join(format!("{kind}-{hash}")))
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Drops the least recently used resources until `incoming` more bytes fit.
    fn make_room(&mut self, incoming: u64) {
        while self.total + incoming > self.max_bytes {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(uri, _)| uri.clone())
            else {
                return;
            };
            self.remove(&oldest);
        }
    }

    fn remove(&mut self, uri: &str) {
        if let Some(entry) = self.entries.remove(uri) {
            self.total -= entry.info.bytes;
            if let Some(file) = self.file(uri) {
                let _ = fs::remove_file(file);
            }
        }
    }

    /// Up to `len` bytes of `uri` from `offset`, and its size. A file is read by seeking to
    /// the range, so a page costs a page however large the resource (MCP-31).
    fn range(&self, uri: &str, offset: u64, len: usize) -> Option<(Vec<u8>, u64)> {
        let entry = self.entries.get(uri)?;
        let total = entry.info.bytes;
        let start = offset.min(total);
        let take = (total - start).min(len as u64) as usize;
        match &entry.data {
            Some(data) => {
                let start = start as usize;
                Some((data[start..start + take].to_vec(), total))
            }
            None => {
                let mut file = fs::File::open(self.file(uri)?).ok()?;
                file.seek(SeekFrom::Start(start)).ok()?;
                let mut bytes = Vec::with_capacity(take);
                file.take(take as u64).read_to_end(&mut bytes).ok()?;
                (bytes.len() == take).then_some((bytes, total))
            }
        }
    }
}

/// A shared handle to one resource store, with the inline limit results are held to.
#[derive(Clone)]
pub struct Resources {
    store: Arc<Mutex<Store>>,
    inline_max_bytes: usize,
}

impl Resources {
    /// A store that keeps its resources in memory, holding at most `max_bytes`.
    pub fn in_memory(max_bytes: u64) -> Self {
        Self::with_dir(None, None, max_bytes)
    }

    /// A store in `dir`, which it empties now and removes when the last handle drops. It holds
    /// `dir`'s [`LOCK_FILE`] locked while it lives; a `dir` another live store holds is refused.
    pub fn on_disk(dir: PathBuf, max_bytes: u64) -> Result<Self, ResourceError> {
        let io = |err: std::io::Error| ResourceError::Io(err.to_string());
        if held(&dir) {
            return Err(ResourceError::Io(format!(
                "{} is another live store's",
                dir.display()
            )));
        }
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(io)?;
        let lock = fs::File::create(dir.join(LOCK_FILE)).map_err(io)?;
        lock.try_lock()
            .map_err(|err| ResourceError::Io(err.to_string()))?;
        Ok(Self::with_dir(Some(dir), Some(lock), max_bytes))
    }

    /// Removes the stores under `base` (such as a project's [`RESOURCE_DIR`]) that servers
    /// left there more than a day ago, after a crash. A store whose [`LOCK_FILE`] is held is
    /// live, however old, and stays (MCP-31).
    pub fn sweep_stale(base: &Path) {
        let Ok(entries) = fs::read_dir(base) else {
            return;
        };
        let day = std::time::Duration::from_secs(24 * 3600);
        for entry in entries.flatten() {
            // A store's age on disk is wall time by nature; nothing on the tick reads it.
            #[allow(clippy::disallowed_methods)]
            let stale = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age > day);
            if stale && !held(&entry.path()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    fn with_dir(dir: Option<PathBuf>, lock: Option<fs::File>, max_bytes: u64) -> Self {
        Self {
            store: Arc::new(Mutex::new(Store {
                dir,
                _lock: lock,
                max_bytes,
                entries: BTreeMap::new(),
                total: 0,
                clock: 0,
            })),
            inline_max_bytes: DEFAULT_INLINE_MAX_BYTES,
        }
    }

    /// Holds results to `bytes` inline (`mcp.inline_result_max_bytes`); at least 1 KiB.
    pub fn with_inline_max(mut self, bytes: usize) -> Self {
        self.inline_max_bytes = bytes.max(1024);
        self
    }

    /// The most a tool result may carry inline.
    pub fn inline_max_bytes(&self) -> usize {
        self.inline_max_bytes
    }

    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores `bytes` as `euc://<kind>/<hash>`, dropping the least recently used resources
    /// when the store would pass its cap.
    pub fn put(
        &self,
        kind: &str,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<ResourceInfo, ResourceError> {
        let hash = blake3::hash(bytes).to_hex();
        let uri = format!("{RESOURCE_SCHEME}{kind}/{}", &hash.as_str()[..32]);
        let size = bytes.len() as u64;
        let mut store = self.lock();
        if size > store.max_bytes {
            return Err(ResourceError::TooLarge {
                bytes: size,
                max: store.max_bytes,
            });
        }
        let used = store.tick();
        if let Some(entry) = store.entries.get_mut(&uri) {
            entry.used = used;
            return Ok(entry.info.clone());
        }
        store.make_room(size);
        let data = match store.file(&uri) {
            Some(file) => {
                fs::write(file, bytes).map_err(|err| ResourceError::Io(err.to_string()))?;
                None
            }
            None => Some(Arc::new(bytes.to_vec())),
        };
        let info = ResourceInfo {
            uri: uri.clone(),
            name: name.to_string(),
            mime: mime.to_string(),
            bytes: size,
        };
        store.total += size;
        store.entries.insert(
            uri,
            Entry {
                info: info.clone(),
                data,
                used,
            },
        );
        Ok(info)
    }

    pub fn info(&self, uri: &str) -> Option<ResourceInfo> {
        self.lock().entries.get(uri).map(|entry| entry.info.clone())
    }

    /// The whole resource.
    pub fn read(&self, uri: &str) -> Option<Vec<u8>> {
        self.read_range(uri, 0, usize::MAX).map(|(bytes, _)| bytes)
    }

    /// Up to `len` bytes from `offset`, and the resource's size. Reading counts as use.
    pub fn read_range(&self, uri: &str, offset: u64, len: usize) -> Option<(Vec<u8>, u64)> {
        let mut store = self.lock();
        let used = store.tick();
        let page = store.range(uri, offset, len)?;
        if let Some(entry) = store.entries.get_mut(uri) {
            entry.used = used;
        }
        Some(page)
    }

    /// Every resource, most recently stored or read first.
    pub fn list(&self) -> Vec<ResourceInfo> {
        let store = self.lock();
        let mut entries: Vec<&Entry> = store.entries.values().collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.used));
        entries
            .into_iter()
            .map(|entry| entry.info.clone())
            .collect()
    }

    /// Bytes stored now.
    pub fn used_bytes(&self) -> u64 {
        self.lock().total
    }

    pub fn max_bytes(&self) -> u64 {
        self.lock().max_bytes
    }
}

/// Whether `dir`'s [`LOCK_FILE`] is locked by a live store. A directory with no lock file, or
/// one the platform cannot lock, is not held.
fn held(dir: &Path) -> bool {
    let Ok(file) = fs::File::open(dir.join(LOCK_FILE)) else {
        return false;
    };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_bytes_same_uri_and_ranges_reassemble() {
        let store = Resources::in_memory(1024);
        let a = store
            .put("result", "a", "text/plain", b"hello world")
            .unwrap();
        let again = store
            .put("result", "a", "text/plain", b"hello world")
            .unwrap();
        assert_eq!(a, again);
        assert!(a.uri.starts_with("euc://result/"));
        assert_eq!(store.used_bytes(), 11);
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let (chunk, total) = store.read_range(&a.uri, offset, 4).unwrap();
            assert_eq!(total, 11);
            if chunk.is_empty() {
                break;
            }
            offset += chunk.len() as u64;
            out.extend(chunk);
        }
        assert_eq!(out, b"hello world");
        assert_eq!(store.read("euc://result/nope"), None);
    }

    #[test]
    fn the_cap_drops_the_least_recently_used() {
        let store = Resources::in_memory(100);
        let a = store.put("t", "a", "x", &[1; 40]).unwrap();
        let b = store.put("t", "b", "x", &[2; 40]).unwrap();
        // Reading `a` makes `b` the oldest.
        store.read(&a.uri).unwrap();
        let c = store.put("t", "c", "x", &[3; 40]).unwrap();
        assert!(store.used_bytes() <= 100);
        assert!(store.info(&b.uri).is_none());
        assert!(store.info(&a.uri).is_some() && store.info(&c.uri).is_some());
        assert_eq!(
            store.put("t", "d", "x", &[4; 101]),
            Err(ResourceError::TooLarge {
                bytes: 101,
                max: 100
            })
        );
        let listed: Vec<String> = store.list().into_iter().map(|r| r.name).collect();
        assert_eq!(listed, ["c", "a"]);
    }

    #[test]
    fn a_disk_store_writes_files_and_removes_its_directory() {
        let dir = std::env::temp_dir().join(format!("euc-resources-{}", std::process::id()));
        let store = Resources::on_disk(dir.clone(), 1 << 20).unwrap();
        let info = store.put("frame", "f", "image/png", &[7; 300]).unwrap();
        // The resource and the lock file.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(store.read(&info.uri).unwrap(), vec![7; 300]);
        drop(store);
        assert!(!dir.exists());
    }

    #[test]
    fn two_kinds_with_one_hash_keep_their_own_files() {
        let dir = std::env::temp_dir().join(format!("euc-resources-kinds-{}", std::process::id()));
        let store = Resources::on_disk(dir.clone(), 1 << 20).unwrap();
        let a = store.put("result", "a", "text/plain", b"same").unwrap();
        let b = store.put("trace", "b", "text/plain", b"same").unwrap();
        assert_ne!(a.uri, b.uri);
        // Dropping one leaves the other readable.
        store.lock().remove(&a.uri);
        assert_eq!(store.read(&b.uri).unwrap(), b"same");
        drop(store);
        assert!(!dir.exists());
    }

    // Ages a directory by opening it, which Windows does not allow.
    #[cfg(unix)]
    #[test]
    fn a_live_store_survives_another_servers_sweep() {
        let base = std::env::temp_dir().join(format!("euc-resources-sweep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let first = Resources::on_disk(base.join("1"), 1 << 20).unwrap();
        let info = first.put("result", "a", "text/plain", b"kept").unwrap();
        // A store left by a crashed server: no lock is held.
        fs::create_dir_all(base.join("crashed")).unwrap();
        fs::write(base.join("crashed").join(LOCK_FILE), b"").unwrap();
        // Age both past the sweep's day: set them to the epoch.
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(24 * 3600);
        for name in ["1", "crashed"] {
            fs::File::open(base.join(name))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        // A second store in the same directory sweeps as it opens.
        Resources::sweep_stale(&base);
        let second = Resources::on_disk(base.join("2"), 1 << 20).unwrap();
        assert!(!base.join("crashed").exists(), "the crashed store is swept");
        assert_eq!(first.read(&info.uri).unwrap(), b"kept");
        // A store cannot take a live store's directory.
        assert!(Resources::on_disk(base.join("1"), 1 << 20).is_err());
        assert_eq!(first.read(&info.uri).unwrap(), b"kept");
        drop((first, second));
        let _ = fs::remove_dir_all(&base);
    }
}
