//! PHYS-32: the core contact query's precise mode, with a certificate (R31 of
//! `reviews/phys25-prb-measurement-plan-review.md`, Addendum 4, amended by
//! `reviews/phys32-pr480-review.md`, H1 to H4).
//!
//! The default query stops when its distance is good to its tolerance Δ. A closest-point iterate
//! that good in distance can be off by about √(2Δ/D) in direction at core distance D: 8.9e-4 rad
//! for a triangle whose gap agreed to 1e-7 (`ci-logs/phys25-prb-measure-m1-m5.log`). The default
//! normal meets its 0.1° contract. A caller that uses the normal as the gap's gradient in a
//! proof needs a bound on that error, and this mode gives one with every result.
//!
//! **The frame.** Everything is computed in the part's own axes (a compound's axes for a
//! compound child), with the capsule's centre as origin, in `f64`, from the same `f32` inputs the
//! default mode reads. The capsule's centre goes in once, as `lc` = R₂⁻¹(c − t₂); the segment's
//! ends go in as R₂⁻¹R_c·a with no large number in them; a part point p becomes p − `lc`. The
//! rounding of `lc` is therefore one shift `e` common to the whole part (rigid), and every other
//! rounding is a few ulps of the local sizes. See [`Frame`] for the budget, operation by
//! operation.
//!
//! **The certificate.** GJK runs on the Minkowski difference C = S − P to a relative tolerance.
//! With u the unit of its final iterate, L = min over S of u·s − max over P of u·p is computed
//! from the two support functions exactly, and every point c of C has u·c ≥ L. So, with c* the
//! closest point of C and d* = |c*|:
//! - d* ≥ L, for any u; the gap is at least `dist_lo` = L − pad − |e| − r;
//! - if some point of C has length at most U, then d* ≤ U, and since u·c* ≥ L,
//!   cos∠(u, c*) ≥ L/U, so |u − ĉ*| ≤ √(2(U − L)/U) (the chord). U is the length of a real
//!   convex combination of simplex vertices (H2), never the plane projection GJK steps by.
//!
//! The chord is what a caller needs (the error in a slope per unit of travel), so it is returned
//! as `normal_err` in place of an angle (H3). The common shift `e` is added to it as 2|e|/L: the
//! direction x − π_C(x) is 1-Lipschitz in x, so its unit changes by at most 2|e|/L under a
//! translation of the part by `e`, which keeps that term linear in |e|, not under a square root.
//!
//! A part this mode does not cover, touching or overlapping cores, or any non-finite value
//! (H1) gives `None`; the caller falls back to bounds from values.
//!
//! Opt-in only: nothing on the default path calls it, so no default result moves (R33). The
//! module keeps to the local frame's rule: `+ − × ÷ sqrt` and conversions only, never fused to a
//! multiply-add, so every result is the same on every target.

// Its caller is PHYS-25 PR B's mover, which lands after this WP. The expectation turns into an
// error the moment PR B calls the module, so it removes itself.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the caller is PHYS-25 PR B's mover")
)]

use std::cell::Cell;
use std::ops::Deref;

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::shape::{Capsule, Shape};

use super::{add, cross, d, f, rotate, sub, D3};

const EPS: f64 = f64::EPSILON;

/// The pads U − L may reach before the direction is polished or U is taken in double-double: the
/// tightness bar's 2, less half a pad kept back (`certify`). A proof constant, not a setting.
const TIGHT_PADS: f64 = 1.5;

/// GJK stops when |v|² − v·w ≤ `REL_TOL`·|v|². A proof constant (R31(e)), not a setting.
pub(crate) const REL_TOL: f64 = 1e-14;

/// Iterations before GJK gives up; the result is still certified, only looser.
pub(crate) const MAX_ITER: u32 = 64;

/// The error of [`rotate`] (`local_frame.rs`) in units of `EPS·|v|`, Euclidean, for any `f32`
/// quaternion: the normalisation (a sum of four squares and a square root, 3ε relative), the
/// normalised components (4ε relative), t = 2u×v (12ε|v| per component, |t| ≤ 2|v|), u×t
/// (29ε|v|), and the three-term sum (22ε|v| for w·t, 10ε|v| for the two additions): 61ε|v| per
/// component with ε = `EPS`/2, so 31·`EPS`·|v| per component and 54·`EPS`·|v| in length.
/// `rotation_error_is_within_its_bound` checks it against a double-double rotation.
pub(crate) const ROT_K: f64 = 64.0;

/// R55: the support line's slope error per unit of |dir|, in units of `EPS`. The reported
/// `normal` is R₂u computed by [`rotate`] (`ROT_K`·EPS·|u| off the exact R₂u), its dot product
/// with `dir` rounds by under 2·EPS·|dir|, and u is off unit length by at most 4·EPS, which the
/// first pose's `pad` covers there and which moves L by at most 4·EPS·|dir|·|Δ| more along the
/// move: (`ROT_K` + 8)·EPS in all. A proof constant, not a setting.
pub(crate) const SLOPE_PAD: f64 = (ROT_K + 8.0) * EPS;

/// Rounding added to the normal error: the reported normal is R₂u, with |u| off 1 by 4ε and
/// the rotation off by `ROT_K`·ε, plus the few ulps of the chord's own square root and
/// division (a relative error of 4ε on a value at most 2).
const NORMAL_PAD: f64 = 1e-13;

/// How the iteration ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// |v|² − v·w within the tolerance.
    Converged,
    /// The new support pair is already in the simplex.
    Repeat,
    /// The new simplex's nearest point is no nearer.
    NoProgress,
    /// A tetrahedron about the origin while |v| is far from 0: rounding in a flat simplex.
    Flat,
    /// The iteration cap.
    Cap,
}

/// The closest feature of the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feature {
    Vertex,
    Edge,
    Face,
}

/// What the certificate was computed from, for the tests that check its arithmetic.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Proof {
    /// The direction u, in the part's (or compound's) axes.
    pub u: D3,
    /// L along u, as computed.
    pub l: f64,
    /// The non-rigid rounding bound.
    pub pad: f64,
    /// The bound on the common shift |e|.
    pub shift: f64,
    /// U plus the pad: the upper bound on the shifted part's core distance.
    pub up: f64,
    /// Whether the double-double path ran, and whether its polish ended still raising L.
    pub fine: bool,
    pub polish_open: bool,
    /// Whether U was taken in double-double (outside the golden's digest).
    pub dd_upper: bool,
    /// The capsule's centre in the part's (or compound's) axes, as computed.
    pub lc: D3,
}

/// A certified contact: the gap from the capsule's surface to the part's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Certified {
    /// The final iterate's |v| − r, rounded to `f32`. It agrees with the default mode's gap to
    /// that mode's tolerance, not bit for bit.
    pub dist: f32,
    /// The same gap in `f64` (PHYS-31 orders a composite's parts by it: two parts' gaps can
    /// differ by far less than an `f32` step).
    pub dist64: f64,
    /// A certified lower bound on the true gap.
    pub dist_lo: f64,
    /// The unit normal out of the part towards the capsule, world axes, `f64`: R₂u, the
    /// direction u the certificate's L was evaluated along, rotated to world axes. The support
    /// line ([`Certified::support_line`]) takes its slope from it.
    pub normal: D3,
    /// A certified bound on |`normal` − n*|, n* the gap's gradient in the capsule's position
    /// (a unit vector): the chord, at most 2·sin of half the angle between them.
    pub normal_err: f64,
    /// The witness on the part's surface, world.
    pub point: Vector,
    /// R168: a point of the part relative to the capsule's centre, world axes, `f64`: the core
    /// witness (a convex combination of the part's points) moved `round` towards the capsule
    /// along u. It is formed in the query's frame, which holds no large number, so its error
    /// is `lc`'s rigid shift, the points' rounding and the rotation's: each ε-sized times the
    /// part's size or the centre's distance from the part's origin, under 1e-12 at sizes and
    /// coordinates up to a few km. The mover's upper bound on the gap along a move uses it.
    pub witness_rel: D3,
    pub feature: Feature,
    /// GJK's iterations and how it ended.
    pub iters: u32,
    pub stop: Stop,
    #[cfg(test)]
    pub proof: Proof,
}

impl Certified {
    /// R55: the certificate's support line along a translation of the capsule by `dir`
    /// (world, any length): (slope, slope error), such that for every real Δ the gap at
    /// `centre + dir·Δ` is at least `dist_lo + slope·Δ − err·|Δ|`.
    ///
    /// L(u) = min over the segment of u·s − max over the part of u·p, and a translation of the
    /// capsule by w moves every segment point by R₂⁻¹w and no part point, so L moves by exactly
    /// u·R₂⁻¹w = (R₂u)·w. Every other term of `dist_lo` (the pads, the shift, r) is a constant
    /// of the query. No convexity and no bound on |u − n*| is used: the line holds for the u
    /// the certificate was computed with, whatever its error as a normal.
    pub(crate) fn support_line(&self, dir: D3) -> (f64, f64) {
        let slope = dot(self.normal, dir);
        (slope, SLOPE_PAD * norm(dir) * (1.0 + 1e-12))
    }
}

