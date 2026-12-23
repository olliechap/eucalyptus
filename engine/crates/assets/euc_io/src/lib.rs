//! IO and streaming: the mount stack, the IO service, `.mpak` packages and residency.
//!
//! - [`Vfs`] resolves paths and asset ids through mounts in priority order ([`priority`]):
//!   patch and DLC packages over base packages over loose development files.
//! - [`Io`] serves [`IoRequest`]s on its own IO threads with five priority levels, deadlines,
//!   promotion and aging, a reserve for `Critical` reads and a cap on unclaimed bytes. A browser
//!   build has no threads: there [`Io`] serves reads inline on the caller's thread
//!   ([`Io::inline`]).
//! - [`package`] writes `.mpak` v2 packages and reads v1 and v2; [`PackageMount`] mounts one.
//!   [`sign_package`] signs one with ed25519 and [`Vfs::mount_package_verified`] (or
//!   [`Vfs::mount_package_bytes_verified`], for one in memory) mounts it only when the signature,
//!   every block and the Merkle root check.
//! - [`ResidencyManager`] keeps each [`StreamCategory`] within its budget and reports use.
//!
//! Compression is still to do: zstd and the DirectStorage SDK are not dependencies, and their
//! licences are not chosen, so packages hold raw blocks.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

use euc_asset_db::AssetId;
use thiserror::Error;

#[cfg(feature = "tools")]
mod agent_surface;
mod file_reads;
mod overlay;
pub mod package;
pub mod ranged;
mod residency;
mod sched;
mod settings;
mod signing;
mod sim;
pub mod streaming;

#[cfg(feature = "tools")]
pub use agent_surface::{attach_session_io, IoSurface, SessionIo};
pub use euc_platform::{ReadBackendChoice, ReadBackendKind};
pub use file_reads::FileReads;
pub use overlay::{IoOverlay, OverlayCategory};
pub use package::{
    PackageAsset, PackageCheck, PackageDigest, PackageReader, PackageSummary, PackageWriter,
    StoredBlocks, StoredRead, VerifyMode,
};
pub use residency::{
    distance_need, CategoryUsage, Eviction, ResidencyManager, ResidencyReport, ResidentInfo,
    StreamCategory,
};
pub use sched::{
    Deadline, DeadlineMiss, Io, IoConfig, IoPriority, IoRequest, IoSource, IoStats, LoadingScope,
    RequestHandle, RequestStatus, RECENT_MISSES,
};
pub use settings::{IoSettings, AUTO_QUEUE_DEPTH};
pub use signing::{
    sign_package, verify_package_signature, PackageSigner, SigningKeyRef, VerifyingKey,
    SIGNATURE_DOMAIN,
};
pub use sim::{ReadBackend, SimClock, SimStats, SimulatedBackend, SimulatedDevice, VfsBackend};
pub use streaming::{
    LevelEvent, LevelStreamer, StreamSettings, StreamSource, StreamView, StreamedAsset,
};

/// Mount priorities from the spec's mount stack. Higher wins.
pub mod priority {
    pub const PATCH: i32 = 100;
    pub const DLC: i32 = 90;
    pub const MOD: i32 = 70;
    pub const BASE: i32 = 50;
    /// Loose cooked files and the derived-data cache, in development.
    pub const DEV_LOOSE: i32 = 20;
    pub const COOK_ON_DEMAND: i32 = 10;
    pub const TEST: i32 = 0;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MountId(u32);

impl MountId {
    pub fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum IoError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("asset {0} not found in any mount")]
    AssetNotFound(AssetId),
    #[error("path escapes its mount: {0}")]
    EscapesMount(String),
    #[error("read {path}: {message}")]
    Read { path: String, message: String },
    #[error("residency budget exceeded")]
    OverBudget,
    #[error("package: {0}")]
    Package(String),
    #[error("integrity check failed for block {block} of {package}")]
    Corrupt { package: String, block: u32 },
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("cancelled")]
    Cancelled,
    #[error("timed out")]
    Timeout,
    /// The bytes are being fetched (IO-17): the read completes once they are in, on a later
    /// frame ([`Io::pump`]). A synchronous read gets this instead of waiting.
    #[error("{package}: {bytes} bytes are still being fetched")]
    Pending { package: String, bytes: u64 },
    /// The package is not the one the page pins (IO-24): another release of it, validly made,
    /// was served in its place.
    #[error(
        "`{package}` is not the package this build expects: it has digest `{found}` (build `{build_id:032x}`), the page pins `{expected}`; the server is serving another release of it (a rollback, or a deploy in progress)"
    )]
    WrongPackage {
        package: String,
        expected: String,
        found: String,
        build_id: u128,
    },
    /// The package is not one this game's content key vouches for (IO-37). `package` is what
    /// was opened and `key` the key's id ([`VerifyingKey::id`]).
    #[error("`{package}` is not signed with this game's content key {key}: {why}")]
    Untrusted {
        package: String,
        key: String,
        why: SignatureFault,
    },
}

/// Why a package is refused under a content key ([`IoError::Untrusted`], IO-37).
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum SignatureFault {
    #[error("the package is not signed")]
    NotSigned,
    /// Without the block hash table no block can be checked against the signature (IO-25).
    #[error("the package has no block hash table: re-cook it")]
    NoBlockHashes,
    #[error(
        "its signature does not match: it was signed with another key, or its header or tables changed"
    )]
    Mismatch,
    /// A folder has nothing to sign.
    #[error("it is a content folder, and this build loads only its signed package")]
    Folder,
}

/// What a mount is, for listings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountKind {
    Package,
    Loose,
    Memory,
    Mod,
    Custom,
}

