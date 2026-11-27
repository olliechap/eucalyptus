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
//! Riding is saved with the pawn ([`crate::PawnSave::riding`]): a load seats the rider again.
//! Predicted riders and mounts are refused: replicated mounts are ANIM-26. Everything here runs
//! on the fixed tick in entity order; angles go through `euc_math::det`.

use euc_animation::{
    seat_placement, AnimExternalStep, AnimGraphInstance, ModelFacing, MotionWarp, RiderLean,
    RiderSeat, SocketAttach,
};
use euc_ecs::{Component, Entity, Event, World};
use euc_math::{det, Quat, Transform, Vec3, WorldPos};
use euc_physics::{
    move_and_slide, serde_math, Collider, PhysicsWorld, QueryFilter, RigidBody, ShapeRef,
    WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::{
    pawn_capsule, CharacterMovement, DamageTaker, ExternalStep, InteractOutcome, Interacted,
    LifeState, MovementMode, MovementParams, PawnInput, WarpedMontage, WarpedMove, WarpedMoveEnd,
    WarpedMoveKind,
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
    /// A socket of the mount's skeleton, or else a joint by that name.
    pub socket: String,
    /// Applied after the socket or joint, in its space.
    #[serde(with = "serde_math::transform", default = "identity")]
    pub offset: Transform,
    /// The rider's movement input drives the mount.
    #[serde(default = "yes")]
    pub drives: bool,
    #[serde(default)]
    pub lean: Option<SeatLean>,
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
        }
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
        }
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
}

impl Component for Riding {}

impl Riding {
    /// While dismounting, the point the rider gets off at.
    pub fn exit(&self) -> Option<WorldPos> {
        self.exit
    }

    /// The mount threw the rider off.
    pub fn thrown(&self) -> bool {
        self.thrown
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
}

/// Why [`request_dismount`] did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DismountRefusal {
    /// The rider is not on a seat.
    NotSeated,
    /// No exit has room for the rider.
    NoSpace,
}

fn predicted(world: &World, e: Entity) -> bool {
    world.get::<ExternalStep>(e).is_some()
        || world.get::<AnimExternalStep>(e).is_some()
        || world
            .get::<AnimGraphInstance>(e)
            .is_some_and(|i| i.is_driven() || i.is_predicted())
}

fn dead(world: &World, mount: Entity) -> bool {
    world
        .get::<DamageTaker>(mount)
        .is_some_and(|t| t.state == LifeState::Dead)
}

/// The yaw (`facing_yaw` convention: -Z at 0) of a rotation's forward.
fn yaw_of(q: Quat) -> f32 {
    let d = q.rotate(Vec3::new(0.0, 0.0, -1.0));
    det::atan2(-d.x, -d.z)
}

fn attach_of(world: &World, mount: Entity, socket: &str) -> SocketAttach {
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
    let attach = attach_of(world, mount, &seat.socket);
    let placement = seat_placement(world, mount, &attach, &seat.offset)?;
    let facing = world.get::<ModelFacing>(rider).map_or(0.0, |f| f.0);
    let entity = qmul(
        placement.rotation,
        crate::movement::rotation_about(Vec3::UP, -facing),
    );
    let yaw = yaw_of(entity);
    (finite_pos(placement.position) && yaw.is_finite()).then_some((placement.position, yaw))
}

/// `a` then `b`: the Hamilton product `a · b`.
fn qmul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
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

fn taken(world: &mut World, mount: Entity, seat: u8) -> bool {
    let mut riders: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    riders.retain(|e| {
        world
            .get::<Riding>(*e)
            .is_some_and(|r| r.mount == mount && r.seat == seat)
    });
    !riders.is_empty()
}

/// Starts `rider` onto the first free seat of `mount`: the mount montage when the mount has one
/// and the warp can be placed (`Mounting`), else seated at once (`Seated`). See the module docs.
pub fn start_mount(
    world: &mut World,
    rider: Entity,
    mount: Entity,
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
    if predicted(world, rider) || predicted(world, mount) {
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
    let Some(index) = (0..mountable.seats.len().min(usize::from(u8::MAX)))
        .map(|i| i as u8)
        .find(|i| !taken(world, mount, *i))
    else {
        return Err(MountRefusal::SeatTaken);
    };
    let seat = &mountable.seats[usize::from(index)];
    let Some((at, yaw)) = seat_target(world, rider, mount, seat) else {
        return Err(MountRefusal::NoSeat);
    };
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
        },
    );
    if let Some(montage) = &mountable.mount_montage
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

