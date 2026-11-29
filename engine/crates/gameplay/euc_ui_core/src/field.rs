//! Multi-channel signed distance fields for glyphs (UI-10).
//!
//! A [`Shape`] is an outline: closed contours of straight and quadratic edges (cubics are split
//! into quadratics). [`generate`] makes its field on a grid of texels: three pseudo-distance
//! channels whose median rebuilds the outline with sharp corners at any magnification (MSDF,
//! after Chlumsky's thesis), and the true signed distance in the fourth (together, MTSDF), which
//! soft shadows read. Distances are in texels, positive inside.
//!
//! The steps are the ones msdfgen made standard, written here from the algorithms:
//!
//! 1. **Edge colouring.** Each contour's corners (a turn of more than about 8 degrees) split it
//!    into runs; neighbouring runs take different pairs of the three channels, so at a corner
//!    two channels see the two edges meeting there and the median keeps the corner.
//! 2. **Distances.** For each texel and channel, the nearest edge carrying that channel (by true
//!    distance, ties to the edge met more squarely) gives its pseudo-distance: past an end of
//!    the edge, the distance to the edge's tangent line there.
//! 3. **Sign.** The sign of every texel is checked against the non-zero fill of the outline at
//!    its centre and flipped where they disagree, so contour direction does not matter.
//! 4. **Clashes.** Texels whose channels would interpolate into a false edge against a
//!    neighbour take their median in all three channels.
//!
//! Only `+ - * /` and `sqrt` in `f64` are used, so one outline gives the same field, bit for
//! bit, on every platform.

type P = (f64, f64);

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}

fn mul(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}

fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}

fn normalize(a: P) -> P {
    let l = len(a);
    if l == 0.0 {
        (0.0, 0.0)
    } else {
        (a.0 / l, a.1 / l)
    }
}

/// The larger of two distances. No distance here is NaN, so this is `f64::max` without its
/// NaN handling (one comparison where `max` takes six instructions); the field is the same.
#[inline(always)]
fn fmax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn non_zero_sign(v: f64) -> f64 {
    if v > 0.0 {
        1.0
    } else {
        -1.0
    }
}

fn median(a: f64, b: f64, c: f64) -> f64 {
    a.min(b).max(a.max(b).min(c))
}

/// Channel masks of an edge's colour.
const RED: u8 = 1;
const GREEN: u8 = 2;
const BLUE: u8 = 4;
const CYAN: u8 = GREEN | BLUE;
const WHITE: u8 = RED | GREEN | BLUE;

/// `sin(3.0)`: two edges meet at a corner when the sine of the angle between their directions
/// is larger (a turn of more than about 8.1 degrees), or when they turn back.
const CORNER_CROSS: f64 = 0.141_120_008_059_867_2;

/// Largest distance, in texels, a cubic's quadratic pieces may stray from it.
const CUBIC_TOLERANCE: f64 = 0.05;

/// Most quadratic pieces one cubic is split into.
const CUBIC_PIECES: u32 = 16;

/// A texel this near an edge, in texels, has a change of fill among its neighbours.
const CRACK_DISTANCE: f64 = 0.35;

/// A neighbour differing by more than this, in texels, in two channels is a clash.
const CLASH_THRESHOLD: f64 = 1.001;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seg {
    Line(P, P),
    Quad(P, P, P),
}

/// A distance and how squarely it meets its edge (0 is square), compared by distance first.
#[derive(Clone, Copy, Debug)]
struct SignedDistance {
    d: f64,
    dot: f64,
}

impl SignedDistance {
    fn less(self, other: SignedDistance) -> bool {
        let (a, b) = (self.d.abs(), other.d.abs());
        a < b || (a == b && self.dot < other.dot)
    }
}

impl Seg {
    fn start(&self) -> P {
        match *self {
            Seg::Line(a, _) | Seg::Quad(a, _, _) => a,
        }
    }

    fn end(&self) -> P {
        match *self {
            Seg::Line(_, b) | Seg::Quad(_, _, b) => b,
        }
    }

    fn point(&self, t: f64) -> P {
        match *self {
            Seg::Line(a, b) => add(a, mul(sub(b, a), t)),
            Seg::Quad(a, c, b) => {
                let ac = add(a, mul(sub(c, a), t));
                let cb = add(c, mul(sub(b, c), t));
                add(ac, mul(sub(cb, ac), t))
            }
        }
    }

    /// The tangent at `t`, not normalised.
    fn direction(&self, t: f64) -> P {
        match *self {
            Seg::Line(a, b) => sub(b, a),
            Seg::Quad(a, c, b) => {
                let d0 = sub(c, a);
                let d1 = sub(b, c);
                let tangent = add(d0, mul(sub(d1, d0), t));
                if tangent == (0.0, 0.0) {
                    sub(b, a)
                } else {
                    tangent
                }
            }
        }
    }

    /// The box holding the edge's control points, and so the edge.
    fn bounds(&self) -> [f64; 4] {
        let pts: &[P] = match self {
            Seg::Line(a, b) => &[*a, *b],
            Seg::Quad(a, c, b) => &[*a, *c, *b],
        };
        let mut r = [f64::MAX, f64::MAX, -f64::MAX, -f64::MAX];
        for p in pts {
            r[0] = r[0].min(p.0);
            r[1] = r[1].min(p.1);
            r[2] = r[2].max(p.0);
            r[3] = r[3].max(p.1);
        }
        r
    }

    /// The edge cut at `t0..t1`.
    fn piece(&self, t0: f64, t1: f64) -> Seg {
        match *self {
            Seg::Line(..) => Seg::Line(self.point(t0), self.point(t1)),
            Seg::Quad(a0, c0, b0) => {
                let (a, b) = (self.point(t0), self.point(t1));
                // The piece's control point: along the tangent at `t0`, half the derivative
                // times the span.
                let half_slope = add(mul(sub(c0, a0), 1.0 - t0), mul(sub(b0, c0), t0));
                Seg::Quad(a, add(a, mul(half_slope, t1 - t0)), b)
            }
        }
    }

    fn thirds(&self) -> [Seg; 3] {
        [
            self.piece(0.0, 1.0 / 3.0),
            self.piece(1.0 / 3.0, 2.0 / 3.0),
            self.piece(2.0 / 3.0, 1.0),
        ]
    }
}

/// The roots in `0..1` of `a t^3 + b t^2 + c t + d` where it turns from negative to positive
/// (with `a >= 0`, the derivative of a squared distance: its minima; a maximum is never the
/// nearest point), plus a root at a stretch's start. Each is found on its stretch, where the
/// cubic is monotonic, by Newton's method from the chord's crossing, kept inside a shrinking
/// bracket, so only `+ - * /` and `sqrt` are used. A parameter within 1e-8 is plenty: the
/// distance at a minimum moves with the square of the parameter's error.
#[inline(always)]
fn cubic_minima_in_unit(a: f64, b: f64, c: f64, d: f64, roots: &mut [f64; 3]) -> usize {
    let f = move |t: f64| ((a * t + b) * t + c) * t + d;
    // Where the slope 3a t^2 + 2b t + c is zero.
    let mut cuts = [0.0, 1.0, 1.0, 1.0];
    let mut n = 1;
    let (qa, qb, qc) = (3.0 * a, 2.0 * b, c);
    let mut push = |t: f64| {
        if t > 0.0 && t < 1.0 {
            cuts[n] = t;
            n += 1;
        }
    };
    if qa.abs() > 1e-12 {
        let disc = qb * qb - 4.0 * qa * qc;
        if disc > 0.0 {
            let s = disc.sqrt();
            // `qa` is positive (`a` is a squared length), so the first is the smaller.
            push((-qb - s) / (2.0 * qa));
            push((-qb + s) / (2.0 * qa));
        }
    } else if qb.abs() > 1e-12 {
        push(-qc / qb);
    }
    cuts[n] = 1.0;
    let mut found = 0;
    // Each stretch's end is the next one's start, measured once.
    let mut fhi = f(cuts[0]);
    for i in 0..n {
        let (mut lo, mut hi) = (cuts[i], cuts[i + 1]);
        let flo = fhi;
        fhi = f(hi);
        if flo == 0.0 {
            roots[found] = lo;
            found += 1;
            continue;
        }
        if (flo < 0.0) == (fhi < 0.0) || fhi == 0.0 || flo > 0.0 {
            continue;
        }
        let slope = |t: f64| (3.0 * a * t + 2.0 * b) * t + c;
        // Start where the chord between the bracket's ends crosses zero.
        let mut t = lo + (hi - lo) * (flo / (flo - fhi));
        if !(t > lo && t < hi) {
            t = 0.5 * (lo + hi);
        }
        for _ in 0..40 {
            let ft = f(t);
            if ft == 0.0 {
                break;
            }
            if (ft < 0.0) == (flo < 0.0) {
                lo = t;
            } else {
                hi = t;
            }
            let df = slope(t);
            let newton = if df != 0.0 { t - ft / df } else { f64::NAN };
            let next = if newton > lo && newton < hi {
                newton
            } else {
                0.5 * (lo + hi)
            };
            if (next - t).abs() <= 1e-8 || hi - lo <= 1e-13 {
                t = next;
                break;
            }
            t = next;
        }
        roots[found] = t;
        found += 1;
    }
    found
}

