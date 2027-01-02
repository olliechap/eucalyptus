//! Cooking: every source under a content folder is imported, processed for a [`CookTarget`]
//! and stored in the derived-data cache. The asset database's rules run once the metrics are
//! extracted, against the project's budget profiles. A release cook runs the ship rules,
//! refuses when anything blocks (an unapproved generated or third-party asset, a missing
//! licence, an error), and writes an `.mpak` package, its `.mreg` runtime registry, a
//! manifest and the licence report. A playtest cook writes the same files and reports
//! ship-blockers without refusing them.
//!
//! Each source cooks as a pure step keyed by its bytes, the files it read, the importer and
//! processor versions, and the target. Steps run in parallel on kernel jobs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use euc_asset_db::{
    load_budget_profiles, metrics, relative, types, AssetDb, AssetDbError, AssetId, ContentHash,
    CookTargetKey, CookedEntry, EdgeKind, EntryFlags, ImporterMeta, MetadataMap, Origin,
    RegistryWriter, Severity, SubAssetIdPolicy, Trigger, ValidationReport, BUDGET_PROFILES_PATH,
    META_EXTENSION,
};
use euc_io::package::{PackageAsset, PackageWriter};
use euc_io::IoSettings;
use euc_kernel::JobSystem;
use euc_reflect::settings::SettingValue;
use serde::Serialize;

#[cfg(mesh)]
use crate::anim::compress_clip;
use crate::anim::{AnimSettings, ANIM_PROCESSOR_VERSION};
use crate::audio_cook::{cook_sound, host_math_hex, AudioCookSettings, OpusCookSettings};
use crate::codec::{Reader, Writer};
#[cfg(mesh)]
use crate::collider_cook::{
    collider_host_math_hex, collider_key, cook_collider, ColliderAssetSettings,
    ColliderCookSettings, CollisionMode,
};
use crate::ddc::{CacheKey, DdcError, DdcStats, DerivedDataCache, SharedCache, StepRunner};
use crate::generate::{GenerateReport, SourceGenerator};
use crate::ir::{AlphaMode, MaterialIr, NodeIr, SkeletonIr, TextureRef, TextureUsage};
#[cfg(mesh)]
use crate::ir::{SceneIr, TextureSource};
#[cfg(mesh)]
use crate::lightmap_uvs::{with_lightmap_uvs, LightmapUvSettings, LIGHTMAP_UVS_VERSION};
#[cfg(mesh)]
use crate::mesh::{encode_cooked_mesh, optimize_mesh};
use crate::mesh::{
    MESHLET_CONE_WEIGHT, MESHLET_MAX_TRIANGLES, MESHLET_MAX_VERTICES, MESH_PROCESSOR_VERSION,
};
use crate::mesh_processor::{processors_key, MeshProcessor};
use crate::settings::{ColorImages, CookExecution, PipelineSettings};
use crate::texture::{
    cook_texture_with, Compression, TextureCookOptions, TEXTURE_PROCESSOR_VERSION,
};
use crate::vt_cook::{
    cook_virtual, virtual_address, virtual_texture_id, VirtualRequest, VtCookSettings,
    VIRTUAL_TEXTURE_SUB_PATH, VT_COOK_VERSION,
};
use crate::Bc7Quality;
use crate::{
    decode_data_texture, decode_ktx2, decode_pixel_texture, decode_sound, decode_texture, is_ktx2,
    scan_all_files, AssetError, AssetFormat, FBX_IMPORTER_VERSION, GLTF_IMPORTER_VERSION,
    MSHEET_IMPORTER_VERSION, OBJ_IMPORTER_VERSION, SPRITE_SHEET_IMPORTER_VERSION,
};
#[cfg(mesh)]
use crate::{gltf_import, FbxWorker};

/// Version of the cook step itself (record layout, scene and material formats, the metrics
/// a record holds, which files it packs).
pub const COOK_VERSION: u32 = 3;
/// The cooked scene format's version. Version 2 keeps every node field and lists the scene's
/// meshes and textures, so a scene loads back from a package (`crate::content`).
const MSCN_VERSION: u16 = 2;
const IMAGE_IMPORTER_VERSION: u32 = 1;
/// 2: sounds cook to `EAM1` media, PCM16 or Opus (APIPE-08).
const AUDIO_IMPORTER_VERSION: u32 = 2;
const DATA_IMPORTER_VERSION: u32 = 1;

/// Where a release cook writes, relative to the project root.
pub const COOKED_DIR: &str = ".eucalyptus/cooked";

/// The package a release or playtest cook writes in `<out>/<target>/`.
pub const PACKAGE_FILE: &str = "content.mpak";
/// The runtime registry beside the package: every packaged asset's id, type and package, so
/// a shipping game resolves ids without the asset database
/// ([`euc_asset_db::RuntimeRegistry`]).
pub const REGISTRY_FILE: &str = "content.mreg";
/// The cook's manifest beside the package: every artifact with its type, path, hash and size.
pub const COOK_MANIFEST_FILE: &str = "manifest.ron";
/// The folder beside the package that holds the content's notices as they are: licence texts
/// (`LICENSE*`, `LICENCE*`, `COPYING*`, `COPYRIGHT*`, `NOTICE*`, `UNLICENSE*`, `OFL*`), credits
/// (`CREDITS*`, `AUTHORS*`) and the source list (`assets.json`), at their content paths.
/// Packaging ships them beside the package.
pub const NOTICES_DIR: &str = "notices";

/// The licence report a release or playtest cook writes beside its manifest: one row per
/// source with provenance (`asset`, `licence`, `attribution` and where it came from), the
/// list packaging's notices read with `--content-licences`.
pub const LICENCE_REPORT_JSON: &str = "licences.json";
/// The same report for a person, with the ship-blocking findings.
pub const LICENCE_REPORT_MD: &str = "licences.md";

/// What a cook is for: platform, quality tier, role and the processing they imply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookTarget {
    /// `editor`, `pc-client`, `pc-server`.
    pub name: String,
    pub platform: String,
    pub tier: String,
    pub role: String,
    pub compression: Compression,
    pub mips: bool,
    /// Servers skip textures and audio.
    pub textures: bool,
    pub audio: bool,
    /// The package is laid out in range chunks of `cook.web_range_chunk_kb` (APIPE-38), so a
    /// browser reads it with HTTP range requests (IO-17).
    pub range_chunks: bool,
}

impl CookTarget {
    pub const PRESETS: [&'static str; 5] = [
        "editor",
        "pc-client",
        "pc-server",
        "web-client",
        "web-client-etc2",
    ];

    /// Fast cooks for the studio: uncompressed textures.
    pub fn editor() -> Self {
        Self {
            name: "editor".into(),
            platform: "pc".into(),
            tier: "high".into(),
            role: "editor".into(),
            compression: Compression::Uncompressed,
            mips: true,
            textures: true,
            audio: true,
            range_chunks: false,
        }
    }

    /// The PC game: BC7 and BC5 textures.
    pub fn pc_client() -> Self {
        Self {
            name: "pc-client".into(),
            role: "client".into(),
            compression: Compression::Block,
            ..Self::editor()
        }
    }

    /// A headless server: no textures or audio.
    pub fn pc_server() -> Self {
        Self {
            name: "pc-server".into(),
            role: "server".into(),
            textures: false,
            audio: false,
            ..Self::editor()
        }
    }

    /// A game in a browser (APIPE-38): BC7, BC5 and BC6H textures as on PC, which desktop
    /// Chrome samples as they are where the adapter has `texture-compression-bc`; on one without
    /// it the renderer decodes them on the CPU at load (`upload_cooked_texture`), so the package
    /// holds one copy. Sounds stay Opus, which the browser decodes through WebCodecs (AUD-20).
    /// The package is laid out in range chunks for HTTP range reads.
    pub fn web_client() -> Self {
        Self {
            name: "web-client".into(),
            platform: "web".into(),
            range_chunks: true,
            ..Self::pc_client()
        }
    }

    /// A game in a browser on an adapter without `texture-compression-bc` (phones, ARM
    /// Chromebooks; APIPE-50, reviews/apipe50-encoder-ruling.md): ETC2 for colour and linear
    /// textures, EAC RG11 for normal maps and RGB9E5 for HDR, laid out in range chunks as
    /// `web-client` is. The page picks this package where the adapter has
    /// `texture-compression-etc2` and not BC.
    pub fn web_client_etc2() -> Self {
        Self {
            name: "web-client-etc2".into(),
            compression: Compression::Etc2,
            ..Self::web_client()
        }
    }

    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "editor" => Some(Self::editor()),
            "pc-client" => Some(Self::pc_client()),
            "pc-server" => Some(Self::pc_server()),
            "web-client" => Some(Self::web_client()),
            "web-client-etc2" => Some(Self::web_client_etc2()),
            _ => None,
        }
    }

    pub(crate) fn fingerprint(&self) -> Vec<u8> {
        // Range chunks name themselves only when on, so every other target keeps its key.
        let chunks = if self.range_chunks {
            "|range-chunks"
        } else {
            ""
        };
        format!(
            "{}|{}|{}|{}|{:?}|{}|{}|{}{chunks}",
            self.name,
            self.platform,
            self.tier,
            self.role,
            self.compression,
            self.mips,
            self.textures,
            self.audio
        )
        .into_bytes()
    }

    /// The asset database's key for this target.
    pub fn key(&self) -> CookTargetKey {
        CookTargetKey(ContentHash::of(&self.fingerprint()).prefix_u64())
    }
}

/// Development cooks warn and carry on; release cooks block and write a package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookMode {
    Development,
    /// A build for playtesters: the ship rules run and are reported, errors refuse the cook,
    /// ship-blockers (unapproved content, a missing licence) do not. Writes a package.
    Playtest,
    Release,
}

impl CookMode {
    pub fn as_str(self) -> &'static str {
        match self {
            CookMode::Development => "development",
            CookMode::Playtest => "playtest",
            CookMode::Release => "release",
        }
    }

    /// Release and playtest cooks write a package.
    pub fn packages(self) -> bool {
        self != CookMode::Development
    }

    fn trigger(self) -> Trigger {
        match self {
            CookMode::Development => Trigger::PreCook,
            CookMode::Playtest | CookMode::Release => Trigger::PreShip,
        }
    }

    /// True when a finding of `severity` refuses this cook.
    fn refuses(self, severity: Severity) -> bool {
        match self {
            CookMode::Development => false,
            CookMode::Playtest => severity == Severity::Error,
            CookMode::Release => severity >= Severity::Error,
        }
    }
}

/// One cooked output.
#[derive(Clone, Debug, PartialEq)]
pub struct Artifact {
    pub id: AssetId,
    /// The source it came from (itself for a source's main output).
    pub source: AssetId,
    pub type_id: String,
    pub name: String,
    /// `mesh/Body` for a sub-asset.
    pub sub_path: Option<String>,
    pub bytes: Vec<u8>,
    pub hash: ContentHash,
    pub cache_hit: bool,
}

/// One source's cook.
#[derive(Clone, Debug, Default)]
pub struct SourceCook {
    pub id: AssetId,
    pub path: String,
    pub artifacts: Vec<Artifact>,
    /// Content paths the import read or names (buffers, external images).
    pub references: Vec<String>,
    pub metrics: MetadataMap,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    /// `Some` when `cook.verify_sample_pct` picked it to be cooked twice: whether the second,
    /// uncached cook gave the same artifacts.
    pub verified: Option<bool>,
}

/// What a cook did.
#[derive(Clone, Debug)]
pub struct CookReport {
    pub target: String,
    pub mode: CookMode,
    pub sources: Vec<SourceCook>,
    pub validation: ValidationReport,
    /// Cache counters for this cook.
    pub ddc: DdcStats,
    /// The shared cache this cook read (`ddc.shared_url`), and whether it wrote to it.
    pub shared_cache: Option<(String, bool)>,
    /// Why the shared cache was not used, when `ddc.shared_url` is set and it could not be.
    pub shared_cache_warning: Option<String>,
    pub package: Option<PathBuf>,
    /// The runtime registry beside the package ([`REGISTRY_FILE`]).
    pub registry: Option<PathBuf>,
    pub manifest: Option<PathBuf>,
    /// The licence report (`licences.json`), for release and playtest cooks.
    pub licences: Option<PathBuf>,
    /// The content's notices copied beside the package ([`NOTICES_DIR`]), as content paths.
    pub notices: Vec<String>,
    /// The host maths fingerprint the audio steps were keyed on (APIPE-08), in hex.
    pub host_math: String,
    /// The host maths fingerprint the hull and decompose collider steps were keyed on
    /// (APIPE-15), in hex.
    pub host_math_collider: String,
    /// What the source generators wrote before the cook read its sources (PROC-22).
    pub generated: GenerateReport,
    /// Files with a `.meta` that could not be read, and why, one line each: they have no record
    /// and were not cooked, and the `.meta` is as it was (ADB-16). Each is one of
    /// [`Self::errors`].
    pub unread: Vec<String>,
}

/// What [`Cooker::register_sources`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegisteredSources {
    /// The importable sources, sorted by path.
    pub ids: Vec<AssetId>,
    /// Files with a `.meta` that could not be read, whatever their format, and why, one line
    /// each. None of them was registered, since a new id would have replaced the `.meta`.
    pub unread: Vec<String>,
}

/// What [`Cooker::double_cook`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DoubleCookReport {
    pub target: String,
    /// Sources cooked twice.
    pub sources: usize,
    /// Artifacts the first cook produced.
    pub artifacts: usize,
    /// One line per source whose two cooks differ. Any line blocks a release.
    pub mismatches: Vec<String>,
    /// Sources that failed the same way both times: content errors, not determinism ones.
    pub errors: Vec<String>,
}

impl DoubleCookReport {
    pub fn ok(&self) -> bool {
        self.mismatches.is_empty()
    }

    /// Short lines for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "double cook for {}: {} sources, {} artifacts, {} determinism mismatches",
            self.target,
            self.sources,
            self.artifacts,
            self.mismatches.len()
        )];
        out.extend(self.mismatches.iter().map(|m| format!("mismatch {m}")));
        out.extend(self.errors.iter().map(|e| format!("error {e}")));
        out
    }
}

impl CookReport {
    pub fn artifacts(&self) -> impl Iterator<Item = &Artifact> {
        self.sources.iter().flat_map(|s| &s.artifacts)
    }

    pub fn errors(&self) -> Vec<String> {
        let cooked = self
            .sources
            .iter()
            .filter_map(|s| s.error.as_ref().map(|e| format!("{}: {e}", s.path)));
        self.unread.iter().cloned().chain(cooked).collect()
    }

