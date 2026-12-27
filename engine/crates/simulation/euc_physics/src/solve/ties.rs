//! Every joint of an island at once.
//!
//! Joints solved one after another take as many passes as a chain has links before its far end knows of the load, and
//! with a load many times a link's mass they never do. So the joints that make no loop are solved together,
//! exactly, in time that grows with their number.
//!
//! **How.** A joint whose one body nothing else holds is taken away, and its other body made as much harder to move
//! as the joint and what hung on it make it. That leaves a tree with a joint less. A joint to a fixed body can
//! go at any time. It is the Cholesky factor of the joints' matrix, whose order has no fill, with what the joints at one
//! body do to each other kept at the body instead of between each two of them. Harder to move is less of an inverse
//! mass, so what has none, along any axis, is no special case.
//!
//! Joints between the same two bodies, as the two hinges of a door or of a plank in a bridge, count as one.
//!
//! **Loops.** Where only loops are left, the last joint is put aside, until none are. What a push of one of those does,
//! with the tree pushing back, is worked out for each, and they are solved together by that: then the tree once
//! more, and all of it holds. It takes a pass over the tree for each push, so it is done for [`CLOSED`] of them at the most. Any others
//! are solved by themselves, before the tree, and give under a heavy load.

use std::ops::Range;

use euc_math::{Quat, Vec3};

use super::joint::{Joint, Row, WAYS};
use super::limit::{FASTEST, WHIRL};
use super::motion::{Body, Motion, Speed};
use super::push::{add, dot, Push, Wrench, NOTHING};
use super::wide::{F, LANES};
use super::{inverse, turned, Manifold, Soft};

/// What pushes and turns make of a body that joints hold: its inverse mass and inertia, and what they do to each
/// other. By columns.
#[derive(Clone, Copy, Default)]
struct Ease([Wrench; WAYS]);

/// What a push makes of a body by itself: its inverse mass along each axis and the columns of its inverse inertia.
#[derive(Clone, Copy, Default)]
struct Own {
    mass: F,
    inertia: [F; 3],
}

impl Own {
    fn new(motion: &Motion) -> Own {
        Own {
            mass: F::xyz(motion.inverse_mass),
            inertia: motion.inverse_inertia.0.map(F::xyz),
        }
    }

    #[inline(always)]
    fn times(&self, [push, turn]: &Wrench) -> Wrench {
        let ([a, b, c], [x, y, z, _]) = (self.inertia, turn.0);
        let turns = a * F::all(x) + b * F::all(y) + c * F::all(z);
        [self.mass * *push, turns]
    }
}

fn parts(v: &Wrench) -> [f32; WAYS] {
    let [[a, b, c, _], [d, e, f, _]] = v.map(|v| v.0);
    [a, b, c, d, e, f]
}

impl Ease {
    fn new(own: &Own) -> Ease {
        let moves = |v| [own.mass * F::xyz(v), F::ZERO];
        let turns = |i: usize| [F::ZERO, own.inertia[i]];
        Ease([
            moves(Vec3::X),
            moves(Vec3::Y),
            moves(Vec3::Z),
            turns(0),
            turns(1),
            turns(2),
        ])
    }

    fn times(&self, push: &Wrench) -> Wrench {
        let mut out = NOTHING;
        for (column, by) in self.0.iter().zip(parts(push)) {
            add(&mut out, column, by);
        }
        out
    }

    /// Takes away what a push along `v` did, whose own ease was the inverse of `mass`.
    fn hold(&mut self, v: &Wrench, mass: f32) {
        for (column, by) in self.0.iter_mut().zip(parts(v)) {
            add(column, v, -by * mass);
        }
    }
}

/// How easily a joint's pushes move what they push, each with the others, taken apart so that it can be solved for: a
/// lower triangle with ones in its diagonal, and the inverse of what is between it and its mirror.
#[derive(Default)]
struct Factor {
    lower: [[f32; MOST]; MOST],
    middle: [f32; MOST],
}

/// The most pushes that are solved as one: two joints that hold in every way.
const MOST: usize = 2 * WAYS;

/// A share of its own ease that a push is taken to have besides what others leave it. A frame of hinges in a plane holds itself more ways
/// than it needs, and a net that is stretched flat nearly so: what is left there is rounding, or so little that a push would grow without end. With this
/// each pass goes part of the way there, and where more is left it changes nothing that can be seen. A push does not sag for
/// it, for it counts only what the push is to change by.
const LEFT: f32 = 1e-4;

/// How far a joint is off, in metres or radians, when it gives the most, and how much then, as a share of its own ease.
/// Joints that can be kept are never so far off. Those that cannot all be kept would fling their bodies away.
const FAR: f32 = 0.1;
const GIVE: f32 = 2e-3;

/// How often a pass is gone over again for springs that come to the most that they push, and for stops that are met or left.
const SPENDS: usize = 4;

/// The most pushes in loops that are solved with the tree.
const CLOSED: usize = 48;

/// The least share of its own ease that a stop is solved with. Under it the locks have shut its way, or the body hangs far
/// from the joint: then it takes more passes, and does not push without end.
const SHUT: f32 = 1e-2;

/// The cosine of half the angle, 0.002 radians, by which a body of an island turns before what its joints' pushes do is worked out again.
/// Until then what is off changes as those pushes see the bodies go. Not where joints make loops: a net that is stretched flat gives by
/// what its links lean. Nor where a joint lets its bodies move apart, as a rope or a slider does: that changes what its pushes do though
/// nothing turns. Nor on an arm over [`FAR_OUT`].
const ASKEW: f32 = 0.999_999_5;
/// The square of how many times longer an arm is than what its body is spread over, by its inertia. At the end of a longer one a push that
/// is 0.002 radians aside turns the body by a hundredth of what it moves it.
const FAR_OUT: f32 = 2500.0;

/// How fast a load goes against what it lies on, in metres per second, when it is on its way and not about to rest.
const UNRESTED: f32 = 0.5;

