//! The shared cache behind a local one: a trait, and the folder-share backend.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::cache::{entry_path, write_entry, DdcError, DDC_LAYOUT_VERSION};
use crate::key::CacheKey;
use crate::retention::{PrunableCache, Removed, SharedEntry};

/// A read refreshes a folder entry's modified time when it is older than this, so the prune's
/// "last used" sees reads without every read writing to the share (APIPE-42).
pub const REFRESH_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// A temporary file in a folder share older than this is a writer that died mid-write, and a
/// prune's sweep removes it.
pub const STALE_TEMP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

static TRASH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// When a file was last used: the later of its modified and accessed times.
fn last_used(meta: &std::fs::Metadata) -> SystemTime {
    let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let accessed = meta.accessed().unwrap_or(SystemTime::UNIX_EPOCH);
    modified.max(accessed)
}

/// A cache a team shares. It stores whole framed entries (hash and length in front of the
/// payload), so [`DerivedDataCache`](crate::DerivedDataCache) checks every entry it reads
/// against its hash and no backend has to be trusted with integrity.
///
/// A backend only moves bytes. The write policy, the read-through and the counters are the
/// cache's, so an object-store backend is these four methods and nothing else.
pub trait SharedCache: Send + Sync + 'static {
    /// What to call this cache in reports: its address.
    fn describe(&self) -> String;
    /// The entry stored under `key`; `Ok(None)` when there is none.
    fn get(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, DdcError>;
    /// Whether an entry is stored under `key`, without reading it.
    fn contains(&self, key: &CacheKey) -> Result<bool, DdcError>;
    /// Stores `entry` under `key`, replacing what is there.
    fn put(&self, key: &CacheKey, entry: &[u8]) -> Result<(), DdcError>;

    /// Whether each of `keys` is stored, one answer per key in order. A network backend
    /// answers many keys in a few round trips (APIPE-22); the default asks [`contains`] for
    /// each.
    ///
    /// [`contains`]: SharedCache::contains
    fn contains_many(&self, keys: &[CacheKey]) -> Result<Vec<bool>, DdcError> {
        keys.iter().map(|key| self.contains(key)).collect()
    }

    /// Stores `entry` under `key` unless an entry is there already; true when it stored it.
    /// A writer's local hit uses it to fill the shared cache without replacing what another
    /// machine put. The default asks [`contains`] and then puts.
    ///
    /// [`contains`]: SharedCache::contains
    fn put_if_absent(&self, key: &CacheKey, entry: &[u8]) -> Result<bool, DdcError> {
        if self.contains(key)? {
            return Ok(false);
        }
        self.put(key, entry).map(|()| true)
    }

    /// Whether writes to this cache should leave the cook worker: true for a network store,
    /// whose writes go to a background queue
    /// ([`DerivedDataCache::with_shared_queue`](crate::DerivedDataCache::with_shared_queue)).
    /// A folder share writes on the worker.
    fn write_behind(&self) -> bool {
        false
    }
}

/// A shared cache in a folder every machine can reach: a network share, a synced folder, or a
/// CI cache directory. Entries live at `<root>/v1/entries/ab/<key>`, the layout of the local
/// cache, written through a temporary file and a rename.
pub struct FolderShare {
    root: PathBuf,
    entries: PathBuf,
    trash: PathBuf,
}

impl FolderShare {
    /// Opens a share at `root`. `root` must be a folder that exists, unless `create` is set (a
    /// machine that writes to the share makes it): a missing share is an error here, not a
    /// silent run of misses.
    pub fn open(root: &Path, create: bool) -> Result<Self, DdcError> {
        if create {
            std::fs::create_dir_all(root).map_err(|e| DdcError::io(root, e))?;
        }
        if !root.is_dir() {
            return Err(DdcError::Io {
                path: root.display().to_string(),
                reason: "the shared cache folder is not there".into(),
            });
        }
        let layout = root.join(format!("v{DDC_LAYOUT_VERSION}"));
        Ok(Self {
            root: root.to_path_buf(),
            entries: layout.join("entries"),
            trash: layout.join("trash"),
        })
    }

