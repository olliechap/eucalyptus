//! The delta applicator (PKG-06): downloads a [`PatchPlan`]'s chunks phase by phase, rebuilds
//! the new build's files from those chunks and the chunks the install already has, verifies the
//! result and swaps it in.
//!
//! Everything a patch writes goes under `<install>.patch/` beside the install:
//!
//! - `chunks/`: the downloaded chunks, content-addressed like a depot.
//! - `staging/`: the new build, file by file.
//! - `journal.ron`: the build being applied and whether the swap has started.
//!
//! The install is not touched until the new build is complete and verified, and the swap is two
//! renames. So an interrupted patch leaves the old build playable: a download resumes from the
//! chunks already in `chunks/`, an apply resumes from the files already in `staging/` (each is
//! checked again before it is kept), and [`recover`] finishes or undoes a swap that stopped
//! between its two renames. The game is not running while a patch applies; applying at a cell
//! boundary with a mount swap is live patching (PKG-09).

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::chunk::ChunkStore;
use crate::plan::{check_patchable, PatchPhase, PatchPlan};
use crate::sign::PublicKey;
use crate::{
    verify_install, ChunkRef, Digest, PackageError, PackageManifest, VerifiedPackage, VerifyPolicy,
    INTEGRITY_FILE, MANIFEST_FILE, SIGNATURE_FILE,
};

/// Added to the install folder's name for the patch's work folder.
pub const PATCH_SUFFIX: &str = ".patch";
const JOURNAL_FILE: &str = "journal.ron";
const STAGING_DIR: &str = "staging";
const OLD_DIR: &str = "old";
const CHUNKS_DIR: &str = "chunks";

/// Where a patch's chunks come from: a depot folder, or a downloader over the network.
pub trait ChunkSource {
    /// The bytes of one chunk. The patcher checks them against the chunk's hash and size.
    fn fetch(&self, chunk: &ChunkRef) -> Result<Vec<u8>, PackageError>;
}

/// A first-party depot's chunk folder is a source as it is.
impl ChunkSource for ChunkStore {
    fn fetch(&self, chunk: &ChunkRef) -> Result<Vec<u8>, PackageError> {
        self.read(&chunk.hash)
    }
}

/// What one [`Patcher::download`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownloadReport {
    pub chunks_fetched: u32,
    pub bytes_fetched: u64,
    /// Chunks already downloaded by an earlier, interrupted run.
    pub chunks_present: u32,
    pub bytes_present: u64,
}

/// What one [`Patcher::apply`] did.
#[derive(Clone, Debug)]
pub struct ApplyReport {
    pub from: Digest,
    pub to: Digest,
    /// Files rebuilt from chunks.
    pub files_rebuilt: u32,
    /// Files the old build already had, unchanged, linked or copied across.
    pub files_kept: u32,
    /// Files an interrupted apply had already finished, checked and kept.
    pub files_resumed: u32,
    /// Rebuilt bytes that came from downloaded chunks.
    pub bytes_from_download: u64,
    /// Rebuilt bytes that came from the old build's files.
    pub bytes_from_install: u64,
    /// The new build, verified in place.
    pub installed: VerifiedPackage,
}

/// What [`recover`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// No swap had started: nothing to do (a download or apply may still be resumable).
    Nothing,
    /// The swap had moved the old build aside: the new build was put in place.
    Finished,
    /// The swap had stopped with no new build to put in place: the old build was put back.
    RolledBack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Step {
    Staging,
    Swapping,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Journal {
    to: Digest,
    step: Step,
}

/// Where an apply stops early, for the interruption tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopAt {
    Never,
    #[cfg(test)]
    AfterFiles(u32),
    #[cfg(test)]
    MidSwap,
    /// The first rename fails, as a file held open makes it on Windows (PKG-32).
    #[cfg(test)]
    FirstRenameFails,
}

/// Patches one install folder. Opening one first finishes any swap an earlier run left halfway.
#[derive(Debug)]
pub struct Patcher {
    install: PathBuf,
    work: PathBuf,
    cache: ChunkStore,
}

impl Patcher {
    /// A patcher for the install at `install`, chunked with the new build's `cdc` parameters.
    pub fn open(install: &Path, cdc: crate::ChunkParams) -> Result<Self, PackageError> {
        recover(install)?;
        if !install.join(MANIFEST_FILE).is_file() {
            return Err(PackageError::MissingFile(format!(
                "{}/{MANIFEST_FILE}",
                install.display()
            )));
        }
        let work = crate::sibling(install, PATCH_SUFFIX);
        let cache = ChunkStore::open(&work.join(CHUNKS_DIR), cdc)?;
        Ok(Self {
            install: install.to_path_buf(),
            work,
            cache,
        })
    }

    /// The patch's work folder, `<install>.patch`.
    pub fn work_dir(&self) -> &Path {
        &self.work
    }

    /// The downloaded chunks.
    pub fn cache(&self) -> &ChunkStore {
        &self.cache
    }