    /// Short lines for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "{} cook for {}: {} sources, {} artifacts, cache {} hits / {} misses",
            self.mode.as_str(),
            self.target,
            self.sources.len(),
            self.artifacts().count(),
            self.ddc.hits,
            self.ddc.misses
        )];
        out.extend(self.generated.lines());
        out.extend(self.unread.iter().map(|line| format!("error {line}")));
        if let Some((address, write)) = &self.shared_cache {
            out.push(format!(
                "shared cache {address} ({}): {} hits, {} misses, {} uploads, {} bytes down, \
                 {} bytes up, {} errors",
                if *write {
                    "read and write"
                } else {
                    "read only"
                },
                self.ddc.shared_hits,
                self.ddc.shared_misses,
                self.ddc.shared_puts,
                self.ddc.bytes_down,
                self.ddc.bytes_up,
                self.ddc.shared_errors + self.ddc.shared_corrupt
            ));
            if self.ddc.shared_dropped > 0 {
                out.push(format!(
                    "warning shared cache: {} writes dropped (the write queue was full or the \
                     cache stopped answering); later cooks will miss them",
                    self.ddc.shared_dropped
                ));
            }
        }
        if let Some(warning) = &self.shared_cache_warning {
            out.push(format!("warning shared cache: {warning}"));
        }
        let paths: BTreeMap<AssetId, &str> = self
            .sources
            .iter()
            .map(|s| (s.id, s.path.as_str()))
            .collect();
        // Notes are counted per rule and message; anything worse is listed per asset.
        let mut notes: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for result in &self.validation.results {
            if result.severity == Severity::Info {
                *notes
                    .entry((result.rule.as_str(), result.message.as_str()))
                    .or_default() += 1;
                continue;
            }
            let asset = paths
                .get(&result.asset)
                .map(|path| path.to_string())
                .unwrap_or_else(|| result.asset.to_string());
            out.push(format!(
                "{} {} {asset}: {}",
                result.severity.as_str(),
                result.rule,
                result.message
            ));
        }
        for ((rule, message), count) in notes {
            out.push(format!(
                "info {rule}: {count} {}: {message}",
                if count == 1 { "asset" } else { "assets" }
            ));
        }
        for source in &self.sources {
            out.extend(
                source
                    .warnings
                    .iter()
                    .map(|w| format!("warning {}: {w}", source.path)),
            );
        }
        out.extend(self.errors().into_iter().map(|e| format!("error {e}")));
        if let Some(path) = &self.package {
            out.push(format!("package {}", path.display()));
        }
        if let Some(path) = &self.licences {
            out.push(format!("licences {}", path.display()));
        }
        if !self.notices.is_empty() {
            out.push(format!(
                "notices {} {}",
                self.notices.len(),
                if self.notices.len() == 1 {
                    "file"
                } else {
                    "files"
                }
            ));
        }
        out
    }
}

/// The version of the `.voxbaked` row, which packs a baked voxel field as it is (APIPE-49).
pub const VOXEL_BAKED_IMPORTER_VERSION: u32 = 1;

/// The version of the `.tilechunks` row, which packs a chunked tilemap as it is (TILE-05).
pub const TILE_CHUNKS_IMPORTER_VERSION: u32 = 1;

/// The version of the `.mloc` row, which packs a cooked string table as it is (UI-34).
pub const LOC_TABLE_IMPORTER_VERSION: u32 = 1;

/// The importer that reads a path: (asset type, importer name, importer version).
pub fn importer_for(path: &str) -> Option<(&'static str, &'static str, u32)> {
    match AssetFormat::of(Path::new(path))? {
        AssetFormat::Gltf | AssetFormat::Glb => Some((types::SCENE, "gltf", GLTF_IMPORTER_VERSION)),
        AssetFormat::Fbx => Some((types::SCENE, "fbx", FBX_IMPORTER_VERSION)),
        AssetFormat::Png => Some((types::TEXTURE, "png", IMAGE_IMPORTER_VERSION)),
        AssetFormat::Exr => Some((types::TEXTURE, "exr", IMAGE_IMPORTER_VERSION)),
        AssetFormat::Jpeg => Some((types::TEXTURE, "jpeg", IMAGE_IMPORTER_VERSION)),
        AssetFormat::Ktx2 => Some((types::TEXTURE, "ktx2", IMAGE_IMPORTER_VERSION)),
        AssetFormat::Obj => Some((types::SCENE, "obj", OBJ_IMPORTER_VERSION)),
        AssetFormat::Wav => Some((types::AUDIO, "wav", AUDIO_IMPORTER_VERSION)),
        AssetFormat::Flac => Some((types::AUDIO, "flac", AUDIO_IMPORTER_VERSION)),
        AssetFormat::Ogg => Some((types::AUDIO, "ogg", AUDIO_IMPORTER_VERSION)),
        AssetFormat::Mp3 => Some((types::AUDIO, "mp3", AUDIO_IMPORTER_VERSION)),
        AssetFormat::Ron => Some((types::DATA, "ron", DATA_IMPORTER_VERSION)),
        AssetFormat::SpriteSheet => Some((
            types::SPRITE_SHEET,
            "sprite_sheet",
            SPRITE_SHEET_IMPORTER_VERSION,
        )),
        AssetFormat::SheetManifest => {
            Some((types::SPRITE_SHEET, "msheet", MSHEET_IMPORTER_VERSION))
        }
        AssetFormat::VoxelBaked => {
            Some((types::VOXEL_BAKED, "voxbaked", VOXEL_BAKED_IMPORTER_VERSION))
        }
        AssetFormat::TileChunks => Some((
            types::TILE_CHUNKS,
            "tilechunks",
            TILE_CHUNKS_IMPORTER_VERSION,
        )),
        AssetFormat::LocTable => Some((types::LOC_TABLE, "mloc", LOC_TABLE_IMPORTER_VERSION)),
        _ => None,
    }
}

/// How a standalone image is used: the importer setting `usage`, else its name (`_n`,
/// `_normal` mean a normal map), else colour. EXR defaults to linear. `usage: "data"` marks a
/// data image and `usage: "pixel"` a pixel image; no name suffix does.
pub fn texture_usage(path: &str, importer: Option<&ImporterMeta>) -> TextureUsage {
    texture_usage_in(path, importer, ColorImages::Filtered)
}

/// [`texture_usage`] with the project's `cook.color_images`: `Exact` turns the colour fallback
/// into [`TextureUsage::Pixel`]. The order is the importer's `usage`, then the name rules,
/// then the project default, then colour.
pub fn texture_usage_in(
    path: &str,
    importer: Option<&ImporterMeta>,
    color_images: ColorImages,
) -> TextureUsage {
    if let Some(usage) = explicit_usage(importer) {
        return usage;
    }
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if stem.ends_with("_n") || stem.ends_with("_normal") || stem.ends_with("_nrm") {
        TextureUsage::Normal
    } else if path.to_ascii_lowercase().ends_with(".exr") {
        TextureUsage::Linear
    } else if color_images == ColorImages::Exact {
        TextureUsage::Pixel
    } else {
        TextureUsage::Color
    }
}

/// Refuses an image whose `.meta` sets `usage` to anything [`TextureUsage::parse`] does not
/// know (APIPE-35), such as `"pixle"`, rather than falling back to the name rules.
pub fn check_texture_usage(importer: Option<&ImporterMeta>) -> Result<(), AssetError> {
    let Some(value) = importer.and_then(|i| i.settings.get("usage")) else {
        return Ok(());
    };
    match value.as_str() {
        Some(text) if TextureUsage::parse(text).is_some() => Ok(()),
        _ => Err(AssetError::Format(format!(
            "usage {value:?} is not color, normal, linear, data or pixel"
        ))),
    }
}

/// The importer's own `usage` setting, when it names one.
fn explicit_usage(importer: Option<&ImporterMeta>) -> Option<TextureUsage> {
    importer
        .and_then(|i| i.settings.get("usage"))
        .and_then(SettingValue::as_str)
        .and_then(TextureUsage::parse)
}

/// Imports, processes and caches sources.
pub struct Cooker {
    project_root: PathBuf,
    content_root: PathBuf,
    ddc: Arc<DerivedDataCache>,
    settings: PipelineSettings,
    /// Why `ddc.shared_url` is set but not in use (a read-only machine that cannot reach it).
    shared_warning: Option<String>,
    /// Shared with each cook's `Ctx`, so a texture spreads its blocks over the same pool.
    jobs: Arc<JobSystem>,
    gate: Arc<MemoryGate>,
    #[cfg(mesh)]
    fbx: Option<FbxWorker>,
    anim: AnimSettings,
    /// `io.zstd_level`: the zstd level `content.mpak`'s blocks are written at; 0 stores them raw.
    zstd_level: u8,
    /// The `snd.opus_*` settings the audio steps read.
    opus: OpusCookSettings,
    /// The `physics.cook_*` settings the collider steps read.
    #[cfg(mesh)]
    colliders: ColliderCookSettings,
    /// The renderer's `r.vt.page_size`, which virtual textures cook at (APIPE-43).
    vt: VtCookSettings,
    /// Steps that write sources before each cook reads them (PROC-22).
    generators: Vec<Box<dyn SourceGenerator>>,
    /// Steps that make sub-assets from each cooked mesh (LGT-30).
    mesh_processors: Vec<Arc<dyn MeshProcessor>>,
}

/// What one cook step can see.
struct Ctx {
    content_root: PathBuf,
    ddc: Arc<DerivedDataCache>,
    target: CookTarget,
    #[cfg(mesh)]
    fbx: Option<FbxWorker>,
    anim: AnimSettings,
    policy: SubAssetIdPolicy,
    /// Source path -> id, for references to other sources.
    ids: BTreeMap<String, AssetId>,
    /// Cook without reading or writing the cache: the second cook of a verify sample.
    fresh: bool,
    gate: Arc<MemoryGate>,
    opus: OpusCookSettings,
    #[cfg(mesh)]
    colliders: ColliderCookSettings,
    /// `cook.color_images`, from the pipeline settings.
    color_images: ColorImages,
    /// `cook.bc7_quality`, from the pipeline settings (APIPE-14).
    bc7_quality: Bc7Quality,
    /// `cook.vt_fallback_px`, from the pipeline settings (APIPE-43).
    vt_fallback_px: u32,
    /// The renderer's page size virtual textures cook at (APIPE-43).
    vt: VtCookSettings,
    /// The cook's pool, for the blocks of one texture (APIPE-14).
    jobs: Arc<JobSystem>,
    /// The mesh processors, in the order added, and the runner their steps run on (LGT-30).
    mesh_processors: Vec<Arc<dyn MeshProcessor>>,
    runner: Arc<StepRunner>,
}

impl Ctx {
    /// The texture encoder options the settings choose.
    fn texture_options(&self) -> TextureCookOptions {
        TextureCookOptions {
            bc7: self.bc7_quality,
            jobs: Some(Arc::clone(&self.jobs)),
        }
    }
}

/// Admission control for `cook.max_memory_gb`: a step waits while the estimates of the steps
/// running would pass the cap with its own. A step whose estimate alone passes it runs once
/// nothing else holds memory.
pub struct MemoryGate {
    cap: u64,
    state: Mutex<GateState>,
    freed: Condvar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GateStats {
    /// Highest total of the estimates held at once.
    pub peak: u64,
    /// Steps that had to wait for memory.
    pub waits: u64,
}

#[derive(Default)]
struct GateState {
    held: u64,
    stats: GateStats,
}

/// Memory one cook step holds until it is dropped.
pub struct MemoryPermit<'a> {
    gate: &'a MemoryGate,
    bytes: u64,
}

impl MemoryGate {
    pub fn new(cap: u64) -> Self {
        Self {
            cap: cap.max(1),
            state: Mutex::new(GateState::default()),
            freed: Condvar::new(),
        }
    }

    pub fn cap(&self) -> u64 {
        self.cap
    }

    /// Waits until `bytes` fits under the cap, or nothing else is held.
    pub fn acquire(&self, bytes: u64) -> MemoryPermit<'_> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.held > 0 && state.held + bytes > self.cap {
            state.stats.waits += 1;
            while state.held > 0 && state.held + bytes > self.cap {
                state = self.freed.wait(state).unwrap_or_else(|p| p.into_inner());
            }
        }
        state.held += bytes;
        state.stats.peak = state.stats.peak.max(state.held);
        MemoryPermit { gate: self, bytes }
    }

    pub fn stats(&self) -> GateStats {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).stats
    }
}

impl Drop for MemoryPermit<'_> {
    fn drop(&mut self) {
        let mut state = self.gate.state.lock().unwrap_or_else(|p| p.into_inner());
        state.held -= self.bytes;
        drop(state);
        self.gate.freed.notify_all();
    }
}

/// A rough peak-memory estimate for cooking a source: its bytes times what decoding and
/// processing that type grows them by.
pub fn cook_memory_estimate(type_id: &str, source_bytes: u64) -> u64 {
    let factor = match type_id {
        // Compressed pixels decode to RGBA, then mips and block compression.
        types::TEXTURE => 16,
        // Buffers, the IR, optimised meshes and cooked records.
        types::SCENE => 8,
        // 16-bit PCM to floats and back.
        types::AUDIO => 4,
        _ => 2,
    };
    source_bytes.saturating_mul(factor).max(1 << 20)
}

struct Job {
    id: AssetId,
    path: String,
    type_id: String,
    importer: ImporterMeta,
    bytes: Vec<u8>,
}

impl Cooker {
    /// Opens the project's cache under `.eucalyptus/ddc/v1` with the project's saved
    /// pipeline settings, its package compression level (`io.zstd_level`), its audio
    /// settings (`snd.opus_*`) and its collider settings (`physics.cook_*`).
    pub fn new(project_root: &Path, content_root: &Path) -> Result<Self, AssetError> {
        let settings = PipelineSettings::load(project_root)?;
        let io = IoSettings::load(project_root).map_err(|e| AssetError::Cook(e.to_string()))?;
        let mut cooker = Self::with_settings(project_root, content_root, settings)?;
        cooker.zstd_level = io.zstd_level;
        cooker.opus = OpusCookSettings::load(project_root)?;
        cooker.vt = VtCookSettings::load(project_root)?;
        #[cfg(mesh)]
        {
            cooker.colliders = ColliderCookSettings::load(project_root)?;
        }
        Ok(cooker)
    }

    pub fn with_settings(
        project_root: &Path,
        content_root: &Path,
        settings: PipelineSettings,
    ) -> Result<Self, AssetError> {
        let mut ddc = DerivedDataCache::open_project(project_root, settings.ddc_max_bytes())?;
        // A machine that writes to the shared cache needs it: a CI cook that silently filled
        // nothing would look healthy. A machine that only reads cooks locally without it and
        // says so in the report.
        let mut shared_warning = None;
        match open_shared_cache(&settings, project_root) {
            Ok(Some(shared)) => {
                ddc = ddc.with_shared_queue(
                    shared,
                    settings.ddc_shared_write,
                    settings.ddc_shared_write_queue_mb.saturating_mul(1 << 20),
                )
            }
            Ok(None) if settings.ddc_shared_write => {
                return Err(AssetError::Ddc(
                    "ddc.shared_write is on, but ddc.shared_url is empty".into(),
                ))
            }
            Ok(None) => {}
            Err(err) if settings.ddc_shared_write => return Err(err.into()),
            Err(err) => shared_warning = Some(format!("{err}; cooking with the local cache")),
        }
        Ok(Self {
            project_root: project_root.to_path_buf(),
            content_root: content_root.to_path_buf(),
            ddc: Arc::new(ddc),
            shared_warning,
            jobs: Arc::new(JobSystem::new(settings.workers())),
            gate: Arc::new(MemoryGate::new(settings.memory_cap_bytes())),
            settings,
            #[cfg(mesh)]
            fbx: FbxWorker::find().ok(),
            anim: AnimSettings::default(),
            zstd_level: IoSettings::default().zstd_level,
            opus: OpusCookSettings::default(),
            #[cfg(mesh)]
            colliders: ColliderCookSettings::default(),
            vt: VtCookSettings::default(),
            generators: Vec::new(),
            mesh_processors: Vec::new(),
        })
    }

    /// Adds a step that writes source files before each cook reads them: a procedural bake
    /// writes its outputs from its `.procbake.ron`. Generators run in the order added.
    pub fn add_generator(&mut self, generator: Box<dyn SourceGenerator>) {
        self.generators.push(generator);
    }

    /// Adds a step that makes sub-assets from each cooked mesh: lighting's distance fields and
    /// surface cards. The scene cook runs processors in the order added, over every mesh of
    /// every scene; registering one changes every scene's cache key, and nothing else's.
    pub fn add_mesh_processor(&mut self, processor: Box<dyn MeshProcessor>) {
        self.mesh_processors.push(Arc::from(processor));
    }

    /// Runs every source generator over the content folder and writes what they made: only
    /// files whose bytes changed, each version recorded in `db` through
    /// [`AssetDb::record_write`] (never approved). Nothing is written when a generator fails or
    /// names a path it may not write (outside the content folder, a `.meta`, a generator's
    /// source, a path another source makes, or a file a person changed and recorded since);
    /// the report's errors say why. [`Cooker::cook`] runs this first.
    pub fn generate_sources(&self, db: &mut AssetDb) -> Result<GenerateReport, AssetError> {
        let runner = self.step_runner();
        crate::generate::run(&self.generators, &self.content_root, &runner, &self.ddc, db)
    }

