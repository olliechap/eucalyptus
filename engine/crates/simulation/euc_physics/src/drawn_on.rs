//! Drawing one entity on another ([`DrawnOn`]): a passenger in a car, a crate on a ship's deck.
//!
//! An entity that the simulation puts on another each tick is a tick, a correction or a network
//! delay away from where that other one is drawn, and shakes against it. With a [`DrawnOn`] it is
//! drawn at a fixed place in the other's drawn frame, and with it whatever hangs from it by
//! `ChildOf`. Presentation only: its `WorldTransform` is still the simulation's.

use euc_ecs::{ChildOf, Component, Entity, World};
use euc_math::Transform;

use crate::ecs::{drawn_by_itself, quat_mul_normalized, VisualOffset, WorldTransform, DRAWN_DEPTH};
use crate::tick_interp::{carried, own_snaps, DrawnCuts, PreviousTransform};

/// The most entities one on another. More, or a circle, and each is drawn as it is without.
const DEPTH: usize = 4;

/// Draws this entity at `local` in the frame `on` is drawn in ([`crate::drawn_transform`]). Its own
/// `VisualOffset` and `PreviousTransform`, discontinuities and all, do not count meanwhile. While `on` has no
/// `WorldTransform` it is drawn as if it had no `DrawnOn`.
///
/// [`attach`](Self::attach) and [`detach`](Self::detach) add and remove it. Cosmetic, sparse, never
/// reflected, hashed or saved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnOn {
    on: Entity,
    /// Its translation and rotation; the scale is not read.
    pub local: Transform,
    /// [`crate::drawn_snaps`] of this entity and of `on` when this was attached. Meanwhile only
    /// those that `on` has count: this one's own place is not drawn.
    had: u32,
    since: u32,
}

impl Component for DrawnOn {}

impl DrawnOn {
    /// The entity it is drawn on.
    pub fn on(&self) -> Entity {
        self.on
    }

    /// Draws `entity` on `on` from now on; on the same one as before, only `local` changes. With
    /// `cut` the way there is a discontinuity ([`crate::drawn_snaps`]); without, whoever draws the
    /// entity or follows it is told of none, and eases as it likes.
    pub fn attach(world: &mut World, entity: Entity, on: Entity, local: Transform, cut: bool) {
        let cut = u32::from(cut);
        if let Some(now) = world.get_mut::<DrawnOn>(entity)
            && now.on == on
        {
            now.local = local;
            now.had = now.had.wrapping_add(cut);
            return;
        }
        let had = crate::drawn_snaps(world, entity).wrapping_add(cut);
        let since = crate::drawn_snaps(world, on);
        world.register_component::<DrawnOn>("euc_physics::DrawnOn", true);
        let now = DrawnOn {
            on,
            local,
            had,
            since,
        };
        let _ = world.insert(entity, now);
    }

    /// Draws `entity` where it is by itself again. `cut` is as [`attach`](Self::attach)'s.
    pub fn detach(world: &mut World, entity: Entity, cut: bool) {
        if world.get::<DrawnOn>(entity).is_none() {
            return;
        }
        // Its own count goes on from there.
        let count = crate::drawn_snaps(world, entity).wrapping_add(u32::from(cut));
        let _ = world.remove::<DrawnOn>(entity);
        if let Some(previous) = world.get_mut::<PreviousTransform>(entity) {
            previous.snaps = count;
        } else if own_snaps(world, entity) != count {
            DrawnCuts::bump(world, entity);
            if let Some(cuts) = world.get_mut::<DrawnCuts>(entity) {
                cuts.0 = count;
            }
        }
    }

    /// How many discontinuities the entity it is on has had meanwhile.
    fn later(&self, now: u32) -> u32 {
        now.wrapping_sub(self.since)
    }
}

/// The nearest of `entity` and its `ChildOf` ancestors that is drawn on another. One with an offset
/// of its own in between is drawn by that.
fn holder(world: &World, entity: Entity) -> Option<(Entity, DrawnOn)> {
    let mut at = entity;
    for _ in 0..DRAWN_DEPTH {
        if let Some(on) = world.get::<DrawnOn>(at) {
            world.get::<WorldTransform>(on.on)?;
            return Some((at, *on));
        }
        if world.get::<VisualOffset>(at).is_some() {
            return None;
        }
        at = world.get::<ChildOf>(at)?.0;
    }
    None
}

/// Where `entity`, simulated at `t`, is drawn by its holder's [`DrawnOn`]. `None` when it has none.
pub(crate) fn drawn(world: &World, entity: Entity, t: &WorldTransform) -> Option<WorldTransform> {
    drawn_to(world, entity, t, DEPTH)?.ok()
}

/// More than [`DEPTH`] on another.
struct TooDeep;

fn drawn_to(
    world: &World,
    entity: Entity,
    t: &WorldTransform,
    depth: usize,
) -> Option<Result<WorldTransform, TooDeep>> {
    let (held, on) = holder(world, entity)?;
    if depth == 0 {
        return Some(Err(TooDeep));
    }
    let under = world.get::<WorldTransform>(on.on)?;
    let frame = match drawn_to(world, on.on, under, depth - 1) {
        Some(Ok(frame)) => frame,
        Some(Err(TooDeep)) => return Some(Err(TooDeep)),
        None => drawn_by_itself(world, on.on, under)?,
    };
    let at = WorldTransform {
        position: frame
            .position
            .offset(frame.rotation.rotate(on.local.translation)),
        rotation: quat_mul_normalized(frame.rotation, on.local.rotation),
    };
    if held == entity {
        return Some(Ok(at));
    }
    Some(Ok(match world.get::<WorldTransform>(held) {
        Some(simulated) => carried(t, simulated, &at),
        None => at,
    }))
}

/// [`crate::drawn_snaps`] of `entity` by its holder's [`DrawnOn`]. `None` when it has none.
pub(crate) fn snaps(world: &World, entity: Entity) -> Option<u32> {
    snaps_to(world, entity, DEPTH)?.ok()
}

fn snaps_to(world: &World, entity: Entity, depth: usize) -> Option<Result<u32, TooDeep>> {
    let (held, on) = holder(world, entity)?;
    if depth == 0 {
        return Some(Err(TooDeep));
    }
    let now = match snaps_to(world, on.on, depth - 1) {
        Some(Ok(now)) => now,
        Some(Err(TooDeep)) => return Some(Err(TooDeep)),
        None => own_snaps(world, on.on),
    };
    let own = below(world, entity, held).unwrap_or(on.had);
    Some(Ok(own.wrapping_add(on.later(now))))
}

/// The count of the nearest of `entity` and its ancestors below `held` that has one.
fn below(world: &World, entity: Entity, held: Entity) -> Option<u32> {
    let mut at = entity;
    for _ in 0..DRAWN_DEPTH {
        if at == held {
            return None;
        }
        let tracked = world.get::<WorldTransform>(at).is_some();
        if let Some(previous) = world.get::<PreviousTransform>(at).filter(|_| tracked) {
            return Some(previous.snaps);
        }
        if let Some(cuts) = world.get::<DrawnCuts>(at) {
            return Some(cuts.0);
        }
        at = world.get::<ChildOf>(at)?.0;
    }
    None
}
