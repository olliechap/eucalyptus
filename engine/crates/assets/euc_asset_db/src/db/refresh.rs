//! [`AssetDb::refresh_paths`]: brings an open database up to date from a list of changed paths
//! (ADB-12), with no walk over the content folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use super::{AssetDb, AssetRecordChanged, DUPLICATE_ID_RULE, SKIPPED_DIRS};
use crate::cache::{Entry, IndexCache, SourceEntry, SourceHashCache, Stamp};
use crate::graph::CycleUpkeep;
use crate::id::{AssetId, ContentHash};
use crate::meta::{meta_path_for, write_meta_under, MetaFile, META_EXTENSION};

/// What [`AssetDb::refresh_paths`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefreshStats {
    /// Sources that have a record now and had none.
    pub added: usize,
    /// Records whose sidecar, path or source bytes changed.
    pub changed: usize,
    /// Records taken out: their sidecar or source is gone, or their path holds another id.
    pub removed: usize,
    /// Records that were looked at and are as they were.
    pub unchanged: usize,
    /// Sidecars read: the listed ones, and one for each unlisted source whose id a listed one
    /// claims.
    pub sidecars_read: usize,
    /// Sources read and hashed.
    pub sources_hashed: usize,
    /// The one round of cook-cycle upkeep.
    pub upkeep: CycleUpkeep,
}

/// A sidecar as read from disk, with its stamp from before the read.
struct Sidecar {
    stamp: Option<Stamp>,
    meta: MetaFile,
}

