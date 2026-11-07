//! Queries over a game's moving bodies (TILE-09, TILE-10): what is in this circle or this arc
//! in front of me, and the first body a ray passes within reach of before it meets a wall.
//!
//! Bodies are the game's: a slice of ids, positions and radii it builds each tick from whatever
//! it keeps (players, the dead, raiders). The engine keeps no index of them; a slice scan in
//! order is deterministic and, for the few hundred bodies near an attack, cheap. The cells and
//! blockers of a [`CollisionWorld`] stop rays and sight. Queries use only `+ − × ÷` and `sqrt`
//! (the arc's edges are made once with `euc_math::det`), allocate nothing, and report results in
//! slice order.

use euc_math::Vec2;

use crate::CollisionWorld;

/// A circle the game moves: its id (the game's own handle), centre and radius in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub id: u32,
    pub pos: Vec2,
    pub radius: f32,
}

/// The first body a ray reached: its id and index in the slice, how far along the ray, and the
/// point where the ray entered its reach.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyHit {
    pub id: u32,
    pub index: usize,
    pub distance: f32,
    pub point: Vec2,
}

/// A sector in front of an origin: everything within `radius` of `origin` and within
/// `half_angle` of `facing`. A half angle of π or more is a full circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sector {
    origin: Vec2,
    facing: Vec2,
    radius: f32,
    /// The cosine of the half angle.
    cos_half: f32,
    /// The two edge directions, unit length.
    left: Vec2,
    right: Vec2,
    full: bool,
}

impl Sector {
    /// A sector at `origin` facing `facing` (any length; zero or not finite faces +x), opening
    /// `half_angle` radians either side (clamped to 0 to π), out to `radius` metres (negative or
    /// not finite is 0).
    pub fn new(origin: Vec2, facing: Vec2, half_angle: f32, radius: f32) -> Self {
        let facing = if facing.x.is_finite() && facing.y.is_finite() {
            facing.normalize_or_zero()
        } else {
            Vec2::ZERO
        };
        let facing = if facing == Vec2::ZERO {
            Vec2::new(1.0, 0.0)
        } else {
            facing
        };
        let half = if half_angle.is_finite() {
            half_angle.clamp(0.0, std::f32::consts::PI)
        } else {
            0.0
        };
        let (s, c) = (euc_math::det::sin(half), euc_math::det::cos(half));
        let rotate = |v: Vec2, s: f32| Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c);
        Self {
            origin,
            facing,
            radius: if radius.is_finite() {
                radius.max(0.0)
            } else {
                0.0
            },
            cos_half: c,
            left: rotate(facing, s),
            right: rotate(facing, -s),
            full: half >= std::f32::consts::PI,
        }
    }

    pub fn origin(&self) -> Vec2 {
        self.origin
    }

    pub fn facing(&self) -> Vec2 {
        self.facing
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    /// True when a circle at `center` of radius `r` overlaps the sector.
    pub fn overlaps(&self, center: Vec2, r: f32) -> bool {
        let r = if r.is_finite() { r.max(0.0) } else { 0.0 };
        let to = center - self.origin;
        let reach = self.radius + r;
        let d2 = to.dot(to);
        if d2 > reach * reach {
            return false;
        }
        if self.full || d2 <= r * r {
            return true;
        }
        // Centre inside the wedge: the angle test, without trig.
        if to.dot(self.facing) >= self.cos_half * d2.sqrt() {
            return true;
        }
        // Otherwise it can still touch one of the straight edges.
        segment_near(self.origin, self.left, self.radius, center, r)
            || segment_near(self.origin, self.right, self.radius, center, r)
    }
}

/// True when the segment from `o` along the unit `dir` for `len` passes within `r` of `p`.
fn segment_near(o: Vec2, dir: Vec2, len: f32, p: Vec2, r: f32) -> bool {
    let t = (p - o).dot(dir).clamp(0.0, len);
    let q = o + dir * t;
    let d = p - q;
    d.dot(d) <= r * r
}

fn finite_radius(r: f32) -> f32 {
    if r.is_finite() {
        r.max(0.0)
    } else {
        0.0
    }
}

/// Pushes the id of every body whose circle overlaps the circle at `center` of `radius`, in
/// slice order. `out` is cleared first.
pub fn overlap_circle(bodies: &[Body], center: Vec2, radius: f32, out: &mut Vec<u32>) {
    out.clear();
    let radius = finite_radius(radius);
    for b in bodies {
        let reach = radius + finite_radius(b.radius);
        let d = b.pos - center;
        if d.dot(d) <= reach * reach {
            out.push(b.id);
        }
    }
}

/// Pushes the id of every body whose circle overlaps `arc`, in slice order. `out` is cleared
/// first.
pub fn overlap_arc(bodies: &[Body], arc: &Sector, out: &mut Vec<u32>) {
    out.clear();
    for b in bodies {
        if arc.overlaps(b.pos, b.radius) {
            out.push(b.id);
        }
    }
}

/// Where a ray from `origin` along the unit `d` first comes within `r` of `c`, if it does within
/// `max`: the distance along the ray. An origin already within reach is distance 0.
fn ray_circle(origin: Vec2, d: Vec2, max: f32, c: Vec2, r: f32) -> Option<f32> {
    let m = origin - c;
    let k = m.dot(m) - r * r;
    if k <= 0.0 {
        return Some(0.0);
    }
    let b = m.dot(d);
    if b > 0.0 {
        return None;
    }
    let disc = b * b - k;
    if disc < 0.0 {
        return None;
    }
    let t = -b - disc.sqrt();
    (t <= max).then_some(t.max(0.0))
}

impl CollisionWorld {
    /// [`overlap_arc`], keeping only the bodies whose centre the arc's origin can see: nothing
    /// that blocks rays lies between them ([`CollisionWorld::line_of_sight`]). A swing does not
    /// reach through a wall.
    pub fn overlap_arc_visible(&self, bodies: &[Body], arc: &Sector, out: &mut Vec<u32>) {
        out.clear();
        for b in bodies {
            if arc.overlaps(b.pos, b.radius) && self.line_of_sight(arc.origin, b.pos) {
                out.push(b.id);
            }
        }
    }

    /// The first body a ray from `origin` along `dir` passes within `pad` plus the body's radius
    /// of, before the first cell or blocker that stops rays ([`CollisionWorld::raycast`]) and
    /// within `max_distance`. Bodies at the same distance go to the earlier one in the slice; a
    /// body in `skip` (the shooter) is never hit. `None` for a zero or non-finite `dir`.
    pub fn raycast_bodies(
        &self,
        bodies: &[Body],
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        pad: f32,
        skip: Option<u32>,
    ) -> Option<BodyHit> {
        let len = dir.length();
        if !(len > f32::EPSILON && len.is_finite()) || max_distance.is_nan() || max_distance < 0.0 {
            return None;
        }
        let d = dir * (1.0 / len);
        let limit = self
            .raycast(origin, d, max_distance)
            .map_or(max_distance, |wall| wall.distance);
        let pad = finite_radius(pad);
        let mut best: Option<BodyHit> = None;
        for (index, b) in bodies.iter().enumerate() {
            if skip == Some(b.id) {
                continue;
            }
            let reach = finite_radius(b.radius) + pad;
            let bound = best.map_or(limit, |h| h.distance);
            if let Some(t) = ray_circle(origin, d, bound, b.pos, reach)
                && best.is_none_or(|h| t < h.distance)
            {
                best = Some(BodyHit {
                    id: b.id,
                    index,
                    distance: t,
                    point: origin + d * t,
                });
            }
        }
        best
    }
}