#[derive(Clone, Debug)]
struct Edge {
    seg: Seg,
    color: u8,
    bounds: [f64; 4],
    /// What every texel's distance to the edge reads, worked out once.
    terms: Terms,
    /// The unit tangents at the start and the end, for pseudo-distances.
    unit0: P,
    unit1: P,
    /// A box along the chord holding the edge: a tighter bound than `bounds` for slanted
    /// edges, and the segment itself for a line.
    chord: ChordBox,
}

/// A box with sides along an edge's chord and across it: its control points' extent along
/// the chord from its start (`s`) and across it (`h`).
#[derive(Clone, Debug)]
struct ChordBox {
    origin: P,
    along: P,
    across: P,
    s: [f64; 2],
    h: [f64; 2],
}

/// Absolute slack, in squared texels, on the chord box's distance: the box is rotated, so its
/// rounding can put a point on an edge a hair outside it, which must never cull an edge
/// that ties exactly (two edges meeting at a corner).
const CHORD_SLACK: f64 = 1e-12;

impl ChordBox {
    fn new(seg: &Seg) -> Self {
        let (a, b) = (seg.start(), seg.end());
        let along = normalize(sub(b, a));
        let across = (-along.1, along.0);
        let pts: &[P] = match seg {
            Seg::Line(a, b) => &[*a, *b],
            Seg::Quad(a, c, b) => &[*a, *c, *b],
        };
        let (mut s, mut h) = ([f64::MAX, -f64::MAX], [f64::MAX, -f64::MAX]);
        for q in pts {
            let d = sub(*q, a);
            let (u, v) = (dot(d, along), dot(d, across));
            s = [s[0].min(u), s[1].max(u)];
            h = [h[0].min(v), h[1].max(v)];
        }
        if along == (0.0, 0.0) {
            // A closed edge: no chord, so no bound beyond the edge's box.
            s = [-f64::MAX, f64::MAX];
            h = [-f64::MAX, f64::MAX];
        }
        Self {
            origin: a,
            along,
            across,
            s,
            h,
        }
    }

    /// The squared distance from `p` to the box.
    #[inline(always)]
    fn distance2(&self, p: P) -> f64 {
        let d = sub(p, self.origin);
        let (u, v) = (dot(d, self.along), dot(d, self.across));
        let du = fmax(fmax(self.s[0] - u, u - self.s[1]), 0.0);
        let dv = fmax(fmax(self.h[0] - v, v - self.h[1]), 0.0);
        du * du + dv * dv
    }
}

#[derive(Clone, Debug)]
enum Terms {
    Line(LineTerms),
    Quad(QuadTerms),
}

impl Edge {
    fn new(seg: Seg, color: u8) -> Self {
        Self {
            seg,
            color,
            bounds: seg.bounds(),
            terms: match seg {
                Seg::Quad(p0, p1, p2) => Terms::Quad(QuadTerms::new(p0, p1, p2, &seg)),
                Seg::Line(a, b) => Terms::Line(LineTerms::new(a, b)),
            },
            unit0: normalize(seg.direction(0.0)),
            unit1: normalize(seg.direction(1.0)),
            chord: ChordBox::new(&seg),
        }
    }

    /// The true signed distance from `p` and the parameter of the nearest point (outside
    /// 0..1 when an end is nearest and lies beyond it).
    #[inline(always)]
    fn signed_distance(&self, p: P) -> (SignedDistance, f64) {
        match &self.terms {
            Terms::Quad(q) => q.signed_distance(p),
            Terms::Line(l) => l.signed_distance(p),
        }
    }

    /// Turns a true distance found at `param` into a pseudo-distance: beyond an end, the
    /// distance to the edge's tangent line there, when that is nearer.
    fn pseudo_distance(&self, distance: &mut SignedDistance, p: P, param: f64) {
        if param < 0.0 {
            let dir = self.unit0;
            let aq = sub(p, self.seg.start());
            if dot(aq, dir) < 0.0 {
                let pseudo = cross(aq, dir);
                if pseudo.abs() <= distance.d.abs() {
                    distance.d = pseudo;
                    distance.dot = 0.0;
                }
            }
        } else if param > 1.0 {
            let dir = self.unit1;
            let bq = sub(p, self.seg.end());
            if dot(bq, dir) > 0.0 {
                let pseudo = cross(bq, dir);
                if pseudo.abs() <= distance.d.abs() {
                    distance.d = pseudo;
                    distance.dot = 0.0;
                }
            }
        }
    }
}

/// What a texel's distance to a straight edge reads that does not depend on the texel.
#[derive(Clone, Debug)]
struct LineTerms {
    a: P,
    b: P,
    ab: P,
    dd: f64,
    /// The unit normal and the unit direction.
    normal: P,
    unit: P,
}

impl LineTerms {
    fn new(a: P, b: P) -> Self {
        let ab = sub(b, a);
        let l = len(ab);
        Self {
            a,
            b,
            ab,
            dd: dot(ab, ab),
            normal: (ab.1 / l, -ab.0 / l),
            unit: normalize(ab),
        }
    }

    fn signed_distance(&self, p: P) -> (SignedDistance, f64) {
        let aq = sub(p, self.a);
        let param = dot(aq, self.ab) / self.dd;
        let eq = sub(if param > 0.5 { self.b } else { self.a }, p);
        let end_distance = len(eq);
        if param > 0.0 && param < 1.0 {
            let ortho = dot(self.normal, aq);
            if ortho.abs() < end_distance {
                return (SignedDistance { d: ortho, dot: 0.0 }, param);
            }
        }
        (
            SignedDistance {
                d: non_zero_sign(cross(aq, self.ab)) * end_distance,
                dot: dot(self.unit, normalize(eq)).abs(),
            },
            param,
        )
    }
}

/// Which point of a quadratic edge is nearest a texel.
#[derive(Clone, Copy)]
enum Nearest {
    Start,
    End,
    Inside(f64),
}

/// What a texel's distance to a quadratic edge reads that does not depend on the texel.
#[derive(Clone, Debug)]
struct QuadTerms {
    p0: P,
    p1: P,
    p2: P,
    ab: P,
    br: P,
    /// The cubic's `a` and `b`, and the part of `c` that does not depend on the texel.
    a: f64,
    b: f64,
    c0: f64,
    /// The tangents at the ends, their squared lengths and their unit vectors.
    dir0: P,
    dir1: P,
    dd0: f64,
    dd1: f64,
    unit0: P,
    unit1: P,
}

