//! Population: who lives where in a city, and how many of them (population spec).
//!
//! POP-01 builds the data model every later package reads: [`PopulationProfile`]s (archetype
//! mixes, densities over the day, weekday and weather modifiers), [`DistrictRules`] gathered in
//! [`PopulationTables`], the painted [`DistrictMap`] over world partition's leaf cells, spawn
//! [`CapacityMap`]s per 32 m [`SpawnTile`], and the [`DensityField`]: a target count of
//! pedestrians and vehicles for every spawn tile around a set of sources. Nothing spawns yet.
//!
//! POP-10 streams the per-cell data with the world: a leaf cell's cooked districts
//! ([`DistrictCellData`], `.mdist`) and spawn capacity ([`CapacityCellData`], `.mpopcap`) are
//! the `"district"` and `"spawn_capacity"` payload kinds ([`DistrictCellKind`],
//! [`CapacityCellKind`]), which fill the world's [`DistrictMap`] and [`CapacityMap`] as cells
//! activate and empty them as cells go.
//!
//! POP-03 keeps the population that has no entity: the [`VirtualAgentStore`] holds every
//! member as a [`VirtualAgent`] record (stable [`AgentId`], seed, tier, activity and motion),
//! by id and by leaf cell, and the [`VirtualSim`] steps the records on the fixed tick, at 1 Hz
//! near a source and 0.1 Hz beyond, asking a [`VirtualPlanner`] for errands and a
//! [`CoarseRouter`] (navigation's lanes through [`LaneRouter`]) for routes.
//!
//! POP-04 moves members between tiers: the [`TierPlanner`] decides, with a 20 % band and a
//! 2 s dwell, which virtual agents come alive (out of every view) and which live ones go back,
//! and [`population_tick`] (run by the [`PopulationPlugin`]) applies it, spawning entities with
//! a [`PopulationMember`] through the game's [`MemberHooks`].
//!
//! POP-05 is the `pop_*` agent surface ([`PopSurface`], feature `tools`): a generated city in
//! a headless session, density per spawn tile and as heatmaps, the store and its tiers.
//!
//! POP-02 is [`Traffic`]: signals and cars on navigation's lanes, a model with no entities. POP-13
//! makes the cars vehicles: with [`TrafficVehicles`] in the world, [`population_tick_on_lanes`]
//! brings members of the game's table alive on the streets and moves their vehicles.
//!
//! POP-17 is [`ParkedCars`]: cars that stand in the parking lanes, a list a game draws, those near a
//! source as vehicles. POP-31 lets some of them drive off, as cars of the traffic.
//!
//! POP-27 lets the traffic see what is in the road: vehicles that are not traffic by itself, and
//! [`RoadUsers`] that the game names.
//!
//! Everything here is deterministic from its inputs: ordered containers only, no wall clock,
//! no randomness. A warm [`DensityField::update`] does not allocate (module invariant 4).

mod agent;
#[cfg(feature = "tools")]
mod agent_surface;
mod capacity;
mod congestion;
mod crashes;
mod density;
mod district;
mod ids;
mod junctions;
mod kerb;
mod kinds;
mod lane_change;
mod lane_router;
mod leaving;
mod map;
mod member;
mod parked_cars;
mod parking;
mod payload;
mod plugin;
mod profile;
mod road_users;
#[cfg(test)]
#[path = "../tests/support/roads.rs"]
mod roads;
mod route;
mod signals;
mod store;
mod tiers;
mod traffic;
mod traffic_density;
mod traffic_vehicles;
mod trips;
mod virtual_sim;

