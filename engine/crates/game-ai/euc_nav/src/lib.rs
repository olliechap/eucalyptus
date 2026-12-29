//! Navigation runtime: tiled navmeshes stitched at tile edges, off-mesh links with gates,
//! nearest-point, raycast and random-point queries, A* path searches with string pulling,
//! sliced path requests under a per-tick budget, path corridors that follow a moving agent,
//! flow fields that answer every agent sharing a goal from one search, and a crowd with ORCA
//! local avoidance that uses them. Flying agents have their own: a [`FlightVolume`] of open and
//! solid space, searches through it, and a [`FlightCrowd`] that steers, avoids and swoops in
//! three dimensions. For 2D games, [`find_grid_path`] runs A* over a
//! grid of cells whose costs come from a callback, and [`smooth_grid_path`] straightens the
//! result with the game's own line-of-sight test.
//!
//! Tiles are made by `euc_nav_build` (the offline bake, the tile cache and runtime rebuilds)
//! and loaded here from `.mnav` bytes or handed over directly. Public APIs take and return
//! `WorldPos`; tile geometry is tile-local `f32` around each tile's origin.

#![forbid(unsafe_code)]

mod crowd;
mod debug;
mod flight;
mod flight_crowd;
mod flight_path;
mod flow;
mod format;
mod geom;
mod grid;
mod hierarchy;
mod lane;
mod lane_capacity;
mod lane_follow;
mod lane_format;
mod lane_route;
mod mesh;
mod orca3;
mod path;
mod profile;
mod query;
mod requests;
mod settings;
mod tile;
mod travel;

use euc_math::Vec3;
use thiserror::Error;

pub use crowd::{
    AgentState, Crowd, CrowdAgent, CrowdAgentId, CrowdAgentParams, CrowdConfig, CrowdEvent,
    CrowdFlowStats, CrowdLod, MoveTarget,
};
pub use debug::{debug_lines, DebugExtras, NavDebugFlags, NavDebugLine, QueryHeat};
pub use flight::{FlightVolume, FlightVolumeBuilder};
pub use flight_crowd::{
    FlightConfig, FlightCrowd, FlightEvent, FlightStats, FlightTarget, Flyer, FlyerId, FlyerParams,
    FlyerState, Swoop,
};
pub use flight_path::{FlightFailure, FlightSearch, FlightSearchStatus};
pub use flow::{FlowField, FlowFieldQuery};
pub use format::{decode_tiles, encode_tiles, MNAV_EXTENSION, MNAV_VERSION};
pub use grid::{find_grid_path, smooth_grid_path, GridCell, GridPath, GridPathQuery};
pub use hierarchy::{
    dijkstra_path_cost, flat_path_cost, HierarchicalPath, HierarchicalQuery, HierarchyConfig,
    HierarchyNodeKey, HierarchyQueryStats, HierarchySyncStats, NavHierarchy, PORTAL_RUN_SPLIT_M,
};
pub use lane::{
    ChunkConnector, ChunkJunction, ChunkLane, ConnectorKind, JunctionId, Lane, LaneChunk,
    LaneChunkKey, LaneConnector, LaneCost, LaneGraph, LaneId, LaneKey, LaneKind, LaneKindMask,
    SignalSlotId, SignalState, MAX_LOADED_LANES,
};
pub use lane_capacity::{LaneTileCapacity, MAX_CAPACITY_TILES_PER_SIDE};
pub use lane_follow::{
    lane_follow_target, LaneFollowTarget, LaneFollower, LaneRoute, LaneRouteStep, RoutePoint,
    RouteSignal, RouteVia,
};
pub use lane_format::{MLANE_EXTENSION, MLANE_MAGIC, MLANE_VERSION};
pub use lane_route::LanePlanner;
pub use mesh::{GateId, LinkId, NavMesh};
pub use path::{
    CorridorEvent, CorridorStep, PathCorridor, PathCost, PathCostLimits, PathCostQuery,
    PathCostStop, Waypoint, WaypointKind, MAX_SEARCH_NODES, REPAIR_MAX_NODES,
};
pub use profile::{AgentProfileAsset, LinkCostAsset};
pub use query::NavRaycastHit;
pub use requests::{
    PathBudget, PathGoal, PathPoll, PathPriority, PathQuery, PathRequests, PathResult, PathStatus,
    PathTickStats, PathTicket,
};
pub use settings::{LaneSettings, NavSettings, RegionPartition};
pub use tile::{
    BvNode, DetailMesh, EdgeNeighbour, NavLink, NavLinkKind, NavPoly, NavTile, TileParts,
    MAX_VERTS_PER_POLY,
};
pub use travel::{LinkMotion, LinkPhase};

