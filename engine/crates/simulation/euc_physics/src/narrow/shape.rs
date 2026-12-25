//! The convex shapes, each as a sharp core with a radius round it.

use euc_math::Vec3;

use super::hull::Hull;
use super::tree::Bounds;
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
    /// Two-sided: which side of a mesh is solid is `facing.rs`'s to say. No collider is one triangle.
    #[cfg_attr(not(any(test, feature = "test-faults")), expect(dead_code))]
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

    /// The box round it, radius and all.
    pub fn bounds(&self) -> Bounds {
        let low = |d: V| self.support(-d).dot(d);
        let high = |d: V| self.support(d).dot(d);
        let [x, y, z] = [0, 1, 2].map(V::axis);
        Bounds {
            low: v(low(x), low(y), low(z)),
            high: v(high(x), high(y), high(z)),
        }
        .grown(self.radius)
    }

    /// Calls `each` with the outward unit normal of every flat of the core.
    pub fn each_flat(&self, each: &mut impl FnMut(V)) {
        let mut both = |n: V| {
            each(n);
            each(-n);
        };
        match self.core {
            Core::Point | Core::Segment(_) => {}
            Core::Triangle([a, b, c]) => {
                if let Some(n) = (b - a).cross(c - a).unit() {
                    both(self.at.dir(n));
                }
            }
            Core::Box(_) => self.at.cols.into_iter().for_each(both),
            Core::Cylinder { .. } => both(self.at.cols[1]),
            Core::Hull(hull) => {
                for f in &hull.faces {
                    each(self.at.dir(f.normal));
                }
            }
        }
    }

    /// Calls `each` with the direction of every straight edge of the core, and of a cylinder's axis, of
    /// any length and either way.
    pub fn each_edge(&self, each: &mut impl FnMut(V)) {
        match self.core {
            Core::Point => {}
            Core::Segment(_) | Core::Cylinder { .. } => each(self.at.cols[1]),
            Core::Triangle([a, b, c]) => {
                for e in [b - a, c - b, a - c] {
                    each(self.at.dir(e.unit().unwrap_or(V::ZERO)));
                }
            }
            Core::Box(_) => self.at.cols.into_iter().for_each(each),
            Core::Hull(hull) => {
                for face in 0..hull.faces.len() {
                    let ring = hull.ring(face);
                    for (i, (from, _)) in ring.iter().enumerate() {
                        let to = ring[(i + 1) % ring.len()].0;
                        // Each edge is in two rings, once each way.
                        if *from < to {
                            let p = |i: u16| V::of(hull.vertices[usize::from(i)]);
                            let along = (p(to) - p(*from)).unit();
                            each(self.at.dir(along.unwrap_or(V::ZERO)));
                        }
                    }
                }
            }
        }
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
