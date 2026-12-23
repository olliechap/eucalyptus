//! Vehicles: everything a player or an NPC can drive, ride, sail or fly (vehicles spec).
//!
//! A vehicle is an entity with a [`Vehicle`] component: which model it is and how much of the
//! model it runs. The model is a [`VehicleModel`] in the [`VehicleModels`] resource, a validated
//! [`VehicleDesc`] with its collision shape. [`VehiclesPlugin`] gives every such entity its one
//! chassis body (module decision VEH-D1), and [`spawn_vehicle`] makes one. Gameplay writes
//! [`VehicleInput`].
//!
//! Tyres are pure functions behind the [`TyreModel`] seam: [`BrushTyre`], [`MagicFormulaTyre`] and
//! [`LookupTyre`], a table baked from either.
//!
//! What moves a vehicle arrives module by module: wheel contacts and suspension (VEH-03), the
//! drivetrain (VEH-05), telemetry and events
//! (VEH-07) and the net state (VEH-08) each add their types with the code that fills them.
//!
//! This is a shared crate: a dedicated server links it. It names no rendering, windowing or
//! audio crate, and reads no wall clock.

mod desc;
mod error;
mod input;
mod model;
mod plugin;
mod schema;
mod spawn;
mod tyre;
mod tyre_models;

pub mod examples;

pub use desc::{
    sample_curve, AeroDesc, AssistDesc, AxleDesc, BuoyancyPoint, ChassisDesc, ControlAxis,
    CurvePoint, DamageComponentDesc, DamageDesc, DamagePart, DiffDesc, DiffKind, DiffLocation,
    EngineDesc, GearboxDesc, HullDesc, LodDesc, MagicFormulaParams, RotorDesc, SeatDesc, SeatRole,
    SuspensionDesc, TyreParams, VehicleClass, VehicleDesc, WheelDesc, WingSurfaceDesc, MAX_AXLES,
    MAX_BUOYANCY_POINTS, MAX_CURVE_POINTS, MAX_DAMAGE_COMPONENTS, MAX_SEATS, MAX_WHEELS,
    MAX_WING_SURFACES,
};
pub use error::VehicleError;
pub use input::{AssistMask, GearRequest, VehicleInput};
pub use model::{VehicleModel, VehicleModels};
pub use plugin::{VehicleSet, VehiclesPlugin, CHASSIS, SIMULATE};
pub use schema::{register_types, schema_json, SCHEMA_FORMAT, SCHEMA_TYPES};
pub use spawn::{chassis_body, spawn_vehicle, spawn_vehicle_with, Vehicle, VehicleSpawn};
pub use tyre::{TyreContext, TyreForces, TyreModel, TyreModelKind};
pub use tyre_models::{BrushTyre, LookupTyre, MagicFormulaTyre};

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
