//! The asset pipeline: import glTF and GLB, FBX (in a worker process), PNG, EXR, WAV and RON;
//! optimise meshes, compress textures (BC7/BC5) and animation; keep derived data in an on-disk
//! cache; cook for a target; and hot reload changed sources.
//!
//! A game loads its content at run time through [`Content`], from its `content/` folder or the
//! cook's `content.mpak`, with the same calls ([`content`]).
//!
//! `SourceLoader::load_mesh` is what a plugin calls to turn `meshes/box.gltf` into a mesh.
//! A later call in the same process sees the file if it changed on disk.
//! OpenUSD is not a dependency. Its licence is not chosen.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
pub mod anim;
pub mod audio_cook;
mod bc7;
#[cfg(mesh)]
pub mod collider_cook;
pub mod content;
pub mod cook;
mod etc2;
/// The derived-data cache and the cook step harness, from `euc_ddc` (APIPE-09).
pub mod ddc {
    pub use euc_ddc::*;
}
#[cfg(mesh)]
pub mod cluster_cook;
#[cfg(mesh)]
mod fbx_import;
pub mod generate;
#[cfg(mesh)]
mod gltf_import;
pub mod heightmap;
pub mod hot_reload;
mod image_import;
#[cfg(mesh)]
pub mod impostor_cook;
pub mod ir;
#[cfg(mesh)]
mod lightmap_uvs;
mod mesh;
pub mod mesh_lod;
pub mod mesh_processor;
#[cfg(mesh)]
mod obj_import;
pub mod placeholder;
mod raster;
mod scene_import;
mod settings;
pub mod sheet_manifest;
mod sound_import;
pub mod sprite_sheet;
mod texture;
mod vt_cook;

#[cfg(feature = "tools")]
pub use agent_surface::{AssetSurface, MeshPreview, PreviewFrame};
pub use anim::{compress_clip, AnimSettings, CompressedClip, ANIM_PROCESSOR_VERSION};
pub use bc7::{bc7_encode_block_with, Bc7Quality};
pub use etc2::{eac11_encode_block, eac_encode_block, etc2_rgb_encode_block};
pub use vt_cook::{
    cook_virtual_texture, cook_virtual_texture_hdr, virtual_address, virtual_texture_id,
    vt_page_format, VtCookDesc, VtCookSettings, VIRTUAL_ADDRESS_SETTING, VIRTUAL_SETTING,
    VIRTUAL_TEXTURE_SUB_PATH, VT_COOK_VERSION,
};
// The virtual-texture layout and `MVTX` format the cook writes (APIPE-43).
pub use content::{
    Content, ContentSource, SoundMedia, StreamedMesh, StreamedScene, StreamedTexture,
};
pub use cook::{
    check_texture_usage, cook_memory_estimate, decode_audio, decode_material, decode_skeleton,
    importer_for, is_notice_file, texture_preview, texture_usage, texture_usage_in, Artifact,
    CookMode, CookReport, CookTarget, CookedScene, CookedSceneTexture, Cooker, GateStats,
    MemoryGate, MemoryPermit, RegisteredSources, SourceCook, COOKED_DIR, COOK_MANIFEST_FILE,
    LICENCE_REPORT_JSON, LICENCE_REPORT_MD, LOC_TABLE_IMPORTER_VERSION, NOTICES_DIR, PACKAGE_FILE,
    REGISTRY_FILE, TILE_CHUNKS_IMPORTER_VERSION, VOXEL_BAKED_IMPORTER_VERSION,
};
pub use cook::{open_prunable_cache, shared_lifecycle_rule};
pub use ddc::{
    prune, CacheKey, CookCtx, CookStep, DdcError, DdcStats, DerivedDataCache, Determinism,
    PrunableCache, PruneReport, RetentionPolicy, StepError, StepInputs, StepOutput, StepRunner,
    DDC_DIR,
};
pub use euc_asset_format::vt;
/// The wire codec, which moved to `euc_asset_format` (APIPE-21).
pub use euc_asset_format::wire;
use euc_asset_format::wire as codec;
pub use euc_asset_format::{f16_to_f32, f32_to_f16, FormatError};
#[cfg(mesh)]
pub use fbx_import::{
    import_fbx, import_fbx_within, run_fbx_worker, FbxWorker, MAX_FBX_BYTES, MAX_FBX_WORKER_OUTPUT,
    MAX_FBX_WORKER_SECS, WORKER_PROGRAM,
};
pub use generate::{GenerateCtx, GenerateReport, GeneratedFile, GeneratedSource, SourceGenerator};
#[cfg(mesh)]
pub use gltf_import::{encode_base64, import_gltf_scene, import_gltf_scene_within, make_glb};
pub use heightmap::{decode_heightmap, Heightmap, MAX_HEIGHTMAP_SIDE};
pub use hot_reload::{AssetChanged, ChangeKind, ContentWatch, HotReload, WatchPoll};
pub use image_import::{
    decode_data_texture, decode_jpeg_texture, decode_ktx2, decode_pixel_texture, decode_texture,
    encode_jpeg, encode_ktx2, is_jpeg, is_ktx2,
};
pub use ir::{
    AnimationIr, MaterialIr, MeshIr, MorphTargetIr, Pixels, SceneIr, SkeletonIr, TextureIr,
    TextureUsage,
};
#[cfg(mesh)]
pub use lightmap_uvs::{
    with_lightmap_uvs, LightmapUvSettings, DEFAULT_LIGHTMAP_TEXELS_PER_M, LIGHTMAP_UVS_SETTING,
    LIGHTMAP_UVS_VERSION,
};
#[cfg(mesh)]
pub use mesh::{acmr, build_meshlets, encode_cooked_mesh, optimize_mesh, simplify_mesh};
pub use mesh::{
    decode_cooked_mesh, decode_cooked_mesh_with_meshlets, encode_cooked_mesh_with,
    generate_normals, generate_tangents, MeshStats, Meshlet, Meshlets, SimplifySettings,
    SimplifyStats, MESHLET_CONE_WEIGHT, MESHLET_MAX_TRIANGLES, MESHLET_MAX_VERTICES,
    MESH_PROCESSOR_VERSION,
};
#[cfg(mesh)]
pub use mesh_lod::cook_mesh_lods;
pub use mesh_lod::{
    is_mesh_lod_record, mesh_level_errors, split_mesh_levels, MeshLevel, MeshLodSettings,
    MAX_MESH_LODS,
};
pub use mesh_processor::{
    MeshProcessor, MeshProcessorCtx, MeshProcessorInput, MeshProcessorOutput,
};
#[cfg(mesh)]
pub use obj_import::{
    import_obj, MAX_OBJ_BYTES, MAX_OBJ_CORNERS, MAX_OBJ_MATERIALS, MAX_OBJ_WARNINGS,
};
pub use placeholder::{
    placeholder_material, placeholder_mesh, placeholder_scene, placeholder_sound,
    placeholder_texture, PlaceholderKind,
};
pub use raster::{
    decode_exr, decode_png_texture, encode_exr, is_exr, linear_to_srgb8, srgb_decode, srgb_encode,
    MAX_IMAGE_PIXELS, MAX_SCENE_IMAGE_BYTES,
};
pub use scene_import::{FBX_IMPORTER_VERSION, GLTF_IMPORTER_VERSION, OBJ_IMPORTER_VERSION};
pub use settings::{ColorImages, CookExecution, PipelineSettings, FARM_BATCH_MISSES};
pub use sheet_manifest::{
    import_sheet_manifest, Facing, FirstFacing, ManifestClip, ManifestEvent, ManifestFrame,
    ManifestLayout, ManifestMark, ManifestMode, SheetManifest, MAX_SHEET_MANIFEST_BYTES,
    MSHEET_IMPORTER_VERSION, SHEET_MANIFEST_FORMAT,
};
pub use sound_import::decode_sound;
pub use sprite_sheet::{
    import_sprite_sheet, ClipEvent, ClipIr, ClipMode, MarkShape, SheetClip, SheetFrame,
    SheetLayout, SheetMark, SpriteSheetIr, MAX_SHEET_FRAMES, MAX_SHEET_JSON_BYTES, MAX_SHEET_MARKS,
    MAX_SHEET_MARK_NAME, MAX_SHEET_RUN_ENTRIES, MAX_SHEET_SIDE, MAX_SHEET_TABLE_FRAMES,
    SPRITE_SHEET_IMPORTER_VERSION,
};
pub use texture::{
    bc4_decode_block, bc4_encode_block, bc6h_crossed_channels, bc6h_decode_block,
    bc6h_encode_block, bc6h_encode_block_mode11, bc6h_encode_block_nudges,
    bc6h_encode_block_runtime, bc7_decode_block, bc7_encode_block, cook_texture, cook_texture_with,
    psnr, Bc6hNudges, Compression, CookedTexture, TextureCookOptions, TextureFormat,
    TEXTURE_PROCESSOR_VERSION,
};

