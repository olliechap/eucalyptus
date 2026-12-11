//! The blocking file primitives settings and saves need: well-known directories and atomic
//! replace. The async `PlatformFs` in the spec builds on these.
//!
//! A browser build (wasm32) has no file system: the same calls keep the files in the page's
//! IndexedDB once `open_web_storage` has loaded them into memory, which the client does before
//! a game starts, and in its local storage before that or where IndexedDB cannot open
//! (`storage_web.rs`), so settings and saves persist between visits and reads stay synchronous.
//!
//! What a save promises in a browser (PLAT-27): `write_atomic` returns once the copy in memory
//! holds the data, and its IndexedDB transaction commits afterwards. The write is atomic (a
//! transaction applies whole or not at all) and survives a reload once its transaction
//! completes. If the page is hidden first (`pagehide`: a reload, a navigation, a closed tab),
//! the files still in flight go into local storage synchronously, as far as it has room, and the
//! next start moves them into IndexedDB. A tab or browser that crashes before the transaction
//! completes keeps the previous save.
//!
//! One window is left open (PLAT-34): a journal entry is removed when a transaction as new as
//! it completes, which the page learns in that transaction's `complete` event. If a page that
//! was hidden (its in-flight saves journaled) is shown again, saves the same file again, and the
//! browser crashes after that newer transaction commits but before its `complete` event runs,
//! the next start reads the older journal entry over the newer value. The save that comes back
//! is the one before the last. A generation stored with each value would close it; that is not
//! built.
//!
//! IndexedDB that does not open within a bound, is blocked by another tab, or closes under the
//! game (another tab's upgrade, or the browser) never stops the game: it starts, or goes on,
//! with local storage, and the next start moves those entries in.

#[cfg(not(target_arch = "wasm32"))]
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::PlatformError;

#[cfg(target_arch = "wasm32")]
#[path = "storage_web.rs"]
mod web;
// The browser build's files in memory: pure Rust, so its tests run natively.
#[cfg(any(test, target_arch = "wasm32"))]
#[path = "storage_web_files.rs"]
mod web_files;
#[cfg(target_arch = "wasm32")]
use web::load_or_quarantine_capped;
#[cfg(target_arch = "wasm32")]
pub use web::{known_dir, open_web_storage, read_file, write_atomic, WebStorage};

/// A well-known per-user directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnownDir {
    /// Save games and profile settings.
    Saves,
    Screenshots,
    /// Rebuildable data: shader caches, probe results.
    Cache,
    /// Machine settings.
    Config,
    Logs,
    Temp,
}

