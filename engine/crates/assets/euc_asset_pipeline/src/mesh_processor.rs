//! Mesh processors (LGT-30): steps a higher-layer module registers with
//! [`crate::Cooker::add_mesh_processor`] that make sub-assets from each cooked mesh, such as
//! lighting's distance fields and surface cards. The scene cook runs every processor over
//! every mesh after the mesh's own cook and its collider; each output lands beside the mesh at
//! `<kind>/<mesh name>`, in the same package, cached with the scene's other outputs.
//!
//! This is the narrowest form of the spec's processor registry ("Processor plugins"): one hook,
//! after the mesh cook, for steps whose outputs are sub-assets of a mesh. The pipeline never
//! names a processor's types; it checks only that outputs do not collide.

use std::cell::RefCell;

use euc_asset_db::ImporterMeta;

use crate::ddc::StepRunner;
use crate::ir::MeshIr;

/// The sub-asset kinds the scene cook writes itself; no processor may write one.
pub const BUILT_IN_KINDS: [&str; 6] = [
    "mesh",
    "texture",
    "material",
    "skeleton",
    "animation",
    "collider",
];

/// A step that makes sub-assets from each cooked mesh. Its outputs must be a function of the
/// mesh, the scene's importer settings and [`MeshProcessor::key`]: the scene's cache key holds
/// only those.
pub trait MeshProcessor: Send + Sync {
    /// A short name for reports and errors: `lighting.mesh_gi`.
    fn name(&self) -> &str;

    /// What the outputs depend on beyond the mesh and the scene's importer settings: the
    /// processor's version, the versions of the steps it runs and the project settings it
    /// reads. It joins the cache key of every scene.
    fn key(&self) -> Vec<u8>;

    /// The sub-assets made from one cooked mesh; none for a mesh it skips. An error fails the
    /// scene's cook.
    fn process(
        &self,
        ctx: &MeshProcessorCtx<'_>,
        mesh: &MeshProcessorInput<'_>,
    ) -> Result<Vec<MeshProcessorOutput>, String>;
}

/// What a mesh processor can see besides its mesh: the cook's step runner, and where its
/// warnings go.
pub struct MeshProcessorCtx<'a> {
    runner: &'a StepRunner,
    fresh: bool,
    warnings: RefCell<Vec<String>>,
}

impl<'a> MeshProcessorCtx<'a> {
    pub fn new(runner: &'a StepRunner, fresh: bool) -> Self {
        Self {
            runner,
            fresh,
            warnings: RefCell::new(Vec::new()),
        }
    }

    /// A warning, joined to the scene's with the processor's and the mesh's names.
    pub fn warn(&self, message: impl Into<String>) {
        self.warnings.borrow_mut().push(message.into());
    }

    /// The warnings given so far, emptied.
    pub fn take_warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.warnings.borrow_mut())
    }

    /// The cook's step runner: its cache, local and shared, its workers, its double-cook
    /// sample and its host tag ([`crate::Cooker::step_runner`]).
    pub fn runner(&self) -> &StepRunner {
        self.runner
    }

    /// True in [`crate::Cooker::double_cook`]'s passes, which read and write no cache entry: a
    /// processor then makes its outputs without the runner's cache.
    pub fn fresh(&self) -> bool {
        self.fresh
    }
}

/// One mesh of a scene, as the processors see it.
pub struct MeshProcessorInput<'a> {
    /// The mesh as imported, with its joints, weights and morph targets.
    pub mesh: &'a MeshIr,
    /// The mesh's cooked bytes (`MSH2`), as its own artifact holds them.
    pub cooked: &'a [u8],
    /// The scene's importer and its settings.
    pub importer: &'a ImporterMeta,
}

/// One sub-asset made from a mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshProcessorOutput {
    /// The output is the sub-asset `<kind>/<mesh name>`: a lowercase word (`a-z`, `0-9`, `_`)
    /// that no built-in output uses.
    pub kind: &'static str,
    /// Its asset type, such as `euc.mesh_sdf`.
    pub type_id: &'static str,
    pub bytes: Vec<u8>,
}

/// Why a kind may not be written, if it may not.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub(crate) fn check_kind(kind: &str) -> Result<(), String> {
    let word = !kind.is_empty()
        && kind.len() <= 32
        && kind.starts_with(|c: char| c.is_ascii_lowercase())
        && kind
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !word {
        return Err(format!(
            "output kind {kind:?} is not a lowercase word (a-z, 0-9, _)"
        ));
    }
    if BUILT_IN_KINDS.contains(&kind) {
        return Err(format!("output kind {kind:?} is one the scene cook writes"));
    }
    Ok(())
}

/// The bytes the processors add to a scene's cache key, in the order they were added.
pub(crate) fn processors_key(processors: &[std::sync::Arc<dyn MeshProcessor>]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in processors {
        for part in [p.name().as_bytes(), &p.key()] {
            out.extend_from_slice(&(part.len() as u64).to_le_bytes());
            out.extend_from_slice(part);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_lowercase_words_the_scene_cook_does_not_write() {
        for good in ["sdf", "cards", "lod_2", "a"] {
            assert_eq!(check_kind(good), Ok(()), "{good}");
        }
        for bad in [
            "", "Sdf", "2d", "a/b", "a b", "a-b", "mesh", "collider", "skeleton",
        ] {
            assert!(check_kind(bad).is_err(), "{bad}");
        }
        assert!(check_kind(&"x".repeat(33)).is_err());
    }
}
