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

use euc_math::Vec3;

use super::contact::Push;
use super::joint::{Joint, Row, WAYS};
use super::motion::{Body, Motion, Speed};
use super::{inverse, turned, Soft};

/// A change of velocity and turning, or a push and what it turns.
type Wrench = [Vec3; 2];

fn dot(a: &Wrench, b: &Wrench) -> f32 {
    a[0].dot(b[0]) + a[1].dot(b[1])
}

fn add(to: &mut Wrench, v: &Wrench, by: f32) {
    to[0] += v[0] * by;
    to[1] += v[1] * by;
}

/// What pushes and turns make of a body that joints hold: its inverse mass and inertia, and what they do to each
/// other. By columns.
#[derive(Clone, Copy, Default)]
struct Ease([Wrench; WAYS]);

fn parts(v: &Wrench) -> [f32; WAYS] {
    [v[0].x, v[0].y, v[0].z, v[1].x, v[1].y, v[1].z]
}

impl Ease {
    fn new(motion: &Motion) -> Ease {
        let m = motion.inverse_mass;
        let turns = |axis| [Vec3::ZERO, motion.inverse_inertia.times(axis)];
        Ease([
            [Vec3::X * m.x, Vec3::ZERO],
            [Vec3::Y * m.y, Vec3::ZERO],
            [Vec3::Z * m.z, Vec3::ZERO],
            turns(Vec3::X),
            turns(Vec3::Y),
            turns(Vec3::Z),
        ])
    }

