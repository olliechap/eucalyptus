//! What holds two bodies together, as the caller has it and as it is solved.
//!
//! **Locks** are the ways the bodies may not move against each other at all: up to three along the first frame's axes
//! and three about them. **Motors** are damped springs about the axes that are free, worked out implicitly, so that no
//! stiffness makes one swing up. The locks and motors of every joint of a tree are solved together, exactly
//! ([`Ties`]). **Stops** hold a way that is free only so far: they push one way, like a contact, and let the bodies come
//! as far as the stop within a substep and no farther. A limb that leans on its stops is rubbed by them, or it would rock
//! on them as on ice, and a heap of bodies with limbs would never rest.
//!
//! What is off is worked out again each substep from how the bodies have moved, and so are the pushes: the parts of a
//! joint turn far more in a tick than those of a contact.

use euc_math::{det, Quat, Vec3};

use super::motion::{Body, Motion, Sym};
use super::push::{Push, Wrench};
use super::ties::Grip;
use super::wide::F;
use super::{inverse, turned};

/// The ways one body moves against another: along the first frame's axes, then about them.
pub(crate) const WAYS: usize = 6;

/// How often the stops of one joint are gone over in a pass. They push along ways that are not square to each other.
const ROUNDS: usize = 5;

/// A damped spring along or about one axis, or without stiffness a motor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Motor {
    /// Where it rests: how far along, or twice the arc sine of the axis' part of the turn between the frames, the short
    /// way round.
    pub target: f32,
    /// How fast its damper wants the second body to go.
    pub speed: f32,
    /// In newtons per metre or newton metres per radian.
    pub stiffness: f32,
    /// The same per metre or radian per second.
    pub damping: f32,
    /// The most it pushes, in newtons or newton metres.
    pub most: f32,
}

/// What a joint pushed in each of its ways, in newton seconds a substep.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Held {
    pub locks: [f32; WAYS],
    /// Forward at the low end and back at the high one.
    pub stops: [f32; WAYS],
    pub motors: [f32; WAYS],
    /// The friction of the stops on the second body, about the region's axes.
    pub drag: Vec3,
    /// The same of what it carries, which brakes every turn the joint leaves free.
    pub brake: Vec3,
}

impl Held {
    /// For substeps `by` times as long.
    pub fn scale(&mut self, by: f32) {
        self.locks.iter_mut().for_each(|x| *x *= by);
        self.stops.iter_mut().for_each(|x| *x *= by);
        self.motors.iter_mut().for_each(|x| *x *= by);
        self.drag *= by;
        self.brake *= by;
    }
}

/// Two bodies held together.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Joint {
    /// Which of the bodies.
    pub bodies: [u32; 2],
    /// Where each body has the joint, from its centre, and how its frame lies, both as the tick begins and as seen from
    /// outside.
    pub arms: [Vec3; 2],
    pub frames: [Quat; 2],
    /// The ways that are shut.
    pub locked: [bool; WAYS],
    /// How far the others go, in metres and in radians: twice the arc tangent of an axis' part of the turn over its
    /// `w`.
    pub stops: [Option<[f32; 2]>; WAYS],
    /// How far apart the two places may be, whichever way.
    pub rope: Option<f32>,
    /// The springs past the stops: how often a second what hangs on them swings, and how damped. None where the stop is hard.
    pub springs: [Option<[f32; 2]>; WAYS],
    pub motors: [Option<Motor>; WAYS],
    /// Last tick's in and this one's out.
    pub held: Held,
    /// All that it pushed and turned the second body this tick, in newton seconds and newton metre seconds. Out only.
    pub total: [Vec3; 2],
}

impl Joint {
    /// Whether the two bodies may move apart some way, as on a rope or a slider. The arm of its pushes, and which way a rope
    /// lies, change then though neither body turns.
    pub fn may_part(&self) -> bool {
        self.locked[..3] != [true; 3]
    }

