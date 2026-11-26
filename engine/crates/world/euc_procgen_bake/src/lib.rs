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
//! Tools and the cook farm link this crate; a game never does.

#![forbid(unsafe_code)]

mod bake;
mod error;
mod manifest;
mod overrides;
mod sets;
mod spec;

pub use bake::{BakeResult, BakedFile, Baker, BAKE_STEP, BAKE_STEP_VERSION, MANIFEST_FILE};
pub use error::BakeError;
pub use manifest::{BakeManifest, ManifestNode, ManifestOutput, MANIFEST_VERSION};
pub use overrides::{
    Issue, LockedElement, Nearest, OverrideReport, OverrideSet, Patch, PatchIssue, PatchOp,
};
pub use sets::{
    BakedElements, BakedField, BakedPlacement, BakedPoint, BakedSet, BakedSpline, BakedVertex,
    ElementId, FieldKind, FIELD_EXTENSION, SET_EXTENSION,
};
pub use spec::{BakeOutput, BakeSpec, DEFAULT_DRIFT_M};
