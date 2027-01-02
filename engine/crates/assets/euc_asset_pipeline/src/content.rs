//! Content at run time. A game names one [`ContentSource`]: its `content/` folder in
//! development, or the cook's `content.mpak` in a package, on disk or, in a browser build,
//! fetched into memory. [`Content`] loads scenes, textures,
//! sounds and files from either with the same calls and gives the same IR back, so game code
//! does not know which it has.
//!
//! - From a folder, scenes import from glTF, GLB or FBX, images decode from PNG or EXR and
//!   sounds from WAV, as the cook's importers read them.
//! - From a package, a scene is its cooked record (`MSCN`) and its parts: meshes (`MSH2`),
//!   materials (`MMAT`), skeletons (`MSKL`), clips (`MANI`) and embedded textures (`MTEX`).
//!   Their reads go out together. Textures decode to 8-bit RGBA (or float for HDR), and clips
//!   to linear keys at the cook's sample rate.
//!
//! Every read goes through `euc_io`'s IO service ([`Io`]) on its own threads (inline on the
//! caller's thread in a browser build, which has none), at `Critical`
//! priority, with each asset in its streaming category. The calls block until their reads
//! finish, so a game makes them while it loads, not in a frame. A scene's parts, and the sounds
//! of [`Content::sounds`], are read together.
//!
//! [`Content::read`] gives the bytes of a file the cook packs as it is: a data file (`.ron`),
//! a baked voxel field (`.voxbaked`, APIPE-49), a chunked tilemap (`.tilechunks`, TILE-05, read
//! whole or by range through [`Content::io`]), a cooked string table (`.mloc`, UI-34), or a plain
//! file with an asset record (a font, a script, a style sheet). Files an importer reads are cooked into other formats, so asking `read` for one is an error in both modes.

#[cfg(mesh)]
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use euc_asset_db::{
    meta_path_for, types, AssetId, MetaFile, RegistryEntry, RuntimeRegistry, SubAssetIdPolicy,
};
use euc_io::package::type_code;
use euc_io::ranged::RangedBytes;
use euc_io::{
    priority, Deadline, DirMount, Io, IoConfig, IoPriority, IoRequest, IoSettings, LoadingScope,
    PackageMount, PackageReader, RequestHandle, ResidencyManager, SignatureFault, StreamCategory,
    VerifyingKey, Vfs,
};

use crate::cook::{
    check_texture_usage, decode_audio, decode_material, decode_skeleton, importer_for,
    texture_usage, CookedScene, PACKAGE_FILE,
};
use crate::ir::{SceneTexture, TextureSource};
use crate::placeholder::{
    placeholder_scene, placeholder_sound, placeholder_texture, PlaceholderKind,
};
use crate::texture::{CookedTexture, TextureFormat};
use crate::{
    decode_cooked_mesh, decode_data_texture, decode_pixel_texture, decode_sound, decode_texture,
    f16_to_f32, f32_to_f16, AssetError, AssetFormat, CompressedClip, PcmWav, Pixels, SceneIr,
    SpriteSheetIr, TextureIr, TextureUsage,
};
#[cfg(mesh)]
use crate::{import_gltf_scene, import_obj, with_lightmap_uvs, FbxWorker, LightmapUvSettings};

pub use euc_io::ranged::{DependencyIndex, DEPENDENCY_INDEX, DEPENDENCY_INDEX_TYPE};

/// Where a game's content comes from.
#[derive(Clone)]
pub enum ContentSource {
    /// The source files, as in the project: `content/`.
    Folder(PathBuf),
    /// The cook's package, `content.mpak`.
    Package(PathBuf),
    /// The cook's package, already in memory: a browser build, which has no files, fetches it
    /// whole before the game starts (IO-16). It reads as [`ContentSource::Package`] does.
    Memory(Arc<[u8]>),
    /// The cook's package in range chunks, read over HTTP a chunk at a time (IO-17): a browser
    /// build fetches its tables, then the start set ([`Content::fetch_start`]) before the game
    /// starts, and the rest as it is read. [`Content::open_trusted`] checks its signature from
    /// the tables before anything past them is fetched, and every block against its signed leaf.
    /// Opened without a key it is unverified: a block's hashes then catch a broken fetch, not a
    /// forged block (IO-22).
    ///
    /// A read of content outside the start set whose chunks are not in yet fails with
    /// `AssetError::Io(IoError::Pending)`, from every synchronous call (`read`, `read_id`,
    /// `text`, `scene`, `cooked_texture`, `sounds` and the rest) and from a request's inline
    /// wait. That read has asked for its chunks: retry it on a later frame, after
    /// [`Io::pump`] (the client pumps each frame). A threaded IO service parks such a read
    /// until something calls `pump`, so a wait on it from another thread blocks until then.
    Ranged(Arc<RangedBytes>),
}

impl PartialEq for ContentSource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Folder(a), Self::Folder(b)) | (Self::Package(a), Self::Package(b)) => a == b,
            (Self::Memory(a), Self::Memory(b)) => a == b,
            (Self::Ranged(a), Self::Ranged(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for ContentSource {}

impl fmt::Debug for ContentSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Folder(path) => f.debug_tuple("Folder").field(path).finish(),
            Self::Package(path) => f.debug_tuple("Package").field(path).finish(),
            // The length, not megabytes of bytes.
            Self::Memory(bytes) => write!(f, "Memory({} bytes)", bytes.len()),
            Self::Ranged(bytes) => write!(f, "Ranged({} bytes)", bytes.len()),
        }
    }
}

impl ContentSource {
    /// A package for a file, or for a folder that holds the cook's `content.mpak`; otherwise
    /// the folder.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        if path.is_file() {
            return Self::Package(path);
        }
        let package = path.join(PACKAGE_FILE);
        if package.is_file() {
            Self::Package(package)
        } else {
            Self::Folder(path)
        }
    }

    /// The folder or package file; for a package in memory, the cook's file name.
    pub fn path(&self) -> &Path {
        match self {
            Self::Folder(path) | Self::Package(path) => path,
            Self::Memory(_) | Self::Ranged(_) => Path::new(PACKAGE_FILE),
        }
    }

    /// True for the cook's package, on disk, in memory or over HTTP.
    pub fn is_package(&self) -> bool {
        matches!(self, Self::Package(_) | Self::Memory(_) | Self::Ranged(_))
    }
}

impl fmt::Display for ContentSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Folder(path) => write!(f, "content folder {}", path.display()),
            Self::Package(path) => write!(f, "package {}", path.display()),
            Self::Memory(bytes) => write!(
                f,
                "package {PACKAGE_FILE} in memory ({} bytes)",
                bytes.len()
            ),
            Self::Ranged(bytes) => write!(
                f,
                "package {PACKAGE_FILE} over HTTP ({} bytes)",
                bytes.len()
            ),
        }
    }
}

/// A game's content, from a folder or a package, read through the IO service.
pub struct Content {
    source: Option<ContentSource>,
    io: Io,
    /// For a package: each path it names, with the asset and its type code.
    paths: BTreeMap<String, (AssetId, u32)>,
    /// For a package with the cook's registry beside it: ids, types and redirects, and the
    /// package's row in the registry's package table.
    registry: Option<(RuntimeRegistry, u32)>,
    /// Hand out placeholders for missing or broken content (on for a folder).
    placeholders: bool,
    /// Placeholders handed out, in order.
    served: Mutex<Vec<(PlaceholderKind, String)>>,
    /// For a package over HTTP: the file ranges of the start set, once worked out.
    /// The start set's chunks, by index, once the dependency index is in.
    start: Mutex<Option<Vec<u64>>>,
}

/// How far the start set of a package over HTTP has come in ([`Content::fetch_start`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartProgress {
    /// Bytes of the start set's chunks in.
    pub bytes_in: u64,
    /// Bytes of the start set's chunks in all; 0 until the dependency index is in.
    pub bytes_total: u64,
    /// Every chunk of the start set is in: the game can start.
    pub done: bool,
}

impl Content {
    /// Opens `source` with the IO service's default settings, unverified: no signature is
    /// checked. A game's shipped content opens with [`Content::open_trusted`].
    pub fn open(source: ContentSource) -> Result<Self, AssetError> {
        Self::open_with(source, &IoSettings::default())
    }

    /// Opens `source` with these IO settings: the scheduler's threads and limits, the
    /// residency budgets, and when a package's blocks are checked. Unverified, as
    /// [`Content::open`] is; [`Content::open_trusted`] checks the package's signature.
    pub fn open_with(source: ContentSource, settings: &IoSettings) -> Result<Self, AssetError> {
        Self::open_on(source, settings, None, None)
    }

    /// [`Content::open_with`] whose package reads decode on `jobs` instead of on the IO threads
    /// (IO-12). Unverified, as [`Content::open`] is; [`Content::open_trusted`] checks the
    /// package's signature.
    pub fn open_with_jobs(
        source: ContentSource,
        settings: &IoSettings,
        jobs: Arc<euc_kernel::JobSystem>,
    ) -> Result<Self, AssetError> {
        Self::open_on(source, settings, Some(jobs), None)
    }

