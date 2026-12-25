//! `euc_math`: vectors, matrices ([`matrix`]), transforms, AABBs, world positions, PCG streams
//! derived with SplitMix64, a stateless hashing RNG, planes, spheres and frustums ([`volumes`]),
//! 8-wide batch types ([`soa`]) and culling kernels ([`query`]), quantisers ([`quant`]), a bit writer and
//! reader ([`bits`]), deterministic transcendentals ([`det`]), Poisson-disc sampling
//! ([`distributions`]), seeded noise ([`noise`]), splines ([`spline`]), cell-relative world positions ([`world_quant`]) and fixed-size glyph
//! layout ([`glyph_grid`]).
//!
//! The full module (SIMD lanes, fixed point) is specified in the math module
//! doc. This crate implements the public behaviour the rest of the engine calls.

#![forbid(unsafe_code)]

pub mod bits;
pub mod bounds;
pub mod det;
pub mod distributions;
pub mod fp;
pub mod glyph_grid;
pub mod matrix;
pub mod noise;
pub mod quant;
#[cfg(test)]
mod quat_tests;
pub mod query;
#[cfg(test)]
mod rotation_tests;
pub mod sight;
pub mod soa;
pub mod spline;
pub mod volumes;
pub mod world_quant;

pub use bits::{BitError, BitReader, BitWriter};
pub use bounds::{error_bounds, BoundUnit, ErrorBound};
pub use distributions::{poisson_disc, MAX_POISSON_CELLS};
pub use fp::{apply_settings, assert_fp_environment, fp_environment, FpProblem};
pub use glyph_grid::{GlyphGrid, GridGlyph};
pub use matrix::{Mat3, Mat4, Vec3A, Vec4};
pub use noise::Noise;
pub use quant::{OctNormal16, OctNormal32, QuantizedQuat, QuantizedVec3, QuatBits};
pub use sight::{
    SightShape, SightVolume, MAX_LIVE_SIGHT_BLOCKERS, SIGHT_MAX_SIZE, SIGHT_ROTATION_TOLERANCE,
};
pub use soa::{Aabbx8, Vec3x8};
pub use spline::{MathError, Spline, SplineKind};
pub use volumes::{Containment, Frustum, Plane, Sphere};
pub use world_quant::{CellFrame, QuantBits, QuantizedWorldPos};

// `EulerOrder` is defined below, beside `Quat`.

use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Range, Sub, SubAssign};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(C)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub const ONE: Self = Self { x: 1.0, y: 1.0 };
    pub const X: Self = Self { x: 1.0, y: 0.0 };
    pub const Y: Self = Self { x: 0.0, y: 1.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Both components set to `v`.
    pub const fn splat(v: f32) -> Self {
        Self { x: v, y: v }
    }

    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    pub fn distance(self, rhs: Self) -> f32 {
        (self - rhs).length()
    }

    pub fn distance_squared(self, rhs: Self) -> f32 {
        (self - rhs).length_squared()
    }

    /// The unit vector in this direction, or `None` when the length is zero or not finite (a NaN
    /// or infinite component), as `glam` does.
    pub fn try_normalize(self) -> Option<Self> {
        let rcp = 1.0 / self.length();
        (rcp.is_finite() && rcp > 0.0).then(|| self * rcp)
    }

    /// The vector turned +90° (counter-clockwise with y up): `(-y, x)`.
    pub fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }

    /// The unit vector at `radians` from +x, towards +y: `(cos, sin)`. It goes through
    /// [`det::cos`] and [`det::sin`], so simulation code may call it.
    pub fn from_angle(radians: f32) -> Self {
        Self::new(det::cos(radians), det::sin(radians))
    }

    /// The angle from +x to this vector in radians, in `[-π, π]`, through [`det::atan2`]. On the
    /// negative x axis the sign of a zero y picks the end: `(-1, 0)` is π and `(-1, -0)` is -π.
    pub fn to_angle(self) -> f32 {
        det::atan2(self.y, self.x)
    }

    /// The smaller of each component.
    pub fn min(self, rhs: Self) -> Self {
        Self::new(self.x.min(rhs.x), self.y.min(rhs.y))
    }

    /// The larger of each component.
    pub fn max(self, rhs: Self) -> Self {
        Self::new(self.x.max(rhs.x), self.y.max(rhs.y))
    }

    /// The absolute value of each component.
    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs())
    }

    pub fn normalize_or_zero(self) -> Self {
        let len = self.length();
        if len > f32::EPSILON {
            Self::new(self.x / len, self.y / len)
        } else {
            Self::ZERO
        }
    }

    pub fn lerp(self, rhs: Self, t: f32) -> Self {
        Self::new(self.x + (rhs.x - self.x) * t, self.y + (rhs.y - self.y) * t)
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self::new(self.x * rhs, self.y * rhs)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(C)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const ONE: Self = Self {
        x: 1.0,
        y: 1.0,
        z: 1.0,
    };
    pub const X: Self = Self {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    pub const Y: Self = Self {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    pub const Z: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };
    pub const UP: Self = Self::Y;
    pub const FORWARD: Self = Self {
        x: 0.0,
        y: 0.0,
        z: -1.0,
    };

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - self.z * rhs.y,
            self.z * rhs.x - self.x * rhs.z,
            self.x * rhs.y - self.y * rhs.x,
        )
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn normalize_or_zero(self) -> Self {
        let len = self.length();
        if len > f32::EPSILON {
            Self::new(self.x / len, self.y / len, self.z / len)
        } else {
            Self::ZERO
        }
    }

    pub fn lerp(self, rhs: Self, t: f32) -> Self {
        Self::new(
            self.x + (rhs.x - self.x) * t,
            self.y + (rhs.y - self.y) * t,
            self.z + (rhs.z - self.z) * t,
        )
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self::new(self.x * rhs, self.y * rhs, self.z * rhs)
    }
}