    /// How easily the two bodies go apart in each way, from how easily each of them moves and turns. Where they are held at a
    /// point, what lies out on an arm is moved as they turn, and counts: as it does with the two frames in line, so that it
    /// does not change as they swing.
    pub fn lightness(&self, of: [[f32; 2]; 2]) -> [f32; WAYS] {
        let [[move_a, turn_a], [move_b, turn_b]] = of;
        let [moves, turns] = [move_a + move_b, turn_a + turn_b];
        let mut light = [moves, moves, moves, turns, turns, turns];
        let is_held = self.locked[..3] == [true; 3];
        if !is_held || self.springs[3..].iter().all(Option::is_none) {
            return light;
        }
        let [a, b] = [0, 1].map(|i| turned(self.frames[i].inverse(), self.arms[i]));
        // What a unit push in each way does in every other, of which those that are shut are then taken out.
        let slips = a * turn_a + b * turn_b;
        let gives = moves + a.dot(a) * turn_a + b.dot(b) * turn_b;
        let mut does = [[0.0f32; WAYS]; WAYS];
        for i in 0..3 {
            let (along, across) = (axis(i), slips.cross(axis(i)));
            for j in 0..3 {
                let on = axis(j);
                does[i][j] = gives * along.dot(on)
                    - a.dot(along) * a.dot(on) * turn_a
                    - b.dot(along) * b.dot(on) * turn_b;
                does[3 + j][i] = across.dot(on);
                does[i][3 + j] = across.dot(on);
            }
            does[3 + i][3 + i] = turns;
        }
        for shut in (0..WAYS).filter(|way| self.locked[*way]) {
            let row = does[shut];
            let by = inverse(row[shut]);
            for other in &mut does {
                let less = other[shut] * by;
                for (x, of) in other.iter_mut().zip(row) {
                    *x -= less * of;
                }
            }
        }
        for way in 3..WAYS {
            light[way] = does[way][way].max(0.0);
        }
        light
    }
}

/// A way that is shut, or that a spring turns.
#[derive(Clone, Copy, Default)]
pub(super) struct Lock {
    way: usize,
    pub push: Push,
    /// How far the bodies are off: now, and for a spring as the substep began.
    pub off: f32,
    began: f32,
    /// No farther off than this it is left so.
    near: f32,
    /// How fast it lets them go on for each unit that it pushes. 0 for one that is shut.
    pub slack: f32,
    /// How fast a spring wants them to go for each unit that it is off.
    pull: f32,
    /// How fast its damper has them go when nothing else does, and for each unit of what it wants.
    speed: f32,
    heed: f32,
    /// The most a spring pushes in a substep.
    most: f32,
    pub is_spring: bool,
    /// Whether it is a spring that pushes all it can.
    pub is_spent: bool,
    pub impulse: f32,
    /// Which of the joint's stops it stands in for, and which way that one pushes: 1 at its low end, -1 at the high one, 0 for a
    /// lock or a spring.
    stop: usize,
    pub forward: f32,
}

/// The slack of a spring that is spent, for each unit of its own ease: it pushes no more and no less.
const SPENT: f32 = 1e6;

impl Lock {
    /// How much too fast the bodies may go, by itself and for each unit that it pushes, when what is off is to be mended as
    /// `grip` has it.
    pub fn asks(&self, grip: &Grip) -> (f32, f32) {
        match self.is_spring {
            true if self.is_spent => (0.0, 0.0),
            true => (self.pull * self.began - self.speed, self.slack),
            // A stop is come up to within the substep, and no farther.
            false if self.off * self.forward > 0.0 => (self.off * grip.hurry, self.slack),
            false => {
                let off = self.off - self.off.clamp(-self.near, self.near);
                let mend = (grip.rate * off).clamp(-grip.push_speed, grip.push_speed);
                (mend, self.slack)
            }
        }
    }

    /// How it gives way in the solve.
    pub fn gives(&self) -> f32 {
        match self.is_spent {
            true => self.push.ease() * SPENT,
            false => self.slack,
        }
    }
}

/// The spring past an end: how fast it wants the bodies back for each unit that they are past it, and how fast it lets them go on
/// for each unit that it pushes. As stiff as the bodies' masses alone ask for, and so the same however they lie: one that grew
/// stiffer as they turn would throw back more than came.
#[derive(Clone, Copy)]
struct Bend {
    rate: f32,
    slack: f32,
}

impl Bend {
    /// `light` is how easily the two bodies are moved apart.
    fn new(swing: f32, damping: f32, light: f32, h: f32) -> Bend {
        let omega = std::f32::consts::TAU * swing;
        let a = 2.0 * damping + h * omega;
        Bend {
            rate: omega / a,
            slack: light * inverse(h * omega * a),
        }
    }
}

/// A way that is free between two ends.
#[derive(Clone, Copy, Default)]
pub(super) struct Stop {
    way: usize,
    pub push: Push,
    /// How fast a unit of each stop of the joint makes the bodies go in this way, held by the locks. Its own is a
    /// hundredth of the bodies' ease at the least, also where they have shut it.
    pub with: [f32; WAYS],
    /// How far each end is, negative beyond it.
    gaps: [f32; 2],
    /// The same as the substep began.
    began: [f32; 2],
    /// Its spring, past the end and on the way there. None where it is hard.
    spring: Option<[Bend; 2]>,
    /// Forward at the low end and back at the high one.
    impulse: f32,
    /// Whether a lock stands in for it.
    is_in: bool,
}

