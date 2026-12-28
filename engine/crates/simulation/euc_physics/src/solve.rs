//! The in-house solver (PHYS-10a): moves bodies one tick under gravity, forces and contacts. It knows nothing of
//! worlds, shapes or the backend. The caller has the bodies and says where they touch, and [`solve`] says
//! where they go and how hard they pushed on each other.
//!
//! **Soft step.** A tick is a few substeps. In each, velocities take in gravity and last substep's impulses,
//! one pass over the contacts corrects them with a soft push out of overlaps, positions move, and a few more
//! passes take the push's own speed away again. Many small steps of few passes converge far better than
//! one step of many, and a soft push never throws what it parts. Last in a substep, what bounces is given
//! its share of the energy back that its contacts took in it, and no more, however it turned.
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
//! **Order.** Contacts are solved by colour (`blocks.rs`), those with fixed bodies after the others so
//! that the ground has the last word. The same input gives the same bits, and nothing here uses a function
//! whose bits differ from machine to machine.

use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3};

mod blocks;
mod contact;
mod joint;
mod limit;
mod motion;
mod parts;
#[cfg(feature = "test-faults")]
pub mod probe;
mod push;
mod rest;
mod spin;
mod ties;
mod wide;

pub(crate) use contact::{Manifold, Point, Round};
pub(crate) use joint::{Held, Joint, Motor};
pub(crate) use limit::{FASTEST, WHIRL};
pub(crate) use motion::Body;
pub(crate) use rest::{spread, Kick, Rests};

use blocks::{Blocks, Brake};
use motion::{Motion, Speed};
use parts::Parts;
use spin::Spins;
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
    /// planks under a load trembles for ever. It brakes no harder than at 0.25 rad/s: a weight on a metre that swings slower loses
    /// 7% of its swing a second to it, and one on ten metres 0.7%. A larger swing on a metre loses about a twentieth of a radian
    /// in 7 s.
    pub joint_brake: f32,
    /// `passes` for bodies that joints hold. A contact on a limb does not know what the limb hangs on, and takes more of
    /// them.
    pub joint_passes: u32,
    /// How often at the most joints and contacts are gone over before the bodies are moved. A contact that stops a limb does
    /// not know what the limb hangs on, and would turn it past its limits: a calf that lands, by a quarter of a radian.
    pub pull_passes: u32,
    /// They are gone over again while the contacts change a body by more than this, in metres per second, or twice it in
    /// radians per second. What lies still is gone over once.
    pub pull_even: f32,
    /// The same as `joint_passes` where something that hangs together carries over so many times what it weighs. What a table hands on from its load to
    /// its legs comes there a little more with each pass, and with too few it rocks under the load for ever.
    pub laden: f32,
    pub laden_passes: u32,
    /// How much what a round body rolls on brakes it, as a share of its weight at its radius. A plausible middle value. Without it
    /// what rolls to and fro in a hollow never rests, nor does what it touches. Each manifold has its own, which is this where its
    /// materials have none.
    pub roll_brake: f32,
    /// How much a body or a stack that rocks from edge to edge is braked while it rises, as a share of what its weight turns it back by. It is
    /// there for sleep and not because real ones do.
    /// The knocks take little from a tall one: a slab five times as high as it is thick keeps nine tenths of its energy at each.
    pub rock_brake: f32,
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
            pull_passes: 8,
            pull_even: 0.2,
            laden: 3.0,
            laden_passes: 12,
            roll_brake: 0.01,
            rock_brake: 0.3,
            bounce_speed: 1.0,
            knock_speed: 0.6,
        }
    }
}