#[cfg(not(target_arch = "wasm32"))]
/// The directory `dir` for application `app`, by OS convention: XDG on Linux, Known Folders
/// on Windows (through `APPDATA` and `LOCALAPPDATA`), `~/Library` on macOS. The directory is
/// not created.
pub fn known_dir(app: &str, dir: KnownDir) -> Result<PathBuf, PlatformError> {
    let env = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if dir == KnownDir::Temp {
        return Ok(std::env::temp_dir().join(app));
    }
    let missing = || PlatformError::Unsupported("no home directory for well-known folders");
    if cfg!(windows) {
        let roaming = env("APPDATA").ok_or_else(missing)?;
        let local = env("LOCALAPPDATA").unwrap_or_else(|| roaming.clone());
        return Ok(match dir {
            KnownDir::Saves => roaming.join(app).join("Saves"),
            KnownDir::Config => roaming.join(app).join("Config"),
            KnownDir::Screenshots => roaming.join(app).join("Screenshots"),
            KnownDir::Cache => local.join(app).join("Cache"),
            KnownDir::Logs => local.join(app).join("Logs"),
            KnownDir::Temp => unreachable_temp(app),
        });
    }
    let home = env("HOME").ok_or_else(missing)?;
    if cfg!(target_os = "macos") {
        let library = home.join("Library");
        return Ok(match dir {
            KnownDir::Saves => library.join("Application Support").join(app).join("Saves"),
            KnownDir::Config => library.join("Application Support").join(app).join("Config"),
            KnownDir::Screenshots => library
                .join("Application Support")
                .join(app)
                .join("Screenshots"),
            KnownDir::Cache => library.join("Caches").join(app),
            KnownDir::Logs => library.join("Logs").join(app),
            KnownDir::Temp => unreachable_temp(app),
        });
    }
    let data = env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local").join("share"));
    let config = env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    let cache = env("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let state = env("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local").join("state"));
    Ok(match dir {
        KnownDir::Saves => data.join(app).join("saves"),
        KnownDir::Screenshots => data.join(app).join("screenshots"),
        KnownDir::Config => config.join(app),
        KnownDir::Cache => cache.join(app),
        KnownDir::Logs => state.join(app).join("logs"),
        KnownDir::Temp => unreachable_temp(app),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn unreachable_temp(app: &str) -> PathBuf {
    std::env::temp_dir().join(app)
}

#[cfg(not(target_arch = "wasm32"))]
/// Reads a whole file.
pub fn read_file(path: &Path) -> Result<Vec<u8>, PlatformError> {
    fs::read(path).map_err(|err| PlatformError::io(path, err))
}

#[cfg(not(target_arch = "wasm32"))]
/// Replaces `path` with `data` so a crash leaves either the old file or the new one: write a
/// temporary file beside it, flush it to disk, rename it over the target, then sync the
/// directory. Creates the parent directory.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), PlatformError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|err| PlatformError::io(parent, err))?;
    let name = path
        .file_name()
        .ok_or(PlatformError::Unsupported("write_atomic needs a file name"))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".tmp{}", std::process::id()));
    let tmp = parent.join(tmp_name);
    let result = (|| {
        let mut file = fs::File::create(&tmp).map_err(|err| PlatformError::io(&tmp, err))?;
        file.write_all(data)
            .map_err(|err| PlatformError::io(&tmp, err))?;
        file.sync_all()
            .map_err(|err| PlatformError::io(&tmp, err))?;
        drop(file);
        fs::rename(&tmp, path).map_err(|err| PlatformError::io(path, err))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return result;
    }
    // Make the rename durable. Not every OS lets a directory be opened for sync.
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// What [`load_or_quarantine`] found.
#[derive(Clone, Debug, PartialEq)]
pub enum Loaded<T> {
    /// The file read and parsed.
    Read(T),
    /// There is no file: a first run.
    Missing,
    /// The file did not parse, or is larger than [`MAX_SAVE_BYTES`] and was not read (PLAT-23).
    /// It was renamed to `moved_to` (the same name with `.bad` added, replacing an older one) so
    /// the next save does not overwrite it, and `reason` is the parse error or the size limit.
    Quarantined { reason: String, moved_to: PathBuf },
}

impl<T> Loaded<T> {
    /// The parsed value, or `fallback()` for a missing or quarantined file.
    pub fn or_else(self, fallback: impl FnOnce() -> T) -> T {
        match self {
            Loaded::Read(v) => v,
            _ => fallback(),
        }
    }
}

/// The largest save [`load_or_quarantine`] reads: 16 MiB. A profile or settings file is a few
/// KiB, so a larger file is damaged or not a save, and is set aside unread (PLAT-23).
pub const MAX_SAVE_BYTES: u64 = 16 << 20;

/// Reads a small save (a profile, a settings file) written with [`write_atomic`] and parses it
/// with `parse`, setting aside a file that does not parse instead of failing (PLAT-14): a
/// player whose save broke starts fresh and the broken file stays for a bug report. A file over
/// [`MAX_SAVE_BYTES`] is set aside the same way without being read whole (PLAT-23). Read and
/// rename errors other than a missing file are returned. The format and its version field are
/// the caller's: with RON, `parse` is `|b| ron::de::from_bytes::<Profile>(b)`.
pub fn load_or_quarantine<T, E: std::fmt::Display>(
    path: &Path,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<Loaded<T>, PlatformError> {
    load_or_quarantine_capped(path, MAX_SAVE_BYTES, parse)
}

#[cfg(not(target_arch = "wasm32"))]
fn load_or_quarantine_capped<T, E: std::fmt::Display>(
    path: &Path,
    max_bytes: u64,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<Loaded<T>, PlatformError> {
    use std::io::Read;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(err) => return Err(PlatformError::io(path, err)),
    };
    // Read at most one byte past the cap: the length in the metadata can change under us, and a
    // non-regular file has none, so the read itself is what is bounded.
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| PlatformError::io(path, err))?;
    let reason = if bytes.len() as u64 > max_bytes {
        Some(format!("the save is larger than {max_bytes} bytes"))
    } else {
        match parse(&bytes) {
            Ok(v) => return Ok(Loaded::Read(v)),
            Err(err) => Some(err.to_string()),
        }
    };
    drop(bytes);
    let mut bad = path.as_os_str().to_os_string();
    bad.push(".bad");
    let bad = PathBuf::from(bad);
    fs::rename(path, &bad).map_err(|e| PlatformError::io(path, e))?;
    Ok(Loaded::Quarantined {
        reason: reason.unwrap_or_default(),
        moved_to: bad,
    })
}

// The native file store's tests; the browser's store is tested in `web_files`.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc_platform_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn atomic_replace_leaves_no_temp_files() {
        let dir = scratch("atomic");
        let path = dir.join("nested").join("profile.ron");
        write_atomic(&path, b"first").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(read_file(&path).unwrap(), b"second");
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(matches!(
            read_file(&dir.join("missing")),
            Err(PlatformError::Io { .. })
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_does_not_parse_is_set_aside() {
        let dir = scratch("quarantine");
        let path = dir.join("profile.ron");
        let parse = |b: &[u8]| -> Result<u32, String> {
            std::str::from_utf8(b)
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(|| "not a number".to_string())
        };
        assert_eq!(load_or_quarantine(&path, parse).unwrap(), Loaded::Missing);
        write_atomic(&path, b"42").unwrap();
        assert_eq!(load_or_quarantine(&path, parse).unwrap(), Loaded::Read(42));
        write_atomic(&path, b"torn wr").unwrap();
        let bad = dir.join("profile.ron.bad");
        assert_eq!(
            load_or_quarantine(&path, parse).unwrap(),
            Loaded::Quarantined {
                reason: "not a number".into(),
                moved_to: bad.clone(),
            }
        );
        assert!(!path.exists());
        assert_eq!(read_file(&bad).unwrap(), b"torn wr");
        // A second broken save replaces the older `.bad`.
        write_atomic(&path, b"again").unwrap();
        let again = load_or_quarantine(&path, parse).unwrap();
        assert_eq!(again.or_else(|| 7), 7);
        assert_eq!(read_file(&bad).unwrap(), b"again");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_oversized_save_is_set_aside_unread() {
        let dir = scratch("oversize");
        let path = dir.join("profile.ron");
        let parsed = std::cell::Cell::new(false);
        let parse = |_: &[u8]| -> Result<u32, String> {
            parsed.set(true);
            Ok(1)
        };
        write_atomic(&path, &[b'7'; 65]).unwrap();
        let got = load_or_quarantine_capped(&path, 64, parse).unwrap();
        let bad = dir.join("profile.ron.bad");
        assert_eq!(
            got,
            Loaded::Quarantined {
                reason: "the save is larger than 64 bytes".into(),
                moved_to: bad.clone(),
            }
        );
        assert!(!parsed.get(), "an oversized save must not reach the parser");
        assert_eq!(read_file(&bad).unwrap().len(), 65);
        // Exactly at the cap still reads.
        write_atomic(&path, &[b'7'; 64]).unwrap();
        assert_eq!(
            load_or_quarantine_capped(&path, 64, parse).unwrap(),
            Loaded::Read(1)
        );
        assert_eq!(MAX_SAVE_BYTES, 16 * 1024 * 1024);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn known_dirs_sit_under_the_app_name() {
        if let Ok(saves) = known_dir("eucalyptus-test", KnownDir::Saves) {
            assert!(saves.to_string_lossy().contains("eucalyptus-test"));
            assert_ne!(
                saves,
                known_dir("eucalyptus-test", KnownDir::Cache).unwrap()
            );
        }
        assert!(known_dir("x", KnownDir::Temp)
            .unwrap()
            .starts_with(std::env::temp_dir()));
    }
}
