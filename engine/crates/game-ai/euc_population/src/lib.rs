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
//! Everything here is deterministic from its inputs: ordered containers only, no wall clock,
//! no randomness. A warm [`DensityField::update`] does not allocate (module invariant 4).

mod capacity;
mod density;
mod district;
mod ids;
mod kinds;
mod map;
mod payload;
mod profile;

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
pub use map::{DistrictMap, DistrictPolygon, DistrictRaster, PolygonId, DISTRICT_RASTER_SIDE};
pub use payload::{
    CapacityCellData, DistrictCellData, CAPACITY_CELL_MAGIC, CAPACITY_CELL_VERSION,
    DISTRICT_CELL_MAGIC, DISTRICT_CELL_VERSION,
};
pub use profile::{
    DensityCurve, PopulationProfile, WeatherModifier, WeightedArchetype, MAX_CURVE_SCALE,
    POPULATION_PROFILE_VERSION,
};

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
}