impl QuadTerms {
    fn new(p0: P, p1: P, p2: P, seg: &Seg) -> Self {
        let ab = sub(p1, p0);
        let br = sub(sub(p2, p1), ab);
        let (dir0, dir1) = (seg.direction(0.0), seg.direction(1.0));
        Self {
            p0,
            p1,
            p2,
            ab,
            br,
            a: dot(br, br),
            b: 3.0 * dot(ab, br),
            c0: 2.0 * dot(ab, ab),
            dir0,
            dir1,
            dd0: dot(dir0, dir0),
            dd1: dot(dir1, dir1),
            unit0: normalize(dir0),
            unit1: normalize(dir1),
        }
    }

    fn signed_distance(&self, p: P) -> (SignedDistance, f64) {
        let (ab, br) = (self.ab, self.br);
        let qa = sub(self.p0, p);
        let c = self.c0 + dot(qa, br);
        let d = dot(qa, ab);
        let to_end = sub(self.p2, p);
        let start2 = dot(qa, qa);
        let end2 = dot(to_end, to_end);
        // The nearest so far, unsigned, and which point it is (the start, the end or a
        // minimum); its sign and parameter are worked out for the winner only.
        let mut min = start2.sqrt();
        let mut which = Nearest::Start;
        // The far end only when it may be nearer: sqrt never orders two values the other way.
        if end2 < start2 {
            let distance = end2.sqrt();
            if distance < min {
                min = distance;
                which = Nearest::End;
            }
        }
        let mut roots = [0.0; 3];
        let found = cubic_minima_in_unit(self.a, self.b, c, d, &mut roots);
        let mut qe_min = (0.0, 0.0);
        for &t in &roots[..found] {
            let qe = add(add(qa, mul(ab, 2.0 * t)), mul(br, t * t));
            let distance = len(qe);
            if distance <= min {
                min = distance;
                which = Nearest::Inside(t);
                qe_min = qe;
            }
        }
        let (d, param) = match which {
            Nearest::Start => (
                non_zero_sign(cross(self.dir0, qa)) * min,
                -dot(qa, self.dir0) / self.dd0,
            ),
            Nearest::End => (
                non_zero_sign(cross(self.dir1, to_end)) * min,
                dot(sub(p, self.p1), self.dir1) / self.dd1,
            ),
            Nearest::Inside(t) => (non_zero_sign(cross(add(ab, mul(br, t)), qe_min)) * min, t),
        };
        let dot_end = if (0.0..=1.0).contains(&param) {
            0.0
        } else if param < 0.5 {
            dot(self.unit0, normalize(qa)).abs()
        } else {
            dot(self.unit1, normalize(to_end)).abs()
        };
        (SignedDistance { d, dot: dot_end }, param)
    }
}

/// An outline in texel space (x right, y down): closed contours of straight and quadratic
/// edges. Commands follow the usual path order; a contour left open is closed with a line.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    contours: Vec<Vec<Seg>>,
    current: Vec<Seg>,
    start: Option<P>,
    pen: P,
}

impl Shape {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn move_to(&mut self, p: P) {
        self.close();
        self.start = Some(p);
        self.pen = p;
    }

    pub fn line_to(&mut self, p: P) {
        if self.start.is_none() {
            self.move_to(self.pen);
        }
        if p != self.pen {
            self.current.push(Seg::Line(self.pen, p));
        }
        self.pen = p;
    }

    pub fn quad_to(&mut self, c: P, p: P) {
        if self.start.is_none() {
            self.move_to(self.pen);
        }
        if p == self.pen && c == self.pen {
            return;
        }
        if cross(sub(c, self.pen), sub(p, self.pen)) == 0.0
            && dot(sub(c, self.pen), sub(p, c)) >= 0.0
        {
            // A straight quadratic (control on the chord): a line.
            self.line_to(p);
            return;
        }
        self.current.push(Seg::Quad(self.pen, c, p));
        self.pen = p;
    }

    /// A cubic, as quadratics within [`CUBIC_TOLERANCE`] texels of it.
    pub fn cubic_to(&mut self, c1: P, c2: P, p: P) {
        let p0 = self.pen;
        let at = |t: f64| {
            let s = 1.0 - t;
            add(
                add(mul(p0, s * s * s), mul(c1, 3.0 * s * s * t)),
                add(mul(c2, 3.0 * s * t * t), mul(p, t * t * t)),
            )
        };
        let slope = |t: f64| {
            let s = 1.0 - t;
            add(
                add(mul(sub(c1, p0), 3.0 * s * s), mul(sub(c2, c1), 6.0 * s * t)),
                mul(sub(p, c2), 3.0 * t * t),
            )
        };
        // The midpoint quadratic's error falls with the cube of the pieces.
        let third = add(sub(p, mul(c2, 3.0)), sub(mul(c1, 3.0), p0));
        let error = len(third) * 0.048_112_522_432_468_816; // sqrt(3) / 36
        let mut n = 1;
        while n < CUBIC_PIECES && error / f64::from(n * n * n) > CUBIC_TOLERANCE {
            n += 1;
        }
        for i in 0..n {
            let (t0, t1) = (f64::from(i) / f64::from(n), f64::from(i + 1) / f64::from(n));
            let h = (t1 - t0) / 3.0;
            let (q0, q3) = (at(t0), if i + 1 == n { p } else { at(t1) });
            let q1 = add(q0, mul(slope(t0), h));
            let q2 = sub(q3, mul(slope(t1), h));
            let c = mul(sub(mul(add(q1, q2), 3.0), add(q0, q3)), 0.25);
            self.quad_to(c, q3);
        }
    }

    /// Closes the open contour with a line back to its start.
    pub fn close(&mut self) {
        if let Some(start) = self.start.take() {
            if self.pen != start && !self.current.is_empty() {
                self.current.push(Seg::Line(self.pen, start));
            }
            self.pen = start;
            if !self.current.is_empty() {
                self.contours.push(std::mem::take(&mut self.current));
            }
            self.current.clear();
        }
    }

    /// Contours, with the open one closed.
    fn closed(&self) -> Vec<Vec<Seg>> {
        let mut shape = self.clone();
        shape.close();
        shape.contours
    }

    /// `[x0, y0, x1, y1]` of every control point, or `None` for an empty shape.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        let mut out: Option<[f64; 4]> = None;
        for seg in self.closed().iter().flatten() {
            let b = seg.bounds();
            out = Some(match out {
                None => b,
                Some(o) => [
                    o[0].min(b[0]),
                    o[1].min(b[1]),
                    o[2].max(b[2]),
                    o[3].max(b[3]),
                ],
            });
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.closed().is_empty()
    }
}

/// The next colour of the run after `color`, never sharing a channel with `banned` when that
/// is a single channel. The seed is msdfgen's, kept at 0, so colouring is fixed.
fn switch_color(color: u8, banned: u8) -> u8 {
    let combined = color & banned;
    if combined == RED || combined == GREEN || combined == BLUE {
        return combined ^ WHITE;
    }
    if color == 0 || color == WHITE {
        return CYAN;
    }
    let shifted = color << 1;
    (shifted | shifted >> 3) & WHITE
}

fn is_corner(a: P, b: P) -> bool {
    dot(a, b) <= 0.0 || cross(a, b).abs() > CORNER_CROSS
}

