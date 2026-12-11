//! `PatchPlan`: the chunks a client must download to go from one manifest to another.
//!
//! A patch is not a binary diff. It is the chunk hashes of the new manifest that the client's
//! manifest does not already have; unchanged chunks are reused even when they moved inside a
//! file. Downloads come in three phases (PKG-06):
//!
//! 1. `Boot`: the files the game starts with (binary, runtime files, registry, PSO payload,
//!    notices) and each `.mpak`'s header and tables, so a client can read where the new package
//!    keeps an asset before its data arrives.
//! 2. `CurrentCell`: the package bytes the player's current cell reads, named by a
//!    [`PatchFocus`]: byte spans of the new image, usually from [`PatchFocus::add_assets`] over
//!    the new package's tables. World partition lists a cell's payloads by asset; packaging
//!    takes the spans and names no cell type.
//! 3. `Rest`: everything else (other cells, high mip levels, loose content).
//!
//! A chunk needed by several files or phases is downloaded once, in the earliest phase that
//! needs it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::{Digest, FileRole, PackageError, PackageManifest};

/// When a chunk is needed. Ordered: a plan downloads `Boot`, then `CurrentCell`, then `Rest`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PatchPhase {
    /// Needed to start the game, and every `.mpak`'s header and tables.
    Boot,
    /// Package bytes the player's current cell reads ([`PatchFocus`]).
    CurrentCell,
    /// Content packages and loose content.
    Rest,
}

impl PatchPhase {
    pub const ALL: [PatchPhase; 3] = [Self::Boot, Self::CurrentCell, Self::Rest];
}

/// One chunk to download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkDownload {
    pub hash: Digest,
    pub size: u32,
    /// The first file that needs it in its phase.
    pub path: String,
    pub phase: PatchPhase,
}

/// The bytes of the new image a client wants before the rest: what its current cell reads.
/// Spans are by file path and byte offset in the new image, so the planner needs nothing from
/// world partition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatchFocus {
    spans: BTreeMap<String, Vec<Range<u64>>>,
}

