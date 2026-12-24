//! Source generators: steps that write source files before a cook reads them.
//!
//! A [`SourceGenerator`] claims some content paths (a procedural bake file, `.procbake.ron`)
//! and turns each into source files with their provenance. [`Cooker::generate_sources`] runs
//! every generator first in each cook, so the files it writes are registered, validated and
//! cooked like any other source in the same cook. The pass is all or nothing: when a generator
//! fails or names a path it may not write, nothing is written. A file is written only when
//! its bytes changed, and each version is recorded in the asset database through
//! [`AssetDb::record_write`], so provenance is appended and never rewritten, and approval stays
//! a person's action.
//!
//! [`Cooker::generate_sources`]: crate::Cooker::generate_sources

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_asset_db::{
    meta_path_for, relative, write_atomic, AssetDb, ContentHash, ImporterMeta, MetaFile, NewAsset,
    Origin, OriginKind, META_EXTENSION,
};

use crate::cook::importer_for;
use crate::ddc::{DerivedDataCache, StepRunner};
use crate::AssetError;

/// A step that writes source files from a source file: a procedural bake writes its outputs
/// from its `.procbake.ron`. Tools register one with [`crate::Cooker::add_generator`]; the
/// pipeline knows nothing of what it makes.
///
/// A generator must be deterministic, like a cook step: the same inputs give the same bytes,
/// so a cook whose inputs did not change writes nothing.
pub trait SourceGenerator: Send + Sync {
    /// A short name for reports and for the importer of the records it makes:
    /// `procgen.bake`.
    fn name(&self) -> &str;

    /// True for a content path this generator runs on.
    fn reads(&self, path: &str) -> bool;

    /// The files made from the source at `path`, with content-relative paths. An error stops
    /// the whole pass: nothing is written.
    fn generate(&self, ctx: &GenerateCtx<'_>, path: &str) -> Result<Vec<GeneratedFile>, String>;
}

/// What a generator can see: the content folder, read only, the cook's step runner and
/// cache, and the asset database's licences.
pub struct GenerateCtx<'a> {
    content_root: &'a Path,
    runner: &'a StepRunner,
    ddc: &'a Arc<DerivedDataCache>,
    db: &'a AssetDb,
}

impl GenerateCtx<'_> {
    /// The bytes of the content file at `path`. A path, or a link along it, that leaves the
    /// content folder is refused (`euc_io::file_under`, IO-15).
    pub fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        check_path(path)?;
        match euc_io::file_under(self.content_root, path) {
            Ok(Some(file)) => std::fs::read(file).map_err(|e| format!("{path}: {e}")),
            Ok(None) => Err(format!("{path}: not a file under the content folder")),
            Err(e) => Err(format!("{path}: {e}")),
        }
    }

    /// True when the content file at `path` exists inside the content folder.
    pub fn exists(&self, path: &str) -> bool {
        check_path(path).is_ok()
            && euc_io::file_under(self.content_root, path).is_ok_and(|f| f.is_some())
    }

    /// The cook's step runner: its cache, local and shared, its workers and its verify
    /// sample.
    pub fn step_runner(&self) -> &StepRunner {
        self.runner
    }

    /// The cook's derived-data cache, for a generator that keeps finer entries of its own
    /// (procedural generation's node cache).
    pub fn ddc(&self) -> Arc<DerivedDataCache> {
        Arc::clone(self.ddc)
    }

    /// The licence of the newest provenance entry of the source at `path`, if it has one.
    pub fn licence_of(&self, path: &str) -> Option<String> {
        let id = self.db.by_path(path)?;
        let entry = self.db.get(id)?.provenance.latest()?;
        Some(entry.licence.clone())
    }
}

/// One file a generator made.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedFile {
    /// Content-relative, with `/` between folders.
    pub path: String,
    pub bytes: Vec<u8>,
    /// Who or what made these bytes, for the asset database.
    pub origin: Origin,
    /// SPDX expression.
    pub licence: String,
    /// The asset type of a new record when no importer reads the path; a path an importer
    /// reads gets that importer's type, as any source there would.
    pub type_id: String,
}