    /// Opens `source` only when it is a package signed with `key` that carries its block hash
    /// table (IO-37); its reads decode on `jobs` when it is given. Anything else is an error
    /// ([`euc_io::IoError::Untrusted`]), a content folder too, since a folder has no signature;
    /// there is no unverified way past it. The check comes before any block is read, and before
    /// anything past a ranged package's tables is fetched; a ranged package's pin comes before
    /// it (IO-24). Every read then checks its blocks against their signed leaves: no setting
    /// (`io.verify_blocks`) turns that off. The registry beside a package file is matched by
    /// build id alone (IO-40).
    pub fn open_trusted(
        source: ContentSource,
        settings: &IoSettings,
        jobs: Option<Arc<euc_kernel::JobSystem>>,
        key: &VerifyingKey,
    ) -> Result<Self, AssetError> {
        Self::open_on(source, settings, jobs, Some(key))
    }

    fn open_on(
        source: ContentSource,
        settings: &IoSettings,
        jobs: Option<Arc<euc_kernel::JobSystem>>,
        key: Option<&VerifyingKey>,
    ) -> Result<Self, AssetError> {
        let vfs = Vfs::new();
        // The one way a package mounts here: verified whenever there is a key.
        let mount_package = |mount: PackageMount| match key {
            Some(key) => vfs.mount_verified(mount, key, priority::BASE),
            None => Ok(vfs.mount(Box::new(mount), priority::BASE)),
        };
        let mut paths = BTreeMap::new();
        let mut registry = None;
        match &source {
            ContentSource::Folder(dir) => {
                if let Some(key) = key {
                    return Err(AssetError::Io(euc_io::IoError::Untrusted {
                        package: dir.display().to_string(),
                        key: key.id(),
                        why: SignatureFault::Folder,
                    }));
                }
                if !dir.is_dir() {
                    return Err(AssetError::Io(euc_io::IoError::NotFound(format!(
                        "content folder {}",
                        dir.display()
                    ))));
                }
                vfs.mount(Box::new(DirMount::new(dir.clone())), priority::DEV_LOOSE);
            }
            ContentSource::Memory(bytes) => {
                // The same checks as a package file (`io.verify_blocks`); no registry is beside
                // it, so it is read by path.
                let reader = PackageReader::from_shared(
                    PACKAGE_FILE,
                    Arc::clone(bytes),
                    settings.verify_blocks,
                )?;
                let mount = PackageMount::new(reader);
                paths = package_paths(&mount);
                mount_package(mount)?;
            }
            ContentSource::Ranged(bytes) => {
                // Every block is checked, whatever `io.verify_blocks` says: its bytes came over
                // the network a chunk at a time.
                let mount = PackageMount::new(PackageReader::from_ranged(Arc::clone(bytes))?);
                paths = package_paths(&mount);
                paths.remove(DEPENDENCY_INDEX);
                mount_package(mount)?;
            }
            ContentSource::Package(file) => {
                // Read with `io.backend`'s pool (IO-07).
                let mount =
                    PackageMount::open_with(file, settings.verify_blocks, settings.file_reads()?)?;
                paths = package_paths(&mount);
                let build_id = mount.reader().header().build_id;
                mount_package(mount)?;
                // The registry beside the package must list the package's build id, so a
                // registry from another cook is refused rather than read.
                let beside = file.with_extension("mreg");
                if beside.is_file() {
                    let read = RuntimeRegistry::open(&beside)?;
                    let index = read.package_index(build_id).ok_or_else(|| {
                        let listed: Vec<String> = read
                            .packages()
                            .iter()
                            .map(|p| format!("{p:032x}"))
                            .collect();
                        AssetError::Format(format!(
                            "{} lists packages [{}], not {} (build {build_id:032x})",
                            beside.display(),
                            listed.join(", "),
                            file.display()
                        ))
                    })?;
                    registry = Some((read, index));
                }
            }
        }
        let residency = Arc::new(ResidencyManager::new(settings.budgets()));
        let placeholders = !source.is_package();
        let io = Io::new(Arc::new(vfs), residency, settings.io_config());
        let io = match jobs {
            Some(jobs) => io.with_jobs(jobs),
            None => io,
        };
        Ok(Self {
            source: Some(source),
            io,
            paths,
            registry,
            placeholders,
            served: Mutex::new(Vec::new()),
            start: Mutex::new(None),
        })
    }

    /// For a package over HTTP, asks for the chunks of the start set and says how far it has
    /// come; call it each frame until [`StartProgress::done`]. The start set is `paths` with
    /// everything each needs, as the cook's dependency index records it, so an asset never
    /// arrives without its sub-assets. With no `paths` it is the cook's start set, which the
    /// index names when the cook had `cook.start_content` (IO-20); with neither, it is the whole
    /// package, or as much of it, from the start of its data, as fits the package's budget for
    /// fetched chunks (`io.web_chunk_budget_mb`, IO-21). Either way the index comes in first. A
    /// named or cooked start set larger than that budget fails, naming the setting and both
    /// sizes. A path the package does not hold fails with its name, and so
    /// does a chunk whose fetch failed (the next call asks for it again). Any other source is
    /// done at once. The start set's chunks are fetched with [`RangedBytes::prefetch`], so they
    /// are held as any chunk is, within the budget.
    pub fn fetch_start(&self, paths: &[String]) -> Result<StartProgress, AssetError> {
        let Some(ContentSource::Ranged(bytes)) = &self.source else {
            return Ok(StartProgress {
                done: true,
                ..StartProgress::default()
            });
        };
        let mut start = self.start.lock().unwrap_or_else(|p| p.into_inner());
        if start.is_none() {
            *start = match self.start_ranges(bytes, paths)? {
                Some((ranges, whole)) => Some(Self::start_chunks(bytes, &ranges, whole)?),
                None => None,
            };
        }
        let Some(chunks) = start.as_ref() else {
            return Ok(StartProgress::default());
        };
        let header = bytes.header();
        let mut progress = StartProgress::default();
        for &index in chunks {
            let Some(chunk) = header.chunk_range(index, bytes.len()) else {
                continue;
            };
            let len = chunk.end - chunk.start;
            progress.bytes_total += len;
            if bytes.prefetch(chunk.start, len)? {
                progress.bytes_in += len;
            }
        }
        progress.done = progress.bytes_in == progress.bytes_total;
        Ok(progress)
    }

    /// The chunks of the start set's `ranges`, in file order, within the package's budget for
    /// fetched chunks: the whole package (`whole`) is cut to the first chunks that fit it, and
    /// a named start set that does not fit is an error.
    fn start_chunks(
        bytes: &RangedBytes,
        ranges: &[std::ops::Range<u64>],
        whole: bool,
    ) -> Result<Vec<u64>, AssetError> {
        let header = bytes.header();
        let mut chunks = BTreeSet::new();
        for range in ranges {
            chunks.extend(
                header
                    .chunks_for(range.start, range.end - range.start)
                    .into_iter()
                    .flatten(),
            );
        }
        let size = |index: u64| {
            header
                .chunk_range(index, bytes.len())
                .map_or(0, |chunk| chunk.end - chunk.start)
        };
        let budget = bytes.limits().budget_bytes;
        let total: u64 = chunks.iter().map(|&index| size(index)).sum();
        if budget == 0 || total <= budget {
            return Ok(chunks.into_iter().collect());
        }
        if !whole {
            let mb = |b: u64| b.div_ceil(1024 * 1024);
            return Err(AssetError::Format(format!(
                "{PACKAGE_FILE}: the start content needs {} MB fetched before the start, more than io.web_chunk_budget_mb ({} MB): name less start content (in the game or in cook.start_content) or raise the setting",
                mb(total),
                mb(budget)
            )));
        }
        let mut kept = Vec::new();
        let mut held = 0;
        for index in chunks {
            held += size(index);
            if held > budget {
                break;
            }
            kept.push(index);
        }
        Ok(kept)
    }

