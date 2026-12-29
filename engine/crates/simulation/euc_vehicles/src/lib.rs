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
//! Each tick [`step_vehicle`] finds what every wheel stands on and answers with the impulses of its
//! suspension and tyre; the [`SurfaceGripTable`] says how each surface grips.
//!
//! The same step runs the [`Drivetrain`]: engine, clutch, gearbox and differentials turn the wheels,
//! whose tyres push the chassis. The assists a description switches on ([`AssistDesc`]) keep the
//! wheels from locking and spinning and the vehicle from sliding, and the air drags and presses.
//!
//! A [`VehicleLod`] hands a vehicle's [`Fidelity`] to the distance from the nearest
//! [`VehicleFocus`]: near ones run the whole step, farther ones a cheaper one every other tick, and
//! the farthest follow a [`KinematicPath`] without a body.
//!
//! After the physics step every vehicle's [`VehicleTelemetry`] says how it drives, and its chassis'
//! collisions come out as [`VehicleEvent`]s: what audio, effects, the HUD and haptics read.
//!
//! A [`VehicleNetState`] is all of a vehicle that its next step reads, beside its body, in a few
//! dozen bytes: what a server sends a client that simulates the vehicle itself.
//!
//! A vehicle that something else moves, as a client's that follows its server, says so with an
//! [`ExternalVehicle`]; a [`VehicleStepper`] steps the ones a client predicts, and [`show_vehicle`]
//! gives the telemetry of the ones it only sees.
//!
//! What strikes a vehicle damages the parts its description names ([`VehicleDamage`]), and the step
//! feels it ([`DamageEffects`]): an engine that pulls less, steering that pulls to one side, a tyre
//! that bursts, a wheel that comes off.
//!
//! [`pursue`] is the driver of a vehicle that chases another: it gives the input that follows it or
//! gets ahead of it, from what the caller says the driver knows.
//!
//! This is a shared crate: a dedicated server links it. It names no rendering, windowing or
//! audio crate, and reads no wall clock.

// The manoeuvres' driver is a file that the handling tests share, and names the crate as they do.
#[cfg(feature = "tools")]
extern crate self as euc_vehicles;

#[cfg(feature = "tools")]
mod agent_surface;
mod assists;
mod capabilities;
mod damage;
mod desc;
mod drivetrain;
mod error;
mod external;
mod follow;
mod ground;
mod hull;
mod input;
mod lean;
mod lod;
#[cfg(feature = "tools")]
#[allow(
    clippy::disallowed_methods,
    reason = "a tool's test drives, never on a game's tick: their hands use the platform's maths"
)]
mod manoeuvre;
mod model;
mod net;
mod path;
mod path_body;
mod place;
mod planner;
mod plugin;
mod pursuit;
mod repair;
mod rest;
mod ride;
mod schema;
mod spawn;
mod surface;
mod telemetry;
mod tyre;
mod tyre_models;
mod wheels;

pub mod examples;

#[cfg(feature = "tools")]
pub use agent_surface::VehiclesSurface;
pub use capabilities::{capabilities, vehicle_capabilities, VehicleCapabilities};
pub use damage::{
    damage_vehicle, DamageComponentId, DamageEffects, DamagePhase, DamageSummary, StruckSide,
    VehicleDamage, VehicleDamageNetState,
};
pub use desc::{
    sample_curve, AeroDesc, AssistDesc, AxleDesc, BumpStopDamageDesc, BuoyancyPoint, ChassisDesc,
    ControlAxis, CurvePoint, DamageComponentDesc, DamageDesc, DamagePart, DiffDesc, DiffKind,
    DiffLocation, EngineDesc, GearboxDesc, HullDesc, LeanDesc, LodDesc, MagicFormulaParams,
    RotorDesc, SeatDesc, SeatRole, SuspensionDesc, TyreParams, VehicleClass, VehicleDesc,
    WheelDesc, WingSurfaceDesc, MAX_AXLES, MAX_BUOYANCY_POINTS, MAX_CURVE_POINTS,
    MAX_DAMAGE_COMPONENTS, MAX_HULL_M, MAX_POINT_M3, MAX_SEATS, MAX_WHEELS, MAX_WING_SURFACES,
};
pub use drivetrain::Drivetrain;
pub use error::VehicleError;
pub use external::{
    agreement_hash, rolling_wheels, show_vehicle, CarriedGround, ExternalVehicle, ShownWheel,
    VehicleRules, VehicleShown, VehicleStepper,
};
pub use ground::{push_vehicles, MovingGround, Pushed};
pub use hull::{StepWater, VehicleWater, MAX_WATER_MPS, WATER_DENSITY};
pub use input::{AssistMask, GearRequest, VehicleInput};
pub use lod::{VehicleFocus, VehicleLod, VehicleLodStats, VEHICLE_METRICS};
pub use model::{VehicleModel, VehicleModels};
pub use net::VehicleNetState;
pub use path::KinematicPath;
pub use path_body::{
    can_follow_path, give_path_body, has_path_body, leave_path, take_path, take_path_body,
};
pub use place::{
    may_place_vehicle, place_vehicle, place_vehicles, spawn_standing_vehicle, vehicle_pose,
    vehicle_velocity, VehiclePlace,
};
pub use planner::{predict_path, predict_vehicle};
pub use plugin::{
    VehicleSet, VehicleSettings, VehiclesPlugin, CHASSIS, DAMAGE, FOLLOW, LOD, SETTING_KEYS,
    SIMULATE, TELEMETRY,
};
pub use pursuit::{
    box_slots, drive_towards, pursue, Body, BoxSlot, Chaser, Neighbour, Pursuit, PursuitGoal,
    PursuitState, PursuitTuning, Quarry, WayPoint,
};
pub use repair::{repair_vehicle, stand_up_vehicle};
pub use rest::velocity_on_waking;
pub use schema::{register_types, schema_json, SCHEMA_FORMAT, SCHEMA_TYPES};
pub use spawn::{
    chassis_body, make_vehicle, spawn_vehicle, spawn_vehicle_with, Vehicle, VehicleSpawn,
};
pub use surface::{SurfaceGrip, SurfaceGripTable};
pub use telemetry::{VehicleEvent, VehicleTelemetry, WheelTelemetry};
pub use tyre::{TyreContext, TyreForces, TyreModel, TyreModelKind};
pub use tyre_models::{BrushTyre, LookupTyre, MagicFormulaTyre};
pub use wheels::{
    step_vehicle, ChassisForces, ChassisKinematics, VehicleStepContext, WheelState, Wheels,
};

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
    /// Ray wheels and one substep, with a table in place of the Magic Formula, and one step for
    /// every two ticks at 60 Hz and above.
    Reduced,
    /// Follows its [`KinematicPath`] with no physics body, or stands without one.
    Kinematic,
}

#[cfg(test)]
mod tests {
    /// This crate is optimised in debug builds too (BUILD-52), and overflow still panics in them.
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
