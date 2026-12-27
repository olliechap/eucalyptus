//! Sidecars on disk that say something the database does not hold: one that arrived after the
//! open or could not be read (ADB-16), and one edited outside since it was read (ADB-17). Every
//! write that would replace such a file takes what it says in first, or refuses.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::AssetDb;
use crate::id::AssetId;
use crate::meta::{check_content_path, content_write_target, meta_path_for, MetaFile};
use crate::record::{AssetRecord, ImporterMeta};
use crate::AssetDbError;

/// What the `.meta` of a record made from one says now.
enum OnDisk {
    /// What the record says.
    Same,
    /// No file is there.
    Gone,
    /// Something else.
    Edited(Box<MetaFile>),
    /// Nothing the database can read.
    Unreadable(AssetDbError),
}

impl AssetDb {
    /// Whether the source at `path` has a `.meta` on disk and no record made from one. False
    /// for a database without a folder.
    pub fn has_unread_sidecar(&self, path: &str) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        !self.has_sidecar_record(path)
            && check_content_path(path).is_ok()
            && std::fs::symlink_metadata(meta_path_for(&root.join(path))).is_ok()
    }

    /// Whether the database holds what the `.meta` of the source at `path` says now, or has no
    /// record while there is none. A watcher uses it to pass over the database's own writes.
    pub fn sidecar_is_current(&self, path: &str) -> bool {
        let Some(root) = &self.root else {
            return true;
        };
        let record = self.by_path.get(path).map(|id| &self.records[id]);
        match record.filter(|record| record.importer.is_some()) {
            Some(record) => matches!(self.on_disk(root, path, record), OnDisk::Same),
            None => std::fs::symlink_metadata(meta_path_for(&root.join(path))).is_err(),
        }
    }

    /// Compares the `.meta` of `record`, the source at `path`, with the record. The text the
    /// database would write is compared first, so a file nobody edited is not parsed.
    fn on_disk(&self, root: &Path, path: &str, record: &AssetRecord) -> OnDisk {
        let meta_path = meta_path_for(&root.join(path));
        let held = self.meta_file(record);
        let read = MetaFile::read_text(&meta_path);
        if let (Ok(text), Ok(ours)) = (&read, held.to_text())
            && *text == ours
        {
            return OnDisk::Same;
        }
        if std::fs::symlink_metadata(&meta_path).is_err() {
            return OnDisk::Gone;
        }
        // Nothing is taken in through a link: a write there is refused too.
        if let Err(err) = content_write_target(root, &meta_path) {
            return OnDisk::Unreadable(err);
        }
        let parsed = read.and_then(|text| MetaFile::parse(&text, &meta_path.display().to_string()));
        match parsed {
            Ok(mut meta) => {
                // A read-only open gave a copied id a fresh one in memory only.
                if self.read_only && self.records.contains_key(&meta.id) {
                    meta.id = record.id;
                }
                if meta == held {
                    OnDisk::Same
                } else {
                    OnDisk::Edited(Box::new(meta))
                }
            }
            Err(err) => OnDisk::Unreadable(unreadable(path, err)),
        }
    }

    /// Takes in what the `.meta` files of `ids` were edited to since the database read them, so
    /// a commit changes what they say now and not what they said (ADB-17). A file that is gone
    /// is written again. Refuses one that cannot be read, and one that gives the source another
    /// id, which is taken in: the change was meant for the asset that was there.
    pub(super) fn take_edits(&mut self, ids: &BTreeSet<AssetId>) -> Result<(), AssetDbError> {
        let Some(root) = self.root.clone() else {
            return Ok(());
        };
        let mut edits = Vec::new();
        let mut replaced = None;
        for id in ids {
            let Some((path, record)) = self
                .records
                .get(id)
                .filter(|record| record.parent.is_none())
                .and_then(|record| Some((record.source_path.as_ref()?, record)))
            else {
                continue;
            };
            if record.importer.is_none() {
                if self.has_unread_sidecar(path) {
                    replaced = Some((*id, path.clone()));
                    break;
                }
                continue;
            }
            match self.on_disk(&root, path, record) {
                OnDisk::Same | OnDisk::Gone => {}
                OnDisk::Edited(meta) if meta.id == *id => edits.push((path.clone(), *meta)),
                OnDisk::Edited(_) => {
                    replaced = Some((*id, path.clone()));
                    break;
                }
                OnDisk::Unreadable(err) => return Err(err),
            }
        }
        if let Some((id, path)) = replaced {
            if let Some(err) = self
                .adopt_sidecars(std::slice::from_ref(&path))
                .remove(&path)
            {
                return Err(err);
            }
            let now = match self.by_path.get(&path) {
                Some(now) => format!("the asset there is now {now}, not {id}"),
                None => format!("{id} is no longer there"),
            };
            return Err(unread(&path, now));
        }
        self.apply_edits(edits);
        Ok(())
    }

    /// Whether the `.meta` of any of `ids` says something the database does not hold, just after
    /// [`AssetDb::take_edits`] took in what they said: a commit starts over then (ADB-18). One
    /// that is gone is written again, as there.
    pub(super) fn edited_since(&self, ids: &BTreeSet<AssetId>) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        ids.iter()
            .filter_map(|id| self.records.get(id))
            .filter(|record| record.parent.is_none())
            .filter_map(|record| Some((record.source_path.as_ref()?, record)))
            .any(|(path, record)| {
                if record.importer.is_none() {
                    return self.has_unread_sidecar(path);
                }
                let now = self.on_disk(root, path, record);
                !matches!(now, OnDisk::Same | OnDisk::Gone)
            })
    }

    /// Puts edited sidecars that kept their ids into the index.
    fn apply_edits(&mut self, edits: Vec<(String, MetaFile)>) {
        if edits.is_empty() {
            return;
        }
        self.graph.begin_batch();
        for (path, meta) in edits {
            self.apply_meta(&path, meta);
        }
        self.graph.end_batch();
    }

    /// The sources whose importer or import settings an outside edit of their `.meta` changed,
    /// or whose `.meta` now names another asset, since the last call, in id order: what was
    /// cooked for them is out of date (ADB-17). The database's own writes add none.
    pub fn take_reimports(&mut self) -> Vec<AssetId> {
        std::mem::take(&mut self.reimports).into_iter().collect()
    }

    /// Gives back sources [`AssetDb::take_reimports`] gave that were not imported again, for the
    /// next call. One whose record is gone since is passed over.
    pub fn keep_reimports(&mut self, ids: impl IntoIterator<Item = AssetId>) {
        let known = ids.into_iter().filter(|id| self.records.contains_key(id));
        self.reimports.extend(known);
    }

    /// Notes that `id`'s sidecar now asks for `importer`, where the record had `old`.
    pub(super) fn note_importer(
        &mut self,
        id: AssetId,
        old: Option<ImporterMeta>,
        importer: &ImporterMeta,
    ) {
        let unparsed = self.unparsed.remove(&id);
        if old.or(unparsed).is_some_and(|old| old != *importer) {
            self.reimports.insert(id);
        }
    }

    /// Remembers the importer of `id`, whose sidecar stopped parsing and whose record goes, so
    /// that one mended with other settings is noticed.
    pub(super) fn keep_importer(&mut self, id: AssetId) {
        if let Some(importer) = self.records.get(&id).and_then(|r| r.importer.clone()) {
            self.unparsed.insert(id, importer);
        }
    }

    /// Takes the sidecars of the sources at `paths` that say something the database does not
    /// hold into it: those it has not read, in one [`AssetDb::refresh_paths`], so their sources
    /// keep the ids they came with, and those edited since. The rest are passed over. Gives the
    /// ones that could not be taken, with why; each is also in [`AssetDb::problems`], stays as
    /// it is on disk, and has no record.
    pub fn adopt_sidecars(&mut self, paths: &[String]) -> BTreeMap<String, AssetDbError> {
        let mut refused = BTreeMap::new();
        let Some(root) = self.root.clone() else {
            return refused;
        };
        let mut readable = Vec::new();
        let mut edits = Vec::new();
        for path in paths {
            let held = self.by_path.get(path).map(|id| &self.records[id]);
            if let Some(record) = held.filter(|record| record.importer.is_some()) {
                match self.on_disk(&root, path, record) {
                    OnDisk::Same | OnDisk::Gone => continue,
                    OnDisk::Edited(meta) if meta.id == record.id => {
                        edits.push((path.clone(), *meta));
                        continue;
                    }
                    OnDisk::Edited(_) => {}
                    OnDisk::Unreadable(err) => {
                        let id = record.id;
                        self.keep_importer(id);
                        for child in self.children(id) {
                            self.remove_record(child);
                        }
                        self.remove_record(id);
                        refused.insert(path.clone(), err);
                        continue;
                    }
                }
            } else if !self.has_unread_sidecar(path) {
                continue;
            }
            match read_unread(&root, path) {
                Ok(_) => readable.push((path.clone(), self.by_path.get(path).copied())),
                Err(err) => {
                    refused.insert(path.clone(), err);
                }
            }
        }
        self.apply_edits(edits);
        if !readable.is_empty() {
            let paths: Vec<String> = readable.iter().map(|(path, _)| path.clone()).collect();
            self.refresh_paths(&paths);
        }
        for (path, before) in readable {
            if self.has_sidecar_record(&path) && self.by_path.get(&path).copied() != before {
                continue;
            }
            // An open does not reach it, being in a hidden, skipped or linked folder.
            if let Err(err) = self.adopt_out_of_scan(&root, &path) {
                refused.insert(path, err);
            }
        }
        for (path, err) in &refused {
            if !self.problem_paths.contains(path) {
                self.problem(path, err.to_string());
            }
        }
        refused
    }

    /// [`AssetDb::adopt_sidecars`] for one source: its id if a sidecar was taken in, `None` when
    /// there was none to take, and the refusal otherwise.
    pub(super) fn adopt_sidecar(&mut self, path: &str) -> Result<Option<AssetId>, AssetDbError> {
        if !self.has_unread_sidecar(path) {
            return Ok(None);
        }
        match self.adopt_sidecars(&[path.to_string()]).remove(path) {
            Some(err) => Err(err),
            None => Ok(self.by_path.get(path).copied()),
        }
    }

    fn adopt_out_of_scan(&mut self, root: &Path, path: &str) -> Result<(), AssetDbError> {
        let meta = read_unread(root, path)?;
        if let Some(holder) = self.records.get(&meta.id) {
            return Err(unread(
                path,
                format!(
                    "it claims id {} that {} has",
                    meta.id,
                    holder.display_path(None)
                ),
            ));
        }
        let id = meta.id;
        if let Some(by_path) = self.by_path.get(path).copied() {
            if self.has_sidecar_record(path) {
                self.reimports.insert(id);
            }
            for child in self.children(by_path) {
                self.remove_record(child);
            }
            self.remove_record(by_path);
        }
        self.insert_from_meta(path, meta, None);
        Ok(())
    }

    fn has_sidecar_record(&self, path: &str) -> bool {
        self.by_path
            .get(path)
            .is_some_and(|id| self.records[id].importer.is_some())
    }
}

/// The sidecar of the source at `path`, or why it cannot be taken in.
fn read_unread(root: &Path, path: &str) -> Result<MetaFile, AssetDbError> {
    let source = root.join(path);
    let meta_path = meta_path_for(&source);
    // A link, or a folder linked out of the content: a write there is refused too.
    content_write_target(root, &meta_path)?;
    if !source.is_file() {
        return Err(unread(path, "it has no source file".to_string()));
    }
    MetaFile::read(&meta_path).map_err(|err| unreadable(path, err))
}

fn unreadable(path: &str, err: AssetDbError) -> AssetDbError {
    unread(
        path,
        match err {
            AssetDbError::BadMeta { reason, .. } => reason,
            other => other.to_string(),
        },
    )
}

pub(super) fn unread(path: &str, reason: String) -> AssetDbError {
    AssetDbError::SidecarUnread {
        path: super::refresh::meta_rel(path),
        reason,
    }
}
