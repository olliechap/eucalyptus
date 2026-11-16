//! Vehicles: everything a player or an NPC can drive, ride, sail or fly (vehicles spec).
//!
//! VEH-01 is the API skeleton: the [`VehicleDesc`] schema with its RON and cooked forms and
//! its validation, the [`VehicleInput`] component gameplay writes, the [`Fidelity`] levels,
//! the [`TyreModel`] seam and [`VehicleError`]. Nothing simulates yet: the spawner and the
//! `Vehicle` component (VEH-02), wheel contacts (VEH-03), tyre models (VEH-04), the drivetrain
//! (VEH-05), telemetry and events (VEH-07) and the pure step with its net state (VEH-08) each
//! add their types with the code that fills them.
//!
//! This is a shared crate: a dedicated server links it. It names no rendering, windowing or
//! audio crate, and reads no wall clock.

mod desc;
mod error;
mod input;
mod schema;
mod tyre;

pub mod examples;

pub use desc::{
    sample_curve, AeroDesc, AssistDesc, AxleDesc, BuoyancyPoint, ChassisDesc, ControlAxis,
    CurvePoint, DamageComponentDesc, DamageDesc, DamagePart, DiffDesc, DiffKind, DiffLocation,
    EngineDesc, GearboxDesc, HullDesc, LodDesc, RotorDesc, SeatDesc, SeatRole, SuspensionDesc,
    TyreParams, VehicleClass, VehicleDesc, WheelDesc, WingSurfaceDesc, MAX_AXLES,
    MAX_BUOYANCY_POINTS, MAX_CURVE_POINTS, MAX_DAMAGE_COMPONENTS, MAX_SEATS, MAX_WHEELS,
    MAX_WING_SURFACES,
};
pub use error::VehicleError;
pub use input::{AssistMask, GearRequest, VehicleInput};
pub use schema::{register_types, schema_json, SCHEMA_FORMAT, SCHEMA_TYPES};
pub use tyre::{TyreContext, TyreForces, TyreModel};

use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// How much of the model a vehicle runs (vehicles spec, Fidelity LOD).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
#[reflect(path = "euc_vehicles::Fidelity")]
pub enum Fidelity {
    /// Every module, shape-cast wheels, every tick. Player vehicles and nearby AI.
    #[default]
    Full,
    /// Ray wheels, lookup drivetrain and tyres, every second tick.
    Reduced,
    /// Follows a caller-supplied path with no physics body.
    Kinematic,
}