impl AssetDb {
    /// Brings the database up to date after the files at `changed` were added, changed or
    /// removed: a branch switch, or a storm of changes. The paths are content-relative and
    /// name sources or `.meta` files, in any order; one that a scan would not enter is left
    /// out. The caller makes the list, from the project's version control or a watcher.
    ///
    /// The result is what a fresh [`AssetDb::open`] and
    /// [`AssetDb::refresh_source_hashes`] give, as long as the list is complete, but only the
    /// listed sidecars and sources are read: there is no folder walk, and the cook cycles are
    /// brought up to date in one batch. What the pipeline extracted for an asset (edges,
    /// sub-assets, cooked entries) stays until the next cook, and goes with the asset; its
    /// metadata goes when its source's bytes or its importer changed. Both caches are written
    /// once, by a database opened for writing.
    ///
    /// An id two sidecars claim is settled as an open settles it: the first path in name order
    /// keeps it, and the other gets a fresh one. A database without a folder does nothing.
    pub fn refresh_paths(&mut self, changed: &[String]) -> RefreshStats {
        let mut stats = RefreshStats::default();
        let Some(root) = self.root.clone() else {
            return stats;
        };
        let mut queue = Vec::new();
        let mut listed_sources = BTreeSet::new();
        for path in changed {
            let Some(path) = scanned_path(path) else {
                continue;
            };
            match path.strip_suffix(&format!(".{META_EXTENSION}")) {
                Some(source) if !source.is_empty() && !source.ends_with('/') => {
                    queue.push(source.to_string());
                }
                _ => {
                    listed_sources.insert(path.clone());
                    queue.push(path);
                }
            }
        }

        // Every sidecar the change touches. One that claims an id a record at another path has
        // brings that path in too: its file may have moved, or the two may be duplicates.
        let mut sidecars: BTreeMap<String, Option<Sidecar>> = BTreeMap::new();
        let mut problems: BTreeMap<String, String> = BTreeMap::new();
        let mut folders = BTreeMap::new();
        while let Some(rel) = queue.pop() {
            if sidecars.contains_key(&rel) {
                continue;
            }
            let sidecar = match read_sidecar(&root, &rel, &mut folders) {
                Ok(sidecar) => sidecar,
                Err(problem) => {
                    problems.insert(rel.clone(), problem);
                    None
                }
            };
            if let Some(sidecar) = &sidecar {
                stats.sidecars_read += 1;
                if let Some(holder) = self
                    .records
                    .get(&sidecar.meta.id)
                    .and_then(|record| record.source_path.clone())
                    && !sidecars.contains_key(&holder)
                {
                    queue.push(holder);
                }
            }
            sidecars.insert(rel, sidecar);
        }
        if sidecars.is_empty() {
            return stats;
        }

        // Settle ids in the order an open reads sidecars.
        let mut order: Vec<(PathBuf, String)> = sidecars
            .iter()
            .filter(|(_, sidecar)| sidecar.is_some())
            .map(|(rel, _)| {
                (
                    PathBuf::from(format!("{rel}.{META_EXTENSION}")),
                    rel.clone(),
                )
            })
            .collect();
        order.sort();
        let mut holders: BTreeMap<AssetId, String> = BTreeMap::new();
        let mut duplicates = Vec::new();
        for (_, rel) in &order {
            let Some(Some(sidecar)) = sidecars.get_mut(rel) else {
                continue;
            };
            if let Some(first) = holders.get(&sidecar.meta.id) {
                let old = sidecar.meta.id;
                duplicates.push((old, first.clone(), rel.clone()));
                sidecar.meta.id = AssetId::new_v7();
                sidecar.stamp = None;
                if !self.read_only {
                    let path = meta_path_for(&root.join(rel));
                    match write_meta_under(&sidecar.meta, &root, &path) {
                        Ok(()) => sidecar.stamp = Stamp::of(&path),
                        Err(err) => {
                            problems.insert(rel.clone(), err.to_string());
                        }
                    }
                }
            }
            holders.insert(sidecar.meta.id, rel.clone());
        }

        // Take out what is gone, then free every touched path before any is taken again, so
        // files that swapped places work.
        self.graph.begin_batch();
        let before: BTreeMap<String, AssetId> = sidecars
            .keys()
            .filter_map(|rel| Some((rel.clone(), *self.by_path.get(rel)?)))
            .collect();
        let gone: BTreeSet<AssetId> = before
            .values()
            .copied()
            .filter(|id| !holders.contains_key(id))
            .collect();
        let moved: BTreeSet<AssetId> = before
            .iter()
            .filter(|(rel, id)| holders.get(id).is_some_and(|now| now != *rel))
            .map(|(_, id)| *id)
            .collect();
        // One pass finds the sub-assets of them all.
        let mut moved_children = Vec::new();
        let mut gone_children = Vec::new();
        if !gone.is_empty() || !moved.is_empty() {
            for record in self.records.values() {
                match record.parent {
                    Some(parent) if gone.contains(&parent) => gone_children.push(record.id),
                    Some(parent) if moved.contains(&parent) => moved_children.push(record.id),
                    _ => {}
                }
            }
        }
        stats.removed = gone.len();
        for rel in problems.keys() {
            if let Some(id) = before.get(rel).filter(|id| gone.contains(id)) {
                self.keep_importer(*id);
            }
        }
        for id in gone_children.into_iter().chain(gone) {
            self.remove_record(id);
        }
        for rel in before.keys() {
            self.by_path.remove(rel);
        }
        self.forget_problems(|rel| sidecars.contains_key(rel));
        for (rel, problem) in problems {
            self.problem(&rel, problem);
        }

        let mut index = if self.read_only {
            IndexCache::default()
        } else {
            IndexCache::load(&root).0
        };
        let mut hashes = SourceHashCache::load(&root);
        index.keep_settled();
        hashes.keep_settled();
        for (rel, sidecar) in sidecars {
            index.entries.remove(&meta_rel(&rel));
            let Some(sidecar) = sidecar else {
                hashes.entries.remove(&rel);
                continue;
            };
            let id = sidecar.meta.id;
            let entry = sidecar
                .stamp
                .and_then(|stamp| Entry::new(stamp, &sidecar.meta));
            let was = self.records.contains_key(&id);
            let old_hash = self.records.get(&id).and_then(|record| record.source_hash);
            let mut differs = self.apply_meta(&rel, sidecar.meta);
            if before.get(&rel).is_some_and(|old| *old != id) {
                self.reimports.insert(id);
            }

            // A source nobody listed keeps its hash while the cache vouches for it.
            let file = root.join(&rel);
            let stamp = Stamp::of(&file);
            let settled = stamp.and_then(Stamp::settled);
            let cached = match hashes.entries.remove(&rel) {
                Some(entry) if !listed_sources.contains(&rel) && Some(entry.stamp) == stamp => {
                    Some(entry.hash)
                }
                _ => None,
            };
            let hash = cached.or_else(|| {
                let bytes = std::fs::read(&file).ok()?;
                stats.sources_hashed += 1;
                Some(ContentHash::of(&bytes))
            });
            match hash {
                Some(hash) => {
                    self.set_known_source(id, hash, settled);
                    if let Some(stamp) = stamp {
                        hashes
                            .entries
                            .insert(rel.clone(), SourceEntry { stamp, hash });
                    }
                }
                None => self.clear_source_hash(id),
            }
            if let Some(mut entry) = entry {
                entry.extracted = self.extracted_for_cache(id);
                index.entries.insert(meta_rel(&rel), entry);
            }
            differs |= old_hash.is_some() && old_hash != hash;
            match (was, differs) {
                (false, _) => stats.added += 1,
                (true, true) => stats.changed += 1,
                (true, false) => stats.unchanged += 1,
            }
        }
        for child in moved_children {
            self.refresh(child);
        }
        stats.upkeep = self.graph.end_batch();
        for (old, first, second) in duplicates {
            self.report_duplicate(old, &first, &second);
        }
        if !self.read_only {
            IndexCache::save(&root, &index.entries);
            SourceHashCache::save(&root, &hashes.entries);
        }
        stats
    }

