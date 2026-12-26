//! Where two shapes touch: the parts facing each other, clipped against one another along the contact
//! normal and cut down to four points that keep their names from tick to tick.

use super::analytic::Closest;
use super::shape::{Core, Solid};
use super::vec::{v, Frame, V};

/// Which part of a shape a contact point is on. The same part has the same id every tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct FeatureId(u32);

impl FeatureId {
    /// A shape's nearest point where it is not one of the parts below: a ball's, a rounded edge's, or
    /// a point inside a face that only the other shape's roundness picks out.
    pub const NEAREST: FeatureId = FeatureId(0);

    pub fn vertex(i: usize) -> FeatureId {
        FeatureId(1 << 24 | i as u32)
    }

    pub fn edge(i: usize) -> FeatureId {
        FeatureId(2 << 24 | i as u32)
    }

    pub fn face(i: usize) -> FeatureId {
        FeatureId(3 << 24 | i as u32)
    }

    /// As a number, to be written down, and back.
    pub fn code(self) -> u32 {
        self.0
    }

    pub fn of_code(code: u32) -> FeatureId {
        FeatureId(code)
    }

    fn is_edge(self) -> bool {
        self.0 >> 24 == 2
    }
}

/// A candidate point: one point of each surface, `gap` apart along the normal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Candidate {
    pub on_a: V,
    pub on_b: V,
    pub gap: f64,
    /// Which part of each shape it is on: 0 for a convex shape, whose only part is itself.
    pub parts: [u32; 2],
    pub feature: [FeatureId; 2],
    /// Whether the pair was held by a point of this name last tick.
    pub held: bool,
}

/// A point a pair was held by last tick.
struct Held {
    parts: [u32; 2],
    feature: [FeatureId; 2],
    /// Its patch's normal and its place on A, in A's axes.
    normal: V,
    on_a: V,
}

/// The points a pair was held by last tick, in the order of their names.
pub(crate) struct Last(Vec<Held>);