/// The operators `Vec2` and `Vec3` share beyond `+`, `-` and `* f32`.
macro_rules! vector_ops {
    ($t:ident { $($f:ident),+ }) => {
        impl Neg for $t {
            type Output = Self;
            fn neg(self) -> Self {
                Self { $($f: -self.$f),+ }
            }
        }

        impl Div<f32> for $t {
            type Output = Self;
            fn div(self, rhs: f32) -> Self {
                Self { $($f: self.$f / rhs),+ }
            }
        }

        impl Mul<$t> for f32 {
            type Output = $t;
            fn mul(self, rhs: $t) -> $t {
                rhs * self
            }
        }

        impl AddAssign for $t {
            fn add_assign(&mut self, rhs: Self) {
                *self = *self + rhs;
            }
        }

        impl SubAssign for $t {
            fn sub_assign(&mut self, rhs: Self) {
                *self = *self - rhs;
            }
        }

        impl MulAssign<f32> for $t {
            fn mul_assign(&mut self, rhs: f32) {
                *self = *self * rhs;
            }
        }

        impl DivAssign<f32> for $t {
            fn div_assign(&mut self, rhs: f32) {
                *self = *self / rhs;
            }
        }
    };
}

vector_ops!(Vec2 { x, y });
vector_ops!(Vec3 { x, y, z });

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct DVec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl DVec3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn length(self) -> f64 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    /// The rotation of `radians` about `axis` (normalised here; a zero axis gives `w` alone).
    /// Its sine and cosine go through [`det::sin`] and [`det::cos`], so simulation code may call
    /// it: in strict mode it gives the same bits on every platform, and outside strict mode the
    /// platform's own `sin` and `cos`, the bits it always gave (MATH-14).
    pub fn from_axis_angle(axis: Vec3, radians: f32) -> Self {
        let axis = axis.normalize_or_zero();
        let half = radians * 0.5;
        let s = det::sin(half);
        Self {
            x: axis.x * s,
            y: axis.y * s,
            z: axis.z * s,
            w: det::cos(half),
        }
    }

    /// The rotation whose local X, Y and Z axes are `x`, `y` and `z`: the inverse of rotating
    /// [`Vec3::X`], [`Vec3::Y`] and [`Vec3::Z`]. The axes must be unit, square to each other and
    /// right-handed (`z = x × y`); a set that is not gives some rotation near them, and a
    /// mirrored one has no rotation that fits. It uses square roots only, so it gives the same
    /// bits on every platform.
    pub fn from_basis(x: Vec3, y: Vec3, z: Vec3) -> Self {
        let trace = x.x + y.y + z.z;
        let (qx, qy, qz, qw);
        if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            qw = 0.25 * s;
            qx = (y.z - z.y) / s;
            qy = (z.x - x.z) / s;
            qz = (x.y - y.x) / s;
        } else if x.x > y.y && x.x > z.z {
            let s = (1.0 + x.x - y.y - z.z).sqrt() * 2.0;
            qw = (y.z - z.y) / s;
            qx = 0.25 * s;
            qy = (y.x + x.y) / s;
            qz = (z.x + x.z) / s;
        } else if y.y > z.z {
            let s = (1.0 + y.y - x.x - z.z).sqrt() * 2.0;
            qw = (z.x - x.z) / s;
            qx = (y.x + x.y) / s;
            qy = 0.25 * s;
            qz = (z.y + y.z) / s;
        } else {
            let s = (1.0 + z.z - x.x - y.y).sqrt() * 2.0;
            qw = (x.y - y.x) / s;
            qx = (z.x + x.z) / s;
            qy = (z.y + y.z) / s;
            qz = 0.25 * s;
        }
        let n = (qx * qx + qy * qy + qz * qz + qw * qw).sqrt().max(1e-12);
        Self {
            x: qx / n,
            y: qy / n,
            z: qz / n,
            w: qw / n,
        }
    }

    pub fn rotate(self, v: Vec3) -> Vec3 {
        let qv = Vec3::new(self.x, self.y, self.z);
        let t = qv.cross(v) * 2.0;
        v + t * self.w + qv.cross(t)
    }

    pub fn inverse(self) -> Self {
        Self {
            x: -self.x,
            y: -self.y,
            z: -self.z,
            w: self.w,
        }
    }

    pub fn is_normalized(self) -> bool {
        let n = self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w;
        (n - 1.0).abs() < 1e-4
    }

    /// The four-component dot product: the cosine of half the angle between two unit
    /// rotations, negative when they are on opposite hemispheres.
    pub fn dot(self, rhs: Quat) -> f32 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z + self.w * rhs.w
    }

    /// Spherical interpolation `t` of the way from `self` to `rhs` along the shorter arc,
    /// normalised. The engine's one quaternion slerp (MATH-11).
    ///
    /// Built on [`det::atan2`] and [`det::sin`], so in strict mode it gives the same bits on
    /// every platform, and otherwise the same bits on one platform for the same inputs. Above a
    /// cosine of 0.9995 (about 3.6° apart) it is a normalised lerp, where the sines would lose
    /// precision. When the blend has no length (opposite inputs half way, or non-finite ones)
    /// it returns `self`.
    ///
    /// The endpoints are not special-cased: `t = 0` gives `self` renormalised and `t = 1` gives
    /// `rhs` on `self`'s hemisphere renormalised, each within a couple of ulp. A caller that must
    /// draw an endpoint bit for bit returns it itself, as physics' tick interpolation does. The
    /// operation order is that of the copies this replaced in physics and netcode, whose
    /// results are simulation and replicated state, so changing it changes their bits.
    pub fn slerp(self, rhs: Quat, t: f32) -> Quat {
        self.slerp_by(rhs, t, det::atan2, det::sin)
    }

    /// [`Quat::slerp`] in strict mode whatever [`det::set_strict`] says: the same operations on
    /// [`det::soft::atan2`] and [`det::soft::sin`], so the same bits on every platform. For a
    /// tool whose output is keyed by content and shared between hosts, such as the asset
    /// pipeline's animation resampling (APIPE-48), which must not switch the process-wide mode.
    pub fn slerp_strict(self, rhs: Quat, t: f32) -> Quat {
        self.slerp_by(rhs, t, det::soft::atan2, det::soft::sin)
    }

    #[inline(always)]
    fn slerp_by(
        self,
        rhs: Quat,
        t: f32,
        atan2: impl Fn(f32, f32) -> f32,
        sin_of: impl Fn(f32) -> f32,
    ) -> Quat {
        let mut dot = self.dot(rhs);
        let mut rhs = rhs;
        if dot < 0.0 {
            rhs = Quat {
                x: -rhs.x,
                y: -rhs.y,
                z: -rhs.z,
                w: -rhs.w,
            };
            dot = -dot;
        }
        let (wa, wb) = if dot > 0.9995 {
            (1.0 - t, t)
        } else {
            let sin = (1.0 - dot * dot).max(0.0).sqrt();
            let theta = atan2(sin, dot);
            (sin_of((1.0 - t) * theta) / sin, sin_of(t * theta) / sin)
        };
        let q = Quat {
            x: self.x * wa + rhs.x * wb,
            y: self.y * wa + rhs.y * wb,
            z: self.z * wa + rhs.z * wb,
            w: self.w * wa + rhs.w * wb,
        };
        let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        if len > 0.0 {
            Quat {
                x: q.x / len,
                y: q.y / len,
                z: q.z / len,
                w: q.w / len,
            }
        } else {
            self
        }
    }

    /// `self` scaled to unit length; the identity when its length is zero or not finite.
    /// Divides each component by the length, the order the script nodes and world instances
    /// used before MATH-15, so their bits are unchanged.
    pub fn normalize_or_identity(self) -> Quat {
        let len = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        if len > 0.0 && len.is_finite() {
            Quat {
                x: self.x / len,
                y: self.y / len,
                z: self.z / len,
                w: self.w / len,
            }
        } else {
            Quat::IDENTITY
        }
    }

    /// The rotation of three Euler angles in radians: `a` about the first axis `order` names,
    /// `b` about the second, `c` about the third, each about the axis already turned by the ones
    /// before (intrinsic), so the result is `A(a) * B(b) * C(c)`, evaluated left to right. With
    /// [`EulerOrder::YXZ`] that is yaw about +Y (up), then pitch about +X, then roll about +Z
    /// (the engine's yaw, pitch and roll; see [`EulerOrder::YAW_PITCH_ROLL`]).
    ///
    /// Each factor is [`Quat::from_axis_angle`] about a unit axis, so the sines and cosines are
    /// `det`'s and simulation code may call it (MATH-15). An angle of zero gives a factor of
    /// exactly the identity. Not renormalised: a product of unit quaternions is unit up to
    /// rounding.
    pub fn from_euler(order: EulerOrder, a: f32, b: f32, c: f32) -> Quat {
        let [i, j, k] = order.axes();
        Quat::from_axis_angle(UNIT_AXES[i], a)
            * Quat::from_axis_angle(UNIT_AXES[j], b)
            * Quat::from_axis_angle(UNIT_AXES[k], c)
    }

    /// The Euler angles `(a, b, c)` in radians with `Quat::from_euler(order, a, b, c)` the same
    /// rotation as `self`: `a` and `c` in `[-PI, PI]`, `b` in `[-PI/2, PI/2]`. `self` need not be
    /// unit length; a zero or non-finite quaternion gives meaningless or NaN angles.
    ///
    /// At gimbal lock (`b` within about 1e-6 of ±PI/2) only the sum or difference of `a` and
    /// `c` is defined; `c` is then 0 and `a` carries the turn, so for [`EulerOrder::YXZ`] a
    /// camera looking straight up or down keeps its yaw and has no roll. Near the lock the
    /// angles lose precision (the rotation they rebuild does not).
    ///
    /// The direct quaternion method of Bernardes and Viollet (2022), on [`det::atan2`] and
    /// `sqrt`, so strict mode gives the same bits on every platform.
    pub fn to_euler(self, order: EulerOrder) -> (f32, f32, f32) {
        use std::f32::consts::{FRAC_PI_2, PI};
        let [p, q, r] = order.axes();
        // The intrinsic order p, q, r is the extrinsic order r, q, p with the angles reversed.
        let (i, j, k) = (r, q, p);
        let sign = order.parity();
        let v = [self.x, self.y, self.z];
        let (a, b, c, d) = (
            self.w - v[j],
            v[i] + v[k] * sign,
            v[j] + self.w,
            v[k] * sign - v[i],
        );
        let middle = 2.0 * det::atan2((c * c + d * d).sqrt(), (a * a + b * b).sqrt());
        let half_sum = det::atan2(b, a);
        let half_diff = det::atan2(d, c);
        const LOCK: f32 = 1e-6;
        let (first, third) = if middle.abs() <= LOCK {
            (0.0, 2.0 * half_sum)
        } else if (middle - PI).abs() <= LOCK {
            (0.0, 2.0 * half_diff)
        } else {
            (half_sum - half_diff, half_sum + half_diff)
        };
        (wrap_pi(third * sign), middle - FRAC_PI_2, wrap_pi(first))
    }
}

