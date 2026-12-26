//! The in-house solver (PHYS-10a): moves bodies one tick under gravity, forces and contacts. It knows nothing of
//! worlds, shapes or the backend. The caller has the bodies and says where they touch, and [`solve`] says
//! where they go and how hard they pushed on each other.
//!
//! **Soft step.** A tick is a few substeps. In each, velocities take in gravity and last substep's impulses,
//! one pass over the contacts corrects them with a soft push out of overlaps, positions move, and a few more
//! passes take the push's own speed away again. Many small steps of few passes converge far better than
//! one step of many, and a soft push never throws what it parts. After the last substep, what bounces
//! is given its speed back.
//!
//! **Gaps** are worked out again each substep from how the bodies have moved since the contacts were found.
//! Bodies that are apart may close the gap within a substep and no more, so a contact found ahead of a fast
//! body stops it there and is no wall before.
//!
//! **Friction** is one push for a whole patch, at the middle of where its points were pressed last, held
//! to the cone, and a twist about the normal. Three rows whatever the number of points.
//!
//! **Order.** Contacts are solved in the order they are given, those with fixed bodies after the others so
//! that the ground has the last word. The same input gives the same bits, and nothing here uses a function
//! whose bits differ from machine to machine.

use euc_math::{Quat, Vec3};

mod contact;
mod motion;
#[cfg(feature = "test-faults")]
pub mod probe;
mod rest;

pub(crate) use contact::{Manifold, Point, Round};
pub(crate) use motion::Body;
pub(crate) use rest::{spread, Kick, Rests};

use contact::Row;
use motion::{Motion, Speed};

/// How the solver works, the same for every body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    /// Metres per second squared.
    pub gravity: Vec3,
    /// At least 1.
    pub substeps: u32,
    /// How often each substep's velocities are put right after the bodies have moved. One is not enough for
    /// bodies in several pieces: what is left of the push out of overlaps keeps a stack of them rocking.
    pub passes: u32,
    /// How stiffly overlaps are pushed out, in hertz.
    pub stiffness: f32,
    /// How much of that push is damped away: 1 is a spring that just does not swing.
    pub damping: f32,
    /// How much of a spring's sag under a lasting load is left, from 0 to 1. A true spring's weight of bodies on it
    /// presses a tower into itself until it buckles, and none at all lets a tower sway.
    pub sag: f32,
    /// Overlaps are pushed out no faster than this, in metres per second.
    pub push_speed: f32,
    /// What meets slower than this does not bounce, in metres per second.
    pub bounce_speed: f32,
    /// What meets faster than this is a knock, in metres per second, whose push is over with it and not expected
    /// again.
    pub knock_speed: f32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            substeps: 6,
            passes: 2,
            stiffness: 15.0,
            damping: 20.0,
            sag: 0.03,
            push_speed: 3.0,
            bounce_speed: 1.0,
            knock_speed: 0.6,
        }
    }
}

/// Working memory for [`solve`], one per thread.
#[derive(Default)]
pub(crate) struct Scratch {
    motions: Vec<Motion>,
    speeds: Vec<Speed>,
    /// The speeds as a substep began, and with what forces and lasting contacts then brought.
    began: Vec<Speed>,
    brought: Vec<Speed>,
    rows: Vec<Row>,
}

/// A spring's share of a correction: how fast it wants out for each metre of overlap, how much of the full
/// impulse it takes, and how much of what it has pushed so far it gives back.
#[derive(Clone, Copy)]
struct Soft {
    rate: f32,
    mass: f32,
    give: f32,
}

impl Soft {
    fn new(settings: &Settings, h: f32) -> Soft {
        let omega = std::f32::consts::TAU * settings.stiffness;
        let a = 2.0 * settings.damping + h * omega;
        let b = h * omega * a;
        let c = 1.0 / (1.0 + b);
        Soft {
            rate: omega / a,
            mass: b * c,
            give: c * settings.sag,
        }
    }
}

/// Moves `bodies` by `dt` seconds. `manifolds` are where they touch, or may within the tick. Each takes
/// last tick's impulses in and gives this one's out.
pub(crate) fn solve(
    settings: &Settings,
    dt: f32,
    bodies: &mut [Body],
    manifolds: &mut [Manifold],
    scratch: &mut Scratch,
) {
    let Scratch {
        motions,
        speeds,
        began,
        brought,
        rows,
    } = scratch;
    let h = dt / settings.substeps.max(1) as f32;
    motions.clear();
    motions.extend(bodies.iter().map(Motion::new));
    speeds.clear();
    speeds.extend(bodies.iter().map(|b| Speed {
        linear: b.linear,
        angular: b.angular,
    }));
    // Those between moving bodies, then those with a fixed one.
    rows.clear();
    for with_fixed in [false, true] {
        for (i, manifold) in manifolds.iter().enumerate() {
            let is_fixed = manifold.bodies.map(|b| bodies[b as usize].is_fixed());
            if manifold.count > 0 && is_fixed != [true; 2] && is_fixed.contains(&true) == with_fixed
            {
                rows.push(Row::new(i, manifold, bodies, motions));
            }
        }
    }
    let soft = Soft::new(settings, h);
    for _ in 0..settings.substeps.max(1) {
        began.clone_from(speeds);
        for ((body, motion), speed) in bodies.iter().zip(motions.iter()).zip(speeds.iter_mut()) {
            motion.push(speed, body, settings.gravity, h);
        }
        for row in rows.iter() {
            row.warm_start(speeds);
        }
        brought.clone_from(speeds);
        for row in rows.iter_mut() {
            row.push_out(speeds, soft, settings.push_speed, 1.0 / h);
        }
        for ((body, motion), speed) in bodies.iter().zip(motions.iter_mut()).zip(speeds.iter_mut())
        {
            motion.go(speed, body, h);
        }
        for row in rows.iter_mut() {
            row.look(motions);
        }
        for _ in 0..settings.passes {
            for row in rows.iter_mut() {
                row.hold(speeds, 1.0 / h);
            }
        }
        for row in rows.iter_mut() {
            row.tally(settings.knock_speed, began, brought);
        }
    }
    for row in rows.iter_mut() {
        row.bounce(speeds, settings.bounce_speed);
    }
    for row in rows.iter() {
        row.store(&mut manifolds[row.manifold]);
    }
    for ((body, motion), speed) in bodies.iter_mut().zip(motions.iter()).zip(speeds.iter()) {
        motion.store(speed, body);
    }
}

/// 1 over `x`, or 0 for nothing and for what is so small that it would be infinite.
fn inverse(x: f32) -> f32 {
    if x >= f32::MIN_POSITIVE {
        1.0 / x
    } else {
        0.0
    }
}

/// `v` turned by a unit `q`.
fn turned(q: Quat, v: Vec3) -> Vec3 {
    q.rotate(v)
}

/// Axis by axis.
fn each(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

#[cfg(test)]
mod tests;
