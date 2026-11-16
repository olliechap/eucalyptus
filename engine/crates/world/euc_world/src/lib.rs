//! `euc_world`: world partition. The world is a square grid of **cells** in levels, each level
//! twice the size of the one below, and every placed object belongs to exactly one cell.
//!
//! Built so far (WPART-01): the cell grid. A [`GridDesc`] describes one world's grid, a
//! [`CellId`] names a cell in 64 bits, and [`GridDesc::assign`] picks the one cell an object's
//! streaming bounds belong to (the loose hierarchical grid, WORLD-D1). The plain-data types the
//! rest of the module is written against are here too: [`CellState`], [`Fidelity`],
//! [`DataLayerId`], [`LayerState`], [`OriginShift`] and the cell events, [`PartitionConfig`] and
//! [`WorldError`]. Nothing streams yet: the manifest, the state machine, the planner, activation,
//! HLOD, origin rebasing and the spatial index are later work packages, and the types that need
//! them (`WorldPartition`, `StreamingSource`, `CellPayloadKind`, `SpatialQuery`, `HlodSet`,
//! `LevelInstance`) arrive with them.
//!
//! Axes: the grid lies on the ground plane. A cell's `x` runs along world X and its `y` along
//! world Z; world Y is up and only vertical slabs divide it.

#![forbid(unsafe_code)]

mod bridge;
mod grid;
pub mod manifest;
mod planner;
mod scripted;
mod stream;
mod types;

pub use bridge::IoBridge;
pub use grid::{CellAssignment, CellId, CellRange, GridDesc};
pub use manifest::{
    payload_kind_hash, CellRecord, ManifestLayer, PayloadRecord, WorldManifest, CELL_FLAG_VERTICAL,
    MANIFEST_VERSION, MAX_LAYERS,
};
pub use planner::{
    gather_sources, MotionModel, PlanStats, PlannerConfig, PlannerSource, StreamingPlanner,
    StreamingSource,
};
pub use scripted::{IoEvent, ScriptedIo};
pub use stream::{
    ActivationBudget, CellActivator, CellIo, CellStreamer, CellTransition, IoPoll, IoTicket,
    LoadedPayload, PayloadRequest, StepProgress, StreamConfig, StreamCounters,
};
pub use types::{
    CellActivated, CellDeactivated, CellState, DataLayerId, DataLayerKind, Fidelity, InteriorId,
    LayerState, OriginShift, PartitionConfig, PartitionRole, PortalId, SourcePriority, WorldError,
};
