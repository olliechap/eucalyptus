//! Shooting from a vehicle's seat over a network (GAME-78): where a networked weapon's step has the
//! pawn that sits, on both sides.
//!
//! A player shoots at what they see from where they see it. A driver's own vehicle is predicted, so
//! it is where the tick has it. A passenger's is drawn as others' are, some 100 ms back: the client
//! shoots from the seat on the vehicle as drawn, and the server from the seat on the vehicle as it
//! was on record at the shot's view time, which is what it rewinds the targets to as well. Nothing
//! new is sent. For the length of the weapon's step the pawn's `WorldTransform` is that place.

use euc_ecs::{Component, Entity, With, Without, World};
use euc_gameplay::{
    look_of, GameplayClock, LeftSeat, MountSeat, Mountable, Riding, SeatShot, ShootsFrom,
    ShotPasses,
};
use euc_gameplay_weapons::{seat_holds_fire, Delivery, WeaponDef};
use euc_kernel::TickTime;
use euc_math::Vec3;
use euc_netcode::{
    InterpolationBuffer, InterpolationClock, LagCompensator, Predicted, PredictionContext,
    ShotView, MAX_THROUGH,
};
use euc_physics::{drawn_transform, Collider, PhysicsWorld, Velocity, WorldTransform};
use euc_replication::Owner;
use euc_vehicles::{Vehicle, VehicleModels};

use crate::ride::{frame_of, is_safe, seat_at, vehicle_of, NetSeat};
use crate::vehicle_mirror::NetVehicle;
use crate::weapon::client_owner;

/// What a pawn's seat lets its weapon do this tick.
pub(crate) enum Trigger {
    /// It is on foot: nothing changes.
    OnFoot,
    /// It has no trigger.
    Held,
    /// The pawn is at the seat, until [`Seated::leave`].
    Seated(Seated),
}

/// Where the pawn was before the weapon's step.
pub(crate) struct Seated {
    was: Option<WorldTransform>,
}

impl Seated {
    fn enter(world: &mut World, pawn: Entity, from: ShootsFrom, at: WorldTransform) -> Self {
        let was = world.get::<WorldTransform>(pawn).copied();
        let _ = world.insert(pawn, from);
        if was != Some(at) {
            let _ = world.insert(pawn, at);
        }
        Self { was }
    }

    /// The step is over: the pawn is where it was.
    pub(crate) fn leave(self, world: &mut World, pawn: Entity) {
        let _ = world.remove::<ShootsFrom>(pawn);
        if let Some(was) = self.was
            && world.get::<WorldTransform>(pawn) != Some(&was)
        {
            let _ = world.insert(pawn, was);
        }
    }
}

/// A vehicle as somebody who sits in it has it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    at: WorldTransform,
    /// Of its origin.
    velocity: Velocity,
}

impl Frame {
    /// As the world has it at the tick in hand.
    fn live(world: &World, vehicle: Entity) -> Option<Self> {
        let predicted = world.get::<Predicted>(vehicle).is_some();
        let mirror = world.get::<NetVehicle>(vehicle).filter(|_| predicted);
        let velocity = match mirror {
            Some(net) => velocity_in(net),
            None => world.get::<Velocity>(vehicle).copied().unwrap_or_default(),
        };
        Some(Self::of(
            world,
            vehicle,
            frame_of(world, vehicle)?,
            velocity,
        ))
    }

    /// `vehicle` at `at`, its centre of mass going at `velocity`.
    fn of(world: &World, vehicle: Entity, at: WorldTransform, velocity: Velocity) -> Self {
        let models = world.resource::<VehicleModels>();
        let model = world
            .get::<Vehicle>(vehicle)
            .and_then(|is| models?.get(is.model));
        let com = model.map_or([0.0; 3], |m| m.desc().chassis.com_offset);
        let arm = at.rotation.rotate(Vec3::new(com[0], com[1], com[2]));
        let Velocity { linear, angular } = velocity;
        let linear = linear - angular.cross(arm);
        let velocity = Velocity { linear, angular };
        Self { at, velocity }
    }
}

fn velocity_in(net: &NetVehicle) -> Velocity {
    Velocity {
        linear: net.linear(),
        angular: net.angular(),
    }
}

