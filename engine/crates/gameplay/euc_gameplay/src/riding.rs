//! Mounts and riders in gameplay (ANIM-25): a pawn climbs onto a [`Mountable`], rides it and
//! gets off, on `euc_animation`'s seat ([`RiderSeat`], [`RiderLean`]; ANIM-09) and ANIM-24's
//! warped moves.
//!
//! - **Mounting.** [`start_mount`] (or a use of a `Mountable` `Interactable`) takes the first
//!   free seat, takes the rider's capsule out of the physics scene (its `Collider` and
//!   `RigidBody` are kept on the [`Riding`]) and plays the mount's `mount_montage` on the rider as a warped move
//!   ([`WarpedMoveKind::Mount`]) to the seat ([`seat_placement`]), the mount's own body left out
//!   of the move's collision. When it finishes, the rider is seated: [`RiderSeat`] (and a
//!   [`RiderLean`] when the seat has one) goes on, and `anim.mounts` carries the rider from then
//!   on. Without a montage the rider is seated at once and eases onto the seat.
//! - **Seated.** The rider is [`MovementMode::External`] with no capsule in the scene, so it
//!   touches nothing and nothing touches it, and its foot IK is off (`gameplay.anim_params` turns
//!   it off off the ground). [`RIDERS`] runs after the controllers: a driving seat's rider's
//!   [`PawnInput`] (bar use) becomes the mount's, so the rider's sticks drive the mount's own
//!   controller; a use press asks to get off.
//! - **Dismounting.** [`request_dismount`] picks the first of the mount's `exits` where a capsule
//!   dropped from the rider's height lands where asked and overlaps nothing ([`dismount_point`]),
//!   takes the seat off and plays the `dismount_montage` warped there
//!   ([`WarpedMoveKind::Dismount`]). The capsule comes back where the montage ends. Without a
//!   montage the rider is put on the point at once.
//! - **Thrown off.** A mount that is despawned or dead ([`LifeState::Dead`]) throws its riders
//!   off the same way, from its last transform; with no free exit a thrown rider stands up where
//!   it is and falls.
//!
//! - **Vehicles** (GAME-15). A seat can be on the mount's own frame ([`MountSeat::on_entity`]), as a
//!   vehicle has no skeleton, and have its own door ([`MountSeat::exit`]): a user takes the seat
//!   whose door is nearest, or the driver's when it is free ([`Mountable::driver_first`]).
//!   [`start_mount_on`] and [`change_seat`] take a seat by its index. Above
//!   [`Mountable::max_speed_mps`] nobody gets on or off, but for [`bail_out`], which leaves with
//!   the mount's velocity. A rider thrown off such a mount leaves by the first free exit at that
//!   exit's own height; with none free it stays where it is, drives no more, and is tried again
//!   each tick.
//!
//! Riding is saved with the pawn ([`crate::PawnSave::riding`]): a load seats the rider again.
//! [`seat_at_once`] does the same for a mount that was put somewhere else.
//! Predicted riders and mounts are refused (replicated mounts are ANIM-26), but for the seats of a
//! networked vehicle, on its server (GAME-73). A client gives the riders it is told of their
//! [`Riding`] with [`follow_ride`]. Everything here runs
//! on the fixed tick in entity order; angles go through `euc_math::det`.

use euc_animation::{
    seat_placement, AnimExternalStep, AnimGraphInstance, ModelFacing, MotionWarp, RiderLean,
    RiderSeat, SocketAttach,
};
use euc_ecs::{Component, Entity, Event, World};
use euc_math::{det, Quat, Transform, Vec3, WorldPos};
use euc_physics::{
    move_and_slide, serde_math, Collider, PhysicsWorld, Ray, RigidBody, ShapeRef, Velocity,
    WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::exits::{free_exit, Way};
use crate::surroundings::CARRY_S;
use crate::{
    pawn_capsule, CharacterMovement, DamageTaker, ExternalStep, InteractOutcome, Interacted,
    Interactor, LifeState, MovementMode, MovementParams, PawnInput, SeatShot, WarpedMontage,
    WarpedMove, WarpedMoveEnd, WarpedMoveKind,
};

/// Forwards riders' input to their mounts, gets riders off on use, and throws riders off mounts
/// that are gone. After `gameplay.controllers`, before `gameplay.movement`.
pub const RIDERS: &str = "gameplay.riders";

/// A seat's lean: [`RiderLean`] on the rider while it sits there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeatLean {
    /// Joints of the rider's skeleton and their shares of the tilt. A rider without them sits
    /// without a lean.
    pub joints: Vec<(String, f32)>,
    #[serde(default = "default_roll")]
    pub roll_per_g: f32,
    #[serde(default = "default_pitch")]
    pub pitch_per_g: f32,
    #[serde(default = "default_max_angle")]
    pub max_angle: f32,
    #[serde(default = "default_ease")]
    pub ease_s: f32,
}

fn default_roll() -> f32 {
    0.35
}
fn default_pitch() -> f32 {
    0.15
}
fn default_max_angle() -> f32 {
    0.35
}
fn default_ease() -> f32 {
    0.15
}

impl SeatLean {
    /// Leans `joints` with [`RiderLean::new`]'s gains.
    pub fn new(joints: &[(&str, f32)]) -> Self {
        Self {
            joints: joints.iter().map(|(n, s)| (n.to_string(), *s)).collect(),
            roll_per_g: default_roll(),
            pitch_per_g: default_pitch(),
            max_angle: default_max_angle(),
            ease_s: default_ease(),
        }
    }
}

/// One seat of a [`Mountable`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MountSeat {
    /// A socket of the mount's skeleton, or else a joint by that name. Not read for a seat
    /// [`on_entity`](Self::on_entity).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub socket: String,
    /// The seat is on the mount's own frame, its `WorldTransform`, and needs no skeleton. The
    /// rider's entity goes there as it is: no `ModelFacing` turns it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub on_entity: bool,
    /// Applied after the socket or joint, in its space.
    #[serde(with = "serde_math::transform", default = "identity")]
    pub offset: Transform,
    /// The rider's movement input drives the mount.
    #[serde(default = "yes")]
    pub drives: bool,
    #[serde(default)]
    pub lean: Option<SeatLean>,
    /// The seat's own door, an index in [`Mountable::exits`]: tried before the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<u8>,
    /// How a camera that follows a rider here frames it. Without one it frames the rider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<SeatCamera>,
    /// Whether the rider may shoot from here.
    #[serde(default, skip_serializing_if = "SeatShot::is_free")]
    pub shoot: SeatShot,
}

/// Where a camera that follows a seat's rider looks from. It goes by the mount as it is drawn, so
/// the rider's own transform, a step behind, does not shake it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeatCamera {
    /// The seat's point in the mount's frame, which the camera turns round.
    #[serde(with = "serde_math::vec3")]
    pub seat: Vec3,
    /// From there along the mount's level right (x) and straight up (y), and the distance the
    /// camera keeps (z), in place of the rig's own.
    #[serde(with = "serde_math::vec3")]
    pub offset: Vec3,
}

fn is_false(v: &bool) -> bool {
    !v
}

fn identity() -> Transform {
    Transform::IDENTITY
}

fn yes() -> bool {
    true
}

impl MountSeat {
    /// A driving seat on `socket`, with no offset and no lean.
    pub fn new(socket: impl Into<String>) -> Self {
        Self {
            socket: socket.into(),
            offset: Transform::IDENTITY,
            drives: true,
            lean: None,
            on_entity: false,
            exit: None,
            camera: None,
            shoot: SeatShot::Free,
        }
    }

    /// A seat on the mount's own frame, at `offset` in it, that drives nothing and has no lean.
    pub fn on_entity(offset: Transform) -> Self {
        Self {
            socket: String::new(),
            on_entity: true,
            offset,
            drives: false,
            lean: None,
            exit: None,
            camera: None,
            shoot: SeatShot::Free,
        }
    }