impl Stop {
    /// How far each end is, for what pushes there. A spring goes by where the substep began.
    fn ends(&self) -> [f32; 2] {
        match self.spring {
            Some(_) => self.began,
            None => self.gaps,
        }
    }
}

/// A joint while a tick is solved.
#[derive(Default)]
pub(super) struct Row {
    /// Which it is.
    joint: usize,
    pub bodies: [usize; 2],
    /// From the first body's place to the second's, as the tick began.
    apart: Vec3,
    /// The locks and springs, then the stops that are pressed.
    locks: [Lock; 2 * WAYS],
    lock_count: usize,
    stops: [Stop; WAYS],
    stop_count: usize,
    total: [Vec3; 2],
    /// Friction on the second body where every turn is free but for the stops, and a mass no greater than that about any
    /// axis. 0 for other joints.
    drag: Vec3,
    drag_mass: f32,
    /// What the load on the joint has pushed against turning, and how much it does for each radian per second.
    brake: Vec3,
    brake_rate: f32,
    /// The two directions that it acts about: those square to the load.
    brake_axes: [Vec3; 2],
    /// How easily the two bodies turn, and what of a turning it takes for that and its rate.
    brake_ease: f32,
    brake_mass: f32,
    /// Each body's inverse inertia.
    turns: [Sym; 2],
    /// Whether any of its springs has a most that it pushes.
    pub is_limited: bool,
}

/// How far off a joint is left as it is, in metres and radians. Where the bodies are is rounded by up to a tenth of this near
/// the origin. Pulled together for that too, a chain or a deck that is drawn nearly straight would never lie still: what is
/// off along it by so little moves it a hundred times as far across.
const NEAR: f32 = 1e-5;
/// A most that a spring pushes in a substep that is none.
const BOUNDLESS: f32 = 1e30;
/// The turning, in radians per second, past which a load brakes no harder. Slow trembling is braked in full. A swing is
/// faster, and loses a little each time, as in a dry bearing: without this a weight on a metre is still in half a minute.
const BRAKED_TURN: f32 = 0.25;

/// `angle` less the whole turns that bring it nearest to 0.
fn wrapped(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    match angle {
        a if a > PI => a - TAU,
        a if a < -PI => a + TAU,
        a => a,
    }
}

fn axis(i: usize) -> Vec3 {
    [Vec3::X, Vec3::Y, Vec3::Z][i]
}

fn part(v: Vec3, i: usize) -> f32 {
    [v.x, v.y, v.z][i]
}

/// How the second frame has turned from the first, in the first, the short way round: its vector part and its `w`.
fn between(frames: [Quat; 2]) -> (Vec3, f32) {
    let q = frames[0].inverse() * frames[1];
    let v = Vec3::new(q.x, q.y, q.z);
    match q.w < 0.0 {
        true => (v * -1.0, -q.w),
        false => (v, q.w),
    }
}

/// The turning that changes twice the part of the turn `(v, w)` about axis `i` the most, and by its own size, in the first
/// frame.
fn change(v: Vec3, w: f32, i: usize) -> Vec3 {
    axis(i) * w + v.cross(axis(i))
}

/// The angle about axis `i`, and the same for it.
fn angle(v: Vec3, w: f32, i: usize) -> (f32, Vec3) {
    let p = part(v, i);
    // Of the change of `p / w`, over 1 and its square.
    let by = change(v, w, i) * w + v * p;
    (2.0 * det::atan2(p, w), by * inverse(w * w + p * p))
}

/// How far the second frame's axis `i`, which points along `to` in the first, leans about axis `j`, and the turning that changes
/// that. The same whichever way the frame has turned about its axis `i`.
fn tilt(to: Vec3, i: usize, j: usize) -> (f32, Vec3) {
    let (straight, aside) = (axis(i), axis(j).cross(axis(i)));
    let (a, b) = (aside.dot(to), 1.0 + straight.dot(to));
    let by = to.cross(aside) * b - to.cross(straight) * a;
    (2.0 * det::atan2(a, b), by * (2.0 * inverse(a * a + b * b)))
}