/// Puts `pawn` where it shoots from with a weapon of `def`, if it sits and its seat lets it.
/// One that is not `active` has no trigger from a seat, and ends its burst. `wants`: it would shoot
/// or aim.
pub(crate) fn take_seat(
    world: &mut World,
    cx: &PredictionContext<'_>,
    pawn: Entity,
    server: bool,
    (def, active, wants): (&WeaponDef, bool, bool),
) -> Trigger {
    let safe = is_safe(world, pawn);
    let net = world.get::<NetSeat>(pawn).and_then(NetSeat::seat);
    let Some((mount, seat)) = net else {
        // A bot on something that is not networked.
        let held = safe
            || (server && client_owner(world, pawn).is_none() && seat_holds_fire(world, pawn, def));
        return if held { Trigger::Held } else { Trigger::OnFoot };
    };
    // Nobody swings in a vehicle. A client goes on, to keep what it sees.
    if safe || (server && !wants) || !active || matches!(def.delivery, Delivery::Melee { .. }) {
        return Trigger::Held;
    }
    let Some(vehicle) = vehicle_of(world, pawn, mount) else {
        return Trigger::Held;
    };
    let row = row_of(world, vehicle, seat).filter(|r| r.on_entity && r.shoot != SeatShot::Never);
    let Some((offset, drives)) = row.map(|row| (row.offset, row.drives)) else {
        return Trigger::Held;
    };
    let frame = if server {
        judged(world, cx, pawn, vehicle)
    } else {
        seen(world, cx, pawn, vehicle, drives).map(|frame| (frame, None))
    };
    let (Some((frame, seen)), Some(look)) = (frame, look_of(world, pawn)) else {
        return Trigger::Held;
    };
    let at = seat_at(&frame.at, &offset);
    let arm = at.position.relative_to(frame.at.position);
    let from = ShootsFrom {
        mount: vehicle,
        seen,
        velocity: frame.velocity.linear + frame.velocity.angular.cross(arm),
    };
    let seated = Seated::enter(world, pawn, from, at);
    if row_of(world, vehicle, seat).is_some_and(|r| r.lets_shoot(world, pawn, look, &frame.at)) {
        Trigger::Seated(seated)
    } else {
        seated.leave(world, pawn);
        Trigger::Held
    }
}

fn row_of(world: &World, vehicle: Entity, seat: u8) -> Option<&MountSeat> {
    let mountable = world.get::<Mountable>(vehicle)?;
    mountable.seats.get(usize::from(seat))
}

/// The server: `vehicle` where the player of `pawn` had it as they pulled the trigger, and the
/// physics tick that they saw everything else at, if that is in the past.
fn judged(
    world: &mut World,
    cx: &PredictionContext<'_>,
    pawn: Entity,
    vehicle: Entity,
) -> Option<(Frame, Option<u64>)> {
    // The host's and a bot's are where the world has them. So are the targets without a view time.
    let shot = client_owner(world, pawn).and_then(|_| cx.shot_view(world, pawn));
    let Some(shot) = shot.filter(ShotView::rewinds) else {
        return Some((Frame::live(world, vehicle)?, None));
    };
    let physics = world.resource::<PhysicsWorld>()?;
    let seen = LagCompensator::rewound_time(physics, cx.tick, shot.view).map(|at| at.tick);
    if world.get::<Owner>(vehicle) == world.get::<Owner>(pawn) {
        return Some((Frame::live(world, vehicle)?, seen));
    }
    let then = recorded(world, cx.tick, vehicle, &shot);
    if then.is_none()
        && let Some(lag) = world.resource_mut::<LagCompensator>()
    {
        lag.note_seat_unseen();
    }
    Some((then?, seen))
}

