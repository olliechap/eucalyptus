//! What a vehicle tells the rest of a game after each tick: [`VehicleTelemetry`] and
//! [`VehicleEvent`] (vehicles spec, Telemetry and events).
//!
//! Audio, effects, the HUD, haptics and AI read these; this crate calls none of them, and the step
//! reads nothing back, so telemetry can never change how a vehicle drives.

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, Event, QueryState, World};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_physics::{
    CollisionEvent, PhysicsMaterialId, PhysicsWorld, SurfaceType, Velocity, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::drivetrain::rpm;
use crate::lean::RiderMotions;
use crate::{
    ChassisKinematics, DamageComponentId, DamageSummary, Vehicle, VehicleInput, VehicleModel,
    VehicleModels, VehicleSettings, VehicleShown, WheelState, Wheels, MAX_WHEELS,
};

/// One wheel, for sound, smoke, dust and rumble.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WheelTelemetry {
    pub grounded: bool,
    /// What it stands on; [`SurfaceType`]'s default in the air.
    pub surface: SurfaceType,
    /// How fast it turns, positive when it rolls forward.
    pub spin_rad_s: f32,
    /// How far it is steered, to the right.
    pub steer_rad: f32,
    /// 0 rolling freely, positive under drive, -1 locked.
    pub slip_ratio: f32,
    /// In radians, positive when it travels to the right of where it points.
    pub slip_angle: f32,
    /// In newtons.
    pub load_n: f32,
    /// How much of the contact patch slides: 0 gripping, 1 all of it.
    pub skid: f32,
    /// How fast the sliding rubber is dragged over the ground: what a skid's sound and smoke
    /// follow. A tyre can be at its limit and hardly move.
    pub slide_mps: f32,
    /// How far the suspension is compressed from its rest length.
    pub compression_m: f32,
    /// The middle of the contact patch from the vehicle's position, in world axes.
    pub point: [f32; 3],
}

impl WheelTelemetry {
    fn of(wheel: &WheelState) -> Self {
        Self {
            grounded: wheel.grounded,
            surface: wheel.surface,
            spin_rad_s: wheel.spin_rad_s,
            steer_rad: wheel.steer_rad,
            slip_ratio: wheel.slip[0],
            slip_angle: det::atan2(wheel.slip[1], 1.0),
            load_n: wheel.load_n,
            skid: wheel.skid,
            slide_mps: wheel.slide_mps,
            compression_m: wheel.compression_m,
            point: wheel.point,
        }
    }
}

/// A vehicle as the last tick left it. The plugin gives every vehicle one and fills it after the
/// physics step; nothing in the simulation reads it. A Kinematic vehicle has a speed and no
/// wheels or engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VehicleTelemetry {
    /// Along where the vehicle points, so negative in reverse.
    pub speed_mps: f32,
    pub engine_rpm: f32,
    /// What the engine gives, as a share of its full torque at this speed.
    pub engine_load: f32,
    /// -1 reverse, 0 neutral, 1 and up forward.
    pub gear: i8,
    /// The gearbox is between gears and drives nothing.
    pub shifting: bool,
    /// The throttle the step used, 0 to 1.
    pub throttle: f32,
    /// It has wheels and none of them touches the ground.
    pub airborne: bool,
    /// How far a two-wheeler leans, to the right; 0 for any other vehicle.
    pub lean_rad: f32,
    /// A two-wheeler lies, or is about to: [`Wheels::has_fallen`].
    pub fallen: bool,
    /// How much of a hull's volume is under water, 0 to 1; 0 for a vehicle without one.
    pub immersed: f32,
    /// Where a hull's rudder stands, to the right.
    pub rudder_rad: f32,
    /// What its propeller pushes with, negative astern. 0 where the vehicle is only shown.
    pub thrust_n: f32,
    pub damage: DamageSummary,
    count: u8,
    wheels: [WheelTelemetry; MAX_WHEELS],
}

impl Component for VehicleTelemetry {}

impl VehicleTelemetry {
    /// Its wheels, axle by axle, left before right.
    pub fn wheels(&self) -> &[WheelTelemetry] {
        &self.wheels[..usize::from(self.count).min(MAX_WHEELS)]
    }