use std::path::{Path, PathBuf};

use euc_asset_db::{AssetDb, AssetId};
use euc_io::{IoError, Vfs};
use serde::de::DeserializeOwned;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Interleaved PCM in the range -1.0..=1.0.
#[derive(Clone, Debug, PartialEq)]
pub struct PcmWav {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

#[derive(Debug, Error)]
pub enum AssetError {
    #[error(transparent)]
    Io(#[from] IoError),
    #[error("png: {0}")]
    Png(String),
    #[error("wav: {0}")]
    Wav(String),
    #[error("ron: {0}")]
    Ron(String),
    #[error("gltf: {0}")]
    Gltf(String),
    #[error("atlas: {0}")]
    Atlas(String),
    #[error("exr: {0}")]
    Exr(String),
    #[error("fbx: {0}")]
    Fbx(String),
    #[error("format: {0}")]
    Format(String),
    #[error("mesh: {0}")]
    Mesh(String),
    #[error("texture: {0}")]
    Texture(String),
    #[error("animation: {0}")]
    Anim(String),
    #[error(transparent)]
    Db(#[from] euc_asset_db::AssetDbError),
    #[error("derived data cache: {0}")]
    Ddc(String),
    #[error("cook: {0}")]
    Cook(String),
    /// Validation blocked a cook; each line is one blocking result.
    #[error("validation blocked the cook: {}", .0.join("; "))]
    Blocked(Vec<String>),
}

impl From<euc_ddc::DdcError> for AssetError {
    fn from(err: euc_ddc::DdcError) -> Self {
        AssetError::Ddc(err.to_string())
    }
}

impl From<euc_ddc::StepError> for AssetError {
    fn from(err: euc_ddc::StepError) -> Self {
        match err {
            euc_ddc::StepError::Ddc(err) => err.into(),
            other => AssetError::Cook(other.to_string()),
        }
    }
}

/// A runtime format's error keeps its variant and text.
impl From<FormatError> for AssetError {
    fn from(e: FormatError) -> Self {
        match e {
            FormatError::Format(why) => AssetError::Format(why),
            FormatError::Texture(why) => AssetError::Texture(why),
        }
    }
}

/// The error for a source image in a build without the `import` feature (APIPE-37).
#[cfg(not(import))]
pub(crate) fn import_off(what: &str) -> AssetError {
    AssetError::Texture(format!(
        "{what}: this build has no source importers; turn on euc_asset_pipeline's `import` \
         feature, or load the cooked package"
    ))
}

/// Decodes a PNG to RGBA8. An EXR is decoded too, as an sRGB preview of its linear values.
/// Needs the `import` feature.
#[cfg(not(import))]
pub fn decode_png(_bytes: &[u8]) -> Result<ImageRgba, AssetError> {
    Err(import_off("png"))
}

/// Encodes RGBA8 pixels as a PNG, for previews and captures. Needs the `import` feature.
#[cfg(not(import))]
pub fn encode_png(_width: u32, _height: u32, _rgba: &[u8]) -> Result<Vec<u8>, AssetError> {
    Err(import_off("png"))
}

/// Decodes a PNG to RGBA8. An EXR is decoded too, as an sRGB preview of its linear values.
#[cfg(import)]
pub fn decode_png(bytes: &[u8]) -> Result<ImageRgba, AssetError> {
    if is_exr(bytes) {
        let texture = decode_exr(bytes)?;
        let Pixels::RgbaF32(pixels) = &texture.pixels else {
            return Err(AssetError::Exr("expected float pixels".into()));
        };
        return Ok(ImageRgba {
            width: texture.width,
            height: texture.height,
            rgba: linear_to_srgb8(pixels),
        });
    }
    let image = image::load_from_memory(bytes).map_err(|err| AssetError::Png(err.to_string()))?;
    let rgba = image.to_rgba8();
    Ok(ImageRgba {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

/// Encodes RGBA8 pixels as a PNG, for previews and captures.
#[cfg(import)]
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, AssetError> {
    use image::ImageEncoder;
    let expected = (width as u64) * (height as u64) * 4;
    if rgba.len() as u64 != expected {
        return Err(AssetError::Png(format!(
            "{width}x{height} needs {expected} bytes of RGBA, got {}",
            rgba.len()
        )));
    }
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|err| AssetError::Png(err.to_string()))?;
    Ok(bytes)
}

pub fn decode_wav(bytes: &[u8]) -> Result<PcmWav, AssetError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AssetError::Wav("missing RIFF/WAVE header".into()));
    }
    let mut offset = 12usize;
    let mut format = None;
    let mut data = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let start = offset + 8;
        let end = start.saturating_add(size).min(bytes.len());
        if id == b"fmt " && end - start >= 16 {
            let mut audio_format = u16::from_le_bytes(bytes[start..start + 2].try_into().unwrap());
            if audio_format == 0xFFFE && end - start >= 26 {
                // WAVE_FORMAT_EXTENSIBLE: the sub-format GUID starts with the real tag.
                audio_format =
                    u16::from_le_bytes(bytes[start + 24..start + 26].try_into().unwrap());
            }
            format = Some(Fmt {
                audio_format,
                channels: u16::from_le_bytes(bytes[start + 2..start + 4].try_into().unwrap()),
                sample_rate: u32::from_le_bytes(bytes[start + 4..start + 8].try_into().unwrap()),
                bits: u16::from_le_bytes(bytes[start + 14..start + 16].try_into().unwrap()),
            });
        } else if id == b"data" {
            data = Some(bytes[start..end].to_vec());
        }
        offset = end + (size & 1);
    }
    let fmt = format.ok_or_else(|| AssetError::Wav("missing fmt chunk".into()))?;
    let data = data.ok_or_else(|| AssetError::Wav("missing data chunk".into()))?;
    if fmt.channels == 0 || fmt.sample_rate == 0 {
        return Err(AssetError::Wav("empty format".into()));
    }
    let samples = match (fmt.audio_format, fmt.bits) {
        (1, 8) => data
            .iter()
            .map(|v| (f32::from(*v) - 128.0) / 128.0)
            .collect(),
        (1, 24) => data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0)
            .collect(),
        (1, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| i32::from_le_bytes(*c) as f32 / 2_147_483_648.0)
            .collect(),
        (1, 16) => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| i16::from_le_bytes(*chunk) as f32 / 32768.0)
            .collect(),
        (3, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect(),
        (format, bits) => {
            return Err(AssetError::Wav(format!(
                "unsupported format {format} at {bits} bits"
            )));
        }
    };
    Ok(PcmWav {
        sample_rate: fmt.sample_rate,
        channels: fmt.channels,
        samples,
    })
}