impl Factor {
    /// Takes `with` apart. `own` is each push's ease before any joint held its bodies.
    fn take(
        &mut self,
        count: usize,
        own: impl Fn(usize) -> f32,
        slack: impl Fn(usize) -> f32,
        with: impl Fn(usize, usize) -> f32,
    ) {
        let mut between = [0.0; MOST];
        for i in 0..count {
            for j in 0..=i {
                let taken = (0..j).map(|k| self.lower[i][k] * between[k] * self.lower[j][k]);
                let left = with(i, j) - taken.sum::<f32>();
                if j < i {
                    self.lower[i][j] = left * self.middle[j];
                } else {
                    let left = left.max(slack(i)) + own(i) * LEFT;
                    (between[i], self.middle[i]) = (left, inverse(left));
                }
            }
        }
    }

    fn forward(&self, v: &mut [f32]) {
        for i in 0..v.len() {
            v[i] -= (0..i).map(|j| self.lower[i][j] * v[j]).sum::<f32>();
        }
    }

    /// The impulses that change the speeds by `v`.
    fn solve(&self, v: &mut [f32]) {
        self.forward(v);
        for i in (0..v.len()).rev() {
            let above: f32 = (i + 1..v.len()).map(|j| self.lower[j][i] * v[j]).sum();
            v[i] = v[i] * self.middle[i] - above;
        }
    }
}

/// The most pushes there are room for, in blocks of lanes.
const BLOCKS: usize = MOST / LANES;

/// The inverse of what a [`Factor`] took apart, by columns. It is gone through many times for each that it is made.
#[derive(Default)]
struct Inverse([[F; BLOCKS]; MOST]);

impl Inverse {
    fn of(&mut self, factor: &Factor, count: usize) {
        for (i, column) in self.0[..count].iter_mut().enumerate() {
            let mut v = [0.0; MOST];
            v[i] = 1.0;
            factor.solve(&mut v[..count]);
            let (lanes, _) = v.as_chunks::<LANES>();
            for (to, of) in column.iter_mut().zip(lanes) {
                *to = F(*of);
            }
        }
    }

    /// What it makes of `v`, in its place.
    #[inline(always)]
    fn solve(&self, v: &mut [f32; MOST], count: usize) {
        match count.div_ceil(LANES) {
            1 => self.solve_in::<1>(v, count),
            2 => self.solve_in::<2>(v, count),
            _ => self.solve_in::<BLOCKS>(v, count),
        }
    }

    #[inline(always)]
    fn solve_in<const N: usize>(&self, v: &mut [f32; MOST], count: usize) {
        let mut out = [F::ZERO; N];
        for (column, by) in self.0[..count].iter().zip(&*v) {
            let by = F::all(*by);
            for (out, column) in out.iter_mut().zip(column) {
                *out += *column * by;
            }
        }
        let (lanes, _) = v.as_chunks_mut::<LANES>();
        for (to, out) in lanes.iter_mut().zip(out) {
            *to = out.0;
        }
    }
}

/// How hard a pass holds.
#[derive(Clone, Copy)]
pub(super) struct Grip {
    /// How fast locks mend what is off, for each unit of it.
    pub rate: f32,
    /// How what is past a stop is pushed back, and how fast at the most.
    pub stop: Soft,
    pub push_speed: f32,
    /// How much of what presses a stop is friction.
    pub friction: f32,
    /// The substeps in a second.
    pub hurry: f32,
}

/// The joints between two bodies.
#[derive(Clone, Default)]
struct Plan {
    /// Where they are in `Ties::order`.
    rows: Range<usize>,
    bodies: [usize; 2],
    /// Whether it is in a loop. Else the rest of the tree hangs on the first of `bodies`.
    is_loop: bool,
    turn: usize,
    /// How many pushes they have.
    count: usize,
}

/// The same while they are solved. Of each list the first `count` mean something.
#[derive(Default)]
struct Link {
    rows: Range<usize>,
    bodies: [usize; 2],
    is_loop: bool,
    count: usize,
    factor: Factor,
    /// The same with nothing else that holds its bodies.
    alone: Factor,
    is_alone: bool,
    /// What a unit of each does to each of the bodies.
    pushes: [[Wrench; 2]; MOST],
    /// Each one's own ease, with its slack.
    own: [f32; MOST],
    slack: [f32; MOST],
    /// The slack of those that are locks.
    soft: [f32; MOST],
    /// The inverse of `factor`, and what the first body, held by what was taken away before, does for each speed that is asked
    /// of them. How much less they push for each push on that body is the same.
    inverse: Inverse,
    lifts: [Wrench; MOST],
    /// How much too fast the bodies may go in each way, by itself and for each unit that is pushed there.
    asks: [f32; MOST],
    gives: [f32; MOST],
    /// What each pushes, during a pass.
    impulses: [f32; MOST],
    /// What it is to push more, on the way there.
    more: [f32; MOST],
}

/// The pushes of loops, solved with the tree.
#[derive(Default)]
struct Closed {
    /// Each with its bodies, its own ease and its slack.
    pushes: Vec<([usize; 2], [Wrench; 2], f32, f32)>,
    /// How they move each other while the tree holds, by rows, taken apart as a [`Factor`] is.
    lower: Vec<f32>,
    middle: Vec<f32>,
    more: Vec<f32>,
}

impl Closed {
    /// Takes `lower` apart, of which the triangle is filled in.
    fn factor(&mut self) {
        let n = self.pushes.len();
        for i in 0..n {
            let (above, row) = self.lower.split_at_mut(i * n);
            for j in 0..i {
                // Times the middle once it is done.
                let other = &above[j * n..];
                row[j] -= (0..j).map(|k| row[k] * other[k]).sum::<f32>();
            }
            let mut left = row[i];
            for (between, middle) in row[..i].iter_mut().zip(&self.middle) {
                left -= *between * *between * middle;
                *between *= middle;
            }
            let own = self.pushes[i].2;
            self.middle[i] = inverse(left.max(0.0) + own * LEFT);
        }
    }

