//! Contacts of triangle meshes, height fields and compounds: the kernel run on each pair of parts that
//! are near, and what it finds put right for the parts beside them.
//!
//! **Surfaces are one-sided.** A mesh or height field is solid behind its triangles. None ever pushes
//! backwards, and none pushes a shape whose middle is already past it.
//!
//! **Inner edges.** On its own, a triangle that a sliding shape has just reached is best left the way it
//! was entered, sideways, which would stop the shape dead on a flat floor. `narrow/facing.rs` says which
//! ways a triangle may push, given what lies beside it. Where the kernel's way is not one, the contact is
//! taken again along the least push that is; and it is dropped when another triangle's contact, with
//! less of a push, already clears this one. A compound's pieces that meet flush have the same trouble: a
//! contact whose nearest point pushes into the piece beside it is taken again along the least push, off a
//! flat of either shape or along a neighbour's, that does not, and no farther than the pieces are pushed
//! as it is.
//!
//! **Patches.** Contacts with one normal on parts in one plane, as on a floor of many triangles, are one
//! patch of at most four points, so what a body rests on does not depend on how the floor was cut up.

use super::analytic::Closest;
use super::compound::Compound;
use super::epa::Polytope;
use super::facing::{Facet, Stance};
use super::manifold::{self, Candidate, Facing, Last};
use super::sat::push_along;
use super::shape::{Convex, Core, Solid};
use super::surface::{Field, Mesh, Surface};
use super::tree::Bounds;
use super::vec::{v, Frame, V};
use super::{closest, held, meet, parting, touch, Contact, ContactPoint, Placement, Scratch};

