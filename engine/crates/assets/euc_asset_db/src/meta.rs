//! `.meta` sidecars: the version-controlled source of truth beside each source file.
//!
//! `truck.glb` has `truck.glb.meta`, a RON file holding the id, import settings, tags, the
//! budget profile, declared references and provenance. Derived data (hashes of cooked output,
//! triangle counts) never goes here; it lives in the index and the derived-data cache, so a
//! `.meta` only changes when a person or a tool changes what it says.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::graph::EdgeKind;
use crate::id::AssetId;
use crate::provenance::ProvenanceEntry;
use crate::record::ImporterMeta;
use crate::AssetDbError;

/// The `.meta` format this crate writes.
pub const META_FORMAT: u32 = 1;
/// The sidecar extension, appended to the source file name.
pub const META_EXTENSION: &str = "meta";
/// Largest `.meta` this crate reads. A sidecar is a few kilobytes; anything far larger is
/// not one.
pub const MAX_META_BYTES: u64 = 4 * 1024 * 1024;

/// A reference the file declares by hand, for formats whose references are not extracted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredRef {
    pub id: AssetId,
    pub kind: EdgeKind,
}

/// One `.meta` sidecar. Fields serialise in this order, one per line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MetaFile {
    pub format: u32,
    pub id: AssetId,
    #[serde(rename = "type")]
    pub type_id: String,
    pub importer: ImporterMeta,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The budget profile (`assetdb/budget_profiles.ron`) this asset is checked against.
    #[serde(default)]
    pub budget: Option<String>,
    #[serde(default)]
    pub references: Vec<DeclaredRef>,
    #[serde(default)]
    pub provenance: Vec<ProvenanceEntry>,
}

impl MetaFile {
    pub fn new(id: AssetId, type_id: impl Into<String>, importer: ImporterMeta) -> Self {
        Self {
            format: META_FORMAT,
            id,
            type_id: type_id.into(),
            importer,
            tags: Vec::new(),
            description: None,
            budget: None,
            references: Vec::new(),
            provenance: Vec::new(),
        }
    }

    /// Parses a sidecar. `path` is only used in errors.
    pub fn parse(text: &str, path: &str) -> Result<Self, AssetDbError> {
        let meta: MetaFile = ron::from_str(text).map_err(|err| AssetDbError::BadMeta {
            path: path.to_string(),
            reason: err.to_string(),
        })?;
        if meta.format > META_FORMAT {
            return Err(AssetDbError::BadMeta {
                path: path.to_string(),
                reason: format!(
                    "format {} is newer than this build reads ({META_FORMAT})",
                    meta.format
                ),
            });
        }
        if meta.id == AssetId::NONE {
            return Err(AssetDbError::BadMeta {
                path: path.to_string(),
                reason: "the id is zero".into(),
            });
        }
        Ok(meta)
    }

    /// Canonical text: sorted tags, fields in declaration order, one per line.
    pub fn to_text(&self) -> Result<String, AssetDbError> {
        let mut canonical = self.clone();
        canonical.tags.sort();
        canonical.tags.dedup();
        let config = ron::ser::PrettyConfig::default()
            .new_line("\n")
            .indentor("    ".to_string())
            .struct_names(false);
        ron::ser::to_string_pretty(&canonical, config)
            .map(|text| text + "\n")
            .map_err(|err| AssetDbError::BadMeta {
                path: String::new(),
                reason: err.to_string(),
            })
    }

    /// Reads the sidecar at `meta_path`.
    pub fn read(meta_path: &Path) -> Result<Self, AssetDbError> {
        let shown = meta_path.display().to_string();
        let size = std::fs::metadata(meta_path)
            .map_err(|err| AssetDbError::Io(format!("{shown}: {err}")))?
            .len();
        if size > MAX_META_BYTES {
            return Err(AssetDbError::BadMeta {
                path: shown,
                reason: format!("{size} bytes is too large for a sidecar"),
            });
        }
        let text = std::fs::read_to_string(meta_path)
            .map_err(|err| AssetDbError::Io(format!("{shown}: {err}")))?;
        Self::parse(&text, &shown)
    }

    /// Writes the sidecar atomically: a temporary file beside it, then a rename.
    pub fn write(&self, meta_path: &Path) -> Result<(), AssetDbError> {
        let text = self.to_text()?;
        write_atomic(meta_path, text.as_bytes())
    }
}

/// The sidecar path for a source file: `truck.glb` → `truck.glb.meta`.
pub fn meta_path_for(source: &Path) -> PathBuf {
    let mut name = source.as_os_str().to_owned();
    name.push(".");
    name.push(META_EXTENSION);
    PathBuf::from(name)
}

/// Writes `bytes` to `path` through a temporary file and a rename, so readers never see a
/// half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), AssetDbError> {
    let shown = path.display().to_string();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| AssetDbError::Io(format!("{shown}: {err}")))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|err| AssetDbError::Io(format!("{shown}: {err}")))?;
    std::fs::rename(&tmp, path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        AssetDbError::Io(format!("{shown}: {err}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::{ContentHash, UserId};
    use crate::provenance::{Origin, ProvenanceEntry};
    use euc_reflect::settings::SettingValue;

    #[test]
    fn meta_round_trips_and_is_canonical() {
        let mut importer = ImporterMeta {
            name: "gltf".into(),
            version: 2,
            ..Default::default()
        };
        importer
            .settings
            .insert("scale".into(), SettingValue::Float(1.0));
        let mut meta = MetaFile::new(AssetId::new_v7(), "euc.scene", importer);
        meta.tags = vec!["pickup".into(), "crane".into(), "pickup".into()];
        meta.description = Some("A test crane".into());
        meta.budget = Some("prop.large".into());
        let mut entry = ProvenanceEntry::new(
            ContentHash::of(b"bytes"),
            Origin::Generated {
                model: "m".into(),
                model_version: "1".into(),
                prompt_hash: ContentHash::of(b"prompt"),
                backend: "claude-code".into(),
                task: Some("T-1".into()),
                run: Some("R-1".into()),
            },
            "LicenseRef-Studio-Internal",
        );
        entry.approved_by = Some(UserId::new("u:alice"));
        meta.provenance.push(entry);
        let text = meta.to_text().unwrap();
        assert!(text.contains("type: \"euc.scene\""), "{text}");
        let back = MetaFile::parse(&text, "x.meta").unwrap();
        assert_eq!(back.tags, ["crane", "pickup"], "sorted and unique");
        assert_eq!(back.provenance, meta.provenance);
        assert_eq!(back.to_text().unwrap(), text, "stable text");
    }

    #[test]
    fn bad_meta_files_are_typed_errors() {
        assert!(MetaFile::parse("(", "a.meta").is_err());
        assert!(MetaFile::parse("[[[[[[[[[[", "a.meta").is_err());
        let zero = "(format: 1, id: \"00000000000000000000000000000000\", type: \"euc.data\", importer: (name: \"ron\", version: 1))";
        assert!(MetaFile::parse(zero, "a.meta").is_err());
        let future = "(format: 99, id: \"0190f3a2-7c41-7b9e-9d1a-5c2e8f0b4d11\", type: \"euc.data\", importer: (name: \"ron\", version: 1))";
        assert!(MetaFile::parse(future, "a.meta")
            .unwrap_err()
            .to_string()
            .contains("newer"));
        assert_eq!(
            meta_path_for(Path::new("a/truck.glb")),
            PathBuf::from("a/truck.glb.meta")
        );
    }
}