    /// Where a user reaches for it, in the mount's frame.
    pub(crate) fn reached_at(&self) -> Vec3 {
        self.camera
            .map_or(self.offset.translation, |camera| camera.seat)
    }
}

/// On a mount: something pawns ride. The mount needs an `AnimGraphInstance` and a `Pose` for its
/// seats; it moves by its own controller (a `CharacterMovement` pawn reads the driver's input).
/// Make it an `Interactable` too for pawns to mount it by use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mountable {
    /// Taken in order: a mount takes the first free one.
    pub seats: Vec<MountSeat>,
    /// Where a rider gets off: feet points in the mount's frame (its `WorldTransform`; -Z ahead,
    /// +X right), tried in order. The ground below each is found by a drop.
    #[serde(with = "serde_math::vec3_list")]
    pub exits: Vec<Vec3>,
    /// Played on the rider, warped onto the seat. The rider's graph must have it.
    #[serde(default)]
    pub mount_montage: Option<WarpedMontage>,
    /// Played on the rider, warped onto the exit point.
    #[serde(default)]
    pub dismount_montage: Option<WarpedMontage>,
    /// Seconds the rider eases onto the seat once it is seated.
    #[serde(default = "default_seat_blend")]
    pub seat_blend_s: f32,
    /// Whoever gets on takes the free seat that drives, if there is one, whichever door they are at.
    #[serde(default, skip_serializing_if = "is_false")]
    pub driver_first: bool,
    /// Above this speed, in metres per second over what the rider stands on or would land on, nobody
    /// gets on or off but by [`bail_out`]. `None` is any speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_speed_mps: Option<f32>,
}

fn default_seat_blend() -> f32 {
    0.2
}

impl Component for Mountable {}

impl Mountable {
    /// Seats and exits with no montages, easing on over 0.2 s.
    pub fn new(seats: Vec<MountSeat>, exits: Vec<Vec3>) -> Self {
        Self {
            seats,
            exits,
            mount_montage: None,
            dismount_montage: None,
            seat_blend_s: default_seat_blend(),
            driver_first: false,
            max_speed_mps: None,
        }
    }

    fn seat(&self, seat: u8) -> Option<&MountSeat> {
        self.seats.get(usize::from(seat))
    }

    /// `exits` with the seat's own door first.
    fn exits_from(&self, seat: Option<&MountSeat>) -> Vec<Vec3> {
        let own = seat.and_then(|s| s.exit).map(usize::from);
        let own = own.filter(|own| *own < self.exits.len());
        let rest = (0..self.exits.len()).filter(|i| Some(*i) != own);
        own.into_iter().chain(rest).map(|i| self.exits[i]).collect()
    }
}

/// Where a rider is in its ride.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RidePhase {
    /// Playing the mount montage.
    Mounting,
    /// On the seat.
    Seated,
    /// Playing the dismount montage.
    Dismounting,
}

/// On a rider, from the start of its mount to the end of its dismount. Its capsule is out of
/// the scene all that time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Riding {
    pub mount: Entity,
    /// The index in [`Mountable::seats`].
    pub seat: u8,
    pub phase: RidePhase,
    /// The rider's collider, kept while it is out of the scene.
    #[serde(default)]
    capsule: Option<Collider>,
    /// The rider's body kind, kept for the same: with neither, the body leaves the scene.
    #[serde(default)]
    body: Option<RigidBody>,
    /// Where the rider stood when it began to mount: free, since its capsule was there.
    #[serde(with = "serde_math::opt_world_pos", default)]
    start: Option<WorldPos>,
    /// The mount's transform when last seen, for getting off a mount that is gone.
    #[serde(default)]
    mount_frame: Option<WorldTransform>,
    /// The mount's exits and dismount montage, kept for the same.
    #[serde(with = "serde_math::vec3_list", default)]
    exits: Vec<Vec3>,
    #[serde(default)]
    dismount_montage: Option<WarpedMontage>,
    /// While dismounting: the free point the rider gets off at.
    #[serde(with = "serde_math::opt_world_pos", default)]
    exit: Option<WorldPos>,
    /// The mount threw the rider off.
    #[serde(default)]
    thrown: bool,
    /// Started by a use: the seating answers it with a second `Interacted`.
    #[serde(default)]
    by_use: bool,
    /// Use was held last tick, for the press that gets off.
    #[serde(default)]
    last_use: bool,
    /// The seat when it is on the entity itself, kept for getting off a mount that is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    on_entity: Option<MountSeat>,
    /// What the rider stood on as it began to mount.
    #[serde(
        with = "serde_math::opt_entity",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    stood_on: Option<Entity>,
}

impl Component for Riding {}

impl Riding {
    /// While dismounting, the point the rider gets off at.
    pub fn exit(&self) -> Option<WorldPos> {
        self.exit
    }

    /// The mount threw the rider off. One still `Seated` found no room to land in.
    pub fn thrown(&self) -> bool {
        self.thrown
    }
}

/// The seat that `riding` is on, also of a mount that is gone.
pub(crate) fn seat_row<'a>(world: &'a World, riding: &'a Riding) -> Option<&'a MountSeat> {
    let mountable = world.get::<Mountable>(riding.mount);
    let seat = mountable.and_then(|m| m.seat(riding.seat));
    seat.or(riding.on_entity.as_ref())
}

/// On a client's rider: its [`Riding`] says what the server decided, and nothing here acts on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FollowedRide;

impl Component for FollowedRide {}

/// Seats a client's `rider` on `seat` of `mount`, because its server did. It gets the [`Riding`]
/// that [`crate::seat_of`], the controls and the camera go by, and [`Mounted`] is sent. Its capsule
/// and its place are the caller's. False when `mount` has no such seat here.
pub fn follow_ride(world: &mut World, rider: Entity, mount: Entity, seat: u8) -> bool {
    let Some(mountable) = world.get::<Mountable>(mount) else {
        return false;
    };
    let Some(to) = mountable.seat(seat).cloned() else {
        return false;
    };
    let same = |r: &Riding| r.mount == mount && r.seat == seat;
    if world.get::<Riding>(rider).is_some_and(same) {
        return true;
    }
    let riding = Riding {
        mount,
        seat,
        phase: RidePhase::Seated,
        capsule: None,
        body: None,
        start: None,
        mount_frame: None,
        exits: Vec::new(),
        dismount_montage: None,
        exit: None,
        thrown: false,
        by_use: false,
        last_use: false,
        on_entity: to.on_entity.then_some(to),
        stood_on: None,
    };
    if world.insert(rider, riding).is_err() || world.insert(rider, FollowedRide).is_err() {
        return false;
    }
    world.send_event(Mounted { rider, mount, seat });
    true
}

/// Ends what [`follow_ride`] began, and sends [`Dismounted`] with the place `rider` is at. Nothing
/// happens to any other ride.
pub fn end_followed_ride(world: &mut World, rider: Entity) {
    if world.get::<FollowedRide>(rider).is_none() {
        return;
    }
    let _ = world.remove::<FollowedRide>(rider);
    let mount = world.get::<Riding>(rider).map(|r| r.mount);
    let _ = world.remove::<Riding>(rider);
    let at = world.get::<WorldTransform>(rider).map(|t| t.position);
    if let (Some(mount), Some(at)) = (mount, at) {
        world.send_event(Dismounted {
            rider,
            mount,
            at,
            thrown: false,
        });
    }
}

/// A rider sat down on `seat` of `mount`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mounted {
    pub rider: Entity,
    pub mount: Entity,
    pub seat: u8,
}

impl Event for Mounted {}

/// A rider is off its mount and back in the scene, with its feet at `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dismounted {
    pub rider: Entity,
    pub mount: Entity,
    pub at: WorldPos,
    /// The mount was despawned or died.
    pub thrown: bool,
}

impl Event for Dismounted {}