/// Any shape a collider has.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Shape<'a> {
    Convex(Convex<'a>),
    Mesh(&'a Mesh),
    Field(&'a Field),
    Compound(&'a Compound),
}

/// One point of a patch.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct PatchPoint {
    pub point: ContactPoint,
    /// The part of each shape it is on: a mesh's triangle, a height field's (cell `i` has `2 i` and
    /// `2 i + 1`), a compound's piece, or 0. With the point's features, its name from tick to tick.
    pub parts: [u32; 2],
}

/// Where two shapes touch along one normal.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Patch {
    /// The unit direction from A to B, in the region's axes.
    pub normal: euc_math::Vec3,
    points: [PatchPoint; 4],
    count: u8,
}

impl Patch {
    fn of(contact: &Contact) -> Patch {
        let mut patch = Patch {
            normal: contact.normal,
            ..Patch::default()
        };
        for (to, point) in patch.points.iter_mut().zip(contact.points()) {
            to.point = *point;
            patch.count += 1;
        }
        patch
    }

    /// With up to four points.
    pub fn new(normal: euc_math::Vec3, points: &[PatchPoint]) -> Patch {
        let mut patch = Patch {
            normal,
            ..Patch::default()
        };
        for (to, point) in patch.points.iter_mut().zip(points) {
            *to = *point;
            patch.count += 1;
        }
        patch
    }

    /// One to four points, in the order of their parts and features.
    pub fn points(&self) -> &[PatchPoint] {
        &self.points[..usize::from(self.count)]
    }
}

/// Normals nearer than this, as unit vectors apart, are one; and so are planes, in metres.
const SAME_WAY: f64 = 1e-4;
/// A direction no grid of triangles is lined up with, so few points are as far along it as each other.
const ASKEW: V = v(0.754_877_666, 1.0, 0.569_840_291);
/// Pieces of a compound nearer than this, in metres, meet.
const TOUCH: f64 = 1e-3;
/// What rounding may make of a distance, in metres, at the most.
const ROUNDING: f64 = 1e-6;
/// How far out of a contact a compound is searched for more of itself.
const AHEAD: f64 = 0.1;
/// How far the nearest place on the piece beside a push may go with the push, and across it, as the push goes
/// [`AHEAD`], in metres. Beyond that the push goes into that piece or along it, not off it. Pieces placed in
/// `f32` tens of metres off are flush to within the first; the second is a push 4e-5 rad off the flat.
const INTO: f64 = 5e-4;
const ALONG: f64 = 4e-6;
/// Pushes nearer than this, as unit vectors apart, hold a body up alike: it stands on both.
const LEAN: f64 = 0.02;
/// A piece or triangle that stands this much proud of the one beside it, in metres, is still flush.
const FLUSH: f64 = 1e-4;
/// Points of a triangle nearer than this, in metres, do not wait for a body to turn.
const YET: f64 = 5e-3;

/// The contact of one pair of parts.
#[derive(Clone, Copy, Debug)]
struct Found {
    parts: [u32; 2],
    normal: V,
    /// How far apart the normal holds the parts, all of each: less than any point's gap when what is
    /// farther out of one does not lie over the other.
    gap: f64,
    /// Its points, a run of [`Memory::pool`].
    first: u32,
    count: u32,
    /// Straight out of each side's triangle; zero for a side with none.
    fronts: [V; 2],
    turned: bool,
    kept: bool,
    /// The first contact of the patch it is in.
    leader: u32,
    /// For the first of a patch, the first of the next one whose normal may be the same, or [`NONE`].
    next_leader: u32,
}

/// No contact.
const NONE: u32 = u32::MAX;

/// The kept contacts of one normal, a run of [`Memory::by_way`] from the least gap to the greatest.
#[derive(Clone, Copy, Debug)]
struct Way {
    normal: V,
    first: u32,
    count: u32,
}

/// What a composite contact works in, kept so a warm one allocates nothing.
#[derive(Default)]
pub(crate) struct Memory {
    near: [Vec<u32>; 3],
    found: Vec<Found>,
    order: Vec<u32>,
    /// What [`Pass::cleared_by`] looks through: the contacts kept when it was last sorted, by normal, and
    /// those kept since.
    by_way: Vec<u32>,
    kept_ways: Vec<Way>,
    late: Vec<u32>,
    /// The first and last leader of each stretch of normals that lie close together.
    stretches: Vec<[u32; 2]>,
    /// The points of the kept contacts by how far along [`ASKEW`] they are, each with its contact and its
    /// place in the pool. Empty until two patches have one normal.
    places: Vec<(f64, u32, u32)>,
    /// Ways out of a piece: how far each has to push, its place in the order they were tried, and it.
    ways: Vec<(f64, u32, V)>,
    corners: Vec<V>,
    pool: Vec<Candidate>,
    /// The least push of a triangle that had no point to push at.
    passing: Option<([u32; 2], Closest)>,
    spare: Vec<Candidate>,
    patches: Vec<Patch>,
}

/// The nearest place to `p` on a triangle that has a face.
fn nearest_on([a, b, c]: [V; 3], p: V) -> V {
    let (ab, ac) = (b - a, c - a);
    let out = ab.cross(ac);
    // How much of each corner the place straight below `p` is made of; below 0 is beyond the side across.
    let from = [(b, c - b), (c, a - c), (a, ab)];
    let shares = from.map(|(q, side)| side.cross(p - q).dot(out));
    if shares.iter().all(|s| *s >= 0.0) {
        return p - out * ((p - a).dot(out) / out.dot(out));
    }
    let on_side = |(q, side): (V, V)| {
        let along = (p - q).dot(side) / side.dot(side);
        q + side * along.clamp(0.0, 1.0)
    };
    let sides = from.map(on_side);
    let far = sides.map(|q| (p - q).dot(p - q));
    let mut best = 0;
    for i in 1..3 {
        if far[i] < far[best] {
            best = i;
        }
    }
    sides[best]
}

/// How far `p` is from a part, and the nearest place on it, or `None` when that is over `within`. A place
/// inside it is its own nearest.
pub(super) fn nearest(
    part: &Solid<'_>,
    p: V,
    within: f64,
    polytope: &mut Polytope,
) -> Option<(f64, V)> {
    if !part.is_valid() {
        return None;
    }
    if let Core::Triangle(corners) = part.core {
        let on = part.at.point(nearest_on(corners, part.at.inv_point(p)));
        let gap = (p - on).len() - part.radius;
        return (gap <= within).then(|| match gap > 0.0 {
            true => (gap, on + (p - on) * (part.radius / (gap + part.radius))),
            false => (0.0, p),
        });
    }
    let point = Solid {
        core: Core::Point,
        radius: 0.0,
        at: Frame {
            at: p,
            ..Frame::IDENTITY
        },
    };
    let c = closest(part, &point, within + part.radius, polytope)?;
    let gap = c.gap - part.radius;
    (gap <= within).then(|| match gap > 0.0 {
        true => (gap, p - c.normal * gap),
        false => (0.0, p),
    })
}

/// Where `a` and `b` touch, with the points no more than `prediction` metres apart: a patch for each way
/// they push each other, in the order of the parts that first touch. Two convex shapes give [`contact`]'s
/// answer.
///
/// `last` is what this gave for the pair last tick, or nothing. Parts that then touched are first tried
/// parted the same way, and points that then held the pair keep their place unless others hold it better by
/// more than a little, so a body that rests or rocks is held by the same points.
///
/// When both are surfaces, A's triangles are the solid and B's are two-sided sheets. B is then judged by
/// the middle of its box, as nothing says where a sheet is, so a mesh that goes round something of A's, a
/// ring on a post, has that middle inside A and loses its overlaps there.
pub(crate) fn contacts<'m>(
    a: &Shape<'_>,
    at_a: &Placement,
    b: &Shape<'_>,
    at_b: &Placement,
    prediction: f32,
    last: &[Patch],
    scratch: &'m mut Scratch,
) -> &'m [Patch] {
    scratch.last.clear();
    if let Some(turn) = Frame::rotation(at_a.rotation).filter(|_| !last.is_empty()) {
        let turn = Frame {
            cols: turn,
            at: V::ZERO,
        };
        for patch in last {
            let Some(normal) = turn.inv_dir(V::of(patch.normal)).unit() else {
                continue;
            };
            for p in patch.points() {
                scratch
                    .last
                    .push(p.parts, p.point.feature, normal, V::of(p.point.on_a));
            }
        }
        scratch.last.sort();
    }
    if let (Shape::Convex(a), Shape::Convex(b)) = (a, b) {
        let whole = touch(a, at_a, b, at_b, prediction, scratch);
        let patches = &mut scratch.composite.patches;
        patches.clear();
        patches.extend(whole.map(|c| Patch::of(&c)));
        return patches;
    }
    let turns = (
        Frame::rotation(at_a.rotation),
        Frame::rotation(at_b.rotation),
    );
    scratch.composite.patches.clear();
    let ((Some(turn_a), Some(turn_b)), prediction) = (turns, f64::from(prediction)) else {
        return &[];
    };
    let turn_a = Frame {
        cols: turn_a,
        at: V::ZERO,
    };
    let frame_b = Frame {
        cols: turn_b.map(|c| turn_a.inv_dir(c)),
        at: turn_a.inv_dir(V::of(at_b.position) - V::of(at_a.position)),
    };
    if !(prediction.is_finite() && frame_b.at.is_finite()) {
        return &[];
    }
    let mut pass = Pass {
        shapes: [*a, *b],
        frames: [Frame::IDENTITY, frame_b],
        prediction,
        polytope: &mut scratch.polytope,
        facing: &mut scratch.facing,
        points: &mut scratch.points,
        last: &scratch.last,
        memory: &mut scratch.composite,
    };
    pass.find();
    pass.settle_turned();
    pass.gather_patches(&turn_a);
    &scratch.composite.patches
}