impl Row {
    /// Takes in a joint, which is the `i`th, in the place of whatever was here.
    pub fn take(
        &mut self,
        (i, joint): (usize, &Joint),
        bodies: &[Body],
        motions: &[Motion],
        h: f32,
        brake: f32,
        light: [f32; WAYS],
    ) {
        let index = joint.bodies.map(|b| b as usize);
        let centres = index.map(|b| bodies[b].centre);
        self.joint = i;
        self.bodies = index;
        self.apart = (centres[1] - centres[0]) + (joint.arms[1] - joint.arms[0]);
        (self.lock_count, self.stop_count) = (0, 0);
        self.total = [Vec3::ZERO; 2];
        (self.drag, self.drag_mass) = (joint.held.drag, 0.0);
        (self.brake, self.brake_rate) = (joint.held.brake, 0.0);
        self.brake_axes = [Vec3::ZERO; 2];
        self.is_limited = false;
        // Far out the bodies' places are rounded by more, but not how they lie.
        let far = centres.map(|c| c.x.abs().max(c.y.abs()).max(c.z.abs()));
        let astray = NEAR.max((far[0] + far[1]) * f32::EPSILON);
        // The turning ones first: what is left of a push at the end of an arm once those have had theirs is all of its
        // own, and none of it is lost to rounding.
        for way in [3, 4, 5, 0, 1, 2] {
            let spring = joint.motors[way].filter(|_| !joint.locked[way]);
            if !joint.locked[way] && spring.is_none() {
                continue;
            }
            // What a spring pushes for a substep, from where and as fast as the bodies are at its end.
            let slack = spring.map_or(0.0, |s| inverse(h * (h * s.stiffness + s.damping)));
            let most = spring.map_or(f32::INFINITY, |s| s.most * h);
            let impulse = match spring {
                Some(_) => joint.held.motors[way].clamp(-most, most),
                None => joint.held.locks[way],
            };
            self.locks[self.lock_count] = Lock {
                way,
                slack,
                pull: spring.map_or(0.0, |s| h * s.stiffness * slack),
                heed: spring.map_or(0.0, |s| h * s.damping * slack),
                most,
                near: if way < 3 { astray } else { NEAR },
                is_spring: spring.is_some(),
                is_spent: impulse.abs() >= most,
                impulse,
                ..Lock::default()
            };
            self.is_limited |= most < BOUNDLESS;
            self.lock_count += 1;
        }
        let is_stop = |way: &usize| match way {
            0 if joint.rope.is_some() => true,
            _ => joint.stops[*way].is_some() && !joint.locked[*way],
        };
        for way in (0..WAYS).filter(is_stop) {
            self.stops[self.stop_count] = Stop {
                way,
                spring: joint.springs[way].map(|[swing, damping]| {
                    // On the way there it is not damped yet, and pushes only for how far it will be past it.
                    [damping, 0.0].map(|d| Bend::new(swing, d, light[way], h))
                }),
                impulse: joint.held.stops[way],
                ..Stop::default()
            };
            self.stop_count += 1;
        }
        // A joint that is driven round has what its drive says and no more.
        let is_driven = joint.motors[3..].iter().any(Option::is_some);
        if joint.locked[3..] != [true; 3] && !is_driven {
            let [x, y, z, ..] = joint.held.locks;
            let push = turned(joint.frames[0], Vec3::new(x, y, z));
            // Turning about the line that it hangs along moves no load.
            let line = push.normalize_or_zero();
            let aside = match line.x.abs() < 0.6 {
                true => Vec3::X,
                false => Vec3::Y,
            };
            let u = line.cross(aside).normalize_or_zero();
            let v = line.cross(u);
            self.brake_axes = [u, v];
            // How hard it pulls each body that can move straight, for each radian that one hangs askew.
            for (side, forward) in [(0, -1.0), (1, 1.0)] {
                if !bodies[index[side]].is_fixed() {
                    // Less what its own going round takes, which is no load.
                    let light = motions[index[side]].inverse_mass;
                    let mass = inverse(light.x.max(light.y).max(light.z));
                    let turning = bodies[index[1]].angular - bodies[index[0]].angular;
                    let own = mass * h * {
                        let c = turning.cross(joint.arms[side]);
                        c.dot(c)
                    };
                    let pull = joint.arms[side].dot(push) * forward;
                    self.brake_rate += brake * (pull - own).max(0.0);
                }
            }
        }
        self.look(joint, motions);
    }

