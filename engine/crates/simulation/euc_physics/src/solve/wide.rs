//! Four numbers at a time: plain arithmetic on arrays that a compiler turns into vector code, with no `unsafe` and no
//! instruction set named, so the bits are the same whatever it makes of it.

use std::ops::{Add, AddAssign, BitAnd, Mul, Neg, Not, Sub, SubAssign};

use euc_math::{Quat, Vec3};

pub(super) const LANES: usize = 4;

#[derive(Clone, Copy, Default)]
#[repr(C, align(16))]
pub(super) struct F(pub [f32; LANES]);

/// All bits or none for each lane.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
pub(super) struct Mask([u32; LANES]);

/// Four vectors.
#[derive(Clone, Copy, Default)]
pub(super) struct V {
    pub x: F,
    pub y: F,
    pub z: F,
}

/// What `f` makes of each lane's.
#[inline(always)]
pub(super) fn each_lane<T: Copy, U>(of: &[T; LANES], f: impl Fn(T) -> U) -> [U; LANES] {
    let [a, b, c, d] = *of;
    [f(a), f(b), f(c), f(d)]
}

/// Four turns.
#[derive(Clone, Copy)]
pub(super) struct Turn {
    axis: V,
    w: F,
}

#[inline(always)]
fn map(a: F, f: impl Fn(f32) -> f32) -> F {
    F([f(a.0[0]), f(a.0[1]), f(a.0[2]), f(a.0[3])])
}

#[inline(always)]
fn both(a: F, b: F, f: impl Fn(f32, f32) -> f32) -> F {
    let (a, b) = (a.0, b.0);
    F([f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])])
}

#[inline(always)]
fn test(a: F, b: F, f: impl Fn(f32, f32) -> bool) -> Mask {
    let bits = |i: usize| if f(a.0[i], b.0[i]) { u32::MAX } else { 0 };
    Mask([bits(0), bits(1), bits(2), bits(3)])
}

impl F {
    pub const ZERO: F = F([0.0; LANES]);
    pub const ONE: F = F([1.0; LANES]);

    /// A vector in the first three.
    #[inline(always)]
    pub fn xyz(v: Vec3) -> F {
        F([v.x, v.y, v.z, 0.0])
    }

    #[inline(always)]
    pub fn vec(self) -> Vec3 {
        Vec3::new(self.0[0], self.0[1], self.0[2])
    }

    #[inline(always)]
    pub fn sum(self) -> f32 {
        let [a, b, c, d] = self.0;
        (a + c) + (b + d)
    }

    #[inline(always)]
    pub fn all(x: f32) -> F {
        F([x; LANES])
    }

    /// The greater, or `other` where this is not a number.
    #[inline(always)]
    pub fn max(self, other: F) -> F {
        both(self, other, |a, b| if a > b { a } else { b })
    }

    #[inline(always)]
    pub fn min(self, other: F) -> F {
        both(self, other, |a, b| if a < b { a } else { b })
    }

    #[inline(always)]
    pub fn abs(self) -> F {
        map(self, f32::abs)
    }

    #[inline(always)]
    pub fn sqrt(self) -> F {
        map(self, f32::sqrt)
    }

    #[inline(always)]
    pub fn over(self, other: F) -> F {
        both(self, other, |a, b| a / b)
    }

    /// 1 over it, or 0 for nothing and for what is so small that it would be infinite.
    #[inline(always)]
    pub fn inverse(self) -> F {
        let is_some = self.at_least(F::all(f32::MIN_POSITIVE));
        is_some.keep(F::ONE.over(self))
    }

    #[inline(always)]
    pub fn above(self, other: F) -> Mask {
        test(self, other, |a, b| a > b)
    }

    #[inline(always)]
    pub fn at_least(self, other: F) -> Mask {
        test(self, other, |a, b| a >= b)
    }
}

impl Mask {
    pub const ALL: Mask = Mask([u32::MAX; LANES]);
    pub const NONE: Mask = Mask([0; LANES]);

    #[inline(always)]
    pub fn of(is: [bool; LANES]) -> Mask {
        Mask(is.map(|is| if is { u32::MAX } else { 0 }))
    }

    pub fn lane(self, i: usize) -> bool {
        self.0[i] != 0
    }

    #[inline(always)]
    pub fn any(self) -> bool {
        let [a, b, c, d] = self.0;
        (a | b | c | d) != 0
    }

    #[inline(always)]
    pub fn pick(self, yes: F, no: F) -> F {
        let bits = |i: usize| (self.0[i] & yes.0[i].to_bits()) | (!self.0[i] & no.0[i].to_bits());
        F([bits(0), bits(1), bits(2), bits(3)].map(f32::from_bits))
    }

    /// `yes`, or 0.
    #[inline(always)]
    pub fn keep(self, yes: F) -> F {
        let bits = |i: usize| self.0[i] & yes.0[i].to_bits();
        F([bits(0), bits(1), bits(2), bits(3)].map(f32::from_bits))
    }

    #[inline(always)]
    pub fn pick_v(self, yes: V, no: V) -> V {
        V {
            x: self.pick(yes.x, no.x),
            y: self.pick(yes.y, no.y),
            z: self.pick(yes.z, no.z),
        }
    }
}

impl Not for Mask {
    type Output = Mask;
    #[inline(always)]
    fn not(self) -> Mask {
        Mask(self.0.map(|m| !m))
    }
}

impl BitAnd for Mask {
    type Output = Mask;
    #[inline(always)]
    fn bitand(self, o: Mask) -> Mask {
        let (a, b) = (self.0, o.0);
        Mask([a[0] & b[0], a[1] & b[1], a[2] & b[2], a[3] & b[3]])
    }
}

