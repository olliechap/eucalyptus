//! `euc_world`: world partition. The world is a square grid of **cells** in levels, each level
//! twice the size of the one below, and every placed object belongs to exactly one cell.
//!
//! Built so far: the cell grid ([`GridDesc`], [`CellId`], loose assignment; WPART-01), the
//! cooked world manifest ([`WorldManifest`]; WPART-02), the cell state machine over an IO trait
//! ([`CellStreamer`], [`CellIo`], [`ScriptedIo`], [`IoBridge`]; WPART-03), streaming sources and
//! the planner ([`StreamingSource`], [`StreamingPlanner`]; WPART-04), and activation: entity
//! payloads spawned a slice at a time and other modules' payload kinds ([`Activation`],
//! [`CellPayloadKind`], [`EntityPayload`]), with [`WorldPartition`] running all of it once a
//! tick (WPART-06), look-ahead for moving sources ([`lookahead_samples`]; WPART-05), and the
//! spatial index ([`SpatialIndex`], [`SpatialQuery`]; WPART-12). HLOD, origin rebasing, data
//! layer switching and level instances are later work packages.
//!
//! The spatial index (WPART-12): a [`SpatialIndex`] is a loose quadtree of entity bounds on the
//! same grid, a few levels finer, updated one entry at a time, and [`SpatialQuery`] is the coarse
//! query interface over it: the cell at a point, the cells a box or a ray touches, and the
//! entities in a sphere, a box or a [`WorldFrustum`] or nearest a point, always in entity order.
//!
//! Static meshes (REND-31): [`StaticMeshes`] is the cooked payload ([`STATIC_MESHES_KIND`]) of a
//! cell's meshes that never move; `euc_world_render` draws them as compact static instances.
//!
//! HLOD (WPART-08): [`HlodDesc`] is the cooked descriptor of the proxy that stands in for a
//! cell's descendants, and [`HLOD_MESH_KIND`] and [`HLOD_DESC_KIND`] are the proxy's two
//! payloads in the manifest. The cook writes them. [`HlodRuntime`] (WPART-09) keeps the proxies
//! near the sources resident, shows one per region whose content is not live, fades them, and
//! holds a released cell until its proxy is on screen. Nothing here draws one.
//!
//! Data layers (WPART-10): a [`DataLayerTable`] holds each layer's record, condition and
//! state; [`CellStreamer::set_layer_state`] makes cells follow, and a cell that is already
//! active gets or loses one layer's content as a diff, with its base content untouched.
//!
//! Level instances (WPART-11): a cooked level ([`LevelPayload`]) is placed many times by
//! [`InstanceRecord`]s with a transform and overrides; activation spawns each instance's
//! entities with guids derived from the instance's, so one cooked payload serves them all.
//!
//! Interiors and portals (WPART-15): an interior is keyed to an exterior host cell and joined
//! to the exterior and other interiors by portals ([`InteriorRecord`], [`PortalRecord`] in the
//! manifest). [`PortalGraph`] holds the graph and door state; the planner searches it from each
//! source and the streamer loads and activates interiors as a diff on their active host.
//!
//! Persistence hooks (WPART-13): with [`Activation::enable_persistence`], a cell that unloads
//! leaves a [`CellDelta`] (entities removed, components changed as patches, entities added),
//! and a cell that loads is spawned with it applied. [`CellDeltas`] is the plain data a save
//! system writes and reads back.
//!
//! Axes: the grid lies on the ground plane. A cell's `x` runs along world X and its `y` along
//! world Z; world Y is up and only vertical slabs divide it.

#![forbid(unsafe_code)]

mod activate;
mod bridge;
mod debug;
mod entities;
mod grid;
mod hlod;
mod hlod_runtime;
mod indoors;
mod instance;
mod layers;
pub mod manifest;
mod origin;
mod partition;
mod planner;
mod plugin;
mod portal;
mod scripted;
mod settings;
mod spatial;
mod static_lighting;
mod static_mesh;
mod stats;
mod stream;
mod types;
mod view;