    /// Puts the sidecar read for `rel` into the index, keeping what the pipeline extracted for
    /// its id. Returns whether the record, its path or its declared references changed.
    pub(super) fn apply_meta(&mut self, rel: &str, mut meta: MetaFile) -> bool {
        let id = meta.id;
        let references = std::mem::take(&mut meta.references);
        let mut record = Self::record_from_meta(rel, meta);
        self.by_path.insert(rel.to_string(), id);
        let old = self.records.get(&id);
        if let Some(old) = old {
            record.source_hash = old.source_hash;
            record.metadata = old.metadata.clone();
            record.cooked = old.cooked.clone();
            record.validation = old.validation.clone();
            // Settled again above, from every sidecar that claims the id.
            record.validation.retain(|r| r.rule != DUPLICATE_ID_RULE);
        }
        // Another importer, or other settings, would extract other metadata.
        if let Some(known) = self.sources.get_mut(&id).filter(|known| known.extracted)
            && old.is_some_and(|old| old.importer != record.importer)
        {
            known.extracted = false;
            record.metadata.clear();
        }
        let old_importer = old.and_then(|old| old.importer.clone());
        let from = old.and_then(|old| old.source_path.clone());
        let same_record = old == Some(&record);
        let is_new = old.is_none();
        if let Some(importer) = &record.importer {
            self.note_importer(id, old_importer, importer);
        }
        if !same_record {
            self.records.insert(id, record);
            self.refresh(id);
            self.changes.push(match from {
                _ if is_new => AssetRecordChanged::Created(id),
                Some(from) if from != rel => AssetRecordChanged::Moved {
                    id,
                    from,
                    to: rel.to_string(),
                },
                _ => AssetRecordChanged::MetadataChanged(id),
            });
        }
        let same_references = self.declared.get(&id).map_or(&[][..], |refs| refs) == references;
        if !same_references {
            if references.is_empty() {
                self.declared.remove(&id);
            } else {
                self.declared.insert(id, references);
            }
            self.rebuild_edges(id);
            if !is_new {
                self.changes
                    .push(AssetRecordChanged::DependenciesChanged(id));
            }
        }
        !same_record || !same_references
    }
}

pub(super) fn meta_rel(rel: &str) -> String {
    format!("{rel}.{META_EXTENSION}")
}

/// `path` with `/` separators when a `.meta` scan would reach it: a path inside the content
/// folder, through no folder the scan skips.
fn scanned_path(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::CurDir => {}
            _ => return None,
        }
    }
    let (_, dirs) = parts.split_last()?;
    let skipped = |dir: &&str| dir.starts_with('.') || SKIPPED_DIRS.contains(dir);
    (!dirs.iter().any(skipped)).then(|| parts.join("/"))
}

/// The sidecar of the source at `rel`: `None` when there is none, and the problem an open would
/// list when it cannot be used. `folders` remembers which folders are plain ones: a scan does
/// not enter a linked folder or read a linked sidecar.
fn read_sidecar(
    root: &Path,
    rel: &str,
    folders: &mut BTreeMap<String, bool>,
) -> Result<Option<Sidecar>, String> {
    for (at, _) in rel.match_indices('/') {
        let dir = &rel[..at];
        let plain = match folders.get(dir) {
            Some(plain) => *plain,
            None => {
                let plain =
                    std::fs::symlink_metadata(root.join(dir)).is_ok_and(|meta| meta.is_dir());
                folders.insert(dir.to_string(), plain);
                plain
            }
        };
        if !plain {
            return Ok(None);
        }
    }
    let source = root.join(rel);
    let path = meta_path_for(&source);
    if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return Ok(None);
    }
    if !source.is_file() {
        return Err(format!("{} has no source file", meta_rel(rel)));
    }
    let stamp = Stamp::of(&path);
    match MetaFile::read(&path) {
        Ok(meta) => Ok(Some(Sidecar { stamp, meta })),
        Err(err) => Err(err.to_string()),
    }
}
