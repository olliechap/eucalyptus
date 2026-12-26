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
//! **Joints** go before the contacts in every pass, so that what a chain pulls does not leave a body in the ground.
//! They are pulled together as softly, but stiffer.
//!
//! **Order.** Contacts are solved in the order they are given, those with fixed bodies after the others so
//! that the ground has the last word. The same input gives the same bits, and nothing here uses a function
//! whose bits differ from machine to machine.

use euc_math::{Quat, Vec3};

mod contact;
mod joint;
mod motion;
#[cfg(feature = "test-faults")]
pub mod probe;
mod rest;
mod ties;

pub(crate) use contact::{Manifold, Point, Round};
pub(crate) use joint::{Held, Joint, Motor};
pub(crate) use motion::Body;
pub(crate) use rest::{spread, Kick, Rests};

use contact::Row;
use motion::{Motion, Speed};
use ties::{Grip, Ties};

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
    /// How stiffly joints are pulled together and back inside their limits, in hertz, and how much of that is damped
    /// away. A joint does not sag, but its limits do, as by `sag`.
    pub joint_stiffness: f32,
    pub joint_damping: f32,
    pub stop_sag: f32,
    /// How much a limit that is pressed keeps the bodies from turning about each other, as a share of how hard.
    pub stop_friction: f32,
    /// How much a joint's load brakes the turning it leaves free, in seconds. A body that hangs from it askew is turned
    /// back by so much a radian, and a turn of so much a second is braked by that much times this. Without it a rope of
    /// planks under a load trembles for ever. A weight on a metre loses 7% of its swing a second to it, and one on ten
    /// metres 0.7%.
    pub joint_brake: f32,
    /// `passes` for bodies that joints hold. A contact on a limb does not know what the limb hangs on, and takes more of
    /// them.
    pub joint_passes: u32,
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
            joint_stiffness: 60.0,
            joint_damping: 2.0,
            stop_sag: 0.1,
            stop_friction: 0.5,
            joint_brake: 0.015,
            joint_passes: 4,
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
    ties: Ties,
}

/// A spring's share of a correction: how fast it wants out for each metre of overlap, how much of the full
/// impulse it takes, and how much of what it has pushed so far it gives back.
#[derive(Clone, Copy)]
struct Soft {
    rate: f32,
    mass: f32,
    give: f32,
}

/// No spring: only what stops the bodies.
const HARD: Soft = Soft {
    rate: 0.0,
    mass: 1.0,
    give: 0.0,
};

impl Soft {
    fn new(stiffness: f32, damping: f32, sag: f32, h: f32) -> Soft {
        let omega = std::f32::consts::TAU * stiffness;
        let a = 2.0 * damping + h * omega;
        let b = h * omega * a;
        let c = 1.0 / (1.0 + b);
        Soft {
            rate: omega / a,
            mass: b * c,
            give: c * sag,
        }
    }
}

/// Moves `bodies` by `dt` seconds. `manifolds` are where they touch, or may within the tick, and `joints` what
/// holds them together. Each takes last tick's impulses in and gives this one's out.
pub(crate) fn solve(
    settings: &Settings,
    dt: f32,
    bodies: &mut [Body],
    manifolds: &mut [Manifold],
    joints: &mut [Joint],
    scratch: &mut Scratch,
) {
    let Scratch {
        motions,
        speeds,
        began,
        brought,
        rows,
        ties,
    } = scratch;
    let h = dt / settings.substeps.max(1) as f32;
    ties.brace(joints, bodies, h);
    motions.clear();
    motions.extend(bodies.iter().map(Motion::new));
    speeds.clear();
    speeds.extend(bodies.iter().map(|b| Speed {
        linear: b.linear,
        angular: b.angular,
    }));
    ties.begin(joints, bodies, motions, h, settings.joint_brake);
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
    let soft = Soft::new(settings.stiffness, settings.damping, settings.sag, h);
    let taut = Soft::new(
        settings.joint_stiffness,
        settings.joint_damping,
        settings.stop_sag,
        h,
    );
    let pull = Grip {
        rate: taut.rate,
        stop: taut,
        push_speed: settings.push_speed,
        friction: settings.stop_friction,
    };
    let hold = Grip {
        rate: 0.0,
        stop: HARD,
        ..pull
    };
    let passes = match joints.is_empty() {
        true => settings.passes,
        false => settings.joint_passes,
    };
    for _ in 0..settings.substeps.max(1) {
        began.clone_from(speeds);
        for ((body, motion), speed) in bodies.iter().zip(motions.iter()).zip(speeds.iter_mut()) {
            motion.push(speed, body, settings.gravity, h);
        }
        ties.warm_start(speeds);
        ties.note();
        for row in rows.iter() {
            row.warm_start(speeds);
        }
        brought.clone_from(speeds);
        ties.pass(speeds, &pull, h);
        for row in rows.iter_mut() {
            row.push_out(speeds, soft, settings.push_speed, 1.0 / h);
        }
        ties.calm(bodies, speeds);
        for ((body, motion), speed) in bodies.iter().zip(motions.iter_mut()).zip(speeds.iter_mut())
        {
            motion.go(speed, body, h);
        }
        ties.look(joints, motions);
        for row in rows.iter_mut() {
            row.look(motions);
        }
        for _ in 0..passes {
            ties.pass(speeds, &hold, h);
            for row in rows.iter_mut() {
                row.hold(speeds, 1.0 / h);
            }
        }
        ties.calm(bodies, speeds);
        for row in rows.iter_mut() {
            row.tally(settings.knock_speed, began, brought);
        }
        ties.tally();
    }
    for row in rows.iter_mut() {
        row.bounce(speeds, settings.bounce_speed);
    }
    for row in rows.iter() {
        row.store(&mut manifolds[row.manifold]);
    }
    ties.store(joints);
    for ((body, motion), speed) in bodies.iter_mut().zip(motions.iter()).zip(speeds.iter()) {
        motion.store(speed, body);
    }
    ties.release(bodies);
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