/// Colours a contour's edges by its corners.
fn color_contour(segs: &[Seg]) -> Vec<(Seg, u8)> {
    let m = segs.len();
    let mut corners = Vec::new();
    let mut prev = normalize(segs[m - 1].direction(1.0));
    for (i, seg) in segs.iter().enumerate() {
        if is_corner(prev, normalize(seg.direction(0.0))) {
            corners.push(i);
        }
        prev = normalize(seg.direction(1.0));
    }
    match corners.len() {
        // Smooth: every channel sees every edge.
        0 => segs.iter().map(|s| (*s, WHITE)).collect(),
        // A teardrop: three runs from the corner round, splitting edges when there are fewer
        // than three.
        1 => {
            let first = switch_color(WHITE, 0);
            let colors = [first, WHITE, switch_color(first, 0)];
            let corner = corners[0];
            if m >= 3 {
                (0..m)
                    .map(|i| {
                        let k = (3.0 + 2.875 * i as f64 / (m - 1) as f64 - 1.4375 + 0.5) as i64;
                        (segs[(corner + i) % m], colors[(k - 2) as usize])
                    })
                    .collect()
            } else if m == 1 {
                let [a, b, c] = segs[0].thirds();
                vec![(a, colors[0]), (b, colors[1]), (c, colors[2])]
            } else {
                let first = segs[corner].thirds();
                let second = segs[1 - corner].thirds();
                let parts = [
                    first[0], first[1], first[2], second[0], second[1], second[2],
                ];
                let pick = [0, 0, 1, 1, 2, 2];
                parts
                    .into_iter()
                    .zip(pick)
                    .map(|(p, k)| (p, colors[k]))
                    .collect()
            }
        }
        // Runs between corners alternate colours; the last never matches the first.
        count => {
            let start = corners[0];
            let mut color = switch_color(WHITE, 0);
            let initial = color;
            let mut spline = 0;
            let mut out = vec![(segs[0], 0); m];
            for i in 0..m {
                let index = (start + i) % m;
                if spline + 1 < count && corners[spline + 1] == index {
                    spline += 1;
                    let banned = if spline == count - 1 { initial } else { 0 };
                    color = switch_color(color, banned);
                }
                out[index] = (segs[index], color);
            }
            out
        }
    }
}

/// A field: four signed distances per texel, in texels, positive inside. Channels 0 to 2 are
/// the MSDF; channel 3 is the true distance.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<[f32; 4]>,
    /// Texels more than a texel from the outline whose sign the fill had to flip, plus texels
    /// the field puts on an edge with no change of fill around them. Either means contours
    /// overlap or cross, which this generator does not resolve: such a glyph should be drawn
    /// another way.
    pub suspect: u32,
}

impl Field {
    /// The median of the three MSDF channels at a texel.
    pub fn median(&self, x: u32, y: u32) -> f32 {
        let t = self.texels[(y * self.width + x) as usize];
        t[0].min(t[1]).max(t[0].max(t[1]).min(t[2]))
    }

    /// RGBA8 texels: each distance over `range` (the full width, in texels, the bytes cover)
    /// plus a half, so 128 is on the outline and 255 is `range / 2` inside.
    pub fn to_rgba8(&self, range: f64) -> Vec<u8> {
        let byte = |d: f32| {
            let v = (f64::from(d) / range + 0.5).clamp(0.0, 1.0);
            (v * 255.0 + 0.5) as u8
        };
        let mut out = vec![0u8; self.texels.len() * 4];
        for (o, t) in out.as_chunks_mut::<4>().0.iter_mut().zip(&self.texels) {
            o[0] = byte(t[0]);
            o[1] = byte(t[1]);
            o[2] = byte(t[2]);
            o[3] = byte(t[3]);
        }
        out
    }
}

/// Edges monotonic in y, for the non-zero fill, with what the fill test reads of each.
struct FillEdges {
    edges: Vec<FillEdge>,
    /// The edges whose y range meets each band `b..b + 1` of whole texels from 0, as ranges of
    /// `band_edges` (`band_start[b]..band_start[b + 1]`), so a fill test reads only the edges
    /// of its row. A point outside the bands reads `every` edge.
    band_start: Vec<u32>,
    band_edges: Vec<u32>,
    every: Vec<u32>,
}

struct FillEdge {
    seg: Seg,
    /// The edge's y range, `lo..hi`.
    lo: f64,
    hi: f64,
    /// 1 going down.
    dir: i32,
    /// The leftmost and rightmost control points, less and plus a slack: every crossing lies
    /// between them.
    left: f64,
    right: f64,
}

/// Slack on the outermost control points, so rounding in a crossing never steps past them.
const RIGHT_SLACK: f64 = 1e-9;

impl FillEdges {
    fn new(monotone: Vec<Seg>) -> Self {
        let edges = monotone
            .into_iter()
            .map(|seg| {
                let (a, b) = (seg.start(), seg.end());
                let (lo, hi) = if a.1 < b.1 { (a.1, b.1) } else { (b.1, a.1) };
                let bounds = seg.bounds();
                FillEdge {
                    seg,
                    lo,
                    hi,
                    dir: if b.1 > a.1 { 1 } else { -1 },
                    left: bounds[0] - RIGHT_SLACK,
                    right: bounds[2] + RIGHT_SLACK,
                }
            })
            .collect::<Vec<FillEdge>>();
        let top = edges.iter().fold(0.0f64, |m, e| fmax(m, e.hi));
        let bands = (top.ceil() as usize).min(1 << 16);
        let mut band_start = vec![0u32; bands + 1];
        let mut band_edges = Vec::new();
        for b in 0..bands {
            let (y0, y1) = (b as f64, (b + 1) as f64);
            for (k, e) in edges.iter().enumerate() {
                // `y >= lo && y < hi` for some `y` in `y0..y1`.
                if e.lo < y1 && e.hi > y0 {
                    band_edges.push(k as u32);
                }
            }
            band_start[b + 1] = band_edges.len() as u32;
        }
        let every = (0..edges.len() as u32).collect();
        Self {
            edges,
            band_start,
            band_edges,
            every,
        }
    }

    /// The edges a fill test at height `y` must read: those of its band, or all of them.
    fn near_row(&self, y: f64) -> &[u32] {
        let bands = self.band_start.len() - 1;
        if y >= 0.0 && y < bands as f64 {
            let b = y as usize;
            &self.band_edges[self.band_start[b] as usize..self.band_start[b + 1] as usize]
        } else {
            &self.every
        }
    }

    /// Where the row at height `y` crosses the edges, with each edge's direction there. An end
    /// counts on the edge whose upper end it is, so a vertex counts once.
    fn crossings(&self, y: f64, out: &mut Vec<(f64, i32)>) {
        out.clear();
        for &k in self.near_row(y) {
            let e = &self.edges[k as usize];
            if y >= e.lo && y < e.hi {
                out.push((crossing_x(&e.seg, y), e.dir));
            }
        }
    }

    /// The non-zero fill at `p`: the winding of the edges crossing the ray to its right. An
    /// edge wholly to the right of `p` crosses it without working out where.
    fn filled(&self, p: P) -> bool {
        let mut winding = 0;
        for &k in self.near_row(p.1) {
            let e = &self.edges[k as usize];
            if p.1 >= e.lo
                && p.1 < e.hi
                && e.right > p.0
                && (e.left > p.0 || crossing_x(&e.seg, p.1) > p.0)
            {
                winding += e.dir;
            }
        }
        winding != 0
    }

    /// [`Self::filled`] at two points, reading the edges once when they share a band.
    fn filled_pair(&self, a: P, b: P) -> (bool, bool) {
        let rows = self.near_row(a.1);
        if !std::ptr::eq(rows, self.near_row(b.1)) {
            return (self.filled(a), self.filled(b));
        }
        let (mut wa, mut wb) = (0, 0);
        let crosses = |e: &FillEdge, p: P| {
            p.1 >= e.lo
                && p.1 < e.hi
                && e.right > p.0
                && (e.left > p.0 || crossing_x(&e.seg, p.1) > p.0)
        };
        for &k in rows {
            let e = &self.edges[k as usize];
            if crosses(e, a) {
                wa += e.dir;
            }
            if crosses(e, b) {
                wb += e.dir;
            }
        }
        (wa != 0, wb != 0)
    }