impl Memory {
    /// Patch `i` of the last [`contacts`].
    pub(super) fn patch(&self, i: usize) -> Patch {
        self.patches[i]
    }
}

impl<'a> Shape<'a> {
    fn surface(&self) -> Option<Surface<'a>> {
        match *self {
            Shape::Mesh(m) => Some(Surface::Mesh(m)),
            Shape::Field(f) => Some(Surface::Field(f)),
            _ => None,
        }
    }

    /// Part `i`, where `at` is the whole's frame.
    pub(super) fn solid(&self, i: u32, at: &Frame) -> Solid<'a> {
        match *self {
            Shape::Convex(c) => Solid::new(&c, *at),
            Shape::Compound(c) => c.solid(i, at),
            Shape::Mesh(_) | Shape::Field(_) => {
                let surface = self.surface();
                Solid {
                    core: Core::Triangle(surface.map_or([V::ZERO; 3], |s| s.triangle(i))),
                    radius: 0.0,
                    at: *at,
                }
            }
        }
    }

    /// How many parts a shape that a body can have is made of; a surface is not one.
    pub(super) fn parts(&self) -> u32 {
        match self {
            Shape::Compound(c) => c.len() as u32,
            _ => 1,
        }
    }

    /// The box round it in its own frame, or `None` for a convex shape.
    fn own_bounds(&self) -> Option<Bounds> {
        match self {
            Shape::Convex(_) => None,
            Shape::Compound(c) => Some(c.bounds()),
            _ => self.surface().map(|s| s.bounds()),
        }
    }

    /// The box round it in the pair's frame.
    fn bounds(&self, at: &Frame) -> Bounds {
        match self.own_bounds() {
            None => self.solid(0, at).bounds(),
            Some(own) => {
                let half = (own.high - own.low) * 0.5;
                let c = at.cols;
                let reach = |i: usize| {
                    c[0].get(i).abs() * half.x
                        + c[1].get(i).abs() * half.y
                        + c[2].get(i).abs() * half.z
                };
                let half = super::vec::v(reach(0), reach(1), reach(2));
                let middle = at.point(own.centre());
                Bounds {
                    low: middle - half,
                    high: middle + half,
                }
            }
        }
    }

    /// The parts whose boxes meet `bounds`, a box in the pair's frame, in order.
    pub(super) fn near(&self, bounds: &Bounds, at: &Frame, out: &mut Vec<u32>) {
        out.clear();
        if matches!(self, Shape::Convex(_)) {
            out.push(0);
            return;
        }
        // The box round that box, in this shape's frame.
        let half = (bounds.high - bounds.low) * 0.5;
        let reach = |i: usize| {
            let c = at.cols[i];
            c.x.abs() * half.x + c.y.abs() * half.y + c.z.abs() * half.z
        };
        let half = super::vec::v(reach(0), reach(1), reach(2));
        let middle = at.inv_point(bounds.centre());
        let own = Bounds {
            low: middle - half,
            high: middle + half,
        }
        .grown(1e-6);
        let mut each = |i| out.push(i);
        match self {
            Shape::Compound(c) => c.walk(&own, &mut each),
            _ => {
                if let Some(s) = self.surface() {
                    s.walk(&own, &mut each);
                }
            }
        }
        out.sort_unstable();
    }
}

struct Pass<'a, 'm> {
    shapes: [Shape<'a>; 2],
    frames: [Frame; 2],
    prediction: f64,
    polytope: &'m mut Polytope,
    facing: &'m mut [Facing; 2],
    points: &'m mut Vec<Candidate>,
    last: &'m Last,
    memory: &'m mut Memory,
}

impl Pass<'_, '_> {
    /// The contact of every pair of parts that are near.
    fn find(&mut self) {
        let [a, b] = self.shapes;
        let [frame_a, frame_b] = self.frames;
        self.memory.found.clear();
        self.memory.pool.clear();
        self.memory.passing = None;
        let whole_b = b.bounds(&frame_b);
        if !(whole_b.low.is_finite() && whole_b.high.is_finite()) {
            return;
        }
        let [mut outer, mut inner, spare] = std::mem::take(&mut self.memory.near);
        a.near(&whole_b.grown(self.prediction), &frame_a, &mut outer);
        for i in &outer {
            let part = a.solid(*i, &frame_a);
            if !part.is_valid() {
                continue;
            }
            b.near(&part.bounds().grown(self.prediction), &frame_b, &mut inner);
            for j in &inner {
                let other = b.solid(*j, &frame_b);
                if other.is_valid() {
                    self.pair([*i, *j], &part, &other);
                }
            }
        }
        self.memory.near = [outer, inner, spare];
        // What overlaps a surface and has its middle in front of it is always pushed.
        if let Some((parts, least)) = self.memory.passing.take()
            && self.memory.found.iter().all(|f| f.gap >= 0.0)
        {
            let part = a.solid(parts[0], &frame_a);
            let other = b.solid(parts[1], &frame_b);
            self.take(parts, &part, &other, least, true);
        }
    }