impl Last {
    /// With room for what a pair of convex shapes has.
    pub fn new() -> Last {
        Last(Vec::with_capacity(4))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn push(&mut self, parts: [u32; 2], feature: [FeatureId; 2], normal: V, on_a: V) {
        self.0.push(Held {
            parts,
            feature,
            normal,
            on_a,
        });
    }

    pub fn sort(&mut self) {
        // No two points of a pair have one name but those at their nearest places, and which of those
        // comes first says only what is tried first.
        let key = |p: &Held| (p.parts, p.feature, p.normal.x.to_bits());
        self.0.sort_unstable_by_key(key);
    }

    /// Whether the point of this name at `on_a` held the pair. Where two edges cross has to be where it
    /// was as well: between edges that lie almost along each other it is anywhere along them.
    pub fn is_held(&self, parts: [u32; 2], feature: [FeatureId; 2], on_a: V) -> bool {
        let same = |p: &Held| (p.parts, p.feature).cmp(&(parts, feature));
        let is_crossing = feature.iter().all(|f| f.is_edge());
        self.0
            .binary_search_by(same)
            .is_ok_and(|i| !is_crossing || (self.0[i].on_a - on_a).len() <= CROSSING_STAYS)
    }

    /// The way two parts were parted, if they touched.
    pub fn normal(&self, parts: [u32; 2]) -> Option<V> {
        let first = self.0.partition_point(|p| p.parts < parts);
        self.0
            .get(first)
            .filter(|p| p.parts == parts)
            .map(|p| p.normal)
    }
}

/// Points of the clip nearer than this, in metres, are one point.
pub(crate) const SAME_POINT: f64 = 1e-6;
/// A point this far outside an edge, in metres, is still on it, so faces that share an outline do not
/// lose their corners to rounding.
const ON_EDGE: f64 = 1e-8;
/// How far, in metres, the clip's nearest point may be from the pair's true gap before the closest
/// pair is added as a point of its own.
const MISSED: f64 = 1e-7;
/// How much deeper than a patch's corners a point must be to be kept in place of one, in metres.
const DEEPER: f64 = 1e-5;
/// Points whose depths differ by less than this, in metres, are as deep as each other.
const LEVEL: f64 = 5e-7;
/// How much farther out, as a part of the length or area it holds, a point must be to take the place of one
/// that held the pair last tick; and how much deeper, in metres. A body that rocks by less keeps its points.
const HELD: f64 = 1.05;
const HELD_DEEPER: f64 = 1e-6;
/// How far where two edges cross may move in a tick and still be the point that held the pair, in metres.
const CROSSING_STAYS: f64 = 1e-3;
/// The least cosine between a face and the normal for the face to be clipped as one. Past it the face
/// is seen edge on, and its edge is used.
const FACE_ON: f64 = 0.2;
/// The least cosine between a cylinder's axis and the normal for its end to be the part that faces.
const END_ON: f64 = 0.5;
/// Segments whose directions differ by less than this sine lie along each other and touch in two
/// points.
const ALONGSIDE: f64 = 0.05;
/// How far to the side, as a part of the two radii together, two round surfaces lying askew still
/// count as side by side. They are half a percent of the radii apart there.
const ASIDE: f64 = 0.1;
/// A cylinder's end as a polygon: 16 points of its rim, so a clipped point is on the real end and at
/// most 2% of the radius inside the outline.
const RIM: usize = 16;

/// Sine of `k` sixteenths of a turn, for the first quarter.
const SINES: [f64; 5] = [
    0.0,
    0.382_683_432_365_089_8,
    std::f64::consts::FRAC_1_SQRT_2,
    0.923_879_532_511_286_7,
    1.0,
];

fn rim_sine(k: usize) -> f64 {
    let k = k % RIM;
    match k {
        0..=4 => SINES[k],
        5..=8 => SINES[8 - k],
        9..=12 => -SINES[k - 8],
        _ => -SINES[16 - k],
    }
}

/// The part of a shape facing along a direction: a point, a segment or a flat outline.
#[derive(Default)]
pub(crate) struct Facing {
    /// Each corner, its vertex id and the id of the edge to the next. Counter-clockwise round
    /// `normal` when it is an outline.
    corners: Vec<(V, u32, u32)>,
    normal: V,
    /// The outline's sides as planes along the contact normal: a point on each and its unit normal,
    /// pointing out. `None` for a side of no length.
    sides: Vec<Option<(V, V)>>,
    face: u32,
    /// How round a segment's surface is across it, for one lying askew on another.
    round: f64,
}

/// The largest outline of a hull's face, and more than any other shape's.
pub(crate) const MAX_OUTLINE: usize = super::hull::MAX_VERTICES;

impl Facing {
    pub fn new() -> Facing {
        Facing {
            corners: Vec::with_capacity(MAX_OUTLINE),
            sides: Vec::with_capacity(MAX_OUTLINE),
            ..Facing::default()
        }
    }

    /// The corners of the part found.
    pub fn places(&self) -> impl Iterator<Item = V> + '_ {
        self.corners.iter().map(|c| c.0)
    }

    fn put(&mut self, at: &Frame, p: V, vertex: usize, edge: usize) {
        self.corners.push((at.point(p), vertex as u32, edge as u32));
    }

