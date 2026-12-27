//! Seats in vehicles (GAME-15; the feature `vehicles`): a vehicle is a [`Mountable`] whose seats
//! are on its own frame, and [`crate::start_mount`], [`crate::change_seat`] and
//! [`crate::request_dismount`] do the rest, as they do for a ridden animal.
//!
//! - [`seats_of`] makes the `Mountable` of a description. Give the vehicle that and an
//!   `Interactable`, and a pawn gets in by use.
//! - [`VEHICLE_SEATS`] throws off who sat on a two-wheeler that fell or in a vehicle that blew up,
//!   and sees to a vehicle its driver left: its handbrake on when it stands (its brake, where it
//!   has no handbrake), its input at rest
//!   when it rolls, and nobody to balance a two-wheeler that was left at speed.
//! - [`drive_seated`] writes the `VehicleInput` of each vehicle from the frame of the player who
//!   sits at its wheel, and [`control_mode`] says which controls a player's pawn needs.
//!
//! Over a network the server does all this for its pawns, and prediction writes the driver's input
//! ([`drive_seated`] leaves those alone); `euc_gameplay_net` tells the clients (GAME-73). A
//! [`crate::SaveGame`] keeps who sits where, but not a vehicle's handbrake.

use euc_ecs::{Component, Entity, QueryState, World};
use euc_input::{ControlMode, InputFrame};
use euc_math::{Transform, Vec3};
use euc_physics::WorldTransform;
use euc_vehicles::{
    AssistMask, DamagePhase, ExternalVehicle, SeatRole, Vehicle, VehicleDamage, VehicleDesc,
    VehicleEvent, VehicleInput, VehicleModels, VehicleRules, VehicleSettings, Wheels,
};
use serde::{Deserialize, Serialize};

use crate::riding::{throw_off, too_fast, under, velocity_of};
use crate::{
    MountRefusal, MountSeat, Mountable, RidePhase, Riding, SeatCamera, SeatLean, SeatShot,
    VehicleIntent, WarpedMontage,
};

/// Throws riders off and sees to vehicles without a driver. After `gameplay.riders`, before
/// `gameplay.movement` and the vehicles' own systems.
pub const VEHICLE_SEATS: &str = "gameplay.vehicle_seats";

/// Getting in and out stops above this speed, in metres per second.
const MOST_MPS: f32 = 2.0;
/// Slower than this a vehicle that was left stands.
const STANDS_MPS: f32 = 0.5;

/// How a game's characters sit in a vehicle, for [`seats_of`].
#[derive(Clone, Debug, PartialEq)]
pub struct SeatFit {
    /// Where a rider's origin, its feet when it stands, is from the seat's point, in the vehicle's
    /// frame.
    pub origin: Vec3,
    /// Played on the rider, as [`Mountable::mount_montage`] is.
    pub mount_montage: Option<WarpedMontage>,
    pub dismount_montage: Option<WarpedMontage>,
    pub lean: Option<SeatLean>,
    /// [`Mountable::max_speed_mps`].
    pub max_speed_mps: Option<f32>,
    /// [`Mountable::driver_first`].
    pub driver_first: bool,
    /// Whether, and how far round, whoever drives may shoot: [`MountSeat::shoot`]. For one seat
    /// alone, change it in what [`seats_of`] gives.
    pub driver_shoots: SeatShot,
    /// The same for everybody else.
    pub passengers_shoot: SeatShot,
}

impl Default for SeatFit {
    /// A pose that sits 0.9 m above the character's origin, no montages and no lean; the driver's
    /// seat first, up to 2 m/s. Nobody shoots.
    fn default() -> Self {
        Self {
            origin: Vec3::new(0.0, -0.9, 0.0),
            mount_montage: None,
            dismount_montage: None,
            lean: None,
            max_speed_mps: Some(MOST_MPS),
            driver_first: true,
            driver_shoots: SeatShot::Never,
            passengers_shoot: SeatShot::Never,
        }
    }
}