    /// Downloads one phase of `plan` from `source`. Chunks an earlier run already downloaded
    /// are checked and kept, so running a phase again resumes it.
    pub fn download(
        &self,
        plan: &PatchPlan,
        phase: PatchPhase,
        source: &dyn ChunkSource,
    ) -> Result<DownloadReport, PackageError> {
        let mut report = DownloadReport::default();
        for chunk in plan.phase(phase) {
            let chunk_ref = ChunkRef {
                hash: chunk.hash,
                size: chunk.size,
            };
            if self.cache.has_valid(&chunk_ref) {
                report.chunks_present += 1;
                report.bytes_present += u64::from(chunk.size);
                continue;
            }
            let bytes = source.fetch(&chunk_ref)?;
            self.cache.put(&chunk_ref, &bytes)?;
            report.chunks_fetched += 1;
            report.bytes_fetched += u64::from(chunk.size);
        }
        Ok(report)
    }

    /// The installed build's manifest, checked against its signature.
    pub fn installed(
        &self,
        trusted: &[PublicKey],
        policy: VerifyPolicy,
    ) -> Result<VerifiedPackage, PackageError> {
        read_build(&self.install, trusted, policy)
    }

    /// The first `len` bytes of the new build's file `path`, from downloaded chunks and the
    /// install's own. With `len` set to a `.mpak`'s `table_len`, which the `Boot` phase
    /// downloads, this is the new package's tables for
    /// [`euc_io::PackageReader::from_tables`], so a client can name its current cell's assets
    /// ([`crate::plan::PatchFocus::add_assets`]) before the data arrives.
    pub fn read_prefix(
        &self,
        old: &PackageManifest,
        new: &PackageManifest,
        path: &str,
        len: u64,
    ) -> Result<Vec<u8>, PackageError> {
        let file = new
            .file(path)
            .ok_or_else(|| PackageError::MissingFile(path.to_string()))?;
        let len = len.min(file.size);
        let mut old_chunks = OldChunks::new(&self.install, old);
        let mut out = Vec::with_capacity(len as usize);
        for chunk in &file.chunks {
            if out.len() as u64 >= len {
                break;
            }
            let (bytes, _) = self.chunk_bytes(chunk, &mut old_chunks)?;
            out.extend_from_slice(&bytes);
        }
        out.truncate(len as usize);
        Ok(out)
    }

    /// The new build's `.mpak` at `path`, its tables only, read with [`Self::read_prefix`].
    pub fn package_tables(
        &self,
        old: &PackageManifest,
        new: &PackageManifest,
        path: &str,
    ) -> Result<euc_io::PackageReader, PackageError> {
        let file = new
            .file(path)
            .ok_or_else(|| PackageError::MissingFile(path.to_string()))?;
        let table_len = new
            .mpak_roots
            .iter()
            .find(|root| root.path == path)
            .and_then(|root| root.table_len)
            .ok_or_else(|| {
                PackageError::Invalid(format!("{path}: the manifest records no table length"))
            })?;
        let tables = self.read_prefix(old, new, path, table_len)?;
        euc_io::PackageReader::from_tables(path, file.size, tables)
            .map_err(|err| PackageError::Invalid(format!("{path}: {err}")))
    }

    /// Applies the build whose signed manifest is in `build_dir` (a depot build folder):
    /// rebuilds every file into `staging/`, verifies the whole new build there, then swaps it
    /// in place of the install and removes the work folder. Every chunk the new build needs
    /// must be downloaded or in the install already; if any is not, nothing is written.
    pub fn apply(
        &self,
        build_dir: &Path,
        trusted: &[PublicKey],
        policy: VerifyPolicy,
    ) -> Result<ApplyReport, PackageError> {
        self.apply_until(build_dir, trusted, policy, StopAt::Never)
    }