    /// Has the stops that are pressed solved with the locks, as long as there is `room`. Returns how many came in.
    pub fn press(&mut self, room: usize) -> usize {
        let mut count = 0;
        for i in 0..self.stop_count {
            let stop = &mut self.stops[i];
            if stop.is_in || stop.impulse == 0.0 || stop.spring.is_some() || count == room {
                continue;
            }
            stop.is_in = true;
            let forward = stop.impulse.signum();
            let gap = stop.gaps[usize::from(forward < 0.0)];
            self.locks[self.lock_count] = Lock {
                way: stop.way,
                push: stop.push,
                off: gap * forward,
                near: NEAR,
                impulse: std::mem::take(&mut stop.impulse),
                stop: i,
                forward,
                ..Lock::default()
            };
            self.lock_count += 1;
            count += 1;
        }
        count
    }

    /// Lets go of the stops that would pull. Returns how many.
    pub fn let_go(&mut self, speeds: &mut [Wrench]) -> usize {
        if !self.locks().iter().any(|l| l.impulse * l.forward < 0.0) {
            return 0;
        }
        let mut two = self.bodies.map(|b| speeds[b]);
        let before = self.lock_count;
        let mut kept = 0;
        for i in 0..before {
            let lock = self.locks[i];
            if lock.impulse * lock.forward < 0.0 {
                lock.push.give(&mut two, -lock.impulse);
                self.stops[lock.stop].is_in = false;
            } else {
                self.locks[kept] = lock;
                kept += 1;
            }
        }
        self.lock_count = kept;
        self.put(speeds, two);
        before - kept
    }

    /// Works out what is off, and what pushes do, from where the bodies are.
    pub fn look(&mut self, joint: &Joint, motions: &[Motion]) {
        let moving = self.bodies.map(|b| &motions[b]);
        let [a, b] = moving;
        let (arms, apart) = self.reach(joint, moving);
        self.turns = moving.map(|m| m.inverse_inertia);
        let ease = self.turns.iter().map(Sym::trace).sum();
        self.brake_ease = ease;
        self.brake_mass = inverse(ease + inverse(self.brake_rate));
        if self.stop_count > 0 && joint.locked[3..] == [false; 3] {
            self.drag_mass = inverse(ease);
        }
        let frames = [a.turn * joint.frames[0], b.turn * joint.frames[1]];
        let out = |v: Vec3| turned(frames[0], v);
        let (v, w) = between(frames);
        let about = |of: Vec3| Push::twist(moving, [out(of); 2]);

        // A hinge may be anywhere about its axis, so it is held by where the axes point and not by the turn.
        let locked = &joint.locked[3..];
        let hinge = (0..3).find(|i| {
            let others = [(i + 1) % 3, (i + 2) % 3];
            !locked[*i] && others.iter().all(|o| locked[*o])
        });
        let lean = hinge.map(|i| {
            let [first, second] = [0, 1].map(|b| turned(frames[b], axis(i)));
            let lean = first.cross(second);
            match first.dot(second) < 0.0 {
                // Over half way round there is less of it the farther they lean.
                true => lean.normalize_or_zero(),
                false => lean,
            }
        });
        // Where one way alone turns freely the others are by where its axis points, or half a turn about it would be a wall.
        let is_free = |i: &usize| !locked[*i] && joint.stops[*i + 3].is_none();
        let swivel = (0..3).find(|i| is_free(i) && (0..3).filter(is_free).count() == 1);
        let points = swivel.map(|i| (i, (frames[0].inverse() * frames[1]).rotate(axis(i))));
        let angle_about = |i: usize| match points {
            Some((free, to)) if free != i => tilt(to, free, i),
            _ => angle(v, w, i),
        };
        let [x, y, z] = [3, 4, 5].map(|way: usize| joint.motors[way].map_or(0.0, |m| m.speed));
        let whirl = Vec3::new(x, y, z);
        for lock in &mut self.locks[..self.lock_count] {
            if lock.forward != 0.0 {
                continue;
            }
            let i = lock.way % 3;
            if let (true, Some(spring)) = (lock.is_spring, joint.motors[lock.way]) {
                lock.speed = lock.heed * spring.speed;
                if lock.way < 3 {
                    let along = out(axis(i));
                    lock.push = Push::new(moving, arms, along);
                    lock.off = apart.dot(along) - spring.target;
                    continue;
                }
                // One that only brakes and turns has no angle to answer for, and a hinge has the same axis all the way round.
                if hinge.is_some() || spring.stiffness == 0.0 {
                    lock.push = about(axis(i));
                    lock.off = wrapped(angle(v, w, i).0 - spring.target);
                    continue;
                }
                let p = part(v, i).clamp(-1.0, 1.0);
                let across = (1.0 - p * p).max(1e-6).sqrt();
                let by = change(v, w, i) * (1.0 / across);
                lock.push = about(by);
                lock.speed = lock.heed * by.dot(whirl);
                lock.off = wrapped(2.0 * det::asin(p) - spring.target);
                continue;
            }
            (lock.push, lock.off) = match (lock.way < 3, lean) {
                (true, _) => {
                    let along = out(axis(i));
                    (Push::new(moving, arms, along), apart.dot(along))
                }
                (false, Some(lean)) => (about(axis(i)), lean.dot(out(axis(i)))),
                (false, None) => {
                    let (angle, by) = angle_about(i);
                    (about(by), angle)
                }
            };
        }

        for stop in &mut self.stops[..self.stop_count] {
            let i = stop.way % 3;
            let limits = joint.stops[stop.way];
            (stop.push, stop.gaps) = match (stop.way < 3, joint.rope) {
                (true, Some(most)) => {
                    let far = apart.length();
                    let along = apart * inverse(far);
                    (Push::new(moving, arms, along), [f32::INFINITY, most - far])
                }
                (true, None) => {
                    let along = out(axis(i));
                    let at = apart.dot(along);
                    let gaps = limits.map_or([f32::INFINITY; 2], |[lo, hi]| [at - lo, hi - at]);
                    (Push::new(moving, arms, along), gaps)
                }
                (false, _) => {
                    let (angle, by) = angle_about(i);
                    let gaps = limits.map_or([f32::INFINITY; 2], |[lo, hi]| {
                        // From the middle, or a joint past half a turn would be pushed on round.
                        let [middle, half] = [(lo + hi) * 0.5, (hi - lo) * 0.5];
                        let at = wrapped(angle - middle);
                        match half < std::f32::consts::PI {
                            true => [half + at, half - at],
                            false => [f32::INFINITY; 2],
                        }
                    });
                    (about(by), gaps)
                }
            };
        }
        for lock in &mut self.locks[..self.lock_count] {
            if lock.forward != 0.0 {
                let stop = &self.stops[lock.stop];
                lock.push = stop.push;
                lock.off = stop.gaps[usize::from(lock.forward < 0.0)] * lock.forward;
            }
        }
    }

