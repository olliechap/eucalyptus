//! [`AssetDb`]: records, paths, edges, search and validation over a content folder.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_reflect::settings::{SettingValue, Values};

use crate::cache::{Entry, Extracted, IndexCache, OpenStats, SourceEntry, SourceHashCache, Stamp};
use crate::fuzzy::NameIndex;
use crate::graph::{DependencyGraph, EdgeKind, EdgeMask};
use crate::id::{AssetId, ContentHash, UserId};
use crate::meta::{
    check_content_path, content_write_target, meta_path_for, write_meta_under, DeclaredRef,
    MetaFile, StagedMetas, META_EXTENSION, META_FORMAT,
};
use crate::provenance::{now_unix_ms, Origin, ProvenanceEntry};
use crate::record::{metrics, types, AssetRecord, CookedEntry, ImporterMeta, MetadataMap};
use crate::search::{AssetQuery, QueryPage, Scored, TextIndex};
use crate::validate::{
    builtin_rules, cycle_members, BudgetProfile, Severity, Trigger, ValidationCtx,
    ValidationReport, ValidationResult, ValidationRule,
};
use crate::AssetDbError;

mod adopt;
mod refresh;

pub use refresh::RefreshStats;

/// How sub-asset ids are derived. `assetdb.sub_asset_id_policy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubAssetIdPolicy {
    /// `mesh/Body`: keeps ids when nodes are reordered. Unnamed or duplicate names fall back
    /// to the index.
    #[default]
    NodeName,
    /// `mesh/#3`: keeps ids when nodes are renamed.
    StableIndex,
}

impl SubAssetIdPolicy {
    /// The sub-path for the `index`th item of `kind` called `name`. `unique` says whether no
    /// other item of that kind in the file has the same name.
    pub fn sub_path(self, kind: &str, index: usize, name: &str, unique: bool) -> String {
        match self {
            SubAssetIdPolicy::NodeName if unique && !name.is_empty() => format!("{kind}/{name}"),
            _ => format!("{kind}/#{index}"),
        }
    }
}

/// The asset-database settings the code reads (`asset-database.settings.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbSettings {
    pub sub_asset_id_policy: SubAssetIdPolicy,
    /// Run the `OnSave` rules when a write transaction commits.
    pub validate_on_save: bool,
    /// What `content.duplicate` reports a duplicate source as (ADB-06).
    pub duplicate_severity: Severity,
    /// A content watcher's poll of more changes than this goes to one
    /// [`AssetDb::refresh_paths`] (ADB-12).
    pub watch_storm_paths: usize,
}

impl Default for DbSettings {
    fn default() -> Self {
        Self {
            sub_asset_id_policy: SubAssetIdPolicy::NodeName,
            validate_on_save: true,
            duplicate_severity: Severity::Warning,
            watch_storm_paths: 5_000,
        }
    }
}

impl DbSettings {
    pub const SUB_ASSET_ID_POLICY: &'static str = "assetdb.sub_asset_id_policy";
    pub const VALIDATE_ON_SAVE: &'static str = "assetdb.validate_on_save";
    pub const DUPLICATE_SEVERITY: &'static str = "assetdb.duplicate_severity";
    pub const WATCH_STORM_PATHS: &'static str = "assetdb.watch_storm_paths";
    /// The project's saved values for this module, relative to the project root.
    pub const CONFIG_PATH: &'static str = "config/asset-database.ron";

    /// The settings from saved values; anything unset keeps its default.
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        if let Some(policy) = values
            .get(Self::SUB_ASSET_ID_POLICY)
            .and_then(SettingValue::as_str)
        {
            out.sub_asset_id_policy = match policy {
                "stable_index" => SubAssetIdPolicy::StableIndex,
                _ => SubAssetIdPolicy::NodeName,
            };
        }
        if let Some(on) = values
            .get(Self::VALIDATE_ON_SAVE)
            .and_then(SettingValue::as_bool)
        {
            out.validate_on_save = on;
        }
        if let Some(severity) = values
            .get(Self::DUPLICATE_SEVERITY)
            .and_then(SettingValue::as_str)
        {
            out.duplicate_severity = match severity {
                "info" => Severity::Info,
                "error" => Severity::Error,
                _ => Severity::Warning,
            };
        }
        if let Some(paths) = values
            .get(Self::WATCH_STORM_PATHS)
            .and_then(SettingValue::as_f64)
        {
            out.watch_storm_paths = paths.max(1.0) as usize;
        }
        out
    }

    /// Reads `config/asset-database.ron` under `project_root`; defaults when it is absent.
    pub fn load(project_root: &Path) -> Result<Self, AssetDbError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|reason| AssetDbError::BadMeta {
                    path: path.display().to_string(),
                    reason,
                }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(AssetDbError::Io(format!("{}: {err}", path.display()))),
        }
    }
}

/// What [`AssetDb::refresh_source_hashes`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HashStats {
    /// Sources whose hash came from the source-hash cache.
    pub cached: usize,
    /// Sources read and hashed: new, changed, or with no usable cache.
    pub hashed: usize,
    /// Sources whose file could not be read.
    pub missing: usize,
}

/// Source records with the same bytes ([`AssetDb::duplicates`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub hash: ContentHash,
    /// Two or more, in id order; the first is kept.
    pub ids: Vec<AssetId>,
}

/// A change to the database, for the pipeline, the studio and engine tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetRecordChanged {
    Created(AssetId),
    Moved {
        id: AssetId,
        from: String,
        to: String,
    },
    MetadataChanged(AssetId),
    DependenciesChanged(AssetId),
    Deleted(AssetId),
    ValidationChanged(AssetId),
}

/// The Phase 1 validation findings, kept for callers of [`AssetDb::validate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationIssue {
    EmptyPath,
    MissingDependency { parent: AssetId, missing: AssetId },
}

/// The asset database: one record per asset, `.meta` sidecars as the source of truth, and an
/// in-memory index (paths, edges, words) rebuilt from those sidecars by [`AssetDb::open`].
///
/// [`AssetDb::new`] makes an in-memory database with no folder, which is what
/// `SourceLoader` uses: ids there come from paths ([`AssetDb::assign_path`]).
#[derive(Default)]
pub struct AssetDb {
    root: Option<PathBuf>,
    records: BTreeMap<AssetId, AssetRecord>,
    by_path: BTreeMap<String, AssetId>,
    redirects: BTreeMap<String, AssetId>,
    /// Edges the pipeline extracted from content.
    extracted: BTreeMap<AssetId, Vec<(AssetId, EdgeKind)>>,
    /// References `.meta` files declare.
    declared: BTreeMap<AssetId, Vec<DeclaredRef>>,
    graph: DependencyGraph,
    text: TextIndex,
    /// Asset names, for [`AssetDb::search_fuzzy`].
    names: NameIndex,
    pub(crate) settings: DbSettings,
    profiles: Vec<BudgetProfile>,
    /// Source records by their current bytes (ADB-06): every source with a `source_hash`.
    by_hash: BTreeMap<ContentHash, BTreeSet<AssetId>>,
    /// What is known of each source file's bytes, for saving the metadata extracted from them.
    sources: BTreeMap<AssetId, KnownSource>,
    /// Opened with [`AssetDb::open_read_only`]: no cache or `.meta` is written.
    read_only: bool,
    rules: Vec<Box<dyn ValidationRule>>,
    changes: Vec<AssetRecordChanged>,
    problems: Vec<String>,
    /// The source path each of `problems` is about, in the same order.
    problem_paths: Vec<String>,
    /// What [`AssetDb::take_reimports`] gives next.
    reimports: BTreeSet<AssetId>,
    /// The importers of records dropped because their sidecar stopped parsing.
    unparsed: BTreeMap<AssetId, ImporterMeta>,
    open_stats: OpenStats,
}

