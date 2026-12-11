//! PHYS-32's bars (R31(c) of `reviews/phys25-prb-measurement-plan-review.md`, as amended by
//! `reviews/phys32-pr480-review.md`, H5 to H8): the precise mode against an independent
//! reference in double-double arithmetic, with the gap's gradient in closed form.
//!
//! **The reference** calls nothing in `local_frame`. It takes the `f32` inputs exactly, builds
//! its own rotation matrices from the normalised quaternions, and moves the capsule's segment
//! into the part's own axes (a compound child's own axes). There the part is its points, and
//! the closest pair between the segment and their hull is one of a finite set of candidates:
//! a segment end against a point, against a pair of points (the line through them) or against
//! a triple (the plane through them), or the segment against a point or a pair. Every
//! candidate whose parameters lie inside its features is a real pair of points, so the least
//! of them is the true core distance, and its difference vector's unit is the gap's gradient
//! (the segment–polytope closest pair always has a segment end or a pair of edges in it, and
//! every face of a hull is a union of triangles of its points). The candidates are screened in
//! `f64` and the near ones evaluated in double-double, whose relative rounding is about 1e-32:
//! with coordinates up to a few km, its error is under 1e-24 m in distance and under 1e-23 in
//! the normal, printed per class as the error budget. It shares no algorithm with `precise.rs`
//! (no GJK, no Voronoi-region walk).
//!
//! **Cross-checks of the reference:** dense sampling of the segment and every triple of the
//! part's points with local refinement (`brute`), and the central difference of its own `f64`
//! distance at offset 0.
//!
//! **The bars**, per query: |n − n*| ≤ `normal_err` plus the reference's error, and d_lo ≤
//! d_ref plus the reference's error, with the smallest margins printed; the computed L against a
//! double-double L along the same direction (the pad's own proof check, H8) and the common
//! shift against its bound, each needing half its bound; tightness.
//!
//! `phys32_bars` runs 10⁵ queries per class and the loose runs (H6) at 10⁴, and is `#[ignore]`d
//! as a measurement (run it with `--release -- --ignored --nocapture`). `phys32_bars_quick`
//! runs the same code on a few hundred queries per class in the suite.

use super::precise::{self, Feature, Stop, Tuning};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::shape::{
    Ball, Capsule, Compound, ConvexPolyhedron, Cuboid, HeightField, RoundConvexPolyhedron,
    RoundCuboid, Shape, SharedShape, TriMesh,
};
use rapier3d::parry::utils::Array2;
use std::ops::{Add, Div, Mul, Neg, Sub};

type P = [f64; 3];

// ---------------------------------------------------------------------------------------------
// Double-double arithmetic (Dekker, Knuth): a value is hi + lo with |lo| ≤ ulp(hi)/2. No fused
// multiply-add: products are split by Dekker's constant.

#[derive(Clone, Copy, Debug)]
struct Dd {
    hi: f64,
    lo: f64,
}

fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

fn quick_two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    (s, b - (s - a))
}

fn split(a: f64) -> (f64, f64) {
    let c = 134_217_729.0 * a;
    let hi = c - (c - a);
    (hi, a - hi)
}

fn two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let (ah, al) = split(a);
    let (bh, bl) = split(b);
    (p, ((ah * bh - p) + ah * bl + al * bh) + al * bl)
}

impl Add for Dd {
    type Output = Dd;
    fn add(self, b: Dd) -> Dd {
        let (s1, s2) = two_sum(self.hi, b.hi);
        let (t1, t2) = two_sum(self.lo, b.lo);
        let (s1, s2) = quick_two_sum(s1, s2 + t1);
        let (hi, lo) = quick_two_sum(s1, s2 + t2);
        Dd { hi, lo }
    }
}

impl Neg for Dd {
    type Output = Dd;
    fn neg(self) -> Dd {
        Dd {
            hi: -self.hi,
            lo: -self.lo,
        }
    }
}

impl Sub for Dd {
    type Output = Dd;
    fn sub(self, b: Dd) -> Dd {
        self + -b
    }
}

impl Mul for Dd {
    type Output = Dd;
    fn mul(self, b: Dd) -> Dd {
        let (p1, p2) = two_prod(self.hi, b.hi);
        let (hi, lo) = quick_two_sum(p1, p2 + (self.hi * b.lo + self.lo * b.hi));
        Dd { hi, lo }
    }
}

impl Div for Dd {
    type Output = Dd;
    fn div(self, b: Dd) -> Dd {
        let q1 = self.hi / b.hi;
        let r = self - b * Dd::of(q1);
        let q2 = r.hi / b.hi;
        let r = r - b * Dd::of(q2);
        let q3 = r.hi / b.hi;
        let (hi, lo) = quick_two_sum(q1, q2);
        Dd { hi, lo } + Dd::of(q3)
    }
}

impl PartialEq for Dd {
    fn eq(&self, b: &Dd) -> bool {
        self.hi == b.hi && self.lo == b.lo
    }
}

impl PartialOrd for Dd {
    fn partial_cmp(&self, b: &Dd) -> Option<std::cmp::Ordering> {
        match self.hi.partial_cmp(&b.hi) {
            Some(std::cmp::Ordering::Equal) => self.lo.partial_cmp(&b.lo),
            o => o,
        }
    }
}

/// The arithmetic the reference is written in: `f64` to screen, [`Dd`] to decide.
trait Num:
    Copy
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
    + PartialOrd
{
    fn of(x: f64) -> Self;
    fn hi(self) -> f64;
    fn root(self) -> Self;
}

impl Num for f64 {
    fn of(x: f64) -> Self {
        x
    }
    fn hi(self) -> f64 {
        self
    }
    fn root(self) -> Self {
        self.sqrt()
    }
}

impl Num for Dd {
    fn of(x: f64) -> Self {
        Dd { hi: x, lo: 0.0 }
    }
    fn hi(self) -> f64 {
        self.hi + self.lo
    }
    fn root(self) -> Self {
        if self.hi <= 0.0 {
            return Dd::of(0.0);
        }
        let y = Dd::of(self.hi.sqrt());
        y + (self - y * y) / (Dd::of(2.0) * y)
    }
}

type V<N> = [N; 3];

