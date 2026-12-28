//! Seats in networked vehicles (GAME-73): who sits where, on the wire and on both sides.
//!
//! The server runs `euc_gameplay`'s seats (`riding`, `vehicle_seats`) on its own pawns, from each
//! player's own `use`. A client predicts neither getting in nor out; it is told, by a [`NetSeat`]
//! on the pawn.
//!
//! - **Server** ([`SYNC_RIDES`]). A pawn that got in gets its `NetSeat`, and its `NetPawn` stands
//!   still from then on, where the pawn stood; one that got out has its mirrors written from where
//!   gameplay put it, and is marked as teleported. The vehicle is given to the player at the wheel
//!   and taken back when they leave it. One that the game gave to somebody itself stays theirs:
//!   others can ride along, but not take the wheel. [`PLACE_RIDERS`] puts the pawns on their seats
//!   after the physics step, so interest, hearing and records find them there.
//! - **The pawn step.** A pawn with a seat does not move, on either side. It is on the seat, from
//!   the vehicle's own state at that tick, in a tick that is simulated again too. Its weapon has no
//!   trigger, and none until the trigger has been released once after it got out.
//! - **Clients** ([`FOLLOW_RIDES`]). Its body is out of the scene, it has a `Riding`, by which the
//!   controls and the camera go, and it is drawn in the vehicle as that is drawn
//!   (`euc_physics::DrawnOn`). Another player's pawn gets in and out at render time, with the
//!   vehicle it is drawn in. A vehicle gets its `Mountable` here from [`NetSeatFit`].

use euc_ecs::{Component, Entity, QueryState, Resource, With, World};
use euc_gameplay::{
    end_followed_ride, follow_ride, pawn_capsule, seat_of, seats_of, CharacterMovement,
    HitZoneCollider, LeftSeat, Mountable, MovementMode, MovementParams, NetworkedSeats, RidePhase,
    Riding, SeatFit, SeatShot,
};
use euc_math::{Transform, Vec3};
use euc_netcode::{
    drawn_or, mark_teleport, HostOwned, Interpolated, Predicted, PredictedComponent,
};
use euc_physics::{Collider, DrawnOn, PhysicsWorld, RigidBody, WorldTransform};
use euc_reflect::Reflect;
use euc_replication::{NetEntity, NetId, NetRelevancyParent, NetReplicate, Owner, Replicated};
use euc_transport::NetCodec;
use euc_vehicles::{SeatRole, Vehicle, VehicleInput, VehicleModels};

use crate::{NetPawn, NetPawnMotion, NetVehicle};

/// The server's world system after `gameplay.vehicle_seats`, and again as [`SYNC_RIDES_LATE`], that
/// writes who sits where and gives vehicles to their drivers.
pub const SYNC_RIDES: &str = "gameplay_net.sync_rides";
/// [`SYNC_RIDES`] once more after the tick's uses and respawns, before the motion record.
pub const SYNC_RIDES_LATE: &str = "gameplay_net.sync_rides_late";
/// The world system after `physics.sync_out` that puts riders on their seats: on the server all, on
/// a client those it does not predict.
pub const PLACE_RIDERS: &str = "gameplay_net.place_riders";
/// The prediction system after the physics step that puts a client's own pawn on its seat.
pub const PLACE_RIDER: &str = "gameplay_net.place_rider";
/// The client's world system after `gameplay_net.follow_vehicles` that seats everybody whom the
/// server seated.
pub const FOLLOW_RIDES: &str = "gameplay_net.follow_rides";

/// Seconds a rider is drawn on its way onto a seat.
const EASE_S: f32 = 0.2;

/// Which seat of which vehicle a networked pawn sits on. On every networked pawn from the start, so
/// that prediction's history has it at every tick.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All)]
#[predicted]
pub struct NetSeat {
    /// The vehicle, or [`NetEntity::UNMAPPED`] on foot.
    pub mount: NetEntity,
    /// The index in its `Mountable::seats`.
    pub seat: u8,
    /// The pawn's weapon has no trigger: it sits where nobody shoots, or has held the trigger since
    /// it changed seats.
    pub safe: bool,
    /// It left its last seat to be somewhere else (a respawn), and not beside the vehicle.
    pub away: bool,
}

impl Component for NetSeat {}

impl Default for NetSeat {
    fn default() -> Self {
        Self {
            mount: NetEntity::UNMAPPED,
            seat: 0,
            safe: false,
            away: false,
        }
    }
}

