//! A bake as one of the asset pipeline's source generators (PROC-22): every cook runs every
//! `.procbake.ron` before it reads its sources, so a changed graph, override file or source
//! raster re-bakes in the ordinary cook, and each baked file is recorded in the asset database
//! with the provenance of its bytes.

use std::sync::Arc;

use euc_asset_pipeline::{GenerateCtx, GeneratedFile, SourceGenerator};
use euc_procgen::{source_assets, EvalConfig, NodeRegistry, ProcDdc, ProcGraph};

use crate::sets::FIELD_EXTENSION;
use crate::{BakeFiles, BakeSpec, Baker, OverrideSet};

/// The extension of a bake file the generator runs on.
pub const BAKE_EXTENSION: &str = BakeSpec::EXTENSION;
/// The asset type of a baked `.procfield` in the asset database. No importer reads it and no
/// package carries it: it is source data for other tools (terrain's writer, the next stage of a
/// graph). Baked `.procset.ron` files and the manifest are RON, so they are data like any RON
/// source.
pub const FIELD_TYPE: &str = "euc.procgen.field";
/// The generator's name in cook reports, and the importer of the records it makes.
pub const GENERATOR_NAME: &str = "procgen.bake";
/// The licence a baked file gets when neither its bake file nor its graph has one recorded:
/// the database's licence rule then reports it.
pub const NO_LICENCE: &str = "NOASSERTION";

/// Runs bake files in the cook: register it with `Cooker::add_generator`. It bakes on the
/// cook's step runner, so an unchanged bake is one cache read and writes nothing, with node
/// results in the cook's cache too (PROC-04).
pub struct BakeGenerator {
    registry: Arc<NodeRegistry>,
    config: EvalConfig,
}

impl BakeGenerator {
    /// A generator that knows the node types in `registry`: the built-in nodes, the offline
    /// nodes and a game's own.
    pub fn new(registry: Arc<NodeRegistry>) -> Self {
        Self {
            registry,
            config: EvalConfig::default(),
        }
    }

    /// The tile size bakes evaluate in (`procgen.tile_size_m`); the bytes do not depend on it.
    pub fn with_config(mut self, config: EvalConfig) -> Self {
        self.config = config;
        self
    }
}

/// The folder of a content path, with its trailing `/`, or empty at the content root.
fn folder(path: &str) -> &str {
    match path.rfind('/') {
        Some(at) => &path[..=at],
        None => "",
    }
}

fn text(ctx: &GenerateCtx<'_>, path: &str) -> Result<String, String> {
    String::from_utf8(ctx.read(path)?).map_err(|_| format!("{path} is not UTF-8"))
}

/// The licence of the baked files: the bake file's, the graph's, or both when they differ.
fn licence(ctx: &GenerateCtx<'_>, bake: &str, graph: &str) -> String {
    match (ctx.licence_of(bake), ctx.licence_of(graph)) {
        (Some(a), Some(b)) if a != b => format!("({a}) AND ({b})"),
        (Some(a), _) | (None, Some(a)) => a,
        (None, None) => NO_LICENCE.to_string(),
    }
}

impl SourceGenerator for BakeGenerator {
    fn name(&self) -> &str {
        GENERATOR_NAME
    }

    fn reads(&self, path: &str) -> bool {
        path.len() > BAKE_EXTENSION.len() + 1 && path.ends_with(&format!(".{BAKE_EXTENSION}"))
    }

    /// Reads the bake file, its graph, the override file `<name>.procoverrides.ron` beside it
    /// (none is no overrides), every source raster the graph names and every layer file the
    /// override file names (beside it), bakes, and returns each baked file beside the bake file
    /// with its `Origin::Procedural` entry.
    fn generate(&self, ctx: &GenerateCtx<'_>, path: &str) -> Result<Vec<GeneratedFile>, String> {
        let spec = BakeSpec::from_ron(&text(ctx, path)?).map_err(|e| e.to_string())?;
        let graph = ProcGraph::from_ron(&text(ctx, &spec.graph)?)
            .map_err(|e| format!("{}: {e}", spec.graph))?;
        let dir = folder(path);
        let overrides_path = format!("{dir}{}.{}", spec.name, OverrideSet::EXTENSION);
        let overrides = if ctx.exists(&overrides_path) {
            OverrideSet::from_ron(&text(ctx, &overrides_path)?)
                .map_err(|e| format!("{overrides_path}: {e}"))?
        } else {
            OverrideSet::empty(&spec.name)
        };
        let mut files = BakeFiles::new();
        for (_, asset) in source_assets(&graph).map_err(|e| e.to_string())? {
            files.insert(&asset, ctx.read(&asset)?);
        }
        for name in overrides.files() {
            files.insert(name, ctx.read(&format!("{dir}{name}"))?);
        }
        let baker = Baker::new(ctx.step_runner(), &self.registry)
            .with_proc_ddc(Arc::new(ProcDdc::new(ctx.ddc())))
            .with_config(self.config);
        let result = baker
            .bake_with(&spec, &graph, &overrides, &files)
            .map_err(|e| e.to_string())?;
        let licence = licence(ctx, path, &spec.graph);
        let entries = result.provenance(&licence);
        Ok(result
            .files
            .into_iter()
            .zip(entries)
            .map(|(file, (_, entry))| GeneratedFile {
                type_id: if file.path.ends_with(&format!(".{FIELD_EXTENSION}")) {
                    FIELD_TYPE.to_string()
                } else {
                    euc_asset_db::types::DATA.to_string()
                },
                path: format!("{dir}{}", file.path),
                bytes: file.bytes,
                origin: entry.origin,
                licence: entry.licence,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bake_files_and_their_folders() {
        let generator = BakeGenerator::new(Arc::new(NodeRegistry::new()));
        assert!(generator.reads("world/zone.procbake.ron"));
        assert!(generator.reads("zone.procbake.ron"));
        assert!(!generator.reads(".procbake.ron"));
        assert!(!generator.reads("world/zone.procgraph.ron"));
        assert!(!generator.reads("world/zone.procbake.ron.meta"));
        assert_eq!(folder("world/a/zone.procbake.ron"), "world/a/");
        assert_eq!(folder("zone.procbake.ron"), "");
    }
}
