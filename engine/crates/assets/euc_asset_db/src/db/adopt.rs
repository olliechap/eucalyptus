//! Sidecars on disk that the database has not read (ADB-16): one that arrived after the open, or
//! that could not be read. Its id is the one other files know the asset by, so every write that
//! would give the source a new one takes the sidecar in first, or refuses.

use std::collections::BTreeMap;
use std::path::Path;

use super::AssetDb;
use crate::id::AssetId;
use crate::meta::{check_content_path, content_write_target, meta_path_for, MetaFile};
use crate::AssetDbError;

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
        let meta = meta_path_for(&root.join(path));
        let record = self.by_path.get(path).map(|id| &self.records[id]);
        match record.filter(|record| record.importer.is_some()) {
            Some(record) => {
                MetaFile::read(&meta).is_ok_and(|on_disk| on_disk == self.meta_file(record))
            }
            None => std::fs::symlink_metadata(&meta).is_err(),
        }
    }

    /// Takes the sidecars of the sources at `paths` that the database has not read into it, in
    /// one [`AssetDb::refresh_paths`], so their sources keep the ids they came with. Paths with
    /// a record, or without a `.meta`, are passed over. Gives the ones that could not be taken,
    /// with why; each is also in [`AssetDb::problems`], and stays as it is on disk.
    pub fn adopt_sidecars(&mut self, paths: &[String]) -> BTreeMap<String, AssetDbError> {
        let mut refused = BTreeMap::new();
        let Some(root) = self.root.clone() else {
            return refused;
        };
        let mut readable = Vec::new();
        for path in paths {
            if !self.has_unread_sidecar(path) {
                continue;
            }
            match read_unread(&root, path) {
                Ok(_) => readable.push(path.clone()),
                Err(err) => {
                    refused.insert(path.clone(), err);
                }
            }
        }
        if !readable.is_empty() {
            self.refresh_paths(&readable);
        }
        for path in readable {
            if self.has_sidecar_record(&path) {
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
        if let Some(by_path) = self.by_path.get(path).copied() {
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
    MetaFile::read(&meta_path).map_err(|err| {
        unread(
            path,
            match err {
                AssetDbError::BadMeta { reason, .. } => reason,
                other => other.to_string(),
            },
        )
    })
}

pub(super) fn unread(path: &str, reason: String) -> AssetDbError {
    AssetDbError::SidecarUnread {
        path: super::refresh::meta_rel(path),
        reason,
    }
}
