//! PHYS-25 PR B: the character mover's advance and ground probe, with no shape cast. The design
//! is the physics spec's "The character mover": every swept query is an advance whose stop is
//! proven by certified lower bounds (PHYS-32's support lines and face-plane lines), checked at
//! the pose the caller assigns.

use std::cell::{Cell, RefCell};

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::shape::Shape;

use super::{clip, Ctx, GroundInfo, MoveHits, MoveResult, MoveSettings, Pushes, GROUND_PROBE, UP};
use crate::convert::m3;
use crate::local_frame::precise::{self, FaceLine, Few, SLOPE_PAD};
use crate::query::QueryEntry;
use crate::query::SweepHit;
use crate::types::ColliderHandle;

/// The band under the skin a stop may end in: the level is `skin − TAU`.
pub(crate) const TAU: f32 = 1e-4;
/// The final check's margin over the level.
pub(crate) const DELTA: f32 = 1e-6;
/// Detection's queries per part (counting t = 0), the advance's shared final-check budget, and
/// re-placement rounds.
pub(crate) const K: u32 = 4;
/// A part at or under the level at the start stops the move only if it approaches by more than
/// this (u·dir under it).
pub(crate) const TANGENT: f32 = -1e-4;
/// The probe raises when the least walkable gap is under `skin − RAISE_EPS`.
pub(crate) const RAISE_EPS: f32 = 1e-7;
/// A placement within this of the skin is at the skin.
pub(crate) const STOP_EPS: f32 = 1e-6;
/// The `f64` rounding of moving a sample's line to another advance's axis (its offset and
/// projection, at coordinates up to a few km): a constant far above it and far below δ.
pub(crate) const REUSE_PAD: f64 = 1e-11;
/// R168: the error allowed on PHYS-32's `witness_rel` (each of its terms is under 1e-12 at
/// coordinates and part sizes up to a few km).
pub(crate) const WITNESS_ERR: f64 = 1e-9;
/// The values-only line's allowance for an uncertified sample's own error.
pub(crate) const VALUES_PAD: f64 = 1e-6;

/// Counters of the mover's outcomes on this thread, since the last [`take_counters`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoverCounters {
    /// Advances made.
    pub advances: u64,
    /// Depenetration's pushes out of static colliders (either controller), for R86's and R89's
    /// "no static push".
    pub static_pushes: u64,
    /// Of them, pushes out of a steep (not walkable) static: a wall, never the floor's own
    /// re-seating.
    pub steep_static_pushes: u64,
    /// Shape casts made by the controller before the mover (`faults::set_mover_off`), for the
    /// cost row's "no more queries than today" (R84(2)).
    pub casts: u64,
    /// Part-queries made, and of them the ones PHYS-32 certified.
    pub queries: u64,
    pub certified: u64,
    /// Parts detection cleared on face-plane and reused lines alone.
    pub face_clears: u64,
    /// Lines from earlier samples in the same call put in an advance's envelopes.
    pub reused_lines: u64,
    /// Stops at t = 0 taken by R168's pose-resolution gate.
    pub pose_gate_stops: u64,
    /// PHYS-39: placements made on the t = 0 sample's two bounds, with no query
    /// (`Ctx::place_by_bounds`).
    pub bound_places: u64,
    /// PHYS-39: parts the probe's start pass left unqueried because a capsule or ball neighbour
    /// is surely too steep to walk on (`Ctx::surely_steep`).
    pub steep_skips: u64,
    /// I1 screens and measurements.
    pub screened: u64,
    pub end_checks: u64,
    /// Final-check failures, by class: cleared, placed, unresolved, band start, guarded.
    pub final_triggers: [u64; 5],
    /// Re-placement rounds and prefix stops.
    pub rounds: u64,
    pub prefix_stops: u64,
    /// Start fallbacks, and those from a guarded part.
    pub fallbacks: u64,
    pub guard_fallbacks: u64,
    /// Queries PHYS-32 could not certify, by class: cuboid, hull, triangle, field triangle,
    /// capsule, other (a cylinder or cone).
    pub uncertified: [u64; 6],
    /// The ground probe: raises, raises a ceiling cut short, probes ending under the skin,
    /// overlaps not raised out of.
    pub probe_raises: u64,
    pub raise_blocked: u64,
    pub probe_under_skin: u64,
    pub probe_overlap: u64,
    /// The probe's start pass skipped on face-plane lines.
    pub start_pass_screened: u64,
    /// PHYS-35: candidate parts left out of an advance or the probe's start pass by their reach
    /// bound, with no query and no face-plane lines.
    pub reach_culled: u64,
    /// Parts whose face-plane lines were taken from earlier in the call at the same centre.
    pub reused_faces: u64,
    /// Advances that started overlapping another character (its gap under 0), and the deepest
    /// such overlap in micrometres (R90).
    pub pawn_start_overlaps: u64,
    pub pawn_overlap_max_um: u64,
    /// By the part's shape class (cuboid, hull, triangle, field triangle, capsule, other):
    /// part-queries, I1 measurements and I1 screens (R164(2)'s trace).
    pub by_class: [[u64; 3]; 6],
    /// Addendum 22 (b): part-queries by the controller's step (a move iteration 0, step-up's
    /// raise 1, across 2 and descent 3, the probe for `was_grounded` 4, the snap 5, the final
    /// ground probe 6) and by phase (detection's t = 0 sample 0, its bounded queries 1,
    /// placement 2, the final check and re-placement 3).
    pub by_step: [[u64; 4]; 7],
}

/// A part's face-plane lines at one centre: (collider, part, the centre's bits, the lines).
type KnownFaces = (ColliderHandle, u32, [u32; 3], Few<FaceLine, 3>);

thread_local! {
    static COUNTERS: Cell<MoverCounters> = Cell::new(MoverCounters::default());
    /// Samples taken in this `move_and_slide` call, by (collider, part): every one bounds the
    /// gap at any translated pose of the same capsule, so each seeds later advances' envelopes.
    static CACHE: RefCell<Vec<(ColliderHandle, u32, Sample)>> = const { RefCell::new(Vec::new()) };
    /// The envelope's break points, reused.
    static BREAKS: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
    /// Spare buffers, so a warm move allocates nothing (R84(1)): an advance's candidates and
    /// part states (kept empty, their lifetimes renewed by [`recycle`]), and parts' lines and
    /// samples.
    static CANDS: Cell<Vec<(&'static QueryEntry, u32)>> = const { Cell::new(Vec::new()) };
    /// PHYS-39: the call's candidate colliders ([`Near`]), reused.
    static NEAR: Cell<Vec<&'static QueryEntry>> = const { Cell::new(Vec::new()) };
    /// An advance's detection order (PHYS-35): each candidate's reach bound and its index.
    static ORDER: Cell<Vec<(f64, u32)>> = const { Cell::new(Vec::new()) };
    /// PHYS-39: each candidate's box, by its index, for the reach bound up to a stop.
    static BOXES: Cell<Vec<Option<Aabb>>> = const { Cell::new(Vec::new()) };
    static PARTS: Cell<Vec<PartState<'static>>> = const { Cell::new(Vec::new()) };
    static LINES: RefCell<Vec<Vec<Line>>> = const { RefCell::new(Vec::new()) };
    static SAMPLES: RefCell<Vec<Vec<Sample>>> = const { RefCell::new(Vec::new()) };
    /// Face-plane lines computed in this `move_and_slide` call, by (collider, part, centre's
    /// bits): a part met again at the same centre (the probe's start pass and its descent, the
    /// ground probe and the first advance) takes them from here (R84's fifth lever). Keyed by the
    /// exact centre, so the lines are the ones a fresh computation gives, bit for bit.
    static FACES: RefCell<Vec<KnownFaces>> =
        const { RefCell::new(Vec::new()) };
}

/// An empty `Vec<U>` on `v`'s buffer, for an element type of the same layout (here the same type
/// under another lifetime): the standard library collects a mapped `into_iter` in place, so the
/// capacity is kept and nothing is allocated (`tests/mover_alloc.rs` counts it).
fn recycle<T, U>(mut v: Vec<T>) -> Vec<U> {
    v.clear();
    v.into_iter().map(|_| unreachable!()).collect()
}

/// PHYS-39: how far past an advance's box the call's cache of candidate colliders reaches when
/// it is gathered. A later advance whose box lies inside the cached box filters the cache; one
/// that does not gathers it again around itself. Only a cost choice: either way the candidates
/// are the BVH's.
const NEAR_MARGIN: f32 = 0.5;

/// PHYS-39: one `move_and_slide` call's candidate colliders: every collider the BVH gives for a
/// box (after the call's filter), and the box. Its advances and start passes run in a small
/// region, and the scene does not change within the call, so each one whose box lies inside
/// the cached box takes, from the cache, the colliders whose own box meets its box under the
/// BVH's own leaf test: exactly the set the BVH gives for it, since a collider whose box meets
/// a box inside the cached one meets the cached one. Then the parts and their order follow as
/// before. A rewound view is not cached.
pub(super) struct Near<'a> {
    at: Cell<Option<Aabb>>,
    entries: RefCell<Vec<&'a QueryEntry>>,
}

impl Default for Near<'_> {
    fn default() -> Self {
        Near {
            at: Cell::new(None),
            entries: RefCell::new(recycle(NEAR.with(Cell::take))),
        }
    }
}

impl Drop for Near<'_> {
    fn drop(&mut self) {
        NEAR.with(|n| n.set(recycle(std::mem::take(self.entries.get_mut()))));
    }
}

fn contains(outer: &Aabb, inner: &Aabb) -> bool {
    (0..3).all(|k| outer.mins[k] <= inner.mins[k] && inner.maxs[k] <= outer.maxs[k])
}

/// Whether PHYS-39's mover changes are on (the call's candidate cache and placement on the start
/// sample's bounds): always, but under the `test-faults` switch (`phys39`) that turns them off.
fn near_on() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::phys39_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

fn take_cands<'a>() -> Vec<(&'a QueryEntry, u32)> {
    recycle(CANDS.with(Cell::take))
}

fn give_cands(v: Vec<(&QueryEntry, u32)>) {
    CANDS.with(|c| c.set(recycle(v)));
}

fn take_parts<'a>() -> Vec<PartState<'a>> {
    recycle(PARTS.with(Cell::take))
}

/// A buffer from `pool`, with room for at least `room` items: the pool hands its buffers out in
/// turn, so each is sized once for a busy part rather than grown again whenever a busy part
/// draws a small one (R84(1)).
fn pooled<T>(pool: &'static std::thread::LocalKey<RefCell<Vec<Vec<T>>>>, room: usize) -> Vec<T> {
    let mut v = pool.with(|p| p.borrow_mut().pop()).unwrap_or_default();
    v.reserve(room);
    v
}

/// Puts a part state's buffers back.
fn give_part(ps: PartState<'_>) {
    let (mut l, mut s) = (ps.lines, ps.samples);
    l.clear();
    s.clear();
    LINES.with(|p| p.borrow_mut().push(l));
    SAMPLES.with(|p| p.borrow_mut().push(s));
}

/// Puts the part states' buffers back.
fn give_parts(mut v: Vec<PartState<'_>>) {
    v.drain(..).for_each(give_part);
    PARTS.with(|c| c.set(recycle(v)));
}

/// This thread's counters since the last call, which resets them.
pub fn take_counters() -> MoverCounters {
    COUNTERS.with(|c| c.replace(MoverCounters::default()))
}

pub(super) fn count(f: impl FnOnce(&mut MoverCounters)) {
    COUNTERS.with(|c| {
        let mut v = c.get();
        f(&mut v);
        c.set(v);
    });
}

