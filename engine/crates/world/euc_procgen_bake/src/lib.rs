//! `euc_procgen_bake`: the procedural generation bake.
//!
//! A bake ([`BakeSpec`], a `.procbake.ron` file) runs a graph over a region with a seed and
//! writes chosen output pins as files: element sets (points, placements, splines) as
//! `.procset.ron` and height fields and masks as `.procfield`. It is a Strict cook step
//! ([`BAKE_STEP`]), so the bytes are the same on every machine, worker count and tile size,
//! and a bake whose inputs did not change is a cache hit.
//!
//! Beside the files a manifest ([`BakeManifest`]) records what made each one: the graph's path
//! and content hash, the seed, the region, the exposed parameter values, every node an output
//! reads with its type, version and key, and the override file.
//!
//! A person's edits to generated elements are patches ([`OverrideSet`], a `.procoverrides.ron`
//! file beside the bake file), keyed by the output pin and the element's
//! [`OutputElementId`](euc_procgen::OutputElementId), which a re-bake cannot renumber. Every
//! bake applies them again; a patch whose element is gone, or now stands somewhere else, is
//! reported ([`OverrideReport`]) with the nearest element as a suggestion, never applied to a
//! guess.
//!
//! An output can also be written into terrain's source data (PROC-21): a height field into
//! source tiles' heights, a mask into a layer's weights, placements into foliage placements
//! ([`TerrainTarget`], [`BakeResult::write_terrain`]), and splines into terrain roads styled by
//! tag (PROC-20). Terrain's writers replace only what the bake wrote before and nobody has
//! changed since, so hand sculpting, painting and road edits survive a re-bake.
//!
//! A bake runs in the ordinary cook: [`BakeGenerator`] is one of the asset pipeline's source
//! generators, so every cook runs every bake file first, writes only the files whose bytes
//! changed, and records each version in the asset database with an `Origin::Procedural` entry
//! naming the graph, its hash, the seed, the node and the step (PROC-22).
//!
//! [`reference`](mod@reference) is the P4 reference world (PROC-11): engine test content baked and cooked end
//! to end, with golden hashes, for benches and gates to load.
//!
//! Tools and the cook farm link this crate; a game never does.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod bake;
mod error;
mod generator;
mod inputs;
mod layers;
mod manifest;
mod overrides;
pub mod reference;
mod sets;
mod spec;
mod terrain;

#[cfg(feature = "tools")]
pub use agent_surface::{ProcgenSurface, MAX_EVALS, MAX_PREVIEW_SAMPLES};
pub use bake::{BakeResult, BakedFile, Baker, BAKE_STEP, BAKE_STEP_VERSION, MANIFEST_FILE};
pub use error::BakeError;
pub use generator::{BakeGenerator, BAKE_EXTENSION, FIELD_TYPE, GENERATOR_NAME, NO_LICENCE};
pub use inputs::BakeFiles;
pub use layers::{FieldDelta, Held, Layer, LayerIssue, LayerProblem, LockRegion};
pub use manifest::{BakeManifest, ManifestInput, ManifestNode, ManifestOutput, MANIFEST_VERSION};
pub use overrides::{
    Issue, LockedElement, Nearest, OverrideReport, OverrideSet, Patch, PatchIssue, PatchOp,
};
pub use sets::{
    BakedElements, BakedField, BakedPlacement, BakedPoint, BakedSet, BakedSpline, BakedVertex,
    ElementId, FieldKind, FIELD_EXTENSION, SET_EXTENSION,
};
pub use spec::{
    BakeOutput, BakeSpec, RoadStyle, StyleProfilePoint, TerrainTarget, DEFAULT_DRIFT_M,
    MAX_SUPERELEVATION,
};
pub use terrain::{
    superelevation, FoliageIssue, SplineIssue, TerrainBake, TerrainWrite, GRAVITY_MPS2,
    TERRAIN_RECORD_FILE,
};