/// Why [`start_mount`] did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountRefusal {
    /// The rider has no `CharacterMovement` or transform.
    NoPawn,
    /// The rider or the mount is stepped by prediction: replicated mounts are ANIM-26.
    Predicted,
    /// The mount is not `Mountable`, is the rider, or is dead.
    NotMountable,
    /// Every seat is taken.
    SeatTaken,
    /// The free seat cannot be placed: the mount has no graph or pose, or no such socket.
    NoSeat,
    /// The rider already rides or runs a warped move.
    Busy,
    /// The mount goes faster than [`Mountable::max_speed_mps`].
    TooFast,
    /// [`change_seat`]: the rider sits on nothing, or is being thrown off.
    NotSeated,
}

/// Why [`request_dismount`] did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DismountRefusal {
    /// The rider is not on a seat.
    NotSeated,
    /// No exit has room for the rider.
    NoSpace,
    /// The mount goes faster than [`Mountable::max_speed_mps`]; see [`bail_out`].
    TooFast,
}

fn predicted(world: &World, e: Entity) -> bool {
    world.get::<ExternalStep>(e).is_some()
        || world.get::<AnimExternalStep>(e).is_some()
        || world
            .get::<AnimGraphInstance>(e)
            .is_some_and(|i| i.is_driven() || i.is_predicted())
}

/// Whether prediction, or the network, keeps `rider` off `mount`.
fn kept_off(world: &World, rider: Entity, mount: Entity) -> bool {
    !seats_online(world, mount) && (predicted(world, rider) || predicted(world, mount))
}

/// A networked vehicle on its server, whose seats a player's pawn takes over the network.
fn seats_online(world: &World, mount: Entity) -> bool {
    #[cfg(feature = "vehicles")]
    return crate::vehicle_seats::seats_online(world, mount);
    #[cfg(not(feature = "vehicles"))]
    {
        let _ = (world, mount);
        false
    }
}

/// Whether `seat` of `mount` is not to be had: the wheel of a vehicle that the game gave to
/// somebody itself.
fn closed(world: &World, mount: Entity, seat: &MountSeat) -> bool {
    #[cfg(feature = "vehicles")]
    return seat.drives && crate::vehicle_seats::wheel_is_given(world, mount);
    #[cfg(not(feature = "vehicles"))]
    {
        let _ = (world, mount, seat);
        false
    }
}

fn dead(world: &World, mount: Entity) -> bool {
    world
        .get::<DamageTaker>(mount)
        .is_some_and(|t| t.state == LifeState::Dead)
}

/// The yaw (`facing_yaw` convention: -Z at 0) of a rotation's forward.
pub(crate) fn yaw_of(q: Quat) -> f32 {
    let d = q.rotate(Vec3::new(0.0, 0.0, -1.0));
    det::atan2(-d.x, -d.z)
}

fn attach_of(world: &World, mount: Entity, seat: &MountSeat) -> SocketAttach {
    if seat.on_entity {
        return SocketAttach::Entity;
    }
    let socket = seat.socket.as_str();
    let joint = world.get::<AnimGraphInstance>(mount).and_then(|i| {
        let skeleton = &i.graph().skeleton;
        if skeleton.socket(socket).is_some() {
            None
        } else {
            skeleton.find(socket)
        }
    });
    match joint {
        Some(j) => SocketAttach::Joint(j),
        None => SocketAttach::SocketName(socket.to_string()),
    }
}

/// Where the rider's entity sits on the seat now: its feet and its yaw.
fn seat_target(
    world: &World,
    rider: Entity,
    mount: Entity,
    seat: &MountSeat,
) -> Option<(WorldPos, f32)> {
    let attach = attach_of(world, mount, seat);
    let placement = seat_placement(world, mount, &attach, &seat.offset)?;
    let facing = world.get::<ModelFacing>(rider).map_or(0.0, |f| f.0);
    let facing = if seat.on_entity { 0.0 } else { facing };
    let entity = placement.rotation * Quat::from_axis_angle(Vec3::UP, -facing);
    let yaw = yaw_of(entity);
    (finite_pos(placement.position) && yaw.is_finite()).then_some((placement.position, yaw))
}

fn finite_pos(p: WorldPos) -> bool {
    p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()
}

/// The rider's mode while it rides: `External`, still, off the ground.
fn hold_external(world: &mut World, rider: Entity) {
    if let Some(m) = world.get_mut::<CharacterMovement>(rider) {
        m.mode = MovementMode::External;
        m.mode_time = 0.0;
        m.velocity = Vec3::ZERO;
        m.grounded = false;
        m.ground_body = None;
        m.mantle = None;
        m.wall = None;
        m.ladder = None;
        m.hanging = false;
        m.crouched = false;
    }
}

/// Who sits on `mount`, or is getting on or off it, by seat.
pub fn riders_of(world: &World, mount: Entity) -> Vec<(Entity, u8)> {
    let seated = world.entities().filter_map(|rider| {
        let riding = world.get::<Riding>(rider)?;
        (riding.mount == mount).then_some((rider, riding.seat))
    });
    let mut riders: Vec<(Entity, u8)> = seated.collect();
    riders.sort_by_key(|(rider, seat)| (*seat, rider.to_bits()));
    riders
}

fn taken(riders: &[(Entity, u8)], seat: u8) -> bool {
    riders.iter().any(|(_, taken)| *taken == seat)
}

/// How fast `mount` goes: a pawn by its movement, anything else by its body, or by its own
/// `Velocity` when it has none (a vehicle on a path).
pub(crate) fn velocity_of(world: &World, mount: Entity, at: Option<WorldPos>) -> Vec3 {
    if let Some(m) = world.get::<CharacterMovement>(mount) {
        return m.velocity;
    }
    let physics = world.resource::<PhysicsWorld>();
    let motion = physics.and_then(|p| p.body_motion(p.body_of(mount)?));
    let velocity = match (motion, at) {
        (Some(motion), Some(at)) => motion.velocity_at(at),
        (Some(motion), None) => motion.linear,
        (None, _) => world
            .get::<Velocity>(mount)
            .map_or(Vec3::ZERO, |v| v.linear),
    };
    if velocity.length().is_finite() {
        velocity
    } else {
        Vec3::ZERO
    }
}

/// Whether `mount` goes faster than `most` over `ground`, a body that may move itself.
pub(crate) fn too_fast(
    world: &World,
    most: Option<f32>,
    mount: Entity,
    ground: Option<Entity>,
) -> bool {
    let Some(most) = most else {
        return false;
    };
    let at = world.get::<WorldTransform>(mount).map(|t| t.position);
    let ground = ground.map_or(Vec3::ZERO, |ground| velocity_of(world, ground, at));
    let speed = (velocity_of(world, mount, None) - ground).length();
    speed > most
}

/// What lies under `feet` within a few metres, but for `mount`.
pub(crate) fn under(world: &World, rider: Entity, mount: Entity, feet: WorldPos) -> Option<Entity> {
    let physics = world.resource::<PhysicsWorld>()?;
    let mut filter = params_of(world, rider).pawn_filter(physics.body_of(rider));
    if let Some(body) = physics.body_of(mount) {
        filter = filter.exclude_body(body);
    }
    let ray = Ray::new(feet.offset(Vec3::UP * 0.1), Vec3::UP * -1.0, 3.0);
    let hit = physics.query().raycast(&ray, &filter)?;
    physics.body_entity(hit.body)
}

/// How far `feet` are from the door of `seat`, squared; `None` for a seat without one.
fn to_door(
    mountable: &Mountable,
    seat: &MountSeat,
    at: &WorldTransform,
    feet: WorldPos,
) -> Option<f32> {
    let exit = *mountable.exits.get(usize::from(seat.exit?))?;
    let away = at
        .position
        .offset(at.rotation.rotate(exit))
        .relative_to(feet);
    let away = away.dot(away);
    away.is_finite().then_some(away)
}