    /// The impulses that change the speeds by `more`, in its place.
    fn solve(&mut self) {
        let n = self.pushes.len();
        let v = &mut self.more;
        for i in 0..n {
            v[i] -= (0..i).map(|j| self.lower[i * n + j] * v[j]).sum::<f32>();
        }
        for i in (0..n).rev() {
            let above: f32 = (i + 1..n).map(|j| self.lower[j * n + i] * v[j]).sum();
            v[i] = v[i] * self.middle[i] - above;
        }
    }
}

/// How many links that are not taken away yet a body has, and all of their numbers in one: the last one's when it is alone.
#[derive(Clone, Copy, Default)]
struct Left {
    links: u32,
    which: usize,
}

/// The joints while a tick is solved.
#[derive(Default)]
pub(super) struct Ties {
    rows: Vec<Row>,
    /// The bodies of each row, those that hold nothing up last, and which it is: in order, so that those between the same
    /// two are together.
    order: Vec<([usize; 2], usize)>,
    /// Those in loops, then the others as they are taken away.
    plans: Vec<Plan>,
    links: Vec<Link>,
    loops: usize,
    /// The first of the loops that are solved with the tree, and their pushes.
    first: usize,
    closed: Closed,
    /// The bodies on joints, each after the lowest one that it hangs together with. A fixed one is there for all that hangs on it.
    tied: Vec<(u32, u32)>,
    /// What hangs together, each by itself, or all in one where there are loops.
    webs: Vec<Web>,
    /// How fast they go, during a pass.
    now: Vec<Wrench>,
    // For each body.
    left: Vec<Left>,
    /// What pushes make of it, by itself and with what was taken away before.
    free: Vec<Own>,
    /// Whether one hangs on an arm that is long for it.
    is_far_out: bool,
    /// How each had turned when that was worked out.
    seen: Vec<Quat>,
    eases: Vec<Ease>,
    changes: Vec<Wrench>,
    pulls: Vec<f32>,
    // For each link, and where it is in the order.
    is_done: Vec<bool>,
    turns: Vec<usize>,
    /// The bodies that are harder to turn for this tick, with their own inverse inertia.
    braced: Vec<(u32, Vec3)>,
    /// For each body, the lowest that it hangs together with, and what all of those weigh.
    heads: Vec<u32>,
    weights: Vec<f32>,
    /// The joints, by the lowest body that each hangs together with.
    webbed: Vec<(u32, u32)>,
}

/// Joints and bodies that hang together, and nothing else with them but what they touch: where they are in the lists of [`Ties`].
#[derive(Clone, Default)]
struct Web {
    links: Range<usize>,
    rows: Range<usize>,
    tied: Range<usize>,
}

/// The lowest body of what `b` hangs together with.
fn head(heads: &mut [u32], mut b: u32) -> u32 {
    while heads[b as usize] != b {
        heads[b as usize] = heads[heads[b as usize] as usize];
        b = heads[b as usize];
    }
    b
}

/// How pushes move each other where the bodies have `eases`, into `factor`, and what each does to each body, into `moves`. The three lists
/// are their own eases, their slacks, and the slacks of those that are locks.
fn take_apart(
    pushes: &[[Wrench; 2]],
    [own, slack, soft]: [&[f32; MOST]; 3],
    eases: &[Ease; 2],
    factor: &mut Factor,
    moves: [&mut [Wrench; MOST]; 2],
) {
    let [first, second] = moves;
    for (i, [a, b]) in pushes.iter().enumerate() {
        first[i] = eases[0].times(a);
        second[i] = eases[1].times(b);
    }
    let with = |i: usize, j: usize| {
        let [a, b] = &pushes[i];
        let slack = if i == j { slack[i] } else { 0.0 };
        dot(a, &first[j]) + dot(b, &second[j]) + slack
    };
    factor.take(pushes.len(), |i| own[i], |i| soft[i], with);
}

impl Link {
    /// Takes in what `plan` says, in the place of whatever was here.
    fn take(&mut self, plan: &Plan) {
        self.rows.clone_from(&plan.rows);
        (self.bodies, self.is_loop, self.count) = (plan.bodies, plan.is_loop, plan.count);
    }

    /// Takes the pushes as they are now, though what they do was worked out a little before.
    fn turn(&mut self, order: &[([usize; 2], usize)], rows: &[Row]) {
        let mut i = 0;
        for (_, row) in &order[self.rows.clone()] {
            let row = &rows[*row];
            for lock in row.locks() {
                self.pushes[i] = self.sides(row, &lock.push);
                i += 1;
            }
        }
    }

    /// What a unit of a row's `push` does to each of its bodies.
    fn sides(&self, row: &Row, push: &Push) -> [Wrench; 2] {
        let first = usize::from(row.bodies[0] != self.bodies[0]);
        [push.on[first], push.on[1 - first]]
    }

    /// Works out how its bodies go for each push, and takes that from what is left of the first body's ease.
    fn factor(
        &mut self,
        order: &[([usize; 2], usize)],
        rows: &mut [Row],
        eases: &mut [Ease],
        free: &[Own],
    ) {
        let bodies = self.bodies;
        let n = self.count;
        let mut i = 0;
        for (_, row) in &order[self.rows.clone()] {
            for lock in rows[*row].locks_mut().iter_mut().filter(|l| !l.is_spring) {
                let far = (lock.off.abs() / FAR).min(1.0);
                // By the masses alone, or a body at the end of a long arm would come off.
                let own = match lock.push.is_twist() {
                    true => lock.push.ease(),
                    false => lock.push.straight_ease(),
                };
                lock.slack = own * far * GIVE;
            }
            let row = &rows[*row];
            for lock in row.locks() {
                let push = self.sides(row, &lock.push);
                let slack = lock.gives();
                self.own[i] = lock.push.ease() + slack;
                (self.pushes[i], self.slack[i]) = (push, slack);
                self.soft[i] = if lock.is_spring { 0.0 } else { slack };
                i += 1;
            }
        }
        self.is_alone = false;
        if self.is_loop {
            self.stand_alone(order, rows, free);
            return;
        }
        let mut moves = [NOTHING; MOST];
        take_apart(
            &self.pushes[..n],
            [&self.own, &self.slack, &self.soft],
            &bodies.map(|b| eases[b]),
            &mut self.factor,
            [&mut moves, &mut [NOTHING; MOST]],
        );
        self.inverse.of(&self.factor, n);
        for (lift, column) in self.lifts[..n].iter_mut().zip(&self.inverse.0) {
            *lift = NOTHING;
            for (moves, by) in moves[..n].iter().zip(column.iter().flat_map(|c| c.0)) {
                add(lift, moves, by);
            }
        }
        let ease = &mut eases[bodies[0]];
        let mut held = moves;
        for i in 0..n {
            for j in 0..i {
                let was = held[j];
                add(&mut held[i], &was, -self.factor.lower[i][j]);
            }
            ease.hold(&held[i], self.factor.middle[i]);
        }
    }

