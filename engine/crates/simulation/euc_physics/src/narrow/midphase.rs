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
use super::manifold::{self, Candidate, Facing};
use super::sat::push_along;
use super::shape::{Convex, Core, Solid};
use super::surface::{Field, Mesh, Surface};
use super::tree::Bounds;
use super::vec::{Frame, V};
use super::{closest, contact, held, meet, parting, Contact, ContactPoint, Placement, Scratch};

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

    /// One to four points, in the order of their parts and features.
    pub fn points(&self) -> &[PatchPoint] {
        &self.points[..usize::from(self.count)]
    }
}

/// Normals nearer than this, as unit vectors apart, are one; and so are planes, in metres.
const SAME_WAY: f64 = 1e-4;
/// Pieces of a compound nearer than this, in metres, meet.
const TOUCH: f64 = 1e-3;
/// How far out of a contact a compound is searched for more of itself.
const AHEAD: f64 = 0.1;
/// A piece or triangle that stands this much proud of the one beside it, in metres, is still flush.
const FLUSH: f64 = 1e-4;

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
}

/// What a composite contact works in, kept so a warm one allocates nothing.
#[derive(Default)]
pub(crate) struct Memory {
    near: [Vec<u32>; 3],
    found: Vec<Found>,
    order: Vec<u32>,
    /// Ways out of a piece: how far each has to push, its place in the order they were tried, and it.
    ways: Vec<(f64, u32, V)>,
    corners: Vec<V>,
    pool: Vec<Candidate>,
    spare: Vec<Candidate>,
    patches: Vec<Patch>,
}

/// Where `a` and `b` touch, with the points no more than `prediction` metres apart: a patch for each way
/// they push each other, in the order of the parts that first touch. Two convex shapes give [`contact`]'s
/// answer.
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
    scratch: &'m mut Scratch,
) -> &'m [Patch] {
    if let (Shape::Convex(a), Shape::Convex(b)) = (a, b) {
        let whole = contact(a, at_a, b, at_b, prediction, scratch);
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
        memory: &mut scratch.composite,
    };
    pass.find();
    pass.settle_turned();
    pass.gather_patches(&turn_a);
    &scratch.composite.patches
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
    fn solid(&self, i: u32, at: &Frame) -> Solid<'a> {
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
    fn near(&self, bounds: &Bounds, at: &Frame, out: &mut Vec<u32>) {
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
    memory: &'m mut Memory,
}

impl Pass<'_, '_> {
    /// The contact of every pair of parts that are near.
    fn find(&mut self) {
        let [a, b] = self.shapes;
        let [frame_a, frame_b] = self.frames;
        self.memory.found.clear();
        self.memory.pool.clear();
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
    }

