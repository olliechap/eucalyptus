//! Where two bodies touch, as the caller has it and as it is solved.

use euc_math::Vec3;

use super::motion::{Body, Motion, Speed};
use super::{each, inverse, turned, Soft};

/// One point of a [`Manifold`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Point {
    /// Halfway between the two surfaces, from the region's origin.
    pub place: Vec3,
    /// How far apart they are there along the normal, negative where they overlap.
    pub gap: f32,
    /// What is round about each body here.
    pub round: [Round; 2],
    /// How hard the bodies push on each other here, in newton seconds a substep: last tick's in and this one's out.
    pub impulse: f32,
    /// All that was pushed here this tick, in newton seconds. Out only.
    pub total: f32,
}

/// Why a contact stays where it is while its body rolls: a ball's stays under its centre, and one on the side or the
/// rim of a cylinder under the axis.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Round {
    /// How far from the surface the point is that turns with the body: the radius of a ball or a capsule, or of a
    /// cylinder on its side or its rim, and 0 for corners, edges and faces.
    pub radius: f32,
    /// The unit direction of a cylinder's axis as the tick begins, or zero for what is round every way.
    pub axis: Vec3,
}

impl Round {
    /// From the surface that faces along `n` out to where a radius of 1 ends, for the axis as it lies now.
    fn out(&self, axis: Vec3, n: Vec3) -> Vec3 {
        if self.axis == Vec3::ZERO {
            return n;
        }
        (n - axis * axis.dot(n)).normalize_or_zero()
    }
}

/// A flat patch in which two bodies touch, or may within the tick.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Manifold {
    /// Which of the bodies.
    pub bodies: [u32; 2],
    /// The unit direction from the first to the second.
    pub normal: Vec3,
    pub points: [Point; 4],
    /// How many of `points` there are.
    pub count: usize,
    pub friction: f32,
    /// The share of the speed they meet at that they part with.
    pub restitution: f32,
    /// The friction on the second body, in newton seconds a substep, and its twist about the normal. Last
    /// tick's in and this one's out.
    pub drag: Vec3,
    pub twist: f32,
}

/// A push on two bodies, forward on the second and back on the first, along one direction at one place: what it does to
/// their velocities, and what of those is along it.
#[derive(Clone, Copy, Default)]
pub(super) struct Push {
    /// The direction, or zero for one that only turns.
    pub along: Vec3,
    /// The turning that comes with it about each centre, and what each body makes of that.
    pub levers: [Vec3; 2],
    turns: [Vec3; 2],
}

impl Push {
    pub fn new(moving: [&Motion; 2], arms: [Vec3; 2], along: Vec3) -> Push {
        Push {
            along,
            ..Push::twist(moving, arms.map(|arm| arm.cross(along)))
        }
    }

    pub fn twist(moving: [&Motion; 2], levers: [Vec3; 2]) -> Push {
        let turn = |i: usize| moving[i].inverse_inertia.times(levers[i]);
        Push {
            along: Vec3::ZERO,
            levers,
            turns: [turn(0), turn(1)],
        }
    }

    /// How fast the bodies part along it.
    pub fn speed(&self, [a, b]: &[Speed; 2]) -> f32 {
        (b.linear - a.linear).dot(self.along) + b.angular.dot(self.levers[1])
            - a.angular.dot(self.levers[0])
    }

    pub fn give(&self, [a, b]: &mut [Speed; 2], light: &[Vec3; 2], impulse: f32) {
        let push = self.along * impulse;
        a.linear -= each(push, light[0]);
        a.angular -= self.turns[0] * impulse;
        b.linear += each(push, light[1]);
        b.angular += self.turns[1] * impulse;
    }

    /// How fast an impulse of 1 along `other` makes them part along this.
    pub fn from(&self, other: &Push, light: &[Vec3; 2]) -> f32 {
        each(other.along, light[0] + light[1]).dot(self.along)
            + self.levers[0].dot(other.turns[0])
            + self.levers[1].dot(other.turns[1])
    }
}

