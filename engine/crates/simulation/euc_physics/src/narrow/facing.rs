//! Which ways a triangle of a surface may push: out of its front, and at an edge or corner only where the
//! surface does not go on rising past it. An edge inside a flat or hollow stretch is no edge at all to
//! whatever slides over it.

use super::analytic::Closest;
use super::sat::push_along;
use super::shape::{Core, Solid};
use super::surface::{Beside, Surface};
use super::vec::{v, Frame, V};

/// Sines below this, of a direction against a face or an edge, are rounding.
const LEVEL: f64 = 1e-5;

/// Whether a triangle may push along a direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stance {
    /// No part of the surface round the place it pushes from stands farther out that way.
    Proud,
    /// Only a height field taken to go on past its border does.
    Border,
    /// It pushes backwards, or the surface beside it stands farther out.
    Buried,
}

/// One triangle of a surface, placed in the pair's frame.
pub(crate) struct Facet<'a> {
    pub surface: Surface<'a>,
    pub index: u32,
    pub at: Frame,
    /// In the surface's own frame.
    pub corners: [V; 3],
    normal: V,
}

impl<'a> Facet<'a> {
    /// `None` for a triangle with no area.
    pub fn new(surface: Surface<'a>, index: u32, at: Frame) -> Option<Facet<'a>> {
        let corners = surface.triangle(index);
        let [a, b, c] = corners;
        Some(Facet {
            surface,
            index,
            at,
            corners,
            normal: (b - a).cross(c - a).unit()?,
        })
    }

    pub fn solid(&self) -> Solid<'static> {
        Solid {
            core: Core::Triangle(self.corners),
            radius: 0.0,
            at: self.at,
        }
    }

    /// Straight out of its front, in the pair's frame.
    pub fn out(&self) -> V {
        self.at.dir(self.normal)
    }

    /// How far in front of its plane the point `p` of the pair's frame is.
    pub fn in_front(&self, p: V) -> f64 {
        (self.at.inv_point(p) - self.corners[0]).dot(self.normal)
    }

    /// Whether `p` is farther out along the unit `n` than all of the triangle. What a triangle pushes must
    /// have its middle on the side it is pushed to.
    pub fn is_ahead(&self, p: V, n: V) -> bool {
        (p - self.solid().support(n)).dot(n) >= 0.0
    }

    /// Whether it may push along the unit `n` of the pair's frame.
    pub fn stance(&self, n: V) -> Stance {
        let n = self.at.inv_dir(n);
        let square = n.cross(self.normal).len() <= LEVEL;
        let ahead = n.dot(self.normal);
        if ahead < -LEVEL {
            return Stance::Buried;
        }
        if square {
            return Stance::Proud;
        }
        // The corners farthest out along `n`: one is a corner that pushes, two an edge.
        let [a, b, c] = self.corners;
        let size = (b - a).len().max((c - b).len()).max((a - c).len());
        let along = self.corners.map(|p| p.dot(n));
        let top = along[0].max(along[1]).max(along[2]);
        let mut out = along.map(|d| top - d <= LEVEL * size);
        if out == [true; 3] {
            // A long thin triangle, a little off square: it is an edge that pushes.
            let low = along[0].min(along[1]).min(along[2]);
            if let Some(k) = (0..3).rev().find(|k| along[*k] <= low) {
                out[k] = false;
            }
        }
        let mut found = Stance::Proud;
        let mut look = |way: &dyn Fn(V) -> V, beside: Beside| {
            let (there, stance) = match beside {
                Beside::Goes(p) => (p, Stance::Buried),
                Beside::Ends(p) => (p, Stance::Border),
            };
            let way = way(there);
            if way.dot(n) > LEVEL * way.len() && found != Stance::Buried {
                found = stance;
            }
        };
        match (0..3).filter(|k| out[*k]).count() {
            1 => {
                let k = (0..3).find(|k| out[*k]).unwrap_or(0);
                let way = |p| p - self.corners[k];
                self.surface.round(self.index, k, &mut |p| look(&way, p));
            }
            2 => {
                let k = (0..3).find(|k| out[*k] && out[(*k + 1) % 3]).unwrap_or(0);
                let way = |p| self.away(k, p);
                self.surface.across(self.index, k, &mut |p| look(&way, p));
            }
            _ => return Stance::Buried,
        }
        found
    }