    /// The file ranges of the start set, and whether they are the whole package (cut to the
    /// budget, not refused past it), or `None` while the dependency index is still coming.
    #[allow(clippy::type_complexity)]
    fn start_ranges(
        &self,
        bytes: &RangedBytes,
        paths: &[String],
    ) -> Result<Option<(Vec<std::ops::Range<u64>>, bool)>, AssetError> {
        let header = bytes.header();
        // To the last block's end, which the tables give, not the length the server gave.
        let whole = || {
            Ok(Some((
                std::iter::once(header.data_off..bytes.data_end()).collect(),
                true,
            )))
        };
        let mount = self.ranged_reader()?;
        let missing = |what: String| AssetError::Io(euc_io::IoError::NotFound(what));
        let Some(index_id) = mount.lookup_path(DEPENDENCY_INDEX) else {
            if paths.is_empty() {
                return whole();
            }
            return Err(missing(format!(
                "{PACKAGE_FILE} has no dependency index ({DEPENDENCY_INDEX}): cook it for the web-client target"
            )));
        };
        let span = mount.level_span(index_id, 0)?;
        match bytes.ready(span.start, span.end - span.start) {
            Ok(()) => {}
            Err(euc_io::IoError::Pending { .. }) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let index = DependencyIndex::decode(&mount.read_level(index_id, 0)?)?;
        // Named start content wins; then the cook's start set (IO-20); then the whole package.
        let mut ids: Vec<AssetId> = Vec::new();
        if paths.is_empty() {
            if index.start.is_empty() {
                return whole();
            }
            ids.extend(&index.start);
        }
        for path in paths {
            ids.extend(
                index.assets.get(path.as_str()).ok_or_else(|| {
                    missing(format!("start content {path}: not in {PACKAGE_FILE}"))
                })?,
            );
        }
        let mut ranges = Vec::new();
        for id in ids {
            for level in 0..=u8::MAX {
                if mount.level_block_count(id, level) == 0 {
                    break;
                }
                ranges.push(mount.level_span(id, level)?);
            }
        }
        Ok(Some((ranges, false)))
    }

    /// The reader of the package over HTTP this content is mounted on.
    fn ranged_reader(&self) -> Result<PackageReader, AssetError> {
        match &self.source {
            Some(ContentSource::Ranged(bytes)) => {
                Ok(PackageReader::from_ranged(Arc::clone(bytes))?)
            }
            _ => Err(AssetError::Format("not a package over HTTP".into())),
        }
    }

    /// Content with no source, for a game that loads none: every load says so.
    pub fn empty() -> Self {
        let config = IoConfig {
            threads: 1,
            ..IoConfig::default()
        };
        Self {
            source: None,
            io: Io::new(
                Arc::new(Vfs::new()),
                Arc::new(ResidencyManager::default()),
                config,
            ),
            paths: BTreeMap::new(),
            registry: None,
            placeholders: false,
            served: Mutex::new(Vec::new()),
            start: Mutex::new(None),
        }
    }

    /// Whether a missing or broken texture, scene or sound loads as a placeholder (with a
    /// logged warning) instead of failing. On for a content folder (development), off for a
    /// package, whose cook refused missing references.
    pub fn set_placeholders(&mut self, on: bool) {
        self.placeholders = on;
    }

    pub fn placeholders(&self) -> bool {
        self.placeholders
    }

    /// Every placeholder handed out so far, with the path it stood in for.
    pub fn placeholders_served(&self) -> Vec<(PlaceholderKind, String)> {
        self.served
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// A placeholder for `path` when placeholders are on and the load failed for a reason
    /// other than calling the wrong method for the file's type.
    fn fall_back<T>(
        &self,
        path: &str,
        want: &str,
        call: &str,
        kind: PlaceholderKind,
        loaded: Result<T, AssetError>,
        placeholder: impl FnOnce() -> T,
    ) -> Result<T, AssetError> {
        let err = match loaded {
            Ok(value) => return Ok(value),
            Err(err) => err,
        };
        let misuse = matches!(self.locate(path, &[want], call), Err(AssetError::Format(_)));
        if !self.placeholders || misuse {
            return Err(err);
        }
        tracing::warn!(path, error = %err, "content: drawing a {kind:?} placeholder");
        self.served
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((kind, path.to_string()));
        Ok(placeholder())
    }

    pub fn source(&self) -> Option<&ContentSource> {
        self.source.as_ref()
    }

    /// True when the content is the cook's package.
    pub fn is_cooked(&self) -> bool {
        self.source.as_ref().is_some_and(ContentSource::is_package)
    }

    /// The IO service the content reads through, for its stats and residency.
    pub fn io(&self) -> &Io {
        &self.io
    }

    /// True when `path` is in the content: for a folder, a file under it that no link along the
    /// path leads out of (IO-14).
    pub fn exists(&self, path: &str) -> bool {
        match &self.source {
            // A link out of the folder is not in the content (IO-14).
            Some(ContentSource::Folder(dir)) => {
                euc_io::file_under(dir, path).is_ok_and(|f| f.is_some())
            }
            Some(
                ContentSource::Package(_) | ContentSource::Memory(_) | ContentSource::Ranged(_),
            ) => self.paths.contains_key(path),
            None => false,
        }
    }

    /// The cook's runtime registry, for a package that has one beside it.
    pub fn registry(&self) -> Option<&RuntimeRegistry> {
        self.registry.as_ref().map(|(registry, _)| registry)
    }

    /// The registry's entry for `id`, after redirects from a moved or merged id. `None` for a
    /// content folder, a package without a registry, or an id the cook did not pack.
    pub fn resolve(&self, id: AssetId) -> Option<RegistryEntry> {
        self.registry()?.resolve(id)
    }

    /// The cooked bytes of the asset `id`, resolved through the registry, with no path
    /// lookup: what a shipping game reads by id. A content folder is read by path, so it has
    /// no ids to read.
    pub fn read_id(&self, id: AssetId) -> Result<Vec<u8>, AssetError> {
        let missing =
            |why: &str| AssetError::Io(euc_io::IoError::NotFound(format!("asset {id} ({why})")));
        let (registry, package) = match &self.source {
            Some(
                ContentSource::Package(_) | ContentSource::Memory(_) | ContentSource::Ranged(_),
            ) => self
                .registry
                .as_ref()
                .ok_or_else(|| missing("the package has no registry beside it"))?,
            Some(ContentSource::Folder(_)) => {
                return Err(missing("a content folder is read by path"))
            }
            None => return Err(missing("the game has no content source")),
        };
        let entry = registry
            .resolve(id)
            .ok_or_else(|| missing("not in the registry"))?;
        if entry.package_hint != *package {
            return Err(missing("in another package"));
        }
        let scope = LoadingScope::begin(format!("content {id}"));
        self.fetch_asset(entry.id, StreamCategory::Misc, &scope)
    }

    /// Each mesh's sub-asset `<kind>/<mesh name>` of the cooked scene at `path`, in the scene's
    /// mesh order, as a mesh processor wrote it beside the mesh (LGT-30): `None` for a mesh
    /// without one. `mesh_names` are the scene's meshes' names, as [`Content::scene`] gives
    /// them. The sub-asset id policy the cook used is the one under which the scene's own mesh
    /// ids derive. A content folder is not cooked, so it has none (every entry `None`), and so
    /// has a scene whose meshes match no policy (LGT-50).
    pub fn mesh_sub_assets(
        &self,
        path: &str,
        mesh_names: &[&str],
        kind: &str,
    ) -> Result<Vec<Option<Vec<u8>>>, AssetError> {
        let none = vec![None; mesh_names.len()];
        if self.registry.is_none() {
            return Ok(none);
        }
        let scope = LoadingScope::begin(format!("scene {path} {kind}"));
        let Found::Asset(scene) = self.locate(path, &[types::SCENE], "scene")? else {
            return Ok(none);
        };
        let bytes = self.fetch_asset(scene, StreamCategory::World, &scope)?;
        let cooked = CookedScene::decode(&bytes).map_err(|e| context(path, e))?;
        if cooked.meshes.len() != mesh_names.len() {
            return Ok(none);
        }
        let sub_path = |policy: SubAssetIdPolicy, kind: &str, i: usize| {
            let name = mesh_names[i];
            let unique = mesh_names.iter().filter(|n| **n == name).count() == 1;
            policy.sub_path(kind, i, name, unique)
        };
        let policy = [SubAssetIdPolicy::NodeName, SubAssetIdPolicy::StableIndex]
            .into_iter()
            .find(|policy| {
                cooked
                    .meshes
                    .iter()
                    .enumerate()
                    .all(|(i, id)| *id == AssetId::derive(scene, &sub_path(*policy, "mesh", i)))
            });
        let Some(policy) = policy else {
            return Ok(none);
        };
        (0..mesh_names.len())
            .map(|i| {
                let id = AssetId::derive(scene, &sub_path(policy, kind, i));
                if self.resolve(id).is_none() {
                    return Ok(None);
                }
                self.read_id(id).map(Some)
            })
            .collect()
    }

    /// A cooked collider's `.mphys` bytes, by id, for `euc_physics::CookedShapeRef::decode`
    /// (APIPE-15). A scene's colliders are its sub-assets at `collider/<mesh name>`, so the id
    /// is `AssetId::derive(scene, "collider/<mesh name>")` under the default sub-asset policy.
    /// Only a package holds them: a content folder is not cooked.
    pub fn collider(&self, id: AssetId) -> Result<Vec<u8>, AssetError> {
        let bytes = self.read_id(id)?;
        euc_physics_format::read_header(&bytes)
            .map_err(|e| AssetError::Format(format!("collider {id}: {e}")))?;
        Ok(bytes)
    }

    /// The asset id of the `MVTX` pages a texture marked virtual cooked to (APIPE-43): what the
    /// renderer's VT runtime streams by byte range (`VtOpen`, `VirtualTextures::add_streamed`).
    /// Only a package holds them: a content folder is not cooked, and a texture that is not
    /// virtual has none.
    pub fn virtual_texture(&self, path: &str) -> Result<AssetId, AssetError> {
        let id = match self.locate(path, &[types::TEXTURE], "virtual_texture")? {
            Found::Asset(id) => id,
            Found::Folder => {
                return Err(AssetError::Format(format!(
                    "{path}: a virtual texture streams from a cooked package; cook the content"
                )))
            }
        };
        let pages = crate::virtual_texture_id(id);
        let registry = self.registry.as_ref().map(|(registry, _)| registry);
        let entry = registry.and_then(|registry| {
            let entry = registry.resolve(pages)?;
            (registry.type_name(entry.type_index) == Some(types::VIRTUAL_TEXTURE)).then_some(entry)
        });
        match entry {
            Some(entry) => Ok(entry.id),
            None => Err(AssetError::Format(format!(
                "{path} has no virtual texture; set virtual: true in its .meta and cook again"
            ))),
        }
    }

    /// The bytes of a data file, a plain file, a baked voxel field (`.voxbaked`, APIPE-49), a
    /// chunked tilemap (`.tilechunks`, TILE-05) or a string table (`.mloc`, UI-34), each packed as it is (see the module notes).
    pub fn read(&self, path: &str) -> Result<Vec<u8>, AssetError> {
        let scope = LoadingScope::begin(format!("content {path}"));
        match self.locate(
            path,
            &[
                types::DATA,
                types::FILE,
                types::VOXEL_BAKED,
                types::TILE_CHUNKS,
                types::LOC_TABLE,
            ],
            "read",
        )? {
            Found::Folder => self.fetch_path(path, StreamCategory::Misc, &scope),
            Found::Asset(id) => self.fetch_asset(id, StreamCategory::Misc, &scope),
        }
    }

    /// A data file or a plain file as UTF-8 text.
    pub fn text(&self, path: &str) -> Result<String, AssetError> {
        String::from_utf8(self.read(path)?)
            .map_err(|_| AssetError::Format(format!("{path} is not UTF-8 text")))
    }

    /// A scene with its meshes, materials, textures, skins and clips. With placeholders on, a
    /// missing or broken scene is a magenta unit box ([`placeholder_scene`]), which has no
    /// skin or clips; [`Self::require_scene`] fails instead.
    pub fn scene(&self, path: &str) -> Result<SceneIr, AssetError> {
        let loaded = self.load_scene(path);
        self.fall_back(
            path,
            types::SCENE,
            "scene",
            PlaceholderKind::Scene,
            loaded,
            || placeholder_scene(&stem(path)),
        )
    }

    /// As [`Self::scene`], but a missing or broken scene is an error naming `path` even with
    /// placeholders on: for a file the game can't go on without, such as a character whose
    /// skin and clips it reads next.
    pub fn require_scene(&self, path: &str) -> Result<SceneIr, AssetError> {
        self.load_scene(path)
    }

    fn load_scene(&self, path: &str) -> Result<SceneIr, AssetError> {
        self.load_scene_as(path, false).map(|loaded| loaded.scene)
    }

    /// A scene to draw while its large textures stream in (IO-27): as [`Self::scene`], but
    /// each embedded texture the release cook split into mip levels (IO-06) comes as its mip
    /// tail, with its [`StreamedTexture`] at the same index of [`StreamedScene::textures`].
    /// Hand each to an `euc_io::LevelStreamer` and upload the texture again from
    /// `CookedTexture::from_stream_levels` as its levels arrive. A content folder's scene, and
    /// every texture of one level, comes whole with `None` beside it; an external image is
    /// `None` too, and streams through [`Self::streamed_texture`] of its path.
    pub fn streamed_scene(&self, path: &str) -> Result<StreamedScene, AssetError> {
        self.load_scene_as(path, true)
    }

    fn load_scene_as(&self, path: &str, tails: bool) -> Result<StreamedScene, AssetError> {
        let scope = LoadingScope::begin(format!("scene {path}"));
        let StreamedScene {
            mut scene,
            textures,
        } = match self.locate(path, &[types::SCENE], "scene")? {
            Found::Folder => {
                let scene = self.folder_scene(path, &scope)?;
                StreamedScene {
                    textures: vec![None; scene.textures.len()],
                    scene,
                }
            }
            Found::Asset(id) => self.cooked_scene(path, id, tails, &scope)?,
        };
        // An 8-bit image is sRGB when the scene uses it as colour, as the cook treats it.
        for texture in &mut scene.textures {
            if let TextureSource::Embedded(image) = &mut texture.source
                && matches!(image.pixels, Pixels::Rgba8(_))
            {
                image.srgb = texture.usage.is_srgb();
            }
        }
        Ok(StreamedScene { scene, textures })
    }

    /// A standalone image. 8-bit pixels are sRGB when the image is colour, by its importer's
    /// `usage` setting or its name ([`texture_usage`]). With placeholders on, a missing or
    /// broken image is a magenta checker ([`placeholder_texture`]).
    pub fn texture(&self, path: &str) -> Result<TextureIr, AssetError> {
        let loaded = self.load_texture(path);
        self.fall_back(
            path,
            types::TEXTURE,
            "texture",
            PlaceholderKind::Texture,
            loaded,
            || placeholder_texture(&stem(path)),
        )
    }

    /// A texture as cooked, for upload to the GPU as it is: its block format (BC7, BC5,
    /// RGBA16F or RGBA8) and every mip, with nothing decoded. A folder image is not cooked, so
    /// it comes as one level of RGBA8 (sRGB for colour) or RGBA16F. With placeholders on, a
    /// missing or broken image is the magenta checker.
    pub fn cooked_texture(&self, path: &str) -> Result<CookedTexture, AssetError> {
        let loaded = self.load_cooked_texture(path);
        self.fall_back(
            path,
            types::TEXTURE,
            "cooked_texture",
            PlaceholderKind::Texture,
            loaded,
            || uncooked(&placeholder_texture(&stem(path))),
        )
    }

    fn load_cooked_texture(&self, path: &str) -> Result<CookedTexture, AssetError> {
        match self.locate(path, &[types::TEXTURE], "cooked_texture")? {
            Found::Folder => {
                let (texture, usage) = self.load_folder_texture(path)?;
                Ok(uncooked_as(&texture, Some(usage)))
            }
            Found::Asset(id) => {
                let scope = LoadingScope::begin(format!("texture {path}"));
                self.fetch_texture(id, path, &scope)
            }
        }
    }

    /// The package levels `id` is stored in: 1 for one not split, or not in a package.
    fn levels_of(&self, id: AssetId) -> usize {
        self.io
            .vfs()
            .asset_levels(id)
            .map_or(1, |sizes| sizes.len())
    }

    /// A cooked texture whole: one level, or every level of a texture the cook split into
    /// mip levels (IO-06), asked for at once and put back together.
    fn fetch_texture(
        &self,
        id: AssetId,
        path: &str,
        scope: &LoadingScope,
    ) -> Result<CookedTexture, AssetError> {
        let levels = self
            .io
            .vfs()
            .asset_levels(id)
            .map_or(1, |sizes| sizes.len());
        if levels <= 1 {
            let bytes = self.fetch_asset(id, StreamCategory::Textures, scope)?;
            return CookedTexture::decode(&bytes).map_err(|e| context(path, e.into()));
        }
        let handles: Vec<RequestHandle> = (0..levels)
            .map(|level| {
                self.io.request(
                    IoRequest::asset(id, level as u8, IoPriority::Critical)
                        .with_deadline(Deadline::Asap)
                        .with_category(StreamCategory::Textures),
                )
            })
            .collect();
        let mut parts = Vec::with_capacity(levels);
        for handle in handles {
            parts.push(handle.wait(scope)?);
        }
        self.io.residency().remove(id);
        CookedTexture::from_stream_levels(&parts).map_err(|e| context(path, e.into()))
    }

    /// A cooked scene's meshes to stream by distance (IO-26), in the scene's mesh order: each
    /// mesh's id, its level 0 (the coarsest LOD of a mesh the cook split, or the whole mesh)
    /// and each level's geometric error. Hand [`StreamedMesh::asset`] to an
    /// `euc_io::LevelStreamer` to load the finer LODs as they are needed; each level's bytes
    /// read with [`crate::decode_cooked_mesh`]. A content folder's scene is not cooked: its
    /// meshes come whole, with nothing to stream.
    pub fn streamed_scene_meshes(&self, path: &str) -> Result<Vec<StreamedMesh>, AssetError> {
        let scope = LoadingScope::begin(format!("scene {path} meshes"));
        let Found::Asset(scene) = self.locate(path, &[types::SCENE], "scene")? else {
            let scene = self.scene(path)?;
            return Ok(scene
                .meshes
                .into_iter()
                .map(|mesh| StreamedMesh {
                    id: None,
                    coarsest: mesh,
                    errors_m: vec![0.0],
                })
                .collect());
        };
        let bytes = self.fetch_asset(scene, StreamCategory::World, &scope)?;
        let cooked = CookedScene::decode(&bytes).map_err(|e| context(path, e))?;
        let reads: Vec<(AssetId, RequestHandle)> = cooked
            .meshes
            .iter()
            .map(|id| (*id, self.request_asset(*id, StreamCategory::Geometry)))
            .collect();
        reads
            .into_iter()
            .map(|(id, handle)| {
                let bytes = self
                    .claim(id, handle, &scope)
                    .map_err(|e| context(&format!("{path} (mesh {id})"), e))?;
                Ok(StreamedMesh {
                    id: Some(id),
                    coarsest: decode_cooked_mesh(&bytes).map_err(|e| context(path, e))?,
                    errors_m: crate::mesh_lod::mesh_level_errors(&bytes)
                        .map_err(|e| context(path, e))?,
                })
            })
            .collect()
    }

    /// A texture to stream by distance (IO-06): its id and level 0 only, which for a texture
    /// the cook split into mip levels is its mip tail, with the larger side of every level.
    /// Hand [`StreamedTexture::asset`] to an `euc_io::LevelStreamer` to load the larger mips
    /// as they are needed, and put each run of levels together with
    /// `CookedTexture::from_stream_levels`. A texture that is one level (small, cooked with
    /// `cook.stream_tail_px` 0, or a folder image) comes whole, and has nothing to stream.
    pub fn streamed_texture(&self, path: &str) -> Result<StreamedTexture, AssetError> {
        let loaded = self.load_streamed_texture(path);
        self.fall_back(
            path,
            types::TEXTURE,
            "streamed_texture",
            PlaceholderKind::Texture,
            loaded,
            || StreamedTexture::whole(None, uncooked(&placeholder_texture(&stem(path)))),
        )
    }

    fn load_streamed_texture(&self, path: &str) -> Result<StreamedTexture, AssetError> {
        match self.locate(path, &[types::TEXTURE], "streamed_texture")? {
            Found::Folder => self
                .load_cooked_texture(path)
                .map(|texture| StreamedTexture::whole(None, texture)),
            Found::Asset(id) => {
                let scope = LoadingScope::begin(format!("texture {path}"));
                let levels = self
                    .io
                    .vfs()
                    .asset_levels(id)
                    .map_or(1, |sizes| sizes.len());
                let bytes = self.fetch_asset(id, StreamCategory::Textures, &scope)?;
                let tail = CookedTexture::decode(&bytes).map_err(|e| context(path, e.into()))?;
                Ok(StreamedTexture {
                    id: Some(id),
                    level_sides: euc_asset_format::stream_level_sides(
                        tail.width.max(tail.height),
                        levels,
                    ),
                    tail,
                })
            }
        }
    }

    /// A folder image and its usage, from its name and `.meta` only: `Content` reads no
    /// project settings, so an image that is `Pixel` only by `cook.color_images` reads as
    /// `Color`, with the same texels.
    fn load_folder_texture(&self, path: &str) -> Result<(TextureIr, TextureUsage), AssetError> {
        let scope = LoadingScope::begin(format!("texture {path}"));
        let bytes = self.fetch_path(path, StreamCategory::Textures, &scope)?;
        let importer = self.folder_meta(path, &scope).map(|meta| meta.importer);
        check_texture_usage(importer.as_ref()).map_err(|e| context(path, e))?;
        let usage = texture_usage(path, importer.as_ref());
        let mut texture = match usage {
            TextureUsage::Data => decode_data_texture(&bytes).map_err(|e| context(path, e))?,
            TextureUsage::Pixel => decode_pixel_texture(&bytes).map_err(|e| context(path, e))?,
            _ => decode_texture(&bytes)?,
        };
        texture.name = stem(path);
        if matches!(texture.pixels, Pixels::Rgba8(_)) {
            texture.srgb = usage.is_srgb();
        }
        Ok((texture, usage))
    }

    fn load_texture(&self, path: &str) -> Result<TextureIr, AssetError> {
        let scope = LoadingScope::begin(format!("texture {path}"));
        match self.locate(path, &[types::TEXTURE], "texture")? {
            Found::Folder => self.load_folder_texture(path).map(|(texture, _)| texture),
            Found::Asset(id) => {
                let cooked = self.fetch_texture(id, path, &scope)?;
                texture_ir(&cooked).map_err(|e| context(path, e))
            }
        }
    }

    /// A sprite sheet (APIPE-17, APIPE-18): from a folder, imported from its `.sheet.json` or
    /// `.msheet` and PNG as the cook imports it; from a package, its cooked record.
    pub fn sprite_sheet(&self, path: &str) -> Result<SpriteSheetIr, AssetError> {
        let scope = LoadingScope::begin(format!("sprite sheet {path}"));
        match self.locate(path, &[types::SPRITE_SHEET], "sprite_sheet")? {
            Found::Folder => {
                let bytes = self.fetch_path(path, StreamCategory::Textures, &scope)?;
                let importer = self.folder_meta(path, &scope).map(|meta| meta.importer);
                let (sheet, _) = crate::sheet_manifest::import_sheet(
                    path,
                    &bytes,
                    importer.as_ref(),
                    &mut |rel: &str| self.fetch_path(rel, StreamCategory::Textures, &scope),
                )?;
                Ok(sheet)
            }
            Found::Asset(id) => {
                let bytes = self.fetch_asset(id, StreamCategory::Textures, &scope)?;
                SpriteSheetIr::decode(&bytes).map_err(|e| context(path, e.into()))
            }
        }
    }

    /// A sound's PCM.
    pub fn sound(&self, path: &str) -> Result<PcmWav, AssetError> {
        Ok(self.sounds(&[path])?.remove(0))
    }

    /// Several sounds' PCM, in order; cooked media is decoded whole. With placeholders on, a
    /// missing or broken sound is a short click ([`placeholder_sound`]).
    pub fn sounds(&self, paths: &[&str]) -> Result<Vec<PcmWav>, AssetError> {
        self.sounds_media(paths)?
            .into_iter()
            .zip(paths)
            .map(|(media, path)| match media.into_pcm() {
                Ok(wav) => Ok(wav),
                // Packets that fail to decode fall back like a header that fails to parse.
                Err(err) => self.fall_back(
                    path,
                    types::AUDIO,
                    "sound",
                    PlaceholderKind::Sound,
                    Err(context(path, err)),
                    placeholder_sound,
                ),
            })
            .collect()
    }

    /// Several sounds as the audio engine loads them, in order. Every read is sent before the
    /// first is waited for. A cooked package's sounds are `EAM1` media, handed over as they
    /// are (Opus streams; APIPE-08); a loose WAV, FLAC, Ogg or MP3 file is
    /// decoded to PCM (all but WAV need the `sounds` feature). With placeholders on, a missing or
    /// broken sound is a short click ([`placeholder_sound`]).
    pub fn sounds_media(&self, paths: &[&str]) -> Result<Vec<SoundMedia>, AssetError> {
        let scope = LoadingScope::begin(format!("{} sounds", paths.len()));
        let mut reads = Vec::with_capacity(paths.len());
        for path in paths {
            let read = match self.locate(path, &[types::AUDIO], "sound") {
                Ok(Found::Folder) => Ok((None, self.request_path(path, StreamCategory::Audio))),
                Ok(Found::Asset(id)) => {
                    Ok((Some(id), self.request_asset(id, StreamCategory::Audio)))
                }
                Err(err) => Err(err),
            };
            reads.push(read);
        }
        paths
            .iter()
            .zip(reads)
            .map(|(path, read)| {
                let loaded = read.and_then(|read| match read {
                    (None, handle) => decode_sound(
                        AssetFormat::of(Path::new(path)).unwrap_or(AssetFormat::Wav),
                        &handle.wait(&scope)?,
                    )
                    .map(SoundMedia::Pcm)
                    .map_err(|e| context(path, e)),
                    (Some(id), handle) => SoundMedia::from_cooked(self.claim(id, handle, &scope)?)
                        .map_err(|e| context(path, e)),
                });
                match loaded {
                    Ok(media) => Ok(media),
                    Err(err) => self
                        .fall_back(
                            path,
                            types::AUDIO,
                            "sound",
                            PlaceholderKind::Sound,
                            Err(err),
                            placeholder_sound,
                        )
                        .map(SoundMedia::Pcm),
                }
            })
            .collect()
    }

    /// Where `path` is, checked against the types the caller loads.
    fn locate(&self, path: &str, want: &[&str], call: &str) -> Result<Found, AssetError> {
        let wrong = |type_id: &str| {
            let call_for = match type_id {
                types::SCENE => "scene",
                types::TEXTURE => "texture",
                types::AUDIO => "sound",
                types::SPRITE_SHEET => "sprite_sheet",
                _ => "read",
            };
            AssetError::Format(format!(
                "{path} is a {type_id}; load it with Content::{call_for}, not Content::{call}"
            ))
        };
        match &self.source {
            None => Err(AssetError::Io(euc_io::IoError::NotFound(format!(
                "{path} (the game has no content source)"
            )))),
            Some(ContentSource::Folder(_)) => {
                let type_id = importer_for(path).map_or(types::FILE, |(type_id, _, _)| type_id);
                if want.contains(&type_id) {
                    Ok(Found::Folder)
                } else {
                    Err(wrong(type_id))
                }
            }
            Some(
                package @ (ContentSource::Package(_)
                | ContentSource::Memory(_)
                | ContentSource::Ranged(_)),
            ) => {
                let (id, code) = self.paths.get(path).copied().ok_or_else(|| {
                    AssetError::Io(euc_io::IoError::NotFound(format!(
                        "{path} in {}",
                        package.path().display()
                    )))
                })?;
                if want.iter().any(|type_id| type_code(type_id) == code) {
                    return Ok(Found::Asset(id));
                }
                let known = [
                    types::SCENE,
                    types::TEXTURE,
                    types::AUDIO,
                    types::SPRITE_SHEET,
                    types::DATA,
                    types::FILE,
                    types::VOXEL_BAKED,
                    types::TILE_CHUNKS,
                    types::LOC_TABLE,
                ];
                let type_id = known
                    .into_iter()
                    .find(|type_id| type_code(type_id) == code)
                    .unwrap_or("another type");
                Err(wrong(type_id))
            }
        }
    }

    fn request_path(&self, path: &str, category: StreamCategory) -> RequestHandle {
        self.io.request(
            IoRequest::path(path, IoPriority::Critical)
                .with_deadline(Deadline::Asap)
                .with_category(category),
        )
    }

    fn request_asset(&self, id: AssetId, category: StreamCategory) -> RequestHandle {
        self.io.request(
            IoRequest::asset(id, 0, IoPriority::Critical)
                .with_deadline(Deadline::Asap)
                .with_category(category),
        )
    }

    /// [`Self::request_asset`] for an asset's finest package level: the last of a mesh the
    /// cook split into LODs (IO-26), level 0 of anything else.
    fn request_finest(&self, id: AssetId, category: StreamCategory) -> RequestHandle {
        let finest = self
            .io
            .vfs()
            .asset_levels(id)
            .map_or(0, |sizes| sizes.len().saturating_sub(1));
        self.io.request(
            IoRequest::asset(id, finest as u8, IoPriority::Critical)
                .with_deadline(Deadline::Asap)
                .with_category(category),
        )
    }

    fn fetch_path(
        &self,
        path: &str,
        category: StreamCategory,
        scope: &LoadingScope,
    ) -> Result<Vec<u8>, AssetError> {
        Ok(self.request_path(path, category).wait(scope)?)
    }

    /// At most `max` bytes from the start of `path`: a loose file is read only that far.
    #[cfg(mesh)]
    fn fetch_path_prefix(
        &self,
        path: &str,
        max: u64,
        category: StreamCategory,
        scope: &LoadingScope,
    ) -> Result<Vec<u8>, AssetError> {
        let request = IoRequest {
            source: euc_io::IoSource::Path {
                path: path.to_string(),
                offset: 0,
                len: Some(max),
            },
            ..IoRequest::path(path, IoPriority::Critical)
        }
        .with_deadline(Deadline::Asap)
        .with_category(category);
        Ok(self.io.request(request).wait(scope)?)
    }

    fn fetch_asset(
        &self,
        id: AssetId,
        category: StreamCategory,
        scope: &LoadingScope,
    ) -> Result<Vec<u8>, AssetError> {
        self.claim(id, self.request_asset(id, category), scope)
    }

    /// The bytes of an asset read. They are decoded and handed to the caller, so the
    /// residency manager stops counting them.
    fn claim(
        &self,
        id: AssetId,
        handle: RequestHandle,
        scope: &LoadingScope,
    ) -> Result<Vec<u8>, AssetError> {
        let bytes = handle.wait(scope)?;
        self.io.residency().remove(id);
        Ok(bytes)
    }

    /// The `.meta` beside a source file, when it has one.
    fn folder_meta(&self, path: &str, scope: &LoadingScope) -> Option<MetaFile> {
        let meta = meta_path_for(Path::new(path));
        let meta = meta.to_str()?;
        let bytes = self.fetch_path(meta, StreamCategory::Misc, scope).ok()?;
        MetaFile::parse(std::str::from_utf8(&bytes).ok()?, meta).ok()
    }

    /// The OBJ import's `.mtl` reader: each read is at most `limit + 1` bytes, through the IO
    /// service (APIPE-36).
    #[cfg(mesh)]
    fn mtl_reader<'a>(
        &'a self,
        scope: &'a LoadingScope,
    ) -> impl FnMut(&str, usize) -> Result<Vec<u8>, AssetError> + 'a {
        move |rel: &str, limit: usize| {
            self.fetch_path_prefix(rel, limit as u64 + 1, StreamCategory::Geometry, scope)
        }
    }

