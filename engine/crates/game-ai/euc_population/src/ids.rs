//! Identifiers and the small enums the rest of the crate keys on.

use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// One entry of a game's archetype tables (a pedestrian look, a driver, a vehicle model, a
/// species). The engine never interprets it; a game's tables say what it means.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub struct ArchetypeId(pub u32);

/// A district of the city: an index into [`crate::PopulationTables`], painted into the
/// [`crate::DistrictMap`].
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub struct DistrictId(pub u16);

/// What a population member is (module spec, API sketch).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub enum AgentKind {
    Pedestrian,
    Vehicle,
    Wildlife,
    ServiceUnit,
}

/// Which of a profile's archetype tables an entry belongs to (module spec, What to build 1:
/// pedestrian, driver, vehicle model, wildlife species).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub enum ArchetypeRole {
    Pedestrian,
    Driver,
    Vehicle,
    Wildlife,
}

/// The density field's two channels: pedestrians per 1,000 m² of sidewalk and vehicles per km
/// of lane. Wildlife density comes from habitat maps, and service units from dispatch.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub enum DensityKind {
    Pedestrians,
    Vehicles,
}