/// The free seat a user at `feet` takes.
fn choose_seat(
    mountable: &Mountable,
    riders: &[(Entity, u8)],
    at: Option<&WorldTransform>,
    feet: WorldPos,
    closed: impl Fn(&MountSeat) -> bool + Clone,
) -> Option<u8> {
    let seats = mountable.seats.iter().zip(0..u8::MAX);
    let mut free = seats.filter(|(seat, i)| !taken(riders, *i) && !closed(seat));
    if mountable.driver_first
        && let Some((_, driver)) = free.clone().find(|(seat, _)| seat.drives)
    {
        return Some(driver);
    }
    let (first, index) = free.clone().next()?;
    let Some(at) = at.filter(|_| first.exit.is_some()) else {
        return Some(index);
    };
    let mut nearest = (f32::INFINITY, index);
    for (seat, index) in &mut free {
        if let Some(away) = to_door(mountable, seat, at, feet)
            && away < nearest.0
        {
            nearest = (away, index);
        }
    }
    Some(nearest.1)
}

/// The seat of `mount` that is nearest to `eye`, when its seats are on the entity itself: a long
/// vehicle is used at its door and not at its middle.
pub(crate) fn seat_near(world: &World, mount: Entity, eye: WorldPos) -> Option<WorldPos> {
    let mountable = world.get::<Mountable>(mount)?;
    let at = world.get::<WorldTransform>(mount)?;
    let seats = mountable.seats.iter().filter(|seat| seat.on_entity);
    let points = seats.map(|seat| at.position.offset(at.rotation.rotate(seat.reached_at())));
    points.min_by(|a, b| {
        let away = |p: &WorldPos| p.relative_to(eye).length();
        away(a).total_cmp(&away(b))
    })
}

/// Starts `rider` onto a free seat of `mount`: the mount montage when the mount has one
/// and the warp can be placed (`Mounting`), else seated at once (`Seated`). The seat is the first
/// free one, or for seats with doors the one whose door is nearest. See the module docs.
pub fn start_mount(
    world: &mut World,
    rider: Entity,
    mount: Entity,
) -> Result<RidePhase, MountRefusal> {
    mount_seat(world, rider, mount, None)
}

/// [`start_mount`] onto the seat `seat`, an index in [`Mountable::seats`].
pub fn start_mount_on(
    world: &mut World,
    rider: Entity,
    mount: Entity,
    seat: u8,
) -> Result<RidePhase, MountRefusal> {
    mount_seat(world, rider, mount, Some(seat))
}

/// Whether something puts riders on `mount`'s own frame: `anim.mounts`, or the network.
fn carries(world: &World, mount: Entity) -> bool {
    seats_online(world, mount) || world.system_names().any(|n| n == euc_animation::MOUNTS)
}

fn mount_seat(
    world: &mut World,
    rider: Entity,
    mount: Entity,
    asked: Option<u8>,
) -> Result<RidePhase, MountRefusal> {
    let (Some(_), Some(t)) = (
        world.get::<CharacterMovement>(rider),
        world.get::<WorldTransform>(rider).copied(),
    ) else {
        return Err(MountRefusal::NoPawn);
    };
    if world.get::<Riding>(rider).is_some() || world.get::<WarpedMove>(rider).is_some() {
        return Err(MountRefusal::Busy);
    }
    if kept_off(world, rider, mount) {
        return Err(MountRefusal::Predicted);
    }
    let Some(mountable) = world.get::<Mountable>(mount).cloned() else {
        return Err(MountRefusal::NotMountable);
    };
    if mount == rider || dead(world, mount) {
        return Err(MountRefusal::NotMountable);
    }
    if mountable.seats.is_empty() {
        return Err(MountRefusal::NoSeat);
    }
    #[cfg(feature = "vehicles")]
    if let Some(refusal) = crate::vehicle_seats::refusal(world, mount) {
        return Err(refusal);
    }
    let riders = riders_of(world, mount);
    let mount_at = world.get::<WorldTransform>(mount).copied();
    let index = match asked {
        Some(asked) if mountable.seat(asked).is_none() => return Err(MountRefusal::NoSeat),
        Some(asked) => {
            let shut = |seat| closed(world, mount, seat);
            Some(asked).filter(|asked| {
                !taken(&riders, *asked) && !mountable.seat(*asked).is_some_and(shut)
            })
        }
        None => {
            let shut = |seat: &MountSeat| closed(world, mount, seat);
            choose_seat(&mountable, &riders, mount_at.as_ref(), t.position, shut)
        }
    };
    let Some(index) = index else {
        return Err(MountRefusal::SeatTaken);
    };
    let seat = &mountable.seats[usize::from(index)];
    let Some((at, yaw)) = seat_target(world, rider, mount, seat) else {
        return Err(MountRefusal::NoSeat);
    };
    // Nothing would put the rider on a seat that has no skeleton.
    if seat.on_entity && !carries(world, mount) {
        return Err(MountRefusal::NoSeat);
    }
    let stood_on = world
        .get::<CharacterMovement>(rider)
        .and_then(|m| m.ground_body)
        .and_then(|body| world.resource::<PhysicsWorld>()?.body_entity(body))
        .filter(|_| mountable.max_speed_mps.is_some());
    if too_fast(world, mountable.max_speed_mps, mount, stood_on) {
        return Err(MountRefusal::TooFast);
    }
    // A montage climbs in by the door it stands at. By another the rider eases on.
    let at_door = mount_at.is_none_or(|mount_at| {
        let door = |seat| to_door(&mountable, seat, &mount_at, t.position);
        let Some(own) = door(seat) else { return true };
        let mut others = mountable.seats.iter().filter_map(door);
        others.all(|other| own <= other + 1e-3)
    });
    // Out of the scene from here to the end of the dismount.
    let capsule = world.get::<Collider>(rider).cloned();
    let body = world.get::<RigidBody>(rider).copied();
    let _ = world.remove::<Collider>(rider);
    let _ = world.remove::<RigidBody>(rider);
    let last_use = world
        .get::<PawnInput>(rider)
        .is_some_and(|i| i.0.actions.use_);
    let _ = world.insert(
        rider,
        Riding {
            mount,
            seat: index,
            phase: RidePhase::Mounting,
            capsule,
            body,
            start: Some(t.position),
            mount_frame: world.get::<WorldTransform>(mount).copied(),
            exits: mountable.exits.clone(),
            dismount_montage: mountable.dismount_montage.clone(),
            exit: None,
            thrown: false,
            by_use: false,
            last_use,
            on_entity: seat.on_entity.then(|| seat.clone()),
            stood_on,
        },
    );
    if at_door
        && let Some(montage) = &mountable.mount_montage
        && crate::start_warped_move(
            world,
            rider,
            WarpedMoveKind::Mount { mount },
            montage,
            at,
            yaw,
            Vec3::ZERO,
            None,
        )
        .is_ok()
    {
        return Ok(RidePhase::Mounting);
    }
    seat_rider(world, rider, false);
    Ok(RidePhase::Seated)
}

/// Moves a seated rider to the seat `seat` of its mount, with no montage and at any speed. It
/// lets go of the mount if it drove it. [`Mounted`] names the new seat; nobody was dismounted.
pub fn change_seat(world: &mut World, rider: Entity, seat: u8) -> Result<(), MountRefusal> {
    let riding = world.get::<Riding>(rider);
    let Some(mut riding) = riding
        .filter(|r| r.phase == RidePhase::Seated && !r.thrown)
        .cloned()
    else {
        return Err(MountRefusal::NotSeated);
    };
    let mount = riding.mount;
    let Some(mountable) = world.get::<Mountable>(mount).cloned() else {
        return Err(MountRefusal::NotMountable);
    };
    let Some(to) = mountable.seat(seat) else {
        return Err(MountRefusal::NoSeat);
    };
    if taken(&riders_of(world, mount), seat) || closed(world, mount, to) {
        return Err(MountRefusal::SeatTaken);
    }
    if seat_target(world, rider, mount, to).is_none() {
        return Err(MountRefusal::NoSeat);
    }
    release_mount(world, &riding);
    let from = riding.on_entity.take().map(|seat| seat.offset);
    riding.on_entity = to.on_entity.then(|| to.clone());
    riding.seat = seat;
    let _ = world.insert(rider, riding);
    seat_rider_from(world, rider, false, from);
    Ok(())
}