/// `x` moved by a whole turn into `[-PI, PI]` when it is within a turn outside it.
fn wrap_pi(x: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    if x > PI {
        x - TAU
    } else if x < -PI {
        x + TAU
    } else {
        x
    }
}

const UNIT_AXES: [Vec3; 3] = [
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(0.0, 1.0, 0.0),
    Vec3::new(0.0, 0.0, 1.0),
];

/// The axis order of Euler angles: the axes the three angles of [`Quat::from_euler`] turn
/// about, first to last, each about the axis as the ones before left it (intrinsic). Only the
/// six Tait-Bryan orders, each axis once; more may be added.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum EulerOrder {
    XYZ,
    XZY,
    YXZ,
    YZX,
    ZXY,
    ZYX,
}

impl EulerOrder {
    /// Yaw about +Y (up), then pitch about +X, then roll about +Z: the angles a character
    /// controller or camera reads in the engine's right-handed, Y-up, −Z-forward frame.
    pub const YAW_PITCH_ROLL: EulerOrder = EulerOrder::YXZ;

    /// Every order.
    pub const ALL: [EulerOrder; 6] = [
        EulerOrder::XYZ,
        EulerOrder::XZY,
        EulerOrder::YXZ,
        EulerOrder::YZX,
        EulerOrder::ZXY,
        EulerOrder::ZYX,
    ];