    /// A folder's source scene: imported, with the lightmap UVs its `.meta` asks for on its meshes
    /// (LGT-71), as its cook lays them out.
    #[cfg(mesh)]
    fn folder_scene(&self, path: &str, scope: &LoadingScope) -> Result<SceneIr, AssetError> {
        let mut scene = self.import_scene(path, scope)?;
        let importer = self.folder_meta(path, scope).map(|meta| meta.importer);
        let uvs =
            LightmapUvSettings::from_importer(importer.as_ref()).map_err(|e| context(path, e))?;
        for mesh in &mut scene.meshes {
            let laid_out = match with_lightmap_uvs(mesh, &uvs).map_err(|e| context(path, e))? {
                Cow::Owned(lit) => Some(lit),
                Cow::Borrowed(_) => None,
            };
            if let Some(lit) = laid_out {
                *mesh = lit;
            }
        }
        Ok(scene)
    }

    /// Imports a source scene, reading its buffers and images through the IO service.
    #[cfg(mesh)]
    fn import_scene(&self, path: &str, scope: &LoadingScope) -> Result<SceneIr, AssetError> {
        let bytes = self.fetch_path(path, StreamCategory::World, scope)?;
        let format = AssetFormat::of(Path::new(path));
        if format == Some(AssetFormat::Fbx) {
            return FbxWorker::find()?.import(&bytes);
        }
        if format == Some(AssetFormat::Obj) {
            // Each `.mtl` is read only up to what is left of the import's cap (APIPE-36).
            return import_obj(path, &bytes, &mut self.mtl_reader(scope));
        }
        import_gltf_scene(path, &bytes, &mut |rel: &str| {
            self.fetch_path(rel, StreamCategory::Geometry, scope)
        })
    }

