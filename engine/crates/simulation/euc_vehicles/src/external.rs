//! Vehicles that something else moves: a client's, whose server decides (VEH-17).
//!
//! The plugin gives such a vehicle its body and leaves the rest to whoever marked it with
//! [`ExternalVehicle`]. One that a client predicts is stepped by a [`VehicleStepper`], through the
//! same code as [`crate::SIMULATE`]; one that it only sees follows its `WorldTransform`, and
//! [`show_vehicle`] works out how its wheels stand.

use euc_ecs::{Component, Entity, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{BodyHandle, PhysicsWorld, QueryFilter, Velocity, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::hull::immersed;
use crate::model::vec3;
use crate::plugin::{Ground, SimulateSystem};
use crate::ride::mounts;
use crate::telemetry::VehicleTelemetry;
use crate::wheels::{contact, Wheel};
use crate::{
    AssistMask, ChassisKinematics, DamageEffects, Fidelity, SurfaceGripTable, TyreModelKind,
    Vehicle, VehicleError, VehicleModel, VehicleModels, VehicleSettings, VehicleStepContext,
    VehicleWater, Wheels, MAX_WHEELS,
};

/// The step of a vehicle with this component is not [`crate::SIMULATE`]'s, nor is its fidelity
/// [`crate::LOD`]'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalVehicle {
    /// It has its dynamic chassis, and a [`VehicleStepper`] steps it.
    Stepped,
    /// Its chassis is kinematic and goes where the entity's `WorldTransform` does. It has no
    /// [`Wheels`].
    Followed,
}

impl Component for ExternalVehicle {}

/// What this vehicle is stepped with in place of the world's [`VehicleSettings`]. A server and the
/// client that predicts a vehicle must agree on it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VehicleRules {
    pub tyre_model: TyreModelKind,
    pub substeps: u32,
    pub assists: AssistMask,
    pub wetness: f32,
}

impl Component for VehicleRules {}

impl VehicleRules {
    pub fn of(settings: &VehicleSettings) -> Self {
        Self {
            tyre_model: settings.tyre_model,
            substeps: settings.substeps,
            assists: settings.assists,
            wetness: settings.wetness,
        }
    }
}

/// A body under a wheel that something else moves, and how. The wheel rolls on it as on a lift: it
/// feels it move, and pushes nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarriedGround {
    pub body: BodyHandle,
    /// The velocity of `centre`.
    pub linear: Vec3,
    pub angular: Vec3,
    pub centre: WorldPos,
}

impl CarriedGround {
    pub(crate) fn velocity_at(&self, point: WorldPos) -> Vec3 {
        self.linear + self.angular.cross(point.relative_to(self.centre))
    }
}

/// Steps the vehicles it is told to, between two physics steps of a world that
/// [`crate::SIMULATE`] does not step. Keep one: it allocates nothing once it has stepped as many.
#[derive(Default)]
pub struct VehicleStepper(SimulateSystem);

impl VehicleStepper {
    /// Steps `vehicles`, sorted by [`Entity::to_bits`], from their [`Wheels`] and bodies as they
    /// are, and gives each chassis its impulses. `ground`, sorted by body, is what moves under
    /// them; every other dynamic body stands still.
    pub fn step(&mut self, world: &mut World, vehicles: &[Entity], ground: &[CarriedGround]) {
        self.0.run_only(world, vehicles, Ground::Carried(ground));
    }
}

/// FNV-1a.
#[derive(Clone, Copy)]
pub(crate) struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub fn eat(&mut self, byte: u8) {
        self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }

    pub fn finish(self) -> u64 {
        self.0
    }
}