    fn pair(&mut self, parts: [u32; 2], a: &Solid<'_>, b: &Solid<'_>) {
        let within = self.prediction + a.radius + b.radius;
        let side = self.shapes.iter().position(|s| s.surface().is_some());
        let facet = side.and_then(|s| {
            let surface = self.shapes[s].surface()?;
            Some((s, Facet::new(surface, parts[s], self.frames[s])?))
        });
        // The middle of a sheet's own triangle says nothing about where the sheet is. That of its box is
        // inside the post when the sheet is a ring round one, and then no overlap of the two is found.
        let middle = side.map(|s| match self.shapes[1 - s].surface() {
            Some(surface) => self.frames[1 - s].point(surface.bounds().centre()),
            None => [a, b][1 - s].centre(),
        });
        if let (Some((_, facet)), Some(middle)) = (&facet, middle)
            && facet.surface.is_backed(facet.index)
            && facet.in_front(middle) < 0.0
        {
            return;
        }
        // All in front of the triangle's plane by more than is asked about is no contact, and is seen at once.
        if let Some((s, facet)) = &facet {
            let other = [a, b][1 - s];
            let nearest = facet.in_front(other.support(-facet.out()));
            if nearest > within + ROUNDING {
                return;
            }
        }
        self.polytope.last = self.last.normal(parts);
        let found = closest(a, b, within, self.polytope);
        self.polytope.last = None;
        let Some(found) = found else {
            return;
        };
        if found.gap > within {
            return;
        }
        let (Some((s, facet)), Some(middle)) = (facet, middle) else {
            self.take(parts, a, b, found, false);
            return;
        };
        // From the triangle to the other shape, whichever is A.
        let outward = |n: V| if s == 0 { n } else { -n };
        let stance = facet.stance(outward(found.normal));
        if stance == Stance::Proud && found.gap > 0.0 {
            self.take(parts, a, b, found, false);
            return;
        }
        if stance == Stance::Proud
            && facet.is_ahead(middle, outward(found.normal))
            && self.take(parts, a, b, found, false)
        {
            return;
        }
        // Deep in, the least push may go past the other shape's middle: then it is the least of those
        // that do not, which there always is while the middle is in front of the triangle.
        if found.gap <= 0.0 {
            let Some(least) = facet.least_push([a, b][1 - s], middle) else {
                return;
            };
            let mut least = Closest {
                normal: outward(least.normal),
                ..least
            };
            if !self.take(parts, a, b, least, true)
                && self.memory.passing.is_none_or(|p| p.1.gap < least.gap)
            {
                // Pushed that way they pass beside each other and never touch as they part.
                let middle = match found.pair {
                    Some([on_a, on_b]) => (on_a + on_b) * 0.5,
                    None => [a, b][s].centre(),
                };
                least.pair = Some(held(middle, least.normal, least.gap));
                self.memory.passing = Some((parts, least));
            }
            return;
        }
        if facet.in_front(middle) < 0.0 {
            return;
        }
        // Clear of the triangle, with something nearer beside it. What lies over the triangle is still
        // held up by it, straight out.
        let normal = outward(facet.out());
        let mut level = Closest {
            normal,
            // Above zero, as the cores are apart: what passes under the triangle is not held.
            gap: (-push_along(a, b, normal)).max(f64::MIN_POSITIVE),
            pair: None,
        };
        if stance == Stance::Border
            && found.normal.dot(normal) > 0.0
            && let Some(pair) = found.pair
        {
            // The next tile's edge says the same of its own, so between them nothing falls through. No
            // nearer than it is: over a ridge the tile's plane, gone on, would reach far into it.
            level.gap = found.gap;
            level.pair = Some(if s == 0 {
                [pair[0], pair[0] + normal * found.gap]
            } else {
                [pair[1] - normal * found.gap, pair[1]]
            });
        }
        if level.gap <= within {
            self.take(parts, a, b, level, true);
        }
    }