    /// How `target`'s release package is written (APIPE-38): the zstd level, and range chunks of
    /// `cook.web_range_chunk_kb` when the target asks for them.
    /// Such a package also carries the dependency index a browser uses to fetch a start set
    /// (IO-17), and lays the closure of `cook.start_content` out first (IO-20).
    fn release_layout(
        &self,
        target: &CookTarget,
        db: &AssetDb,
        report: &CookReport,
    ) -> Result<ReleaseLayout, AssetError> {
        // The cook's start set (IO-20), only for a package read over HTTP: every other package
        // is read from disk or whole and keeps its bytes.
        let start = if target.range_chunks {
            start_set(db, report, &self.settings.start_content)?
        } else {
            StartSet::default()
        };
        Ok(ReleaseLayout {
            zstd_level: self.zstd_level,
            stream_tail_px: self.settings.stream_tail_px,
            range_chunk: if target.range_chunks {
                self.settings.web_range_chunk_kb * 1024
            } else {
                0
            },
            dependencies: if target.range_chunks {
                Some(dependency_index(db, report, &start)?)
            } else {
                None
            },
            // Every release package (IO-25): packaging signs each one, signing refuses a
            // package without leaves, and a verified mount checks each block as it reads it.
            block_leaves: true,
            start,
        })
    }

    /// The zstd level release packages are written at (`io.zstd_level`, 0 to 19); 0 stores
    /// every block raw.
    pub fn set_zstd_level(&mut self, level: u8) {
        self.zstd_level = level.min(euc_io::package::MAX_ZSTD_LEVEL);
    }

    /// The `snd.opus_*` settings sounds cook with.
    pub fn set_opus_settings(&mut self, opus: OpusCookSettings) {
        self.opus = opus;
    }

    /// The `physics.cook_*` settings colliders cook with.
    #[cfg(mesh)]
    pub fn set_collider_settings(&mut self, colliders: ColliderCookSettings) {
        self.colliders = colliders;
    }

    /// Sets the page size virtual textures cook at, which `new` reads from the project's
    /// `config/renderer.ron` (`r.vt.page_size`, APIPE-43).
    pub fn set_vt_settings(&mut self, vt: VtCookSettings) {
        self.vt = vt;
    }

    #[cfg(mesh)]
    pub fn set_fbx_worker(&mut self, worker: FbxWorker) {
        self.fbx = Some(worker);
    }

    pub fn ddc(&self) -> &DerivedDataCache {
        &self.ddc
    }

    /// Why the shared cache `ddc.shared_url` names is not in use, if it is set and could not
    /// be opened.
    pub fn shared_cache_warning(&self) -> Option<&str> {
        self.shared_warning.as_deref()
    }

    /// A runner for cook and bake steps outside the built-in ones (procedural generation
    /// nodes, HLOD, lightmaps, impostors, cluster builds): it shares this cooker's cache, local
    /// and shared, its workers and `cook.verify_sample_pct`, and keys per-host steps on
    /// `euc_ddc::host_tag`: this host's full triple (architecture, OS and C runtime) and the
    /// maths fingerprint every build has, with or without `opus` (APIPE-30).
    pub fn step_runner(&self) -> StepRunner {
        StepRunner::new(Arc::clone(&self.ddc))
            .with_verify_pct(self.settings.verify_sample_pct)
            .with_workers(self.settings.workers())
            .with_host_tag(euc_ddc::host_tag())
    }

    /// The cook's memory gate (`cook.max_memory_gb`), for steps run outside the built-in ones
    /// that hold a lot at once, such as the impostor bake.
    pub fn memory_gate(&self) -> &MemoryGate {
        &self.gate
    }

    /// The memory gate's peak and waits since the cooker opened (`cook.max_memory_gb`).
    pub fn memory_stats(&self) -> GateStats {
        self.gate.stats()
    }

    /// The cook's memory cap in bytes, from `cook.max_memory_gb`.
    pub fn memory_cap(&self) -> u64 {
        self.gate.cap()
    }

    pub fn settings(&self) -> &PipelineSettings {
        &self.settings
    }

    pub fn content_root(&self) -> &Path {
        &self.content_root
    }

    /// Gives every importable file under the content folder a record and `.meta`, and
    /// records the hash of its bytes. Files no importer reads that have a `.meta` of their
    /// own (fonts, scripts) get their hash recorded too, so provenance rules see them.
    /// Every `.meta` that arrived or was edited since `db` read the folder is taken in first,
    /// whatever its file's format, and one that cannot be read is named and left as it is
    /// (ADB-16, ADB-17).
    pub fn register_sources(&self, db: &mut AssetDb) -> Result<RegisteredSources, AssetError> {
        let mut paths = Vec::new();
        let mut sidecars = Vec::new();
        for file in scan_all_files(&self.content_root) {
            let Some(path) = relative(&self.content_root, &file) else {
                continue;
            };
            match path.strip_suffix(&format!(".{META_EXTENSION}")) {
                Some(source) => {
                    if self.content_root.join(source).is_file() {
                        sidecars.push(source.to_string());
                    }
                }
                None if AssetFormat::of(&file).is_some() => paths.push(path),
                None => {}
            }
        }
        let unread = db.adopt_sidecars(&sidecars);
        let mut ids = Vec::new();
        for path in paths {
            if !unread.contains_key(&path) {
                ids.push(self.register_source(db, &path)?);
            }
        }
        let plain: Vec<(AssetId, String)> = db
            .records()
            .filter(|record| record.parent.is_none() && record.importer.is_some())
            .filter_map(|record| {
                let path = record.source_path.as_ref()?;
                importer_for(path)
                    .is_none()
                    .then(|| (record.id, path.clone()))
            })
            .collect();
        for (id, path) in plain {
            if let Ok(file) = source_file(&self.content_root, &path) {
                let _ = db.hash_source_file(id, &file);
            }
        }
        Ok(RegisteredSources {
            ids: ids.into_iter().flatten().collect(),
            unread: unread.values().map(ToString::to_string).collect(),
        })
    }

    /// Registers one source path and refreshes its hash. `None` for a file no importer reads.
    pub fn register_source(
        &self,
        db: &mut AssetDb,
        path: &str,
    ) -> Result<Option<AssetId>, AssetError> {
        let Some((type_id, importer, version)) = importer_for(path) else {
            return Ok(None);
        };
        let id = db.ensure_source(
            path,
            type_id,
            ImporterMeta {
                name: importer.into(),
                version,
                ..ImporterMeta::default()
            },
        )?;
        source_file(&self.content_root, path)
            .and_then(|file| db.hash_source_file(id, &file))
            .map_err(|e| AssetError::Cook(format!("{path}: {e}")))?;
        Ok(Some(id))
    }

    /// The project's budget profiles (`assetdb/budget_profiles.ron`), given to `db` when it
    /// has none of its own yet.
    pub fn load_budget_profiles(&self, db: &mut AssetDb) -> Result<(), AssetError> {
        if db.budget_profiles().is_empty() {
            let profiles = load_budget_profiles(&self.project_root.join(BUDGET_PROFILES_PATH))?;
            db.set_budget_profiles(profiles);
        }
        Ok(())
    }

    /// Registers and cooks every source for `target`, then runs the asset database's rules
    /// for the mode with the extracted metrics and the project's budget profiles. Plain files
    /// with an asset record (fonts, scripts, style sheets) are packed as they are, after the
    /// importable sources, unless an import read them (a glTF's buffers). A release cook
    /// returns [`AssetError::Blocked`] when anything blocks, and a playtest cook when an error
    /// does; otherwise both write `<out>/<target>/content.mpak`, `content.mreg`,
    /// `manifest.ron`, the licence report and the content's notices (`out` defaults to
    /// `<project>/.eucalyptus/cooked`).
    pub fn cook(
        &self,
        db: &mut AssetDb,
        target: &CookTarget,
        mode: CookMode,
        out: Option<&Path>,
    ) -> Result<CookReport, AssetError> {
        self.load_budget_profiles(db)?;
        let generated = self.generate_sources(db)?;
        if mode.packages() && !generated.errors.is_empty() {
            return Err(AssetError::Blocked(generated.errors));
        }
        let RegisteredSources { ids, unread } = self.register_sources(db)?;
        if mode.packages() && !unread.is_empty() {
            return Err(AssetError::Blocked(unread));
        }
        let before = self.ddc.stats();
        let mut sources = self.cook_sources(db, &ids, target)?;
        let read: BTreeSet<String> = sources
            .iter()
            .flat_map(|source| source.references.iter().cloned())
            .collect();
        let plain = self.plain_sources(db, &read);
        sources.extend(self.cook_sources(db, &plain, target)?);
        // What the importers extracted, for the next process that opens the folder (ADB-15).
        db.save_index();
        // A reference to a file that is not there: a placeholder in development, and a
        // refused packaged cook.
        let mut missing = Vec::new();
        for source in &mut sources {
            for path in &source.references {
                let there = !path.split(['/', '\\']).any(|part| part == "..")
                    && source_file(&self.content_root, path).is_ok();
                if !there {
                    missing.push(format!("{}: {path} is missing", source.path));
                    source.warnings.push(format!(
                        "{path} is missing; development builds draw a placeholder"
                    ));
                }
            }
        }
        if mode.packages() && !missing.is_empty() {
            return Err(AssetError::Blocked(missing));
        }
        // Queued shared writes go out before the report, so a CI cook does not exit with its
        // uploads still in memory.
        let flushed = self.ddc.flush_shared(SHARED_FLUSH_TIMEOUT);
        let after = self.ddc.stats();
        let validation = db.validate_assets(mode.trigger(), None);
        let refused: Vec<String> = validation
            .results
            .iter()
            .filter(|r| mode.refuses(r.severity))
            .map(|r| {
                let path = db
                    .get(r.asset)
                    .map(|rec| rec.display_path(None))
                    .unwrap_or_else(|| r.asset.to_string());
                format!("{path}: {} ({})", r.message, r.rule)
            })
            .collect();
        if !refused.is_empty() {
            return Err(AssetError::Blocked(refused));
        }
        let mut report = CookReport {
            target: target.name.clone(),
            mode,
            sources,
            validation,
            ddc: after.since(&before),
            shared_cache: self.ddc.shared(),
            shared_cache_warning: self
                .shared_warning
                .clone()
                .or_else(|| {
                    self.ddc.shared_offline().then(|| {
                        "it stopped answering during the cook; the rest cooked with the local \
                         cache"
                            .to_string()
                    })
                })
                .or_else(|| {
                    let (writes, bytes) = self.ddc.shared_pending();
                    (!flushed).then(|| {
                        format!(
                            "{writes} writes ({bytes} bytes) were still queued when the cook \
                             reported; they go out while this process runs"
                        )
                    })
                }),
            package: None,
            registry: None,
            manifest: None,
            licences: None,
            notices: Vec::new(),
            host_math: host_math_hex().into(),
            host_math_collider: host_math_collider(),
            generated,
            unread,
        };
        if mode.packages() {
            let errors = report.errors();
            if !errors.is_empty() {
                return Err(AssetError::Cook(errors.join("; ")));
            }
            let dir = out
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.project_root.join(COOKED_DIR))
                .join(&target.name);
            let (package, registry, manifest) = write_release(
                &report,
                target,
                &dir,
                self.release_layout(target, db, &report)?,
                &self.jobs,
            )?;
            report.package = Some(package);
            report.registry = Some(registry);
            report.manifest = Some(manifest);
            report.licences = Some(write_licence_report(db, &report, &dir)?);
            report.notices = copy_notices(&self.content_root, &dir.join(NOTICES_DIR))?;
        }
        Ok(report)
    }

    /// What every job of one cook reads.
    fn context(&self, db: &AssetDb, target: &CookTarget) -> Ctx {
        Ctx {
            content_root: self.content_root.clone(),
            ddc: Arc::clone(&self.ddc),
            target: target.clone(),
            #[cfg(mesh)]
            fbx: self.fbx.clone(),
            anim: self.anim,
            policy: db.settings().sub_asset_id_policy,
            ids: db
                .records()
                .filter_map(|r| r.source_path.clone().map(|p| (p, r.id)))
                .collect(),
            fresh: false,
            gate: Arc::clone(&self.gate),
            opus: self.opus,
            #[cfg(mesh)]
            colliders: self.colliders,
            color_images: self.settings.color_images,
            bc7_quality: self.settings.bc7_quality,
            vt_fallback_px: self.settings.vt_fallback_px,
            vt: self.vt,
            jobs: Arc::clone(&self.jobs),
            mesh_processors: self.mesh_processors.clone(),
            runner: Arc::new(self.step_runner()),
        }
    }

    /// The cache key a cook for `target` gives the source at `path`, for key tests, which cook
    /// source images (APIPE-41).
    #[cfg(all(test, import))]
    pub(crate) fn source_key_hex(&self, db: &AssetDb, target: &CookTarget, path: &str) -> String {
        self.source_key_hex_at(db, target, path, ANIM_PROCESSOR_VERSION)
    }

    /// [`Cooker::source_key_hex`] as if the animation processor were at `anim_version`
    /// (APIPE-48).
    #[cfg(all(test, import))]
    pub(crate) fn source_key_hex_at(
        &self,
        db: &AssetDb,
        target: &CookTarget,
        path: &str,
        anim_version: u32,
    ) -> String {
        let record = db
            .records()
            .find(|r| r.source_path.as_deref() == Some(path))
            .expect("a registered source");
        let job = Job {
            id: record.id,
            path: path.into(),
            type_id: record.type_id.clone(),
            importer: record.importer.clone().expect("an importer"),
            bytes: source_file(&self.content_root, path)
                .and_then(std::fs::read)
                .expect("the source"),
        };
        source_key_at(&self.context(db, target), &job, anim_version).to_hex()
    }

    /// Plain files to pack as they are: sources with an asset record of type `euc.file` that
    /// no importer reads and no import in this cook read, sorted by path.
    fn plain_sources(&self, db: &AssetDb, read: &BTreeSet<String>) -> Vec<AssetId> {
        let mut plain: Vec<(&str, AssetId)> = db
            .records()
            .filter(|record| record.parent.is_none() && record.importer.is_some())
            .filter(|record| record.type_id == types::FILE)
            .filter_map(|record| Some((record.source_path.as_deref()?, record.id)))
            .filter(|(path, _)| {
                importer_for(path).is_none()
                    && !read.contains(*path)
                    && source_file(&self.content_root, path).is_ok()
            })
            .collect();
        plain.sort();
        plain.into_iter().map(|(_, id)| id).collect()
    }

    /// The cook jobs for the given sources: each with its bytes read.
    fn jobs_for(&self, db: &AssetDb, ids: &[AssetId]) -> Result<Vec<Job>, AssetError> {
        let mut jobs = Vec::new();
        for id in ids {
            let Some(record) = db.get(*id) else { continue };
            let (Some(path), Some(importer)) = (&record.source_path, &record.importer) else {
                continue;
            };
            if importer_for(path).is_none() && record.type_id != types::FILE {
                continue;
            }
            let bytes = source_file(&self.content_root, path)
                .and_then(std::fs::read)
                .map_err(|e| AssetError::Cook(format!("{path}: {e}")))?;
            jobs.push(Job {
                id: *id,
                path: path.clone(),
                type_id: record.type_id.clone(),
                importer: importer.clone(),
                bytes,
            });
        }
        Ok(jobs)
    }

    /// The determinism job: cooks every source for `target` twice past the cache, once on one
    /// thread and once across the cook workers, and lists every source whose artifacts
    /// differ. It reads and writes no cache entry and records nothing in the database, so it
    /// checks the steps themselves and not what an earlier cook left behind.
    /// `cook.verify_sample_pct` does the same for a share of the sources inside a normal cook.
    pub fn double_cook(
        &self,
        db: &mut AssetDb,
        target: &CookTarget,
    ) -> Result<DoubleCookReport, AssetError> {
        let RegisteredSources { ids, unread } = self.register_sources(db)?;
        let fresh = Arc::new(Ctx {
            fresh: true,
            ..self.context(db, target)
        });
        // Only the hashes are kept: two whole cooks of a large project would not fit in memory.
        type Hashes = (String, Vec<(AssetId, ContentHash)>, Option<String>);
        let pass = |serial: bool| -> Result<Vec<Hashes>, AssetError> {
            let ctx = Arc::clone(&fresh);
            Ok(self
                .jobs
                .for_each_chunk(self.jobs_for(db, &ids)?, 1, serial, move |chunk| {
                    chunk
                        .into_iter()
                        .map(|job| {
                            let cooked = cook_one(&ctx, job);
                            let hashes = cooked.artifacts.iter().map(|a| (a.id, a.hash)).collect();
                            (cooked.path, hashes, cooked.error)
                        })
                        .collect()
                }))
        };
        let first = pass(true)?;
        let second = pass(false)?;
        let mut report = DoubleCookReport {
            target: target.name.clone(),
            sources: first.len(),
            artifacts: first.iter().map(|(_, hashes, _)| hashes.len()).sum(),
            mismatches: Vec::new(),
            errors: unread,
        };
        for ((path, a, a_err), (_, b, b_err)) in first.into_iter().zip(second) {
            match (a_err, b_err) {
                (None, None) if a == b => {}
                (None, None) => {
                    let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count()
                        + a.len().abs_diff(b.len());
                    report.mismatches.push(format!(
                        "{path}: {differ} of {} artifacts differ between two cooks",
                        a.len().max(b.len())
                    ));
                }
                (Some(x), Some(y)) if x == y => report.errors.push(format!("{path}: {x}")),
                (x, y) => report.mismatches.push(format!(
                    "{path}: one cook {}, the other {}",
                    x.map_or("passed".into(), |e| format!("failed ({e})")),
                    y.map_or("passed".into(), |e| format!("failed ({e})")),
                )),
            }
        }
        Ok(report)
    }

    /// Cooks the given sources (already registered) and records the results in the
    /// database: sub-assets, reference edges, metrics and cooked hashes.
    pub fn cook_sources(
        &self,
        db: &mut AssetDb,
        ids: &[AssetId],
        target: &CookTarget,
    ) -> Result<Vec<SourceCook>, AssetError> {
        let jobs = self.jobs_for(db, ids)?;
        if self.settings.execution == CookExecution::Farm {
            return Err(AssetError::Cook(
                "cook.execution is farm, but no cook farm is set up; use auto or local".into(),
            ));
        }
        let ctx = self.context(db, target);
        // One batched question to the shared cache about every source key, so a remote cache
        // costs a few round trips here rather than one request a source (APIPE-22).
        if self.ddc.shared().is_some() && !self.ddc.shared_offline() && !ctx.fresh {
            let keys: Vec<CacheKey> = jobs.iter().map(|job| source_key(&ctx, job)).collect();
            self.ddc.lookup_shared(&keys);
        }
        let pct = self.settings.verify_sample_pct;
        let sample: Vec<Job> = jobs
            .iter()
            .filter(|job| verify_picks(job.id, pct))
            .map(|job| Job {
                id: job.id,
                path: job.path.clone(),
                type_id: job.type_id.clone(),
                importer: job.importer.clone(),
                bytes: job.bytes.clone(),
            })
            .collect();
        let shared = Arc::new(ctx);
        let first = Arc::clone(&shared);
        let mut results = self.jobs.for_each_chunk(jobs, 1, false, move |chunk| {
            chunk.into_iter().map(|job| cook_one(&first, job)).collect()
        });
        if !sample.is_empty() {
            let fresh = Arc::new(Ctx {
                fresh: true,
                ..Ctx::clone_of(&shared)
            });
            let again = self.jobs.for_each_chunk(sample, 1, false, move |chunk| {
                chunk.into_iter().map(|job| cook_one(&fresh, job)).collect()
            });
            for second in again {
                let Some(first) = results.iter_mut().find(|r| r.id == second.id) else {
                    continue;
                };
                if first.error.is_some() {
                    continue;
                }
                let hashes = |r: &SourceCook| -> Vec<(AssetId, ContentHash)> {
                    r.artifacts.iter().map(|a| (a.id, a.hash)).collect()
                };
                let same = second.error.is_none() && hashes(first) == hashes(&second);
                first.verified = Some(same);
                if !same {
                    first.error =
                        Some("cooked twice with different output (cook.verify_sample_pct)".into());
                }
            }
        }
        let key = target.key();
        for result in &mut results {
            if result.error.is_some() {
                continue;
            }
            let mut keep = BTreeSet::new();
            for artifact in &result.artifacts {
                if let Some(sub_path) = &artifact.sub_path {
                    let id =
                        db.upsert_sub_asset(result.id, sub_path, &artifact.type_id, &artifact.name);
                    keep.insert(id);
                }
                db.set_cooked(
                    artifact.id,
                    CookedEntry {
                        target: key,
                        hash: artifact.hash,
                        size: artifact.bytes.len() as u64,
                    },
                );
            }
            db.retain_sub_assets(result.id, &keep);
            // A sprite sheet's image is an input to its cook, never loaded through the sheet.
            let builds_only = db
                .get(result.id)
                .is_some_and(|record| record.type_id == types::SPRITE_SHEET);
            let mut edges = Vec::new();
            for path in &result.references {
                let id = match db.by_path(path) {
                    Some(id) => id,
                    None if source_file(&self.content_root, path).is_ok() => {
                        let importer = ImporterMeta {
                            name: "file".into(),
                            version: 1,
                            ..ImporterMeta::default()
                        };
                        match db.ensure_source(path, types::FILE, importer) {
                            Ok(id) => id,
                            // Its bytes were read; only its id is not known.
                            Err(err @ AssetDbError::SidecarUnread { .. }) => {
                                result.warnings.push(err.to_string());
                                AssetId::from_path(path)
                            }
                            Err(err) => return Err(err.into()),
                        }
                    }
                    None => AssetId::from_path(path),
                };
                let kind = match importer_for(path) {
                    Some(_) if !builds_only => EdgeKind::Hard,
                    _ => EdgeKind::Build,
                };
                edges.push((id, kind));
            }
            db.set_edges(result.id, &edges);
            if !result.metrics.is_empty() {
                db.set_metadata(result.id, result.metrics.clone());
            }
        }
        Ok(results)
    }
}