    /// A build without `mesh` has no scene importers: a source scene is an error naming it.
    #[cfg(not(mesh))]
    fn folder_scene(&self, path: &str, _scope: &LoadingScope) -> Result<SceneIr, AssetError> {
        Err(crate::scene_import::mesh_off(path))
    }

    /// A cooked scene and its parts, every part's read sent before the first is waited for.
    /// A cooked scene and, with `tails`, each split embedded texture as its tail and its
    /// streaming record; without, every texture whole.
    fn cooked_scene(
        &self,
        path: &str,
        id: AssetId,
        tails: bool,
        scope: &LoadingScope,
    ) -> Result<StreamedScene, AssetError> {
        let bytes = self.fetch_asset(id, StreamCategory::World, scope)?;
        let cooked = CookedScene::decode(&bytes).map_err(|e| context(path, e))?;
        let ask = |ids: &[AssetId], category: StreamCategory| -> Vec<(AssetId, RequestHandle)> {
            ids.iter()
                .map(|id| (*id, self.request_asset(*id, category)))
                .collect()
        };
        let embedded: Vec<AssetId> = cooked
            .textures
            .iter()
            .filter(|texture| texture.external.is_none())
            .map(|texture| texture.id)
            .collect();
        // A mesh's finest level: the whole mesh when the cook split it into LODs (IO-26).
        let meshes: Vec<(AssetId, RequestHandle)> = cooked
            .meshes
            .iter()
            .map(|id| (*id, self.request_finest(*id, StreamCategory::Geometry)))
            .collect();
        let materials = ask(&cooked.materials, StreamCategory::Misc);
        let textures = ask(&embedded, StreamCategory::Textures);
        let skins = ask(&cooked.skins, StreamCategory::Animation);
        let clips = ask(&cooked.animations, StreamCategory::Animation);
        let part = |(id, handle): (AssetId, RequestHandle)| -> Result<Vec<u8>, AssetError> {
            self.claim(id, handle, scope)
                .map_err(|e| context(&format!("{path} (part {id})"), e))
        };
        let decoded = |e| context(path, e);

        let texture_ids: Vec<AssetId> = cooked.textures.iter().map(|t| t.id).collect();
        let mut scene = SceneIr {
            name: cooked.name.clone(),
            nodes: cooked.nodes.clone(),
            roots: cooked.roots.clone(),
            ..SceneIr::default()
        };
        for read in meshes {
            scene
                .meshes
                .push(decode_cooked_mesh(&part(read)?).map_err(decoded)?);
        }
        for read in materials {
            scene
                .materials
                .push(decode_material(&part(read)?, &texture_ids).map_err(decoded)?);
        }
        let mut textures = textures.into_iter();
        let mut streamed = Vec::with_capacity(cooked.textures.len());
        for texture in &cooked.textures {
            let mut stream = None;
            let source = match &texture.external {
                Some(external) => TextureSource::External(external.clone()),
                None => {
                    let read = textures.next().expect("one read per embedded texture");
                    let levels = self.levels_of(texture.id);
                    // A texture the cook split into mip levels (IO-06) is read whole unless
                    // the caller streams it: level 0 is only its mip tail (IO-27; before, a
                    // cooked scene's large embedded textures came back as their tails).
                    let image = if levels > 1 && !tails {
                        drop(read);
                        self.fetch_texture(texture.id, path, scope)?
                    } else {
                        CookedTexture::decode(&part(read)?).map_err(|e| decoded(e.into()))?
                    };
                    if levels > 1 {
                        stream = Some(StreamedTexture {
                            id: Some(texture.id),
                            level_sides: euc_asset_format::stream_level_sides(
                                image.width.max(image.height),
                                levels,
                            ),
                            tail: image.clone(),
                        });
                    }
                    TextureSource::Embedded(texture_ir(&image).map_err(decoded)?)
                }
            };
            streamed.push(stream);
            scene.textures.push(SceneTexture {
                name: texture.name.clone(),
                source,
                usage: texture.usage,
            });
        }
        for read in skins {
            scene
                .skins
                .push(decode_skeleton(&part(read)?).map_err(decoded)?);
        }
        for read in clips {
            let clip = CompressedClip::decode(&part(read)?).map_err(decoded)?;
            scene.animations.push(clip.to_ir());
        }
        let materials = scene.materials.len();
        if scene
            .meshes
            .iter()
            .flat_map(|mesh| &mesh.submeshes)
            .any(|submesh| submesh.material.is_some_and(|m| m as usize >= materials))
        {
            return Err(context(
                path,
                AssetError::Format("a submesh names a material the scene does not have".into()),
            ));
        }
        Ok(StreamedScene {
            scene,
            textures: streamed,
        })
    }
}