pub fn decode_ron<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, AssetError> {
    let text = std::str::from_utf8(bytes).map_err(|err| AssetError::Ron(err.to_string()))?;
    ron::from_str(text).map_err(|err| AssetError::Ron(err.to_string()))
}

struct Fmt {
    audio_format: u16,
    channels: u16,
    sample_rate: u32,
    bits: u16,
}

/// Loads source files through a [`Vfs`] and records their [`AssetId`].
pub struct SourceLoader {
    pub db: AssetDb,
    pub cache: DerivedCache,
}

impl SourceLoader {
    pub fn new() -> Self {
        Self {
            db: AssetDb::new(),
            cache: DerivedCache::new(),
        }
    }

    pub fn load_png(&mut self, vfs: &Vfs, path: &str) -> Result<(AssetId, ImageRgba), AssetError> {
        let bytes = vfs.read(path)?;
        let image = decode_png(&bytes)?;
        Ok((self.db.assign_path(path), image))
    }

    pub fn load_wav(&mut self, vfs: &Vfs, path: &str) -> Result<(AssetId, PcmWav), AssetError> {
        let bytes = vfs.read(path)?;
        let wav = decode_wav(&bytes)?;
        Ok((self.db.assign_path(path), wav))
    }

    pub fn load_ron<T: DeserializeOwned>(
        &mut self,
        vfs: &Vfs,
        path: &str,
    ) -> Result<(AssetId, T), AssetError> {
        let bytes = vfs.read(path)?;
        let value = decode_ron(&bytes)?;
        Ok((self.db.assign_path(path), value))
    }

    /// Reads a glTF, GLB or FBX file from `path` and returns its first mesh.
    ///
    /// glTF buffer URIs may be base64 `data:` URIs or paths relative to the glTF file. FBX
    /// files import in the `eucalyptus-cook` worker process.
    /// It reads no `.meta`, so it lays out no lightmap UVs (`lightmap_uvs`); [`Content::scene`]
    /// does.
    /// The mesh is stored in [`DerivedCache`] under the [`euc_asset_db::ContentHash`] of the
    /// source bytes followed by the buffers it read.
    /// A plugin mounts the engine content directory and calls this with `meshes/box.gltf`.
    /// Each call reads the current bytes. When that file changes on disk, the next
    /// call returns the new vertex count. The process does not restart. Needs the `mesh` feature.
    #[cfg(mesh)]
    pub fn load_mesh(
        &mut self,
        vfs: &Vfs,
        path: &str,
    ) -> Result<(AssetId, ImportedMesh), AssetError> {
        let bytes = vfs.read(path)?;
        let mut extra = Vec::new();
        let format = AssetFormat::of(Path::new(path));
        let scene = if format == Some(AssetFormat::Fbx) {
            FbxWorker::find()?.import(&bytes)?
        } else {
            let mut read = |relative: &str| -> Result<Vec<u8>, AssetError> {
                let data = vfs.read(relative)?;
                extra.extend_from_slice(&data);
                Ok(data)
            };
            if format == Some(AssetFormat::Obj) {
                // Each `.mtl` is read only up to what is left of the import's cap (APIPE-36), so
                // `extra` stays within it too.
                import_obj(path, &bytes, &mut mtl_reader(vfs, &mut extra))?
            } else {
                import_gltf_scene(path, &bytes, &mut read)?
            }
        };
        let mesh = ImportedMesh::from_scene(&scene)?;
        let id = self.db.assign_path(path);
        if !scene.references.is_empty() {
            let deps = scene
                .references
                .iter()
                .map(|dep| self.db.assign_path(dep))
                .collect();
            self.db.set_dependencies(id, deps);
        }
        let mut hashed = bytes;
        hashed.extend(extra);
        self.cache
            .put(euc_asset_db::ContentHash::of(&hashed), mesh.to_bytes());
        Ok((id, mesh))
    }
}

/// `engine/content`, where `meshes/box.gltf` lives.
pub fn engine_content_dir() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../content");
    path.canonicalize().unwrap_or(path)
}

/// The source files this pipeline reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssetKind {
    Image,
    Audio,
    Mesh,
    Data,
}

impl AssetKind {
    pub const ALL: [AssetKind; 4] = [
        AssetKind::Mesh,
        AssetKind::Image,
        AssetKind::Audio,
        AssetKind::Data,
    ];

    /// The kind for a file this pipeline imports: `.png`, `.jpg`, `.exr`, `.ktx2`, `.wav`,
    /// `.flac`, `.ogg`, `.mp3`, `.gltf`, `.glb`, `.fbx`, `.obj` or `.ron`. Other
    /// formats a project lists, such as quests or terrain tiles, have an [`AssetFormat`] but no
    /// import kind, so code that imports by kind never meets them.
    pub fn of(path: &Path) -> Option<Self> {
        AssetFormat::of(path)
            .filter(|format| format.imported())
            .map(AssetFormat::kind)
    }

    /// The wire name: `mesh`.
    pub fn as_str(self) -> &'static str {
        match self {
            AssetKind::Image => "image",
            AssetKind::Audio => "audio",
            AssetKind::Mesh => "mesh",
            AssetKind::Data => "data",
        }
    }
}