/// A polygon handle: 24-bit tile slot, 16-bit tile generation, 16-bit polygon index and
/// 8-bit layer. A handle into a removed or replaced tile stops resolving.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct PolyRef(u64);

impl PolyRef {
    pub(crate) fn new(slot: u32, generation: u16, poly: u16, layer: NavLayer) -> Self {
        Self(
            (u64::from(slot & 0xff_ffff) << 40)
                | (u64::from(generation) << 24)
                | (u64::from(poly) << 8)
                | u64::from(layer.0),
        )
    }

    /// The raw 64 bits.
    pub fn to_bits(self) -> u64 {
        self.0
    }

    /// A handle from raw bits; it resolves only if the bits name a live polygon.
    pub fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// The tile slot.
    pub fn tile_slot(self) -> u32 {
        (self.0 >> 40) as u32
    }

    /// The generation of the tile slot when the handle was made.
    pub fn generation(self) -> u16 {
        (self.0 >> 24) as u16
    }

    /// The polygon index inside its tile.
    pub fn poly(self) -> u16 {
        (self.0 >> 8) as u16
    }

    /// The navmesh layer (agent profile).
    pub fn layer(self) -> NavLayer {
        NavLayer(self.0 as u8)
    }
}

/// One navmesh per agent profile.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
pub struct NavLayer(pub u8);

/// Surface type of a polygon or link, below 64.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct AreaId(pub u8);

impl AreaId {
    /// Plain walkable ground, the default.
    pub const WALKABLE: Self = Self(0);
    /// Returned for a handle that no longer resolves; never stored on a polygon.
    pub const NULL: Self = Self(u8::MAX);
    /// Areas a filter can name.
    pub const COUNT: usize = 64;
}

/// Where a tile sits: grid coordinates in tile widths, and the layer. In a streamed world the
/// coordinates count from the world's corner, so a tile's cell follows from its key
/// (`euc_nav_world::NavCellLayout`) and tiles of neighbouring cells are neighbours here.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct NavTileKey {
    pub x: i32,
    pub z: i32,
    pub layer: NavLayer,
}

/// The agent a navmesh layer is baked for.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentProfile {
    pub name: String,
    pub radius_m: f32,
    pub height_m: f32,
    pub max_step_m: f32,
    pub max_slope_rad: f32,
    pub layer: NavLayer,
}

impl Default for AgentProfile {
    fn default() -> Self {
        Self::human()
    }
}

impl AgentProfile {
    /// The default `Human` profile: 0.4 m radius, 1.8 m tall, 0.4 m steps, 45 degree slopes.
    pub fn human() -> Self {
        Self {
            name: "Human".into(),
            radius_m: 0.4,
            height_m: 1.8,
            max_step_m: 0.4,
            max_slope_rad: 45f32.to_radians(),
            layer: NavLayer(0),
        }
    }

    /// The spec's default set: `Human`, `HumanLarge`, `Creature` and `CompactVehicle`, each on
    /// its own layer.
    pub fn defaults() -> Vec<Self> {
        let p = |name: &str, radius_m, height_m, max_step_m, slope_deg: f32, layer| Self {
            name: name.into(),
            radius_m,
            height_m,
            max_step_m,
            max_slope_rad: slope_deg.to_radians(),
            layer: NavLayer(layer),
        };
        vec![
            p("Human", 0.4, 1.8, 0.4, 45.0, 0),
            p("HumanLarge", 0.6, 2.1, 0.45, 45.0, 1),
            p("Creature", 0.25, 0.6, 0.25, 50.0, 2),
            p("CompactVehicle", 1.2, 1.6, 0.2, 20.0, 3),
        ]
    }

