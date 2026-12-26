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

/// A damped spring about one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Motor {
    /// Where it rests: twice the arc sine of the axis' part of the turn between the frames, the short way round.
    pub target: f32,
    /// In newton metres per radian.
    pub stiffness: f32,
    /// In newton metres per radian per second.
    pub damping: f32,
}

/// What a joint pushed in each of its ways, in newton seconds a substep.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Held {
    pub locks: [f32; WAYS],
    /// Forward at the low end and back at the high one.
    pub stops: [f32; WAYS],
    pub motors: [f32; 3],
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
    pub motors: [Option<Motor>; 3],
    /// Last tick's in and this one's out.
    pub held: Held,
    /// All that it pushed and turned the second body this tick, in newton seconds and newton metre seconds. Out only.
    pub total: [Vec3; 2],
}

/// A way that is shut, or that a spring turns.
#[derive(Clone, Copy, Default)]
pub(super) struct Lock {
    way: usize,
    pub push: Push,
    /// How far the bodies are off: now, and for a spring as the substep began.
    pub off: f32,
    began: f32,
    /// How fast it lets them go on for each unit that it pushes. 0 for one that is shut.
    pub slack: f32,
    /// How fast a spring wants them to go for each unit that it is off.
    pull: f32,
    pub is_spring: bool,
    pub impulse: f32,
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
    /// Forward at the low end and back at the high one.
    impulse: f32,
}

/// A joint while a tick is solved.
pub(super) struct Row {
    /// Which it is.
    joint: usize,
    pub bodies: [usize; 2],
    /// From the first body's place to the second's, as the tick began.
    apart: Vec3,
    locks: [Lock; WAYS],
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
    /// Each body's inverse inertia.
    turns: [Sym; 2],
}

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

