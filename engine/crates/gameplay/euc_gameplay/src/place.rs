//! Putting a pawn somewhere: a respawn, a starting grid, back on a track (GAME-74).

use euc_ecs::{Entity, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    sync_in_entity, BodyKind, PhysicsWorld, PreviousTransform, Ray, RigidBody, ShapeRef,
    WorldTransform,
};

use crate::{pawn_capsule, CharacterMovement, MovementParams};

/// How far above and below the place that is asked for its ground may be.
const OFF_M: f32 = 2.0;
/// The ground is looked for from this far above the place first.
const LIFT_M: f32 = 0.3;
/// A pawn is put this far off the ground.
const CLEAR_M: f32 = 0.01;
/// Nobody is put on ground steeper than 60 degrees.
const LEAST_UP: f32 = 0.5;

/// Puts `pawn`, or an animal that is ridden, with its feet at `at`: upright, still, facing `yaw`,
/// and drawn there at once. It gets off what it rides; who rides it sits down again by
/// [`crate::seat_at_once`]. [`standing_place`] finds the ground. Call it between ticks, or before
/// `gameplay.movement`: whoever is placed next, in this tick too, sees the pawn there.
pub fn place_pawn(world: &mut World, pawn: Entity, at: WorldPos, yaw: f32) {
    put_pawn(world, pawn, at, yaw);
    let rotation = Quat::from_axis_angle(Vec3::UP, yaw);
    if let Some(physics) = world.resource_mut::<PhysicsWorld>()
        && let Some(body) = physics.body_of(pawn)
    {
        let _ = physics.teleport_body(body, at, rotation);
        let _ = sync_in_entity(world, pawn);
    }
}

/// [`place_pawn`] for `gameplay.respawn`: the scene has the pawn there from the next
/// `physics.sync_in`.
pub(crate) fn put_pawn(world: &mut World, pawn: Entity, at: WorldPos, yaw: f32) {
    let params = world
        .get::<MovementParams>(pawn)
        .cloned()
        .unwrap_or_default();
    let crouched = world
        .get::<CharacterMovement>(pawn)
        .is_some_and(|m| m.crouched);
    if let Some(m) = world.get_mut::<CharacterMovement>(pawn) {
        m.reset(&params, yaw);
    }
    // Off its seat, or `anim.mounts` would put it back there this tick; `gameplay.riders`
    // sees that it was taken and ends the ride.
    let _ = world.remove::<euc_animation::RiderSeat>(pawn);
    if crouched {
        let _ = world.insert(pawn, pawn_capsule(&params, false));
    }
    let _ = world.insert(
        pawn,
        WorldTransform {
            position: at,
            rotation: Quat::from_axis_angle(Vec3::UP, yaw),
        },
    );
    // A cut, not a move: nothing draws the pawn or its camera on the way (REND-17, GAME-28). It
    // does nothing where the pawn is not drawn between ticks.
    PreviousTransform::snap(world, pawn);
}

/// Where the feet of `pawn` go for it to stand at `at`: on the ground there, up to 2 m above or
/// below. `None` without ground, or without room. Whatever is in `going` is about to move, and in
/// nobody's way.
pub fn standing_place(
    world: &World,
    pawn: Entity,
    at: WorldPos,
    going: &[Entity],
) -> Option<WorldPos> {
    if !(at.0.x.is_finite() && at.0.y.is_finite() && at.0.z.is_finite()) {
        return None;
    }
    let physics = world.resource::<PhysicsWorld>()?;
    let query = physics.query();
    let params = world
        .get::<MovementParams>(pawn)
        .cloned()
        .unwrap_or_default();
    let filter = params.pawn_filter(physics.body_of(pawn));
    let goes = |entity: Option<Entity>| entity.is_some_and(|entity| going.contains(&entity));
    // Another pawn, a vehicle or a crate is no ground.
    let loose = |entity: Option<Entity>| {
        entity.is_some_and(|entity| {
            let body = world.get::<RigidBody>(entity);
            world.get::<CharacterMovement>(entity).is_some()
                || body.is_some_and(|body| body.kind == BodyKind::Dynamic)
        })
    };
    let mut hits = Vec::new();
    let mut under = |up: f32| {
        let ray = Ray::new(at.offset(Vec3::UP * up), -Vec3::UP, up + OFF_M);
        query.raycast_all(&ray, &filter, &mut hits);
        let first = hits
            .iter()
            .find(|hit| !goes(hit.entity) && !loose(hit.entity));
        let first = first.copied();
        // From inside the ground nothing is under it.
        first.filter(|hit| hit.distance > 0.0 && hit.normal.y >= LEAST_UP)
    };
    let ground = under(LIFT_M).or_else(|| under(OFF_M))?;
    let shape = params.shape(false);
    // On a slope the round end of the capsule touches beside its middle.
    let lift = shape.radius * (1.0 / ground.normal.y - 1.0) + CLEAR_M;
    let feet = ground.position.offset(Vec3::UP * lift);
    let mut hits = Vec::new();
    query.overlap(
        &ShapeRef::capsule(shape.half_height, shape.radius),
        feet.offset(Vec3::UP * shape.center_height()),
        Quat::IDENTITY,
        &filter,
        &mut hits,
    );
    hits.iter().all(|hit| goes(hit.entity)).then_some(feet)
}
