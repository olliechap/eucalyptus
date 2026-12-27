//! How bodies go on and turn in a substep, four at a time.
//!
//! A free body's momentum stays while its axes do not. By the implicit midpoint rule on Euler's equations, which keeps the
//! energy, and as the body turns by the same middle velocity the momentum too, however fast it spins.

use euc_math::{Quat, Vec3};

use super::limit::{FASTEST, WHIRL};
use super::motion::{Body, Motion, Speed, Sym};
use super::wide::{Mask, Turn, F, LANES, V};

/// Four bodies, or fewer.
struct Four {
    moved: V,
    /// How they have turned since the tick began, how they had when their inertia was last worked out, and how their
    /// principal axes lie.
    turn: Turn,
    seen: Turn,
    axes: Turn,
    /// About each principal axis, and 1 over it.
    inertia: V,
    inverse: V,
    /// What Euler's equations have before the products of the velocity, for half a substep.
    half: V,
    /// Which of them do not keep their angular velocity: those that are not as easily turned about every axis, nor held about
    /// any.
    is_free: Mask,
    /// Which of them are pushed, and so may become only so fast.
    is_pushed: Mask,
    /// The region's axes that they may turn about.
    turns: V,
}

/// All the bodies.
#[derive(Default)]
pub(super) struct Spins(Vec<Four>);

/// What is within what a number may be.
fn is_finite(x: F) -> Mask {
    F::all(f32::MAX).at_least(x.abs())
}

impl Four {
    fn new(bodies: &[Body], h: f32) -> Four {
        let of = |v: fn(&Body) -> Vec3| {
            V::of(std::array::from_fn(|i| bodies.get(i).map_or(Vec3::ZERO, v)))
        };
        let inverse = of(|b| b.inverse_inertia);
        let is_free = std::array::from_fn(|i| {
            bodies.get(i).is_some_and(|b| {
                let i = b.inverse_inertia;
                let is_held = i.x <= 0.0 || i.y <= 0.0 || i.z <= 0.0 || b.turns != Vec3::ONE;
                !is_held && (i.x != i.y || i.y != i.z)
            })
        });
        let is_free = Mask::of(is_free);
        let one = |i: F| is_free.keep(F::ONE.over(i));
        let inertia = V {
            x: one(inverse.x),
            y: one(inverse.y),
            z: one(inverse.z),
        };
        let half = V {
            x: inertia.y - inertia.z,
            y: inertia.z - inertia.x,
            z: inertia.x - inertia.y,
        };
        let still = Turn::of([Quat::IDENTITY; LANES]);
        let axes = std::array::from_fn(|i| bodies.get(i).map_or(Quat::IDENTITY, |b| b.rotation));
        Four {
            moved: V::ZERO,
            turn: still,
            seen: still,
            axes: Turn::of(axes),
            inertia,
            inverse,
            half: half.each(inverse) * F::all(h * 0.5),
            is_free,
            is_pushed: Mask::of(std::array::from_fn(|i| {
                bodies.get(i).is_some_and(|b| !b.is_fixed())
            })),
            turns: of(|b| b.turns),
        }
    }

    /// The angular velocity halfway through the substep, from what it is at its `start`, both in the bodies' own frames.
    #[inline(always)]
    fn middle(&self, start: V) -> V {
        let half = self.half;
        let mut mid = start;
        let mut is_on = self.is_free;
        for i in 0..NEWTON {
            if i == SLOW_NEWTON {
                is_on = is_on & start.dot(start).above(F::all(SLOW * SLOW));
                if !is_on.any() {
                    break;
                }
            }
            // What is off in `mid = start + half * (mid.y mid.z, mid.z mid.x, mid.x mid.y)`, and how that changes.
            let twos = V {
                x: mid.y * mid.z,
                y: mid.z * mid.x,
                z: mid.x * mid.y,
            };
            let off = mid - start - half.each(twos);
            let (a, b, c) = (mid * -half.x, mid * -half.y, mid * -half.z);
            let row = |x: F, y: F, z: F| V { x, y, z };
            let rows = [
                row(F::ONE, a.z, a.y),
                row(b.z, F::ONE, b.x),
                row(c.y, c.x, F::ONE),
            ];
            let yz = rows[1].cross(rows[2]);
            let zx = rows[2].cross(rows[0]);
            let xy = rows[0].cross(rows[1]);
            let det = rows[0].dot(yz);
            is_on = is_on & det.abs().at_least(F::all(1e-6));
            let by = is_on.keep(F::ONE.over(det));
            mid -= (yz * off.x + zx * off.y + xy * off.z) * by;
        }
        is_finite(mid.dot(mid)).pick_v(mid, start)
    }

    /// The angular velocity after a step through `mid`, with the energy it had at the `start`: Newton's steps do not find the
    /// middle of a body that turns by many radians at once.
    #[inline(always)]
    fn end(&self, start: V, mid: V) -> V {
        let energy = |v: V| v.each(v).dot(self.inertia);
        let end = mid * F::all(2.0) - start;
        let scale = energy(start).over(energy(end)).sqrt();
        let is_good = is_finite(scale) & scale.above(F::ZERO);
        is_good.pick_v(end * scale, start)
    }