    /// Where pushes along the first body's axes act, from each body's centre, and from the first's place of the joint to the
    /// second's.
    fn reach(&self, joint: &Joint, [a, b]: [&Motion; 2]) -> ([Vec3; 2], Vec3) {
        let arms = [turned(a.turn, joint.arms[0]), turned(b.turn, joint.arms[1])];
        // Not as a difference of places, which are far from the origin.
        let turn = (arms[1] - joint.arms[1]) - (arms[0] - joint.arms[0]);
        let apart = self.apart + (b.moved - a.moved) + turn;
        // They act where the second has the joint, for the axes turn about the first's centre.
        ([arms[0] + apart, arms[1]], apart)
    }

    /// Goes on when the bodies hardly turned, at `speeds` for `h` seconds. What holds the two together acts at once where they
    /// have the joint now, or it would lag behind a swing and drive it. What else is off goes on as they went.
    pub fn slide(&mut self, joint: &Joint, motions: &[Motion], speeds: &[Wrench], h: f32) {
        let two = self.bodies.map(|b| speeds[b]);
        let moving = self.bodies.map(|b| &motions[b]);
        let (arms, apart) = self.reach(joint, moving);
        for lock in &mut self.locks[..self.lock_count] {
            if lock.way < 3 && !lock.is_spring && lock.forward == 0.0 {
                // All three hold here, so any three directions do.
                lock.off = apart.dot(lock.push.at(moving, arms));
            } else {
                lock.off += lock.push.speed(&two) * h;
            }
        }
        for stop in &mut self.stops[..self.stop_count] {
            let went = stop.push.speed(&two) * h;
            stop.gaps = [stop.gaps[0] + went, stop.gaps[1] - went];
        }
    }

    pub fn locks(&self) -> &[Lock] {
        &self.locks[..self.lock_count]
    }

    pub fn stops(&self) -> &[Stop] {
        &self.stops[..self.stop_count]
    }

    pub fn stops_mut(&mut self) -> &mut [Stop] {
        &mut self.stops[..self.stop_count]
    }

    pub fn locks_mut(&mut self) -> &mut [Lock] {
        &mut self.locks[..self.lock_count]
    }

    fn pushes(&self) -> impl Iterator<Item = (&Push, f32)> {
        let stops = self.stops[..self.stop_count].iter();
        let locks = self.locks().iter().map(|l| (&l.push, l.impulse));
        locks.chain(stops.map(|s| (&s.push, s.impulse)))
    }

