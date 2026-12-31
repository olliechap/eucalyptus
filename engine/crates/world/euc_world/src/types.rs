//! Plain-data types of the partition's public API. None of them does anything yet: the work
//! packages that drive them are named on each.

use euc_ecs::Event;
use euc_math::WorldPos;

use crate::CellId;

/// Where a cell is in its lifecycle (WPART-03 drives the transitions).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CellState {
    Unloaded,
    Requested,
    Loaded,
    Activating,
    Active,
    Deactivating,
    Unloading,
}

/// How much of a cell is wanted or shown: nothing, a merged stand-in (`Hlod(1)` is the most
/// detailed), or the full content (WPART-04 chooses it).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Fidelity {
    None,
    Hlod(u8),
    Full,
}

/// A data layer of a world: content that adds to or replaces base cell content (WPART-10).
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, serde::Serialize, serde::Deserialize,
)]
pub struct DataLayerId(pub u32);

/// What a data layer is for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub enum DataLayerKind {
    Base,
    TimeOfDay,
    Mission,
    Seasonal,
    DestructionState,
    Custom,
}

/// Run-time state of a data layer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub enum LayerState {
    Inactive,
    Loaded,
    Active,
}

/// A door or opening between an interior and the cell outside it (WPART-15).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct PortalId(pub u32);

/// A set of interior cells attached to an exterior cell (WPART-15).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct InteriorId(pub u32);

/// Who a streaming source streams for; the planner ranks requests by it (WPART-04).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SourcePriority {
    Player,
    Cinematic,
    Camera,
    Server,
    Editor,
}

/// What kind of process the partition runs in. A server streams gameplay payloads only.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PartitionRole {
    Client,
    Server,
    Editor,
}

/// Streaming limits for one partition. The defaults are the defaults of
/// `world.max_resident_cells`, `world.stream_inflight_mb` and `world.activate_slice_entities`;
/// nothing reads the settings yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PartitionConfig {
    pub role: PartitionRole,
    pub max_resident_cells: u32,
    pub stream_inflight_bytes: u64,
    pub activate_slice_entities: u32,
}

impl Default for PartitionConfig {
    fn default() -> Self {
        Self {
            role: PartitionRole::Client,
            max_resident_cells: 6_000,
            stream_inflight_bytes: 512 * 1024 * 1024,
            activate_slice_entities: 2_000,
        }
    }
}

/// The local origin moved. Published at a tick boundary; every consumer rebases its `f32` state
/// in the same tick (WPART-07 publishes it).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct OriginShift {
    pub old_origin: WorldPos,
    pub new_origin: WorldPos,
    pub tick: u64,
}

impl Event for OriginShift {}

/// A cell finished activating (WPART-06 sends it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellActivated {
    pub cell: CellId,
}

impl Event for CellActivated {}

/// A cell finished deactivating (WPART-06 sends it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellDeactivated {
    pub cell: CellId,
}

impl Event for CellDeactivated {}

/// Errors from the partition.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum WorldError {
    /// A [`crate::GridDesc`] that no world can use.
    #[error("bad cell grid: {0}")]
    BadGrid(String),
    /// A `world.*` setting whose value the partition cannot use.
    #[error("setting {key} has the unusable value {value}")]
    BadSetting { key: &'static str, value: String },
    /// A world manifest that is damaged, or written by another version.
    #[error("bad world manifest: {0}")]
    BadManifest(String),
    /// Data layer records that cannot be used, or a layer switch that is not allowed.
    #[error("bad data layers: {0}")]
    BadLayers(String),
    /// Level instances that do not expand: a level that is missing or damaged, or an override
    /// that is not a patch.
    #[error("bad level instances: {0}")]
    BadInstances(String),
    #[error("cell {cell:?} payload '{kind}' failed to decode: {reason}")]
    PayloadDecode {
        cell: CellId,
        kind: &'static str,
        reason: String,
    },
    /// Static lights or captures no payload may hold, or a damaged payload of them (LGT-68).
    #[error("bad static lighting: {0}")]
    BadStaticLighting(String),
    /// A cell delta that is damaged or malformed, or a persistence call made at the wrong
    /// time (WPART-13).
    #[error("bad cell delta: {0}")]
    BadDelta(String),
    /// A cell delta written by a newer build: its layout version is past
    /// [`crate::CELL_DELTA_VERSION`] (WPART-37). Not damage: a game can say the save is from a
    /// newer version rather than offer to delete it.
    #[error("cell delta version {found} is newer than {supported}")]
    DeltaTooNew { found: u16, supported: u16 },
    #[error("level instance nesting exceeds depth {0}")]
    InstanceDepth(u8),
    #[error("streaming budget exceeded: {0}")]
    Budget(String),
}