/// GJK's tolerance and cap: [`Tuning::DEFAULT`] everywhere but the tests that loosen the
/// certificate on purpose (H6). Proof constants, not settings.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tuning {
    pub rel_tol: f64,
    pub max_iter: u32,
}

impl Tuning {
    pub(crate) const DEFAULT: Tuning = Tuning {
        rel_tol: REL_TOL,
        max_iter: MAX_ITER,
    };
}

/// At most `N` values, in a fixed array (H11: the query allocates nothing).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Few<T: Copy, const N: usize> {
    a: [T; N],
    n: usize,
}

impl<T: Copy + Default, const N: usize> Few<T, N> {
    fn new() -> Self {
        Few {
            a: [T::default(); N],
            n: 0,
        }
    }

    fn one(x: T) -> Self {
        let mut f = Few::new();
        f.push(x);
        f
    }

    fn push(&mut self, x: T) {
        self.a[self.n] = x;
        self.n += 1;
    }

    /// Drops the first value, keeping the others in order.
    fn remove_first(&mut self) {
        self.a.copy_within(1..self.n, 0);
        self.n -= 1;
    }
}

impl<'a, T: Copy, const N: usize> IntoIterator for &'a Few<T, N> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.a[..self.n].iter()
    }
}

impl<T: Copy, const N: usize> Deref for Few<T, N> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.a[..self.n]
    }
}

/// A part's points in its own axes: up to three held here (a triangle, a capsule's segment, a
/// ball's centre), a cuboid's eight corners made from its half extents as they are read, or a
/// hull's own `f32` points, read where they are. Kept small, so building and moving a part
/// costs little (PHYS-41: the ball's query had paid for copying eight points it did not use).
#[derive(Clone, Copy)]
enum Src<'a> {
    Fixed([D3; 3], usize),
    Cuboid(D3),
    Hull(&'a [Vector]),
}

/// A convex part as points in its own axes and a rounding radius: its support is the points'.
/// A compound child also carries its pose in the compound.
struct Poly<'a> {
    pts: Src<'a>,
    round: f64,
    child: Option<(Rotation, D3)>,
}

impl Poly<'_> {
    fn len(&self) -> usize {
        match self.pts {
            Src::Fixed(_, n) => n,
            Src::Cuboid(_) => 8,
            Src::Hull(h) => h.len(),
        }
    }

    /// Point `i`, `f64`: the `f32` value taken exactly.
    fn at(&self, i: usize) -> D3 {
        match self.pts {
            Src::Fixed(ref a, _) => a[i],
            // Corner `i`: bit j of i picks +h or −h on axis j.
            Src::Cuboid(h) => [0, 1, 2].map(|j| if i >> j & 1 == 1 { h[j] } else { -h[j] }),
            Src::Hull(h) => d(h[i]),
        }
    }

    fn iter(&self) -> impl Iterator<Item = D3> + '_ {
        (0..self.len()).map(|i| self.at(i))
    }
}

fn fixed(pts: &[D3]) -> Src<'static> {
    let mut a = [[0.0; 3]; 3];
    a[..pts.len()].copy_from_slice(pts);
    Src::Fixed(a, pts.len())
}

thread_local! {
    /// A hull's points in the query's frame, reused (G4): taken out while a [`Frame`] holds
    /// them and cleared on take, so a nested query cannot alias them and none sees stale ones.
    static HULL_PTS: Cell<Vec<D3>> = const { Cell::new(Vec::new()) };
}

// PHYS-34's G8 mutants of the hull buffer: 1 does not clear it on take, 2 does not put it
// back. Always 0 outside the mutation runs.
#[cfg(feature = "test-faults")]
thread_local! {
    pub(crate) static BUFFER_MUTANT: Cell<u8> = const { Cell::new(0) };
}

// PHYS-34's G8 path mutants: 3 the shared pad halved on every path (an expected survivor: the
// pad's observed use is 0.038 of it at 10⁵, PR 507 review N6), 4 the double-double polish
// skipped where |v| − L exceeds TIGHT_PADS pads, 5 the polish's trigger back at 4·pad, 6 U
// taken in `f64` with the size term, 7 U always in double-double (for its cost and its bars,
// not a fault), 8 the shared pad cut to a 32nd, 9 TIGHT_PADS back at 2 for both the polish and
// the `f64` U.
// Always 0 outside the mutation runs.
#[cfg(test)]
thread_local! {
    pub(crate) static PATH_MUTANT: Cell<u8> = const { Cell::new(0) };
}

fn path_mutant() -> u8 {
    #[cfg(test)]
    {
        PATH_MUTANT.with(Cell::get)
    }
    #[cfg(not(test))]
    {
        0
    }
}

fn buffer_mutant() -> u8 {
    #[cfg(feature = "test-faults")]
    {
        BUFFER_MUTANT.with(Cell::get)
    }
    #[cfg(not(feature = "test-faults"))]
    {
        0
    }
}

#[cfg(test)]
thread_local! {
    /// The paths as G5's golden was cut (before G2 and G1): the double-double path also
    /// whenever the part reaches past 16|v|, and no warm start. So the golden keeps pinning the
    /// storage (H11) while the paths change on purpose.
    pub(crate) static AS_CUT: Cell<bool> = const { Cell::new(false) };
}