impl NetSeat {
    /// The vehicle and the seat in it, unless the pawn is on foot.
    pub fn seat(&self) -> Option<(NetEntity, u8)> {
        (self.mount != NetEntity::UNMAPPED).then_some((self.mount, self.seat))
    }
}

/// It changes at a tick, and is never between two.
impl Interpolated for NetSeat {
    fn interpolate(a: &Self, b: &Self, t: f32, _dt_s: f32) -> Self {
        if t >= 1.0 {
            *b
        } else {
            *a
        }
    }

    fn extrapolate(last: &Self, _dt_s: f32) -> Self {
        *last
    }
}

/// How a game's characters sit in its networked vehicles: a client's vehicles get their
/// `Mountable` from it. A game that does not use `SeatFit::default()` inserts it, the same as it
/// gives its server's vehicles.
#[derive(Clone, Debug, Default)]
pub struct NetSeatFit(pub SeatFit);

impl Resource for NetSeatFit {}

/// Whose hands a vehicle is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hands {
    Client(Owner),
    Host,
}

impl Hands {
    fn of(world: &World, entity: Entity) -> Option<Self> {
        match world.get::<Owner>(entity) {
            Some(owner) => Some(Self::Client(*owner)),
            None => world.get::<HostOwned>(entity).map(|_| Self::Host),
        }
    }

    fn give(self, world: &mut World, entity: Entity) {
        let _ = match self {
            Self::Client(owner) => world.insert(entity, owner).map(|_| ()),
            Self::Host => world.insert(entity, HostOwned).map(|_| ()),
        };
    }
}

/// On a vehicle on the server that was given to whoever sits at its wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ByTheSeat {
    /// To these, by nobody else.
    Given(GivenTo),
    /// Taken back. Its input is what `gameplay.vehicle_seats` left it with, or at rest, and
    /// [`crate::HAND_OVER_VEHICLES`] leaves it so.
    TakenBack,
}

/// Opaque outside this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GivenTo(Hands);

impl Component for ByTheSeat {}

/// The entity sits on a seat, by its [`NetSeat`].
pub(crate) fn is_seated(world: &World, pawn: Entity) -> bool {
    let seat = world.get::<NetSeat>(pawn);
    seat.is_some_and(|seat| seat.seat().is_some())
}

fn sorted(world: &mut World, query: &mut Option<QueryState<Entity, With<NetPawn>>>) -> Vec<Entity> {
    let query = query.get_or_insert_with(|| QueryState::new(world));
    let mut pawns: Vec<Entity> = query.iter(world).collect();
    pawns.sort_unstable_by_key(|e| e.to_bits());
    pawns
}

// The server.

/// The mount gameplay has `pawn` seated on, here or gone, and the seat.
fn on_a_seat(world: &World, pawn: Entity) -> Option<(Entity, u8)> {
    let riding = world.get::<Riding>(pawn)?;
    let held = world.get::<CharacterMovement>(pawn)?.mode == MovementMode::External;
    (riding.phase == RidePhase::Seated && held).then_some((riding.mount, riding.seat))
}

/// The networked vehicle `pawn` sits in, and the seat, by gameplay's own state.
fn sits(world: &World, pawn: Entity) -> Option<(Entity, u8)> {
    on_a_seat(world, pawn).filter(|(mount, _)| world.get::<NetVehicle>(*mount).is_some())
}

/// On the server's pawn that sits in a vehicle without a network name yet: its mirrors stand
/// still, and its [`NetSeat`] does not say so.
#[derive(Clone, Copy, Debug)]
struct Unnamed;

impl Component for Unnamed {}

/// Whether the pawn's mirrors stand still: it sits, or is about to be told so ([`sync_pawn`]).
pub(crate) fn is_held(world: &World, pawn: Entity) -> bool {
    is_seated(world, pawn)
        || world.get::<Unnamed>(pawn).is_some()
        || (on_server(world) && sits(world, pawn).is_some())
}

/// [`SYNC_RIDES`]'s queries.
#[derive(Default)]
pub(crate) struct SyncRides {
    pawns: Option<QueryState<Entity, With<NetPawn>>>,
    vehicles: Option<QueryState<Entity, With<NetVehicle>>>,
    drivers: Vec<(Entity, Entity)>,
}

