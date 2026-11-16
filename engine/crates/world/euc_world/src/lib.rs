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
//! The spatial index (WPART-12): a [`SpatialIndex`] is a loose quadtree of entity bounds on the
//! same grid, a few levels finer, updated one entry at a time, and [`SpatialQuery`] is the coarse
//! query interface over it: the cell at a point, the cells a box or a ray touches, and the
//! entities in a sphere, a box or a [`WorldFrustum`] or nearest a point, always in entity order.
//!
//! HLOD (WPART-08): [`HlodDesc`] is the cooked descriptor of the proxy that stands in for a
//! cell's descendants, and [`HLOD_MESH_KIND`] and [`HLOD_DESC_KIND`] are the proxy's two
//! payloads in the manifest. The cook writes them; nothing here selects or draws one yet.
//!
//! Axes: the grid lies on the ground plane. A cell's `x` runs along world X and its `y` along
//! world Z; world Y is up and only vertical slabs divide it.

#![forbid(unsafe_code)]

mod bridge;
mod grid;
mod hlod;
pub mod manifest;
mod planner;
mod scripted;
mod spatial;
mod stream;
mod types;

pub use bridge::IoBridge;
pub use grid::{CellAssignment, CellId, CellRange, GridDesc};
pub use hlod::{
    hlod_origin, HlodDesc, HLOD_DESC_KIND, HLOD_DESC_MAGIC, HLOD_DESC_VERSION, HLOD_MESH_KIND,
};
pub use manifest::{
    payload_kind_hash, CellRecord, ManifestLayer, PayloadRecord, WorldManifest, CELL_FLAG_VERTICAL,
    MANIFEST_VERSION, MAX_LAYERS,
};
pub use planner::{
    gather_sources, MotionModel, PlanStats, PlannerConfig, PlannerSource, StreamingPlanner,
    StreamingSource,
};
pub use scripted::{IoEvent, ScriptedIo};
pub use spatial::{
    distance_squared_to_bounds, CellRayHit, QueryMask, SpatialEntry, SpatialIndex,
    SpatialIndexStats, SpatialQuery, WorldFrustum, WorldPlane,
};
pub use stream::{
    ActivationBudget, CellActivator, CellIo, CellStreamer, CellTransition, IoPoll, IoTicket,
    LoadedPayload, PayloadRequest, StepProgress, StreamConfig, StreamCounters,
};
pub use types::{
    CellActivated, CellDeactivated, CellState, DataLayerId, DataLayerKind, Fidelity, InteriorId,
    LayerState, OriginShift, PartitionConfig, PartitionRole, PortalId, SourcePriority, WorldError,
};