    /// Marks a read entry as used when its time is stale; best effort, so a share mounted read
    /// only just does not refresh. Only the time changes, never the bytes.
    fn refresh(path: &Path) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        // Retention reads file times, which are wall-clock by nature.
        #[allow(clippy::disallowed_methods)]
        let now = SystemTime::now();
        let stale = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > REFRESH_AFTER);
        if stale && let Ok(file) = std::fs::File::options().append(true).open(path) {
            let _ = file.set_modified(now);
        }
    }

    fn missing_share(&self) -> DdcError {
        DdcError::Io {
            path: self.root.display().to_string(),
            reason: "the shared cache folder is not there".into(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl SharedCache for FolderShare {
    fn describe(&self) -> String {
        self.root.display().to_string()
    }

    fn get(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, DdcError> {
        let path = entry_path(&self.entries, key);
        match std::fs::read(&path) {
            Ok(entry) => {
                Self::refresh(&path);
                Ok(Some(entry))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // No entry is a miss; no share is an error.
                if self.root.is_dir() {
                    Ok(None)
                } else {
                    Err(DdcError::io(&self.root, e))
                }
            }
            Err(e) => Err(DdcError::io(&path, e)),
        }
    }

    fn contains(&self, key: &CacheKey) -> Result<bool, DdcError> {
        let path = entry_path(&self.entries, key);
        match std::fs::metadata(&path) {
            Ok(meta) => Ok(meta.is_file()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if self.root.is_dir() {
                    Ok(false)
                } else {
                    Err(DdcError::io(&self.root, e))
                }
            }
            Err(e) => Err(DdcError::io(&path, e)),
        }
    }

    fn put(&self, key: &CacheKey, entry: &[u8]) -> Result<(), DdcError> {
        if !self.root.is_dir() {
            return Err(DdcError::Io {
                path: self.root.display().to_string(),
                reason: "the shared cache folder is not there".into(),
            });
        }
        write_entry(&entry_path(&self.entries, key), entry)
    }
}

/// Retention for a folder share (APIPE-42). Last use is a file's times; removal renames the
/// entry into `<root>/v1/trash/` (the same volume, so the rename is atomic), checks its time
/// again, and deletes it. A reader that has the file open reads it to the end, since nothing
/// truncates it; a reader that opens it after the rename gets a miss.
impl PrunableCache for FolderShare {
    fn describe(&self) -> String {
        self.root.display().to_string()
    }

    fn scan(&self) -> Result<Vec<SharedEntry>, DdcError> {
        if !self.root.is_dir() {
            return Err(self.missing_share());
        }
        let shards = match std::fs::read_dir(&self.entries) {
            Ok(shards) => shards,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(DdcError::io(&self.entries, e)),
        };
        let mut out = Vec::new();
        for shard in shards.flatten() {
            let Ok(files) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let Some(key) = name.to_str().and_then(CacheKey::parse) else {
                    continue;
                };
                // A file can go between the listing and the stat: another prune took it.
                let Ok(meta) = std::fs::metadata(file.path()) else {
                    continue;
                };
                if meta.is_file() {
                    out.push(SharedEntry {
                        key,
                        bytes: meta.len(),
                        last_used: last_used(&meta),
                    });
                }
            }
        }
        Ok(out)
    }

    fn remove(&self, entry: &SharedEntry) -> Result<Removed, DdcError> {
        let path = entry_path(&self.entries, &entry.key);
        match std::fs::metadata(&path) {
            Ok(meta) if last_used(&meta) > entry.last_used => return Ok(Removed::Kept),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Removed::Gone),
            Err(e) => return Err(DdcError::io(&path, e)),
        }
        std::fs::create_dir_all(&self.trash).map_err(|e| DdcError::io(&self.trash, e))?;
        let trashed = self.trash.join(format!(
            "{}.{}-{}",
            entry.key.to_hex(),
            std::process::id(),
            TRASH_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::rename(&path, &trashed) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Removed::Gone),
            Err(e) => return Err(DdcError::io(&path, e)),
        }
        // Used between the check and the rename: put it back, unless a writer has put a new
        // entry there since.
        let used = std::fs::metadata(&trashed).is_ok_and(|m| last_used(&m) > entry.last_used);
        if used && !path.exists() && std::fs::rename(&trashed, &path).is_ok() {
            return Ok(Removed::Kept);
        }
        // A file left in the trash is removed by the next sweep.
        let _ = std::fs::remove_file(&trashed);
        Ok(Removed::Gone)
    }

    fn sweep(&self, now: SystemTime, apply: bool) -> Result<(u64, u64), DdcError> {
        let mut found = (0u64, 0u64);
        let mut take = |path: &Path, meta: &std::fs::Metadata| {
            if !apply || std::fs::remove_file(path).is_ok() {
                found.0 += 1;
                found.1 += meta.len();
            }
        };
        if let Ok(files) = std::fs::read_dir(&self.trash) {
            for file in files.flatten() {
                if let Ok(meta) = file.metadata()
                    && meta.is_file()
                {
                    take(&file.path(), &meta);
                }
            }
        }
        let Some(cut) = now.checked_sub(STALE_TEMP_AFTER) else {
            return Ok(found);
        };
        if let Ok(shards) = std::fs::read_dir(&self.entries) {
            for shard in shards.flatten() {
                let Ok(files) = std::fs::read_dir(shard.path()) else {
                    continue;
                };
                for file in files.flatten() {
                    // `write_entry`'s temporary names: `<key>.tmp<pid>-<n>-<hash>`.
                    let name = file.file_name();
                    let temporary = name.to_str().is_some_and(|n| {
                        n.split_once(".tmp")
                            .is_some_and(|(key, _)| CacheKey::parse(key).is_some())
                    });
                    if !temporary {
                        continue;
                    }
                    if let Ok(meta) = file.metadata()
                        && meta.is_file()
                        && meta.modified().is_ok_and(|m| m < cut)
                    {
                        take(&file.path(), &meta);
                    }
                }
            }
        }
        Ok(found)
    }
}

/// Opens the shared cache `ddc.shared_url` names, or `None` when it is empty.
///
/// An address is a folder: `file:///abs/path`, an absolute path (a UNC path on Windows), or a
/// path relative to `project_root`. Any other scheme is an error that says so: the object-store
/// and HTTP backends (`s3://`, `https://`) are `euc_ddc_remote::open_shared`, which takes these
/// forms too (APIPE-22). `create` makes a missing folder, for a machine that writes to the
/// share.
pub fn open_shared(
    url: &str,
    project_root: &Path,
    create: bool,
) -> Result<Option<Arc<dyn SharedCache>>, DdcError> {
    Ok(open_shared_folder(url, project_root, create)?
        .map(|share| Arc::new(share) as Arc<dyn SharedCache>))
}

/// [`open_shared`] as the folder share itself, for a prune (APIPE-42), which needs
/// [`PrunableCache`] as well as [`SharedCache`].
pub fn open_shared_folder(
    url: &str,
    project_root: &Path,
    create: bool,
) -> Result<Option<FolderShare>, DdcError> {
    let url = url.trim();
    if url.is_empty() {
        return Ok(None);
    }
    let path = if let Some(rest) = url.strip_prefix("file://") {
        // `file:///abs` and `file://localhost/abs`; a relative path has no place in a file URL.
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        if !rest.starts_with('/') {
            return Err(DdcError::SharedUrl {
                url: url.into(),
                reason: "a file address is file:///absolute/path".into(),
            });
        }
        // `file:///C:/share` on Windows.
        let windows_drive = rest.as_bytes().get(2) == Some(&b':');
        PathBuf::from(if windows_drive { &rest[1..] } else { rest })
    } else if let Some((scheme, _)) = url.split_once("://") {
        return Err(DdcError::SharedUrl {
            url: url.into(),
            reason: format!(
                "{scheme} addresses are not opened here: this opener takes a folder every \
                 machine can reach (a path or file:///path), and euc_ddc_remote opens s3:// \
                 and http(s)://"
            ),
        });
    } else {
        project_root.join(url)
    };
    Ok(Some(FolderShare::open(&path, create)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-ddc-url-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn shared_url_forms() {
        let project = scratch("forms");
        assert!(open_shared("", &project, false).unwrap().is_none());
        assert!(open_shared("  ", &project, false).unwrap().is_none());

        // A relative path is under the project; a missing folder is an error for a reader and
        // made for a writer.
        let err = open_shared("share", &project, false).err().unwrap();
        assert!(err.to_string().contains("not there"), "{err}");
        let made = open_shared("share", &project, true).unwrap().unwrap();
        assert_eq!(made.describe(), project.join("share").display().to_string());

        let abs = project.join("share");
        let by_path = open_shared(abs.to_str().unwrap(), Path::new("/nowhere"), false)
            .unwrap()
            .unwrap();
        assert_eq!(by_path.describe(), made.describe());
        if cfg!(unix) {
            let by_url = open_shared(&format!("file://{}", abs.display()), &project, false)
                .unwrap()
                .unwrap();
            assert_eq!(by_url.describe(), made.describe());
        }

        for url in ["s3://bucket/ddc", "https://cache.example/ddc"] {
            let err = open_shared(url, &project, false).err().unwrap();
            assert!(
                matches!(err, DdcError::SharedUrl { .. })
                    && err.to_string().contains("euc_ddc_remote"),
                "{err}"
            );
        }
        assert!(open_shared("file://relative/path", &project, false).is_err());
        let _ = std::fs::remove_dir_all(project);
    }

    #[test]
    fn folder_share_round_trips_and_reports_a_missing_share() {
        let root = scratch("share");
        let share = FolderShare::open(&root, false).unwrap();
        let key = CacheKey::builder("t", 1).finish();
        assert_eq!(share.get(&key).unwrap(), None);
        assert!(!share.contains(&key).unwrap());
        share.put(&key, b"entry").unwrap();
        assert_eq!(
            share.get(&key).unwrap().as_deref(),
            Some(b"entry".as_slice())
        );
        assert!(share.contains(&key).unwrap());
        // A second put of the same key replaces it and leaves no temporary file behind.
        share.put(&key, b"entry2").unwrap();
        assert_eq!(
            share.get(&key).unwrap().as_deref(),
            Some(b"entry2".as_slice())
        );
        let shard = entry_path(&root.join("v1/entries"), &key);
        assert_eq!(
            std::fs::read_dir(shard.parent().unwrap()).unwrap().count(),
            1
        );

        std::fs::remove_dir_all(&root).unwrap();
        assert!(share.get(&key).is_err());
        assert!(share.contains(&key).is_err());
        assert!(share.put(&key, b"entry").is_err());
    }
}