    /// Begins with no push.
    pub fn forget(&mut self) {
        self.locks.iter_mut().for_each(|l| l.impulse = 0.0);
        self.stops.iter_mut().for_each(|s| s.impulse = 0.0);
        (self.drag, self.brake) = (Vec3::ZERO, Vec3::ZERO);
    }

    pub fn warm_start(&mut self, speeds: &mut [Wrench]) {
        let mut two = self.bodies.map(|b| speeds[b]);
        // What it does for the turning there is now is all that it may begin with. A brake that lags behind a turning drives it.
        let turning = (two[1][1] - two[0][1]).vec();
        self.brake = self.brake_axes.iter().fold(Vec3::ZERO, |all, axis| {
            let most = -turning.dot(*axis).clamp(-BRAKED_TURN, BRAKED_TURN) * self.brake_rate;
            all + *axis * self.brake.dot(*axis).clamp(most.min(0.0), most.max(0.0))
        });
        for (push, impulse) in self.pushes() {
            push.give(&mut two, impulse);
        }
        self.twist(&mut two, self.drag + self.brake);
        self.put(speeds, two);
    }

    fn put(&self, speeds: &mut [Wrench], two: [Wrench; 2]) {
        for (b, speed) in self.bodies.iter().zip(two) {
            speeds[*b] = speed;
        }
    }

    /// Notes where the springs are as a substep begins.
    pub fn begin(&mut self) {
        self.locks_mut().iter_mut().for_each(|l| l.began = l.off);
        self.stops_mut().iter_mut().for_each(|s| s.began = s.gaps);
    }

    /// Keeps the springs to the most that they push. Returns whether one is spent now that was not, or the other way round.
    pub fn spend(&mut self, speeds: &mut [Wrench], or_back: bool) -> bool {
        let mut two = self.bodies.map(|b| speeds[b]);
        let mut is_other = false;
        for lock in &mut self.locks[..self.lock_count] {
            if !lock.is_spring || lock.most >= BOUNDLESS {
                continue;
            }
            if lock.is_spent && !or_back {
                continue;
            }
            // What it would push as the bodies go now.
            let would = match lock.is_spent {
                true => {
                    let off = lock.push.speed(&two) - lock.speed + lock.pull * lock.began;
                    -off * inverse(lock.slack)
                }
                false => lock.impulse,
            };
            let is_spent =
                would.abs() > lock.most && (!lock.is_spent || would * lock.impulse > 0.0);
            is_other |= is_spent != lock.is_spent;
            lock.is_spent = is_spent;
            if is_spent {
                let now = lock.most.copysign(would);
                lock.push.give(&mut two, now - lock.impulse);
                lock.impulse = now;
            }
        }
        self.put(speeds, two);
        is_other
    }

    /// Whether no stop pushes, or would by how the bodies go now. A substep is `h` seconds.
    pub fn is_idle(&self, speeds: &[Wrench], h: f32) -> bool {
        let two = self.bodies.map(|b| speeds[b]);
        self.stops().iter().filter(|s| !s.is_in).all(|stop| {
            let ([low, high], went) = (stop.ends(), stop.push.speed(&two) * h);
            stop.impulse == 0.0 && low > 0.0 && high > 0.0 && -went <= low && went <= high
        })
    }