/// The bytes a source file had when it was last hashed.
#[derive(Clone, Copy, Debug)]
struct KnownSource {
    hash: ContentHash,
    /// The file's stamp while it had them, once it can be trusted ([`Stamp::settled`]).
    stamp: Option<Stamp>,
    /// The record's metadata was extracted from them.
    extracted: bool,
}

impl std::fmt::Debug for AssetDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetDb")
            .field("root", &self.root)
            .field("records", &self.records.len())
            .finish()
    }
}

/// What an open reports a sidecar that claimed another asset's id as.
const DUPLICATE_ID_RULE: &str = "ids.duplicate";
/// Folders a `.meta` scan never enters.
const SKIPPED_DIRS: [&str; 2] = ["target", "node_modules"];
/// A `.meta` scan stops after this many folder entries.
const MAX_SCAN: usize = 2_000_000;

impl AssetDb {
    /// An empty in-memory database with no folder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads every `.meta` under `content_root` and builds the index. Sidecars that have not
    /// changed since the last open come from the index cache ([`crate::CACHE_PATH`]), which is
    /// written again afterwards; [`AssetDb::open_stats`] says how many.
    ///
    /// Two sidecars that claim one id keep it for the first path in name order; the other
    /// gets a fresh id, written back to its `.meta`, and a warning. A `.meta` whose source
    /// file is missing is listed in [`AssetDb::problems`] and not indexed.
    pub fn open(content_root: &Path, settings: DbSettings) -> Result<Self, AssetDbError> {
        Self::open_with(content_root, settings, true)
    }

    /// [`AssetDb::open`] for a query that must not change the project: it writes neither the
    /// index cache nor a `.meta`. A sidecar that claims an id another already has gets a fresh
    /// id in memory only, so it can differ between opens until a writing open settles it.
    pub fn open_read_only(content_root: &Path, settings: DbSettings) -> Result<Self, AssetDbError> {
        Self::open_with(content_root, settings, false)
    }

    fn open_with(
        content_root: &Path,
        settings: DbSettings,
        write: bool,
    ) -> Result<Self, AssetDbError> {
        let mut db = Self {
            root: Some(content_root.to_path_buf()),
            settings,
            read_only: !write,
            ..Self::default()
        };
        let mut metas = Vec::new();
        collect_metas(content_root, &mut metas, &mut 0);
        metas.sort();
        let (mut cache, cache_valid) = IndexCache::load(content_root);
        let mut fresh = BTreeMap::new();
        let mut stats = OpenStats {
            cache_valid,
            ..OpenStats::default()
        };
        let mut duplicates = Vec::new();
        // The source-hash cache, read only when a source with metadata changed.
        let hashes = OnceCell::new();
        // Every sidecar's edges go in as one batch, and the cook cycles come from one full
        // pass at the end rather than upkeep per sidecar.
        db.graph.begin_batch();
        for meta_path in metas {
            let source = meta_path.with_extension("");
            let Some(rel) = relative(content_root, &source) else {
                continue;
            };
            if !source.is_file() {
                db.problem(&rel, format!("{rel}.{META_EXTENSION} has no source file"));
                continue;
            }
            let meta_rel = format!("{rel}.{META_EXTENSION}");
            let mut stamp = Stamp::of(&meta_path);
            let old = cache
                .entries
                .remove(&meta_rel)
                .and_then(|entry| Some((entry.meta()?, entry)));
            // A sidecar that changed keeps its source's metadata while its id and importer are
            // the same.
            let mut extracted = None;
            let cached = old.and_then(|(meta, mut entry)| {
                let from = (meta.id, meta.importer.clone());
                extracted = entry.extracted.take().map(|extracted| (from, extracted));
                cache.is_current(&entry, stamp).then_some((meta, entry))
            });
            let (mut meta, mut entry) = match cached {
                Some((meta, entry)) => {
                    stats.cached += 1;
                    (meta, Some(entry))
                }
                None => {
                    stats.read += 1;
                    match MetaFile::read(&meta_path) {
                        Ok(meta) => (meta, None),
                        Err(err) => {
                            db.problem(&rel, err.to_string());
                            continue;
                        }
                    }
                }
            };
            if let Some(existing) = db.records.get(&meta.id) {
                let first = existing.source_path.clone().unwrap_or_default();
                duplicates.push((meta.id, first, rel.clone()));
                meta.id = AssetId::new_v7();
                entry = None;
                if write {
                    write_meta_under(&meta, content_root, &meta_path)?;
                    stamp = Stamp::of(&meta_path);
                }
            }
            let extracted = extracted
                .filter(|((id, importer), _)| *id == meta.id && *importer == meta.importer)
                .and_then(|(_, extracted)| {
                    let metadata = extracted.metadata()?;
                    Some((metadata, vouch(extracted, content_root, &rel, &hashes)?))
                });
            let entry = entry.or_else(|| Entry::new(stamp?, &meta));
            if let Some(mut entry) = entry.filter(|_| write) {
                entry.extracted = extracted.as_ref().map(|(_, extracted)| extracted.clone());
                fresh.insert(meta_rel, entry);
            }
            db.insert_from_meta(&rel, meta, extracted);
        }
        db.graph.end_batch_full();
        if write {
            IndexCache::save(content_root, &fresh);
        }
        db.open_stats = stats;
        for (old, first, second) in duplicates {
            db.report_duplicate(old, &first, &second);
        }
        db.changes.clear();
        Ok(db)
    }

    /// The record a sidecar at `rel` makes; its declared references go in `declared`.
    fn record_from_meta(rel: &str, meta: MetaFile) -> AssetRecord {
        AssetRecord {
            id: meta.id,
            type_id: meta.type_id,
            name: file_name(rel),
            source_path: Some(rel.to_string()),
            tags: meta.tags,
            description: meta.description,
            budget: meta.budget,
            importer: Some(meta.importer),
            provenance: crate::provenance::Provenance {
                entries: meta.provenance,
            },
            ..AssetRecord::default()
        }
    }

    fn insert_from_meta(
        &mut self,
        rel: &str,
        mut meta: MetaFile,
        extracted: Option<(MetadataMap, Extracted)>,
    ) {
        let references = std::mem::take(&mut meta.references);
        let mut record = Self::record_from_meta(rel, meta);
        if let Some((metadata, from)) = extracted {
            record.metadata = metadata;
            self.sources.insert(
                record.id,
                KnownSource {
                    hash: from.source_hash,
                    stamp: from.source,
                    extracted: true,
                },
            );
        }
        if !references.is_empty() {
            self.declared.insert(record.id, references);
        }
        let id = record.id;
        self.by_path.insert(rel.to_string(), id);
        self.records.insert(id, record);
        self.rebuild_edges(id);
        self.refresh(id);
        self.changes.push(AssetRecordChanged::Created(id));
    }

    fn problem(&mut self, rel: &str, problem: String) {
        self.problems.push(problem);
        self.problem_paths.push(rel.to_string());
    }

    /// Drops the problems about the source paths `about` picks.
    fn forget_problems(&mut self, about: impl Fn(&str) -> bool) {
        let mut paths = self.problem_paths.iter();
        self.problems
            .retain(|_| !paths.next().is_some_and(|rel| about(rel)));
        self.problem_paths.retain(|rel| !about(rel));
    }