    /// Keeps the contact of two parts along `c`'s normal, if they have a point within the prediction.
    fn take(
        &mut self,
        parts: [u32; 2],
        a: &Solid<'_>,
        b: &Solid<'_>,
        c: Closest,
        turned: bool,
    ) -> bool {
        let n = c.normal;
        let radii = a.radius + b.radius;
        let overlapping = c.gap <= 0.0;
        meet(a, b, n, self.facing, self.points);
        let fronts = [self.front(0, a), self.front(1, b)];
        let (depth, mut c) = (c.gap, c);
        if overlapping
            && c.pair.is_none()
            && !manifold::reaches(self.points, &c)
            && let Some((middle, gap)) = parting(a, b, &c)
            && self.points.iter().all(|p| p.gap > gap)
        {
            (c.pair, c.gap) = (Some(held(middle, n, gap)), gap);
        }
        if !overlapping {
            self.points.retain(|p| p.gap >= -FLUSH);
        }
        manifold::settle(self.points, &c, self.prediction + radii);
        if self.points.is_empty() {
            return false;
        }
        // How far the whole of the other shape would have to go to be clear along the normal.
        let push = if turned { -push_along(a, b, n) } else { depth };
        let first = self.memory.pool.len() as u32;
        self.memory.pool.extend(self.points.iter().map(|p| {
            let on_a = p.on_a + n * a.radius;
            Candidate {
                on_a,
                on_b: p.on_b - n * b.radius,
                gap: p.gap - radii,
                parts,
                feature: p.feature,
                held: self.last.is_held(parts, p.feature, on_a),
            }
        }));
        self.memory.found.push(Found {
            parts,
            normal: n,
            gap: push - radii,
            first,
            count: self.points.len() as u32,
            fronts,
            turned,
            kept: !turned,
            leader: 0,
            next_leader: NONE,
        });
        true
    }

    /// Straight out of part `solid` of shape `s`, or zero when it is no triangle.
    fn front(&self, s: usize, solid: &Solid<'_>) -> V {
        match (self.shapes[s].surface(), solid.core) {
            (Some(_), Core::Triangle([p, q, r])) => {
                let out = (q - p).cross(r - p).unit().unwrap_or(V::ZERO);
                solid.at.dir(out)
            }
            _ => V::ZERO,
        }
    }

    fn pool_of(&self, f: &Found) -> std::ops::Range<usize> {
        f.first as usize..(f.first + f.count) as usize
    }

    /// Whether `f` pushes into another piece of the same compound: from a nearest point of it, or from
    /// every corner of its own piece that is farthest out along the normal.
    fn is_blocked(&mut self, f: &Found) -> bool {
        (0..2).any(|s| {
            let Shape::Compound(compound) = self.shapes[s] else {
                return false;
            };
            if compound.len() < 2 {
                return false;
            }
            let out = if s == 0 { f.normal } else { -f.normal };
            let gaps = self.memory.pool[self.pool_of(f)].iter().map(|c| c.gap);
            let least = gaps.fold(f64::INFINITY, f64::min);
            let from_points = self.pool_of(f).any(|i| {
                let c = self.memory.pool[i];
                let p = if s == 0 { c.on_a } else { c.on_b };
                c.gap <= least + 1e-6 && self.runs_into(s, f.parts[s], p, out)
            });
            if from_points {
                return true;
            }
            let own = compound.solid(f.parts[s], &self.frames[s]);
            // It says nothing of the other shape, so for the side of a box it is worked out once.
            // Only for the first shape, whose frame is the pass's own: in the second's the same side comes out rounded otherwise from
            // pair to pair, and which was asked first would decide.
            let side = match own.core {
                Core::Box(_) if s == 0 => (0..6).find(|i| {
                    let along = own.at.cols[i / 2];
                    out == if i % 2 == 0 { along } else { -along }
                }),
                _ => None,
            };
            if let Some(is_blocked) = side.and_then(|i| compound.side(f.parts[s], i)) {
                return is_blocked;
            }
            let top = own.support(out);
            self.facing[0].find(&own, out);
            let mut corners = std::mem::take(&mut self.memory.corners);
            corners.clear();
            let level = |p: &V| (top - *p).dot(out) <= 1e-6 * (1.0 + own.reach());
            corners.extend(self.facing[0].places().filter(level));
            if corners.len() < 2 {
                corners.clear();
                corners.push(top);
            }
            let from_corners = corners
                .iter()
                .all(|p| self.runs_into(s, f.parts[s], *p + out * own.radius, out));
            self.memory.corners = corners;
            if let Some(i) = side {
                compound.note_side(f.parts[s], i, from_corners);
            }
            from_corners
        })
    }

    /// Straight out of the flat of a compound's piece that `f` leans least from, if that is less than
    /// [`LEAN`] and pushes into no other piece.
    fn upright(&mut self, f: &Found) -> Option<V> {
        let mut best: Option<(f64, V)> = None;
        for s in 0..2 {
            let Shape::Compound(compound) = self.shapes[s] else {
                continue;
            };
            let sign = if s == 0 { 1.0 } else { -1.0 };
            let piece = compound.solid(f.parts[s], &self.frames[s]);
            piece.each_flat(&mut |n| {
                let off = (n * sign - f.normal).len();
                if off < best.map_or(LEAN, |b| b.0) {
                    best = Some((off, n * sign));
                }
            });
        }
        let normal = best?.1;
        (!self.is_blocked(&Found { normal, ..*f })).then_some(normal)
    }