    fn apply_until(
        &self,
        build_dir: &Path,
        trusted: &[PublicKey],
        policy: VerifyPolicy,
        stop: StopAt,
    ) -> Result<ApplyReport, PackageError> {
        let new = read_build(build_dir, trusted, policy)?;
        let old = self.installed(trusted, policy)?;
        check_patchable(&old.manifest, &new.manifest)?;
        let mut report = ApplyReport {
            from: old.manifest.manifest_hash,
            to: new.manifest.manifest_hash,
            files_rebuilt: 0,
            files_kept: 0,
            files_resumed: 0,
            bytes_from_download: 0,
            bytes_from_install: 0,
            installed: old.clone(),
        };
        if old.manifest.manifest_hash == new.manifest.manifest_hash {
            let _ = std::fs::remove_dir_all(&self.work);
            return Ok(report);
        }
        let mut old_chunks = OldChunks::new(&self.install, &old.manifest);
        let missing: Vec<&ChunkRef> = new
            .manifest
            .files
            .iter()
            .flat_map(|file| &file.chunks)
            .filter(|chunk| !self.cache.has(&chunk.hash) && !old_chunks.has(&chunk.hash))
            .collect();
        if let Some(first) = missing.first() {
            return Err(PackageError::Invalid(format!(
                "{} chunks of the new build are not downloaded yet, starting with {}",
                missing.len(),
                first.hash.to_hex()
            )));
        }

        let staging = self.work.join(STAGING_DIR);
        let journal_path = self.work.join(JOURNAL_FILE);
        let same_build = read_journal(&journal_path).is_some_and(|j| j.to == report.to);
        if same_build {
            remove_unlisted(&staging, &new.manifest)?;
        } else {
            remove_dir(&staging)?;
        }
        write_journal(
            &journal_path,
            &Journal {
                to: report.to,
                step: Step::Staging,
            },
        )?;

        for file in &new.manifest.files {
            #[cfg(test)]
            if let StopAt::AfterFiles(n) = stop
                && report.files_rebuilt + report.files_kept + report.files_resumed == n
            {
                return Err(PackageError::Invalid("stopped by the test".into()));
            }
            let target = staging.join(&file.path);
            let was = old
                .manifest
                .file(&file.path)
                .filter(|was| was.hash == file.hash && was.size == file.size);
            if target.is_file() && crate::Digest::of_file(&target)? == (file.hash, file.size) {
                report.files_resumed += 1;
                // A file an earlier run linked from the install keeps the old file's mode: a
                // chmod here would change the installed file too (PKG-32).
                if same_file(&target, &self.install.join(&file.path)) {
                    continue;
                }
            } else if let Some(was) = was {
                // Unchanged: the final verify checks its bytes. A link shares the old file's
                // mode, so a file whose execute bit changes is copied instead.
                let source = self.install.join(&file.path);
                if was.executable == file.executable {
                    link_or_copy(&source, &target)?;
                    report.files_kept += 1;
                    continue;
                }
                copy_file(&source, &target)?;
                report.files_kept += 1;
            } else {
                let (download, install) = self.rebuild(file, &target, &mut old_chunks)?;
                report.bytes_from_download += download;
                report.bytes_from_install += install;
                report.files_rebuilt += 1;
            }
            set_executable(&target, file.executable)?;
        }
        copy_sidecar(build_dir, &staging, MANIFEST_FILE, true)?;
        copy_sidecar(build_dir, &staging, SIGNATURE_FILE, true)?;
        copy_sidecar(build_dir, &staging, INTEGRITY_FILE, false)?;
        drop(old_chunks);
        let verified = match verify_install(&staging, trusted, policy) {
            Ok(verified) if verified.manifest.manifest_hash == report.to => verified,
            Ok(_) => {
                remove_dir(&staging)?;
                return Err(PackageError::HashMismatch);
            }
            Err(err) => {
                remove_dir(&staging)?;
                return Err(err);
            }
        };

        write_journal(
            &journal_path,
            &Journal {
                to: report.to,
                step: Step::Swapping,
            },
        )?;
        let old_dir = self.work.join(OLD_DIR);
        remove_dir(&old_dir)?;
        #[cfg(test)]
        if stop == StopAt::FirstRenameFails {
            return Err(PackageError::io(
                &self.install,
                std::io::Error::other("the install is in use"),
            ));
        }
        std::fs::rename(&self.install, &old_dir)
            .map_err(|err| PackageError::io(&self.install, err))?;
        #[cfg(test)]
        if stop == StopAt::MidSwap {
            return Err(PackageError::Invalid("stopped by the test".into()));
        }
        let _ = stop;
        std::fs::rename(&staging, &self.install)
            .map_err(|err| PackageError::io(&self.install, err))?;
        remove_dir(&self.work)?;
        report.installed = verified;
        Ok(report)
    }