    /// Finds the part of `s` facing along the unit `d`, the contact normal pointing out of `s`.
    pub fn find(&mut self, s: &Solid<'_>, d: V) {
        self.corners.clear();
        self.face = 0;
        self.round = s.radius;
        let local = s.at.inv_dir(d);
        let mut normal = V::ZERO;
        match s.core {
            Core::Point => {}
            Core::Segment(half) => {
                self.put(&s.at, v(0.0, -half, 0.0), 0, 0);
                self.put(&s.at, v(0.0, half, 0.0), 1, 0);
            }
            Core::Triangle([a, b, c]) => {
                normal = (b - a).cross(c - a).unit().unwrap_or(V::ZERO);
                let up = normal.dot(local) >= 0.0;
                self.put(&s.at, a, 0, if up { 0 } else { 2 });
                if up {
                    self.put(&s.at, b, 1, 1);
                    self.put(&s.at, c, 2, 2);
                } else {
                    normal = -normal;
                    self.face = 1;
                    self.put(&s.at, c, 2, 1);
                    self.put(&s.at, b, 1, 0);
                }
            }
            Core::Box(h) => {
                let mut axis = 0;
                for i in 1..3 {
                    // A tie, as at a corner, goes to the first axis whatever the rounding.
                    if local.get(i).abs() > local.get(axis).abs() + 1e-6 {
                        axis = i;
                    }
                }
                let up = local.get(axis) >= 0.0;
                self.face = (axis * 2 + usize::from(!up)) as u32;
                normal = if up { V::axis(axis) } else { -V::axis(axis) };
                let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
                let ring = if up {
                    [(0, 0), (1, 0), (1, 1), (0, 1)]
                } else {
                    [(0, 0), (0, 1), (1, 1), (1, 0)]
                };
                let id = |(i, j): (usize, usize)| usize::from(up) << axis | i << u | j << w;
                for k in 0..4 {
                    let (here, next) = (id(ring[k]), id(ring[(k + 1) % 4]));
                    let side = |bit: usize, size: f64| {
                        if here >> bit & 1 == 1 {
                            size
                        } else {
                            -size
                        }
                    };
                    let along = (here ^ next).trailing_zeros() as usize;
                    let p = v(side(0, h.x), side(1, h.y), side(2, h.z));
                    self.put(&s.at, p, here, here.min(next) | along << 3);
                }
            }
            Core::Cylinder { half, radius } => {
                let up = local.y >= 0.0;
                let y = if up { half } else { -half };
                if local.y.abs() >= END_ON {
                    normal = if up { V::Y } else { -V::Y };
                    self.face = u32::from(!up);
                    let end = if up { 0 } else { RIM };
                    for k in 0..RIM {
                        // Clockwise underneath, which is counter-clockwise seen from below.
                        let (k, edge) = if up {
                            (k, k)
                        } else {
                            (RIM - 1 - k, (2 * RIM - 2 - k) % RIM)
                        };
                        let p = v(radius * rim_sine(k), y, radius * rim_sine(k + 4));
                        self.put(&s.at, p, end + k, end + edge);
                    }
                } else if let Some(out) = v(local.x, 0.0, local.z).unit() {
                    self.face = 2;
                    self.round = radius;
                    let out = out * radius;
                    self.put(&s.at, out - V::Y * half, 2 * RIM, 2 * RIM);
                    self.put(&s.at, out + V::Y * half, 2 * RIM + 1, 2 * RIM);
                }
            }
            Core::Hull(hull) => {
                let mut best = 0;
                for (i, f) in hull.faces.iter().enumerate() {
                    if f.normal.dot(local) > hull.faces[best].normal.dot(local) + 1e-6 {
                        best = i;
                    }
                }
                self.face = best as u32;
                normal = hull.faces[best].normal;
                for (vertex, edge) in hull.ring(best) {
                    let p = V::of(hull.vertices[usize::from(*vertex)]);
                    self.put(&s.at, p, usize::from(*vertex), usize::from(*edge));
                }
            }
        }
        self.normal = s.at.dir(normal);
        if self.corners.len() > 2 && self.normal.dot(d) < FACE_ON {
            self.keep_edge(d);
        }
        self.find_sides(d);
    }

    /// Cuts an outline seen edge on down to its edge farthest along `d`.
    fn keep_edge(&mut self, d: V) {
        let n = self.corners.len();
        let lowest = |i: usize| {
            self.corners[i]
                .0
                .dot(d)
                .min(self.corners[(i + 1) % n].0.dot(d))
        };
        let mut best = 0;
        for i in 1..n {
            if lowest(i) > lowest(best) + 1e-9 {
                best = i;
            }
        }
        let ends = [self.corners[best], self.corners[(best + 1) % n]];
        self.corners.clear();
        self.corners.extend(ends);
    }

