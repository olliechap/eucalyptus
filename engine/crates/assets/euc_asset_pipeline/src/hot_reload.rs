//! Hot reload: a polling watcher over the content folder, debounced by
//! `cook.hot_reload_debounce_ms`. A changed source is registered again and re-cooked, with
//! every source that depends on it (a glTF whose `.bin` changed, say). Each change is
//! reported with the assets it touched, and the VFS forgets their resolved mounts. A storm of
//! changes, such as a branch switch, first brings the database up to date in one refresh, and
//! so do new files that came with their own `.meta` (ADB-12) and changed sidecars (ADB-16). An
//! outside sidecar edit that changes how a source is imported cooks it again (ADB-17).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use euc_asset_db::{AssetDb, AssetId, ContentHash, EdgeMask, RefreshStats, META_EXTENSION};
use euc_io::Vfs;

use crate::cook::{importer_for, CookTarget, Cooker};
use crate::AssetError;

/// What happened to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Removed,
}

/// One reloaded change.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetChanged {
    /// Content-relative path of the file that changed: the `.meta` when only that did.
    pub path: String,
    pub kind: ChangeKind,
    /// The changed file's asset, when the database knows it.
    pub asset: Option<AssetId>,
    /// Sources cooked again: the file itself when it is a source, and sources that read it.
    pub recooked: Vec<AssetId>,
    /// Every asset whose cooked bytes were rewritten, sub-assets included.
    pub artifacts: Vec<AssetId>,
    /// Assets that depend on the changed one over any edge, the asset itself included.
    pub dependents: Vec<AssetId>,
    pub errors: Vec<String>,
}

/// How long after its modified time a file's size and modified time are trusted to change
/// when its bytes do. File systems stamp a write with the time of a clock tick, or rounded to
/// one or two seconds, so a file written again soon after a scan read it may keep both.
const RACY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileState {
    len: u64,
    modified: Option<SystemTime>,
    hash: ContentHash,
    /// Modified more than [`RACY`] before the scan that hashed it: a later write moves the
    /// modified time, so an unchanged size and time mean unchanged bytes.
    settled: bool,
}

/// What [`ContentWatch::poll_db`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WatchPoll {
    /// As [`ContentWatch::poll`] gives them.
    pub changes: Vec<(String, ChangeKind)>,
    /// What the database refresh did, when there was one ([`ContentWatch::poll_db`]).
    pub refresh: Option<RefreshStats>,
    /// The assets of the removed files, by path, from before a refresh took them out.
    pub removed: BTreeMap<String, AssetId>,
    /// Files whose `.meta` could not be read, so they have no record, by path, with why. One
    /// whose `.meta` alone changed is here and not in [`Self::changes`].
    pub unread: BTreeMap<String, String>,
}

/// Polls a folder for changed files. A change is reported once the file has stayed the same
/// for the debounce time.
pub struct ContentWatch {
    root: PathBuf,
    debounce: Duration,
    files: BTreeMap<String, FileState>,
    pending: BTreeMap<String, (Option<FileState>, Instant)>,
    /// Settled sidecar changes [`Self::poll_db`] has not looked at yet.
    sidecars: BTreeSet<String>,
    /// A storm has started and some of its files may still be settling.
    storm: bool,
}

impl ContentWatch {
    /// Records the folder as it is now; later polls report differences.
    pub fn new(root: &Path, debounce: Duration) -> Self {
        let mut watch = Self {
            root: root.to_path_buf(),
            debounce,
            files: BTreeMap::new(),
            pending: BTreeMap::new(),
            sidecars: BTreeSet::new(),
            storm: false,
        };
        watch.files = watch.scan(&BTreeMap::new());
        watch
    }