    /// Rebuilds one file into `target` through a `.part` file, checking every chunk and then
    /// the whole file. Returns the bytes taken from downloads and from the install.
    fn rebuild(
        &self,
        file: &crate::PackagedFile,
        target: &Path,
        old_chunks: &mut OldChunks,
    ) -> Result<(u64, u64), PackageError> {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
        }
        let part = crate::sibling(target, ".part");
        let result = (|| {
            let mut out =
                std::fs::File::create(&part).map_err(|err| PackageError::io(&part, err))?;
            let mut hasher = blake3::Hasher::new();
            let (mut download, mut install) = (0u64, 0u64);
            for chunk in &file.chunks {
                let (bytes, from_install) = self.chunk_bytes(chunk, old_chunks)?;
                if from_install {
                    install += bytes.len() as u64;
                } else {
                    download += bytes.len() as u64;
                }
                hasher.update(&bytes);
                out.write_all(&bytes)
                    .map_err(|err| PackageError::io(&part, err))?;
            }
            out.sync_all().map_err(|err| PackageError::io(&part, err))?;
            if download + install != file.size || Digest(*hasher.finalize().as_bytes()) != file.hash
            {
                return Err(PackageError::FileMismatch(file.path.clone()));
            }
            std::fs::rename(&part, target).map_err(|err| PackageError::io(target, err))?;
            Ok((download, install))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result
    }

    /// One chunk's checked bytes: from the downloads, else from the install. The flag is true
    /// when they came from the install.
    fn chunk_bytes(
        &self,
        chunk: &ChunkRef,
        old_chunks: &mut OldChunks,
    ) -> Result<(Vec<u8>, bool), PackageError> {
        if self.cache.has(&chunk.hash) {
            let bytes = self.cache.read(&chunk.hash)?;
            if bytes.len() == chunk.size as usize {
                return Ok((bytes, false));
            }
        }
        let bytes = old_chunks.read(chunk)?;
        Ok((bytes, true))
    }
}

/// Finishes or undoes a swap that an interrupted [`Patcher::apply`] left between its two
/// renames. A launcher calls it before it starts the game; [`Patcher::open`] calls it too.
pub fn recover(install: &Path) -> Result<Recovery, PackageError> {
    let work = crate::sibling(install, PATCH_SUFFIX);
    let Some(journal) = read_journal(&work.join(JOURNAL_FILE)) else {
        return Ok(Recovery::Nothing);
    };
    if journal.step != Step::Swapping {
        return Ok(Recovery::Nothing);
    }
    let staging = work.join(STAGING_DIR);
    let old = work.join(OLD_DIR);
    if install.exists() {
        // The second rename happened, so only the clean-up was lost, when the install is the
        // new build or the old one is aside in `old/`. Otherwise the first rename failed (a
        // file held open, on Windows) and the install was never moved: the swap is not
        // finished, so the staging and the downloads stay for the next apply, which resumes
        // from them (PKG-32).
        let swapped =
            installed_hash(install) == Some(journal.to) || old.join(MANIFEST_FILE).is_file();
        if swapped {
            remove_dir(&work)?;
            return Ok(Recovery::Finished);
        }
        write_journal(
            &work.join(JOURNAL_FILE),
            &Journal {
                to: journal.to,
                step: Step::Staging,
            },
        )?;
        return Ok(Recovery::Nothing);
    }
    if staging.join(MANIFEST_FILE).is_file() {
        std::fs::rename(&staging, install).map_err(|err| PackageError::io(install, err))?;
        remove_dir(&work)?;
        return Ok(Recovery::Finished);
    }
    if old.join(MANIFEST_FILE).is_file() {
        std::fs::rename(&old, install).map_err(|err| PackageError::io(install, err))?;
        remove_dir(&work.join(STAGING_DIR))?;
        let _ = std::fs::remove_file(work.join(JOURNAL_FILE));
        return Ok(Recovery::RolledBack);
    }
    Err(PackageError::Invalid(format!(
        "{}: a patch stopped mid-swap and neither build is left",
        install.display()
    )))
}

/// The manifest hash of the build installed at `install`, if its manifest reads and matches
/// its own hash.
fn installed_hash(install: &Path) -> Option<Digest> {
    let bytes = std::fs::read(install.join(MANIFEST_FILE)).ok()?;
    PackageManifest::from_bytes(&bytes)
        .ok()
        .map(|manifest| manifest.manifest_hash)
}

/// Whether `a` and `b` name one file (a hard link of the other). Always false off unix, where
/// the check is not made.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        false
    }
}

/// Reads and checks a signed manifest in `dir`: its signature with a trusted key, its hash and
/// the key policy. Nothing else in `dir` is read.
pub fn read_build(
    dir: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<VerifiedPackage, PackageError> {
    let read = |name: &str| {
        let path = dir.join(name);
        std::fs::read(&path).map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => PackageError::MissingFile(path.display().to_string()),
            _ => PackageError::io(&path, err),
        })
    };
    crate::verify::verify_manifest(
        &read(MANIFEST_FILE)?,
        &read(SIGNATURE_FILE)?,
        trusted,
        policy,
    )
}

/// The old build's chunks by hash: which file holds each and where.
struct OldChunks {
    install: PathBuf,
    at: HashMap<Digest, (String, u64)>,
    open: HashMap<String, std::fs::File>,
}

impl OldChunks {
    fn new(install: &Path, manifest: &PackageManifest) -> Self {
        let mut at = HashMap::new();
        for file in &manifest.files {
            let mut offset = 0u64;
            for chunk in &file.chunks {
                at.entry(chunk.hash)
                    .or_insert_with(|| (file.path.clone(), offset));
                offset += u64::from(chunk.size);
            }
        }
        Self {
            install: install.to_path_buf(),
            at,
            open: HashMap::new(),
        }
    }

    fn has(&self, hash: &Digest) -> bool {
        self.at.contains_key(hash)
    }

    fn read(&mut self, chunk: &ChunkRef) -> Result<Vec<u8>, PackageError> {
        let missing = || PackageError::Chunk(chunk.hash.to_hex());
        let (path, offset) = self.at.get(&chunk.hash).ok_or_else(missing)?;
        let full = self.install.join(path);
        let file = match self.open.entry(path.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(std::fs::File::open(&full).map_err(|_| missing())?)
            }
        };
        let mut bytes = vec![0u8; chunk.size as usize];
        file.seek(SeekFrom::Start(*offset))
            .and_then(|_| file.read_exact(&mut bytes))
            .map_err(|_| missing())?;
        if Digest::of(&bytes) != chunk.hash {
            return Err(missing());
        }
        Ok(bytes)
    }
}

fn read_journal(path: &Path) -> Option<Journal> {
    ron::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_journal(path: &Path, journal: &Journal) -> Result<(), PackageError> {
    let text = ron::to_string(journal).map_err(|err| PackageError::format(JOURNAL_FILE, err))?;
    crate::write_atomic(path, text.as_bytes())
}

fn remove_dir(path: &Path) -> Result<(), PackageError> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(PackageError::io(path, err)),
    }
}

/// A hard link when the file system allows one (the old build is removed after the swap, so
/// the link is the only name left), else a copy.
fn link_or_copy(from: &Path, to: &Path) -> Result<(), PackageError> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
    }
    let _ = std::fs::remove_file(to);
    if std::fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    copy_file(from, to)
}