/// The seats of `desc`, in its order, each with its own door and camera.
pub fn seats_of(desc: &VehicleDesc, fit: &SeatFit) -> Mountable {
    let vec3 = |[x, y, z]: [f32; 3]| Vec3::new(x, y, z);
    let seats = desc.seats.iter().zip(0u8..).map(|(seat, index)| {
        let at = vec3(seat.position);
        MountSeat {
            drives: seat.role == SeatRole::Driver,
            shoot: match seat.role {
                SeatRole::Driver => fit.driver_shoots,
                _ => fit.passengers_shoot,
            },
            lean: fit.lean.clone(),
            exit: Some(index),
            camera: Some(SeatCamera {
                seat: at,
                offset: vec3(seat.camera_offset),
            }),
            ..MountSeat::on_entity(Transform {
                translation: at + fit.origin,
                ..Transform::IDENTITY
            })
        }
    });
    let exits = desc.seats.iter().map(|seat| vec3(seat.exit_position));
    Mountable {
        mount_montage: fit.mount_montage.clone(),
        dismount_montage: fit.dismount_montage.clone(),
        driver_first: fit.driver_first,
        max_speed_mps: fit.max_speed_mps,
        ..Mountable::new(seats.collect(), exits.collect())
    }
}

/// On a vehicle whose riders the network knows of, on its server: predicted pawns may get in.
/// `euc_gameplay_net` puts it there. A client's vehicles have their `ExternalVehicle` and take
/// nobody: the server is asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkedSeats {
    /// The game gave the vehicle to a player itself. Its wheel is not to be had by getting in; its
    /// other seats are.
    pub wheel_is_given: bool,
}

impl Component for NetworkedSeats {}

fn networked(world: &World, vehicle: Entity) -> bool {
    followed(world, vehicle) || world.get::<NetworkedSeats>(vehicle).is_some()
}

/// On a client: the server says who sits in it.
pub(crate) fn followed(world: &World, vehicle: Entity) -> bool {
    world.get::<ExternalVehicle>(vehicle).is_some()
}

pub(crate) fn seats_online(world: &World, vehicle: Entity) -> bool {
    networked(world, vehicle) && !followed(world, vehicle)
}

pub(crate) fn wheel_is_given(world: &World, vehicle: Entity) -> bool {
    let seats = world.get::<NetworkedSeats>(vehicle);
    seats.is_some_and(|seats| seats.wheel_is_given)
}

fn desc_of(world: &World, vehicle: Entity) -> Option<&VehicleDesc> {
    let model = world.get::<Vehicle>(vehicle)?.model;
    Some(world.resource::<VehicleModels>()?.get(model)?.desc())
}

fn has_fallen(world: &World, vehicle: Entity) -> bool {
    world.get::<Wheels>(vehicle).is_some_and(Wheels::has_fallen)
}

/// Why nobody may get into `vehicle`; `None` for any other mount.
pub(crate) fn refusal(world: &World, vehicle: Entity) -> Option<MountRefusal> {
    world.get::<Vehicle>(vehicle)?;
    let damage = world.get::<VehicleDamage>(vehicle);
    if followed(world, vehicle) {
        Some(MountRefusal::Predicted)
    } else if has_fallen(world, vehicle)
        || damage.is_some_and(|d| d.phase() == DamagePhase::Exploded)
    {
        Some(MountRefusal::NotMountable)
    } else {
        None
    }
}

/// The vehicle `pawn` sits in, and whether it drives it. One that is being thrown off drives no
/// more.
pub fn seat_of(world: &World, pawn: Entity) -> Option<(Entity, SeatRole)> {
    let riding = world.get::<Riding>(pawn)?;
    world.get::<Vehicle>(riding.mount)?;
    if riding.phase != RidePhase::Seated {
        return None;
    }
    let role = if drives(world, riding) {
        SeatRole::Driver
    } else {
        SeatRole::Passenger
    };
    Some((riding.mount, role))
}

fn drives(world: &World, riding: &Riding) -> bool {
    let mountable = world.get::<Mountable>(riding.mount);
    let seat = mountable.and_then(|m| m.seats.get(usize::from(riding.seat)));
    riding.phase == RidePhase::Seated && !riding.thrown() && seat.is_some_and(|seat| seat.drives)
}

/// The controls `pawn` needs now, for [`euc_input::ControlModes::set`].
pub fn control_mode(world: &World, pawn: Entity) -> ControlMode {
    match seat_of(world, pawn) {
        Some((_, SeatRole::Driver)) => ControlMode::Driving,
        Some((_, SeatRole::Passenger)) => ControlMode::Passenger,
        None => match world.get::<Riding>(pawn) {
            Some(riding) if riding.phase == RidePhase::Seated => ControlMode::Riding,
            _ => ControlMode::OnFoot,
        },
    }
}