fn as_cut() -> bool {
    #[cfg(test)]
    {
        AS_CUT.with(Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// The hull buffer while a [`Frame`] holds it; put back on drop.
struct HullBuf(Vec<D3>);

impl HullBuf {
    fn take() -> HullBuf {
        let mut v = HULL_PTS.take();
        if buffer_mutant() != 1 {
            v.clear();
        }
        HullBuf(v)
    }
}

impl Drop for HullBuf {
    fn drop(&mut self) {
        if buffer_mutant() != 2 {
            HULL_PTS.set(std::mem::take(&mut self.0));
        }
    }
}

/// A [`Frame`]'s part points: in a fixed array for up to three (a ball, capsule or triangle),
/// else in the hull buffer (a cuboid's eight corners too). Room for eight inline made every
/// frame clear and move 192 bytes, which cost a ball's query about 10 ns (PHYS-42); a cuboid
/// measures the same from the warm buffer.
enum Pts {
    Small([D3; 3], usize),
    Hull(HullBuf),
}

impl Pts {
    fn with_room(n: usize) -> Pts {
        if n <= 3 {
            Pts::Small([[0.0; 3]; 3], 0)
        } else {
            Pts::Hull(HullBuf::take())
        }
    }

    fn push(&mut self, p: D3) {
        match self {
            Pts::Small(a, n) => {
                a[*n] = p;
                *n += 1;
            }
            Pts::Hull(h) => h.0.push(p),
        }
    }
}

#[cfg(test)]
impl Pts {
    fn of(pts: &[D3]) -> Pts {
        let mut p = Pts::with_room(pts.len());
        pts.iter().for_each(|x| p.push(*x));
        p
    }
}

#[cfg(test)]
impl Clone for Pts {
    fn clone(&self) -> Pts {
        Pts::of(self)
    }
}

impl Deref for Pts {
    type Target = [D3];
    fn deref(&self) -> &[D3] {
        match self {
            Pts::Small(a, n) => &a[..*n],
            Pts::Hull(h) => &h.0,
        }
    }
}

/// One vertex of the simplex: the point of C and where it came from.
#[derive(Clone, Copy, Default)]
struct Vert {
    c: D3,
    s: usize,
    p: usize,
}

fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn scale(a: D3, k: f64) -> D3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn norm(a: D3) -> f64 {
    dot(a, a).sqrt()
}

fn tri(t: rapier3d::parry::shape::Triangle) -> Src<'static> {
    fixed(&[d(t.a), d(t.b), d(t.c)])
}

/// `shape` (or its part `part`) as points in its own axes, `f64`, or `None` for a shape the
/// mode does not cover.
fn poly_of(shape: &dyn Shape, part: Option<u32>) -> Option<Poly<'_>> {
    fn plain(pts: Src<'_>, round: f64) -> Option<Poly<'_>> {
        Some(Poly {
            pts,
            round,
            child: None,
        })
    }
    if let Some(i) = part {
        if let Some(mesh) = shape.as_trimesh() {
            if i as usize >= mesh.indices().len() {
                return None;
            }
            return plain(tri(mesh.triangle(i)), 0.0);
        }
        if let Some(field) = shape.as_heightfield() {
            return plain(tri(field.triangle_at_id(i)?), 0.0);
        }
        if let Some(compound) = shape.as_compound() {
            let (pose, child) = compound.shapes().get(i as usize)?;
            let p = poly_of(&**child, None)?;
            return Some(Poly {
                child: Some((pose.rotation, d(pose.translation))),
                ..p
            });
        }
        if i != 0 {
            return None;
        }
    }
    if let Some(t) = shape.as_triangle() {
        return plain(tri(*t), 0.0);
    }
    if let Some(b) = shape.as_cuboid() {
        return plain(Src::Cuboid(d(b.half_extents)), 0.0);
    }
    if let Some(h) = shape.as_convex_polyhedron() {
        return plain(Src::Hull(h.points()), 0.0);
    }
    if let Some(c) = shape.as_capsule() {
        return plain(
            fixed(&[d(c.segment.a), d(c.segment.b)]),
            f64::from(c.radius),
        );
    }
    if let Some(b) = shape.as_ball() {
        return plain(fixed(&[[0.0; 3]]), f64::from(b.radius));
    }
    if let Some(s) = shape.as_round_cuboid() {
        let mut p = poly_of(&s.inner_shape, None)?;
        p.round += f64::from(s.border_radius);
        return Some(p);
    }
    if let Some(s) = shape.as_round_convex_polyhedron() {
        let mut p = poly_of(&s.inner_shape, None)?;
        p.round += f64::from(s.border_radius);
        return Some(p);
    }
    None
}

/// The query's frame and its rounding budget (H4). Let `EPS` be `f64::EPSILON` and ε = EPS/2.
/// The true geometry is the `f32` inputs taken exactly, with every rotation the unit
/// quaternion its `f32` value stands for.
///
/// - **The rigid shift.** `lc` = R₂⁻¹(c − t₂): the subtraction rounds each component by ε of
///   itself (EPS/2·|c − t₂| in length) and the rotation adds `ROT_K`·EPS·|c − t₂|. Every
///   segment point and every part point is computed relative to the same `lc`, so its error
///   moves the part as a whole by `e`, |e| ≤ `shift` = (`ROT_K` + 2)·EPS·|c − t₂|.
/// - **The segment.** s = R₂⁻¹(R_c·a): two rotations of a vector of length at most h, the
///   capsule's half-segment: at most 2·`ROT_K`·EPS·h·(1 + 1e-12), taken as 130·EPS·h.
/// - **The part's points.** p − `lc`, both coordinates exact or not: if the two are within a
///   factor 2 the subtraction is exact (Sterbenz); otherwise |p − lc| ≥ max(|p|, |lc|)/2 per
///   component and the rounding is at most ε·|p − lc| per component, ε·√3·`size` in length. A
///   compound child's point is R_k·p + (t_k − lc): `ROT_K`·EPS·m + ε·|t_k − lc| + ε·|result|,
///   with m its largest |p| in its own axes and |t_k − lc| ≤ |result| + m: at most
///   (`ROT_K` + 2)·EPS·m + 2·EPS·`size`.
/// - **L.** Each support value u·s is three products and two sums (γ₃ ≤ 1.5·EPS·|s|), and the
///   computed u = v/|v| is off unit length by at most 4·EPS, which moves u·s by 4·EPS·|s| more:
///   5.5·EPS·√3·`size` per support, two of them, and the subtraction's ε·|L|: under
///   22·EPS·`size`, taken as 24·EPS·`size`.
///
/// So `pad` = 24·EPS·size + 130·EPS·h + (`ROT_K` + 2)·EPS·m + 3·EPS·size bounds every non-rigid
/// rounding between the true geometry and the computed L. It moves each support function by at
/// most `pad`, so L ≥ (the true geometry's, shifted by e) L − `pad`, and so on for U.
///
/// The L term uses 2·5.5·√3 + √3 < 20.8 of the 27·EPS·size taken. The rest covers the last
/// three steps of [`certify`]: lo = L − pad, up = U + pad and dist_lo = lo − shift − r each
/// round by EPS/2 of their result, and each result is under 2√3·`size` (every point of C is,
/// and r is no more than any part point's distance from the capsule centre, which lies on the
/// segment, wherever dist_lo ≥ 0): 3√3·EPS·size < 5.2·EPS·size in all. U's rounding is inside
/// its own terms: [`upper_fast`]'s 8·EPS·S and [`upper_dd`]'s factor on the production paths,
/// and `upper`'s 32·EPS on the path as the golden was cut. Where dist_lo < 0 by more than the part's size, its last
/// rounding (EPS/2·r) is far less than the overlap it reports.
struct Frame {
    seg: [D3; 2],
    pts: Pts,
    lc: D3,
    size: f64,
    shift: f64,
    pad: f64,
    /// The test hooks, read once per query: [`path_mutant`] and [`as_cut`] (PHYS-41).
    mutant: u8,
    cut: bool,
}

impl Frame {
    fn new(centre: D3, rotation: Rotation, capsule: &Capsule, pose2: &Pose, poly: &Poly) -> Self {
        let rel = sub(centre, d(pose2.translation));
        let lc = rotate(pose2.rotation, rel, true);
        let local = |p: Vector| rotate(pose2.rotation, rotate(rotation, d(p), false), true);
        let seg = [local(capsule.segment.a), local(capsule.segment.b)];
        let mut pts = Pts::with_room(poly.len());
        let m = match poly.child {
            None => {
                poly.iter().for_each(|p| pts.push(sub(p, lc)));
                0.0
            }
            Some((q, t)) => {
                let off = sub(t, lc);
                let m = poly.iter().map(norm).fold(0.0, f64::max);
                poly.iter()
                    .for_each(|p| pts.push(add(rotate(q, p, false), off)));
                m
            }
        };
        let size = pts
            .iter()
            .chain(seg.iter())
            .flat_map(|p| p.iter().map(|x| x.abs()))
            .fold(0.0f64, f64::max);
        let h = norm(d(capsule.segment.a)).max(norm(d(capsule.segment.b)));
        let shift = (ROT_K + 2.0) * EPS * norm(rel) * (1.0 + 1e-12);
        let mut pad = 27.0 * EPS * size + 130.0 * EPS * h + (ROT_K + 2.0) * EPS * m;
        let mutant = path_mutant();
        if mutant == 3 {
            pad /= 2.0;
        } else if mutant == 8 {
            pad /= 32.0;
        }
        Frame {
            seg,
            pts,
            lc,
            size,
            shift,
            pad,
            mutant,
            cut: as_cut(),
        }
    }

    fn vert(&self, s: usize, p: usize) -> Vert {
        Vert {
            c: sub(self.seg[s], self.pts[p]),
            s,
            p,
        }
    }

    /// L along `u`: the segment's least support value less the part's greatest.
    fn support_gap(&self, u: D3) -> f64 {
        let smin = self
            .seg
            .iter()
            .map(|s| dot(*s, u))
            .fold(f64::INFINITY, f64::min);
        let pmax = self
            .pts
            .iter()
            .map(|p| dot(*p, u))
            .fold(f64::NEG_INFINITY, f64::max);
        smin - pmax
    }
}

/// The index of the point of `pts` with the largest `u·p` (the first on a tie).
fn support(pts: &[D3], u: D3) -> usize {
    let mut best = 0;
    let mut bv = f64::NEG_INFINITY;
    for (i, p) in pts.iter().enumerate() {
        let v = dot(*p, u);
        if v > bv {
            bv = v;
            best = i;
        }
    }
    best
}

/// `a > b`, false when either is NaN: the loop's tests are written as `!gt(…)` so that a NaN
/// stops it.
fn gt(a: f64, b: f64) -> bool {
    a > b
}

/// `n / d` clamped to [0, 1], or 0 when `d` is not positive (a degenerate edge).
fn ratio(n: f64, d: f64) -> f64 {
    if d > 0.0 {
        (n / d).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The point of segment `a`–`b` nearest the origin, with its weights.
fn seg_closest(a: D3, b: D3) -> (D3, [f64; 2]) {
    let e = sub(b, a);
    let t = ratio(-dot(a, e), dot(e, e));
    (add(a, scale(e, t)), [1.0 - t, t])
}

/// The point of triangle `a b c` nearest the origin, with its barycentric weights, by the
/// triangle's Voronoi regions (Ericson, 5.1.5). A degenerate triangle (its face region's
/// denominator not positive and finite: collinear or repeated points) takes its nearest edge
/// (H1).
fn tri_closest(a: D3, b: D3, c: D3) -> (D3, [f64; 3]) {
    let (ab, ac) = (sub(b, a), sub(c, a));
    let ap = scale(a, -1.0);
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = scale(b, -1.0);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = ratio(d1, d1 - d3);
        return (add(a, scale(ab, v)), [1.0 - v, v, 0.0]);
    }
    let cp = scale(c, -1.0);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = ratio(d2, d2 - d6);
        return (add(a, scale(ac, w)), [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = ratio(d4 - d3, (d4 - d3) + (d5 - d6));
        return (add(b, scale(sub(c, b), w)), [0.0, 1.0 - w, w]);
    }
    let sum = va + vb + vc;
    if !(sum > 0.0 && sum.is_finite()) {
        let (pab, wab) = seg_closest(a, b);
        let (pac, wac) = seg_closest(a, c);
        let (pbc, wbc) = seg_closest(b, c);
        let mut best = (pab, [wab[0], wab[1], 0.0]);
        if dot(pac, pac) < dot(best.0, best.0) {
            best = (pac, [wac[0], 0.0, wac[1]]);
        }
        if dot(pbc, pbc) < dot(best.0, best.0) {
            best = (pbc, [0.0, wbc[0], wbc[1]]);
        }
        return best;
    }
    let (v, w) = (vb / sum, vc / sum);
    // Inside the face: GJK steps to the origin's projection on the plane, n̂(n̂·a), which loses
    // less than a + v·ab + w·ac when the triangle is large against the distance. The weights
    // still describe a + v·ab + w·ac; the certificate's upper bound uses that point (H2).
    let n = cross(ab, ac);
    let nn = dot(n, n);
    let p = if nn > 0.0 {
        scale(n, dot(n, a) / nn)
    } else {
        add(a, add(scale(ab, v), scale(ac, w)))
    };
    (p, [1.0 - v - w, v, w])
}

/// The nearest point of a simplex, the vertices kept and their weights.
type Nearest = (D3, Few<Vert, 4>, Few<f64, 4>);

/// The simplex's point nearest the origin: (point, the vertices with positive weight, their
/// weights), or `None` when the origin is inside a tetrahedron (the cores overlap).
fn closest(simplex: &[Vert]) -> Option<Nearest> {
    let keep = |vs: &[Vert], w: &[f64], p: D3| {
        let (mut k, mut ws) = (Few::new(), Few::new());
        for (v, w) in vs.iter().zip(w).filter(|(_, w)| **w > 0.0) {
            k.push(*v);
            ws.push(*w);
        }
        (p, k, ws)
    };
    // The simplex less its vertex `k`, in order.
    fn without<T: Copy>(xs: [T; 4], k: usize) -> [T; 3] {
        let mut out = [xs[0]; 3];
        let mut m = 0;
        for (j, x) in xs.into_iter().enumerate() {
            if j != k {
                out[m] = x;
                m += 1;
            }
        }
        out
    }
    match simplex.len() {
        1 => Some((simplex[0].c, Few::one(simplex[0]), Few::one(1.0))),
        2 => {
            let (p, w) = seg_closest(simplex[0].c, simplex[1].c);
            Some(keep(simplex, &w, p))
        }
        3 => {
            let (p, w) = tri_closest(simplex[0].c, simplex[1].c, simplex[2].c);
            Some(keep(simplex, &w, p))
        }
        _ => {
            let vs = [simplex[0], simplex[1], simplex[2], simplex[3]];
            let c = vs.map(|v| v.c);
            // Inside the tetrahedron: every face has the origin on its far vertex's side.
            let inside = (0..4).all(|k| {
                let f = without(c, k);
                let n = cross(sub(f[1], f[0]), sub(f[2], f[0]));
                dot(n, sub(c[k], f[0])) * -dot(n, f[0]) > 0.0
            });
            if inside {
                return None;
            }
            let mut best: Option<(f64, Nearest)> = None;
            for k in 0..4 {
                let face = without(vs, k);
                let (p, w) = tri_closest(face[0].c, face[1].c, face[2].c);
                let nn = dot(p, p);
                if best.as_ref().is_none_or(|b| nn < b.0) {
                    best = Some((nn, keep(&face, &w, p)));
                }
            }
            best.map(|b| b.1)
        }
    }
}

/// Double-double arithmetic (Dekker, Knuth) for the two steps after GJK that would otherwise
/// lose most of their digits to coordinates far larger than the gap: `+ − ×` and one `÷` and
/// `sqrt`, no fused multiply-add, so the same on every target.
#[derive(Clone, Copy, Debug, Default)]
struct Dd {
    hi: f64,
    lo: f64,
}

impl Dd {
    fn of(x: f64) -> Dd {
        Dd { hi: x, lo: 0.0 }
    }

    fn two_sum(a: f64, b: f64) -> (f64, f64) {
        let s = a + b;
        let bb = s - a;
        (s, (a - (s - bb)) + (b - bb))
    }

    fn quick(a: f64, b: f64) -> Dd {
        let s = a + b;
        Dd {
            hi: s,
            lo: b - (s - a),
        }
    }

    fn split(a: f64) -> (f64, f64) {
        let c = 134_217_729.0 * a;
        let hi = c - (c - a);
        (hi, a - hi)
    }

    fn add(self, b: Dd) -> Dd {
        let (s1, s2) = Dd::two_sum(self.hi, b.hi);
        let (t1, t2) = Dd::two_sum(self.lo, b.lo);
        let s = Dd::quick(s1, s2 + t1);
        Dd::quick(s.hi, s.lo + t2)
    }

    fn neg(self) -> Dd {
        Dd {
            hi: -self.hi,
            lo: -self.lo,
        }
    }

    fn sub(self, b: Dd) -> Dd {
        self.add(b.neg())
    }

    fn mul(self, b: Dd) -> Dd {
        let p = self.hi * b.hi;
        let (ah, al) = Dd::split(self.hi);
        let (bh, bl) = Dd::split(b.hi);
        let e = ((ah * bh - p) + ah * bl + al * bh) + al * bl;
        Dd::quick(p, e + (self.hi * b.lo + self.lo * b.hi))
    }

    fn div(self, b: Dd) -> Dd {
        let q1 = self.hi / b.hi;
        let r = self.sub(b.mul(Dd::of(q1)));
        let q2 = r.hi / b.hi;
        let r = r.sub(b.mul(Dd::of(q2)));
        Dd::quick(q1, q2).add(Dd::of(r.hi / b.hi))
    }

    fn sqrt(self) -> Dd {
        if !gt(self.hi, 0.0) {
            return Dd::of(0.0);
        }
        let y = Dd::of(self.hi.sqrt());
        y.add(self.sub(y.mul(y)).div(Dd::of(2.0).mul(y)))
    }

    fn value(self) -> f64 {
        self.hi + self.lo
    }
}

type Dd3 = [Dd; 3];

fn dd3(a: D3) -> Dd3 {
    a.map(Dd::of)
}

fn dd_sub(a: Dd3, b: Dd3) -> Dd3 {
    [a[0].sub(b[0]), a[1].sub(b[1]), a[2].sub(b[2])]
}

fn dd_dot(a: Dd3, b: Dd3) -> Dd {
    a[0].mul(b[0]).add(a[1].mul(b[1])).add(a[2].mul(b[2]))
}

fn dd_scale(a: Dd3, k: Dd) -> Dd3 {
    [a[0].mul(k), a[1].mul(k), a[2].mul(k)]
}

/// A simplex vertex as the exact difference of its two points (exact in double-double).
fn exact(frame: &Frame, k: &Vert) -> Dd3 {
    dd_sub(dd3(frame.seg[k.s]), dd3(frame.pts[k.p]))
}

/// The direction of the nearest point of the final simplex's affine hull, in double-double: in
/// `f64` it is off by about EPS·size/d, which tilts L down by size times that, 4e-10 m on a
/// 500 m box at 1 km (`cuboid, large`). `None` for a degenerate simplex.
fn refined(frame: &Frame, kept: &[Vert]) -> Option<D3> {
    let mut c: Few<Dd3, 4> = Few::new();
    kept.iter().for_each(|k| c.push(exact(frame, k)));
    let v = match c.len() {
        1 => c[0],
        2 => {
            let e = dd_sub(c[1], c[0]);
            let ee = dd_dot(e, e);
            if !gt(ee.hi, 0.0) {
                return None;
            }
            let t = dd_dot(c[0], e).div(ee).neg();
            [0, 1, 2].map(|i| c[0][i].add(e[i].mul(t)))
        }
        _ => {
            let (a, b) = (dd_sub(c[1], c[0]), dd_sub(c[2], c[0]));
            let n = [
                a[1].mul(b[2]).sub(a[2].mul(b[1])),
                a[2].mul(b[0]).sub(a[0].mul(b[2])),
                a[0].mul(b[1]).sub(a[1].mul(b[0])),
            ];
            let nn = dd_dot(n, n);
            if !gt(nn.hi, 0.0) {
                return None;
            }
            dd_scale(n, dd_dot(n, c[0]).div(nn))
        }
    };
    let len = dd_dot(v, v).sqrt();
    if !gt(len.hi, 0.0) {
        return None;
    }
    let u = v.map(|x| x.div(len).value());
    u.iter().all(|x| x.is_finite()).then_some(u)
}

/// Up to three steps of GJK in double-double from the final simplex: each adds the support
/// point along the current direction (keeping the newest three) and takes the direction of the
/// affine hull's nearest point, kept only while it raises L. `f64` GJK stops, rightly, when its
/// next step gains less than its rounding in |v|²; but a step that gains 1e-25 in |v|² can turn
/// u by 1e-12 rad, and L drops by the part's reach times that: a segment square to a flat cell
/// with its end within 1e-12 m of being over a vertex stops on the vertex with L 2e-12 short.
fn polish(frame: &Frame, kept: &[Vert], mut u: D3, mut l: f64) -> (D3, f64, bool) {
    let mut simplex: Few<Vert, 4> = Few::new();
    kept.iter().for_each(|k| simplex.push(*k));
    if let Some(ur) = refined(frame, &simplex) {
        let lr = frame.support_gap(ur);
        if gt(lr, l) {
            (u, l) = (ur, lr);
        }
    }
    // Whether the third step still raised L: the polish may not have converged.
    let mut open = false;
    for step in 0..3 {
        let w = frame.vert(support(&frame.seg, scale(u, -1.0)), support(&frame.pts, u));
        if simplex.iter().any(|k| k.s == w.s && k.p == w.p) {
            break;
        }
        simplex.push(w);
        if simplex.len() > 3 {
            simplex.remove_first();
        }
        let Some(ur) = refined(frame, &simplex) else {
            break;
        };
        let lr = frame.support_gap(ur);
        if !gt(lr, l) {
            break;
        }
        (u, l) = (ur, lr);
        open = step == 2;
    }
    (u, l, open)
}

/// [`upper_dd`] in `f64`, for any part, with its rounding term (now only on the paths as G5's
/// golden was cut, and in the tests): the combination of the rounded vertices,
/// plus the rounding of forming it. Each vertex is a subtraction (ε per component, so the
/// rounded vertex is within EPS·√3·`size` of the exact difference), and the combination is at
/// most four products and sums of points up to 2√3·`size` long, with weights summing to 1
/// within 5ε: under 32·EPS·(size + |point|) in all.
/// The weights clamped to be non-negative.
fn clamped(weights: &[f64]) -> Few<f64, 4> {
    let mut ws = Few::new();
    weights.iter().for_each(|w| ws.push(w.max(0.0)));
    ws
}

fn upper(frame: &Frame, kept: &[Vert], weights: &[f64]) -> f64 {
    let ws = clamped(weights);
    let total: f64 = ws.iter().sum();
    let mut best = f64::INFINITY;
    if gt(total, 0.0) {
        let comb = kept
            .iter()
            .zip(ws.iter())
            .fold([0.0; 3], |acc, (k, w)| add(acc, scale(k.c, w / total)));
        best = norm(comb);
    }
    for k in kept {
        best = best.min(norm(k.c));
    }
    best + 32.0 * EPS * (frame.size + best)
}

/// [`upper_dd`]'s bound in `f64`, with the error charged to the simplex rather than to the
/// part's size. Each vertex is one correctly rounded `f64` subtraction of two stored points, so
/// each component is within ε of the exact difference's, relative to the result, with no size
/// term. The weights, clamped and normalised, are a real convex combination's times (1 + δ),
/// |δ| ≤ 5ε. Forming the combination q from the rounded vertices and weights rounds by about
/// 5ε·S, where S = Σ wᵢ|cᵢ| (S itself is computed to within a few ε), and |q| is within 2ε. So
/// (|q| + 8·EPS·S)(1 + 8·EPS) bounds a real point's length, with each constant at least
/// double what it covers. S is |v| where the simplex does not cancel (a ball, a capsule, a
/// short part near the segment), so this is |v| to about 16 EPS there; where the vertices are
/// far apart S is large and `certify` takes [`upper_dd`] instead (PHYS-34).
fn upper_fast(kept: &[Vert], weights: &[f64]) -> f64 {
    let ws = clamped(weights);
    let total: f64 = ws.iter().sum();
    let mut best = f64::INFINITY;
    if gt(total, 0.0) {
        let (q, s) = kept
            .iter()
            .zip(ws.iter())
            .fold(([0.0; 3], 0.0), |(q, s), (k, w)| {
                let w = w / total;
                (add(q, scale(k.c, w)), s + w * norm(k.c))
            });
        best = norm(q) + 8.0 * EPS * s;
    }
    for k in kept {
        best = best.min(norm(k.c));
    }
    best * (1.0 + 8.0 * EPS)
}

/// An upper bound on d* from points that are really in C (H2): the convex combination the
/// weights describe (clamped to be non-negative and normalised) and each simplex vertex,
/// whichever is shortest, each formed in double-double from the exact vertex differences, so
/// each is a point of C to about 1e-32 of its size. The normalised `f64` weights sum to 1
/// within 5ε, so the combination is (1 + δ) times a point of C, |δ| ≤ 5ε. Only the squared
/// lengths are compared in double-double; the shortest is rounded to `f64` (ε/2, ε/4 on the
/// length) and its root taken in `f64` (ε/2), so the factor (1 + 8·EPS) covers δ, those and
/// the product's own rounding. A one-vertex simplex is its own combination and is formed once.
/// This runs on every query (PHYS-34, G2), so it avoids the double-double root and division.
fn upper_dd(frame: &Frame, kept: &[Vert], weights: &[f64]) -> f64 {
    let ws = clamped(weights);
    let total: f64 = ws.iter().sum();
    let mut c: Few<Dd3, 4> = Few::new();
    kept.iter().for_each(|k| c.push(exact(frame, k)));
    let combine = |c: &Few<Dd3, 4>| {
        c.iter()
            .zip(ws.iter())
            .fold([Dd::of(0.0); 3], |acc, (ci, w)| {
                let k = Dd::of(w / total);
                [0, 1, 2].map(|i| acc[i].add(ci[i].mul(k)))
            })
    };
    if frame.cut {
        // The form the golden was cut against: a double-double root of each candidate.
        let mut best = f64::INFINITY;
        if gt(total, 0.0) {
            let comb = combine(&c);
            best = dd_dot(comb, comb).sqrt().value();
        }
        for ci in c.iter() {
            best = best.min(dd_dot(*ci, *ci).sqrt().value());
        }
        return best * (1.0 + 8.0 * EPS);
    }
    let mut best2 = f64::INFINITY;
    if gt(total, 0.0) && c.len() > 1 {
        let comb = combine(&c);
        best2 = dd_dot(comb, comb).value();
    }
    for ci in c.iter() {
        best2 = best2.min(dd_dot(*ci, *ci).value());
    }
    best2.max(0.0).sqrt() * (1.0 + 8.0 * EPS)
}

/// The certificate from GJK's end: its last simplex and weights, |v|, and the direction u with
/// its L. Everything the bounds are made of is here, in one place, so that the tests reach the
/// same code as [`contact_tuned`].
struct Bounds {
    u: D3,
    l: f64,
    up: f64,
    normal_err: f64,
    dist_lo: f64,
    fine: bool,
    polish_open: bool,
    dd_upper: bool,
}

fn certify(
    frame: &Frame,
    kept: &[Vert],
    weights: &[f64],
    len: f64,
    mut u: D3,
    mut l: f64,
    r: f64,
) -> Option<Bounds> {
    // Any direction gives a lower bound. `f64` tilts u by about EPS·size/|v|, and by more where
    // the final simplex is nearly degenerate (a segment square to a flat cell, its end over an
    // edge), and L loses the part's reach times that. That loss shows in |v| − L itself: wherever
    // it exceeds TIGHT_PADS pads, the direction is polished in double-double and the better of
    // the two directions kept. U has no size term: in `f64` charged to the simplex where that is
    // within TIGHT_PADS pads of L, otherwise in double-double, within O(EPS·|v|) of |v|.
    // PHYS-32's tightness bar (H7) is the chord √(8·pad/|v|), reached at U − L = 2·pad (up − lo
    // = 4·pad) before the shift and NORMAL_PAD terms; TIGHT_PADS keeps half a pad of that back
    // for the `f64` charge and for U's O(EPS·|v|) above |v|, on both paths. At 2 pads one large
    // triangle in 10⁵ reached the bar (2.197e-6 against 2.197e-6, PR 507 review N1). It is a
    // cap on the result, tuned for tightness, not a model of the error. Either way this only
    // tightens: the proof needs nothing but "any u gives L" and "real points give U" (PHYS-34,
    // G2).
    let (cut, mutant) = (frame.cut, frame.mutant);
    let fine = if cut {
        gt(len - l, 4.0 * frame.pad) || gt(frame.size, 16.0 * len)
    } else {
        let k = match mutant {
            5 => 4.0,
            9 => 2.0,
            _ => TIGHT_PADS,
        };
        gt(len - l, k * frame.pad)
    } && mutant != 4;
    let mut polish_open = false;
    if fine {
        (u, l, polish_open) = polish(frame, kept, u, l);
    }
    // L less the non-rigid rounding: a lower bound on the distance of the part shifted by e.
    let lo = l - frame.pad;
    // U: in `f64` charged to the simplex where that keeps U − L within TIGHT_PADS pads, else in
    // double-double (above). Either is a real point's length.
    let quick = (!cut && mutant != 6).then(|| upper_fast(kept, weights));
    let dd_upper = match quick {
        None => cut && fine,
        Some(q) => {
            let k = if mutant == 9 { 2.0 } else { TIGHT_PADS };
            fine || mutant == 7 || gt(q - l, k * frame.pad)
        }
    };
    let up = match quick {
        _ if dd_upper => upper_dd(frame, kept, weights),
        Some(q) => q,
        None => upper(frame, kept, weights),
    } + frame.pad;
    if !(lo > 0.0 && lo.is_finite() && up.is_finite()) {
        return None;
    }
    let chord = (2.0 * (up - lo).max(0.0) / up).sqrt();
    let normal_err = chord + 2.0 * frame.shift / lo + NORMAL_PAD;
    let dist_lo = lo - frame.shift - r;
    if !(normal_err.is_finite() && dist_lo.is_finite()) {
        return None;
    }
    Some(Bounds {
        u,
        l,
        up,
        normal_err,
        dist_lo,
        fine,
        polish_open,
        dd_upper,
    })
}

/// The precise mode of the core contact query: the capsule at `at` against `shape` at `pose2`
/// (or its part `part`), with the certificate. `None` when the shape is not covered, the cores
/// touch or overlap, or any value is not finite.
///
/// PHYS-39's closed forms are the mover's alone ([`contact_at`]): this entry, PHYS-31's band
/// on the default core path, keeps GJK for every part, so no default result moves.
pub(crate) fn contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
) -> Option<Certified> {
    contact_with(
        d(at.translation),
        at.rotation,
        capsule,
        pose2,
        shape,
        part,
        Tuning::DEFAULT,
        false,
    )
}

/// [`contact`] with the capsule's centre given in `f64` (world), for a caller whose poses lie
/// on an exact line between `f32` poses (PHYS-25's samples along a move). A caller's end pose
/// is queried at the `f32` pose it assigns (H12).
pub(crate) fn contact_at(
    centre: D3,
    rotation: Rotation,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
) -> Option<Certified> {
    contact_tuned(
        centre,
        rotation,
        capsule,
        pose2,
        shape,
        part,
        Tuning::DEFAULT,
    )
}

/// R56: a free face-plane line of a triangle or cuboid part (no GJK).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FaceLine {
    /// A certified lower bound on the gap at the query's centre: L(u) − `pad` − `shift` − r, with
    /// u the face's own normal (the triangle's plane, or one of the cuboid's axes).
    pub dist_lo: f64,
    /// R₂u, world axes, `f64`: the slope along a move is `normal·dir` ([`FaceLine::support_line`]).
    pub normal: D3,
    /// For R56's "wrong side" mutation only: the same plane measured from the segment's far
    /// end, −L(−u) − `pad` − `shift` − r. Not a bound; tests only (PR 507 review N5).
    #[cfg(test)]
    pub wrong_side: f64,
}

impl FaceLine {
    /// As [`Certified::support_line`]: the line `dist_lo + slope·Δ − err·|Δ|` is at or under the
    /// gap at `centre + dir·Δ` for every Δ.
    pub(crate) fn support_line(&self, dir: D3) -> (f64, f64) {
        (dot(self.normal, dir), SLOPE_PAD * norm(dir) * (1.0 + 1e-12))
    }
}

/// R56: the face-plane lines of a triangle part (one: its plane, the side facing the capsule) or a
/// cuboid (three: each axis, the side facing the capsule), with no iteration. L(u) bounds the
/// core distance for any unit u (every point c of C has u·c ≥ L), so these lines need no
/// convergence and share [`Frame`]'s rounding budget with the certificate; u is unit to within
/// the 4·EPS that budget already takes. On a flat floor tessellated into many triangles each of
/// these lines is the floor gap itself, so tied triangles clear with no query. Empty for every
/// other shape, and for a compound's children.
pub(crate) fn face_lines(
    centre: D3,
    rotation: Rotation,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
) -> Few<FaceLine, 3> {
    let is_tri = shape.as_trimesh().is_some()
        || shape.as_heightfield().is_some()
        || shape.as_triangle().is_some();
    if !is_tri && shape.as_cuboid().is_none() {
        return round_line(centre, rotation, capsule, pose2, shape, part);
    }
    let Some(poly) = poly_of(shape, part) else {
        return Few::new();
    };
    if poly.child.is_some() || poly.round != 0.0 {
        return Few::new();
    }
    let frame = Frame::new(centre, rotation, capsule, pose2, &poly);
    let r = f64::from(capsule.radius);
    let axes: Few<D3, 3> = if is_tri {
        let (a, b, c) = (frame.pts[0], frame.pts[1], frame.pts[2]);
        let n = cross(sub(b, a), sub(c, a));
        let l = norm(n);
        if !(l > 0.0 && l.is_finite()) {
            return Few::new();
        }
        Few::one(scale(n, 1.0 / l))
    } else {
        let mut a = Few::new();
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .into_iter()
            .for_each(|x| a.push(x));
        a
    };
    let mut out = Few::new();
    for &n in axes.iter() {
        // The side facing the capsule: the larger L of ±n.
        let (lp, ln) = (frame.support_gap(n), frame.support_gap(scale(n, -1.0)));
        let (u, l, l_back) = if lp >= ln {
            (n, lp, ln)
        } else {
            (scale(n, -1.0), ln, lp)
        };
        let dist_lo = l - frame.pad - frame.shift - r;
        if !dist_lo.is_finite() {
            continue;
        }
        out.push(FaceLine {
            dist_lo,
            normal: rotate(pose2.rotation, u, false),
            #[cfg(test)]
            wrong_side: -l_back - frame.pad - frame.shift - r,
        });
        let _ = l_back;
    }
    out
}

/// PHYS-39: the free line of a capsule or ball part, which has no face: L along the closed
/// form's direction ([`closed_pair`]), less `pad`, `shift` and both radii. As a face line, it
/// rests only on L(u) bounding the core distance for any unit u, with [`Frame`]'s budget, so it
/// needs no convergence; with the closed form's u it is the gap itself to the pad, and its
/// slope along a move is the gap's own. One line, or none when the cores touch, for a
/// compound's child, or under the `phys39` switch.
fn round_line(
    centre: D3,
    rotation: Rotation,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
) -> Few<FaceLine, 3> {
    let mut out = Few::new();
    if shape.as_capsule().is_none() && shape.as_ball().is_none() {
        return out;
    }
    let Some(poly) = poly_of(shape, part) else {
        return out;
    };
    if poly.child.is_some() {
        return out;
    }
    let frame = Frame::new(centre, rotation, capsule, pose2, &poly);
    let Some((_, _, v)) = closed_pair(&frame) else {
        return out;
    };
    let len = norm(v);
    if !(len > 0.0 && len.is_finite()) {
        return out;
    }
    let u = scale(v, 1.0 / len);
    let l = frame.support_gap(u);
    // As `certify` rounds it: lo = L − pad, then lo − shift − r.
    let r = f64::from(capsule.radius) + poly.round;
    let dist_lo = (l - frame.pad) - frame.shift - r;
    if dist_lo.is_finite() {
        out.push(FaceLine {
            dist_lo,
            normal: rotate(pose2.rotation, u, false),
            #[cfg(test)]
            wrong_side: -frame.support_gap(scale(u, -1.0)) - frame.pad - frame.shift - r,
        });
    }
    out
}

/// Whether PHYS-39's closed form is on: always, but under the `test-faults` switch that puts a
/// capsule or ball part back on GJK, with no free line, for the pins and the cost rows.
/// The paths as G5's golden was cut ([`as_cut`]) have no closed form either.
fn closed_pair_on() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::phys39_off() {
        return false;
    }
    !as_cut()
}

/// PHYS-39: the nearest point of C = S − P when the part is a capsule's segment or a ball's
/// centre (at most two points, a compound child's included), in closed form: the closest points
/// of two segments (Ericson, 5.1.9) in the query's frame, s along the capsule's segment and t
/// along the part's. With V_ij = seg_i − pts_j, that point is
/// V₀₀ + s(V₁₀ − V₀₀) + t(V₀₁ − V₀₀), inside the parallelogram of the four; it is returned as
/// the convex combination of the triangle of three of them that holds it (V₀₀ V₁₀ V₀₁ when
/// s + t ≤ 1, else V₁₁ V₁₀ V₀₁), its zero weights dropped, as GJK's final simplex would be,
/// with the point itself taken as seg(s) − pts(t).
///
/// Nothing here is part of the proof. [`certify`] takes L along the returned direction, which
/// bounds the gap for any direction, and U from the combination's real points, as for GJK's
/// end; s and t only make them tight. Parallel segments (two upright pawns) have a segment of
/// closest pairs: the clamping picks one, at the same distance. `None` for any other part, or
/// under the `phys39` switch.
fn closed_pair(frame: &Frame) -> Option<(Few<Vert, 4>, Few<f64, 4>, D3)> {
    let n = frame.pts.len();
    if !(1..=2).contains(&n) || !closed_pair_on() {
        return None;
    }
    let (a, c) = (frame.seg[0], frame.pts[0]);
    let d1 = sub(frame.seg[1], a);
    let d2 = if n == 2 {
        sub(frame.pts[1], c)
    } else {
        [0.0; 3]
    };
    let r = sub(a, c);
    let (aa, ee, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (s, t) = if !gt(aa, 0.0) && !gt(ee, 0.0) {
        (0.0, 0.0)
    } else if !gt(aa, 0.0) {
        (0.0, ratio(f, ee))
    } else {
        let cc = dot(d1, r);
        if !gt(ee, 0.0) {
            (ratio(-cc, aa), 0.0)
        } else {
            let b = dot(d1, d2);
            let denom = aa * ee - b * b;
            // Parallel (or nearly): any s gives a closest pair once t is clamped; take 0.
            let s = if gt(denom, 1e-12 * aa * ee) {
                ratio(b * f - cc * ee, denom)
            } else {
                0.0
            };
            let t = (b * s + f) / ee;
            if t < 0.0 {
                (ratio(-cc, aa), 0.0)
            } else if t > 1.0 {
                (ratio(b - cc, aa), 1.0)
            } else {
                (s, t)
            }
        }
    };
    let p1 = add(a, scale(d1, s));
    let p2 = add(c, scale(d2, t));
    let v = sub(p1, p2);
    let last = n - 1;
    let tri: [(usize, usize, f64); 3] = if s + t <= 1.0 {
        [(0, 0, 1.0 - s - t), (1, 0, s), (0, last, t)]
    } else {
        [(1, last, s + t - 1.0), (1, 0, 1.0 - t), (0, last, 1.0 - s)]
    };
    let (mut kept, mut weights) = (Few::new(), Few::new());
    for (i, j, w) in tri {
        if w > 0.0 && !kept.iter().any(|k: &Vert| k.s == i && k.p == j) {
            kept.push(frame.vert(i, j));
            weights.push(w);
        }
    }
    if kept.is_empty() {
        kept.push(frame.vert(0, 0));
        weights.push(1.0);
    }
    Some((kept, weights, v))
}

/// PHYS-39: the nearest point of C when the part is a cuboid (in its own axes, not a compound's
/// child) and the capsule's whole core segment lies in one face's region: past the face along
/// its axis k, and within the box's extent on the other two. Every point of the segment is then
/// nearest the face, at its distance along k, so the nearest pair is the segment's end least
/// far past the face (the first on a tie) and that end's projection on the face: the point of
/// C is exactly ±(that distance)·e_k, with no iteration. The projection is returned as the
/// convex combination of the face's corners that holds it, as [`closed_pair`] returns its
/// parallelogram's point (the face is the parallelogram of two of its edges); [`certify`]
/// takes L and U from them as for GJK's end. A floor under a pawn and a wall beside it are
/// this case; an edge or a corner region goes to GJK. Corner `i` of the frame's points has bit
/// j of i set for +h on axis j, so corners 0 and 7 hold the box's least and greatest
/// coordinates as the frame rounds them.
fn closed_box(frame: &Frame, poly: &Poly<'_>) -> Option<(Few<Vert, 4>, Few<f64, 4>, D3)> {
    if !matches!(poly.pts, Src::Cuboid(_)) || poly.child.is_some() || !closed_pair_on() {
        return None;
    }
    let (lo, hi) = (frame.pts[0], frame.pts[7]);
    let (a, b) = (frame.seg[0], frame.seg[1]);
    let inside = |j: usize| a[j] >= lo[j] && a[j] <= hi[j] && b[j] >= lo[j] && b[j] <= hi[j];
    for k in 0..3 {
        let (j1, j2) = ((k + 1) % 3, (k + 2) % 3);
        if !(inside(j1) && inside(j2)) {
            continue;
        }
        // Past the face on +k (the greater side) or on −k.
        let (end, up) = if a[k] > hi[k] && b[k] > hi[k] {
            (usize::from(b[k] < a[k]), true)
        } else if a[k] < lo[k] && b[k] < lo[k] {
            (usize::from(b[k] > a[k]), false)
        } else {
            continue;
        };
        let e = frame.seg[end];
        let face = if up { hi[k] } else { lo[k] };
        let mut v = [0.0; 3];
        v[k] = e[k] - face;
        // The projection's place on the face, as the parallelogram's s and t along j1 and j2.
        let s = ratio(e[j1] - lo[j1], hi[j1] - lo[j1]);
        let t = ratio(e[j2] - lo[j2], hi[j2] - lo[j2]);
        let corner = |x: usize, y: usize| (usize::from(up) << k) | (x << j1) | (y << j2);
        let tri: [(usize, f64); 3] = if s + t <= 1.0 {
            [
                (corner(0, 0), 1.0 - s - t),
                (corner(1, 0), s),
                (corner(0, 1), t),
            ]
        } else {
            [
                (corner(1, 1), s + t - 1.0),
                (corner(1, 0), 1.0 - t),
                (corner(0, 1), 1.0 - s),
            ]
        };
        let (mut kept, mut weights) = (Few::new(), Few::new());
        for (p, w) in tri {
            if w > 0.0 {
                kept.push(frame.vert(end, p));
                weights.push(w);
            }
        }
        if kept.is_empty() {
            kept.push(frame.vert(end, corner(0, 0)));
            weights.push(1.0);
        }
        return Some((kept, weights, v));
    }
    None
}

/// [`contact_at`] with GJK's tolerance and cap given.
pub(crate) fn contact_tuned(
    centre: D3,
    rotation: Rotation,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
    tuning: Tuning,
) -> Option<Certified> {
    contact_with(centre, rotation, capsule, pose2, shape, part, tuning, true)
}

/// [`contact_tuned`], with PHYS-39's closed forms ([`closed_pair`], [`closed_box`]) where
/// `closed` and they apply, else GJK.
#[allow(clippy::too_many_arguments)]
fn contact_with(
    centre: D3,
    rotation: Rotation,
    capsule: &Capsule,
    pose2: &Pose,
    shape: &dyn Shape,
    part: Option<u32>,
    tuning: Tuning,
    closed: bool,
) -> Option<Certified> {
    let poly = poly_of(shape, part)?;
    let frame = Frame::new(centre, rotation, capsule, pose2, &poly);
    let mut kept: Few<Vert, 4> = Few::one(frame.vert(0, 0));
    let mut v = kept[0].c;
    let mut weights: Few<f64, 4> = Few::one(1.0);
    let mut iters = 0;
    let mut stop = Stop::Cap;
    // PHYS-39: a capsule or a ball (a part of at most two points) is measured in closed form,
    // with no iteration; GJK only for the rest.
    let closed = closed
        .then(|| closed_pair(&frame).or_else(|| closed_box(&frame, &poly)))
        .flatten();
    if let Some((k, w, c)) = closed {
        (kept, weights, v, stop) = (k, w, c, Stop::Converged);
    }
    while closed.is_none() && iters < tuning.max_iter {
        let vv = dot(v, v);
        if !gt(vv, 0.0) {
            return None;
        }
        // The point of C least along v: the segment's least point less the part's greatest.
        let w = frame.vert(support(&frame.seg, scale(v, -1.0)), support(&frame.pts, v));
        // Written so that a NaN stops the loop; the checks after it refuse the result.
        if !gt(vv - dot(v, w.c), tuning.rel_tol * vv) {
            stop = Stop::Converged;
            break;
        }
        if kept.iter().any(|k| k.s == w.s && k.p == w.p) {
            stop = Stop::Repeat;
            break;
        }
        let mut simplex = kept;
        simplex.push(w);
        let Some((p, k, wt)) = closest(&simplex) else {
            // A tetrahedron about the origin while |v| is far from 0 is rounding in the test of
            // a nearly flat simplex: keep the last iterate (the certificate needs nothing of it).
            if vv > 1e-12 {
                stop = Stop::Flat;
                break;
            }
            return None;
        };
        if !gt(vv, dot(p, p)) {
            stop = Stop::NoProgress;
            break;
        }
        v = p;
        kept = k;
        weights = wt;
        iters += 1;
    }
    let len = norm(v);
    if !(len > 0.0 && len.is_finite()) {
        return None;
    }
    let u = scale(v, 1.0 / len);
    let l = frame.support_gap(u);
    let r = f64::from(capsule.radius) + poly.round;
    let b = certify(&frame, &kept, &weights, len, u, l, r)?;
    let u = b.u;
    let ws: f64 = weights.iter().map(|w| w.max(0.0)).sum();
    let witness = kept
        .iter()
        .zip(weights.iter())
        .fold([0.0; 3], |acc, (k, w)| {
            add(acc, scale(frame.pts[k.p], w.max(0.0) / ws))
        });
    let witness_rel = rotate(pose2.rotation, add(witness, scale(u, poly.round)), false);
    let witness = add(add(witness, frame.lc), scale(u, -poly.round));
    let mut ps = [usize::MAX; 4];
    kept.iter().enumerate().for_each(|(i, k)| ps[i] = k.p);
    ps.sort_unstable();
    let distinct = (0..kept.len())
        .filter(|&i| i == 0 || ps[i] != ps[i - 1])
        .count();
    let feature = match distinct {
        1 => Feature::Vertex,
        2 => Feature::Edge,
        _ => Feature::Face,
    };
    let t2 = d(pose2.translation);
    let to_world = |p: D3| add(rotate(pose2.rotation, p, false), t2);
    Some(Certified {
        dist: (len - r) as f32,
        dist64: len - r,
        dist_lo: b.dist_lo,
        normal: rotate(pose2.rotation, u, false),
        normal_err: b.normal_err,
        point: f(to_world(witness)),
        witness_rel,
        feature,
        iters,
        stop,
        #[cfg(test)]
        proof: Proof {
            u,
            l: b.l,
            up: b.up,
            pad: frame.pad,
            shift: frame.shift,
            lc: frame.lc,
            fine: b.fine,
            polish_open: b.polish_open,
            dd_upper: b.dd_upper,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// H1: three collinear points (the Minkowski triangle of an upright capsule against a
    /// vertical box edge) give a finite nearest point on the line, not 1/0.
    #[test]
    fn a_collinear_triangle_takes_its_nearest_edge() {
        let (p, w) = tri_closest([1.0, -1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 0.0, 1.0]);
        assert!(
            p.iter().chain(w.iter()).all(|x| x.is_finite()),
            "{p:?} {w:?}"
        );
        assert!((p[0] - 1.0).abs() < 1e-15 && p[1].abs() < 1e-15 && (p[2] - 1.0).abs() < 1e-15);
        assert!(w.iter().all(|w| *w >= 0.0) && (w.iter().sum::<f64>() - 1.0).abs() < 1e-15);
        // Repeated points too.
        let (p, w) = tri_closest([0.0, 2.0, 0.0], [0.0, 2.0, 0.0], [0.0, 2.0, 0.0]);
        assert_eq!(p, [0.0, 2.0, 0.0]);
        assert!(w.iter().all(|x| x.is_finite()));
    }

    /// H2: a Minkowski triangle 1.3e-14 m wide (found by a random search of thin triangles at
    /// 0.4 m) whose face region GJK accepts, and whose plane projection is 7.0e-4 m nearer the
    /// origin than any point of the triangle. The upper bound uses real points and stays above
    /// the true distance; the projection would not.
    #[test]
    fn a_thin_triangle_cannot_lower_the_upper_bound() {
        let a = [-0.48269511906829127, 0.3986503150214025, 2.1721193230835865];
        let b = [0.42578223513481767, 0.4013496849785975, -1.7233474795348052];
        let c = [
            0.09192847661238919,
            0.40035770119200925,
            -0.2918134657956018,
        ];
        let (p, w) = tri_closest(a, b, c);
        // The true distance: the triangle is within 1.3e-14 of its three edges.
        let true_d = [(a, b), (a, c), (b, c)]
            .map(|(x, y)| norm(seg_closest(x, y).0))
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        assert!(norm(p) < true_d - 6e-4, "{} {true_d}", norm(p));
        let frame = Frame {
            seg: [[0.0; 3]; 2],
            pts: Pts::of(&[scale(a, -1.0), scale(b, -1.0), scale(c, -1.0)]),
            lc: [0.0; 3],
            size: 3.0,
            shift: 0.0,
            pad: 0.0,
            mutant: path_mutant(),
            cut: as_cut(),
        };
        let kept: Vec<Vert> = (0..3).map(|i| frame.vert(0, i)).collect();
        let up = upper(&frame, &kept, &w);
        let up_dd = upper_dd(&frame, &kept, &w);
        let up_fast = upper_fast(&kept, &w);
        assert!(
            up >= true_d - 1e-13 && up_dd >= true_d - 1e-13 && up_fast >= true_d - 1e-13,
            "{up} {up_dd} {up_fast} {true_d}"
        );
        // Through the certificate the query uses, with and without the polish: a pad of 0 puts
        // |v| − L over TIGHT_PADS pads and polishes the direction (G2), a pad of |v| − L keeps
        // the `f64` one. Either way U must stay a real point's distance.
        let len = norm(p);
        let u = scale(p, 1.0 / len);
        let l = frame.support_gap(u);
        assert!(len - l > 0.0, "{len} {l}");
        for pad in [0.0, len - l] {
            let frame = Frame {
                seg: frame.seg,
                pts: frame.pts.clone(),
                pad,
                ..frame
            };
            let b = certify(&frame, &kept, &w, len, u, l, 0.0).expect("certified");
            assert_eq!(b.fine, pad == 0.0, "{pad}");
            assert!(b.up >= true_d - 1e-13, "{} {true_d} {pad}", b.up);
            assert!(b.dist_lo <= true_d, "{} {true_d} {pad}", b.dist_lo);
        }
    }

    /// K1 (R51 of `reviews/phys25-prb-measurement-plan-review.md`): a large common shift `e`
    /// widens the certificate's bound on |n − n*| by at least 2·e/lo and lowers d_lo by e. One
    /// Minkowski point 1 m out along y, the segment at the origin, shifts from 1 mm to 30 cm.
    #[test]
    fn a_large_shift_widens_the_normal_bound() {
        let a = [0.0, 1.0, 0.0];
        for shift in [1e-3, 0.05, 0.3] {
            let frame = Frame {
                seg: [[0.0; 3]; 2],
                pts: Pts::of(&[scale(a, -1.0)]),
                lc: [0.0; 3],
                size: 1.0,
                shift,
                pad: 1e-12,
                mutant: path_mutant(),
                cut: as_cut(),
            };
            let kept = vec![frame.vert(0, 0)];
            let u = a;
            let l = frame.support_gap(u);
            assert!((l - 1.0).abs() < 1e-15, "{l}");
            let b = certify(&frame, &kept, &[1.0], 1.0, u, l, 0.0).expect("certified");
            let lo = l - frame.pad;
            assert!(
                b.normal_err >= 2.0 * shift / lo,
                "shift {shift}: normal_err {:e} under 2·shift/lo {:e}",
                b.normal_err,
                2.0 * shift / lo
            );
            assert!(
                b.dist_lo <= lo - shift,
                "shift {shift}: {b:?}",
                b = b.dist_lo
            );
        }
    }

    /// J7: the double-double operations are exact on three cases whose answers are known.
    #[test]
    fn double_double_is_exact_on_known_cases() {
        let tiny = 2f64.powi(-60);
        // 1 + 2^-60 is no f64 but is a double-double, and taking 1 away gives back 2^-60.
        let x = Dd::of(1.0).add(Dd::of(tiny));
        assert_eq!((x.hi, x.lo), (1.0, tiny));
        assert_eq!(x.sub(Dd::of(1.0)).value(), tiny);
        // (1 + 2^-30)² = 1 + 2^-29 + 2^-60 exactly: the low word holds the 2^-60 f64 drops.
        let y = Dd::of(1.0 + 2f64.powi(-30));
        let sq = y.mul(y);
        assert_eq!((sq.hi, sq.lo), (1.0 + 2f64.powi(-29), tiny));
        // 3·0.1 − 0.3 of the f64 inputs is exactly 2^-55; f64 alone gives 2^-54.
        let r = Dd::of(0.1).mul(Dd::of(3.0)).sub(Dd::of(0.3)).value();
        assert_eq!(r, 2f64.powi(-55));
        assert_eq!(3.0 * 0.1 - 0.3, 2f64.powi(-54));
    }

    /// H1, end to end: an upright capsule beside a vertical box edge, the segment parallel to the
    /// edge, at the origin and 1 km out, gives a finite certificate with the diagonal normal.
    #[test]
    fn an_upright_capsule_at_a_box_edge_is_certified() {
        let capsule = Capsule::new_y(0.5, 0.35);
        let b = rapier3d::parry::shape::Cuboid::new(Vector::new(1.0, 1.0, 1.0));
        for origin in [0.0f32, 1000.0] {
            let pose2 = Pose::from_translation(Vector::new(origin, 0.0, -origin));
            let at = Pose::from_translation(Vector::new(origin + 1.3, 0.0, -origin + 1.3));
            let c = contact(&at, &capsule, &pose2, &b, None).expect("certified");
            // The centre's offset from the edge, as the `f32` pose holds it.
            let off = f64::from(origin + 1.3) - f64::from(origin) - 1.0;
            let offz = f64::from(-origin + 1.3) - f64::from(-origin) - 1.0;
            let want = (off * off + offz * offz).sqrt() - f64::from(0.35f32);
            assert!(c.dist_lo <= want && want - c.dist_lo < 1e-9, "{c:?}");
            let k = (off * off + offz * offz).sqrt();
            let (sx, sz) = (off / k, offz / k);
            let e = ((c.normal[0] - sx).powi(2) + c.normal[1].powi(2) + (c.normal[2] - sz).powi(2))
                .sqrt();
            assert!(e <= c.normal_err && c.normal_err < 1e-5, "{e:e} {c:?}");
            assert_eq!(c.feature, Feature::Edge);
        }
    }
}