/// A source of files and assets. The first mount that has a path or an asset wins, highest
/// priority first.
pub trait MountSource: Send + Sync {
    fn name(&self) -> &str;
    /// The bytes at `path`, `None` when this mount does not have it.
    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>>;
    /// True when this mount answers for `id`.
    fn contains_asset(&self, _id: AssetId) -> bool {
        false
    }
    /// One level of an asset, `None` when this mount does not have it.
    fn read_asset(&self, _id: AssetId, _level: u8) -> Option<Result<Vec<u8>, IoError>> {
        None
    }
    /// A byte range of level 0. The default reads the level and slices it.
    fn read_asset_range(
        &self,
        id: AssetId,
        offset: u64,
        len: u64,
    ) -> Option<Result<Vec<u8>, IoError>> {
        Some(self.read_asset(id, 0)?.and_then(|bytes| {
            let end = offset
                .checked_add(len)
                .filter(|end| *end <= bytes.len() as u64)
                .ok_or_else(|| IoError::Package(format!("range past the end of {id}")))?;
            Ok(bytes[offset as usize..end as usize].to_vec())
        }))
    }
    fn kind(&self) -> MountKind {
        MountKind::Custom
    }
    /// `source` before decoding. The default calls the matching read and returns `Ready`.
    fn read_stored(&self, source: &IoSource) -> Option<Result<StoredRead, IoError>> {
        let read = match source {
            IoSource::Asset { id, level } => self.read_asset(*id, *level),
            IoSource::AssetRange { id, offset, len } => self.read_asset_range(*id, *offset, *len),
            IoSource::Path { path, offset, len } => self
                .read(path)
                .map(|read| read.map(|bytes| cut_path(bytes, *offset, *len))),
        };
        read.map(|read| read.map(StoredRead::Ready))
    }
    /// The stored and decoded bytes `source` takes, from the mount's checked tables, when known.
    fn stored_sizes(&self, _source: &IoSource) -> Option<(u64, u64)> {
        None
    }
    /// The decoded size of each level of `id`, coarsest (level 0) first, when this mount has
    /// the asset and knows its levels (IO-06). The default knows none.
    fn asset_levels(&self, _id: AssetId) -> Option<Vec<u64>> {
        None
    }
    /// What a mount read over HTTP has fetched (IO-17); `None` for any other mount.
    fn fetch_stats(&self) -> Option<ranged::RangedStats> {
        None
    }
    /// Ends a frame for a mount read over HTTP ([`ranged::RangedBytes::end_frame`], IO-21).
    fn end_fetch_frame(&self) {}
}

impl<T: MountSource + ?Sized> MountSource for Arc<T> {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
        (**self).read(path)
    }
    fn contains_asset(&self, id: AssetId) -> bool {
        (**self).contains_asset(id)
    }
    fn read_asset(&self, id: AssetId, level: u8) -> Option<Result<Vec<u8>, IoError>> {
        (**self).read_asset(id, level)
    }
    fn read_asset_range(
        &self,
        id: AssetId,
        offset: u64,
        len: u64,
    ) -> Option<Result<Vec<u8>, IoError>> {
        (**self).read_asset_range(id, offset, len)
    }
    fn read_stored(&self, source: &IoSource) -> Option<Result<StoredRead, IoError>> {
        (**self).read_stored(source)
    }
    fn stored_sizes(&self, source: &IoSource) -> Option<(u64, u64)> {
        (**self).stored_sizes(source)
    }
    fn asset_levels(&self, id: AssetId) -> Option<Vec<u64>> {
        (**self).asset_levels(id)
    }
    fn kind(&self) -> MountKind {
        (**self).kind()
    }
    fn fetch_stats(&self) -> Option<ranged::RangedStats> {
        (**self).fetch_stats()
    }
    fn end_fetch_frame(&self) {
        (**self).end_fetch_frame()
    }
}

/// The part of a path read a request asked for: `len` bytes from `offset`, clamped to the file.
pub(crate) fn cut_path(bytes: Vec<u8>, offset: u64, len: Option<u64>) -> Vec<u8> {
    let start = offset.min(bytes.len() as u64) as usize;
    let end = match len {
        Some(len) => offset.saturating_add(len).min(bytes.len() as u64) as usize,
        None => bytes.len(),
    };
    if start == 0 && end == bytes.len() {
        bytes
    } else {
        bytes[start.min(end)..end].to_vec()
    }
}

/// `[offset, offset + len)` of a `size`-byte file, clamped to it, as `(offset, len)`.
fn clamp_range(size: u64, offset: u64, len: Option<u64>) -> (u64, u64) {
    let start = offset.min(size);
    let end = len.map_or(size, |len| offset.saturating_add(len).min(size));
    (start, end.saturating_sub(start))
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

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl MountSource for DirMount {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
        let full = match file_under(&self.root, path) {
            Ok(Some(full)) => full,
            Ok(None) => return None,
            Err(err) => return Some(Err(err)),
        };
        Some(std::fs::read(&full).map_err(|err| IoError::Read {
            path: path.to_string(),
            message: err.to_string(),
        }))
    }

    /// A path range reads only its bytes from the file, so a bounded read of a huge file reads
    /// no more than its bound (APIPE-36). A loose mount has no assets.
    fn read_stored(&self, source: &IoSource) -> Option<Result<StoredRead, IoError>> {
        let IoSource::Path { path, offset, len } = source else {
            return None;
        };
        let Some(len) = len else {
            return self
                .read(path)
                .map(|read| read.map(|bytes| StoredRead::Ready(cut_path(bytes, *offset, None))));
        };
        let full = match file_under(&self.root, path) {
            Ok(Some(full)) => full,
            Ok(None) => return None,
            Err(err) => return Some(Err(err)),
        };
        Some(
            read_file_range(&full, *offset, *len)
                .map(StoredRead::Ready)
                .map_err(|err| IoError::Read {
                    path: path.to_string(),
                    message: err.to_string(),
                }),
        )
    }

    fn kind(&self) -> MountKind {
        MountKind::Loose
    }
}

