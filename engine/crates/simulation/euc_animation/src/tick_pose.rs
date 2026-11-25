//! Poses drawn between ticks (ANIM-16).
//!
//! `anim.evaluate` writes a character's local [`Pose`] once a tick; a display draws several
//! frames a tick. As physics draws a tracked root between its last two tick transforms at the
//! frame's [`TickAlpha`] (REND-17), `anim.palette` draws the pose between its last two tick
//! poses at the same alpha, so the limbs move every frame too. This is presentation only:
//!
//! - [`PreviousPose`] is the local pose a character had when the current tick began. It is
//!   kept only for characters that are drawn: a [`Pose`] and a [`SkinningPalette`] (palettes
//!   are written in `Extract`, so a server, a bot or a determinism run keeps none) and no
//!   [`NoTickInterpolation`] (netcode's remote entities). It is stored sparse and not
//!   reflected, so it is in no snapshot, state hash, rollback or replicated state.
//! - [`record_poses`] keeps it. `anim.evaluate` calls it first, just before the tick's pose is
//!   made, so the pose of the tick before becomes the previous one with no frame-loop wiring.
//! - A snap of the root (physics' `snaps` count, REND-28) since the previous pose was made
//!   draws the current pose with no blend until a tick makes a new pair after the snap.
//! - At alpha 1 or above, with no [`TickAlpha`], or with a previous pose for another skeleton,
//!   the current pose itself is drawn, bit for bit; at alpha 0 or below the previous pose itself.

use euc_ecs::{Component, Entity, QueryState, With, Without, World};
use euc_physics::{drawn_snaps, NoTickInterpolation, TickAlpha};

use crate::pose::{Pose, SkinningPalette};

const PREVIOUS_POSE_NAME: &str = "euc_animation::PreviousPose";

/// The local pose a drawn character had when the current tick began. Cosmetic: see the module
/// docs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviousPose {
    /// The local pose when the current tick began.
    pub pose: Pose,
    /// `euc_physics::drawn_snaps` when `pose` was made.
    pub snaps: u32,
    /// `drawn_snaps` when the current pose was made.
    pub current_snaps: u32,
}

impl Component for PreviousPose {}

/// Registers [`PreviousPose`] sparse, so keeping one never moves a character between
/// archetype tables. Storage is fixed at a type's first registration or insert.
pub fn register_previous_pose(world: &mut World) {
    world.register_component::<PreviousPose>(PREVIOUS_POSE_NAME, true);
}

/// Call before a tick writes poses (`anim.evaluate` does, first): every drawn character's
/// current pose becomes its [`PreviousPose`], and a character that is no longer drawn, or has
/// opted out with [`NoTickInterpolation`], loses its previous pose.
pub fn record_poses(world: &mut World) {
    register_previous_pose(world);
    let mut stale: Vec<Entity> =
        QueryState::<Entity, (With<PreviousPose>, Without<SkinningPalette>)>::new(world)
            .iter(world)
            .collect();
    stale.extend(
        QueryState::<Entity, (With<PreviousPose>, With<NoTickInterpolation>)>::new(world)
            .iter(world),
    );
    for e in stale {
        let _ = world.remove::<PreviousPose>(e);
    }
    let drawn: Vec<Entity> = QueryState::<
        Entity,
        (
            With<Pose>,
            With<SkinningPalette>,
            Without<NoTickInterpolation>,
        ),
    >::new(world)
    .iter(world)
    .collect();
    for e in drawn {
        let snaps = drawn_snaps(world, e);
        match world.get_mut::<PreviousPose>(e) {
            Some(slot) => {
                // Taken out and put back, so the pose buffers are reused.
                let mut previous = std::mem::take(slot);
                if let Some(current) = world.get::<Pose>(e) {
                    previous.pose.copy_from(current);
                }
                previous.snaps = previous.current_snaps;
                previous.current_snaps = snaps;
                if let Some(slot) = world.get_mut::<PreviousPose>(e) {
                    *slot = previous;
                }
            }
            None => {
                let pose = world.get::<Pose>(e).cloned().unwrap_or_default();
                let _ = world.insert(
                    e,
                    PreviousPose {
                        pose,
                        snaps,
                        current_snaps: snaps,
                    },
                );
            }
        }
    }
}

/// What a character is drawn with this frame.
pub(crate) enum Drawn<'a> {
    /// One pose as it is: the current one, or the previous one at alpha 0.
    Exact(&'a Pose),
    /// `previous` blended toward `current` at `alpha`, in `(0, 1)`.
    Blend {
        previous: &'a Pose,
        current: &'a Pose,
        alpha: f32,
    },
}

impl Drawn<'_> {
    /// The drawn pose, using `scratch` for a blend.
    pub(crate) fn pose<'s>(&'s self, scratch: &'s mut Pose) -> &'s Pose {
        match self {
            Drawn::Exact(pose) => pose,
            Drawn::Blend {
                previous,
                current,
                alpha,
            } => {
                scratch.copy_from(previous);
                scratch.blend_toward(current, *alpha);
                scratch
            }
        }
    }
}

/// The frame's alpha when it asks for a blend: `None` at 1 or above, NaN, or with no
/// [`TickAlpha`]; at most 0 is 0. The same rule as `euc_physics::drawn_transform`.
fn blend_alpha(world: &World) -> Option<f32> {
    let alpha = world.resource::<TickAlpha>()?.0;
    (alpha < 1.0).then_some(alpha.max(0.0))
}

pub(crate) fn drawn_parts(world: &World, entity: Entity) -> Option<Drawn<'_>> {
    let current = world.get::<Pose>(entity)?;
    let Some(alpha) = blend_alpha(world) else {
        return Some(Drawn::Exact(current));
    };
    let Some(previous) = world.get::<PreviousPose>(entity) else {
        return Some(Drawn::Exact(current));
    };
    let same_skeleton = previous.pose.skeleton == current.skeleton
        && previous.pose.len() == current.len()
        && !current.is_empty();
    if !same_skeleton || previous.snaps != drawn_snaps(world, entity) {
        return Some(Drawn::Exact(current));
    }
    if alpha <= 0.0 {
        return Some(Drawn::Exact(&previous.pose));
    }
    Some(Drawn::Blend {
        previous: &previous.pose,
        current,
        alpha,
    })
}

/// The local pose `entity` is drawn with this frame, written into `out`: between its last two
/// tick poses at the frame's [`TickAlpha`] (module docs). False, leaving `out` alone, when the
/// entity has no [`Pose`]. Only presentation reads it; the simulation reads [`Pose`].
pub fn drawn_pose(world: &World, entity: Entity, out: &mut Pose) -> bool {
    match drawn_parts(world, entity) {
        Some(Drawn::Exact(pose)) => {
            out.copy_from(pose);
            true
        }
        Some(Drawn::Blend {
            previous,
            current,
            alpha,
        }) => {
            out.copy_from(previous);
            out.blend_toward(current, alpha);
            true
        }
        None => false,
    }
}