impl std::io::Write for Fnv {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        bytes.iter().for_each(|byte| self.eat(*byte));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A number for all that decides a vehicle's step beside its state, its input and its
/// [`VehicleRules`]: the model's description and shape, how each surface grips, and which surface
/// each material is, and for one with a hull where the sea stands that it floats on without a
/// [`euc_env_water::WaterWorld`]. Two worlds step a vehicle alike only with the same one, and with
/// the same water in that.
///
/// It is worked out anew on each call, from the whole of all of these.
pub fn agreement_hash(
    model: &VehicleModel,
    surfaces: &SurfaceGripTable,
    physics: &PhysicsWorld,
    water: &VehicleWater,
) -> Result<u64, VehicleError> {
    let mut hash = Fnv::default();
    let collider = model.collider();
    let materials = &physics.desc().materials;
    let on: Vec<u16> = (0..materials.len())
        .map(|id| {
            materials
                .get(euc_physics::PhysicsMaterialId(id as u16))
                .surface
                .0
        })
        .collect();
    let what = (
        model.desc().as_ref(),
        &collider.shape,
        surfaces.document(),
        on,
    );
    if model.desc().hull.is_some() {
        let sea = water.sea_level_m.map_or(u64::MAX, f64::to_bits);
        sea.to_le_bytes()
            .into_iter()
            .for_each(|byte| hash.eat(byte));
    }
    let place = collider.local;
    let numbers = [
        place.translation.x,
        place.translation.y,
        place.translation.z,
        place.rotation.x,
        place.rotation.y,
        place.rotation.z,
        place.rotation.w,
    ];
    serde_json::to_writer(&mut hash, &what)
        .map_err(|err| VehicleError::InvalidDesc(err.to_string()))?;
    for number in numbers {
        for byte in number.to_bits().to_le_bytes() {
            hash.eat(byte);
        }
    }
    Ok(hash.finish())
}

/// The wheels to go on from for a vehicle that is on the move and whose own are not known: each
/// stands where its spring lets it now, and rolls along.
pub fn rolling_wheels(world: &World, vehicle: Entity, chassis: &ChassisKinematics) -> Wheels {
    let Some((model, physics)) = world.get::<Vehicle>(vehicle).and_then(|v| {
        let model = world.resource::<VehicleModels>()?.get(v.model)?;
        Some((model, world.resource::<PhysicsWorld>()?))
    }) else {
        return Wheels::default();
    };
    let damage = DamageEffects::in_world(world, vehicle, model);
    let mut stands = [(0.0, Default::default()); MAX_WHEELS];
    look(
        world,
        physics,
        model,
        chassis,
        &damage,
        |index, _, found| {
            if let Some(found) = found {
                stands[index] = (found.compression_m, found.surface);
            }
        },
    );
    Wheels::rolling(
        model,
        chassis,
        &damage,
        &stands[..model.desc().wheel_count()],
        physics.desc().tick_dt(),
    )
}

/// Asks of each wheel that is still on where it stands, by one ray.
fn look(
    world: &World,
    physics: &PhysicsWorld,
    model: &VehicleModel,
    chassis: &ChassisKinematics,
    damage: &DamageEffects,
    mut found: impl FnMut(usize, usize, Option<crate::wheels::Contact>),
) {
    let Some(surfaces) = world.resource::<SurfaceGripTable>() else {
        return;
    };
    let query = physics.query();
    let desc = physics.desc();
    let dt = desc.tick_dt();
    let ctx = VehicleStepContext {
        query: &query,
        filter: QueryFilter::default().layers(desc.matrix.row(model.collider().layer)),
        materials: &desc.materials,
        surfaces,
        tyres: TyreModelKind::default(),
        wetness: 0.0,
        substeps: 1,
        assists: AssistMask::NONE,
        damage: *damage,
        ground: None,
        water: None,
        dt,
        tick_dt: dt,
    };
    let turn = chassis.rotation;
    for (index, (axle, mount)) in mounts(model.desc()).enumerate() {
        if damage.is_lost(index) {
            continue;
        }
        let axle_desc = &model.desc().axles[axle];
        let wheel = Wheel {
            axle: axle_desc,
            radius_m: damage.radius_m(index, &axle_desc.wheel),
            mount: turn.rotate(mount),
            up: turn.rotate(Vec3::Y),
            across: turn.rotate(Vec3::X),
        };
        found(
            index,
            axle,
            contact(&ctx, Fidelity::Reduced, chassis, &wheel),
        );
    }
}

/// What the server says of a vehicle that somebody else drives, for its looks and its sound: what
/// follows from its driver and its tyres. The rest is worked out ([`show_vehicle`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleShown {
    /// How far each axle is steered, as a share of its own lock, to the right.
    pub steer: f32,
    /// The engine's speed as a share of its redline.
    pub engine: f32,
    pub gear: i8,
    pub throttle: f32,
    pub brake: f32,
    /// [`VehicleTelemetry::fallen`].
    pub fallen: bool,
    pub wheels: [ShownWheel; MAX_WHEELS],
}

/// One wheel of [`VehicleShown`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShownWheel {
    /// [`crate::WheelTelemetry::skid`].
    pub skid: f32,
    /// [`crate::WheelTelemetry::slip_ratio`]: -1 locked, 0 rolling, more under drive.
    pub slip: f32,
}

/// The least speed along itself that a wheel's slip is a share of.
const LEAST_SHOWN_MPS: f32 = 0.5;