/// At most `len` bytes of the file at `full` from `offset`; fewer where the file ends first.
fn read_file_range(full: &Path, offset: u64, len: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(full)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(len).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// In-memory files and assets, for tests and boot data that is already bytes.
#[derive(Default)]
pub struct MemoryMount {
    name: String,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    assets: Mutex<BTreeMap<(AssetId, u8), Vec<u8>>>,
}

impl MemoryMount {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn insert(&self, path: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.files
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(path.into(), bytes.into());
    }

    pub fn insert_asset(&self, id: AssetId, level: u8, bytes: impl Into<Vec<u8>>) {
        self.assets
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert((id, level), bytes.into());
    }
}

impl MountSource for MemoryMount {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
        self.files
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(path)
            .cloned()
            .map(Ok)
    }

    fn contains_asset(&self, id: AssetId) -> bool {
        self.assets
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .range((id, 0)..=(id, u8::MAX))
            .next()
            .is_some()
    }

    fn read_asset(&self, id: AssetId, level: u8) -> Option<Result<Vec<u8>, IoError>> {
        self.assets
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&(id, level))
            .cloned()
            .map(Ok)
    }

    /// The levels inserted for `id`, when they run from 0 without a gap.
    fn asset_levels(&self, id: AssetId) -> Option<Vec<u64>> {
        let assets = self
            .assets
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut out = Vec::new();
        for ((_, level), bytes) in assets.range((id, 0)..=(id, u8::MAX)) {
            if usize::from(*level) != out.len() {
                return None;
            }
            out.push(bytes.len() as u64);
        }
        (!out.is_empty()).then_some(out)
    }

    fn kind(&self) -> MountKind {
        MountKind::Memory
    }
}

/// A mounted `.mpak`. Path reads return level 0 of the asset stored for that path. Under
/// [`Io`] it answers with stored blocks ([`MountSource::read_stored`]) and the IO service's
/// decode stage decodes them (IO-12). A direct `read_asset` call decodes on the calling thread,
/// or, built [`PackageMount::with_jobs`], a level of more than one block one block a job.
pub struct PackageMount {
    reader: Arc<PackageReader>,
    jobs: Option<Arc<euc_kernel::JobSystem>>,
}

impl PackageMount {
    pub fn new(reader: PackageReader) -> Self {
        Self {
            reader: Arc::new(reader),
            jobs: None,
        }
    }

    /// Decodes multi-block levels of direct `read_asset` calls as jobs on `jobs`.
    pub fn with_jobs(mut self, jobs: Arc<euc_kernel::JobSystem>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    fn read_level(&self, id: AssetId, level: u8) -> Result<Vec<u8>, IoError> {
        match &self.jobs {
            Some(jobs) if self.reader.level_block_count(id, level) > 1 => {
                self.reader.read_level_on(id, level, jobs)
            }
            _ => self.reader.read_level(id, level),
        }
    }

    pub fn open(path: &Path, verify: VerifyMode) -> Result<Self, IoError> {
        PackageReader::open(path, verify).map(Self::new)
    }

    /// Opens a package file read through `reads` (`io.backend`; [`IoSettings::file_reads`]).
    pub fn open_with(
        path: &Path,
        verify: VerifyMode,
        reads: Arc<FileReads>,
    ) -> Result<Self, IoError> {
        PackageReader::open_with(path, verify, reads).map(Self::new)
    }

    pub fn reader(&self) -> &PackageReader {
        &self.reader
    }
}

impl MountSource for PackageMount {
    fn name(&self) -> &str {
        self.reader.name()
    }

    fn read(&self, path: &str) -> Option<Result<Vec<u8>, IoError>> {
        let id = self.reader.lookup_path(path)?;
        Some(self.read_level(id, 0))
    }

    fn contains_asset(&self, id: AssetId) -> bool {
        self.reader.contains(id)
    }

    fn asset_levels(&self, id: AssetId) -> Option<Vec<u64>> {
        self.reader.levels(id)
    }

    fn read_asset(&self, id: AssetId, level: u8) -> Option<Result<Vec<u8>, IoError>> {
        self.reader.contains(id).then(|| self.read_level(id, level))
    }

    fn read_asset_range(
        &self,
        id: AssetId,
        offset: u64,
        len: u64,
    ) -> Option<Result<Vec<u8>, IoError>> {
        self.reader
            .contains(id)
            .then(|| self.reader.read_range(id, offset, len))
    }

    fn read_stored(&self, source: &IoSource) -> Option<Result<StoredRead, IoError>> {
        match source {
            IoSource::Asset { id, level } => self
                .reader
                .contains(*id)
                .then(|| self.reader.read_level_stored(*id, *level)),
            IoSource::AssetRange { id, offset, len } => self
                .reader
                .contains(*id)
                .then(|| self.reader.read_range_stored(*id, *offset, *len)),
            IoSource::Path { path, offset, len } => {
                let id = self.reader.lookup_path(path)?;
                // The package holds the path, so it answers, with an error when the asset has no
                // level 0: never `None`, which would let another mount answer (IO-37).
                let Some((_, size)) = self.reader.level_sizes(id, 0) else {
                    return Some(self.reader.read_level_stored(id, 0));
                };
                let (offset, len) = clamp_range(size, *offset, *len);
                Some(if offset == 0 && len == size {
                    self.reader.read_level_stored(id, 0)
                } else {
                    self.reader.read_range_stored(id, offset, len)
                })
            }
        }
    }

    fn stored_sizes(&self, source: &IoSource) -> Option<(u64, u64)> {
        match source {
            IoSource::Asset { id, level } => self.reader.level_sizes(*id, *level),
            IoSource::AssetRange { id, offset, len } => self.reader.range_sizes(*id, *offset, *len),
            IoSource::Path { path, offset, len } => {
                let id = self.reader.lookup_path(path)?;
                let (_, size) = self.reader.level_sizes(id, 0)?;
                let (offset, len) = clamp_range(size, *offset, *len);
                self.reader.range_sizes(id, offset, len)
            }
        }
    }