    fn scan(&self, previous: &BTreeMap<String, FileState>) -> BTreeMap<String, FileState> {
        // Modified times are wall-clock dates; the watcher runs in the editor, never on a tick.
        #[allow(clippy::disallowed_methods)]
        let started = SystemTime::now();
        let mut out = BTreeMap::new();
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name == "target" || name == "node_modules" {
                    continue;
                }
                let path = entry.path();
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() {
                    stack.push(path);
                    continue;
                }
                let Some(rel) = euc_asset_db::relative(&self.root, &path) else {
                    continue;
                };
                let (len, modified) = (meta.len(), meta.modified().ok());
                let state = match previous.get(&rel) {
                    Some(old) if old.settled && old.len == len && old.modified == modified => *old,
                    _ => match std::fs::read(&path) {
                        Ok(bytes) => FileState {
                            len,
                            modified,
                            hash: ContentHash::of(&bytes),
                            settled: modified
                                .is_some_and(|m| m.checked_add(RACY).is_some_and(|m| m < started)),
                        },
                        Err(_) => continue,
                    },
                };
                out.insert(rel, state);
            }
        }
        out
    }

    /// Changes to files other than `.meta` sidecars that have been still for the debounce time,
    /// sorted by path.
    pub fn poll(&mut self, now: Instant) -> Vec<(String, ChangeKind)> {
        let (sidecars, sources): (Vec<_>, Vec<_>) = self
            .settled(now)
            .into_iter()
            .partition(|(path, _)| is_sidecar(path));
        self.sidecars
            .extend(sidecars.into_iter().map(|(path, _)| path));
        sources
    }

    /// [`Self::poll`], and brings `db` up to date where the caller cannot, in one
    /// [`AssetDb::refresh_paths`].
    ///
    /// When there are more changes than `db`'s `assetdb.watch_storm_paths`, sidecars and files
    /// still settling included, every change that settled goes to it, and so does the rest of
    /// the storm, until a poll finds nothing still settling. In a smaller poll the sidecars that
    /// differ from what `db` holds go, and the files that came with a `.meta` and have no
    /// record, so that they keep the ids they came with. The caller handles each other change.
    pub fn poll_db(&mut self, db: &mut AssetDb, now: Instant) -> WatchPoll {
        let waiting = self.sidecars.len();
        let changes = self.poll(now);
        let found = changes.len() + self.sidecars.len() - waiting;
        self.storm |= found + self.pending.len() > db.settings().watch_storm_paths;
        let mut out = WatchPoll {
            changes,
            ..WatchPoll::default()
        };
        let sidecars = std::mem::take(&mut self.sidecars);
        let there: Vec<String> = out
            .changes
            .iter()
            .filter(|(_, kind)| *kind != ChangeKind::Removed)
            .map(|(path, _)| path.clone())
            .collect();
        let paths: Vec<String> = if self.storm && found > 0 {
            let changed = out.changes.iter().map(|(path, _)| path.clone());
            sidecars.iter().cloned().chain(changed).collect()
        } else {
            // The database's own writes come back as changes too; those it holds already.
            let edited = sidecars
                .iter()
                .filter(|meta| source_of(meta).is_some_and(|path| !db.sidecar_is_current(path)));
            let arrived = there.iter().filter(|path| db.has_unread_sidecar(path));
            edited.chain(arrived).cloned().collect()
        };
        if !paths.is_empty() {
            for (path, kind) in &out.changes {
                if *kind == ChangeKind::Removed
                    && let Some(id) = db.by_path(path)
                {
                    out.removed.insert(path.clone(), id);
                }
            }
            out.refresh = Some(db.refresh_paths(&paths));
            // What the refresh could not take in, and why.
            let sources: Vec<String> = sidecars
                .iter()
                .filter_map(|meta| source_of(meta))
                .filter(|path| self.root.join(path).is_file())
                .map(str::to_string)
                .chain(there)
                .filter(|path| db.has_unread_sidecar(path))
                .collect();
            for (path, why) in db.adopt_sidecars(&sources) {
                out.unread.insert(path, why.to_string());
            }
        }
        self.storm &= !self.pending.is_empty();
        out
    }

    /// Every change that has been still for the debounce time, sorted by path.
    fn settled(&mut self, now: Instant) -> Vec<(String, ChangeKind)> {
        let current = self.scan(&self.files);
        let paths: BTreeSet<String> = current.keys().chain(self.files.keys()).cloned().collect();
        let mut seen = Vec::new();
        for path in paths {
            let new = current.get(&path);
            let differs = match (self.files.get(&path), new) {
                (Some(a), Some(b)) => a.hash != b.hash,
                (None, None) => false,
                _ => true,
            };
            if !differs {
                // Same bytes: keep the new size, time and settledness so the next scan can
                // trust them.
                if let Some(new) = new {
                    self.files.insert(path.clone(), *new);
                }
                self.pending.remove(&path);
                continue;
            }
            match self.pending.get(&path) {
                Some((state, _)) if state.as_ref().map(|s| s.hash) == new.map(|s| s.hash) => {}
                _ => {
                    self.pending.insert(path.clone(), (new.copied(), now));
                }
            }
            seen.push(path);
        }
        let mut ready = Vec::new();
        for path in seen {
            let (state, since) = self.pending[&path];
            if now.saturating_duration_since(since) < self.debounce {
                continue;
            }
            let kind = match (self.files.get(&path), state) {
                (None, _) => ChangeKind::Added,
                (Some(_), None) => ChangeKind::Removed,
                (Some(_), Some(_)) => ChangeKind::Modified,
            };
            match state {
                Some(state) => {
                    self.files.insert(path.clone(), state);
                }
                None => {
                    self.files.remove(&path);
                }
            }
            self.pending.remove(&path);
            ready.push((path, kind));
        }
        ready
    }
}

/// The source a sidecar's path is about.
fn source_of(meta: &str) -> Option<&str> {
    meta.strip_suffix(META_EXTENSION)?.strip_suffix('.')
}

fn is_sidecar(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()) == Some(META_EXTENSION)
}

/// Re-imports and re-cooks changed content for one target.
pub struct HotReload {
    watch: ContentWatch,
    target: CookTarget,
}

