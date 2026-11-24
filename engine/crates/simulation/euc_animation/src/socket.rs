//! Socket followers (ANIM-19): an entity that follows a bone or socket of an animated character,
//! so an effect or an item attached to it moves with the pose.
//!
//! A follower is a `ChildOf(character)` entity with a [`SocketFollower`]. `anim.sockets` runs
//! after `anim.evaluate` on every side (servers included) and writes each follower's
//! `WorldTransform`: the character's placement ([`crate::placement_of`]), then the joint's
//! model transform in the tick's [`Pose`], then the socket's offset (for
//! [`SocketAttach::SocketName`]), then the follower's own `offset`. Scale is dropped, as a
//! `WorldTransform` has none. Followers run in entity order, and the model transforms are
//! computed once per character.
//!
//! A follower whose character has no pose or graph, or whose socket or joint the skeleton does
//! not have, keeps its last transform and counts one error in [`AnimStats::socket_errors`]
//! (with the reason in [`AnimStats::last_error`]); it never panics the tick.
//!
//! Followers are local: `SocketFollower` is not registered for replication or reflection, so a
//! follower is never replicated or saved. Each side builds its own followers from its own
//! characters. On tick T a follower holds tick T's pose; something that reads it before
//! `anim.evaluate` (a collider posed at `physics.pose_colliders`) reads tick T−1's on every side.

use euc_ecs::{ChildOf, Component, Entity, With, World};
use euc_math::Transform;
use euc_physics::WorldTransform;

use crate::math::{compose, qmul, qnorm};
use crate::{placement_of, AnimGraphInstance, AnimStats, Pose};

/// System name, after [`crate::EVALUATE`].
pub const SOCKETS: &str = "anim.sockets";

/// What a [`SocketFollower`] follows on its character's skeleton.
#[derive(Clone, Debug, PartialEq)]
pub enum SocketAttach {
    /// A socket by name ([`crate::Skeleton::socket`]), with the socket's offset.
    SocketName(String),
    /// A joint by index, with no socket offset.
    Joint(u16),
}

/// Follows a bone or socket of the character it is a `ChildOf`. See the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct SocketFollower {
    pub attach: SocketAttach,
    /// Applied after the socket or joint, in its space.
    pub offset: Transform,
}

impl SocketFollower {
    /// Follows the socket `name` with no extra offset.
    pub fn socket(name: impl Into<String>) -> Self {
        Self {
            attach: SocketAttach::SocketName(name.into()),
            offset: Transform::IDENTITY,
        }
    }

    /// Follows joint `joint` with no extra offset.
    pub fn joint(joint: u16) -> Self {
        Self {
            attach: SocketAttach::Joint(joint),
            offset: Transform::IDENTITY,
        }
    }
}

impl Component for SocketFollower {}

/// `anim.sockets`: writes every follower's `WorldTransform` from its character's pose.
pub(crate) fn sockets_system(world: &mut World) {
    let mut followers: Vec<(Entity, Entity)> = world
        .query_filtered::<Entity, (With<SocketFollower>, With<ChildOf>)>()
        .iter(world)
        .filter_map(|e| world.get::<ChildOf>(e).map(|c| (c.0, e)))
        .collect();
    let unparented = world
        .query_filtered::<Entity, With<SocketFollower>>()
        .iter(world)
        .filter(|e| world.get::<ChildOf>(*e).is_none())
        .min_by_key(|e| e.to_bits());
    if followers.is_empty() && unparented.is_none() {
        return;
    }
    // By character, then follower, so each character's model transforms are built once.
    followers.sort_by_key(|(c, f)| (c.to_bits(), f.to_bits()));
    let mut errors = 0u32;
    let mut last_error = None;
    if let Some(f) = unparented {
        errors += 1;
        last_error = Some(format!(
            "socket follower {f:?} is not a ChildOf a character"
        ));
    }
    let mut model: Vec<Transform> = Vec::new();
    let mut built: Option<Entity> = None;
    for (character, follower) in followers {
        let Some(spec) = world.get::<SocketFollower>(follower).cloned() else {
            continue;
        };
        let found = (|| {
            let instance = world.get::<AnimGraphInstance>(character)?;
            let pose = world.get::<Pose>(character)?;
            let skeleton = &instance.graph().skeleton;
            if built != Some(character) {
                model.clear();
                model.resize(skeleton.len(), Transform::IDENTITY);
                pose.model_transforms(skeleton, &mut model);
                built = Some(character);
            }
            let local = match &spec.attach {
                SocketAttach::SocketName(name) => skeleton.socket_model(name, &model)?,
                SocketAttach::Joint(j) => *model.get(usize::from(*j))?,
            };
            Some(compose(&local, &spec.offset))
        })();
        let Some(local) = found else {
            errors += 1;
            last_error = Some(format!(
                "socket follower {follower:?} of {character:?}: no pose, graph or {:?}",
                spec.attach
            ));
            continue;
        };
        let placement = placement_of(world, character);
        let _ = world.insert(
            follower,
            WorldTransform {
                position: placement.to_world(local.translation),
                rotation: qnorm(qmul(placement.rotation, local.rotation)),
            },
        );
    }
    if errors > 0 {
        let mut stats = world.resource::<AnimStats>().cloned().unwrap_or_default();
        stats.socket_errors += errors;
        stats.last_error = last_error;
        world.insert_resource(stats);
    }
}
