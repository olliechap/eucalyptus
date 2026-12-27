//! Where a rider gets off a mount whose seats are on the entity itself, a vehicle (GAME-15).
//!
//! A vehicle can stand on its side or its roof, and against walls. So its exits are tried in its
//! own frame, then turned about the vertical only, and at last there is the point on top of it.
//! Nothing solid but the vehicle may lie between the seat and the point: a door that opens
//! towards a thin wall does not lead behind it.

use euc_ecs::{Entity, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, Ray, WorldTransform};

use crate::riding::{overlaps, shape_of, yaw_of};
use crate::{dismount_point, MovementParams};

/// How far above a seat a free point on top of its vehicle is looked for.
const TOP_M: f32 = 5.0;
const TOP_STEP_M: f32 = 0.25;
/// Upright enough that turning the exits about the vertical only gives the same points.
const UPRIGHT: f32 = 0.999;

/// How a rider leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// On its feet: the ground below the exit.
    Down,
    /// Thrown, or by a jump: the exit at its own height.
    Out,
}

/// A free point to get off at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Exit {
    pub at: WorldPos,
    /// The door it is by, in the mount's own frame; `None` when that was turned or is on top.
    pub door: Option<Vec3>,
}

/// The first free point of `exits` (feet, in `mount`'s frame `frame`) for `rider`, who sits at
/// `seat` in that frame.
pub(crate) fn free_exit(
    world: &World,
    rider: Entity,
    (mount, frame): (Entity, &WorldTransform),
    seat: Vec3,
    exits: &[Vec3],
    way: Way,
) -> Option<Exit> {
    let from = frame.position.offset(frame.rotation.rotate(seat));
    let level = WorldTransform {
        position: frame.position,
        rotation: Quat::from_axis_angle(Vec3::UP, yaw_of(frame.rotation)),
    };
    let upright = frame.rotation.rotate(Vec3::UP).y > UPRIGHT;
    let frames = [Some(frame), (!upright).then_some(&level)];
    for (turned, frame) in frames.into_iter().enumerate() {
        let Some(frame) = frame else { continue };
        for exit in exits {
            let at = match way {
                Way::Down => dismount_point(world, rider, frame, *exit),
                Way::Out => {
                    let at = frame.position.offset(frame.rotation.rotate(*exit));
                    (!overlaps(world, rider, at)).then_some(at)
                }
            };
            if let Some(at) = at.filter(|at| open(world, rider, mount, from, *at)) {
                let door = (turned == 0).then_some(*exit);
                return Some(Exit { at, door });
            }
        }
    }
    let steps = (TOP_M / TOP_STEP_M) as u32;
    let mut above = (0..=steps).map(|i| from.offset(Vec3::UP * (i as f32 * TOP_STEP_M)));
    let at = above.find(|at| !overlaps(world, rider, *at))?;
    open(world, rider, mount, from, at).then_some(Exit { at, door: None })
}

/// Whether nothing solid but `mount` lies between `from` and the middle of `rider` at `feet`.
fn open(world: &World, rider: Entity, mount: Entity, from: WorldPos, feet: WorldPos) -> bool {
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return true;
    };
    let params = world.get::<MovementParams>(rider).cloned();
    let mut filter = params
        .unwrap_or_default()
        .pawn_filter(physics.body_of(rider));
    if let Some(body) = physics.body_of(mount) {
        filter = filter.exclude_body(body);
    }
    let to = feet.offset(Vec3::UP * shape_of(world, rider).center_height());
    let way = to.relative_to(from);
    let length = way.length();
    if length <= 1e-3 {
        return true;
    }
    let ray = Ray {
        origin: from,
        dir: way * (1.0 / length),
        max_dist: length,
    };
    physics.query().raycast(&ray, &filter).is_none()
}