impl SyncRides {
    pub(crate) fn run(&mut self, world: &mut World) {
        let pawns = sorted(world, &mut self.pawns);
        self.drivers.clear();
        for &pawn in &pawns {
            sync_pawn(world, pawn);
            if let Some((vehicle, SeatRole::Driver)) = seat_of(world, pawn)
                && is_seated(world, pawn)
            {
                self.drivers.push((vehicle, pawn));
            }
        }
        let vehicles = self.vehicles.get_or_insert_with(|| QueryState::new(world));
        let mut vehicles: Vec<Entity> = vehicles.iter(world).collect();
        vehicles.sort_unstable_by_key(|e| e.to_bits());
        for vehicle in vehicles {
            let driver = self.drivers.iter().find(|(v, _)| *v == vehicle);
            sync_wheel(world, vehicle, driver.map(|(_, pawn)| *pawn));
        }
    }
}

fn sync_pawn(world: &mut World, pawn: Entity) {
    let was = world.get::<NetSeat>(pawn).copied();
    let now = was.unwrap_or_default();
    if was.is_none() {
        let _ = world.insert(pawn, now);
    }
    let Some((vehicle, seat)) = sits(world, pawn) else {
        // Of a vehicle that went during the tick, `gameplay.riders` stands it up in the next.
        let falls = on_a_seat(world, pawn).is_some_and(|(mount, _)| !world.is_alive(mount));
        let sat = now.seat().is_some() || world.get::<Unnamed>(pawn).is_some();
        if sat && !falls {
            get_out(world, pawn);
        }
        return;
    };
    let Some(mount) = world.get::<NetId>(vehicle).map(|id| id.0) else {
        // A vehicle made this tick has no name yet. The pawn is on its seat until it has one.
        if now.seat().is_none() && !now.safe {
            let _ = world.insert(pawn, NetSeat { safe: true, ..now });
        }
        if world.get::<Unnamed>(pawn).is_none() {
            let _ = world.insert(pawn, Unnamed);
            hold_still(world, pawn);
        }
        return;
    };
    let _ = world.remove::<Unnamed>(pawn);
    if now.seat() == Some((mount, seat)) {
        return;
    }
    if now.seat().is_some_and(|(m, _)| m != mount) {
        keep_left(world, pawn);
    }
    let sat = NetSeat {
        mount,
        seat,
        safe: true,
        away: false,
    };
    let _ = world.insert(pawn, sat);
    if now.seat().is_none() {
        hold_still(world, pawn);
    }
    if world.get::<NetReplicate>(pawn).is_some() {
        let _ = world.insert(pawn, NetRelevancyParent(vehicle));
    }
}

/// The pawn's mirrors as it sits: where it stood, going nowhere, moved by something else.
fn hold_still(world: &mut World, pawn: Entity) {
    if let Some((net, still)) = held_still(world, pawn) {
        let _ = world.insert(pawn, net);
        let _ = world.insert(pawn, NetPawnMotion::capture(&still));
    }
}

fn held_still(world: &World, pawn: Entity) -> Option<(NetPawn, CharacterMovement)> {
    let stood = world.get::<NetPawn>(pawn)?;
    let still = CharacterMovement {
        velocity: Vec3::ZERO,
        grounded: false,
        crouched: false,
        hanging: false,
        facing_yaw: stood.yaw,
        ..world.get::<CharacterMovement>(pawn)?.clone()
    };
    Some((NetPawn::capture(&still, stood.feet()), still))
}

/// Keeps where `pawn` sat until now, for shots at what others saw before ([`LeftSeat`]).
fn keep_left(world: &mut World, pawn: Entity) {
    let sat = world.get::<NetSeat>(pawn).and_then(NetSeat::seat);
    let Some(mount) = sat.and_then(|(mount, _)| vehicle_of(world, pawn, mount)) else {
        return;
    };
    if let Some(tick) = world.resource::<PhysicsWorld>().map(PhysicsWorld::tick) {
        let _ = world.insert(pawn, LeftSeat { mount, tick });
    }
}

fn get_out(world: &mut World, pawn: Entity) {
    keep_left(world, pawn);
    // Gameplay stands a pawn up beside its vehicle in the tick it gets out; what still rides was
    // taken off by something else.
    let away = world.get::<Riding>(pawn).is_some();
    let seat = NetSeat {
        safe: true,
        away,
        ..NetSeat::default()
    };
    let parent = world.get::<NetRelevancyParent>(pawn).map(|p| p.0);
    if parent.is_some_and(|p| world.get::<NetVehicle>(p).is_some() || !world.is_alive(p)) {
        let _ = world.remove::<NetRelevancyParent>(pawn);
    }
    let _ = world.insert(pawn, seat);
    let _ = world.remove::<Unnamed>(pawn);
    crate::plugin::publish_mirrors(world, pawn);
    mark_teleport(world, pawn);
}