// Mutations of the mover, for the tests that must catch them. Always 0 outside tests. PHYS-39:
// 40 and 46 also turn off placement on the start sample's bounds (`place_by_bounds`), which
// runs after R159's shortcut and R168's gate, so their arms keep comparing what they did; 47
// places on the bounds without the upper bound's check (a false stop short of the skin).
#[cfg(test)]
thread_local! {
    pub(crate) static MUTANT: Cell<u8> = const { Cell::new(0) };
    /// Every line put in an envelope, while `Some`: the part, the move and the line (the
    /// grader's soundness check, R79(4)).
    pub(crate) static LINE_LOG: RefCell<Option<Vec<LineRec>>> = const { RefCell::new(None) };
    /// Called on every part-query (the grader, R79(4)): the part, the centre the query was made at,
    /// the prediction and the sample.
    pub(crate) static GRADER: RefCell<Option<Grader>> = const { RefCell::new(None) };
    /// Called on every part the I1 screen passes (the grader measures it, R163(3)(iv)): the
    /// part, the assigned pose P and the part's threshold.
    pub(crate) static SCREENED: RefCell<Option<ScreenHook>> = const { RefCell::new(None) };
    /// R163(4): where the per-line screen and ρ(n_p)'s screen disagree, as [α, α measured under
    /// the threshold, β with the certified bound at P under the threshold, β over it], and the
    /// least measured margin of an α.
    pub(crate) static SCREEN_DIFF: Cell<([u64; 4], f64)> = const { Cell::new(([0; 4], f64::INFINITY)) };
    /// R168's difference list: the gate's stops classed against detection without it as [the
    /// same stop, (γ) the same pose at another t, another pose, no stop (clear), no stop (the
    /// end of a proven prefix)], whether it is on, and the
    /// greatest t detection without the gate took.
    pub(crate) static GAMMA: Cell<([u64; 5], bool, f32)> = const { Cell::new(([0; 5], false, 0.0)) };
    /// Addendum 22 (a): of the gate's class (ε) stops, those where detection without the gate
    /// and with a raised budget (`RAISED`) returns s0 itself, and those where it does not.
    pub(crate) static EPSILON: Cell<[u64; 2]> = const { Cell::new([0; 2]) };
    /// Detection's budget in place of K − 1, while `Some` (the class (ε) check only).
    pub(crate) static RAISED: Cell<Option<u32>> = const { Cell::new(None) };
}

/// The screen's hook: the part, P, the threshold.
#[cfg(test)]
pub(crate) type ScreenHook = Box<dyn FnMut(&QueryEntry, u32, Vector, f32)>;

#[cfg(test)]
thread_local! {
    /// Which step of `move_and_slide` makes the queries that follow, for the grader: a move
    /// iteration 0, the step-up's raise 1, its move across 2 and its descent 3, the probe for
    /// `was_grounded` 4, the snap 5, the final ground probe 6.
    pub(crate) static CALLER: Cell<u8> = const { Cell::new(0) };
}

#[inline]
fn set_caller(c: u8) {
    #[cfg(test)]
    CALLER.with(|x| x.set(c));
    STEP.with(|x| x.set([c, 3]));
}

thread_local! {
    /// The step and phase the next part-queries count under (`MoverCounters::by_step`).
    static STEP: Cell<[u8; 2]> = const { Cell::new([0, 3]) };
}

#[inline]
fn set_phase(p: u8) {
    STEP.with(|x| {
        let [c, _] = x.get();
        x.set([c, p]);
    });
}

/// One recorded line: the part, the move's start and direction, and the line.
#[cfg(test)]
pub(crate) type LineRec = (ColliderHandle, u32, Vector, Vector, Line);

/// The grader's hook on a part-query.
#[cfg(test)]
pub(crate) type Grader = Box<dyn FnMut(&QueryEntry, u32, [f64; 3], f32, &Sample)>;

/// R37's injected loose query (mutants 38 and 39): the certified lower bound off by this much.
#[cfg(test)]
const LOOSE: f64 = 1e-5;
#[cfg(not(test))]
const LOOSE: f64 = 0.0;

#[inline]
fn mutant() -> u8 {
    #[cfg(test)]
    {
        MUTANT.with(Cell::get)
    }
    #[cfg(not(test))]
    {
        0
    }
}

/// Starts a `move_and_slide` call: the samples of the last call are dropped.
pub(super) fn begin_call() {
    if mutant() != 32 {
        CACHE.with(|c| c.borrow_mut().clear());
        FACES.with(|f| f.borrow_mut().clear());
    }
}

/// One `f32` ulp of `x`.
pub(crate) fn ulp(x: f32) -> f32 {
    let a = x.abs();
    f32::from_bits(a.to_bits() + 1) - a
}

/// ρ(n, P): the pose's rounding along `n` plus the query's error.
pub(crate) fn rho(n: Vector, p: Vector) -> f32 {
    (0..3).map(|i| n[i].abs() * ulp(p[i])).sum::<f32>() + 1e-6
}

/// The largest `f32` not above `x`.
pub(crate) fn f32_down(x: f64) -> f32 {
    let f = x as f32;
    if f64::from(f) > x {
        f32::from_bits(if f > 0.0 {
            f.to_bits() - 1
        } else {
            f.to_bits() + 1
        })
    } else {
        f
    }
}

fn d3(v: Vector) -> [f64; 3] {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The pose at `t` along a move: the one `f32` expression the mover both checks and assigns.
#[inline]
pub(crate) fn pose_at(start: Vector, dir: Vector, t: f32) -> Vector {
    start + dir * t
}

/// The point `start + dir·t` of the move's exact line, in `f64`.
pub(crate) fn on_line(start: Vector, dir: Vector, t: f32) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(start[i]) + f64::from(dir[i]) * f64::from(t))
}

/// The last `f32` t in [0, len] whose pose is the start's: `pose_at` is monotone in t on every
/// axis, so the t assigning the start's pose are [0, T], found by bisection on t's bits
/// (ordered for t ≥ 0).
pub(crate) fn start_pose_span(start: Vector, dir: Vector, len: f32) -> f32 {
    let p0 = pose_at(start, dir, 0.0);
    if pose_at(start, dir, len) == p0 {
        return len;
    }
    let (mut lo, mut hi) = (0u32, len.to_bits());
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if pose_at(start, dir, f32::from_bits(mid)) == p0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    f32::from_bits(lo)
}

/// Whether the pose at `b` is the pose at `a`, or within one ulp of it on every axis.
fn same_pose(start: Vector, dir: Vector, a: f32, b: f32) -> bool {
    let (pa, pb) = (pose_at(start, dir, a), pose_at(start, dir, b));
    (0..3).all(|i| (pb[i] - pa[i]).abs() < ulp(pa[i]))
}

// ---------- The envelope ----------

/// One lower line of a part's gap along a move: `c + m·(x − t) − es·|x − t|`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Line {
    pub t: f64,
    pub c: f64,
    pub m: f64,
    pub es: f64,
    /// A certified line: the certificate's direction u it shifts along (`m` is u·dir). A
    /// values-only line is only 1-Lipschitz in the pose; its `u` is the sample's `f32` normal,
    /// used by no bound (mutant 44 only).
    pub u: [f64; 3],
    pub cert: bool,
}

impl Line {
    pub(crate) fn at(&self, x: f64) -> f64 {
        self.c + self.m * (x - self.t) - self.es * (x - self.t).abs()
    }

    /// R163: a lower bound on the gap at the assigned pose P, from the line at `x`, whose
    /// exact point is E, with `pe` = P − E in `f64` (from [`on_line`]) and `dev` = |pe|.
    /// - A certified line comes from a certificate whose L(u) moves by exactly u·v under a
    ///   translation v of the capsule (R71(1)). The gap at P is then at least
    ///   line(x) + u·(P − E) − SLOPE_PAD·|P − E|: the line's own slope pad grows by at most
    ///   SLOPE_PAD over the extra |P − E|. A reused line's REUSE_PAD is already in its `c`.
    /// - A values-only line: the gap is 1-Lipschitz in the pose, so at least line(x) − |P − E|.
    /// - Both less [`SCREEN_PAD`] for the arithmetic.
    pub(crate) fn at_pose(&self, x: f64, pe: [f64; 3], dev: f64) -> f64 {
        let at = self.at(x) - SCREEN_PAD;
        match (self.cert, mutant()) {
            (_, 3) => at,
            (true, 43) => at - dot3(self.u, pe) - SLOPE_PAD * dev * (1.0 + 1e-12),
            (false, 44) => at + dot3(self.u, pe),
            (true, _) => at + dot3(self.u, pe) - SLOPE_PAD * dev * (1.0 + 1e-12),
            (false, _) => at - dev,
        }
    }
}

/// R163's ε: the `f64` error of [`Line::at_pose`], derived.
/// - E = `on_line`: start + dir·t, each product of two `f32` exact in `f64`, so one rounding per
///   axis, at most 2⁻⁵³·|E_i|. P − E is then exact (Sterbenz: P and E agree to within 2⁻¹⁰
///   relative). |u·(E error)| ≤ √3·2⁻⁵³·max|E_i|: 7.9e-13 for |E_i| ≤ 4,096 m (a pawn stays
///   within 1,088 m of its region's origin).
/// - The dot product u·(P − E): |P − E| ≤ 2⁻²³·max|P_i|, so its rounding is under 1e-19.
/// - line(x) = c + m·(x − t) − es·|x − t|: at most 4·2⁻⁵³ of |c| + (|m| + es)·|x − t|; with
///   |c| and |x − t| under 64 m in one call, under 6e-14.
/// - SLOPE_PAD·|P − E| and the sums: under 1e-20.
///
/// The total is under 1e-12, so 1e-9 holds it with a factor of 1,000 to spare.
pub(crate) const SCREEN_PAD: f64 = 1e-9;

/// R163's I1 screen: some line, moved to P by its own shift, is above the threshold.
pub(crate) fn screen<'l>(
    lines: impl IntoIterator<Item = &'l Line>,
    x: f64,
    pe: [f64; 3],
    dev: f64,
    thr: f32,
) -> bool {
    lines
        .into_iter()
        .any(|l| l.at_pose(x, pe, dev) > f64::from(thr))
}

/// The final check's I1 screen for one part: R163's per-line shift over its face lines and its
/// envelope's lines; ρ(n_p)'s screen under mutant 42.
#[allow(clippy::too_many_arguments)]
pub(crate) fn i1_screen(
    faces: &[(Line, Vector)],
    lines: &[Line],
    x: f64,
    pe: [f64; 3],
    dev: f64,
    n_p: Vector,
    pose: Vector,
    thr: f32,
) -> bool {
    if mutant() == 42 {
        screen_rho(faces, lines, x, n_p, pose, thr)
    } else {
        screen(faces.iter().map(|(l, _)| l).chain(lines), x, pe, dev, thr)
    }
}

/// The I1 screen R162 found unsound: every face line less ρ at its own normal, and the
/// envelope less ρ at `n_p`, the part's last sample's normal. For mutant 42 and the tests.
pub(crate) fn screen_rho(
    faces: &[(Line, Vector)],
    lines: &[Line],
    x: f64,
    n_p: Vector,
    pose: Vector,
    thr: f32,
) -> bool {
    let r = |n: Vector| f64::from(rho(n, pose));
    faces.iter().any(|(l, n)| l.at(x) - r(*n) > f64::from(thr))
        || env_at(lines, x) - r(n_p) > f64::from(thr)
}

/// The envelope (the largest line) at `x`; −∞ with no lines.
pub(crate) fn env_at(lines: &[Line], x: f64) -> f64 {
    lines
        .iter()
        .map(|l| l.at(x))
        .fold(f64::NEG_INFINITY, f64::max)
}

/// PHYS-39: the arithmetic allowance of [`one_clears`]. A line's value at x is computed to
/// within 4·2⁻⁵³ of |c| + (|m| + es)·|x − t| (as for [`SCREEN_PAD`]): under 6e-14 for the call's
/// sizes, under 64 m. 1e-9 holds both ends' and any interior point's rounding with room.
const ONE_PAD: f64 = 1e-9;