/// Every file format a project's asset list shows: the formats this pipeline imports, and the
/// formats other modules' specs define, listed as data until their modules read them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssetFormat {
    /// `.png`
    Png,
    /// `.wav`
    Wav,
    /// `.gltf`
    Gltf,
    /// `.ron`
    Ron,
    /// `.glb`: binary glTF.
    Glb,
    /// `.fbx`, imported in a worker process.
    Fbx,
    /// `.exr`: HDR or linear images.
    Exr,
    /// `.mquest`: a quest graph source in RON (narrative-cinematics).
    Quest,
    /// `.mdlg`: dialogue lines and choices in RON (narrative-cinematics).
    Dialogue,
    /// `.mseq`: a cinematic sequence in RON (narrative-cinematics).
    Sequence,
    /// `.mnetcap`: the last seconds of a networked session (prediction-lag-compensation).
    NetCapture,
    /// `.mrec`: an input recording that replays a session (input).
    InputRecording,
    /// `.jpg` or `.jpeg`
    Jpeg,
    /// `.ktx2`: a KTX2 texture with BCn or uncompressed levels.
    Ktx2,
    /// `.obj`: a Wavefront OBJ mesh, with its `.mtl` materials.
    Obj,
    /// `.zst`: zstd-compressed data, such as a world cell's terrain tile (terrain-foliage).
    Compressed,
    /// `.mfi`: one world cell's foliage instances (world-editor).
    Foliage,
    /// `.mwi`: the world index the outliner reads (world-editor).
    WorldIndex,
    /// `.mgraph`: a material or visual-script graph in RON (graph-tools).
    Graph,
    /// `.magraph`: an animation graph, blend trees and state machines, in RON (graph-tools).
    AnimGraph,
    /// `.mui`: a UI template, a widget tree with classes and bindings, in RON (ui-runtime).
    UiTemplate,
    /// `.json`: plain JSON data, packed as it is. No importer reads a file by this extension.
    Json,
    /// `.sheet.json`: a sprite sheet description, read by the sprite sheet importer (APIPE-17).
    SpriteSheet,
    /// `.msheet`: the engine's own sprite sheet manifest in RON, read by the manifest importer
    /// (APIPE-18).
    SheetManifest,
    /// `.voxbaked`: a baked voxel field (`MVXB`, voxel), packed as it is (APIPE-49).
    VoxelBaked,
    /// `.tilechunks`: a chunked tilemap (`MTCH`, tilemap), packed as it is (TILE-05).
    TileChunks,
    /// `.mloc`: one locale's cooked strings (`MLOC`, ui-runtime), packed as it is (UI-34).
    LocTable,
    /// `.flac` (AUD-28).
    Flac,
    /// `.ogg`: Ogg Vorbis (AUD-28).
    Ogg,
    /// `.mp3` (AUD-28).
    Mp3,
}

impl AssetFormat {
    pub const ALL: [AssetFormat; 30] = [
        AssetFormat::Png,
        AssetFormat::Wav,
        AssetFormat::Gltf,
        AssetFormat::Ron,
        AssetFormat::Glb,
        AssetFormat::Fbx,
        AssetFormat::Exr,
        AssetFormat::Quest,
        AssetFormat::Dialogue,
        AssetFormat::Sequence,
        AssetFormat::NetCapture,
        AssetFormat::InputRecording,
        AssetFormat::Jpeg,
        AssetFormat::Ktx2,
        AssetFormat::Obj,
        AssetFormat::Compressed,
        AssetFormat::Foliage,
        AssetFormat::WorldIndex,
        AssetFormat::Graph,
        AssetFormat::AnimGraph,
        AssetFormat::UiTemplate,
        AssetFormat::Json,
        AssetFormat::SpriteSheet,
        AssetFormat::SheetManifest,
        AssetFormat::VoxelBaked,
        AssetFormat::TileChunks,
        AssetFormat::LocTable,
        AssetFormat::Flac,
        AssetFormat::Ogg,
        AssetFormat::Mp3,
    ];

    /// The format for a file's extension, ignoring case. `.sheet.json` is a sprite sheet, and
    /// any other `.json` plain JSON.
    pub fn of(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        if name.len() > ".sheet.json".len()
            && name
                .get(name.len() - ".sheet.json".len()..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(".sheet.json"))
        {
            return Some(AssetFormat::SpriteSheet);
        }
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("jpeg") {
            return Some(AssetFormat::Jpeg);
        }
        Self::ALL
            .into_iter()
            .find(|format| format.extension().eq_ignore_ascii_case(ext))
    }

    /// The extension without its dot: `mquest`.
    pub fn extension(self) -> &'static str {
        match self {
            AssetFormat::Png => "png",
            AssetFormat::Wav => "wav",
            AssetFormat::Gltf => "gltf",
            AssetFormat::Ron => "ron",
            AssetFormat::Glb => "glb",
            AssetFormat::Fbx => "fbx",
            AssetFormat::Exr => "exr",
            AssetFormat::Quest => "mquest",
            AssetFormat::Dialogue => "mdlg",
            AssetFormat::Sequence => "mseq",
            AssetFormat::NetCapture => "mnetcap",
            AssetFormat::InputRecording => "mrec",
            AssetFormat::Jpeg => "jpg",
            AssetFormat::Ktx2 => "ktx2",
            AssetFormat::Obj => "obj",
            AssetFormat::Compressed => "zst",
            AssetFormat::Foliage => "mfi",
            AssetFormat::WorldIndex => "mwi",
            AssetFormat::Graph => "mgraph",
            AssetFormat::AnimGraph => "magraph",
            AssetFormat::UiTemplate => "mui",
            AssetFormat::Json => "json",
            AssetFormat::SpriteSheet => "sheet.json",
            AssetFormat::SheetManifest => "msheet",
            AssetFormat::VoxelBaked => "voxbaked",
            AssetFormat::TileChunks => "tilechunks",
            AssetFormat::LocTable => "mloc",
            AssetFormat::Flac => "flac",
            AssetFormat::Ogg => "ogg",
            AssetFormat::Mp3 => "mp3",
        }
    }

    /// The import kind. Formats this pipeline does not import yet are data.
    pub fn kind(self) -> AssetKind {
        match self {
            AssetFormat::Png | AssetFormat::Exr | AssetFormat::Jpeg | AssetFormat::Ktx2 => {
                AssetKind::Image
            }
            AssetFormat::Wav | AssetFormat::Flac | AssetFormat::Ogg | AssetFormat::Mp3 => {
                AssetKind::Audio
            }
            AssetFormat::Gltf | AssetFormat::Glb | AssetFormat::Fbx | AssetFormat::Obj => {
                AssetKind::Mesh
            }
            _ => AssetKind::Data,
        }
    }

    /// True for the formats [`SourceLoader`] imports.
    pub fn imported(self) -> bool {
        matches!(
            self,
            AssetFormat::Png
                | AssetFormat::Wav
                | AssetFormat::Flac
                | AssetFormat::Ogg
                | AssetFormat::Mp3
                | AssetFormat::Gltf
                | AssetFormat::Ron
                | AssetFormat::Glb
                | AssetFormat::Fbx
                | AssetFormat::Exr
                | AssetFormat::Jpeg
                | AssetFormat::Ktx2
                | AssetFormat::Obj
                | AssetFormat::SpriteSheet
                | AssetFormat::SheetManifest
        )
    }

    /// True when the file is RON text, so it can be read and checked as RON.
    pub fn is_ron(self) -> bool {
        matches!(
            self,
            AssetFormat::Ron
                | AssetFormat::Quest
                | AssetFormat::Dialogue
                | AssetFormat::Sequence
                | AssetFormat::Graph
                | AssetFormat::AnimGraph
                | AssetFormat::UiTemplate
        )
    }

    /// What people call it: `Quest`, `Network capture`.
    pub fn label(self) -> &'static str {
        match self {
            AssetFormat::Png => "PNG image",
            AssetFormat::Wav => "WAV audio",
            AssetFormat::Gltf => "glTF mesh",
            AssetFormat::Ron => "RON data",
            AssetFormat::Glb => "glTF binary mesh",
            AssetFormat::Fbx => "FBX mesh",
            AssetFormat::Exr => "EXR image",
            AssetFormat::Quest => "Quest",
            AssetFormat::Dialogue => "Dialogue",
            AssetFormat::Sequence => "Sequence",
            AssetFormat::NetCapture => "Network capture",
            AssetFormat::InputRecording => "Input recording",
            AssetFormat::Jpeg => "JPEG image",
            AssetFormat::Ktx2 => "KTX2 texture",
            AssetFormat::Obj => "OBJ mesh",
            AssetFormat::Compressed => "Compressed tile",
            AssetFormat::Foliage => "Foliage instances",
            AssetFormat::WorldIndex => "World index",
            AssetFormat::Graph => "Graph",
            AssetFormat::AnimGraph => "Animation graph",
            AssetFormat::UiTemplate => "UI template",
            AssetFormat::Json => "JSON data",
            AssetFormat::SpriteSheet => "Sprite sheet",
            AssetFormat::SheetManifest => "Sprite sheet manifest",
            AssetFormat::VoxelBaked => "Baked voxel field",
            AssetFormat::TileChunks => "Chunked tilemap",
            AssetFormat::LocTable => "String table",
            AssetFormat::Flac => "FLAC audio",
            AssetFormat::Ogg => "Ogg Vorbis audio",
            AssetFormat::Mp3 => "MP3 audio",
        }
    }
}

