//! Free movement seen from above, for 2D games, in world metres (x right, y down): a [`Walker`]
//! that accelerates, brakes, slows on slow ground and faces one of eight directions ([`Dir8`]);
//! an [`ArcadeCar`] whose heading is apart from its velocity, so it drifts; a
//! [`FollowCamera2d`] with a dead zone that hands the canvas a pixel-snapped origin; and a
//! [`GridPathFollower`] that walks the navigation module's smoothed grid paths and slides off
//! what blocks it. Bodies move through any [`TopDownWorld`]: the tilemap's
//! [`CollisionWorld`](euc_tilemap::CollisionWorld) is one, and a game that collides another way
//! implements the trait for its own world. A game with several places (areas and rooms) keeps
//! each apart in a [`Places`], which times the move between them (GAME-58).
//!
//! Unlike `euc_gameplay_grid`, which steps a pawn one cell at a time, movement here is free, in
//! metres. Everything but the camera steps on the fixed tick and is deterministic: trig goes
//! through `euc_math::det`, and [`Dir8`] comes from comparisons, not `atan2`. The camera is
//! cosmetic and runs on the frame clock. This is genre code, so it lives beside the gameplay
//! framework rather than in it (RFC-002). Game rules stay out: speeds, grip and camera tuning
//! are the game's data, passed in parameter structs.

#![forbid(unsafe_code)]

mod camera;
mod car;
mod dir8;
mod follower;
mod perception;
mod places;
mod walker;
mod world;

#[cfg(test)]
mod tests;

pub use camera::{world_to_px, FollowCamera2d};
pub use car::{ArcadeCar, CarInput, CarParams};
pub use dir8::Dir8;
/// The shared stamina meter (GAME-51): the same type `euc_gameplay`'s 3D sprint uses.
pub use euc_gameplay_stamina::{Stamina, StaminaParams};
pub use follower::{FollowStatus, GridPathFollower};
pub use perception::{heard_by, Awareness, Perception, PerceptionParams, SoundEvent, TopDownSight};
pub use places::{Arrival, ExitZone, PlaceChange, PlaceId, Places};
pub use walker::{Walker, WalkerParams};
pub use world::{TopDownGrid, TopDownWorld};
// The types a `TopDownWorld` implementation names, so a game needs no direct dependency on the
// tilemap or navigation crates to write one.
pub use euc_nav::GridCell;
pub use euc_tilemap::Moved;

use euc_math::Vec2;

/// The smallest radius a body moves with; a radius below it, or not finite, is clamped to it.
const MIN_RADIUS: f32 = 1e-3;
/// The longest piece of one move handed to `move_circle`, in radii (its own limit is 32).
const PIECE_RADII: f32 = 16.0;

/// True for a step length that moves anything: positive and finite.
fn valid_dt(dt: f32) -> bool {
    dt > 0.0 && dt.is_finite()
}

/// A speed, rate or grip: negative or not finite counts as 0.
fn rate(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

/// A value that is not finite counts as 0.
fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// A vector that is not finite counts as zero.
fn clean(v: Vec2) -> Vec2 {
    if v.x.is_finite() && v.y.is_finite() {
        v
    } else {
        Vec2::ZERO
    }
}

/// `v` shortened to at most `max`.
fn clamp_length(v: Vec2, max: f32) -> Vec2 {
    let len = v.length();
    if len > max && len > 0.0 {
        v * (max / len)
    } else {
        v
    }
}

/// `current` moved toward `target` by at most `step`, never past it.
fn move_toward(current: Vec2, target: Vec2, step: f32) -> Vec2 {
    let delta = target - current;
    let len = delta.length();
    if len <= step || len <= 0.0 {
        target
    } else {
        current + delta * (step / len)
    }
}

/// `v` with the part pointing into a contact (against `normal`) removed.
fn remove_into(v: Vec2, normal: Vec2) -> Vec2 {
    let into = v.dot(normal);
    if into < 0.0 {
        v - normal * into
    } else {
        v
    }
}

fn body_radius(radius: f32) -> f32 {
    debug_assert!(
        radius > 0.0,
        "a body's radius must be positive, not {radius}"
    );
    if radius.is_finite() && radius > MIN_RADIUS {
        radius
    } else {
        MIN_RADIUS
    }
}

/// `move_circle` in pieces of at most [`PIECE_RADII`] radii, so no step trips its debug
/// assertion; `blocked` and the last normal are joined across the pieces.
fn move_body(world: &(impl TopDownWorld + ?Sized), pos: Vec2, radius: f32, delta: Vec2) -> Moved {
    let piece = PIECE_RADII * radius;
    let pieces = (delta.length() / piece).ceil().clamp(1.0, 1024.0);
    let part = delta * (1.0 / pieces);
    let mut moved = Moved {
        pos,
        blocked: false,
        normal: None,
    };
    for _ in 0..pieces as u32 {
        let step = world.move_circle(moved.pos, radius, part);
        moved.pos = step.pos;
        moved.blocked |= step.blocked;
        if step.normal.is_some() {
            moved.normal = step.normal;
        }
    }
    moved
}

/// A move that went nowhere, for a step with nothing to do.
fn stay(pos: Vec2) -> Moved {
    Moved {
        pos,
        blocked: false,
        normal: None,
    }
}