    fn find_sides(&mut self, along: V) {
        self.sides.clear();
        let n = self.corners.len();
        for k in 0..if n > 2 { n } else { 0 } {
            let (p, q) = (self.corners[k].0, self.corners[(k + 1) % n].0);
            self.sides
                .push((q - p).cross(along).unit().map(|out| (p, out)));
        }
    }

    /// Whether `p`, slid along the normal, lands on the outline.
    fn covers(&self, p: V) -> bool {
        self.sides
            .iter()
            .flatten()
            .all(|(on, out)| (p - *on).dot(*out) <= ON_EDGE)
    }

    /// The part of the segment `p`–`q` over the outline, as fractions, with the side that cut each
    /// end.
    fn clip(&self, p: V, q: V) -> Option<[(f64, Option<usize>); 2]> {
        let (mut enter, mut leave) = ((0.0, None), (1.0, None));
        for (k, side) in self.sides.iter().enumerate() {
            let Some((on, out)) = *side else {
                continue;
            };
            let (dp, dq) = ((p - on).dot(out), (q - on).dot(out));
            if dp > ON_EDGE && dq > ON_EDGE {
                return None;
            }
            if dp > ON_EDGE {
                let t = dp / (dp - dq);
                if t > enter.0 {
                    enter = (t, Some(k));
                }
            } else if dq > ON_EDGE {
                let t = dp / (dp - dq);
                if t < leave.0 {
                    leave = (t.max(0.0), Some(k));
                }
            }
        }
        (enter.0 <= leave.0).then_some([enter, leave])
    }

    /// How far along `n` the plane of the outline is from `p`.
    fn plane_from(&self, p: V, n: V) -> f64 {
        (self.corners[0].0 - p).dot(self.normal) / n.dot(self.normal)
    }
}

/// Every point where the two parts meet along `n`, the unit normal from A to B: `out` gets points of
/// the two cores.
pub(crate) fn meet(a: &Facing, b: &Facing, n: V, out: &mut Vec<Candidate>) {
    match (a.corners.len(), b.corners.len()) {
        (0 | 1, _) | (_, 0 | 1) => {}
        (2, 2) => side_by_side(a, b, n, out),
        (2, _) => along(a, b, n, false, out),
        (_, 2) => along(b, a, -n, true, out),
        _ => outlines(a, b, n, out),
    }
}

/// Two outlines: A's corners over B, B's over A, and where their edges cross.
fn outlines(a: &Facing, b: &Facing, n: V, out: &mut Vec<Candidate>) {
    for k in 0..a.corners.len() {
        let (p, vertex, edge) = a.corners[k];
        let q = a.corners[(k + 1) % a.corners.len()].0;
        let Some(ends) = b.clip(p, q) else {
            continue;
        };
        for (end, (t, cut)) in ends.into_iter().enumerate() {
            let feature = match cut {
                Some(side) => [
                    FeatureId::edge(edge as usize),
                    FeatureId::edge(b.corners[side].2 as usize),
                ],
                None if end == 0 => [
                    FeatureId::vertex(vertex as usize),
                    FeatureId::face(b.face as usize),
                ],
                // The next edge starts here.
                None => continue,
            };
            let on_a = p + (q - p) * t;
            let gap = b.plane_from(on_a, n);
            push(out, on_a, n, gap, feature);
        }
    }
    for (q, vertex, _) in &b.corners {
        if a.covers(*q) {
            let gap = -a.plane_from(*q, n);
            let feature = [
                FeatureId::face(a.face as usize),
                FeatureId::vertex(*vertex as usize),
            ];
            push(out, *q - n * gap, n, gap, feature);
        }
    }
}