/// Puts a mounting rider on its seat. `snap` places it at once (a load).
fn seat_rider(world: &mut World, rider: Entity, snap: bool) {
    seat_rider_from(world, rider, snap, None);
}

/// [`seat_rider`], easing on from `from` in the mount's frame, for a seat on the entity itself:
/// where it is, by default.
fn seat_rider_from(world: &mut World, rider: Entity, snap: bool, from: Option<Transform>) {
    let Some(mut riding) = world.get::<Riding>(rider).cloned() else {
        return;
    };
    let mount = riding.mount;
    let Some(spec) = world.get::<Mountable>(mount).and_then(|m| {
        Some((
            m.seats.get(usize::from(riding.seat))?.clone(),
            m.seat_blend_s,
        ))
    }) else {
        stand_up(world, rider, None);
        return;
    };
    let (seat_spec, blend_s) = spec;
    hold_external(world, rider);
    let mut rider_seat = RiderSeat::new(mount, attach_of(world, mount, &seat_spec));
    rider_seat.offset = seat_spec.offset;
    rider_seat.blend_s = if snap || !blend_s.is_finite() {
        0.0
    } else {
        blend_s.max(0.0)
    };
    // Now, while both are where the last step left them: `anim.mounts` comes after the next one.
    let from = from.or_else(|| {
        let (at, on) = (
            world.get::<WorldTransform>(rider)?,
            world.get::<WorldTransform>(mount)?,
        );
        let back = on.rotation.inverse();
        let translation = back.rotate(at.position.relative_to(on.position));
        Some(Transform {
            translation,
            rotation: back * at.rotation,
            ..Transform::IDENTITY
        })
    });
    if let Some(from) = from {
        rider_seat = rider_seat.easing_from(from);
    }
    let _ = world.insert(rider, rider_seat);
    let _ = world.remove::<RiderLean>(rider);
    if let Some(spec) = &seat_spec.lean {
        let skeleton = world
            .get::<AnimGraphInstance>(rider)
            .map(|i| std::sync::Arc::clone(&i.graph().skeleton));
        let joints: Vec<(&str, f32)> = spec.joints.iter().map(|(n, s)| (n.as_str(), *s)).collect();
        if let Some(Ok(mut lean)) = skeleton.map(|s| RiderLean::new(&s, &joints)) {
            lean.roll_per_g = spec.roll_per_g;
            lean.pitch_per_g = spec.pitch_per_g;
            lean.max_angle = spec.max_angle;
            lean.ease_s = spec.ease_s;
            let _ = world.insert(rider, lean);
        }
    }
    riding.phase = RidePhase::Seated;
    riding.mount_frame = world.get::<WorldTransform>(mount).copied();
    let by_use = std::mem::take(&mut riding.by_use);
    let seat_index = riding.seat;
    let _ = world.insert(rider, riding);
    if !snap {
        world.send_event(Mounted {
            rider,
            mount,
            seat: seat_index,
        });
    }
    if by_use {
        world.send_event(Interacted {
            user: rider,
            target: mount,
            outcome: InteractOutcome::Used,
        });
    }
}

fn params_of(world: &World, rider: Entity) -> MovementParams {
    world
        .get::<MovementParams>(rider)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn shape_of(world: &World, rider: Entity) -> euc_physics::CharacterShape {
    params_of(world, rider).shape(false)
}

/// Whether the rider's standing capsule with its feet at `at` overlaps any solid.
pub(crate) fn overlaps(world: &World, rider: Entity, at: WorldPos) -> bool {
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return false;
    };
    let query = physics.query();
    let shape = shape_of(world, rider);
    let filter = world
        .get::<MovementParams>(rider)
        .cloned()
        .unwrap_or_default()
        .pawn_filter(physics.body_of(rider));
    let mut hits = Vec::new();
    query.overlap(
        &ShapeRef::capsule(shape.half_height, shape.radius),
        at.offset(Vec3::UP * shape.center_height()),
        Quat::IDENTITY,
        &filter,
        &mut hits,
    );
    !hits.is_empty()
}

/// The free point beside a mount at `mount_frame` where `rider` gets off by `exit` (feet, in
/// the mount's frame): a standing capsule is dropped from the rider's own height (or the exit's,
/// when higher) to the ground, at the free settings. `None` when the drop is pushed sideways
/// (the space above the exit is taken) or the capsule where it lands overlaps anything.
pub fn dismount_point(
    world: &World,
    rider: Entity,
    mount_frame: &WorldTransform,
    exit: Vec3,
) -> Option<WorldPos> {
    let physics = world.resource::<PhysicsWorld>()?;
    let query = physics.query();
    let params = world
        .get::<MovementParams>(rider)
        .cloned()
        .unwrap_or_default();
    let shape = params.shape(false);
    let point = mount_frame
        .position
        .offset(mount_frame.rotation.rotate(exit));
    let feet = world.get::<WorldTransform>(rider)?.position;
    let mut start = point;
    start.0.y = point.0.y.max(feet.0.y);
    // Down to the exit's own height and a body height below it.
    let drop = (start.0.y - point.0.y) as f32 + shape.height();
    let filter = params.pawn_filter(physics.body_of(rider));
    let r = move_and_slide(
        &query,
        &shape,
        start,
        Vec3::UP * -drop,
        &params.free_settings(),
        &filter,
    );
    let level = r.position.relative_to(start);
    let level = (level.x * level.x + level.z * level.z).sqrt();
    if !finite_pos(r.position) || level > 0.02 || overlaps(world, rider, r.position) {
        return None;
    }
    Some(r.position)
}

/// Gets a seated rider off its mount: at `exit` (an index in the mount's exits) when it has
/// room, else by its own door, else at the first exit that has. See the module docs.
pub fn request_dismount(
    world: &mut World,
    rider: Entity,
    exit: Option<usize>,
) -> Result<(), DismountRefusal> {
    match world.get::<Riding>(rider) {
        Some(r) if r.phase == RidePhase::Seated && !r.thrown => {}
        _ => return Err(DismountRefusal::NotSeated),
    }
    dismount(world, rider, exit, false)
}

/// Gets a seated rider off its mount at any speed, with no montage: at the first free exit, at
/// that exit's own height, falling, with the mount's velocity.
pub fn bail_out(world: &mut World, rider: Entity) -> Result<(), DismountRefusal> {
    let mount = match world.get::<Riding>(rider) {
        Some(r) if r.phase == RidePhase::Seated && !r.thrown => r.mount,
        _ => return Err(DismountRefusal::NotSeated),
    };
    let at = world.get::<WorldTransform>(rider).map(|t| t.position);
    let velocity = velocity_of(world, mount, at);
    if leave_falling(world, rider, velocity, false) {
        Ok(())
    } else {
        Err(DismountRefusal::NoSpace)
    }
}

/// Throws `rider` off its mount with `velocity`. One that finds no room to land in stays, drives
/// no more, and `gameplay.riders` tries again each tick. One that was getting on goes back.
#[cfg_attr(not(feature = "vehicles"), allow(dead_code))]
pub(crate) fn throw_off(world: &mut World, rider: Entity, velocity: Vec3) {
    if world.get::<FollowedRide>(rider).is_some() {
        return;
    }
    let Some(riding) = world.get_mut::<Riding>(rider) else {
        return;
    };
    match riding.phase {
        RidePhase::Dismounting => {}
        RidePhase::Mounting => {
            riding.thrown = true;
            stop_mounting(world, rider);
        }
        RidePhase::Seated => {
            if !leave_falling(world, rider, velocity, true) {
                stay_thrown(world, rider);
            }
        }
    }
}

/// `gameplay.warped_moves` sees that something else has the rider, and ends its move.
fn stop_mounting(world: &mut World, rider: Entity) {
    if let Some(c) = world.get_mut::<CharacterMovement>(rider)
        && c.mode == MovementMode::External
    {
        c.mode = MovementMode::Falling;
    }
}