/// Writes the [`VehicleInput`] of every vehicle whose driver has a frame here, each a player's
/// pawn and what that player asked this tick. Call it before the tick runs. A driver without a
/// frame, a bot, writes its vehicle's input itself.
pub fn drive_seated(world: &mut World, intent: &VehicleIntent, frames: &[(Entity, &InputFrame)]) {
    for (pawn, frame) in frames {
        let Some((vehicle, SeatRole::Driver)) = seat_of(world, *pawn) else {
            continue;
        };
        if networked(world, vehicle) {
            continue;
        }
        let asked = intent.read_for(world, vehicle, Some(frame));
        if let Some(input) = world.get_mut::<VehicleInput>(vehicle) {
            *input = VehicleInput {
                assists_override: input.assists_override,
                ..asked
            };
        }
    }
}

/// On a vehicle that has a driver, or had one and still goes on without: what is to be done as
/// they leave, and once it stands.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AtTheWheel {
    /// Somebody sat there last tick.
    driven: bool,
    /// The `assists_override` it had before nobody balanced it.
    before: Option<Option<AssistMask>>,
}

impl Component for AtTheWheel {}

/// `gameplay.vehicle_seats`: see [`VEHICLE_SEATS`]. Keeps its queries and lists between ticks.
#[derive(Default)]
pub(crate) struct VehicleSeats {
    riders: Option<QueryState<(Entity, &'static Riding)>>,
    wheels: Option<QueryState<(Entity, &'static AtTheWheel)>>,
    /// Vehicle and rider.
    seated: Vec<(Entity, Entity)>,
    /// Vehicles with a driver, sorted.
    driven: Vec<Entity>,
    left: Vec<(Entity, AtTheWheel)>,
    thrown: Vec<(Entity, Option<Vec3>)>,
}

impl VehicleSeats {
    pub(crate) fn run(&mut self, world: &mut World) {
        if world.resource::<VehicleModels>().is_none() {
            return;
        }
        self.throw(world);
        self.driven.clear();
        let riders = self.riders.get_or_insert_with(|| QueryState::new(world));
        let riders = riders.iter(world).map(|(_, riding)| riding);
        let at_wheel = riders.filter(|riding| drives(world, riding));
        self.driven.extend(at_wheel.map(|riding| riding.mount));
        self.driven.retain(|vehicle| {
            world.get::<Vehicle>(*vehicle).is_some() && !followed(world, *vehicle)
        });
        self.driven
            .sort_unstable_by_key(|vehicle| vehicle.to_bits());
        for vehicle in &self.driven {
            take_wheel(world, *vehicle);
        }
        self.left.clear();
        let wheels = self.wheels.get_or_insert_with(|| QueryState::new(world));
        let left = wheels.iter(world).map(|(vehicle, wheel)| (vehicle, *wheel));
        let driven = &self.driven;
        self.left.extend(left.filter(|(vehicle, _)| {
            let bits = vehicle.to_bits();
            driven.binary_search_by_key(&bits, |v| v.to_bits()).is_err()
        }));
        self.left
            .sort_unstable_by_key(|(vehicle, _)| vehicle.to_bits());
        for (vehicle, wheel) in &self.left {
            if followed(world, *vehicle) {
                // The server's now, with its input.
                let _ = world.remove::<AtTheWheel>(*vehicle);
                continue;
            }
            go_on_alone(world, *vehicle, *wheel);
        }
    }

    /// Off a two-wheeler that fell, as fast as its seat went, and out of what blew up.
    fn throw(&mut self, world: &mut World) {
        self.thrown.clear();
        let events = world.events::<VehicleEvent>();
        self.thrown.extend(events.filter_map(|event| match *event {
            // One that was put upright since goes on with its rider (GAME-74).
            VehicleEvent::RiderEjected { vehicle, velocity } => {
                let upright = world
                    .get::<Wheels>(vehicle)
                    .is_some_and(|w| !w.has_fallen());
                (!upright).then_some((vehicle, Some(velocity)))
            }
            VehicleEvent::Destroyed { vehicle } => Some((vehicle, None)),
            _ => None,
        }));
        if self.thrown.is_empty() {
            return;
        }
        self.seated.clear();
        let riders = self.riders.get_or_insert_with(|| QueryState::new(world));
        let riders = riders.iter(world);
        self.seated
            .extend(riders.map(|(rider, riding)| (riding.mount, rider)));
        self.seated
            .sort_unstable_by_key(|(_, rider)| rider.to_bits());
        for (vehicle, velocity) in &self.thrown {
            let on_it = self.seated.iter().filter(|(mount, _)| mount == vehicle);
            for (_, rider) in on_it {
                let at = world.get::<WorldTransform>(*rider).map(|t| t.position);
                let velocity = velocity.unwrap_or_else(|| velocity_of(world, *vehicle, at));
                throw_off(world, *rider, velocity);
            }
        }
    }
}

/// Somebody sits at the wheel: what a rolling two-wheeler was left with ends.
fn take_wheel(world: &mut World, vehicle: Entity) {
    let had = world.get::<AtTheWheel>(vehicle).copied();
    if let Some(before) = had.and_then(|had| had.before) {
        restore(world, vehicle, before);
    }
    let now = AtTheWheel {
        driven: true,
        before: None,
    };
    if had != Some(now) {
        let _ = world.insert(vehicle, now);
    }
}

fn restore(world: &mut World, vehicle: Entity, before: Option<AssistMask>) {
    if let Some(input) = world.get_mut::<VehicleInput>(vehicle) {
        input.assists_override = before;
    }
}

/// Nobody drives `vehicle`, who did last tick or left it at speed before.
fn go_on_alone(world: &mut World, vehicle: Entity, wheel: AtTheWheel) {
    if !wheel.driven {
        let stands = velocity_of(world, vehicle, None).length() < STANDS_MPS;
        if stands && !has_fallen(world, vehicle) {
            if let Some(before) = wheel.before {
                restore(world, vehicle, before);
            }
            // Upright again, it would roll off a slope.
            let (handbrake, brake) = parked(world, vehicle);
            if let Some(input) = world.get_mut::<VehicleInput>(vehicle) {
                (input.handbrake, input.brake) = (handbrake, brake);
            }
            let _ = world.remove::<AtTheWheel>(vehicle);
        }
        return;
    }
    let at = world.get::<WorldTransform>(vehicle).map(|t| t.position);
    let on = at.and_then(|at| under(world, vehicle, vehicle, at));
    let limit = world
        .get::<Mountable>(vehicle)
        .and_then(|m| m.max_speed_mps);
    let rolls = too_fast(world, Some(limit.unwrap_or(MOST_MPS)), vehicle, on);
    let unheld = if rolls {
        nobody_balances(world, vehicle)
    } else {
        None
    };
    let (handbrake, brake) = if rolls {
        (false, 0.0)
    } else {
        parked(world, vehicle)
    };
    let Some(input) = world.get_mut::<VehicleInput>(vehicle) else {
        let _ = world.remove::<AtTheWheel>(vehicle);
        return;
    };
    let had = input.assists_override;
    *input = VehicleInput {
        handbrake,
        brake,
        assists_override: unheld.or(had),
        ..VehicleInput::default()
    };
    if unheld.is_some() {
        let on_its_own = AtTheWheel {
            driven: false,
            before: Some(had),
        };
        let _ = world.insert(vehicle, on_its_own);
    } else {
        let _ = world.remove::<AtTheWheel>(vehicle);
    }
}

/// The handbrake and the brake a vehicle is left on: the brake holds one whose axles have no
/// handbrake, such as a motorbike.
fn parked(world: &World, vehicle: Entity) -> (bool, f32) {
    let axles = desc_of(world, vehicle).map(|desc| desc.axles.as_slice());
    let by_handbrake = axles.is_none_or(|a| a.is_empty() || a.iter().any(|a| a.handbrake));
    (true, if by_handbrake { 0.0 } else { 1.0 })
}

/// The assists of a two-wheeler as they are, but for its balance; `None` for anything else.
fn nobody_balances(world: &World, vehicle: Entity) -> Option<AssistMask> {
    let desc = desc_of(world, vehicle)?;
    if !desc.class.is_two_wheeler() {
        return None;
    }
    let input = world.get::<VehicleInput>(vehicle)?;
    let rules = world
        .get::<VehicleRules>(vehicle)
        .map(|rules| rules.assists);
    let settings = world.resource::<VehicleSettings>().map(|s| s.assists);
    let allowed = rules.or(settings).unwrap_or(AssistMask::ALL);
    let on = input.assists_override.unwrap_or(AssistMask {
        abs: desc.assists.abs && allowed.abs,
        tcs: desc.assists.tcs && allowed.tcs,
        esc: desc.assists.esc && allowed.esc,
        steering: desc.assists.steering && allowed.steering,
        countersteer: desc.assists.countersteer && allowed.countersteer,
        balance: false,
    });
    Some(AssistMask {
        balance: false,
        ..on
    })
}