/// Working memory for [`solve`], one per thread.
#[derive(Default)]
pub(crate) struct Scratch {
    motions: Vec<Motion>,
    spins: Spins,
    speeds: Vec<Speed>,
    /// The speeds as a substep began, and with what forces and lasting contacts then brought.
    began: Vec<Speed>,
    brought: Vec<Speed>,
    /// The speeds as a pass began.
    before: Vec<Speed>,
    /// What is left of each body's speed where some are too fast.
    shares: Vec<f32>,
    blocks: Blocks,
    ties: Ties,
    parts: Parts,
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

/// How many bodies an island without joints has at the least to be solved by [`solve_large`].
pub(crate) const LARGE: usize = 1025;

/// As [`solve`] does, but cuts what must be one island without joints in parts that are solved side by side.
pub(crate) fn solve_large(
    settings: &Settings,
    dt: f32,
    bodies: &mut [Body],
    manifolds: &mut [Manifold],
    scratch: &mut Scratch,
    jobs: &JobSystem,
) {
    limit::slow(bodies, &[], &mut scratch.shares);
    let parts = &mut scratch.parts;
    parts.solve(settings, dt, bodies, manifolds, jobs);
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
        spins,
        speeds,
        began,
        brought,
        before,
        shares,
        blocks,
        ties,
        ..
    } = scratch;
    let h = dt / settings.substeps.max(1) as f32;
    limit::slow(bodies, joints, shares);
    ties.brace(joints, bodies, h);
    motions.clear();
    motions.extend(bodies.iter().map(Motion::new));
    // And one more, for the lanes that have no body.
    motions.push(Motion::new(&Body::default()));
    spins.begin(bodies, h);
    speeds.clear();
    speeds.extend(bodies.iter().map(Speed::from));
    speeds.push(Speed::NONE);
    ties.begin(joints, bodies, motions, h, settings.joint_brake);
    blocks.begin(manifolds, bodies, motions);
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
        hurry: 1.0 / h,
    };
    let hold = Grip {
        rate: 0.0,
        stop: HARD,
        ..pull
    };
    let passes = match joints.is_empty() {
        true => settings.passes,
        false if ties.is_laden(bodies, manifolds, settings.laden) => settings.laden_passes,
        false => settings.joint_passes,
    };
    let pull_passes = match joints.is_empty() || manifolds.is_empty() {
        true => 1,
        false => settings.pull_passes.max(1),
    };
    let brake = Brake::new(settings);
    for _ in 0..settings.substeps.max(1) {
        began.clone_from(speeds);
        for ((body, motion), speed) in bodies.iter().zip(motions.iter()).zip(speeds.iter_mut()) {
            motion.push(speed, body, settings.gravity, h);
        }
        ties.warm_start(speeds);
        ties.note();
        blocks.warm_start(speeds, motions, &brake);
        brought.clone_from(speeds);
        for pass in 1..=pull_passes {
            ties.pass(speeds, &pull, h);
            // Before what the bodies touch is given any of it.
            ties.calm(bodies, speeds);
            let may_go_on = pass < pull_passes;
            if may_go_on {
                before.clone_from(speeds);
            }
            blocks.push_out(speeds, soft, settings.push_speed, 1.0 / h);
            ties.calm(bodies, speeds);
            let is_off = |(a, b): (&Speed, &Speed)| a.is_off(b, settings.pull_even);
            if may_go_on && !before.iter().zip(&*speeds).any(is_off) {
                break;
            }
        }
        spins.go(speeds, motions, h);
        ties.look(joints, motions, speeds, h);
        blocks.look(motions);
        for pass in 1..=passes {
            let may_end = !joints.is_empty() && !ties.has_loops() && pass < passes;
            if may_end {
                before.clone_from(speeds);
            }
            ties.pass(speeds, &hold, h);
            ties.calm(bodies, speeds);
            blocks.hold(speeds, 1.0 / h);
            // Alone in its island, so no other island's end waits for it.
            if may_end && !before.iter().zip(&*speeds).any(|(a, b)| a.differs(b)) {
                break;
            }
        }
        ties.calm(bodies, speeds);
        blocks.tally(settings.knock_speed, began, brought);
        ties.tally();
        blocks.bounce(speeds, settings.bounce_speed);
    }
    blocks.store(manifolds);
    ties.store(joints);
    spins.store(speeds, bodies);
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