/// Writes who sits where for a recording without a network (GAME-79), and nothing that the game
/// reads. A pawn in a vehicle that has no name yet is on foot until it has one. True in a tick in
/// which the pawn got out: others see it cut to where it stands.
pub(crate) fn record_seat(world: &mut World, pawn: Entity) -> bool {
    let was = world.get::<NetSeat>(pawn).copied().unwrap_or_default();
    let on = sits(world, pawn);
    let named = on.and_then(|(vehicle, seat)| Some((world.get::<NetId>(vehicle)?.0, seat)));
    if was.seat() == named {
        return false;
    }
    let Some((mount, seat)) = named else {
        // Of a vehicle that went during the tick, `gameplay.riders` stands it up in the next.
        if on_a_seat(world, pawn).is_some_and(|(mount, _)| !world.is_alive(mount)) {
            return false;
        }
        let away = world.get::<Riding>(pawn).is_some();
        let foot = NetSeat {
            safe: true,
            away,
            ..NetSeat::default()
        };
        let _ = world.insert(pawn, foot);
        return true;
    };
    let sat = NetSeat {
        mount,
        seat,
        safe: true,
        away: false,
    };
    let _ = world.insert(pawn, sat);
    if was.seat().is_none()
        && let Some((net, _)) = held_still(world, pawn)
    {
        let _ = world.insert(pawn, net);
    }
    false
}

/// Gives `vehicle` to the player whose pawn is at its wheel, and takes it back.
fn sync_wheel(world: &mut World, vehicle: Entity, driver: Option<Entity>) {
    let has = Hands::of(world, vehicle);
    let mut given = world.get::<ByTheSeat>(vehicle).copied();
    if let Some(ByTheSeat::Given(GivenTo(to))) = given
        && has != Some(to)
    {
        // The game gave it to somebody else since, or to nobody.
        let _ = world.remove::<ByTheSeat>(vehicle);
        given = None;
    }
    let ours = matches!(given, Some(ByTheSeat::Given(_)));
    let wants = driver.and_then(|pawn| Hands::of(world, pawn));
    if ours && wants != has {
        let _ = world.remove::<Owner>(vehicle);
        let _ = world.remove::<HostOwned>(vehicle);
        let _ = world.insert(vehicle, ByTheSeat::TakenBack);
        // Nobody plays the pawn at its wheel any more, so nothing parks it.
        if driver.is_some()
            && let Some(input) = world.get_mut::<VehicleInput>(vehicle)
        {
            *input = VehicleInput {
                assists_override: input.assists_override,
                ..VehicleInput::default()
            };
        }
    }
    if (ours || has.is_none())
        && wants != has
        && let Some(to) = wants
    {
        to.give(world, vehicle);
        let _ = world.insert(vehicle, ByTheSeat::Given(GivenTo(to)));
    }
    let theirs = matches!(world.get::<ByTheSeat>(vehicle), Some(ByTheSeat::Given(_)));
    let seats = NetworkedSeats {
        wheel_is_given: Hands::of(world, vehicle).is_some() && !theirs,
    };
    if world.get::<NetworkedSeats>(vehicle) != Some(&seats) {
        let _ = world.insert(vehicle, seats);
    }
}

/// Whether the seats took `vehicle` back since [`crate::HAND_OVER_VEHICLES`] last asked: then its
/// input is as it is to be.
pub(crate) fn taken_back(world: &mut World, vehicle: Entity) -> bool {
    if world.get::<ByTheSeat>(vehicle) != Some(&ByTheSeat::TakenBack) {
        return false;
    }
    let _ = world.remove::<ByTheSeat>(vehicle);
    true
}

/// The server's [`PLACE_RIDERS`].
#[derive(Default)]
pub(crate) struct PlaceRiders {
    pawns: Option<QueryState<Entity, With<NetPawn>>>,
    zones: Option<QueryState<(Entity, &'static HitZoneCollider)>>,
    /// Who was moved with their vehicle by the step, by entity, from where and to where.
    moved: Vec<(Entity, WorldTransform, WorldTransform)>,
    bodies: Vec<(Entity, usize)>,
}

impl PlaceRiders {
    pub(crate) fn run(&mut self, world: &mut World) {
        self.moved.clear();
        for pawn in sorted(world, &mut self.pawns) {
            let Some((vehicle, seat)) = sits(world, pawn) else {
                continue;
            };
            let was = world.get::<WorldTransform>(pawn).copied();
            place(world, pawn, vehicle, seat);
            if let (Some(was), Some(&is)) = (was, world.get::<WorldTransform>(pawn))
                && was != is
            {
                self.moved.push((pawn, was, is));
            }
        }
        if !self.moved.is_empty() {
            self.record(world);
        }
    }

