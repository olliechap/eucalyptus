//! `PatchPlan`: the chunks a client must download to go from one manifest to another.
//!
//! A patch is not a binary diff. It is the chunk hashes of the new manifest that the client's
//! manifest does not already have; unchanged chunks are reused even when they moved inside a
//! file. Downloads are ordered so the boot set (binary, runtime files, registry, PSO payload,
//! notices) lands before content packages.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{Digest, FileRole, PackageError, PackageManifest};

/// When a chunk is needed. `CurrentCell` arrives with world partition (P4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PatchPhase {
    /// Needed to start the game.
    Boot,
    /// Content packages and loose content.
    Rest,
}

/// One chunk to download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkDownload {
    pub hash: Digest,
    pub size: u32,
    /// The first file that needs it.
    pub path: String,
    pub phase: PatchPhase,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchPlan {
    /// The client's manifest hash; zero for a full install.
    pub from: Digest,
    pub to: Digest,
    /// Unique chunks, boot phase first, then in file order.
    pub download: Vec<ChunkDownload>,
    pub download_bytes: u64,
    /// Bytes of the new image the client already has.
    pub reusable_bytes: u64,
}

impl PatchPlan {
    /// The plan from `from` (`None`: nothing installed) to `to`.
    pub fn plan(
        from: Option<&PackageManifest>,
        to: &PackageManifest,
    ) -> Result<Self, PackageError> {
        if let Some(from) = from {
            if from.product != to.product || from.target.os() != to.target.os() {
                return Err(PackageError::Invalid(format!(
                    "cannot patch {} {} into {} {}",
                    from.product,
                    from.target.tag(),
                    to.product,
                    to.target.tag()
                )));
            }
        }
        let have: HashSet<Digest> = from
            .map(|manifest| {
                manifest
                    .files
                    .iter()
                    .flat_map(|file| file.chunks.iter().map(|chunk| chunk.hash))
                    .collect()
            })
            .unwrap_or_default();
        let mut queued = HashSet::new();
        let mut download = Vec::new();
        let mut reusable_bytes = 0u64;
        for file in &to.files {
            let phase = match file.role {
                FileRole::Package | FileRole::Content => PatchPhase::Rest,
                _ => PatchPhase::Boot,
            };
            for chunk in &file.chunks {
                if have.contains(&chunk.hash) {
                    reusable_bytes += u64::from(chunk.size);
                } else if queued.insert(chunk.hash) {
                    download.push(ChunkDownload {
                        hash: chunk.hash,
                        size: chunk.size,
                        path: file.path.clone(),
                        phase,
                    });
                }
            }
        }
        // Stable: file order is kept inside each phase.
        download.sort_by_key(|chunk| chunk.phase);
        Ok(Self {
            from: from
                .map(|manifest| manifest.manifest_hash)
                .unwrap_or_default(),
            to: to.manifest_hash,
            download_bytes: download.iter().map(|chunk| u64::from(chunk.size)).sum(),
            download,
            reusable_bytes,
        })
    }

    /// Bytes to download in one phase.
    pub fn phase_bytes(&self, phase: PatchPhase) -> u64 {
        self.download
            .iter()
            .filter(|chunk| chunk.phase == phase)
            .map(|chunk| u64::from(chunk.size))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::chunk_bytes;
    use crate::chunk::tests::noise;
    use crate::manifest::tests::sample;
    use crate::ChunkParams;

    fn with_content(bytes: &[u8]) -> PackageManifest {
        let mut manifest = sample();
        let file = manifest
            .files
            .iter_mut()
            .find(|file| file.path == "content/base.mpak")
            .unwrap();
        file.size = bytes.len() as u64;
        file.hash = Digest::of(bytes);
        file.chunks = chunk_bytes(&ChunkParams::default(), bytes).unwrap();
        manifest.mpaks[0].hash = file.hash;
        manifest.seal().unwrap();
        manifest
    }

    #[test]
    fn unchanged_content_downloads_nothing_and_an_edit_downloads_little() {
        let data = noise(10 * 1024 * 1024, 3);
        let old = with_content(&data);
        let same = PatchPlan::plan(Some(&old), &old).unwrap();
        assert!(same.download.is_empty());
        assert_eq!(same.reusable_bytes, old.total_bytes());

        let mut edited = data.clone();
        edited[4_000_000] = edited[4_000_000].wrapping_add(1);
        let new = with_content(&edited);
        let plan = PatchPlan::plan(Some(&old), &new).unwrap();
        assert!(plan.download_bytes > 0);
        assert!(plan.download_bytes <= 2 * 512 * 1024);
        assert_eq!(plan.download_bytes + plan.reusable_bytes, new.total_bytes());
        assert!(plan
            .download
            .iter()
            .all(|chunk| chunk.path == "content/base.mpak" && chunk.phase == PatchPhase::Rest));
        assert_eq!(plan.from, old.manifest_hash);
    }

    #[test]
    fn a_full_install_puts_boot_files_first() {
        let manifest = with_content(&noise(300_000, 4));
        let plan = PatchPlan::plan(None, &manifest).unwrap();
        assert!(plan.from.is_zero());
        assert_eq!(plan.reusable_bytes, 0);
        let first_rest = plan
            .download
            .iter()
            .position(|chunk| chunk.phase == PatchPhase::Rest)
            .unwrap();
        assert!(plan.download[..first_rest]
            .iter()
            .all(|chunk| chunk.phase == PatchPhase::Boot));
        assert!(plan.download[first_rest..]
            .iter()
            .all(|chunk| chunk.phase == PatchPhase::Rest));
        assert_eq!(
            plan.phase_bytes(PatchPhase::Rest),
            300_000,
            "the content package is the only Rest file"
        );
    }
}