    /// Works out how its bodies go for each push, and for each stop, when nothing else holds them. That is left until a stop has
    /// something to do.
    fn stand_alone(&mut self, order: &[([usize; 2], usize)], rows: &mut [Row], free: &[Own]) {
        if self.is_alone {
            return;
        }
        self.is_alone = true;
        let free = self.bodies.map(|b| Ease::new(&free[b]));
        let mut moves = [[NOTHING; MOST]; 2];
        let [first, second] = &mut moves;
        take_apart(
            &self.pushes[..self.count],
            [&self.own, &self.slack, &self.soft],
            &free,
            &mut self.alone,
            [first, second],
        );
        self.free_stops(order, rows, &free, &moves);
    }

    /// Works out how the stops of each of its joints move each other while its locks hold.
    fn free_stops(
        &self,
        order: &[([usize; 2], usize)],
        rows: &mut [Row],
        eases: &[Ease; 2],
        moves: &[[Wrench; MOST]; 2],
    ) {
        let n = self.count;
        // With the joint's own locks and no others, for only those are put right after a stop. By what all the others hold a stop would
        // push more than it can answer for, and two of them one body to and fro without end.
        for (_, row) in &order[self.rows.clone()] {
            let row = &mut rows[*row];
            let pushes: [_; WAYS] = std::array::from_fn(|k| match row.stops().get(k) {
                Some(stop) => self.sides(row, &stop.push),
                None => [NOTHING; 2],
            });
            let stops = row.stops_mut();
            let mut taken = [[0.0; MOST]; WAYS];
            for (push, taken) in pushes[..stops.len()].iter().zip(&mut taken) {
                for (i, taken) in taken[..n].iter_mut().enumerate() {
                    *taken = dot(&push[0], &moves[0][i]) + dot(&push[1], &moves[1][i]);
                }
                self.alone.forward(&mut taken[..n]);
            }
            for j in 0..stops.len() {
                let stirs = [0, 1].map(|side| eases[side].times(&pushes[j][side]));
                for i in 0..stops.len() {
                    let own = dot(&pushes[i][0], &stirs[0]) + dot(&pushes[i][1], &stirs[1]);
                    let both = taken[i].iter().zip(&taken[j]).zip(&self.alone.middle);
                    let left = own - both.map(|((a, b), by)| a * b * by).sum::<f32>();
                    stops[i].with[j] = if i == j { left.max(own * SHUT) } else { left };
                }
            }
        }
    }

    /// Reads what the joints ask for, when what is off is to be mended as `grip` has it, and what they push.
    fn load(&mut self, order: &[([usize; 2], usize)], rows: &[Row], grip: &Grip) {
        let rows = order[self.rows.clone()].iter().map(|(_, row)| &rows[*row]);
        for (i, lock) in rows.flat_map(Row::locks).enumerate() {
            (self.asks[i], self.gives[i]) = lock.asks(grip);
            self.impulses[i] = lock.impulse;
        }
    }

    /// Writes what they push.
    fn unload(&self, order: &[([usize; 2], usize)], rows: &mut [Row]) {
        let mut impulses = self.impulses.iter();
        for (_, row) in &order[self.rows.clone()] {
            for (lock, impulse) in rows[*row].locks_mut().iter_mut().zip(&mut impulses) {
                lock.impulse = *impulse;
            }
        }
    }

    /// Sets `more` to how much too slow the bodies would be in each way if they stood still.
    #[inline(always)]
    fn ask(&mut self) {
        for i in 0..self.count {
            self.more[i] = -(self.asks[i] + self.gives[i] * self.impulses[i]);
        }
    }

    /// The same as they go.
    fn wrong(&mut self, speeds: &[Wrench]) {
        self.ask();
        let [a, b] = self.bodies.map(|b| speeds[b]);
        for (more, push) in self.more[..self.count].iter_mut().zip(&self.pushes) {
            *more -= dot(&push[0], &a) + dot(&push[1], &b);
        }
    }

    /// Pushes by `more`.
    fn give(&mut self, free: &[Own], speeds: &mut [Wrench]) {
        let mut pushed = [NOTHING; 2];
        for (i, push) in self.pushes[..self.count].iter().enumerate() {
            self.impulses[i] += self.more[i];
            for (pushed, push) in pushed.iter_mut().zip(push) {
                add(pushed, push, self.more[i]);
            }
        }
        for (b, pushed) in self.bodies.iter().zip(&pushed) {
            add(&mut speeds[*b], &free[*b].times(pushed), 1.0);
        }
    }

    /// Makes its own locks hold, whatever the others do.
    fn hold_alone(&mut self, free: &[Own], speeds: &mut [Wrench]) {
        self.wrong(speeds);
        self.alone.solve(&mut self.more[..self.count]);
        self.give(free, speeds);
    }
}