fn of3<N: Num>(p: P) -> V<N> {
    p.map(N::of)
}
fn vadd<N: Num>(a: V<N>, b: V<N>) -> V<N> {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn vsub<N: Num>(a: V<N>, b: V<N>) -> V<N> {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn vmul<N: Num>(a: V<N>, k: N) -> V<N> {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn vdot<N: Num>(a: V<N>, b: V<N>) -> N {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn vcross<N: Num>(a: V<N>, b: V<N>) -> V<N> {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn hi3<N: Num>(a: V<N>) -> P {
    a.map(N::hi)
}
fn pd(v: Vector) -> P {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}
fn v32(p: P) -> Vector {
    Vector::new(p[0] as f32, p[1] as f32, p[2] as f32)
}
fn len(a: P) -> f64 {
    vdot(a, a).sqrt()
}
fn unit(a: P) -> P {
    vmul(a, 1.0 / len(a))
}

/// A rotation matrix from an `f32` quaternion, normalised in `N`.
fn mat<N: Num>(q: Rotation) -> [V<N>; 3] {
    let (x, y, z, w) = (
        N::of(f64::from(q.x)),
        N::of(f64::from(q.y)),
        N::of(f64::from(q.z)),
        N::of(f64::from(q.w)),
    );
    let n = (x * x + y * y + z * z + w * w).root();
    let (x, y, z, w) = (x / n, y / n, z / n, w / n);
    let (one, two) = (N::of(1.0), N::of(2.0));
    [
        [
            one - two * (y * y + z * z),
            two * (x * y - z * w),
            two * (x * z + y * w),
        ],
        [
            two * (x * y + z * w),
            one - two * (x * x + z * z),
            two * (y * z - x * w),
        ],
        [
            two * (x * z - y * w),
            two * (y * z + x * w),
            one - two * (x * x + y * y),
        ],
    ]
}
fn apply<N: Num>(m: &[V<N>; 3], v: V<N>) -> V<N> {
    [vdot(m[0], v), vdot(m[1], v), vdot(m[2], v)]
}
fn apply_t<N: Num>(m: &[V<N>; 3], v: V<N>) -> V<N> {
    [0, 1, 2].map(|j| m[0][j] * v[0] + m[1][j] * v[1] + m[2][j] * v[2])
}

// ---------------------------------------------------------------------------------------------
// The reference.

/// A part as the reference reads it: its points in its own axes (exact `f32` values), its
/// rounding radius, its pose (world) and, for a compound child, the child's pose in the
/// compound.
#[derive(Clone)]
struct RefPart {
    pts: Vec<P>,
    round: f64,
    pose2: Pose,
    child: Option<Pose>,
}

/// The capsule as the reference reads it.
#[derive(Clone, Copy)]
struct Cap {
    centre: P,
    rot: Rotation,
    a: P,
    b: P,
    r: f64,
}

/// One candidate pair (see the module comment).
#[derive(Clone, Copy, Debug)]
enum Cand {
    PtPt(usize, usize),
    PtEdge(usize, usize, usize),
    PtTri(usize, usize, usize, usize),
    SegPt(usize),
    SegEdge(usize, usize),
}

fn candidates(n: usize) -> Vec<Cand> {
    let mut c = Vec::new();
    for s in 0..2 {
        for i in 0..n {
            c.push(Cand::PtPt(s, i));
            for j in i + 1..n {
                c.push(Cand::PtEdge(s, i, j));
                for k in j + 1..n {
                    c.push(Cand::PtTri(s, i, j, k));
                }
            }
        }
    }
    for i in 0..n {
        c.push(Cand::SegPt(i));
        for j in i + 1..n {
            c.push(Cand::SegEdge(i, j));
        }
    }
    c
}

/// The candidate's difference vector (segment point − part point), or `None` when its closest
/// pair is outside its features by more than `slack` (a fraction of the feature).
fn eval<N: Num>(c: Cand, s: &[V<N>; 2], p: &[V<N>], slack: f64) -> Option<V<N>> {
    let inside = |t: N| t >= N::of(-slack) && t <= N::of(1.0 + slack);
    let on_line = |x: V<N>, a: V<N>, b: V<N>| -> Option<V<N>> {
        let e = vsub(b, a);
        let ee = vdot(e, e);
        if ee <= N::of(0.0) {
            return None;
        }
        let t = vdot(vsub(x, a), e) / ee;
        inside(t).then(|| vadd(a, vmul(e, t)))
    };
    match c {
        Cand::PtPt(si, i) => Some(vsub(s[si], p[i])),
        Cand::PtEdge(si, i, j) => on_line(s[si], p[i], p[j]).map(|q| vsub(s[si], q)),
        Cand::PtTri(si, i, j, k) => {
            let (a, b, cc, x) = (p[i], p[j], p[k], s[si]);
            let n = vcross(vsub(b, a), vsub(cc, a));
            let nn = vdot(n, n);
            if nn <= N::of(0.0) {
                return None;
            }
            let q = vsub(x, vmul(n, vdot(vsub(x, a), n) / nn));
            // Barycentric coordinates by signed areas.
            let la = vdot(vcross(vsub(cc, b), vsub(q, b)), n) / nn;
            let lb = vdot(vcross(vsub(a, cc), vsub(q, cc)), n) / nn;
            let lc = vdot(vcross(vsub(b, a), vsub(q, a)), n) / nn;
            let ok = |l: N| l >= N::of(-slack);
            (ok(la) && ok(lb) && ok(lc)).then(|| vsub(x, q))
        }
        Cand::SegPt(i) => on_line(p[i], s[0], s[1]).map(|q| vsub(q, p[i])),
        Cand::SegEdge(i, j) => {
            let (d1, d2, r) = (vsub(s[1], s[0]), vsub(p[j], p[i]), vsub(s[0], p[i]));
            let (a, e, b) = (vdot(d1, d1), vdot(d2, d2), vdot(d1, d2));
            let (c, f) = (vdot(d1, r), vdot(d2, r));
            let den = a * e - b * b;
            if den <= N::of(0.0) {
                return None;
            }
            let ts = (b * f - c * e) / den;
            let tp = (a * f - b * c) / den;
            (inside(ts) && inside(tp))
                .then(|| vsub(vadd(s[0], vmul(d1, ts)), vadd(p[i], vmul(d2, tp))))
        }
    }
}

/// The segment's ends in the part's own axes (a compound child's own axes).
fn seg_local<N: Num>(cap: &Cap, part: &RefPart) -> [V<N>; 2] {
    let mc = mat::<N>(cap.rot);
    let m2 = mat::<N>(part.pose2.rotation);
    let t2 = of3::<N>(pd(part.pose2.translation));
    let end = |e: P| {
        let w = vadd(of3(cap.centre), apply(&mc, of3(e)));
        let l = apply_t(&m2, vsub(w, t2));
        match part.child {
            None => l,
            Some(k) => apply_t(&mat::<N>(k.rotation), vsub(l, of3(pd(k.translation)))),
        }
    };
    [end(cap.a), end(cap.b)]
}

/// The core distance in `f64` (to place a capsule and for the central difference): the least
/// candidate, screened loosely.
fn core64(cap: &Cap, part: &RefPart, cands: &[Cand]) -> f64 {
    let s = seg_local::<f64>(cap, part);
    let Some(c) = cands
        .iter()
        .filter_map(|c| eval(*c, &s, &part.pts, 0.0))
        .min_by(|a, b| vdot(*a, *a).total_cmp(&vdot(*b, *b)))
    else {
        return 0.0;
    };
    // The candidates miss a crossing: the least of them is the distance only if it separates.
    if support_gap(&s, &part.pts, c) < vdot(c, c) * (1.0 - 1e-9) {
        return 0.0;
    }
    len(c)
}

/// min over the segment of u·s − max over the part of u·p.
fn support_gap<N: Num>(s: &[V<N>; 2], p: &[V<N>], u: V<N>) -> N {
    let (a, b) = (vdot(s[0], u), vdot(s[1], u));
    let smin = if a < b { a } else { b };
    let mut pmax = vdot(p[0], u);
    for q in &p[1..] {
        let x = vdot(*q, u);
        if x > pmax {
            pmax = x;
        }
    }
    smin - pmax
}

/// The reference result.
struct Reference {
    /// Core distance, the gap's gradient (world, unit) and the gap, in double-double.
    core: Dd,
    grad: V<Dd>,
    gap: Dd,
    /// The largest coordinate it worked with, for its error budget.
    scale: f64,
}

fn reference(cap: &Cap, part: &RefPart, cands: &[Cand]) -> Reference {
    let s64 = seg_local::<f64>(cap, part);
    let found: Vec<(Cand, f64)> = cands
        .iter()
        .filter_map(|c| eval(*c, &s64, &part.pts, 1e-9).map(|v| (*c, len(v))))
        .collect();
    let best = found.iter().map(|f| f.1).fold(f64::INFINITY, f64::min);
    let s = seg_local::<Dd>(cap, part);
    let p: Vec<V<Dd>> = part.pts.iter().map(|q| of3(*q)).collect();
    let mut min: Option<(Dd, V<Dd>)> = None;
    for (c, d) in &found {
        if *d > best + 1e-9 * (1.0 + best) {
            continue;
        }
        if let Some(v) = eval(*c, &s, &p, 0.0) {
            let vv = vdot(v, v);
            if min.as_ref().is_none_or(|m| vv < m.0) {
                min = Some((vv, v));
            }
        }
    }
    let (vv, v) = min.expect("the reference finds the closest pair");
    // Its own proof of optimality: along v, the supports are |v|² apart, so no pair is nearer
    // (min over C of v·c = |v|² and v is in C). A missed candidate would fail this.
    let slack = support_gap(&s, &p, v) - vv;
    assert!(
        slack.hi().abs() <= 1e-24 * (1.0 + vv.hi()),
        "the reference is not optimal: {slack:?}"
    );
    let core = vv.root();
    let mut n = vmul(v, Dd::of(1.0) / core);
    if let Some(k) = part.child {
        n = apply(&mat::<Dd>(k.rotation), n);
    }
    let grad = apply(&mat::<Dd>(part.pose2.rotation), n);
    let gap = core - Dd::of(cap.r) - Dd::of(part.round);
    let scale = cap
        .centre
        .iter()
        .chain(&pd(part.pose2.translation))
        .chain(part.pts.iter().flatten())
        .fold(1.0f64, |m, x| m.max(x.abs()));
    Reference {
        core,
        grad,
        gap,
        scale,
    }
}

/// The reference's error budget: about 40 double-double operations per candidate and per
/// transform, each with a relative rounding under 2⁻¹⁰⁴ ≈ 5e-32 of a value at most `scale`
/// (or its square, divided back): 1e-29·scale in any length, taken as 1e-27·scale; in the unit
/// normal, twice that over the core distance.
fn ref_err(r: &Reference) -> (f64, f64) {
    let e = 1e-27 * r.scale;
    (e, 2.0 * e / r.core.hi())
}

/// Brute force: the least distance over a dense sampling of the segment and of every triple
/// (or pair, or point) of the part's points, refined from the best samples by a pattern search
/// that stays feasible (the segment parameter in [0, 1], the barycentric weights moved two at a
/// time and stopped at 0). An upper bound on the core distance, close to it once refined.
fn brute(cap: &Cap, part: &RefPart) -> f64 {
    let s = seg_local::<f64>(cap, part);
    let pts = &part.pts;
    let n = pts.len();
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for i in 0..n {
        for j in i..n {
            for k in j..n {
                if n == 1 || (n == 2 && (i, j, k) == (0, 0, 1)) || (i < j && j < k) {
                    tris.push([i, j, k]);
                }
            }
        }
    }
    // The part's point in affine form, p₀ + λ₁(p₁ − p₀) + λ₂(p₂ − p₀): the weights drift off a
    // sum of 1 over many moves, and weights times points hundreds of metres out would carry it.
    let at = |t: f64, l: [f64; 3], tri: [usize; 3]| {
        let x = vadd(s[0], vmul(vsub(s[1], s[0]), t));
        let p0 = pts[tri[0]];
        let q = vadd(
            p0,
            vadd(
                vmul(vsub(pts[tri[1]], p0), l[1]),
                vmul(vsub(pts[tri[2]], p0), l[2]),
            ),
        );
        len(vsub(x, q))
    };
    let k = 24;
    let mut seeds: Vec<(f64, f64, [f64; 3], [usize; 3])> = Vec::new();
    for tri in &tris {
        let mut best = (f64::INFINITY, 0.0, [1.0, 0.0, 0.0], *tri);
        for it in 0..=60 {
            let t = it as f64 / 60.0;
            for a in 0..=k {
                for b in 0..=k - a {
                    let l = [
                        a as f64 / k as f64,
                        b as f64 / k as f64,
                        (k - a - b) as f64 / k as f64,
                    ];
                    let dd = at(t, l, *tri);
                    if dd < best.0 {
                        best = (dd, t, l, *tri);
                    }
                }
            }
        }
        seeds.push(best);
    }
    seeds.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = f64::INFINITY;
    for &(mut dd, mut t, mut l, tri) in seeds.iter().take(24) {
        let mut step = 0.05;
        let mut moves = 0;
        while step > 1e-16 && moves < 20_000 {
            moves += 1;
            let mut moved = false;
            for dir in 0..8 {
                let (mut nt, mut nl) = (t, l);
                match dir {
                    0 => nt = (t + step).min(1.0),
                    1 => nt = (t - step).max(0.0),
                    _ => {
                        let (i, j) = [(0, 1), (1, 0), (0, 2), (2, 0), (1, 2), (2, 1)][dir - 2];
                        let m = step.min(nl[j]);
                        nl[i] += m;
                        nl[j] -= m;
                    }
                }
                let nd = at(nt, nl, tri);
                if nd < dd - 1e-17 * dd {
                    (dd, t, l, moved) = (nd, nt, nl, true);
                }
            }
            if !moved {
                step *= 0.5;
            }
        }
        out = out.min(dd);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Cases.

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn sym(&mut self) -> f64 {
        2.0 * self.next() - 1.0
    }
    fn unit(&mut self) -> P {
        loop {
            let v = [self.sym(), self.sym(), self.sym()];
            let l = len(v);
            if l > 0.1 && l <= 1.0 {
                return vmul(v, 1.0 / l);
            }
        }
    }
    fn rot(&mut self, max: f64) -> Rotation {
        Rotation::from_axis_angle(v32(self.unit()), (self.next() * max) as f32)
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[((self.next() * xs.len() as f64) as usize).min(xs.len() - 1)]
    }
}

const HH: f32 = 0.5;
const R: f32 = 0.35;
const ORIGINS: [f64; 6] = [0.0, 100.0, 250.0, 500.0, 1000.0, 1088.0];
const SKIN: f64 = 0.02;
const TAU: f64 = 1e-4;

/// One query's setting: the shape and its part, the reference's view of it, a point on or in
/// it to place the capsule from, the direction to place it along (random when `None`), whether
/// the capsule stands upright, and the part's largest extent (for the tightness bar).
struct Case {
    shape: Box<dyn Shape>,
    part: Option<u32>,
    rp: RefPart,
    near: P,
    dir: Option<P>,
    upright: bool,
    extent: f64,
}

type Make = fn(&mut Rng, f64) -> Case;

fn world_of(pose: &Pose, p: P) -> P {
    vadd(apply(&mat::<f64>(pose.rotation), p), pd(pose.translation))
}

fn tri_case(rng: &mut Rng, tri: [P; 3], origin_at: P, upright: bool, dir: Option<P>) -> Case {
    let base = origin_at;
    let pts: Vec<Vector> = tri.iter().map(|p| v32(vadd(base, *p))).collect();
    let mesh = TriMesh::new(pts, vec![[0, 1, 2]]).unwrap();
    let t = mesh.triangle(0);
    let pts = vec![pd(t.a), pd(t.b), pd(t.c)];
    let w = [rng.next(), rng.next(), rng.next()];
    let ws = w[0] + w[1] + w[2];
    let near = [0, 1, 2].map(|i| (pts[0][i] * w[0] + pts[1][i] * w[1] + pts[2][i] * w[2]) / ws);
    let extent = (0..3)
        .flat_map(|i| (0..3).map(move |j| (i, j)))
        .map(|(i, j)| len(vsub(pts[i], pts[j])))
        .fold(0.0, f64::max);
    Case {
        shape: Box::new(mesh),
        part: Some(0),
        rp: RefPart {
            pts,
            round: 0.0,
            pose2: Pose::IDENTITY,
            child: None,
        },
        near,
        dir,
        upright,
        extent,
    }
}

fn diag(origin: f64) -> P {
    [origin / 2f64.sqrt(), 0.0, origin / 2f64.sqrt()]
}

fn hull_pts(rng: &mut Rng, s: f64, n: usize) -> Vec<Vector> {
    (0..n)
        .map(|_| v32(vmul(rng.unit(), s * (0.5 + 0.5 * rng.next()))))
        .collect()
}

fn solid(shape: Box<dyn Shape>, pts: Vec<P>, round: f64, pose2: Pose, rng: &mut Rng) -> Case {
    let c = vmul(
        pts.iter().fold([0.0; 3], |s, p| vadd(s, *p)),
        1.0 / pts.len() as f64,
    );
    let pick = pts[(rng.next() * pts.len() as f64) as usize % pts.len()];
    let t = rng.next();
    let near = world_of(&pose2, vadd(vmul(c, 1.0 - t), vmul(pick, t)));
    let extent = pts.iter().map(|p| len(*p)).fold(0.0, f64::max) * 2.0;
    Case {
        shape,
        part: None,
        rp: RefPart {
            pts,
            round,
            pose2,
            child: None,
        },
        near,
        dir: None,
        upright: false,
        extent,
    }
}

fn box_pts(h: P) -> Vec<P> {
    (0..8)
        .map(|k: usize| [0, 1, 2].map(|i| if k >> i & 1 == 1 { h[i] } else { -h[i] }))
        .collect()
}

fn far_pose(rng: &mut Rng, origin: f64, k: [f64; 3]) -> Pose {
    Pose::from_parts(
        Vector::new((k[0] * origin) as f32, k[1] as f32, (k[2] * origin) as f32),
        rng.rot(3.1),
    )
}

fn classes() -> Vec<(&'static str, Make)> {
    vec![
        ("triangle", |rng, origin| {
            let s = 0.2 + 2.8 * rng.next();
            let tri = [0; 3].map(|_| vmul([rng.sym(), 0.3 * rng.sym(), rng.sym()], s));
            tri_case(rng, tri, diag(origin), false, None)
        }),
        ("triangle, flat or vertical, upright", |rng, origin| {
            // Flat (y constant) or vertical (in a plane through y) with one edge along y: the
            // segment parallel to a face or to an edge, or square to the face.
            let s = 0.3 + 2.7 * rng.next();
            let (u, v) = (rng.sym() * s, rng.sym() * s);
            let tri = if rng.next() < 0.5 {
                [[0.0, 0.0, 0.0], [s, 0.0, u], [v, 0.0, s]]
            } else {
                [[0.0, 0.0, 0.0], [0.0, s, 0.0], [s, u, 0.0]]
            };
            let dir = rng.pick(&[None, Some([0.0, 1.0, 0.0]), Some([0.0, 0.0, 1.0])]);
            tri_case(rng, tri, diag(origin), true, dir)
        }),
        ("triangle, sliver", |rng, origin| {
            let s = 0.5 + 2.5 * rng.next();
            let aspect = 10f64.powf(-3.0 + 2.0 * rng.next());
            let (e1, e2) = (rng.unit(), rng.unit());
            let e2 = unit(vsub(e2, vmul(e1, vdot(e1, e2))));
            let t = rng.next();
            let tri = [
                [0.0; 3],
                vmul(e1, s),
                vadd(vmul(e1, s * t), vmul(e2, s * aspect)),
            ];
            let upright = rng.next() < 0.5;
            tri_case(rng, tri, diag(origin), upright, None)
        }),
        ("triangle, large (to 1 km)", |rng, origin| {
            let s = 10f64.powf(1.0 + 2.0 * rng.next());
            let tri = [0; 3].map(|_| vmul([rng.sym(), 0.05 * rng.sym(), rng.sym()], s / 2.0));
            let upright = rng.next() < 0.5;
            tri_case(rng, tri, diag(origin), upright, None)
        }),
        ("field triangle", |rng, origin| {
            let heights: Vec<f32> = (0..64).map(|_| (rng.next() * 0.6) as f32).collect();
            field_case(rng, origin, heights, false)
        }),
        ("field triangle, flat, upright", |rng, origin| {
            let h = (rng.next() * 0.5) as f32;
            field_case(rng, origin, vec![h; 64], true)
        }),
        ("cuboid", |rng, origin| {
            let h = [0; 3].map(|_| 0.05 + 3.0 * rng.next());
            let b = Cuboid::new(v32(h));
            let pose2 = far_pose(rng, origin, [1.0, 0.5, -0.3]);
            solid(Box::new(b), box_pts(pd(b.half_extents)), 0.0, pose2, rng)
        }),
        ("cuboid, axis-aligned, upright", |rng, origin| {
            // A face, an edge or a vertex region, the capsule placed straight out from its
            // centre, midpoint or corner: the segment parallel to faces and edges, or its end
            // exactly over an edge or a vertex.
            let h = [0; 3].map(|_| f64::from((0.1 + 3.0 * rng.next()) as f32));
            let b = Cuboid::new(v32(h));
            let pose2 =
                Pose::from_translation(Vector::new(origin as f32, 0.5, -0.3 * origin as f32));
            let sx = if rng.next() < 0.5 { 1.0 } else { -1.0 };
            let sz = if rng.next() < 0.5 { 1.0 } else { -1.0 };
            let regions: [(P, P); 5] = [
                (
                    [sx, 0.0, 0.0],
                    [h[0] * sx, rng.sym() * h[1], rng.sym() * h[2]],
                ),
                ([0.0, 1.0, 0.0], [rng.sym() * h[0], h[1], rng.sym() * h[2]]),
                ([sx, 0.0, sz], [h[0] * sx, rng.sym() * h[1], h[2] * sz]),
                ([sx, 1.0, 0.0], [h[0] * sx, h[1], rng.sym() * h[2]]),
                ([sx, 1.0, sz], [h[0] * sx, h[1], h[2] * sz]),
            ];
            let (dir, at) = rng.pick(&regions);
            let mut c = solid(Box::new(b), box_pts(h), 0.0, pose2, rng);
            c.near = world_of(&pose2, at);
            c.dir = Some(unit(dir));
            c.upright = true;
            c
        }),
        ("cuboid, large (to 500 m)", |rng, origin| {
            let h = [0; 3].map(|_| 10f64.powf(rng.next() * 2.7));
            let b = Cuboid::new(v32(h));
            let pose2 = far_pose(rng, origin, [1.0, 0.5, -0.3]);
            let h = pd(b.half_extents);
            // From a point on a face, outwards.
            let k = (rng.next() * 3.0) as usize % 3;
            let sgn = if rng.next() < 0.5 { 1.0 } else { -1.0 };
            let mut at = [0, 1, 2].map(|i| rng.sym() * h[i]);
            at[k] = sgn * h[k];
            let mut n = [0.0; 3];
            n[k] = sgn;
            let dir = unit(vadd(n, vmul(rng.unit(), 0.7)));
            let dir = if vdot(dir, n) > 0.1 { dir } else { n };
            let mut c = solid(Box::new(b), box_pts(h), 0.0, pose2, rng);
            c.near = world_of(&pose2, at);
            c.dir = Some(apply(&mat::<f64>(pose2.rotation), dir));
            c.upright = rng.next() < 0.5;
            c
        }),
        ("hull", |rng, origin| {
            let s = 0.2 + 2.0 * rng.next();
            let hull = ConvexPolyhedron::from_convex_hull(&hull_pts(rng, s, 10)).unwrap();
            let pts = hull.points().iter().map(|p| pd(*p)).collect();
            let pose2 = far_pose(rng, -origin, [1.0, 0.2, -0.7]);
            solid(Box::new(hull), pts, 0.0, pose2, rng)
        }),
        ("hull, at the 10 m cap", |rng, origin| {
            let hull = ConvexPolyhedron::from_convex_hull(&hull_pts(rng, 10.0, 12)).unwrap();
            let pts = hull.points().iter().map(|p| pd(*p)).collect();
            let pose2 = far_pose(rng, -origin, [1.0, 0.2, -0.7]);
            solid(Box::new(hull), pts, 0.0, pose2, rng)
        }),
        ("capsule", |rng, origin| {
            let c = Capsule::new_y(
                (0.1 + 0.9 * rng.next()) as f32,
                (0.1 + 0.4 * rng.next()) as f32,
            );
            let pts = vec![pd(c.segment.a), pd(c.segment.b)];
            let pose2 = far_pose(rng, origin, [0.6, 1.0, 0.8]);
            solid(Box::new(c), pts, f64::from(c.radius), pose2, rng)
        }),
        ("ball", |rng, origin| {
            let b = Ball::new((0.05 + 1.0 * rng.next()) as f32);
            let pose2 = far_pose(rng, origin, [-0.6, 1.0, 0.8]);
            solid(Box::new(b), vec![[0.0; 3]], f64::from(b.radius), pose2, rng)
        }),
        ("round cuboid", |rng, origin| {
            let h = [0; 3].map(|_| 0.05 + 2.0 * rng.next());
            let b = RoundCuboid {
                inner_shape: Cuboid::new(v32(h)),
                border_radius: (0.01 + 0.2 * rng.next()) as f32,
            };
            let pts = box_pts(pd(b.inner_shape.half_extents));
            let pose2 = far_pose(rng, origin, [0.3, 0.5, 1.0]);
            let round = f64::from(b.border_radius);
            solid(Box::new(b), pts, round, pose2, rng)
        }),
        ("round hull", |rng, origin| {
            let s = 0.2 + 2.0 * rng.next();
            let hull = ConvexPolyhedron::from_convex_hull(&hull_pts(rng, s, 10)).unwrap();
            let pts = hull.points().iter().map(|p| pd(*p)).collect();
            let b = RoundConvexPolyhedron {
                inner_shape: hull,
                border_radius: (0.01 + 0.2 * rng.next()) as f32,
            };
            let pose2 = far_pose(rng, origin, [-0.3, 0.5, 1.0]);
            let round = f64::from(b.border_radius);
            solid(Box::new(b), pts, round, pose2, rng)
        }),
        (
            "compound child (near or 300 m from its origin)",
            |rng, origin| {
                let far = if rng.next() < 0.5 { 300.0 } else { 1.0 };
                let child_pose = Pose::from_parts(
                    Vector::new(
                        (far * rng.sym()) as f32,
                        (far * 0.2 * rng.sym()) as f32,
                        far as f32,
                    ),
                    rng.rot(3.1),
                );
                let (shape, pts, round): (SharedShape, Vec<P>, f64) = match rng.pick(&[0, 1, 2, 3])
                {
                    0 => {
                        let h = [0; 3].map(|_| 0.05 + 2.0 * rng.next());
                        let b = Cuboid::new(v32(h));
                        (SharedShape::new(b), box_pts(pd(b.half_extents)), 0.0)
                    }
                    1 => {
                        let hull =
                            ConvexPolyhedron::from_convex_hull(&hull_pts(rng, 1.5, 10)).unwrap();
                        let pts = hull.points().iter().map(|p| pd(*p)).collect();
                        (SharedShape::new(hull), pts, 0.0)
                    }
                    2 => {
                        let r = (0.05 + 0.5 * rng.next()) as f32;
                        (SharedShape::new(Ball::new(r)), vec![[0.0; 3]], f64::from(r))
                    }
                    _ => {
                        let c = Capsule::new_y(0.6, 0.2);
                        let pts = vec![pd(c.segment.a), pd(c.segment.b)];
                        (SharedShape::new(c), pts, f64::from(c.radius))
                    }
                };
                let filler = SharedShape::new(Ball::new(0.1));
                let compound = Compound::new(vec![(Pose::IDENTITY, filler), (child_pose, shape)]);
                let pose2 = far_pose(rng, origin, [0.7, 0.0, 0.7]);
                let mut c = solid(Box::new(compound), pts, round, pose2, rng);
                // The child's points are in its own axes: the reference composes the child's pose.
                let in_compound = |p: P| world_of(&child_pose, p);
                let mid = vmul(
                    c.rp.pts
                        .iter()
                        .fold([0.0; 3], |s, p| vadd(s, in_compound(*p))),
                    1.0 / c.rp.pts.len() as f64,
                );
                c.near = world_of(&pose2, mid);
                c.part = Some(1);
                c.rp.child = Some(child_pose);
                c
            },
        ),
    ]
}

fn field_case(rng: &mut Rng, origin: f64, heights: Vec<f32>, upright: bool) -> Case {
    let field = HeightField::new(Array2::new(8, 8, heights), Vector::new(14.0, 1.0, 14.0));
    let pose2 = Pose::from_translation(v32(diag(origin)));
    let mut id = (rng.next() * 98.0) as u32;
    if field.triangle_at_id(id).is_none() {
        id = 0;
    }
    let t = field.triangle_at_id(id).unwrap();
    let pts = vec![pd(t.a), pd(t.b), pd(t.c)];
    // A vertex, an edge's midpoint or an inner point of the cell, straight above when upright.
    let at = match rng.pick(&[0, 1, 2]) {
        0 => pts[0],
        1 => vmul(vadd(pts[0], pts[1]), 0.5),
        _ => vmul(vadd(vadd(pts[0], pts[1]), pts[2]), 1.0 / 3.0),
    };
    let extent = 14.0 / 7.0 * 2f64.sqrt();
    Case {
        shape: Box::new(field),
        part: Some(id),
        rp: RefPart {
            pts,
            round: 0.0,
            pose2,
            child: None,
        },
        near: world_of(&pose2, at),
        dir: if upright { Some([0.0, 1.0, 0.0]) } else { None },
        upright,
        extent,
    }
}

/// A gap to aim for: anywhere from −r/2 to 0.6 m, densely at the skin ± 2τ, at 0, and
/// log-uniform from 1e-4 to 0.6 m.
fn want_gap(rng: &mut Rng) -> f64 {
    let r = f64::from(R);
    match rng.pick(&[0, 1, 2, 3, 3]) {
        0 => -r / 2.0 + (0.6 + r / 2.0) * rng.next(),
        1 => SKIN + 2.0 * TAU * rng.sym(),
        2 => 0.0,
        _ => 10f64.powf(-4.0 + 3.78 * rng.next()),
    }
}

/// The capsule centre along `dir` from `near` whose reference core distance is `target`
/// (regula falsi, Illinois), or `None` if no bracket is found.
fn place(cap: &Cap, part: &RefPart, cands: &[Cand], near: P, dir: P, target: f64) -> Option<P> {
    let f = |m: f64| {
        let c = Cap {
            centre: vadd(near, vmul(dir, m)),
            ..*cap
        };
        core64(&c, part, cands) - target
    };
    let (mut a, mut fa) = (0.0, f(0.0));
    let (mut b, mut fb) = (2.0, f(2.0));
    while fb <= 0.0 {
        if b > 4096.0 {
            return None;
        }
        (a, fa) = (b, fb);
        b *= 2.0;
        fb = f(b);
    }
    if fa > 0.0 {
        return None;
    }
    let mut side = 0;
    for _ in 0..200 {
        let m = (a * fb - b * fa) / (fb - fa);
        let fm = f(m);
        if fm.abs() < 1e-13 || (b - a).abs() < 1e-14 {
            return Some(vadd(near, vmul(dir, m)));
        }
        if fm > 0.0 {
            (b, fb) = (m, fm);
            if side == 1 {
                fa *= 0.5;
            }
            side = 1;
        } else {
            (a, fa) = (m, fm);
            if side == -1 {
                fb *= 0.5;
            }
            side = -1;
        }
    }
    Some(vadd(near, vmul(dir, 0.5 * (a + b))))
}

// ---------------------------------------------------------------------------------------------
// The run.

#[derive(Default)]
struct Tally {
    n: u64,
    uncertified: u64,
    normal_fails: u64,
    lo_fails: u64,
    l_fails: u64,
    shift_fails: u64,
    tight_fails: u64,
    brute_fails: u64,
    fd_fails: u64,
    /// J2: U + shift below the reference core distance (with its error).
    up_fails: u64,
    min_up_margin: f64,
    /// J5: queries on the double-double path, and those whose polish ended still raising L.
    fine: u64,
    polish_open: u64,
    /// PHYS-34: queries whose U was taken in double-double.
    dd_upper: u64,
    /// J5: placements that found no centre, and centres whose core came under r/2.
    skipped_place: u64,
    skipped_core: u64,
    /// Central differences taken.
    fd: u64,
    min_normal_margin: f64,
    min_lo_margin: f64,
    worst_err: f64,
    worst_err_ratio: f64,
    worst_d: f64,
    worst_lo: f64,
    worst_ref: (f64, f64),
    worst_l: f64,
    worst_shift: f64,
    worst_fd: f64,
    worst_brute: f64,
    iters: u64,
    max_iters: u32,
    stops: [u64; 5],
    features: [u64; 3],
    nanos: u128,
    default_nanos: u128,
}

impl Tally {
    fn new() -> Self {
        Tally {
            min_normal_margin: f64::INFINITY,
            min_lo_margin: f64::INFINITY,
            min_up_margin: f64::INFINITY,
            ..Default::default()
        }
    }
}

/// Run one class: `n` queries with `tuning`, `brute_every` queries checked by brute force.
fn run_class(name: &str, make: Make, n: u64, seed: u64, tuning: Tuning, brute_every: u64) -> Tally {
    let mut rng = Rng(seed);
    let mut t = Tally::new();
    let capsule = Capsule::new_y(HH, R);
    let loose = tuning.rel_tol != precise::REL_TOL || tuning.max_iter != precise::MAX_ITER;
    let mut tries = 0u64;
    while t.n < n {
        tries += 1;
        assert!(tries < 20 * n + 100, "{name}: cannot place the capsule");
        let origin = ORIGINS[(tries % ORIGINS.len() as u64) as usize];
        let case = make(&mut rng, origin);
        let cands = candidates(case.rp.pts.len());
        let rot = if case.upright {
            Rotation::IDENTITY
        } else {
            rng.rot(0.6)
        };
        let dir = case.dir.unwrap_or_else(|| rng.unit());
        let cap = Cap {
            centre: case.near,
            rot,
            a: pd(capsule.segment.a),
            b: pd(capsule.segment.b),
            r: f64::from(R),
        };
        let target = want_gap(&mut rng) + f64::from(R) + case.rp.round;
        let Some(c) = place(&cap, &case.rp, &cands, case.near, dir, target) else {
            t.skipped_place += 1;
            continue;
        };
        let cf = v32(c);
        let cap = Cap {
            centre: pd(cf),
            ..cap
        };
        let at = Pose::from_parts(cf, rot);
        let rf = reference(&cap, &case.rp, &cands);
        if rf.core.hi() < f64::from(R) / 2.0 - 1e-6 {
            t.skipped_core += 1;
            continue;
        }
        let pose2 = case.rp.pose2;
        let start = euc_kernel::Stopwatch::start();
        let got = precise::contact_tuned(
            pd(cf),
            rot,
            &capsule,
            &pose2,
            &*case.shape,
            case.part,
            tuning,
        );
        t.nanos += start.elapsed().as_nanos();
        if !loose {
            let start = euc_kernel::Stopwatch::start();
            let _ = std::hint::black_box(crate::query::core_contact(
                &at,
                &capsule,
                &pose2,
                &*case.shape,
                rf.gap.hi() as f32 + 0.1,
            ));
            t.default_nanos += start.elapsed().as_nanos();
        }
        t.n += 1;
        let Some(got) = got else {
            t.uncertified += 1;
            if t.uncertified <= 3 {
                println!(
                    "{name} origin {origin}: no certificate at gap {:.6e}",
                    rf.gap.hi()
                );
            }
            continue;
        };
        let (ref_d, ref_n) = ref_err(&rf);
        t.worst_ref = (t.worst_ref.0.max(ref_d), t.worst_ref.1.max(ref_n));
        // |n − n*|, in double-double.
        let diff = vsub(of3::<Dd>(got.normal), rf.grad);
        let err = vdot(diff, diff).root().hi();
        let margin = got.normal_err - err - ref_n;
        t.min_normal_margin = t.min_normal_margin.min(margin);
        t.worst_err_ratio = t.worst_err_ratio.max(err / got.normal_err);
        if margin < 0.0 {
            t.normal_fails += 1;
            if t.normal_fails <= 3 {
                println!(
                    "{name} origin {origin}: |n − n*| {err:.3e} > bound {:.3e} at gap {:.6e}, {:?}, {:?}",
                    got.normal_err,
                    rf.gap.hi(),
                    got.feature,
                    got.stop
                );
            }
        }
        let lo_margin = (rf.gap - Dd::of(got.dist_lo)).hi() - ref_d;
        t.min_lo_margin = t.min_lo_margin.min(lo_margin);
        if lo_margin < 0.0 {
            t.lo_fails += 1;
            if t.lo_fails <= 3 {
                println!(
                    "{name} origin {origin}: d_lo {:.12e} > d_ref {:.12e}",
                    got.dist_lo,
                    rf.gap.hi()
                );
            }
        }
        // J2: U is a real point's distance, so U plus the shift bound is at least the true core
        // distance; the reference's own error is taken against U.
        let up_margin = (Dd::of(got.proof.up) + Dd::of(got.proof.shift) - rf.core).hi() - ref_d;
        t.min_up_margin = t.min_up_margin.min(up_margin);
        if up_margin < 0.0 {
            t.up_fails += 1;
            if t.up_fails <= 3 {
                println!(
                    "{name} origin {origin}: U + shift {:.12e} < core_ref {:.12e}",
                    got.proof.up + got.proof.shift,
                    rf.core.hi()
                );
            }
        }
        t.fine += u64::from(got.proof.fine);
        t.dd_upper += u64::from(got.proof.dd_upper);
        t.polish_open += u64::from(got.proof.polish_open);
        t.worst_err = t.worst_err.max(got.normal_err);
        t.worst_d = t.worst_d.max((f64::from(got.dist) - rf.gap.hi()).abs());
        t.worst_lo = t.worst_lo.max((rf.gap - Dd::of(got.dist_lo)).hi());
        t.iters += u64::from(got.iters);
        t.max_iters = t.max_iters.max(got.iters);
        t.stops[match got.stop {
            Stop::Converged => 0,
            Stop::Repeat => 1,
            Stop::NoProgress => 2,
            Stop::Flat => 3,
            Stop::Cap => 4,
        }] += 1;
        t.features[match got.feature {
            Feature::Vertex => 0,
            Feature::Edge => 1,
            Feature::Face => 2,
        }] += 1;
        // H8: L against a double-double L along the same direction, less the common shift.
        let (l_ratio, shift_ratio) = check_l(&cap, &case.rp, &got.proof);
        t.worst_l = t.worst_l.max(l_ratio);
        t.worst_shift = t.worst_shift.max(shift_ratio);
        if l_ratio > 0.5 {
            t.l_fails += 1;
        }
        if shift_ratio > 0.5 {
            t.shift_fails += 1;
        }
        if !loose {
            // Tightness: 2e-6 up to 10 m of part; above that the pad's size term, √(2·pad/D)
            // twice over (H7).
            let bar = if case.extent <= 10.0 {
                2e-6
            } else {
                2e-6f64.max(2.0 * (2.0 * got.proof.pad / rf.core.hi()).sqrt())
            };
            let d_bad = (f64::from(got.dist) - rf.gap.hi()).abs() > 1e-7;
            if got.normal_err > bar || d_bad || rf.gap.hi() - got.dist_lo > 2e-7 {
                t.tight_fails += 1;
                if t.tight_fails <= 3 {
                    println!(
                        "{name} origin {origin}: bound {:.3e} (bar {bar:.3e}), |d − d_ref| {:.3e}, d_ref − d_lo {:.3e}, extent {:.1}, {:?} after {}, {:?}, |v| − L {:.3e}, pad {:.3e}",
                        got.normal_err,
                        (f64::from(got.dist) - rf.gap.hi()).abs(),
                        rf.gap.hi() - got.dist_lo,
                        case.extent,
                        got.stop,
                        got.iters,
                        got.feature,
                        f64::from(got.dist) + f64::from(R) - got.proof.l,
                        got.proof.pad
                    );
                }
            }
        }
        if brute_every > 0 && t.n % brute_every == 1 {
            let b = brute(&cap, &case.rp);
            let core = rf.core.hi();
            t.worst_brute = t.worst_brute.max(b - core);
            // The brute force works in `f64` on coordinates up to `scale`: its own rounding is a
            // few ulps of that, 64·EPS·scale with room.
            if b < core - 64.0 * f64::EPSILON * rf.scale || b - core > 1e-6 {
                t.brute_fails += 1;
                println!("{name}: brute force {b:.12e} against the reference {core:.12e}");
            }
        }
        if brute_every > 0 && origin == 0.0 && (t.fd < 5 || t.n % brute_every == 1) {
            t.fd += 1;
            {
                // The central difference of the reference's own `f64` distance.
                let h = 1e-6;
                let mut fd = [0.0; 3];
                for (k, g) in fd.iter_mut().enumerate() {
                    let mut e = [0.0; 3];
                    e[k] = h;
                    let p = Cap {
                        centre: vadd(cap.centre, e),
                        ..cap
                    };
                    let m = Cap {
                        centre: vsub(cap.centre, e),
                        ..cap
                    };
                    *g = (core64(&p, &case.rp, &cands) - core64(&m, &case.rp, &cands)) / (2.0 * h);
                }
                let e = len(vsub(fd, hi3(rf.grad)));
                t.worst_fd = t.worst_fd.max(e);
                if e > 1e-5 {
                    t.fd_fails += 1;
                }
            }
        }
    }
    t
}

/// H8's proof check: the computed L, less u·e for the measured common shift e, against L in
/// double-double along the same unit direction, as a fraction of the pad; and |e| as a
/// fraction of its bound. Each must be at most 1/2.
fn check_l(cap: &Cap, part: &RefPart, proof: &precise::Proof) -> (f64, f64) {
    let m2 = mat::<Dd>(part.pose2.rotation);
    let mc = mat::<Dd>(cap.rot);
    let rel = vsub(of3::<Dd>(cap.centre), of3(pd(part.pose2.translation)));
    let lc = apply_t(&m2, rel);
    let seg: Vec<V<Dd>> = [cap.a, cap.b]
        .iter()
        .map(|e| apply_t(&m2, apply(&mc, of3(*e))))
        .collect();
    let pts: Vec<V<Dd>> = part
        .pts
        .iter()
        .map(|p| {
            let q = match part.child {
                None => of3(*p),
                Some(k) => vadd(
                    apply(&mat::<Dd>(k.rotation), of3(*p)),
                    of3(pd(k.translation)),
                ),
            };
            vsub(q, lc)
        })
        .collect();
    let u = of3::<Dd>(proof.u);
    let u = vmul(u, Dd::of(1.0) / vdot(u, u).root());
    let smin = seg
        .iter()
        .map(|s| vdot(*s, u))
        .fold(None, |m: Option<Dd>, x| {
            Some(m.map_or(x, |m| if x < m { x } else { m }))
        })
        .unwrap();
    let pmax = pts
        .iter()
        .map(|p| vdot(*p, u))
        .fold(None, |m: Option<Dd>, x| {
            Some(m.map_or(x, |m| if x > m { x } else { m }))
        })
        .unwrap();
    let l_dd = smin - pmax;
    let e = vsub(of3::<Dd>(proof.lc), lc);
    let ue = vdot(u, e);
    let resid = (Dd::of(proof.l) - ue - l_dd).hi().abs();
    let elen = vdot(e, e).root().hi();
    (resid / proof.pad, elen / proof.shift.max(1e-300))
}

/// Every class at `n` queries, then the loose runs at `loose` queries per class and setting.
fn bars(n: u64, loose: u64, brute_every: u64) {
    let (fails, _) = bar_fails(n, loose, brute_every);
    assert!(fails.is_empty(), "PHYS-32 bars: {fails:#?}");
}

/// The bars' table, every class and bar that failed, and the largest L residual over its pad.
/// `EUC_PHYS32_ONLY` (names separated by `;`) runs only the classes it names.
fn bar_fails(n: u64, loose: u64, brute_every: u64) -> (Vec<String>, f64) {
    let only: Option<Vec<String>> = std::env::var("EUC_PHYS32_ONLY")
        .ok()
        .map(|v| v.split(';').map(str::to_owned).collect());
    let mut worst_l = 0.0f64;
    println!("| class | queries | uncertified | bound fails | d_lo fails | min (bound − |n − n*|) | min (d_ref − d_lo) | max bound | max |n − n*|/bound | max |d − d_ref| | max (d_ref − d_lo) | ref error (d, n) | L resid/pad | |e|/shift | brute − ref | fd − ref | iters mean/max | stops conv/repeat/none/flat/cap | v/e/f | precise ns | default ns, whole shape |");
    println!(
        "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"
    );
    let mut fails = Vec::new();
    let mut extra = Vec::new();
    for (k, (name, make)) in classes().iter().enumerate() {
        if only.as_ref().is_some_and(|o| !o.iter().any(|c| c == name)) {
            continue;
        }
        let t = run_class(
            name,
            *make,
            n,
            0x32_0000 + k as u64,
            Tuning::DEFAULT,
            brute_every,
        );
        println!(
            "| {name} | {} | {} | {} | {} | {:.3e} | {:.3e} | {:.3e} | {:.3e} | {:.3e} | {:.3e} | {:.1e}, {:.1e} | {:.3} | {:.3} | {:.1e} | {:.1e} | {:.2}/{} | {}/{}/{}/{}/{} | {}/{}/{} | {:.0} | {:.0} |",
            t.n,
            t.uncertified,
            t.normal_fails,
            t.lo_fails,
            t.min_normal_margin,
            t.min_lo_margin,
            t.worst_err,
            t.worst_err_ratio,
            t.worst_d,
            t.worst_lo,
            t.worst_ref.0,
            t.worst_ref.1,
            t.worst_l,
            t.worst_shift,
            t.worst_brute,
            t.worst_fd,
            t.iters as f64 / t.n.max(1) as f64,
            t.max_iters,
            t.stops[0],
            t.stops[1],
            t.stops[2],
            t.stops[3],
            t.stops[4],
            t.features[0],
            t.features[1],
            t.features[2],
            t.nanos as f64 / t.n.max(1) as f64,
            t.default_nanos as f64 / t.n.max(1) as f64
        );
        let named = [
            ("uncertified", t.uncertified),
            ("normal bound", t.normal_fails),
            ("d_lo", t.lo_fails),
            ("U + shift under the core", t.up_fails),
            ("L over pad/2", t.l_fails),
            ("shift over bound/2", t.shift_fails),
            ("tightness", t.tight_fails),
            ("brute force", t.brute_fails),
            ("central difference", t.fd_fails),
        ];
        for (what, count) in named {
            if count > 0 {
                fails.push(format!("{name}: {count} {what}"));
            }
        }
        worst_l = worst_l.max(t.worst_l);
        extra.push(format!(
            "| {name} | {} | {} | {:.3e} | {} | {} | {} | {} | {} |",
            t.n,
            t.up_fails,
            t.min_up_margin,
            t.fine,
            t.dd_upper,
            t.polish_open,
            t.skipped_place,
            t.skipped_core
        ));
    }
    println!();
    println!("Upper bound and paths (J2, J5): | class | queries | U fails | min (U + shift − d_ref core − ref error) | double-double path | U in double-double | polish still rising | placements skipped | cores under r/2 skipped |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for row in &extra {
        println!("{row}");
    }
    println!();
    println!("Loose certificates (H6): | class | rel_tol | max_iter | queries | uncertified | bound fails | d_lo fails | max |n − n*|/bound | max bound | L resid/pad |");
    for (k, (name, make)) in classes().iter().enumerate() {
        for (rel_tol, max_iter) in [
            (1e-6, precise::MAX_ITER),
            (1e-3, precise::MAX_ITER),
            (precise::REL_TOL, 2),
            (precise::REL_TOL, 3),
        ] {
            let tuning = Tuning { rel_tol, max_iter };
            let t = run_class(name, *make, loose, 0x6_0000 + k as u64, tuning, 0);
            println!(
                "| {name} | {rel_tol:e} | {max_iter} | {} | {} | {} | {} | {:.3} | {:.3e} | {:.3} |",
                t.n, t.uncertified, t.normal_fails, t.lo_fails, t.worst_err_ratio, t.worst_err, t.worst_l
            );
            for (what, count) in [
                ("normal bound", t.normal_fails),
                ("d_lo", t.lo_fails),
                ("U + shift under the core", t.up_fails),
                ("L over pad/2", t.l_fails),
                ("shift over bound/2", t.shift_fails),
            ] {
                if count > 0 {
                    fails.push(format!(
                        "{name}, loose {rel_tol:e}/{max_iter}: {count} {what}"
                    ));
                }
            }
        }
    }
    (fails, worst_l)
}

#[test]
fn phys32_bars_quick() {
    bars(150, 25, 75);
}

#[test]
#[ignore = "a measurement: 10⁵ queries per class and 10⁴ per loose setting, run in release"]
fn phys32_bars() {
    bars(100_000, 10_000, 2_000);
}

/// `ROT_K`'s check: `rotate` against a double-double rotation over 10⁶ random `f32`
/// quaternions (some off unit length as a product of two is) and vectors up to 2 km. The
/// error must stay within half the bound.
#[test]
fn rotation_error_is_within_its_bound() {
    let mut rng = Rng(0x2077);
    let mut worst = 0.0f64;
    for i in 0..1_000_000 {
        let mut q = rng.rot(3.2);
        if i % 3 == 0 {
            q *= rng.rot(3.2);
        }
        let v = vmul(rng.unit(), 10f64.powf(-2.0 + 5.3 * rng.next()));
        let v = pd(v32(v));
        for inverse in [false, true] {
            let got = super::super::rotate(q, v, inverse);
            let m = mat::<Dd>(q);
            let want = if inverse {
                apply_t(&m, of3(v))
            } else {
                apply(&m, of3(v))
            };
            let e = vsub(of3::<Dd>(got), want);
            let e = vdot(e, e).root().hi();
            worst = worst.max(e / (f64::EPSILON * len(v)));
        }
    }
    println!(
        "rotate: worst error {worst:.2}·EPS·|v| (bound {})",
        precise::ROT_K
    );
    assert!(worst <= precise::ROT_K / 2.0, "{worst}");
}

/// The double-double arithmetic itself, against exact rational cases.
#[test]
fn double_double_is_exact_where_it_must_be() {
    let third = Dd::of(1.0) / Dd::of(3.0);
    let back = third * Dd::of(3.0) - Dd::of(1.0);
    assert!(back.hi().abs() < 1e-31, "{back:?}");
    let two = Dd::of(2.0).root();
    let sq = two * two - Dd::of(2.0);
    assert!(sq.hi().abs() < 1e-31, "{sq:?}");
    // (1 + 2⁻⁶⁰)² − 1 = 2⁻⁵⁹ + 2⁻¹²⁰: f64 loses it, double-double keeps 2⁻⁵⁹.
    let x = Dd::of(1.0) + Dd::of(2f64.powi(-60));
    let y = x * x - Dd::of(1.0);
    assert!((y.hi() - 2f64.powi(-59)).abs() < 1e-35, "{y:?}");
}

#[test]
fn a_flat_face_gives_its_normal_and_a_tight_certificate() {
    let b = Cuboid::new(Vector::new(2.0, 0.5, 2.0));
    let pose2 = Pose::from_translation(Vector::new(500.0, 0.0, -300.0));
    let capsule = Capsule::new_y(HH, R);
    let at = Pose::from_translation(Vector::new(500.3, 0.5 + HH + R + 0.02, -300.1));
    let c = precise::contact(&at, &capsule, &pose2, &b, None).expect("certified");
    assert!((f64::from(c.dist) - 0.02).abs() < 1e-6, "{c:?}");
    assert!(
        c.dist_lo <= f64::from(c.dist) && f64::from(c.dist) - c.dist_lo < 2e-7,
        "{c:?}"
    );
    assert!(c.normal_err < 2e-6, "{c:?}");
    assert!((c.normal[1] - 1.0).abs() < 1e-12, "{c:?}");
    assert_eq!(c.feature, Feature::Face);
    // The witness is on the top face, under the capsule.
    assert!(
        (c.point.y - 0.5).abs() < 1e-5 && (c.point.x - 500.3).abs() < 1e-3,
        "{c:?}"
    );
}

/// A gap of exactly 0 (all values binary-exact): certified, with d_lo at or under 0.
#[test]
fn a_touching_capsule_is_certified_at_zero() {
    let b = Cuboid::new(Vector::new(1.0, 0.5, 1.0));
    let capsule = Capsule::new_y(0.5, 0.25);
    let at = Pose::from_translation(Vector::new(0.25, 1.25, 0.5));
    let c = precise::contact(&at, &capsule, &Pose::IDENTITY, &b, None).expect("certified");
    assert!(c.dist_lo <= 0.0 && c.dist_lo > -1e-12, "{c:?}");
    assert_eq!(c.dist, 0.0);
    assert!(c.normal_err < 1e-6, "{c:?}");
}

/// R55: the support line `dist_lo + slope·Δ − err·|Δ|` is at or under the gap at every point of
/// the capsule's move, for every class and origin distance. Checked at Δ from ±1e-4 to ±0.5 m
/// along a random direction, against the double-double reference's gap and against the
/// certificate recomputed at the second pose (its upper bound U + shift − r). Returns
/// (lines checked, failures, the least margin to the reference, the least margin to U).
fn support_lines(n: u64, seed: u64) -> (u64, u64, f64, f64) {
    let capsule = Capsule::new_y(HH, R);
    let (mut checked, mut fails, mut least_ref, mut least_up) =
        (0u64, 0u64, f64::INFINITY, f64::INFINITY);
    for (k, (name, make)) in classes().iter().enumerate() {
        let mut rng = Rng(seed + k as u64);
        let (mut done, mut tries) = (0u64, 0u64);
        while done < n {
            tries += 1;
            assert!(tries < 20 * n + 100, "{name}: cannot place the capsule");
            let origin = ORIGINS[(tries % ORIGINS.len() as u64) as usize];
            let case = make(&mut rng, origin);
            let cands = candidates(case.rp.pts.len());
            let rot = if case.upright {
                Rotation::IDENTITY
            } else {
                rng.rot(0.6)
            };
            let dir = case.dir.unwrap_or_else(|| rng.unit());
            let cap = Cap {
                centre: case.near,
                rot,
                a: pd(capsule.segment.a),
                b: pd(capsule.segment.b),
                r: f64::from(R),
            };
            let target = want_gap(&mut rng) + f64::from(R) + case.rp.round;
            let Some(c) = place(&cap, &case.rp, &cands, case.near, dir, target) else {
                continue;
            };
            let c = pd(v32(c));
            let Some(got) =
                precise::contact_at(c, rot, &capsule, &case.rp.pose2, &*case.shape, case.part)
            else {
                continue;
            };
            done += 1;
            // The move: a random direction, not the placement's.
            let mv = rng.unit();
            let (slope, err) = got.support_line(mv);
            for delta in [1e-4, -1e-4, 1e-2, -1e-2, 0.1, -0.1, 0.5, -0.5] {
                let c2 = vadd(c, vmul(mv, delta));
                let line = got.dist_lo + slope * delta - err * delta.abs();
                let cap2 = Cap { centre: c2, ..cap };
                if core64(&cap2, &case.rp, &cands) < 1e-3 {
                    // Touching or overlapping cores: the reference is not defined there.
                    continue;
                }
                let rf = reference(&cap2, &case.rp, &cands);
                checked += 1;
                // c2 = c + mv·Δ is rounded to f64 (half an ulp per component), and the reference
                // takes the rounded point: the gap there is off the line's point by at most
                // that, along any normal. 1.1e-13 m at 1,088 m.
                let c2_round: f64 = c2.iter().map(|x| x.abs() * f64::EPSILON / 2.0).sum();
                let m_ref = (rf.gap - Dd::of(line)).hi() + ref_err(&rf).0 + c2_round;
                least_ref = least_ref.min(m_ref);
                let mut bad = m_ref < 0.0;
                if let Some(g2) =
                    precise::contact_at(c2, rot, &capsule, &case.rp.pose2, &*case.shape, case.part)
                {
                    let up = g2.proof.up + g2.proof.shift - f64::from(R) - case.rp.round;
                    least_up = least_up.min(up - line + c2_round);
                    bad |= up + c2_round < line;
                }
                if bad {
                    fails += 1;
                    if fails <= 5 {
                        println!("{name} origin {origin}: Δ {delta}: line {line:.15e} over the gap {:.15e}", rf.gap.hi());
                    }
                }
            }
        }
    }
    (checked, fails, least_ref, least_up)
}

#[test]
fn the_support_line_is_a_lower_bound_along_the_move() {
    let (checked, fails, least_ref, least_up) = support_lines(60, 0x55_0000);
    println!("support lines: {checked} checked, {fails} over the gap; least margin to the reference {least_ref:.3e}, to U {least_up:.3e}");
    assert!(checked > 1000, "{checked}");
    assert_eq!(fails, 0);
}

/// R55's mutation: the slope taken from the `f32` normal instead of the certificate's u. It
/// must be caught by the same check (an `f32` normal is off by up to 2⁻²⁴ per component).
#[test]
fn a_slope_from_the_f32_normal_is_caught() {
    let capsule = Capsule::new_y(HH, R);
    let mut rng = Rng(0x55_f32);
    let mut worst = f64::NEG_INFINITY;
    for (_, make) in classes().iter().take(2) {
        for k in 0..400u64 {
            let origin = ORIGINS[(k % ORIGINS.len() as u64) as usize];
            let case = make(&mut rng, origin);
            let cands = candidates(case.rp.pts.len());
            let rot = if case.upright {
                Rotation::IDENTITY
            } else {
                rng.rot(0.6)
            };
            let dir = case.dir.unwrap_or_else(|| rng.unit());
            let cap = Cap {
                centre: case.near,
                rot,
                a: pd(capsule.segment.a),
                b: pd(capsule.segment.b),
                r: f64::from(R),
            };
            let target = 0.02 + f64::from(R) + case.rp.round;
            let Some(c) = place(&cap, &case.rp, &cands, case.near, dir, target) else {
                continue;
            };
            let c = pd(v32(c));
            let Some(got) =
                precise::contact_at(c, rot, &capsule, &case.rp.pose2, &*case.shape, case.part)
            else {
                continue;
            };
            // Tangential moves on a flat contact: the f32 slope error is not hidden by curvature.
            let n32 = pd(v32(got.normal));
            let r = rng.unit();
            let mv = unit(vsub(r, vmul(got.normal, vdot(r, got.normal))));
            for delta in [0.5, -0.5] {
                let slope32: f64 = vdot(n32, mv);
                let line = got.dist_lo + slope32 * delta;
                let cap2 = Cap {
                    centre: vadd(c, vmul(mv, delta)),
                    ..cap
                };
                if core64(&cap2, &case.rp, &cands) > 1e-3 {
                    let rf = reference(&cap2, &case.rp, &cands);
                    worst = worst.max((Dd::of(line) - rf.gap).hi());
                }
            }
        }
    }
    println!("f32-normal slope: largest line − gap {worst:.3e}");
    assert!(worst > 0.0, "the f32 slope was never caught: {worst:e}");
}

#[test]
#[ignore = "a measurement: 5,000 queries per class, 8 points each, run in release"]
fn the_support_line_is_a_lower_bound_along_the_move_10k() {
    let (checked, fails, least_ref, least_up) = support_lines(5_000, 0x55_1000);
    println!("support lines: {checked} checked, {fails} over the gap; least margin to the reference {least_ref:.3e}, to U {least_up:.3e}");
    assert_eq!(fails, 0);
}

/// R56: every face-plane line is at or under the gap along the move, for the triangle, field
/// triangle and cuboid classes at every origin distance; the two R56 mutations (the line from
/// the wrong side, the line without r) are each caught. Returns (lines checked, failures,
/// least margin, wrong-side caught, no-r caught, lines exact to 1e-9 on a flat face).
fn face_line_check(n: u64, seed: u64) -> (u64, u64, f64, u64, u64) {
    let capsule = Capsule::new_y(HH, R);
    let (mut checked, mut fails, mut least) = (0u64, 0u64, f64::INFINITY);
    let (mut wrong_caught, mut no_r_caught) = (0u64, 0u64);
    for (k, (name, make)) in classes().iter().enumerate() {
        if !(name.contains("triangle") || name.starts_with("cuboid")) {
            continue;
        }
        let mut rng = Rng(seed + k as u64);
        let (mut done, mut tries) = (0u64, 0u64);
        while done < n {
            tries += 1;
            assert!(tries < 20 * n + 100, "{name}: cannot place the capsule");
            let origin = ORIGINS[(tries % ORIGINS.len() as u64) as usize];
            let case = make(&mut rng, origin);
            let cands = candidates(case.rp.pts.len());
            let rot = if case.upright {
                Rotation::IDENTITY
            } else {
                rng.rot(0.6)
            };
            let dir = case.dir.unwrap_or_else(|| rng.unit());
            let cap = Cap {
                centre: case.near,
                rot,
                a: pd(capsule.segment.a),
                b: pd(capsule.segment.b),
                r: f64::from(R),
            };
            let target = want_gap(&mut rng).max(1e-3) + f64::from(R) + case.rp.round;
            let Some(c) = place(&cap, &case.rp, &cands, case.near, dir, target) else {
                continue;
            };
            let c = pd(v32(c));
            let lines =
                precise::face_lines(c, rot, &capsule, &case.rp.pose2, &*case.shape, case.part);
            assert!(!lines.is_empty(), "{name}: no face line");
            done += 1;
            let mv = rng.unit();
            let mut wrong = false;
            let mut no_r = false;
            for fl in &lines {
                let (slope, err) = fl.support_line(mv);
                for delta in [0.0, 1e-4, -1e-4, 1e-2, -1e-2, 0.1, -0.1, 0.5, -0.5] {
                    let c2 = vadd(c, vmul(mv, delta));
                    let cap2 = Cap { centre: c2, ..cap };
                    if core64(&cap2, &case.rp, &cands) < 1e-3 {
                        continue;
                    }
                    let rf = reference(&cap2, &case.rp, &cands);
                    let c2_round: f64 = c2.iter().map(|x| x.abs() * f64::EPSILON / 2.0).sum();
                    let slack = ref_err(&rf).0 + c2_round;
                    let line = fl.dist_lo + slope * delta - err * delta.abs();
                    checked += 1;
                    let m = (rf.gap - Dd::of(line)).hi() + slack;
                    least = least.min(m);
                    if m < 0.0 {
                        fails += 1;
                        if fails <= 5 {
                            println!("{name} origin {origin}: Δ {delta}: face line {line:.15e} over the gap {:.15e}", rf.gap.hi());
                        }
                    }
                    wrong |= (rf.gap - Dd::of(fl.wrong_side + slope * delta)).hi() + slack < 0.0;
                    no_r |= (rf.gap - Dd::of(line + f64::from(R))).hi() + slack < 0.0;
                }
            }
            wrong_caught += u64::from(wrong);
            no_r_caught += u64::from(no_r);
        }
    }
    (checked, fails, least, wrong_caught, no_r_caught)
}

#[test]
fn face_lines_are_lower_bounds_and_their_mutations_are_caught() {
    let (checked, fails, least, wrong, no_r) = face_line_check(60, 0x56_0000);
    println!("face lines: {checked} checked, {fails} over the gap, least margin {least:.3e}; wrong side caught on {wrong} queries, no r on {no_r}");
    assert!(checked > 1000, "{checked}");
    assert_eq!(fails, 0);
    assert!(wrong > 0 && no_r > 0);
}

#[test]
#[ignore = "a measurement: 5,000 queries per class, run in release"]
fn face_lines_are_lower_bounds_10k() {
    let (checked, fails, least, wrong, no_r) = face_line_check(5_000, 0x56_1000);
    println!("face lines: {checked} checked, {fails} over the gap, least margin {least:.3e}; wrong side caught on {wrong} queries, no r on {no_r}");
    assert_eq!(fails, 0);
}

/// R56: on a flat floor, a triangle's face line is the floor gap itself (to the rounding
/// budget), so a tied triangle clears with no query.
#[test]
fn a_flat_triangle_face_line_is_the_floor_gap() {
    let capsule = Capsule::new_y(HH, R);
    let mesh = TriMesh::new(
        vec![
            Vector::new(-1.0, 0.0, -1.0),
            Vector::new(1.0, 0.0, -1.0),
            Vector::new(0.0, 0.0, 1.0),
        ],
        vec![[0, 1, 2]],
    )
    .unwrap();
    let pose2 = Pose::from_translation(Vector::new(1088.0, 0.0, 1088.0));
    let c = [1088.25, f64::from(HH) + f64::from(R) + 0.02, 1088.0];
    let lines = precise::face_lines(c, Rotation::IDENTITY, &capsule, &pose2, &mesh, Some(0));
    assert_eq!(lines.len(), 1);
    assert!((lines[0].dist_lo - 0.02).abs() < 1e-12, "{lines:?}");
    assert!((lines[0].normal[1] - 1.0).abs() < 1e-15, "{lines:?}");
}

// ---------------------------------------------------------------------------------------------
// PHYS-34's golden (G5): every bit of every result field, `None` included, for every class
// `poly_of` covers, before and after the allocation removal (H11). It pins nothing on the
// default path. The capsule is placed from a point on or in the part along a random direction
// at a random distance, with no reference, so overlaps (`None`) are pinned too.

/// The golden's extra classes: a lone `Triangle`, a hull with up to 255 vertices, and a
/// compound child of every class.
fn golden_classes() -> Vec<(&'static str, Make)> {
    let mut v = classes();
    v.push(("lone triangle", |rng, origin| {
        let s = 0.2 + 2.8 * rng.next();
        let tri = [0; 3].map(|_| v32(vmul([rng.sym(), 0.3 * rng.sym(), rng.sym()], s)));
        let t = rapier3d::parry::shape::Triangle::new(tri[0], tri[1], tri[2]);
        let pts = vec![pd(t.a), pd(t.b), pd(t.c)];
        let pose2 = far_pose(rng, origin, [0.7, 0.1, -0.7]);
        solid(Box::new(t), pts, 0.0, pose2, rng)
    }));
    v.push(("hull, 255 vertices", |rng, origin| {
        let s = 0.5 + 4.5 * rng.next();
        let pts: Vec<Vector> = (0..255).map(|_| v32(vmul(rng.unit(), s))).collect();
        let hull = ConvexPolyhedron::from_convex_hull(&pts).unwrap();
        let pts = hull.points().iter().map(|p| pd(*p)).collect();
        let pose2 = far_pose(rng, origin, [-0.5, 0.3, 0.9]);
        solid(Box::new(hull), pts, 0.0, pose2, rng)
    }));
    v.push(("compound child of each class", |rng, origin| {
        let child_pose = Pose::from_parts(
            Vector::new(
                (30.0 * rng.sym()) as f32,
                (5.0 * rng.sym()) as f32,
                (30.0 * rng.sym()) as f32,
            ),
            rng.rot(3.1),
        );
        let (shape, pts, round): (SharedShape, Vec<P>, f64) =
            match rng.pick(&[0, 1, 2, 3, 4, 5, 6, 7]) {
                0 => {
                    let h = [0; 3].map(|_| 0.05 + 2.0 * rng.next());
                    let b = Cuboid::new(v32(h));
                    (SharedShape::new(b), box_pts(pd(b.half_extents)), 0.0)
                }
                1 => {
                    let hull = ConvexPolyhedron::from_convex_hull(&hull_pts(rng, 1.5, 10)).unwrap();
                    let pts = hull.points().iter().map(|p| pd(*p)).collect();
                    (SharedShape::new(hull), pts, 0.0)
                }
                2 => {
                    let r = (0.05 + 0.5 * rng.next()) as f32;
                    (SharedShape::new(Ball::new(r)), vec![[0.0; 3]], f64::from(r))
                }
                3 => {
                    let c = Capsule::new_y(0.6, 0.2);
                    let pts = vec![pd(c.segment.a), pd(c.segment.b)];
                    (SharedShape::new(c), pts, f64::from(c.radius))
                }
                4 => {
                    let tri = [0; 3].map(|_| v32(vmul(rng.unit(), 1.5)));
                    let t = rapier3d::parry::shape::Triangle::new(tri[0], tri[1], tri[2]);
                    let pts = vec![pd(t.a), pd(t.b), pd(t.c)];
                    (SharedShape::new(t), pts, 0.0)
                }
                5 => {
                    let h = [0; 3].map(|_| 0.05 + 2.0 * rng.next());
                    let b = RoundCuboid {
                        inner_shape: Cuboid::new(v32(h)),
                        border_radius: (0.01 + 0.2 * rng.next()) as f32,
                    };
                    let pts = box_pts(pd(b.inner_shape.half_extents));
                    let round = f64::from(b.border_radius);
                    (SharedShape::new(b), pts, round)
                }
                6 => {
                    let hull = ConvexPolyhedron::from_convex_hull(&hull_pts(rng, 1.5, 10)).unwrap();
                    let pts = hull.points().iter().map(|p| pd(*p)).collect();
                    let b = RoundConvexPolyhedron {
                        inner_shape: hull,
                        border_radius: (0.01 + 0.2 * rng.next()) as f32,
                    };
                    let round = f64::from(b.border_radius);
                    (SharedShape::new(b), pts, round)
                }
                _ => {
                    let pts: Vec<Vector> = (0..255).map(|_| v32(vmul(rng.unit(), 2.0))).collect();
                    let hull = ConvexPolyhedron::from_convex_hull(&pts).unwrap();
                    let pts = hull.points().iter().map(|p| pd(*p)).collect();
                    (SharedShape::new(hull), pts, 0.0)
                }
            };
        let filler = SharedShape::new(Ball::new(0.1));
        let compound = Compound::new(vec![(Pose::IDENTITY, filler), (child_pose, shape)]);
        let pose2 = far_pose(rng, origin, [0.7, 0.0, 0.7]);
        let mut c = solid(Box::new(compound), pts, round, pose2, rng);
        let in_compound = |p: P| world_of(&child_pose, p);
        let mid = vmul(
            c.rp.pts
                .iter()
                .fold([0.0; 3], |s, p| vadd(s, in_compound(*p))),
            1.0 / c.rp.pts.len() as f64,
        );
        c.near = world_of(&pose2, mid);
        c.part = Some(1);
        c
    }));
    v
}

/// Every field of one result, as bit patterns, into `h`; one marker byte for `None`.
fn golden_bits(h: &mut blake3::Hasher, got: Option<&precise::Certified>) {
    let Some(c) = got else {
        h.update(&[0xff]);
        return;
    };
    h.update(&[0x01]);
    let mut put = |x: f64| {
        h.update(&x.to_bits().to_le_bytes());
    };
    put(f64::from_bits(u64::from(c.dist.to_bits())));
    put(c.dist_lo);
    c.normal.iter().for_each(|x| put(*x));
    put(c.normal_err);
    [c.point.x, c.point.y, c.point.z]
        .iter()
        .for_each(|x| put(f64::from_bits(u64::from(x.to_bits()))));
    let p = &c.proof;
    p.u.iter().for_each(|x| put(*x));
    put(p.l);
    put(p.pad);
    put(p.shift);
    put(p.up);
    p.lc.iter().for_each(|x| put(*x));
    let feature = match c.feature {
        Feature::Vertex => 0u8,
        Feature::Edge => 1,
        Feature::Face => 2,
    };
    let stop = match c.stop {
        Stop::Converged => 0u8,
        Stop::Repeat => 1,
        Stop::NoProgress => 2,
        Stop::Flat => 3,
        Stop::Cap => 4,
    };
    h.update(&[feature, stop, u8::from(p.fine), u8::from(p.polish_open)]);
    h.update(&c.iters.to_le_bytes());
}

/// The golden's digest per class, and how many results were `None`, at `n` queries per class.
fn golden(n: u64) -> Vec<(&'static str, String, u64)> {
    let capsule = Capsule::new_y(HH, R);
    golden_classes()
        .into_iter()
        .enumerate()
        .map(|(k, (name, make))| {
            let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ (k as u64 + 1));
            let mut h = blake3::Hasher::new();
            let mut none = 0;
            for i in 0..n {
                let origin = ORIGINS[(i % ORIGINS.len() as u64) as usize];
                let case = make(&mut rng, origin);
                let rot = if case.upright {
                    Rotation::IDENTITY
                } else {
                    rng.rot(0.6)
                };
                let dir = case.dir.unwrap_or_else(|| rng.unit());
                let m = -0.05 + 2.5 * rng.next() + f64::from(R) + case.rp.round;
                let centre = v32(vadd(case.near, vmul(dir, m)));
                let got = precise::contact_at(
                    pd(centre),
                    rot,
                    &capsule,
                    &case.rp.pose2,
                    &*case.shape,
                    case.part,
                );
                none += u64::from(got.is_none());
                golden_bits(&mut h, got.as_ref());
            }
            (name, h.finalize().to_hex()[..32].to_string(), none)
        })
        .collect()
}

fn golden_check(n: u64, want: &[&str]) {
    golden_on(true, n, want);
}

/// The golden at `n` queries per class, on the paths as cut (`cut`) or on the production paths
/// with GJK for every part (PHYS-41's, `phys39` on).
fn golden_on(cut: bool, n: u64, want: &[&str]) {
    let closed_off = crate::faults::set_phys39_off(true);
    let got = golden_paths(cut, n);
    crate::faults::set_phys39_off(closed_off);
    golden_assert(if cut { "as cut" } else { "production" }, n, &got, want);
}

/// The golden's digests on the paths as cut (`cut`) or on the production paths, PHYS-39's
/// closed form as the thread has it.
fn golden_paths(cut: bool, n: u64) -> Vec<(&'static str, String, u64)> {
    let was = precise::AS_CUT.with(|c| c.replace(cut));
    let got = golden(n);
    precise::AS_CUT.with(|c| c.set(was));
    got
}

fn golden_assert(paths: &str, n: u64, got: &[(&'static str, String, u64)], want: &[&str]) {
    for (name, hex, none) in got {
        println!("golden {paths} {n} {name}: {hex} ({none} None)");
    }
    let hexes: Vec<&str> = got.iter().map(|g| g.1.as_str()).collect();
    assert_eq!(
        hexes, want,
        "the golden on the {paths} paths moved at {n} queries per class"
    );
}

/// The digests cut on main before H11 (G5), at 500 queries per class.
const GOLDEN_500: &[&str] = &[
    "7caf800db5d4be1ada1d05f0dac002b1",
    "4557a8bc0da03abfdb30f95f27479b2d",
    "f25e5b67c65831edab96dcb55f2c7562",
    "4be87a3cf82188f768f940e46fb38bb3",
    "c66d854b847daf8db0a98932c9ac3b2b",
    "83e95e509cfafd2523d054427cdceaaa",
    "b494ba4fa77ee7d01d68489ecc17a0b7",
    "cc6664dd783d30f03b9399c136477e03",
    "2903210d7e4363980a53244c62088246",
    "71598e006fd0320018d0859a977e2e20",
    "94eb6f068608e854b2d710bab766b291",
    "f86aaaa0aa4e6fa26012868a86faa471",
    "65f877d1a3025b1e35a92fde9d96664a",
    "2b2badeeeeaf5b76a6549847481cf691",
    "da8d79d8a404c43cf9d0d61cf872caf8",
    "7b055e8e0e6e6f1dd9e095debeb6a9e1",
    "96ca4771d87703b8ae7b0a10e25ea293",
    "20a89e5421935ca5ea1cd17e7e651058",
    "21578957e3704723aaf714dd3c1457b6",
];

/// The same at 10⁵ per class.
const GOLDEN_100K: &[&str] = &[
    "46c44b94d59106e1c0bb4c40050d66c1",
    "9e2d45d3fed5e145e8712854f5f586e5",
    "151c95414a8907cfd0d6a27293eed92f",
    "13fa432caf8e640b8883c974e878694e",
    "151a2bc4941eee35b339f2d04788d189",
    "9cddd242b67cab89be5bec739178cb52",
    "18bc7705ce514c41c0903c16992440ea",
    "2c147ffaee8068cf0b97f70d1980c1b7",
    "a511bd35cec68a1f3b30b0c868d618cc",
    "67435d7f711158112fee18bf02254057",
    "25e7846060ca49f2652c782e864886e8",
    "54c529c6339774c57a6e9e6432612f09",
    "1e75f340a2af12c9c55c50a6bb2740ca",
    "2d7172a111974952842a335d00887a3f",
    "3e8ba75d677ddeadbe7bce75e7549663",
    "9e9a7f9d77e6d8de002920bf2f93e7b9",
    "48a584a24a37e404eccb9ea27434f684",
    "9c26d0ef7f90f65e0666c939dbbf86b1",
    "a6242575ff8058e92ac667f31832bcf1",
];

#[test]
fn phys34_golden_quick() {
    golden_check(500, GOLDEN_500);
}

#[test]
#[ignore = "a measurement: 10⁵ queries per class, run in release"]
fn phys34_golden() {
    golden_check(100_000, GOLDEN_100K);
}

// PHYS-41 (N11 of the PHYS-34 done ruling): the same digests on the production paths (the
// warm start, G1, and G2's `f64` U with the double-double polish and U where they are needed),
// so a later change sees any bit change in what the engine runs, not only on the paths as cut.
// Cut at PHYS-41's head; a change that moves them on purpose re-cuts them and says why.

/// The production-path digests at 500 queries per class.
const PRODUCTION_500: &[&str] = &[
    "247b222edae67992300fb870981e3907",
    "637c8989743a7dbbd65db7bb50769a1a",
    "177f1f69195da05e996ec626e92b3790",
    "50929c94eb69f3f2dde1a848715a2398",
    "5ee7b9e8f35e2c40a4e92cf7a117c011",
    "c55712794b0a6c8b2c301cea1d10cf53",
    "7011f1d800d7ba18b6b6a710de1efbea",
    "63e33c2a923dcdbf265bd93d609dc013",
    "e41531b6aabb53ba0301949ae0f06c37",
    "029671954add0a118e9addc832b60a68",
    "4fd1da9b68aab34a05ac456434a101fc",
    "aefc7baadca30f5a8780f85fc570d402",
    "655aff708a3676d275684d092c52b775",
    "8660fbd5153f1856700b92c2244d39e2",
    "d1b3d40eb3c256b07f4a8184ac3ca355",
    "c6098d25882eb5129a51dccdc5045d49",
    "06484c65fc060d59cd311ec93c79a115",
    "ea3e29633cb9b2bd57db5a0dca948f75",
    "3c0c75bb2ce8e762143fe258cffbb127",
];

/// The same at 10⁵ per class.
const PRODUCTION_100K: &[&str] = &[
    "debc0b6ed16674d7cd0189f82a1af5db",
    "ff98ce1e52e17b13446db0eb941aa93b",
    "df2f45715162fbe7bfd2d1d05e534e2a",
    "5d253e91516d1a50c6bb894f8a8fa119",
    "e8a067bbb6a39d5d28ec009bab76d139",
    "0cb5983c44db88ae87dde2ac2c0f7cb6",
    "79bae8340573cb25bf00d9bb81fb9ced",
    "7631be3ebdb9010ba1991caf273ed417",
    "ca728efd4d50a7a7e8433342de3e7e78",
    "477538e4e6096e1739a6fd56854fd1e1",
    "6ca5a225caf78eb295c708ca266d9645",
    "55bdf42a9c3080fec197aa38a6673fa4",
    "900b14d332b1fc444f11d92b76376e36",
    "3953a03f852e5c63dcde45d8c00200e3",
    "76d77cd987738503cd262de3f7b708e8",
    "e2000ef0b5a139b0f681780e4aa2d9bf",
    "95a2932b3a9f9fa8183f7835a059ff21",
    "933f4a9cff0b68b667be7cb7c3376a57",
    "1d1875f92d984d3bc78e3c9473604a8a",
];

#[test]
fn phys41_production_golden_quick() {
    golden_on(false, 500, PRODUCTION_500);
}

#[test]
#[ignore = "a measurement: 10⁵ queries per class, run in release"]
fn phys41_production_golden() {
    golden_on(false, 100_000, PRODUCTION_100K);
}

// PHYS-39: the production paths with the closed forms: a capsule or ball part, and a cuboid
// (round or not, not a compound's child) whose face region holds the capsule's segment. Only
// the classes that hold one move from PHYS-41's digests (the three cuboid classes, the capsule,
// the ball, the round cuboid and the two compound classes, whose children include capsules and
// balls); every other class is bit for bit PHYS-41's. Cut at PHYS-39's head.

/// The classes PHYS-39's closed forms reach, by their index in the golden.
const PHYS39_MOVED: [usize; 8] = [6, 7, 8, 11, 12, 13, 15, 18];

/// The production digests with the closed form, at 500 queries per class.
const PHYS39_500: &[&str] = &[
    "247b222edae67992300fb870981e3907",
    "637c8989743a7dbbd65db7bb50769a1a",
    "177f1f69195da05e996ec626e92b3790",
    "50929c94eb69f3f2dde1a848715a2398",
    "5ee7b9e8f35e2c40a4e92cf7a117c011",
    "c55712794b0a6c8b2c301cea1d10cf53",
    "e4a38bd7170ab382ae69d427641e2347",
    "1f46e84142bae5d8d8edd52fcdc61416",
    "4e4c02ccda16bc724f5764f20a6a4b76",
    "029671954add0a118e9addc832b60a68",
    "4fd1da9b68aab34a05ac456434a101fc",
    "d6e3a0f2b111048917b93a4423cb7c2a",
    "2543cb92817113a3506c22c3459cea98",
    "f4907aa38362cf8861602ed43c428850",
    "d1b3d40eb3c256b07f4a8184ac3ca355",
    "08440c63178b9133b8b8f4e42952acf1",
    "06484c65fc060d59cd311ec93c79a115",
    "ea3e29633cb9b2bd57db5a0dca948f75",
    "33571ffa352feded4d06b6b6587708d7",
];

/// The same at 10⁵ per class.
const PHYS39_100K: &[&str] = &[
    "debc0b6ed16674d7cd0189f82a1af5db",
    "ff98ce1e52e17b13446db0eb941aa93b",
    "df2f45715162fbe7bfd2d1d05e534e2a",
    "5d253e91516d1a50c6bb894f8a8fa119",
    "e8a067bbb6a39d5d28ec009bab76d139",
    "0cb5983c44db88ae87dde2ac2c0f7cb6",
    "63687e993af31a4d0c59df9dc799fc98",
    "3978caf0d7ca21905e29bc28e2f2b50e",
    "ee975c7c868fad5c9cb620f0deefe146",
    "477538e4e6096e1739a6fd56854fd1e1",
    "6ca5a225caf78eb295c708ca266d9645",
    "f116a27a34f454a8c9e8b4d0370e210f",
    "5186c0b8becb5d7444e1a1df6ca2a0e0",
    "2d871672012466693e6ad3211443c93f",
    "76d77cd987738503cd262de3f7b708e8",
    "41618ac771112827fa9cadf8c6482331",
    "95a2932b3a9f9fa8183f7835a059ff21",
    "933f4a9cff0b68b667be7cb7c3376a57",
    "7be37bd7badf6f4db2a680b932e4b9d1",
];

fn phys39_golden(n: u64, want: &[&str], gjk: &[&str]) {
    let got = golden_paths(false, n);
    for (name, hex, none) in &got {
        println!("golden production, PHYS-39 {n} {name}: {hex} ({none} None)");
    }
    for (k, ((name, hex, _), old)) in got.iter().zip(gjk).enumerate() {
        assert_eq!(
            hex != old,
            PHYS39_MOVED.contains(&k),
            "{name}: the closed forms move exactly the classes they reach"
        );
    }
    golden_assert("production, PHYS-39", n, &got, want);
}

#[test]
fn phys39_production_golden_quick() {
    phys39_golden(500, PHYS39_500, PRODUCTION_500);
}

#[test]
#[ignore = "a measurement: 10⁵ queries per class, run in release"]
fn phys39_production_golden() {
    phys39_golden(100_000, PHYS39_100K, PRODUCTION_100K);
}

/// G8's fifth mutant: the hull buffer not cleared on take keeps the last query's points, which
/// moves the golden of every class with a hull of more than eight points.
#[test]
fn phys34_a_stale_hull_buffer_is_caught() {
    let cut = precise::AS_CUT.with(|c| c.replace(true));
    let was = precise::BUFFER_MUTANT.with(|c| c.replace(1));
    let got = golden(200);
    precise::BUFFER_MUTANT.with(|c| c.set(was));
    let clean = golden(200);
    precise::AS_CUT.with(|c| c.set(cut));
    let moved: Vec<&str> = got
        .iter()
        .zip(&clean)
        .filter(|(a, b)| a.1 != b.1)
        .map(|(a, _)| a.0)
        .collect();
    println!("stale buffer moved: {moved:?}");
    assert!(moved.contains(&"hull, 255 vertices") && moved.contains(&"hull, at the 10 m cap"));
}

/// G8's path mutants, as amended by the PR 507 review (e): 4 the double-double polish skipped
/// where |v| − L exceeds TIGHT_PADS pads, 5 its trigger back at 4·pad, 6 U in `f64` with the size
/// term, 8 the pad cut to a 32nd, 9 TIGHT_PADS back at 2 (caught at 10⁵ per class, not 10⁴):
/// each must fail a bar. 3, the pad halved, is an expected survivor: it must pass every bar,
/// L's residual within half the halved pad, and the run prints that residual (N6). 7 (U always
/// in double-double) and 0 (the head) must pass every bar. A measurement at 10⁴ per class
/// (`EUC_PHYS34_N`; `EUC_PHYS32_ONLY` for some classes), ignored in the suite;
/// `EUC_PHYS34_MUTANT` picks one.
#[test]
#[ignore = "a measurement: G8's path mutants through the bars, run in release"]
fn phys34_path_mutants() {
    let m: u8 = std::env::var("EUC_PHYS34_MUTANT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let n: u64 = std::env::var("EUC_PHYS34_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10_000);
    let was = precise::PATH_MUTANT.with(|c| c.replace(m));
    let (fails, worst_l) = bar_fails(n, 0, 0);
    precise::PATH_MUTANT.with(|c| c.set(was));
    println!("mutant {m}: {fails:#?}");
    match m {
        3 => {
            println!(
                "mutant 3, an expected survivor: largest L residual {worst_l:.3} of the halved pad ({:.3} of the full pad)",
                worst_l / 2.0
            );
            assert!(fails.is_empty(), "mutant 3 failed a bar: {fails:#?}");
        }
        0 | 7 => assert!(fails.is_empty(), "mode {m} failed a bar: {fails:#?}"),
        _ => assert!(!fails.is_empty(), "mutant {m} was not caught"),
    }
}