/// A segment along an outline. `swapped` says the segment is B's, and `n` then runs from B to A.
fn along(segment: &Facing, face: &Facing, n: V, swapped: bool, out: &mut Vec<Candidate>) {
    let ((p, first, edge), (q, last, _)) = (segment.corners[0], segment.corners[1]);
    let Some(ends) = face.clip(p, q) else {
        return;
    };
    for ((t, cut), vertex) in ends.into_iter().zip([first, last]) {
        let on = p + (q - p) * t;
        let gap = face.plane_from(on, n);
        let (mine, theirs) = match cut {
            Some(side) => (
                FeatureId::edge(edge as usize),
                FeatureId::edge(face.corners[side].2 as usize),
            ),
            None => (
                FeatureId::vertex(vertex as usize),
                FeatureId::face(face.face as usize),
            ),
        };
        if swapped {
            push(out, on + n * gap, -n, gap, [theirs, mine]);
        } else {
            push(out, on, n, gap, [mine, theirs]);
        }
    }
}

/// Two segments lying along each other: the two ends of the stretch they share.
fn side_by_side(a: &Facing, b: &Facing, n: V, out: &mut Vec<Candidate>) {
    let (pa, pb) = (a.corners[0].0, b.corners[0].0);
    let (u, w) = (a.corners[1].0 - pa, b.corners[1].0 - pb);
    let (Some(ua), Some(ub)) = (u.unit(), w.unit()) else {
        return;
    };
    if ua.cross(ub).len() > ALONGSIDE {
        return;
    }
    let round = a.round + b.round;
    if round <= 0.0 {
        return;
    }
    // B's ends as places along A, slid along the normal, and how far to the side of A's line it lies
    // there.
    let Some(level) = (ua - n * ua.dot(n)).unit() else {
        return;
    };
    let place = |q: V| (q - pa).dot(level) / ua.dot(level);
    let (b0, b1) = (place(pb), place(pb + w));
    let Some(side) = n.cross(ua).unit() else {
        return;
    };
    let aside = |t: f64| (pb + w * t - pa).dot(side);
    let (mut low, mut high) = (b0.min(b1).max(0.0), b0.max(b1).min(u.len()));
    // Askew, the surfaces curve away from each other, so only the stretch near the crossing counts.
    let (s0, s1) = (aside(0.0), aside(1.0));
    let slope = (s1 - s0) / (b1 - b0);
    let reach = round * ASIDE;
    let mut cut = [false; 2];
    if slope.abs() > 1e-12 {
        let crossing = b0 - s0 / slope;
        let half = reach / slope.abs();
        cut = [crossing - half > low, crossing + half < high];
        (low, high) = (low.max(crossing - half), high.min(crossing + half));
    }
    if low > high || s0.abs().min(s1.abs()) > reach && slope.abs() <= 1e-12 {
        return;
    }
    // Straight out of each surface, square to its axis, so a point curved away stays on its shape.
    let facing = |axis: V, d: V| (d - axis * d.dot(axis)).unit().unwrap_or(d);
    let (out_a, out_b) = (facing(ua, n), facing(ub, -n));
    for (k, at, a_end) in [(0, low, 0.0), (1, high, u.len())] {
        let t = (at - b0) / (b1 - b0);
        let (on_a, on_b) = (pa + ua * at, pb + w * t);
        // The point to the side where the two round surfaces come nearest along the normal, and how
        // far each has curved away there.
        let s = aside(t);
        let sag = |r: f64| {
            let x = s * r / round;
            r - (r * r - x * x).max(0.0).sqrt()
        };
        let on_a = on_a + side * (s * a.round / round) - out_a * sag(a.round);
        let on_b = on_b - side * (s * b.round / round) - out_b * sag(b.round);
        let gap = (on_b - on_a).dot(n);
        let feature = if cut[k] {
            [FeatureId::edge(a.corners[0].2 as usize), FeatureId::face(k)]
        } else if at == a_end {
            [
                FeatureId::vertex(a.corners[k].1 as usize),
                FeatureId::edge(b.corners[0].2 as usize),
            ]
        } else {
            let end = usize::from((b1 - at).abs() < (b0 - at).abs());
            [
                FeatureId::edge(a.corners[0].2 as usize),
                FeatureId::vertex(b.corners[end].1 as usize),
            ]
        };
        // Exact on the shape whose end it is, and slid along the other.
        let on_a = if feature[1] == FeatureId::vertex(b.corners[0].1 as usize)
            || feature[1] == FeatureId::vertex(b.corners[1].1 as usize)
        {
            on_b - n * gap
        } else {
            on_a
        };
        push(out, on_a, n, gap, feature);
    }
}