/// Cooks one source; errors are kept in the result so other sources carry on.
fn cook_one(ctx: &Ctx, job: Job) -> SourceCook {
    let mut out = SourceCook {
        id: job.id,
        path: job.path.clone(),
        ..SourceCook::default()
    };
    let _memory = ctx
        .gate
        .acquire(cook_memory_estimate(&job.type_id, job.bytes.len() as u64));
    if let Err(e) = cook_job(ctx, &job, &mut out) {
        out.artifacts.clear();
        out.error = Some(e.to_string());
    }
    out
}

/// A cached record of one source's outputs: what to fetch, and which files it read.
struct Record {
    references: Vec<(String, ContentHash)>,
    outputs: Vec<(String, String, Option<String>, AssetId, CacheKey)>,
    metrics: Vec<(String, f64)>,
    warnings: Vec<String>,
}

impl Record {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(b"MREC", 1);
        w.len(self.references.len());
        for (path, hash) in &self.references {
            w.str(path);
            w.put(&hash.0);
        }
        w.len(self.outputs.len());
        for (type_id, name, sub, id, key) in &self.outputs {
            w.str(type_id);
            w.str(name);
            w.put(sub);
            w.put(&id.to_bytes());
            w.put(&key.0);
        }
        w.len(self.metrics.len());
        for (k, v) in &self.metrics {
            w.str(k);
            w.u64(v.to_bits());
        }
        w.put(&self.warnings);
        w.finish()
    }

    fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
        let (mut r, _) = Reader::with_magic(bytes, b"MREC", 1, "cook record")?;
        let n = r.len(36)?;
        let mut references = Vec::with_capacity(n);
        for _ in 0..n {
            references.push((r.str()?, ContentHash(r.get()?)));
        }
        let n = r.len(57)?;
        let mut outputs = Vec::with_capacity(n);
        for _ in 0..n {
            outputs.push((
                r.str()?,
                r.str()?,
                r.get()?,
                AssetId::from_bytes(r.get()?),
                CacheKey(r.get()?),
            ));
        }
        let n = r.len(12)?;
        let mut metrics = Vec::with_capacity(n);
        for _ in 0..n {
            metrics.push((r.str()?, f64::from_bits(r.u64()?)));
        }
        let warnings = r.get()?;
        r.end()?;
        Ok(Self {
            references,
            outputs,
            metrics,
            warnings,
        })
    }
}

/// Opens `ddc.shared_url` for a prune (APIPE-42): a folder share, or with the `remote` feature
/// an S3 bucket. An HTTP cache is refused (its retention is its server's). `apply` is whether
/// the prune will delete: S3 then needs credentials from this process's environment. Nothing
/// in a cook calls this; `eucalyptus-cook ddc prune --shared` does.
pub fn open_prunable_cache(
    settings: &PipelineSettings,
    project_root: &Path,
    apply: bool,
) -> Result<Box<dyn crate::ddc::PrunableCache>, DdcError> {
    #[cfg(remote)]
    {
        let options = euc_ddc_remote::RemoteOptions {
            timeout: std::time::Duration::from_millis(settings.ddc_shared_timeout_ms),
            connections: settings.ddc_shared_connections as usize,
            ..euc_ddc_remote::RemoteOptions::default()
        };
        euc_ddc_remote::open_prunable(
            &settings.ddc_shared_url,
            project_root,
            apply,
            &options,
            &euc_ddc_remote::RemoteEnv::from_process(),
        )
    }
    #[cfg(not(remote))]
    {
        let _ = apply;
        let url = settings.ddc_shared_url.trim();
        if url.contains("://") && !url.starts_with("file://") {
            return Err(DdcError::shared_url(
                url,
                "pruning a remote shared cache needs euc_asset_pipeline's `remote` feature on a \
                 native build",
            ));
        }
        match crate::ddc::open_shared_folder(url, project_root, false)? {
            Some(share) => Ok(Box::new(share)),
            None => Err(DdcError::shared_url(
                "",
                "ddc.shared_url is empty: there is no shared cache to prune",
            )),
        }
    }
}

/// The S3 bucket lifecycle rule that expires `ddc.shared_url`'s entries after
/// `ddc.shared_max_age_days` (APIPE-42): the preferred retention for a bucket. Needs the
/// `remote` feature and an `s3://` address.
pub fn shared_lifecycle_rule(settings: &PipelineSettings) -> Result<String, DdcError> {
    #[cfg(remote)]
    {
        euc_ddc_remote::s3_lifecycle_rule(
            &settings.ddc_shared_url,
            settings.ddc_shared_max_age_days.min(u64::from(u32::MAX)) as u32,
            &euc_ddc_remote::RemoteEnv::from_process(),
        )
    }
    #[cfg(not(remote))]
    {
        Err(DdcError::shared_url(
            &settings.ddc_shared_url,
            "a bucket lifecycle rule needs euc_asset_pipeline's `remote` feature",
        ))
    }
}

/// How long a cook waits for its queued shared writes before it reports.
const SHARED_FLUSH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// Opens `ddc.shared_url`: a folder, or with the `remote` feature an S3 bucket or HTTP cache,
/// with credentials from this process's environment only.
fn open_shared_cache(
    settings: &PipelineSettings,
    project_root: &Path,
) -> Result<Option<Arc<dyn SharedCache>>, DdcError> {
    #[cfg(remote)]
    {
        let options = euc_ddc_remote::RemoteOptions {
            timeout: std::time::Duration::from_millis(settings.ddc_shared_timeout_ms),
            connections: settings.ddc_shared_connections as usize,
            ..euc_ddc_remote::RemoteOptions::default()
        };
        euc_ddc_remote::open_shared(
            &settings.ddc_shared_url,
            project_root,
            settings.ddc_shared_write,
            &options,
            &euc_ddc_remote::RemoteEnv::from_process(),
        )
    }
    #[cfg(not(remote))]
    {
        match crate::ddc::open_shared(
            &settings.ddc_shared_url,
            project_root,
            settings.ddc_shared_write,
        ) {
            Err(DdcError::SharedUrl { url, .. })
                if url.contains("://") && !url.starts_with("file://") =>
            {
                Err(DdcError::shared_url(
                    &url,
                    "a remote shared cache needs euc_asset_pipeline's `remote` feature on a \
                     native build",
                ))
            }
            other => other,
        }
    }
}

fn source_key(ctx: &Ctx, job: &Job) -> CacheKey {
    source_key_at(ctx, job, ANIM_PROCESSOR_VERSION)
}