    fn pair(&mut self, parts: [u32; 2], a: &Solid<'_>, b: &Solid<'_>) {
        let within = self.prediction + a.radius + b.radius;
        let side = self.shapes.iter().position(|s| s.surface().is_some());
        let facet = side.and_then(|s| {
            let surface = self.shapes[s].surface()?;
            Some((s, Facet::new(surface, parts[s], self.frames[s])?))
        });
        let Some(found) = closest(a, b, within, self.polytope) else {
            return;
        };
        if found.gap > within {
            return;
        }
        let Some((s, facet)) = facet else {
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
        // The middle of a sheet's own triangle says nothing about where the sheet is. That of its box is
        // inside the post when the sheet is a ring round one, and then no overlap of the two is found.
        let middle = match self.shapes[1 - s].surface() {
            Some(surface) => self.frames[1 - s].point(surface.bounds().centre()),
            None => [a, b][1 - s].centre(),
        };
        if stance == Stance::Proud {
            if facet.is_ahead(middle, outward(found.normal)) {
                self.take(parts, a, b, found, false);
            }
            return;
        }
        if found.gap <= 0.0 {
            let Some(least) = facet.least_push([a, b][1 - s], middle) else {
                return;
            };
            let least = Closest {
                normal: outward(least.normal),
                ..least
            };
            self.take(parts, a, b, least, true);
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
        self.memory
            .pool
            .extend(self.points.iter().map(|p| Candidate {
                on_a: p.on_a + n * a.radius,
                on_b: p.on_b - n * b.radius,
                gap: p.gap - radii,
                parts,
                feature: p.feature,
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
            from_corners
        })
    }

    /// Whether a piece of compound `s` other than `own` meets it at `p`, on its surface, and is there
    /// farther out along `out` than `p`.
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
                self.distance(&piece, p, TOUCH) <= TOUCH
                    && self.distance(&piece, p + out * AHEAD, AHEAD) < AHEAD - 1e-10
            }
        });
        self.memory.near[2] = beside;
        found
    }

    /// How far a point is from a piece, or infinity when that is more than `within`.
    fn distance(&mut self, piece: &Solid<'_>, p: V, within: f64) -> f64 {
        let point = Solid {
            core: Core::Point,
            radius: 0.0,
            at: Frame {
                at: p,
                ..Frame::IDENTITY
            },
        };
        closest(piece, &point, within + piece.radius, self.polytope)
            .map_or(f64::INFINITY, |c| c.gap - piece.radius)
    }

    /// Weighs the contacts that a neighbouring part may have made needless.
    fn settle_turned(&mut self) {
        if !self.shapes.iter().any(|s| s.own_bounds().is_some()) {
            return;
        }
        for i in 0..self.memory.found.len() {
            let f = self.memory.found[i];
            if !f.turned && self.is_blocked(&f) {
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
        if self.shapes.iter().any(|s| s.surface().is_some()) {
            for i in &order {
                self.memory.found[*i as usize].kept = !self.is_cleared(*i as usize, true);
            }
        } else {
            // The farthest any pair of parts must be pushed, which bounds how far a way out may go.
            let found = self.memory.found.iter();
            let deepest = found.fold(0.0, |d: f64, f| d.max(-f.gap));
            order.retain(|i| !self.take_another_way(*i as usize, 2.0 * deepest + TOUCH));
            for i in &order {
                self.memory.found[*i as usize].kept = !self.is_cleared(*i as usize, false);
            }
            for i in 0..self.memory.found.len() {
                if self.memory.found[i].turned && self.is_cleared(i, true) {
                    self.memory.found[i].kept = false;
                }
            }
        }
        self.memory.order = order;
    }

    /// Whether another contact's push also clears the parts of contact `i`; `farther` asks for one that
    /// is less of a push and another way.
    fn is_cleared(&self, i: usize, farther: bool) -> bool {
        let f = self.memory.found[i];
        let [a, b] = [0, 1].map(|s| self.shapes[s].solid(f.parts[s], &self.frames[s]));
        self.memory.found.iter().any(|c| {
            c.kept
                && (!farther || c.gap > f.gap + 1e-6 && (c.normal - f.normal).len() > SAME_WAY)
                && push_along(&a, &b, c.normal) + a.radius + b.radius <= FLUSH - c.gap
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

    /// Puts the contacts that lie on one flat together, drops points found twice, and writes the patches.
    fn gather_patches(&mut self, turn_a: &Frame) {
        let mut order = std::mem::take(&mut self.memory.order);
        order.clear();
        for i in 0..self.memory.found.len() {
            let mut f = self.memory.found[i];
            if !f.kept {
                continue;
            }
            let earlier = &self.memory.found[..i];
            let same_way = |g: &Found| g.count > 0 && (g.normal - f.normal).len() <= SAME_WAY;
            f.leader = earlier
                .iter()
                .enumerate()
                .find(|(k, g)| {
                    g.kept && g.leader == *k as u32 && same_way(g) && self.is_level(&f, g)
                })
                .map_or(i as u32, |(k, _)| k as u32);
            // An edge or corner that several triangles share is the first one's.
            for g in earlier.iter().filter(|g| g.kept && same_way(g)) {
                if g.leader == f.leader {
                    continue;
                }
                let theirs = g.first as usize..(g.first + g.count) as usize;
                let mut j = f.first as usize;
                while j < (f.first + f.count) as usize {
                    let pool = &mut self.memory.pool;
                    let p = pool[j];
                    if pool[theirs.clone()]
                        .iter()
                        .any(|q| manifold::same_point(&p, q))
                    {
                        f.count -= 1;
                        pool.swap(j, (f.first + f.count) as usize);
                    } else {
                        j += 1;
                    }
                }
            }
            self.memory.found[i] = f;
            if f.count > 0 {
                order.push(i as u32);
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