    /// Checks sizes are finite and the slope is between 0 and 90 degrees.
    pub fn validate(&self) -> Result<(), NavError> {
        let ok = |v: f32| v.is_finite() && v >= 0.0;
        if !(ok(self.radius_m) && ok(self.max_step_m) && ok(self.height_m) && self.height_m > 0.0) {
            return Err(NavError::BadProfile(format!(
                "{}: sizes must be finite, height above 0",
                self.name
            )));
        }
        if !(self.max_slope_rad.is_finite()
            && self.max_slope_rad > 0.0
            && self.max_slope_rad < std::f32::consts::FRAC_PI_2)
        {
            return Err(NavError::BadProfile(format!(
                "{}: slope must be between 0 and 90 degrees",
                self.name
            )));
        }
        Ok(())
    }
}

/// Which areas and links a query may use, and what each area costs per metre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueryFilter {
    /// Bit per area that may be used.
    pub include: u64,
    /// Bit per area that may not, even when included.
    pub exclude: u64,
    /// Bit per link kind that may be used ([`NavLinkKind::bit`]).
    pub link_mask: u32,
    /// Cost multiplier per area. Values below 1 mark preferred areas.
    pub area_cost: [f32; 64],
    /// What each link kind costs the agent and how fast it crosses one; from its profile.
    pub link_costs: LinkCosts,
}

impl Default for QueryFilter {
    fn default() -> Self {
        Self {
            include: u64::MAX,
            exclude: 0,
            link_mask: u32::MAX,
            area_cost: [1.0; 64],
            link_costs: LinkCosts::default(),
        }
    }
}

/// How an agent crosses one kind of off-mesh link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkCost {
    /// Cost added to the link's length, in metres of plain ground.
    pub extra_m: f32,
    /// Speed on the link as a fraction of the agent's walking speed.
    pub pace: f32,
    /// Seconds added to every traversal, for getting on and off.
    pub settle_s: f32,
}

/// A [`LinkCost`] per link kind, indexed by [`NavLinkKind`]; custom kinds share one entry.
/// An agent profile sets them, so a heavy agent can find ladders dear and a nimble one cheap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkCosts {
    pub kinds: [LinkCost; 10],
}

impl Default for LinkCosts {
    /// The `Human` profile's costs: ladders slow and dear, jumps, drops and vaults quick.
    fn default() -> Self {
        let c = |extra_m, pace, settle_s| LinkCost {
            extra_m,
            pace,
            settle_s,
        };
        Self {
            kinds: [
                c(1.0, 1.0, 0.3), // jump
                c(0.5, 1.0, 0.3), // drop
                c(1.0, 1.0, 0.3), // vault and mantle
                c(3.0, 0.4, 0.5), // ladder
                c(1.0, 0.6, 0.5), // door
                c(4.0, 0.8, 0.2), // elevator
                c(2.0, 0.8, 0.2), // vehicle entry
                c(0.0, 1e6, 0.0), // teleport
                c(1.0, 0.8, 0.2), // custom
                c(2.0, 0.3, 0.5), // climb
            ],
        }
    }
}

impl LinkCosts {
    fn index(kind: NavLinkKind) -> usize {
        match kind {
            NavLinkKind::Climb => 9,
            _ => (kind.code() as usize).min(8),
        }
    }

    /// The entry for `kind`, with bad values replaced by safe ones.
    pub fn get(&self, kind: NavLinkKind) -> LinkCost {
        let c = self.kinds[Self::index(kind)];
        LinkCost {
            extra_m: if c.extra_m.is_finite() {
                c.extra_m.max(0.0)
            } else {
                0.0
            },
            pace: if c.pace.is_finite() && c.pace > 0.0 {
                c.pace
            } else {
                1.0
            },
            settle_s: if c.settle_s.is_finite() {
                c.settle_s.max(0.0)
            } else {
                0.0
            },
        }
    }

    pub fn set(&mut self, kind: NavLinkKind, cost: LinkCost) {
        self.kinds[Self::index(kind)] = cost;
    }
}

impl QueryFilter {
    /// True when polygons of `area` may be used.
    pub fn passes(&self, area: AreaId) -> bool {
        area.0 < 64 && self.include & (1 << area.0) != 0 && self.exclude & (1 << area.0) == 0
    }

    /// True when links of `kind` may be used.
    pub fn passes_link(&self, kind: NavLinkKind) -> bool {
        self.link_mask & kind.bit() != 0
    }