    /// The non-zero fill at each texel centre of row `y`: the crossings from the right, summed
    /// as the texels are passed.
    fn row(&self, y: f64, width: u32, crossings: &mut Vec<(f64, i32)>, out: &mut Vec<bool>) {
        self.crossings(y, crossings);
        // A crossing that is not a number lies right of no texel.
        crossings.retain(|c| !c.0.is_nan());
        crossings.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.clear();
        out.resize(width as usize, false);
        let (mut next, mut winding) = (0, 0);
        for i in (0..width).rev() {
            let cx = f64::from(i) + 0.5;
            while next < crossings.len() && crossings[next].0 > cx {
                winding += crossings[next].1;
                next += 1;
            }
            out[i as usize] = winding != 0;
        }
    }
}

/// Where a monotone edge crosses height `y`, inside its y range.
fn crossing_x(seg: &Seg, y: f64) -> f64 {
    match *seg {
        Seg::Line(a, b) => a.0 + (b.0 - a.0) * ((y - a.1) / (b.1 - a.1)),
        Seg::Quad(a, c, b) => {
            // Monotonic in y: the one root in 0..1 of y(t) = y, in the stable form.
            let qa = a.1 - 2.0 * c.1 + b.1;
            let qb = 2.0 * (c.1 - a.1);
            let qc = a.1 - y;
            let t = if qa.abs() < 1e-12 {
                if qb != 0.0 {
                    -qc / qb
                } else {
                    0.0
                }
            } else {
                let disc = (qb * qb - 4.0 * qa * qc).max(0.0).sqrt();
                let q = -0.5 * (qb + if qb < 0.0 { -disc } else { disc });
                let r1 = q / qa;
                let r2 = if q != 0.0 { qc / q } else { r1 };
                let off = |r: f64| (r.clamp(0.0, 1.0) - r).abs();
                if off(r1) <= off(r2) {
                    r1
                } else {
                    r2
                }
            };
            seg.point(t.clamp(0.0, 1.0)).0
        }
    }
}

/// How far either side of an edge its two sides are looked at, in texels.
const SIDE_STEP: f64 = 1e-3;

/// Samples along an edge per texel of its length, when looking for stretches inside the fill.
const SIDE_SAMPLES_PER_TEXEL: f64 = 2.0;

/// The fill on either side of the point of `seg` at `t`: `(left, right)` of its direction.
fn sides(fill: &FillEdges, seg: &Seg, t: f64) -> (bool, bool) {
    sides_along(fill, seg.point(t), normalize(seg.direction(t)))
}

/// The fill on either side of `p`, a point of an edge whose unit direction there is `d`.
fn sides_along(fill: &FillEdges, p: P, d: P) -> (bool, bool) {
    let n = (-d.1 * SIDE_STEP, d.0 * SIDE_STEP);
    fill.filled_pair(add(p, n), sub(p, n))
}

fn reversed(seg: Seg) -> Seg {
    match seg {
        Seg::Line(a, b) => Seg::Line(b, a),
        Seg::Quad(a, c, b) => Seg::Quad(b, c, a),
    }
}

/// The outline of the fill when edges lie inside it (overlapping or self-crossing contours) or
/// run the other way round from the rest: each edge keeps only its stretches on the outline,
/// found by sampling and refined by bisection, each turned so the fill is on its left, and the
/// stretches are chained end to start into new contours. `Ok(None)` when every edge is on the
/// outline with the fill on one same side; `Err` when the stretches do not close. The flag is
/// whether the fill is on the left of the edges kept.
type Outline = (Option<Vec<Vec<Seg>>>, bool);