    /// The axis indices (0 = X, 1 = Y, 2 = Z), first to last.
    pub const fn axes(self) -> [usize; 3] {
        match self {
            EulerOrder::XYZ => [0, 1, 2],
            EulerOrder::XZY => [0, 2, 1],
            EulerOrder::YXZ => [1, 0, 2],
            EulerOrder::YZX => [1, 2, 0],
            EulerOrder::ZXY => [2, 0, 1],
            EulerOrder::ZYX => [2, 1, 0],
        }
    }

    /// +1 for an even permutation of the extrinsic order `to_euler` works in, −1 for an odd one.
    fn parity(self) -> f32 {
        let [p, q, r] = self.axes();
        let (i, j, k) = (r as i32, q as i32, p as i32);
        ((i - j) * (j - k) * (k - i) / 2) as f32
    }
}

/// The Hamilton product: the rotation `rhs`, then `self`. The engine's one quaternion product
/// (MATH-15); its operation order is the one every copy it replaced used, so their bits are
/// unchanged. Not renormalised.
impl Mul for Quat {
    type Output = Quat;
    #[inline]
    fn mul(self, b: Quat) -> Quat {
        let a = self;
        Quat {
            x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
            w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        }
    }
}

impl MulAssign for Quat {
    #[inline]
    fn mul_assign(&mut self, rhs: Quat) {
        *self = *self * rhs;
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let scaled = Vec3::new(p.x * self.scale.x, p.y * self.scale.y, p.z * self.scale.z);
        self.rotation.rotate(scaled) + self.translation
    }

    /// `self * child`: `child`'s transform taken into `self`'s space, so
    /// `self.mul_transform(&child).transform_point(p)` is `self.transform_point(child.transform_point(p))`
    /// up to rounding when the scale is uniform. Translation is `self.transform_point` of the
    /// child's, rotation the product (not renormalised), scale the per-axis product. Under a
    /// rotated non-uniform scale it is the usual TRS approximation, since a shear has no TRS
    /// form. Only `+ - *`, so it is the same bits on every platform (MATH-15).
    pub fn mul_transform(&self, child: &Transform) -> Transform {
        Transform {
            translation: self.transform_point(child.translation),
            rotation: self.rotation * child.rotation,
            scale: Vec3::new(
                self.scale.x * child.scale.x,
                self.scale.y * child.scale.y,
                self.scale.z * child.scale.z,
            ),
        }
    }

    pub fn inverse(&self) -> Self {
        let inv_scale = Vec3::new(
            if self.scale.x.abs() > f32::EPSILON {
                1.0 / self.scale.x
            } else {
                0.0
            },
            if self.scale.y.abs() > f32::EPSILON {
                1.0 / self.scale.y
            } else {
                0.0
            },
            if self.scale.z.abs() > f32::EPSILON {
                1.0 / self.scale.z
            } else {
                0.0
            },
        );
        let inv_rot = self.rotation.inverse();
        let inv_trans = inv_rot.rotate(self.translation * -1.0);
        Self {
            translation: Vec3::new(
                inv_trans.x * inv_scale.x,
                inv_trans.y * inv_scale.y,
                inv_trans.z * inv_scale.z,
            ),
            rotation: inv_rot,
            scale: inv_scale,
        }
    }
}

/// [`Transform::mul_transform`]: `parent * child`.
impl Mul for Transform {
    type Output = Transform;
    #[inline]
    fn mul(self, child: Transform) -> Transform {
        self.mul_transform(&child)
    }
}