enum Found {
    Folder,
    Asset(AssetId),
}

/// Each path a package names, with its asset and type code.
fn package_paths(mount: &PackageMount) -> BTreeMap<String, (AssetId, u32)> {
    mount
        .reader()
        .assets()
        .filter_map(|asset| Some((asset.path?, (asset.id, asset.type_code))))
        .collect()
}

/// A scene read for streaming ([`Content::streamed_scene`], IO-27).
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedScene {
    /// The scene, each split embedded texture as its mip tail.
    pub scene: SceneIr,
    /// Per scene texture, its streaming record when it is split into levels; `None` for one
    /// that came whole, and for an external image.
    pub textures: Vec<Option<StreamedTexture>>,
}

/// A mesh read for streaming by distance ([`Content::streamed_scene_meshes`], IO-26).
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedMesh {
    /// The cooked mesh asset; `None` for a content folder's mesh, which has nothing to stream.
    pub id: Option<AssetId>,
    /// Level 0: the coarsest LOD, or the whole mesh when it is one level.
    pub coarsest: crate::MeshIr,
    /// Each level's geometric error in metres in the mesh's space, level 0 first; the finest
    /// is 0. One entry when the mesh is one level.
    pub errors_m: Vec<f32>,
}

impl StreamedMesh {
    /// Levels the mesh is stored in.
    pub fn levels(&self) -> usize {
        self.errors_m.len()
    }