fn stay_thrown(world: &mut World, rider: Entity) {
    let Some(riding) = world.get::<Riding>(rider).cloned().filter(|r| !r.thrown) else {
        return;
    };
    release_mount(world, &riding);
    if let Some(r) = world.get_mut::<Riding>(rider) {
        r.thrown = true;
    }
}

/// The rider's mount as it is, or as it was when last seen.
fn frame_of(world: &World, rider: Entity, riding: &Riding) -> Option<WorldTransform> {
    world
        .get::<WorldTransform>(riding.mount)
        .copied()
        .or(riding.mount_frame)
        .or_else(|| world.get::<WorldTransform>(rider).copied())
}

/// The mount's exits, the seat's own first.
fn exits_of(world: &World, riding: &Riding) -> Vec<Vec3> {
    match world.get::<Mountable>(riding.mount) {
        Some(m) => m.exits_from(m.seat(riding.seat)),
        None => riding.exits.clone(),
    }
}

/// Where the rider sits, in the mount's frame.
fn seated_at(world: &World, rider: Entity, riding: &Riding, frame: &WorldTransform) -> Vec3 {
    if let Some(seat) = &riding.on_entity {
        return seat.reached_at();
    }
    let at = world.get::<WorldTransform>(rider).map(|t| t.position);
    let up = Vec3::UP * shape_of(world, rider).center_height();
    let at = at.map_or(Vec3::ZERO, |at| at.offset(up).relative_to(frame.position));
    frame.rotation.inverse().rotate(at)
}

/// Off at the first free exit at its own height, falling with `velocity`. False when none is free.
fn leave_falling(world: &mut World, rider: Entity, velocity: Vec3, thrown: bool) -> bool {
    let Some(mut riding) = world.get::<Riding>(rider).cloned() else {
        return false;
    };
    let Some(frame) = frame_of(world, rider, &riding) else {
        return false;
    };
    let seat = seated_at(world, rider, &riding, &frame);
    let exits = exits_of(world, &riding);
    let mount = (riding.mount, &frame);
    let gone = world.get::<WorldTransform>(riding.mount).is_none();
    let exit = free_exit(world, rider, mount, seat, &exits, Way::Out).map(|exit| exit.at);
    if exit.is_none() && !gone {
        return false;
    }
    riding.thrown = thrown;
    let _ = world.insert(rider, riding);
    stand_up(world, rider, exit);
    if let Some(m) = world.get_mut::<CharacterMovement>(rider)
        && m.mode == MovementMode::Falling
        && velocity.length().is_finite()
    {
        m.velocity = velocity;
        m.thrown_left = m.thrown_left.max(CARRY_S);
        m.moved_by_surroundings = true;
    }
    true
}

fn dismount(
    world: &mut World,
    rider: Entity,
    asked: Option<usize>,
    thrown: bool,
) -> Result<(), DismountRefusal> {
    let Some(mut riding) = world.get::<Riding>(rider).cloned() else {
        return Err(DismountRefusal::NotSeated);
    };
    let mount = riding.mount;
    let live = world.get::<Mountable>(mount).cloned();
    let mut montage = match &live {
        Some(m) => m.dismount_montage.clone(),
        None => riding.dismount_montage.clone(),
    };
    let frame = frame_of(world, rider, &riding);
    let mut exits = exits_of(world, &riding);
    if let Some(m) = &live
        && let Some(asked) = asked.and_then(|asked| m.exits.get(asked))
    {
        exits.insert(0, *asked);
    }
    let point = if riding.on_entity.is_some() {
        let exit = frame.and_then(|frame| {
            let seat = seated_at(world, rider, &riding, &frame);
            free_exit(world, rider, (mount, &frame), seat, &exits, Way::Down)
        });
        // The montage is made for the seat's own door.
        let own = live.as_ref().and_then(|m| {
            let own = m.seat(riding.seat)?.exit?;
            m.exits.get(usize::from(own)).copied()
        });
        let door = exit.and_then(|exit| exit.door);
        if !door.is_some_and(|door| own.is_none_or(|own| own == door)) {
            montage = None;
        }
        exit.map(|exit| exit.at)
    } else {
        frame.and_then(|frame| {
            exits
                .iter()
                .find_map(|exit| dismount_point(world, rider, &frame, *exit))
        })
    };
    let Some(point) = point else {
        if thrown {
            // Nowhere to land beside it: the rider stands up where it is and falls.
            riding.thrown = true;
            let _ = world.insert(rider, riding);
            stand_up(world, rider, None);
            return Ok(());
        }
        return Err(DismountRefusal::NoSpace);
    };
    if !thrown
        && let Some(m) = &live
        && too_fast(
            world,
            m.max_speed_mps,
            mount,
            under(world, rider, mount, point),
        )
    {
        return Err(DismountRefusal::TooFast);
    }
    release_mount(world, &riding);
    let _ = world.remove::<RiderSeat>(rider);
    let _ = world.remove::<RiderLean>(rider);
    riding.phase = RidePhase::Dismounting;
    riding.exit = Some(point);
    riding.thrown = thrown;
    let _ = world.insert(rider, riding);
    let yaw = world
        .get::<WorldTransform>(rider)
        .map_or(0.0, |t| yaw_of(t.rotation));
    if let Some(montage) = &montage
        && crate::start_warped_move(
            world,
            rider,
            WarpedMoveKind::Dismount { mount },
            montage,
            point,
            yaw,
            Vec3::ZERO,
            None,
        )
        .is_ok()
    {
        return Ok(());
    }
    stand_up(world, rider, Some(point));
    Ok(())
}

/// Puts the rider back in the scene and ends its ride: feet at `at` (a cut) or where they are,
/// its capsule back, falling when it was `External`, and [`Dismounted`] sent. A load stands up
/// without the event.
fn stand_up(world: &mut World, rider: Entity, at: Option<WorldPos>) {
    stand_up_with(world, rider, at, true);
}

fn stand_up_with(world: &mut World, rider: Entity, at: Option<WorldPos>, notify: bool) {
    let riding = world.get::<Riding>(rider).cloned();
    if let Some(r) = &riding {
        release_mount(world, r);
    }
    let _ = world.remove::<RiderSeat>(rider);
    let _ = world.remove::<RiderLean>(rider);
    let _ = world.remove::<Riding>(rider);
    let Some(t) = world.get::<WorldTransform>(rider).copied() else {
        return;
    };
    let yaw = yaw_of(t.rotation);
    let feet = at.unwrap_or(t.position);
    let upright = WorldTransform {
        position: feet,
        rotation: Quat::from_axis_angle(Vec3::UP, yaw),
    };
    let _ = world.insert(rider, upright);
    if at.is_some() {
        if riding.as_ref().is_some_and(|r| r.on_entity.is_some()) {
            // Beside its vehicle, going as that goes: a step, and no cut of the camera.
            let step = feet.relative_to(t.position);
            let turn = Quat::IDENTITY;
            euc_physics::PreviousTransform::shift(world, rider, step, turn, false);
        } else {
            euc_physics::PreviousTransform::snap(world, rider);
        }
    }
    // Back in the scene: what was taken out, or a pawn's own capsule and kinematic body when
    // nothing was kept (a load into a fresh world).
    let kept = riding
        .as_ref()
        .is_some_and(|r| r.capsule.is_some() || r.body.is_some());
    if world.get::<Collider>(rider).is_none() && world.get::<RigidBody>(rider).is_none() {
        let (capsule, body) = match &riding {
            Some(r) if kept => (r.capsule.clone(), r.body),
            _ => match world.get::<MovementParams>(rider) {
                Some(p) => (Some(pawn_capsule(p, false)), Some(RigidBody::kinematic())),
                None => (None, None),
            },
        };
        if let Some(body) = body {
            let _ = world.insert(rider, body);
        }
        if let Some(capsule) = capsule {
            let _ = world.insert(rider, capsule);
        }
    }
    if let Some(m) = world.get_mut::<CharacterMovement>(rider) {
        m.facing_yaw = yaw;
        if m.mode == MovementMode::External {
            m.mode = MovementMode::Falling;
            m.mode_time = 0.0;
            m.velocity = Vec3::ZERO;
        }
    }
    if let Some(riding) = riding.filter(|_| notify) {
        world.send_event(Dismounted {
            rider,
            mount: riding.mount,
            at: feet,
            thrown: riding.thrown,
        });
    }
}