/// Authoritative world position in metres.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(transparent)]
pub struct WorldPos(pub DVec3);

impl WorldPos {
    pub const ORIGIN: Self = Self(DVec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    });
    pub const MAX_LOCAL_RANGE: f32 = 4096.0;

    pub fn relative_to(self, origin: WorldPos) -> Vec3 {
        Vec3::new(
            (self.0.x - origin.0.x) as f32,
            (self.0.y - origin.0.y) as f32,
            (self.0.z - origin.0.z) as f32,
        )
    }

    pub fn offset(self, local: Vec3) -> Self {
        Self(DVec3::new(
            self.0.x + f64::from(local.x),
            self.0.y + f64::from(local.y),
            self.0.z + f64::from(local.z),
        ))
    }

    pub fn distance(self, rhs: WorldPos) -> f64 {
        DVec3::new(self.0.x - rhs.0.x, self.0.y - rhs.0.y, self.0.z - rhs.0.z).length()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Aabb {
    pub center: Vec3,
    pub half_extents: Vec3,
}

impl Aabb {
    pub fn from_min_max(min: Vec3, max: Vec3) -> Self {
        let center = Vec3::new(
            (min.x + max.x) * 0.5,
            (min.y + max.y) * 0.5,
            (min.z + max.z) * 0.5,
        );
        let half_extents = Vec3::new(
            (max.x - min.x) * 0.5,
            (max.y - min.y) * 0.5,
            (max.z - min.z) * 0.5,
        );
        Self {
            center,
            half_extents,
        }
    }

    pub fn min(self) -> Vec3 {
        self.center - self.half_extents
    }

    pub fn max(self) -> Vec3 {
        self.center + self.half_extents
    }

    pub fn union(self, rhs: Aabb) -> Aabb {
        Self::from_min_max(
            Vec3::new(
                self.min().x.min(rhs.min().x),
                self.min().y.min(rhs.min().y),
                self.min().z.min(rhs.min().z),
            ),
            Vec3::new(
                self.max().x.max(rhs.max().x),
                self.max().y.max(rhs.max().y),
                self.max().z.max(rhs.max().z),
            ),
        )
    }

    pub fn contains_point(self, p: Vec3) -> bool {
        let d = p - self.center;
        d.x.abs() <= self.half_extents.x
            && d.y.abs() <= self.half_extents.y
            && d.z.abs() <= self.half_extents.z
    }

    pub fn intersects(self, rhs: Aabb) -> bool {
        let d = self.center - rhs.center;
        d.x.abs() <= self.half_extents.x + rhs.half_extents.x
            && d.y.abs() <= self.half_extents.y + rhs.half_extents.y
            && d.z.abs() <= self.half_extents.z + rhs.half_extents.z
    }
}

/// World-space bounds in `f64` metres: cells, regions, cook bounds and anything that is not
/// inside one local `f32` frame. `min` must not exceed `max` on any axis.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DAabb {
    pub min: WorldPos,
    pub max: WorldPos,
}

impl DAabb {
    pub fn from_center_half_extents(center: WorldPos, half_extents: DVec3) -> DAabb {
        DAabb {
            min: WorldPos(DVec3::new(
                center.0.x - half_extents.x,
                center.0.y - half_extents.y,
                center.0.z - half_extents.z,
            )),
            max: WorldPos(DVec3::new(
                center.0.x + half_extents.x,
                center.0.y + half_extents.y,
                center.0.z + half_extents.z,
            )),
        }
    }

    pub fn union(self, rhs: DAabb) -> DAabb {
        DAabb {
            min: WorldPos(DVec3::new(
                self.min.0.x.min(rhs.min.0.x),
                self.min.0.y.min(rhs.min.0.y),
                self.min.0.z.min(rhs.min.0.z),
            )),
            max: WorldPos(DVec3::new(
                self.max.0.x.max(rhs.max.0.x),
                self.max.0.y.max(rhs.max.0.y),
                self.max.0.z.max(rhs.max.0.z),
            )),
        }
    }

    /// True when `p` is inside or on the surface.
    pub fn contains_point(self, p: WorldPos) -> bool {
        p.0.x >= self.min.0.x
            && p.0.x <= self.max.0.x
            && p.0.y >= self.min.0.y
            && p.0.y <= self.max.0.y
            && p.0.z >= self.min.0.z
            && p.0.z <= self.max.0.z
    }

    /// True when every point of `rhs` is inside or on the surface.
    pub fn contains(self, rhs: DAabb) -> bool {
        self.contains_point(rhs.min) && self.contains_point(rhs.max)
    }

    /// True when the boxes overlap or touch.
    pub fn intersects(self, rhs: DAabb) -> bool {
        self.min.0.x <= rhs.max.0.x
            && self.max.0.x >= rhs.min.0.x
            && self.min.0.y <= rhs.max.0.y
            && self.max.0.y >= rhs.min.0.y
            && self.min.0.z <= rhs.max.0.z
            && self.max.0.z >= rhs.min.0.z
    }

    pub fn center(self) -> WorldPos {
        WorldPos(DVec3::new(
            (self.min.0.x + self.max.0.x) * 0.5,
            (self.min.0.y + self.max.0.y) * 0.5,
            (self.min.0.z + self.max.0.z) * 0.5,
        ))
    }

