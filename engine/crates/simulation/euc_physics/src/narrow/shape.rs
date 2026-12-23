//! The convex shapes, each as a sharp core with a radius round it.

use euc_math::Vec3;

use super::hull::Hull;
use super::vec::{v, Frame, V};

/// A convex shape in its own frame. Capsules and cylinders lie along local Y, and a capsule's
/// `half_height` is half its straight part, as in `ShapeRef`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Convex<'a> {
    Sphere {
        radius: f32,
    },
    Capsule {
        half_height: f32,
        radius: f32,
    },
    Box {
        half_extents: Vec3,
    },
    Cylinder {
        half_height: f32,
        radius: f32,
    },
    /// Two-sided: which side of a mesh is solid is the midphase's to say (PHYS-09b).
    Triangle([Vec3; 3]),
    Hull(&'a Hull),
}

/// A shape without its radius.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Core<'a> {
    Point,
    /// From `-half` to `+half` on Y.
    Segment(f64),
    Triangle([V; 3]),
    Box(V),
    Cylinder {
        half: f64,
        radius: f64,
    },
    Hull(&'a Hull),
}

/// A core placed in the pair's frame (shape A's own axes and origin).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Solid<'a> {
    pub core: Core<'a>,
    pub radius: f64,
    pub at: Frame,
}

/// The `s` for the sign of `d`, positive for zero.
pub(crate) fn sign(d: f64, s: f64) -> f64 {
    if d >= 0.0 {
        s
    } else {
        -s
    }
}

impl<'a> Solid<'a> {
    pub fn new(shape: &Convex<'a>, at: Frame) -> Solid<'a> {
        let (core, radius) = match *shape {
            Convex::Sphere { radius } => (Core::Point, radius),
            Convex::Capsule {
                half_height,
                radius,
            } => (Core::Segment(f64::from(half_height)), radius),
            Convex::Box { half_extents } => (Core::Box(V::of(half_extents)), 0.0),
            Convex::Cylinder {
                half_height,
                radius,
            } => (
                Core::Cylinder {
                    half: f64::from(half_height),
                    radius: f64::from(radius),
                },
                0.0,
            ),
            Convex::Triangle(t) => (Core::Triangle(t.map(V::of)), 0.0),
            Convex::Hull(hull) => (Core::Hull(hull), 0.0),
        };
        Solid {
            core,
            radius: f64::from(radius),
            at,
        }
    }

    /// The core's farthest point along `d`, which need not be a unit vector. Ties go to the
    /// lowest vertex.
    pub fn support(&self, d: V) -> V {
        self.at.point(self.core.support(self.at.inv_dir(d)))
    }

    /// A point inside.
    pub fn centre(&self) -> V {
        self.at.point(match self.core {
            Core::Triangle([a, b, c]) => (a + b + c) * (1.0 / 3.0),
            Core::Hull(hull) => hull.centre,
            _ => V::ZERO,
        })
    }

    /// The core's size, for rounding tolerances.
    pub fn reach(&self) -> f64 {
        match self.core {
            Core::Point => 0.0,
            Core::Segment(half) => half,
            Core::Triangle(t) => t.iter().map(|p| p.len()).fold(0.0, f64::max),
            Core::Box(h) => h.len(),
            Core::Cylinder { half, radius } => half + radius,
            Core::Hull(hull) => hull.reach,
        }
    }

    /// Whether every number is finite and the shape has a size: a box or cylinder no extent of which is
    /// zero, a triangle with an area. A ball or capsule may be a point or a line.
    pub fn is_valid(&self) -> bool {
        let sized = match self.core {
            Core::Point | Core::Hull(_) => true,
            Core::Segment(half) => half >= 0.0,
            Core::Triangle([a, b, c]) => (b - a).cross(c - a).unit().is_some(),
            Core::Box(h) => h.x > 0.0 && h.y > 0.0 && h.z > 0.0,
            Core::Cylinder { half, radius } => half > 0.0 && radius > 0.0,
        };
        sized && self.radius >= 0.0 && (self.radius + self.reach() + self.at.at.len()).is_finite()
    }
}

impl Core<'_> {
    pub fn support(&self, d: V) -> V {
        match self {
            Core::Point => V::ZERO,
            Core::Segment(half) => v(0.0, sign(d.y, *half), 0.0),
            Core::Triangle(t) => {
                let mut best = t[0];
                for p in &t[1..] {
                    if p.dot(d) > best.dot(d) {
                        best = *p;
                    }
                }
                best
            }
            Core::Box(h) => v(sign(d.x, h.x), sign(d.y, h.y), sign(d.z, h.z)),
            Core::Cylinder { half, radius } => {
                let out = v(d.x, 0.0, d.z).unit().unwrap_or(V::ZERO) * *radius;
                v(out.x, sign(d.y, *half), out.z)
            }
            Core::Hull(hull) => {
                let mut best = V::of(hull.vertices[0]);
                let mut most = best.dot(d);
                for q in &hull.vertices[1..] {
                    let q = V::of(*q);
                    let along = q.dot(d);
                    if along > most {
                        (best, most) = (q, along);
                    }
                }
                best
            }
        }
    }
}
