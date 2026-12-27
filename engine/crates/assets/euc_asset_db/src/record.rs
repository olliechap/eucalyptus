//! [`AssetRecord`]: everything the database knows about one asset.

use std::collections::BTreeMap;

use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};

use crate::id::{AssetId, ContentHash};
use crate::provenance::Provenance;
use crate::validate::ValidationResult;

/// Stable asset type names. They are part of cooked keys; never rename one casually.
pub mod types {
    /// A scene source (glTF, GLB, FBX): nodes, and the sub-assets below.
    pub const SCENE: &str = "euc.scene";
    pub const MESH: &str = "euc.mesh";
    pub const MATERIAL: &str = "euc.material";
    pub const TEXTURE: &str = "euc.texture";
    pub const SKELETON: &str = "euc.skeleton";
    pub const ANIMATION: &str = "euc.animation";
    pub const AUDIO: &str = "euc.audio";
    pub const DATA: &str = "euc.data";
    /// A cooked `.mphys` collider, a sub-asset of a scene beside its mesh (APIPE-15).
    pub const COLLIDER: &str = "euc.collider";
    /// A cooked sprite sheet: a regridded RGBA8 texture and its clips (APIPE-17).
    pub const SPRITE_SHEET: &str = "euc.sprite_sheet";
    /// A cooked virtual texture (`MVTX` pages), a sub-asset of a texture marked virtual
    /// (APIPE-43).
    pub const VIRTUAL_TEXTURE: &str = "euc.virtual_texture";
    /// A file the database tracks without knowing its type, such as a glTF's `.bin` buffer.
    pub const FILE: &str = "euc.file";
    /// A baked voxel field (`.voxbaked`, `MVXB`), written by voxel's bake generator (VOX-06)
    /// and packed as it is (APIPE-49).
    pub const VOXEL_BAKED: &str = "euc.voxel.baked";
    /// One locale's cooked strings (`.mloc`, `MLOC`), written by `xtask loc-cook` (UI-34) and
    /// packed as it is.
    pub const LOC_TABLE: &str = "euc.ui.loc_table";
    /// A chunked tilemap (`.tilechunks`, `MTCH`), written by the tilemap's chunked cook
    /// (TILE-05) and packed as it is, so a game reads its chunks by byte range.
    pub const TILE_CHUNKS: &str = "euc.tilemap.chunks";
}

/// Metadata keys the pipeline extracts and budget profiles name.
pub mod metrics {
    pub const TRIANGLES: &str = "triangles";
    pub const VERTICES: &str = "vertices";
    /// The larger side of a texture, in pixels.
    pub const TEXTURE_PX: &str = "texture_px";
    pub const WIDTH: &str = "width";
    pub const HEIGHT: &str = "height";
    pub const AUDIO_SECONDS: &str = "audio_seconds";
    pub const BONES: &str = "bones";
    pub const CLIP_SECONDS: &str = "clip_seconds";
    pub const SOURCE_BYTES: &str = "source_bytes";
    /// An HDR texture's cooked levels in a `web-client-etc2` cook, and the same after zstd at
    /// the default `io.zstd_level` (APIPE-50 C6).
    pub const HDR_BYTES: &str = "hdr_bytes";
    pub const HDR_ZSTD_BYTES: &str = "hdr_zstd_bytes";
}

/// Typed extracted values: dimensions, triangle counts, durations.
pub type MetadataMap = BTreeMap<String, SettingValue>;

/// Opaque key of a cook target. The pipeline owns `CookTarget` and maps it to this key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct CookTargetKey(pub u64);

/// The cooked output of one asset for one target. Kept in the index, never in `.meta`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CookedEntry {
    pub target: CookTargetKey,
    pub hash: ContentHash,
    pub size: u64,
}

/// The importer that reads a source, and its settings. Stored in the `.meta`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImporterMeta {
    pub name: String,
    pub version: u32,
    #[serde(default)]
    pub settings: BTreeMap<String, SettingValue>,
}

/// Everything the database knows about one asset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssetRecord {
    pub id: AssetId,
    pub type_id: String,
    pub name: String,
    /// Content-relative path of the source file. `None` for sub-assets.
    pub source_path: Option<String>,
    /// The source asset a sub-asset came from.
    pub parent: Option<AssetId>,
    /// The sub-path inside the parent: `mesh/Body`.
    pub sub_path: Option<String>,
    pub source_hash: Option<ContentHash>,
    pub cooked: Vec<CookedEntry>,
    pub tags: Vec<String>,
    pub metadata: MetadataMap,
    pub description: Option<String>,
    /// The budget profile this asset is checked against, when it names one.
    pub budget: Option<String>,
    pub importer: Option<ImporterMeta>,
    /// Empty for sub-assets: they share their parent's provenance.
    pub provenance: Provenance,
    pub validation: Vec<ValidationResult>,
}

impl AssetRecord {
    /// A path for search and display: the source path, or `parent#sub_path` for sub-assets.
    pub fn display_path(&self, parent_path: Option<&str>) -> String {
        match (&self.source_path, &self.sub_path) {
            (Some(path), _) => path.clone(),
            (None, Some(sub)) => format!("{}#{sub}", parent_path.unwrap_or("")),
            (None, None) => self.name.clone(),
        }
    }

    pub fn metric(&self, key: &str) -> Option<f64> {
        self.metadata.get(key).and_then(SettingValue::as_f64)
    }
}