    /// Edge lengths on each axis.
    pub fn size(self) -> DVec3 {
        DVec3::new(
            self.max.0.x - self.min.0.x,
            self.max.0.y - self.min.0.y,
            self.max.0.z - self.min.0.z,
        )
    }

    /// Local `f32` bounds around `origin`. Debug-asserts that both corners are within
    /// [`WorldPos::MAX_LOCAL_RANGE`] of it.
    pub fn relative_to(self, origin: WorldPos) -> Aabb {
        let min = self.min.relative_to(origin);
        let max = self.max.relative_to(origin);
        debug_assert!(
            [min.x, min.y, min.z, max.x, max.y, max.z]
                .iter()
                .all(|v| v.abs() <= WorldPos::MAX_LOCAL_RANGE),
            "DAabb::relative_to: bounds reach past MAX_LOCAL_RANGE of the origin"
        );
        Aabb::from_min_max(min, max)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct StreamId(pub u64);

impl StreamId {
    pub const fn from_name(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut hash: u64 = 0xcbf29ce484222325;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u64;
            hash = hash.wrapping_mul(0x100000001b3);
            i += 1;
        }
        Self(hash)
    }
}

/// One SplitMix64 step: advances `state` and returns a well-mixed 64-bit value.
pub fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    mix64(*state)
}

/// The SplitMix64 finaliser: a bijective mix of 64 bits.
pub const fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// PCG32 stream. Same seed and stream id produce the same sequence on every platform.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
    inc: u64,
}

impl Rng {
    /// The stream for `(seed, stream)`. State and increment come from SplitMix64 over
    /// `seed ^ mix64(stream)`, so neighbouring seeds and small stream ids give unrelated
    /// sequences.
    pub fn stream(seed: u64, stream: StreamId) -> Self {
        let mut sm = seed ^ mix64(stream.0);
        let init = splitmix64(&mut sm);
        let inc = (splitmix64(&mut sm) << 1) | 1;
        let mut rng = Self { state: 0, inc };
        let _ = rng.next_u32();
        rng.state = rng.state.wrapping_add(init);
        let _ = rng.next_u32();
        rng
    }

    pub fn split(&mut self, stream: StreamId) -> Rng {
        let seed = self.next_u64();
        Rng::stream(seed, stream)
    }

    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(6364136223846793005).wrapping_add(self.inc);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    pub fn next_u64(&mut self) -> u64 {
        let lo = self.next_u32() as u64;
        let hi = self.next_u32() as u64;
        (hi << 32) | lo
    }

    /// A uniform integer in `range` (Lemire's multiply-shift with rejection, so unbiased).
    /// An empty range returns its start.
    pub fn range_u32(&mut self, range: Range<u32>) -> u32 {
        let span = range.end.saturating_sub(range.start);
        if span == 0 {
            return range.start;
        }
        let mut m = u64::from(self.next_u32()) * u64::from(span);
        if (m as u32) < span {
            let threshold = span.wrapping_neg() % span;
            while (m as u32) < threshold {
                m = u64::from(self.next_u32()) * u64::from(span);
            }
        }
        range.start + (m >> 32) as u32
    }

    /// A uniform float in `[0, 1)` from the top 24 bits.
    pub fn f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / ((1u32 << 24) as f32)
    }

    /// A uniform float in `[0, 1)` from the top 53 bits.
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    /// True with probability `p` (clamped to `[0, 1]`).
    pub fn chance(&mut self, p: f64) -> bool {
        self.f64() < p
    }
}

/// Stateless counter-based RNG: the same inputs give the same output on any thread, in any
/// order. Use it for per-entity randomness in parallel systems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HashRng {
    seed: u64,
}

impl HashRng {
    pub const fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// A value for `(a, b, purpose)`, for example `(entity bits, tick, StreamId::from_name("hit"))`.
    pub fn u64(self, a: u64, b: u64, purpose: StreamId) -> u64 {
        let mut x = mix64(self.seed ^ 0x6a09_e667_f3bc_c908);
        x = mix64(x ^ a);
        x = mix64(x.wrapping_add(0x9e37_79b9_7f4a_7c15) ^ b);
        mix64(x ^ purpose.0)
    }

