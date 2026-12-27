//! The in-house narrow phase's kernel (PHYS-09a): where two convex shapes touch.
//!
//! [`contact`] is a pure function of two shapes and their poses. It finds the gap between them (or how
//! far they overlap), the direction from one to the other, and up to four points that hold them
//! apart, each with an id that stays the same while the same parts touch. [`contacts`] does the same for
//! triangle meshes, height fields and compounds, part by part (`narrow/midphase.rs`, PHYS-09b).
//! The step takes its contacts from them in a world with in-house detection (`detect.rs`, PHYS-09c),
//! which only tests turn on yet. The queries and the mover do not use them.
//!
//! **From tick to tick.** [`contacts`] takes the patches it gave last tick. The way out of last tick is
//! tried first and kept unless another is shorter by more than the search's tolerance, and points that
//! held the pair stay unless others hold it better by more than a little.
//!
//! **Cores.** A shape is a sharp core with a radius round it: a ball is a point, a capsule a segment.
//! Cores that are apart have one closest pair, and their radii come off afterwards, so a rounded
//! shape's contact never needs the overlap search until its cores meet. (parry finds no closest pair
//! for whole capsules that overlap, which is where its normals went up to 90° wrong: PHYS-22, PHYS-24.)
//!
//! **Which method.** Balls against anything but a hull, and two capsules, have closed forms
//! (`narrow/analytic.rs`). So has a capsule, a cylinder or a hull that lies over the inside of a flat of
//! a triangle or a box, and a capsule clear of a triangle. Otherwise GJK (`narrow/gjk.rs`) measures cores that are apart. Cores that
//! overlap are parted along the least push: by trying every separating axis for segments, triangles and
//! boxes (`narrow/sat.rs`), and by growing a polytope for cylinders and hulls (`narrow/epa.rs`). Then
//! `narrow/manifold.rs` clips the parts that face each other.
//!
//! **Numbers.** Shapes and poses come in as `f32` and all the work is `f64`, in shape A's axes about
//! its origin, so two shapes a kilometre from the region's origin get the answer they get at it. Only
//! `+ - * /`, comparisons and `sqrt`, never fused, so the bits are the same on every target. A
//! [`Scratch`] is made once and reused; after that nothing allocates, once it has grown to the largest
//! composite contact it has seen.

use euc_math::{Quat, Vec3};

mod analytic;
mod beside;
mod compound;
mod epa;
mod facing;
mod gjk;
mod hull;
mod manifold;
mod midphase;
#[cfg(feature = "test-faults")]
pub mod probe;
mod sat;
mod shape;
mod surface;
mod tree;
mod vec;

pub(crate) use beside::{is_free, weigh, Memory as Weighing, Placed, Push, Seen, Weighed};
pub(crate) use compound::{Compound, Piece};
pub(crate) use hull::Hull;
pub(crate) use manifold::FeatureId;
pub(crate) use midphase::{contacts, Patch, PatchPoint, Shape};
pub(crate) use shape::Convex;
pub(crate) use surface::{Field, Mesh};

use analytic::Closest;
use manifold::{Candidate, Facing, Last};
use shape::{Core, Solid};
use vec::{Frame, V};

/// Where a shape is: its frame's place and turn, in metres from the region's origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    pub position: Vec3,
    pub rotation: Quat,
}

/// One point of a contact, on each shape in that shape's own frame, so it is as exact far from the
/// region's origin as at it.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct ContactPoint {
    pub on_a: Vec3,
    pub on_b: Vec3,
    /// How far apart the shapes are here along the normal; negative where they overlap.
    pub gap: f32,
    /// The part of each shape the point is on.
    pub feature: [FeatureId; 2],
}

/// Where two shapes touch, or would within the prediction distance.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Contact {
    /// The unit direction from A to B, in the region's axes: moving B along it parts them.
    pub normal: Vec3,
    points: [ContactPoint; 4],
    count: u8,
}

impl Contact {
    /// One to four points, in the order of their features.
    pub fn points(&self) -> &[ContactPoint] {
        &self.points[..usize::from(self.count)]
    }
}

/// Working memory for [`contact`], one per thread.
pub(crate) struct Scratch {
    polytope: epa::Polytope,
    facing: [Facing; 2],
    points: Vec<Candidate>,
    /// How the pair touched last tick; empty to start it cold.
    last: Last,
    composite: midphase::Memory,
}

