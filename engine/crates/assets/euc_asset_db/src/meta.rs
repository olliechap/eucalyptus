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
#[serde(deny_unknown_fields)]
pub struct DeclaredRef {
    pub id: AssetId,
    pub kind: EdgeKind,
}

/// One `.meta` sidecar. Fields serialise in this order, one per line.
///
/// A field it does not have, here or in any part of it, is refused by name: read past, a
/// misspelled one would be lost at the next write (ADB-18). An importer's settings are free, so
/// one there is kept whatever it is called. Comments are not kept: a write replaces the file with
/// its canonical text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

/// The format alone, of a file that may have fields this build does not know.
#[derive(Deserialize)]
struct MetaFormat {
    format: u32,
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
        let newer = |format: u32| AssetDbError::BadMeta {
            path: path.to_string(),
            reason: format!("format {format} is newer than this build reads ({META_FORMAT})"),
        };
        let meta: MetaFile = ron::from_str(text).map_err(|err| {
            // A newer format may well have fields this one does not: that is what is wrong then.
            match ron::from_str::<MetaFormat>(text) {
                Ok(MetaFormat { format }) if format > META_FORMAT => newer(format),
                _ => AssetDbError::BadMeta {
                    path: path.to_string(),
                    reason: err.to_string(),
                },
            }
        })?;
        if meta.format > META_FORMAT {
            return Err(newer(meta.format));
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
        let text = Self::read_text(meta_path)?;
        Self::parse(&text, &meta_path.display().to_string())
    }

    /// The text of the sidecar at `meta_path`, unless it is too large to be one.
    pub(crate) fn read_text(meta_path: &Path) -> Result<String, AssetDbError> {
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
        std::fs::read_to_string(meta_path)
            .map_err(|err| AssetDbError::Io(format!("{shown}: {err}")))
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

/// Checks that a file at `full` may be written for the content folder `root`: the nearest
/// folder on its way that exists resolves inside `root`, so no link to a folder outside is
/// written through and the folders still to make are made inside, and `full` is not itself a
/// link, live or dangling (ADB-10, IO-15). `root` and `full` are as callers join them, `full`
/// under `root`; a refusal is [`AssetDbError::WriteRefused`].
///
/// What it does not catch: the check and the write are separate steps, so a folder on the way
/// swapped for a link between them (a race by someone who can already write in the content
/// folder) is written through. Closing that needs the write to open each folder relative to
/// the last without following links (`openat` with `O_NOFOLLOW`), which the standard library
/// does not offer portably.
///
/// Source generation (`euc_asset_pipeline`) and every `.meta` write check through here.
pub fn content_write_target(root: &Path, full: &Path) -> Result<(), AssetDbError> {
    let shown = full
        .strip_prefix(root)
        .unwrap_or(full)
        .display()
        .to_string();
    let refuse = |reason: String| AssetDbError::WriteRefused {
        path: shown.clone(),
        reason,
    };
    let real_root = root
        .canonicalize()
        .map_err(|e| refuse(format!("content folder {}: {e}", root.display())))?;
    let outside = || refuse("leads out of the content folder".to_string());
    // Every part below the root is a plain name: a `..` (or `.`, a root or a drive prefix)
    // below a folder that does not exist yet would pass the folder check below, which looks
    // only at folders that exist, and then lead out when the folders are made (#751 review B1).
    let Ok(rel) = full.strip_prefix(root) else {
        return Err(outside());
    };
    if rel.as_os_str().is_empty()
        || !rel
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return Err(outside());
    }
    let folder = full
        .parent()
        .and_then(|parent| {
            parent
                .ancestors()
                .find(|dir| std::fs::symlink_metadata(dir).is_ok())
        })
        .ok_or_else(outside)?;
    let real = folder.canonicalize().map_err(|_| outside())?;
    if !real.starts_with(&real_root) {
        return Err(outside());
    }
    // `symlink_metadata` does not follow the link, so a dangling one is refused too.
    if std::fs::symlink_metadata(full).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(refuse("is a link; a write replaces no link".to_string()));
    }
    Ok(())
}

/// Refuses a source path that is not a plain content-relative path: empty, starting with `/`,
/// with a `\\` or a `:`, or with an empty, `.` or `..` part (#751 review B1). A commit checks
/// every created and moved path with it before it stages anything.
pub(crate) fn check_content_path(path: &str) -> Result<(), AssetDbError> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if bad {
        Err(AssetDbError::WriteRefused {
            path: path.to_string(),
            reason: "is not a plain content-relative path".to_string(),
        })
    } else {
        Ok(())
    }
}

/// [`MetaFile::write`] for the sidecar at `meta_path` in the content folder `root`, refused by
/// [`content_write_target`] when it would land outside `root` or replace a link (ADB-10).
pub(crate) fn write_meta_under(
    meta: &MetaFile,
    root: &Path,
    meta_path: &Path,
) -> Result<(), AssetDbError> {
    content_write_target(root, meta_path)?;
    meta.write(meta_path)
}

/// The sidecars of one commit, each written to a temporary file beside its place and put there
/// only by [`StagedMetas::put`] (ADB-18). Dropped before that, it takes the temporary files away
/// again, and the folders it made for them.
#[derive(Default)]
pub(crate) struct StagedMetas {
    /// The temporary file and the sidecar it becomes.
    files: Vec<(PathBuf, PathBuf)>,
    /// Folders made here, outermost first.
    folders: Vec<PathBuf>,
}