/// What one source's generation made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GeneratedSource {
    /// The source's content path.
    pub source: String,
    pub generator: String,
    /// Every file it made, in its order.
    pub files: Vec<String>,
    /// The files written because their bytes changed (or were not there).
    pub written: Vec<String>,
    /// The files whose bytes got a new provenance entry.
    pub recorded: Vec<String>,
}

/// What [`crate::Cooker::generate_sources`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GenerateReport {
    /// One per source a generator ran on, in path order. Empty when there were errors.
    pub sources: Vec<GeneratedSource>,
    /// Why nothing was written: a generator's error or a path it may not write, each naming
    /// the source. A packaging cook is refused while there is one.
    pub errors: Vec<String>,
}

impl GenerateReport {
    /// Files written, over every source.
    pub fn written(&self) -> usize {
        self.sources.iter().map(|s| s.written.len()).sum()
    }

    /// Short lines for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.sources.is_empty() {
            out.push(format!(
                "generated {} files from {} sources, {} written",
                self.sources.iter().map(|s| s.files.len()).sum::<usize>(),
                self.sources.len(),
                self.written()
            ));
        }
        out.extend(self.errors.iter().map(|e| format!("generate error {e}")));
        out
    }
}

/// Refuses a path that is not a plain content-relative path.
fn check_path(path: &str) -> Result<(), String> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if bad {
        Err(format!("`{path}` is not a content-relative path"))
    } else {
        Ok(())
    }
}

/// Where the generated file at `path` is written: under `root`, checked by
/// [`euc_asset_db::content_write_target`] (no link to a folder outside is written through, and
/// the target is not itself a link; IO-15, ADB-10).
fn write_target(root: &Path, path: &str) -> Result<PathBuf, String> {
    check_path(path)?;
    let full = root.join(path);
    euc_asset_db::content_write_target(root, &full).map_err(|e| e.to_string())?;
    Ok(full)
}

/// The bytes on disk at content-relative `path`, read only inside `root`: `None` when no file
/// is there, an error when the path, or a link along it, leaves `root`.
fn on_disk(root: &Path, path: &str) -> Result<Option<Vec<u8>>, String> {
    match euc_io::file_under(root, path) {
        Ok(Some(file)) => Ok(std::fs::read(file).ok()),
        Ok(None) => Ok(None),
        Err(e) => Err(format!("`{path}`: {e}")),
    }
}

/// Every file under `dir`, content-relative, in path order (hidden and build folders
/// skipped, as the asset scan skips them).
fn content_files(dir: &Path) -> Vec<String> {
    crate::scan_all_files(dir)
        .iter()
        .filter_map(|file| relative(dir, file))
        .collect()
}