impl Add for F {
    type Output = F;
    #[inline(always)]
    fn add(self, o: F) -> F {
        both(self, o, |a, b| a + b)
    }
}

impl AddAssign for F {
    #[inline(always)]
    fn add_assign(&mut self, o: F) {
        *self = *self + o;
    }
}

impl Sub for F {
    type Output = F;
    #[inline(always)]
    fn sub(self, o: F) -> F {
        both(self, o, |a, b| a - b)
    }
}

impl SubAssign for F {
    #[inline(always)]
    fn sub_assign(&mut self, o: F) {
        *self = *self - o;
    }
}

impl Mul for F {
    type Output = F;
    #[inline(always)]
    fn mul(self, o: F) -> F {
        both(self, o, |a, b| a * b)
    }
}

impl Neg for F {
    type Output = F;
    #[inline(always)]
    fn neg(self) -> F {
        map(self, |a| -a)
    }
}

impl V {
    pub const ZERO: V = V {
        x: F::ZERO,
        y: F::ZERO,
        z: F::ZERO,
    };

    #[inline(always)]
    pub fn of(v: [Vec3; LANES]) -> V {
        let [a, b, c, d] = v;
        V {
            x: F([a.x, b.x, c.x, d.x]),
            y: F([a.y, b.y, c.y, d.y]),
            z: F([a.z, b.z, c.z, d.z]),
        }
    }

    pub fn set(&mut self, lane: usize, v: Vec3) {
        (self.x.0[lane], self.y.0[lane], self.z.0[lane]) = (v.x, v.y, v.z);
    }

    #[inline(always)]
    pub fn lane(&self, i: usize) -> Vec3 {
        Vec3::new(self.x.0[i], self.y.0[i], self.z.0[i])
    }

    #[inline(always)]
    pub fn dot(self, o: V) -> F {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[inline(always)]
    pub fn cross(self, o: V) -> V {
        V {
            x: self.y * o.z - self.z * o.y,
            y: self.z * o.x - self.x * o.z,
            z: self.x * o.y - self.y * o.x,
        }
    }

    /// Axis by axis.
    #[inline(always)]
    pub fn each(self, o: V) -> V {
        V {
            x: self.x * o.x,
            y: self.y * o.y,
            z: self.z * o.z,
        }
    }

    /// One long, or zero for what has next to no length.
    #[inline(always)]
    pub fn unit(self) -> V {
        let len = self.dot(self).sqrt();
        let by = len.above(F::all(f32::EPSILON)).keep(F::ONE.over(len));
        self * by
    }
}

impl Add for V {
    type Output = V;
    #[inline(always)]
    fn add(self, o: V) -> V {
        V {
            x: self.x + o.x,
            y: self.y + o.y,
            z: self.z + o.z,
        }
    }
}

impl AddAssign for V {
    #[inline(always)]
    fn add_assign(&mut self, o: V) {
        *self = *self + o;
    }
}

impl Sub for V {
    type Output = V;
    #[inline(always)]
    fn sub(self, o: V) -> V {
        V {
            x: self.x - o.x,
            y: self.y - o.y,
            z: self.z - o.z,
        }
    }
}

impl SubAssign for V {
    #[inline(always)]
    fn sub_assign(&mut self, o: V) {
        *self = *self - o;
    }
}

impl Mul<F> for V {
    type Output = V;
    #[inline(always)]
    fn mul(self, by: F) -> V {
        V {
            x: self.x * by,
            y: self.y * by,
            z: self.z * by,
        }
    }
}

impl Neg for V {
    type Output = V;
    #[inline(always)]
    fn neg(self) -> V {
        V {
            x: -self.x,
            y: -self.y,
            z: -self.z,
        }
    }
}

impl Turn {
    #[inline(always)]
    pub fn of(q: [Quat; LANES]) -> Turn {
        let [a, b, c, d] = q;
        Turn {
            axis: V {
                x: F([a.x, b.x, c.x, d.x]),
                y: F([a.y, b.y, c.y, d.y]),
                z: F([a.z, b.z, c.z, d.z]),
            },
            w: F([a.w, b.w, c.w, d.w]),
        }
    }

    /// By a small angle about each axis, twice `half`, and not one long.
    #[inline(always)]
    pub fn small(half: V) -> Turn {
        Turn {
            axis: half,
            w: F::ONE,
        }
    }

    pub fn lane(&self, i: usize) -> Quat {
        let axis = self.axis.lane(i);
        Quat {
            x: axis.x,
            y: axis.y,
            z: axis.z,
            w: self.w.0[i],
        }
    }

    #[inline(always)]
    pub fn dot(self, o: Turn) -> F {
        self.axis.dot(o.axis) + self.w * o.w
    }

    #[inline(always)]
    pub fn unit(self) -> Turn {
        let by = F::ONE.over(self.dot(self).sqrt());
        Turn {
            axis: self.axis * by,
            w: self.w * by,
        }
    }

    /// `first`, and then this.
    #[inline(always)]
    pub fn times(self, first: Turn) -> Turn {
        let (a, b) = (self, first);
        Turn {
            axis: b.axis * a.w + a.axis * b.w + a.axis.cross(b.axis),
            w: a.w * b.w - a.axis.dot(b.axis),
        }
    }

    #[inline(always)]
    pub fn back(self) -> Turn {
        Turn {
            axis: -self.axis,
            ..self
        }
    }

    #[inline(always)]
    pub fn turned(self, v: V) -> V {
        let twice = self.axis.cross(v) * F::all(2.0);
        v + twice * self.w + self.axis.cross(twice)
    }

    #[inline(always)]
    pub fn pick(is: Mask, yes: Turn, no: Turn) -> Turn {
        Turn {
            axis: is.pick_v(yes.axis, no.axis),
            w: is.pick(yes.w, no.w),
        }
    }
}
