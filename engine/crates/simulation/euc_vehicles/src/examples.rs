//! Neutral example descriptions (vehicles build spec, module rule 2: which vehicles a game has
//! is game content; the engine ships examples that belong to no game). They are the RON a
//! designer or an agent starts a new description from, and what this crate's tests load.

use crate::{VehicleDesc, VehicleError};

/// A rear-wheel-drive car with a six-speed automatic and a limited-slip differential.
pub const CAR_RON: &str = include_str!("../descs/car.vehicle.ron");
/// A motorbike: two single wheels and a manual gearbox.
pub const MOTORBIKE_RON: &str = include_str!("../descs/motorbike.vehicle.ron");
/// A gravity cart: four wheels and brakes, nothing that drives it.
pub const GRAVITY_CART_RON: &str = include_str!("../descs/gravity_cart.vehicle.ron");
/// A small motor boat: a hull of eight buoyancy points.
pub const BOAT_RON: &str = include_str!("../descs/boat.vehicle.ron");

/// A small family car whose front wheels steer and are driven.
pub const HATCHBACK_RON: &str = include_str!("../descs/hatchback.vehicle.ron");
/// A rear-driven sports car: 300 kW on 1,400 kg.
pub const SPORTS_CAR_RON: &str = include_str!("../descs/sports_car.vehicle.ron");
/// A sport utility vehicle: all four wheels driven through a centre differential.
pub const SUV_RON: &str = include_str!("../descs/suv.vehicle.ron");
/// A rigid lorry of 18 t on three axles, the two at the back driven.
pub const TRUCK_RON: &str = include_str!("../descs/truck.vehicle.ron");
/// A road bicycle with its rider, whose legs are its engine.
pub const BICYCLE_RON: &str = include_str!("../descs/bicycle.vehicle.ron");
/// A heavy, fast planing boat.
pub const SPEEDBOAT_RON: &str = include_str!("../descs/speedboat.vehicle.ron");
/// A jet ski with its rider, steered by its jet alone.
pub const JET_SKI_RON: &str = include_str!("../descs/jet_ski.vehicle.ron");

/// Every example, by file stem, in name order.
pub const ALL: [(&str, &str); 11] = [
    ("bicycle", BICYCLE_RON),
    ("boat", BOAT_RON),
    ("car", CAR_RON),
    ("gravity_cart", GRAVITY_CART_RON),
    ("hatchback", HATCHBACK_RON),
    ("jet_ski", JET_SKI_RON),
    ("motorbike", MOTORBIKE_RON),
    ("speedboat", SPEEDBOAT_RON),
    ("sports_car", SPORTS_CAR_RON),
    ("suv", SUV_RON),
    ("truck", TRUCK_RON),
];

/// The example car, parsed and validated.
pub fn car() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(CAR_RON)
}

/// The example motorbike, parsed and validated.
pub fn motorbike() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(MOTORBIKE_RON)
}

/// The example gravity cart, parsed and validated.
pub fn gravity_cart() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(GRAVITY_CART_RON)
}

/// The example boat, parsed and validated.
pub fn boat() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(BOAT_RON)
}

/// The example hatchback, parsed and validated.
pub fn hatchback() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(HATCHBACK_RON)
}

/// The example sports car, parsed and validated.
pub fn sports_car() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(SPORTS_CAR_RON)
}

/// The example sport utility vehicle, parsed and validated.
pub fn suv() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(SUV_RON)
}

/// The example lorry, parsed and validated.
pub fn truck() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(TRUCK_RON)
}

/// The example bicycle, parsed and validated.
pub fn bicycle() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(BICYCLE_RON)
}

/// The example speedboat, parsed and validated.
pub fn speedboat() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(SPEEDBOAT_RON)
}

/// The example jet ski, parsed and validated.
pub fn jet_ski() -> Result<VehicleDesc, VehicleError> {
    VehicleDesc::from_ron(JET_SKI_RON)
}