/// The contact at one point while a tick is solved.
#[derive(Clone, Copy, Default)]
struct Normal {
    push: Push,
    mass: f32,
    impulse: f32,
    /// How far apart the surfaces are now.
    gap: f32,
    /// How fast the bodies met here this substep.
    met: f32,
    /// What it pushed as the substep began, and in the whole of the one before.
    began: f32,
    last: f32,
    most: f32,
    total: f32,
    /// How fast the bodies came apart here, at the least, before anything held them.
    speed: f32,
    /// From each body's centre to its point under the surface, as the tick began.
    arms: [Vec3; 2],
    round: [Round; 2],
    /// The gap less what the arms make of it, so that it can be worked out from where they are.
    apart: f32,
}

/// A manifold while a tick is solved.
pub(super) struct Row {
    /// Which it is.
    pub manifold: usize,
    bodies: [usize; 2],
    /// Each body's inverse mass.
    light: [Vec3; 2],
    normal: Vec3,
    points: [Normal; 4],
    count: usize,
    restitution: f32,
    friction: f32,
    /// The middle of the patch, from each centre as the tick began.
    middle: [Vec3; 2],
    round: [Round; 2],
    /// Friction along two directions across the normal, at the middle.
    across: [Push; 2],
    /// The inverse of how easily the bodies slide along those: its two ends and its middle.
    drag_mass: [f32; 3],
    /// A mass no greater than either way's.
    loose: f32,
    drag: [f32; 2],
    about: Push,
    twist_mass: f32,
    twist: f32,
    /// How far from the middle each point presses, for the twist.
    reach: [f32; 4],
}

/// Two unit directions square to the unit `n` and each other, the same for the same `n`.
fn across(n: Vec3) -> [Vec3; 2] {
    let axis = if n.x.abs() < 0.57 { Vec3::X } else { Vec3::Y };
    let a = n.cross(axis).normalize_or_zero();
    [a, n.cross(a)]
}

/// The inverse of how easily two bodies slide along `across`, its two ends and its middle, and a mass no greater than
/// either way's.
fn drag_mass(across: &[Push; 2], light: &[Vec3; 2]) -> ([f32; 3], f32) {
    let [a, b] = across;
    let k = [(a, a), (a, b), (b, b)].map(|(a, b)| a.from(b, light));
    // In shares of the whole, for the products of very heavy bodies' would be lost.
    let loose = inverse(k[0] + k[2]);
    let [p, q, r] = k.map(|k| k * loose);
    let det = p * r - q * q;
    let mass = match det > LOST {
        true => [r / det, -q / det, p / det],
        // They slide one way only, as bodies held to a plane do, and that way has all of it.
        false => [p, q, r],
    };
    (mass.map(|m| m * loose), loose)
}

/// From where two bodies touch along `n`, to the point of each that turns with it. `turn` is how the bodies have turned
/// since the tick began.
fn under(n: Vec3, round: &[Round; 2], turn: impl Fn(usize, Vec3) -> Vec3) -> [Vec3; 2] {
    let to = |i: usize| {
        let r = &round[i];
        r.out(turn(i, r.axis), n) * r.radius
    };
    [to(0) * -1.0, to(1)]
}

/// As the tick begins, from halfway between surfaces `gap` apart.
fn deep(n: Vec3, round: &[Round; 2], gap: f32) -> [Vec3; 2] {
    let [a, b] = under(n, round, |_, axis| axis);
    let half = |r: &Round| if r.radius > 0.0 { gap * 0.5 } else { 0.0 };
    [a - n * half(&round[0]), b + n * half(&round[1])]
}

fn plus([a, b]: [Vec3; 2], [c, d]: [Vec3; 2]) -> [Vec3; 2] {
    [a + c, b + d]
}

fn minus([a, b]: [Vec3; 2], [c, d]: [Vec3; 2]) -> [Vec3; 2] {
    [a - c, b - d]
}