/// Folders skipped wherever they sit: Cargo's build output and npm packages.
const SKIPPED_DIRS: [&str; 2] = ["target", "node_modules"];
/// Files build tools leave in their output folder. A folder named `build` is skipped when it
/// holds one of these, or when it sits at the top of the scan (the project root), where it is
/// build output by convention. Deeper in the tree a `build` folder can hold source assets,
/// such as a building's build-out stages, so it is walked.
const BUILD_MARKERS: [&str; 5] = [
    "CMakeCache.txt",
    "CMakeFiles",
    "build.ninja",
    ".ninja_log",
    "CACHEDIR.TAG",
];
/// A scan stops after this many folder entries, so a huge tree cannot stall it.
/// [`AssetScan::truncated`] says when it stopped early.
pub const MAX_WALK: usize = 50_000;

/// What [`scan_assets`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetScan {
    /// Every file with an [`AssetFormat`], sorted.
    pub files: Vec<PathBuf>,
    /// True when the walk stopped at [`MAX_WALK`] entries, so files after that point in name
    /// order are missing.
    pub truncated: bool,
}

/// Every file under `dir` with an [`AssetFormat`], sorted, and whether the walk was cut
/// short. Skips hidden folders and build output (see `BUILD_MARKERS`).
pub fn scan_assets(dir: &Path) -> AssetScan {
    scan_with_limit(dir, MAX_WALK)
}

/// Every file under `dir` this pipeline imports ([`AssetKind::of`]), sorted. Skips hidden
/// folders and build output. [`scan_assets`] also says whether the walk was cut short.
pub fn find_assets(dir: &Path) -> Vec<PathBuf> {
    let mut found = scan_assets(dir).files;
    found.retain(|path| AssetKind::of(path).is_some());
    found
}

/// Every file under `dir`, whatever its format, sorted; hidden folders and build output are
/// skipped as [`scan_assets`] skips them. Source generators look for their sources with it.
pub(crate) fn scan_all_files(dir: &Path) -> Vec<PathBuf> {
    let mut walk = Walk {
        files: Vec::new(),
        seen: 0,
        limit: MAX_WALK,
        truncated: false,
    };
    walk.dir(dir, true);
    let mut files = walk.files;
    files.sort();
    files
}

fn scan_with_limit(dir: &Path, limit: usize) -> AssetScan {
    let mut walk = Walk {
        files: Vec::new(),
        seen: 0,
        limit,
        truncated: false,
    };
    walk.dir(dir, true);
    let mut files = walk.files;
    files.retain(|path| AssetFormat::of(path).is_some());
    files.sort();
    AssetScan {
        files,
        truncated: walk.truncated,
    }
}

/// A walk over a folder tree that counts the entries it reads.
struct Walk {
    files: Vec<PathBuf>,
    seen: usize,
    limit: usize,
    truncated: bool,
}

impl Walk {
    /// Walks `dir` in name order, so a scan cut short keeps the same first files each time.
    fn dir(&mut self, dir: &Path, top: bool) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if self.truncated {
                return;
            }
            self.seen += 1;
            if self.seen > self.limit {
                self.truncated = true;
                return;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                let path = entry.path();
                if !skipped(&path, &entry.file_name().to_string_lossy(), top) {
                    self.dir(&path, false);
                }
            } else if file_type.is_file() {
                self.files.push(entry.path());
            }
        }
    }
}

/// True for folders that never hold source assets: hidden ones and build output.
fn skipped(path: &Path, name: &str, top: bool) -> bool {
    name.starts_with('.')
        || SKIPPED_DIRS.contains(&name)
        || (name == "build"
            && (top
                || BUILD_MARKERS
                    .iter()
                    .any(|marker| path.join(marker).exists())))
}

impl Default for SourceLoader {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub rects: Vec<AtlasRect>,
}

/// Places each image on its own row. Padding is added on the left and top of each image.
pub fn pack_atlas(images: &[ImageRgba], padding: u32) -> Result<Atlas, AssetError> {
    if images.is_empty() {
        return Err(AssetError::Atlas("no images".into()));
    }
    let width = images.iter().map(|image| image.width).max().unwrap_or(0) + padding;
    let mut height = padding;
    let mut rects = Vec::new();
    for image in images {
        rects.push(AtlasRect {
            x: padding,
            y: height,
            w: image.width,
            h: image.height,
        });
        height += image.height + padding;
    }
    let mut rgba = vec![0u8; (width * height) as usize * 4];
    for (image, rect) in images.iter().zip(&rects) {
        for row in 0..image.height {
            let src = (row * image.width * 4) as usize;
            let dst = ((rect.y + row) * width + rect.x) as usize * 4;
            let end = src + (image.width as usize * 4);
            if end <= image.rgba.len() && dst + (image.width as usize * 4) <= rgba.len() {
                rgba[dst..dst + (image.width as usize * 4)].copy_from_slice(&image.rgba[src..end]);
            }
        }
    }
    Ok(Atlas {
        width,
        height,
        rgba,
        rects,
    })
}