/// Solves the tree for the speeds that its links' `more` has, less how fast `changes` has the bodies go, and leaves in it what they are to
/// push. Leaves in `changes` all that they push each body.
fn hang(tree: &mut [Link], tied: &[(u32, u32)], changes: &mut [Wrench]) {
    // From the ends in: what each would push if it were the last, and what that makes of the body that stays.
    for link in tree.iter_mut() {
        let [mut stays, goes] = link.bodies.map(|b| changes[b]);
        let n = link.count;
        let mut lifted = NOTHING;
        for ((more, push), lift) in link.more[..n].iter_mut().zip(&link.pushes).zip(&link.lifts) {
            *more -= dot(&push[0], &stays) + dot(&push[1], &goes);
            add(&mut lifted, lift, *more);
        }
        add(&mut stays, &lifted, 1.0);
        changes[link.bodies[0]] = stays;
        link.inverse.solve(&mut link.more, n);
    }
    // And back: less what those farther in push. The changes are pushes now.
    for (_, b) in tied {
        changes[*b as usize] = NOTHING;
    }
    for link in tree.iter_mut().rev() {
        let [mut stays, mut goes] = link.bodies.map(|b| changes[b]);
        let pushed = stays;
        let pushes = link.pushes.iter().zip(&link.lifts);
        for (more, (push, lift)) in link.more[..link.count].iter_mut().zip(pushes) {
            *more -= dot(lift, &pushed);
            add(&mut stays, &push[0], *more);
            add(&mut goes, &push[1], *more);
        }
        changes[link.bodies[0]] = stays;
        changes[link.bodies[1]] = goes;
    }
}

impl Ties {
    /// Makes the bodies that joints pull at too hard for how light they are harder to turn.
    ///
    /// A body that is pulled at both ends is a string: turned a little, the pull turns it back, and the faster the
    /// lighter it is. What it swings by in less than a few substeps no step can follow, and it would swing up, as the links of a
    /// chain with a heavy load do. So for the tick each of its axes has at least the inertia with which the pull turns it
    /// back by about as much in a substep as it turns.
    pub fn brace(&mut self, joints: &[Joint], bodies: &mut [Body], h: f32) {
        self.braced.clear();
        if joints.is_empty() {
            return;
        }
        self.pulls.clear();
        self.pulls.resize(bodies.len(), 0.0);
        for joint in joints {
            let [x, y, z, ..] = joint.held.locks;
            let [u, v, w, ..] = joint.held.motors;
            let push = turned(joint.frames[0], Vec3::new(x + u, y + v, z + w));
            for (side, forward) in [(0, -1.0), (1, 1.0)] {
                let pull = joint.arms[side].dot(push) * forward;
                self.pulls[joint.bodies[side] as usize] += pull.max(0.0);
            }
        }
        for (i, (body, pull)) in bodies.iter_mut().zip(&self.pulls).enumerate() {
            // The faintest of pulls has no `1 / x`, and asks for nothing.
            let least = pull * h;
            let own = body.inverse_inertia;
            if own.x.max(own.y).max(own.z) * least > 1.0 {
                let most = inverse(least);
                self.braced.push((i as u32, own));
                body.inverse_inertia = Vec3::new(own.x.min(most), own.y.min(most), own.z.min(most));
            }
        }
    }

    /// Gives them their own again.
    pub fn release(&self, bodies: &mut [Body]) {
        for (i, own) in &self.braced {
            bodies[*i as usize].inverse_inertia = *own;
        }
    }