    /// Whether a piece of compound `s` other than `own` meets it at `p`, on its surface, and is there
    /// in the way of a push from `p` along `out`.
    fn runs_into(&mut self, s: usize, own: u32, p: V, out: V) -> bool {
        let Shape::Compound(compound) = self.shapes[s] else {
            return false;
        };
        let mut beside = std::mem::take(&mut self.memory.near[2]);
        let here = Bounds { low: p, high: p }.grown(TOUCH);
        self.shapes[s].near(&here, &self.frames[s], &mut beside);
        let found = beside.iter().any(|j| {
            *j != own && {
                let piece = compound.solid(*j, &self.frames[s]);
                let start = nearest(&piece, p, TOUCH, self.polytope);
                start.is_some_and(|(_, from)| {
                    let end = nearest(&piece, p + out * AHEAD, AHEAD + TOUCH, self.polytope);
                    end.is_some_and(|(_, to)| {
                        let into = (to - from).dot(out);
                        into > INTO || (to - from - out * into).len() > ALONG
                    })
                })
            }
        });
        self.memory.near[2] = beside;
        found
    }

    /// Weighs the contacts that a neighbouring part may have made needless.
    fn settle_turned(&mut self) {
        if !self.shapes.iter().any(|s| s.own_bounds().is_some()) {
            return;
        }
        for i in 0..self.memory.found.len() {
            let f = self.memory.found[i];
            if !f.turned && self.is_blocked(&f) {
                if let Some(normal) = self.upright(&f) {
                    self.memory.found[i].normal = normal;
                    continue;
                }
                let f = &mut self.memory.found[i];
                (f.turned, f.kept) = (true, false);
            }
        }
        // Least push first, so what clears a contact has been weighed before it. No two compare equal,
        // here and in the sorts below: a stable sort may allocate.
        let mut order = std::mem::take(&mut self.memory.order);
        order.clear();
        order.extend(0..self.memory.found.len() as u32);
        order.retain(|i| self.memory.found[*i as usize].turned);
        let found = &self.memory.found;
        order.sort_unstable_by(|i, j| {
            let gap = |i: &u32| found[*i as usize].gap;
            gap(j).total_cmp(&gap(i)).then(i.cmp(j))
        });
        if order.is_empty() {
            self.memory.order = order;
            return;
        }
        if self.shapes.iter().any(|s| s.surface().is_some()) {
            self.sort_kept();
            for i in &order {
                if self.cleared_by(*i as usize, true).is_none() {
                    self.keep(*i);
                } else if self.has_farther(*i as usize) {
                    // Not to clear others by: it does not hold the body yet.
                    self.memory.found[*i as usize].kept = true;
                }
            }
        } else {
            // The farthest any pair of parts must be pushed, which bounds how far a way out may go.
            let found = self.memory.found.iter();
            let deepest = found.fold(0.0, |d: f64, f| d.max(-f.gap));
            order.retain(|i| !self.take_another_way(*i as usize, 2.0 * deepest + TOUCH));
            self.sort_kept();
            for i in &order {
                if self.is_held_by(*i as usize, false) {
                    self.keep(*i);
                }
            }
            self.sort_kept();
            for i in 0..self.memory.found.len() {
                if self.memory.found[i].turned && !self.is_held_by(i, true) {
                    self.memory.found[i].kept = false;
                }
            }
        }
        self.memory.order = order;
    }

    /// Whether the body stands on contact `i` of a compound: nothing clears it, or only what pushes nearly the
    /// same way. It then pushes that way itself: were it dropped, the body would tip to where it was, and back.
    fn is_held_by(&mut self, i: usize, farther: bool) -> bool {
        let Some(way) = self.cleared_by(i, farther) else {
            return true;
        };
        let f = &mut self.memory.found[i];
        let is_near = (way - f.normal).len() < LEAN;
        if is_near {
            f.normal = way;
        }
        is_near
    }

    /// Leaves of contact `i`, which another clears, only the points that the body may yet come down on as it turns
    /// about that one: those straight out of a triangle and [`YET`] off it. Whether there are any.
    fn has_farther(&mut self, i: usize) -> bool {
        let Memory { found, pool, .. } = &mut *self.memory;
        let f = &mut found[i];
        let is_along = |n: &V| (*n - f.normal).len().min((*n + f.normal).len()) <= SAME_WAY;
        if !f.fronts.iter().any(is_along) {
            return false;
        }
        let first = f.first as usize;
        let mut left = first;
        for j in first..first + f.count as usize {
            if pool[j].gap > YET {
                pool.swap(left, j);
                left += 1;
            }
        }
        let is_any = left > first;
        if is_any {
            f.count = (left - first) as u32;
        }
        is_any
    }

    /// Keeps contact `i` after all.
    fn keep(&mut self, i: u32) {
        self.memory.found[i as usize].kept = true;
        self.memory.late.push(i);
    }

    /// Sorts the kept contacts by their normals, for [`Self::cleared_by`].
    fn sort_kept(&mut self) {
        let Memory {
            found,
            by_way,
            kept_ways,
            late,
            ..
        } = &mut *self.memory;
        late.clear();
        by_way.clear();
        by_way.extend((0..found.len() as u32).filter(|i| found[*i as usize].kept));
        let key = |i: &u32| {
            let n = found[*i as usize].normal;
            [n.x, n.y, n.z].map(f64::to_bits)
        };
        by_way.sort_unstable_by(|i, j| {
            let gap = |i: &u32| found[*i as usize].gap;
            key(i)
                .cmp(&key(j))
                .then(gap(i).total_cmp(&gap(j)))
                .then(i.cmp(j))
        });
        kept_ways.clear();
        let mut first = 0;
        for run in by_way.chunk_by(|i, j| key(i) == key(j)) {
            kept_ways.push(Way {
                normal: found[run[0] as usize].normal,
                first,
                count: run.len() as u32,
            });
            first += run.len() as u32;
        }
    }