    /// A float in `[0, 1)` for `(a, b, purpose)`.
    pub fn f32(self, a: u64, b: u64, purpose: StreamId) -> f32 {
        (self.u64(a, b, purpose) >> 40) as f32 / ((1u32 << 24) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daabb_contains_intersects_union_and_local() {
        let a = DAabb::from_center_half_extents(
            WorldPos(DVec3::new(100_000.0, 10.0, -50_000.0)),
            DVec3::new(64.0, 5.0, 64.0),
        );
        assert_eq!(a.min, WorldPos(DVec3::new(99_936.0, 5.0, -50_064.0)));
        assert_eq!(a.center(), WorldPos(DVec3::new(100_000.0, 10.0, -50_000.0)));
        assert_eq!(a.size(), DVec3::new(128.0, 10.0, 128.0));
        assert!(a.contains_point(a.min) && a.contains_point(a.max));
        assert!(!a.contains_point(WorldPos(DVec3::new(100_064.5, 10.0, -50_000.0))));
        let touching = DAabb {
            min: WorldPos(DVec3::new(100_064.0, 0.0, -50_064.0)),
            max: WorldPos(DVec3::new(100_100.0, 20.0, -50_000.0)),
        };
        assert!(a.intersects(touching) && touching.intersects(a));
        let apart = DAabb {
            min: WorldPos(DVec3::new(100_064.001, 0.0, -50_064.0)),
            max: WorldPos(DVec3::new(100_100.0, 20.0, -50_000.0)),
        };
        assert!(!a.intersects(apart));
        let u = a.union(apart);
        assert!(u.contains(a) && u.contains(apart) && !a.contains(u));
        assert_eq!(u.min.0.y, 0.0);
        assert_eq!(u.max.0.x, 100_100.0);
        let local = a.relative_to(WorldPos(DVec3::new(100_000.0, 0.0, -50_000.0)));
        assert_eq!(local.center, Vec3::new(0.0, 10.0, 0.0));
        assert_eq!(local.half_extents, Vec3::new(64.0, 5.0, 64.0));
    }

    #[test]
    fn vec2_constants_and_lengths() {
        assert_eq!(Vec2::X + Vec2::Y, Vec2::ONE);
        assert_eq!(Vec2::splat(2.5), Vec2::new(2.5, 2.5));
        let a = Vec2::new(1.0, 2.0);
        let b = Vec2::new(4.0, 6.0);
        assert_eq!(b.length_squared(), 52.0);
        assert_eq!(a.distance(b), 5.0);
        assert_eq!(a.distance_squared(b), 25.0);
        assert_eq!(Vec2::new(3.0, -4.0).perp(), Vec2::new(4.0, 3.0));
        assert_eq!(Vec2::X.perp(), Vec2::Y);
        assert_eq!(
            Vec2::new(1.0, -5.0).min(Vec2::new(-2.0, 3.0)),
            Vec2::new(-2.0, -5.0)
        );
        assert_eq!(
            Vec2::new(1.0, -5.0).max(Vec2::new(-2.0, 3.0)),
            Vec2::new(1.0, 3.0)
        );
        assert_eq!(Vec2::new(-1.5, 2.0).abs(), Vec2::new(1.5, 2.0));
    }

    #[test]
    fn vec2_try_normalize() {
        assert_eq!(
            Vec2::new(0.0, -3.0).try_normalize(),
            Some(Vec2::new(0.0, -1.0))
        );
        assert_eq!(Vec2::ZERO.try_normalize(), None);
        assert_eq!(Vec2::new(f32::NAN, 1.0).try_normalize(), None);
        assert_eq!(Vec2::new(f32::INFINITY, 1.0).try_normalize(), None);
        // A length whose reciprocal overflows is treated as zero.
        assert_eq!(Vec2::new(1e-40, 0.0).try_normalize(), None);
    }

    #[test]
    fn vector_operators() {
        let mut v = Vec2::new(2.0, -4.0);
        assert_eq!(-v, Vec2::new(-2.0, 4.0));
        assert_eq!(v / 2.0, Vec2::new(1.0, -2.0));
        assert_eq!(3.0 * v, v * 3.0);
        v += Vec2::ONE;
        assert_eq!(v, Vec2::new(3.0, -3.0));
        v -= Vec2::X;
        assert_eq!(v, Vec2::new(2.0, -3.0));
        v *= 2.0;
        assert_eq!(v, Vec2::new(4.0, -6.0));
        v /= 4.0;
        assert_eq!(v, Vec2::new(1.0, -1.5));

        let mut w = Vec3::new(1.0, -2.0, 4.0);
        assert_eq!(-w, Vec3::new(-1.0, 2.0, -4.0));
        assert_eq!(w / 2.0, Vec3::new(0.5, -1.0, 2.0));
        assert_eq!(2.0 * w, w * 2.0);
        w += Vec3::Z;
        w -= Vec3::X;
        w *= 2.0;
        w /= 4.0;
        assert_eq!(w, Vec3::new(0.0, -1.0, 2.5));
    }

    #[test]
    fn vec2_angles_round_trip_at_the_quadrant_boundaries() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        let _guard = det::STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let was = det::is_strict();
        for strict in [false, true] {
            det::set_strict(strict);
            for (dir, angle) in [
                (Vec2::X, 0.0),
                (Vec2::Y, FRAC_PI_2),
                (Vec2::new(-1.0, 0.0), PI),
                (-Vec2::Y, -FRAC_PI_2),
                (Vec2::ONE, FRAC_PI_4),
            ] {
                assert!(
                    (dir.to_angle() - angle).abs() < 1e-6,
                    "{dir:?} strict={strict}"
                );
                let back = Vec2::from_angle(angle);
                assert!(
                    back.distance(dir.normalize_or_zero()) < 1e-6,
                    "{angle} strict={strict}"
                );
                // f32 π is a little past π, so from_angle(π) has a y of about -8.7e-8 and reads
                // back as -π: compare the angles round the circle.
                let turn = (back.to_angle() - angle).rem_euclid(2.0 * PI);
                assert!(turn.min(2.0 * PI - turn) < 1e-6, "{angle} strict={strict}");
            }
            // -π names the same direction as π, and a -0.0 y reads as -π, as atan2 does.
            let back = Vec2::from_angle(-PI);
            assert!(back.distance(Vec2::new(-1.0, 0.0)) < 1e-6);
            assert!((back.to_angle().abs() - PI).abs() < 1e-6);
            assert_eq!((-Vec2::X).to_angle(), -PI);
        }
        det::set_strict(was);
    }

    #[test]
    fn vec_dot_cross_and_normalize() {
        let x = Vec3::X;
        let y = Vec3::Y;
        assert_eq!(x.dot(y), 0.0);
        assert_eq!(x.cross(y), Vec3::Z);
        let n = Vec3::new(3.0, 0.0, 0.0).normalize_or_zero();
        assert!((n.length() - 1.0).abs() < 1e-5);
        assert_eq!(Vec3::ZERO.normalize_or_zero(), Vec3::ZERO);
    }

    #[test]
    fn quat_rotates_up_around_x_toward_forward() {
        let q = Quat::from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_2);
        assert!(q.is_normalized());
        let rotated = q.rotate(Vec3::Y);
        assert!((rotated.x).abs() < 1e-5);
        assert!((rotated.y).abs() < 1e-5);
        assert!((rotated.z - 1.0).abs() < 1e-5);
    }