    /// Whether anything on joints has something on it, or beside it, that weighs over `most` times what all that hangs together
    /// there does. Not while it falls or drives on: the passes that this is for only matter to what is to rest.
    pub fn is_laden(&mut self, bodies: &[Body], manifolds: &[Manifold], most: f32) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let weight = |b: usize| {
            let light = bodies[b].inverse_mass;
            inverse(light.x.max(light.y).max(light.z))
        };
        self.weights.clear();
        self.weights.resize(bodies.len(), 0.0);
        for b in self.tied.iter().map(|(_, b)| *b as usize) {
            self.weights[self.heads[b] as usize] += weight(b);
        }
        for m in manifolds.iter().filter(|m| m.count > 0) {
            let two = m.bodies.map(|b| b as usize);
            let [a, b] = two.map(|b| bodies[b].linear);
            if (b - a).length() > UNRESTED {
                continue;
            }
            if two.iter().any(|b| bodies[*b].is_fixed()) {
                continue;
            }
            let [a, b] = two.map(|b| {
                let whole = self.weights[self.heads[b] as usize];
                // One on no joint counts by itself.
                (whole > 0.0, if whole > 0.0 { whole } else { weight(b) })
            });
            if (a.0 && b.1 > most * a.1) || (b.0 && a.1 > most * b.1) {
                return true;
            }
        }
        false
    }

    /// How easily a push moves a body, and how easily a twist turns it about any axis, whichever way it lies.
    fn lightness(&self, body: &Body, i: u32) -> [f32; 2] {
        let braced = self.braced.binary_search_by_key(&i, |(b, _)| *b);
        let own = braced.map_or(body.inverse_inertia, |at| self.braced[at].1);
        // Over the axes that it moves along or turns about at all.
        let mean = |v: Vec3| {
            let each = [v.x, v.y, v.z].map(inverse);
            let count = each.iter().filter(|x| **x > 0.0).count();
            count as f32 * inverse(each.iter().sum())
        };
        [mean(body.inverse_mass), mean(own)]
    }

    /// Takes in `joints` and puts them in order. A substep is `h` seconds.
    pub fn begin(
        &mut self,
        joints: &[Joint],
        bodies: &[Body],
        motions: &[Motion],
        h: f32,
        brake: f32,
    ) {
        let mut count = 0;
        self.tied.clear();
        self.webs.clear();
        self.webbed.clear();
        self.heads.clear();
        self.heads.extend(0..bodies.len() as u32);
        let moving = |joint: &Joint| joint.bodies.map(|b| !bodies[b as usize].is_fixed());
        for joint in joints.iter().filter(|j| moving(j) == [true; 2]) {
            let [a, b] = joint.bodies.map(|b| head(&mut self.heads, b));
            self.heads[a.max(b) as usize] = a.min(b);
        }
        // Each points to a lower one, so by now that one points to the lowest.
        for b in 0..bodies.len() {
            self.heads[b] = self.heads[self.heads[b] as usize];
        }
        for (i, joint) in joints.iter().enumerate() {
            let is_moving = moving(joint);
            if is_moving != [false; 2] {
                let by = joint.bodies[usize::from(!is_moving[0])];
                self.webbed.push((self.heads[by as usize], i as u32));
            }
        }
        self.webbed.sort_unstable();
        self.order.clear();
        self.plans.clear();
        self.loops = 0;
        self.is_far_out = false;
        for i in self.webbed.iter().map(|(_, i)| *i as usize) {
            let joint = &joints[i];
            let is_fixed = moving(joint).map(|m| !m);
            let light = joint.bodies.map(|b| self.lightness(&bodies[b as usize], b));
            let light = joint.lightness(light);
            // They are large, so they are written where they stay.
            if self.rows.len() == count {
                self.rows.push(Row::default());
            }
            let row = &mut self.rows[count];
            row.take((i, joint), bodies, motions, h, brake, light);
            self.is_far_out |= (joint.bodies.iter().zip(&joint.arms)).any(|(b, arm)| {
                let body = &bodies[*b as usize];
                let [moves, turns] =
                    [body.inverse_mass, body.inverse_inertia].map(|v| v.x.max(v.y).max(v.z));
                arm.dot(*arm) * turns > FAR_OUT * moves
            });
            let [a, b] = row.bodies;
            let is_turned = is_fixed[0] || (!is_fixed[1] && b < a);
            let two = if is_turned { [b, a] } else { [a, b] };
            self.order.push((two, count));
            count += 1;
        }
        self.rows.truncate(count);
        if self.rows.is_empty() {
            return;
        }
        self.order.sort_unstable();
        self.left.clear();
        self.left.resize(bodies.len(), Left::default());
        for ((web, _), row) in self.webbed.iter().zip(&self.rows) {
            self.tied.extend(row.bodies.map(|b| (*web, b as u32)));
        }
        self.tied.sort_unstable();
        self.tied.dedup();
        self.now.resize(bodies.len(), NOTHING);
        self.eases.resize(bodies.len(), Ease::default());
        self.free.resize(bodies.len(), Own::default());
        self.seen.resize(bodies.len(), Quat::IDENTITY);
        self.changes.resize(bodies.len(), NOTHING);
        for (i, (two, row)) in self.order.iter().enumerate() {
            let count = self.rows[*row].locks().len();
            if let Some(last) = self.plans.last_mut()
                && last.bodies == *two
                && last.count + count <= MOST
            {
                last.count += count;
                last.rows.end = i + 1;
                continue;
            }
            self.plans.push(Plan {
                rows: i..i + 1,
                bodies: *two,
                count,
                ..Plan::default()
            });
        }
        self.is_done.clear();
        self.is_done.resize(self.plans.len(), false);
        self.turns.clear();
        self.turns.resize(self.plans.len(), 0);
        let mut turn = 0;
        for (i, link) in self.plans.iter().enumerate() {
            if bodies[link.bodies[1]].is_fixed() {
                self.is_done[i] = true;
                self.turns[i] = turn;
                turn += 1;
                continue;
            }
            for b in link.bodies {
                self.left[b].links += 1;
                self.left[b].which ^= i;
            }
        }
        let mut last = self.plans.len();
        let mut next = 0;
        loop {
            // From each body that has one left, on along the tree.
            while next < bodies.len() {
                let mut body = next;
                next += 1;
                while self.left[body].links == 1 {
                    let i = self.left[body].which;
                    let link = &mut self.plans[i];
                    if link.bodies[0] == body {
                        link.bodies.swap(0, 1);
                    }
                    body = link.bodies[0];
                    self.take(i, turn);
                    turn += 1;
                }
            }
            let Some(i) = self.is_done[..last].iter().rposition(|d| !d) else {
                break;
            };
            self.plans[i].is_loop = true;
            self.take(i, 0);
            (last, next) = (i, 0);
            self.loops += 1;
        }
        for (link, turn) in self.plans.iter_mut().zip(&self.turns) {
            link.turn = *turn;
        }
        let heads = &self.heads;
        // The one that is held is no fixed one.
        let of = |l: &Plan| {
            let [a, b] = l.bodies.map(|b| (bodies[b].is_fixed(), b));
            heads[a.min(b).1]
        };
        self.plans
            .sort_unstable_by_key(|l| (!l.is_loop, of(l), l.turn, l.rows.start));
        if self.loops > 0 {
            self.webs.push(Web {
                links: 0..self.plans.len(),
                rows: 0..self.rows.len(),
                tied: 0..self.tied.len(),
            });
        } else {
            let mut at = Web::default();
            while at.links.end < self.plans.len() {
                let web = of(&self.plans[at.links.end]);
                let links = self.plans[at.links.end..].iter();
                let links = links.take_while(|l| of(l) == web).count();
                let rows = self.webbed[at.rows.end..].iter();
                let rows = rows.take_while(|(w, _)| *w == web).count();
                let tied = self.tied[at.tied.end..].iter();
                let tied = tied.take_while(|(w, _)| *w == web).count();
                let after = |range: &Range<usize>, count: usize| range.end..range.end + count;
                at = Web {
                    links: after(&at.links, links),
                    rows: after(&at.rows, rows),
                    tied: after(&at.tied, tied),
                };
                self.webs.push(at.clone());
            }
        }
        let last = self
            .webs
            .last()
            .map(|w| (w.links.end, w.rows.end, w.tied.end));
        let all = (self.plans.len(), self.rows.len(), self.tied.len());
        debug_assert_eq!(last, Some(all), "a joint is in no web");
        self.first = self.loops;
        let mut room = CLOSED;
        while self.first > 0 && self.plans[self.first - 1].count <= room {
            self.first -= 1;
            room -= self.plans[self.first].count;
        }
        self.links.resize_with(self.plans.len(), Link::default);
        for (link, plan) in self.links.iter_mut().zip(&self.plans) {
            link.take(plan);
        }
        for web in 0..self.webs.len() {
            self.press(web);
            self.factor(web, motions);
        }
    }

    /// Has the stops that are pressed solved with the locks. Returns whether any came in.
    ///
    /// None do where there are loops. A stop in a ring may hold what the rest of the ring holds too, and of 600 rings of limbs with limits
    /// that spun in space 42 gained energy without end by it, and 13 when only stops outside of the ring came in.
    fn press(&mut self, web: usize) -> bool {
        if self.loops > 0 {
            return false;
        }
        let mut is_other = false;
        for link in &mut self.links[self.webs[web].links.clone()] {
            for (_, row) in &self.order[link.rows.clone()] {
                let came = self.rows[*row].press(MOST - link.count);
                link.count += came;
                is_other |= came > 0;
            }
        }
        is_other
    }

    /// Lets go of the stops that would pull. Returns whether any did.
    fn let_go(&mut self, web: usize) -> bool {
        let mut is_other = false;
        for link in &mut self.links[self.webs[web].links.clone()] {
            for (_, row) in &self.order[link.rows.clone()] {
                let went = self.rows[*row].let_go(&mut self.now);
                link.count -= went;
                is_other |= went > 0;
            }
        }
        is_other
    }

    fn take(&mut self, i: usize, turn: usize) {
        self.is_done[i] = true;
        self.turns[i] = turn;
        for b in self.plans[i].bodies {
            self.left[b].links -= 1;
            self.left[b].which ^= i;
        }
    }

    /// Works out what the joints make of their bodies as they are now.
    fn factor(&mut self, web: usize, motions: &[Motion]) {
        for b in self.tied[self.webs[web].tied.clone()]
            .iter()
            .map(|(_, b)| *b as usize)
        {
            self.free[b] = Own::new(&motions[b]);
            self.seen[b] = motions[b].turn;
        }
        self.weigh(web);
    }

    /// The same, for bodies that did not move.
    fn weigh(&mut self, web: usize) {
        let web = self.webs[web].clone();
        for b in self.tied[web.tied].iter().map(|(_, b)| *b as usize) {
            self.eases[b] = Ease::new(&self.free[b]);
        }
        for link in &mut self.links[web.links] {
            link.factor(&self.order, &mut self.rows, &mut self.eases, &self.free);
        }
        if self.loops > 0 {
            self.close();
        }
    }

    /// Works out how the pushes of the loops move each other while the tree holds.
    fn close(&mut self) {
        let (loops, tree) = self.links.split_at_mut(self.loops);
        let closed = &mut self.closed;
        closed.pushes.clear();
        for link in &loops[self.first..] {
            let pushes = link.pushes.iter().zip(&link.own).zip(&link.slack);
            let pushes = pushes.map(|((push, own), slack)| (link.bodies, *push, *own, *slack));
            closed.pushes.extend(pushes.take(link.count));
        }
        let n = closed.pushes.len();
        if n == 0 {
            return;
        }
        for v in [&mut closed.middle, &mut closed.more] {
            v.clear();
            v.resize(n, 0.0);
        }
        closed.lower.clear();
        closed.lower.resize(n * n, 0.0);
        for j in 0..n {
            let (bodies, push, _, slack) = closed.pushes[j];
            for link in tree.iter_mut() {
                link.more = [0.0; MOST];
                for (side, b) in link.bodies.iter().enumerate() {
                    let Some(of) = bodies.iter().position(|o| o == b) else {
                        continue;
                    };
                    let goes = self.free[*b].times(&push[of]);
                    for (more, push) in link.more[..link.count].iter_mut().zip(&link.pushes) {
                        *more -= dot(&push[side], &goes);
                    }
                }
            }
            for (_, b) in &self.tied {
                self.changes[*b as usize] = NOTHING;
            }
            hang(tree, &self.tied, &mut self.changes);
            for (b, push) in bodies.iter().zip(&push) {
                add(&mut self.changes[*b], push, 1.0);
            }
            for (i, (bodies, push, ..)) in closed.pushes.iter().enumerate().skip(j) {
                let goes = [0, 1].map(|side: usize| {
                    let b = bodies[side];
                    dot(&push[side], &self.free[b].times(&self.changes[b]))
                });
                let slack = if i == j { slack } else { 0.0 };
                closed.lower[i * n + j] = goes[0] + goes[1] + slack;
            }
        }
        closed.factor();
    }

    pub fn warm_start(&mut self, speeds: &mut [Speed]) {
        self.read(speeds);
        for row in &mut self.rows {
            row.warm_start(&mut self.now);
        }
        self.write(speeds);
    }

    fn read(&mut self, speeds: &[Speed]) {
        for b in self.tied.iter().map(|(_, b)| *b as usize) {
            self.now[b] = speeds[b].wrench();
        }
    }

    fn write(&self, speeds: &mut [Speed]) {
        for b in self.tied.iter().map(|(_, b)| *b as usize) {
            speeds[b] = Speed::of(&self.now[b]);
        }
    }

    /// Takes back what joints that cannot all be kept made of their bodies. Those that go faster than any body may, and
    /// than as the tick began, go on as they did then, and every joint's pushes begin anew. One that only turns faster is
    /// slowed to the most that it may, for a motor or the ground brings a wheel there and its axle is to hold it.
    pub fn calm(&mut self, bodies: &[Body], speeds: &mut [Speed]) {
        let mut is_wild = false;
        for b in self.tied.iter().map(|(_, b)| *b as usize) {
            let (body, speed) = (&bodies[b], &mut speeds[b]);
            let (most, size) = (body.angular.length().max(WHIRL), speed.angular.length());
            if size > most {
                speed.angular *= most / size;
            }
            let is_calm =
                speed.linear.length() <= body.linear.length().max(FASTEST) && size.is_finite();
            if !is_calm {
                (speed.linear, speed.angular) = (body.linear, body.angular);
                is_wild = true;
            }
        }
        if is_wild {
            self.rows.iter_mut().for_each(Row::forget);
        }
    }

    /// Notes where the springs are as a substep begins.
    pub fn note(&mut self) {
        self.rows.iter_mut().for_each(Row::begin);
    }

    /// Works out again what is off, from where the bodies are. They got there at `speeds` in a substep of `h` seconds.
    pub fn look(&mut self, joints: &[Joint], motions: &[Motion], speeds: &[Speed], h: f32) {
        if self.rows.is_empty() {
            return;
        }
        self.read(speeds);
        for i in 0..self.webs.len() {
            let web = self.webs[i].clone();
            let mut tied = self.tied[web.tied].iter().map(|(_, b)| *b as usize);
            let rows = &mut self.rows[web.rows];
            let is_askew = self.is_far_out
                || self.loops > 0
                || rows.iter().any(|r| joints[r.joint()].may_part())
                || tied.any(|b| self.seen[b].dot(motions[b].turn).abs() < ASKEW);
            if is_askew {
                for row in rows {
                    row.look(&joints[row.joint()], motions);
                }
                self.press(i);
                self.factor(i, motions);
                continue;
            }
            for row in rows {
                row.slide(&joints[row.joint()], motions, &self.now, h);
            }
            let is_other = self.press(i);
            for link in &mut self.links[web.links] {
                link.turn(&self.order, &self.rows);
            }
            if is_other {
                self.weigh(i);
            }
        }
    }

    /// One pass over the stops, the loops and the tree. A substep is `h` seconds.
    pub fn pass(&mut self, speeds: &mut [Speed], grip: &Grip, h: f32) {
        if self.rows.is_empty() {
            return;
        }
        self.read(speeds);
        for web in 0..self.webs.len() {
            self.pass_web(web, grip, h);
        }
        self.write(speeds);
    }

    fn pass_web(&mut self, web: usize, grip: &Grip, h: f32) {
        self.pass_now(web, grip, h);
        // What a spring that is at its most no longer does the joints are to do, so they are solved again without it. One that has
        // more than it needs comes back only at first, or two could take turns.
        for i in 0..SPENDS {
            // One that was met just now is solved with the locks at once, or the bodies come off it faster than they came.
            let came = i == 0 && self.press(web);
            if !(self.spend(web, i == 0) | self.let_go(web) | came) {
                break;
            }
            self.weigh(web);
            self.pass_now(web, grip, h);
        }
    }

    /// Keeps every spring to the most that it pushes. Returns whether that changed what any does.
    /// Only with `or_back` may one that was spent push less again.
    fn spend(&mut self, web: usize, or_back: bool) -> bool {
        let mut is_other = false;
        for row in self.rows[self.webs[web].rows.clone()]
            .iter_mut()
            .filter(|r| r.is_limited)
        {
            is_other |= row.spend(&mut self.now, or_back);
        }
        is_other
    }

    fn pass_now(&mut self, web: usize, grip: &Grip, h: f32) {
        let web = self.webs[web].clone();
        for link in &mut self.links[web.links.clone()] {
            link.load(&self.order, &self.rows, grip);
        }
        self.pass_loaded(&web, grip, h);
        for link in &self.links[web.links] {
            link.unload(&self.order, &mut self.rows);
        }
    }

    fn pass_loaded(&mut self, web: &Web, grip: &Grip, h: f32) {
        // A stop is solved for how its joint's locks hold it, so they must hold before it, and again before the next joint's.
        for row in &mut self.rows[web.rows.clone()] {
            row.rub(&mut self.now, grip.friction);
        }
        let mut is_held = false;
        if self.rows[web.rows.clone()]
            .iter()
            .any(|r| !r.stops().is_empty())
        {
            self.hold(web);
            is_held = true;
            for link in &mut self.links[web.links.clone()] {
                for (_, row) in &self.order[link.rows.clone()] {
                    if self.rows[*row].is_idle(&self.now, h) {
                        continue;
                    }
                    is_held = false;
                    link.stand_alone(&self.order, &mut self.rows, &self.free);
                    self.rows[*row].stop(&mut self.now, grip, h);
                    link.hold_alone(&self.free, &mut self.now);
                }
            }
        }
        for link in &mut self.links[..self.first] {
            link.hold_alone(&self.free, &mut self.now);
        }
        if !is_held || self.first > 0 {
            self.hold(web);
        }
        let loops = &mut self.links[self.first..self.loops];
        if loops.is_empty() {
            return;
        }
        let mut more = &mut self.closed.more[..];
        for link in loops.iter_mut() {
            link.wrong(&self.now);
            let (these, rest) = more.split_at_mut(link.count);
            these.copy_from_slice(&link.more[..link.count]);
            more = rest;
        }
        self.closed.solve();
        let mut more = &self.closed.more[..];
        for link in loops {
            let (these, rest) = more.split_at(link.count);
            link.more[..link.count].copy_from_slice(these);
            link.give(&self.free, &mut self.now);
            more = rest;
        }
        self.hold(web);
    }

    /// Solves the tree.
    fn hold(&mut self, web: &Web) {
        let tree = &mut self.links[web.links.start.max(self.loops)..web.links.end];
        let tied = &self.tied[web.tied.clone()];
        for link in tree.iter_mut() {
            link.ask();
        }
        for b in tied.iter().map(|(_, b)| *b as usize) {
            self.changes[b] = self.now[b];
        }
        hang(tree, tied, &mut self.changes);
        for link in tree.iter_mut() {
            for (impulse, more) in link.impulses[..link.count].iter_mut().zip(&link.more) {
                *impulse += more;
            }
        }
        for b in tied.iter().map(|(_, b)| *b as usize) {
            add(&mut self.now[b], &self.free[b].times(&self.changes[b]), 1.0);
        }
    }

    /// Whether any joint closes a loop: those get to where they hold in small steps, so a pass that changes little is not the last
    /// that is needed.
    pub fn has_loops(&self) -> bool {
        self.loops > 0
    }

    /// Ends a substep: adds what was pushed in it to the tick's.
    pub fn tally(&mut self) {
        self.rows.iter_mut().for_each(Row::tally);
    }

    pub fn store(&self, joints: &mut [Joint]) {
        self.rows.iter().for_each(|r| r.store(joints));
    }
}