    /// A rider's hit zones were posed before the step, by a vehicle that the step then moved. A
    /// player who shoots at the rider saw them on the vehicle, so the tick's record has them there.
    fn record(&mut self, world: &mut World) {
        let zones = self.zones.get_or_insert_with(|| QueryState::new(world));
        self.bodies.clear();
        for (e, zone) in zones.iter(world) {
            let at = self
                .moved
                .binary_search_by_key(&zone.owner.to_bits(), |(pawn, ..)| pawn.to_bits());
            if let Ok(at) = at {
                self.bodies.push((e, at));
            }
        }
        let Some(physics) = world.resource_mut::<PhysicsWorld>() else {
            return;
        };
        for &(e, at) in &self.bodies {
            let (_, was, is) = self.moved[at];
            if let Some(body) = physics.body_of(e) {
                let (from, to) = ((was.position, was.rotation), (is.position, is.rotation));
                physics.carry_recorded(body, from, to);
            }
        }
    }
}

// Both.

/// The seat `pawn` sits on, in the vehicle's frame.
fn seat_offset(world: &World, vehicle: Entity, seat: u8) -> Option<Transform> {
    let mountable = world.get::<Mountable>(vehicle)?;
    let seat = mountable.seats.get(usize::from(seat))?;
    seat.on_entity.then_some(seat.offset)
}

/// Where `vehicle` is at the tick in hand: by its mirror when a client predicts it, as the scene
/// is a step behind.
pub(crate) fn frame_of(world: &World, vehicle: Entity) -> Option<WorldTransform> {
    match world.get::<NetVehicle>(vehicle) {
        Some(net) if world.get::<Predicted>(vehicle).is_some() && !on_server(world) => {
            Some(WorldTransform {
                position: net.position(),
                rotation: net.rotation(),
            })
        }
        _ => world.get::<WorldTransform>(vehicle).copied(),
    }
}

fn on_server(world: &World) -> bool {
    world.resource::<euc_netcode::ServerInputs>().is_some()
}

/// Where a seat at `offset` is on a vehicle at `frame`.
pub(crate) fn seat_at(frame: &WorldTransform, offset: &Transform) -> WorldTransform {
    WorldTransform {
        position: frame
            .position
            .offset(frame.rotation.rotate(offset.translation)),
        rotation: (frame.rotation * offset.rotation).normalize_or_identity(),
    }
}

/// Puts `pawn` on a seat of `vehicle`, if it has that seat here.
fn place(world: &mut World, pawn: Entity, vehicle: Entity, seat: u8) {
    let (Some(frame), Some(offset)) = (frame_of(world, vehicle), seat_offset(world, vehicle, seat))
    else {
        return;
    };
    let at = seat_at(&frame, &offset);
    if world.get::<WorldTransform>(pawn) != Some(&at) {
        let _ = world.insert(pawn, at);
    }
}

/// The vehicle that a pawn's [`NetSeat`] last named, here. It saves the search in every tick.
#[derive(Clone, Copy, Debug)]
struct NamedVehicle(Entity);

impl Component for NamedVehicle {}

/// The networked vehicle with the id `mount`, that `pawn` sits in.
pub(crate) fn vehicle_of(world: &mut World, pawn: Entity, mount: NetEntity) -> Option<Entity> {
    if let Some(&NamedVehicle(vehicle)) = world.get::<NamedVehicle>(pawn)
        && world.get::<NetId>(vehicle).is_some_and(|id| id.0 == mount)
    {
        return Some(vehicle);
    }
    let vehicle = vehicle_named(world, mount)?;
    let _ = world.insert(pawn, NamedVehicle(vehicle));
    Some(vehicle)
}

fn vehicle_named(world: &mut World, mount: NetEntity) -> Option<Entity> {
    let mut vehicles = world.query_filtered::<(Entity, &NetId), With<NetVehicle>>();
    let named = vehicles
        .iter(world)
        .filter(|(_, id)| id.0 == mount)
        .map(|(e, _)| e);
    named.min_by_key(|e| e.to_bits())
}

/// Whether whoever sits on `seat` of `vehicle` may shoot at all.
fn may_shoot_there(world: &World, vehicle: Entity, seat: u8) -> bool {
    let mountable = world.get::<Mountable>(vehicle);
    let row = mountable.and_then(|m| m.seats.get(usize::from(seat)));
    row.is_some_and(|row| row.shoot != SeatShot::Never)
}

/// The pawn step's part: whether `pawn` sits, and so does not move. It is put where its vehicle was
/// at the end of the last tick; one whose vehicle is not here yet is put nowhere.
pub(crate) fn hold(world: &mut World, pawn: Entity, trigger: bool) -> bool {
    let Some(net) = world.get::<NetSeat>(pawn).copied() else {
        return false;
    };
    let Some((mount, seat)) = net.seat() else {
        if is_held(world, pawn) {
            return true;
        }
        if net.safe && !trigger {
            let _ = world.insert(pawn, NetSeat { safe: false, ..net });
        }
        return false;
    };
    if let Some(vehicle) = vehicle_of(world, pawn, mount) {
        place(world, pawn, vehicle, seat);
        // As on foot, once the trigger that it was held with is let go.
        if net.safe && !trigger && may_shoot_there(world, vehicle, seat) {
            let _ = world.insert(pawn, NetSeat { safe: false, ..net });
        }
    }
    true
}

/// Whether `pawn`'s weapon has no trigger at this tick.
pub(crate) fn is_safe(world: &World, pawn: Entity) -> bool {
    world.get::<NetSeat>(pawn).is_some_and(|net| net.safe)
}

// A client.

/// A client's [`PLACE_RIDER`].
#[derive(Default)]
pub(crate) struct PlaceRider {
    own: Option<QueryState<(Entity, &'static NetSeat), With<Predicted>>>,
    seated: Vec<(Entity, NetEntity, u8)>,
}

impl PlaceRider {
    pub(crate) fn run(&mut self, world: &mut World) {
        let own = self.own.get_or_insert_with(|| QueryState::new(world));
        let seated = |(pawn, net): (Entity, &NetSeat)| {
            let (mount, seat) = net.seat()?;
            Some((pawn, mount, seat))
        };
        self.seated.clear();
        self.seated.extend(own.iter(world).filter_map(seated));
        for &(pawn, mount, seat) in &self.seated {
            if let Some(vehicle) = vehicle_of(world, pawn, mount) {
                place(world, pawn, vehicle, seat);
            }
        }
    }
}

/// A client's [`PLACE_RIDERS`], for the pawns it does not predict. The vehicles and the riders' hit
/// zones have bodies, and are where the step left those; a rider has none, and would be ahead of them.
#[derive(Default)]
pub(crate) struct PlaceSeen {
    pawns: Option<QueryState<Entity, With<NetPawn>>>,
}

impl PlaceSeen {
    pub(crate) fn run(&mut self, world: &mut World) {
        for pawn in sorted(world, &mut self.pawns) {
            // One without its gameplay components has no place yet.
            if world.get::<Predicted>(pawn).is_some()
                || world.get::<CharacterMovement>(pawn).is_none()
            {
                continue;
            }
            let net = world.get::<NetSeat>(pawn).and_then(NetSeat::seat);
            if let Some((mount, seat)) = net
                && let Some(vehicle) = vehicle_of(world, pawn, mount)
            {
                place(world, pawn, vehicle, seat);
            }
        }
    }
}

/// On a client's pawn that is drawn on a seat.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Aboard {
    vehicle: Entity,
    seat: u8,
    /// Where it was drawn in the vehicle's frame as it got in, and the seconds left of the way.
    from: Transform,
    left_s: f32,
    /// Where it was drawn last tick.
    last: WorldTransform,
}

impl Component for Aboard {}

/// [`FOLLOW_RIDES`]'s queries and lists.
#[derive(Default)]
pub(crate) struct FollowRides {
    pawns: Option<QueryState<Entity, With<NetPawn>>>,
    named: Option<QueryState<(Entity, &'static NetId), With<NetVehicle>>>,
    /// The vehicles by their ids, sorted.
    vehicles: Vec<(u32, Entity)>,
    fit: Vec<Entity>,
    /// Where everybody on foot was drawn last tick, by entity, and this tick's.
    stood: Vec<(Entity, WorldTransform)>,
    stands: Vec<(Entity, WorldTransform)>,
    /// Pawns that are still drawn on a vehicle that went, and what stands in for it.
    ghosts: Vec<(Entity, Entity)>,
}

impl FollowRides {
    pub(crate) fn run(&mut self, world: &mut World, dt: f32) {
        self.vehicles.clear();
        let named = self.named.get_or_insert_with(|| QueryState::new(world));
        self.vehicles
            .extend(named.iter(world).map(|(e, id)| (id.0.to_bits(), e)));
        self.vehicles
            .sort_unstable_by_key(|(id, e)| (*id, e.to_bits()));
        self.give_seats(world);
        for pawn in sorted(world, &mut self.pawns) {
            self.follow(world, pawn, dt);
        }
        std::mem::swap(&mut self.stood, &mut self.stands);
        self.stands.clear();
        self.ghosts.retain(|&(pawn, ghost)| {
            let haunts = world
                .get::<DrawnOn>(pawn)
                .is_some_and(|drawn| drawn.on() == ghost);
            if !haunts {
                let _ = world.despawn(ghost);
            }
            haunts
        });
    }