impl Row {
    pub fn new(
        i: usize,
        joint: &Joint,
        bodies: &[Body],
        motions: &[Motion],
        h: f32,
        brake: f32,
    ) -> Row {
        let index = joint.bodies.map(|b| b as usize);
        let centres = index.map(|b| bodies[b].centre);
        let mut row = Row {
            joint: i,
            bodies: index,
            apart: (centres[1] - centres[0]) + (joint.arms[1] - joint.arms[0]),
            locks: [Lock::default(); WAYS],
            lock_count: 0,
            stops: [Stop::default(); WAYS],
            stop_count: 0,
            total: [Vec3::ZERO; 2],
            drag: joint.held.drag,
            drag_mass: 0.0,
            brake: joint.held.brake,
            brake_rate: 0.0,
            turns: [Sym::default(); 2],
        };
        // The turning ones first: what is left of a push at the end of an arm once those have had theirs is all of its
        // own, and none of it is lost to rounding.
        for way in [3, 4, 5, 0, 1, 2] {
            let spring = match way {
                3.. if !joint.locked[way] => joint.motors[way - 3],
                _ => None,
            };
            if !joint.locked[way] && spring.is_none() {
                continue;
            }
            // What a spring pushes for a substep, from where and as fast as the bodies are at its end.
            let slack = spring.map_or(0.0, |s| inverse(h * (h * s.stiffness + s.damping)));
            row.locks[row.lock_count] = Lock {
                way,
                slack,
                pull: spring.map_or(0.0, |s| h * s.stiffness * slack),
                is_spring: spring.is_some(),
                impulse: match spring {
                    Some(_) => joint.held.motors[way - 3],
                    None => joint.held.locks[way],
                },
                ..Lock::default()
            };
            row.lock_count += 1;
        }
        let is_stop = |way: &usize| match way {
            0 if joint.rope.is_some() => true,
            _ => joint.stops[*way].is_some() && !joint.locked[*way],
        };
        for way in (0..WAYS).filter(is_stop) {
            row.stops[row.stop_count] = Stop {
                way,
                impulse: joint.held.stops[way],
                ..Stop::default()
            };
            row.stop_count += 1;
        }
        if joint.locked[3..] != [true; 3] {
            let [x, y, z, ..] = joint.held.locks;
            let push = turned(joint.frames[0], Vec3::new(x, y, z));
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
                    row.brake_rate += brake * (pull - own).max(0.0);
                }
            }
        }
        row.look(joint, motions);
        row
    }

    /// Works out what is off, and what pushes do, from where the bodies are.
    pub fn look(&mut self, joint: &Joint, motions: &[Motion]) {
        let moving = self.bodies.map(|b| &motions[b]);
        let [a, b] = moving;
        let arms = [turned(a.turn, joint.arms[0]), turned(b.turn, joint.arms[1])];
        // From the first's place to the second's. Not as a difference of places, which are far from the origin.
        let turn = (arms[1] - joint.arms[1]) - (arms[0] - joint.arms[0]);
        let apart = self.apart + (b.moved - a.moved) + turn;
        self.turns = moving.map(|m| m.inverse_inertia);
        if self.stop_count > 0 && joint.locked[3..] == [false; 3] {
            self.drag_mass = inverse(self.turns.iter().map(Sym::trace).sum());
        }
        let frames = [a.turn * joint.frames[0], b.turn * joint.frames[1]];
        let out = |v: Vec3| turned(frames[0], v);
        // Pushes along the first's axes act where the second has the joint, for the axes turn about the first's centre.
        let arms = [arms[0] + apart, arms[1]];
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
        for lock in &mut self.locks[..self.lock_count] {
            let i = lock.way % 3;
            if let (true, Some(spring)) = (lock.is_spring, joint.motors[i]) {
                let p = part(v, i).clamp(-1.0, 1.0);
                let across = (1.0 - p * p).max(1e-6).sqrt();
                lock.push = about(change(v, w, i) * (1.0 / across));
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
                    let (angle, by) = angle(v, w, i);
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
                    let (angle, by) = angle(v, w, i);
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

    pub fn warm_start(&self, speeds: &mut [Wrench]) {
        let mut two = self.bodies.map(|b| speeds[b]);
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
    }

    /// Whether no stop pushes, or would by how the bodies go now. A substep is `h` seconds.
    pub fn is_idle(&self, speeds: &[Wrench], h: f32) -> bool {
        let two = self.bodies.map(|b| speeds[b]);
        self.stops().iter().all(|stop| {
            let ([low, high], went) = (stop.gaps, stop.push.speed(&two) * h);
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
        for i in (0..rounds).flat_map(|_| 0..count) {
            let mass = inverse(stops[i].with[i]);
            let was = stops[i].impulse;
            // How much it would push for each of its ends alone.
            let to = |gap: f32, forward: f32| {
                let (want, share, give) = match gap > 0.0 {
                    true => (gap / h, 1.0, 0.0),
                    false => {
                        let want = (soft.rate * gap).max(-grip.push_speed);
                        (want, soft.mass, soft.give)
                    }
                };
                was - mass * share * (speed[i] + want * forward) - give * was
            };
            let [low, high] = stops[i].gaps;
            let mut now = 0.0;
            if high < f32::INFINITY {
                now = to(high, -1.0).min(now);
            }
            if low < f32::INFINITY {
                now = to(low, 1.0).max(now);
            }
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
            let ease: f32 = self.turns.iter().map(Sym::trace).sum();
            let was = self.brake;
            let turning = (two[1][1] - two[0][1]).vec();
            self.brake = (was * ease - turning) * inverse(ease + inverse(self.brake_rate));
            self.twist(two, self.brake - was);
        }
        if self.drag_mass == 0.0 {
            return;
        }
        let turning = self.stops[..self.stop_count].iter().filter(|s| s.way >= 3);
        let pressed: f32 = turning.map(|s| s.impulse.abs()).sum();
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

    /// Sets `more` to how much too slow the bodies go in each way that is shut or sprung, when what is off is to be mended as
    /// `grip` has it.
    pub fn wrong(&self, speeds: &[Wrench], grip: &Grip, more: &mut [f32]) {
        let two = self.bodies.map(|b| speeds[b]);
        for (lock, more) in self.locks().iter().zip(more) {
            let off = match lock.is_spring {
                true => lock.pull * lock.began + lock.slack * lock.impulse,
                false => {
                    let mend = (grip.rate * lock.off).clamp(-grip.push_speed, grip.push_speed);
                    mend + lock.slack * lock.impulse
                }
            };
            *more = -(lock.push.speed(&two) + off);
        }
    }

    /// Pushes by `more` in each of the same ways.
    pub fn give(&mut self, speeds: &mut [Wrench], more: &[f32]) {
        let mut two = self.bodies.map(|b| speeds[b]);
        for (lock, more) in self.locks[..self.lock_count].iter_mut().zip(more) {
            lock.impulse += more;
            lock.push.give(&mut two, *more);
        }
        self.put(speeds, two);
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
                true => joint.held.motors[lock.way - 3] = lock.impulse,
                false => joint.held.locks[lock.way] = lock.impulse,
            }
        }
        for stop in &self.stops[..self.stop_count] {
            joint.held.stops[stop.way] = stop.impulse;
        }
        joint.total = self.total;
    }

    pub fn joint(&self) -> usize {
        self.joint
    }
}
