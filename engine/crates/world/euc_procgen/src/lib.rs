//! `euc_procgen`: procedural generation as typed node graphs.
//!
//! A [`ProcGraph`] is an asset: nodes of registered types, edges between their pins, and
//! parameters it exposes to the editor and to agents. A node is a pure function of its inputs,
//! its parameters and a [`GenContext`]; a [`NodeRegistry`] holds the node types, built in or
//! added by a game plugin, behind the [`ProcNode`] trait.
//!
//! What is here so far: the graph asset and its `.procgraph.ron` format, the content hash
//! caches key on, the node trait and registry, the context with its random streams, the sample
//! lattice ([`GridRect`], [`TileKey`]) generation is laid out on (PROC-01), and the compiler
//! ([`compile`]), which checks a graph against the registry and orders it for evaluation
//! (PROC-02), and the tiled [`Evaluator`], which runs a compiled graph over a region on kernel
//! jobs with an in-memory [`ProcCache`] (PROC-03) and, for offline runs, the derived-data cache
//! behind it ([`ProcDdc`], PROC-04), and the first of the node library in [`nodes`]: noise, remaps,
//! blends, terraces and slope, curvature and distance masks (PROC-05). [`gate`] is the tiling
//! check every node must pass.
//!
//! # Determinism
//!
//! The same graph, seed and inputs give the same bytes on every machine. Nothing here reads a
//! clock or iterates a hashed container. Random numbers come from [`GenContext::rng`] (one
//! stream per node and tile) or [`GenContext::hash_rng`] (keyed by lattice position, the form a
//! tiled node needs so its output does not depend on how the domain was cut into tiles).

#![forbid(unsafe_code)]

pub mod city;
mod compile;
mod context;
mod ddc;
mod domain;
mod error;
mod evaluator;
mod field;
pub mod gate;
pub mod geom2d;
mod graph;
mod ids;
mod node;
pub mod nodes;
mod params;
mod points;
mod registry;
mod sources;
mod splines;
mod value;

pub use compile::{
    compile, diagnose, CompileOptions, CompiledGraph, CompiledNode, InputSource, NodeKey,
    MAX_HALO_SAMPLES,
};
pub use context::{EvalMode, GenContext};
pub use ddc::{ProcDdc, ProcDdcStats, PROC_DDC_STEP, PROC_DDC_VERSION};
pub use domain::{GridRect, TileKey};
pub use error::{AnchorProblem, ProcError};
pub use evaluator::{
    CancelToken, EvalConfig, EvalRequest, Evaluator, GenOutput, GenStats, NodeStats, ProcCache,
    TILE_SIZE_M,
};
pub use field::{Field, MAX_FIELD_SAMPLES};
pub use graph::{Edge, ExposedParam, GraphHash, GraphMode, NodeInstance, ProcGraph};
pub use ids::{EdgeId, NodeStableId, NodeTypeName, PinRef};
pub use node::{
    NodeDesc, NodeInputs, NodeOutputs, NodeScope, ParamDesc, PinData, PinDesc, PinType, ProcNode,
};
pub use params::{ParamKind, ParamValue, Params};
pub use points::{
    Located, OutputElementId, Placement, PlacementSet, PointSet, ScatterPoint, SpatialSet,
};
pub use registry::NodeRegistry;
pub use sources::{
    hash_hex, is_source_node, source_assets, SourceInputs, SourceRaster, SOURCE_ASSET_PARAM,
    SOURCE_HASH_PARAM, SOURCE_NODE_NAMES,
};
pub use splines::{GenSpline, SplineClass, SplineSet, SplineVertex};