pub use activate::{
    Activation, ActivationCounters, CellLayerActivated, CellLayerDeactivated, CellMemoryRow,
    CellPayloadKind, CellStaging, KindBytes, StagedSlice, WorldActivator, WorldMemory,
};
// Persistence hooks (WPART-13).
pub use activate::{
    cell_delta_migrations, CellDelta, CellDeltas, DeltaRead, PersistCounters, SharedDelta,
    CELL_DELTA_TYPE_PATH, CELL_DELTA_VERSION,
};
pub use bridge::IoBridge;
pub use debug::{draw_debug_cells, DebugCell, DebugLookahead};
pub use entities::{
    component_layout_hash, EntityPayload, PayloadComponent, ENTITIES_KIND,
    ENTITY_PAYLOAD_HEADER_LEN, ENTITY_PAYLOAD_MAGIC, ENTITY_PAYLOAD_VERSION, LAYOUT_UNRECORDED,
};
pub use grid::{CellAssignment, CellId, CellRange, GridDesc};
pub use hlod::{
    hlod_origin, is_hlod_atlas_px, HlodAtlas, HlodDesc, HlodImpostor, HLOD_ATLAS_KIND,
    HLOD_ATLAS_MAGIC, HLOD_ATLAS_MAX_PX, HLOD_ATLAS_MIN_PX, HLOD_ATLAS_VERSION, HLOD_DESC_KIND,
    HLOD_DESC_MAGIC, HLOD_DESC_VERSION, HLOD_MESH_KIND,
};
pub use hlod_runtime::{
    has_content, is_hlod_kind, HlodConfig, HlodCounters, HlodDraw, HlodRuntime,
};
pub use instance::{
    derive_instance_guid, expand_instances, instance_layout, ExpandedInstance, ExpandedOverride,
    InstanceExpansion, InstanceList, InstanceOverrideRef, InstancePlacer, InstanceRecord,
    InstanceTransform, LevelInstance, LevelPayload, INSTANCES_KIND, INSTANCE_FORMAT_VERSION,
    INSTANCE_LIST_MAGIC, LEVEL_KIND, LEVEL_MAGIC, MAX_EXPANDED_INSTANCES, MAX_EXPANDED_OVERRIDES,
    MAX_INSTANCE_DEPTH,
};
pub use layers::{
    DataLayer, DataLayerTable, LayerCondition, LayerContext, LayerStateMsg, LAYER_SEASONS,
    MAX_CONDITION_DEPTH,
};
pub use manifest::{
    payload_kind_hash, portal_shape_ok, CellRecord, ManifestLayer, PayloadRecord, WorldManifest,
    CELL_FLAG_VERTICAL, MANIFEST_VERSION, MAX_LAYERS, STATIC_COLLIDERS_KIND,
};
// Interiors and portals (WPART-15).
pub use origin::{update_origin, LocalOrigin, OriginConfig, OriginPolicy, OriginStats};
pub use partition::{PressureInput, WorldPartition, TIMELINE_CAPACITY};
pub use planner::{
    gather_sources, lookahead_samples, InteriorPlanStats, LookaheadSample, MotionModel, PlanStats,
    PlannerConfig, PlannerSource, RegionPin, StreamingPlanner, StreamingSource,
    MAX_LOOKAHEAD_SAMPLES,
};
pub use plugin::{
    WorldPartitionPlugin, WORLD_PARTITION_PLUGIN, WORLD_STREAM_CALLBACK, WORLD_STREAM_ORDER,
};
pub use portal::{
    InteriorConfig, InteriorRecord, InteriorWant, PortalGraph, PortalKind, PortalLink,
    PortalRecord, PORTAL_FLAGS, PORTAL_STARTS_OPEN, PORTAL_STARTS_SEALED,
};
pub use scripted::{IoEvent, ScriptedIo};
pub use settings::{
    PartitionSettings, ACTIVATE_SLICE_SETTING, CELL_ARENA_COMMIT_SETTING,
    CELL_ARENA_RESERVE_SETTING, HLOD_HYSTERESIS_SETTING, INTERIOR_ACTIVATE_RADIUS_SETTING,
    INTERIOR_STREAM_RADIUS_SETTING, LOAD_RADIUS_SETTINGS, LOOKAHEAD_SETTING,
    MAX_RESIDENT_CELLS_SETTING, PORTAL_VIEW_MARGIN_SETTING, REBASE_DISTANCE_SETTING,
    STREAM_INFLIGHT_SETTING, WEB_CELL_ARENA_RESERVE_SETTING,
};
pub use spatial::{
    distance_squared_to_bounds, CellRayHit, QueryMask, SpatialEntry, SpatialIndex,
    SpatialIndexStats, SpatialQuery, WorldFrustum, WorldPlane,
};
pub use static_lighting::{
    room_of, StaticCapture, StaticLight, StaticLightShape, StaticLighting, MAX_STATIC_LIGHTS,
    STATIC_LIGHTING_KIND, STATIC_LIGHTING_MAGIC, STATIC_LIGHTING_NAME, STATIC_LIGHTING_VERSION,
};
pub use static_mesh::{
    StaticMesh, StaticMeshes, STATIC_MESHES_KIND, STATIC_MESHES_MAGIC, STATIC_MESHES_NAME,
    STATIC_MESHES_VERSION,
};
pub use stats::{state_index, StreamingStats, CELL_STATES, WORLD_METRICS};
pub use stream::{
    ActivationBudget, CellActivator, CellIo, CellStreamer, CellTransition, InteriorChange,
    InteriorCounters, IoPoll, IoTicket, LayerChange, LayerCounters, LoadedPayload, PayloadRequest,
    StepProgress, StreamConfig, StreamCounters,
};
pub use types::{
    CellActivated, CellDeactivated, CellState, DataLayerId, DataLayerKind, Fidelity, InteriorId,
    LayerState, OriginShift, PartitionConfig, PartitionRole, PortalId, SourcePriority, WorldError,
};
