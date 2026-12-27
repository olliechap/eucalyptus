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

use euc_ecs::{ChildOf, Component, Entity, QueryState, With, Without, World};
use euc_math::Transform;
use euc_physics::WorldTransform;

use crate::math::{compose, qnorm};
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
    /// No bone at all: the entity's own frame. For a follower that is the character's placement;
    /// for a [`crate::RiderSeat`], the mount's `WorldTransform` (a vehicle has no skeleton).
    Entity,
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

/// A follower that is no character's child.
type Unparented = (With<SocketFollower>, Without<ChildOf>);

/// `anim.sockets`: writes every follower's `WorldTransform` from its character's pose. It keeps
/// its queries and scratch lists across ticks and reads each follower by reference, so a steady
/// tick allocates nothing.
#[derive(Default)]
pub(crate) struct Sockets {
    parented: Option<QueryState<(Entity, &'static ChildOf), With<SocketFollower>>>,
    unparented: Option<QueryState<Entity, Unparented>>,
    /// (character, follower), sorted.
    followers: Vec<(Entity, Entity)>,
    /// The model transforms of the character last built.
    model: Vec<Transform>,
}

impl Sockets {
    pub(crate) fn run(&mut self, world: &mut World) {
        let parented = self.parented.get_or_insert_with(|| QueryState::new(world));
        self.followers.clear();
        self.followers
            .extend(parented.iter(world).map(|(e, parent)| (parent.0, e)));
        let unparented = self
            .unparented
            .get_or_insert_with(|| QueryState::new(world))
            .iter(world)
            .min_by_key(|e| e.to_bits());
        if self.followers.is_empty() && unparented.is_none() {
            return;
        }
        // By character, then follower, so each character's model transforms are built once.
        self.followers
            .sort_unstable_by_key(|(c, f)| (c.to_bits(), f.to_bits()));
        let mut errors = 0u32;
        let mut last_error = None;
        if let Some(f) = unparented {
            errors += 1;
            last_error = Some(format!(
                "socket follower {f:?} is not a ChildOf a character"
            ));
        }
        let model = &mut self.model;
        let mut built: Option<Entity> = None;
        for &(character, follower) in &self.followers {
            let Some(spec) = world.get::<SocketFollower>(follower) else {
                continue;
            };
            let found = (|| {
                let instance = world.get::<AnimGraphInstance>(character)?;
                let pose = world.get::<Pose>(character)?;
                let skeleton = &instance.graph().skeleton;
                if built != Some(character) {
                    model.clear();
                    model.resize(skeleton.len(), Transform::IDENTITY);
                    pose.model_transforms(skeleton, model);
                    built = Some(character);
                }
                // The socket is looked up by name in place: nothing is cloned.
                let local = match &spec.attach {
                    SocketAttach::SocketName(name) => skeleton.socket_model(name, model)?,
                    SocketAttach::Joint(j) => *model.get(usize::from(*j))?,
                    SocketAttach::Entity => Transform::IDENTITY,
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
                    rotation: qnorm(placement.rotation * local.rotation),
                },
            );
        }
        if errors > 0 {
            if world.resource::<AnimStats>().is_none() {
                world.insert_resource(AnimStats::default());
            }
            if let Some(stats) = world.resource_mut::<AnimStats>() {
                stats.socket_errors += errors;
                stats.last_error = last_error;
            }
        }
    }
}