impl PatchFocus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// Wants `range` of the new image's file `path` early. An empty range is ignored.
    pub fn add_span(&mut self, path: &str, range: Range<u64>) {
        if range.start < range.end {
            self.spans.entry(path.to_string()).or_default().push(range);
        }
    }

    /// Wants each `(asset, level)` of the new `.mpak` at `path` early. `package` reads the new
    /// package; only its tables are needed ([`euc_io::PackageReader::from_tables`]). An asset
    /// or level the package lacks is refused, since the client asked for it by name.
    pub fn add_assets(
        &mut self,
        path: &str,
        package: &euc_io::PackageReader,
        assets: impl IntoIterator<Item = (euc_asset_db::AssetId, u8)>,
    ) -> Result<(), PackageError> {
        for (asset, level) in assets {
            let span = package
                .level_span(asset, level)
                .map_err(|err| PackageError::Invalid(format!("{path}: {err}")))?;
            self.add_span(path, span);
        }
        Ok(())
    }

    /// The paths the focus names.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.spans.keys().map(String::as_str)
    }

    fn overlaps(&self, path: &str, range: &Range<u64>) -> bool {
        self.spans.get(path).is_some_and(|spans| {
            spans
                .iter()
                .any(|span| span.start < range.end && range.start < span.end)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchPlan {
    /// The client's manifest hash; zero for a full install.
    pub from: Digest,
    pub to: Digest,
    /// Unique chunks, in phase order and then in file order.
    pub download: Vec<ChunkDownload>,
    pub download_bytes: u64,
    /// Bytes of the new image the client already has.
    pub reusable_bytes: u64,
}

impl PatchPlan {
    /// The plan from `from` (`None`: nothing installed) to `to`, with no current cell.
    pub fn plan(
        from: Option<&PackageManifest>,
        to: &PackageManifest,
    ) -> Result<Self, PackageError> {
        Self::plan_with(from, to, &PatchFocus::default())
    }

    /// The plan from `from` to `to`, with the chunks `focus` names in the `CurrentCell` phase.
    pub fn plan_with(
        from: Option<&PackageManifest>,
        to: &PackageManifest,
        focus: &PatchFocus,
    ) -> Result<Self, PackageError> {
        if let Some(from) = from {
            check_patchable(from, to)?;
        }
        if let Some(path) = focus.paths().find(|path| to.file(path).is_none()) {
            return Err(PackageError::Invalid(format!(
                "the current cell names {path}, which the new build does not have"
            )));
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
        let tables: HashMap<&str, u64> = to
            .mpak_roots
            .iter()
            .filter_map(|root| Some((root.path.as_str(), root.table_len?)))
            .collect();
        let mut queued: HashMap<Digest, usize> = HashMap::new();
        let mut download: Vec<ChunkDownload> = Vec::new();
        let mut reusable_bytes = 0u64;
        for file in &to.files {
            let boot_file = !matches!(file.role, FileRole::Package | FileRole::Content);
            let table_len = tables.get(file.path.as_str()).copied().unwrap_or(0);
            let mut offset = 0u64;
            for chunk in &file.chunks {
                let range = offset..offset + u64::from(chunk.size);
                offset = range.end;
                if have.contains(&chunk.hash) {
                    reusable_bytes += u64::from(chunk.size);
                    continue;
                }
                let phase = if boot_file || range.start < table_len {
                    PatchPhase::Boot
                } else if focus.overlaps(&file.path, &range) {
                    PatchPhase::CurrentCell
                } else {
                    PatchPhase::Rest
                };
                match queued.get(&chunk.hash) {
                    Some(&index) => {
                        let queued = &mut download[index];
                        if phase < queued.phase {
                            queued.phase = phase;
                            queued.path = file.path.clone();
                        }
                    }
                    None => {
                        queued.insert(chunk.hash, download.len());
                        download.push(ChunkDownload {
                            hash: chunk.hash,
                            size: chunk.size,
                            path: file.path.clone(),
                            phase,
                        });
                    }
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

    /// The chunks of one phase, in download order.
    pub fn phase(&self, phase: PatchPhase) -> impl Iterator<Item = &ChunkDownload> {
        self.download
            .iter()
            .filter(move |chunk| chunk.phase == phase)
    }
}

/// A patch stays within one product and one operating system.
pub(crate) fn check_patchable(
    from: &PackageManifest,
    to: &PackageManifest,
) -> Result<(), PackageError> {
    if from.product != to.product || from.target.os() != to.target.os() {
        return Err(PackageError::Invalid(format!(
            "cannot patch {} {} into {} {}",
            from.product,
            from.target.tag(),
            to.product,
            to.target.tag()
        )));
    }
    Ok(())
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

    /// `with_content`, with the package's first `table_len` bytes recorded as its tables.
    fn with_tables(bytes: &[u8], table_len: u64) -> PackageManifest {
        let mut manifest = with_content(bytes);
        manifest.mpak_roots = vec![crate::MpakRoot {
            path: "content/base.mpak".into(),
            root: Digest::ZERO,
            signed: false,
            table_len: Some(table_len),
        }];
        manifest.seal().unwrap();
        manifest
    }

    /// Each chunk of the content package with its byte range.
    fn content_chunks(manifest: &PackageManifest) -> Vec<(Digest, Range<u64>)> {
        let mut offset = 0;
        manifest
            .file("content/base.mpak")
            .unwrap()
            .chunks
            .iter()
            .map(|chunk| {
                let range = offset..offset + u64::from(chunk.size);
                offset = range.end;
                (chunk.hash, range)
            })
            .collect()
    }

    #[test]
    fn package_tables_come_at_boot_and_the_current_cell_before_the_rest() {
        let data = noise(4 * 1024 * 1024, 5);
        let manifest = with_tables(&data, 40_000);
        let chunks = content_chunks(&manifest);
        assert!(chunks.len() > 8);
        let cell = 2_000_000..2_100_000;
        let mut focus = PatchFocus::new();
        focus.add_span("content/base.mpak", cell.clone());
        focus.add_span("content/base.mpak", 7..7);
        let plan = PatchPlan::plan_with(None, &manifest, &focus).unwrap();
        let phase_of = |hash: &Digest| {
            plan.download
                .iter()
                .find(|chunk| chunk.hash == *hash)
                .unwrap()
                .phase
        };
        for (hash, range) in &chunks {
            let expected = if range.start < 40_000 {
                PatchPhase::Boot
            } else if range.start < cell.end && cell.start < range.end {
                PatchPhase::CurrentCell
            } else {
                PatchPhase::Rest
            };
            assert_eq!(phase_of(hash), expected, "{range:?}");
        }
        assert!(plan.phase_bytes(PatchPhase::CurrentCell) >= cell.end - cell.start);
        let phases: Vec<PatchPhase> = plan.download.iter().map(|chunk| chunk.phase).collect();
        assert!(phases.is_sorted(), "Boot, then CurrentCell, then Rest");
        assert_eq!(
            plan.phase(PatchPhase::Boot).count()
                + plan.phase(PatchPhase::CurrentCell).count()
                + plan.phase(PatchPhase::Rest).count(),
            plan.download.len()
        );

        // Without a focus nothing is CurrentCell, and a manifest without table lengths puts
        // every package chunk in Rest, as before.
        let plain = PatchPlan::plan(None, &manifest).unwrap();
        assert_eq!(plain.phase_bytes(PatchPhase::CurrentCell), 0);
        let old_style = with_content(&data);
        let plan = PatchPlan::plan(None, &old_style).unwrap();
        assert!(plan
            .download
            .iter()
            .filter(|chunk| chunk.path == "content/base.mpak")
            .all(|chunk| chunk.phase == PatchPhase::Rest));
    }

    #[test]
    fn a_chunk_needed_twice_downloads_once_in_its_earliest_phase() {
        // The same bytes twice: the second copy's chunks repeat the first's.
        let half = noise(1024 * 1024, 6);
        let mut data = half.clone();
        data.extend_from_slice(&half);
        let manifest = with_tables(&data, 0);
        let chunks = content_chunks(&manifest);
        let (repeated, late) = chunks
            .iter()
            .rev()
            .find(|(hash, range)| {
                range.start >= half.len() as u64
                    && chunks.iter().filter(|(other, _)| other == hash).count() > 1
            })
            .cloned()
            .expect("a chunk repeats in the second half");
        let mut focus = PatchFocus::new();
        focus.add_span("content/base.mpak", late.clone());
        let plan = PatchPlan::plan_with(None, &manifest, &focus).unwrap();
        let entries: Vec<&ChunkDownload> = plan
            .download
            .iter()
            .filter(|chunk| chunk.hash == repeated)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].phase, PatchPhase::CurrentCell);
        let unique: HashSet<Digest> = chunks.iter().map(|(hash, _)| *hash).collect();
        let content_bytes: u64 = plan
            .download
            .iter()
            .filter(|chunk| unique.contains(&chunk.hash))
            .map(|chunk| u64::from(chunk.size))
            .sum();
        assert!(content_bytes < data.len() as u64, "repeats download once");
    }

    #[test]
    fn a_current_cell_in_a_file_the_build_lacks_is_refused() {
        let manifest = with_content(&noise(100_000, 7));
        let mut focus = PatchFocus::new();
        focus.add_span("content/other.mpak", 0..10);
        assert!(matches!(
            PatchPlan::plan_with(None, &manifest, &focus),
            Err(PackageError::Invalid(_))
        ));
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