    /// The mesh as a streamer's asset, drawn at `scale` inside a bounding sphere at `center`
    /// of `radius`; `None` when it has nothing to stream.
    pub fn asset(
        &self,
        center: [f64; 3],
        radius: f32,
        scale: f32,
    ) -> Option<euc_io::StreamedAsset> {
        let id = self.id.filter(|_| self.levels() > 1)?;
        Some(euc_io::StreamedAsset {
            id,
            category: StreamCategory::Geometry,
            center,
            radius,
            detail_m: self.errors_m.iter().map(|e| e * scale).collect(),
        })
    }
}

/// A texture read for streaming by distance ([`Content::streamed_texture`], IO-06).
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedTexture {
    /// The cooked asset, `None` for a folder image or a placeholder, which have nothing to
    /// stream.
    pub id: Option<AssetId>,
    /// Level 0: the mip tail of a split texture, or the whole texture.
    pub tail: CookedTexture,
    /// The larger side in pixels of each level, level 0 first; one entry when the texture is
    /// one level.
    pub level_sides: Vec<u32>,
}

impl StreamedTexture {
    fn whole(id: Option<AssetId>, texture: CookedTexture) -> Self {
        Self {
            id,
            level_sides: vec![texture.width.max(texture.height)],
            tail: texture,
        }
    }

    /// Levels the texture is stored in.
    pub fn levels(&self) -> usize {
        self.level_sides.len()
    }

    /// The texture as a streamer's asset, laid `world_size_m` across a bounding sphere at
    /// `center` of `radius`; `None` when it has nothing to stream.
    pub fn asset(
        &self,
        center: [f64; 3],
        radius: f32,
        world_size_m: f32,
    ) -> Option<euc_io::StreamedAsset> {
        let id = self.id.filter(|_| self.levels() > 1)?;
        Some(euc_io::StreamedAsset {
            id,
            category: StreamCategory::Textures,
            center,
            radius,
            detail_m: euc_io::streaming::texel_sizes(world_size_m, &self.level_sides),
        })
    }
}

/// An image as a one-level cooked texture: RGBA8 (sRGB for colour) or RGBA16F.
fn uncooked(texture: &TextureIr) -> CookedTexture {
    uncooked_as(texture, None)
}

/// [`uncooked`], reporting `usage` when the folder read worked out a data or pixel image.
fn uncooked_as(texture: &TextureIr, known: Option<TextureUsage>) -> CookedTexture {
    let (format, usage, data) = match &texture.pixels {
        Pixels::Rgba8(texels) => (
            if texture.srgb {
                TextureFormat::Rgba8Srgb
            } else {
                TextureFormat::Rgba8
            },
            if texture.srgb {
                TextureUsage::Color
            } else {
                TextureUsage::Linear
            },
            texels.clone(),
        ),
        Pixels::RgbaF32(texels) => (
            TextureFormat::Rgba16F,
            TextureUsage::Linear,
            texels
                .iter()
                .flat_map(|v| f32_to_f16(*v).to_le_bytes())
                .collect(),
        ),
    };
    let usage = match known {
        Some(known @ (TextureUsage::Data | TextureUsage::Pixel)) => known,
        _ => usage,
    };
    CookedTexture {
        name: texture.name.clone(),
        format,
        usage,
        width: texture.width,
        height: texture.height,
        mips: vec![data],
    }
}

/// A cooked texture's top level as an image: 8-bit RGBA (block formats decoded), or float
/// for RGBA16F, BC6H and RGB9E5; sRGB where the format is.
pub(crate) fn texture_ir(cooked: &CookedTexture) -> Result<TextureIr, AssetError> {
    let (pixels, srgb) = match cooked.format {
        TextureFormat::Rgba16F | TextureFormat::Bc6h | TextureFormat::Rgb9e5 => (
            Pixels::RgbaF32(
                cooked
                    .level_rgba16f(0)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| f16_to_f32(u16::from_le_bytes(*c)))
                    .collect(),
            ),
            false,
        ),
        format => (Pixels::Rgba8(cooked.level_rgba8(0)?), format.is_srgb()),
    };
    Ok(TextureIr {
        name: cooked.name.clone(),
        width: cooked.width,
        height: cooked.height,
        pixels,
        srgb,
    })
}

fn context(path: &str, error: AssetError) -> AssetError {
    match error {
        AssetError::Io(_) => error,
        other => AssetError::Format(format!("{path}: {other}")),
    }
}

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

/// A sound as `Content` hands it to the audio engine.
#[derive(Clone, Debug)]
pub enum SoundMedia {
    /// Decoded samples: a loose WAV, a placeholder, or a package cooked before APIPE-08.
    Pcm(PcmWav),
    /// Cooked `EAM1` media, as the cook wrote it.
    Encoded {
        bytes: std::sync::Arc<[u8]>,
        codec: euc_audio_codec::MediaCodec,
        /// The loop start Opus media carries, in its frames.
        loop_start: Option<u64>,
    },
}

impl SoundMedia {
    fn from_cooked(bytes: Vec<u8>) -> Result<Self, AssetError> {
        if !bytes.starts_with(&euc_audio_codec::MAGIC) {
            return decode_audio(&bytes).map(SoundMedia::Pcm);
        }
        let bad = |e: euc_audio_codec::CodecError| AssetError::Format(format!("audio: {}", e.0));
        let format = euc_audio_codec::media_format(&bytes).map_err(bad)?;
        let loop_start = match format.codec {
            euc_audio_codec::MediaCodec::Opus => {
                euc_audio_codec::OpusInfo::parse(&bytes)
                    .map_err(bad)?
                    .loop_start
            }
            _ => None,
        };
        Ok(SoundMedia::Encoded {
            bytes: bytes.into(),
            codec: format.codec,
            loop_start,
        })
    }