    fn times(&self, push: &Wrench) -> Wrench {
        let mut out = [Vec3::ZERO; 2];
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
struct Factor {
    lower: [[f32; MOST]; MOST],
    middle: [f32; MOST],
}

/// The most pushes that are solved as one: two joints that hold in every way.
const MOST: usize = 2 * WAYS;

/// The share of a push's own ease that must be left once others have had theirs. Under it they do all that it could, but
/// for rounding, and it does nothing. A frame of hinges in a plane holds itself more ways than it needs.
const LEFT: f32 = 1e-5;

/// The most pushes in loops that are solved with the tree.
const CLOSED: usize = 48;

/// The same for a stop, which the locks may have shut already.
const SHUT: f32 = 1e-2;

impl Factor {
    /// `own` is each push's ease before any joint held its bodies.
    fn new(count: usize, own: impl Fn(usize) -> f32, with: impl Fn(usize, usize) -> f32) -> Factor {
        let mut out = Factor {
            lower: [[0.0; MOST]; MOST],
            middle: [0.0; MOST],
        };
        let mut between = [0.0; MOST];
        for i in 0..count {
            for j in 0..=i {
                let taken = (0..j).map(|k| out.lower[i][k] * between[k] * out.lower[j][k]);
                let left = with(i, j) - taken.sum::<f32>();
                if j < i {
                    out.lower[i][j] = left * out.middle[j];
                } else if left > own(i) * LEFT {
                    (between[i], out.middle[i]) = (left, inverse(left));
                }
            }
        }
        out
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
}

/// The joints between two bodies, in the order they are solved in.
struct Link {
    /// Where they are in `Ties::order`.
    rows: Range<usize>,
    bodies: [usize; 2],
    /// Whether it is in a loop. Else the rest of the tree hangs on the first of `bodies`.
    is_loop: bool,
    turn: usize,
    /// How many pushes they have.
    count: usize,
    factor: Factor,
    /// What a unit of each does to each of the bodies.
    pushes: [[Wrench; 2]; MOST],
    /// Each one's own ease, with its slack.
    own: [f32; MOST],
    slack: [f32; MOST],
    /// What each makes of the first body, held by what was taken away before.
    moves: [Wrench; MOST],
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
            self.middle[i] = if left > own * LEFT {
                inverse(left)
            } else {
                0.0
            };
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
    links: Vec<Link>,
    loops: usize,
    /// The first of the loops that are solved with the tree, and their pushes.
    first: usize,
    closed: Closed,
    // For each body.
    left: Vec<Left>,
    eases: Vec<Ease>,
    changes: Vec<Wrench>,
    pulls: Vec<f32>,
    // For each link, and where it is in the order.
    is_done: Vec<bool>,
    turns: Vec<usize>,
    /// The bodies that are harder to turn for this tick, with their own inverse inertia.
    braced: Vec<(u32, Vec3)>,
}

/// What a unit of `push` does to the body at `side`.
fn on(push: &Push, side: usize) -> Wrench {
    match side {
        0 => [push.along * -1.0, push.levers[0] * -1.0],
        _ => [push.along, push.levers[1]],
    }
}

impl Link {
    fn new(row: usize, bodies: [usize; 2], count: usize) -> Link {
        Link {
            rows: row..row + 1,
            bodies,
            is_loop: false,
            turn: 0,
            count,
            factor: Factor {
                lower: [[0.0; MOST]; MOST],
                middle: [0.0; MOST],
            },
            pushes: [[[Vec3::ZERO; 2]; 2]; MOST],
            own: [0.0; MOST],
            slack: [0.0; MOST],
            moves: [[Vec3::ZERO; 2]; MOST],
            more: [0.0; MOST],
        }
    }

    /// Works out how its bodies go for each push, and takes that from what is left of the first body's ease.
    fn factor(
        &mut self,
        order: &[([usize; 2], usize)],
        rows: &mut [Row],
        eases: &mut [Ease],
        motions: &[Motion],
    ) {
        let bodies = self.bodies;
        let n = self.count;
        let sides = |row: &Row, push: &Push| {
            let first = usize::from(row.bodies[0] != bodies[0]);
            [on(push, first), on(push, 1 - first)]
        };
        let free;
        let held = match self.is_loop {
            true => {
                free = bodies.map(|b| Ease::new(&motions[b]));
                &free
            }
            false => &bodies.map(|b| eases[b]),
        };
        let mut goes = [[Vec3::ZERO; 2]; MOST];
        let mut i = 0;
        for (_, row) in &order[self.rows.clone()] {
            let row = &rows[*row];
            for lock in row.locks() {
                let push = sides(row, &lock.push);
                (self.moves[i], goes[i]) = (held[0].times(&push[0]), held[1].times(&push[1]));
                self.own[i] = lock.push.from(&lock.push, &row.light) + lock.slack;
                (self.pushes[i], self.slack[i]) = (push, lock.slack);
                i += 1;
            }
        }
        let with = |i: usize, j: usize| {
            let [a, b] = &self.pushes[i];
            let slack = if i == j { self.slack[i] } else { 0.0 };
            dot(a, &self.moves[j]) + dot(b, &goes[j]) + slack
        };
        self.factor = Factor::new(n, |i| self.own[i], with);

        // Not what the bodies would do alone: a limb held at its end is several times as hard to turn.
        for (_, row) in &order[self.rows.clone()] {
            let row = &mut rows[*row];
            let pushes: [_; WAYS] = std::array::from_fn(|k| match row.stops().get(k) {
                Some(stop) => sides(row, &stop.push),
                None => [[Vec3::ZERO; 2]; 2],
            });
            let stops = row.stops_mut();
            let mut taken = [[0.0; MOST]; WAYS];
            for (push, taken) in pushes[..stops.len()].iter().zip(&mut taken) {
                for (i, taken) in taken[..n].iter_mut().enumerate() {
                    *taken = dot(&push[0], &self.moves[i]) + dot(&push[1], &goes[i]);
                }
                self.factor.forward(&mut taken[..n]);
            }
            for j in 0..stops.len() {
                let stirs = [0, 1].map(|side| held[side].times(&pushes[j][side]));
                for i in 0..stops.len() {
                    let own = dot(&pushes[i][0], &stirs[0]) + dot(&pushes[i][1], &stirs[1]);
                    let both = taken[i].iter().zip(&taken[j]).zip(&self.factor.middle);
                    let left = own - both.map(|((a, b), by)| a * b * by).sum::<f32>();
                    stops[i].with[j] = if i != j || left > own * SHUT {
                        left
                    } else {
                        0.0
                    };
                }
            }
        }
        if self.is_loop {
            return;
        }
        let ease = &mut eases[bodies[0]];
        let mut held = self.moves;
        for i in 0..n {
            for j in 0..i {
                let was = held[j];
                add(&mut held[i], &was, -self.factor.lower[i][j]);
            }
            ease.hold(&held[i], self.factor.middle[i]);
        }
    }

    /// Sets `more` to how much too slow the bodies go in each way, when what is off is to be mended at `rate`.
    fn wrong(&mut self, order: &[([usize; 2], usize)], rows: &[Row], speeds: &[Speed], rate: f32) {
        let mut more = &mut self.more[..];
        for (_, row) in &order[self.rows.clone()] {
            let row = &rows[*row];
            let (these, rest) = more.split_at_mut(row.locks().len());
            row.wrong(speeds, rate, these);
            more = rest;
        }
    }

    /// Pushes by `more`.
    fn give(&self, order: &[([usize; 2], usize)], rows: &mut [Row], speeds: &mut [Speed]) {
        let mut more = &self.more[..];
        for (_, row) in &order[self.rows.clone()] {
            let row = &mut rows[*row];
            let (these, rest) = more.split_at(row.locks().len());
            row.give(speeds, these);
            more = rest;
        }
    }
}

/// Solves the tree for the speeds that its links' `more` has, and leaves in it what they are to push. Leaves in `changes` all that
/// they push each body.
fn hang(tree: &mut [Link], rows: &[Row], changes: &mut [Wrench]) {
    let clear = |changes: &mut [Wrench]| {
        for b in rows.iter().flat_map(|r| r.bodies) {
            changes[b] = [Vec3::ZERO; 2];
        }
    };
    clear(changes);
    // From the ends in: what each would push if it were the last, and what that makes of the body that stays.
    for link in tree.iter_mut() {
        let done = link.bodies.map(|b| changes[b]);
        for (more, push) in link.more[..link.count].iter_mut().zip(&link.pushes) {
            *more -= dot(&push[0], &done[0]) + dot(&push[1], &done[1]);
        }
        link.factor.solve(&mut link.more[..link.count]);
        let change = &mut changes[link.bodies[0]];
        for (moves, more) in link.moves[..link.count].iter().zip(link.more) {
            add(change, moves, more);
        }
    }
    // And back: less what those farther in push. The changes are pushes now.
    clear(changes);
    for link in tree.iter_mut().rev() {
        let pushed = changes[link.bodies[0]];
        let mut less = [0.0; MOST];
        for (less, moves) in less.iter_mut().zip(&link.moves[..link.count]) {
            *less = dot(moves, &pushed);
        }
        link.factor.solve(&mut less[..link.count]);
        for ((more, less), push) in link.more[..link.count]
            .iter_mut()
            .zip(less)
            .zip(&link.pushes)
        {
            *more -= less;
            for (b, push) in link.bodies.iter().zip(push) {
                add(&mut changes[*b], push, *more);
            }
        }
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
            let push = turned(joint.frames[0], Vec3::new(x, y, z));
            for (side, forward) in [(0, -1.0), (1, 1.0)] {
                let pull = joint.arms[side].dot(push) * forward;
                self.pulls[joint.bodies[side] as usize] += pull.max(0.0);
            }
        }
        for (i, (body, pull)) in bodies.iter_mut().zip(&self.pulls).enumerate() {
            let most = inverse(pull * h);
            let own = body.inverse_inertia;
            if *pull > 0.0 && own.x.max(own.y).max(own.z) > most {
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

    /// Takes in `joints` and puts them in order. A substep is `h` seconds.
    pub fn begin(
        &mut self,
        joints: &[Joint],
        bodies: &[Body],
        motions: &[Motion],
        h: f32,
        brake: f32,
    ) {
        self.rows.clear();
        self.order.clear();
        self.links.clear();
        self.loops = 0;
        for (i, joint) in joints.iter().enumerate() {
            let is_fixed = joint.bodies.map(|b| bodies[b as usize].is_fixed());
            if is_fixed == [true; 2] {
                continue;
            }
            let row = Row::new(i, joint, bodies, motions, h, brake);
            let [a, b] = row.bodies;
            let is_turned = is_fixed[0] || (!is_fixed[1] && b < a);
            let two = if is_turned { [b, a] } else { [a, b] };
            self.order.push((two, self.rows.len()));
            self.rows.push(row);
        }
        if self.rows.is_empty() {
            return;
        }
        self.order.sort_unstable();
        self.left.clear();
        self.left.resize(bodies.len(), Left::default());
        self.eases.resize(bodies.len(), Ease::default());
        self.changes.resize(bodies.len(), [Vec3::ZERO; 2]);
        for (i, (two, row)) in self.order.iter().enumerate() {
            let count = self.rows[*row].locks().len();
            if let Some(last) = self.links.last_mut()
                && last.bodies == *two
                && last.count + count <= MOST
            {
                last.count += count;
                last.rows.end = i + 1;
                continue;
            }
            self.links.push(Link::new(i, *two, count));
        }
        self.is_done.clear();
        self.is_done.resize(self.links.len(), false);
        self.turns.clear();
        self.turns.resize(self.links.len(), 0);
        let mut turn = 0;
        for (i, link) in self.links.iter().enumerate() {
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
        let mut last = self.links.len();
        let mut next = 0;
        loop {
            // From each body that has one left, on along the tree.
            while next < bodies.len() {
                let mut body = next;
                next += 1;
                while self.left[body].links == 1 {
                    let i = self.left[body].which;
                    let link = &mut self.links[i];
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
            self.links[i].is_loop = true;
            self.take(i, 0);
            (last, next) = (i, 0);
            self.loops += 1;
        }
        for (link, turn) in self.links.iter_mut().zip(&self.turns) {
            link.turn = *turn;
        }
        self.links
            .sort_unstable_by_key(|l| (!l.is_loop, l.turn, l.rows.start));
        self.first = self.loops;
        let mut room = CLOSED;
        while self.first > 0 && self.links[self.first - 1].count <= room {
            self.first -= 1;
            room -= self.links[self.first].count;
        }
        self.factor(motions);
    }

    fn take(&mut self, i: usize, turn: usize) {
        self.is_done[i] = true;
        self.turns[i] = turn;
        for b in self.links[i].bodies {
            self.left[b].links -= 1;
            self.left[b].which ^= i;
        }
    }

    /// Works out what the joints make of their bodies as they are now.
    fn factor(&mut self, motions: &[Motion]) {
        for b in self.rows.iter().flat_map(|r| r.bodies) {
            self.eases[b] = Ease::new(&motions[b]);
        }
        for link in &mut self.links {
            link.factor(&self.order, &mut self.rows, &mut self.eases, motions);
        }
        self.close(motions);
    }

    /// Works out how the pushes of the loops move each other while the tree holds.
    fn close(&mut self, motions: &[Motion]) {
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
        for b in self.rows.iter().flat_map(|r| r.bodies) {
            self.eases[b] = Ease::new(&motions[b]);
        }
        for j in 0..n {
            let (bodies, push, _, slack) = closed.pushes[j];
            for link in tree.iter_mut() {
                link.more = [0.0; MOST];
                for (side, b) in link.bodies.iter().enumerate() {
                    let Some(of) = bodies.iter().position(|o| o == b) else {
                        continue;
                    };
                    let goes = self.eases[*b].times(&push[of]);
                    for (more, push) in link.more[..link.count].iter_mut().zip(&link.pushes) {
                        *more -= dot(&push[side], &goes);
                    }
                }
            }
            hang(tree, &self.rows, &mut self.changes);
            for (b, push) in bodies.iter().zip(&push) {
                add(&mut self.changes[*b], push, 1.0);
            }
            for (i, (bodies, push, ..)) in closed.pushes.iter().enumerate().skip(j) {
                let goes = [0, 1].map(|side: usize| {
                    let b = bodies[side];
                    dot(&push[side], &self.eases[b].times(&self.changes[b]))
                });
                let slack = if i == j { slack } else { 0.0 };
                closed.lower[i * n + j] = goes[0] + goes[1] + slack;
            }
        }
        closed.factor();
    }

    pub fn warm_start(&self, speeds: &mut [Speed]) {
        self.rows.iter().for_each(|r| r.warm_start(speeds));
    }

    /// Notes where the springs are as a substep begins.
    pub fn note(&mut self) {
        self.rows.iter_mut().for_each(Row::begin);
    }

    /// Works out again what is off, from where the bodies are.
    pub fn look(&mut self, joints: &[Joint], motions: &[Motion]) {
        if self.rows.is_empty() {
            return;
        }
        for row in &mut self.rows {
            row.look(&joints[row.joint()], motions);
        }
        self.factor(motions);
    }

    /// One pass over the stops, the loops and the tree. A substep is `h` seconds.
    pub fn pass(&mut self, speeds: &mut [Speed], grip: &Grip, h: f32) {
        if self.rows.is_empty() {
            return;
        }
        for row in &mut self.rows {
            row.stop(speeds, grip, h);
        }
        let (loops, tree) = self.links.split_at_mut(self.loops);
        let (open, loops) = loops.split_at_mut(self.first);
        for link in open {
            link.wrong(&self.order, &self.rows, speeds, grip.rate);
            link.factor.solve(&mut link.more[..link.count]);
            link.give(&self.order, &mut self.rows, speeds);
        }
        let mut hold = |rows: &mut [Row], speeds: &mut [Speed]| {
            for link in tree.iter_mut() {
                link.wrong(&self.order, rows, speeds, grip.rate);
            }
            hang(tree, rows, &mut self.changes);
            for link in tree.iter() {
                link.give(&self.order, rows, speeds);
            }
        };
        hold(&mut self.rows, speeds);
        if loops.is_empty() {
            return;
        }
        let mut more = &mut self.closed.more[..];
        for link in loops.iter_mut() {
            link.wrong(&self.order, &self.rows, speeds, grip.rate);
            let (these, rest) = more.split_at_mut(link.count);
            these.copy_from_slice(&link.more[..link.count]);
            more = rest;
        }
        self.closed.solve();
        let mut more = &self.closed.more[..];
        for link in loops {
            let (these, rest) = more.split_at(link.count);
            link.more[..link.count].copy_from_slice(these);
            link.give(&self.order, &mut self.rows, speeds);
            more = rest;
        }
        hold(&mut self.rows, speeds);
    }

    /// Ends a substep: adds what was pushed in it to the tick's.
    pub fn tally(&mut self) {
        self.rows.iter_mut().for_each(Row::tally);
    }

    pub fn store(&self, joints: &mut [Joint]) {
        self.rows.iter().for_each(|r| r.store(joints));
    }
}