/// The pass behind [`crate::Cooker::generate_sources`].
pub(crate) fn run(
    generators: &[Box<dyn SourceGenerator>],
    content_root: &Path,
    runner: &StepRunner,
    ddc: &Arc<DerivedDataCache>,
    db: &mut AssetDb,
) -> Result<GenerateReport, AssetError> {
    let mut report = GenerateReport::default();
    if generators.is_empty() {
        return Ok(report);
    }
    let sources: Vec<(String, &dyn SourceGenerator)> = content_files(content_root)
        .into_iter()
        .filter(|path| !path.ends_with(&format!(".{META_EXTENSION}")))
        .flat_map(|path| {
            generators
                .iter()
                .filter(|g| g.reads(&path))
                .map(|g| (path.clone(), g.as_ref()))
                .collect::<Vec<_>>()
        })
        .collect();
    // Generate everything, then check everything, before anything is written.
    let mut made: Vec<(String, &dyn SourceGenerator, Vec<GeneratedFile>)> = Vec::new();
    {
        let ctx = GenerateCtx {
            content_root,
            runner,
            ddc,
            db,
        };
        for (path, generator) in &sources {
            match generator.generate(&ctx, path) {
                Ok(files) => made.push((path.clone(), *generator, files)),
                Err(e) => report
                    .errors
                    .push(format!("{path}: {} failed: {e}", generator.name())),
            }
        }
    }
    // An output whose `.meta` arrived after the database opened keeps its id and provenance.
    let paths: Vec<String> = made
        .iter()
        .flat_map(|(_, _, files)| files.iter().map(|file| file.path.clone()))
        .collect();
    db.adopt_sidecars(&paths);
    let mut owner: BTreeMap<&str, &str> = BTreeMap::new();
    for (source, _, files) in &made {
        for file in files {
            let problem = if let Err(e) = check_path(&file.path) {
                Some(e)
            } else if file.path.ends_with(&format!(".{META_EXTENSION}")) {
                Some(format!("`{}` is a `.meta` sidecar", file.path))
            } else if generators.iter().any(|g| g.reads(&file.path)) {
                Some(format!(
                    "`{}` is a generator's source; a generator may not write one",
                    file.path
                ))
            } else if let Some(other) = owner.insert(&file.path, source) {
                Some(format!("`{}` is also made by {other}", file.path))
            } else if let Err(e) = write_target(content_root, &file.path) {
                Some(e)
            } else if let Some(e) = unreadable_sidecar(db, content_root, &file.path) {
                Some(e)
            } else {
                hand_edited(db, content_root, file)
            };
            if let Some(problem) = problem {
                report.errors.push(format!("{source}: {problem}"));
            }
        }
    }
    if !report.errors.is_empty() {
        return Ok(report);
    }
    for (source, generator, files) in made {
        let mut done = GeneratedSource {
            source,
            generator: generator.name().to_string(),
            ..GeneratedSource::default()
        };
        for file in files {
            let full = write_target(content_root, &file.path).map_err(AssetError::Cook)?;
            let current = on_disk(content_root, &file.path).map_err(AssetError::Cook)?;
            if current.as_deref() != Some(file.bytes.as_slice()) {
                write_atomic(&full, &file.bytes)?;
                done.written.push(file.path.clone());
            }
            let asset = match importer_for(&file.path) {
                Some((type_id, importer, version)) => NewAsset {
                    path: file.path.clone(),
                    type_id: type_id.to_string(),
                    importer: ImporterMeta {
                        name: importer.to_string(),
                        version,
                        ..ImporterMeta::default()
                    },
                    ..NewAsset::default()
                },
                None => NewAsset {
                    path: file.path.clone(),
                    type_id: file.type_id.clone(),
                    importer: ImporterMeta {
                        name: generator.name().to_string(),
                        version: 1,
                        ..ImporterMeta::default()
                    },
                    ..NewAsset::default()
                },
            };
            let produced = ContentHash::of(&file.bytes);
            let (_, added) = db.record_write(asset, produced, file.origin, &file.licence)?;
            if added {
                done.recorded.push(file.path.clone());
            }
            done.files.push(file.path);
        }
        report.sources.push(done);
    }
    Ok(report)
}

/// Why the generated file at `path` could not be recorded: its `.meta` cannot be read, so its
/// provenance would have nowhere to go (ADB-16). One whose file the generator writes again is
/// taken in once it is there.
fn unreadable_sidecar(db: &AssetDb, content_root: &Path, path: &str) -> Option<String> {
    if !db.has_unread_sidecar(path) {
        return None;
    }
    let err = MetaFile::read(&meta_path_for(&content_root.join(path))).err()?;
    Some(format!("`{path}` has a .meta that cannot be read: {err}"))
}