    /// The sound decoded whole.
    pub fn into_pcm(self) -> Result<PcmWav, AssetError> {
        match self {
            SoundMedia::Pcm(wav) => Ok(wav),
            SoundMedia::Encoded { bytes, .. } => decode_audio(&bytes),
        }
    }
}

#[cfg(all(test, mesh))]
mod tests {
    use super::*;

    /// PR #1015 review C2: every cooked format reads back as an image, float for the HDR
    /// formats and sRGB exactly where the format is.
    #[test]
    fn texture_ir_reads_every_format() {
        for format in TextureFormat::ALL {
            let cooked = CookedTexture {
                name: "t".into(),
                format,
                usage: crate::TextureUsage::Linear,
                width: 4,
                height: 4,
                mips: vec![vec![0; format.level_bytes(4, 4).unwrap()]],
            };
            let ir = texture_ir(&cooked).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            let hdr = matches!(
                format,
                TextureFormat::Rgba16F | TextureFormat::Bc6h | TextureFormat::Rgb9e5
            );
            assert_eq!(matches!(ir.pixels, Pixels::RgbaF32(_)), hdr, "{format:?}");
            assert_eq!(ir.srgb, format.is_srgb(), "{format:?}");
            assert_eq!((ir.width, ir.height), (4, 4));
        }
    }

    /// APIPE-36: the OBJ import's `.mtl` read through the IO service stops at its bound. The file
    /// is 64 GiB and sparse, so reading it whole would not finish.
    /// Unix only: there `set_len` makes a sparse file; on NTFS it may reserve the full 64 GiB.
    #[cfg(unix)]
    #[test]
    fn a_bounded_path_fetch_reads_only_its_bound() {
        // Removed even when an assert fails: a full-size file would be left behind otherwise.
        struct RemoveOnDrop(std::path::PathBuf);
        impl Drop for RemoveOnDrop {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("euc-content-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _remove = RemoveOnDrop(dir.clone());
        std::fs::File::create(dir.join("huge.mtl"))
            .unwrap()
            .set_len(64 << 30)
            .unwrap();
        let content = Content::open(ContentSource::Folder(dir.clone())).unwrap();
        let scope = LoadingScope::begin("test");
        let bytes = content
            .fetch_path_prefix("huge.mtl", 4097, StreamCategory::Geometry, &scope)
            .unwrap();
        assert_eq!(bytes.len(), 4097);
    }

    /// APIPE-36: the IO service's `.mtl` callback passes the import's bound: a limit of 100
    /// reads 101 bytes of a 10,000-byte file.
    #[test]
    fn the_content_mtl_callback_reads_only_its_bound() {
        let dir = std::env::temp_dir().join(format!("euc-content-mtl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("big.mtl"), vec![b'#'; 10_000]).unwrap();
        let content = Content::open(ContentSource::Folder(dir.clone())).unwrap();
        let scope = LoadingScope::begin("test");
        let bytes = content.mtl_reader(&scope)("big.mtl", 100).unwrap();
        assert_eq!(bytes.len(), 101);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// APIPE-37: a build without `import` links no image codec, refuses source images by naming the
/// feature, and loads everything a cooked package holds.
#[cfg(all(test, not(import)))]
mod without_import {
    use euc_io::package::{PackageAsset, PackageWriter};
    use serde_json::Value;

    use super::*;
    use crate::sprite_sheet::tests::{aseprite, frame};
    use crate::{
        decode_exr, decode_jpeg_texture, decode_ktx2, decode_png, decode_png_texture, encode_exr,
        encode_jpeg, encode_png, ClipIr, ClipMode, SheetLayout,
    };

    /// The start of a PNG: enough for every sniffing path to take it for one.
    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0,
        0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0,
    ];
    const EXR: &[u8] = &[0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0];
    const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0, 16];
    const KTX2: &[u8] = &[
        0xab, b'K', b'T', b'X', b' ', b'2', b'0', 0xbb, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0,
    ];

    #[track_caller]
    fn names_the_feature<T: fmt::Debug>(result: Result<T, AssetError>) {
        let err = result.unwrap_err().to_string();
        assert!(err.contains("`import` feature"), "{err}");
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-no-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn source_images_are_refused_naming_the_feature() {
        names_the_feature(decode_png(PNG));
        names_the_feature(encode_png(1, 1, &[0; 4]));
        names_the_feature(decode_png_texture(PNG));
        names_the_feature(decode_exr(EXR));
        names_the_feature(encode_exr(1, 1, &[0.0; 4], true));
        names_the_feature(decode_jpeg_texture(JPEG));
        names_the_feature(encode_jpeg(1, 1, &[0; 4], 90));
        names_the_feature(decode_ktx2(KTX2));
        for bytes in [PNG, EXR, JPEG, KTX2] {
            names_the_feature(decode_texture(bytes));
        }
        names_the_feature(decode_pixel_texture(PNG));
        names_the_feature(decode_data_texture(PNG));

        let dir = folder("source");
        std::fs::create_dir_all(dir.join("chars")).unwrap();
        std::fs::write(dir.join("chars/hero.png"), PNG).unwrap();
        let sheet = aseprite(vec![frame([0, 0, 2, 1], [0, 0], [2, 1], 100)], Value::Null);
        std::fs::write(
            dir.join("chars/hero.sheet.json"),
            serde_json::to_vec(&sheet).unwrap(),
        )
        .unwrap();
        let mut content = Content::open(ContentSource::Folder(dir.clone())).unwrap();
        content.set_placeholders(false);
        names_the_feature(content.texture("chars/hero.png"));
        names_the_feature(content.cooked_texture("chars/hero.png"));
        names_the_feature(content.sprite_sheet("chars/hero.sheet.json"));
        // In development the texture draws its placeholder instead, as a broken one does.
        content.set_placeholders(true);
        let placeholder = content.texture("chars/hero.png").unwrap();
        assert_eq!(placeholder.name, "hero");
        assert_eq!(
            content.placeholders_served(),
            [(PlaceholderKind::Texture, "chars/hero.png".to_string())]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cooked_package_loads_without_importers() {
        let texture = CookedTexture {
            name: "tiles".into(),
            format: TextureFormat::Rgba8Srgb,
            usage: TextureUsage::Color,
            width: 2,
            height: 1,
            mips: vec![vec![10, 20, 30, 255, 40, 50, 60, 255]],
        };
        let sheet = SpriteSheetIr {
            rgba: vec![1, 2, 3, 255, 4, 5, 6, 255],
            texture_size: [2, 1],
            directions: 1,
            first: 0.0,
            clockwise: true,
            layout: SheetLayout::Grid {
                frame: [1, 1],
                anchor: [0, 1],
            },
            clips: vec![ClipIr {
                name: "walk".into(),
                durations_ms: vec![100, 100],
                mode: ClipMode::Forward,
                repeat: None,
                events: Vec::new(),
            }],
            marks: Vec::new(),
        };
        let sound = euc_audio_codec::encode_media(
            euc_audio_codec::MediaCodec::Pcm16,
            &[0.0, 0.5, -0.5, 0.25],
            1,
            48_000,
        )
        .unwrap();
        let assets = [
            ("art/tiles.png", types::TEXTURE, texture.encode()),
            ("chars/hero.sheet.json", types::SPRITE_SHEET, sheet.encode()),
            ("sounds/step.wav", types::AUDIO, sound),
            ("config/game.ron", types::DATA, b"(speed: 3)".to_vec()),
        ];
        let mut writer = PackageWriter::new(7, 0);
        for (path, type_name, bytes) in assets {
            writer
                .add(PackageAsset {
                    id: AssetId::derive(AssetId::default(), path),
                    type_name: type_name.into(),
                    path: Some(path.into()),
                    locality: 0,
                    levels: vec![bytes],
                })
                .unwrap();
        }
        let dir = folder("package");
        let file = dir.join(PACKAGE_FILE);
        writer.write_to(&file).unwrap();

        let content = Content::open(ContentSource::Package(file)).unwrap();
        assert_eq!(content.cooked_texture("art/tiles.png").unwrap(), texture);
        let image = content.texture("art/tiles.png").unwrap();
        assert_eq!(image.pixels, Pixels::Rgba8(texture.mips[0].clone()));
        assert!(image.srgb);
        assert_eq!(
            content.sprite_sheet("chars/hero.sheet.json").unwrap(),
            sheet
        );
        match &content.sounds_media(&["sounds/step.wav"]).unwrap()[0] {
            SoundMedia::Encoded { codec, .. } => {
                assert_eq!(*codec, euc_audio_codec::MediaCodec::Pcm16)
            }
            other => panic!("cooked sound is not media: {other:?}"),
        }
        assert_eq!(content.read("config/game.ron").unwrap(), b"(speed: 3)");
        assert!(content.placeholders_served().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