/// The cache key of `job` with the animation processor at `anim_version`.
fn source_key_at(ctx: &Ctx, job: &Job, anim_version: u32) -> CacheKey {
    let settings: Vec<u8> = job
        .importer
        .settings
        .iter()
        .flat_map(|(k, v)| format!("{k}={v:?};").into_bytes())
        .collect();
    let mut key = CacheKey::builder("cook", COOK_VERSION)
        .hash("source", ContentHash::of(&job.bytes).0)
        // Output ids derive from the asset id, and a texture's usage from its path.
        .input("asset", job.id.to_bytes().as_slice())
        .input("path", job.path.as_bytes())
        .input("importer", job.importer.name.as_bytes())
        .input("importer-settings", &settings)
        // The last component is the sprite sheet importer's version 1, frozen: since APIPE-20
        // sheets key on their own `sprite-sheet` input, so a sheet change recooks only sheets.
        // The one before it is the animation processor's version 1, frozen the same way: since
        // APIPE-48 scenes, the only sources with clips, key on their own `anim` version.
        .input(
            "versions",
            format!(
                "{GLTF_IMPORTER_VERSION}.{FBX_IMPORTER_VERSION}.{IMAGE_IMPORTER_VERSION}.\
                 {AUDIO_IMPORTER_VERSION}.{DATA_IMPORTER_VERSION}.{MESH_PROCESSOR_VERSION}.\
                 {TEXTURE_PROCESSOR_VERSION}.1.1"
            )
            .as_bytes(),
        )
        .input(
            "meshlets",
            format!("{MESHLET_MAX_VERTICES}.{MESHLET_MAX_TRIANGLES}.{MESHLET_CONE_WEIGHT}")
                .as_bytes(),
        )
        .input("anim", format!("{:?}", ctx.anim).as_bytes())
        .input("policy", format!("{:?}", ctx.policy).as_bytes())
        .input("target", &ctx.target.fingerprint())
        .input("audio", audio_key(ctx, job).as_bytes())
        .input("collider", scene_collider_key(ctx, job).as_bytes());
    // Only a scene, and only when a processor is registered, so every key of a cooker without
    // one stays as it was (LGT-30).
    if job.type_id == types::SCENE && !ctx.mesh_processors.is_empty() {
        key = key.input("mesh-processors", &processors_key(&ctx.mesh_processors));
    }
    // Only a scene cooks clips, so only a scene keys on the animation processor's version, and
    // a bump recooks scenes and no other source (APIPE-48).
    if job.type_id == types::SCENE {
        key = key.input("anim-processor", anim_version.to_string().as_bytes());
    }
    if job.type_id == types::SPRITE_SHEET {
        key = key.input(
            "sprite-sheet",
            SPRITE_SHEET_IMPORTER_VERSION.to_string().as_bytes(),
        );
    }
    // An `.msheet` also keys on the manifest importer's version, so a bump recooks manifests
    // and nothing else, and every `.sheet.json` key stays as it was (APIPE-18).
    if AssetFormat::of(Path::new(&job.path)) == Some(AssetFormat::SheetManifest) {
        key = key.input("msheet", MSHEET_IMPORTER_VERSION.to_string().as_bytes());
    }
    // Only a pixel image, and a name-rule normal map in an exact project (whose cook warns),
    // add an input, so every key of a filtered project stays as it was (APIPE-19). A KTX2 keeps
    // its own levels whatever the project default, so the default never changes its key.
    if job.type_id == types::TEXTURE && !is_ktx2(&job.bytes) {
        let usage = texture_usage_in(&job.path, Some(&job.importer), ctx.color_images);
        if usage == TextureUsage::Pixel {
            key = key.input("texture-usage", b"pixel");
        } else if ctx.color_images == ColorImages::Exact
            && usage == TextureUsage::Normal
            && explicit_usage(Some(&job.importer)).is_none()
        {
            key = key.input("color-images", b"exact");
        }
    }
    // A texture or a scene (which may embed images) keys on the BC7 quality only when the
    // target block-compresses and the quality is not the default, so a project on the default
    // keeps the keys the processor version gives it (APIPE-14). A KTX2 keeps its own levels.
    if ctx.bc7_quality != Bc7Quality::default()
        && ctx.target.compression == Compression::Block
        && (job.type_id == types::SCENE || (job.type_id == types::TEXTURE && !is_ktx2(&job.bytes)))
    {
        key = key.input("bc7-quality", ctx.bc7_quality.as_str().as_bytes());
    }
    // A scene whose source asks for lightmap UVs keys on the version of their layout; no other
    // scene adds this input, so every other key stays as it was (LGT-71). A malformed setting adds
    // nothing here and fails the cook.
    #[cfg(mesh)]
    if job.type_id == types::SCENE
        && let Ok(LightmapUvSettings {
            texels_per_m: Some(_),
        }) = LightmapUvSettings::from_importer(Some(&job.importer))
    {
        key = key.input("lightmap-uvs", &LIGHTMAP_UVS_VERSION.to_le_bytes());
    }
    // A virtual texture keys on everything its pages and fallback are cooked with; no other
    // source adds this input, so every other key stays as it was (APIPE-43). A malformed
    // setting adds nothing here and fails the cook.
    if job.type_id == types::TEXTURE
        && !is_ktx2(&job.bytes)
        && let Ok(Some(address)) = virtual_address(Some(&job.importer))
    {
        key = key.input(
            "virtual-texture",
            format!(
                "{VT_COOK_VERSION}.{}.{}.{}.{address:?}.{}",
                crate::vt::VT_VERSION,
                ctx.vt.page_texels,
                ctx.vt_fallback_px,
                ctx.bc7_quality.as_str()
            )
            .as_bytes(),
        );
        // An `Etc2` target's pages became ETC2 and RGB9E5 with APIPE-50c; only its keys move.
        if ctx.target.compression == Compression::Etc2 {
            key = key.input("virtual-texture-etc2", b"pages");
        }
    }
    key.finish()
}

/// What a scene's collider steps depend on beyond its source and importer settings
/// (PHYS-04 decision 5.3). Empty for every other type and for a scene with no colliders.
#[cfg(mesh)]
fn scene_collider_key(ctx: &Ctx, job: &Job) -> String {
    if job.type_id != types::SCENE {
        return String::new();
    }
    ColliderAssetSettings::from_importer(Some(&job.importer))
        .map(|asset| collider_key(&asset, &ctx.colliders))
        .unwrap_or_default()
}

/// Without `mesh` no scene cooks, so no key holds collider settings.
#[cfg(not(mesh))]
fn scene_collider_key(_ctx: &Ctx, _job: &Job) -> String {
    String::new()
}

/// The report's and manifest's `host_math_collider`: this host's collider maths, or empty in a
/// build without `mesh`, which cooks no colliders.
fn host_math_collider() -> String {
    #[cfg(mesh)]
    return collider_host_math_hex().into();
    #[cfg(not(mesh))]
    String::new()
}

/// What an audio step's output depends on beyond its source and importer settings
/// ([`crate::audio_cook::audio_output_key`]): `PerHost` only for a sound that may cook to Opus or
/// is read from Ogg Vorbis or MP3.
/// Empty for every other type, whose keys these never touch.
fn audio_key(ctx: &Ctx, job: &Job) -> String {
    if job.type_id != types::AUDIO {
        return String::new();
    }
    let format = AssetFormat::of(Path::new(&job.path)).unwrap_or(AssetFormat::Wav);
    crate::audio_cook::audio_output_key(Some(&job.importer), &ctx.opus)
        + &crate::sound_import::sound_import_key(format)
}

/// Whether `cook.verify_sample_pct` picks this source, by a hash of its id so the same
/// sources are picked on every machine.
fn verify_picks(id: AssetId, pct: u32) -> bool {
    pct > 0 && {
        let hash = ContentHash::of(&id.to_bytes()).0;
        u64::from_le_bytes(hash[..8].try_into().unwrap()) % 100 < pct as u64
    }
}

impl Ctx {
    fn clone_of(ctx: &Ctx) -> Ctx {
        Ctx {
            content_root: ctx.content_root.clone(),
            ddc: Arc::clone(&ctx.ddc),
            target: ctx.target.clone(),
            #[cfg(mesh)]
            fbx: ctx.fbx.clone(),
            anim: ctx.anim,
            policy: ctx.policy,
            ids: ctx.ids.clone(),
            fresh: ctx.fresh,
            gate: Arc::clone(&ctx.gate),
            opus: ctx.opus,
            #[cfg(mesh)]
            colliders: ctx.colliders,
            color_images: ctx.color_images,
            bc7_quality: ctx.bc7_quality,
            vt_fallback_px: ctx.vt_fallback_px,
            vt: ctx.vt,
            jobs: Arc::clone(&ctx.jobs),
            mesh_processors: ctx.mesh_processors.clone(),
            runner: Arc::clone(&ctx.runner),
        }
    }
}

fn cook_job(ctx: &Ctx, job: &Job, out: &mut SourceCook) -> Result<(), AssetError> {
    let key = source_key(ctx, job);
    let cached = if ctx.fresh { None } else { ctx.ddc.get(&key) };
    if let Some(record) = cached.and_then(|b| Record::decode(&b).ok()) {
        let unchanged = record.references.iter().all(|(path, hash)| {
            source_file(&ctx.content_root, path)
                .and_then(std::fs::read)
                .map(|b| ContentHash::of(&b) == *hash)
                .unwrap_or(false)
        });
        let mut artifacts = Vec::new();
        if unchanged {
            for (type_id, name, sub_path, id, key) in &record.outputs {
                let Some(bytes) = ctx.ddc.get(key) else { break };
                artifacts.push(Artifact {
                    id: *id,
                    source: job.id,
                    type_id: type_id.clone(),
                    name: name.clone(),
                    sub_path: sub_path.clone(),
                    hash: ContentHash::of(&bytes),
                    bytes,
                    cache_hit: true,
                });
            }
        }
        if unchanged && artifacts.len() == record.outputs.len() {
            out.artifacts = artifacts;
            out.references = record.references.into_iter().map(|(p, _)| p).collect();
            out.metrics = record
                .metrics
                .into_iter()
                .map(|(k, v)| (k, SettingValue::Float(v)))
                .collect();
            out.warnings = record.warnings;
            return Ok(());
        }
    }

    // Miss: import and process.
    #[cfg_attr(not(mesh), allow(unused_mut))]
    let mut read_files: Vec<(String, ContentHash)> = Vec::new();
    let mut outputs: Vec<Output> = Vec::new();
    let mut metrics: Vec<(String, f64)> = Vec::new();
    match job.type_id.as_str() {
        #[cfg(not(mesh))]
        types::SCENE => return Err(crate::scene_import::mesh_off(&job.path)),
        #[cfg(mesh)]
        types::SCENE => {
            let scene = if job.importer.name == "fbx" {
                let mut scene = ctx
                    .fbx
                    .as_ref()
                    .ok_or_else(|| {
                        AssetError::Fbx("no eucalyptus-cook worker to import FBX".into())
                    })?
                    .import(&job.bytes)?;
                resolve_fbx_textures(&job.path, &mut scene);
                scene
            } else {
                if job.importer.name == "obj" {
                    // Each `.mtl` is read only up to what is left of the import's cap (APIPE-36).
                    let mut read_mtl = mtl_reader(&ctx.content_root, &mut read_files);
                    crate::import_obj(&job.path, &job.bytes, &mut read_mtl)?
                } else {
                    let mut read = |rel: &str| -> Result<Vec<u8>, AssetError> {
                        let bytes = source_file(&ctx.content_root, rel)
                            .and_then(std::fs::read)
                            .map_err(|e| AssetError::Gltf(format!("{rel}: {e}")))?;
                        read_files.push((rel.to_string(), ContentHash::of(&bytes)));
                        Ok(bytes)
                    };
                    gltf_import::import_gltf_scene(&job.path, &job.bytes, &mut read)?
                }
            };
            out.warnings.extend(scene.warnings.iter().cloned());
            for path in &scene.references {
                if !read_files.iter().any(|(p, _)| p == path) {
                    let hash = source_file(&ctx.content_root, path)
                        .and_then(std::fs::read)
                        .map(|b| ContentHash::of(&b))
                        .unwrap_or_default();
                    read_files.push((path.clone(), hash));
                }
            }
            metrics.push((metrics::TRIANGLES.into(), scene.triangle_count() as f64));
            metrics.push((metrics::VERTICES.into(), scene.vertex_count() as f64));
            if let Some(bones) = scene.skins.iter().map(|skin| skin.joints.len()).max() {
                metrics.push((metrics::BONES.into(), bones as f64));
            }
            if let Some(longest) = scene
                .animations
                .iter()
                .map(|clip| f64::from(clip.duration))
                .reduce(f64::max)
            {
                metrics.push((metrics::CLIP_SECONDS.into(), longest));
            }
            if let Some(px) = scene
                .textures
                .iter()
                .filter_map(|texture| match &texture.source {
                    TextureSource::Embedded(image) => Some(image.width.max(image.height)),
                    TextureSource::External(_) => None,
                })
                .max()
            {
                metrics.push((metrics::TEXTURE_PX.into(), f64::from(px)));
            }
            outputs = process_scene(ctx, job.id, &job.importer, &scene, &mut out.warnings)?;
        }
        types::TEXTURE if is_ktx2(&job.bytes) => {
            check_texture_usage(Some(&job.importer))?;
            if virtual_address(Some(&job.importer))?.is_some() {
                return Err(AssetError::Texture(format!(
                    "{}: a KTX2's levels are already made, so it cannot be virtual; mark its \
                     source image virtual instead",
                    job.path
                )));
            }
            // Refused with the same error a folder read gives. The project's colour default
            // does not reach a KTX2: its levels are already made.
            match texture_usage(&job.path, Some(&job.importer)) {
                TextureUsage::Data => drop(decode_data_texture(&job.bytes)?),
                TextureUsage::Pixel => drop(decode_pixel_texture(&job.bytes)?),
                _ => {}
            }
            // A KTX2's levels are already made: they are kept, compressed or not.
            let mut cooked = decode_ktx2(&job.bytes)?;
            cooked.name = stem(&job.path);
            // The format says colour or linear; a name or setting can still mark a normal map.
            if texture_usage(&job.path, Some(&job.importer)) == TextureUsage::Normal {
                cooked.usage = TextureUsage::Normal;
            }
            metrics.push((
                metrics::TEXTURE_PX.into(),
                f64::from(cooked.width.max(cooked.height)),
            ));
            metrics.push((metrics::WIDTH.into(), f64::from(cooked.width)));
            metrics.push((metrics::HEIGHT.into(), f64::from(cooked.height)));
            if ctx.target.textures {
                outputs.push(Output::main(
                    job.id,
                    types::TEXTURE,
                    &cooked.name,
                    cooked.encode(),
                ));
            }
        }
        types::TEXTURE => {
            check_texture_usage(Some(&job.importer))?;
            let usage = texture_usage_in(&job.path, Some(&job.importer), ctx.color_images);
            if ctx.color_images == ColorImages::Exact
                && usage == TextureUsage::Normal
                && explicit_usage(Some(&job.importer)).is_none()
            {
                out.warnings.push(format!(
                    "{}: cooked as a normal map because of its name; set usage: \"pixel\" in \
                     its .meta to keep its texels",
                    job.path
                ));
            }
            let address = virtual_address(Some(&job.importer))?;
            // Refused before the image is decoded, on every target.
            if address.is_some() && matches!(usage, TextureUsage::Data | TextureUsage::Pixel) {
                return Err(AssetError::Texture(format!(
                    "{}: a {} image keeps its exact texels and cannot be virtual",
                    job.path,
                    usage.as_str()
                )));
            }
            let mut texture = match usage {
                TextureUsage::Data => decode_data_texture(&job.bytes)?,
                TextureUsage::Pixel => decode_pixel_texture(&job.bytes)?,
                _ => decode_texture(&job.bytes)?,
            };
            texture.name = stem(&job.path);
            metrics.push((
                metrics::TEXTURE_PX.into(),
                f64::from(texture.width.max(texture.height)),
            ));
            metrics.push((metrics::WIDTH.into(), f64::from(texture.width)));
            metrics.push((metrics::HEIGHT.into(), f64::from(texture.height)));
            if ctx.target.textures {
                // A virtual texture's main artifact is a small ordinary texture for previews
                // and anything that does not sample virtually; its pages are a sub-asset that
                // the renderer streams by byte range (APIPE-43).
                let virtual_cook = match address {
                    Some(address) => Some(cook_virtual(
                        &texture,
                        &VirtualRequest {
                            usage,
                            compression: ctx.target.compression,
                            address,
                            page_texels: ctx.vt.page_texels,
                            bc7_quality: ctx.bc7_quality,
                            fallback_px: ctx.vt_fallback_px,
                        },
                        &ctx.jobs,
                    )?),
                    None => None,
                };
                let main = virtual_cook.as_ref().map_or(&texture, |v| &v.fallback);
                let cooked = cook_texture_with(
                    main,
                    usage,
                    ctx.target.compression,
                    ctx.target.mips,
                    &ctx.texture_options(),
                )?;
                // The variant's HDR cost, raw and as the package stores it (APIPE-50 C6). Only
                // this target reports it, so every other target's records stay as they were.
                if ctx.target.compression == Compression::Etc2
                    && matches!(
                        cooked.format,
                        euc_asset_format::TextureFormat::Rgb9e5
                            | euc_asset_format::TextureFormat::Rgba16F
                    )
                {
                    let raw: Vec<u8> = cooked.mips.concat();
                    let mut packed = Vec::new();
                    euc_compress::compress_zstd(
                        &raw,
                        IoSettings::default().zstd_level,
                        None,
                        &mut packed,
                    )
                    .map_err(|e| AssetError::Cook(e.to_string()))?;
                    metrics.push((metrics::HDR_BYTES.into(), raw.len() as f64));
                    metrics.push((metrics::HDR_ZSTD_BYTES.into(), packed.len() as f64));
                }
                outputs.push(Output::main(
                    job.id,
                    types::TEXTURE,
                    &texture.name,
                    cooked.encode(),
                ));
                if let Some(virtual_cook) = virtual_cook {
                    outputs.push(Output {
                        id: virtual_texture_id(job.id),
                        type_id: types::VIRTUAL_TEXTURE,
                        name: texture.name.clone(),
                        sub_path: Some(VIRTUAL_TEXTURE_SUB_PATH.to_string()),
                        bytes: virtual_cook.pages,
                    });
                }
            }
        }
        types::AUDIO => {
            let format = AssetFormat::of(Path::new(&job.path)).unwrap_or(AssetFormat::Wav);
            let wav = decode_sound(format, &job.bytes)?;
            let frames = wav.samples.len() as f64 / f64::from(wav.channels.max(1));
            metrics.push((
                metrics::AUDIO_SECONDS.into(),
                frames / f64::from(wav.sample_rate.max(1)),
            ));
            if ctx.target.audio {
                let settings = AudioCookSettings::from_importer(Some(&job.importer))?;
                outputs.push(Output::main(
                    job.id,
                    types::AUDIO,
                    &stem(&job.path),
                    cook_sound(&wav, &settings, &ctx.opus)?,
                ));
            }
        }
        types::DATA => {
            let text =
                std::str::from_utf8(&job.bytes).map_err(|e| AssetError::Ron(e.to_string()))?;
            ron::from_str::<ron::Value>(text).map_err(|e| AssetError::Ron(e.to_string()))?;
            outputs.push(Output::main(
                job.id,
                types::DATA,
                &stem(&job.path),
                job.bytes.clone(),
            ));
        }
        // A sprite sheet's PNG (an Aseprite export's or an `.msheet`'s) is read here, so it is a
        // reference of the sheet. The texture is
        // never block-compressed: pixel art keeps its exact texels.
        types::SPRITE_SHEET => {
            let mut read = |rel: &str| -> Result<Vec<u8>, AssetError> {
                let bytes = source_file(&ctx.content_root, rel)
                    .and_then(std::fs::read)
                    .map_err(|e| AssetError::Format(format!("{rel}: {e}")))?;
                read_files.push((rel.to_string(), ContentHash::of(&bytes)));
                Ok(bytes)
            };
            let (sheet, warnings) = crate::sheet_manifest::import_sheet(
                &job.path,
                &job.bytes,
                Some(&job.importer),
                &mut read,
            )?;
            out.warnings.extend(warnings);
            let [w, h] = sheet.texture_size;
            metrics.push((metrics::TEXTURE_PX.into(), f64::from(w.max(h))));
            metrics.push((metrics::WIDTH.into(), f64::from(w)));
            metrics.push((metrics::HEIGHT.into(), f64::from(h)));
            if ctx.target.textures {
                outputs.push(Output::main(
                    job.id,
                    types::SPRITE_SHEET,
                    &stem(&job.path),
                    sheet.encode(),
                ));
            }
        }
        // A baked voxel field is packed as it is, under its own type, so `euc_voxel` loads the
        // bytes the bake wrote (APIPE-49).
        types::VOXEL_BAKED => {
            outputs.push(Output::main(
                job.id,
                types::VOXEL_BAKED,
                &stem(&job.path),
                job.bytes.clone(),
            ));
        }
        // A chunked tilemap is packed as it is, under its own type, so a game reads its
        // chunks by byte range from the package as from the folder (TILE-05).
        types::TILE_CHUNKS => {
            outputs.push(Output::main(
                job.id,
                types::TILE_CHUNKS,
                &stem(&job.path),
                job.bytes.clone(),
            ));
        }
        // A cooked string table is packed as it is, under its own type, so `euc_ui_core` reads
        // the bytes `xtask loc-cook` wrote (UI-34).
        types::LOC_TABLE => {
            outputs.push(Output::main(
                job.id,
                types::LOC_TABLE,
                &stem(&job.path),
                job.bytes.clone(),
            ));
        }
        // A plain file (a font, a script, a style sheet) is packed as it is.
        types::FILE => {
            outputs.push(Output::main(
                job.id,
                types::FILE,
                &stem(&job.path),
                job.bytes.clone(),
            ));
        }
        other => return Err(AssetError::Cook(format!("no cook step for {other}"))),
    }
    metrics.push((metrics::SOURCE_BYTES.into(), job.bytes.len() as f64));

    let mut record = Record {
        references: read_files.clone(),
        outputs: Vec::new(),
        metrics: metrics.clone(),
        warnings: out.warnings.clone(),
    };
    for output in outputs {
        let artifact_key = CacheKey::builder("artifact", COOK_VERSION)
            .hash("source-key", key.0)
            .input("output", output.id.to_bytes().as_slice())
            .finish();
        if !ctx.fresh {
            ctx.ddc.put(&artifact_key, &output.bytes)?;
        }
        record.outputs.push((
            output.type_id.to_string(),
            output.name.clone(),
            output.sub_path.clone(),
            output.id,
            artifact_key,
        ));
        out.artifacts.push(Artifact {
            id: output.id,
            source: job.id,
            type_id: output.type_id.to_string(),
            name: output.name,
            sub_path: output.sub_path,
            hash: ContentHash::of(&output.bytes),
            bytes: output.bytes,
            cache_hit: false,
        });
    }
    if !ctx.fresh {
        ctx.ddc.put(&key, &record.encode())?;
    }
    out.references = read_files.into_iter().map(|(p, _)| p).collect();
    out.metrics = metrics
        .into_iter()
        .map(|(k, v)| (k, SettingValue::Float(v)))
        .collect();
    Ok(())
}