/// A use of a `Mountable` by `user`: the mount starts (`Approaching`, answered again when the
/// rider is seated or the montage is stopped), seats at once (`Used`) or is refused.
pub(crate) fn use_mount(world: &mut World, user: Entity, mount: Entity) -> InteractOutcome {
    match start_mount(world, user, mount) {
        Ok(RidePhase::Mounting) => {
            if let Some(r) = world.get_mut::<Riding>(user) {
                r.by_use = true;
            }
            InteractOutcome::Approaching
        }
        Ok(_) => InteractOutcome::Used,
        Err(_) => InteractOutcome::Refused,
    }
}

/// `gameplay.warped_moves` ended a mount or dismount move: seat the rider, or put it back in
/// the scene. The move has handed the pawn back `Falling` already.
pub(crate) fn warped_move_ended(
    world: &mut World,
    rider: Entity,
    kind: WarpedMoveKind,
    how: WarpedMoveEnd,
    at: WorldPos,
) {
    let Some(riding) = world.get::<Riding>(rider).cloned() else {
        return;
    };
    match (kind, riding.phase) {
        (WarpedMoveKind::Mount { mount }, RidePhase::Mounting) if mount == riding.mount => {
            let alive = world.get::<WorldTransform>(mount).is_some() && !dead(world, mount);
            if how == WarpedMoveEnd::Finished && alive {
                seat_rider(world, rider, false);
                return;
            }
            if riding.by_use {
                world.send_event(Interacted {
                    user: rider,
                    target: mount,
                    outcome: InteractOutcome::Refused,
                });
            }
            // Stopped on the way up: back where it started when it is in anything.
            let back = (overlaps(world, rider, at) || how == WarpedMoveEnd::Finished)
                .then_some(riding.start)
                .flatten();
            stand_up(world, rider, back);
        }
        (WarpedMoveKind::Dismount { mount }, RidePhase::Dismounting) if mount == riding.mount => {
            let place = match how {
                WarpedMoveEnd::Finished => None,
                // Short of the point: there when the capsule fits, else on the point.
                WarpedMoveEnd::Blocked if overlaps(world, rider, at) => riding.exit,
                WarpedMoveEnd::Blocked => None,
                // A respawn: wherever it was put.
                WarpedMoveEnd::Interrupted => None,
            };
            stand_up(world, rider, place);
        }
        _ => {}
    }
}

/// A seated driver lets go of its mount: the mount's input goes back to rest, so a mount with
/// no controller of its own stops rather than running on.
fn release_mount(world: &mut World, riding: &Riding) {
    if riding.phase != RidePhase::Seated {
        return;
    }
    let drives = world
        .get::<Mountable>(riding.mount)
        .and_then(|m| m.seats.get(usize::from(riding.seat)))
        .is_some_and(|s| s.drives);
    if let (true, Some(input)) = (drives, world.get_mut::<PawnInput>(riding.mount)) {
        *input = PawnInput::default();
    }
}

fn mount_gone(world: &World, mount: Entity) -> bool {
    world.get::<WorldTransform>(mount).is_none() || dead(world, mount)
}

/// A loaded rider whose seat its mount no longer has: off at a free exit. Not before the scene
/// knows the mount, and so what is round it.
fn leave_lost_seat(world: &mut World, rider: Entity, mount: Entity) {
    let physics = world.resource::<PhysicsWorld>();
    let known = physics.is_some_and(|p| p.body_of(mount).is_some());
    if world.get::<RigidBody>(mount).is_some() && !known {
        return;
    }
    if dismount(world, rider, None, false).is_ok() {
        return;
    }
    let mountable = world.get::<Mountable>(mount);
    let on_entity = world
        .get::<Riding>(rider)
        .is_some_and(|r| r.on_entity.is_some())
        || mountable.is_some_and(|m| m.seats.iter().any(|seat| seat.on_entity));
    if on_entity {
        // Too fast, or no ground to stand on. With no room at all it stays until there is some.
        let at = world.get::<WorldTransform>(rider).map(|t| t.position);
        let velocity = velocity_of(world, mount, at);
        leave_falling(world, rider, velocity, false);
    } else {
        stand_up(world, rider, None);
    }
}

/// `gameplay.riders`: see [`RIDERS`].
pub(crate) fn riders(world: &mut World) {
    let mut list: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    list.retain(|e| world.get::<Riding>(*e).is_some() && world.get::<FollowedRide>(*e).is_none());
    list.sort_by_key(|e| e.to_bits());
    for rider in list {
        let Some(mut riding) = world.get::<Riding>(rider).cloned() else {
            continue;
        };
        let Some(m) = world.get::<CharacterMovement>(rider).cloned() else {
            let _ = world.remove::<Riding>(rider);
            let _ = world.remove::<RiderSeat>(rider);
            let _ = world.remove::<RiderLean>(rider);
            continue;
        };
        let mount = riding.mount;
        let input = world.get::<PawnInput>(rider).copied().unwrap_or_default();
        let use_now = input.0.actions.use_;
        let pressed = use_now && !riding.last_use;
        match riding.phase {
            RidePhase::Mounting => {
                if world.get::<WarpedMove>(rider).is_none() {
                    // A loaded world with no move left: finish the mount.
                    if mount_gone(world, mount) {
                        stand_up(world, rider, riding.start);
                    } else {
                        seat_rider(world, rider, true);
                    }
                } else if m.mode == MovementMode::External
                    && (mount_gone(world, mount)
                        || world.get::<Mountable>(mount).is_some_and(|mt| {
                            too_fast(world, mt.max_speed_mps, mount, riding.stood_on)
                        }))
                {
                    // The mount went, or went off, while the rider climbed: the move is interrupted.
                    if let Some(c) = world.get_mut::<CharacterMovement>(rider) {
                        c.mode = MovementMode::Falling;
                    }
                }
            }
            RidePhase::Dismounting => {
                if world.get::<WarpedMove>(rider).is_none() {
                    stand_up(world, rider, riding.exit);
                }
            }
            RidePhase::Seated => {
                if m.mode != MovementMode::External && riding.on_entity.is_some() {
                    // A respawn or the game took the pawn: off, where it is.
                    stand_up(world, rider, None);
                    continue;
                }
                let gone = mount_gone(world, mount);
                if riding.on_entity.is_some() && (gone || riding.thrown) {
                    // Its last velocity, for a mount that is no more.
                    let at = world.get::<WorldTransform>(rider).map(|t| t.position);
                    let velocity = match world.get::<WorldTransform>(mount) {
                        Some(_) => velocity_of(world, mount, at),
                        None => m.velocity,
                    };
                    if !leave_falling(world, rider, velocity, true) {
                        stay_thrown(world, rider);
                    }
                    continue;
                }
                if gone {
                    let _ = dismount(world, rider, None, true);
                    continue;
                }
                let has_seat = |mt: &Mountable| mt.seat(riding.seat).is_some();
                if !world.get::<Mountable>(mount).is_some_and(has_seat) {
                    leave_lost_seat(world, rider, mount);
                    continue;
                }
                if m.mode != MovementMode::External {
                    // A respawn or the game took the pawn: off, where it is.
                    stand_up(world, rider, None);
                    continue;
                }
                if pressed && request_dismount(world, rider, None).is_ok() {
                    if let Some(r) = world.get_mut::<Riding>(rider) {
                        r.last_use = use_now;
                    }
                    // Off at once: the same press does not get on again later in the tick.
                    if let Some(i) = world.get_mut::<Interactor>(rider) {
                        i.last = input.0.actions;
                    }
                    continue;
                }
                riding.last_use = use_now;
                riding.mount_frame = world.get::<WorldTransform>(mount).copied();
                if world.get::<RiderSeat>(rider).is_none() {
                    // A loaded snapshot: back on the seat.
                    let _ = world.insert(rider, riding);
                    seat_rider(world, rider, true);
                    riding = match world.get::<Riding>(rider) {
                        Some(r) => r.clone(),
                        None => continue,
                    };
                }
                let yaw = world
                    .get::<WorldTransform>(rider)
                    .map_or(m.facing_yaw, |t| yaw_of(t.rotation));
                let mount_velocity = match world.get::<CharacterMovement>(mount) {
                    Some(c) => c.velocity,
                    None if riding.on_entity.is_some() => velocity_of(world, mount, None),
                    None => Vec3::ZERO,
                };
                if let Some(c) = world.get_mut::<CharacterMovement>(rider) {
                    c.facing_yaw = yaw;
                    c.velocity = mount_velocity;
                }
                let drives = world
                    .get::<Mountable>(mount)
                    .and_then(|mt| mt.seats.get(usize::from(riding.seat)))
                    .is_some_and(|s| s.drives);
                if drives && world.get::<PawnInput>(mount).is_some() {
                    let mut intent = input.0;
                    intent.actions.use_ = false;
                    let _ = world.insert(mount, PawnInput(intent));
                }
                let _ = world.insert(rider, riding);
                continue;
            }
        }
        if let Some(r) = world.get_mut::<Riding>(rider) {
            r.last_use = use_now;
        }
    }
}

