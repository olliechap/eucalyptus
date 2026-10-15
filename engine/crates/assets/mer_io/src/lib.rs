//! Phase 1 slice of `mer_io`: a virtual file system with synchronous reads.
//!
//! Async streaming, packages, and compression are still to do. zstd and the
//! DirectStorage SDK are not dependencies here.

#![forbid(unsafe_code)]

use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MountId(u32);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum IoError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("path escapes its mount: {0}")]
    EscapesMount(String),
    #[error("read {path}: {message}")]
    Read { path: String, message: String },
}

/// A source of files. The first mount that has `path` wins, highest priority first.
pub trait MountSource: Send + Sync {
    fn name(&self) -> &str;
    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>>;
}

/// Loose files under a directory. Paths are relative to that directory.
pub struct DirMount {
    name: String,
    root: PathBuf,
}

impl DirMount {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            name: root.display().to_string(),
            root,
        }
    }
}

impl MountSource for DirMount {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
        let Some(full) = join_under(&self.root, path) else {
            return Some(Err(IoError::EscapesMount(path.to_string())));
        };
        if !full.is_file() {
            return None;
        }
        Some(std::fs::read(&full).map_err(|err| IoError::Read {
            path: path.to_string(),
            message: err.to_string(),
        }))
    }
}

/// In-memory files, for tests and boot data that is already bytes.
#[derive(Default)]
pub struct MemoryMount {
    name: String,
    files: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
}

impl MemoryMount {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            files: Mutex::new(std::collections::BTreeMap::new()),
        }
    }

    pub fn insert(&self, path: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.files
            .lock()
            .expect("memory mount")
            .insert(path.into(), bytes.into());
    }
}

impl MountSource for MemoryMount {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
        self.files
            .lock()
            .expect("memory mount")
            .get(path)
            .cloned()
            .map(Ok)
    }
}

struct Mount {
    id: MountId,
    priority: i32,
    source: Box<dyn MountSource>,
}

/// Mount stack. [`Vfs::read`] is synchronous, which is the Phase 1 boot path.
pub struct Vfs {
    mounts: Mutex<Vec<Mount>>,
}

impl Vfs {
    pub fn new() -> Self {
        Self {
            mounts: Mutex::new(Vec::new()),
        }
    }

    pub fn mount(&self, source: Box<dyn MountSource>, priority: i32) -> MountId {
        let mut mounts = self.mounts.lock().expect("vfs");
        let id = MountId(mounts.iter().map(|mount| mount.id.0).max().unwrap_or(0) + 1);
        mounts.push(Mount {
            id,
            priority,
            source,
        });
        mounts.sort_by(|a, b| b.priority.cmp(&a.priority).then(b.id.0.cmp(&a.id.0)));
        id
    }

    pub fn unmount(&self, id: MountId) -> bool {
        let mut mounts = self.mounts.lock().expect("vfs");
        let before = mounts.len();
        mounts.retain(|mount| mount.id != id);
        mounts.len() != before
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>, IoError> {
        let mounts = self.mounts.lock().expect("vfs");
        for mount in mounts.iter() {
            if let Some(result) = mount.source.read(path) {
                return result;
            }
        }
        Err(IoError::NotFound(path.to_string()))
    }
}

impl Default for Vfs {
    fn default() -> Self {
        Self::new()
    }
}

fn join_under(root: &Path, path: &str) -> Option<PathBuf> {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return None;
    }
    let relative = Path::new(path);
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(root.join(relative))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn higher_priority_mount_wins_and_read_is_synchronous() {
        let vfs = Vfs::new();
        let low = MemoryMount::new("low");
        low.insert("boot.ron", b"low");
        let high = MemoryMount::new("high");
        high.insert("boot.ron", b"high");
        vfs.mount(Box::new(low), 0);
        vfs.mount(Box::new(high), 10);
        assert_eq!(vfs.read("boot.ron").unwrap(), b"high");
        assert_eq!(
            vfs.read("missing.ron"),
            Err(IoError::NotFound("missing.ron".into()))
        );
    }

    #[test]
    fn dir_mount_reads_a_file_and_rejects_parent_segments() {
        let dir = std::env::temp_dir().join(format!("mer-io-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("note.txt"), b"hello").unwrap();
        let vfs = Vfs::new();
        let id = vfs.mount(Box::new(DirMount::new(&dir)), 1);
        assert_eq!(vfs.read("note.txt").unwrap(), b"hello");
        assert_eq!(
            vfs.read("../note.txt"),
            Err(IoError::EscapesMount("../note.txt".into()))
        );
        assert!(vfs.unmount(id));
        assert!(vfs.read("note.txt").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