/// How the record has `vehicle` at the time of `shot`.
fn recorded(world: &World, tick: u64, vehicle: Entity, shot: &ShotView) -> Option<Frame> {
    let physics = world.resource::<PhysicsWorld>()?;
    let at = LagCompensator::rewound_time(physics, tick, shot.view)?;
    let rewind = physics.rewind()?;
    let local = world.get::<Collider>(vehicle)?.local;
    let hull = physics.colliders_of(physics.body_of(vehicle)?);
    let hull = hull.into_iter().find(|c| physics.is_hit_relevant(*c))?;
    let pose = |at: TickTime| {
        let (position, rotation) = rewind.pose_at(hull, at)?;
        let rotation = (rotation * local.rotation.inverse()).normalize_or_identity();
        Some(WorldTransform {
            position: position.offset(-rotation.rotate(local.translation)),
            rotation,
        })
    };
    let is = pose(at)?;
    // Poses are on record and velocities are not: how far it went in a tick up to then, and not in one
    // across which it was put elsewhere.
    let tick = at.tick;
    let whole = |tick: u64| TickTime::new(tick, 0.0);
    let last = tick.checked_sub(1);
    let put = |tick: u64| rewind.put_at(hull, tick).unwrap_or(false);
    let up_to = match (put(tick), put(tick + 1)) {
        (false, false) => last.map(|last| (TickTime::new(last, at.fraction), at)),
        (false, true) => last.map(|last| (whole(last), whole(tick))),
        (true, _) => None,
    };
    let went = |(from, to): (TickTime, TickTime)| Some((pose(from)?, pose(to)?));
    let on = || went((whole(tick), whole(tick + 1))).filter(|_| !put(tick + 1));
    let went = up_to.and_then(went).or_else(on);
    let per_s = 1.0 / world.resource::<GameplayClock>()?.tick_dt;
    let velocity = went.map(|(from, to)| {
        // Of a turn as small as a tick's, half the angle is its sine.
        let turn = to.rotation * from.rotation.inverse();
        Velocity {
            linear: to.position.relative_to(from.position) * per_s,
            angular: Vec3::new(turn.x, turn.y, turn.z) * (2.0 * turn.w.signum() * per_s),
        }
    });
    Some(Frame {
        at: is,
        velocity: velocity.unwrap_or_default(),
    })
}

/// How many ticks a client keeps what it saw: more than netcode ever goes back.
const KEPT_TICKS: usize = 32;

/// On a client's own pawn that is a passenger: where its vehicle was drawn at each tick as that was
/// first predicted, for predicting the tick again.
#[derive(Clone, Debug)]
struct SeenFrom([Option<(u64, Entity, Frame)>; KEPT_TICKS]);

impl Component for SeenFrom {}

/// A client: `vehicle` where the player sees it.
fn seen(
    world: &mut World,
    cx: &PredictionContext<'_>,
    pawn: Entity,
    vehicle: Entity,
    drives: bool,
) -> Option<Frame> {
    if world.get::<Predicted>(vehicle).is_some() {
        return Frame::live(world, vehicle);
    }
    // The server has a driver's vehicle where a prediction has it. This client has none.
    if drives {
        return None;
    }
    let slot = (cx.tick % KEPT_TICKS as u64) as usize;
    if !cx.first_time_predicted {
        let kept = world.get::<SeenFrom>(pawn)?.0[slot];
        let kept = kept.filter(|(tick, on, _)| (*tick, *on) == (cx.tick, vehicle));
        return kept.map(|(_, _, at)| at);
    }
    // The mirror itself is the newest that is known, some way ahead of what is drawn.
    let drawn = world
        .resource::<InterpolationClock>()
        .and_then(InterpolationClock::render_tick)
        .zip(world.get::<InterpolationBuffer<NetVehicle>>(vehicle))
        .and_then(|(tick, states)| states.sample(tick, 0.0));
    let velocity = drawn.map(|state| velocity_in(state.value()));
    let at = drawn_transform(world, vehicle)?;
    let at = Frame::of(world, vehicle, at, velocity.unwrap_or_default());
    let kept = Some((cx.tick, vehicle, at));
    match world.get_mut::<SeenFrom>(pawn) {
        Some(seen) => seen.0[slot] = kept,
        None => {
            let mut seen = SeenFrom([None; KEPT_TICKS]);
            seen.0[slot] = kept;
            let _ = world.insert(pawn, seen);
        }
    }
    Some(at)
}

/// What a shot of `pawn` goes through now but the pawn itself, for anti-cheat; `None` when that is
/// more than a trace holds.
pub(crate) fn through(world: &mut World, pawn: Entity) -> Option<[Option<Entity>; MAX_THROUGH]> {
    let mut through = [None; MAX_THROUGH];
    let passes = ShotPasses::of(world, pawn);
    let Some(mount) = passes.mount else {
        return Some(through);
    };
    through[0] = Some(mount);
    let mut sit = world.query_filtered::<Entity, With<Riding>>();
    let mut others: Vec<Entity> = sit.iter(world).collect();
    let mut left = world.query_filtered::<Entity, (With<LeftSeat>, Without<Riding>)>();
    others.extend(left.iter(world));
    others.retain(|e| *e != pawn && passes.aboard(world, *e));
    others.sort_unstable_by_key(|e| e.to_bits());
    for (i, other) in others.into_iter().enumerate() {
        *through.get_mut(i + 1)? = Some(other);
    }
    Some(through)
}