/// PHYS-39: whether one line alone keeps the envelope at or above `thr` on `[a, b]`, so that
/// [`env_min`]'s minimum there is at least `thr` too, with no breakpoints. A line
/// c + m·(x − t) − es·|x − t| with es ≥ 0 is concave, so its exact least value on `[a, b]` is at
/// an end; computed at both ends at least `thr` + [`ONE_PAD`], its computed value at every
/// point `env_min` evaluates is at least `thr`, and the envelope is at least the line. So a
/// caller that asks `env_min(..).0 >= thr` gets the same answer, bit for bit, when this is true.
pub(crate) fn one_clears(lines: &[Line], a: f64, b: f64, thr: f64) -> bool {
    let bar = thr + ONE_PAD;
    lines
        .iter()
        .any(|l| l.es >= 0.0 && l.at(a) >= bar && l.at(b) >= bar)
}

/// Every point of `[a, b]` where the envelope can change slope, with `a` and `b`, sorted, into
/// the reused buffer, then `f` on it.
fn with_breaks<R>(lines: &[Line], a: f64, b: f64, f: impl FnOnce(&[f64]) -> R) -> R {
    BREAKS.with(|buf| {
        let mut xs = buf.borrow_mut();
        xs.clear();
        xs.push(a);
        xs.push(b);
        let half = |l: &Line, k: usize| {
            if k == 0 {
                (l.m + l.es, l.c, l.t)
            } else {
                (l.m - l.es, l.c, l.t)
            }
        };
        for (i, li) in lines.iter().enumerate() {
            if li.t > a && li.t < b {
                xs.push(li.t);
            }
            for ki in 0..2 {
                let (si, ci, ti) = half(li, ki);
                for lj in &lines[i..] {
                    for kj in 0..2 {
                        let (sj, cj, tj) = half(lj, kj);
                        if si != sj {
                            let x = (cj - ci + si * ti - sj * tj) / (si - sj);
                            if x > a && x < b {
                                xs.push(x);
                            }
                        }
                    }
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        xs.dedup();
        f(&xs)
    })
}

/// The envelope's minimum over `[a, b]` and where it is reached (the first such point).
pub(crate) fn env_min(lines: &[Line], a: f64, b: f64) -> (f64, f64) {
    with_breaks(lines, a, b, |xs| {
        let mut best = (f64::INFINITY, a);
        for &x in xs {
            let v = env_at(lines, x);
            if v < best.0 {
                best = (v, x);
            }
        }
        best
    })
}

/// The end of the proven prefix: the largest `x` in `[a, b]` with the envelope at least `thr` on
/// all of `[a, x]`; `a` if it is under `thr` at `a`.
pub(crate) fn env_prefix(lines: &[Line], a: f64, b: f64, thr: f64) -> f64 {
    if env_at(lines, a) < thr {
        return a;
    }
    with_breaks(lines, a, b, |xs| {
        for w in xs.windows(2) {
            let (x0, x1) = (w[0], w[1]);
            let (v0, v1) = (env_at(lines, x0), env_at(lines, x1));
            if v1 < thr {
                // Linear on [x0, x1]. Where rounding puts the interpolated crossing under `thr`,
                // bisect back between x0 and it, never to x0 itself.
                let x = x0 + (v0 - thr) / (v0 - v1) * (x1 - x0);
                if env_at(lines, x) >= thr {
                    return x;
                }
                let (mut lo, mut hi) = (x0, x);
                for _ in 0..64 {
                    let m = 0.5 * (lo + hi);
                    if env_at(lines, m) >= thr {
                        lo = m;
                    } else {
                        hi = m;
                    }
                }
                return lo;
            }
        }
        b
    })
}

// ---------- Samples ----------

/// One query of a part with the capsule centred at `at` (`f64`, world-local).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub at: [f64; 3],
    /// Where on the current advance it was taken (0 for a sample from another pose).
    pub t: f32,
    /// The gap.
    pub d: f32,
    /// PHYS-32's certified lower bound; NaN when uncertified.
    pub lo: f64,
    /// The certificate's direction, world axes (unit), when certified.
    pub u: [f64; 3],
    /// The normal out of the part, `f32`.
    pub n: Vector,
    /// The witness on the part.
    pub point: Vector,
    /// A point of the part relative to `at`, `f64`, and its error bound: PHYS-32's
    /// `witness_rel` (1e-9) when certified, else `point − at` with `point`'s rounding and 1e-6.
    pub w: [f64; 3],
    pub w_err: f64,
}

impl Sample {
    pub(crate) fn certified(&self) -> bool {
        !self.lo.is_nan()
    }

    /// The sample's lower line along the move `start + dir·x`. A certified sample's L(u) shifts
    /// by exactly u·v under a translation v of the capsule, so the gap at `start + dir·x` is at
    /// least `lo + u·(start + dir·x − at) − SLOPE_PAD·|start + dir·x − at|`. With `t0` the
    /// projection of `at` on the line and `w` its offset, that is the line below. Without a
    /// certificate the gap is 1-Lipschitz in the pose.
    pub(crate) fn line(&self, start: Vector, dir: Vector) -> Line {
        let (s, v) = (d3(start), d3(dir));
        let vv = dot3(v, v);
        let rel = [self.at[0] - s[0], self.at[1] - s[1], self.at[2] - s[2]];
        let t0 = dot3(v, rel) / vv;
        let w = [0, 1, 2].map(|i| rel[i] - v[i] * t0);
        let wn = dot3(w, w).sqrt();
        let vn = vv.sqrt();
        if self.certified() {
            let pad = if mutant() == 27 { 0.0 } else { SLOPE_PAD };
            Line {
                t: t0,
                c: self.lo - dot3(self.u, w) - SLOPE_PAD * wn - REUSE_PAD,
                m: if mutant() == 41 {
                    dot3(d3(self.n), v)
                } else {
                    dot3(self.u, v)
                },
                es: pad * vn * (1.0 + 1e-12),
                u: self.u,
                cert: true,
            }
        } else {
            Line {
                t: t0,
                c: f64::from(self.d) - VALUES_PAD - wn,
                m: 0.0,
                es: vn * (1.0 + 1e-12),
                u: d3(self.n),
                cert: false,
            }
        }
    }
}

/// The class of a part for the counters: cuboid, hull, triangle, field triangle, capsule, other.
fn class_of(shape: &dyn Shape) -> usize {
    if shape.as_cuboid().is_some() {
        0
    } else if shape.as_convex_polyhedron().is_some() {
        1
    } else if shape.as_trimesh().is_some() || shape.as_triangle().is_some() {
        2
    } else if shape.as_heightfield().is_some() {
        3
    } else if shape.as_capsule().is_some() {
        4
    } else if let Some(c) = shape.as_compound() {
        let _ = c;
        5
    } else {
        5
    }
}

fn is_composite(s: &dyn Shape) -> bool {
    s.as_trimesh().is_some() || s.as_heightfield().is_some() || s.as_compound().is_some()
}

/// Whether PHYS-35's reach cull is on: always, but under the `test-faults` switch that restores
/// the mover before it for the pins and the cost rows.
fn reach_cull() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::reach_cull_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

/// The bounds of one part in the query's frame (`f32`, as parry computes them): a mesh's or a
/// height field's triangle, a compound's part, or the collider's own box.
fn part_box(e: &QueryEntry, part: u32) -> Option<Aabb> {
    if let Some(mesh) = e.shape.as_trimesh() {
        Some(mesh.triangle(part).compute_aabb(&e.pose))
    } else if let Some(field) = e.shape.as_heightfield() {
        field.triangle_at_id(part).map(|t| t.compute_aabb(&e.pose))
    } else if let Some(c) = e.shape.as_compound() {
        c.shapes()
            .get(part as usize)
            .map(|(pose, shape)| shape.compute_aabb(&(e.pose * *pose)))
    } else {
        Some(e.aabb)
    }
}

/// What the advance knows about one part.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// Proven at least the level over `[0, len]`, or beyond reach.
    Clear,
    /// Triggered and placed.
    Placed,
    /// Detection's budget ran out: resolved by the final check.
    Unresolved,
    /// Started under the level and not approaching: held to its start.
    BandStart,
    /// Skipped by the guard: resolved by the final check.
    Guarded,
}

impl Kind {
    fn class(self) -> usize {
        match self {
            Kind::Clear => 0,
            Kind::Placed => 1,
            Kind::Unresolved => 2,
            Kind::BandStart => 3,
            Kind::Guarded => 4,
        }
    }
}

/// One part in an advance.
#[derive(Clone)]
pub(super) struct PartState<'a> {
    entry: &'a QueryEntry,
    part: u32,
    /// The part's index among the advance's candidates, in collider-then-part order.
    idx: u32,
    kind: Kind,
    lines: Vec<Line>,
    /// This advance's own samples, with their `t`.
    samples: Vec<Sample>,
    /// The face-plane lines' normals, for I1's screen at P. The lines themselves are the first
    /// `nfaces` of `lines` (PHYS-39: kept once, so a part state moves 200 bytes less).
    face_n: [Vector; 3],
    nfaces: usize,
}

impl PartState<'_> {
    /// The face-plane lines with their normals, and how many.
    fn faces(&self) -> ([(Line, Vector); 3], usize) {
        let none = Line {
            t: 0.0,
            c: f64::NEG_INFINITY,
            m: 0.0,
            es: 0.0,
            u: [0.0; 3],
            cert: false,
        };
        let mut f = [(none, Vector::ZERO); 3];
        for (k, (l, n)) in self
            .lines
            .iter()
            .zip(&self.face_n)
            .take(self.nfaces)
            .enumerate()
        {
            f[k] = (*l, *n);
        }
        (f, self.nfaces)
    }

    /// Adds a line to the part's envelope (and, in tests, to the grader's record).
    fn push_line(&mut self, start: Vector, dir: Vector, l: Line) {
        #[cfg(test)]
        LINE_LOG.with(|g| {
            if let Some(v) = g.borrow_mut().as_mut() {
                v.push((self.entry.collider, self.part, start, dir, l));
            }
        });
        #[cfg(not(test))]
        let _ = (start, dir);
        self.lines.push(l);
    }

    fn s0(&self) -> Option<&Sample> {
        self.samples.iter().find(|s| s.t == 0.0)
    }

    /// The last sample before `t` above `skin`, else the first.
    fn left_of(&self, t: f32, skin: f32) -> Option<Sample> {
        self.samples
            .iter()
            .filter(|s| s.t < t && s.d > skin)
            .max_by(|x, y| x.t.total_cmp(&y.t))
            .or_else(|| self.samples.iter().min_by(|x, y| x.t.total_cmp(&y.t)))
            .copied()
    }
}

/// Where an advance stopped, and on what.
#[derive(Clone, Copy)]
pub(super) struct Stop<'a> {
    pub t: f32,
    pub at: Sample,
    pub entry: &'a QueryEntry,
    pub part: u32,
}

/// An advance's outcome: `t`, the pose `pose_at(start, dir, t)` the caller assigns, and the stop.
#[derive(Clone, Copy)]
pub(super) struct Adv<'a> {
    pub t: f32,
    pub pose: Vector,
    pub stop: Option<Stop<'a>>,
}

enum Outcome {
    Clear,
    Trigger(Sample),
    Prefix(f32),
}

impl<'a> Ctx<'a> {
    /// PHYS-35's reach bound: a lower bound on the part's gap at every pose the move reaches from
    /// t = 0 to `t`, the exact line's and the assigned `f32` pose's alike, with no query. It is
    /// the distance between the part's box and the box of the capsule's core segment swept over
    /// `[0, t]` (each of the four ends on the exact line in `f64`), less the radius and a pad:
    /// 1e-6 m plus 16 `f32` ulps of the largest coordinate either box reaches, which holds the
    /// rounding of the part's `f32` box (a few ulps of its corners) and the assigned pose's offset
    /// from the exact line (one ulp an axis). −∞ when the part has no box.
    fn reach_bound(&self, e: &QueryEntry, part: u32, start: Vector, dir: Vector, t: f32) -> f64 {
        self.reach_of(part_box(e, part), &self.swept(start, dir, t))
    }