/// What a patch's twist is about: the normal, or for a round body that lies along a line, what of the normal is square to
/// that line. Else the twist takes some of the spin that it rolls with, and it steers. `turn` is as for [`under`].
fn upright(n: Vec3, points: &[Normal], turn: impl Fn(usize, Vec3) -> Vec3) -> Vec3 {
    let [first, rest @ ..] = points else { return n };
    let is_round = |r: &Round| r.radius > 0.0;
    let Some(i) = first.round.iter().position(is_round) else {
        return n;
    };
    let mut line = turn(i, first.round[i].axis);
    if line == Vec3::ZERO {
        // A capsule: its two ends, or one of them and nothing to twist.
        for p in rest {
            let to = turn(i, p.arms[i] - first.arms[i]);
            if to.dot(to) > line.dot(line) {
                line = to;
            }
        }
        line = line.normalize_or_zero();
    }
    (n - line * line.dot(n)).normalize_or_zero()
}

/// The length of `v`, which may be too long to square.
fn length(v: [f32; 2]) -> f32 {
    let most = v[0].abs().max(v[1].abs());
    if most == 0.0 {
        return 0.0;
    }
    let [x, y] = v.map(|v| v / most);
    most * (x * x + y * y).sqrt()
}

impl Row {
    pub fn new(i: usize, m: &Manifold, bodies: &[Body], motions: &[Motion]) -> Row {
        let index = m.bodies.map(|b| b as usize);
        let two = index.map(|b| &bodies[b]);
        let moving = index.map(|b| &motions[b]);
        let light = moving.map(|m| m.inverse_mass);
        let speeds = two.map(|b| Speed {
            linear: b.linear,
            angular: b.angular,
        });
        let n = m.normal;
        let from = |p: Vec3| [p - two[0].centre, p - two[1].centre];
        // The middle of where it was pressed, or of its nearest points when it was not.
        let points = &m.points[..m.count];
        let pressed: f32 = points.iter().map(|p| p.impulse).sum();
        let nearest = points.iter().map(|p| p.gap).fold(f32::INFINITY, f32::min);
        let (mut middle, mut gap, mut whole) = (Vec3::ZERO, 0.0, 0.0);
        let mut normals = [Normal::default(); 4];
        for (p, to) in points.iter().zip(&mut normals) {
            let core = under(n, &p.round, |_, axis| axis);
            let arms = plus(from(p.place), deep(n, &p.round, p.gap));
            let push = Push::new(moving, minus(arms, core), n);
            *to = Normal {
                push,
                mass: inverse(push.from(&push, &light)),
                impulse: p.impulse,
                began: p.impulse,
                gap: p.gap,
                speed: push.speed(&speeds),
                arms,
                round: p.round,
                apart: p.gap - (arms[1] - arms[0]).dot(n) + (core[1] - core[0]).dot(n),
                ..Normal::default()
            };
            let share = match pressed > 0.0 {
                true => p.impulse,
                false => f32::from(u8::from(p.gap <= nearest + NEAR)),
            };
            middle += (p.place - points[0].place) * share;
            gap += p.gap * share;
            whole += share;
        }
        let middle = points[0].place + middle * inverse(whole);
        let mut reach = [0.0; 4];
        for (p, reach) in points.iter().zip(&mut reach) {
            *reach = (p.place - middle).length();
        }
        let round = points[0].round;
        let middle = plus(from(middle), deep(n, &round, gap * inverse(whole)));
        let arms = minus(middle, under(n, &round, |_, axis| axis));
        let across = across(n).map(|t| Push::new(moving, arms, t));
        let (drag_mass, loose) = drag_mass(&across, &light);
        let about = Push::twist(moving, [upright(n, &normals[..m.count], |_, v| v); 2]);
        Row {
            manifold: i,
            bodies: index,
            light,
            normal: n,
            points: normals,
            count: m.count,
            restitution: m.restitution,
            friction: m.friction,
            drag_mass,
            loose,
            drag: across.map(|t| m.drag.dot(t.along)),
            middle,
            round,
            across,
            twist_mass: inverse(about.from(&about, &light)),
            about,
            twist: m.twist,
            reach,
        }
    }