    #[test]
    fn transform_point_translates() {
        let t = Transform {
            translation: Vec3::new(2.0, 0.0, 0.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        assert_eq!(t.transform_point(Vec3::ZERO), Vec3::new(2.0, 0.0, 0.0));
    }

    #[test]
    fn aabb_contains_and_intersects() {
        let a = Aabb::from_min_max(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 2.0));
        assert!(a.contains_point(Vec3::new(1.0, 1.0, 1.0)));
        assert!(!a.contains_point(Vec3::new(3.0, 1.0, 1.0)));
        let b = Aabb::from_min_max(Vec3::new(1.5, 1.5, 1.5), Vec3::new(3.0, 3.0, 3.0));
        assert!(a.intersects(b));
        let c = Aabb::from_min_max(Vec3::new(4.0, 4.0, 4.0), Vec3::new(5.0, 5.0, 5.0));
        assert!(!a.intersects(c));
        assert!(a.union(c).contains_point(Vec3::new(4.5, 4.5, 4.5)));
    }

    #[test]
    fn world_pos_offset_round_trips_locally() {
        let origin = WorldPos(DVec3::new(1000.0, 0.0, -250.0));
        let moved = origin.offset(Vec3::new(1.5, -2.0, 0.25));
        let local = moved.relative_to(origin);
        assert!((local.x - 1.5).abs() < 1e-5);
        assert!((local.y + 2.0).abs() < 1e-5);
        assert!((moved.distance(origin) - Vec3::new(1.5, -2.0, 0.25).length() as f64).abs() < 1e-6);
    }

    #[test]
    fn rng_is_deterministic_and_splits() {
        let stream = StreamId::from_name("toss");
        let mut a = Rng::stream(7, stream);
        let mut b = Rng::stream(7, stream);
        let seq_a: Vec<_> = (0..8).map(|_| a.next_u32()).collect();
        let seq_b: Vec<_> = (0..8).map(|_| b.next_u32()).collect();
        assert_eq!(seq_a, seq_b);

        let mut parent = Rng::stream(7, stream);
        let mut child = parent.split(StreamId::from_name("child"));
        assert_ne!(parent.next_u32(), child.next_u32());

        let mut rng = Rng::stream(1, StreamId(1));
        let mean = (0..2000).map(|_| rng.f32()).sum::<f32>() / 2000.0;
        assert!((0.45..0.55).contains(&mean));
        assert!((0.0..1.0).contains(&Rng::stream(2, StreamId(2)).f32()));
    }

    #[test]
    fn rng_sequences_are_pinned() {
        // Golden values: a change here alters every seeded result in the engine and needs a
        // reviewed golden update.
        let mut rng = Rng::stream(7, StreamId::from_name("toss"));
        let seq: Vec<u32> = (0..4).map(|_| rng.next_u32()).collect();
        assert_eq!(seq, GOLDEN_TOSS);
        let mut sm = 0u64;
        assert_eq!(splitmix64(&mut sm), 0xe220_a839_7b1d_cdaf);
        let h = HashRng::new(1);
        assert_eq!(
            h.u64(2, 3, StreamId(4)),
            HashRng::new(1).u64(2, 3, StreamId(4))
        );
        assert_ne!(h.u64(2, 3, StreamId(4)), h.u64(3, 2, StreamId(4)));
        assert!((0.0..1.0).contains(&h.f32(9, 9, StreamId(9))));
    }

    const GOLDEN_TOSS: [u32; 4] = [2_683_299_032, 1_755_866_686, 2_309_787_450, 943_140_077];

    #[test]
    fn range_u32_is_unbiased() {
        // With a modulo, values below 2^30 would come up twice as often as the rest here.
        let mut rng = Rng::stream(3, StreamId::from_name("bias"));
        let span = 3u32 << 30;
        let n = 300_000;
        let low = (0..n).filter(|_| rng.range_u32(0..span) < 1 << 30).count();
        let share = low as f64 / f64::from(n);
        assert!((share - 1.0 / 3.0).abs() < 0.01, "{share}");
        let mut counts = [0u32; 6];
        for _ in 0..60_000 {
            counts[rng.range_u32(10..16) as usize - 10] += 1;
        }
        assert!(
            counts.iter().all(|c| (9_400..10_600).contains(c)),
            "{counts:?}"
        );
        assert_eq!(rng.range_u32(5..5), 5);
        assert_eq!(rng.range_u32(Range { start: 9, end: 2 }), 9);
    }

    #[test]
    fn neighbouring_seeds_and_streams_are_unrelated() {
        let first = |seed, stream| Rng::stream(seed, StreamId(stream)).next_u64();
        assert_ne!(first(1, 0), first(2, 0));
        assert_ne!(first(1, 0), first(1, 1));
        // The stream id is mixed before it meets the seed, so small ids do not cancel out.
        assert_ne!(first(1, 2), first(2, 1));
    }
}
