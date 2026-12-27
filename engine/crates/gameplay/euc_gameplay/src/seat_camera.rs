//! The camera of a pawn that sits on a seat with a [`SeatCamera`](crate::SeatCamera): a vehicle's
//! (GAME-15).
//!
//! It goes by the mount as it is drawn this frame. The rider's own transform follows a step later
//! and eases onto the seat, which would shake it. As a rider gets on, changes seat or gets off, the
//! point the camera turns round and its distance ease over [`EASE_S`]: none of these is a cut.

use euc_ecs::{Component, Entity, World};
use euc_gameplay_camera::CameraRig;
use euc_math::{Vec3, WorldPos};
use euc_physics::{drawn_snaps, drawn_transform, PhysicsWorld, PreviousTransform};

use crate::plugin::FollowPose;
use crate::riding::velocity_of;
use crate::{CharacterMovement, Mountable, MovementMode, PawnEye, RidePhase, Riding};

/// Seconds the camera takes from the pawn to the seat, from seat to seat, and back.
const EASE_S: f32 = 0.3;

/// The seat a followed pawn sits on, as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SeatFrame {
    pub mount: Entity,
    pub seat: u8,
    /// Where the mount is drawn.
    pub at: WorldPos,
    /// What a third-person camera turns round.
    pub pivot: WorldPos,
    pub eye: WorldPos,
    /// The distance it keeps; `None` leaves the rig's own.
    pub distance: Option<f32>,
    pub velocity: Vec3,
    /// The mount was put somewhere this tick.
    pub teleported: bool,
}

/// The seat of `pawn`, if it has a camera of its own.
pub(crate) fn seat_frame(world: &World, pawn: Entity) -> Option<SeatFrame> {
    let riding = world.get::<Riding>(pawn)?;
    if riding.phase != RidePhase::Seated || taken_off(world, pawn) {
        return None;
    }
    let mount = riding.mount;
    let mountable = world.get::<Mountable>(mount)?;
    let seat = mountable.seats.get(usize::from(riding.seat))?;
    let camera = seat.camera.filter(|_| seat.on_entity)?;
    let at = drawn_transform(world, mount)?;
    let right = at.rotation.rotate(Vec3::X);
    let right = Vec3::new(right.x, 0.0, right.z).normalize_or_zero();
    let [across, up] = [right * camera.offset.x, Vec3::UP * camera.offset.y];
    let point = |p: Vec3| at.position.offset(at.rotation.rotate(p));
    let eye = world.get::<PawnEye>(pawn).copied().unwrap_or_default();
    let previous = world.get::<PreviousTransform>(mount);
    Some(SeatFrame {
        mount,
        seat: riding.seat,
        at: at.position,
        pivot: point(camera.seat).offset(across + up),
        eye: point(seat.offset.translation).offset(Vec3::UP * eye.eye_height_m),
        distance: Some(camera.offset.z).filter(|distance| *distance > 0.0),
        velocity: velocity_of(world, mount, None),
        teleported: previous.is_some_and(|previous| previous.teleport),
    })
}

/// What the camera of `pawn`'s player frames while it sits on a seat with a camera of its own: the
/// point it turns round in third person, the eye in first, and the distance it keeps when that is
/// the seat's to say. A server looks from there for its player (GAME-73).
pub fn seat_view(world: &World, pawn: Entity) -> Option<(WorldPos, WorldPos, Option<f32>)> {
    seat_frame(world, pawn).map(|seat| (seat.pivot, seat.eye, seat.distance))
}

/// Something else took a seated `pawn`, a respawn; `gameplay.riders` stands it up next tick.
fn taken_off(world: &World, pawn: Entity) -> bool {
    world.get::<Riding>(pawn).is_some()
        && world
            .get::<CharacterMovement>(pawn)
            .is_some_and(|m| m.mode != MovementMode::External)
}

/// On a rig that follows a seat, or just did: what it framed last, and what is left of the way
/// from what it framed before. Cosmetic, sparse, never reflected.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RigSeat {
    seat: Option<(Entity, u8)>,
    /// The mount's `drawn_snaps`.
    snaps: u32,
    /// The pawn's own.
    own: u32,
    last: Framed,
    /// Where the mount was drawn, or the pawn's own shoulder when it sat on none, and how fast it
    /// went: what it framed last is carried on with it.
    place: WorldPos,
    velocity: Vec3,
    /// The mount it left, out of the camera's way until the ease is over.
    beside: Option<Entity>,
    /// How far what it framed before is from the seat, and the seconds left.
    from: [Vec3; 2],
    from_distance: f32,
    left_s: f32,
}