/// What a save records of `pawn`'s ride: the seat to load it on (mounting or seated), or the
/// point to load it standing at (dismounting). A rider on a mount with no guid is saved
/// standing where it is.
pub(crate) fn save_view(world: &World, pawn: Entity) -> SaveView {
    let Some(riding) = world.get::<Riding>(pawn) else {
        return SaveView::None;
    };
    match riding.phase {
        RidePhase::Mounting | RidePhase::Seated => {
            match world.get::<euc_ecs::EntityGuid>(riding.mount) {
                Some(&guid) => SaveView::Seated {
                    mount: guid,
                    seat: riding.seat,
                },
                None => SaveView::Standing(None),
            }
        }
        RidePhase::Dismounting => SaveView::Standing(riding.exit),
    }
}

pub(crate) enum SaveView {
    None,
    Seated {
        mount: euc_ecs::EntityGuid,
        seat: u8,
    },
    /// Off the mount, at the point when given, else where it is.
    Standing(Option<WorldPos>),
}

/// A load: stands `rider` up when it rides in the live world and the save has it standing.
pub(crate) fn restore_standing(world: &mut World, rider: Entity) {
    if world.get::<Riding>(rider).is_some() {
        let _ = world.remove::<WarpedMove>(rider);
        let _ = world.remove::<MotionWarp>(rider);
        let at = world.get::<WorldTransform>(rider).map(|t| t.position);
        stand_up_with(world, rider, at, false);
    }
}

/// Whether [`seat_at_once`] may seat `rider` on `seat` of `mount`, wherever the two are and
/// however the mount lies.
pub fn may_sit(world: &World, rider: Entity, mount: Entity, seat: u8) -> Result<(), MountRefusal> {
    if world.get::<CharacterMovement>(rider).is_none() {
        return Err(MountRefusal::NoPawn);
    }
    if kept_off(world, rider, mount) {
        return Err(MountRefusal::Predicted);
    }
    #[cfg(feature = "vehicles")]
    if crate::vehicle_seats::followed(world, mount) {
        return Err(MountRefusal::Predicted);
    }
    let mountable = world.get::<Mountable>(mount);
    let Some(mountable) = mountable.filter(|_| mount != rider && !dead(world, mount)) else {
        return Err(MountRefusal::NotMountable);
    };
    let to = mountable.seat(seat).ok_or(MountRefusal::NoSeat)?;
    let carried = !to.on_entity || carries(world, mount);
    if !carried || seat_target(world, rider, mount, to).is_none() {
        return Err(MountRefusal::NoSeat);
    }
    let riders = riders_of(world, mount);
    if riders.iter().any(|(on, at)| *at == seat && *on != rider) {
        return Err(MountRefusal::SeatTaken);
    }
    Ok(())
}

/// Seats `rider` on `seat` of `mount` from wherever it is, or again when it sits there already:
/// no climb, no ease and no lean, drawn there at once. For a mount that was put somewhere else, and
/// a rider who was thrown off and goes on (GAME-74). Sends no [`Mounted`].
pub fn seat_at_once(
    world: &mut World,
    rider: Entity,
    mount: Entity,
    seat: u8,
) -> Result<(), MountRefusal> {
    may_sit(world, rider, mount, seat)?;
    if let Some(riding) = world.get::<Riding>(rider).cloned() {
        if riding.mount != mount || riding.seat != seat {
            release_mount(world, &riding);
        }
    } else if let Some(at) = world.get::<WorldTransform>(rider).copied() {
        // Upright, as it is when it gets off.
        crate::place_pawn(world, rider, at.position, yaw_of(at.rotation));
    }
    restore_seated(world, rider, Some(mount), seat);
    let to = world.get::<Mountable>(mount).and_then(|m| m.seat(seat));
    let target = to.and_then(|to| {
        let (position, yaw) = seat_target(world, rider, mount, to)?;
        let on = world.get::<WorldTransform>(mount).filter(|_| to.on_entity);
        let rotation = match on {
            Some(on) => on.rotation * to.offset.rotation,
            None => Quat::from_axis_angle(Vec3::UP, yaw),
        };
        Some(WorldTransform { position, rotation })
    });
    if let Some(target) = target {
        let _ = world.insert(rider, target);
    }
    euc_physics::PreviousTransform::snap(world, rider);
    Ok(())
}

/// A load: seats `rider` on `seat` of `mount` at once, or stands it up where the save put it
/// when the mount or seat is not there.
pub(crate) fn restore_seated(
    world: &mut World,
    rider: Entity,
    mount: Option<Entity>,
    seat_index: u8,
) {
    let _ = world.remove::<WarpedMove>(rider);
    let _ = world.remove::<MotionWarp>(rider);
    let usable = mount.filter(|m| world.get::<Mountable>(*m).is_some() && *m != rider);
    let Some(mount) = usable else {
        // The mount is not in this world: the rider stands where the save put it.
        let at = world.get::<WorldTransform>(rider).map(|t| t.position);
        stand_up_with(world, rider, at, false);
        return;
    };
    let live = world.get::<Riding>(rider).cloned();
    let (capsule, body) = match &live {
        Some(r) => (r.capsule.clone(), r.body),
        None => (
            world.get::<Collider>(rider).cloned(),
            world.get::<RigidBody>(rider).copied(),
        ),
    };
    let _ = world.remove::<Collider>(rider);
    let _ = world.remove::<RigidBody>(rider);
    let _ = world.remove::<RiderSeat>(rider);
    let mountable = world.get::<Mountable>(mount).cloned();
    let seat = mountable.as_ref().and_then(|m| m.seat(seat_index)).cloned();
    // Without its seat it waits for `gameplay.riders` to find it an exit.
    let lost = seat.is_none();
    let last_use = world
        .get::<PawnInput>(rider)
        .is_some_and(|i| i.0.actions.use_);
    let _ = world.insert(
        rider,
        Riding {
            mount,
            seat: seat_index,
            phase: if lost {
                RidePhase::Seated
            } else {
                RidePhase::Mounting
            },
            capsule,
            body,
            start: None,
            mount_frame: world.get::<WorldTransform>(mount).copied(),
            exits: mountable
                .as_ref()
                .map(|m| m.exits.clone())
                .unwrap_or_default(),
            dismount_montage: mountable.and_then(|m| m.dismount_montage),
            exit: None,
            thrown: false,
            by_use: false,
            last_use,
            on_entity: seat.filter(|seat| seat.on_entity),
            stood_on: None,
        },
    );
    if lost {
        hold_external(world, rider);
    } else {
        seat_rider(world, rider, true);
    }
}