struct Output {
    id: AssetId,
    type_id: &'static str,
    name: String,
    sub_path: Option<String>,
    bytes: Vec<u8>,
}

impl Output {
    fn main(id: AssetId, type_id: &'static str, name: &str, bytes: Vec<u8>) -> Self {
        Self {
            id,
            type_id,
            name: name.to_string(),
            sub_path: None,
            bytes,
        }
    }
}

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

/// Sub-asset paths for a list of names under one kind.
#[cfg(mesh)]
fn sub_paths(policy: SubAssetIdPolicy, kind: &str, names: &[&str]) -> Vec<String> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let unique = names.iter().filter(|n| *n == name).count() == 1;
            policy.sub_path(kind, i, name, unique)
        })
        .collect()
}

/// The worker reads only bytes, so its external textures are relative to the FBX file: this
/// makes them content-relative, and the scene reads them.
#[cfg(mesh)]
fn resolve_fbx_textures(fbx_path: &str, scene: &mut SceneIr) {
    for texture in &mut scene.textures {
        if let TextureSource::External(file) = &mut texture.source {
            match gltf_import::join_gltf_uri(fbx_path, file) {
                Ok(rel) => {
                    scene.references.push(rel.clone());
                    *file = rel;
                }
                Err(e) => scene
                    .warnings
                    .push(format!("texture {}: {e}", texture.name)),
            }
        }
    }
    scene.references.sort();
    scene.references.dedup();
}

#[cfg(mesh)]
fn process_scene(
    ctx: &Ctx,
    source: AssetId,
    importer: &ImporterMeta,
    scene: &SceneIr,
    warnings: &mut Vec<String>,
) -> Result<Vec<Output>, AssetError> {
    let mut outputs = Vec::new();
    let sub = |kind: &str, names: Vec<&str>| -> Vec<(String, AssetId)> {
        sub_paths(ctx.policy, kind, &names)
            .into_iter()
            .map(|p| {
                let id = AssetId::derive(source, &p);
                (p, id)
            })
            .collect()
    };
    let mesh_ids = sub(
        "mesh",
        scene.meshes.iter().map(|m| m.name.as_str()).collect(),
    );
    let texture_ids = sub(
        "texture",
        scene.textures.iter().map(|t| t.name.as_str()).collect(),
    );
    let material_ids = sub(
        "material",
        scene.materials.iter().map(|m| m.name.as_str()).collect(),
    );
    let skin_ids = sub(
        "skeleton",
        scene.skins.iter().map(|s| s.name.as_str()).collect(),
    );
    let anim_ids = sub(
        "animation",
        scene.animations.iter().map(|a| a.name.as_str()).collect(),
    );
    let collider = ColliderAssetSettings::from_importer(Some(importer))?;
    // Mesh LODs the `.meta` asks for (IO-26).
    let lods = crate::mesh_lod::MeshLodSettings::from_importer(Some(importer))?;
    let lightmap_uvs = LightmapUvSettings::from_importer(Some(importer))?;
    let collider_ids = if collider.mode == CollisionMode::None {
        Vec::new()
    } else {
        sub(
            "collider",
            scene.meshes.iter().map(|m| m.name.as_str()).collect(),
        )
    };

    // Textures: embedded ones cook here; external ones are their own sources.
    let mut texture_asset: Vec<AssetId> = Vec::new();
    for (i, texture) in scene.textures.iter().enumerate() {
        match &texture.source {
            TextureSource::Embedded(image) => {
                texture_asset.push(texture_ids[i].1);
                if ctx.target.textures {
                    let cooked = cook_texture_with(
                        image,
                        texture.usage,
                        ctx.target.compression,
                        ctx.target.mips,
                        &ctx.texture_options(),
                    )?;
                    outputs.push(Output {
                        id: texture_ids[i].1,
                        type_id: types::TEXTURE,
                        name: texture.name.clone(),
                        sub_path: Some(texture_ids[i].0.clone()),
                        bytes: cooked.encode(),
                    });
                }
            }
            TextureSource::External(path) => {
                let id = ctx.ids.get(path).copied().unwrap_or_else(|| {
                    warnings.push(format!("texture {path} is not a known source"));
                    AssetId::NONE
                });
                texture_asset.push(id);
            }
        }
    }
    for (i, material) in scene.materials.iter().enumerate() {
        outputs.push(Output {
            id: material_ids[i].1,
            type_id: types::MATERIAL,
            name: material.name.clone(),
            sub_path: Some(material_ids[i].0.clone()),
            bytes: encode_material(material, &texture_asset),
        });
    }
    for (i, mesh) in scene.meshes.iter().enumerate() {
        // The lightmap UVs come first (LGT-71); the collider and the mesh processors below read the
        // mesh as imported.
        let laid_out = with_lightmap_uvs(mesh, &lightmap_uvs)?;
        // Submeshes keep material indices into the scene's material list.
        let (cooked, _) = optimize_mesh(&laid_out)?;
        let mesh_output = outputs.len();
        outputs.push(Output {
            id: mesh_ids[i].1,
            type_id: types::MESH,
            name: mesh.name.clone(),
            sub_path: Some(mesh_ids[i].0.clone()),
            bytes: crate::mesh_lod::cook_mesh_lods(&cooked, encode_cooked_mesh(&cooked)?, &lods)?,
        });
        // The mesh's collider, beside it at `collider/<name>` (APIPE-15).
        if let Some(bytes) = cook_collider(mesh, &collider, &ctx.colliders)? {
            outputs.push(Output {
                id: collider_ids[i].1,
                type_id: types::COLLIDER,
                name: mesh.name.clone(),
                sub_path: Some(collider_ids[i].0.clone()),
                bytes,
            });
        }
        // What the mesh processors make from it, beside it at `<kind>/<name>` (LGT-30).
        if !ctx.mesh_processors.is_empty() {
            let made = process_mesh(
                ctx,
                source,
                importer,
                scene,
                i,
                &outputs[mesh_output].bytes,
                warnings,
            )?;
            outputs.extend(made);
        }
    }
    for (i, skin) in scene.skins.iter().enumerate() {
        outputs.push(Output {
            id: skin_ids[i].1,
            type_id: types::SKELETON,
            name: skin.name.clone(),
            sub_path: Some(skin_ids[i].0.clone()),
            bytes: encode_skeleton(skin),
        });
    }
    for (i, clip) in scene.animations.iter().enumerate() {
        if clip
            .channels
            .iter()
            .any(|c| c.path == crate::ir::AnimPath::Weights)
        {
            warnings.push(format!(
                "{}: morph weights are cooked like any track",
                clip.name
            ));
        }
        let packed = compress_clip(clip, &ctx.anim)?;
        outputs.push(Output {
            id: anim_ids[i].1,
            type_id: types::ANIMATION,
            name: clip.name.clone(),
            sub_path: Some(anim_ids[i].0.clone()),
            bytes: packed.encode(),
        });
    }
    // The scene itself, at the source id.
    let ids =
        |list: &[(String, AssetId)]| -> Vec<AssetId> { list.iter().map(|(_, id)| *id).collect() };
    let record = CookedScene {
        name: scene.name.clone(),
        nodes: scene.nodes.clone(),
        roots: scene.roots.clone(),
        meshes: ids(&mesh_ids),
        materials: ids(&material_ids),
        textures: scene
            .textures
            .iter()
            .zip(&texture_asset)
            .map(|(texture, id)| CookedSceneTexture {
                name: texture.name.clone(),
                usage: texture.usage,
                id: *id,
                external: match &texture.source {
                    TextureSource::External(path) => Some(path.clone()),
                    TextureSource::Embedded(_) => None,
                },
            })
            .collect(),
        skins: ids(&skin_ids),
        animations: ids(&anim_ids),
    };
    outputs.push(Output::main(
        source,
        types::SCENE,
        &scene.name,
        record.encode(),
    ));
    Ok(outputs)
}

/// Runs every mesh processor over the scene's mesh `i` (its cooked bytes `cooked`): each output
/// becomes the sub-asset `<kind>/<mesh name>`, its id derived over every mesh's name as any
/// sub-asset's is, so it does not depend on which meshes a processor skipped (LGT-30).
#[cfg(mesh)]
fn process_mesh(
    ctx: &Ctx,
    source: AssetId,
    importer: &ImporterMeta,
    scene: &SceneIr,
    i: usize,
    cooked: &[u8],
    warnings: &mut Vec<String>,
) -> Result<Vec<Output>, AssetError> {
    let mesh = &scene.meshes[i];
    let names: Vec<&str> = scene.meshes.iter().map(|m| m.name.as_str()).collect();
    let pctx = crate::mesh_processor::MeshProcessorCtx::new(&ctx.runner, ctx.fresh);
    let input = crate::mesh_processor::MeshProcessorInput {
        mesh,
        cooked,
        importer,
    };
    let mut kinds: BTreeSet<&'static str> = BTreeSet::new();
    let mut outputs = Vec::new();
    for processor in &ctx.mesh_processors {
        let fail = |why: String| {
            AssetError::Cook(format!(
                "mesh processor {} on mesh {}: {why}",
                processor.name(),
                mesh.name
            ))
        };
        let made = processor.process(&pctx, &input);
        warnings.extend(
            pctx.take_warnings()
                .into_iter()
                .map(|w| format!("{} on mesh {}: {w}", processor.name(), mesh.name)),
        );
        for out in made.map_err(fail)? {
            crate::mesh_processor::check_kind(out.kind).map_err(fail)?;
            if !kinds.insert(out.kind) {
                return Err(fail(format!("output kind {:?} written twice", out.kind)));
            }
            if out.type_id.is_empty() {
                return Err(fail(format!("output kind {:?} has no type", out.kind)));
            }
            let sub_path = sub_paths(ctx.policy, out.kind, &names).swap_remove(i);
            outputs.push(Output {
                id: AssetId::derive(source, &sub_path),
                type_id: out.type_id,
                name: mesh.name.clone(),
                sub_path: Some(sub_path),
                bytes: out.bytes,
            });
        }
    }
    Ok(outputs)
}

/// A cooked scene (`MSCN`): its nodes as imported, and its parts as asset ids. Meshes,
/// materials, skeletons, clips and embedded textures are sub-assets of the scene's source in
/// the same package; an external texture is its image's own asset. Node `mesh` and `skin`
/// indices index [`CookedScene::meshes`] and [`CookedScene::skins`].
#[derive(Clone, Debug, PartialEq)]
pub struct CookedScene {
    pub name: String,
    pub nodes: Vec<NodeIr>,
    pub roots: Vec<u32>,
    pub meshes: Vec<AssetId>,
    pub materials: Vec<AssetId>,
    pub textures: Vec<CookedSceneTexture>,
    pub skins: Vec<AssetId>,
    pub animations: Vec<AssetId>,
}

/// One texture of a cooked scene, in the order of the scene's textures.
#[derive(Clone, Debug, PartialEq)]
pub struct CookedSceneTexture {
    pub name: String,
    pub usage: TextureUsage,
    /// The cooked texture. [`AssetId::NONE`] for an external image that is not a source.
    pub id: AssetId,
    /// The content path of an external image; `None` for one embedded in the scene file.
    pub external: Option<String>,
}