fn push(out: &mut Vec<Candidate>, on_a: V, n: V, gap: f64, feature: [FeatureId; 2]) {
    out.push(Candidate {
        on_a,
        on_b: on_a + n * gap,
        gap,
        parts: [0; 2],
        feature,
        held: false,
    });
}

/// Keeps the points within `within` of touching, the closest pair among them, and at most four in
/// all: the deepest, and those that hold the largest area with it. `radius` is A's.
pub(crate) fn reduce(
    points: &mut Vec<Candidate>,
    closest: &Closest,
    within: f64,
    radius: f64,
    last: &Last,
) {
    settle(points, closest, within);
    for c in points.iter_mut() {
        c.held = last.is_held(c.parts, c.feature, c.on_a + closest.normal * radius);
    }
    cut(points, closest.normal);
}

/// Keeps the points within `within` of touching, each once, and adds the closest pair if none of them
/// is as near.
pub(crate) fn settle(points: &mut Vec<Candidate>, closest: &Closest, within: f64) {
    points.retain(|c| c.gap <= within);
    for c in points.iter_mut() {
        // Nothing is nearer than the closest pair; less is rounding, or a face's flatness.
        c.gap = c.gap.max(closest.gap);
    }
    merge_twins(points);
    if let Some([on_a, on_b]) = closest.pair
        && !reaches(points, closest)
    {
        points.push(Candidate {
            on_a,
            on_b,
            gap: closest.gap,
            parts: [0; 2],
            feature: [FeatureId::NEAREST; 2],
            held: false,
        });
    }
}

/// Whether some point is as near as the closest pair.
pub(crate) fn reaches(points: &[Candidate], closest: &Closest) -> bool {
    !points.iter().all(|c| c.gap > closest.gap + MISSED)
}

/// Makes points nearer than [`SAME_POINT`] one, under the names of the first, or of one held last tick.
fn merge_twins(points: &mut Vec<Candidate>) {
    let mut i = 0;
    while i < points.len() {
        let here = points[i].on_a;
        match (0..i).find(|k| (points[*k].on_a - here).len() <= SAME_POINT) {
            Some(k) => {
                let twin = points.remove(i);
                let name = if twin.held && !points[k].held {
                    twin
                } else {
                    points[k]
                };
                let place = if twin.gap < points[k].gap {
                    twin
                } else {
                    points[k]
                };
                points[k] = Candidate {
                    parts: name.parts,
                    feature: name.feature,
                    held: name.held,
                    ..place
                };
            }
            None => i += 1,
        }
    }
}

/// Cuts settled points down to four, in the order of their names.
fn cut(points: &mut Vec<Candidate>, n: V) {
    if points.len() > 4 {
        // Of those as deep as each other the farthest out, which is a corner: where two edges that lie along
        // each other cross is as deep, and is anywhere along them.
        let deepest = points.iter().fold(f64::INFINITY, |d, c| d.min(c.gap));
        let from = middle(points);
        let corner = best(points, 0, &|c| {
            if c.gap <= deepest + LEVEL {
                (c.on_a - from).len() * weight(c)
            } else {
                -1.0
            }
        });
        keep_four(points, n, corner);
    }
    points.sort_by_key(|c| (c.parts, c.feature));
}