    /// Every vehicle whose model is here gets the seats of its description.
    fn give_seats(&mut self, world: &mut World) {
        self.fit.clear();
        let bare = |e: &Entity| world.get::<Mountable>(*e).is_none();
        self.fit
            .extend(self.vehicles.iter().map(|(_, e)| *e).filter(bare));
        for &vehicle in &self.fit {
            let seats = world.get::<Vehicle>(vehicle).and_then(|is| {
                let model = world.resource::<VehicleModels>()?.get(is.model)?;
                let fit = world.resource::<NetSeatFit>();
                let default = SeatFit::default();
                Some(seats_of(model.desc(), fit.map_or(&default, |fit| &fit.0)))
            });
            // One without any has them too, so that nobody asks again.
            if let Some(seats) = seats {
                let _ = world.insert(vehicle, seats);
            }
        }
    }

    fn named(&self, mount: NetEntity) -> Option<Entity> {
        let id = mount.to_bits();
        let i = self.vehicles.partition_point(|(m, _)| *m < id);
        let (named, vehicle) = self.vehicles.get(i)?;
        (*named == id).then_some(*vehicle)
    }

    /// The vehicle went before the pawn is drawn getting out: it is drawn on where the seat was.
    fn haunt(&mut self, world: &mut World, pawn: Entity) {
        let Some(aboard) = world.get::<Aboard>(pawn).copied() else {
            return;
        };
        if self.ghosts.iter().any(|(haunts, _)| *haunts == pawn) {
            return;
        }
        let ghost = world.spawn();
        let _ = world.insert(ghost, aboard.last);
        DrawnOn::attach(world, pawn, ghost, Transform::IDENTITY, false);
        self.ghosts.push((pawn, ghost));
    }