    /// Works out again what pushes do to bodies that have turned.
    fn turn(&mut self, moving: [&Motion; 2]) {
        let n = self.normal;
        let now = |i: usize, v: Vec3| turned(moving[i].turn, v);
        let arms = |[a, b]: [Vec3; 2], round: &[Round; 2]| {
            minus([now(0, a), now(1, b)], under(n, round, now))
        };
        for p in &mut self.points[..self.count] {
            p.push = Push::new(moving, arms(p.arms, &p.round), n);
            p.mass = inverse(p.push.from(&p.push, &self.light));
        }
        let middle = arms(self.middle, &self.round);
        self.across = self.across.map(|p| Push::new(moving, middle, p.along));
        (self.drag_mass, self.loose) = drag_mass(&self.across, &self.light);
        let up = upright(n, &self.points[..self.count], now);
        self.about = Push::twist(moving, [up; 2]);
        self.twist_mass = inverse(self.about.from(&self.about, &self.light));
    }

    pub fn warm_start(&self, speeds: &mut [Speed]) {
        let mut two = self.bodies.map(|b| speeds[b]);
        for p in &self.points[..self.count] {
            p.push.give(&mut two, &self.light, p.impulse);
        }
        for (push, impulse) in self.across.iter().zip(self.drag) {
            push.give(&mut two, &self.light, impulse);
        }
        self.about.give(&mut two, &self.light, self.twist);
        self.put(speeds, two);
    }

    fn put(&self, speeds: &mut [Speed], two: [Speed; 2]) {
        for (b, speed) in self.bodies.iter().zip(two) {
            speeds[*b] = speed;
        }
    }

    /// The pass before the bodies move. Overlaps are pushed out by `soft`, no faster than `most`, and open gaps
    /// close within the substep at the soonest; `rate` is substeps a second. Friction goes last, so that a push
    /// at a tilt does not carry a body sideways.
    pub fn push_out(&mut self, speeds: &mut [Speed], soft: Soft, most: f32, rate: f32) {
        let mut two = self.bodies.map(|b| speeds[b]);
        self.press(&mut two, rate, |gap| {
            ((soft.rate * gap).max(-most), soft.mass, soft.give)
        });
        self.rub(&mut two);
        self.put(speeds, two);
    }

    /// A pass after the bodies moved, which only stops them. The points have the last word.
    pub fn hold(&mut self, speeds: &mut [Speed], rate: f32) {
        let mut two = self.bodies.map(|b| speeds[b]);
        self.rub(&mut two);
        self.press(&mut two, rate, |_| (0.0, 1.0, 0.0));
        self.put(speeds, two);
    }

    /// Works out the gaps again from where the bodies are.
    pub fn look(&mut self, motions: &[Motion]) {
        let [a, b] = self.bodies.map(|b| &motions[b]);
        let n = self.normal;
        let apart = (b.moved - a.moved).dot(n);
        // The normal as each body sees it, for the arms turn with their bodies.
        let [n_a, n_b] = [a, b].map(|m| turned(m.turn.inverse(), n));
        if a.is_turned || b.is_turned {
            self.turn([a, b]);
        }
        for p in &mut self.points[..self.count] {
            // The way out to the surface changes only as an axis tips.
            let out = |i: usize, n: Vec3| {
                let r = &p.round[i];
                r.radius * r.out(r.axis, n).dot(n)
            };
            let out = out(0, n_a) + out(1, n_b);
            p.gap = p.apart + apart + p.arms[1].dot(n_b) - p.arms[0].dot(n_a) - out;
        }
    }

    /// The push of each point. For one that overlaps by a gap below zero, `held` says how fast it is let in or
    /// pushed out, and the share of the impulse that it takes and that it gives back.
    fn press(&mut self, two: &mut [Speed; 2], rate: f32, held: impl Fn(f32) -> (f32, f32, f32)) {
        // A hard knock is shared out among the points before friction sees it, or the first of them would spin the
        // body and send it off sideways.
        for _ in 0..SWEEPS {
            let mut change = 0.0f32;
            for p in &mut self.points[..self.count] {
                let (want, mass, give) = match p.gap > 0.0 {
                    true => (p.gap * rate, 1.0, 0.0),
                    false => held(p.gap),
                };
                let speed = p.push.speed(two);
                p.met = p.met.min(speed);
                let was = p.impulse;
                p.impulse = (was - p.mass * mass * (speed + want) - give * was).max(0.0);
                p.most = p.most.max(p.impulse);
                p.push.give(two, &self.light, p.impulse - was);
                change = change.max((p.impulse - was).abs() / p.mass.max(1e-30));
            }
            if change < HARD {
                break;
            }
        }
    }