    /// Lists that `second` claimed the id `old`, which `first` keeps, and got a fresh one.
    fn report_duplicate(&mut self, old: AssetId, first: &str, second: &str) {
        let Some(id) = self.by_path.get(second).copied() else {
            return;
        };
        self.problem(
            second,
            format!("{second} claimed id {old} that {first} already has; it now has {id}"),
        );
        if let Some(record) = self.records.get_mut(&id) {
            record.validation.push(ValidationResult::new(
                id,
                DUPLICATE_ID_RULE,
                Severity::Warning,
                format!("this file claimed {old}, which {first} has; it was given a new id"),
            ));
        }
    }

    /// How the last [`AssetDb::open`] used the index cache.
    pub fn open_stats(&self) -> OpenStats {
        self.open_stats
    }

    /// The content folder `.meta` paths are relative to, when there is one.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn settings(&self) -> DbSettings {
        self.settings
    }

    /// Problems found while opening: unreadable or orphaned `.meta` files, duplicate ids.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    pub fn get(&self, id: AssetId) -> Option<&AssetRecord> {
        self.records.get(&id)
    }

    pub fn records(&self) -> impl Iterator<Item = &AssetRecord> {
        self.records.values()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn graph(&self) -> &DependencyGraph {
        &self.graph
    }

    /// The id at `path`, following path redirects left by moves.
    pub fn by_path(&self, path: &str) -> Option<AssetId> {
        self.by_path
            .get(path)
            .or_else(|| self.redirects.get(path))
            .copied()
    }

    /// The source path, or `parent#sub/path` for a sub-asset, or the id.
    pub fn display_path(&self, id: AssetId) -> String {
        match self.records.get(&id) {
            Some(record) => {
                let parent = record
                    .parent
                    .and_then(|parent| self.records.get(&parent))
                    .and_then(|parent| parent.source_path.as_deref());
                record.display_path(parent)
            }
            None => id.to_string(),
        }
    }

    /// Sub-assets of `parent`, sorted by sub-path.
    pub fn children(&self, parent: AssetId) -> Vec<AssetId> {
        let mut out: Vec<(&str, AssetId)> = self
            .records
            .values()
            .filter(|record| record.parent == Some(parent))
            .map(|record| (record.sub_path.as_deref().unwrap_or(""), record.id))
            .collect();
        out.sort();
        out.into_iter().map(|(_, id)| id).collect()
    }

    pub fn budget_profiles(&self) -> &[BudgetProfile] {
        &self.profiles
    }

    pub fn set_budget_profiles(&mut self, profiles: Vec<BudgetProfile>) {
        self.profiles = profiles;
    }

    /// Adds a rule that runs with the built-in ones.
    pub fn register_rule(&mut self, rule: Box<dyn ValidationRule>) {
        self.rules.push(rule);
    }

    /// Takes the changes since the last call.
    pub fn take_changes(&mut self) -> Vec<AssetRecordChanged> {
        std::mem::take(&mut self.changes)
    }

    // ---------- Phase 1 API (in-memory, path ids) ----------

    /// The id for `path`: the one its record has, or a new id derived from the path.
    pub fn assign_path(&mut self, path: &str) -> AssetId {
        if let Some(id) = self.by_path.get(path) {
            return *id;
        }
        let id = AssetId::from_path(path);
        self.records.entry(id).or_insert_with(|| AssetRecord {
            id,
            type_id: types::FILE.to_string(),
            name: file_name(path),
            source_path: Some(path.to_string()),
            ..AssetRecord::default()
        });
        self.by_path.insert(path.to_string(), id);
        self.refresh(id);
        self.changes.push(AssetRecordChanged::Created(id));
        id
    }

    /// The id at `path` if it has been assigned or indexed.
    pub fn lookup_path(&self, path: &str) -> Option<AssetId> {
        self.by_path(path)
    }

    /// Replaces `id`'s extracted dependencies with hard edges.
    pub fn set_dependencies(&mut self, id: AssetId, dependencies: Vec<AssetId>) {
        let edges: Vec<(AssetId, EdgeKind)> = dependencies
            .into_iter()
            .map(|dep| (dep, EdgeKind::Hard))
            .collect();
        self.set_edges(id, &edges);
    }

    /// Every dependency of `id`, of any kind, sorted.
    pub fn dependencies(&self, id: AssetId) -> Vec<AssetId> {
        self.graph.dependencies(id, EdgeMask::ALL)
    }

    /// Paths that contain `query`, sorted.
    pub fn search(&self, query: &str) -> Vec<String> {
        self.by_path
            .keys()
            .filter(|path| path.contains(query))
            .cloned()
            .collect()
    }

    /// Empty paths, and dependencies that are not in the database.
    pub fn validate(&self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        if self.by_path.keys().any(String::is_empty) {
            issues.push(ValidationIssue::EmptyPath);
        }
        for (parent, missing, _) in self.graph.dangling(|id| self.records.contains_key(&id)) {
            issues.push(ValidationIssue::MissingDependency { parent, missing });
        }
        issues
    }

    // ---------- Index-only updates (derived data, never in .meta) ----------

    /// Replaces the edges the pipeline extracted from `id`'s content.
    pub fn set_edges(&mut self, id: AssetId, edges: &[(AssetId, EdgeKind)]) {
        let mut edges = edges.to_vec();
        edges.sort();
        edges.dedup();
        if self.extracted.get(&id) == Some(&edges) {
            return;
        }
        if edges.is_empty() {
            self.extracted.remove(&id);
        } else {
            self.extracted.insert(id, edges);
        }
        self.rebuild_edges(id);
        self.changes
            .push(AssetRecordChanged::DependenciesChanged(id));
    }

    fn rebuild_edges(&mut self, id: AssetId) {
        let mut all: Vec<(AssetId, EdgeKind)> =
            self.extracted.get(&id).cloned().unwrap_or_default();
        if let Some(declared) = self.declared.get(&id) {
            all.extend(declared.iter().map(|r| (r.id, r.kind)));
        }
        self.graph.set_edges(id, &all);
    }

    /// Records the hash of `id`'s source bytes. Metadata extracted from other bytes goes
    /// (ADB-15).
    pub fn set_source_hash(&mut self, id: AssetId, hash: ContentHash) {
        self.set_known_source(id, hash, None);
    }

    /// Reads `file`, the source of `id`, and records the hash of its bytes, as
    /// [`Self::set_source_hash`] does, and the file's size and time with it, so a later open
    /// can tell that the source has not changed without reading it.
    pub fn hash_source_file(&mut self, id: AssetId, file: &Path) -> std::io::Result<ContentHash> {
        let stamp = Stamp::of(file).and_then(Stamp::settled);
        let hash = ContentHash::of(&std::fs::read(file)?);
        self.set_known_source(id, hash, stamp);
        Ok(hash)
    }

    fn set_known_source(&mut self, id: AssetId, hash: ContentHash, stamp: Option<Stamp>) {
        let known = self.sources.get(&id).copied();
        let same = known.filter(|known| known.hash == hash);
        if self.records.contains_key(&id) {
            self.sources.insert(
                id,
                KnownSource {
                    hash,
                    stamp: stamp.or(same.and_then(|known| known.stamp)),
                    extracted: same.is_some_and(|known| known.extracted),
                },
            );
        }
        if same.is_none() && known.is_some_and(|known| known.extracted) {
            self.drop_metadata(id);
        }
        if let Some(record) = self.records.get_mut(&id) {
            let old = record.source_hash.replace(hash);
            let source = record.parent.is_none();
            if let Some(old) = old {
                self.unindex_hash(old, id);
            }
            if source {
                self.by_hash.entry(hash).or_default().insert(id);
            }
        }
    }

    /// Drops extracted metadata that no longer describes its source.
    fn drop_metadata(&mut self, id: AssetId) {
        if let Some(known) = self.sources.get_mut(&id) {
            known.extracted = false;
        }
        if let Some(record) = self.records.get_mut(&id) {
            record.metadata.clear();
            self.refresh(id);
            self.changes.push(AssetRecordChanged::MetadataChanged(id));
        }
    }

    /// `id`'s metadata as the index cache keeps it, when the bytes it came from are known.
    fn extracted_for_cache(&self, id: AssetId) -> Option<Extracted> {
        let known = self.sources.get(&id).filter(|known| known.extracted)?;
        Extracted::new(known.hash, known.stamp, &self.records.get(&id)?.metadata)
    }

    fn clear_source_hash(&mut self, id: AssetId) {
        if let Some(old) = self
            .records
            .get_mut(&id)
            .and_then(|record| record.source_hash.take())
        {
            self.unindex_hash(old, id);
        }
    }

    fn unindex_hash(&mut self, hash: ContentHash, id: AssetId) {
        if let Some(ids) = self.by_hash.get_mut(&hash) {
            ids.remove(&id);
            if ids.is_empty() {
                self.by_hash.remove(&hash);
            }
        }
    }

    /// Sets every source record's `source_hash` from its file (ADB-06). A file whose size and
    /// modification time match the source-hash cache ([`crate::SOURCE_HASH_CACHE_PATH`]) and
    /// that last changed before the cache was written is not read again; the rest are read
    /// and hashed, and the cache is written afresh (not by a read-only open). A source whose
    /// file is gone keeps no hash. A database without a folder does nothing.
    pub fn refresh_source_hashes(&mut self) -> HashStats {
        let Some(root) = self.root.clone() else {
            return HashStats::default();
        };
        let cache = SourceHashCache::load(&root);
        let mut fresh = BTreeMap::new();
        let mut stats = HashStats::default();
        let sources: Vec<(AssetId, String)> = self
            .by_path
            .iter()
            .filter(|(_, id)| self.records[*id].parent.is_none())
            .map(|(path, id)| (*id, path.clone()))
            .collect();
        for (id, rel) in sources {
            let file = root.join(&rel);
            let stamp = Stamp::of(&file);
            let settled = stamp.and_then(Stamp::settled);
            let cached = stamp.and_then(|s| cache.get(&rel, s));
            let hash = match cached {
                Some(hash) => {
                    stats.cached += 1;
                    Some(hash)
                }
                None => match std::fs::read(&file) {
                    Ok(bytes) => {
                        stats.hashed += 1;
                        Some(ContentHash::of(&bytes))
                    }
                    Err(_) => None,
                },
            };
            match hash {
                Some(hash) => {
                    self.set_known_source(id, hash, settled);
                    if let Some(stamp) = stamp {
                        fresh.insert(rel, SourceEntry { stamp, hash });
                    }
                }
                None => {
                    stats.missing += 1;
                    self.clear_source_hash(id);
                }
            }
        }
        if !self.read_only {
            SourceHashCache::save(&root, &fresh);
        }
        stats
    }

    /// Source records whose current bytes are the same (ADB-06), by `source_hash`: each group
    /// holds two or more ids in id order, so the first is the oldest for UUIDv7 ids and is
    /// the one [`crate::DuplicateContent`] keeps. Groups are sorted by their first source path.
    /// Empty files are not counted. Call [`AssetDb::refresh_source_hashes`] first for a
    /// folder the pipeline has not scanned.
    pub fn duplicates(&self) -> Vec<DuplicateGroup> {
        let empty = ContentHash::of(&[]);
        let mut groups: Vec<DuplicateGroup> = self
            .by_hash
            .iter()
            .filter(|(hash, ids)| ids.len() > 1 && **hash != empty)
            .map(|(hash, ids)| DuplicateGroup {
                hash: *hash,
                ids: ids.iter().copied().collect(),
            })
            .collect();
        groups.sort_by_cached_key(|g| self.display_path(g.ids[0]));
        groups
    }

    /// Other source records with the same current bytes as `id`, in id order.
    pub fn same_bytes(&self, id: AssetId) -> Vec<AssetId> {
        let Some(hash) = self.records.get(&id).and_then(|r| r.source_hash) else {
            return Vec::new();
        };
        if hash == ContentHash::of(&[]) {
            return Vec::new();
        }
        self.by_hash
            .get(&hash)
            .map(|ids| ids.iter().copied().filter(|other| *other != id).collect())
            .unwrap_or_default()
    }

    /// Replaces the extracted metadata (triangle counts, sizes, durations). For a source, it
    /// counts as extracted from the bytes the last [`Self::set_source_hash`] recorded, and
    /// [`Self::save_index`] saves it with that hash.
    pub fn set_metadata(&mut self, id: AssetId, metadata: MetadataMap) {
        if let Some(known) = self.sources.get_mut(&id) {
            known.extracted = true;
        }
        if let Some(record) = self.records.get_mut(&id)
            && record.metadata != metadata
        {
            record.metadata = metadata;
            self.refresh(id);
            self.changes.push(AssetRecordChanged::MetadataChanged(id));
        }
    }

    /// Writes the index cache ([`crate::CACHE_PATH`]) again, with every sidecar as it is now
    /// and the metadata the pipeline extracted, so the next open has both (ADB-15). A cook
    /// calls it when it is done. Nothing is written when the cache already says all of it, by
    /// a read-only database, or without a folder.
    pub fn save_index(&self) {
        let Some(root) = self.root.as_deref().filter(|_| !self.read_only) else {
            return;
        };
        let (mut cache, _) = IndexCache::load(root);
        cache.keep_settled();
        let mut fresh = BTreeMap::new();
        for record in self.records.values() {
            let (Some(rel), Some(_)) = (&record.source_path, &record.importer) else {
                continue;
            };
            let meta_rel = format!("{rel}.{META_EXTENSION}");
            let path = root.join(&meta_rel);
            let stamp = Stamp::of(&path);
            let cached = cache.entries.get(&meta_rel);
            let entry = match cached.filter(|entry| Some(entry.stamp) == stamp) {
                Some(entry) => Some(entry.clone()),
                None => MetaFile::read(&path)
                    .ok()
                    .filter(|meta| meta.id == record.id)
                    .and_then(|meta| Entry::new(stamp?, &meta)),
            };
            if let Some(mut entry) = entry {
                entry.extracted = self.extracted_for_cache(record.id);
                fresh.insert(meta_rel, entry);
            }
        }
        if fresh != cache.entries {
            IndexCache::save(root, &fresh);
        }
    }

    /// Records the cooked output for one target, replacing the previous one.
    pub fn set_cooked(&mut self, id: AssetId, entry: CookedEntry) {
        if let Some(record) = self.records.get_mut(&id) {
            record.cooked.retain(|old| old.target != entry.target);
            record.cooked.push(entry);
            record.cooked.sort_by_key(|entry| entry.target);
        }
    }

    /// Creates or updates the sub-asset at `sub_path` of `parent` and returns its id.
    pub fn upsert_sub_asset(
        &mut self,
        parent: AssetId,
        sub_path: &str,
        type_id: &str,
        name: &str,
    ) -> AssetId {
        let id = AssetId::derive(parent, sub_path);
        let created = !self.records.contains_key(&id);
        let record = self.records.entry(id).or_insert_with(|| AssetRecord {
            id,
            ..AssetRecord::default()
        });
        record.parent = Some(parent);
        record.sub_path = Some(sub_path.to_string());
        record.type_id = type_id.to_string();
        record.name = name.to_string();
        self.refresh(id);
        if created {
            self.changes.push(AssetRecordChanged::Created(id));
        }
        id
    }

    /// Drops sub-assets of `parent` that are not in `keep` (a re-import removed them).
    pub fn retain_sub_assets(&mut self, parent: AssetId, keep: &BTreeSet<AssetId>) {
        let gone: Vec<AssetId> = self
            .children(parent)
            .into_iter()
            .filter(|id| !keep.contains(id))
            .collect();
        for id in gone {
            self.remove_record(id);
        }
    }

    /// The sub-path for an item of a source file under this database's id policy.
    pub fn sub_path(&self, kind: &str, index: usize, name: &str, unique: bool) -> String {
        self.settings
            .sub_asset_id_policy
            .sub_path(kind, index, name, unique)
    }

    fn remove_record(&mut self, id: AssetId) {
        if let Some(record) = self.records.remove(&id) {
            if let Some(hash) = record.source_hash {
                self.unindex_hash(hash, id);
            }
            if let Some(path) = record.source_path {
                self.by_path.remove(&path);
            }
            self.sources.remove(&id);
            self.reimports.remove(&id);
            self.extracted.remove(&id);
            self.declared.remove(&id);
            self.graph.remove(id);
            self.text.remove(id);
            self.names.remove(id);
            self.changes.push(AssetRecordChanged::Deleted(id));
        }
    }

    /// Re-indexes the words of one record.
    fn refresh(&mut self, id: AssetId) {
        let Some(record) = self.records.get(&id) else {
            return;
        };
        let mut text = format!(
            "{} {} {}",
            record.name,
            self.display_path(id),
            record.type_id
        );
        for tag in &record.tags {
            text.push(' ');
            text.push_str(tag);
        }
        if let Some(description) = &record.description {
            text.push(' ');
            text.push_str(description);
        }
        for word in metadata_words(&record.metadata) {
            text.push(' ');
            text.push_str(&word);
        }
        self.names.set(id, &record.name);
        self.text.set(id, &text);
    }

    // ---------- Queries ----------

    /// Assets matching every filter in `q`, sorted by display path.
    pub fn query(&self, q: &AssetQuery) -> QueryPage {
        let mut hits: Vec<(String, AssetId)> = self
            .records
            .values()
            .filter(|record| self.matches(record, q))
            .map(|record| (self.display_path(record.id), record.id))
            .collect();
        hits.sort();
        let total = hits.len();
        let limit = if q.limit == 0 { usize::MAX } else { q.limit };
        let items: Vec<AssetId> = hits
            .into_iter()
            .skip(q.offset)
            .take(limit)
            .map(|(_, id)| id)
            .collect();
        let end = q.offset.saturating_add(items.len());
        QueryPage {
            items,
            total,
            next_offset: (end < total).then_some(end),
        }
    }

    fn matches(&self, record: &AssetRecord, q: &AssetQuery) -> bool {
        if !q.types.is_empty() && !q.types.contains(&record.type_id) {
            return false;
        }
        if !q.tags_all.iter().all(|tag| record.tags.contains(tag)) {
            return false;
        }
        if !q.tags_any.is_empty() && !q.tags_any.iter().any(|tag| record.tags.contains(tag)) {
            return false;
        }
        let path = self.display_path(record.id);
        if let Some(prefix) = &q.path_prefix
            && !path.starts_with(prefix.as_str())
        {
            return false;
        }
        if let Some(needle) = &q.name_contains {
            let needle = needle.to_lowercase();
            if !record.name.to_lowercase().contains(&needle)
                && !path.to_lowercase().contains(&needle)
            {
                return false;
            }
        }
        if let Some(origin) = q.origin {
            let source = record
                .parent
                .and_then(|parent| self.records.get(&parent))
                .unwrap_or(record);
            if source.provenance.latest().map(|entry| entry.origin.kind()) != Some(origin) {
                return false;
            }
        }
        if let Some(severity) = q.validation
            && !record
                .validation
                .iter()
                .any(|result| result.severity >= severity)
        {
            return false;
        }
        if let Some(target) = q.references
            && !self
                .graph
                .dependencies(record.id, EdgeMask::ALL)
                .contains(&target)
        {
            return false;
        }
        if let Some(source) = q.referenced_by
            && !self
                .graph
                .dependencies(source, EdgeMask::ALL)
                .contains(&record.id)
        {
            return false;
        }
        true
    }

    /// Full-text search over names, paths, types, tags, descriptions and extracted metadata
    /// (texture sizes, counts and lengths), filtered by `filter`.
    pub fn search_text(&self, text: &str, filter: &AssetQuery, k: usize) -> Vec<Scored> {
        self.text.search(text, k, |id| {
            self.records
                .get(&id)
                .is_some_and(|record| self.matches(record, filter))
        })
    }

    /// The `k` assets whose names are nearest `text`, best first, filtered by `filter`: the
    /// command palette's search. It forgives typos, missing separators and word order, which
    /// [`AssetDb::search_text`] does not; a score is at most 1, for the same name.
    pub fn search_fuzzy(&self, text: &str, filter: &AssetQuery, k: usize) -> Vec<Scored> {
        self.names
            .search(text)
            .filter(|hit| {
                self.records
                    .get(&hit.id)
                    .is_some_and(|record| self.matches(record, filter))
            })
            .take(k)
            .collect()
    }

    // ---------- Validation ----------

    /// Runs every rule for `trigger` over `ids` (or every asset), stores the results on the
    /// records, and returns them sorted.
    pub fn validate_assets(
        &mut self,
        trigger: Trigger,
        ids: Option<&[AssetId]>,
    ) -> ValidationReport {
        let report = self.check(trigger, ids);
        let checked: Vec<AssetId> = match ids {
            Some(ids) => ids.to_vec(),
            None => self.records.keys().copied().collect(),
        };
        for id in checked {
            if let Some(record) = self.records.get_mut(&id) {
                let next: Vec<ValidationResult> = report.for_asset(id).cloned().collect();
                if record.validation != next {
                    record.validation = next;
                    self.changes.push(AssetRecordChanged::ValidationChanged(id));
                }
            }
        }
        report
    }

    /// Runs the rules without storing results.
    pub fn check(&self, trigger: Trigger, ids: Option<&[AssetId]>) -> ValidationReport {
        let ctx = ValidationCtx {
            db: self,
            trigger,
            on_cycle: cycle_members(self),
        };
        let builtins = builtin_rules();
        let rules: Vec<&dyn ValidationRule> = builtins
            .iter()
            .map(|rule| rule.as_ref())
            .chain(self.rules.iter().map(|rule| rule.as_ref()))
            .filter(|rule| rule.triggers().contains(trigger))
            .collect();
        let records: Vec<&AssetRecord> = match ids {
            Some(ids) => ids.iter().filter_map(|id| self.records.get(id)).collect(),
            None => self.records.values().collect(),
        };
        let mut results = Vec::new();
        for record in records {
            for rule in &rules {
                let types = rule.applies_to();
                if !types.is_empty() && !types.contains(&record.type_id.as_str()) {
                    continue;
                }
                results.extend(rule.check(&ctx, record));
            }
        }
        results.sort();
        ValidationReport {
            trigger: Some(trigger),
            results,
        }
    }

    // ---------- Writes ----------

    /// Starts a write transaction. Nothing changes until [`WriteTxn::commit`].
    pub fn write(&mut self) -> WriteTxn<'_> {
        WriteTxn {
            db: self,
            ops: Vec::new(),
        }
    }

    /// The id of the source at `path`, creating its record and `.meta` when it has none. A
    /// `.meta` the database has not read is taken in with its id, or refused with
    /// [`AssetDbError::SidecarUnread`] when it cannot be read; it is never written over.
    pub fn ensure_source(
        &mut self,
        path: &str,
        type_id: &str,
        importer: ImporterMeta,
    ) -> Result<AssetId, AssetDbError> {
        if let Some(id) = self.by_path.get(path).copied() {
            let record = &self.records[&id];
            if record.importer.is_some() {
                return Ok(id);
            }
        }
        if let Some(id) = self.adopt_sidecar(path)? {
            return Ok(id);
        }
        let mut txn = self.write();
        let id = txn.create(NewAsset {
            path: path.to_string(),
            type_id: type_id.to_string(),
            importer,
            ..NewAsset::default()
        });
        txn.commit()?;
        Ok(id)
    }

    /// Records who wrote the bytes `produced` of the source at `asset.path`: creates its
    /// record and `.meta` with that provenance entry when it has none, else appends the entry.
    /// Bytes the record already has an entry for add nothing. Returns the id and whether an
    /// entry was added. A `.meta` the database has not read, or that was edited since, is taken
    /// in first, and refused as [`AssetDb::ensure_source`] does. Approval stays a person's action
    /// ([`WriteTxn::approve`]); this never sets it.
    pub fn record_write(
        &mut self,
        asset: NewAsset,
        produced: ContentHash,
        origin: Origin,
        licence: &str,
    ) -> Result<(AssetId, bool), AssetDbError> {
        let entry = ProvenanceEntry::new(produced, origin, licence);
        let path = std::slice::from_ref(&asset.path);
        if let Some(err) = self.adopt_sidecars(path).remove(&asset.path) {
            return Err(err);
        }
        let existing = self.by_path.get(&asset.path).copied();
        let mut txn = self.write();
        let id = match existing {
            Some(id) => {
                if txn.db.records[&id].provenance.for_hash(produced).is_some() {
                    return Ok((id, false));
                }
                txn.append_provenance(id, entry);
                id
            }
            None => txn.create(NewAsset {
                provenance: vec![entry],
                ..asset
            }),
        };
        txn.commit()?;
        Ok((id, true))
    }

    fn meta_file(&self, record: &AssetRecord) -> MetaFile {
        MetaFile {
            format: META_FORMAT,
            id: record.id,
            type_id: record.type_id.clone(),
            importer: record.importer.clone().unwrap_or_default(),
            tags: record.tags.clone(),
            description: record.description.clone(),
            budget: record.budget.clone(),
            references: self.declared.get(&record.id).cloned().unwrap_or_default(),
            provenance: record.provenance.entries.clone(),
        }
    }
}