fn copy_file(from: &Path, to: &Path) -> Result<(), PackageError> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
    }
    let _ = std::fs::remove_file(to);
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|err| PackageError::io(from, err))
}

/// Removes what an interrupted apply left in `staging` that the build does not list, such as
/// a half-written `.part` file.
fn remove_unlisted(staging: &Path, manifest: &PackageManifest) -> Result<(), PackageError> {
    if !staging.is_dir() {
        return Ok(());
    }
    for found in crate::verify::files_under(staging)? {
        if manifest.file(&found).is_none() {
            let path = staging.join(&found);
            std::fs::remove_file(&path).map_err(|err| PackageError::io(&path, err))?;
        }
    }
    Ok(())
}

fn copy_sidecar(from: &Path, to: &Path, name: &str, required: bool) -> Result<(), PackageError> {
    let source = from.join(name);
    if !required && !source.is_file() {
        let _ = std::fs::remove_file(to.join(name));
        return Ok(());
    }
    let bytes = std::fs::read(&source).map_err(|err| PackageError::io(&source, err))?;
    crate::write_atomic(&to.join(name), &bytes)
}

fn set_executable(path: &Path, executable: bool) -> Result<(), PackageError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|err| PackageError::io(path, err))?;
    }
    #[cfg(not(unix))]
    let _ = (path, executable);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::tests::noise;
    use crate::codesign::CodeSignConfig;
    use crate::pack::tests::{fixture_request, temp_dir, test_key};
    use crate::pack::{Packager, PackedImage};
    use crate::plan::PatchFocus;
    use crate::settings::PackageSettings;
    use crate::sign::SigningKey;
    use crate::store::{install_from_depot, FirstPartyDepot, StoreUploader};
    use crate::target::{Arch, PcOs, PcStore};
    use crate::{KeyKind, PlatformTarget};
    use euc_asset_db::AssetId;

    const MPAK: &str = "content/base.mpak";

    fn key() -> SigningKey {
        test_key(KeyKind::Dev, "fixture")
    }

    fn cell_asset(n: usize) -> AssetId {
        AssetId::from_path(&format!("cells/{n}.bin"))
    }

    /// A `.mpak` with one noise asset per cell.
    fn mpak(cells: &[Vec<u8>]) -> Vec<u8> {
        let mut writer = euc_io::PackageWriter::new(9, 0);
        // As a release cook writes it: signing needs the block hash table (IO-25).
        writer.set_block_leaves(true);
        for (n, bytes) in cells.iter().enumerate() {
            writer
                .add(euc_io::PackageAsset {
                    id: cell_asset(n),
                    type_name: "file".into(),
                    path: Some(format!("cells/{n}.bin")),
                    locality: n as u64,
                    levels: vec![bytes.clone()],
                })
                .unwrap();
        }
        writer.finish().unwrap()
    }

    /// The fixture game packed under `dir/name` with `cells` as its content package and, when
    /// set, one byte of its binary changed.
    fn pack(dir: &Path, name: &str, cells: &[Vec<u8>], binary_edit: bool) -> PackedImage {
        let root = dir.join(name);
        let target = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
        let request = fixture_request(&root, target);
        std::fs::write(root.join("inputs").join(MPAK), mpak(cells)).unwrap();
        if binary_edit {
            let path = root.join("inputs/bin/fixture");
            let mut binary = std::fs::read(&path).unwrap();
            binary[100_000] ^= 1;
            std::fs::write(&path, binary).unwrap();
        }
        let packer = Packager::new(&PackageSettings {
            jobs: 2,
            chunk_avg_kib: 32,
            ..PackageSettings::default()
        })
        .unwrap();
        packer
            .pack(
                &request,
                &root.join("image"),
                &key(),
                &CodeSignConfig::default(),
            )
            .unwrap()
    }

    fn cells(seed: u64) -> Vec<Vec<u8>> {
        (0..8).map(|n| noise(400_000, seed + n)).collect()
    }

    /// Both builds in one depot, with the first installed at `dir/game`.
    struct Fixture {
        dir: PathBuf,
        depot: PathBuf,
        old: PackedImage,
        new: PackedImage,
        install: PathBuf,
    }

    impl Fixture {
        fn new(name: &str, old_cells: &[Vec<u8>], new_cells: &[Vec<u8>], edit: bool) -> Self {
            let dir = temp_dir(name);
            let old = pack(&dir, "old", old_cells, false);
            let new = pack(&dir, "new", new_cells, edit);
            let out = dir.join("out");
            let depot = FirstPartyDepot { sync: None };
            let root = depot.prepare(&old, &out).unwrap().root;
            depot.prepare(&new, &out).unwrap();
            let install = dir.join("game");
            let old_build = FirstPartyDepot::build_dir(&root, &old.manifest);
            install_from_depot(&root, &old_build, &install, &trusted(), VerifyPolicy::DEV).unwrap();
            Self {
                dir,
                depot: root,
                old,
                new,
                install,
            }
        }

        fn new_build(&self) -> PathBuf {
            FirstPartyDepot::build_dir(&self.depot, &self.new.manifest)
        }

        fn source(&self) -> ChunkStore {
            ChunkStore::open(&self.depot, self.new.manifest.cdc.clone()).unwrap()
        }

        fn patcher(&self) -> Patcher {
            Patcher::open(&self.install, self.new.manifest.cdc.clone()).unwrap()
        }

        fn plan(&self) -> PatchPlan {
            PatchPlan::plan(Some(&self.old.manifest), &self.new.manifest).unwrap()
        }

        fn download_all(&self, patcher: &Patcher, plan: &PatchPlan) {
            for phase in PatchPhase::ALL {
                patcher.download(plan, phase, &self.source()).unwrap();
            }
        }

        /// The install verifies as `image`, byte for byte.
        fn assert_installed(&self, image: &PackedImage) {
            let verified = verify_install(&self.install, &trusted(), VerifyPolicy::DEV).unwrap();
            assert_eq!(verified.manifest, image.manifest);
            for file in &image.manifest.files {
                assert_eq!(
                    std::fs::read(self.install.join(&file.path)).unwrap(),
                    std::fs::read(image.dir.join(&file.path)).unwrap(),
                    "{}",
                    file.path
                );
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn trusted() -> [PublicKey; 1] {
        [key().public_key()]
    }

    #[test]
    fn a_one_byte_change_downloads_a_few_chunks_and_applies_exactly() {
        let old: Vec<Vec<u8>> = (0..16).map(|n| noise(600_000, 10 + n)).collect();
        let mut new = old.clone();
        new[4][200_000] ^= 1;
        let fx = Fixture::new("apply-one-byte", &old, &new, true);
        let plan = fx.plan();
        let max = u64::from(fx.new.manifest.cdc.max);
        let image = fx.new.manifest.total_bytes();
        // The package's header (its Merkle root changed), the edited data chunk and the
        // binary's edited chunk, each at most a max-sized chunk and a neighbour the gear hash
        // splits.
        assert!(plan.download_bytes > 0);
        assert!(
            plan.download_bytes <= 6 * max,
            "{} of {image} bytes",
            plan.download_bytes
        );
        // The spec's target for a localised edit is 3% of the image.
        assert!(
            plan.download_bytes * 100 < 3 * image,
            "{} of {image} bytes is over 3%",
            plan.download_bytes
        );
        assert_eq!(plan.download_bytes + plan.reusable_bytes, image);
        let tables = fx.new.manifest.mpak_roots[0].table_len.unwrap();
        assert!(tables > 0);
        assert!(plan
            .download
            .iter()
            .any(|chunk| chunk.path == MPAK && chunk.phase == PatchPhase::Boot));
        assert!(plan
            .download
            .iter()
            .any(|chunk| chunk.path == "fixture" && chunk.phase == PatchPhase::Boot));

        let patcher = fx.patcher();
        let mut fetched = 0;
        for phase in PatchPhase::ALL {
            fetched += patcher
                .download(&plan, phase, &fx.source())
                .unwrap()
                .bytes_fetched;
        }
        assert_eq!(fetched, plan.download_bytes);
        let report = patcher
            .apply(&fx.new_build(), &trusted(), VerifyPolicy::DEV)
            .unwrap();
        assert_eq!(report.from, fx.old.manifest.manifest_hash);
        assert_eq!(report.to, fx.new.manifest.manifest_hash);
        assert_eq!(report.files_rebuilt, 2, "the package and the binary");
        assert_eq!(report.files_kept as usize, fx.new.manifest.files.len() - 2);
        assert_eq!(report.bytes_from_download, plan.download_bytes);
        assert!(report.bytes_from_install > 0);
        assert_eq!(report.installed.manifest, fx.new.manifest);
        fx.assert_installed(&fx.new);
        assert!(fx.install.join(crate::INTEGRITY_FILE).is_file());
        assert!(!patcher.work_dir().exists(), "the work folder is removed");
    }

    #[test]
    fn the_same_build_downloads_nothing_and_applies_as_a_no_op() {
        let old = cells(20);
        let fx = Fixture::new("apply-same", &old, &old, false);
        // Same inputs, same bytes: the depot holds one build.
        assert_eq!(fx.old.manifest, fx.new.manifest);
        let plan = fx.plan();
        assert!(plan.download.is_empty());
        let patcher = fx.patcher();
        let report = patcher
            .apply(&fx.new_build(), &trusted(), VerifyPolicy::DEV)
            .unwrap();
        assert_eq!(report.files_rebuilt + report.files_kept, 0);
        fx.assert_installed(&fx.old);
    }

    #[test]
    fn apply_needs_every_chunk_and_changes_nothing_without_them() {
        let fx = Fixture::new("apply-missing", &cells(30), &cells(40), false);
        let plan = fx.plan();
        assert!(plan.phase_bytes(PatchPhase::Rest) > 0);
        let patcher = fx.patcher();
        patcher
            .download(&plan, PatchPhase::Boot, &fx.source())
            .unwrap();
        let err = patcher
            .apply(&fx.new_build(), &trusted(), VerifyPolicy::DEV)
            .unwrap_err();
        assert!(err.to_string().contains("not downloaded yet"), "{err}");
        assert!(!patcher.work_dir().join(STAGING_DIR).exists());
        fx.assert_installed(&fx.old);
        // A build signed by a key the install does not trust is refused before anything.
        let other = [test_key(KeyKind::Dev, "other").public_key()];
        fx.download_all(&patcher, &plan);
        assert!(matches!(
            patcher.apply(&fx.new_build(), &other, VerifyPolicy::DEV),
            Err(PackageError::BadSignature(_))
        ));
        fx.assert_installed(&fx.old);
    }

    /// Fails after `left` fetches, as a dropped connection does.
    struct Flaky<'a> {
        inner: &'a ChunkStore,
        left: std::cell::Cell<u32>,
    }

    impl ChunkSource for Flaky<'_> {
        fn fetch(&self, chunk: &ChunkRef) -> Result<Vec<u8>, PackageError> {
            if self.left.get() == 0 {
                return Err(PackageError::Io {
                    path: "depot".into(),
                    message: "connection reset".into(),
                });
            }
            self.left.set(self.left.get() - 1);
            self.inner.fetch(chunk)
        }
    }

    #[test]
    fn an_interrupted_download_and_apply_resume_where_they_stopped() {
        let old = cells(50);
        let mut new = cells(60);
        new.push(noise(300_000, 70));
        let fx = Fixture::new("apply-resume", &old, &new, true);
        let plan = fx.plan();
        let patcher = fx.patcher();
        let source = fx.source();

        // The download drops after five chunks, and one of them is then damaged on disk.
        let flaky = Flaky {
            inner: &source,
            left: std::cell::Cell::new(5),
        };
        let mut stopped = false;
        for phase in PatchPhase::ALL {
            if patcher.download(&plan, phase, &flaky).is_err() {
                stopped = true;
                break;
            }
        }
        assert!(stopped);
        let first = &plan.download[0];
        std::fs::write(patcher.cache().chunk_path(&first.hash), b"torn").unwrap();
        let mut present = 0;
        let mut fetched = 0;
        for phase in PatchPhase::ALL {
            let report = patcher.download(&plan, phase, &source).unwrap();
            present += report.chunks_present;
            fetched += report.chunks_fetched;
        }
        assert_eq!(present, 4, "five fetched, one damaged and fetched again");
        assert_eq!(present + fetched, plan.download.len() as u32);

        // The apply stops after three files and leaves a half-written file behind.
        assert!(patcher
            .apply_until(
                &fx.new_build(),
                &trusted(),
                VerifyPolicy::DEV,
                StopAt::AfterFiles(3)
            )
            .is_err());
        fx.assert_installed(&fx.old);
        let staging = patcher.work_dir().join(STAGING_DIR);
        std::fs::write(staging.join("content/stray.part"), b"half").unwrap();

        // A new patcher (the next launch) picks it up.
        let patcher = fx.patcher();
        let report = patcher
            .apply(&fx.new_build(), &trusted(), VerifyPolicy::DEV)
            .unwrap();
        assert_eq!(report.files_resumed, 3);
        assert_eq!(
            (report.files_resumed + report.files_kept + report.files_rebuilt) as usize,
            fx.new.manifest.files.len()
        );
        fx.assert_installed(&fx.new);
    }

    #[test]
    fn a_swap_cut_between_its_renames_is_finished_or_rolled_back() {
        let fx = Fixture::new("apply-swap", &cells(80), &cells(90), false);
        let plan = fx.plan();
        let patcher = fx.patcher();
        fx.download_all(&patcher, &plan);
        assert!(patcher
            .apply_until(
                &fx.new_build(),
                &trusted(),
                VerifyPolicy::DEV,
                StopAt::MidSwap
            )
            .is_err());
        assert!(!fx.install.exists(), "cut between the two renames");
        assert_eq!(recover(&fx.install).unwrap(), Recovery::Finished);
        fx.assert_installed(&fx.new);
        assert!(!patcher.work_dir().exists());
        assert_eq!(recover(&fx.install).unwrap(), Recovery::Nothing);

        // Back to the old build by hand, then cut again and lose the new build: the old one
        // is put back.
        std::fs::remove_dir_all(&fx.install).unwrap();
        let old_build = FirstPartyDepot::build_dir(&fx.depot, &fx.old.manifest);
        install_from_depot(
            &fx.depot,
            &old_build,
            &fx.install,
            &trusted(),
            VerifyPolicy::DEV,
        )
        .unwrap();
        let patcher = fx.patcher();
        fx.download_all(&patcher, &plan);
        assert!(patcher
            .apply_until(
                &fx.new_build(),
                &trusted(),
                VerifyPolicy::DEV,
                StopAt::MidSwap
            )
            .is_err());
        std::fs::remove_dir_all(patcher.work_dir().join(STAGING_DIR)).unwrap();
        // Opening a patcher recovers first.
        let patcher = fx.patcher();
        fx.assert_installed(&fx.old);
        assert!(!patcher.work_dir().join(OLD_DIR).exists());
    }

    /// PKG-32: the swap's first rename fails, so the install is never moved. Recovery does not
    /// call that finished, keeps the staging and the downloads, and the next apply swaps
    /// without downloading again.
    #[test]
    fn a_swap_whose_first_rename_failed_is_not_finished() {
        let fx = Fixture::new("apply-first-rename", &cells(100), &cells(110), false);
        let plan = fx.plan();
        let patcher = fx.patcher();
        fx.download_all(&patcher, &plan);
        assert!(patcher
            .apply_until(
                &fx.new_build(),
                &trusted(),
                VerifyPolicy::DEV,
                StopAt::FirstRenameFails
            )
            .is_err());
        fx.assert_installed(&fx.old);
        assert_eq!(recover(&fx.install).unwrap(), Recovery::Nothing);
        fx.assert_installed(&fx.old);
        assert!(patcher.work_dir().join(STAGING_DIR).is_dir());
        assert!(plan
            .download
            .iter()
            .all(|chunk| patcher.cache().has(&chunk.hash)));
        // Opening recovers again, and the apply needs no download: nothing is fetched.
        let patcher = fx.patcher();
        let report = patcher
            .apply(&fx.new_build(), &trusted(), VerifyPolicy::DEV)
            .unwrap();
        assert!(report.files_resumed > 0, "{report:?}");
        assert_eq!(report.files_rebuilt, 0, "{report:?}");
        fx.assert_installed(&fx.new);
        assert_eq!(recover(&fx.install).unwrap(), Recovery::Nothing);
    }

    /// PKG-32: a resumed apply does not chmod a staged file that an earlier run linked from the
    /// install, so the installed file keeps its mode.
    #[cfg(unix)]
    #[test]
    fn a_resumed_apply_leaves_a_linked_files_mode() {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fixture::new("apply-link-mode", &cells(120), &cells(130), false);
        let plan = fx.plan();
        let patcher = fx.patcher();
        fx.download_all(&patcher, &plan);
        let files = fx.new.manifest.files.len() as u32;
        assert!(patcher
            .apply_until(
                &fx.new_build(),
                &trusted(),
                VerifyPolicy::DEV,
                StopAt::AfterFiles(files - 1)
            )
            .is_err());
        // A file the run linked from the install: same hash and mode in both builds.
        let staging = patcher.work_dir().join(STAGING_DIR);
        let linked = fx
            .new
            .manifest
            .files
            .iter()
            .find(|file| same_file(&staging.join(&file.path), &fx.install.join(&file.path)))
            .expect("a file linked from the install")
            .path
            .clone();
        let installed = fx.install.join(&linked);
        std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o600)).unwrap();
        patcher
            .apply(&fx.new_build(), &trusted(), VerifyPolicy::DEV)
            .unwrap();
        let mode = std::fs::metadata(fx.install.join(&linked))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{linked} was chmodded");
    }

    #[test]
    fn a_client_names_its_current_cell_from_the_new_tables_and_gets_it_first() {
        let fx = Fixture::new("apply-cell", &cells(100), &cells(110), false);
        let patcher = fx.patcher();
        let old = patcher.installed(&trusted(), VerifyPolicy::DEV).unwrap();
        assert_eq!(old.manifest, fx.old.manifest);
        // The new manifest comes from the depot, checked against its signature.
        let new = read_build(&fx.new_build(), &trusted(), VerifyPolicy::DEV).unwrap();

        // First pass: no focus yet, so the Boot phase brings the new package's tables.
        let plan = PatchPlan::plan(Some(&old.manifest), &new.manifest).unwrap();
        patcher
            .download(&plan, PatchPhase::Boot, &fx.source())
            .unwrap();
        let tables = patcher
            .package_tables(&old.manifest, &new.manifest, MPAK)
            .unwrap();
        assert_eq!(tables.asset_count(), 8);
        let mut focus = PatchFocus::new();
        focus
            .add_assets(MPAK, &tables, [(cell_asset(5), 0)])
            .unwrap();
        assert!(focus
            .add_assets(MPAK, &tables, [(AssetId::from_path("cells/none.bin"), 0)])
            .is_err());

        // Second pass: the current cell's chunks come next, and only they.
        let plan = PatchPlan::plan_with(Some(&old.manifest), &new.manifest, &focus).unwrap();
        let cell = tables.level_span(cell_asset(5), 0).unwrap();
        let report = patcher
            .download(&plan, PatchPhase::CurrentCell, &fx.source())
            .unwrap();
        assert!(report.bytes_fetched >= cell.end - cell.start);
        assert!(report.bytes_fetched < plan.download_bytes / 4);
        // The cell's bytes can be read back from what has arrived.
        let prefix = patcher
            .read_prefix(&old.manifest, &new.manifest, MPAK, cell.end)
            .err();
        assert!(prefix.is_some(), "earlier cells have not arrived");
        let mut offset = 0;
        let file = new.manifest.file(MPAK).unwrap();
        for chunk in &file.chunks {
            let range = offset..offset + u64::from(chunk.size);
            offset = range.end;
            if range.start < cell.end && cell.start < range.end {
                assert!(patcher.cache().has(&chunk.hash));
            }
        }
        assert!(plan
            .phase(PatchPhase::Rest)
            .all(|chunk| !patcher.cache().has(&chunk.hash)));

        patcher
            .download(&plan, PatchPhase::Rest, &fx.source())
            .unwrap();
        patcher
            .apply(&fx.new_build(), &trusted(), VerifyPolicy::DEV)
            .unwrap();
        fx.assert_installed(&fx.new);
    }
}