    /// All of a vehicle that somebody else simulates but its wheels, which are as many as it has
    /// and in the air.
    pub(crate) fn shown(
        model: &VehicleModel,
        chassis: &ChassisKinematics,
        shown: &VehicleShown,
    ) -> Self {
        let redline = model.driveline().redline_and_clutch();
        let speed = -chassis.linear.dot(chassis.rotation.rotate(Vec3::Z));
        Self {
            speed_mps: if speed.is_finite() { speed } else { 0.0 },
            engine_rpm: shown.engine * redline.map_or(0.0, |(redline, _)| rpm(redline)),
            engine_load: shown.throttle,
            gear: shown.gear,
            throttle: shown.throttle,
            lean_rad: if model.desc().class.is_two_wheeler() {
                lean_of(chassis.rotation)
            } else {
                0.0
            },
            fallen: shown.fallen,
            count: model.desc().wheel_count() as u8,
            ..Self::default()
        }
    }

    pub(crate) fn wheels_mut(&mut self) -> &mut [WheelTelemetry; MAX_WHEELS] {
        &mut self.wheels
    }

    fn of(parts: &Read<'_>) -> Self {
        let mut out = Self::default();
        if let (Some(velocity), Some(at)) = (parts.velocity, parts.at) {
            let speed = -velocity.linear.dot(at.rotation.rotate(Vec3::Z));
            if speed.is_finite() {
                out.speed_mps = speed;
            }
        }
        if let Some(at) = parts.at.filter(|_| parts.leans) {
            out.lean_rad = lean_of(at.rotation);
        }
        let Some(wheels) = parts.wheels else {
            return out;
        };
        out.fallen = wheels.has_fallen();
        let train = wheels.drivetrain();
        out.engine_rpm = train.engine_rpm();
        out.engine_load = train.load;
        out.gear = train.gear;
        out.shifting = train.shift_left_s > 0.0;
        out.throttle = parts.input.map_or(0.0, |input| input.sanitised().throttle);
        out.immersed = wheels.hull.immersed;
        out.rudder_rad = wheels.hull.rudder_rad;
        out.thrust_n = wheels.hull.thrust_n;
        out.airborne = !wheels.states().is_empty() && wheels.grounded() == 0;
        out.count = wheels.states().len() as u8;
        for (out, wheel) in out.wheels.iter_mut().zip(wheels.states()) {
            *out = WheelTelemetry::of(wheel);
        }
        out
    }
}

/// What a vehicle's telemetry is made of.
type Parts = (
    (Entity, &'static Vehicle, &'static mut VehicleTelemetry),
    (
        Option<&'static Velocity>,
        Option<&'static WorldTransform>,
        Option<&'static Wheels>,
        Option<&'static VehicleInput>,
    ),
);

struct Read<'a> {
    velocity: Option<&'a Velocity>,
    at: Option<&'a WorldTransform>,
    wheels: Option<&'a Wheels>,
    input: Option<&'a VehicleInput>,
    /// It is a two-wheeler.
    leans: bool,
}

/// Something that happened to a vehicle. Like every event, it is read in the next run of the
/// schedule, with the `CollisionEvent` it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum VehicleEvent {
    /// The chassis was struck, by at least physics' `impact_impulse_threshold`. Two vehicles that
    /// collide give one each. A wheel's landing is not one: it is in the wheel's load.
    Impact {
        vehicle: Entity,
        other: Entity,
        point: WorldPos,
        /// Out of what was struck, towards the vehicle.
        normal: Vec3,
        /// In newton seconds.
        impulse: f32,
        /// The surface struck.
        surface: SurfaceType,
    },
    /// A component lost health: how much is left, in the description's units. Not raised for what
    /// an explosion takes.
    ComponentDamaged {
        vehicle: Entity,
        component: DamageComponentId,
        health: f32,
    },
    /// A tyre gave way, and its wheel rolls on the rim.
    TyreBurst { vehicle: Entity, wheel: u8 },
    /// The fuel tank gave way in a vehicle that can burn.
    CaughtFire { vehicle: Entity },
    /// The rider of a two-wheeler lost hold of it: it leant or slid too far, or was hit too hard.
    /// Raised once for each fall, and not for one that nobody holds ([`crate::AssistMask::balance`]
    /// off). Who sat on it is the game's to know.
    RiderEjected {
        vehicle: Entity,
        /// How fast the driver's seat went before the fall, or the crash, slowed it.
        velocity: Vec3,
    },
    /// It burnt until it exploded. The blast is the game's.
    Destroyed { vehicle: Entity },
}

impl Event for VehicleEvent {}

fn model_of(world: &World, vehicle: Entity) -> Option<&VehicleModel> {
    let vehicle = world.get::<Vehicle>(vehicle)?;
    world.resource::<VehicleModels>()?.get(vehicle.model)
}