/// Why `file` may not replace what is on disk: the file there has other bytes and a person
/// recorded them (its newest provenance entry for those bytes, or its newest entry, is not
/// procedural). A hand edit belongs in the generator's own inputs (a bake's override file).
fn hand_edited(db: &AssetDb, content_root: &Path, file: &GeneratedFile) -> Option<String> {
    let on_disk = match on_disk(content_root, &file.path) {
        Ok(bytes) => bytes?,
        Err(e) => return Some(e),
    };
    if on_disk == file.bytes {
        return None;
    }
    let record = db.get(db.by_path(&file.path)?)?;
    let hash = ContentHash::of(&on_disk);
    let entry = record
        .provenance
        .for_hash(hash)
        .or_else(|| record.provenance.latest())?;
    (entry.origin.kind() != OriginKind::Procedural).then(|| {
        format!(
            "`{}` was changed by hand since it was generated; put the change in the \
             generator's inputs, or delete the file to hand it back",
            file.path
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cooker, PipelineSettings};
    use euc_asset_db::{AssetId, DbSettings, UserId};
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct Project(PathBuf);

    impl Project {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("euc-gen-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("content")).unwrap();
            Self(dir)
        }
        fn content(&self) -> PathBuf {
            self.0.join("content")
        }
        fn write(&self, path: &str, bytes: &[u8]) {
            let full = self.content().join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, bytes).unwrap();
        }
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            std::fs::read(self.content().join(path)).ok()
        }
        fn cooker(&self, generator: Toy) -> Cooker {
            let settings = PipelineSettings {
                local_parallelism: 2,
                ddc_local_max_gb: 1,
                ..PipelineSettings::default()
            };
            let mut cooker = Cooker::with_settings(&self.0, &self.content(), settings).unwrap();
            cooker.add_generator(Box::new(generator));
            cooker
        }
        fn db(&self) -> AssetDb {
            AssetDb::open(&self.content(), DbSettings::default()).unwrap()
        }
    }

    /// Reads `*.toy` (lines of `path=text`) and writes each line's file; a text `<input` is
    /// the bytes of the content file `input`, and `?input` is whether it exists.
    #[derive(Default)]
    struct Toy {
        calls: Arc<Mutex<u32>>,
    }

    impl SourceGenerator for Toy {
        fn name(&self) -> &str {
            "toy"
        }
        fn reads(&self, path: &str) -> bool {
            path.ends_with(".toy")
        }
        fn generate(
            &self,
            ctx: &GenerateCtx<'_>,
            path: &str,
        ) -> Result<Vec<GeneratedFile>, String> {
            *self.calls.lock().unwrap() += 1;
            let text = String::from_utf8(ctx.read(path)?).map_err(|e| e.to_string())?;
            text.lines()
                .map(|line| {
                    let (out, body) = line.split_once('=').ok_or("no `=`")?;
                    if body == "FAIL" {
                        return Err("asked to fail".to_string());
                    }
                    let bytes = if let Some(input) = body.strip_prefix('<') {
                        ctx.read(input)?
                    } else if let Some(input) = body.strip_prefix('?') {
                        ctx.exists(input).to_string().into_bytes()
                    } else {
                        body.as_bytes().to_vec()
                    };
                    Ok(GeneratedFile {
                        path: out.to_string(),
                        bytes,
                        origin: Origin::Procedural {
                            graph: AssetId::from_path(path),
                            seed: 1,
                            graph_hash: String::new(),
                            node: String::new(),
                            step: "toy@1".into(),
                        },
                        licence: "CC0-1.0".into(),
                        type_id: "euc.toy".into(),
                    })
                })
                .collect()
        }
    }

    /// ADB-16: an output whose sidecar the database has not read keeps its id, a hand edit it
    /// records still stands, and one that cannot be read stops the pass before any write.
    #[test]
    fn an_unread_sidecar_of_an_output_is_taken_in_or_refused() {
        let project = Project::new("unread");
        project.write("a.toy", b"gen/one.bin=1\ngen/two.bin=2");
        let cooker = project.cooker(Toy::default());
        let mut db = project.db();
        let one = project.content().join("gen/one.bin");
        let meta = |name: &str| project.content().join(format!("gen/{name}.meta"));
        cooker.generate_sources(&mut db).unwrap();
        let id = db.by_path("gen/one.bin").unwrap();
        let theirs = std::fs::read(meta("one.bin")).unwrap();

        // The database opens without the file or its sidecar; the sidecar comes back.
        std::fs::remove_file(&one).unwrap();
        std::fs::remove_file(meta("one.bin")).unwrap();
        let mut db = project.db();
        std::fs::write(meta("one.bin"), &theirs).unwrap();
        let report = cooker.generate_sources(&mut db).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(db.by_path("gen/one.bin"), Some(id));
        assert_eq!(std::fs::read(meta("one.bin")).unwrap(), theirs);

        // A hand edit arrives with the sidecar that records it.
        std::fs::remove_file(meta("one.bin")).unwrap();
        let mut db = project.db();
        let mut edited = MetaFile::parse(std::str::from_utf8(&theirs).unwrap(), "").unwrap();
        edited.provenance.push(euc_asset_db::ProvenanceEntry::new(
            ContentHash::of(b"by hand"),
            Origin::Human {
                user: euc_asset_db::UserId::new("u:alice"),
                tool: None,
            },
            "CC0-1.0",
        ));
        project.write("gen/one.bin", b"by hand");
        edited.write(&meta("one.bin")).unwrap();
        let report = cooker.generate_sources(&mut db).unwrap();
        assert!(
            report.errors[0].contains("changed by hand"),
            "{:?}",
            report.errors
        );
        project.write("gen/one.bin", b"1");

        std::fs::write(meta("two.bin"), b"<<<<<<< ours").unwrap();
        project.write("a.toy", b"gen/one.bin=11\ngen/two.bin=22");
        let mut db = project.db();
        let report = cooker.generate_sources(&mut db).unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].contains("`gen/two.bin` has a .meta"));
        assert_eq!(project.read("gen/one.bin").unwrap(), b"1");
        assert_eq!(std::fs::read(meta("two.bin")).unwrap(), b"<<<<<<< ours");
    }

    /// ADB-17: the same for an output the database knows, whose sidecar was edited since.
    #[test]
    fn an_edited_sidecar_of_an_output_is_taken_in_or_refused() {
        let project = Project::new("edited");
        project.write("a.toy", b"gen/one.bin=1\ngen/two.bin=2");
        let cooker = project.cooker(Toy::default());
        let mut db = project.db();
        cooker.generate_sources(&mut db).unwrap();
        let meta = |name: &str| project.content().join(format!("gen/{name}.meta"));
        let theirs = std::fs::read(meta("one.bin")).unwrap();

        // A hand edit of the output, recorded in its sidecar by someone else.
        let mut edited = MetaFile::read(&meta("one.bin")).unwrap();
        edited.provenance.push(euc_asset_db::ProvenanceEntry::new(
            ContentHash::of(b"by hand"),
            Origin::Human {
                user: UserId::new("u:alice"),
                tool: None,
            },
            "CC0-1.0",
        ));
        project.write("gen/one.bin", b"by hand");
        edited.write(&meta("one.bin")).unwrap();
        let report = cooker.generate_sources(&mut db).unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].contains("changed by hand"));
        assert_eq!(project.read("gen/one.bin").unwrap(), b"by hand");

        // A conflict stops the pass before it writes a file it could not record.
        project.write("gen/one.bin", b"1");
        std::fs::write(meta("one.bin"), &theirs).unwrap();
        std::fs::write(meta("two.bin"), b"<<<<<<< ours").unwrap();
        project.write("a.toy", b"gen/one.bin=11\ngen/two.bin=22");
        let report = cooker.generate_sources(&mut db).unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].contains("`gen/two.bin` has a .meta"));
        assert_eq!(project.read("gen/two.bin").unwrap(), b"2");
        assert_eq!(std::fs::read(meta("two.bin")).unwrap(), b"<<<<<<< ours");
    }

    #[test]
    fn only_changed_bytes_are_written_and_each_version_is_recorded_once() {
        let project = Project::new("changed");
        project.write("a.toy", b"gen/one.bin=1\ngen/two.bin=2");
        let cooker = project.cooker(Toy::default());
        let mut db = project.db();
        let report = cooker.generate_sources(&mut db).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.sources.len(), 1);
        assert_eq!(report.sources[0].written, ["gen/one.bin", "gen/two.bin"]);
        assert_eq!(report.sources[0].recorded, ["gen/one.bin", "gen/two.bin"]);
        assert_eq!(project.read("gen/one.bin").unwrap(), b"1");
        let id = db.by_path("gen/one.bin").expect("a record");
        let record = db.get(id).unwrap();
        assert_eq!(record.type_id, "euc.toy", "no importer reads `.bin`");
        assert_eq!(record.importer.as_ref().unwrap().name, "toy");
        assert_eq!(record.provenance.entries.len(), 1);
        assert!(record.provenance.entries[0].approved_by.is_none());

        // Unchanged: nothing written, nothing recorded.
        let again = cooker.generate_sources(&mut db).unwrap();
        assert!(again.sources[0].written.is_empty());
        assert!(again.sources[0].recorded.is_empty());

        // One output changes: only it is written, and its record gains an entry.
        project.write("a.toy", b"gen/one.bin=1\ngen/two.bin=22");
        let third = cooker.generate_sources(&mut db).unwrap();
        assert_eq!(third.sources[0].written, ["gen/two.bin"]);
        assert_eq!(third.sources[0].recorded, ["gen/two.bin"]);
        let two = db.get(db.by_path("gen/two.bin").unwrap()).unwrap();
        assert_eq!(two.provenance.entries.len(), 2, "append-only");
        assert_eq!(two.provenance.entries[0].produced, ContentHash::of(b"2"));
        // The records survive a reopen from the `.meta` files.
        let reopened = project.db();
        let two = reopened
            .get(reopened.by_path("gen/two.bin").unwrap())
            .unwrap();
        assert_eq!(two.provenance.entries.len(), 2);
    }

    #[test]
    fn a_path_an_importer_reads_gets_that_importers_record() {
        let project = Project::new("importer");
        project.write("a.toy", b"gen/data.ron=(x: 1)");
        let cooker = project.cooker(Toy::default());
        let mut db = project.db();
        cooker.generate_sources(&mut db).unwrap();
        let record = db.get(db.by_path("gen/data.ron").unwrap()).unwrap();
        assert_eq!(record.type_id, euc_asset_db::types::DATA);
        assert_eq!(record.importer.as_ref().unwrap().name, "ron");
    }

    #[test]
    fn a_bad_path_or_a_failure_writes_nothing() {
        for (case, toy) in [
            ("dotdot", "gen/ok.bin=1\n../out.bin=2"),
            ("absolute", "gen/ok.bin=1\n/abs.bin=2"),
            ("backslash", "gen/ok.bin=1\ngen\\b.bin=2"),
            ("meta", "gen/ok.bin=1\ngen/ok.bin.meta=2"),
            ("source", "gen/ok.bin=1\nb.toy=2"),
            ("fails", "gen/ok.bin=1\ngen/no.bin=FAIL"),
        ] {
            let project = Project::new(case);
            project.write("a.toy", b"gen/fine.bin=1");
            project.write("z.toy", toy.as_bytes());
            let cooker = project.cooker(Toy::default());
            let mut db = project.db();
            let report = cooker.generate_sources(&mut db).unwrap();
            assert_eq!(report.errors.len(), 1, "{case}: {:?}", report.errors);
            assert!(
                report.errors[0].starts_with("z.toy: "),
                "{case}: {:?}",
                report.errors
            );
            assert!(report.sources.is_empty(), "{case}");
            assert!(
                project.read("gen/fine.bin").is_none(),
                "{case}: the good source too"
            );
            assert!(project.read("gen/ok.bin").is_none(), "{case}");
            assert!(
                db.by_path("gen/fine.bin").is_none(),
                "{case}: nothing recorded"
            );
        }
        // Two sources naming one path.
        let project = Project::new("twice");
        project.write("a.toy", b"gen/same.bin=1");
        project.write("b.toy", b"gen/same.bin=2");
        let mut db = project.db();
        let report = project
            .cooker(Toy::default())
            .generate_sources(&mut db)
            .unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(
            report.errors[0].contains("also made by a.toy"),
            "{:?}",
            report.errors
        );
        assert!(project.read("gen/same.bin").is_none());
    }

    /// IO-15: a generator reads nothing through a link out of the content folder, and does not see
    /// it exist; a link inside still reads.
    #[cfg(unix)]
    #[test]
    fn generation_never_reads_through_a_link_out_of_the_content() {
        use std::os::unix::fs::symlink;
        let outside = |project: &Project| {
            let dir = project.0.join("outside");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("evil.toy"), b"gen/leak.bin=secret").unwrap();
            std::fs::write(dir.join("target.bin"), b"keep").unwrap();
            dir
        };
        let run = |project: &Project| {
            let mut db = project.db();
            project
                .cooker(Toy::default())
                .generate_sources(&mut db)
                .unwrap()
        };

        // An input linked from outside is not read, nor seen to exist.
        let project = Project::new("link-read");
        let out = outside(&project);
        symlink(out.join("target.bin"), project.content().join("in.txt")).unwrap();
        project.write("a.toy", b"gen/leak.bin=<in.txt");
        project.write("b.toy", b"gen/seen.bin=?in.txt");
        let report = run(&project);
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(
            report.errors[0].starts_with("a.toy: ") && report.errors[0].contains("escapes"),
            "{:?}",
            report.errors
        );
        assert!(project.read("gen/leak.bin").is_none());
        // A link to a file inside the content folder still reads.
        let project = Project::new("link-inside");
        project.write("real/a.txt", b"inside");
        symlink(
            project.content().join("real/a.txt"),
            project.content().join("in.txt"),
        )
        .unwrap();
        project.write("a.toy", b"gen/in.bin=<in.txt\ngen/seen.bin=?in.txt");
        let report = run(&project);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(project.read("gen/in.bin").unwrap(), b"inside");
        assert_eq!(project.read("gen/seen.bin").unwrap(), b"true");
        // The outside link is not seen (checked here, where nothing else fails).
        let project = Project::new("link-exists");
        let out = outside(&project);
        symlink(out.join("target.bin"), project.content().join("in.txt")).unwrap();
        project.write("b.toy", b"gen/seen.bin=?in.txt");
        let report = run(&project);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(project.read("gen/seen.bin").unwrap(), b"false");
    }

    /// IO-15: the pass writes nothing through a folder linked out of the content folder, nor into
    /// folders it would make under one.
    #[cfg(unix)]
    #[test]
    fn generation_never_writes_through_a_folder_link_out_of_the_content() {
        use std::os::unix::fs::symlink;
        let outside = |project: &Project| {
            let dir = project.0.join("outside");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("evil.toy"), b"gen/leak.bin=secret").unwrap();
            std::fs::write(dir.join("target.bin"), b"keep").unwrap();
            dir
        };
        let run = |project: &Project| {
            let mut db = project.db();
            project
                .cooker(Toy::default())
                .generate_sources(&mut db)
                .unwrap()
        };

        // No write through a folder linked out of the content folder.
        let project = Project::new("link-dir");
        let out = outside(&project);
        symlink(&out, project.content().join("gen")).unwrap();
        project.write("a.toy", b"gen/x.bin=1");
        let report = run(&project);
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("leads out of the content folder")),
            "{:?}",
            report.errors
        );
        assert!(!out.join("x.bin").exists());
        // Nor through a deeper folder still to be made under that link.
        let project = Project::new("link-deep");
        let out = outside(&project);
        symlink(&out, project.content().join("gen")).unwrap();
        project.write("a.toy", b"gen/new/deeper/x.bin=1");
        let report = run(&project);
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(!out.join("new").exists());
    }

    /// IO-15: the pass writes nothing over a file linked from outside, nor reads it for the hand-edit
    /// check.
    #[cfg(unix)]
    #[test]
    fn generation_never_writes_over_a_file_link_out_of_the_content() {
        use std::os::unix::fs::symlink;
        let outside = |project: &Project| {
            let dir = project.0.join("outside");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("evil.toy"), b"gen/leak.bin=secret").unwrap();
            std::fs::write(dir.join("target.bin"), b"keep").unwrap();
            dir
        };
        let run = |project: &Project| {
            let mut db = project.db();
            project
                .cooker(Toy::default())
                .generate_sources(&mut db)
                .unwrap()
        };

        // No write over a file linked from outside, and its bytes are not read for the
        // hand-edit check.
        let project = Project::new("link-file");
        let out = outside(&project);
        symlink(out.join("target.bin"), project.content().join("out.bin")).unwrap();
        project.write("a.toy", b"out.bin=changed");
        let report = run(&project);
        assert!(
            report.errors.iter().any(|e| e.contains("out.bin")),
            "{:?}",
            report.errors
        );
        assert_eq!(std::fs::read(out.join("target.bin")).unwrap(), b"keep");
        assert!(report.sources.is_empty());
    }

    /// IO-15 (#741 review B1): a link planted at the name the write's temporary file once had
    /// (`<path>.tmp<pid>`) is not written through; the temporary name is now unpredictable and
    /// created new.
    #[cfg(unix)]
    #[test]
    fn generation_never_writes_through_a_link_at_a_temporary_name() {
        let project = Project::new("link-tmp");
        let victim = project.0.join("victim.txt");
        std::fs::write(&victim, b"keep").unwrap();
        std::fs::create_dir_all(project.content().join("gen")).unwrap();
        std::os::unix::fs::symlink(
            &victim,
            project
                .content()
                .join(format!("gen/x.bin.tmp{}", std::process::id())),
        )
        .unwrap();
        project.write("a.toy", b"gen/x.bin=PWNED");
        let mut db = project.db();
        let report = project
            .cooker(Toy::default())
            .generate_sources(&mut db)
            .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert_eq!(project.read("gen/x.bin").unwrap(), b"PWNED");
    }

    #[test]
    fn a_file_a_person_changed_is_not_overwritten() {
        let project = Project::new("hand");
        project.write("a.toy", b"gen/one.bin=1");
        let cooker = project.cooker(Toy::default());
        let mut db = project.db();
        cooker.generate_sources(&mut db).unwrap();
        // A person edits the file and records it.
        project.write("gen/one.bin", b"mine");
        let id = db.by_path("gen/one.bin").unwrap();
        let mut txn = db.write();
        txn.append_provenance(
            id,
            euc_asset_db::ProvenanceEntry::new(
                ContentHash::of(b"mine"),
                Origin::Human {
                    user: UserId::new("u:alice"),
                    tool: None,
                },
                "CC0-1.0",
            ),
        );
        txn.commit().unwrap();
        let report = cooker.generate_sources(&mut db).unwrap();
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(
            report.errors[0].contains("changed by hand"),
            "{:?}",
            report.errors
        );
        assert_eq!(project.read("gen/one.bin").unwrap(), b"mine");
        // An edit nobody recorded is the generator's to replace: the file is its output.
        project.write("gen/one.bin", b"1");
        project.write("a.toy", b"gen/two.bin=2");
        let report = cooker.generate_sources(&mut db).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }

    #[test]
    fn a_cook_generates_first_and_a_packaging_cook_is_refused_while_generation_fails() {
        let project = Project::new("cook");
        project.write("a.toy", b"gen/data.ron=(x: 1)");
        let cooker = project.cooker(Toy::default());
        let mut db = project.db();
        let report = cooker
            .cook(
                &mut db,
                &crate::CookTarget::editor(),
                crate::CookMode::Development,
                None,
            )
            .unwrap();
        assert_eq!(report.generated.written(), 1);
        assert!(
            report
                .sources
                .iter()
                .any(|s| s.path == "gen/data.ron" && s.error.is_none()),
            "the generated file is cooked in the same cook"
        );
        project.write("a.toy", b"gen/data.ron=FAIL");
        let dev = cooker
            .cook(
                &mut db,
                &crate::CookTarget::editor(),
                crate::CookMode::Development,
                None,
            )
            .unwrap();
        assert_eq!(dev.generated.errors.len(), 1, "a development cook goes on");
        let out = project.0.join("out");
        let refused = cooker.cook(
            &mut db,
            &crate::CookTarget::pc_client(),
            crate::CookMode::Playtest,
            Some(&out),
        );
        match refused {
            Err(AssetError::Blocked(lines)) => {
                assert!(lines[0].contains("toy failed"), "{lines:?}")
            }
            other => panic!("refused, got {other:?}"),
        }
    }
}