pub use agent::{
    agent_seed, ActivityRef, AgentId, PopTier, RouteId, VirtualAgent, VirtualFlags, VirtualMotion,
    MADE_IDS,
};
#[cfg(feature = "tools")]
pub use agent_surface::{
    PopSurface, MAX_CITY_CELLS, MAX_HEATMAP_TILES, MAX_SETUP_AGENTS, POP_INVARIANTS,
};
pub use capacity::{CapacityMap, CellCapacity, SpawnTile, TileCapacity, SPAWN_TILES_PER_CELL_SIDE};
pub use density::{
    tile_target, DensityField, DensityInputs, DensitySource, DensityStats, TileTarget,
    MAX_SOURCE_RADIUS_M,
};
pub use district::{
    DistrictRules, DistrictTable, DriverParams, PopulationTables, DISTRICT_TABLE_VERSION,
};
pub use ids::{AgentKind, ArchetypeId, ArchetypeRole, DensityKind, DistrictId};
pub use kinds::{CapacityCellKind, DistrictCellKind, CAPACITY_KIND, DISTRICT_KIND};
pub use lane_router::{LaneRouter, LaneRoutes, LANE_ROUTE_SPACING_M};
pub use map::{DistrictMap, DistrictPolygon, DistrictRaster, PolygonId, DISTRICT_RASTER_SIDE};
pub use member::{LiveMembers, MemberHooks, MemberPose, NoHooks, PopulationMember};
pub use parked_cars::{ParkedCar, ParkedCars, ParkedStats, ShownCar};
pub use parking::SpotKey;
pub use payload::{
    CapacityCellData, DistrictCellData, CAPACITY_CELL_MAGIC, CAPACITY_CELL_VERSION,
    DISTRICT_CELL_MAGIC, DISTRICT_CELL_VERSION,
};
pub use plugin::{
    install_population, population_tick, population_tick_on_lanes, send_member, PopulationConfig,
    PopulationDriver, PopulationPlugin, PopulationSources, PopulationStats, PopulationTiers,
    POPULATION_PLUGIN, POPULATION_TICK_ORDER,
};
pub use profile::{
    DensityCurve, PopulationProfile, WeatherModifier, WeightedArchetype, MAX_CURVE_SCALE,
    POPULATION_PROFILE_VERSION,
};
pub use road_users::{RoadUser, RoadUsers};
pub use route::{CoarsePoint, CoarseRouter, NoRouter, RouteCache, RoutePart};
pub use signals::{wave_offset_s, ArmSet, SignalPhase, SignalPlan, TrafficController};
pub use store::VirtualAgentStore;
pub use tiers::{
    tier_for, LiveView, TierChange, TierDistances, TierPlan, TierPlanner, TierRules, TierSource,
    ViewCone, VIEW_MARGIN_RAD,
};
pub use traffic::{Traffic, TrafficCar, TrafficFlow, TrafficPose, TrafficStats};
pub use traffic_density::{TrafficDensity, TrafficDensityStats, POPULATION_METRICS};
pub use traffic_vehicles::{TrafficModel, TrafficVehicles};
pub use trips::{CarTrip, TripEnd};
pub use virtual_sim::{
    Errand, VirtualBand, VirtualPlanner, VirtualSim, VirtualSimConfig, VirtualStats,
    MAX_CHANGES_PER_STEP, MAX_DWELL_S, MAX_WAITING,
};

use euc_nav::LaneId;
use euc_world::CellId;

/// Why population data was refused.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum PopulationError {
    /// RON that does not parse into the type.
    #[error("population data does not parse: {0}")]
    Parse(String),
    /// A value out of its range; the message names the field.
    #[error("invalid population data: {0}")]
    Invalid(String),
    /// A district names a profile the tables do not have.
    #[error("district {district:?} names unknown profile {profile:?}")]
    UnknownProfile {
        district: DistrictId,
        profile: String,
    },
    /// Two districts with one id.
    #[error("district {0:?} is defined twice")]
    DuplicateDistrict(DistrictId),
    /// Two profiles with one name.
    #[error("profile {0:?} is defined twice")]
    DuplicateProfile(String),
    /// Per-cell data given for a cell that is not a leaf cell of the map's grid.
    #[error("{0:?} is not a leaf cell of the grid")]
    NotALeafCell(CellId),
    /// Two virtual agents, or two cars, with one id.
    #[error("agent {0:?} is already there")]
    DuplicateAgent(AgentId),
    /// A member without a record.
    #[error("there is no agent {0:?}")]
    UnknownAgent(AgentId),
    /// A car put on a lane that is not loaded, or that is not a car lane.
    #[error("{0:?} is not a loaded car lane")]
    UnknownLane(LaneId),
    /// A car put where it, the car ahead or one behind would have to brake too hard.
    #[error("there is no room for car {0:?} there")]
    NoRoom(AgentId),
}

#[cfg(test)]
mod tests {
    /// This crate is optimised in debug builds too (BUILD-54), and overflow still panics in them.
    #[test]
    fn a_debug_build_keeps_its_checks() {
        let exe = std::env::current_exe().unwrap();
        if !exe.components().any(|part| part.as_os_str() == "debug") {
            return;
        }
        assert!(std::hint::black_box(cfg!(debug_assertions)));
        let adds = || std::hint::black_box(u8::MAX) + std::hint::black_box(1);
        assert!(std::panic::catch_unwind(adds).is_err());
    }
}