fn outline_of_fill(contours: &[Vec<Seg>], fill: &FillEdges) -> Result<Outline, ()> {
    let mut pieces: Vec<Seg> = Vec::new();
    let mut seen = [false; 3];
    let mut split = false;
    let mut marks: Vec<u8> = Vec::new();
    for seg in contours.iter().flatten() {
        // A line's direction is the same everywhere along it: normalised once.
        let unit = match *seg {
            Seg::Line(a, b) => normalize(sub(b, a)),
            Seg::Quad(..) => (0.0, 0.0),
        };
        // Each sample: 0 off the outline, 1 with the fill on its left, 2 on its right.
        let state = |seg: &Seg, t: f64| {
            let d = match seg {
                Seg::Line(..) => unit,
                Seg::Quad(..) => normalize(seg.direction(t)),
            };
            match sides_along(fill, seg.point(t), d) {
                (true, false) => 1u8,
                (false, true) => 2,
                _ => 0,
            }
        };
        let b = seg.bounds();
        let size = (b[2] - b[0]).max(b[3] - b[1]);
        let n = ((size * SIDE_SAMPLES_PER_TEXEL).ceil() as usize).clamp(4, 256);
        let at = |k: usize| (k as f64 + 0.5) / n as f64;
        marks.clear();
        marks.extend((0..n).map(|k| state(seg, at(k))));
        for m in &marks {
            seen[usize::from(*m)] = true;
        }
        let keep = |piece: Seg, m: u8, out: &mut Vec<Seg>| match m {
            1 => out.push(piece),
            2 => out.push(reversed(piece)),
            _ => {}
        };
        if marks.iter().all(|m| *m == marks[0]) {
            keep(*seg, marks[0], &mut pieces);
            continue;
        }
        split = true;
        // Where the state changes between samples, by bisection.
        let edge = |k: usize| {
            let (mut lo, mut hi) = (at(k), at(k + 1));
            let want = marks[k];
            for _ in 0..50 {
                let mid = 0.5 * (lo + hi);
                if mid <= lo || mid >= hi {
                    break;
                }
                if state(seg, mid) == want {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            0.5 * (lo + hi)
        };
        let mut t0 = 0.0;
        for k in 0..n - 1 {
            if marks[k] != marks[k + 1] {
                let t = edge(k);
                keep(seg.piece(t0, t), marks[k], &mut pieces);
                t0 = t;
            }
        }
        keep(seg.piece(t0, 1.0), marks[n - 1], &mut pieces);
    }
    // Every edge on the outline with the fill on one same side: the contours stand.
    if !split && !seen[0] && !(seen[1] && seen[2]) {
        return Ok((None, !seen[2]));
    }
    // Chain: each piece's end meets the start of exactly one other.
    const MEET: f64 = 1e-3;
    let mut used = vec![false; pieces.len()];
    let mut out = Vec::new();
    for first in 0..pieces.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut contour = vec![pieces[first]];
        loop {
            let end = contour.last().map(Seg::end).unwrap_or_default();
            let start = pieces[first].start();
            let next = (0..pieces.len())
                .filter(|k| !used[*k])
                .map(|k| (len(sub(pieces[k].start(), end)), k))
                .filter(|(d, _)| *d < MEET)
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let closes = len(sub(start, end));
            match next {
                Some((d, k)) if d <= closes || closes >= MEET => {
                    used[k] = true;
                    // Join exactly, so corners are measured on one point.
                    let joined = match pieces[k] {
                        Seg::Line(_, b) => Seg::Line(end, b),
                        Seg::Quad(_, c, b) => Seg::Quad(end, c, b),
                    };
                    contour.push(joined);
                }
                _ if closes < MEET => {
                    if let Some(Seg::Line(_, b) | Seg::Quad(_, _, b)) = contour.first_mut() {
                        let _ = b;
                    }
                    let first_seg = contour[0];
                    contour[0] = match first_seg {
                        Seg::Line(_, b) => Seg::Line(end, b),
                        Seg::Quad(_, c, b) => Seg::Quad(end, c, b),
                    };
                    break;
                }
                _ => return Err(()),
            }
        }
        contour.retain(|s| len(sub(s.end(), s.start())) > 1e-9);
        if !contour.is_empty() {
            out.push(contour);
        }
    }
    Ok((Some(out), true))
}

/// Edges split where y turns, so each is monotonic in y.
fn monotone(segs: &[Seg]) -> Vec<Seg> {
    let mut out = Vec::new();
    for seg in segs {
        match *seg {
            Seg::Line(..) => out.push(*seg),
            Seg::Quad(a, c, b) => {
                let denom = a.1 - 2.0 * c.1 + b.1;
                let t = if denom != 0.0 {
                    (a.1 - c.1) / denom
                } else {
                    -1.0
                };
                if t > 0.0 && t < 1.0 {
                    out.push(seg.piece(0.0, t));
                    out.push(seg.piece(t, 1.0));
                } else {
                    out.push(*seg);
                }
            }
        }
    }
    out
}

/// Texels a side of the cells edges are gathered for.
const CELL: u32 = 4;

/// Slack on squared box distances, so rounding never culls an edge that measures within reach.
const CULL_MARGIN: f64 = 1.0 + 1e-9;

/// Slack, in texels, on the distance from a texel to its cell's centre, for the same reason.
const CULL_SLACK: f64 = 1e-6;

/// An edge as a cell of texels looks at it: its box's distance from the cell's centre, its
/// index, colour and box, side by side so the texels' loop reads one array.
#[derive(Clone, Copy)]
struct Candidate {
    centre: f64,
    k: u32,
    color: u8,
    bounds: [f64; 4],
}

/// One texel's four distances: each channel's nearest edge of its colour, as a pseudo-distance,
/// and the nearest edge of all, as a true distance, over the `candidates` (in index order).
#[allow(clippy::needless_range_loop)] // Channels index several arrays together.
fn texel_distances(
    edges: &[Edge],
    candidates: &[Candidate],
    off: f64,
    p: P,
    limit: f64,
    orient: f64,
    side: f64,
) -> [f64; 4] {
    let mut best = [SignedDistance { d: limit, dot: 1.0 }; 4];
    // Each channel's nearest edge and the parameter of its nearest point; `usize::MAX` for none.
    let mut near: [(usize, f64); 4] = [(usize::MAX, 0.0); 4];
    // The farthest any channel still looks: once the candidates' boxes are farther, no later
    // one (they are in order of that distance) can win anything.
    let mut farthest = limit;
    for cand in candidates {
        if cand.centre - off > farthest {
            break;
        }
        let color = cand.color;
        let mut reach = best[3].d.abs();
        for c in 0..3 {
            if color & (1 << c) != 0 {
                reach = fmax(reach, best[c].d.abs());
            }
        }
        let b = &cand.bounds;
        let dx = fmax(fmax(b[0] - p.0, p.0 - b[2]), 0.0);
        let dy = fmax(fmax(b[1] - p.1, p.1 - b[3]), 0.0);
        let within = reach * reach * CULL_MARGIN;
        if dx * dx + dy * dy > within {
            continue;
        }
        let k = cand.k as usize;
        let edge = &edges[k];
        if edge.chord.distance2(p) > within + CHORD_SLACK {
            continue;
        }
        let (d, param) = edge.signed_distance(p);
        if d.d.abs() > limit {
            continue;
        }
        // Exact ties go to the lower edge index, so the order edges are measured in never
        // changes the field.
        let better = |best: SignedDistance, (b, _): (usize, f64)| {
            b == usize::MAX || d.less(best) || (!best.less(d) && k < b)
        };
        if better(best[3], near[3]) {
            // Nearer than the nearest of all, so than each channel's nearest.
            best[3] = d;
            near[3] = (k, param);
            for c in 0..3 {
                if edge.color & (1 << c) != 0 {
                    best[c] = d;
                    near[c] = (k, param);
                }
            }
        } else {
            for c in 0..3 {
                if edge.color & (1 << c) != 0 && better(best[c], near[c]) {
                    best[c] = d;
                    near[c] = (k, param);
                }
            }
        }
        farthest = fmax(
            fmax(best[0].d.abs(), best[1].d.abs()),
            fmax(best[2].d.abs(), best[3].d.abs()),
        );
    }
    let mut out = [0.0; 4];
    for c in 0..4 {
        let (k, param) = near[c];
        // A channel won by the same edge as the one before reads the same.
        if c > 0 && c < 3 && k != usize::MAX && near[c - 1].0 == k {
            out[c] = out[c - 1];
            continue;
        }
        out[c] = if k == usize::MAX {
            // Nothing of this colour within the limit.
            side
        } else {
            if c < 3 {
                edges[k].pseudo_distance(&mut best[c], p, param);
            }
            (orient * best[c].d).clamp(-limit, limit)
        };
    }
    out
}

/// The MTSDF of `shape` on a `width` by `height` grid of texels, texel `(i, j)` centred at
/// `(i + 0.5, j + 0.5)` in the shape's coordinates. Distances are exact up to `limit` texels;
/// edges farther than that from a texel are not measured, and a channel with no edge of its
/// colour within `limit` reads `limit` on the fill's side. A field stored with a range of
/// `2 * limit` or less ([`Field::to_rgba8`]) is the same as one measured without a limit.
#[allow(clippy::needless_range_loop)] // Channels index several arrays together.
pub fn generate(shape: &Shape, width: u32, height: u32, limit: f64) -> Field {
    let original = shape.closed();
    let all: Vec<Seg> = original.iter().flatten().copied().collect();
    let fill_edges = FillEdges::new(monotone(&all));
    // Edges inside the fill (overlaps, self-crossings) would draw false edges: keep the
    // outline of the fill only.
    let mut suspect = 0;
    let (contours, fill_left) = match outline_of_fill(&original, &fill_edges) {
        Ok((Some(outline), left)) => (outline, left),
        Ok((None, left)) => (original, left),
        Err(()) => {
            suspect += 1;
            (original, true)
        }
    };
    // A point on an edge's left measures negative; the field is positive inside.
    let orient = if fill_left { -1.0 } else { 1.0 };
    let mut edges: Vec<Edge> = Vec::new();
    for contour in &contours {
        for (seg, color) in color_contour(contour) {
            edges.push(Edge::new(seg, color));
        }
    }

    let count = (width * height) as usize;
    let mut texels = vec![[0.0f64; 4]; count];
    let mut fills = vec![false; count];
    let mut row = Vec::with_capacity(width as usize);
    let mut crossings = Vec::new();
    for j in 0..height {
        fill_edges.row(f64::from(j) + 0.5, width, &mut crossings, &mut row);
        fills[(j * width) as usize..((j + 1) * width) as usize].copy_from_slice(&row);
    }

    // Edges are looked at per cell of texels: only those whose boxes come within `limit` of
    // the cell can be measured at any of its texels. Which edge wins a texel depends only on
    // the distances (ties go to the lower index), never on the order edges are looked at.
    let cols = width.div_ceil(CELL);
    let mut near_cell: Vec<(f64, u32)> = Vec::with_capacity(edges.len());
    let mut cands: Vec<Candidate> = Vec::with_capacity(edges.len());
    for cj in 0..height.div_ceil(CELL) {
        for ci in 0..cols {
            let (x0, y0) = (f64::from(ci * CELL) + 0.5, f64::from(cj * CELL) + 0.5);
            let x1 = f64::from(((ci + 1) * CELL).min(width) - 1) + 0.5;
            let y1 = f64::from(((cj + 1) * CELL).min(height) - 1) + 0.5;
            near_cell.clear();
            let centre = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
            for (k, edge) in edges.iter().enumerate() {
                let b = &edge.bounds;
                let dx = fmax(fmax(b[0] - x1, x0 - b[2]), 0.0);
                let dy = fmax(fmax(b[1] - y1, y0 - b[3]), 0.0);
                if dx * dx + dy * dy <= limit * limit * CULL_MARGIN {
                    // Nearest the cell's centre first, so the rest are mostly culled.
                    let cx = fmax(fmax(b[0] - centre.0, centre.0 - b[2]), 0.0);
                    let cy = fmax(fmax(b[1] - centre.1, centre.1 - b[3]), 0.0);
                    // The chord's box is often nearer the edge, so the bound is the larger.
                    let far2 = fmax(
                        cx * cx + cy * cy,
                        edge.chord.distance2(centre) - CHORD_SLACK,
                    );
                    near_cell.push((fmax(far2, 0.0).sqrt(), k as u32));
                }
            }
            near_cell.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            cands.clear();
            cands.extend(near_cell.iter().map(|&(centre, k)| {
                let e = &edges[k as usize];
                Candidate {
                    centre,
                    k,
                    color: e.color,
                    bounds: e.bounds,
                }
            }));
            for j in cj * CELL..((cj + 1) * CELL).min(height) {
                for i in ci * CELL..((ci + 1) * CELL).min(width) {
                    let p = (f64::from(i) + 0.5, f64::from(j) + 0.5);
                    let side = if fills[(j * width + i) as usize] {
                        limit
                    } else {
                        -limit
                    };
                    // No edge is nearer the texel than its box is to the cell's centre, less
                    // the texel's distance from the centre.
                    let off = len(sub(p, centre)) + CULL_SLACK;
                    texels[(j * width + i) as usize] =
                        texel_distances(&edges, &cands, off, p, limit, orient, side);
                }
            }
        }
    }

    // The fill has the last word on each texel's side.
    for (t, fill) in texels.iter_mut().zip(&fills) {
        let m = median(t[0], t[1], t[2]);
        if (m > 0.0) != *fill && m != 0.0 {
            if m.abs() > 1.0 {
                suspect += 1;
            }
            t[0] = -t[0];
            t[1] = -t[1];
            t[2] = -t[2];
        }
        if (t[3] > 0.0) != *fill && t[3] != 0.0 {
            t[3] = -t[3];
        }
    }
    // An edge where the fill does not change: overlapping contours. A real edge this near a
    // texel centre nearly always has the other side among its eight neighbours; where none
    // does, the fill either side of the edge decides. The median is not asked, since near a
    // concave corner it is rightly nearer than any edge.
    for j in 0..height {
        for i in 0..width {
            let t = texels[(j * width + i) as usize];
            if t[3].abs() >= CRACK_DISTANCE {
                continue;
            }
            let here = fills[(j * width + i) as usize];
            let mut changes = false;
            for dj in -1i64..=1 {
                for di in -1i64..=1 {
                    let (x, y) = (i64::from(i) + di, i64::from(j) + dj);
                    if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
                        continue;
                    }
                    changes |= fills[(y * i64::from(width) + x) as usize] != here;
                }
            }
            // A notch or spike thinner than a texel has no neighbour on its far side: ask the
            // fill on either side of the nearest point of the nearest edge instead.
            if !changes
                && !on_outline(
                    &edges,
                    &fill_edges,
                    (f64::from(i) + 0.5, f64::from(j) + 0.5),
                )
            {
                suspect += 1;
            }
        }
    }

    correct_clashes(&mut texels, width, height);
    Field {
        width,
        height,
        texels: texels.into_iter().map(|t| t.map(|d| d as f32)).collect(),
        suspect,
    }
}

