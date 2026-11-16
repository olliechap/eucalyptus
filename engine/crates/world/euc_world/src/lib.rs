//! `euc_world`: world partition. The world is a square grid of **cells** in levels, each level
//! twice the size of the one below, and every placed object belongs to exactly one cell.
//!
//! Built so far: the cell grid ([`GridDesc`], [`CellId`], loose assignment; WPART-01), the
//! cooked world manifest ([`WorldManifest`]; WPART-02), the cell state machine over an IO trait
//! ([`CellStreamer`], [`CellIo`], [`ScriptedIo`], [`IoBridge`]; WPART-03), streaming sources and
//! the planner ([`StreamingSource`], [`StreamingPlanner`]; WPART-04), and activation: entity
//! payloads spawned a slice at a time and other modules' payload kinds ([`Activation`],
//! [`CellPayloadKind`], [`EntityPayload`]), with [`WorldPartition`] running all of it once a
//! tick (WPART-06). Look-ahead, HLOD, origin rebasing, data layer switching, level instances
//! and the spatial index are later work packages.
//!
//! Axes: the grid lies on the ground plane. A cell's `x` runs along world X and its `y` along
//! world Z; world Y is up and only vertical slabs divide it.

#![forbid(unsafe_code)]

mod activate;
mod bridge;
mod entities;
mod grid;
pub mod manifest;
mod partition;
mod planner;
mod scripted;
mod stream;
mod types;

pub use activate::{Activation, ActivationCounters, CellPayloadKind, WorldActivator};
pub use bridge::IoBridge;
pub use entities::{
    EntityPayload, PayloadComponent, ENTITIES_KIND, ENTITY_PAYLOAD_HEADER_LEN,
    ENTITY_PAYLOAD_MAGIC, ENTITY_PAYLOAD_VERSION,
};
pub use grid::{CellAssignment, CellId, CellRange, GridDesc};
pub use manifest::{
    payload_kind_hash, CellRecord, ManifestLayer, PayloadRecord, WorldManifest, CELL_FLAG_VERTICAL,
    MANIFEST_VERSION, MAX_LAYERS,
};
pub use partition::WorldPartition;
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