impl CookedScene {
    pub fn encode(&self) -> Vec<u8> {
        let ids =
            |list: &[AssetId]| -> Vec<[u8; 16]> { list.iter().map(|id| id.to_bytes()).collect() };
        let mut w = Writer::with_magic(b"MSCN", MSCN_VERSION);
        w.str(&self.name);
        w.put(&self.nodes);
        w.put(&self.roots);
        w.put(&ids(&self.meshes));
        w.put(&ids(&self.materials));
        w.len(self.textures.len());
        for texture in &self.textures {
            w.str(&texture.name);
            w.put(&texture.usage);
            w.put(&texture.id.to_bytes());
            w.put(&texture.external);
        }
        w.put(&ids(&self.skins));
        w.put(&ids(&self.animations));
        w.finish()
    }

    /// Reads `MSCN` and checks every index. Version 1 scenes do not list their meshes and
    /// textures, so they ask for the content to be cooked again.
    pub fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
        let (mut r, version) = Reader::with_magic(bytes, b"MSCN", MSCN_VERSION, "cooked scene")?;
        if version < MSCN_VERSION {
            return Err(r
                .err(&format!(
                    "version {version} does not list its parts; cook the content again"
                ))
                .into());
        }
        let ids = |r: &mut Reader<'_>| -> Result<Vec<AssetId>, AssetError> {
            Ok(r.get::<Vec<[u8; 16]>>()?
                .into_iter()
                .map(AssetId::from_bytes)
                .collect())
        };
        let name = r.str()?;
        let nodes: Vec<NodeIr> = r.get()?;
        let roots: Vec<u32> = r.get()?;
        let meshes = ids(&mut r)?;
        let materials = ids(&mut r)?;
        let count = r.len(22)?;
        let mut textures = Vec::with_capacity(count);
        for _ in 0..count {
            textures.push(CookedSceneTexture {
                name: r.str()?,
                usage: r.get()?,
                id: AssetId::from_bytes(r.get()?),
                external: r.get()?,
            });
        }
        let skins = ids(&mut r)?;
        let animations = ids(&mut r)?;
        r.end()?;
        let n = nodes.len() as u32;
        let bad_node = nodes.iter().any(|node| {
            node.parent.is_some_and(|p| p >= n)
                || node.children.iter().any(|c| *c >= n)
                || node.mesh.is_some_and(|m| m as usize >= meshes.len())
                || node.skin.is_some_and(|s| s as usize >= skins.len())
        });
        if bad_node || roots.iter().any(|root| *root >= n) {
            return Err(r.err("a node index is out of range").into());
        }
        Ok(Self {
            name,
            nodes,
            roots,
            meshes,
            materials,
            textures,
            skins,
            animations,
        })
    }
}

/// `MMAT`: factors, alpha, and texture slots as asset ids with their UV set.
pub fn encode_material(material: &MaterialIr, textures: &[AssetId]) -> Vec<u8> {
    let mut w = Writer::with_magic(b"MMAT", 1);
    w.str(&material.name);
    w.put(&material.base_color);
    w.f32(material.metallic);
    w.f32(material.roughness);
    w.f32(material.normal_scale);
    w.f32(material.occlusion_strength);
    w.put(&material.emissive);
    match material.alpha_mode {
        AlphaMode::Opaque => w.u8(0),
        AlphaMode::Mask(cutoff) => {
            w.u8(1);
            w.f32(cutoff);
        }
        AlphaMode::Blend => w.u8(2),
    }
    w.bool(material.double_sided);
    let slot = |r: &Option<TextureRef>| {
        r.and_then(|r| {
            textures
                .get(r.texture as usize)
                .map(|id| (id.to_bytes(), r.uv_set))
        })
    };
    for r in [
        &material.base_color_texture,
        &material.metallic_roughness_texture,
        &material.normal_texture,
        &material.occlusion_texture,
        &material.emissive_texture,
    ] {
        match slot(r) {
            Some((id, uv)) => {
                w.u8(1);
                w.put(&id);
                w.u32(uv);
            }
            None => w.u8(0),
        }
    }
    w.finish()
}

/// Reads `MMAT` back. `textures` are the asset ids of the scene's textures in order
/// ([`CookedScene::textures`]); each slot's id becomes the index of the first texture with it.
pub fn decode_material(bytes: &[u8], textures: &[AssetId]) -> Result<MaterialIr, AssetError> {
    let (mut r, _) = Reader::with_magic(bytes, b"MMAT", 1, "cooked material")?;
    let mut material = MaterialIr {
        name: r.str()?,
        base_color: r.get()?,
        metallic: r.f32()?,
        roughness: r.f32()?,
        normal_scale: r.f32()?,
        occlusion_strength: r.f32()?,
        emissive: r.get()?,
        ..MaterialIr::default()
    };
    material.alpha_mode = match r.u8()? {
        0 => AlphaMode::Opaque,
        1 => AlphaMode::Mask(r.f32()?),
        2 => AlphaMode::Blend,
        _ => return Err(r.err("bad alpha mode").into()),
    };
    material.double_sided = r.bool()?;
    for slot in [
        &mut material.base_color_texture,
        &mut material.metallic_roughness_texture,
        &mut material.normal_texture,
        &mut material.occlusion_texture,
        &mut material.emissive_texture,
    ] {
        *slot = match r.u8()? {
            0 => None,
            1 => {
                let id = AssetId::from_bytes(r.get()?);
                let uv_set = r.u32()?;
                let texture = textures.iter().position(|t| *t == id).ok_or_else(|| {
                    r.err("a texture slot names a texture the scene does not list")
                })?;
                Some(TextureRef {
                    texture: texture as u32,
                    uv_set,
                })
            }
            _ => return Err(r.err("bad texture slot").into()),
        };
    }
    r.end()?;
    Ok(material)
}

/// `MSKL`: joints parent-first with rest poses and inverse bind matrices.
pub fn encode_skeleton(skin: &SkeletonIr) -> Vec<u8> {
    let mut w = Writer::with_magic(b"MSKL", 1);
    w.put(skin);
    w.finish()
}

/// Reads `MSKL` back.
pub fn decode_skeleton(bytes: &[u8]) -> Result<SkeletonIr, AssetError> {
    let (mut r, _) = Reader::with_magic(bytes, b"MSKL", 1, "cooked skeleton")?;
    let skin = r.get()?;
    r.end()?;
    Ok(skin)
}

/// Reads cooked audio back to PCM: `EAM1` media (PCM16, IMA ADPCM or Opus, decoded whole),
/// or the `MAUD` that packages cooked before APIPE-08 hold.
pub fn decode_audio(bytes: &[u8]) -> Result<crate::PcmWav, AssetError> {
    if bytes.starts_with(&euc_audio_codec::MAGIC) {
        let (samples, format) = euc_audio_codec::decode_media(bytes)
            .map_err(|e| AssetError::Format(format!("audio: {}", e.0)))?;
        return Ok(crate::PcmWav {
            sample_rate: format.sample_rate,
            channels: format.channels as u16,
            samples,
        });
    }
    let (mut r, _) = Reader::with_magic(bytes, b"MAUD", 1, "cooked audio")?;
    let sample_rate = r.u32()?;
    let channels = r.u16()?;
    let format = r.u8()?;
    let data = r.blob()?;
    r.end()?;
    let samples = match format {
        0 => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0)
            .collect(),
        1 => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect(),
        _ => return Err(AssetError::Format("unknown audio format".into())),
    };
    Ok(crate::PcmWav {
        sample_rate,
        channels,
        samples,
    })
}

#[derive(Serialize)]
struct ManifestEntry {
    id: AssetId,
    #[serde(rename = "type")]
    type_id: String,
    path: String,
    hash: ContentHash,
    size: u64,
}

#[derive(Serialize)]
struct Manifest {
    target: String,
    package: String,
    merkle_root: String,
    /// The cook host's maths fingerprint, which keys the audio steps (APIPE-08).
    host_math: String,
    /// The cook host's physics maths fingerprint, which keys hull and decompose colliders
    /// (APIPE-15).
    host_math_collider: String,
    assets: Vec<ManifestEntry>,
}

/// What decides a package's build id besides its artifacts, in order. `colliders` is whether the
/// package holds a cooked collider: only then do the collider format and cooker join, so content
/// with no colliders gets the same build id from a build with or without `mesh` (KERN-18).
pub(crate) fn build_id_fields(zstd_level: u8, colliders: bool) -> Vec<Vec<u8>> {
    #[cfg_attr(not(mesh), allow(unused_mut))]
    let mut fields = vec![
        // The package format and its codec (the libzstd version, the codec's parameters and the
        // level). Two packages whose bytes differ never share a build id.
        euc_io::package::VERSION.to_le_bytes().to_vec(),
        euc_io::package::codec_fingerprint().to_le_bytes().to_vec(),
        vec![zstd_level],
        // Cooked audio's bytes also depend on the audio codec (APIPE-08). The host's maths is not
        // hashed: identical bytes cooked on two hosts keep one build id, and the manifest
        // records it.
        euc_audio_codec::FINGERPRINT.as_bytes().to_vec(),
    ];
    // Cooked colliders' bytes depend on the collider format and the cooker (PHYS-04 decision).
    // The host's maths is not hashed either: the manifest records it. Only a `mesh` build cooks
    // colliders.
    #[cfg(mesh)]
    if colliders {
        fields.push(euc_physics_format::FORMAT_VERSION.to_le_bytes().to_vec());
        fields.push(euc_physics_cook::fingerprint().to_vec());
    }
    #[cfg(not(mesh))]
    let _ = colliders;
    fields
}

/// How a release package is written: its zstd level and, for a target with range chunks, the
/// chunk size in bytes (0 for none) and the dependency index it carries (IO-17).
#[derive(Clone, Debug)]
struct ReleaseLayout {
    zstd_level: u8,
    /// `cook.stream_tail_px`: textures with larger mips are split into levels (IO-06).
    stream_tail_px: u32,
    range_chunk: u32,
    dependencies: Option<Vec<u8>>,
    /// Write the block hash table, so a browser checks each signed block it fetches (IO-22).
    block_leaves: bool,
    /// The cook's start set (IO-20): laid out first and named in the dependency index.
    start: StartSet,
}

/// The cook's start set (IO-20): the content paths `cook.start_content` names, sorted and
/// without repeats, and every asset their sources' hard dependency closure cooked to.
#[derive(Clone, Debug, Default)]
struct StartSet {
    roots: Vec<String>,
    ids: BTreeSet<AssetId>,
}

/// The start set of `roots` (IO-20): every artifact of every source in their hard closure. A
/// root the cook does not have fails the cook, naming it.
fn start_set(db: &AssetDb, report: &CookReport, roots: &[String]) -> Result<StartSet, AssetError> {
    let roots: BTreeSet<String> = roots.iter().cloned().collect();
    if roots.is_empty() {
        return Ok(StartSet::default());
    }
    let by_source: BTreeMap<AssetId, &SourceCook> = report
        .sources
        .iter()
        .map(|source| (source.id, source))
        .collect();
    let mut sources = Vec::new();
    for root in &roots {
        let source = report
            .sources
            .iter()
            .find(|source| &source.path == root && !source.artifacts.is_empty())
            .ok_or_else(|| {
                AssetError::Cook(format!(
                    "cook.start_content names {root}, which this cook does not have"
                ))
            })?;
        sources.push(source.id);
    }
    let mut ids = BTreeSet::new();
    for dep in db
        .graph()
        .closure(&sources, euc_asset_db::EdgeMask::HARD, u32::MAX)
    {
        if let Some(source) = by_source.get(&dep) {
            ids.extend(source.artifacts.iter().map(|artifact| artifact.id));
        }
    }
    Ok(StartSet {
        roots: roots.into_iter().collect(),
        ids,
    })
}

/// The dependency index of a package read over HTTP (IO-17): for each content path, every
/// asset its source's hard dependency closure cooked to, its own sub-assets included, so a
/// browser fetches an asset with everything it needs.
fn dependency_index(
    db: &AssetDb,
    report: &CookReport,
    start: &StartSet,
) -> Result<Vec<u8>, AssetError> {
    let by_source: BTreeMap<AssetId, Vec<AssetId>> = report
        .sources
        .iter()
        .map(|source| {
            (
                source.id,
                source
                    .artifacts
                    .iter()
                    .map(|artifact| artifact.id)
                    .collect(),
            )
        })
        .collect();
    let mut index = crate::content::DependencyIndex::default();
    if let Some(source) = report
        .sources
        .iter()
        .find(|source| source.path == crate::content::DEPENDENCY_INDEX)
    {
        return Err(AssetError::Cook(format!(
            "{}: the web-client package keeps this path for its dependency index; move the file",
            source.path
        )));
    }
    for source in &report.sources {
        if source.artifacts.is_empty() {
            continue;
        }
        let mut ids: BTreeSet<AssetId> = BTreeSet::new();
        for dep in db
            .graph()
            .closure(&[source.id], euc_asset_db::EdgeMask::HARD, u32::MAX)
        {
            ids.extend(by_source.get(&dep).into_iter().flatten().copied());
        }
        index
            .assets
            .insert(source.path.clone(), ids.into_iter().collect());
    }
    index.start = start.ids.iter().copied().collect();
    Ok(index.encode())
}

/// A cooked texture's package levels when it has mips above `tail_px` (IO-06): its mip tail,
/// then one level per larger mip ([`euc_asset_format::split_texture_levels`]). `None` keeps
/// the asset as one level: not a texture, not an `MTEX` record, or no mip above the tail.
fn texture_levels(type_id: &str, bytes: &[u8], tail_px: u32) -> Option<Vec<Vec<u8>>> {
    if type_id != types::TEXTURE || tail_px == 0 {
        return None;
    }
    let texture = euc_asset_format::CookedTexture::decode(bytes).ok()?;
    let levels = euc_asset_format::split_texture_levels(&texture, tail_px);
    (levels.len() > 1).then_some(levels)
}

/// A mesh's package levels when it cooked LODs (IO-26): one `MLOD` record a LOD, coarsest
/// first ([`crate::mesh_lod::split_mesh_levels`]). `None` keeps the asset as one level.
fn mesh_levels(type_id: &str, bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    (type_id == types::MESH)
        .then(|| crate::mesh_lod::split_mesh_levels(bytes))
        .flatten()
}