impl Scratch {
    /// The clip of two outlines: two ends an edge of one, and the other's corners; and the closest pair.
    const MAX_POINTS: usize = 3 * manifold::MAX_OUTLINE + 1;

    pub fn new() -> Scratch {
        Scratch {
            polytope: epa::Polytope::new(),
            facing: [Facing::new(), Facing::new()],
            points: Vec::with_capacity(Self::MAX_POINTS),
            last: Last::new(),
            composite: midphase::Memory::default(),
        }
    }

    /// The overlap searches since this was made whose push is not proven the least, to tolerance.
    pub fn unproven(&self) -> epa::Unproven {
        self.polytope.unproven
    }
}

/// Where `a` and `b` touch, with the points no more than `prediction` metres apart, or `None` when the
/// shapes are farther apart than that. A number that is not finite, or a
/// shape with no size ([`Solid::is_valid`]), is no contact.
#[cfg(any(test, feature = "test-faults"))]
pub(crate) fn contact(
    a: &Convex<'_>,
    at_a: &Placement,
    b: &Convex<'_>,
    at_b: &Placement,
    prediction: f32,
    scratch: &mut Scratch,
) -> Option<Contact> {
    scratch.last.clear();
    touch(a, at_a, b, at_b, prediction, scratch)
}

/// [`contact`], with the points and the way out of last tick, `scratch.last`, tried first.
fn touch(
    a: &Convex<'_>,
    at_a: &Placement,
    b: &Convex<'_>,
    at_b: &Placement,
    prediction: f32,
    scratch: &mut Scratch,
) -> Option<Contact> {
    let turn_a = Frame {
        cols: Frame::rotation(at_a.rotation)?,
        at: V::ZERO,
    };
    let turn_b = Frame::rotation(at_b.rotation)?;
    let a = Solid::new(a, Frame::IDENTITY);
    let b = Solid::new(
        b,
        Frame {
            cols: turn_b.map(|c| turn_a.inv_dir(c)),
            at: turn_a.inv_dir(V::of(at_b.position) - V::of(at_a.position)),
        },
    );
    let prediction = f64::from(prediction);
    if !(a.is_valid() && b.is_valid() && prediction.is_finite()) {
        return None;
    }
    let radii = a.radius + b.radius;
    let within = prediction + radii;
    scratch.polytope.last = scratch.last.normal([0; 2]);
    let closest = closest(&a, &b, within, &mut scratch.polytope);
    scratch.polytope.last = None;
    let mut closest = closest?;
    if closest.gap > within {
        return None;
    }

    let n = closest.normal;
    let points = &mut scratch.points;
    meet(&a, &b, n, &mut scratch.facing, points);
    if points.is_empty() && closest.pair.is_none() {
        closest.pair = last_touch(&a, &b, &closest);
    }
    manifold::reduce(points, &closest, within, a.radius, &scratch.last);

    let mut out = Contact {
        normal: turn_a.dir(n).f32(),
        ..Contact::default()
    };
    for (point, c) in out.points.iter_mut().zip(points.iter()) {
        *point = ContactPoint {
            on_a: (c.on_a + n * a.radius).f32(),
            on_b: b.at.inv_point(c.on_b - n * b.radius).f32(),
            // Never -0.0, whose bits differ from 0.0's.
            gap: (c.gap - radii) as f32 + 0.0,
            feature: c.feature,
        };
        out.count += 1;
    }
    Some(out)
}

/// Where the parts of two cores that face each other along `n` meet.
fn meet(
    a: &Solid<'_>,
    b: &Solid<'_>,
    n: V,
    [facing_a, facing_b]: &mut [Facing; 2],
    points: &mut Vec<Candidate>,
) {
    points.clear();
    // A ball has no part that faces, only its nearest point.
    if matches!(a.core, Core::Point) || matches!(b.core, Core::Point) {
        return;
    }
    facing_a.find(a, n);
    facing_b.find(b, -n);
    manifold::meet(facing_a, facing_b, n, points);
}