/// Puts a mounting rider on its seat. `snap` places it at once (a load).
fn seat_rider(world: &mut World, rider: Entity, snap: bool) {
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
    let mut rider_seat = RiderSeat::new(mount, attach_of(world, mount, &seat_spec.socket));
    rider_seat.offset = seat_spec.offset;
    rider_seat.blend_s = if snap || !blend_s.is_finite() {
        0.0
    } else {
        blend_s.max(0.0)
    };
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

fn shape_of(world: &World, rider: Entity) -> euc_physics::CharacterShape {
    world
        .get::<MovementParams>(rider)
        .cloned()
        .unwrap_or_default()
        .shape(false)
}

/// Whether the rider's standing capsule with its feet at `at` overlaps any solid.
fn overlaps(world: &World, rider: Entity, at: WorldPos) -> bool {
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return false;
    };
    let query = physics.query();
    let shape = shape_of(world, rider);
    let mut filter = QueryFilter::default();
    if let Some(body) = physics.body_of(rider) {
        filter = filter.exclude_body(body);
    }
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
    let mut filter = QueryFilter::default();
    if let Some(body) = physics.body_of(rider) {
        filter = filter.exclude_body(body);
    }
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
/// room, else at the first exit that has. See the module docs.
pub fn request_dismount(
    world: &mut World,
    rider: Entity,
    exit: Option<usize>,
) -> Result<(), DismountRefusal> {
    match world.get::<Riding>(rider) {
        Some(r) if r.phase == RidePhase::Seated => {}
        _ => return Err(DismountRefusal::NotSeated),
    }
    dismount(world, rider, exit, false)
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
    let (exits, montage) = match &live {
        Some(m) => (m.exits.clone(), m.dismount_montage.clone()),
        None => (riding.exits.clone(), riding.dismount_montage.clone()),
    };
    let frame = world
        .get::<WorldTransform>(mount)
        .copied()
        .or(riding.mount_frame)
        .or_else(|| world.get::<WorldTransform>(rider).copied());
    let mut order: Vec<usize> = Vec::with_capacity(exits.len());
    if let Some(a) = asked.filter(|a| *a < exits.len()) {
        order.push(a);
    }
    order.extend((0..exits.len()).filter(|i| Some(*i) != asked));
    let point = frame.and_then(|frame| {
        order
            .iter()
            .find_map(|&i| dismount_point(world, rider, &frame, exits[i]))
    });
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
        rotation: crate::movement::rotation_about(Vec3::UP, yaw),
    };
    let _ = world.insert(rider, upright);
    if at.is_some() {
        euc_physics::PreviousTransform::snap(world, rider);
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

/// `gameplay.riders`: see [`RIDERS`].
pub(crate) fn riders(world: &mut World) {
    let mut list: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    list.retain(|e| world.get::<Riding>(*e).is_some());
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
                } else if mount_gone(world, mount) && m.mode == MovementMode::External {
                    // The mount went while the rider climbed: the move is interrupted.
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
                if mount_gone(world, mount) {
                    let _ = dismount(world, rider, None, true);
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
                let mount_velocity = world
                    .get::<CharacterMovement>(mount)
                    .map_or(Vec3::ZERO, |c| c.velocity);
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
    let usable = mount.filter(|m| {
        world
            .get::<Mountable>(*m)
            .is_some_and(|mt| usize::from(seat_index) < mt.seats.len())
            && *m != rider
    });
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
    let last_use = world
        .get::<PawnInput>(rider)
        .is_some_and(|i| i.0.actions.use_);
    let _ = world.insert(
        rider,
        Riding {
            mount,
            seat: seat_index,
            phase: RidePhase::Mounting,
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
        },
    );
    seat_rider(world, rider, true);
}