    /// Cost multiplier of an area; a bad value counts as 1.
    pub fn cost(&self, area: AreaId) -> f32 {
        let c = self
            .area_cost
            .get(usize::from(area.0))
            .copied()
            .unwrap_or(1.0);
        if c.is_finite() && c > 0.0 {
            c
        } else {
            1.0
        }
    }

    /// The smallest multiplier over the areas the filter allows, so the A* heuristic stays
    /// admissible when some areas are preferred.
    pub fn heuristic_scale(&self) -> f32 {
        let mut min = f32::INFINITY;
        for a in 0..64u8 {
            if self.passes(AreaId(a)) {
                min = min.min(self.cost(AreaId(a)));
            }
        }
        if min.is_finite() {
            min.clamp(1e-3, 1.0)
        } else {
            1.0
        }
    }

    /// The filter with `area` costing `cost` per metre.
    pub fn with_area_cost(mut self, area: AreaId, cost: f32) -> Self {
        if let Some(slot) = self.area_cost.get_mut(usize::from(area.0)) {
            *slot = cost;
        }
        self
    }

    /// The filter with `area` excluded.
    pub fn excluding(mut self, area: AreaId) -> Self {
        if area.0 < 64 {
            self.exclude |= 1 << area.0;
        }
        self
    }

    /// The filter without links of `kind`.
    pub fn without_link(mut self, kind: NavLinkKind) -> Self {
        self.link_mask &= !kind.bit();
        self
    }
}

/// Default half-extents for snapping a point to the mesh: 1 m across, 2 m up and down.
pub const DEFAULT_EXTENTS: Vec3 = Vec3 {
    x: 1.0,
    y: 2.0,
    z: 1.0,
};

#[derive(Debug, Error, Clone, PartialEq)]
pub enum NavError {
    #[error("no walkable geometry")]
    EmptyGeometry,
    #[error("bad geometry: {0}")]
    BadGeometry(String),
    #[error("bad agent profile: {0}")]
    BadProfile(String),
    #[error("bad build config: {0}")]
    BadConfig(String),
    #[error("too large: {0}")]
    TooLarge(String),
    #[error("tile {0:?} is already loaded")]
    DuplicateTile(NavTileKey),
    #[error("tile {0:?} is not loaded")]
    UnknownTile(NavTileKey),
    #[error("stale poly ref {0:?}")]
    StalePoly(PolyRef),
    #[error("unknown link {0:?}")]
    UnknownLink(LinkId),
    #[error("unknown crowd agent {0:?}")]
    UnknownAgent(CrowdAgentId),
    #[error("unknown flyer {0:?}")]
    UnknownFlyer(FlyerId),
    #[error("a flyer of radius {radius_m} m does not fit a flight volume with {clearance_m} m of clearance; bake one with more")]
    FlyerTooLarge { radius_m: f32, clearance_m: f32 },
    #[error("no open space near the point in the flight volume")]
    NoOpenSpace,
    #[error("no navmesh polygon near the point")]
    OffMesh,
    #[error("not a .mnav file")]
    BadMagic,
    #[error(".mnav version {0} is newer than this build reads")]
    BadVersion(u16),
    #[error(".mnav version {0} held merged-rectangle tiles, which this build no longer reads; bake the level again")]
    OldVersion(u16),
    #[error(".mnav data ends early")]
    Truncated,
    #[error("corrupt .mnav: {0}")]
    Corrupt(String),
    #[error("navmesh file: {0}")]
    Io(String),
    #[error("bad asset: {0}")]
    BadAsset(String),
    #[error("no lane route")]
    NoLaneRoute,
    /// A chunk came or went while a [`LanePlanner`] was searching.
    #[error("the lanes changed during the search")]
    LanesChanged,
    #[error("stale lane id {0:?}")]
    StaleLane(LaneId),
    #[error("bad lane chunk: {0}")]
    BadLaneChunk(&'static str),
}

/// Why a path query found nothing.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum PathFailure {
    #[error("no polygon near the start")]
    NoStartPoly,
    #[error("no polygon near the goal")]
    NoGoalPoly,
    #[error("the goal cannot be reached")]
    Unreachable,
    #[error("the search ran out of budget")]
    BudgetExceeded,
    #[error("a tile on the way is not loaded")]
    TileUnloaded,
}

#[cfg(test)]
mod tests;