#[derive(Clone, Debug)]
pub struct FileWatch {
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl FileWatch {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            files: paths.into_iter().map(|path| (path, None)).collect(),
        }
    }

    /// The first poll records bytes and reports nothing. Later polls report paths whose bytes changed.
    pub fn poll(&mut self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        for (path, previous) in &mut self.files {
            let next = std::fs::read(path.as_path()).ok();
            if previous.is_some() && next != *previous {
                changed.push(path.clone());
            }
            *previous = next;
        }
        changed
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedMesh {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl ImportedMesh {
    /// The scene's first mesh, as positions and a triangle list, placed by the first node
    /// that uses it (FBX axis and unit conversion live on nodes).
    pub fn from_scene(scene: &SceneIr) -> Result<Self, AssetError> {
        let mesh = scene
            .meshes
            .first()
            .ok_or_else(|| AssetError::Gltf("the file has no mesh".into()))?;
        let placed = scene
            .nodes
            .iter()
            .position(|n| n.mesh == Some(0))
            .map(|node| scene.world_matrix(node as u32));
        let positions = match placed {
            Some(m) => mesh
                .positions
                .iter()
                .map(|p| {
                    std::array::from_fn(|r| {
                        m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r]
                    })
                })
                .collect(),
            None => mesh.positions.clone(),
        };
        Ok(Self {
            name: mesh.name.clone(),
            positions,
            indices: mesh.indices.clone(),
        })
    }

    pub fn triangle_count(&self) -> usize {
        if self.indices.len() >= 3 {
            self.indices.len() / 3
        } else {
            self.positions.len() / 3
        }
    }

    /// Little-endian `MSH1` blob stored in the derived cache.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::from(b"MSH1");
        write_u32(&mut out, self.name.len() as u32);
        out.extend(self.name.as_bytes());
        write_u32(&mut out, self.positions.len() as u32);
        for position in &self.positions {
            for axis in position {
                out.extend(axis.to_le_bytes());
            }
        }
        write_u32(&mut out, self.indices.len() as u32);
        for index in &self.indices {
            write_u32(&mut out, *index);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AssetError> {
        if bytes.len() < 8 || &bytes[..4] != b"MSH1" {
            return Err(AssetError::Gltf("bad mesh blob".into()));
        }
        let mut cursor = 4usize;
        let name_len = read_u32(bytes, &mut cursor)? as usize;
        let name_bytes = take(bytes, &mut cursor, name_len)?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|err| AssetError::Gltf(err.to_string()))?
            .to_string();
        let position_count = read_u32(bytes, &mut cursor)? as usize;
        let mut positions = Vec::with_capacity(position_count.min(bytes.len() / 12));
        for _ in 0..position_count {
            let raw = take(bytes, &mut cursor, 12)?;
            positions.push([
                f32::from_le_bytes(raw[0..4].try_into().expect("4")),
                f32::from_le_bytes(raw[4..8].try_into().expect("4")),
                f32::from_le_bytes(raw[8..12].try_into().expect("4")),
            ]);
        }
        let index_count = read_u32(bytes, &mut cursor)? as usize;
        let mut indices = Vec::with_capacity(index_count.min(bytes.len() / 4));
        for _ in 0..index_count {
            indices.push(read_u32(bytes, &mut cursor)?);
        }
        Ok(Self {
            name,
            positions,
            indices,
        })
    }
}

/// Reads a glTF JSON document. `bin` is the binary buffer for a buffer without a URI.
/// External URIs are rejected here; [`SourceLoader::load_mesh`] resolves them.
#[cfg(mesh)]
pub fn import_gltf(json: &str, bin: &[u8]) -> Result<ImportedMesh, AssetError> {
    let bytes = if bin.is_empty() {
        json.as_bytes().to_vec()
    } else {
        make_glb(json.as_bytes(), bin)
    };
    let scene = import_gltf_scene("mesh.gltf", &bytes, &mut |uri| {
        Err(AssetError::Gltf(format!(
            "external buffer {uri} needs load_mesh"
        )))
    })?;
    ImportedMesh::from_scene(&scene)
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, AssetError> {
    let raw = take(bytes, cursor, 4)?;
    Ok(u32::from_le_bytes(raw.try_into().expect("4")))
}

fn take<'a>(bytes: &'a [u8], cursor: &mut usize, len: usize) -> Result<&'a [u8], AssetError> {
    let end = cursor.saturating_add(len);
    let slice = bytes
        .get(*cursor..end)
        .ok_or_else(|| AssetError::Gltf("mesh blob short".into()))?;
    *cursor = end;
    Ok(slice)
}

/// Drops later positions that sit within `epsilon` of an earlier one.
pub fn weld_positions(positions: &[[f32; 3]], epsilon: f32) -> Vec<[f32; 3]> {
    let mut kept = Vec::new();
    for position in positions {
        let duplicate = kept.iter().any(|earlier: &[f32; 3]| {
            (earlier[0] - position[0]).abs() <= epsilon
                && (earlier[1] - position[1]).abs() <= epsilon
                && (earlier[2] - position[2]).abs() <= epsilon
        });
        if !duplicate {
            kept.push(*position);
        }
    }
    kept
}

pub fn mesh_bounds(positions: &[[f32; 3]]) -> Option<([f32; 3], [f32; 3])> {
    let mut positions = positions.iter();
    let first = *positions.next()?;
    let mut min = first;
    let mut max = first;
    for position in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
    }
    Some((min, max))
}

#[derive(Clone, Debug, Default)]
pub struct DerivedCache {
    entries: std::collections::BTreeMap<euc_asset_db::ContentHash, Vec<u8>>,
}

impl DerivedCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&mut self, hash: euc_asset_db::ContentHash, bytes: Vec<u8>) {
        self.entries.insert(hash, bytes);
    }

    pub fn get(&self, hash: euc_asset_db::ContentHash) -> Option<&[u8]> {
        self.entries.get(&hash).map(Vec::as_slice)
    }
}

/// `load_mesh`'s `.mtl` reader for the OBJ import: each read is at most `limit + 1` bytes from
/// `vfs`, and is appended to `extra` (APIPE-36).
#[cfg(mesh)]
fn mtl_reader<'a>(
    vfs: &'a Vfs,
    extra: &'a mut Vec<u8>,
) -> impl FnMut(&str, usize) -> Result<Vec<u8>, AssetError> + 'a {
    move |relative: &str, limit: usize| {
        let data = vfs.read_prefix(relative, limit as u64 + 1)?;
        extra.extend_from_slice(&data);
        Ok(data)
    }
}

#[cfg(test)]
mod cook_tests;