    /// PHYS-39: the box of the capsule's core segment swept over `[0, t]` along `start + dir·x`,
    /// the first half of [`Self::reach_bound`], computed once for every candidate of an advance.
    fn swept(&self, start: Vector, dir: Vector, t: f32) -> [[f64; 3]; 2] {
        let seg = &self.capsule.segment;
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for x in [0.0, t] {
            let c = on_line(start, dir, x);
            for p in [seg.a, seg.b] {
                for k in 0..3 {
                    let v = c[k] + f64::from(p[k]);
                    lo[k] = lo[k].min(v);
                    hi[k] = hi[k].max(v);
                }
            }
        }
        [lo, hi]
    }

    /// [`Self::reach_bound`] from the part's box and the swept box ([`Self::swept`]).
    fn reach_of(&self, bx: Option<Aabb>, &[lo, hi]: &[[f64; 3]; 2]) -> f64 {
        let Some(bx) = bx else {
            return f64::NEG_INFINITY;
        };
        let (mut d2, mut big) = (0.0f64, 0.0f64);
        for k in 0..3 {
            let (bl, bh) = (f64::from(bx.mins[k]), f64::from(bx.maxs[k]));
            let g = (bl - hi[k]).max(lo[k] - bh).max(0.0);
            d2 += g * g;
            big = big
                .max(bl.abs())
                .max(bh.abs())
                .max(lo[k].abs())
                .max(hi[k].abs());
        }
        let pad = 1e-6 + 16.0 * f64::from(ulp(f32_down(big).max(1.0)));
        d2.sqrt() - f64::from(self.capsule.radius) - pad
    }