fn write_release(
    report: &CookReport,
    target: &CookTarget,
    dir: &Path,
    layout: ReleaseLayout,
    jobs: &JobSystem,
) -> Result<(PathBuf, PathBuf, PathBuf), AssetError> {
    let ReleaseLayout {
        zstd_level,
        stream_tail_px,
        range_chunk,
        dependencies,
        block_leaves,
        start,
    } = layout;
    std::fs::create_dir_all(dir)
        .map_err(|e| AssetError::Cook(format!("{}: {e}", dir.display())))?;
    let mut build = ContentHash::hasher();
    let colliders = report
        .artifacts()
        .any(|artifact| artifact.type_id == types::COLLIDER);
    for field in build_id_fields(zstd_level, colliders) {
        build.field(&field);
    }
    // The layout changes the package's bytes; packages without range chunks keep their ids.
    if range_chunk > 0 {
        build.field(b"range chunks");
        build.field(&range_chunk.to_le_bytes());
    }
    // The block hash table changes the bytes too; only packages that carry it name it.
    if block_leaves {
        build.field(b"block leaves");
    }
    // The dependency index: a changed hard edge changes it without changing any asset's bytes.
    if let Some(index) = &dependencies {
        build.field(b"dependencies");
        build.field(index);
    }
    // The start roots change the layout (IO-20); a cook without them keeps its id.
    if !start.roots.is_empty() {
        build.field(b"start");
        for root in &start.roots {
            build.field(root.as_bytes());
        }
    }
    // With a start set, its assets sit first in the data (locality 0) and the rest after
    // (locality 1); without one every asset is 0, as before IO-20.
    let locality =
        |id: AssetId| -> u64 { u64::from(!start.ids.is_empty() && !start.ids.contains(&id)) };
    // Textures with mips above the tail are split into levels that stream by distance
    // (IO-06). Packages where nothing splits keep their bytes and ids.
    let mut split: BTreeMap<AssetId, Vec<Vec<u8>>> = BTreeMap::new();
    for artifact in report.artifacts() {
        if let Some(levels) =
            texture_levels(artifact.type_id.as_str(), &artifact.bytes, stream_tail_px)
        {
            split.insert(artifact.id, levels);
        }
    }
    if !split.is_empty() {
        build.field(b"stream tail");
        build.field(&stream_tail_px.to_le_bytes());
    }
    // Meshes with LODs are split into one level a LOD (IO-26); their artifact bytes are already
    // in the build id below, so only packages that split one name it.
    let mut lods_split = false;
    for artifact in report.artifacts() {
        if let Some(levels) = mesh_levels(artifact.type_id.as_str(), &artifact.bytes) {
            split.insert(artifact.id, levels);
            lods_split = true;
        }
    }
    if lods_split {
        build.field(b"mesh lods");
    }
    // The id and type too: an asset that changes either keeps its bytes but not its build.
    for artifact in report.artifacts() {
        build.field(&artifact.hash.0);
        build.field(&artifact.id.to_bytes());
        build.field(artifact.type_id.as_bytes());
    }
    let build_id = u128::from_le_bytes(build.finish().0[..16].try_into().expect("16"));
    let platform = euc_io::package::type_code(&target.platform);
    let mut writer = PackageWriter::new(build_id, platform);
    writer
        .set_zstd_level(zstd_level)
        .map_err(|e| AssetError::Cook(e.to_string()))?;
    writer
        .set_range_chunk(range_chunk)
        .map_err(|e| AssetError::Cook(e.to_string()))?;
    writer.set_block_leaves(block_leaves);
    let mut entries = Vec::new();
    let mut registry = RegistryWriter::new();
    let package_hint = registry.package(build_id)?;
    for source in &report.sources {
        for artifact in &source.artifacts {
            let path = match &artifact.sub_path {
                Some(sub) => format!("{}#{sub}", source.path),
                None => source.path.clone(),
            };
            writer
                .add(PackageAsset {
                    id: artifact.id,
                    type_name: artifact.type_id.clone(),
                    path: artifact.sub_path.is_none().then(|| source.path.clone()),
                    locality: locality(artifact.id),
                    levels: split
                        .remove(&artifact.id)
                        .unwrap_or_else(|| vec![artifact.bytes.clone()]),
                })
                .map_err(|e| AssetError::Cook(e.to_string()))?;
            let flags = if artifact.sub_path.is_some() {
                EntryFlags::SUB_ASSET
            } else {
                EntryFlags::default()
            };
            registry.add(artifact.id, &artifact.type_id, flags, package_hint)?;
            entries.push(ManifestEntry {
                id: artifact.id,
                type_id: artifact.type_id.clone(),
                path,
                hash: artifact.hash,
                size: artifact.bytes.len() as u64,
            });
        }
    }
    if let Some(index) = dependencies {
        // In the package's block hashes and Merkle root as every asset is, and in the build id
        // above.
        writer
            .add(PackageAsset {
                id: AssetId::from_path(crate::content::DEPENDENCY_INDEX),
                type_name: crate::content::DEPENDENCY_INDEX_TYPE.into(),
                path: Some(crate::content::DEPENDENCY_INDEX.into()),
                locality: 0,
                levels: vec![index],
            })
            .map_err(|e| AssetError::Cook(e.to_string()))?;
    }
    let package = dir.join(PACKAGE_FILE);
    let summary = writer
        .write_to_on(&package, Some(jobs))
        .map_err(|e| AssetError::Cook(e.to_string()))?;
    let registry_path = dir.join(REGISTRY_FILE);
    registry.write_to(&registry_path)?;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = Manifest {
        target: target.name.clone(),
        package: PACKAGE_FILE.into(),
        merkle_root: summary.merkle_root.to_hex(),
        host_math: host_math_hex().into(),
        host_math_collider: host_math_collider(),
        assets: entries,
    };
    let text =
        ron::ser::to_string_pretty(&manifest, ron::ser::PrettyConfig::default().new_line("\n"))
            .map_err(|e| AssetError::Cook(e.to_string()))?;
    let manifest_path = dir.join(COOK_MANIFEST_FILE);
    euc_asset_db::write_atomic(&manifest_path, text.as_bytes())?;
    Ok((package, registry_path, manifest_path))
}

/// One row of the licence report. `asset`, `licence` and `attribution` are the fields
/// packaging's content notices read; the rest says where the bytes came from.
#[derive(Serialize)]
struct LicenceRow {
    asset: String,
    licence: String,
    attribution: String,
    origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    approved_by: Option<String>,
    cooked: bool,
}

/// Writes `licences.json` and `licences.md` into `dir`: every source with provenance for its
/// current bytes, its SPDX licence, attribution and origin, then the sources with none and
/// the cook's ship-blocking findings. Returns the JSON path.
fn write_licence_report(
    db: &AssetDb,
    report: &CookReport,
    dir: &Path,
) -> Result<PathBuf, AssetError> {
    let cooked: BTreeSet<AssetId> = report.sources.iter().map(|s| s.id).collect();
    let mut rows = Vec::new();
    let mut unlicensed = Vec::new();
    let mut sources: Vec<_> = db
        .records()
        .filter(|record| record.parent.is_none() && record.importer.is_some())
        .filter_map(|record| Some((record.source_path.clone()?, record)))
        .collect();
    sources.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, record) in sources {
        let entry = record
            .source_hash
            .and_then(|hash| record.provenance.for_hash(hash));
        let Some(entry) = entry else {
            unlicensed.push(path);
            continue;
        };
        let (origin, source_url) = match &entry.origin {
            Origin::Human { user, .. } => (format!("person {user}"), None),
            Origin::Agent { role, run, task } => (
                format!(
                    "agent {role}, run {run}{}",
                    task.as_deref()
                        .map(|t| format!(", task {t}"))
                        .unwrap_or_default()
                ),
                None,
            ),
            Origin::Generated { backend, task, .. } => (
                format!(
                    "generated by {backend}{}",
                    task.as_deref()
                        .map(|t| format!(" for task {t}"))
                        .unwrap_or_default()
                ),
                None,
            ),
            Origin::ThirdParty { source_url, vendor } => (
                format!(
                    "third party{}",
                    vendor
                        .as_deref()
                        .map(|v| format!(" ({v})"))
                        .unwrap_or_default()
                ),
                Some(source_url.clone()),
            ),
            Origin::Procedural {
                graph, seed, node, ..
            } => (
                format!(
                    "procedural {graph} seed {seed}{}",
                    if node.is_empty() {
                        String::new()
                    } else {
                        format!(" ({node})")
                    }
                ),
                None,
            ),
        };
        rows.push(LicenceRow {
            asset: path,
            licence: entry.licence.clone(),
            attribution: entry.attribution.clone().unwrap_or_default(),
            origin,
            source_url,
            approved_by: entry.approved_by.as_ref().map(|u| u.as_str().to_string()),
            cooked: cooked.contains(&record.id),
        });
    }
    let json = serde_json::to_string_pretty(&rows).map_err(|e| AssetError::Cook(e.to_string()))?;
    let json_path = dir.join(LICENCE_REPORT_JSON);
    euc_asset_db::write_atomic(&json_path, format!("{json}\n").as_bytes())?;

    let cell = |text: &str| text.replace('|', "\\|").replace('\n', " ");
    let mut md = format!(
        "# Licence report\n\n{} cook for {}: {} sources with provenance, {} without.\n\n",
        report.mode.as_str(),
        report.target,
        rows.len(),
        unlicensed.len()
    );
    md.push_str(
        "| Asset | Licence | Attribution | Origin | Approved by |\n|---|---|---|---|---|\n",
    );
    for row in &rows {
        md.push_str(&format!(
            "| {} | {} | {} | {}{} | {} |\n",
            cell(&row.asset),
            cell(&row.licence),
            cell(&row.attribution),
            cell(&row.origin),
            row.source_url
                .as_deref()
                .map(|url| format!(", {}", cell(url)))
                .unwrap_or_default(),
            row.approved_by
                .as_deref()
                .map(cell)
                .unwrap_or_else(|| "not yet".into()),
        ));
    }
    if !unlicensed.is_empty() {
        md.push_str("\n## No provenance for the current bytes\n\n");
        for path in &unlicensed {
            md.push_str(&format!("- {path}\n"));
        }
    }
    let blockers: Vec<_> = report
        .validation
        .results
        .iter()
        .filter(|r| r.severity == Severity::ShipBlocker)
        .collect();
    if !blockers.is_empty() {
        md.push_str(&format!("\n## Ship-blockers ({})\n\n", blockers.len()));
        for r in blockers {
            let path = db
                .get(r.asset)
                .map(|rec| rec.display_path(None))
                .unwrap_or_else(|| r.asset.to_string());
            md.push_str(&format!("- {path}: {} ({})\n", r.message, r.rule));
        }
    }
    euc_asset_db::write_atomic(&dir.join(LICENCE_REPORT_MD), md.as_bytes())?;
    Ok(json_path)
}

/// True for a file the content's notices include: a licence text, credits, or the source list.
/// Files an importer reads and `.meta` sidecars are not notices.
pub fn is_notice_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".meta") || importer_for(&lower).is_some() {
        return false;
    }
    lower == euc_asset_db::SOURCE_LIST_FILE
        || [
            "license",
            "licence",
            "copying",
            "copyright",
            "notice",
            "unlicense",
            "ofl",
            "credits",
            "authors",
        ]
        .iter()
        .any(|start| lower.starts_with(start))
}

/// Copies the content's notices ([`is_notice_file`]) into `dir` at their content paths,
/// replacing what a cook left there before. Returns their paths, sorted.
fn copy_notices(content_root: &Path, dir: &Path) -> Result<Vec<String>, AssetError> {
    let fail =
        |path: &Path, e: std::io::Error| AssetError::Cook(format!("{}: {e}", path.display()));
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| fail(dir, e))?;
    }
    let mut found = Vec::new();
    let mut pending = vec![content_root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let entries = std::fs::read_dir(&folder).map_err(|e| fail(&folder, e))?;
        for entry in entries {
            let entry = entry.map_err(|e| fail(&folder, e))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                pending.push(path);
            } else if is_notice_file(&name)
                && let Some(rel) = relative(content_root, &path)
            {
                found.push(rel);
            }
        }
    }
    found.sort();
    for rel in &found {
        let target = dir.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| fail(parent, e))?;
        }
        source_file(content_root, rel)
            .and_then(|source| std::fs::copy(source, &target))
            .map_err(|e| fail(&target, e))?;
    }
    Ok(found)
}

/// Pixels of a cooked texture's top level as RGBA8, for previews.
pub fn texture_preview(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), AssetError> {
    let cooked = crate::texture::CookedTexture::decode(bytes)?;
    let rgba = cooked.level_rgba8(0)?;
    Ok((cooked.width, cooked.height, rgba))
}

/// The file at content-relative `rel` under `root`, refusing a path, or a link along it, that
/// leads out of `root` (IO-14): `PermissionDenied` for an escape, `NotFound` for a missing file
/// or a missing content folder, and `Other` for a content folder that does not resolve (IO-15).
fn source_file(root: &Path, rel: impl AsRef<str>) -> std::io::Result<PathBuf> {
    use std::io::ErrorKind;
    let rel = rel.as_ref();
    match euc_io::file_under(root, rel) {
        Ok(Some(path)) => Ok(path),
        Ok(None) => Err(std::io::Error::new(
            ErrorKind::NotFound,
            format!("{rel} is not a file under the content root"),
        )),
        Err(err) => {
            let kind = match err {
                euc_io::IoError::EscapesMount(_) => ErrorKind::PermissionDenied,
                euc_io::IoError::NotFound(_) => ErrorKind::NotFound,
                _ => ErrorKind::Other,
            };
            Err(std::io::Error::new(kind, err.to_string()))
        }
    }
}

/// IO-15: a missing content folder reads as not found, not as a refused escape.
#[test]
fn a_missing_content_folder_reads_as_not_found() {
    let root = std::env::temp_dir().join(format!("euc-cook-noroot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let err = source_file(&root, "a.png").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
    assert!(err.to_string().contains("does not exist"), "{err}");
    let err = source_file(&root, "../a.png").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
}

/// IO-14: the cook's reads refuse a link out of the content root, and follow one inside it.
#[cfg(all(test, unix))]
#[test]
fn the_cook_refuses_a_link_out_of_the_content_root() {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("euc-cook-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (root, outside) = (base.join("content"), base.join("outside"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.bin"), b"secret").unwrap();
    std::fs::write(root.join("mesh.bin"), b"mesh").unwrap();
    symlink(outside.join("secret.bin"), root.join("leak.bin")).unwrap();
    symlink(root.join("mesh.bin"), root.join("alias.bin")).unwrap();
    let refused = source_file(&root, "leak.bin").unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        source_file(&root, "missing.bin").unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(
        std::fs::read(source_file(&root, "alias.bin").unwrap()).unwrap(),
        b"mesh"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// At most `max` bytes from the start of the file at `path`: a bounded read of a huge file reads
/// only its bound (APIPE-36).
#[cfg(mesh)]
fn read_prefix(path: &std::path::Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(max)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The cook's `.mtl` reader for the OBJ import: each read is at most `limit + 1` bytes from the
/// file under `root`, and is recorded in `read_files` (APIPE-36).
#[cfg(mesh)]
fn mtl_reader<'a>(
    root: &'a std::path::Path,
    read_files: &'a mut Vec<(String, ContentHash)>,
) -> impl FnMut(&str, usize) -> Result<Vec<u8>, AssetError> + 'a {
    move |rel: &str, limit: usize| {
        let bytes = source_file(root, rel)
            .and_then(|path| read_prefix(&path, limit as u64 + 1))
            .map_err(|e| AssetError::Gltf(format!("{rel}: {e}")))?;
        read_files.push((rel.to_string(), ContentHash::of(&bytes)));
        Ok(bytes)
    }
}

/// APIPE-36: the cook's `.mtl` callback passes the import's bound: a limit of 100 reads 101
/// bytes of a 10,000-byte file, and records what it read.
#[cfg(all(test, mesh))]
#[test]
fn the_cook_mtl_callback_reads_only_its_bound() {
    let dir = tempfile_dir("euc-cook-mtl");
    std::fs::write(dir.join("big.mtl"), vec![b'#'; 10_000]).unwrap();
    let mut read_files = Vec::new();
    let bytes = mtl_reader(&dir, &mut read_files)("big.mtl", 100).unwrap();
    assert_eq!(bytes.len(), 101);
    assert_eq!(
        read_files,
        vec![("big.mtl".to_string(), ContentHash::of(&bytes))]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fresh, empty folder for one test.
#[cfg(all(test, mesh))]
fn tempfile_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// APIPE-36: the cook's `.mtl` read stops at its bound. The file is 64 GiB and sparse, so reading
/// it whole would not finish.
/// Unix only: there `set_len` makes a sparse file; on NTFS it may reserve the full 64 GiB.
#[cfg(all(test, mesh, unix))]
#[test]
fn a_cook_prefix_read_reads_only_its_bound() {
    // Removed even when an assert fails: a full-size file would be left behind otherwise.
    struct RemoveOnDrop(std::path::PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("euc-cook-prefix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _remove = RemoveOnDrop(dir.clone());
    let path = dir.join("huge.mtl");
    std::fs::File::create(&path)
        .unwrap()
        .set_len(64 << 30)
        .unwrap();
    assert_eq!(read_prefix(&path, 4097).unwrap().len(), 4097);
}