/// Whether the edge nearest `p` (ties to the lower index) has the fill on one side of its
/// nearest point and not on the other: a real edge of the outline, not one inside the fill.
/// The point is moved off the edge's ends by a twentieth of a texel, since at the tip of a
/// spike or the root of a notch the two sides of an end both lie on one side of the fill.
fn on_outline(edges: &[Edge], fill: &FillEdges, p: P) -> bool {
    let mut nearest: Option<(SignedDistance, usize, f64)> = None;
    for (k, edge) in edges.iter().enumerate() {
        let (d, param) = edge.signed_distance(p);
        if nearest.is_none_or(|(best, _, _)| d.less(best)) {
            nearest = Some((d, k, param));
        }
    }
    let Some((_, k, param)) = nearest else {
        return false;
    };
    let seg = &edges[k].seg;
    let length = len(sub(seg.end(), seg.start())).max(1e-9);
    let inset = (0.05 / length).min(0.5);
    let (left, right) = sides(fill, seg, param.clamp(inset, 1.0 - inset));
    left != right
}

/// What the clash test reads of a texel: which channels are above zero (bits 0 to 2) and which
/// below (bits 4 to 6).
fn signs(t: &[f64; 4]) -> u8 {
    let mut m = 0;
    for (c, d) in t[..3].iter().enumerate() {
        m |= u8::from(*d > 0.0) << c | u8::from(*d < 0.0) << (c + 4);
    }
    m
}

/// Two channels or more above zero.
fn inside(signs: u8) -> bool {
    (signs & 7).count_ones() >= 2
}

/// All three channels on one side of zero.
fn agree(signs: u8) -> bool {
    signs & 7 == 7 || signs >> 4 == 7
}

/// Whether texels `a` and `b`, neighbours, would interpolate two channels across each other
/// into a false edge; only the one of the pair farther from the outline counts.
fn clash(a: &[f64; 4], sa: u8, b: &[f64; 4], sb: u8) -> bool {
    // The channels whose signs are strictly opposite.
    let flips = ((sa & (sb >> 4)) | ((sa >> 4) & sb)) & 7;
    if flips.count_ones() < 2 || inside(sa) != inside(sb) || agree(sa) || agree(sb) {
        return false;
    }
    let (x, y, z) = match flips {
        0b011 | 0b111 => (0, 1, 2),
        0b101 => (0, 2, 1),
        _ => (1, 2, 0),
    };
    (a[x] - b[x]).abs() >= CLASH_THRESHOLD
        && (a[y] - b[y]).abs() >= CLASH_THRESHOLD
        && a[z].abs() >= b[z].abs()
}

