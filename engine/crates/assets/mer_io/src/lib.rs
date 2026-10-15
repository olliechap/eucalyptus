//! Virtual file system, async reads, uncompressed packages, residency, and read priority.
//!
//! Compression is still to do. zstd and the DirectStorage SDK are not dependencies here.
//! Their licences are not chosen.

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
    #[error("residency budget exceeded")]
    OverBudget,
    #[error("package: {0}")]
    Package(String),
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

pub struct PendingRead {
    handle: Option<std::thread::JoinHandle<Result<Vec<u8>, IoError>>>,
}

impl PendingRead {
    pub fn wait(mut self) -> Result<Vec<u8>, IoError> {
        match self.handle.take() {
            Some(handle) => handle.join().unwrap_or_else(|_| {
                Err(IoError::Read {
                    path: "async".into(),
                    message: "worker panicked".into(),
                })
            }),
            None => Err(IoError::NotFound("async".into())),
        }
    }
}

/// Higher priority first. Equal priorities keep their original order.
pub fn order_reads(requests: &[(i32, &str)]) -> Vec<String> {
    let mut indexed: Vec<(usize, i32, &str)> = requests
        .iter()
        .enumerate()
        .map(|(index, (priority, path))| (index, *priority, *path))
        .collect();
    indexed.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    indexed
        .into_iter()
        .map(|(_, _, path)| path.to_string())
        .collect()
}

pub fn read_async(vfs: std::sync::Arc<Vfs>, path: impl Into<String>) -> PendingRead {
    let path = path.into();
    let handle = std::thread::spawn(move || vfs.read(&path));
    PendingRead {
        handle: Some(handle),
    }
}

pub fn pack_mpak(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::from(b"MPAK");
    out.extend((files.len() as u32).to_le_bytes());
    for (name, bytes) in files {
        let name = name.as_bytes();
        out.extend((name.len() as u32).to_le_bytes());
        out.extend(name);
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(*bytes);
    }
    out
}

pub fn unpack_mpak(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, IoError> {
    if bytes.len() < 8 || &bytes[..4] != b"MPAK" {
        return Err(IoError::Package("bad header".into()));
    }
    let count = u32::from_le_bytes(bytes[4..8].try_into().expect("4")) as usize;
    let mut at = 8;
    // Each entry takes at least eight bytes, so an untrusted count cannot over-allocate.
    let mut files = Vec::with_capacity(count.min((bytes.len() - at) / 8));
    for _ in 0..count {
        let name_len = read_u32(bytes, &mut at)?;
        let name = read_slice(bytes, &mut at, name_len as usize)?;
        let name =
            String::from_utf8(name.to_vec()).map_err(|err| IoError::Package(err.to_string()))?;
        let data_len = read_u32(bytes, &mut at)?;
        let data = read_slice(bytes, &mut at, data_len as usize)?.to_vec();
        files.push((name, data));
    }
    Ok(files)
}

fn read_u32(bytes: &[u8], at: &mut usize) -> Result<u32, IoError> {
    let slice = read_slice(bytes, at, 4)?;
    Ok(u32::from_le_bytes(slice.try_into().expect("4")))
}

fn read_slice<'a>(bytes: &'a [u8], at: &mut usize, len: usize) -> Result<&'a [u8], IoError> {
    let end = at
        .checked_add(len)
        .ok_or_else(|| IoError::Package("overflow".into()))?;
    let slice = bytes
        .get(*at..end)
        .ok_or_else(|| IoError::Package("truncated".into()))?;
    *at = end;
    Ok(slice)
}

#[derive(Clone, Debug)]
pub struct Residency {
    budget: u64,
    used: u64,
}

impl Residency {
    pub fn new(budget: u64) -> Self {
        Self { budget, used: 0 }
    }

    pub fn try_charge(&mut self, bytes: u64) -> Result<(), IoError> {
        if self.used.saturating_add(bytes) > self.budget {
            return Err(IoError::OverBudget);
        }
        self.used += bytes;
        Ok(())
    }

    pub fn release(&mut self, bytes: u64) {
        self.used = self.used.saturating_sub(bytes);
    }

    pub fn used(&self) -> u64 {
        self.used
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
    fn a_hostile_package_count_errors_without_allocating() {
        let mut bytes = b"MPAK".to_vec();
        bytes.extend(u32::MAX.to_le_bytes());
        assert!(unpack_mpak(&bytes).is_err());
    }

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

    #[test]
    fn async_read_package_and_residency() {
        let vfs = std::sync::Arc::new(Vfs::new());
        let mount = MemoryMount::new("boot");
        mount.insert("a.bin", b"abc");
        vfs.mount(Box::new(mount), 1);
        let pending = read_async(std::sync::Arc::clone(&vfs), "a.bin");
        assert_eq!(pending.wait().unwrap(), b"abc");
        let packed = pack_mpak(&[("a.bin", b"abc")]);
        assert_eq!(
            unpack_mpak(&packed).unwrap(),
            vec![("a.bin".into(), b"abc".to_vec())]
        );
        let mut residency = Residency::new(4);
        residency.try_charge(4).unwrap();
        assert_eq!(residency.try_charge(1), Err(IoError::OverBudget));
        residency.release(4);
        assert_eq!(residency.used(), 0);
        assert_eq!(
            order_reads(&[(1, "low"), (5, "first"), (5, "second"), (0, "last")]),
            vec![
                "first".to_string(),
                "second".to_string(),
                "low".to_string(),
                "last".to_string()
            ]
        );
    }
}
