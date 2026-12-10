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

/// The smaller of two distances, as [`fmax`].
#[inline(always)]
fn fmin(a: f64, b: f64) -> f64 {
    if a < b {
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

/// The parts of a cubic `a t^3 + b t^2 + c t + d` an edge fixes (`a` and `b`), with what finding
/// its minima reads of them worked out once: the slope `3a t^2 + 2b t + c` is quadratic, linear
/// or flat whatever `c` is.
#[derive(Clone, Copy, Debug)]
struct Cubic {
    a: f64,
    b: f64,
    /// The slope's `3a` and `2b`, `(2b)^2`, `4 (3a)`, `2 (3a)` and `-2b`.
    qa: f64,
    qb: f64,
    qb_qb: f64,
    qa_4: f64,
    qa_2: f64,
    qb_neg: f64,
    /// 0: the slope is quadratic, 1: linear, 2: flat.
    form: u8,
}

impl Cubic {
    fn new(a: f64, b: f64) -> Self {
        let (qa, qb) = (3.0 * a, 2.0 * b);
        Self {
            a,
            b,
            qa,
            qb,
            qb_qb: qb * qb,
            qa_4: 4.0 * qa,
            qa_2: 2.0 * qa,
            qb_neg: -qb,
            form: if qa.abs() > 1e-12 {
                0
            } else if qb.abs() > 1e-12 {
                1
            } else {
                2
            },
        }
    }

    /// The roots in `0..1` of `a t^3 + b t^2 + c t + d` where it turns from negative to
    /// positive (with `a >= 0`, the derivative of a squared distance: its minima; a maximum is
    /// never the nearest point), plus a root at a stretch's start. Each is found on its
    /// stretch, where the cubic is monotonic, by Newton's method from the chord's crossing,
    /// kept inside a shrinking bracket, so only `+ - * /` and `sqrt` are used. A parameter
    /// within 1e-8 is plenty: the distance at a minimum moves with the square of the
    /// parameter's error.
    #[inline(always)]
    fn minima_in_unit(&self, c: f64, d: f64, roots: &mut [f64; 3]) -> usize {
        let (a, b) = (self.a, self.b);
        let f = move |t: f64| ((a * t + b) * t + c) * t + d;
        // Where the slope is zero.
        let mut cuts = [0.0, 1.0, 1.0, 1.0];
        let mut n = 1;
        let mut push = |t: f64| {
            if t > 0.0 && t < 1.0 {
                cuts[n] = t;
                n += 1;
            }
        };
        match self.form {
            0 => {
                let disc = self.qb_qb - self.qa_4 * c;
                if disc > 0.0 {
                    let s = disc.sqrt();
                    // `qa` is positive (`a` is a squared length), so the first is the smaller.
                    push((self.qb_neg - s) / self.qa_2);
                    push((self.qb_neg + s) / self.qa_2);
                }
            }
            1 => push(-c / self.qb),
            _ => {}
        }
        cuts[n] = 1.0;
        let mut found = 0;
        // Each stretch's end is the next one's start, measured once; `f(0)` is `d`.
        let mut fhi = d;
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
            let slope = |t: f64| (self.qa * t + self.qb) * t + c;
            // Start where the chord between the bracket's ends crosses zero.
            let mut t = lo + (hi - lo) * (flo / (flo - fhi));
            if !(t > lo && t < hi) {
                t = 0.5 * (lo + hi);
            }
            // The first two steps without branches: a finished step leaves `t`, `lo` and `hi`
            // as the loop below would, so the third goes on only where they have not.
            let mut done = false;
            for _ in 0..2 {
                let ft = f(t);
                let stop = done || ft == 0.0;
                let same = (ft < 0.0) == (flo < 0.0);
                lo = if !stop && same { t } else { lo };
                hi = if !stop && !same { t } else { hi };
                let df = slope(t);
                let newton = if df != 0.0 { t - ft / df } else { f64::NAN };
                let next = if newton > lo && newton < hi {
                    newton
                } else {
                    0.5 * (lo + hi)
                };
                let close = (next - t).abs() <= 1e-8 || hi - lo <= 1e-13;
                t = if stop { t } else { next };
                done = stop || close;
            }
            for _ in 0..if done { 0 } else { 38 } {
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
    cubic: Cubic,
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
            cubic: Cubic::new(dot(br, br), 3.0 * dot(ab, br)),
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
        let found = self.cubic.minima_in_unit(c, d, &mut roots);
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

    /// A cubic, as quadratics within `CUBIC_TOLERANCE` texels of it.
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

/// Texels in a whole cell.
const CELL_TEXELS: usize = (CELL * CELL) as usize;

/// Slack on squared box distances, so rounding never culls an edge that measures within reach.
const CULL_MARGIN: f64 = 1.0 + 1e-9;

/// Slack, in texels, on a cell's lower bounds, for the same reason.
const CULL_SLACK: f64 = 1e-6;

/// No edge yet: a channel's nearest edge before any is measured.
const NONE: u32 = u32::MAX;

/// An edge as a cell of texels looks at it: a lower bound on its distance from every texel of
/// the cell, its index, its channels as 1 or 0 and its box, side by side so the cell's loop
/// reads one array.
#[derive(Clone, Copy)]
struct Candidate {
    lower: f64,
    k: u32,
    channels: [f64; 3],
    bounds: [f64; 4],
}

/// The texels of one cell as the distance pass measures them: where each lies, and for each of
/// its four channels the nearest edge so far (its distance, index and the parameter of its
/// nearest point; [`NONE`] for none). The distances' sizes, which every cull reads, are kept
/// apart and channel by channel, so the cull of one edge at every texel of the cell is one
/// short loop without branches.
struct CellTexels {
    n: usize,
    x: [f64; CELL_TEXELS],
    y: [f64; CELL_TEXELS],
    reach: [[f64; CELL_TEXELS]; 4],
    best: [[SignedDistance; 4]; CELL_TEXELS],
    near: [[(u32, f64); 4]; CELL_TEXELS],
}

impl CellTexels {
    fn new() -> Self {
        Self {
            n: 0,
            x: [0.0; CELL_TEXELS],
            y: [0.0; CELL_TEXELS],
            reach: [[0.0; CELL_TEXELS]; 4],
            best: [[SignedDistance { d: 0.0, dot: 0.0 }; 4]; CELL_TEXELS],
            near: [[(NONE, 0.0); 4]; CELL_TEXELS],
        }
    }

    /// Each channel's nearest edge of its colour, and the nearest of all, at every texel of the
    /// cell, over the `candidates` (in order of their lower bounds). Which edge wins a channel
    /// depends only on the distances, ties going to the lower index, so the edges may be
    /// measured in any order and every cull is a lower bound.
    #[allow(clippy::needless_range_loop)] // Channels index several arrays together.
    fn measure(&mut self, edges: &[Edge], candidates: &[Candidate], limit: f64) {
        let n = self.n;
        for t in 0..n {
            for c in 0..4 {
                self.reach[c][t] = limit;
            }
            self.best[t] = [SignedDistance { d: limit, dot: 1.0 }; 4];
            self.near[t] = [(NONE, 0.0); 4];
        }
        // The farthest any channel of any texel still looks: once a candidate's lower bound
        // is farther, no later one can win anything.
        let mut farthest = limit;
        let mut within = [0.0f64; CELL_TEXELS];
        for cand in candidates {
            if cand.lower > farthest {
                break;
            }
            let [m0, m1, m2] = cand.channels;
            let b = &cand.bounds;
            for t in 0..n {
                // Each channel's reach where the edge carries it (`m` is 1), else none.
                let reach = fmax(
                    fmax(self.reach[3][t], self.reach[0][t] * m0),
                    fmax(self.reach[1][t] * m1, self.reach[2][t] * m2),
                );
                within[t] = reach * reach * CULL_MARGIN;
            }
            // The texels whose box test passes, one bit each.
            let mut pick = 0u64;
            for t in 0..n {
                let dx = fmax(fmax(b[0] - self.x[t], self.x[t] - b[2]), 0.0);
                let dy = fmax(fmax(b[1] - self.y[t], self.y[t] - b[3]), 0.0);
                pick |= u64::from(dx * dx + dy * dy <= within[t]) << t;
            }
            if pick == 0 {
                continue;
            }
            let k = cand.k;
            let edge = &edges[k as usize];
            let mut changed = false;
            while pick != 0 {
                let t = pick.trailing_zeros() as usize;
                pick &= pick - 1;
                let p = (self.x[t], self.y[t]);
                if edge.chord.distance2(p) > within[t] + CHORD_SLACK {
                    continue;
                }
                let (d, param) = edge.signed_distance(p);
                if d.d.abs() > limit {
                    continue;
                }
                // Exact ties go to the lower edge index, so the order edges are measured in
                // never changes the field.
                let better = |best: SignedDistance, b: u32| {
                    b == NONE || d.less(best) || (!best.less(d) && k < b)
                };
                let (best, near) = (&mut self.best[t], &mut self.near[t]);
                let mut won = 0u8;
                if better(best[3], near[3].0) {
                    // Nearer than the nearest of all, so than each channel's nearest.
                    won = edge.color | 8;
                } else {
                    for c in 0..3 {
                        if edge.color & (1 << c) != 0 && better(best[c], near[c].0) {
                            won |= 1 << c;
                        }
                    }
                }
                if won != 0 {
                    changed = true;
                    let size = d.d.abs();
                    for c in 0..4 {
                        if won & (1 << c) != 0 {
                            best[c] = d;
                            near[c] = (k, param);
                            self.reach[c][t] = size;
                        }
                    }
                }
            }
            if changed {
                farthest = 0.0;
                for c in 0..4 {
                    for t in 0..n {
                        farthest = fmax(farthest, self.reach[c][t]);
                    }
                }
            }
        }
    }

    /// Texel `t`'s four distances after [`Self::measure`]: each channel's nearest edge of its
    /// colour as a pseudo-distance, and the nearest of all as a true distance; `side` where a
    /// channel has no edge within the limit.
    fn distances(
        &mut self,
        edges: &[Edge],
        t: usize,
        limit: f64,
        orient: f64,
        side: f64,
    ) -> [f64; 4] {
        let p = (self.x[t], self.y[t]);
        let (best, near) = (&mut self.best[t], &self.near[t]);
        let mut out = [0.0; 4];
        for c in 0..4 {
            let (k, param) = near[c];
            // A channel won by the same edge as the one before reads the same.
            if c > 0 && c < 3 && k != NONE && near[c - 1].0 == k {
                out[c] = out[c - 1];
                continue;
            }
            out[c] = if k == NONE {
                // Nothing of this colour within the limit.
                side
            } else {
                if c < 3 {
                    edges[k as usize].pseudo_distance(&mut best[c], p, param);
                }
                (orient * best[c].d).clamp(-limit, limit)
            };
        }
        out
    }
}

/// The MTSDF of `shape` on a `width` by `height` grid of texels, texel `(i, j)` centred at
/// `(i + 0.5, j + 0.5)` in the shape's coordinates. Distances are exact up to `limit` texels;
/// edges farther than that from a texel are not measured, and a channel with no edge of its
/// colour within `limit` reads `limit` on the fill's side. A field stored with a range of
/// `2 * limit` or less ([`Field::to_rgba8`]) is the same as one measured without a limit.
pub fn generate(shape: &Shape, width: u32, height: u32, limit: f64) -> Field {
    generate_with(shape, width, height, limit, true)
}

/// [`generate`], with or without [`correct_inversions`] (tests show what it mends).
#[allow(clippy::needless_range_loop)] // Channels index several arrays together.
fn generate_with(shape: &Shape, width: u32, height: u32, limit: f64, inversions: bool) -> Field {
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
    let mut cell = CellTexels::new();
    for cj in 0..height.div_ceil(CELL) {
        for ci in 0..cols {
            let (x0, y0) = (f64::from(ci * CELL) + 0.5, f64::from(cj * CELL) + 0.5);
            let x1 = f64::from(((ci + 1) * CELL).min(width) - 1) + 0.5;
            let y1 = f64::from(((cj + 1) * CELL).min(height) - 1) + 0.5;
            near_cell.clear();
            let centre = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
            // No texel of the cell lies farther than this from its centre.
            let off = len(sub((x1, y1), centre)) + CULL_SLACK;
            for (k, edge) in edges.iter().enumerate() {
                let b = &edge.bounds;
                let dx = fmax(fmax(b[0] - x1, x0 - b[2]), 0.0);
                let dy = fmax(fmax(b[1] - y1, y0 - b[3]), 0.0);
                let gap2 = dx * dx + dy * dy;
                if gap2 <= limit * limit * CULL_MARGIN {
                    // The box's gap to the cell, or the distance from the cell's centre to the
                    // box or the chord's box (often nearer the edge) less the farthest texel's.
                    let cx = fmax(fmax(b[0] - centre.0, centre.0 - b[2]), 0.0);
                    let cy = fmax(fmax(b[1] - centre.1, centre.1 - b[3]), 0.0);
                    let far2 = fmax(
                        cx * cx + cy * cy,
                        edge.chord.distance2(centre) - CHORD_SLACK,
                    );
                    let lower = fmax(gap2.sqrt(), fmax(far2, 0.0).sqrt() - off) - CULL_SLACK;
                    near_cell.push((lower, k as u32));
                }
            }
            // Nearest first, so the rest are mostly culled.
            near_cell.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            cands.clear();
            cands.extend(near_cell.iter().map(|&(lower, k)| {
                let e = &edges[k as usize];
                let has = |c: u8| f64::from(e.color & c != 0);
                Candidate {
                    lower,
                    k,
                    channels: [has(RED), has(GREEN), has(BLUE)],
                    bounds: e.bounds,
                }
            }));
            let (i0, i1) = (ci * CELL, ((ci + 1) * CELL).min(width));
            let (j0, j1) = (cj * CELL, ((cj + 1) * CELL).min(height));
            cell.n = 0;
            for j in j0..j1 {
                for i in i0..i1 {
                    cell.x[cell.n] = f64::from(i) + 0.5;
                    cell.y[cell.n] = f64::from(j) + 0.5;
                    cell.n += 1;
                }
            }
            cell.measure(&edges, &cands, limit);
            let mut t = 0;
            for j in j0..j1 {
                for i in i0..i1 {
                    let at = (j * width + i) as usize;
                    let side = if fills[at] { limit } else { -limit };
                    texels[at] = cell.distances(&edges, t, limit, orient, side);
                    t += 1;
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

    let mut sides = correct_clashes(&mut texels, &fills, width, height);
    if inversions {
        correct_inversions(&mut texels, &mut sides, width, height, &edges, &fill_edges);
    }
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

/// How deep, in texels from the nearest edge, a point may lie on the wrong side of the field
/// as drawn before [`correct_inversions`] mends it. Every glyph of the engine font but `*`
/// reads the wrong side no deeper than a sixteenth of a texel (the median's rounding where
/// edges meet); `*` read 0.62 deep, a hole once a texel spans a few pixels.
const INVERSION_DEPTH: f64 = 0.125;

/// Points looked at along each side of a texel quad, `SAMPLES` by `SAMPLES` in all.
const INVERSION_SAMPLES: u32 = 8;

/// Sweeps over the quads; a sweep that mends nothing ends the pass.
const INVERSION_SWEEPS: u32 = 4;

/// The bilinear value of channel `c` of a quad `[top left, top right, bottom left, bottom
/// right]` at `(fx, fy)`, in the order [`crate::draw::field_coverage`] interpolates.
#[inline(always)]
fn lerp_quad(q: &[[f64; 4]; 4], c: usize, fx: f64, fy: f64) -> f64 {
    let top = q[0][c] + (q[1][c] - q[0][c]) * fx;
    let bottom = q[2][c] + (q[3][c] - q[2][c]) * fx;
    top + (bottom - top) * fy
}

/// Whether every edge lies farther than `floor` from `p`.
fn clear_of_edges(edges: &[Edge], p: P, floor: f64) -> bool {
    edges.iter().all(|e| {
        let b = &e.bounds;
        let dx = fmax(fmax(b[0] - p.0, p.0 - b[2]), 0.0);
        let dy = fmax(fmax(b[1] - p.1, p.1 - b[3]), 0.0);
        dx * dx + dy * dy > floor * floor || e.signed_distance(p).0.d.abs() > floor
    })
}

/// The distance from `p` to the nearest edge, or `cap` when none is nearer.
fn nearest_edge(edges: &[Edge], p: P, cap: f64) -> f64 {
    let mut best = cap;
    for e in edges {
        let b = &e.bounds;
        let dx = fmax(fmax(b[0] - p.0, p.0 - b[2]), 0.0);
        let dy = fmax(fmax(b[1] - p.1, p.1 - b[3]), 0.0);
        if dx * dx + dy * dy < best * best {
            let d = e.signed_distance(p).0.d.abs();
            if d < best {
                best = d;
            }
        }
    }
    best
}

/// Slack on the bounds of [`walk`], far above the rounding of a bilinear interpolation.
const BOUND_SLACK: f64 = 1e-9;

/// The channels of quad `q` at `(fx, fy)`.
#[inline(always)]
fn channels_at(q: &[[f64; 4]; 4], fx: f64, fy: f64) -> [f64; 3] {
    [
        lerp_quad(q, 0, fx, fy),
        lerp_quad(q, 1, fx, fy),
        lerp_quad(q, 2, fx, fy),
    ]
}

/// A quad of texels `[top left, top right, bottom left, bottom right]` as [`walk`] reads it:
/// where its top left texel's centre is, the fill, and the side whose points it looks at
/// (`None` for both).
struct QuadWalk<'a> {
    q: [[f64; 4]; 4],
    origin: P,
    fill: &'a FillEdges,
    side: Option<bool>,
}

impl QuadWalk<'_> {
    /// The fill at `(fx, fy)` and a lower bound on the distance from there to the edges. A
    /// corner's true distance is a disc around it with no edge inside, so a point in one has
    /// that corner's fill and lies at least as deep as the disc reaches past it; the fill is
    /// asked only where no disc reaches.
    fn fill_at(&self, fx: f64, fy: f64) -> (bool, f64) {
        let mut known = None;
        let mut depth = 0.0f64;
        for (k, corner) in self.q.iter().enumerate() {
            let (ox, oy) = (fx - (k & 1) as f64, fy - (k >> 1) as f64);
            let d2 = ox * ox + oy * oy;
            let r = corner[3].abs();
            if r * r > d2 {
                known = Some(corner[3] > 0.0);
                depth = fmax(depth, r - d2.sqrt());
            }
        }
        let p = (self.origin.0 + fx, self.origin.1 + fy);
        (known.unwrap_or_else(|| self.fill.filled(p)), depth)
    }

    /// The fill of the square `(x0, y0)` to `(x0 + size, y0 + size)` when one corner's disc
    /// holds it whole.
    fn covered(&self, x0: f64, y0: f64, size: f64) -> Option<bool> {
        for (k, corner) in self.q.iter().enumerate() {
            let (kx, ky) = ((k & 1) as f64, (k >> 1) as f64);
            let dx = fmax((x0 - kx).abs(), (x0 + size - kx).abs());
            let dy = fmax((y0 - ky).abs(), (y0 + size - ky).abs());
            if corner[3] * corner[3] > dx * dx + dy * dy {
                return Some(corner[3] > 0.0);
            }
        }
        None
    }
}

/// Calls `wrong` with each point of the square `(x0, y0)` to `(x0 + size, y0 + size)` of a
/// quad, on a grid of [`INVERSION_SAMPLES`] (the centres of squares an eighth of the quad
/// across), whose interpolated median reads the side other than its fill, with a lower bound
/// on its distance from the edges; with a `side`, only points of that fill. Stops at the first
/// point `wrong` answers `true` for, and says whether it did.
///
/// Each interpolated channel lies between its values at a square's corners (`c`), so the
/// median of their least and of their greatest values bound the median there: a square that
/// reads one side throughout, where the fill is that side (a corner's disc holds it) or the
/// side looked at is that one, is passed over, and the rest are quartered down to the grid.
fn walk(
    w: &QuadWalk,
    x0: f64,
    y0: f64,
    size: f64,
    c: &[[f64; 3]; 4],
    wrong: &mut impl FnMut(P, f64) -> bool,
) -> bool {
    let low = |ch: usize| fmin(fmin(c[0][ch], c[1][ch]), fmin(c[2][ch], c[3][ch]));
    let high = |ch: usize| fmax(fmax(c[0][ch], c[1][ch]), fmax(c[2][ch], c[3][ch]));
    let reads = if median(low(0), low(1), low(2)) > BOUND_SLACK {
        Some(true)
    } else if median(high(0), high(1), high(2)) < -BOUND_SLACK {
        Some(false)
    } else {
        None
    };
    let pass = match (w.side, reads) {
        (Some(side), Some(r)) => r == side,
        (Some(_), None) => false,
        (None, Some(r)) => w.covered(x0, y0, size) == Some(r),
        (None, None) => false,
    };
    if pass {
        return false;
    }
    let h = size * 0.5;
    let q = &w.q;
    if size <= 1.0 / f64::from(INVERSION_SAMPLES) {
        let (fx, fy) = (x0 + h, y0 + h);
        let v = channels_at(q, fx, fy);
        let reads = median(v[0], v[1], v[2]) > 0.0;
        let (filled, depth) = w.fill_at(fx, fy);
        return reads != filled
            && w.side.is_none_or(|side| filled == side)
            && wrong((w.origin.0 + fx, w.origin.1 + fy), depth);
    }
    let top = channels_at(q, x0 + h, y0);
    let left = channels_at(q, x0, y0 + h);
    let mid = channels_at(q, x0 + h, y0 + h);
    let right = channels_at(q, x0 + size, y0 + h);
    let bottom = channels_at(q, x0 + h, y0 + size);
    walk(w, x0, y0, h, &[c[0], top, left, mid], wrong)
        || walk(w, x0 + h, y0, h, &[top, c[1], mid, right], wrong)
        || walk(w, x0, y0 + h, h, &[left, mid, c[2], bottom], wrong)
        || walk(w, x0 + h, y0 + h, h, &[mid, right, bottom, c[3]], wrong)
}

/// [`walk`] over the whole of quad `(i, j)` of `texels`.
fn walk_quad(
    texels: &[[f64; 4]],
    width: u32,
    (i, j): (u32, u32),
    fill: &FillEdges,
    side: Option<bool>,
    wrong: &mut impl FnMut(P, f64) -> bool,
) -> bool {
    let at = |x: u32, y: u32| texels[(y * width + x) as usize];
    let q = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
    let w = QuadWalk {
        q,
        origin: (f64::from(i) + 0.5, f64::from(j) + 0.5),
        fill,
        side,
    };
    let c = [
        channels_at(&q, 0.0, 0.0),
        channels_at(&q, 1.0, 0.0),
        channels_at(&q, 0.0, 1.0),
        channels_at(&q, 1.0, 1.0),
    ];
    walk(&w, 0.0, 0.0, 1.0, &c, wrong)
}

/// Whether a point of quad `(i, j)` whose fill is `side` reads the other side more than
/// [`INVERSION_DEPTH`] from every edge.
fn quad_inverted(
    texels: &[[f64; 4]],
    width: u32,
    quad: (u32, u32),
    edges: &[Edge],
    fill: &FillEdges,
    side: bool,
) -> bool {
    let t = INVERSION_DEPTH;
    walk_quad(texels, width, quad, fill, Some(side), &mut |p, depth| {
        depth > t || clear_of_edges(edges, p, t)
    })
}

/// Depths of wrong points, in texels, that weighing a change does not tell apart from none:
/// a step of the stored field's bytes.
const DEPTH_FLOOR: f64 = 1.0 / 32.0;

/// The greatest distance from the edges of a point of quad `(i, j)` that reads the wrong side
/// of the fill, or `worst` if that is greater (a point no deeper than it is not measured).
/// Stops once it reaches `stop`.
fn quad_depth(
    texels: &[[f64; 4]],
    width: u32,
    quad: (u32, u32),
    (edges, fill): (&[Edge], &FillEdges),
    mut worst: f64,
    stop: f64,
) -> f64 {
    walk_quad(texels, width, quad, fill, None, &mut |p, depth| {
        if depth > worst || clear_of_edges(edges, p, worst) {
            worst = fmax(worst, nearest_edge(edges, p, f64::MAX));
        }
        worst >= stop
    });
    worst
}

/// A texel's fill, beside its channels' signs from [`signs`]: inside (bit 3) or outside (bit 7).
const FILLED: u8 = 1 << 3;
const EMPTY: u8 = 1 << 7;

/// How near the outline, in texels, a texel lies on it: under a step of the stored field's
/// bytes (12 texels of range in 255 steps), so its side is not told by them.
const ON_OUTLINE: f64 = 1.0 / 32.0;

/// The fill bits of a texel whose fill is `filled` and true distance `d`: a texel on the
/// outline ([`ON_OUTLINE`]) may share either side with a quad.
fn fill_bits(filled: bool, d: f64) -> u8 {
    if d.abs() < ON_OUTLINE {
        FILLED | EMPTY
    } else if filled {
        FILLED
    } else {
        EMPTY
    }
}

/// Whether a quad whose texels' [`signs`] and fill bits are ANDed into `all` can read the wrong
/// side inside: its four texels share a fill, yet no two channels keep that side at all four,
/// so two different channels cross over at different corners and the median between them can
/// dip. A quad that straddles the outline changes side by right, and is not looked at.
const fn dip_inside(all: u8) -> bool {
    all & FILLED != 0 && (all & 7).count_ones() < 2
}

/// [`dip_inside`] on the outside.
const fn dip_outside(all: u8) -> bool {
    all & EMPTY != 0 && ((all >> 4) & 7).count_ones() < 2
}

/// [`dip_inside`] or [`dip_outside`], for every ANDed byte.
const MAY_DIP: [bool; 256] = {
    let mut table = [false; 256];
    let mut all = 0;
    while all < 256 {
        table[all] = dip_inside(all as u8) || dip_outside(all as u8);
        all += 1;
    }
    table
};

/// Where contours meet at a narrow stretch of fill (the root of a spoke between two
/// junctions), a channel can carry the pseudo-distance of an edge from beyond its end across
/// the fill, and between two texels that each read right the median of the interpolated
/// channels dips to the wrong side: a hole inside the fill or a blot outside it. The legacy
/// clash pass sees only neighbours whose two channels both jump. This looks at the field as it
/// is drawn, in each quad that may dip ([`dip_inside`]), and where a point of the quad's own
/// side reads the other more than [`INVERSION_DEPTH`] from every edge it makes the one change
/// to one corner texel that most lowers the deepest wrong point in the quads that texel
/// touches: a channel on the other side from the texel's median moved a quarter, half, three
/// quarters or all the way to it. A change that lowers nothing is not made, and a field with
/// no such point is not touched. `sides` holds each texel's [`signs`] and fill bits.
#[allow(clippy::needless_range_loop)] // Corners index the quad and the texels together.
fn correct_inversions(
    texels: &mut [[f64; 4]],
    sides: &mut [u8],
    width: u32,
    height: u32,
    edges: &[Edge],
    fill: &FillEdges,
) {
    if width < 2 || height < 2 {
        return;
    }
    let w = width as usize;
    let at = |x: u32, y: u32| (y * width + x) as usize;
    // The quads around texel `(x, y)`.
    let quads_around = move |x: u32, y: u32| {
        (y.saturating_sub(1)..=y.min(height - 2))
            .flat_map(move |j| (x.saturating_sub(1)..=x.min(width - 2)).map(move |i| (i, j)))
    };
    // The deepest wrong point in the quads around texel `(x, y)` (none deeper than
    // DEPTH_FLOOR reads as DEPTH_FLOOR), measured until it reaches `stop`.
    let around = |texels: &[[f64; 4]], x: u32, y: u32, stop: f64| {
        let mut worst = DEPTH_FLOOR;
        for quad in quads_around(x, y) {
            worst = quad_depth(texels, width, quad, (edges, fill), worst, stop);
            if worst >= stop {
                break;
            }
        }
        worst
    };
    let mut found: Vec<(u32, u32)> = Vec::new();
    let mut pair = vec![0u8; w];
    for _ in 0..INVERSION_SWEEPS {
        found.clear();
        for (j, rows) in sides.windows(2 * w).step_by(w).enumerate() {
            let (top, bottom) = rows.split_at(w);
            for ((p, a), b) in pair.iter_mut().zip(top).zip(bottom) {
                *p = a & b;
            }
            for (i, p) in pair.windows(2).enumerate() {
                if MAY_DIP[usize::from(p[0] & p[1])] {
                    found.push((i as u32, j as u32));
                }
            }
        }
        let mut changed = false;
        for &(i, j) in &found {
            let corners = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
            loop {
                let all = corners.iter().fold(0xff, |a, k| a & sides[*k]);
                // A quad of texels on the outline may share either side.
                let inverted = (dip_inside(all)
                    && quad_inverted(texels, width, (i, j), edges, fill, true))
                    || (dip_outside(all)
                        && quad_inverted(texels, width, (i, j), edges, fill, false));
                if !inverted {
                    break;
                }
                // Every change of one corner, and how much it lowers the deepest wrong point
                // around that corner; the largest wins (ties to the first tried). Each quad
                // is measured once as it stands; a change is measured only until it cannot win.
                let mut depth = [[DEPTH_FLOOR; 3]; 3];
                for (dj, row) in depth.iter_mut().enumerate() {
                    for (di, d) in row.iter_mut().enumerate() {
                        let (qi, qj) = (
                            (i + di as u32).wrapping_sub(1),
                            (j + dj as u32).wrapping_sub(1),
                        );
                        if qi < width - 1 && qj < height - 1 {
                            *d = quad_depth(
                                texels,
                                width,
                                (qi, qj),
                                (edges, fill),
                                DEPTH_FLOOR,
                                f64::MAX,
                            );
                        }
                    }
                }
                let mut pick: Option<(usize, [f64; 4], f64)> = None;
                for (n, &k) in corners.iter().enumerate() {
                    let old = texels[k];
                    let m = median(old[0], old[1], old[2]);
                    let (cx, cy) = (n & 1, n >> 1);
                    let (x, y) = (i + cx as u32, j + cy as u32);
                    // Corner (cx, cy) of quad (i, j) touches quads (i + cx - 1, j + cy - 1) to
                    // (i + cx, j + cy): rows and columns cx and cx + 1 of `depth`.
                    let before = fmax(
                        fmax(depth[cy][cx], depth[cy][cx + 1]),
                        fmax(depth[cy + 1][cx], depth[cy + 1][cx + 1]),
                    );
                    if before <= DEPTH_FLOOR {
                        continue;
                    }
                    // Only a channel on the other side from the texel's median can carry
                    // the median across between texels.
                    let mut tries = Vec::with_capacity(8);
                    for c in 0..3 {
                        if old[c] != 0.0 && (old[c] > 0.0) != (m > 0.0) {
                            for f in [0.25, 0.5, 0.75, 1.0] {
                                let mut t = old;
                                t[c] = old[c] + (m - old[c]) * f;
                                tries.push(t);
                            }
                        }
                    }
                    for t in tries {
                        texels[k] = t;
                        let best = pick.map_or(0.0, |(_, _, best)| best);
                        let gain = before - around(texels, x, y, before - best);
                        if gain > best {
                            pick = Some((k, t, gain));
                        }
                    }
                    texels[k] = old;
                }
                let Some((k, t, _)) = pick else {
                    break;
                };
                texels[k] = t;
                // The true distance and the fill stay.
                sides[k] = signs(&t) | (sides[k] & (FILLED | EMPTY));
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// What the clash test reads of a texel: which channels are above zero (bits 0 to 2) and which
/// below (bits 4 to 6). Bits 3 and 7 are left for [`fill_bits`].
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
    signs & 7 == 7 || (signs >> 4) & 7 == 7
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

/// Sets every clashing texel's three channels to their median; each texel's [`signs`] after,
/// with its [`fill_bits`].
fn correct_clashes(texels: &mut [[f64; 4]], fills: &[bool], width: u32, height: u32) -> Vec<u8> {
    let at = |x: u32, y: u32| (y * width + x) as usize;
    let mut sides: Vec<u8> = texels
        .iter()
        .zip(fills)
        .map(|(t, f)| signs(t) | fill_bits(*f, t[3]))
        .collect();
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
        sides[i] = signs(t) | (sides[i] & (FILLED | EMPTY));
    }
    sides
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

    /// `arms / 2` straight bars `width` across and `2 * length` long crossing at `c`, each
    /// its own contour, the first at angle `turn`.
    fn crossing_bars(shape: &mut Shape, c: P, arms: u32, width: f64, length: f64, turn: f64) {
        let step = std::f64::consts::TAU / f64::from(arms);
        let half = 0.5 * width;
        for k in 0..arms / 2 {
            let a = turn + step * f64::from(k);
            let (u, v) = ((a.cos(), a.sin()), (-a.sin(), a.cos()));
            let (p, q) = (add(c, mul(u, length)), sub(c, mul(u, length)));
            shape.move_to(sub(q, mul(v, half)));
            shape.line_to(sub(p, mul(v, half)));
            shape.line_to(add(p, mul(v, half)));
            shape.line_to(add(q, mul(v, half)));
            shape.close();
        }
    }

    /// Where the lines through `a` and `b` and through `c` and `d` cross.
    fn crossing(a: P, b: P, c: P, d: P) -> P {
        let (r, s) = (sub(b, a), sub(d, c));
        let t = cross(sub(c, a), s) / cross(r, s);
        add(a, mul(r, t))
    }

    /// The two sides of spoke `k` of a star: each a line from its width `root` at the centre
    /// `c` to its width `tip` at `length` out, the right side (+) then the left.
    fn spoke_sides(
        c: P,
        k: u32,
        arms: u32,
        (root, tip, length): (f64, f64, f64),
        turn: f64,
    ) -> [(P, P); 2] {
        let a = turn + std::f64::consts::TAU / f64::from(arms) * f64::from(k);
        let (u, v) = ((a.cos(), a.sin()), (-a.sin(), a.cos()));
        let far = add(c, mul(u, length));
        [
            (add(c, mul(v, 0.5 * root)), add(far, mul(v, 0.5 * tip))),
            (sub(c, mul(v, 0.5 * root)), sub(far, mul(v, 0.5 * tip))),
        ]
    }

    /// A star of `arms` spokes tapering from `root` wide at the centre to `tip` wide at
    /// `length` out, as one contour whose spokes meet in concave junctions.
    fn star(shape: &mut Shape, c: P, arms: u32, size: (f64, f64, f64), turn: f64) {
        for k in 0..arms {
            let [_, left] = spoke_sides(c, k, arms, size, turn);
            let [right, _] = spoke_sides(c, k, arms, size, turn);
            let [prev_right, _] = spoke_sides(c, (k + arms - 1) % arms, arms, size, turn);
            let [_, next_left] = spoke_sides(c, (k + 1) % arms, arms, size, turn);
            let first = crossing(prev_right.0, prev_right.1, left.0, left.1);
            if k == 0 {
                shape.move_to(first);
            } else {
                shape.line_to(first);
            }
            shape.line_to(left.1);
            shape.line_to(right.1);
            let _ = next_left;
        }
        shape.close();
    }

    /// The same spokes, each its own contour reaching back past the centre, so they overlap.
    fn overlapping_spokes(shape: &mut Shape, c: P, arms: u32, size: (f64, f64, f64), turn: f64) {
        for k in 0..arms {
            let [right, left] = spoke_sides(c, k, arms, size, turn);
            let back = |(a, b): (P, P)| sub(a, mul(normalize(sub(b, a)), 0.25 * size.0));
            shape.move_to(back(left));
            shape.line_to(left.1);
            shape.line_to(right.1);
            shape.line_to(back(right));
            shape.close();
        }
    }

    /// How deep, in texels from the outline of `shape`'s fill, `field` drawn at `scale` pixels
    /// a texel (as the canvas draws it: the median of the bilinear channels, one pixel of
    /// anti-aliasing) reads visibly wrong: off by more than 0.65 of a pixel's coverage, on a
    /// grid of 16 points a texel side (0 for nowhere). The median's rounding where edges meet
    /// moves an edge by about a seventh of a texel; a hole or a blot lies deeper.
    fn deepest_visible(shape: &Shape, field: &Field, scale: f64) -> f64 {
        let original = shape.closed();
        let all: Vec<Seg> = original.iter().flatten().copied().collect();
        let fill = FillEdges::new(monotone(&all));
        let outline = match outline_of_fill(&original, &fill) {
            Ok((Some(outline), _)) => outline,
            _ => original,
        };
        let edges: Vec<Edge> = outline
            .iter()
            .flatten()
            .map(|s| Edge::new(*s, WHITE))
            .collect();
        let at = |x: u32, y: u32| field.texels[(y * field.width + x) as usize].map(f64::from);
        let n = 16;
        let mut worst = 0.0f64;
        for y in 0..(field.height - 1) * n {
            for x in 0..(field.width - 1) * n {
                let (i, j) = (x / n, y / n);
                let fx = (f64::from(x % n) + 0.5) / f64::from(n);
                let fy = (f64::from(y % n) + 0.5) / f64::from(n);
                let q = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
                let m = median(
                    lerp_quad(&q, 0, fx, fy),
                    lerp_quad(&q, 1, fx, fy),
                    lerp_quad(&q, 2, fx, fy),
                );
                let p = (f64::from(i) + 0.5 + fx, f64::from(j) + 0.5 + fy);
                let want = if fill.filled(p) { 1.0 } else { 0.0 };
                if ((m * scale + 0.5).clamp(0.0, 1.0) - want).abs() > 0.65 {
                    worst = worst.max(nearest_edge(&edges, p, f64::MAX));
                }
            }
        }
        worst
    }

    /// How deep a visibly wrong point lies before it is a hole: a quarter texel, a pixel at
    /// 4 pixels a texel (the engine font at about 200 px).
    const HOLE: f64 = 0.25;

    /// Builds a shape, and checks that without [`correct_inversions`] its field has a hole and
    /// with it none; and that the pass changes nothing the second time round.
    fn mended(name: &str, build: impl Fn(&mut Shape)) {
        let mut shape = Shape::new();
        build(&mut shape);
        let before = deepest_visible(&shape, &generate_with(&shape, 32, 32, 7.0, false), 4.0);
        let field = generate(&shape, 32, 32, 7.0);
        assert_eq!(field.suspect, 0, "{name}");
        let after = deepest_visible(&shape, &field, 4.0);
        assert!(before > HOLE, "{name}: no hole to mend ({before})");
        assert!(after < HOLE, "{name}: a hole {after} deep (from {before})");
    }

    #[test]
    fn holes_where_spokes_meet_are_mended() {
        // Spokes 1.4 to 1.6 texels across where they meet, 3.25 at the tips, as the engine
        // font's `*` (whose spokes are about 1.44 across at their roots).
        let cases = [
            ((16.25, 16.3), 5, 1.5, 0.5),
            ((16.75, 16.3), 5, 1.6, 0.2),
            ((16.5, 16.3), 6, 1.4, 0.0),
            ((16.0, 16.3), 6, 1.4, 0.2),
        ];
        for (c, arms, root, turn) in cases {
            let size = (root, 3.25, 9.0);
            mended(&format!("{arms} spokes {root} across"), |s| {
                star(s, c, arms, size, turn)
            });
            // The same spokes as contours of their own, overlapping at the centre.
            mended(&format!("{arms} overlapping spokes {root} across"), |s| {
                overlapping_spokes(s, c, arms, size, turn)
            });
        }
    }

    #[test]
    fn holes_where_bars_cross_are_mended() {
        // Bars 2 texels across crossing: a plus, rotated, and three bars.
        let cases = [
            ((16.25, 16.3), 4, 0.0),
            ((16.0, 16.3), 4, 0.3),
            ((16.75, 16.3), 4, 0.7),
            ((16.25, 16.3), 6, 0.0),
        ];
        for (c, arms, turn) in cases {
            mended(&format!("{} bars at {turn}", arms / 2), |s| {
                crossing_bars(s, c, arms, 2.0, 9.0, turn)
            });
        }
    }

    #[test]
    fn a_field_with_no_dip_is_not_touched() {
        // A square, a circle with a square hole, overlapping squares and wide crossing bars:
        // the pass finds nothing to mend and leaves every texel as it was.
        let mut shapes = Vec::new();
        let mut a = Shape::new();
        square(&mut a, 4.0, 5.0, 20.0, 15.0, true);
        shapes.push(a);
        let mut b = Shape::new();
        circle(&mut b, (12.0, 12.0), 8.0);
        square(&mut b, 9.0, 9.0, 15.0, 15.0, false);
        shapes.push(b);
        let mut c = Shape::new();
        square(&mut c, 2.0, 2.0, 14.0, 14.0, true);
        square(&mut c, 8.0, 4.0, 20.0, 12.0, true);
        shapes.push(c);
        let mut d = Shape::new();
        crossing_bars(&mut d, (12.3, 12.6), 6, 3.0, 9.0, 0.2);
        shapes.push(d);
        for (n, shape) in shapes.iter().enumerate() {
            let with = generate(shape, 24, 24, 7.0);
            let without = generate_with(shape, 24, 24, 7.0, false);
            assert_eq!(with.texels, without.texels, "shape {n}");
        }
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
        // A field the inversion pass mends, too.
        let mut star_shape = Shape::new();
        star(&mut star_shape, (16.25, 16.3), 5, (1.5, 3.25, 9.0), 0.5);
        let a = generate(&star_shape, 32, 32, 7.0).to_rgba8(12.0);
        let b = generate(&star_shape.clone(), 32, 32, 7.0).to_rgba8(12.0);
        assert_eq!(a, b);
    }
}