    /// Whether another contact's push also clears the parts of contact `i`; `farther` asks for one that
    /// is less of a push and another way. Contacts with one normal differ only in how far they push, so
    /// each normal is looked along once.
    fn cleared_by(&self, i: usize, farther: bool) -> Option<V> {
        let f = self.memory.found[i];
        let [a, b] = [0, 1].map(|s| self.shapes[s].solid(f.parts[s], &self.frames[s]));
        let above = if farther {
            f.gap + 1e-6
        } else {
            f64::NEG_INFINITY
        };
        let is_same_way = |n: V| (n - f.normal).len() <= SAME_WAY;
        let is_other = |n: V| !farther || !is_same_way(n);
        // The greatest gap whose push still clears these parts. Along one normal it has to clear them by
        // more: a piece laid flush with another by rounding alone holds the body as well as that one does.
        let most = |n: V| {
            let flush = if is_same_way(n) { -FLUSH } else { FLUSH };
            flush - (push_along(&a, &b, n) + a.radius + b.radius)
        };
        let gap = |i: &u32| self.memory.found[*i as usize].gap;
        let way = self.memory.kept_ways.iter().find(|w| {
            let run = &self.memory.by_way[w.first as usize..(w.first + w.count) as usize];
            // From the least gap that is far enough; one dropped since they were sorted clears nothing.
            let mut enough = run[run.partition_point(|i| gap(i) <= above)..].iter();
            is_other(w.normal)
                && enough
                    .find(|i| self.is_kept(**i))
                    .is_some_and(|i| gap(i) <= most(w.normal))
        });
        way.map(|w| w.normal).or_else(|| {
            let late = self.memory.late.iter();
            let found = late.map(|i| (gap(i), self.memory.found[*i as usize].normal));
            let mut clear = found.filter(|(g, n)| *g > above && is_other(*n) && *g <= most(*n));
            clear.next().map(|(_, n)| n)
        })
    }

    /// Takes contact `i`, blocked by a piece beside it, again: the least push of no more than `limit` off
    /// a flat of either shape, or along another contact, that nothing blocks. Whether there is one.
    fn take_another_way(&mut self, i: usize, limit: f64) -> bool {
        let f = self.memory.found[i];
        let [a, b] = [0, 1].map(|s| self.shapes[s].solid(f.parts[s], &self.frames[s]));
        let radii = a.radius + b.radius;
        let mut ways = std::mem::take(&mut self.memory.ways);
        ways.clear();
        let mut way = |n: V| {
            let push = push_along(&a, &b, n) + radii;
            let is_new = |(_, _, m): &(f64, u32, V)| (n - *m).len() > SAME_WAY;
            if push <= limit && ways.iter().all(is_new) {
                ways.push((push, ways.len() as u32, n));
            }
        };
        a.each_flat(&mut way);
        b.each_flat(&mut |n| way(-n));
        // Two hulls have too many pairs of edges to try each; a neighbour's way does for them.
        if ![a, b].iter().any(|s| matches!(s.core, Core::Hull(_))) {
            a.each_edge(&mut |e| {
                b.each_edge(&mut |f| {
                    if let Some(n) = Some(e.cross(f)).filter(|n| n.dot(*n) > 1e-16) {
                        let n = n * (1.0 / n.len());
                        way(n);
                        way(-n);
                    }
                });
            });
        }
        for c in self.memory.found.iter().filter(|c| c.kept) {
            way(c.normal);
        }
        ways.sort_unstable_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
        let taken = ways.iter().any(|(push, _, n)| {
            let level = Closest {
                normal: *n,
                gap: radii - push,
                pair: None,
            };
            if !self.take(f.parts, &a, &b, level, true) {
                return false;
            }
            let Some(again) = self.memory.found.pop() else {
                return false;
            };
            let open = !self.is_blocked(&again);
            if open {
                self.memory.found[i] = Found {
                    kept: true,
                    ..again
                };
            }
            open
        });
        self.memory.ways = ways;
        taken
    }

    /// Whether `f` is on the same flat as `g`, each side of it.
    fn is_level(&self, f: &Found, g: &Found) -> bool {
        (0..2).all(|s| {
            if self.shapes[s].own_bounds().is_none() {
                return true;
            }
            if (f.fronts[s] - g.fronts[s]).len() > SAME_WAY {
                return false;
            }
            let plane = if g.fronts[s] == V::ZERO {
                g.normal
            } else {
                g.fronts[s]
            };
            let on = |i: usize| {
                let c = &self.memory.pool[i];
                [c.on_a, c.on_b][s]
            };
            let from = on(g.first as usize);
            self.pool_of(f)
                .all(|i| (on(i) - from).dot(plane).abs() <= SAME_WAY)
        })
    }

    fn is_kept(&self, i: u32) -> bool {
        self.memory.found[i as usize].kept
    }

