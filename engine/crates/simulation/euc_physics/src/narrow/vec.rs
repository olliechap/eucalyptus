//! `f64` vectors and frames for the kernel: `+ - * /` and `sqrt` only.

use std::ops::{Add, Mul, Neg, Sub};

use euc_math::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct V {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub(crate) const fn v(x: f64, y: f64, z: f64) -> V {
    V { x, y, z }
}

impl V {
    pub const ZERO: V = v(0.0, 0.0, 0.0);
    pub const Y: V = v(0.0, 1.0, 0.0);

    pub fn of(p: Vec3) -> V {
        v(f64::from(p.x), f64::from(p.y), f64::from(p.z))
    }

    pub fn f32(self) -> Vec3 {
        Vec3::new(self.x as f32, self.y as f32, self.z as f32)
    }

    pub fn dot(self, o: V) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: V) -> V {
        v(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }

    /// The unit vector, or `None` for a zero or non-finite one.
    pub fn unit(self) -> Option<V> {
        // Scaled first, so a tiny vector's square does not underflow.
        let m = self.x.abs().max(self.y.abs()).max(self.z.abs());
        if !(m > 0.0 && m.is_finite()) {
            return None;
        }
        let s = v(self.x / m, self.y / m, self.z / m);
        Some(s * (1.0 / s.len()))
    }

    pub fn axis(i: usize) -> V {
        v(
            f64::from(u8::from(i == 0)),
            f64::from(u8::from(i == 1)),
            f64::from(u8::from(i == 2)),
        )
    }

    pub fn get(self, i: usize) -> f64 {
        [self.x, self.y, self.z][i]
    }

    /// A unit vector square to this unit vector, the same one every time.
    pub fn any_perpendicular(self) -> V {
        let (x, y, z) = (self.x.abs(), self.y.abs(), self.z.abs());
        let i = if y <= x && y <= z {
            1
        } else if z <= x {
            2
        } else {
            0
        };
        self.cross(V::axis(i)).unit().unwrap_or(V::Y)
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        v(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        v(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for V {
    type Output = V;
    fn mul(self, s: f64) -> V {
        v(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for V {
    type Output = V;
    fn neg(self) -> V {
        v(-self.x, -self.y, -self.z)
    }
}

/// A rotation (its columns) and a translation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub cols: [V; 3],
    pub at: V,
}

impl Frame {
    pub const IDENTITY: Frame = Frame {
        cols: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)],
        at: V::ZERO,
    };

    /// The rotation `q` stands for: normalised in `f64`, as PHYS-24's frames are, since an `f32`
    /// quaternion is off unit length by up to about 1e-7. `None` for a zero or non-finite one.
    pub fn rotation(q: Quat) -> Option<[V; 3]> {
        let (x, y, z, w) = (
            f64::from(q.x),
            f64::from(q.y),
            f64::from(q.z),
            f64::from(q.w),
        );
        let n = x * x + y * y + z * z + w * w;
        if !(n > 0.0 && n.is_finite()) {
            return None;
        }
        let s = 2.0 / n;
        Some([
            v(
                1.0 - s * (y * y + z * z),
                s * (x * y + w * z),
                s * (x * z - w * y),
            ),
            v(
                s * (x * y - w * z),
                1.0 - s * (x * x + z * z),
                s * (y * z + w * x),
            ),
            v(
                s * (x * z + w * y),
                s * (y * z - w * x),
                1.0 - s * (x * x + y * y),
            ),
        ])
    }

    pub fn dir(&self, d: V) -> V {
        self.cols[0] * d.x + self.cols[1] * d.y + self.cols[2] * d.z
    }

    pub fn inv_dir(&self, d: V) -> V {
        v(
            self.cols[0].dot(d),
            self.cols[1].dot(d),
            self.cols[2].dot(d),
        )
    }

    pub fn point(&self, p: V) -> V {
        self.dir(p) + self.at
    }

    pub fn inv_point(&self, p: V) -> V {
        self.inv_dir(p - self.at)
    }
}