    /// Pushes back what is past a stop, and stops what would be. A substep is `h` seconds.
    pub fn stop(&mut self, speeds: &mut [Wrench], grip: &Grip, h: f32) {
        let mut two = self.bodies.map(|b| speeds[b]);
        let soft = grip.stop;
        let stops = &mut self.stops[..self.stop_count];
        let mut speed = [0.0; WAYS];
        for (speed, stop) in speed.iter_mut().zip(stops.iter()) {
            *speed = stop.push.speed(&two);
        }
        let mut more = [0.0; WAYS];
        let count = stops.len();
        let rounds = if count > 1 { ROUNDS } else { 1 };
        let mut same = 0;
        for i in (0..rounds).flat_map(|_| 0..count) {
            // Once none changes, none will.
            if same == count {
                break;
            }
            if stops[i].is_in {
                same += 1;
                continue;
            }
            let own = stops[i].with[i];
            let mass = inverse(own);
            let was = stops[i].impulse;
            // How much it would push for each of its ends alone.
            let to = |gap: f32, forward: f32| {
                let sprung = |by: &Bend| {
                    let mass = inverse(own + by.slack);
                    (by.rate * gap, own * mass, by.slack * mass)
                };
                let (want, share, give) = match (&stops[i].spring, gap > 0.0) {
                    (Some([past, _]), false) => sprung(past),
                    (Some([_, coming]), true) => {
                        if (speed[i] - own * was) * forward * h > -gap {
                            // It has no say.
                            return -f32::INFINITY * forward;
                        }
                        sprung(coming)
                    }
                    (None, true) => (gap / h, 1.0, 0.0),
                    (None, false) => {
                        let want = (soft.rate * gap).max(-grip.push_speed);
                        (want, soft.mass, soft.give)
                    }
                };
                was - mass * share * (speed[i] + want * forward) - give * was
            };
            let [low, high] = stops[i].ends();
            let mut now = 0.0;
            if high < f32::INFINITY {
                now = to(high, -1.0).min(now);
            }
            if low < f32::INFINITY {
                now = to(low, 1.0).max(now);
            }
            if now == was {
                same += 1;
                continue;
            }
            same = 0;
            stops[i].impulse = now;
            more[i] += now - was;
            for (speed, stop) in speed.iter_mut().zip(stops.iter()) {
                *speed += stop.with[i] * (now - was);
            }
        }
        for (stop, more) in stops.iter().zip(more) {
            stop.push.give(&mut two, more);
        }
        self.put(speeds, two);
    }

    /// Friction against turning, by what the joint carries and by how hard the turning stops are pressed as yet.
    pub fn rub(&mut self, speeds: &mut [Wrench], friction: f32) {
        if self.brake_rate == 0.0 && self.drag_mass == 0.0 {
            return;
        }
        let mut two = self.bodies.map(|b| speeds[b]);
        self.rub_two(&mut two, friction);
        self.put(speeds, two);
    }

    fn rub_two(&mut self, two: &mut [Wrench; 2], friction: f32) {
        if self.brake_rate > 0.0 {
            // Solved together and not step by step: a push that comes a little more each time lags behind the turning that it
            // is to stop, and drives it.
            let was = self.brake;
            let turning = (two[1][1] - two[0][1]).vec();
            let now = (was * self.brake_ease - turning) * self.brake_mass;
            let [u, v] = self.brake_axes;
            let mut now = u * now.dot(u) + v * now.dot(v);
            let (size, most) = (now.length(), self.brake_rate * BRAKED_TURN);
            if size > most {
                now *= most / size;
            }
            self.brake = now;
            self.twist(two, self.brake - was);
        }
        if self.drag_mass == 0.0 {
            return;
        }
        let turning = self.stops[..self.stop_count].iter().filter(|s| s.way >= 3);
        let held = (self.locks().iter()).filter(|l| l.forward != 0.0 && l.way >= 3);
        let pressed: f32 = (turning.map(|s| s.impulse))
            .chain(held.map(|l| l.impulse))
            .map(f32::abs)
            .sum();
        let most = pressed * friction;
        let was = self.drag;
        let mut now = was - ((two[1][1] - two[0][1]).vec()) * self.drag_mass;
        let size = now.length();
        if size > most {
            now *= most / size;
        }
        self.drag = now;
        self.twist(two, now - was);
    }

    fn twist(&self, [a, b]: &mut [Wrench; 2], impulse: Vec3) {
        a[1] -= F::xyz(self.turns[0].times(impulse));
        b[1] += F::xyz(self.turns[1].times(impulse));
    }

    /// Ends a substep: adds what was pushed in it to the tick's.
    pub fn tally(&mut self) {
        let mut sum = self.total;
        for (push, impulse) in self.pushes() {
            let [along, lever] = push.on[1].map(F::vec);
            sum[0] += along * impulse;
            if push.is_twist() {
                sum[1] += lever * impulse;
            }
        }
        sum[1] += self.drag + self.brake;
        self.total = sum;
    }

    pub fn store(&self, joints: &mut [Joint]) {
        let joint = &mut joints[self.joint];
        joint.held = Held::default();
        joint.held.drag = self.drag;
        joint.held.brake = self.brake;
        for lock in self.locks() {
            match lock.is_spring {
                true => joint.held.motors[lock.way] = lock.impulse,
                false if lock.forward != 0.0 => joint.held.stops[lock.way] = lock.impulse,
                false => joint.held.locks[lock.way] = lock.impulse,
            }
        }
        for stop in self.stops().iter().filter(|s| !s.is_in) {
            joint.held.stops[stop.way] = stop.impulse;
        }
        joint.total = self.total;
    }

    pub fn joint(&self) -> usize {
        self.joint
    }
}