    /// The speeds with what is over the limit scaled down to it, and whether any was.
    #[inline(always)]
    fn capped(&self, linear: V, angular: V) -> (V, V, bool) {
        let sizes = [linear.dot(linear), angular.dot(angular)];
        let over = |size: F, most: f32| size.above(F::all(most * most)) & self.is_pushed;
        let (is_fast, is_whirling) = (over(sizes[0], FASTEST), over(sizes[1], WHIRL));
        if !is_fast.any() && !is_whirling.any() {
            return (linear, angular, false);
        }
        let down =
            |is: Mask, v: V, size: F, most: f32| is.pick_v(v * F::all(most).over(size.sqrt()), v);
        (
            down(is_fast, linear, sizes[0], FASTEST),
            down(is_whirling, angular, sizes[1], WHIRL),
            true,
        )
    }

    /// Goes on for `h` seconds.
    fn go(&mut self, speeds: &mut [Speed], motions: &mut [Motion], h: f32) {
        let of = |v: fn(&Speed) -> Vec3| {
            V::of(std::array::from_fn(|i| speeds.get(i).map_or(Vec3::ZERO, v)))
        };
        let (linear, angular, is_slowed) = self.capped(of(|s| s.linear), of(|s| s.angular));
        if is_slowed {
            for (i, speed) in speeds.iter_mut().enumerate() {
                (speed.linear, speed.angular) = (linear.lane(i), angular.lane(i));
            }
        }
        self.moved += linear * F::all(h);
        for (i, motion) in motions.iter_mut().enumerate() {
            motion.moved = self.moved.lane(i);
            motion.is_turned = false;
        }
        let size = angular.x.abs() + angular.y.abs() + angular.z.abs();
        // Not one that is no number, which is to be seen.
        let is_turning = Mask::ALL & !F::ZERO.at_least(size);
        if !is_turning.any() {
            return;
        }
        let is_free = self.is_free & is_turning;
        let mut half = angular;
        let mut own = None;
        if is_free.any() {
            let start = self.axes.back().turned(angular);
            let mid = self.middle(start);
            half = is_free.pick_v(self.axes.turned(mid), angular);
            own = Some(self.end(start, mid));
        }
        let by = Turn::small(half * F::all(h * 0.5));
        self.turn = Turn::pick(is_turning, by.times(self.turn).unit(), self.turn);
        self.axes = Turn::pick(is_turning, by.times(self.axes).unit(), self.axes);
        if let Some(own) = own {
            let angular = is_free.pick_v(self.axes.turned(own), angular);
            for (i, speed) in speeds.iter_mut().enumerate() {
                speed.angular = angular.lane(i);
            }
        }
        for (i, motion) in motions.iter_mut().enumerate() {
            motion.turn = self.turn.lane(i);
        }
        let is_far = F::all(TURNED).above(self.turn.dot(self.seen).abs()) & is_turning;
        if !is_far.any() {
            return;
        }
        self.seen = Turn::pick(is_far, self.turn, self.seen);
        let columns = self.inverse_inertia();
        for (i, motion) in motions.iter_mut().enumerate() {
            if is_far.lane(i) {
                motion.is_turned = true;
                motion.inverse_inertia = Sym(columns.map(|c| c.lane(i)));
            }
        }
    }

    /// As seen from outside, by columns, with only the axes that they may turn about.
    fn inverse_inertia(&self) -> [V; 3] {
        let unit = |x: F, y: F, z: F| V { x, y, z };
        let (one, no) = (F::ONE, F::ZERO);
        let axes = [unit(one, no, no), unit(no, one, no), unit(no, no, one)];
        let axes = axes.map(|a| self.axes.turned(a));
        let scaled = [
            axes[0] * self.inverse.x,
            axes[1] * self.inverse.y,
            axes[2] * self.inverse.z,
        ];
        let column = |part: fn(&V) -> F| {
            let c = scaled[0] * part(&axes[0])
                + scaled[1] * part(&axes[1])
                + scaled[2] * part(&axes[2]);
            c.each(self.turns) * part(&self.turns)
        };
        [column(|v| v.x), column(|v| v.y), column(|v| v.z)]
    }
}

impl Spins {
    pub fn begin(&mut self, bodies: &[Body], h: f32) {
        self.0.clear();
        self.0.extend(bodies.chunks(LANES).map(|b| Four::new(b, h)));
    }

    /// All go on at their velocities for the substep of `h` seconds.
    pub fn go(&mut self, speeds: &mut [Speed], motions: &mut [Motion], h: f32) {
        let bodies = speeds.chunks_mut(LANES).zip(motions.chunks_mut(LANES));
        for (four, (speeds, motions)) in self.0.iter_mut().zip(bodies) {
            four.go(speeds, motions, h);
        }
    }

    pub fn store(&self, speeds: &[Speed], bodies: &mut [Body]) {
        let bodies = bodies.chunks_mut(LANES).zip(speeds.chunks(LANES));
        for (four, (bodies, speeds)) in self.0.iter().zip(bodies) {
            let of = |v: fn(&Speed) -> Vec3| {
                V::of(std::array::from_fn(|i| speeds.get(i).map_or(Vec3::ZERO, v)))
            };
            // The last passes and bounces come after the last move.
            let (linear, angular, _) = four.capped(of(|s| s.linear), of(|s| s.angular));
            for (i, body) in bodies.iter_mut().enumerate() {
                body.centre += four.moved.lane(i);
                body.rotation = four.axes.lane(i);
                (body.linear, body.angular) = (linear.lane(i), angular.lane(i));
            }
        }
    }
}

/// The cosine of half the angle, 0.02 radians, by which a body turns before its inertia is worked out again.
const TURNED: f32 = 0.99995;

/// How many of Newton's steps [`Four::middle`] takes, and how many for a body that turns slower than `SLOW`, in radians a second.
const NEWTON: u32 = 3;
const SLOW_NEWTON: u32 = 2;
const SLOW: f32 = 30.0;