impl StagedMetas {
    /// Writes `meta` beside `meta_path` in the content folder `root`, refused by
    /// [`content_write_target`] when it would land outside `root` or replace a link (ADB-10).
    pub fn add(
        &mut self,
        meta: &MetaFile,
        root: &Path,
        meta_path: &Path,
    ) -> Result<(), AssetDbError> {
        content_write_target(root, meta_path)?;
        let text = meta.to_text()?;
        let missing = meta_path.ancestors().skip(1);
        let missing: Vec<&Path> = missing.take_while(|dir| !dir.exists()).collect();
        let missing = missing.into_iter().rev().map(Path::to_path_buf);
        self.folders.extend(missing);
        let temp = write_temp(meta_path, text.as_bytes(), random_name)?;
        self.files.push((temp, meta_path.to_path_buf()));
        Ok(())
    }

    /// Renames every file to its place, and says how many there were.
    pub fn put(mut self) -> Result<usize, AssetDbError> {
        self.folders.clear();
        let count = self.files.len();
        while let Some((temp, path)) = self.files.pop() {
            if let Err(err) = std::fs::rename(&temp, &path) {
                let _ = std::fs::remove_file(&temp);
                return Err(AssetDbError::Io(format!("{}: {err}", path.display())));
            }
        }
        Ok(count)
    }
}

impl Drop for StagedMetas {
    fn drop(&mut self) {
        for (temp, _) in &self.files {
            let _ = std::fs::remove_file(temp);
        }
        // Only empty folders go: something else may be in one by now.
        for folder in self.folders.iter().rev() {
            let _ = std::fs::remove_dir(folder);
        }
    }
}

/// Writes `bytes` to `path` through a temporary file and a rename, so readers never see a
/// half-written file. The temporary file beside `path` has an unpredictable name and is created
/// new: `create_new` refuses any existing entry at that name, a link included and never
/// followed, dangling or not (`O_CREAT | O_EXCL` on POSIX, `CREATE_NEW` on Windows, which
/// refuses a reparse point too), so a link planted at a temporary name is never written through
/// and the write takes another name instead (IO-15). The rename replaces a link at `path` itself,
/// never what it points at.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), AssetDbError> {
    write_atomic_named(path, bytes, random_name)
}

fn random_name(_try: u32) -> String {
    uuid::Uuid::now_v7().simple().to_string()
}

/// How many temporary names [`write_atomic`] tries before it gives up.
const TEMP_TRIES: u32 = 16;

/// [`write_atomic`] with the random part of each temporary name from `name(try)`.
fn write_atomic_named(
    path: &Path,
    bytes: &[u8],
    name: impl FnMut(u32) -> String,
) -> Result<(), AssetDbError> {
    let tmp = write_temp(path, bytes, name)?;
    std::fs::rename(&tmp, path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        AssetDbError::Io(format!("{}: {err}", path.display()))
    })
}

/// Writes `bytes` to a new temporary file beside `path`, making its folder, and gives the file's
/// path. The random part of each name tried is `name(try)`.
fn write_temp(
    path: &Path,
    bytes: &[u8],
    mut name: impl FnMut(u32) -> String,
) -> Result<PathBuf, AssetDbError> {
    use std::io::Write;
    let shown = path.display().to_string();
    let fail = |err: std::io::Error| AssetDbError::Io(format!("{shown}: {err}"));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    for attempt in 0..TEMP_TRIES {
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".tmp{}", name(attempt)));
        let tmp = PathBuf::from(tmp);
        // The file closes at the end of this block, before anyone renames it (Windows refuses to
        // rename an open file).
        let written = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(mut file) => file.write_all(bytes),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(fail(err)),
        };
        if let Err(err) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(fail(err));
        }
        return Ok(tmp);
    }
    Err(AssetDbError::Io(format!(
        "{shown}: no free temporary name after {TEMP_TRIES} tries"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IO-15: a link planted at the temporary name is not followed; the write takes another
    /// name, and the file outside keeps its bytes.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_temporary_name_is_never_written_through() {
        let dir = std::env::temp_dir().join(format!("euc-adb-tmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content")).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"keep").unwrap();
        let target = dir.join("content/x.bin");
        std::os::unix::fs::symlink(&victim, dir.join("content/x.bin.tmpplanted")).unwrap();
        // A dangling link is refused too.
        std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("content/x.bin.tmpdangling"))
            .unwrap();
        let names = ["planted", "dangling", "fresh"];
        write_atomic_named(&target, b"PWNED", |i| names[i as usize].to_string()).unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert!(!dir.join("nowhere").exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"PWNED");
        assert!(std::fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_file());
        assert!(!dir.join("content/x.bin.tmpfresh").exists());
        // Every name taken: an error, and still nothing written through.
        let target = dir.join("content/y.bin");
        std::os::unix::fs::symlink(&victim, dir.join("content/y.bin.tmpplanted")).unwrap();
        assert!(write_atomic_named(&target, b"PWNED", |_| "planted".to_string()).is_err());
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_writes_and_replaces() {
        let dir = std::env::temp_dir().join(format!("euc-adb-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("a/b.txt");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let left: Vec<_> = std::fs::read_dir(dir.join("a")).unwrap().collect();
        assert_eq!(left.len(), 1, "no temporary file is left");
        let _ = std::fs::remove_dir_all(&dir);
    }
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