impl Component for RigSeat {}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Framed {
    pivot: WorldPos,
    eye: WorldPos,
    distance: f32,
}

/// Eases `follow` as its pawn takes or leaves a seat, and gives the distance to keep. A rig that
/// follows no seat keeps its own, and carries nothing.
pub(crate) fn ease(
    world: &mut World,
    rig_entity: Entity,
    rig: &mut CameraRig,
    follow: &mut FollowPose,
    dt: f32,
) -> f32 {
    let own = rig.params.follow_distance;
    let had = world.get::<RigSeat>(rig_entity).copied();
    if had.is_none() && follow.seat.is_none() {
        return own;
    }
    let seat = follow.seat.map(|seat| (seat.mount, seat.seat));
    let snaps = seat.map_or(0, |(mount, _)| drawn_snaps(world, mount));
    let own_snaps = drawn_snaps(world, follow.target);
    let place = follow.seat.map_or(follow.standing.shoulder, |seat| seat.at);
    let now = Framed {
        pivot: follow.pose.shoulder,
        eye: follow.pose.eye,
        distance: follow.seat.and_then(|seat| seat.distance).unwrap_or(own),
    };
    let before = had.unwrap_or(RigSeat {
        seat: None,
        snaps,
        own: own_snaps,
        last: Framed {
            pivot: follow.standing.shoulder,
            eye: follow.standing.eye,
            distance: own,
        },
        place: follow.standing.shoulder,
        velocity: Vec3::ZERO,
        beside: None,
        from: [Vec3::ZERO; 2],
        from_distance: 0.0,
        left_s: 0.0,
    });
    let mut next = RigSeat {
        seat,
        snaps,
        own: own_snaps,
        place,
        velocity: follow.motion.velocity,
        ..before
    };
    let left = before.seat.map(|(mount, _)| mount);
    let put_elsewhere = left.is_some_and(|mount| {
        world.get::<Mountable>(mount).is_some() && drawn_snaps(world, mount) != before.snaps
    });
    // Off its seat to somewhere else, as the server said.
    let gone = left.is_some() && seat.is_none() && own_snaps != before.own;
    if put_elsewhere || gone || (left.is_some() && taken_off(world, follow.target)) {
        rig.cut();
    }
    if !rig.started {
        next.left_s = 0.0;
    } else if before.seat != seat {
        // What it framed last, had it gone on as it went since.
        let went = match left {
            None => follow.standing.shoulder.relative_to(before.place),
            Some(mount) => drawn_transform(world, mount)
                .map_or(before.velocity * dt.max(0.0), |at| {
                    at.position.relative_to(before.place)
                }),
        };
        next.from = [
            before.last.pivot.offset(went).relative_to(now.pivot),
            before.last.eye.offset(went).relative_to(now.eye),
        ];
        next.beside = left.or(before.beside);
        next.from_distance = before.last.distance - now.distance;
        next.left_s = EASE_S;
    }
    next.left_s = (next.left_s - dt.max(0.0)).max(0.0);
    if next.left_s <= 0.0 {
        next.beside = None;
    }
    let physics = world.resource::<PhysicsWorld>();
    if let Some(body) = next.beside.and_then(|m| physics?.body_of(m)) {
        follow.filter = std::mem::take(&mut follow.filter).exclude_body(body);
    }
    let left = next.left_s / EASE_S;
    let left = left * left * (3.0 - 2.0 * left);
    next.last = Framed {
        pivot: now.pivot.offset(next.from[0] * left),
        eye: now.eye.offset(next.from[1] * left),
        distance: now.distance + next.from_distance * left,
    };
    (follow.pose.shoulder, follow.pose.eye) = (next.last.pivot, next.last.eye);
    if seat.is_none() && next.left_s <= 0.0 {
        let _ = world.remove::<RigSeat>(rig_entity);
    } else {
        world.register_component::<RigSeat>("euc_gameplay::RigSeat", true);
        let _ = world.insert(rig_entity, next);
    }
    next.last.distance
}
