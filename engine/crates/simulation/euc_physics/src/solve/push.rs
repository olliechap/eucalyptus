//! A push on two bodies, and what it does to them.

use euc_math::Vec3;

use super::each;
use super::motion::{Motion, Speed};
use super::wide::F;

/// A change of velocity and of turning, or a push and what it turns: a vector in the first three of each.
pub(super) type Wrench = [F; 2];

pub(super) const NOTHING: Wrench = [F::ZERO; 2];

#[inline(always)]
pub(super) fn dot(a: &Wrench, b: &Wrench) -> f32 {
    (a[0] * b[0] + a[1] * b[1]).sum()
}

#[inline(always)]
pub(super) fn add(to: &mut Wrench, v: &Wrench, by: f32) {
    let by = F::all(by);
    to[0] += v[0] * by;
    to[1] += v[1] * by;
}

impl Speed {
    #[inline(always)]
    pub fn wrench(&self) -> Wrench {
        [F::xyz(self.linear), F::xyz(self.angular)]
    }

    #[inline(always)]
    pub fn of([linear, angular]: &Wrench) -> Speed {
        Speed {
            linear: linear.vec(),
            angular: angular.vec(),
        }
    }
}

/// A push of 1, forward on the second body and back on the first, along one direction at one place, or one that only turns.
#[derive(Clone, Copy, Default)]
pub(super) struct Push {
    /// What it is about each body's centre.
    pub on: [Wrench; 2],
    /// What each body makes of that.
    pub moves: [Wrench; 2],
}

impl Push {
    pub fn new(moving: [&Motion; 2], arms: [Vec3; 2], along: Vec3) -> Push {
        let levers = arms.map(|arm| arm.cross(along));
        let mut push = Push::twist(moving, levers);
        for (side, along) in [(0, along * -1.0), (1, along)] {
            push.on[side][0] = F::xyz(along);
            push.moves[side][0] = F::xyz(each(along, moving[side].inverse_mass));
        }
        push
    }

    /// Moves it to the ends of `arms`. Returns its direction, which stays.
    #[inline(always)]
    pub fn at(&mut self, moving: [&Motion; 2], arms: [Vec3; 2]) -> Vec3 {
        let along = self.on[1][0].vec();
        for (side, along) in [(0, along * -1.0), (1, along)] {
            let lever = arms[side].cross(along);
            self.on[side][1] = F::xyz(lever);
            self.moves[side][1] = F::xyz(moving[side].inverse_inertia.times(lever));
        }
        along
    }

    pub fn twist(moving: [&Motion; 2], levers: [Vec3; 2]) -> Push {
        let levers = [levers[0] * -1.0, levers[1]];
        let turn = |i: usize| [F::ZERO, F::xyz(moving[i].inverse_inertia.times(levers[i]))];
        Push {
            on: levers.map(|lever| [F::ZERO, F::xyz(lever)]),
            moves: [turn(0), turn(1)],
        }
    }

    /// Whether it only turns.
    pub fn is_twist(&self) -> bool {
        self.on[1][0].0 == [0.0; 4]
    }

    /// How fast the bodies part along it.
    #[inline(always)]
    pub fn speed(&self, [a, b]: &[Wrench; 2]) -> f32 {
        dot(&self.on[0], a) + dot(&self.on[1], b)
    }

    #[inline(always)]
    pub fn give(&self, [a, b]: &mut [Wrench; 2], impulse: f32) {
        add(a, &self.moves[0], impulse);
        add(b, &self.moves[1], impulse);
    }

    /// How fast a push of 1 makes them part along it.
    pub fn ease(&self) -> f32 {
        self.speed(&self.moves)
    }

    /// The same by their masses alone.
    pub fn straight_ease(&self) -> f32 {
        let [a, b] = [0, 1].map(|i| self.on[i][0] * self.moves[i][0]);
        (a + b).sum()
    }
}
