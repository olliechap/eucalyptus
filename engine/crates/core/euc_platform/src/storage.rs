//! The blocking file primitives settings and saves need: well-known directories and atomic
//! replace. The async `PlatformFs` in the spec builds on these.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::PlatformError;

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

fn unreachable_temp(app: &str) -> PathBuf {
    std::env::temp_dir().join(app)
}

/// Reads a whole file.
pub fn read_file(path: &Path) -> Result<Vec<u8>, PlatformError> {
    fs::read(path).map_err(|err| PlatformError::io(path, err))
}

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
    /// The file did not parse. It was renamed to `moved_to` (the same name with `.bad` added,
    /// replacing an older one) so the next save does not overwrite it, and `reason` is the
    /// parse error.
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

/// Reads a small save (a profile, a settings file) written with [`write_atomic`] and parses it
/// with `parse`, setting aside a file that does not parse instead of failing (PLAT-14): a
/// player whose save broke starts fresh and the broken file stays for a bug report. Read and
/// rename errors other than a missing file are returned. The format and its version field are
/// the caller's: with RON, `parse` is `|b| ron::de::from_bytes::<Profile>(b)`.
pub fn load_or_quarantine<T, E: std::fmt::Display>(
    path: &Path,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<Loaded<T>, PlatformError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(err) => return Err(PlatformError::io(path, err)),
    };
    match parse(&bytes) {
        Ok(v) => Ok(Loaded::Read(v)),
        Err(err) => {
            let mut bad = path.as_os_str().to_os_string();
            bad.push(".bad");
            let bad = PathBuf::from(bad);
            fs::rename(path, &bad).map_err(|e| PlatformError::io(path, e))?;
            Ok(Loaded::Quarantined {
                reason: err.to_string(),
                moved_to: bad,
            })
        }
    }
}

#[cfg(test)]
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