    /// The parts whose bounds meet `aabb`, in collider-then-part order.
    pub(super) fn candidates(&self, aabb: &Aabb, out: &mut Vec<(&'a QueryEntry, u32)>) {
        out.clear();
        if !self.near_candidates(aabb, out) {
            self.bvh_candidates(aabb, out);
        }
        out.sort_by(|a, b| a.0.collider.cmp(&b.0.collider).then(a.1.cmp(&b.1)));
    }

    /// [`Self::candidates`] from the BVH itself, unsorted.
    pub(super) fn bvh_candidates(&self, aabb: &Aabb, out: &mut Vec<(&'a QueryEntry, u32)>) {
        let query: &'a crate::query::SceneQuery = self.query;
        for tree in query.trees() {
            for found in tree.by_aabb(aabb).filter(|e| self.filter.passes(e)) {
                // The iterator's entries borrow `aabb` too; the tree's own entry outlives it.
                let Some(e) = tree.find(found.collider) else {
                    continue;
                };
                if is_composite(&*e.shape) {
                    let local = aabb.transform_by(&e.pose.inverse());
                    let mut push =
                        |i: u32, _: crate::local_frame::composite::Part| out.push((e, i));
                    crate::local_frame::composite::for_each_part(&*e.shape, &local, &mut push);
                } else {
                    out.push((e, 0));
                }
            }
        }
    }

    /// The call cache's box, in tests.
    #[cfg(test)]
    pub(super) fn near_box(&self) -> Option<Aabb> {
        self.near.at.get()
    }

    /// PHYS-39: [`Self::candidates`]' parts from the call's cache ([`Near`]), gathering it
    /// around `aabb` first when `aabb` is not inside it; `false` when the view is rewound.
    fn near_candidates(&self, aabb: &Aabb, out: &mut Vec<(&'a QueryEntry, u32)>) -> bool {
        if !near_on() {
            return false;
        }
        let mut near = self.near.entries.borrow_mut();
        if !self.near.at.get().is_some_and(|at| contains(&at, aabb)) {
            near.clear();
            self.near.at.set(None);
            let wide = aabb.loosened(NEAR_MARGIN);
            let query: &'a crate::query::SceneQuery = self.query;
            for tree in query.trees() {
                if !tree.collect_by_aabb(&wide, &mut near) {
                    near.clear();
                    return false;
                }
            }
            near.retain(|e| self.filter.passes(e));
            self.near.at.set(Some(wide));
        }
        for &e in near.iter() {
            if !crate::query::aabb_meets(&e.aabb, aabb) {
                continue;
            }
            if is_composite(&*e.shape) {
                let local = aabb.transform_by(&e.pose.inverse());
                let mut push = |i: u32, _: crate::local_frame::composite::Part| out.push((e, i));
                crate::local_frame::composite::for_each_part(&*e.shape, &local, &mut push);
            } else {
                out.push((e, 0));
            }
        }
        true
    }

    /// One query of `part` with the capsule centred at `at64` (the `f32` pose `at32` for the
    /// default mode). Recorded in the call's cache.
    fn query_part(
        &self,
        e: &'a QueryEntry,
        part: u32,
        at64: [f64; 3],
        at32: Vector,
        prediction: f32,
    ) -> Sample {
        let k = class_of(&*e.shape);
        count(|c| {
            c.queries += 1;
            let [step, phase] = STEP.with(Cell::get);
            c.by_step[usize::from(step).min(6)][usize::from(phase).min(3)] += 1;
            c.by_class[k][0] += 1;
        });
        let part_of = is_composite(&*e.shape).then_some(part);
        let cert = precise::contact_at(
            at64,
            Rotation::IDENTITY,
            &self.capsule,
            &e.pose,
            &*e.shape,
            part_of,
        );
        let s = match cert {
            Some(c) => {
                count(|k| k.certified += 1);
                let u = c.normal;
                Sample {
                    at: at64,
                    t: 0.0,
                    d: c.dist,
                    lo: match mutant() {
                        33 => c.dist_lo + f64::from(self.capsule.radius),
                        38 => c.dist_lo + LOOSE,
                        39 => c.dist_lo - LOOSE,
                        _ => c.dist_lo,
                    },
                    u,
                    n: Vector::new(u[0] as f32, u[1] as f32, u[2] as f32),
                    point: c.point,
                    w: c.witness_rel,
                    w_err: WITNESS_ERR,
                }
            }
            None => {
                let cls = class_of(&*e.shape);
                count(|k| k.uncertified[cls] += 1);
                let at = Pose::from_translation(at32);
                let got = if let Some(c2) = e.shape.as_capsule() {
                    let first = crate::query::query_first(&self.filter, e.body);
                    crate::capsule_pair::contact(&at, &self.capsule, &e.pose, c2, prediction, first)
                        .map(|c| (c.dist, c.normal, c.point))
                } else if is_composite(&*e.shape) {
                    crate::local_frame::composite::one_part_contact(
                        &at,
                        &self.capsule,
                        &e.pose,
                        &*e.shape,
                        part,
                        prediction,
                    )
                    .map(|c| (c.dist, c.normal2.normalize_or_zero(), c.point2))
                } else {
                    crate::query::core_contact(&at, &self.capsule, &e.pose, &*e.shape, prediction)
                        .map(|c| (c.dist, c.normal2.normalize_or_zero(), c.point2))
                };
                let (d, n, point) = got.unwrap_or((prediction, Vector::ZERO, at32));
                let claimed = mutant() == 37 && n != Vector::ZERO;
                Sample {
                    at: d3(at32),
                    t: 0.0,
                    d,
                    lo: if claimed { f64::from(d) } else { f64::NAN },
                    u: if claimed { d3(n) } else { [f64::NAN; 3] },
                    n,
                    point,
                    w: [0, 1, 2].map(|i| f64::from(point[i]) - f64::from(at32[i])),
                    w_err: (0..3).map(|i| f64::from(ulp(point[i]))).sum::<f64>() + 1e-6 + 1e-9,
                }
            }
        };
        CACHE.with(|c| c.borrow_mut().push((e.collider, part, s)));
        #[cfg(test)]
        GRADER.with(|g| {
            if let Some(f) = g.borrow_mut().as_mut() {
                f(e, part, s.at, prediction, &s);
            }
        });
        s
    }

    /// The part's sample at `t` on the move's exact line.
    fn sample_at(
        &self,
        ps: &mut PartState<'a>,
        start: Vector,
        dir: Vector,
        t: f32,
        prediction: f32,
    ) -> Sample {
        let s = Sample {
            t,
            ..self.query_part(
                ps.entry,
                ps.part,
                on_line(start, dir, t),
                pose_at(start, dir, t),
                prediction,
            )
        };
        ps.push_line(start, dir, s.line(start, dir));
        ps.samples.push(s);
        s
    }

    /// A part's state at the start of an advance: its face-plane lines and the lines of every
    /// earlier sample of it in this call.
    fn part_state(
        &self,
        e: &'a QueryEntry,
        part: u32,
        start: Vector,
        dir: Vector,
    ) -> PartState<'a> {
        let mut ps = PartState {
            entry: e,
            part,
            idx: 0,
            kind: Kind::Clear,
            lines: pooled(&LINES, 16),
            samples: pooled(&SAMPLES, 8),
            face_n: [Vector::ZERO; 3],
            nfaces: 0,
        };
        let part_of = is_composite(&*e.shape).then_some(part);
        let (s64, v64) = (d3(start), d3(dir));
        let key = (
            e.collider,
            part,
            [start.x.to_bits(), start.y.to_bits(), start.z.to_bits()],
        );
        let known = FACES.with(|f| {
            f.borrow()
                .iter()
                .find(|(h, p, c, _)| (*h, *p, *c) == key)
                .map(|x| x.3)
        });
        let fls = if let Some(fls) = known {
            count(|k| k.reused_faces += 1);
            fls
        } else {
            let fls = precise::face_lines(
                s64,
                Rotation::IDENTITY,
                &self.capsule,
                &e.pose,
                &*e.shape,
                part_of,
            );
            FACES.with(|f| f.borrow_mut().push((key.0, key.1, key.2, fls)));
            fls
        };
        for fl in fls.iter().take(3) {
            let (m, es) = fl.support_line(v64);
            let c = match mutant() {
                #[cfg(test)]
                28 => fl.wrong_side,
                29 => fl.dist_lo + f64::from(self.capsule.radius),
                _ => fl.dist_lo,
            };
            let l = Line {
                t: 0.0,
                c,
                m,
                es,
                u: fl.normal,
                cert: true,
            };
            debug_assert_eq!(ps.lines.len(), ps.nfaces);
            ps.push_line(start, dir, l);
            ps.face_n[ps.nfaces] = Vector::new(
                fl.normal[0] as f32,
                fl.normal[1] as f32,
                fl.normal[2] as f32,
            );
            ps.nfaces += 1;
        }
        if mutant() != 34 {
            CACHE.with(|c| {
                for (h, p, s) in c.borrow().iter() {
                    if *h == e.collider && *p == part {
                        ps.push_line(start, dir, s.line(start, dir));
                        count(|k| k.reused_lines += 1);
                    }
                }
            });
        }
        ps
    }

    /// Refines the part's envelope over `[a, b]` until it is at least `thr` (clear), a sample is
    /// at or under `trig` (trigger), or `budget` runs out or the next pose repeats a sample's
    /// (the end of the proven prefix). Each query is at the envelope's minimum over `[a, b]`.
    #[allow(clippy::too_many_arguments)]
    fn bound_part(
        &self,
        ps: &mut PartState<'a>,
        start: Vector,
        dir: Vector,
        prediction: f32,
        (a, b): (f32, f32),
        thr: f32,
        trig: f32,
        budget: &Cell<u32>,
    ) -> Outcome {
        let (a64, b64, thr64) = (f64::from(a), f64::from(b), f64::from(thr));
        loop {
            if one_clears(&ps.lines, a64, b64, thr64) {
                return Outcome::Clear;
            }
            let (m, xmin) = env_min(&ps.lines, a64, b64);
            if m >= thr64 {
                return Outcome::Clear;
            }
            let x = f32_down(xmin).clamp(a, b);
            if budget.get() == 0 || ps.samples.iter().any(|s| same_pose(start, dir, s.t, x)) {
                return Outcome::Prefix(
                    f32_down(env_prefix(&ps.lines, a64, b64, thr64)).clamp(a, b),
                );
            }
            budget.set(budget.get() - 1);
            let s = self.sample_at(ps, start, dir, x, prediction);
            if s.d <= trig {
                return Outcome::Trigger(s);
            }
        }
    }

    /// Places a triggered part at the skin between `left` (above it) and `right` (under it), on
    /// the samples' lower lines in `f64`, rounded down to `f32`, with the chord as the upper
    /// bound. At most `K − used` queries.
    #[allow(clippy::too_many_arguments)]
    fn place(
        &self,
        ps: &mut PartState<'a>,
        start: Vector,
        dir: Vector,
        mut left: Sample,
        mut right: Option<Sample>,
        used: &Cell<u32>,
        prediction: f32,
    ) -> Sample {
        let skin = self.skin;
        let skin64 = f64::from(skin);
        loop {
            if left.d - skin <= STOP_EPS {
                return left;
            }
            let ll = left.line(start, dir);
            let (dl, sl, esl) = (ll.at(f64::from(left.t)), ll.m, ll.es);
            if sl >= f64::from(TANGENT) {
                return left;
            }
            let mut t64 = f64::from(left.t) + (dl - skin64) / (esl - sl);
            if let Some(r) = right {
                let rl = r.line(start, dir);
                let (dr, sr, esr) = (rl.at(f64::from(r.t)), rl.m, rl.es);
                if sr + esr < 0.0 {
                    t64 = t64.max(f64::from(r.t) + (dr - skin64) / (-sr - esr));
                }
                t64 = t64.min(f64::from(r.t));
            }
            let mut t = f32_down(t64).max(left.t);
            if let Some(r) = right {
                t = t.min(r.t);
                // Both lines prove d(t) ≥ skin; the chord proves d(t) ≤ about it.
                let chord =
                    left.d + (r.d - left.d) * (t - left.t) / (r.t - left.t).max(f32::MIN_POSITIVE);
                if chord - skin <= STOP_EPS {
                    let along = dir - left.n * dir.dot(left.n);
                    return Sample {
                        t,
                        d: skin,
                        point: left.point + along * (t - left.t),
                        ..left
                    };
                }
            }
            if same_pose(start, dir, left.t, t) || used.get() >= K {
                return left;
            }
            used.set(used.get() + 1);
            let s = self.sample_at(ps, start, dir, t, prediction);
            if (s.d - skin).abs() <= STOP_EPS {
                return s;
            }
            if s.d > skin {
                left = s;
            } else {
                right = Some(s);
            }
        }
    }

    /// An upper bound on the capsule's gap to the part along `start + dir·x`, x in [0, len]: the
    /// distance from the core segment to the sample's witness (a point of the part), less the
    /// radius, plus the witness's `f32` rounding and 1e-6. The distance from a point to a
    /// translated segment is convex in x, so its least value over [0, len] is at the ends or at a
    /// piece's own minimiser; the bound and the candidate with the least value are returned.
    fn upper(
        &self,
        s0: &Sample,
        start: Vector,
        dir: Vector,
        len: f32,
        rel: bool,
    ) -> (impl Fn(f64) -> f64 + use<>, f64) {
        // R159's form: the `f32` witness against the segment at the start, in world `f64`. R168's
        // (`rel`): the sample's witness relative to its centre (`at` is the start for t = 0),
        // against the segment relative to the centre, with the witness's own error bound.
        let (c, d, p) = if rel {
            ([0.0; 3], d3(dir), s0.w)
        } else {
            (d3(start), d3(dir), d3(s0.point))
        };
        let a = [0, 1, 2].map(|i| c[i] + f64::from(self.capsule.segment.a[i]));
        let b = [0, 1, 2].map(|i| c[i] + f64::from(self.capsule.segment.b[i]));
        let ab = [0, 1, 2].map(|i| b[i] - a[i]);
        let ab2 = dot3(ab, ab);
        let pa = [0, 1, 2].map(|i| p[i] - a[i]);
        let pb = [0, 1, 2].map(|i| p[i] - b[i]);
        let len = f64::from(len);
        let radius = f64::from(self.capsule.radius);
        let pad: f64 = if rel {
            s0.w_err
        } else {
            (0..3).map(|i| f64::from(ulp(s0.point[i]))).sum::<f64>() + 1e-6
        };
        // The distance at x: the witness, moved by −dir·x, to the segment at the start.
        let at = move |x: f64| {
            let w = [0, 1, 2].map(|i| pa[i] - d[i] * x);
            let k = if ab2 > 0.0 {
                (dot3(w, ab) / ab2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let e = [0, 1, 2].map(|i| w[i] - ab[i] * k);
            dot3(e, e).sqrt()
        };
        let mut xs = [0.0, len, dot3(pa, d), dot3(pb, d), 0.0, 0.0, 0.0];
        let (dab, paab) = (dot3(d, ab), dot3(pa, ab));
        if ab2 > 0.0 {
            // The interior piece: the distance to the segment's line, a quadratic in x.
            let dp = [0, 1, 2].map(|i| d[i] - ab[i] * dab / ab2);
            let wp = [0, 1, 2].map(|i| pa[i] - ab[i] * paab / ab2);
            let dp2 = dot3(dp, dp);
            if dp2 > 0.0 {
                xs[4] = dot3(wp, dp) / dp2;
            }
            // Where the nearest point leaves the interior, at either end.
            if dab != 0.0 {
                xs[5] = paab / dab;
                xs[6] = (paab - ab2) / dab;
            }
        }
        let (mut least, mut xl) = (f64::INFINITY, 0.0);
        for x in xs {
            let x = x.clamp(0.0, len);
            let v = at(x);
            if v < least {
                (least, xl) = (v, x);
            }
        }
        let _ = least;
        (move |x: f64| at(x) - radius + pad, xl)
    }

    /// Whether the capsule's gap to the part is proven to fall to `level` somewhere on
    /// `start + dir·x`, x in [0, len], by [`Self::upper`]; a missed minimum only loses the
    /// shortcut.
    fn reaches(&self, s0: &Sample, start: Vector, dir: Vector, len: f32, level: f32) -> bool {
        let (up, xl) = self.upper(s0, start, dir, len, false);
        up(xl) <= f64::from(level)
    }

    /// R168's gate: whether the gap's first crossing of the skin is at or before the last `f32`
    /// t that assigns the start's pose. With T that t, the set of t assigning the start's pose
    /// is [0, T] (`pose_at` is monotone in t on every axis). [`Self::upper`] is at least the gap
    /// and convex: if it reaches the level at its least candidate x_l, its first crossing of the
    /// skin x₁ is at most x_l, and before x_l it is non-increasing. So x₁ ≤ T when T ≥ x_l, and
    /// otherwise exactly when the bound at T is at or under the skin; the gap's own crossing is
    /// no later than x₁.
    fn pose_gate(&self, s0: &Sample, start: Vector, dir: Vector, len: f32, level: f32) -> bool {
        debug_assert!(s0.t == 0.0 && s0.at == d3(start));
        let (up, xl) = self.upper(s0, start, dir, len, true);
        if up(xl) > f64::from(level) {
            return false;
        }
        let t = start_pose_span(start, dir, len);
        f64::from(t) >= xl || up(f64::from(t)) <= f64::from(self.skin)
    }

    /// Detection on one part, then placement.
    fn detect(
        &self,
        ps: &mut PartState<'a>,
        start: Vector,
        dir: Vector,
        len: f32,
    ) -> Option<Sample> {
        let skin = self.skin;
        let level = skin - TAU;
        let prediction = skin + len + 1e-3;
        // Face-plane and reused lines alone keep the part at or above level + δ: clear.
        let bar = if mutant() == 31 { level } else { level + DELTA };
        let (len64, bar64) = (f64::from(len), f64::from(bar));
        if !ps.lines.is_empty()
            && (one_clears(&ps.lines, 0.0, len64, bar64)
                || env_min(&ps.lines, 0.0, len64).0 >= bar64)
        {
            count(|c| c.face_clears += 1);
            ps.kind = Kind::Clear;
            return None;
        }
        set_phase(0);
        let s0 = self.sample_at(ps, start, dir, 0.0, prediction);
        set_phase(3);
        if ps.entry.character && s0.d < 0.0 {
            let um = (f64::from(-s0.d) * 1e6).ceil() as u64;
            count(|c| {
                c.pawn_start_overlaps += 1;
                c.pawn_overlap_max_um = c.pawn_overlap_max_um.max(um);
            });
        }
        let approaching = s0.n.dot(dir) < TANGENT;
        if s0.d <= level + STOP_EPS {
            ps.kind = if approaching {
                Kind::Placed
            } else {
                Kind::BandStart
            };
            return approaching.then_some(s0);
        }
        // Already at the skin, approaching, and the path proven to reach the level within the
        // step by an upper bound on the gap (review addendum 19): placement would return this
        // sample, so it is returned without the bound's queries.
        if approaching
            && s0.d - skin <= STOP_EPS
            && mutant() != 40
            && self.reaches(&s0, start, dir, len, level)
        {
            ps.kind = Kind::Placed;
            return Some(s0);
        }
        // R168: approaching, the path proven to reach the level within the step, and every t up
        // to where the upper bound reaches the skin assigns the start's pose (at once for a start
        // under the skin). The gap's own crossing is no later, and `pose_at` is monotone in t on
        // every axis, so any stop placement could take assigns this same pose: the stop is t = 0.
        if approaching && mutant() != 40 && mutant() != 46 {
            let gate = if mutant() == 45 {
                s0.d - skin <= 6e-5 && self.reaches(&s0, start, dir, len, level)
            } else {
                self.pose_gate(&s0, start, dir, len, level)
            };
            if gate {
                #[cfg(test)]
                self.shadow_gate(ps, start, dir, len, s0);
                ps.kind = Kind::Placed;
                count(|c| c.pose_gate_stops += 1);
                return Some(s0);
            }
        }
        // PHYS-39: approaching, and the upper bound proves the gap reaches the level within the
        // step, so the part triggers: placed on the t = 0 sample's lower line and upper bound
        // when they pin the skin crossing, with no query.
        if approaching
            && mutant() != 40
            && mutant() != 46
            && near_on()
            && let Some(at) = self.place_by_bounds(start, dir, len, &s0)
        {
            ps.kind = Kind::Placed;
            count(|c| c.bound_places += 1);
            return Some(at);
        }
        self.detect_bounded(ps, start, dir, len, s0)
    }

    /// PHYS-39: placement on the t = 0 sample's own bounds. Its lower line (the certificate's
    /// support line, or the values-only line) is under the gap along the whole move, and
    /// [`Self::upper`]'s convex bound (R168's form, from the sample's witness) is over it. When
    /// the upper bound reaches the level within `[0, len]`, the part triggers there; t is where
    /// the lower line falls to the skin, rounded down to `f32`. The line is decreasing, so the gap
    /// is above the skin on all of `[0, t)` (no earlier stop); when the upper bound is at most
    /// skin + `STOP_EPS` at t, the gap at t is within `STOP_EPS` of the skin, which is what
    /// placement's queries look for. The stop's sample is the start sample moved along the
    /// surface to t, as placement's chord returns one. `None` when the bounds do not pin it: the
    /// bounded queries and placement follow as before.
    pub(super) fn place_by_bounds(
        &self,
        start: Vector,
        dir: Vector,
        len: f32,
        s0: &Sample,
    ) -> Option<Sample> {
        let skin = self.skin;
        let level = skin - TAU;
        let (up, xl) = self.upper(s0, start, dir, len, true);
        // Every test is written to fail on a NaN: `le` and `lt` are false for one.
        let le = |a: f64, b: f64| a <= b;
        if !le(up(xl), f64::from(level)) {
            return None;
        }
        let line = s0.line(start, dir);
        let slope = line.m - line.es;
        if !le(slope, f64::from(TANGENT)) || slope == f64::from(TANGENT) {
            return None;
        }
        let skin64 = f64::from(skin);
        let t = f32_down((line.at(0.0) - skin64) / -slope).clamp(0.0, len);
        let t64 = f64::from(t);
        if !le(skin64, line.at(t64))
            || (mutant() != 47 && !le(up(t64), skin64 + f64::from(STOP_EPS)))
        {
            return None;
        }
        let along = dir - s0.n * dir.dot(s0.n);
        Some(Sample {
            t,
            d: skin,
            point: s0.point + along * t,
            ..*s0
        })
    }

    /// R168's difference list, in tests: the stop detection without the gate would have taken,
    /// on a copy of the part's state with every hook and counter restored, classed as the same
    /// stop, (γ) the same pose at another t, or anything else.
    #[cfg(test)]
    fn shadow_gate(&self, ps: &PartState<'a>, start: Vector, dir: Vector, len: f32, s0: Sample) {
        if !GAMMA.with(|g| g.get().1) {
            return;
        }
        let counters = COUNTERS.with(Cell::get);
        let cache = CACHE.with(|c| c.borrow().len());
        let grader = GRADER.with(|g| g.borrow_mut().take());
        let lines = LINE_LOG.with(|g| g.borrow_mut().take());
        let mut copy = ps.clone();
        let old = self.detect_bounded(&mut copy, start, dir, len, s0);
        // Class (ε): the end of a proven prefix. With a raised budget, detection without the
        // gate finds the trigger and places at s0 (Addendum 22 (a)).
        let eps = (old.is_none() && copy.kind == Kind::Unresolved).then(|| {
            let mut again = ps.clone();
            RAISED.with(|r| r.set(Some(64)));
            let o = self.detect_bounded(&mut again, start, dir, len, s0);
            RAISED.with(|r| r.set(None));
            o.is_some_and(|o| o.t == 0.0 && o.d == s0.d)
        });
        COUNTERS.with(|c| c.set(counters));
        CACHE.with(|c| c.borrow_mut().truncate(cache));
        GRADER.with(|g| *g.borrow_mut() = grader);
        LINE_LOG.with(|g| *g.borrow_mut() = lines);
        let class = match old {
            Some(o) if o.t == 0.0 => 0,
            Some(o) if pose_at(start, dir, o.t) == pose_at(start, dir, 0.0) => 1,
            Some(_) => 2,
            None if copy.kind == Kind::Clear => 3,
            None => 4,
        };
        if class >= 2 && std::env::var("EUC_GAMMA_TRACE").is_ok() {
            let skin = self.skin;
            println!(
                "R168 outside γ: class {class}, old t {:?}, s0.d − skin {:.3e}, u·dir {:.3}, T {:?}, len {len:.4}, start {start:?}, dir {dir:?}",
                old.map(|o| o.t),
                s0.d - skin,
                s0.n.dot(dir),
                start_pose_span(start, dir, len)
            );
        }
        if let Some(ok) = eps {
            EPSILON.with(|e| {
                let mut v = e.get();
                v[usize::from(!ok)] += 1;
                e.set(v);
            });
        }
        GAMMA.with(|g| {
            let (mut k, on, mut most) = g.get();
            k[class] += 1;
            if let Some(o) = old {
                most = most.max(o.t);
            }
            g.set((k, on, most));
        });
    }

    /// Detection's bounded queries and placement, after the shortcuts.
    fn detect_bounded(
        &self,
        ps: &mut PartState<'a>,
        start: Vector,
        dir: Vector,
        len: f32,
        s0: Sample,
    ) -> Option<Sample> {
        let skin = self.skin;
        let level = skin - TAU;
        let prediction = skin + len + 1e-3;
        #[cfg(test)]
        let budget = Cell::new(RAISED.with(Cell::get).unwrap_or(K - 1));
        #[cfg(not(test))]
        let budget = Cell::new(K - 1);
        set_phase(1);
        let outcome = self.bound_part(
            ps,
            start,
            dir,
            prediction,
            (0.0, len),
            level,
            level + STOP_EPS,
            &budget,
        );
        set_phase(2);
        let r = match outcome {
            Outcome::Clear => {
                ps.kind = Kind::Clear;
                None
            }
            Outcome::Prefix(_) => {
                ps.kind = Kind::Unresolved;
                None
            }
            Outcome::Trigger(hit) => {
                let left = ps.left_of(hit.t, skin).unwrap_or(s0);
                let right = (hit.d < skin).then_some(hit);
                // Saturating: a raised budget (the class (ε) check) can exceed K.
                let used = Cell::new(K.saturating_sub(budget.get()));
                let placed = if left.d <= skin {
                    left
                } else {
                    self.place(ps, start, dir, left, right, &used, prediction)
                };
                ps.kind = Kind::Placed;
                Some(placed)
            }
        };
        set_phase(3);
        r
    }

    /// One advance: the capsule centred at `start` moves `len` along the unit `dir`. `guard` is
    /// the part the previous slide stopped on at t = 0: skipped in detection, never in the final
    /// check.
    pub(super) fn advance(
        &self,
        start: Vector,
        dir: Vector,
        len: f32,
        guard: Option<(ColliderHandle, u32)>,
    ) -> Adv<'a> {
        count(|c| c.advances += 1);
        let a = self.capsule.compute_aabb(&Pose::from_translation(start));
        let b = self
            .capsule
            .compute_aabb(&Pose::from_translation(pose_at(start, dir, len)));
        let mut cands = take_cands();
        self.candidates(&a.merged(&b).loosened(self.skin), &mut cands);
        // PHYS-35: the parts are detected nearest first by their reach bound over the whole
        // move, and once a stop is found at t, a part whose reach bound over [0, t] is above the
        // skin is left out, as a part outside the candidates' box is: it is at least the skin away
        // at every pose up to the stop, so it can be neither the stop nor under the level at the
        // final check's pose (t only falls there). The stop is the least t and, among equal t,
        // the first in collider-then-part order, as before; the parts go to the final check in
        // that order.
        let cull = reach_cull();
        let mut order = ORDER.with(Cell::take);
        order.clear();
        let mut boxes = BOXES.with(Cell::take);
        boxes.clear();
        let whole = self.swept(start, dir, len);
        for (i, &(e, part)) in cands.iter().enumerate() {
            let lo = if cull {
                let bx = part_box(e, part);
                boxes.push(bx);
                self.reach_of(bx, &whole)
            } else {
                f64::NEG_INFINITY
            };
            order.push((lo, i as u32));
        }
        // The swept box up to the current best stop, as it was last computed.
        let mut upto: Option<(f32, [[f64; 3]; 2])> = None;
        if cull {
            order.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        }
        let mut parts = take_parts();
        let mut best: Option<Stop<'a>> = None;
        let mut best_idx = 0u32;
        for &(lo, i) in &order {
            let (e, part) = cands[i as usize];
            let guarded = guard == Some((e.collider, part));
            if cull && !guarded {
                // The bound over [0, b.t] is at least the one over [0, len] (a smaller swept
                // box and pad, and every step of `reach_of` monotone), so a part culled on the
                // whole move needs no second bound.
                let lo = match best {
                    Some(b) if b.t < len && lo <= f64::from(self.skin) => {
                        let sw = match upto {
                            Some((t, sw)) if t == b.t => sw,
                            _ => {
                                let sw = self.swept(start, dir, b.t);
                                upto = Some((b.t, sw));
                                sw
                            }
                        };
                        self.reach_of(boxes[i as usize], &sw)
                    }
                    _ => lo,
                };
                if lo > f64::from(self.skin) {
                    count(|c| c.reach_culled += 1);
                    continue;
                }
            }
            let mut ps = self.part_state(e, part, start, dir);
            ps.idx = i;
            if guarded {
                ps.kind = Kind::Guarded;
                parts.push(ps);
                continue;
            }
            if let Some(at) = self.detect(&mut ps, start, dir, len)
                && best.is_none_or(|b| at.t < b.t || (at.t == b.t && i < best_idx))
            {
                best = Some(Stop {
                    t: at.t,
                    at,
                    entry: e,
                    part,
                });
                best_idx = i;
            }
            parts.push(ps);
        }
        if cull {
            parts.sort_unstable_by_key(|p| p.idx);
        }
        ORDER.with(|o| o.set(order));
        BOXES.with(|b| b.set(boxes));
        let t = best.map_or(len, |b| b.t);
        let adv = self.final_check(start, dir, len, t, best, &mut parts);
        give_parts(parts);
        give_cands(cands);
        adv
    }

    /// I1 at the assigned pose (screened by the envelope less ρ(P), else measured) and I2 by
    /// `bound_part` for every part detection did not prove, with a shared budget of K; a prefix
    /// moves `t` back as one round; a failure re-places the part over `[0, t]`; then the start.
    fn final_check(
        &self,
        start: Vector,
        dir: Vector,
        len: f32,
        mut t: f32,
        mut stop: Option<Stop<'a>>,
        parts: &mut [PartState<'a>],
    ) -> Adv<'a> {
        let level = self.skin - TAU;
        let prediction = self.skin + len + 1e-3;
        if mutant() == 1 {
            return Adv {
                t,
                pose: pose_at(start, dir, t),
                stop,
            };
        }
        let shared = Cell::new(K);
        // Guarded parts take their t = 0 sample here.
        for ps in parts.iter_mut() {
            if ps.kind == Kind::Guarded && ps.samples.is_empty() && mutant() != 8 {
                count(|c| c.end_checks += 1);
                self.sample_at(ps, start, dir, 0.0, prediction);
            }
        }
        let mut rounds = 0u32;
        loop {
            let pose = pose_at(start, dir, t);
            let checked = if mutant() == 2 {
                pose_at(start, dir, len)
            } else {
                pose
            };
            // |P − E|: the assigned pose off the exact line's point.
            let pe = {
                let ex = on_line(start, dir, t);
                [0, 1, 2].map(|k| f64::from(pose[k]) - ex[k])
            };
            let dev_p = dot3(pe, pe).sqrt();
            let mut failed: Option<(usize, Sample)> = None;
            let mut prefix: Option<(usize, f32)> = None;
            for (i, ps) in parts.iter_mut().enumerate() {
                let class = ps.kind.class();
                let approaching = ps.s0().is_some_and(|s0| s0.n.dot(dir) < TANGENT);
                if (mutant() == 4 && !approaching) || (mutant() == 5 && class == 4) {
                    continue;
                }
                // A part that started under level + δ sinks no faster than its start sample's
                // own support line (R55(3), restored by R82).
                // I1 at P takes the line at t; I2 over [0, t] takes its least value there, at an
                // end (the line is c + m·x − es·|x|, linear on x ≥ 0): taking the value at t
                // over the whole interval failed a part the move leaves, whose line rises, at
                // x = 0 (R90's overlapped pawn beside a wall locked).
                let (thr, thr_over) = match ps.s0() {
                    Some(s0) if s0.d < level + DELTA => {
                        let line = s0.line(start, dir);
                        let r = f64::from(rho(s0.n, pose));
                        let at_t = line.at(f64::from(t));
                        let least = if mutant() == 36 {
                            at_t
                        } else {
                            at_t.min(line.at(0.0))
                        };
                        (f32_down(at_t - r), f32_down(least - r))
                    }
                    _ => (level + DELTA, level + DELTA),
                };
                let proven = class <= 1 || (mutant() == 9 && class == 2);
                #[cfg(test)]
                let mut alpha = false;
                if proven {
                    // I1 by screening (R163): each line moved to P by its own shift.
                    let tt = f64::from(t);
                    let n_p = ps
                        .samples
                        .last()
                        .map_or(Vector::new(1.0, 1.0, 1.0), |s| s.n);
                    let (faces, nf) = ps.faces();
                    let faces = &faces[..nf];
                    let screened = i1_screen(faces, &ps.lines, tt, pe, dev_p, n_p, pose, thr);
                    #[cfg(test)]
                    {
                        let old = screen_rho(faces, &ps.lines, tt, n_p, pose, thr);
                        let new = screen(
                            faces.iter().map(|(l, _)| l).chain(ps.lines.iter()),
                            tt,
                            pe,
                            dev_p,
                            thr,
                        );
                        if new && !old {
                            let at = precise::contact_at(
                                d3(checked),
                                Rotation::IDENTITY,
                                &self.capsule,
                                &ps.entry.pose,
                                &*ps.entry.shape,
                                is_composite(&*ps.entry.shape).then_some(ps.part),
                            );
                            let under = at.is_none_or(|c| f32_down(c.dist_lo) < thr);
                            SCREEN_DIFF.with(|d| {
                                let (mut k, w) = d.get();
                                k[if under { 2 } else { 3 }] += 1;
                                d.set((k, w));
                            });
                        }
                        alpha = old && !new;
                    }
                    if screened {
                        let k = class_of(&*ps.entry.shape);
                        count(|c| {
                            c.screened += 1;
                            c.by_class[k][2] += 1;
                        });
                        #[cfg(test)]
                        SCREENED.with(|h| {
                            if let Some(h) = h.borrow_mut().as_mut() {
                                h(ps.entry, ps.part, pose, thr);
                            }
                        });
                        continue;
                    }
                }
                let k = class_of(&*ps.entry.shape);
                count(|c| {
                    c.end_checks += 1;
                    c.by_class[k][1] += 1;
                });
                let g = Sample {
                    t,
                    ..self.query_part(ps.entry, ps.part, d3(checked), checked, prediction)
                };
                let gd = if g.certified() { f32_down(g.lo) } else { g.d };
                #[cfg(test)]
                if alpha {
                    SCREEN_DIFF.with(|d| {
                        let (mut k, w) = d.get();
                        k[0] += 1;
                        k[1] += u64::from(gd < thr);
                        d.set((k, w.min(f64::from(gd) - f64::from(thr))));
                    });
                }
                if gd < thr {
                    failed = Some((i, g));
                    break;
                }
                if proven {
                    continue;
                }
                // I2 is proven on the exact line start → E; the real path to P is within |P − E|.
                ps.push_line(start, dir, g.line(start, dir));
                ps.samples.push(g);
                let thr2 = if mutant() == 6 {
                    thr_over
                } else {
                    f32_down(f64::from(thr_over) - dev_p)
                };
                match self.bound_part(ps, start, dir, prediction, (0.0, t), thr2, thr2, &shared) {
                    Outcome::Clear => {}
                    Outcome::Trigger(s) => {
                        failed = Some((i, s));
                        break;
                    }
                    Outcome::Prefix(p) => {
                        prefix = Some((i, p));
                        break;
                    }
                }
            }
            if failed.is_none() && prefix.is_none() {
                return Adv { t, pose, stop };
            }
            let i = failed.map_or_else(|| prefix.map_or(0, |p| p.0), |f| f.0);
            let class = if failed.is_some() {
                parts[i].kind.class()
            } else {
                2
            };
            count(|c| c.final_triggers[class] += 1);
            let (e, part) = (parts[i].entry, parts[i].part);
            let fall_back = |g: Option<Sample>, guarded: bool| {
                count(|c| {
                    c.fallbacks += 1;
                    if guarded {
                        c.guard_fallbacks += 1;
                    }
                });
                let at = g.map_or(
                    Sample {
                        at: d3(start),
                        t: 0.0,
                        d: 0.0,
                        lo: f64::NAN,
                        u: [f64::NAN; 3],
                        n: -dir,
                        point: start,
                        w: [0.0; 3],
                        w_err: f64::INFINITY,
                    },
                    |g| Sample { t: 0.0, ..g },
                );
                Adv {
                    t: 0.0,
                    pose: start,
                    stop: Some(Stop {
                        t: 0.0,
                        at,
                        entry: e,
                        part,
                    }),
                }
            };
            if class == 4 && failed.is_some() {
                return fall_back(failed.map(|f| f.1), true);
            }
            if rounds >= K || t <= 0.0 {
                return fall_back(
                    failed.map(|f| f.1).or_else(|| parts[i].s0().copied()),
                    false,
                );
            }
            rounds += 1;
            count(|c| c.rounds += 1);
            if let (None, Some((_, p))) = (failed, prefix) {
                count(|c| c.prefix_stops += 1);
                if p <= 0.0 || same_pose(start, dir, p, t) {
                    return fall_back(parts[i].s0().copied(), false);
                }
                let at = parts[i].left_of(p, f32::NEG_INFINITY).map_or(
                    Sample {
                        at: on_line(start, dir, p),
                        t: p,
                        d: level,
                        lo: f64::NAN,
                        u: [f64::NAN; 3],
                        n: -dir,
                        point: start,
                        w: [0.0; 3],
                        w_err: f64::INFINITY,
                    },
                    |l| Sample { t: p, ..l },
                );
                t = p;
                stop = Some(Stop {
                    t,
                    at,
                    entry: e,
                    part,
                });
                continue;
            }
            let (_, g) = failed.expect("a failure");
            // A part cleared on its lines alone has no sample to re-place from: take its t = 0
            // sample now.
            if parts[i].samples.is_empty() && mutant() != 30 {
                count(|c| c.end_checks += 1);
                self.sample_at(&mut parts[i], start, dir, 0.0, prediction);
            }
            let Some(left) = parts[i].left_of(g.t.min(t), self.skin) else {
                return fall_back(Some(g), false);
            };
            let right = (g.d < self.skin).then_some(g);
            let used = Cell::new(0u32);
            let placed = self.place(&mut parts[i], start, dir, left, right, &used, prediction);
            let nt = placed.t.min(t);
            if same_pose(start, dir, nt, t) {
                return fall_back(Some(g), false);
            }
            t = nt;
            stop = Some(Stop {
                t,
                at: placed,
                entry: e,
                part,
            });
        }
    }

    /// The probe's start pass: the least gap at `center` over walkable parts, with no query for
    /// a part whose face-plane and reused lines already bound it at or above `skin − RAISE_EPS`.
    /// `None` when every part is so bounded (no raise can be needed).
    fn start_pass(&self, center: Vector, reach: f32) -> Option<Sample> {
        let skin = self.skin;
        let len = (reach - skin).max(0.0);
        let a = self
            .capsule
            .compute_aabb(&Pose::from_translation(center + UP * skin));
        let b = self
            .capsule
            .compute_aabb(&Pose::from_translation(center - UP * len));
        let mut cands = take_cands();
        self.candidates(&a.merged(&b).loosened(skin), &mut cands);
        let bar = f64::from(skin - RAISE_EPS);
        let mut least: Option<Sample> = None;
        let mut screened = true;
        let cull = reach_cull();
        for &(e, part) in &cands {
            // PHYS-35: a part whose reach bound at the centre is at or above the bar is skipped,
            // as one its lines bound there is.
            if cull && self.reach_bound(e, part, center, -UP, 0.0) >= bar {
                count(|c| c.reach_culled += 1);
                continue;
            }
            let ps = self.part_state(e, part, center, -UP);
            let wrong = mutant() == 35;
            let lower = if wrong {
                ps.lines[..ps.nfaces]
                    .iter()
                    .map(|l| l.c + 1.0)
                    .fold(f64::NEG_INFINITY, f64::max)
            } else {
                env_at(&ps.lines, 0.0)
            };
            give_part(ps);
            if lower >= bar {
                continue;
            }
            screened = false;
            // PHYS-39: only a walkable part's gap counts here, and a capsule or ball part
            // whose nearest direction is surely steep would not be.
            if near_on() && self.surely_steep(e, center) {
                count(|c| c.steep_skips += 1);
                continue;
            }
            let s = self.query_part(e, part, d3(center), center, skin + len + 1e-3);
            if self.walkable(s.n) && least.is_none_or(|l| s.d < l.d) {
                least = Some(s);
            }
        }
        give_cands(cands);
        if screened {
            count(|c| c.start_pass_screened += 1);
        }
        least
    }

    /// PHYS-39: whether a capsule or ball part (not a compound's child) is surely not walkable
    /// with the capsule centred at `center`: the direction from its core to the capsule's core,
    /// at their closest points in `f64` from the `f32` inputs, is under `cos_max_slope` by
    /// `STEEP_MARGIN`, with the cores at least `STEEP_MIN` apart. The precise query's normal is
    /// that direction for these parts, from the same inputs composed in `f64` (PHYS-32): the
    /// `f32` transform of the part's two points moves each by at most an ulp of its coordinates
    /// (6.1e-5 at 1,024 m) and the closest points by no more, so the direction by under
    /// 2·√3·6.1e-5/`STEEP_MIN` = 2.1e-3, a tenth of the margin. Such a part cannot be the start
    /// pass's least walkable part, so its query is skipped.
    pub(super) fn surely_steep(&self, e: &QueryEntry, center: Vector) -> bool {
        const STEEP_MARGIN: f64 = 0.02;
        const STEEP_MIN: f64 = 0.1;
        let (a, b) = if let Some(c) = e.shape.as_capsule() {
            (c.segment.a, c.segment.b)
        } else if e.shape.as_ball().is_some() {
            (Vector::ZERO, Vector::ZERO)
        } else {
            return false;
        };
        let o = [0, 1, 2].map(|i| f64::from(e.pose.translation[i]) - f64::from(center[i]));
        let world = |v: Vector| {
            let w = e.pose.rotation * v;
            [0, 1, 2].map(|i| o[i] + f64::from(w[i]))
        };
        let (p2, q2) = (world(a), world(b));
        let p1 = d3(self.capsule.segment.a);
        let q1 = d3(self.capsule.segment.b);
        let d1 = [0, 1, 2].map(|i| q1[i] - p1[i]);
        let d2 = [0, 1, 2].map(|i| q2[i] - p2[i]);
        let r = [0, 1, 2].map(|i| p1[i] - p2[i]);
        let (aa, ee, f) = (dot3(d1, d1), dot3(d2, d2), dot3(d2, r));
        let clamp01 = |x: f64| {
            if x.is_finite() {
                x.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let (s, t) = if aa <= 0.0 && ee <= 0.0 {
            (0.0, 0.0)
        } else if aa <= 0.0 {
            (0.0, clamp01(f / ee))
        } else {
            let c = dot3(d1, r);
            if ee <= 0.0 {
                (clamp01(-c / aa), 0.0)
            } else {
                let bb = dot3(d1, d2);
                let denom = aa * ee - bb * bb;
                let s = if denom > 0.0 {
                    clamp01((bb * f - c * ee) / denom)
                } else {
                    0.0
                };
                let t = (bb * s + f) / ee;
                if t < 0.0 {
                    (clamp01(-c / aa), 0.0)
                } else if t > 1.0 {
                    (clamp01((bb - c) / aa), 1.0)
                } else {
                    (s, t)
                }
            }
        };
        let v = [0, 1, 2].map(|i| (p1[i] + d1[i] * s) - (p2[i] + d2[i] * t));
        let len = dot3(v, v).sqrt();
        len >= STEEP_MIN && v[1] / len < f64::from(self.cos_max_slope) - STEEP_MARGIN
    }

    /// The probe's descent: an advance down over `reach − skin`. The gap (`t + skin`, or the
    /// start gap for a part already inside the skin), the stop, and the pose.
    pub(super) fn descend(&self, center: Vector, reach: f32) -> Option<(f32, Stop<'a>, Vector)> {
        let len = (reach - self.skin).max(0.0);
        let adv = self.advance(center, -UP, len, None);
        let st = adv.stop?;
        let gap = if st.t <= 0.0 && st.at.d < self.skin {
            st.at.d
        } else {
            st.t + self.skin
        };
        Some((gap, st, adv.pose))
    }

    /// The ground probe that may move the capsule: the start pass, a raise out of the skin when
    /// the least walkable gap is under it (unless that is an overlap), then the descent.
    pub(super) fn probe_place(
        &self,
        center: Vector,
        reach: f32,
    ) -> Option<(f32, Stop<'a>, Vector)> {
        let w = self.start_pass(center, reach);
        let g_w = w.map_or(f32::INFINITY, |s| s.d);
        // An overlap (under level − ρ: a restored save, a teleport, spawned geometry) is not
        // raised out of; it is counted. The raise is then at most (τ + ρ)/cos.
        let overlap = w.is_some_and(|s| g_w < self.skin - TAU - rho(s.n, center)) && mutant() != 25;
        if overlap && g_w < self.skin - RAISE_EPS {
            count(|c| c.probe_overlap += 1);
        }
        let (mut from, mut extra) = (center, 0.0f32);
        if g_w < self.skin - RAISE_EPS && !overlap && mutant() != 21 {
            count(|c| c.probe_raises += 1);
            let h = (self.skin - g_w) / self.cos_max_slope;
            let up = self.advance(center, UP, h, None);
            if up.t < h {
                count(|c| c.raise_blocked += 1);
            }
            from = up.pose;
            extra = up.t;
        }
        let (gap, stop, pose) = self.descend(from, reach + extra)?;
        if gap < self.skin - RAISE_EPS {
            count(|c| c.probe_under_skin += 1);
        }
        Some((gap, stop, pose))
    }
}

impl<'a> Ctx<'a> {
    /// A stop as the hit `move_and_slide` reports, at `distance` along the move.
    fn hit_of(&self, stop: &Stop<'_>, distance: f32) -> SweepHit {
        let e = stop.entry;
        SweepHit {
            position: self.query.world(stop.at.point),
            normal: m3(stop.at.n),
            distance,
            body: e.body,
            collider: e.collider,
            entity: e.entity,
            material: e.material_of(stop.part),
            user_tag: e.user_tag,
            part: e.part,
            penetrating: stop.at.d < 0.0,
        }
    }

    /// The ground under `center` within `reach` by the probe's descent: (gap, hit, walkable).
    fn ground_probe(&self, center: Vector, reach: f32) -> Option<(f32, SweepHit, bool)> {
        let (gap, stop, _) = self.descend(center, reach)?;
        Some((gap, self.hit_of(&stop, gap), self.walkable(stop.at.n)))
    }

    /// Up, across, down, with no cast: the raise and the move across are advances, the descent
    /// the probe. The new centre when the character ends on walkable ground higher than it
    /// started, or with its round foot on the edge of a step it is part of the way up
    /// ([`Self::on_a_step`]), and then the ground's normal further on. `on` is what the character stands on: the round
    /// foot hangs below the edge of a tread it is not all the way on.
    fn step_up_mover(
        &self,
        center: Vector,
        on: &SweepHit,
        across: Vector,
        step: f32,
    ) -> Option<(Vector, Option<Vector>)> {
        let len = across.length();
        if len < 1e-5 || step <= 0.0 {
            return None;
        }
        let dir = across / len;
        set_caller(1);
        let r = self.advance(center, UP, step, None);
        if r.t < 0.01 {
            return None;
        }
        set_caller(2);
        let f = self.advance(r.pose, dir, len, None);
        if f.t < 1e-3 {
            return None;
        }
        set_caller(3);
        let (_, stop, landed) = self.probe_place(f.pose, r.t + self.skin)?;
        if (landed - center).dot(UP) < 1e-3 {
            return None;
        }
        // At a run the raised round foot goes over the edge of a step a little too high: refused like at a walk.
        let foot = center.dot(UP) - self.capsule.segment.b.y - self.capsule.radius - self.skin;
        let ground = foot.max(self.query.local(on.position).dot(UP));
        if stop.at.point.dot(UP) - ground > step + STEP_EPS {
            return None;
        }
        if self.walkable(stop.at.n) {
            return Some((landed, None));
        }
        let top = self.on_a_step(f.pose, dir, r.t, &stop, landed)?;
        Some((landed, Some(top)))
    }

    /// [`Self::on_a_step`] for a character that did not need to climb this tick.
    fn still_on_a_step(&self, center: Vector, across: Vector, step: f32) -> Option<Vector> {
        let len = across.length();
        if step <= 0.0 || len < 1e-6 {
            return None;
        }
        let (_, stop, _) = self.descend(center, self.skin + GROUND_PROBE)?;
        if self.walkable(stop.at.n) {
            return None;
        }
        let r = self.advance(center, UP, step, None);
        self.on_a_step(r.pose, across / len, r.t, &stop, center)
    }

    /// Whether a landing on something too steep to walk on, met at `on_edge`, is on the edge of a step (PHYS-60). A round
    /// foot that has gone a few centimetres over a step's edge stands on it steeply, and further on less so: it is a
    /// step if the capsule, still `raised`, can go on along `dir` until an edge there would hold it at the slope
    /// limit, and then comes down on ground it can walk on, no lower. A steep face is as steep there. Gives that
    /// ground's normal.
    fn on_a_step(
        &self,
        raised: Vector,
        dir: Vector,
        up: f32,
        on_edge: &Stop<'_>,
        landed: Vector,
    ) -> Option<Vector> {
        let n = on_edge.at.n;
        let level = (n - UP * n.dot(UP)).length();
        let toward = -n.dot(dir);
        // Nearly along the edge there is nothing to climb, and the way on would be long.
        if n.dot(UP) <= 0.0 || toward < STEP_TOWARD * level {
            return None;
        }
        let limit = (1.0 - self.cos_max_slope * self.cos_max_slope)
            .max(0.0)
            .sqrt();
        // From where the edge is to where it would be at the limit, across the edge.
        let radius = self.capsule.radius;
        let across = ((radius + on_edge.at.d) * level - (radius + self.skin) * limit).max(0.0);
        let on = across * level / toward + STEP_EPS;
        let f = self.advance(raised, dir, on, None);
        if f.t < on {
            return None;
        }
        let (_, stop, above) = self.probe_place(f.pose, up + self.skin)?;
        let is_step = self.walkable(stop.at.n) && (above - landed).dot(UP) >= 0.0;
        is_step.then_some(stop.at.n)
    }
}

/// How much further than its geometry says a step's edge is asked for, and how much higher than `step_height` one
/// may be, in metres: over the mover's own allowances.
const STEP_EPS: f32 = 2e-3;

/// The least share of a move that must go into a step's edge to climb it: 84 degrees off it.
const STEP_TOWARD: f32 = 0.1;

/// `move_and_slide` with the mover: the steps of the controller before it, every shape cast an
/// advance or the probe.
pub(super) fn move_and_slide(
    ctx: &Ctx<'_>,
    start: Vector,
    lift: Vector,
    desired: Vector,
    settings: &MoveSettings,
    center_and_pushes: (Vector, Pushes),
) -> MoveResult {
    begin_call();
    let (mut center, pushes) = center_and_pushes;
    set_caller(4);
    let under = ctx.ground_probe(center, ctx.skin + GROUND_PROBE);
    let was_grounded = under.as_ref().is_some_and(|g| g.2);

    let mut hits = MoveHits::default();
    let mut hit_steep = false;
    let mut stepped_up = false;
    let mut remaining = desired;
    let mut prev_normal: Option<Vector> = None;
    // The ground further on, while the foot is on the edge of a step (PHYS-60).
    let mut step_top: Option<Vector> = None;
    let mut zero_hit: Option<(ColliderHandle, u32)> = None;
    for _ in 0..settings.max_iterations.max(1) {
        let len = remaining.length();
        if len < 1e-6 {
            break;
        }
        let dir = remaining / len;
        set_caller(0);
        let mut adv = ctx.advance(center, dir, len, None);
        // The guard: a second time-0 stop on the same part in a row is resolved by passing it.
        if let Some(s) = adv.stop
            && s.t == 0.0
        {
            let key = (s.entry.collider, s.part);
            if zero_hit == Some(key) {
                adv = ctx.advance(center, dir, len, Some(key));
            } else {
                zero_hit = Some(key);
            }
        } else {
            zero_hit = None;
        }
        let Some(stop) = adv.stop else {
            center = adv.pose;
            break;
        };
        let n = stop.at.n;
        let travel = adv.t.clamp(0.0, len);
        center = adv.pose;
        hits.push(ctx.hit_of(&stop, travel));
        remaining = dir * (len - travel);
        let walkable = ctx.walkable(n);
        if !walkable {
            let across = remaining - UP * remaining.dot(UP);
            // Not only from walkable ground: a slow walker is on a step's edge for some ticks.
            if let Some((_, on, _)) = &under
                && !stepped_up
                && let Some((raised, top)) =
                    ctx.step_up_mover(center, on, across, settings.step_height)
            {
                center = raised;
                step_top = top;
                stepped_up = true;
                remaining = Vector::ZERO;
                continue;
            }
            hit_steep = true;
        }
        remaining = clip(remaining, n, walkable);
        if let Some(pn) = prev_normal
            && remaining.dot(pn) < -1e-6
        {
            let crease = pn.cross(n).normalize_or_zero();
            remaining = crease * remaining.dot(crease);
        }
        prev_normal = Some(n);
    }

    // Settle onto the ground: the probe places at the skin, down by up to `snap_down` or up out
    // of it.
    let snap = settings.snap_down.max(0.0) + ctx.skin;
    set_caller(5);
    if was_grounded
        && step_top.is_none()
        && desired.dot(UP) <= 1e-6
        && let Some((gap, stop, placed)) = ctx.probe_place(center, snap)
        && ctx.walkable(stop.at.n)
        && gap <= snap
    {
        center = placed;
    }

    // Part of the way up a step and not stopped by its edge this time: the foot is still on it.
    if step_top.is_none() && !was_grounded && under.is_some() && desired.dot(UP) <= 1e-6 {
        step_top =
            ctx.still_on_a_step(center, desired - UP * desired.dot(UP), settings.step_height);
    }

    set_caller(6);
    let grounded = ctx
        .ground_probe(center, ctx.skin + GROUND_PROBE)
        .filter(|g| (g.2 || step_top.is_some()) && g.0 <= ctx.skin + GROUND_PROBE)
        .map(|(gap, hit, walkable)| GroundInfo {
            normal: step_top.filter(|_| !walkable).map_or(hit.normal, m3),
            position: hit.position,
            distance: gap,
            body: hit.body,
            collider: hit.collider,
            entity: hit.entity,
            material: hit.material,
            user_tag: hit.user_tag,
        });

    let feet = center - lift;
    let (static_push, steep_static_push) = pushes.static_sums();
    MoveResult {
        position: ctx.query.world(feet),
        displacement: m3(feet - start),
        character_push: m3(pushes.character),
        raw_character_push: m3(pushes.raw_character),
        static_push,
        steep_static_push,
        mover_push: m3(pushes.mover),
        grounded,
        hit_steep,
        stepped_up,
        hits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: f64, c: f64, m: f64) -> Line {
        Line {
            t,
            c,
            m,
            es: 0.0,
            u: [0.0; 3],
            cert: false,
        }
    }

    #[test]
    fn two_lines_meet_at_their_crossing() {
        let ls = [line(0.0, 1.0, -1.0), line(1.0, 1.0, 1.0)];
        let (v, x) = env_min(&ls, 0.0, 1.0);
        assert!(
            (x - 0.5).abs() < 1e-12 && (v - 0.5).abs() < 1e-12,
            "{v} {x}"
        );
        assert!((env_prefix(&ls, 0.0, 1.0, 0.75) - 0.25).abs() < 1e-12);
        assert_eq!(env_prefix(&ls, 0.0, 1.0, 0.25), 1.0);
    }

    #[test]
    fn the_slope_error_lowers_both_sides() {
        let ls = [Line {
            t: 0.5,
            c: 0.99,
            m: 0.0,
            es: 0.1,
            u: [0.0; 3],
            cert: false,
        }];
        assert!((env_at(&ls, 0.0) - 0.94).abs() < 1e-12);
        assert!((env_at(&ls, 1.0) - 0.94).abs() < 1e-12);
        assert!((env_min(&ls, 0.0, 1.0).0 - 0.94).abs() < 1e-12);
    }

    #[test]
    fn the_minimum_is_clamped_to_the_interval() {
        let ls = [line(0.0, 1.0, -1.0)];
        let (v, x) = env_min(&ls, 0.0, 0.3);
        assert!((x - 0.3).abs() < 1e-12 && (v - 0.7).abs() < 1e-12);
    }

    #[test]
    fn f32_down_never_rounds_up() {
        for x in [0.1f64, -0.1, 1.0 / 3.0, -2.0 / 3.0, 1e-30, 1_088.000_000_1] {
            assert!(f64::from(f32_down(x)) <= x, "{x}");
        }
    }
}
