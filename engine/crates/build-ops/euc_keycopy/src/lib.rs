//! `euc_keycopy`: the key copier a container's init step runs (PKG-16).
//!
//! A Kubernetes Secret volume holds a key readable by the pod; the server's `read_key_file`
//! wants it in a 0600 file it owns. The copier is the one step between: it copies each source
//! file to a new target file with mode 0600, owned by whoever runs it (the image's 65532), and
//! does nothing else. It has no shell, reads no `PATH`, looks up no user or group, and takes no
//! option: [`copy_key`] once per pair of paths, from `euc-keycopy SRC DST [SRC DST ...]`.
//!
//! The rules:
//!
//! - The target must not exist. It is created with `O_CREAT | O_EXCL | O_NOFOLLOW`, so an
//!   existing file, folder or symbolic link at the target is refused, never followed or
//!   replaced, and nothing is written through it.
//! - The source may be a symbolic link only within its own folder. A Secret volume's files are
//!   links into the volume's `..data` folder, so the source is resolved, and a source that
//!   resolves outside the folder it was named in is refused. The resolved file is opened with
//!   `O_NOFOLLOW | O_NONBLOCK` and must be a regular file (not a FIFO, device or folder) of at
//!   most [`MAX_KEY_BYTES`], checked on the opened handle.
//! - The target is written, set to 0600 on its handle (whatever the umask), and synced. A copy
//!   that fails after creating its target removes it.

#![forbid(unsafe_code)]

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// The largest source the copier reads: keys are tens of bytes, certificates a few kilobytes.
pub const MAX_KEY_BYTES: u64 = 64 * 1024;

/// The target's mode.
pub const KEY_MODE: u32 = 0o600;

/// Why a copy was refused or failed. The message names the path and never the file's bytes.
#[derive(Debug)]
pub enum CopyError {
    /// The source resolves outside the folder it was named in.
    SourceLeavesFolder(PathBuf),
    /// The source is not a regular file (a folder, FIFO, device or socket).
    SourceNotRegular(PathBuf),
    /// The source is larger than [`MAX_KEY_BYTES`].
    SourceTooLarge(PathBuf, u64),
    /// The target already exists (a file, folder or link).
    TargetExists(PathBuf),
    /// The target names no file (it ends in `..` or `/`, or is empty).
    TargetNotAFile(PathBuf),
    /// The operating system refused a step.
    Io(PathBuf, io::Error),
    /// This platform has no `O_NOFOLLOW`; the copier runs on unix only.
    Unsupported,
}

impl fmt::Display for CopyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceLeavesFolder(p) => write!(
                f,
                "{}: the source resolves outside its own folder",
                p.display()
            ),
            Self::SourceNotRegular(p) => {
                write!(f, "{}: the source is not a regular file", p.display())
            }
            Self::SourceTooLarge(p, len) => write!(
                f,
                "{}: the source is {len} bytes, more than {MAX_KEY_BYTES}",
                p.display()
            ),
            Self::TargetExists(p) => write!(
                f,
                "{}: the target exists (a file, folder or link); the copier never replaces one",
                p.display()
            ),
            Self::TargetNotAFile(p) => write!(f, "{}: the target names no file", p.display()),
            Self::Io(p, e) => write!(f, "{}: {e}", p.display()),
            Self::Unsupported => write!(f, "the key copier runs on unix only"),
        }
    }
}

impl std::error::Error for CopyError {}

/// Copies `source` to a new file `target` with mode 0600, by the rules in the crate docs.
pub fn copy_key(source: &Path, target: &Path) -> Result<(), CopyError> {
    let bytes = read_source(source)?;
    write_target(target, &bytes)
}

/// Copies each `(source, target)` pair in order and stops at the first error, after which the
/// targets already written stay (an init step that fails is restarted with a fresh volume).
pub fn copy_all(pairs: &[(PathBuf, PathBuf)]) -> Result<(), CopyError> {
    for (source, target) in pairs {
        copy_key(source, target)?;
    }
    Ok(())
}

/// The pairs of an argument list `SRC DST [SRC DST ...]`, or why the list is not one.
pub fn pairs(args: &[String]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if args.is_empty() || !args.len().is_multiple_of(2) {
        return Err("usage: euc-keycopy SRC DST [SRC DST ...]".into());
    }
    Ok(args
        .chunks(2)
        .map(|pair| (PathBuf::from(&pair[0]), PathBuf::from(&pair[1])))
        .collect())
}

fn read_source(source: &Path) -> Result<Vec<u8>, CopyError> {
    let io = |e: io::Error| CopyError::Io(source.to_path_buf(), e);
    let folder = match source.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let folder = folder.canonicalize().map_err(io)?;
    let resolved = source.canonicalize().map_err(io)?;
    if !resolved.starts_with(&folder) {
        return Err(CopyError::SourceLeavesFolder(source.to_path_buf()));
    }
    let file = open_no_follow(&resolved, OpenOptions::new().read(true)).map_err(|e| {
        if is_loop(&e) {
            CopyError::SourceNotRegular(source.to_path_buf())
        } else {
            io(e)
        }
    })?;
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() {
        return Err(CopyError::SourceNotRegular(source.to_path_buf()));
    }
    if meta.len() > MAX_KEY_BYTES {
        return Err(CopyError::SourceTooLarge(source.to_path_buf(), meta.len()));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_KEY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > MAX_KEY_BYTES {
        return Err(CopyError::SourceTooLarge(
            source.to_path_buf(),
            bytes.len() as u64,
        ));
    }
    Ok(bytes)
}

fn write_target(target: &Path, bytes: &[u8]) -> Result<(), CopyError> {
    if target.file_name().is_none() || target.as_os_str().to_string_lossy().ends_with('/') {
        return Err(CopyError::TargetNotAFile(target.to_path_buf()));
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    set_mode(&mut options);
    let mut file = open_no_follow(target, &mut options).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists || is_loop(&e) {
            CopyError::TargetExists(target.to_path_buf())
        } else {
            CopyError::Io(target.to_path_buf(), e)
        }
    })?;
    let written = (|| {
        restrict(&file)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(e) = written {
        drop(file);
        let _ = fs::remove_file(target);
        return Err(CopyError::Io(target.to_path_buf(), e));
    }
    Ok(())
}

#[cfg(unix)]
fn open_no_follow(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    options
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

#[cfg(not(unix))]
fn open_no_follow(_: &Path, _: &mut OpenOptions) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        CopyError::Unsupported,
    ))
}

#[cfg(unix)]
fn set_mode(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(KEY_MODE);
}

#[cfg(not(unix))]
fn set_mode(_: &mut OpenOptions) {}

/// 0600 on the handle, whatever the umask took away or left.
#[cfg(unix)]
fn restrict(file: &File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(KEY_MODE))
}

#[cfg(not(unix))]
fn restrict(_: &File) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn is_loop(e: &io::Error) -> bool {
    e.raw_os_error() == Some(libc::ELOOP)
}

#[cfg(not(unix))]
fn is_loop(_: &io::Error) -> bool {
    false
}
