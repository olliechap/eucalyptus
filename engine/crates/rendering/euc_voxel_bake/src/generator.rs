//! The bake as one of the asset pipeline's source generators (PROC-22): every cook bakes every
//! `.voxbake.ron` before it reads its sources, so a changed image or bake file re-bakes in the
//! ordinary cook, and each baked version is recorded in the asset database with its provenance.

use std::collections::BTreeSet;

use euc_asset_db::{AssetId, Origin};
use euc_asset_pipeline::{GenerateCtx, GeneratedFile, SourceGenerator};

use crate::bake::{VoxelBaker, BAKE_STEP, BAKE_STEP_VERSION};
use crate::spec::{VoxelBakeSpec, BAKE_EXTENSION};

/// The asset type of a baked field (`.voxbaked`, `MVXB`) in the asset database: the pipeline's
/// `.voxbaked` row, which packs the file as it is (APIPE-49).
pub const BAKED_TYPE: &str = euc_asset_db::types::VOXEL_BAKED;
/// The generator's name in cook reports. The records it makes name the pipeline's `voxbaked`
/// importer, the row that reads the path (APIPE-49).
pub const GENERATOR_NAME: &str = "voxel.bake";
/// The licence a baked file gets when neither its bake file nor its images have one recorded:
/// the database's licence rule then reports it.
pub const NO_LICENCE: &str = "NOASSERTION";

/// Runs voxel bake files in the cook: register it with `Cooker::add_generator`. It bakes on the
/// cook's step runner, so an unchanged bake is one cache read and writes nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoxelBakeGenerator;

impl VoxelBakeGenerator {
    pub fn new() -> Self {
        Self
    }
}

/// The licence of the baked file: every distinct licence of the bake file and its images, joined
/// with `AND`, or [`NO_LICENCE`] when none has one.
fn licence(ctx: &GenerateCtx<'_>, paths: &[&str]) -> String {
    let found: BTreeSet<String> = paths.iter().filter_map(|p| ctx.licence_of(p)).collect();
    match found.len() {
        0 => NO_LICENCE.to_string(),
        1 => found.into_iter().next().unwrap_or_default(),
        _ => found
            .iter()
            .map(|l| format!("({l})"))
            .collect::<Vec<_>>()
            .join(" AND "),
    }
}

impl SourceGenerator for VoxelBakeGenerator {
    fn name(&self) -> &str {
        GENERATOR_NAME
    }

    fn reads(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        name.len() > BAKE_EXTENSION.len() + 1 && name.ends_with(&format!(".{BAKE_EXTENSION}"))
    }

    /// Reads the bake file and its images, bakes, and returns the baked file beside the bake
    /// file with its `Origin::Procedural` entry: the bake file as its graph, seed 0, the step's
    /// cache key as its hash (every input bound in), and the step and its version.
    fn generate(&self, ctx: &GenerateCtx<'_>, path: &str) -> Result<Vec<GeneratedFile>, String> {
        let text =
            String::from_utf8(ctx.read(path)?).map_err(|_| format!("{path} is not UTF-8"))?;
        let spec = VoxelBakeSpec::from_ron(&text).map_err(|e| format!("{path}: {e}"))?;
        let baked = VoxelBaker::new(ctx.step_runner())
            .bake(&spec, &|p| ctx.read(p))
            .map_err(|e| format!("{path}: {e}"))?;
        let mut paths = vec![path];
        paths.extend(spec.inputs());
        Ok(vec![GeneratedFile {
            path: spec.baked_path(path),
            bytes: baked.bytes,
            origin: Origin::Procedural {
                graph: AssetId::from_path(path),
                seed: 0,
                graph_hash: baked.key.to_hex(),
                node: String::new(),
                step: format!("{BAKE_STEP}@{BAKE_STEP_VERSION}"),
            },
            licence: licence(ctx, &paths),
            type_id: BAKED_TYPE.to_string(),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bake_files_by_name() {
        let g = VoxelBakeGenerator::new();
        assert!(g.reads("maps/island.voxbake.ron"));
        assert!(g.reads("island.voxbake.ron"));
        assert!(!g.reads(".voxbake.ron"));
        assert!(!g.reads("maps/.voxbake.ron"));
        assert!(!g.reads("maps/island.voxbaked"));
        assert!(!g.reads("maps/island.voxbake.ron.meta"));
        assert!(!g.reads("maps/island.procbake.ron"));
    }
}