/// How far a two-wheeler turned like this leans to the right.
fn lean_of(turn: Quat) -> f32 {
    let (up, nose) = (turn.rotate(Vec3::Y), turn.rotate(-Vec3::Z));
    let right = nose.cross(Vec3::Y).normalize_or_zero();
    det::atan2(up.dot(right), up.y)
}

/// The `vehicles.telemetry` system.
#[derive(Default)]
pub(crate) struct TelemetrySystem {
    vehicles: Option<QueryState<Parts>>,
    /// The models that lean.
    leaning: Vec<AssetId>,
    fell: Vec<Entity>,
    events: Vec<VehicleEvent>,
    /// Two-wheelers that were hit, and how hard: 1 is what throws a rider off.
    hits: Vec<(Entity, f32)>,
}

impl TelemetrySystem {
    pub fn run(&mut self, world: &mut World) {
        self.throw(world);
        let leans = |model: &VehicleModel| model.desc().class.is_two_wheeler();
        self.leaning.clear();
        if let Some(models) = world.resource::<VehicleModels>() {
            let leaning = models.iter().filter(|(_, model)| leans(model));
            self.leaning.extend(leaning.map(|(id, _)| id));
        }
        let vehicles = self.vehicles.get_or_insert_with(|| world.query());
        for ((vehicle, what, had), (velocity, at, wheels, input)) in vehicles.iter_mut(world) {
            let parts = Read {
                velocity,
                at,
                wheels,
                input,
                leans: self.leaning.contains(&what.model),
            };
            let now = VehicleTelemetry::of(&parts);
            if now.fallen && !had.fallen {
                self.fell.push(vehicle);
            }
            *had = now;
        }
        for vehicle in self.fell.drain(..) {
            // One without a step this tick came as it is, out of a saved game or a message.
            let motions = world.resource::<RiderMotions>();
            if let Some(velocity) = motions.and_then(|m| m.of(vehicle)) {
                self.events
                    .push(VehicleEvent::RiderEjected { vehicle, velocity });
            }
        }
        if let Some(motions) = world.resource_mut::<RiderMotions>() {
            motions.clear();
        }
        self.impacts(world);
        for event in self.events.drain(..) {
            world.send_event(event);
        }
    }

    /// Has whoever rides a two-wheeler that was hit hard enough let go of it, where hits are this
    /// world's to decide.
    fn throw(&mut self, world: &mut World) {
        self.hits.clear();
        let (Some(physics), Some(settings)) = (
            world.resource::<PhysicsWorld>(),
            world.resource::<VehicleSettings>(),
        ) else {
            return;
        };
        if !settings.takes_damage {
            return;
        }
        for event in physics.events() {
            let CollisionEvent::Impact { a, b, impulse, .. } = *event else {
                continue;
            };
            for vehicle in [a, b] {
                if world.get::<Wheels>(vehicle).is_none_or(Wheels::has_fallen) {
                    continue;
                }
                let Some(desc) = model_of(world, vehicle).map(VehicleModel::desc) else {
                    continue;
                };
                if !desc.class.is_two_wheeler() {
                    continue;
                }
                // Whatever struck it in the tick, together.
                let slowed = impulse / desc.chassis.mass_kg / desc.lean.thrown_mps;
                match self.hits.iter_mut().find(|(hit, _)| *hit == vehicle) {
                    Some((_, by)) => *by += slowed,
                    None => self.hits.push((vehicle, slowed)),
                }
            }
        }
        for (vehicle, by) in &self.hits {
            if *by >= 1.0
                && let Some(wheels) = world.get_mut::<Wheels>(*vehicle)
            {
                wheels.fallen = true;
            }
        }
    }

    /// Physics' events, in its fixed order.
    fn impacts(&mut self, world: &World) {
        let Some(physics) = world.resource::<PhysicsWorld>() else {
            return;
        };
        let surface = |material: PhysicsMaterialId| physics.desc().materials.get(material).surface;
        for event in physics.events() {
            let CollisionEvent::Impact {
                a,
                b,
                point,
                normal,
                impulse,
                material_a,
                material_b,
            } = *event
            else {
                continue;
            };
            // The normal points from a to b.
            for (vehicle, other, normal, struck) in
                [(a, b, -normal, material_b), (b, a, normal, material_a)]
            {
                if world.get::<Vehicle>(vehicle).is_some() {
                    self.events.push(VehicleEvent::Impact {
                        vehicle,
                        other,
                        point,
                        normal,
                        impulse,
                        surface: surface(struck),
                    });
                }
            }
        }
    }
}