    fn fetch_stats(&self) -> Option<ranged::RangedStats> {
        self.reader.ranged().map(|bytes| bytes.stats())
    }

    fn end_fetch_frame(&self) {
        if let Some(bytes) = self.reader.ranged() {
            bytes.end_frame();
        }
    }

    fn kind(&self) -> MountKind {
        MountKind::Package
    }
}

/// A read-only mod mount: answers only for the asset ids its loader allowed.
struct ModMount {
    inner: Box<dyn MountSource>,
    allowed: BTreeSet<AssetId>,
}

impl MountSource for ModMount {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn read(&self, _path: &str) -> Option<Result<Vec<u8>, IoError>> {
        None
    }

    fn contains_asset(&self, id: AssetId) -> bool {
        self.allowed.contains(&id) && self.inner.contains_asset(id)
    }

    fn read_asset(&self, id: AssetId, level: u8) -> Option<Result<Vec<u8>, IoError>> {
        if self.allowed.contains(&id) {
            self.inner.read_asset(id, level)
        } else {
            None
        }
    }

    fn read_stored(&self, source: &IoSource) -> Option<Result<StoredRead, IoError>> {
        match source {
            IoSource::Asset { id, .. } | IoSource::AssetRange { id, .. }
                if self.allowed.contains(id) =>
            {
                self.inner.read_stored(source)
            }
            _ => None,
        }
    }

    fn stored_sizes(&self, source: &IoSource) -> Option<(u64, u64)> {
        match source {
            IoSource::Asset { id, .. } | IoSource::AssetRange { id, .. }
                if self.allowed.contains(id) =>
            {
                self.inner.stored_sizes(source)
            }
            _ => None,
        }
    }

    fn kind(&self) -> MountKind {
        MountKind::Mod
    }
}

/// How far a mount is trusted. [`Vfs`] sets it from the call that made the mount, so a
/// [`MountSource`] cannot claim it (IO-37).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trust {
    /// [`Vfs::mount`] and the unverified package mounts.
    Unverified,
    /// [`Vfs::mount_verified`]: a signed package.
    Verified,
    /// [`Vfs::mount_mod`]: it may replace the ids in its allow-list, even a verified package's.
    Mod,
}

struct Mount {
    id: MountId,
    priority: i32,
    trust: Trust,
    source: Box<dyn MountSource>,
}

impl Mount {
    fn info(&self) -> MountInfo {
        MountInfo {
            id: self.id,
            name: self.source.name().to_string(),
            priority: self.priority,
            kind: self.source.kind(),
            verified: self.trust == Trust::Verified,
        }
    }
}

/// The mounts in the order a path is looked up in: the verified ones first, each group in
/// priority order (IO-37). With no verified mount it is the priority order.
fn path_order(mounts: &[Mount]) -> impl Iterator<Item = &Mount> {
    let verified = |mount: &&Mount| mount.trust == Trust::Verified;
    mounts
        .iter()
        .filter(verified)
        .chain(mounts.iter().filter(move |mount| !verified(mount)))
}

/// One mount in a listing (`io.mounts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountInfo {
    pub id: MountId,
    pub name: String,
    pub priority: i32,
    pub kind: MountKind,
    /// A signed package mounted with [`Vfs::mount_verified`] (IO-37).
    pub verified: bool,
}

/// The mount stack. Higher priority wins; at equal priority the newer mount wins. Asset
/// resolutions are cached per id until a mount changes or [`Vfs::invalidate`] drops them.
///
/// An unverified mount never answers for an asset or path a verified mount holds, whatever the
/// priorities (IO-37); it may add what no verified mount holds. The one exception is a mod
/// ([`Vfs::mount_mod`]), for its allowed asset ids and never by path.
pub struct Vfs {
    mounts: RwLock<Vec<Mount>>,
    resolved: RwLock<BTreeMap<AssetId, MountId>>,
}

impl Vfs {
    pub fn new() -> Self {
        Self {
            mounts: RwLock::new(Vec::new()),
            resolved: RwLock::new(BTreeMap::new()),
        }
    }