// They cook source images (APIPE-41).
#[cfg(all(test, import))]
mod vt_cook_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_engine_assets_by_kind() {
        assert_eq!(AssetKind::of(Path::new("a/B.GLTF")), Some(AssetKind::Mesh));
        assert_eq!(AssetKind::of(Path::new("notes.md")), None);
        let content = engine_content_dir();
        let found = find_assets(&content);
        assert!(found.iter().any(|path| path.ends_with("meshes/box.gltf")));
        assert!(found.iter().all(|path| AssetKind::of(path).is_some()));
        assert!(found.windows(2).all(|pair| pair[0] <= pair[1]), "sorted");
    }

    #[test]
    fn spec_formats_are_listed_as_data_but_not_imported() {
        let format = |name: &str| AssetFormat::of(Path::new(name));
        assert_eq!(format("story/a/quest.MQUEST"), Some(AssetFormat::Quest));
        assert_eq!(format("x.mdlg"), Some(AssetFormat::Dialogue));
        assert_eq!(format("x.mseq"), Some(AssetFormat::Sequence));
        assert_eq!(format("x.mnetcap"), Some(AssetFormat::NetCapture));
        assert_eq!(format("x.mrec"), Some(AssetFormat::InputRecording));
        assert_eq!(format("height.r32f.zst"), Some(AssetFormat::Compressed));
        assert_eq!(format("saltbush.mfi"), Some(AssetFormat::Foliage));
        assert_eq!(format("notes.md"), None);
        for format in AssetFormat::ALL {
            let path = PathBuf::from(format!("a.{}", format.extension()));
            assert_eq!(AssetFormat::of(&path), Some(format));
            // Import code matches on `AssetKind::of`; it only ever sees the formats it reads.
            assert_eq!(AssetKind::of(&path).is_some(), format.imported());
            if !format.imported() {
                assert_eq!(format.kind(), AssetKind::Data);
            }
        }
        assert!(AssetFormat::Dialogue.is_ron() && !AssetFormat::NetCapture.is_ron());
    }

    #[test]
    fn the_scan_reports_its_cap_and_skips_only_build_output() {
        let dir = std::env::temp_dir().join(format!("euc-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = [
            "art/a.png",
            "art/build/tier-2.gltf",
            "story/ch1/quest.mquest",
            "world/cells/0_0/height.r32f.zst",
            "notes.md",
            "build/out.png",
            "engine/target/debug/x.png",
            "tools/build/CMakeCache.txt",
            "tools/build/y.png",
            ".git/z.png",
        ];
        for file in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        let scan = scan_assets(&dir);
        let names: Vec<String> = scan
            .files
            .iter()
            .map(|path| {
                path.strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(
            names,
            [
                "art/a.png",
                "art/build/tier-2.gltf",
                "story/ch1/quest.mquest",
                "world/cells/0_0/height.r32f.zst",
            ]
        );
        assert!(!scan.truncated);
        assert_eq!(find_assets(&dir).len(), 2, "import code sees png and gltf");

        let cut = scan_with_limit(&dir, 3);
        assert!(cut.truncated);
        assert!(cut.files.len() < scan.files.len());
        assert_eq!(
            scan_with_limit(&dir, 3),
            cut,
            "the same first files each time"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn png_encode_round_trips() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 128];
        let png = encode_png(2, 1, &rgba).unwrap();
        let image = decode_png(&png).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.rgba, rgba);
        assert!(
            encode_png(3, 1, &rgba).is_err(),
            "size must match the pixels"
        );
    }
    #[cfg(import)]
    use euc_io::MemoryMount;
    #[cfg(import)]
    use serde::Deserialize;

    #[cfg(import)]
    fn png_1x1() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([9, 8, 7, 255]));
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    #[cfg(import)]
    fn wav_one_sample() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend(36u32.to_le_bytes());
        bytes.extend(b"WAVE");
        bytes.extend(b"fmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(44100u32.to_le_bytes());
        bytes.extend((44100u32 * 2).to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(16384i16.to_le_bytes());
        bytes
    }

    #[cfg(import)]
    #[test]
    fn loads_png_wav_and_ron_from_the_vfs() {
        let vfs = Vfs::new();
        let mount = MemoryMount::new("boot");
        mount.insert("dot.png", png_1x1());
        mount.insert("blip.wav", wav_one_sample());
        mount.insert("cfg.ron", b"(n: 4)");
        vfs.mount(Box::new(mount), 1);

        let mut loader = SourceLoader::new();
        let (png_id, image) = loader.load_png(&vfs, "dot.png").unwrap();
        assert_eq!(image.width, 1);
        assert_eq!(image.rgba, [9, 8, 7, 255]);
        assert_eq!(loader.db.lookup_path("dot.png"), Some(png_id));

        let (_, wav) = loader.load_wav(&vfs, "blip.wav").unwrap();
        assert_eq!(wav.sample_rate, 44100);
        assert_eq!(wav.channels, 1);
        assert!((wav.samples[0] - 0.5).abs() < 0.01);

        #[derive(Deserialize, PartialEq, Debug)]
        struct Cfg {
            n: i32,
        }
        let (_, cfg) = loader.load_ron::<Cfg>(&vfs, "cfg.ron").unwrap();
        assert_eq!(cfg, Cfg { n: 4 });
    }

    #[cfg(mesh)]
    #[test]
    fn hostile_meshes_error_without_panicking() {
        let bin: Vec<u8> = [0f32; 3].iter().flat_map(|v| v.to_le_bytes()).collect();
        // A count far past the buffer, and an offset that overflows.
        let doc = |accessors: &str, views: &str| {
            format!(
                r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":24}}],"bufferViews":{views},"accessors":{accessors},"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}{}}}]}}]}}"#,
                if accessors.contains("SCALAR") {
                    r#","indices":1"#
                } else {
                    ""
                }
            )
        };
        let mut bin24 = bin.clone();
        bin24.extend([0u8; 12]);
        let huge = doc(
            r#"[{"bufferView":0,"componentType":5126,"count":4000000000,"type":"VEC3"}]"#,
            r#"[{"buffer":0,"byteLength":12}]"#,
        );
        let err = import_gltf(&huge, &bin24).unwrap_err();
        assert!(err.to_string().contains("needs"), "{err}");
        let overflow = doc(
            r#"[{"bufferView":0,"componentType":5126,"count":1,"type":"VEC3","byteOffset":18446744073709551615}]"#,
            r#"[{"buffer":0,"byteLength":12}]"#,
        );
        assert!(import_gltf(&overflow, &bin24).is_err());
        // An index that points past the only position.
        let mut with_index = bin.clone();
        with_index.extend([0u8, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0]);
        let bad_index = doc(
            r#"[{"bufferView":0,"componentType":5126,"count":1,"type":"VEC3"},{"bufferView":1,"count":3,"type":"SCALAR","componentType":5125}]"#,
            r#"[{"buffer":0,"byteLength":12},{"buffer":0,"byteOffset":12,"byteLength":12}]"#,
        );
        let err = import_gltf(&bad_index, &with_index).unwrap_err();
        assert!(err.to_string().contains("past the last"), "{err}");
        // A mesh blob that claims four billion positions.
        let mut blob = b"MSH1".to_vec();
        blob.extend(0u32.to_le_bytes());
        blob.extend(u32::MAX.to_le_bytes());
        assert!(ImportedMesh::from_bytes(&blob).is_err());
    }

    #[cfg(mesh)]
    #[test]
    fn atlas_watch_gltf_and_cache() {
        let image = ImageRgba {
            width: 1,
            height: 1,
            rgba: vec![9, 8, 7, 255],
        };
        let atlas = pack_atlas(&[image.clone(), image], 1).unwrap();
        assert_eq!(atlas.rects.len(), 2);
        assert_eq!(atlas.rects[1].y, atlas.rects[0].y + 2);
        let dir = std::env::temp_dir().join(format!("euc-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.txt");
        std::fs::write(&path, b"one").unwrap();
        let mut watch = FileWatch::new(vec![path.clone()]);
        assert!(watch.poll().is_empty());
        std::fs::write(&path, b"two").unwrap();
        assert_eq!(watch.poll(), vec![path]);
        let _ = std::fs::remove_dir_all(&dir);
        let json = r#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":12}],"bufferViews":[{"buffer":0,"byteLength":12}],"meshes":[{"name":"box","primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":1,"type":"VEC3"}]}"#;
        let mut bin = Vec::new();
        bin.extend(1f32.to_le_bytes());
        bin.extend(2f32.to_le_bytes());
        bin.extend(3f32.to_le_bytes());
        let mesh = import_gltf(json, &bin).unwrap();
        assert_eq!(mesh.name, "box");
        assert_eq!(mesh.positions, vec![[1.0, 2.0, 3.0]]);
        let welded = weld_positions(
            &[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0001], [1.0, 0.0, 0.0]],
            0.001,
        );
        assert_eq!(welded.len(), 2);
        let (min, max) = mesh_bounds(&mesh.positions).unwrap();
        assert_eq!(min, [1.0, 2.0, 3.0]);
        assert_eq!(max, min);
        let mut cache = DerivedCache::new();
        let hash = euc_asset_db::ContentHash::of(b"box");
        cache.put(hash, b"cooked".to_vec());
        assert_eq!(cache.get(hash), Some(b"cooked".as_slice()));
        assert!(mesh.indices.is_empty());
    }

    #[cfg(mesh)]
    #[test]
    fn plugin_loads_box_gltf_into_a_mesh() {
        let vfs = Vfs::new();
        vfs.mount(Box::new(euc_io::DirMount::new(engine_content_dir())), 1);
        let mut loader = SourceLoader::new();
        let (id, mesh) = loader.load_mesh(&vfs, "meshes/box.gltf").unwrap();
        assert_eq!(loader.db.lookup_path("meshes/box.gltf"), Some(id));
        assert_eq!(mesh.name, "box");
        assert_eq!(mesh.positions.len(), 8);
        assert_eq!(mesh.indices.len(), 36);
        assert_eq!(mesh.triangle_count(), 12);
        let (min, max) = mesh_bounds(&mesh.positions).unwrap();
        assert_eq!(min, [0.0, 0.0, 0.0]);
        assert_eq!(max, [1.0, 1.0, 1.0]);
        let source = std::fs::read(engine_content_dir().join("meshes/box.gltf")).unwrap();
        let cached = ImportedMesh::from_bytes(
            loader
                .cache
                .get(euc_asset_db::ContentHash::of(&source))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cached, mesh);
        assert!(loader.db.validate().is_empty());

        let mount = MemoryMount::new("ext");
        let mut bin = Vec::new();
        bin.extend(1f32.to_le_bytes());
        bin.extend(0f32.to_le_bytes());
        bin.extend(0f32.to_le_bytes());
        let json = r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"box.bin","byteLength":12}],"bufferViews":[{"buffer":0,"byteLength":12}],"accessors":[{"bufferView":0,"componentType":5126,"count":1,"type":"VEC3"}],"meshes":[{"name":"ext","primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        mount.insert("meshes/ext.gltf", json.as_bytes());
        mount.insert("meshes/box.bin", bin);
        let ext = Vfs::new();
        ext.mount(Box::new(mount), 1);
        let mut loader = SourceLoader::new();
        let (id, mesh) = loader.load_mesh(&ext, "meshes/ext.gltf").unwrap();
        assert_eq!(mesh.positions, vec![[1.0, 0.0, 0.0]]);
        assert_eq!(
            loader.db.dependencies(id),
            [loader.db.lookup_path("meshes/box.bin").unwrap()]
        );
        assert!(loader.db.validate().is_empty());

        let bad = r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"../secret.bin","byteLength":1}],"bufferViews":[{"buffer":0,"byteLength":1}],"accessors":[{"bufferView":0,"componentType":5126,"count":1,"type":"VEC3"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        let mount = MemoryMount::new("bad");
        mount.insert("meshes/bad.gltf", bad.as_bytes());
        let vfs = Vfs::new();
        vfs.mount(Box::new(mount), 1);
        let err = SourceLoader::new()
            .load_mesh(&vfs, "meshes/bad.gltf")
            .unwrap_err();
        assert!(err.to_string().contains("escapes"), "{err}");
    }

    #[cfg(mesh)]
    #[test]
    fn changed_box_gltf_reloads_in_the_same_process() {
        let dir = std::env::temp_dir().join(format!("euc-box-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let meshes = dir.join("meshes");
        std::fs::create_dir_all(&meshes).unwrap();
        let path = meshes.join("box.gltf");
        std::fs::copy(engine_content_dir().join("meshes/box.gltf"), &path).unwrap();

        let vfs = Vfs::new();
        vfs.mount(Box::new(euc_io::DirMount::new(&dir)), 1);
        let mut loader = SourceLoader::new();
        let (id, mesh) = loader.load_mesh(&vfs, "meshes/box.gltf").unwrap();
        assert_eq!(mesh.positions.len(), 8);

        let mut watch = FileWatch::new(vec![path.clone()]);
        assert!(watch.poll().is_empty());
        let replacement = r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"data:application/octet-stream;base64,AACAPwAAAEAAAEBAAACAQAAAoEAAAMBAAADgQAAAAEEAABBB","byteLength":36}],"bufferViews":[{"buffer":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"meshes":[{"name":"box","primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        std::fs::write(&path, replacement).unwrap();
        assert_eq!(watch.poll(), vec![path]);

        let (again, mesh) = loader.load_mesh(&vfs, "meshes/box.gltf").unwrap();
        assert_eq!(again, id);
        assert_eq!(mesh.positions.len(), 3);
        assert_eq!(
            mesh.positions,
            vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]]
        );
        let cached = ImportedMesh::from_bytes(
            loader
                .cache
                .get(euc_asset_db::ContentHash::of(replacement.as_bytes()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cached.positions.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// APIPE-36: `load_mesh`'s `.mtl` callback passes the import's bound: a limit of 100 reads
    /// 101 bytes of a 10,000-byte file, and keeps them for the cache key.
    #[cfg(mesh)]
    #[test]
    fn the_load_mesh_mtl_callback_reads_only_its_bound() {
        let vfs = Vfs::new();
        let mount = MemoryMount::new("boot");
        mount.insert("big.mtl", vec![b'#'; 10_000]);
        vfs.mount(Box::new(mount), 1);
        let mut extra = Vec::new();
        let bytes = mtl_reader(&vfs, &mut extra)("big.mtl", 100).unwrap();
        assert_eq!(bytes.len(), 101);
        assert_eq!(extra, bytes);
    }
}