impl HotReload {
    /// Watches the cooker's content folder with its debounce setting.
    pub fn new(cooker: &Cooker, target: CookTarget) -> Self {
        Self {
            watch: ContentWatch::new(
                cooker.content_root(),
                Duration::from_millis(cooker.settings().hot_reload_debounce_ms),
            ),
            target,
        }
    }

    pub fn target(&self) -> &CookTarget {
        &self.target
    }

    /// Polls once and reloads what changed.
    pub fn poll(
        &mut self,
        cooker: &Cooker,
        db: &mut AssetDb,
        vfs: Option<&Vfs>,
        now: Instant,
    ) -> Result<Vec<AssetChanged>, AssetError> {
        let mut out = Vec::new();
        let polled = self.watch.poll_db(db, now);
        // A sidecar that stopped parsing is no source's change, but its asset is gone from the
        // database, so it is reported too.
        for (path, why) in &polled.unread {
            if !polled.changes.iter().any(|(changed, _)| changed == path) {
                out.push(AssetChanged {
                    path: format!("{path}.{META_EXTENSION}"),
                    kind: ChangeKind::Modified,
                    asset: None,
                    recooked: Vec::new(),
                    artifacts: Vec::new(),
                    dependents: Vec::new(),
                    errors: vec![why.clone()],
                });
            }
        }
        for (path, kind) in polled.changes {
            let mut change = AssetChanged {
                path: path.clone(),
                kind,
                asset: None,
                recooked: Vec::new(),
                artifacts: Vec::new(),
                dependents: Vec::new(),
                errors: polled.unread.get(&path).cloned().into_iter().collect(),
            };
            change.asset = match kind {
                ChangeKind::Removed => polled
                    .removed
                    .get(&path)
                    .copied()
                    .or_else(|| db.by_path(&path)),
                _ if polled.unread.contains_key(&path) => None,
                _ if importer_for(&path).is_some() => cooker.register_source(db, &path)?,
                _ => db.by_path(&path),
            };
            self.recook(cooker, db, vfs, &mut change)?;
            out.push(change);
        }
        // Sources whose sidecar alone now asks for another import, taken in by this poll or by
        // a write since the last one. When one fails the caller hears of none of them, so the
        // next poll has them all again; those that were cooked come from the derived-data cache.
        let reimports = db.take_reimports();
        if let Err(err) = self.reimport(cooker, db, vfs, &reimports, &mut out) {
            db.keep_reimports(reimports);
            return Err(err);
        }
        Ok(out)
    }

    /// Cooks each of `ids` again that no change in `out` covers, and adds a change for it.
    fn reimport(
        &self,
        cooker: &Cooker,
        db: &mut AssetDb,
        vfs: Option<&Vfs>,
        ids: &[AssetId],
        out: &mut Vec<AssetChanged>,
    ) -> Result<(), AssetError> {
        for &id in ids {
            let path = db.get(id).and_then(|record| record.source_path.clone());
            let Some(path) = path.filter(|path| importer_for(path).is_some()) else {
                continue;
            };
            if out.iter().any(|change| change.dependents.contains(&id)) {
                continue;
            }
            let mut change = AssetChanged {
                path: format!("{path}.{META_EXTENSION}"),
                kind: ChangeKind::Modified,
                asset: Some(id),
                recooked: Vec::new(),
                artifacts: Vec::new(),
                dependents: Vec::new(),
                errors: Vec::new(),
            };
            self.recook(cooker, db, vfs, &mut change)?;
            out.push(change);
        }
        Ok(())
    }

    /// Cooks what depends on `change`'s asset again, the asset included, and fills in the rest
    /// of `change`.
    fn recook(
        &self,
        cooker: &Cooker,
        db: &mut AssetDb,
        vfs: Option<&Vfs>,
        change: &mut AssetChanged,
    ) -> Result<(), AssetError> {
        if let Some(id) = change.asset {
            change.dependents = db.graph().reverse_closure(&[id], EdgeMask::ALL);
        }
        let sources: Vec<AssetId> = change
            .dependents
            .iter()
            .copied()
            .filter(|id| {
                db.get(*id)
                    .and_then(|r| r.source_path.as_deref())
                    .is_some_and(|p| {
                        importer_for(p).is_some() && cooker.content_root().join(p).is_file()
                    })
            })
            .collect();
        for id in &sources {
            if let Some(p) = db.get(*id).and_then(|r| r.source_path.clone()) {
                cooker.register_source(db, &p)?;
            }
        }
        for result in cooker.cook_sources(db, &sources, &self.target)? {
            match &result.error {
                Some(e) => change.errors.push(format!("{}: {e}", result.path)),
                None => {
                    change.recooked.push(result.id);
                    change
                        .artifacts
                        .extend(result.artifacts.iter().map(|a| a.id));
                }
            }
        }
        if let Some(vfs) = vfs {
            let mut ids = change.artifacts.clone();
            ids.extend(&change.dependents);
            vfs.invalidate(&ids);
        }
        Ok(())
    }
}