    fn read_mounts(&self) -> RwLockReadGuard<'_, Vec<Mount>> {
        self.mounts
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn write_mounts(&self) -> RwLockWriteGuard<'_, Vec<Mount>> {
        self.mounts
            .write()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn clear_cache(&self) {
        self.resolved
            .write()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    /// Mounts `source` at `priority`, unverified: it answers only for what no verified mount
    /// holds (IO-37).
    pub fn mount(&self, source: Box<dyn MountSource>, priority: i32) -> MountId {
        self.mount_as(source, priority, Trust::Unverified)
    }

    fn mount_as(&self, source: Box<dyn MountSource>, priority: i32, trust: Trust) -> MountId {
        let mut mounts = self.write_mounts();
        let id = MountId(mounts.iter().map(|mount| mount.id.0).max().unwrap_or(0) + 1);
        mounts.push(Mount {
            id,
            priority,
            trust,
            source,
        });
        mounts.sort_by(|a, b| b.priority.cmp(&a.priority).then(b.id.0.cmp(&a.id.0)));
        // Cleared before the lock is given up, so no read of the new stack meets an old answer.
        self.clear_cache();
        drop(mounts);
        id
    }

    /// Mounts a signed `.mpak` at [`priority::BASE`] after checking its signature with `key`.
    /// The package must carry its block hash table (IO-25): the table is checked against the
    /// signed Merkle root at open, and each block against its leaf on every read, before it is
    /// decoded, so no block is read at mount. A package that is unsigned, has no table (cooked
    /// before IO-25: re-cook it), or is signed with another key is refused and nothing is
    /// mounted; a block changed after signing fails its read with [`IoError::Corrupt`].
    pub fn mount_package_verified(
        &self,
        path: &Path,
        key: &VerifyingKey,
    ) -> Result<MountId, IoError> {
        self.mount_reader_verified(PackageReader::open(path, VerifyMode::FirstRead)?, key)
    }

    /// [`Vfs::mount_package_verified`] for a package held in memory, such as one a browser
    /// build fetched whole: the same signature, block and Merkle root checks.
    pub fn mount_package_bytes_verified(
        &self,
        name: &str,
        bytes: Arc<[u8]>,
        key: &VerifyingKey,
    ) -> Result<MountId, IoError> {
        self.mount_reader_verified(
            PackageReader::from_shared(name, bytes, VerifyMode::FirstRead)?,
            key,
        )
    }

    /// Mounts a signed package read over HTTP range requests (IO-17) at [`priority::BASE`]
    /// (IO-22). The package must be signed and carry its block hash table
    /// ([`package::FLAG_BLOCK_LEAVES`]); one without either is refused, so a package whose flag
    /// was stripped fails closed. At open the table is checked against the Merkle root, then the
    /// signature over the header, tables and root is checked from the tables the
    /// [`ranged::RangedBytes`] already holds: no block is fetched before both pass. After that
    /// every block read is checked against its signed blake3 before it is decoded, so a forged
    /// block is refused and fetched again.
    pub fn mount_package_ranged_verified(
        &self,
        bytes: Arc<ranged::RangedBytes>,
        key: &VerifyingKey,
    ) -> Result<MountId, IoError> {
        // `from_ranged` checks the page's pin first, so an older release signed with the right
        // key is still the wrong package (IO-24, IO-37).
        self.mount_reader_verified(PackageReader::from_ranged(bytes)?, key)
    }

    /// Mounts a package read over HTTP range requests (IO-17) at [`priority::BASE`], unverified:
    /// no signature is checked. Every block is checked against its 32-bit hash on every read,
    /// which catches a broken fetch, not a forged one. A package with a block hash table also
    /// has each block checked against its blake3 leaf, and the table against the Merkle root,
    /// but nothing ties the root to a key: that is consistency, not authentication. Use
    /// [`Vfs::mount_package_ranged_verified`] for content a game trusts.
    pub fn mount_package_ranged(
        &self,
        bytes: Arc<ranged::RangedBytes>,
    ) -> Result<MountId, IoError> {
        let reader = PackageReader::from_ranged(bytes)?;
        Ok(self.mount(Box::new(PackageMount::new(reader)), priority::BASE))
    }

    /// What every mount read over HTTP has fetched, summed (IO-17).
    pub fn fetch_stats(&self) -> ranged::RangedStats {
        let mut total = ranged::RangedStats::default();
        for mount in self.read_mounts().iter() {
            if let Some(stats) = mount.source.fetch_stats() {
                total.bytes_in_flight += stats.bytes_in_flight;
                total.bytes_fetched += stats.bytes_fetched;
                total.chunks_in += stats.chunks_in;
                total.fetches += stats.fetches;
                total.bytes_budget += stats.bytes_budget;
                total.evictions += stats.evictions;
            }
        }
        total
    }

    /// Ends a frame for every mount read over HTTP (IO-21): [`Io::pump`] calls it.
    pub fn end_fetch_frame(&self) {
        for mount in self.read_mounts().iter() {
            mount.source.end_fetch_frame();
        }
    }

    fn mount_reader_verified(
        &self,
        reader: PackageReader,
        key: &VerifyingKey,
    ) -> Result<MountId, IoError> {
        self.mount_verified(PackageMount::new(reader), key, priority::BASE)
    }

    /// Mounts `mount` at `priority` as verified, after checking that its package is signed with
    /// `key` and carries its block hash table (IO-37): [`IoError::Untrusted`] otherwise, and
    /// nothing is mounted. The check uses the header and tables the reader parsed at open;
    /// nothing is read again, and no block is read. Every later read checks its blocks against
    /// their signed leaves, whatever the reader's [`VerifyMode`] is.
    ///
    /// For every asset and path a verified mount holds, only a verified mount answers, whatever
    /// the priorities, but for a mod's allowed ids ([`Vfs::mount_mod`]). A patch or DLC package
    /// mounts here too, at its own priority, so it replaces the base package's assets.
    pub fn mount_verified(
        &self,
        mount: PackageMount,
        key: &VerifyingKey,
        priority: i32,
    ) -> Result<MountId, IoError> {
        let reader = mount.reader();
        let flags = reader.header().flags;
        // An unsigned package says so whether or not it has leaves.
        if flags & package::FLAG_SIGNED != 0 && flags & package::FLAG_BLOCK_LEAVES == 0 {
            return Err(signing::untrusted(
                reader.name(),
                key,
                SignatureFault::NoBlockHashes,
            ));
        }
        verify_package_signature(reader, key)?;
        Ok(self.mount_as(Box::new(mount), priority, Trust::Verified))
    }

    /// Mounts a mod at [`priority::MOD`]. It answers only for `allowed`; every other lookup
    /// falls through to the mounts below.
    ///
    /// It is the one mount that may stand in front of a verified package's assets (IO-37), by id
    /// and never by path, so `allowed` is the game's consent: the ids the mod asks for **that
    /// the game also permits**, never the mod's own list alone. The loader checks the mod's own
    /// signature before it calls this. A game that wants no mods mounts none.
    pub fn mount_mod(&self, source: Box<dyn MountSource>, allowed: &[AssetId]) -> MountId {
        self.mount_as(
            Box::new(ModMount {
                inner: source,
                allowed: allowed.iter().copied().collect(),
            }),
            priority::MOD,
            Trust::Mod,
        )
    }

    pub fn unmount(&self, id: MountId) -> bool {
        let mut mounts = self.write_mounts();
        let before = mounts.len();
        mounts.retain(|mount| mount.id != id);
        let changed = mounts.len() != before;
        if changed {
            self.clear_cache();
        }
        drop(mounts);
        changed
    }

    /// Every mount, highest priority first.
    pub fn mounts(&self) -> Vec<MountInfo> {
        self.read_mounts().iter().map(Mount::info).collect()
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>, IoError> {
        let mounts = self.read_mounts();
        for mount in path_order(&mounts) {
            if let Some(result) = mount.source.read(path) {
                return result;
            }
        }
        Err(IoError::NotFound(path.to_string()))
    }

    /// At most `max` bytes from the start of `path`, from the first mount that has it. A loose
    /// file is read only that far, so a caller that refuses anything longer than a bound reads
    /// `bound + 1` bytes of a huge file, not all of it (APIPE-36).
    pub fn read_prefix(&self, path: &str, max: u64) -> Result<Vec<u8>, IoError> {
        self.read_stored(&IoSource::Path {
            path: path.to_string(),
            offset: 0,
            len: Some(max),
        })?
        .into_bytes()
    }

    /// The mount that answers for `id`.
    pub fn resolve(&self, id: AssetId) -> Option<MountInfo> {
        let mounts = self.read_mounts();
        let index = self.resolve_index(&mounts, id)?;
        Some(mounts[index].info())
    }

    fn resolve_index(&self, mounts: &[Mount], id: AssetId) -> Option<usize> {
        let cached = self
            .resolved
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&id)
            .copied();
        if let Some(mount_id) = cached
            && let Some(index) = mounts.iter().position(|mount| mount.id == mount_id)
        {
            return Some(index);
        }
        let holds = |mount: &Mount| mount.source.contains_asset(id);
        let mut index = mounts.iter().position(holds)?;
        // An unverified mount never shadows a verified package's asset (IO-37): the first
        // verified or mod mount that holds it answers instead.
        if mounts[index].trust == Trust::Unverified
            && mounts
                .iter()
                .any(|mount| mount.trust == Trust::Verified && holds(mount))
        {
            index = mounts
                .iter()
                .position(|mount| mount.trust != Trust::Unverified && holds(mount))?;
        }
        self.resolved
            .write()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(id, mounts[index].id);
        Some(index)
    }

    /// One level of an asset from the highest mount that has the asset.
    pub fn read_asset(&self, id: AssetId, level: u8) -> Result<Vec<u8>, IoError> {
        let mounts = self.read_mounts();
        let index = self
            .resolve_index(&mounts, id)
            .ok_or(IoError::AssetNotFound(id))?;
        mounts[index]
            .source
            .read_asset(id, level)
            .unwrap_or(Err(IoError::AssetNotFound(id)))
    }

    /// `len` bytes at `offset` of an asset's level 0.
    pub fn read_asset_range(&self, id: AssetId, offset: u64, len: u64) -> Result<Vec<u8>, IoError> {
        let mounts = self.read_mounts();
        let index = self
            .resolve_index(&mounts, id)
            .ok_or(IoError::AssetNotFound(id))?;
        mounts[index]
            .source
            .read_asset_range(id, offset, len)
            .unwrap_or(Err(IoError::AssetNotFound(id)))
    }

    /// `source` before decoding, from the mount that answers for it, as [`Vfs::read`],
    /// [`Vfs::read_asset`] and [`Vfs::read_asset_range`] resolve it.
    pub fn read_stored(&self, source: &IoSource) -> Result<StoredRead, IoError> {
        let mounts = self.read_mounts();
        match source {
            IoSource::Asset { id, .. } | IoSource::AssetRange { id, .. } => {
                let index = self
                    .resolve_index(&mounts, *id)
                    .ok_or(IoError::AssetNotFound(*id))?;
                mounts[index]
                    .source
                    .read_stored(source)
                    .unwrap_or(Err(IoError::AssetNotFound(*id)))
            }
            IoSource::Path { path, .. } => path_order(&mounts)
                .find_map(|mount| mount.source.read_stored(source))
                .unwrap_or_else(|| Err(IoError::NotFound(path.clone()))),
        }
    }

    /// The stored and decoded bytes `source` takes, when the mount that answers for it knows.
    pub fn stored_sizes(&self, source: &IoSource) -> Option<(u64, u64)> {
        let mounts = self.read_mounts();
        match source {
            IoSource::Asset { id, .. } | IoSource::AssetRange { id, .. } => {
                let index = self.resolve_index(&mounts, *id)?;
                mounts[index].source.stored_sizes(source)
            }
            // The first mount that knows sizes for the path. They only steer admission: a
            // request is charged its real bytes once they are decoded.
            IoSource::Path { .. } => {
                path_order(&mounts).find_map(|mount| mount.source.stored_sizes(source))
            }
        }
    }

    /// The decoded size of each level of `id`, coarsest first, from the mount that answers for
    /// it (IO-06). `None` when no mount has the asset or its mount does not know its levels.
    pub fn asset_levels(&self, id: AssetId) -> Option<Vec<u64>> {
        let mounts = self.read_mounts();
        let index = self.resolve_index(&mounts, id)?;
        mounts[index].source.asset_levels(id)
    }

    /// Drops cached resolutions for these assets (hot reload, a patch applied).
    pub fn invalidate(&self, ids: &[AssetId]) {
        let mut cache = self
            .resolved
            .write()
            .unwrap_or_else(|poison| poison.into_inner());
        for id in ids {
            cache.remove(id);
        }
    }
}

impl Default for Vfs {
    fn default() -> Self {
        Self::new()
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

/// A single byte budget. [`ResidencyManager`] keeps one per category.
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

/// The file at `path` under `root`, with every link in it followed: `Ok(None)` when no file is
/// there, and [`IoError::EscapesMount`] when `path` is not a plain relative path or when it, or a
/// link along it, leads outside `root` (IO-14). A path that does not resolve for any other reason
/// (missing, a file where a folder should be, a link loop, a folder it may not list) is not in
/// this mount either: `Ok(None)`, so a [`Vfs`] read falls through to the mounts below it, as it
/// did before IO-14 when `is_file` was false. A `root` that does not resolve is a broken mount,
/// not a missing file, and stops the search: [`IoError::NotFound`] when the root folder does not
/// exist, and [`IoError::Read`] for any other failure (a file system that cannot name its final
/// path, as some virtual and network ones on Windows cannot) (IO-15). Only an escape or a broken
/// root stops the search. The file is opened
/// by the returned path, whose every part was a real folder when it was checked; a folder swapped
/// for a link between the check and the open is not caught.
pub fn file_under(root: &Path, path: &str) -> Result<Option<PathBuf>, IoError> {
    let escapes = || IoError::EscapesMount(path.to_string());
    let full = join_under(root, path).ok_or_else(escapes)?;
    let root = root.canonicalize().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            IoError::NotFound(format!("mount root {} does not exist", root.display()))
        } else {
            IoError::Read {
                path: path.to_string(),
                message: format!("mount root {} does not resolve: {err}", root.display()),
            }
        }
    })?;
    let Ok(file) = full.canonicalize() else {
        return Ok(None);
    };
    if !file.starts_with(&root) {
        return Err(escapes());
    }
    Ok(file.is_file().then_some(file))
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
        let dir = std::env::temp_dir().join(format!("euc-io-{}", std::process::id()));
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