/// Sets every clashing texel's three channels to their median.
fn correct_clashes(texels: &mut [[f64; 4]], width: u32, height: u32) {
    let at = |x: u32, y: u32| (y * width + x) as usize;
    let sides: Vec<u8> = texels.iter().map(signs).collect();
    let mut clashes = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let (i, t) = (at(x, y), &texels[at(x, y)]);
            let s = sides[i];
            // A texel whose channels agree never clashes.
            if agree(s) {
                continue;
            }
            let with = |j: usize| clash(t, s, &texels[j], sides[j]);
            if (x > 0 && with(at(x - 1, y)))
                || (x + 1 < width && with(at(x + 1, y)))
                || (y > 0 && with(at(x, y - 1)))
                || (y + 1 < height && with(at(x, y + 1)))
            {
                clashes.push(i);
            }
        }
    }
    for i in clashes {
        let t = &mut texels[i];
        let m = median(t[0], t[1], t[2]);
        t[0] = m;
        t[1] = m;
        t[2] = m;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Far enough that every distance in these small fields is exact.
    const LIMIT: f64 = 100.0;

    fn square(shape: &mut Shape, x0: f64, y0: f64, x1: f64, y1: f64, clockwise: bool) {
        let pts = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        shape.move_to(pts[0]);
        if clockwise {
            for p in &pts[1..] {
                shape.line_to(*p);
            }
        } else {
            for p in pts[1..].iter().rev() {
                shape.line_to(*p);
            }
        }
        shape.close();
    }

    /// A circle of eight quadratics through points on it, controls where tangents meet.
    fn circle(shape: &mut Shape, c: P, r: f64) {
        let k = std::f64::consts::FRAC_PI_4;
        let on = |i: u32| {
            let a = k * f64::from(i);
            (c.0 + r * a.cos(), c.1 + r * a.sin())
        };
        let ctrl = |i: u32| {
            let a = k * (f64::from(i) + 0.5);
            let rr = r / (k * 0.5).cos();
            (c.0 + rr * a.cos(), c.1 + rr * a.sin())
        };
        shape.move_to(on(0));
        for i in 0..8 {
            shape.quad_to(ctrl(i), on((i + 1) % 8));
        }
        shape.close();
    }

    /// The distance to a box, negative outside, and the same with sharp corners (the larger
    /// axis distance), which is what the median rebuilds.
    fn box_distances(b: [f64; 4], p: P) -> (f64, f64) {
        let dx = (b[0] - p.0).max(p.0 - b[2]);
        let dy = (b[1] - p.1).max(p.1 - b[3]);
        let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
        let true_d = -(outside + dx.max(dy).min(0.0));
        (true_d, -dx.max(dy))
    }

    #[test]
    fn square_field_matches_its_analytic_distances() {
        let b = [4.0, 5.0, 20.0, 15.0];
        let mut shape = Shape::new();
        square(&mut shape, b[0], b[1], b[2], b[3], true);
        let field = generate(&shape, 24, 20, LIMIT);
        assert_eq!(field.suspect, 0);
        for j in 0..20 {
            for i in 0..24 {
                let p = (f64::from(i) + 0.5, f64::from(j) + 0.5);
                let (true_d, sharp) = box_distances(b, p);
                let t = field.texels[(j * 24 + i) as usize];
                assert!((f64::from(t[3]) - true_d).abs() < 1e-5, "alpha at {p:?}");
                let m = f64::from(field.median(i, j));
                assert!((m - sharp).abs() < 1e-5, "median at {p:?}: {m} vs {sharp}");
            }
        }
    }

    #[test]
    fn circle_field_matches_its_analytic_distance() {
        let (c, r) = ((16.0, 16.0), 10.0);
        let mut shape = Shape::new();
        circle(&mut shape, c, r);
        let field = generate(&shape, 32, 32, LIMIT);
        assert_eq!(field.suspect, 0);
        // Eight quadratics stray from the circle by under 0.05 texels at this radius.
        for j in 0..32 {
            for i in 0..32 {
                let p = (f64::from(i) + 0.5, f64::from(j) + 0.5);
                let want = r - len(sub(p, c));
                let t = field.texels[(j * 32 + i) as usize];
                assert!((f64::from(t[3]) - want).abs() < 0.06, "alpha at {p:?}");
                if want.abs() < 4.0 {
                    let m = f64::from(field.median(i, j));
                    assert!((m - want).abs() < 0.06, "median at {p:?}: {m} vs {want}");
                }
            }
        }
    }

    #[test]
    fn contour_direction_does_not_matter_and_holes_are_outside() {
        let mut cw = Shape::new();
        square(&mut cw, 3.0, 3.0, 13.0, 13.0, true);
        let mut ccw = Shape::new();
        square(&mut ccw, 3.0, 3.0, 13.0, 13.0, false);
        // Colours follow the edge order, so compare what is drawn: median and true distance.
        let (a, b) = (generate(&cw, 16, 16, LIMIT), generate(&ccw, 16, 16, LIMIT));
        for j in 0..16 {
            for i in 0..16 {
                assert_eq!(a.median(i, j), b.median(i, j));
                let k = (j * 16 + i) as usize;
                assert_eq!(a.texels[k][3], b.texels[k][3]);
            }
        }

        // A ring: the inner square wound either way is a hole (non-zero needs it reversed,
        // and a same-way inner square is filled, which the fill decides, not the edges).
        let mut ring = Shape::new();
        square(&mut ring, 2.0, 2.0, 22.0, 22.0, true);
        square(&mut ring, 8.0, 8.0, 16.0, 16.0, false);
        let field = generate(&ring, 24, 24, LIMIT);
        assert_eq!(field.suspect, 0);
        assert!(field.median(12, 12) < -3.0, "the hole is outside");
        assert!(field.median(4, 12) > 1.0, "the band is inside");
        assert!(field.median(0, 0) < 0.0);
    }

    #[test]
    fn the_median_keeps_a_corner_one_channel_rounds() {
        let mut shape = Shape::new();
        square(&mut shape, 4.0, 4.0, 12.0, 12.0, true);
        let field = generate(&shape, 16, 16, LIMIT);
        // Bilinear reads near the corner at (4, 4), just inside it.
        let read = |c: usize, x: f64, y: f64| {
            let (u, v) = (x - 0.5, y - 0.5);
            let (i, j) = (u.floor(), v.floor());
            let (tx, ty) = (u - i, v - j);
            let at = |a: f64, b: f64| -> [f64; 4] {
                let t = field.texels[(b as u32 * 16 + a as u32) as usize];
                t.map(f64::from)
            };
            let mix = |a: [f64; 4], b: [f64; 4], t: f64| -> [f64; 4] {
                std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
            };
            let top = mix(at(i, j), at(i + 1.0, j), tx);
            let bottom = mix(at(i, j + 1.0), at(i + 1.0, j + 1.0), tx);
            let t = mix(top, bottom, ty);
            if c == 3 {
                t[3]
            } else {
                median(t[0], t[1], t[2])
            }
        };
        let (x, y) = (4.1, 4.1);
        assert!(read(0, x, y) > 0.0, "the median is inside the corner");
        assert!(read(3, x, y) < 0.0, "one channel rounds the corner off");
    }

    #[test]
    fn a_contour_with_one_corner_still_keeps_it() {
        // A teardrop: one line and one quadratic meeting at a sharp point.
        let mut shape = Shape::new();
        shape.move_to((4.0, 16.0));
        shape.quad_to((28.0, 0.0), (28.0, 16.0));
        shape.line_to((4.0, 16.0));
        shape.close();
        let field = generate(&shape, 32, 20, LIMIT);
        assert_eq!(field.suspect, 0);
        assert!(field.median(20, 12) > 0.0);
        assert!(field.median(2, 2) < 0.0);
    }

    #[test]
    fn cubics_become_close_quadratics() {
        let mut cubic = Shape::new();
        cubic.move_to((4.0, 20.0));
        cubic.cubic_to((4.0, 2.0), (28.0, 2.0), (28.0, 20.0));
        cubic.close();
        let field = generate(&cubic, 32, 24, LIMIT);
        assert_eq!(field.suspect, 0);
        // The cubic's top is at y = 6.5 at x = 16.
        let top = 20.0 - 0.75 * 18.0;
        let m = f64::from(field.median(16, 6));
        assert!((m - (6.5 - top)).abs() < 0.1, "{m}");
    }

    #[test]
    fn overlapping_contours_draw_the_outline_of_their_union() {
        // Two squares overlapping in x 8..14, y 4..12.
        let mut shape = Shape::new();
        square(&mut shape, 2.0, 2.0, 14.0, 14.0, true);
        square(&mut shape, 8.0, 4.0, 20.0, 12.0, true);
        let field = generate(&shape, 24, 16, LIMIT);
        assert_eq!(field.suspect, 0);
        // In the overlap the nearest outline is the corner at (14, 12), 4.3 texels away;
        // the squares' own edges at x = 8 and x = 14 lie inside the union and are dropped.
        let near = len(sub((11.5, 8.5), (14.0, 12.0)));
        let t = field.texels[(8 * 24 + 11) as usize];
        assert!((f64::from(t[3]) - near).abs() < 1e-3, "alpha {}", t[3]);
        // The median measures to the concave corner's extended edges, 2.5 texels away.
        assert!(f64::from(field.median(11, 8)) >= 2.5 - 1e-3);
        // A contour crossing itself: a bow tie of two triangles filled by the non-zero rule.
        let mut bow = Shape::new();
        bow.move_to((2.0, 2.0));
        bow.line_to((22.0, 14.0));
        bow.line_to((22.0, 2.0));
        bow.line_to((2.0, 14.0));
        bow.close();
        let field = generate(&bow, 24, 16, LIMIT);
        assert_eq!(field.suspect, 0);
        assert!(field.median(3, 8) > 0.0 && field.median(20, 8) > 0.0);
        assert!(field.median(12, 3) < 0.0 && field.median(12, 12) < 0.0);
    }

    #[test]
    fn the_same_shape_gives_the_same_bytes() {
        let mut shape = Shape::new();
        circle(&mut shape, (12.0, 12.0), 8.0);
        square(&mut shape, 9.0, 9.0, 15.0, 15.0, false);
        let a = generate(&shape, 24, 24, LIMIT).to_rgba8(8.0);
        let b = generate(&shape.clone(), 24, 24, LIMIT).to_rgba8(8.0);
        assert_eq!(a, b);
        assert_eq!(a.len(), 24 * 24 * 4);
    }
}