/// What [`WriteTxn::create`] needs.
#[derive(Clone, Debug, Default)]
pub struct NewAsset {
    /// Content-relative path of the source file.
    pub path: String,
    pub type_id: String,
    pub importer: ImporterMeta,
    pub tags: Vec<String>,
    pub description: Option<String>,
    pub budget: Option<String>,
    pub provenance: Vec<ProvenanceEntry>,
}

#[derive(Clone)]
enum Op {
    Create(AssetId, NewAsset),
    /// A create at a path whose sidecar the database had not read.
    Adopt(AssetId, NewAsset),
    /// A create at a path whose sidecar cannot be read.
    Refuse(AssetId, AssetDbError),
    Move(AssetId, String),
    SetTags(AssetId, Vec<String>),
    SetDescription(AssetId, Option<String>),
    SetBudget(AssetId, Option<String>),
    SetReferences(AssetId, Vec<DeclaredRef>),
    AppendProvenance(AssetId, ProvenanceEntry),
    Approve(AssetId, ContentHash, UserId),
    Delete(AssetId, DeletePolicy),
}

impl Op {
    fn id(&self) -> AssetId {
        match self {
            Op::Create(id, _)
            | Op::Adopt(id, _)
            | Op::Refuse(id, _)
            | Op::Move(id, _)
            | Op::SetTags(id, _)
            | Op::SetDescription(id, _)
            | Op::SetBudget(id, _)
            | Op::SetReferences(id, _)
            | Op::AppendProvenance(id, _)
            | Op::Approve(id, _, _)
            | Op::Delete(id, _) => *id,
        }
    }
}