    /// APIPE-36: a bounded read of a loose file reads only its bound. The file is 64 GiB and
    /// sparse, so reading it whole would not finish.
    /// Unix only: there `set_len` makes a sparse file; on NTFS it may reserve the full 64 GiB.
    #[cfg(unix)]
    #[test]
    fn a_loose_prefix_reads_only_its_bound() {
        // Removed even when an assert fails: a full-size file would be left behind otherwise.
        struct RemoveOnDrop(std::path::PathBuf);
        impl Drop for RemoveOnDrop {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("euc-io-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _remove = RemoveOnDrop(dir.clone());
        let huge = std::fs::File::create(dir.join("huge.mtl")).unwrap();
        huge.set_len(64 << 30).unwrap();
        std::fs::write(dir.join("small.mtl"), b"newmtl a\n").unwrap();
        let vfs = Vfs::new();
        vfs.mount(Box::new(DirMount::new(&dir)), 1);
        assert_eq!(vfs.read_prefix("huge.mtl", 4097).unwrap().len(), 4097);
        assert_eq!(vfs.read_prefix("small.mtl", 4097).unwrap(), b"newmtl a\n");
        let range = vfs
            .read_stored(&IoSource::Path {
                path: "small.mtl".into(),
                offset: 3,
                len: Some(3),
            })
            .unwrap()
            .into_bytes()
            .unwrap();
        assert_eq!(range, b"mtl");
        assert!(matches!(
            vfs.read_prefix("missing.mtl", 8),
            Err(IoError::NotFound(_))
        ));
        assert!(matches!(
            vfs.read_prefix("../huge.mtl", 8),
            Err(IoError::EscapesMount(_))
        ));
    }

    /// IO-14: a link inside a loose mount to a file or folder outside it is refused by every
    /// read; a link to a file inside it still reads.
    #[cfg(unix)]
    #[test]
    fn loose_reads_refuse_links_out_of_the_mount() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("euc-io-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, outside) = (base.join("mount"), base.join("outside"));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        std::fs::write(root.join("sub/real.txt"), b"real").unwrap();
        symlink(outside.join("secret.txt"), root.join("leak.txt")).unwrap();
        symlink(&outside, root.join("away")).unwrap();
        symlink(root.join("sub/real.txt"), root.join("alias.txt")).unwrap();
        let vfs = Vfs::new();
        vfs.mount(Box::new(DirMount::new(&root)), 1);
        for path in ["leak.txt", "away/secret.txt"] {
            let escapes = |r: Result<Vec<u8>, IoError>| matches!(r, Err(IoError::EscapesMount(_)));
            assert!(escapes(vfs.read(path)), "{path}");
            assert!(escapes(vfs.read_prefix(path, 3)), "{path}");
            let stored = vfs.read_stored(&IoSource::Path {
                path: path.into(),
                offset: 0,
                len: None,
            });
            assert!(matches!(stored, Err(IoError::EscapesMount(_))), "{path}");
            assert!(matches!(
                file_under(&root, path),
                Err(IoError::EscapesMount(_))
            ));
        }
        assert_eq!(vfs.read("alias.txt").unwrap(), b"real");
        assert_eq!(vfs.read_prefix("alias.txt", 2).unwrap(), b"re");
        assert_eq!(file_under(&root, "missing.txt").unwrap(), None);
        assert_eq!(
            file_under(&root, "sub").unwrap(),
            None,
            "a folder is not a file"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// IO-14 review, S7: a path a loose mount cannot resolve, other than by escaping it (a file
    /// where a folder should be, a link loop), is not in that mount, so the read falls through to
    /// the mount below; an escape still stops the search.
    #[cfg(unix)]
    #[test]
    fn unresolvable_loose_paths_fall_through_to_the_mount_below() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("euc-io-fall-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, outside) = (base.join("mount"), base.join("outside"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("leak.txt"), b"secret").unwrap();
        std::fs::write(root.join("a.png"), b"png").unwrap();
        symlink(root.join("loop"), root.join("loop")).unwrap();
        symlink(outside.join("leak.txt"), root.join("leak.txt")).unwrap();
        let below = MemoryMount::new("below");
        below.insert("a.png/x", b"below x");
        below.insert("loop", b"below loop");
        below.insert("leak.txt", b"below leak");
        let vfs = Vfs::new();
        vfs.mount(Box::new(below), 0);
        vfs.mount(Box::new(DirMount::new(&root)), 10);
        assert_eq!(file_under(&root, "a.png/x").unwrap(), None);
        assert_eq!(file_under(&root, "loop").unwrap(), None);
        assert_eq!(vfs.read("a.png/x").unwrap(), b"below x");
        assert_eq!(vfs.read("loop").unwrap(), b"below loop");
        assert_eq!(vfs.read("a.png").unwrap(), b"png");
        assert!(matches!(
            vfs.read("leak.txt"),
            Err(IoError::EscapesMount(_))
        ));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// IO-15: a loose mount whose root does not resolve is broken, so a read through it is an
    /// error and does not fall through to the mount below. Runs on every platform.
    #[test]
    fn an_unresolvable_mount_root_is_an_error_not_a_missing_file() {
        let root = std::env::temp_dir().join(format!("euc-io-noroot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // A missing root reads as not found, and still stops the search.
        assert!(matches!(
            file_under(&root, "a.txt"),
            Err(IoError::NotFound(message)) if message.contains("mount root")
        ));
        let below = MemoryMount::new("below");
        below.insert("a.txt", b"below a");
        let vfs = Vfs::new();
        vfs.mount(Box::new(below), 0);
        vfs.mount(Box::new(DirMount::new(&root)), 10);
        assert!(matches!(vfs.read("a.txt"), Err(IoError::NotFound(_))));
        // An escape is still refused before the root is looked at.
        assert!(matches!(
            file_under(&root, "../a.txt"),
            Err(IoError::EscapesMount(_))
        ));
        // Once the root exists, a missing file falls through again.
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(file_under(&root, "a.txt").unwrap(), None);
        assert_eq!(vfs.read("a.txt").unwrap(), b"below a");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn packages_mount_over_loose_files_and_patches_over_packages() {
        let dir = std::env::temp_dir().join(format!("euc-io-stack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("loose")).unwrap();
        std::fs::write(dir.join("loose/a.txt"), b"loose a").unwrap();
        std::fs::write(dir.join("loose/only_loose.txt"), b"dev").unwrap();
        let pack = |name: &str, assets: Vec<(u128, &str, &[u8])>| {
            let mut writer = PackageWriter::new(1, 0);
            for (id, path, bytes) in assets {
                writer
                    .add(PackageAsset {
                        id: AssetId(id),
                        type_name: "euc.data".into(),
                        path: Some(path.into()),
                        locality: 0,
                        levels: vec![bytes.to_vec()],
                    })
                    .unwrap();
            }
            let path = dir.join(name);
            writer.write_to(&path).unwrap();
            PackageMount::open(&path, VerifyMode::FirstRead).unwrap()
        };
        let base = pack(
            "base.mpak",
            vec![(1, "a.txt", b"base a"), (2, "b.txt", b"base b")],
        );
        let patch = pack("patch.mpak", vec![(2, "b.txt", b"patched b")]);
        let vfs = Vfs::new();
        vfs.mount(
            Box::new(DirMount::new(dir.join("loose"))),
            priority::DEV_LOOSE,
        );
        vfs.mount(Box::new(base), priority::BASE);
        assert_eq!(vfs.read("a.txt").unwrap(), b"base a", "packages over loose");
        assert_eq!(
            vfs.read("only_loose.txt").unwrap(),
            b"dev",
            "loose fills gaps"
        );
        assert_eq!(vfs.read_asset(AssetId(2), 0).unwrap(), b"base b");
        assert_eq!(vfs.resolve(AssetId(2)).unwrap().kind, MountKind::Package);
        let patch_id = vfs.mount(Box::new(patch), priority::PATCH);
        assert_eq!(vfs.read_asset(AssetId(2), 0).unwrap(), b"patched b");
        assert_eq!(vfs.read("b.txt").unwrap(), b"patched b");
        assert_eq!(vfs.read_asset(AssetId(1), 0).unwrap(), b"base a");
        assert_eq!(vfs.resolve(AssetId(2)).unwrap().id, patch_id);
        assert_eq!(vfs.read_asset_range(AssetId(2), 0, 7).unwrap(), b"patched");
        assert!(vfs.unmount(patch_id));
        assert_eq!(vfs.read_asset(AssetId(2), 0).unwrap(), b"base b");
        assert!(matches!(
            vfs.read_asset(AssetId(3), 0),
            Err(IoError::AssetNotFound(_))
        ));
        let priorities: Vec<i32> = vfs.mounts().iter().map(|m| m.priority).collect();
        assert_eq!(priorities, [priority::BASE, priority::DEV_LOOSE]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mods_override_only_allowed_assets() {
        let vfs = Vfs::new();
        let base = MemoryMount::new("base");
        base.insert_asset(AssetId(1), 0, b"base 1".to_vec());
        base.insert_asset(AssetId(2), 0, b"base 2".to_vec());
        vfs.mount(Box::new(base), priority::BASE);
        let modded = MemoryMount::new("mod");
        modded.insert_asset(AssetId(1), 0, b"mod 1".to_vec());
        modded.insert_asset(AssetId(2), 0, b"mod 2".to_vec());
        modded.insert("x.txt", b"mod file");
        vfs.mount_mod(Box::new(modded), &[AssetId(1)]);
        assert_eq!(vfs.read_asset(AssetId(1), 0).unwrap(), b"mod 1");
        assert_eq!(vfs.read_asset(AssetId(2), 0).unwrap(), b"base 2");
        assert!(vfs.read("x.txt").is_err());
        vfs.invalidate(&[AssetId(1)]);
        assert_eq!(vfs.read_asset(AssetId(1), 0).unwrap(), b"mod 1");
    }

    #[test]
    fn residency_budget_and_read_order() {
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
