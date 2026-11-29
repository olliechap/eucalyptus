//! The shared cache behind a local one: a trait, and the folder-share backend.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cache::{entry_path, write_entry, DdcError, DDC_LAYOUT_VERSION};
use crate::key::CacheKey;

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
        Ok(Self {
            root: root.to_path_buf(),
            entries: root.join(format!("v{DDC_LAYOUT_VERSION}")).join("entries"),
        })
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
            Ok(entry) => Ok(Some(entry)),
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
    Ok(Some(Arc::new(FolderShare::open(&path, create)?)))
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