/// Cuts the points of a flat patch, gathered from many parts, down to four. However many parts there
/// are, only the deepest point and those at the patch's outline can be among them.
pub(crate) fn reduce_patch(points: &mut Vec<Candidate>, n: V, spare: &mut Vec<Candidate>) {
    if points.len() > 2 * RIM {
        spare.clear();
        let (u, w) = {
            let u = n.any_perpendicular();
            (u, n.cross(u))
        };
        let mut keep =
            |score: &dyn Fn(&Candidate) -> f64| spare.push(points[best(points, 0, score)]);
        keep(&depth);
        for k in 0..RIM {
            let out = u * rim_sine(k + 4) + w * rim_sine(k);
            keep(&|c| c.on_a.dot(out));
        }
        spare.extend(points.iter().filter(|c| c.held));
        std::mem::swap(points, spare);
    }
    merge_twins(points);
    if points.len() > 4 {
        // Points all along the sides of a flat face are as deep as each other, give or take a rounding,
        // so it is the corners that are kept: what is farthest from any one place is a corner.
        let deepest = points[best(points, 0, &depth)];
        let from = middle(points);
        let corner = best(points, 0, &|c| (c.on_a - from).len() * weight(c));
        spare.clear();
        spare.extend_from_slice(points);
        keep_four(points, n, corner);
        if points.iter().all(|c| c.gap > deepest.gap + DEEPER) {
            let at = |c: &Candidate| (c.parts, c.feature) == (deepest.parts, deepest.feature);
            let first = spare.iter().position(at).unwrap_or(0);
            std::mem::swap(points, spare);
            keep_four(points, n, first);
        }
    }
    cut(points, n);
}

fn middle(points: &[Candidate]) -> V {
    let sum = points.iter().fold(V::ZERO, |s, c| s + c.on_a);
    sum * (1.0 / points.len() as f64)
}

fn depth(c: &Candidate) -> f64 {
    -c.gap + if c.held { HELD_DEEPER } else { 0.0 }
}

fn weight(c: &Candidate) -> f64 {
    if c.held {
        HELD
    } else {
        1.0
    }
}

/// Whether two points are one.
pub(crate) fn same_point(p: &Candidate, q: &Candidate) -> bool {
    (p.on_a - q.on_a).len() <= SAME_POINT && (p.on_b - q.on_b).len() <= SAME_POINT
}

/// The first of the points from `from` on that score best, so equal points choose the same way every
/// time.
fn best(points: &[Candidate], from: usize, score: &dyn Fn(&Candidate) -> f64) -> usize {
    let mut best = from;
    for i in from + 1..points.len() {
        if score(&points[i]) > score(&points[best]) + 1e-9 {
            best = i;
        }
    }
    best
}

/// Keeps point `first` and the three that hold the largest area with it.
fn keep_four(points: &mut Vec<Candidate>, n: V, first: usize) {
    points.swap(0, first);
    let a = points[0].on_a;
    let flat = |p: V| p - n * p.dot(n);
    let far = best(points, 1, &|c| flat(c.on_a - a).len() * weight(c));
    points.swap(1, far);
    let b = points[1].on_a;
    let area = |p: V, q: V, r: V| (q - p).cross(r - p).dot(n);
    let third = best(points, 2, &|c| area(a, b, c.on_a).abs() * weight(c));
    points.swap(2, third);
    let c = points[2].on_a;
    let ring = if area(a, b, c) >= 0.0 {
        [a, b, c]
    } else {
        [a, c, b]
    };
    // The most area a point adds outside the triangle.
    let fourth = best(points, 3, &|p| {
        (0..3)
            .map(|i| -area(ring[i], ring[(i + 1) % 3], p.on_a))
            .fold(0.0, f64::max)
            * weight(p)
    });
    points.swap(3, fourth);
    points.truncate(4);
}
