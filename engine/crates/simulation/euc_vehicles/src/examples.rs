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

/// Every example, by file stem, in name order.
pub const ALL: [(&str, &str); 4] = [
    ("boat", BOAT_RON),
    ("car", CAR_RON),
    ("gravity_cart", GRAVITY_CART_RON),
    ("motorbike", MOTORBIKE_RON),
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