/// What [`WriteTxn::delete`] does when other assets still reference the asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletePolicy {
    Forbid,
    Force,
}

/// What a commit changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitInfo {
    pub changed: Vec<AssetId>,
    /// `.meta` files written.
    pub metas_written: usize,
    /// `OnSave` results, when `assetdb.validate_on_save` is on.
    pub on_save: Option<ValidationReport>,
}

/// How often a commit starts over because a `.meta` was edited while it wrote its files.
const COMMIT_TRIES: u32 = 4;

/// A batch of `.meta` changes. Every op is checked before any file is written.
pub struct WriteTxn<'a> {
    db: &'a mut AssetDb,
    ops: Vec<Op>,
}

impl WriteTxn<'_> {
    /// Adds a new source asset with a fresh UUIDv7 id and returns that id.
    ///
    /// When the path has a `.meta` the database has not read, that is taken in at once and its
    /// id returned. The commit then adds `desc`'s tags and provenance to it, and `desc`'s
    /// description and budget where it has none; its type, importer and references stay. When
    /// the `.meta` cannot be read, the commit refuses with [`AssetDbError::SidecarUnread`].
    pub fn create(&mut self, desc: NewAsset) -> AssetId {
        match self.db.adopt_sidecar(&desc.path) {
            Ok(None) => {}
            Ok(Some(id)) => {
                self.ops.push(Op::Adopt(id, desc));
                return id;
            }
            Err(err) => {
                let id = AssetId::new_v7();
                self.ops.push(Op::Refuse(id, err));
                return id;
            }
        }
        let id = AssetId::new_v7();
        self.ops.push(Op::Create(id, desc));
        id
    }

    /// Moves the source file and its `.meta` to `new_path`. The id stays; the old path
    /// redirects to it.
    pub fn move_to(&mut self, id: AssetId, new_path: &str) {
        self.ops.push(Op::Move(id, new_path.to_string()));
    }

    pub fn set_tags(&mut self, id: AssetId, tags: &[String]) {
        self.ops.push(Op::SetTags(id, tags.to_vec()));
    }

    pub fn set_description(&mut self, id: AssetId, description: Option<String>) {
        self.ops.push(Op::SetDescription(id, description));
    }

    /// Names the budget profile the asset is checked against.
    pub fn set_budget(&mut self, id: AssetId, profile: Option<String>) {
        self.ops.push(Op::SetBudget(id, profile));
    }

    /// Replaces the references the `.meta` declares by hand.
    pub fn set_references(&mut self, id: AssetId, refs: &[DeclaredRef]) {
        self.ops.push(Op::SetReferences(id, refs.to_vec()));
    }

    /// Appends a provenance entry. Entries are never edited or removed.
    pub fn append_provenance(&mut self, id: AssetId, entry: ProvenanceEntry) {
        self.ops.push(Op::AppendProvenance(id, entry));
    }

    /// Records that a person approved the generated or third-party bytes `produced` of `id`.
    ///
    /// The task board calls this when a person marks the asset's review task done; that is
    /// the one approval record (agent-orchestration). It fills the approval of the matching
    /// generated or third-party entry once and refuses to change an existing approval.
    pub fn approve(&mut self, id: AssetId, produced: ContentHash, approver: UserId) {
        self.ops.push(Op::Approve(id, produced, approver));
    }

    pub fn delete(&mut self, id: AssetId, policy: DeletePolicy) {
        self.ops.push(Op::Delete(id, policy));
    }

    /// Checks every op, writes the `.meta` files, then updates the index.
    ///
    /// A `.meta` edited outside since the database read it is taken in first and the ops apply
    /// on top, so the edit is kept (ADB-17). When one cannot be read, or now names another
    /// asset, nothing is written and the error is [`AssetDbError::SidecarUnread`]. The files
    /// are compared at the start and once more when the new ones are written in full beside their
    /// places: an edit made in between is taken in and the commit starts again, up to four times,
    /// after which it is an error and nothing has changed (ADB-18). What is left is an edit made
    /// during the renames themselves, which is not seen.
    pub fn commit(self) -> Result<CommitInfo, AssetDbError> {
        self.commit_with(&mut || {})
    }

    /// [`WriteTxn::commit`], with `written` called each time the temporary files are written and
    /// nothing has been compared again yet: tests edit a sidecar there.
    pub(crate) fn commit_with(self, written: &mut dyn FnMut()) -> Result<CommitInfo, AssetDbError> {
        let WriteTxn { db, ops } = self;
        for _ in 1..COMMIT_TRIES {
            if let Some(info) = Self::try_commit(db, ops.clone(), written)? {
                return Ok(info);
            }
        }
        Self::try_commit(db, ops, written)?.ok_or_else(|| {
            AssetDbError::Io(format!(
                "a .meta was edited during each of {COMMIT_TRIES} tries to commit; nothing was written"
            ))
        })
    }

    /// One try. `None`, with nothing changed on disk or in the index, when a `.meta` it would
    /// replace or remove was edited while it wrote its temporary files.
    fn try_commit(
        db: &mut AssetDb,
        ops: Vec<Op>,
        written: &mut dyn FnMut(),
    ) -> Result<Option<CommitInfo>, AssetDbError> {
        // Stage changed records so a failing op leaves the database as it was.
        let mut staged: BTreeMap<AssetId, Option<AssetRecord>> = BTreeMap::new();
        let mut staged_refs: BTreeMap<AssetId, Vec<DeclaredRef>> = BTreeMap::new();
        let mut moves: Vec<(AssetId, String, String)> = Vec::new();
        let mut created: BTreeSet<AssetId> = BTreeSet::new();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        // Every path the commit would create or move to is a plain content path, checked before
        // anything is staged or touched (#751 review B1).
        for op in &ops {
            if let Op::Create(_, NewAsset { path, .. }) | Op::Move(_, path) = op {
                check_content_path(path)?;
                // A move does not take another asset's sidecar in, and a create did if there
                // was one then.
                if db.has_unread_sidecar(path) {
                    return Err(adopt::unread(
                        path,
                        "the path already has a .meta of its own".to_string(),
                    ));
                }
            }
            if let Op::Refuse(_, err) = op {
                return Err(err.clone());
            }
        }
        let ids: BTreeSet<AssetId> = ops.iter().map(Op::id).collect();
        db.take_edits(&ids)?;
        for op in ops {
            let id = op.id();
            if let Op::Create(_, desc) = &op {
                let existing = db.by_path.get(&desc.path).copied();
                if existing.is_some_and(|old| db.records[&old].importer.is_some())
                    || taken.contains(&desc.path)
                {
                    return Err(AssetDbError::PathTaken(desc.path.clone()));
                }
                if desc.path.is_empty() {
                    return Err(AssetDbError::PathTaken(String::new()));
                }
                taken.insert(desc.path.clone());
                // As the `.meta` has them, so the record and its file say the same.
                let mut tags = desc.tags.clone();
                tags.sort();
                tags.dedup();
                let record = AssetRecord {
                    id,
                    type_id: desc.type_id.clone(),
                    name: file_name(&desc.path),
                    source_path: Some(desc.path.clone()),
                    tags,
                    description: desc.description.clone(),
                    budget: desc.budget.clone(),
                    importer: Some(desc.importer.clone()),
                    provenance: crate::provenance::Provenance {
                        entries: desc.provenance.clone(),
                    },
                    ..AssetRecord::default()
                };
                staged.insert(id, Some(record));
                created.insert(id);
                continue;
            }
            let current = match staged.get(&id) {
                Some(Some(record)) => record.clone(),
                Some(None) => return Err(AssetDbError::NotFound(id)),
                None => db
                    .records
                    .get(&id)
                    .cloned()
                    .ok_or(AssetDbError::NotFound(id))?,
            };
            if current.parent.is_some() {
                return Err(AssetDbError::SubAsset(id));
            }
            let mut record = current;
            match op {
                Op::Create(..) | Op::Refuse(..) => {}
                Op::Adopt(_, desc) => {
                    record.tags.extend(desc.tags);
                    record.tags.sort();
                    record.tags.dedup();
                    record.description = record.description.or(desc.description);
                    record.budget = record.budget.or(desc.budget);
                    for entry in desc.provenance {
                        if record.provenance.for_hash(entry.produced).is_none() {
                            record.provenance.entries.push(entry);
                        }
                    }
                }
                Op::Move(_, to) => {
                    if db.by_path.contains_key(&to) || taken.contains(&to) || to.is_empty() {
                        return Err(AssetDbError::PathTaken(to));
                    }
                    let from = record.source_path.clone().unwrap_or_default();
                    taken.insert(to.clone());
                    record.name = file_name(&to);
                    record.source_path = Some(to.clone());
                    moves.push((id, from, to));
                }
                Op::SetTags(_, mut tags) => {
                    tags.sort();
                    tags.dedup();
                    record.tags = tags;
                }
                Op::SetDescription(_, description) => record.description = description,
                Op::SetBudget(_, budget) => record.budget = budget,
                Op::SetReferences(_, refs) => {
                    staged_refs.insert(id, refs);
                }
                Op::AppendProvenance(_, entry) => record.provenance.entries.push(entry),
                Op::Approve(_, produced, approver) => {
                    if approver.as_str().trim().is_empty() {
                        return Err(AssetDbError::Approval("the approver is empty".into()));
                    }
                    let entry = record
                        .provenance
                        .entries
                        .iter_mut()
                        .rev()
                        .find(|entry| {
                            entry.produced == produced
                                && matches!(
                                    entry.origin,
                                    Origin::Generated { .. } | Origin::ThirdParty { .. }
                                )
                        })
                        .ok_or_else(|| {
                            AssetDbError::Approval(format!(
                                "no generated or third-party entry for {produced} on {id}"
                            ))
                        })?;
                    if let Some(by) = &entry.approved_by
                        && by != &approver
                    {
                        return Err(AssetDbError::Approval(format!(
                            "{produced} is already approved by {by}"
                        )));
                    }
                    entry.approved_by = Some(approver);
                    entry.approved_at_unix_ms = Some(now_unix_ms());
                }
                Op::Delete(_, policy) => {
                    let referrers = db.graph.dependents(id, EdgeMask::ALL);
                    if policy == DeletePolicy::Forbid && !referrers.is_empty() {
                        return Err(AssetDbError::StillReferenced(id, referrers.len()));
                    }
                    staged.insert(id, None);
                    continue;
                }
            }
            staged.insert(id, Some(record));
        }

        // Files first: moves, then sidecars, then deletions.
        let mut metas_written = 0;
        if let Some(root) = db.root.clone() {
            // Every path this commit moves, writes or removes stays inside the content folder:
            // checked for all of them before any is touched, so a refusal changes nothing on
            // disk (ADB-10).
            for (_, from, to) in &moves {
                let (from_abs, to_abs) = (root.join(from), root.join(to));
                content_write_target(&root, &from_abs)?;
                content_write_target(&root, &meta_path_for(&from_abs))?;
                content_write_target(&root, &to_abs)?;
            }
            for (id, record) in &staged {
                let path = match record {
                    Some(record) => record.source_path.clone(),
                    None => db.records.get(id).and_then(|r| r.source_path.clone()),
                };
                if let Some(path) = path {
                    content_write_target(&root, &meta_path_for(&root.join(path)))?;
                }
            }
            // Every sidecar is written in full beside its place, which may take seconds for a
            // large commit. Only then is each compared once more, so that what is left between
            // the comparison and the change is renames (ADB-18).
            let mut metas = StagedMetas::default();
            for (id, record) in &staged {
                if let Some(record) = record {
                    let mut meta = db.meta_file(record);
                    if let Some(refs) = staged_refs.get(id) {
                        meta.references = refs.clone();
                    }
                    let path = record.source_path.clone().unwrap_or_default();
                    metas.add(&meta, &root, &meta_path_for(&root.join(path)))?;
                }
            }
            written();
            if db.edited_since(&ids) || taken.iter().any(|path| db.has_unread_sidecar(path)) {
                return Ok(None);
            }
            for (_, from, to) in &moves {
                let (from_abs, to_abs) = (root.join(from), root.join(to));
                if from_abs.is_file() {
                    // Only where an asset ends up has a sidecar and so a folder by now: one moved
                    // twice, or moved and then deleted, passes through a place that has neither.
                    to_abs
                        .parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| std::fs::rename(&from_abs, &to_abs))
                        .map_err(|err| AssetDbError::Io(format!("{from} -> {to}: {err}")))?;
                }
            }
            metas_written = metas.put()?;
            // The old sidecars go once the new ones are in place. No new one is at an old path:
            // that path is taken.
            for (_, from, _) in &moves {
                let _ = std::fs::remove_file(meta_path_for(&root.join(from)));
            }
            for id in staged.iter().filter(|(_, r)| r.is_none()).map(|(id, _)| id) {
                if let Some(path) = db.records.get(id).and_then(|r| r.source_path.clone()) {
                    let _ = std::fs::remove_file(meta_path_for(&root.join(path)));
                }
            }
        }

        // Then the index, with every edge change in one batch of cycle upkeep.
        let changed: Vec<AssetId> = staged.keys().copied().collect();
        db.graph.begin_batch();
        for (id, from, to) in moves {
            db.by_path.remove(&from);
            db.redirects.insert(from.clone(), id);
            db.redirects.remove(&to);
            db.changes.push(AssetRecordChanged::Moved { id, from, to });
        }
        for (id, refs) in staged_refs {
            if refs.is_empty() {
                db.declared.remove(&id);
            } else {
                db.declared.insert(id, refs);
            }
            db.rebuild_edges(id);
            db.changes.push(AssetRecordChanged::DependenciesChanged(id));
        }
        for (id, record) in staged {
            match record {
                Some(mut record) => {
                    if let Some(old) = db.records.get(&id) {
                        record.source_hash = old.source_hash;
                        record.metadata = old.metadata.clone();
                        record.cooked = old.cooked.clone();
                        record.validation = old.validation.clone();
                    } else if let Some(old_id) = record
                        .source_path
                        .as_ref()
                        .and_then(|path| db.by_path.get(path).copied())
                    {
                        // A path-id record from `assign_path` becomes this sidecar's asset.
                        if let Some(hash) = db.records.remove(&old_id).and_then(|r| r.source_hash) {
                            db.unindex_hash(hash, old_id);
                        }
                        db.sources.remove(&old_id);
                        db.text.remove(old_id);
                        db.names.remove(old_id);
                    }
                    if let Some(path) = &record.source_path {
                        db.by_path.insert(path.clone(), id);
                    }
                    let is_new = created.contains(&id);
                    db.records.insert(id, record);
                    db.refresh(id);
                    db.changes.push(if is_new {
                        AssetRecordChanged::Created(id)
                    } else {
                        AssetRecordChanged::MetadataChanged(id)
                    });
                }
                None => {
                    for child in db.children(id) {
                        db.remove_record(child);
                    }
                    db.remove_record(id);
                }
            }
        }
        db.graph.end_batch();
        let on_save = if db.settings.validate_on_save {
            let live: Vec<AssetId> = changed
                .iter()
                .copied()
                .filter(|id| db.records.contains_key(id))
                .collect();
            Some(db.validate_assets(Trigger::OnSave, Some(&live)))
        } else {
            None
        };
        Ok(Some(CommitInfo {
            changed,
            metas_written,
            on_save,
        }))
    }
}