    fn follow(&mut self, world: &mut World, pawn: Entity, dt: f32) {
        let Some(newest) = world.get::<NetSeat>(pawn).copied() else {
            return;
        };
        // Not before it has its gameplay components.
        if world.get::<CharacterMovement>(pawn).is_none() {
            return;
        }
        // The simulation has it where the newest state says.
        match newest.seat() {
            Some((mount, seat)) => {
                take_body(world, pawn);
                if let Some(vehicle) = self.named(mount) {
                    place(world, pawn, vehicle, seat);
                }
            }
            None => stand(world, pawn),
        }
        // It is drawn as others are: between received states, or as predicted.
        let drawn = drawn_or::<NetSeat>(world, pawn).copied().unwrap_or(newest);
        match drawn.seat() {
            Some((mount, seat)) => {
                // Without its vehicle it is still drawn where that was last.
                match self.named(mount) {
                    Some(vehicle) => {
                        let stood = self.stood.binary_search_by_key(&pawn.to_bits(), order);
                        let stood = stood.ok().map(|i| self.stood[i].1);
                        board(world, pawn, (vehicle, seat), stood, dt);
                    }
                    None => self.haunt(world, pawn),
                }
            }
            None => {
                leave(world, pawn, newest.away);
                if let Some(at) = euc_physics::drawn_transform(world, pawn) {
                    self.stands.push((pawn, at));
                }
            }
        }
    }
}

fn order((pawn, _): &(Entity, WorldTransform)) -> u64 {
    pawn.to_bits()
}

/// Whether `pawn` sits in a vehicle that this client cannot show it in yet: it is not here, or its
/// model is not. A pawn first seen so gets no place before.
pub(crate) fn waits(world: &mut World, pawn: Entity) -> bool {
    let net = world.get::<NetSeat>(pawn).copied();
    let Some((mount, seat)) = net.and_then(|net| net.seat()) else {
        return false;
    };
    vehicle_named(world, mount).is_none_or(|v| seat_offset(world, v, seat).is_none())
}

/// On a client's pawn that sits: what it was in the scene as, to be again. A player's own predicted
/// pawn mostly has no body, and then gets none.
#[derive(Clone, Debug)]
struct OutOfScene {
    solid: bool,
    body: Option<RigidBody>,
}

impl Component for OutOfScene {}

/// Whoever sits has no body: its capsule would push the vehicle.
fn take_body(world: &mut World, pawn: Entity) {
    if world.get::<OutOfScene>(pawn).is_none() {
        let was = OutOfScene {
            solid: world.get::<Collider>(pawn).is_some(),
            body: world.get::<RigidBody>(pawn).cloned(),
        };
        let _ = world.insert(pawn, was);
    }
    let _ = world.remove::<Collider>(pawn);
    let _ = world.remove::<RigidBody>(pawn);
}

/// A pawn on foot is in the scene as it was before it sat.
fn stand(world: &mut World, pawn: Entity) {
    let Some(was) = world.get::<OutOfScene>(pawn).cloned() else {
        return;
    };
    let _ = world.remove::<OutOfScene>(pawn);
    if let Some(body) = was.body {
        let _ = world.insert(pawn, body);
    }
    let crouched = world
        .get::<CharacterMovement>(pawn)
        .is_some_and(|m| m.crouched);
    if was.solid
        && let Some(params) = world.get::<MovementParams>(pawn)
    {
        let capsule = pawn_capsule(params, crouched);
        let _ = world.insert(pawn, capsule);
    }
}

/// Draws `pawn` on a seat of `vehicle`, and has gameplay know it sits there. `stood` is where it
/// was drawn before; the simulation has it on the seat already.
fn board(
    world: &mut World,
    pawn: Entity,
    (vehicle, seat): (Entity, u8),
    stood: Option<WorldTransform>,
    dt: f32,
) {
    let Some(to) = seat_offset(world, vehicle, seat) else {
        return;
    };
    if !follow_ride(world, pawn, vehicle, seat) {
        return;
    }
    let was = world.get::<Aboard>(pawn).copied();
    let aboard = match was {
        Some(was) if was.vehicle == vehicle && was.seat == seat => Aboard {
            left_s: (was.left_s - dt.max(0.0)).max(0.0),
            ..was
        },
        _ => {
            let aboard = was.and_then(|_| euc_physics::drawn_transform(world, pawn));
            let from = aboard.or(stood);
            let from = from.and_then(|from| within(world, from, vehicle));
            // From near by it is drawn on its way; from anywhere else it is there.
            let near = from.filter(|from| (from.translation - to.translation).length() < 4.0);
            Aboard {
                vehicle,
                seat,
                from: near.unwrap_or(to),
                left_s: if near.is_some() { EASE_S } else { 0.0 },
                last: WorldTransform::default(),
            }
        }
    };
    let left = aboard.left_s / EASE_S;
    let left = left * left * (3.0 - 2.0 * left);
    let local = Transform {
        translation: to.translation + (aboard.from.translation - to.translation) * left,
        rotation: to.rotation.slerp(aboard.from.rotation, left),
        ..Transform::IDENTITY
    };
    let cut = was.is_none() && drawn_late(world, pawn);
    DrawnOn::attach(world, pawn, vehicle, local, cut);
    let last = euc_physics::drawn_transform(world, pawn).unwrap_or_default();
    let _ = world.insert(pawn, Aboard { last, ..aboard });
}

/// `at` in the frame that `vehicle` is drawn in.
fn within(world: &World, at: WorldTransform, vehicle: Entity) -> Option<Transform> {
    let on = euc_physics::drawn_transform(world, vehicle)?;
    let back = on.rotation.inverse();
    Some(Transform {
        translation: back.rotate(at.position.relative_to(on.position)),
        rotation: (back * at.rotation).normalize_or_identity(),
        ..Transform::IDENTITY
    })
}

/// Whether netcode draws the pawn in the past, by an offset of its own, and its history with it:
/// another player's, for a live client. In a replay nobody's is.
fn drawn_late(world: &World, pawn: Entity) -> bool {
    world.get::<Predicted>(pawn).is_none()
        && world
            .get::<euc_physics::NoTickInterpolation>(pawn)
            .is_some()
}

/// Whether the pawn is drawn on a seat, or was until this tick.
pub(crate) fn is_aboard(world: &World, pawn: Entity) -> bool {
    world.get::<Aboard>(pawn).is_some()
}

/// The pawn is drawn by itself again.
fn leave(world: &mut World, pawn: Entity, away: bool) {
    if world.get::<Aboard>(pawn).is_none() {
        return;
    }
    let _ = world.remove::<Aboard>(pawn);
    // A camera that follows it eases from the seat to beside the vehicle.
    let cut = away || drawn_late(world, pawn);
    DrawnOn::detach(world, pawn, cut);
    end_followed_ride(world, pawn);
}
