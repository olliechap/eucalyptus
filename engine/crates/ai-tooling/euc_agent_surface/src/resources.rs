//! The resource store: where results too large to return inline go (captures, traces, dumps),
//! addressed by `euc://` URIs and read back in pages.
//!
//! A resource is named by the blake3 hash of its bytes, so storing the same bytes twice gives
//! the same URI and takes no more space. The store holds at most its cap in bytes
//! (`mcp.resource_store_max_mb`); storing past it drops the resources stored or read longest
//! ago. A store on disk keeps each resource in a file of its own under one directory, which it
//! empties when opened and removes when the last handle drops, so resources live as long as the
//! server that made them.

use std::collections::BTreeMap;
use std::fs;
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
    fn file(&self, uri: &str) -> Option<PathBuf> {
        let id = uri.rsplit('/').next()?;
        Some(self.dir.as_ref()?.join(id))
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

    fn bytes(&self, uri: &str) -> Option<Arc<Vec<u8>>> {
        let entry = self.entries.get(uri)?;
        match &entry.data {
            Some(data) => Some(data.clone()),
            None => fs::read(self.file(uri)?).ok().map(Arc::new),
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
        Self::with_dir(None, max_bytes)
    }

    /// A store in `dir`, which it empties now and removes when the last handle drops.
    pub fn on_disk(dir: PathBuf, max_bytes: u64) -> Result<Self, ResourceError> {
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|err| ResourceError::Io(err.to_string()))?;
        Ok(Self::with_dir(Some(dir), max_bytes))
    }

    /// Removes the stores under `base` (such as a project's [`RESOURCE_DIR`]) that servers
    /// left there more than a day ago, after a crash.
    pub fn sweep_stale(base: &Path) {
        let Ok(entries) = fs::read_dir(base) else {
            return;
        };
        let day = std::time::Duration::from_secs(24 * 3600);
        for entry in entries.flatten() {
            let stale = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age > day);
            if stale {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    fn with_dir(dir: Option<PathBuf>, max_bytes: u64) -> Self {
        Self {
            store: Arc::new(Mutex::new(Store {
                dir,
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
        let data = store.bytes(uri)?;
        if let Some(entry) = store.entries.get_mut(uri) {
            entry.used = used;
        }
        let start = (offset as usize).min(data.len());
        let end = start.saturating_add(len).min(data.len());
        Some((data[start..end].to_vec(), data.len() as u64))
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
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(store.read(&info.uri).unwrap(), vec![7; 300]);
        drop(store);
        assert!(!dir.exists());
    }
}
