//! Pushing particles out of spheres, capsules and convexes.

use euc_math::{Quat, Vec3};

use super::solve::{p4, vec, Lanes, LANES, P4};
use super::{ClothCollider, ClothPlane, ClothShape};

/// The box of all particles. The spare ones sit at the origin, which only makes it larger.
pub(super) fn bounds(p: &[P4]) -> (Vec3, Vec3) {
    let (mut lo, mut hi) = ([f32::MAX; 4], [f32::MIN; 4]);
    for p in p {
        for i in 0..4 {
            lo[i] = if p[i] < lo[i] { p[i] } else { lo[i] };
            hi[i] = if p[i] > hi[i] { p[i] } else { hi[i] };
        }
    }
    (vec(lo), vec(hi))
}

/// A collider in the frame of the cloth's positions, grown by the cloth's thickness.
pub(super) enum Placed<'a> {
    /// A sphere is one of no length.
    Capsule {
        centre: Vec3,
        axis: Vec3,
        half: f32,
        radius: f32,
    },
    Convex {
        planes: &'a [ClothPlane],
        centre: Vec3,
        rotation: Quat,
        thickness: f32,
    },
}

impl<'a> Placed<'a> {
    pub fn new(c: &'a ClothCollider, centre: Vec3, thickness: f32) -> Placed<'a> {
        let up = Vec3::new(0.0, 1.0, 0.0);
        let (half, radius) = match &c.shape {
            ClothShape::Sphere { radius } => (0.0, *radius),
            ClothShape::Capsule {
                half_height,
                radius,
            } => (*half_height, *radius),
            ClothShape::Convex(planes) => {
                return Placed::Convex {
                    planes,
                    centre,
                    rotation: c.rotation,
                    thickness,
                }
            }
        };
        Placed::Capsule {
            centre,
            axis: c.rotation.rotate(up),
            half,
            radius: radius + thickness,
        }
    }

    /// False when no particle inside the box can be inside the collider.
    pub fn may_touch(&self, min: Vec3, max: Vec3) -> bool {
        match self {
            Placed::Capsule {
                centre,
                axis,
                half,
                radius,
            } => [
                (centre.x, axis.x, min.x, max.x),
                (centre.y, axis.y, min.y, max.y),
                (centre.z, axis.z, min.z, max.z),
            ]
            .iter()
            .all(|&(c, a, lo, hi)| {
                let reach = a.abs() * half + radius;
                c - reach <= hi && c + reach >= lo
            }),
            // The box is outside when it is wholly outside one plane.
            Placed::Convex {
                planes,
                centre,
                rotation,
                thickness,
            } => {
                let (mid, ext) = ((min + max) * 0.5 - *centre, (max - min) * 0.5);
                planes.iter().all(|p| {
                    let n = rotation.rotate(p.normal);
                    let reach = n.x.abs() * ext.x + n.y.abs() * ext.y + n.z.abs() * ext.z;
                    n.dot(mid) - reach <= p.offset + thickness
                })
            }
        }
    }

    /// Moves every free particle inside to the surface. `prev` is moved so that the particle's
    /// velocity is the collider's (`carried` is its move over the substep) plus what friction
    /// leaves of the slide, so being pushed out never throws it.
    pub fn push_out(
        &self,
        p: &mut [P4],
        prev: &mut [P4],
        free: &[f32],
        friction: f32,
        carried: Vec3,
    ) {
        for at in (0..free.len()).step_by(LANES) {
            let depth = self.depths(p, at);
            if depth.iter().all(|d| *d <= 0.0) {
                continue;
            }
            for (lane, depth) in depth.into_iter().enumerate() {
                let i = at + lane;
                if depth <= 0.0 || free[i] == 0.0 {
                    continue;
                }
                let from = vec(p[i]);
                let n = self.normal(from);
                let slide = from - vec(prev[i]) - carried;
                let slide = slide - n * slide.dot(n);
                let len = slide.length();
                // Coulomb: friction undoes at most `friction` times the push.
                let undone = if len > friction * depth {
                    friction * depth / len
                } else {
                    1.0
                };
                let to = from + n * depth - slide * undone;
                p[i] = p4(to);
                prev[i] = p4(to - carried - slide * (1.0 - undone));
            }
        }
    }

    /// How deep the eight particles from `at` are; 0 or less is outside.
    #[inline(always)]
    fn depths(&self, p: &[P4], at: usize) -> Lanes {
        let centre = match self {
            Placed::Capsule { centre, .. } | Placed::Convex { centre, .. } => *centre,
        };
        let (mut x, mut y, mut z) = ([0.0; LANES], [0.0; LANES], [0.0; LANES]);
        for (i, p) in p[at..at + LANES].iter().enumerate() {
            x[i] = p[0] - centre.x;
            y[i] = p[1] - centre.y;
            z[i] = p[2] - centre.z;
        }
        match self {
            Placed::Capsule {
                axis, half, radius, ..
            } => {
                let mut out = [0.0; LANES];
                for i in 0..LANES {
                    let t = x[i] * axis.x + y[i] * axis.y + z[i] * axis.z;
                    let t = if t > *half { *half } else { t };
                    let t = if t < -half { -half } else { t };
                    let (dx, dy, dz) = (x[i] - axis.x * t, y[i] - axis.y * t, z[i] - axis.z * t);
                    out[i] = radius - (dx * dx + dy * dy + dz * dz).sqrt();
                }
                out
            }
            Placed::Convex {
                planes,
                rotation,
                thickness,
                ..
            } => {
                let mut out = [f32::MAX; LANES];
                for plane in *planes {
                    let n = rotation.rotate(plane.normal);
                    let offset = plane.offset + thickness;
                    for i in 0..LANES {
                        let d = offset - (x[i] * n.x + y[i] * n.y + z[i] * n.z);
                        out[i] = if d < out[i] { d } else { out[i] };
                    }
                    if out.iter().all(|d| *d <= 0.0) {
                        break;
                    }
                }
                out
            }
        }
    }

    /// The way out from `p`, which is inside.
    fn normal(&self, p: Vec3) -> Vec3 {
        match self {
            Placed::Capsule {
                centre, axis, half, ..
            } => {
                let d = p - *centre;
                let t = d.dot(*axis).min(*half).max(-half);
                let d = d - *axis * t;
                let len = d.length();
                if len > 1e-6 {
                    return d * (1.0 / len);
                }
                // On the axis itself: any way across it, the same one every time.
                let side = if axis.x.abs() < 0.9 {
                    Vec3::new(1.0, 0.0, 0.0)
                } else {
                    Vec3::new(0.0, 0.0, 1.0)
                };
                axis.cross(side).normalize_or_zero()
            }
            Placed::Convex {
                planes,
                centre,
                rotation,
                ..
            } => {
                let d = p - *centre;
                let mut best = (f32::MAX, Vec3::new(0.0, 1.0, 0.0));
                for plane in *planes {
                    let n = rotation.rotate(plane.normal);
                    let depth = plane.offset - n.dot(d);
                    if depth < best.0 {
                        best = (depth, n);
                    }
                }
                best.1
            }
        }
    }
}