/// The closest points of the two cores, or the least push that parts them. `None` when they are more
/// than `within` apart.
fn closest(
    a: &Solid<'_>,
    b: &Solid<'_>,
    within: f64,
    polytope: &mut epa::Polytope,
) -> Option<Closest> {
    if let Some(c) = closed_form(a, b) {
        return Some(c);
    }
    let axes = sat::covers(&a.core) && sat::covers(&b.core);
    // A box fills space, so the axes also say when it is clear of the other shape; two flat shapes
    // side by side in one plane have no axis that does.
    let solid = |s: &Solid<'_>| matches!(s.core, Core::Box(_));
    let mut push = None;
    if axes && (solid(a) || solid(b)) {
        push = sat::least_push(a, b, within);
        if let Some(c) = push {
            if c.gap > within {
                return None;
            }
            if c.gap <= 0.0 {
                return push;
            }
        }
    }
    match gjk::distance(a, b, within) {
        gjk::Gap::Beyond => None,
        gjk::Gap::Apart(c) => Some(c),
        gjk::Gap::Touching if axes => push.or_else(|| sat::least_push(a, b, within)),
        gjk::Gap::Touching => Some(epa::least_push(a, b, polytope)),
    }
}

/// Where two overlapping cores last touch as they part: their closest points once B has been moved a
/// little past clear. For the corner or edge that a face's clip misses by a rounding.
fn last_touch(a: &Solid<'_>, b: &Solid<'_>, c: &Closest) -> Option<[V; 2]> {
    parting(a, b, c).map(|(middle, _)| held(middle, c.normal, c.gap))
}

/// The middle of where they last touch, and the gap there: `c`'s, or more when what reaches deepest
/// along the normal passes beside the other.
fn parting(a: &Solid<'_>, b: &Solid<'_>, c: &Closest) -> Option<(V, f64)> {
    const CLEAR: f64 = 1e-4;
    let mut moved = *b;
    moved.at.at = b.at.at + c.normal * (CLEAR - c.gap);
    let gjk::Gap::Apart(Closest {
        pair: Some([on_a, on_b]),
        ..
    }) = gjk::distance(a, &moved, 2.0 * CLEAR)
    else {
        return None;
    };
    let gap = c.gap + ((on_b - on_a).dot(c.normal) - CLEAR).max(0.0);
    let middle = (on_a + on_b) * 0.5 + c.normal * ((c.gap - CLEAR) * 0.5);
    Some((middle, gap))
}

/// The points either side of `middle` that are `gap` apart along `n`.
fn held(middle: V, n: V, gap: f64) -> [V; 2] {
    let half = n * (gap * 0.5);
    [middle - half, middle + half]
}

/// The pairs with an answer in closed form: a ball against anything but a hull, two capsules, a capsule and
/// a triangle that are clear of each other, and a capsule, a cylinder or a hull over the inside of a flat of
/// a triangle or a box.
fn closed_form(a: &Solid<'_>, b: &Solid<'_>) -> Option<Closest> {
    let ends = |s: &Solid<'_>, h: f64| [s.at.point(V::Y * -h), s.at.point(V::Y * h)];
    match (a.core, b.core) {
        (_, Core::Point) => {
            let c = analytic::point(&a.core, a.at.inv_point(b.at.at))?;
            Some(placed(c, &a.at))
        }
        (Core::Point, _) => {
            let c = analytic::point(&b.core, b.at.inv_point(a.at.at))?;
            Some(placed(c, &b.at).flipped())
        }
        (Core::Segment(ha), Core::Segment(hb)) => {
            Some(analytic::segment_pair(ends(a, ha), ends(b, hb)))
        }
        (
            Core::Triangle(_) | Core::Box(_),
            Core::Segment(_) | Core::Cylinder { .. } | Core::Hull(_),
        ) => over(a, b),
        (
            Core::Segment(_) | Core::Cylinder { .. } | Core::Hull(_),
            Core::Triangle(_) | Core::Box(_),
        ) => over(b, a).map(Closest::flipped),
        _ => None,
    }
}

/// `other` over a flat of `face`, a triangle or a box, or a capsule beside a triangle: `face` as A.
fn over(face: &Solid<'_>, other: &Solid<'_>) -> Option<Closest> {
    let c = analytic::over_flat(face, other).or_else(|| match (face.core, other.core) {
        (Core::Triangle(t), Core::Segment(half)) => {
            let ends = [-half, half].map(|y| face.at.inv_point(other.at.point(V::Y * y)));
            analytic::triangle_segment(t, ends)
        }
        _ => None,
    })?;
    Some(placed(c, &face.at))
}

fn placed(c: Closest, at: &Frame) -> Closest {
    Closest {
        normal: at.dir(c.normal),
        gap: c.gap,
        pair: c.pair.map(|p| p.map(|p| at.point(p))),
    }
}

#[cfg(test)]
mod tests;