    /// From edge `k` square across to `p`.
    fn away(&self, k: usize, p: V) -> V {
        let edge = self.corners[(k + 1) % 3] - self.corners[k];
        let way = p - self.corners[k];
        way - edge * (way.dot(edge) / edge.dot(edge))
    }

    /// Whether any direction but its own normal is open to edge `k`: the surface ends there, or falls
    /// away.
    fn stands_out(&self, k: usize) -> bool {
        let mut open = true;
        self.surface.across(self.index, k, &mut |p| {
            let (Beside::Goes(p) | Beside::Ends(p)) = p;
            let way = self.away(k, p);
            open &= way.dot(self.normal) < -LEVEL * way.len();
        });
        open
    }

    /// The least push along a direction it may push in that parts it from `other`, whose core it
    /// overlaps: out of its front, off a face of `other`, or off the crossing of two edges. The normal
    /// runs from the triangle to `other`. `None` when `middle`, the other shape's, is past every way out.
    pub fn least_push(&self, other: &Solid<'_>, middle: V) -> Option<Closest> {
        let own = self.solid();
        let front = self.out();
        let mut best = (front, f64::INFINITY);
        if self.is_ahead(middle, front) {
            best.1 = push_along(&own, other, front);
        }
        if let Core::Cylinder { .. } = other.core {
            for k in (0..3).filter(|k| self.stands_out(*k)) {
                self.push_off_rim(&own, other, k, middle, &mut best);
            }
        }
        let mut attempt = |n: V| {
            for n in [n, -n] {
                let push = push_along(&own, other, n);
                if push < best.1 - super::sat::FACE_FIRST
                    && self.stance(n) == Stance::Proud
                    && self.is_ahead(middle, n)
                {
                    best = (n, push);
                }
            }
        };
        // Out of a face of `other` is into the triangle.
        other.each_flat(&mut attempt);
        if let Core::Cylinder { .. } = other.core {
            // The side against each corner.
            for p in self.corners {
                let p = other.at.inv_point(self.at.point(p));
                if let Some(n) = v(p.x, 0.0, p.z).unit() {
                    attempt(other.at.dir(n));
                }
            }
        }
        for k in 0..3 {
            if !self.stands_out(k) {
                continue;
            }
            let edge = self.at.dir(self.corners[(k + 1) % 3] - self.corners[k]);
            other.each_edge(&mut |f| {
                let n = edge.cross(f);
                if n.dot(n) > 1e-16 * edge.dot(edge)
                    && let Some(n) = n.unit()
                {
                    attempt(n);
                }
            });
        }
        best.1.is_finite().then_some(Closest {
            normal: best.0,
            gap: -best.1,
            pair: None,
        })
    }

    /// The least push off edge `k` against a cylinder, whose rim gives no list of directions: the way
    /// round the edge from the front is sampled, and the best sample walked downhill.
    fn push_off_rim(
        &self,
        own: &Solid<'_>,
        other: &Solid<'_>,
        k: usize,
        middle: V,
        best: &mut (V, f64),
    ) {
        const STEPS: i32 = 16;
        let edge = self.corners[(k + 1) % 3] - self.corners[k];
        let Some(side) = edge.cross(self.normal).unit() else {
            return;
        };
        // From the front (0) round to straight out sideways (1). Past that the triangle on the other
        // side of the edge is the one in front.
        let way = |t: f64| (self.normal * (1.0 - t) + side * t).unit();
        let push = |t: f64| {
            way(t)
                .map(|n| self.at.dir(n))
                .filter(|n| self.stance(*n) == Stance::Proud && self.is_ahead(middle, *n))
                .map_or(f64::INFINITY, |n| push_along(own, other, n))
        };
        let (mut at, mut least) = (0.0, f64::INFINITY);
        for i in 0..=STEPS {
            let t = f64::from(i) / f64::from(STEPS);
            let p = push(t);
            if p < least {
                (at, least) = (t, p);
            }
        }
        let mut step = 0.5 / f64::from(STEPS);
        while step > 1e-7 {
            let (down, up) = ((at - step).max(0.0), (at + step).min(1.0));
            let (p, q) = (push(down), push(up));
            if p < least && p <= q {
                (at, least) = (down, p);
            } else if q < least {
                (at, least) = (up, q);
            } else {
                step *= 0.5;
            }
        }
        if least < best.1 - super::sat::FACE_FIRST
            && let Some(n) = way(at)
        {
            *best = (self.at.dir(n), least);
        }
    }
}