    /// Puts contact `i` in the patch of an earlier one that lies on one flat with it, or makes it the
    /// first of its own, and drops the points it shares with other patches. Whether any point is left.
    /// Its `leader` is its stretch of normals until then.
    fn join_patch(&mut self, i: u32) -> bool {
        let mut f = self.memory.found[i as usize];
        let stretch = f.leader as usize;
        let is_same_way = |g: &Found| g.count > 0 && (g.normal - f.normal).len() <= SAME_WAY;
        let found = &self.memory.found;
        let list = |first: u32, next: fn(&Found) -> u32| {
            let some = |k: u32| (k != NONE).then_some(k);
            std::iter::successors(some(first), move |k| some(next(&found[*k as usize])))
        };
        let leaders = || list(self.memory.stretches[stretch][0], |g| g.next_leader);
        let mut firsts = leaders().map(|k| (k, &found[k as usize]));
        let joined = firsts.find(|(_, g)| is_same_way(g) && self.is_level(&f, g));
        f.leader = joined.map_or(i, |(k, _)| k);
        if leaders().any(|k| k != f.leader) {
            self.drop_shared(i, &mut f);
        }
        self.memory.found[i as usize] = f;
        if f.leader == i {
            let [first, last] = &mut self.memory.stretches[stretch];
            match *last {
                NONE => *first = i,
                k => self.memory.found[k as usize].next_leader = i,
            }
            *last = i;
        }
        f.count > 0
    }

    /// Drops the points of `f`, contact `i`, that an earlier contact of another patch with its normal
    /// has too: an edge or corner that several triangles share is the first one's.
    fn drop_shared(&mut self, i: u32, f: &mut Found) {
        let Memory {
            found,
            pool,
            places,
            ..
        } = &mut *self.memory;
        if places.is_empty() {
            for (k, g) in (0..).zip(found.iter()).filter(|(_, g)| g.kept) {
                let points = g.first..g.first + g.count;
                places.extend(points.map(|j| (pool[j as usize].on_a.dot(ASKEW), k, j)));
            }
            places.sort_unstable_by(|p, q| p.0.total_cmp(&q.0).then(p.2.cmp(&q.2)));
        }
        let end = f.first + f.count;
        let mut kept = f.first;
        for j in f.first..end {
            let p = pool[j as usize];
            let along = p.on_a.dot(ASKEW);
            let reach = ASKEW.len() * manifold::SAME_POINT;
            let from = places.partition_point(|q| q.0 < along - reach);
            let near = places[from..].iter().take_while(|q| q.0 <= along + reach);
            let is_shared = near.filter(|q| q.1 < i).any(|(_, k, at)| {
                let g = &found[*k as usize];
                g.leader != f.leader
                    && (g.normal - f.normal).len() <= SAME_WAY
                    && manifold::same_point(&p, &pool[*at as usize])
            });
            if !is_shared {
                pool.swap(kept as usize, j as usize);
                kept += 1;
            }
        }
        f.count = kept - f.first;
    }

    /// Puts the contacts that lie on one flat together, drops points found twice, and writes the patches.
    fn gather_patches(&mut self, turn_a: &Frame) {
        let mut order = std::mem::take(&mut self.memory.order);
        order.clear();
        order.extend((0..self.memory.found.len() as u32).filter(|i| self.is_kept(*i)));
        // Normals as near as one way are in one stretch of them sorted by `x`.
        let x = |i: &u32| self.memory.found[*i as usize].normal.x;
        order.sort_unstable_by(|i, j| x(i).total_cmp(&x(j)).then(i.cmp(j)));
        self.memory.stretches.clear();
        self.memory.places.clear();
        let mut before = f64::NEG_INFINITY;
        for i in &order {
            let f = &mut self.memory.found[*i as usize];
            if f.normal.x - before > SAME_WAY {
                self.memory.stretches.push([NONE; 2]);
            }
            before = f.normal.x;
            f.leader = self.memory.stretches.len() as u32 - 1;
        }
        order.clear();
        for i in 0..self.memory.found.len() as u32 {
            if self.is_kept(i) && self.join_patch(i) {
                order.push(i);
            }
        }
        let found = &self.memory.found;
        order.sort_unstable_by_key(|i| (found[*i as usize].leader, *i));
        for run in order.chunk_by(|i, j| {
            let leader = |i: &u32| self.memory.found[*i as usize].leader;
            leader(i) == leader(j)
        }) {
            let n = self.memory.found[run[0] as usize].normal;
            self.points.clear();
            for i in run {
                let f = self.memory.found[*i as usize];
                let points = f.first as usize..(f.first + f.count) as usize;
                self.points.extend_from_slice(&self.memory.pool[points]);
            }
            manifold::reduce_patch(self.points, n, &mut self.memory.spare);
            let mut patch = Patch {
                normal: turn_a.dir(n).f32(),
                ..Patch::default()
            };
            for (point, c) in patch.points.iter_mut().zip(self.points.iter()) {
                *point = PatchPoint {
                    point: ContactPoint {
                        on_a: c.on_a.f32(),
                        on_b: self.frames[1].inv_point(c.on_b).f32(),
                        gap: c.gap as f32 + 0.0,
                        feature: c.feature,
                    },
                    parts: c.parts,
                };
                patch.count += 1;
            }
            self.memory.patches.push(patch);
        }
        self.memory.order = order;
    }
}