    /// Friction, by how hard the points press as yet.
    fn rub(&mut self, two: &mut [Speed; 2]) {
        let points = self.points[..self.count].iter().zip(&self.reach);
        let (mut pressed, mut turning) = (0.0, 0.0);
        for (p, reach) in points {
            pressed += p.impulse;
            turning += p.impulse * reach;
        }
        let most = self.friction * pressed;
        let [u, v] = [self.across[0].speed(two), self.across[1].speed(two)];
        let [p, q, r] = self.drag_mass;
        let was = self.drag;
        let mut now = [was[0] - (p * u + q * v), was[1] - (q * u + r * v)];
        if length(now) > most {
            // It slides, against the way it goes: whatever the arms make easier to move.
            now = [was[0] - self.loose * u, was[1] - self.loose * v];
            let size = length(now);
            if size > most {
                now = now.map(|x| x * (most / size));
            }
        }
        self.drag = now;
        for ((push, now), was) in self.across.iter().zip(now).zip(was) {
            push.give(two, &self.light, now - was);
        }
        let most = self.friction * turning;
        let was = self.twist;
        // Not `clamp`, which panics where `most` is not a number.
        let twist = was - self.twist_mass * self.about.speed(two);
        self.twist = twist.max(-most).min(most);
        self.about.give(two, &self.light, self.twist - was);
    }

    /// Ends a substep: adds what the points pushed in it to the tick's. The push that stopped a point which met
    /// faster than `knock` is not expected again, or the next substep would begin by throwing the bodies apart.
    ///
    /// What forces and lasting contacts brought as the substep began is no part of a knock, however hard they press.
    pub fn tally(&mut self, knock: f32, began: &[Speed], brought: &[Speed]) {
        let [began, brought] = [began, brought].map(|s| self.bodies.map(|b| s[b]));
        for p in &mut self.points[..self.count] {
            (p.total, p.last) = (p.total + p.impulse, p.impulse);
            if p.met < -knock
                && p.met - (p.push.speed(&brought) - p.push.speed(&began)).min(0.0) < -knock
            {
                p.impulse = p.impulse.min(p.began);
            }
            p.began = p.impulse;
            p.speed = p.speed.min(p.met);
            p.met = 0.0;
        }
    }

    /// Gives what met faster than `least` its share of that speed back.
    pub fn bounce(&mut self, speeds: &mut [Speed], least: f32) {
        if self.restitution == 0.0 {
            return;
        }
        let mut two = self.bodies.map(|b| speeds[b]);
        for p in &mut self.points[..self.count] {
            if p.speed > -least || p.most == 0.0 {
                continue;
            }
            let speed = p.push.speed(&two) + self.restitution * p.speed;
            let push = (-p.mass * speed).max(-p.last);
            p.total += push;
            p.last += push;
            p.push.give(&mut two, &self.light, push);
        }
        self.put(speeds, two);
    }

    pub fn store(&self, m: &mut Manifold) {
        for (to, p) in m.points[..m.count].iter_mut().zip(&self.points) {
            (to.impulse, to.total) = (p.impulse, p.total);
        }
        m.drag = self.across[0].along * self.drag[0] + self.across[1].along * self.drag[1];
        m.twist = self.twist;
    }
}

/// How much farther than the nearest point another may be, in metres, and still say where a patch that was
/// not pressed yet has its middle.
const NEAR: f32 = 1e-3;

/// How often one pass goes over the points of a patch at most, and the change of speed, in metres per second, under
/// which once is enough.
const SWEEPS: usize = 4;
const HARD: f32 = 1.0;

/// A determinant, in shares, that rounding may have made of nothing.
const LOST: f32 = 1e-5;