impl VehicleShown {
    /// How a vehicle looks after a step.
    pub fn of(model: &VehicleModel, wheels: &Wheels, throttle: f32, brake: f32) -> Self {
        let desc = model.desc();
        let train = wheels.drivetrain();
        let mut out = Self {
            gear: train.gear,
            throttle,
            brake,
            fallen: wheels.has_fallen(),
            ..Self::default()
        };
        if let Some((redline, _)) = model.driveline().redline_and_clutch()
            && redline > 0.0
        {
            out.engine = train.engine_rad_s / redline;
        }
        let states = wheels.states();
        let mut most = 0.0;
        for (index, (axle, _)) in mounts(desc).enumerate() {
            let Some(state) = states.get(index) else {
                break;
            };
            out.wheels[index] = ShownWheel {
                skid: state.skid,
                slip: state.slip[0],
            };
            let lock = desc.axles[axle].max_steer_rad;
            // By the axle that steers the furthest.
            if lock.abs() > most {
                most = lock.abs();
                out.steer = state.steer_rad / lock;
            }
        }
        if let Some(hull) = desc.hull.as_ref().filter(|_| most == 0.0)
            && hull.max_rudder_rad > 0.0
        {
            out.steer = wheels.hull.rudder_rad / hull.max_rudder_rad;
        }
        out
    }
}

/// How a vehicle that somebody else simulates looks at `at`, where it is drawn: its wheels stand on
/// the ground that this world has there. One that is `far` stands as on level ground, which costs no
/// rays.
pub fn show_vehicle(
    world: &World,
    vehicle: Entity,
    at: &WorldTransform,
    velocity: &Velocity,
    shown: &VehicleShown,
    far: bool,
) -> Option<VehicleTelemetry> {
    let v = world.get::<Vehicle>(vehicle)?;
    let model = world.resource::<VehicleModels>()?.get(v.model)?;
    let physics = world.resource::<PhysicsWorld>()?;
    let desc = model.desc();
    let damage = DamageEffects::in_world(world, vehicle, model);
    let chassis = ChassisKinematics {
        position: at.position,
        rotation: at.rotation,
        linear: velocity.linear,
        angular: velocity.angular,
        body: physics.body_of(vehicle),
    };
    let turn = at.rotation;
    let com = turn.rotate(vec3(desc.chassis.com_offset));
    let mut out = VehicleTelemetry::shown(model, &chassis, shown);
    if !far {
        out.immersed = immersed(world, physics, desc, &chassis);
    }
    out.rudder_rad = shown.steer * desc.hull.as_ref().map_or(0.0, |hull| hull.max_rudder_rad);
    let mut airborne = desc.wheel_count() > 0;
    let mut put = |index: usize, axle: usize, stands: Option<(f32, Vec3, _)>| {
        let axle = &desc.axles[axle];
        let state = &shown.wheels[index];
        let wheel = &mut out.wheels_mut()[index];
        let steer = shown.steer * axle.max_steer_rad;
        wheel.steer_rad = steer;
        wheel.skid = state.skid;
        wheel.slip_ratio = state.slip;
        let mount = mounts(desc).nth(index).map_or(Vec3::ZERO, |(_, m)| m);
        let radius = damage.radius_m(index, &axle.wheel);
        let hangs = mount - Vec3::Y * (axle.wheel.suspension.rest_length_m + radius);
        let point = stands.map_or(turn.rotate(hangs), |(_, point, _)| point);
        let ahead = turn.rotate(Quat::from_axis_angle(Vec3::Y, -steer).rotate(-Vec3::Z));
        let across = turn.rotate(Quat::from_axis_angle(Vec3::Y, -steer).rotate(Vec3::X));
        let speed = chassis.linear + chassis.angular.cross(point - com);
        let along = speed.dot(ahead);
        let slides = state.slip * along.abs().max(LEAST_SHOWN_MPS);
        wheel.spin_rad_s = (along + slides) / radius;
        wheel.point = crate::wheels::array(point);
        if let Some((compression_m, _, surface)) = stands {
            airborne = false;
            wheel.grounded = true;
            wheel.surface = surface;
            wheel.compression_m = compression_m;
            let sideways = speed.dot(across);
            wheel.slip_angle = euc_math::det::atan2(sideways, along.abs().max(LEAST_SHOWN_MPS));
            wheel.slide_mps = state.skid * Vec3::new(slides, sideways, 0.0).length();
        }
    };
    if far {
        let level = model.stance().ride();
        for (index, (axle, mount)) in mounts(desc).enumerate() {
            if damage.is_lost(index) {
                put(index, axle, None);
                continue;
            }
            let suspension = &desc.axles[axle].wheel.suspension;
            let reach = suspension.rest_length_m + damage.radius_m(index, &desc.axles[axle].wheel);
            let up = level.height_m + mount.y + level.rear * mount.z;
            let compression = (reach - up).clamp(0.0, suspension.rest_length_m);
            let point = turn.rotate(mount - Vec3::Y * (reach - compression));
            put(index, axle, Some((compression, point, Default::default())));
        }
    } else {
        for (index, (axle, _)) in mounts(desc).enumerate() {
            if damage.is_lost(index) {
                put(index, axle, None);
            }
        }
        look(
            world,
            physics,
            model,
            &chassis,
            &damage,
            |index, axle, found| {
                let stands = found.map(|c| (c.compression_m, c.point, c.surface));
                put(index, axle, stands);
            },
        );
    }
    out.airborne = airborne;
    Some(out)
}