/// `extracted` when the source at `rel` still has the bytes it came from, with the file's stamp
/// brought up to date. A file whose stamp differs is hashed, unless the source-hash cache
/// knows it.
fn vouch(
    mut extracted: Extracted,
    root: &Path,
    rel: &str,
    hashes: &OnceCell<SourceHashCache>,
) -> Option<Extracted> {
    let file = root.join(rel);
    let stamp = Stamp::of(&file)?;
    if extracted.source == Some(stamp) {
        return Some(extracted);
    }
    let settled = stamp.settled();
    let hashes = hashes.get_or_init(|| SourceHashCache::load(root));
    let hash = match hashes.get(rel, stamp) {
        Some(hash) => hash,
        None => ContentHash::of(&std::fs::read(file).ok()?),
    };
    extracted.source = settled;
    (hash == extracted.source_hash).then_some(extracted)
}

fn collect_metas(dir: &Path, out: &mut Vec<PathBuf>, seen: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        *seen += 1;
        if *seen > MAX_SCAN {
            return;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_ref()) {
                collect_metas(&entry.path(), out, seen);
            }
        } else if file_type.is_file() && name.ends_with(&format!(".{META_EXTENSION}")) {
            out.push(entry.path());
        }
    }
}

/// `path` relative to `root`, with `/` separators.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The words extracted metadata adds to an asset's text: a texture's sizes (`2048px`, `2k`,
/// `2048x1024`), counts with their names (`triangles 1200`), lengths in whole seconds (`12s`),
/// text values as they are, and the names of flags that are on. Byte counts and other numbers
/// say nothing a person would search for.
fn metadata_words(metadata: &MetadataMap) -> Vec<String> {
    let whole = |value: &SettingValue| {
        let value = value.as_f64()?.round();
        (1.0..=u32::MAX as f64)
            .contains(&value)
            .then_some(value as u32)
    };
    let mut words = Vec::new();
    for (key, value) in metadata {
        match (key.as_str(), value) {
            (_, SettingValue::Text(text)) => words.push(text.clone()),
            (_, SettingValue::Bool(on)) => words.extend(on.then(|| key.clone())),
            (metrics::TEXTURE_PX, value) => {
                if let Some(px) = whole(value) {
                    words.push(format!("{px}px"));
                    if px % 1024 == 0 {
                        words.push(format!("{}k", px / 1024));
                    }
                }
            }
            (metrics::TRIANGLES | metrics::VERTICES | metrics::BONES, value) => {
                words.extend(whole(value).map(|count| format!("{key} {count}")));
            }
            (metrics::AUDIO_SECONDS | metrics::CLIP_SECONDS, value) => {
                words.extend(whole(value).map(|seconds| format!("{seconds}s")));
            }
            _ => {}
        }
    }
    let side = |key: &str| metadata.get(key).and_then(whole);
    if let (Some(width), Some(height)) = (side(metrics::WIDTH), side(metrics::HEIGHT)) {
        words.push(format!("{width}x{height}"));
    }
    words
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}
