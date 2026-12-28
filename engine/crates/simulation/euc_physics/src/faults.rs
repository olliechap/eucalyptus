//! Test-only fault switches and counters (PHYS-22, PHYS-21, ACHT-12's credit rule, PHYS-25's C6 and PHYS-24). Compiled only with the `test-faults` feature,
//! which no shipped build turns on. Each is per thread: character moves run on the thread that
//! calls them.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use euc_math::Vec3;
use rapier3d::math::Vector;

/// Across every thread: the credit rule's final-check zeroings, and the largest allowance it
/// used (as `f32` bits; non-negative floats order as their bits). For the soak's report.
static CREDIT_ZEROED_ALL: AtomicU64 = AtomicU64::new(0);
static ALLOWANCE_MAX_BITS: AtomicU32 = AtomicU32::new(0);

/// Each `set_*` switch returns the thread's previous value, and a test that sets one puts that
/// value back, never `false`: under `EUC_PHYSICS_BEFORE` the thread started with the change off,
/// and with one test thread a later test would otherwise run with it on.
///
/// Whether `EUC_PHYSICS_BEFORE` (a comma list of `phys21`, `phys22`, `credit`, `facenoise`,
/// `phys24`, `clip`, `rebase`, `triclip`, `hullshift`, `handover`, `phys25`, `phys30`, `phys26`, `phys31`,
/// `phys27`, `phys35`, `phys39`, `phys58`, `phys57`, `phys84`, `jointbrake`, `stopfriction`) names
/// `change`: every thread then starts with that change switched off, so a whole test run shows
/// the values main had before it (the pin proof's matrix). The switches below still set it per
/// thread.
///
/// PHYS-29's four tokens nest. `rebase` off turns off the whole of PHYS-29: a composite takes
/// PHYS-24's path, so `triclip`, `hullshift` and `handover` are off with it (each asks
/// `rebases()` first). `triclip`, `hullshift` and `handover` each turn off only their own change,
/// with the other two and the rebase on. PHYS-24's `phys24` and `clip` imply `rebase`.
///
/// PHYS-30's `phys30` puts a single flat-faced shape's handover back at `CORE_HANDOVER` (1 cm)
/// from `CORE_EXACT_GAP`. Anything that turns off the rebase (`phys24`, `clip`, `rebase`) turns
/// it off too, since the handover asks `rebases()` first.
///
/// PHYS-31's `phys31` puts a flat-faced shape's contact below `CORE_EXACT_GAP` (and with the
/// segment inside) back on the previous rule: the whole capsule's query for a single shape,
/// PHYS-24's path for a composite. `phys30` and anything that turns off the rebase turn it off
/// too, since the band asks for both first.
///
/// PHYS-26's `phys26` takes a capsule inside a parallel cylinder back to the core's segment
/// query. `phys24` turns it off too, since the closed form is on the core path.
///
/// PHYS-27's `phys27` sweeps a projectile's ball with parry's shape cast again, and what PHYS-55
/// gave the same precision: `SceneQuery::sweep_ball`, and `raycast_exact` with parry's ray cast
/// but at a height field (PHYS-58).
///
/// PHYS-35's `phys35` gives the mover's advance and start pass every candidate part again, in
/// collider-then-part order, with none left out by its reach bound.
///
/// PHYS-39's `phys39` puts the mover back as PHYS-35 left it: a capsule, ball or cuboid part of
/// the precise query on GJK, no free support line for a capsule or ball, every advance on its
/// own BVH query, and no placement on the start sample's bounds. Its exact-output changes (the
/// one-line envelope test, the reach bound's shared swept box, the part state's face lines kept
/// once) stay: they move no output and no count.
///
/// PHYS-58's `phys58` casts parry's ray at height fields again, but for `raycast_exact`.
///
/// PHYS-57's `phys57` keeps the speculative contacts that a body's motion does not reach.
///
/// PHYS-84's `phys84` makes a static batch's contact forms in its insert again.
///
/// `jointbrake` and `stopfriction` take from the in-house step's joints what a load brakes them by, and the friction of
/// limits that are pressed (PHYS-10c), for PHYS-74's record of what each does.
fn before(change: &str) -> bool {
    std::env::var("EUC_PHYSICS_BEFORE").is_ok_and(|v| v.split(',').any(|c| c.trim() == change))
}

thread_local! {
    static BACKEND_STEP: bool = std::env::var("EUC_PHYSICS_STEP").is_ok_and(|v| v == "backend");
    static IN_HOUSE_DETECTION: bool = !BACKEND_STEP.with(|on| *on) ||
        std::env::var("EUC_PHYSICS_DETECTION").is_ok_and(|v| v == "in-house");
    static CAPSULE_PAIR_OFF: Cell<bool> = Cell::new(before("phys22"));
    static STATIC_LAST_OFF: Cell<bool> = Cell::new(before("phys21"));
    static CONTACT_QUERIES: Cell<u64> = const { Cell::new(0) };
    static WALL_CREDIT_OFF: Cell<bool> = Cell::new(before("credit"));
    static CREDIT_ZEROED: Cell<u64> = const { Cell::new(0) };
    static CREDIT_OPPOSED: Cell<(u64, f32)> = const { Cell::new((0, 0.0)) };
    static FACE_NOISE_OFF: Cell<bool> = Cell::new(before("facenoise"));
    static CORE_QUERY_OFF: Cell<bool> = Cell::new(before("phys24"));
    static OLD_EPA: Cell<u64> = const { Cell::new(0) };
    static HANDOVERS: Cell<u64> = const { Cell::new(0) };
    static CUBOID_CLIP_OFF: Cell<bool> = Cell::new(before("phys24") || before("clip"));
    static CLIPPED: Cell<u64> = const { Cell::new(0) };
    static REBASE_OFF: Cell<bool> = Cell::new(before("phys24") || before("clip") || before("rebase"));
    static TRICLIP_OFF: Cell<bool> =
        Cell::new(before("phys24") || before("clip") || before("rebase") || before("triclip"));
    static REBASED: Cell<u64> = const { Cell::new(0) };
    static TRICLIPPED: Cell<u64> = const { Cell::new(0) };
    static HANDOVER_OFF: Cell<bool> = Cell::new(before("handover"));
    static EXACT_HANDOVER_OFF: Cell<bool> = Cell::new(before("phys30"));
    static BAND_OFF: Cell<bool> = Cell::new(before("phys31"));
    static BANDS: Cell<u64> = const { Cell::new(0) };
    static PROBE_OFF: Cell<bool> = const { Cell::new(false) };
    static PARALLEL_CYLINDER_OFF: Cell<bool> = Cell::new(before("phys24") || before("phys26"));
    static CLIP_OVERFLOW: Cell<u64> = const { Cell::new(0) };
    static MOVER_OFF: Cell<bool> = Cell::new(before("phys25"));
    static REACH_CULL_OFF: Cell<bool> = Cell::new(before("phys35"));
    static PHYS39_OFF: Cell<bool> = Cell::new(before("phys39"));
    static EXACT_BALL_OFF: Cell<bool> = Cell::new(before("phys27"));
    static EXACT_FIELD_RAYS_OFF: Cell<bool> = Cell::new(before("phys58"));
    static SEAMS_KEPT: Cell<bool> = Cell::new(before("phys09d"));
    static ALL_COPIES: Cell<bool> = const { Cell::new(false) };
    static UNREACHED_KEPT: Cell<bool> = Cell::new(before("phys57"));
    static ALL_PAIRS: Cell<bool> = const { Cell::new(false) };
    static LOOKS: Cell<Option<usize>> = const { Cell::new(None) };
    static JOINT_BRAKE_OFF: Cell<bool> = Cell::new(before("jointbrake"));
    static STOP_FRICTION_OFF: Cell<bool> = Cell::new(before("stopfriction"));
    static HULLSHIFT_OFF: Cell<bool> =
        Cell::new(before("phys24") || before("clip") || before("rebase") || before("hullshift"));
}

/// Whether worlds find their contacts with the in-house kernel unless their description says otherwise (PHYS-09c): with the
/// in-house step, and on the backend's where `EUC_PHYSICS_DETECTION` is `in-house`, so a whole test run shows what it changes.
pub(crate) fn in_house_detection() -> bool {
    IN_HOUSE_DETECTION.with(|on| *on)
}

/// Whether worlds take the whole step in-house, detection with it, unless their description says otherwise (PHYS-10b): not
/// where `EUC_PHYSICS_STEP` is `backend`. `in-house` there is as nothing.
pub(crate) fn in_house_step() -> bool {
    !BACKEND_STEP.with(|on| *on)
}

/// Restores the behaviour before PHYS-22 on this thread (`true`), or turns it back off: two
/// capsules' contact and sweep go through parry's general path, which is wrong for level pawns.
/// Only for the pin proofs that show what PHYS-22 moved, and the tests that show what it fixed.
pub fn set_capsule_pair_off(off: bool) -> bool {
    CAPSULE_PAIR_OFF.with(|c| c.replace(off))
}

pub(crate) fn capsule_pair_off() -> bool {
    CAPSULE_PAIR_OFF.with(Cell::get)
}

/// Has the in-house step look at every pair and every static body in each tick on this thread (`true`), and a long group at every loose
/// static when it comes to new ground, as before PHYS-13b, or turns that back off. Nothing but the time that it takes may differ.
pub fn set_all_pairs(on: bool) -> bool {
    ALL_PAIRS.with(|c| c.replace(on))
}

pub(crate) fn all_pairs() -> bool {
    ALL_PAIRS.with(Cell::get)
}

/// Has a body-state snapshot and its restore find what each body touches by a look at all that touches where that is at most so many
/// times the bodies (PHYS-67), or, with `None`, as they do by themselves. Nothing but the time that it takes may differ.
pub fn set_looks(times: Option<usize>) -> Option<usize> {
    LOOKS.with(|c| c.replace(times))
}

pub(crate) fn looks() -> Option<usize> {
    LOOKS.with(Cell::get)
}

/// Restores the behaviour before PHYS-21 on this thread (`true`), or turns it back off: a
/// character's depenetration takes the first contact under its threshold four times with no
/// second pass over static contacts, so it can end inside a wall. Only for the pin proofs and
/// the tests that show what PHYS-21 fixed.
pub fn set_static_last_off(off: bool) -> bool {
    STATIC_LAST_OFF.with(|c| c.replace(off))
}

pub(crate) fn static_last_off() -> bool {
    STATIC_LAST_OFF.with(Cell::get)
}

/// How many contact queries (`SceneQuery`'s set of contacts for one shape) this thread has made.
pub fn contact_queries() -> u64 {
    CONTACT_QUERIES.with(Cell::get)
}

pub(crate) fn count_contact_query() {
    CONTACT_QUERIES.with(|c| c.set(c.get() + 1));
}

/// Restores ACHT-12's credit rule as merged (7ae495fa) on this thread (`true`), or turns it
/// back off: the character push credited is the net's part across it, from the summed static
/// push, which can credit a wall's pop out of its skin. Only for the switch matrix's proof.
pub fn set_wall_credit_off(off: bool) -> bool {
    WALL_CREDIT_OFF.with(|c| c.replace(off))
}

pub(crate) fn wall_credit_off() -> bool {
    WALL_CREDIT_OFF.with(Cell::get)
}

/// Restores the credit rule's final check of the 2026-11-15 addendum on this thread (`true`),
/// or turns it back off: every opposing contact checked, with the tilt allowance, which zeroes
/// legitimate credit on a walkable slope beside an oblique wall and on normal noise between
/// contacts on one face (PHYS-25's C6). Only for the switch matrix's proof.
pub fn set_face_noise_off(off: bool) -> bool {
    FACE_NOISE_OFF.with(|c| c.replace(off))
}

pub(crate) fn face_noise_off() -> bool {
    FACE_NOISE_OFF.with(Cell::get)
}

/// Restores the character controller before PHYS-25 PR B on this thread (`true`), or turns it
/// back off: every swept query is a shape cast backed off by the skin, as main had it. Only for
/// the A/B soaks and pins that show what the mover moved (ruling 7 of
/// `reviews/phys24-pr443-review.md`).
pub fn set_mover_off(off: bool) -> bool {
    MOVER_OFF.with(|c| c.replace(off))
}

pub(crate) fn mover_off() -> bool {
    MOVER_OFF.with(Cell::get)
}

/// Restores the mover before PHYS-35 on this thread (`true`), or turns it back off: every
/// candidate part of an advance and of the probe's start pass is detected, in collider-then-part
/// order, with none left out by its reach bound. Only for the pins and the cost rows that show
/// what PHYS-35 moved.
pub fn set_reach_cull_off(off: bool) -> bool {
    REACH_CULL_OFF.with(|c| c.replace(off))
}

pub(crate) fn reach_cull_off() -> bool {
    REACH_CULL_OFF.with(Cell::get)
}

/// Turns PHYS-39 off on this thread (`true`), or back on: see `phys39` above. For the pins and
/// the paired cost rows.
pub fn set_phys39_off(off: bool) -> bool {
    PHYS39_OFF.with(|c| c.replace(off))
}

pub(crate) fn phys39_off() -> bool {
    PHYS39_OFF.with(Cell::get)
}

/// Restores projectile sweeps before PHYS-27 on this thread (`true`), or turns it back off: a
/// projectile's ball is swept with parry's shape cast, which stops short of a large surface, and
/// so are `SceneQuery::sweep_ball`'s; `raycast_exact` casts parry's ray, but at a height field
/// (PHYS-58).
/// Only for the pins and the rows that show what PHYS-27 moved.
pub fn set_exact_ball_off(off: bool) -> bool {
    EXACT_BALL_OFF.with(|c| c.replace(off))
}

pub(crate) fn exact_ball_off() -> bool {
    EXACT_BALL_OFF.with(Cell::get)
}

/// Casts parry's ray at height fields on this thread (`true`), as before PHYS-58, or turns that
/// back off. `raycast_exact` stays exact. Only for the rows that show what PHYS-58 moved and its
/// cost.
pub fn set_exact_field_rays_off(off: bool) -> bool {
    EXACT_FIELD_RAYS_OFF.with(|c| c.replace(off))
}

pub(crate) fn exact_field_rays_off() -> bool {
    EXACT_FIELD_RAYS_OFF.with(Cell::get)
}

/// Keeps the speculative contacts that a body's motion does not reach on this thread (`true`), as
/// before PHYS-57, or turns that back off. A world with regions reads it on the threads that step
/// them, so there only `EUC_PHYSICS_BEFORE` holds for all.
pub fn set_unreached_kept(kept: bool) -> bool {
    UNREACHED_KEPT.with(|c| c.replace(kept))
}

pub(crate) fn unreached_kept() -> bool {
    UNREACHED_KEPT.with(Cell::get)
}

/// Keeps every contact with ground on this thread (`true`), whatever lies beside that ground, as before
/// PHYS-09d, or turns that back off. A world with regions is as for [`set_unreached_kept`].
pub fn set_seams_kept(kept: bool) -> bool {
    SEAMS_KEPT.with(|c| c.replace(kept))
}

pub(crate) fn seams_kept() -> bool {
    SEAMS_KEPT.with(Cell::get)
}

/// Has every dynamic body within the margin of a region copied into it (`true`), whether or not it can meet anything there, as before
/// PHYS-82d, in worlds that this thread steps, or turns that back off.
pub fn set_all_copies(on: bool) -> bool {
    ALL_COPIES.with(|c| c.replace(on))
}

pub(crate) fn all_copies() -> bool {
    ALL_COPIES.with(Cell::get)
}

/// Takes away what a load brakes a joint by (`brake`), and the friction of limits that are pressed (`stops`), in worlds that this
/// thread steps in-house, or puts them back. A world with regions is as for [`set_unreached_kept`].
pub fn set_joint_friction_off(brake: bool, stops: bool) -> (bool, bool) {
    (
        JOINT_BRAKE_OFF.with(|c| c.replace(brake)),
        STOP_FRICTION_OFF.with(|c| c.replace(stops)),
    )
}

pub(crate) fn joint_friction(mut settings: crate::solve::Settings) -> crate::solve::Settings {
    if JOINT_BRAKE_OFF.with(Cell::get) {
        settings.joint_brake = 0.0;
    }
    if STOP_FRICTION_OFF.with(Cell::get) {
        settings.stop_friction = 0.0;
    }
    settings
}

/// How many times this thread's credit rule zeroed a credit across that still pointed out of a
/// wall it was pressed into (the rule's final check).
pub fn credit_zeroed() -> u64 {
    CREDIT_ZEROED.with(Cell::get)
}

pub(crate) fn count_credit_zeroed() {
    CREDIT_ZEROED.with(|c| c.set(c.get() + 1));
    CREDIT_ZEROED_ALL.fetch_add(1, Ordering::Relaxed);
}

/// Takes this thread's credits that had a static push opposing the character push across (the
/// rule's pass found a wall the push pointed into), and the longest such push, metres: the
/// branch R104 of `reviews/phys25-prb-measurement-plan-review.md` asks a test to show ran.
pub fn take_credit_opposed() -> (u64, f32) {
    CREDIT_OPPOSED.with(|c| c.replace((0, 0.0)))
}

pub(crate) fn count_credit_opposed(len: f32) {
    CREDIT_OPPOSED.with(|c| {
        let (n, longest) = c.get();
        c.set((n + 1, longest.max(len)));
    });
}

/// The final-check zeroings on every thread since the process started.
pub fn credit_zeroed_all() -> u64 {
    CREDIT_ZEROED_ALL.load(Ordering::Relaxed)
}

/// The largest final-check tolerance (`final_tolerance`, or `tilt_allowance` under `facenoise`; metres) any credit used on any thread
/// since the process started.
pub fn allowance_max() -> f32 {
    f32::from_bits(ALLOWANCE_MAX_BITS.load(Ordering::Relaxed))
}

pub(crate) fn note_allowance(a: f32) {
    if a > 0.0 {
        ALLOWANCE_MAX_BITS.fetch_max(a.to_bits(), Ordering::Relaxed);
    }
}

/// Restores the behaviour before PHYS-24 on this thread (`true`), or turns it back off: a
/// character capsule's contact with anything but another capsule goes through parry's general
/// path on the whole capsule (GJK, then EPA at any overlap), which can be up to 90° off at a
/// near touch. Only for the pin proofs and the tests that show what PHYS-24 fixed.
pub fn set_core_query_off(off: bool) -> bool {
    CORE_QUERY_OFF.with(|c| c.replace(off))
}

pub(crate) fn core_query_off() -> bool {
    CORE_QUERY_OFF.with(Cell::get)
}

/// How many core-segment contact queries on this thread found the whole capsule overlapping:
/// the queries parry's general path would have sent to EPA (PHYS-24's magnitude report).
pub fn old_epa_queries() -> u64 {
    OLD_EPA.with(Cell::get)
}

pub(crate) fn count_old_epa() {
    OLD_EPA.with(|c| c.set(c.get() + 1));
}

/// How many core contacts on this thread have handed a flat-faced shape over to parry's
/// whole-capsule query (`core_contact`'s general path and the local frames' `core_steps`), for
/// PHYS-30's path test (E8 of `reviews/phys30-plan-review.md`): which side of the threshold
/// answered.
pub fn handovers() -> u64 {
    HANDOVERS.with(Cell::get)
}

pub(crate) fn count_handover() {
    HANDOVERS.with(|c| c.set(c.get() + 1));
}

/// Turns PHYS-24's cuboid clip off on this thread (`true`), or back on: a cuboid is queried
/// whole, as the core path did before Addendum 2. It also turns off the hull's `f64` frame and
/// the compound's part-by-part loop, which read the same switch: hulls and compounds go back to
/// parry's dispatch in the shape's own frame. For the attribution test and the pin proofs
/// (Addendum 3, T2).
pub fn set_cuboid_clip_off(off: bool) -> bool {
    CUBOID_CLIP_OFF.with(|c| c.replace(off))
}

pub(crate) fn cuboid_clip_off() -> bool {
    CUBOID_CLIP_OFF.with(Cell::get)
}

/// How many core contact queries on this thread were answered on a clipped sub-box (the
/// magnitude report's third split, S3).
pub fn clipped_queries() -> u64 {
    CLIPPED.with(Cell::get)
}

pub(crate) fn count_clipped() {
    CLIPPED.with(|c| c.set(c.get() + 1));
}

/// Turns PHYS-29's composite rebase off on this thread (`true`), or back on: a triangle mesh
/// or height field is queried through parry's composite dispatch in its own frame, and a
/// compound part by part with its pose composed in `f32`, as PHYS-24 left them
/// (`reviews/phys29-plan-review.md`, D1). It also turns the triangle clip off.
pub fn set_rebase_off(off: bool) -> bool {
    REBASE_OFF.with(|c| c.replace(off))
}

pub(crate) fn rebase_off() -> bool {
    REBASE_OFF.with(Cell::get)
}

/// Turns PHYS-29's triangle clip off on this thread (`true`), or back on: a large triangle is
/// rebased whole rather than cut to the query's neighbourhood (D4).
pub fn set_triclip_off(off: bool) -> bool {
    TRICLIP_OFF.with(|c| c.replace(off))
}

pub(crate) fn triclip_off() -> bool {
    TRICLIP_OFF.with(Cell::get)
}

/// How many composite parts on this thread were queried in a query-centred frame (PHYS-29).
pub fn rebased_parts() -> u64 {
    REBASED.with(Cell::get)
}

pub(crate) fn count_rebased() {
    REBASED.with(|c| c.set(c.get() + 1));
}

/// How many composite triangles on this thread were cut to the query's neighbourhood (D4).
pub fn triclipped_parts() -> u64 {
    TRICLIPPED.with(Cell::get)
}

pub(crate) fn count_triclipped() {
    TRICLIPPED.with(|c| c.set(c.get() + 1));
}

/// How many composite triangles on this thread were queried whole because their cut would
/// overflow the clip's polygon (#466's F1).
pub fn clip_overflows() -> u64 {
    CLIP_OVERFLOW.with(Cell::get)
}

pub(crate) fn count_clip_overflow() {
    CLIP_OVERFLOW.with(|c| c.set(c.get() + 1));
}

/// Turns PHYS-29's moved hull support map off on this thread (`true`), or back on: a hull is
/// queried in its own frame as PHYS-24 left it (D6).
pub fn set_hullshift_off(off: bool) -> bool {
    HULLSHIFT_OFF.with(|c| c.replace(off))
}

pub(crate) fn hullshift_off() -> bool {
    HULLSHIFT_OFF.with(Cell::get)
}

/// D2's no-allocation scene: a 2 m grid 500 m from its own origin, a height field of 50 m
/// cells, a two-triangle mesh with 1.5 km edges and a compound with a cuboid and a hull part
/// 300 m from its origin, built once; the closure runs twelve character-capsule contact
/// queries on them, 1 km from the physics origin, and returns how many found a contact. For
/// `tests/composite_alloc.rs`, which counts what a warm run allocates.
pub fn composite_queries() -> impl FnMut() -> usize {
    use rapier3d::math::{Pose, Vector};
    use rapier3d::parry::shape::{Capsule, Compound, HeightField, Shape, SharedShape, TriMesh};
    use rapier3d::parry::utils::Array2;
    let grid = {
        let n = 40u32;
        let mut v = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                v.push(Vector::new(
                    260.0 + j as f32 * 2.0,
                    0.0,
                    -440.0 + i as f32 * 2.0,
                ));
            }
        }
        let id = |i: u32, j: u32| i * (n + 1) + j;
        let mut t = Vec::new();
        for i in 0..n {
            for j in 0..n {
                t.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                t.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            }
        }
        TriMesh::new(v, t).expect("a grid")
    };
    let field = HeightField::new(
        Array2::repeat(21, 21, 0.0),
        Vector::new(1000.0, 1.0, 1000.0),
    );
    let s = 1500.0 / (2.0 * std::f32::consts::SQRT_2);
    let big = TriMesh::new(
        vec![
            Vector::new(-s, 0.0, -s),
            Vector::new(s, 0.0, -s),
            Vector::new(s, 0.0, s),
            Vector::new(-s, 0.0, s),
        ],
        vec![[0, 2, 1], [0, 3, 2]],
    )
    .expect("two triangles");
    let cube: Vec<Vector> = (0..8)
        .map(|i| {
            let c = |bit: i32| if i & bit == 0 { -1.0 } else { 1.0 };
            Vector::new(c(1), c(2), c(4))
        })
        .collect();
    let compound = Compound::new(vec![
        (
            Pose::from_translation(Vector::new(290.0, -0.5, 0.0)),
            SharedShape::cuboid(5.0, 0.5, 5.0),
        ),
        (
            Pose::from_translation(Vector::new(300.0, -1.0, 0.0)),
            SharedShape::convex_hull(&cube).expect("a cube"),
        ),
    ]);
    let shapes: Vec<(Box<dyn Shape>, Vector)> = vec![
        (Box::new(grid), Vector::new(300.37, 0.0, -400.81)),
        (Box::new(field), Vector::new(13.0, 0.0, -7.0)),
        (Box::new(big), Vector::new(37.0, 0.0, -81.0)),
        (Box::new(compound), Vector::new(290.0, 0.0, 1.0)),
    ];
    let capsule = Capsule::new_y(0.55, 0.35);
    move || {
        let mut found = 0;
        for (shape, p) in &shapes {
            for gap in [0.0f32, 0.01, 0.03] {
                let pose2 = Pose::from_translation(Vector::new(1000.0, 0.0, 1000.0));
                let at = Pose::from_translation(pose2 * *p + Vector::Y * (0.9 + gap));
                let c = crate::query::core_contact(&at, &capsule, &pose2, &**shape, 0.04);
                found += usize::from(c.is_some());
            }
        }
        found
    }
}

/// PHYS-48: the band's no-allocation scene: a cuboid, a hull, a two-cuboid compound entered at
/// its seam, a two-triangle mesh and a height field, 1 km from the origin; the closure runs a
/// character capsule's band query on each with the core sunk 1e-5 m, 1 cm and r/2 into it,
/// and returns how many the band answered (covered the shape) and how many found a contact. For
/// `tests/band_alloc.rs`, which counts what a warm run allocates.
pub fn band_queries() -> impl FnMut() -> (u64, usize) {
    use rapier3d::math::{Pose, Vector};
    use rapier3d::parry::shape::{
        Capsule, Compound, ConvexPolyhedron, Cuboid, HeightField, Shape, SharedShape, TriMesh,
    };
    use rapier3d::parry::utils::Array2;
    let half = Vector::new(2.0, 0.5, 2.0);
    let corners: Vec<Vector> = (0..8)
        .map(|i| {
            let c = |bit: i32, h: f32| if i & bit == 0 { -h } else { h };
            Vector::new(c(1, half.x), c(2, half.y), c(4, half.z))
        })
        .collect();
    let compound = Compound::new(vec![
        (
            Pose::from_translation(Vector::new(-1.0, 0.0, 0.0)),
            SharedShape::cuboid(1.0, 0.5, 2.0),
        ),
        (
            Pose::from_translation(Vector::new(1.0, 0.0, 0.0)),
            SharedShape::cuboid(1.0, 0.5, 2.0),
        ),
    ]);
    let sheet = TriMesh::new(
        vec![
            Vector::new(-4.0, 0.5, -4.0),
            Vector::new(4.0, 0.5, -4.0),
            Vector::new(4.0, 0.5, 4.0),
            Vector::new(-4.0, 0.5, 4.0),
        ],
        vec![[0, 2, 1], [0, 3, 2]],
    )
    .expect("two triangles");
    let field = HeightField::new(Array2::repeat(5, 5, 0.5), Vector::new(8.0, 1.0, 8.0));
    let shapes: Vec<Box<dyn Shape>> = vec![
        Box::new(Cuboid::new(half)),
        Box::new(ConvexPolyhedron::from_convex_hull(&corners).expect("a box")),
        Box::new(compound),
        Box::new(sheet),
        Box::new(field),
    ];
    let capsule = Capsule::new_y(0.55, 0.35);
    let pose2 = Pose::from_translation(Vector::new(1000.0, 0.0, 1000.0));
    move || {
        let before = bands();
        let mut found = 0;
        for shape in &shapes {
            for sunk in [1e-5f32, 0.01, 0.175] {
                // The core's foot `sunk` under the top face at y = 0.5, over the seam at x = 0.
                let foot = 0.5 - sunk;
                let at =
                    Pose::from_translation(pose2.translation + Vector::new(0.0, foot + 0.55, 0.3));
                // The band alone; `whole_queries` asks as a character does.
                let c =
                    crate::local_frame::band::band_contact(&at, &capsule, &pose2, &**shape, 0.04);
                if c.is_some() {
                    count_band();
                }
                found += usize::from(c.flatten().is_some());
            }
        }
        (bands() - before, found)
    }
}

/// Asks for the pushes out of two boxes, two hulls and two compounds that stand flush, with a core sunk in at their seam
/// (PHYS-48), and then at the foot of a wall beside a floor, and says how many it found, of 10. A warm answer allocates nothing (`tests/band_alloc.rs`).
#[doc(hidden)]
pub fn seam_queries() -> impl FnMut() -> usize {
    use crate::local_frame::band::seam;
    use rapier3d::math::{Pose, Vector};
    use rapier3d::parry::shape::{Capsule, SharedShape};
    let half = Vector::new(1.0, 0.5, 2.0);
    let slab = SharedShape::cuboid(half.x, half.y, half.z);
    let corners: Vec<Vector> = (0..8)
        .map(|i| {
            let side = |bit: i32, h: f32| if i & bit == 0 { -h } else { h };
            Vector::new(side(1, half.x), side(2, half.y), side(4, half.z))
        })
        .collect();
    let shapes = [
        SharedShape::convex_hull(&corners).expect("a box"),
        SharedShape::compound(vec![(Pose::IDENTITY, slab.clone())]),
        slab,
    ];
    let middle = Vector::new(1000.0, 0.0, 1000.0);
    let poses = [-1.0, 1.0].map(|x| Pose::from_translation(middle + Vector::new(x, 0.0, 0.0)));
    let owners = [1, 2].map(|bits| (crate::ColliderHandle::from_bits(bits), crate::NO_PART));
    let capsule = Capsule::new_y(0.55, 0.35);
    let wall = SharedShape::cuboid(0.15, 2.0, 2.0);
    move || {
        let mut found = 0;
        for (shape, sunk) in shapes
            .iter()
            .flat_map(|s| [1e-3f32, 0.01, 0.175].map(|d| (s, d)))
        {
            let at = Pose::from_translation(middle + Vector::new(0.0, 0.5 - sunk + 0.55, 0.3));
            let statics = [0, 1].map(|i| (owners[i], &poses[i], &**shape));
            let seams = seam::pushes(&at, &capsule, 0.04, None, statics.into_iter());
            found += usize::from(seams.taken.len() == 2 && seams.pushes.len() == 1);
            seams.keep();
        }
        // A wall is left by its own push and then the floor's, so there is none out of both.
        let place = Pose::from_translation(middle + Vector::new(0.15, 1.0, 0.0));
        let statics = [
            (owners[0], &poses[0], &*shapes[2]),
            (owners[1], &place, &*wall),
        ];
        let at = Pose::from_translation(middle + Vector::new(0.01, 0.5 - 0.1 + 0.55, 0.1));
        let seams = seam::pushes(&at, &capsule, 0.04, None, statics.into_iter());
        found += usize::from(seams.pushes.is_empty());
        seams.keep();
        found
    }
}

/// PHYS-49: whole contact queries of a scene that end at the band: a character capsule with its
/// core sunk 1e-5 m, 1 cm and r/2 into a box, a hull, a compound at its seam, a mesh, a height
/// field, two boxes that stand flush (PHYS-48), and a box beside a field and a mesh (PHYS-50). The closure asks them all and says how many
/// the band answered and how many gave a contact, of 24. For `tests/band_alloc.rs`, which counts
/// what a warm run allocates.
#[doc(hidden)]
pub fn whole_queries() -> impl FnMut() -> (u64, usize) {
    use crate::{BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef};
    use euc_math::{DVec3, Vec3, WorldPos};
    use rapier3d::math::Pose;
    use rapier3d::parry::shape::Capsule;
    let half = Vec3::new(1.0, 0.5, 2.0);
    let corner = |i: u32| {
        let side = |bit: u32, h: f32| if i & bit == 0 { -h } else { h };
        Vec3::new(side(1, half.x), side(2, half.y), side(4, half.z))
    };
    let slab = || ShapeRef::cuboid(half);
    // Two boxes cooked as the hulls of one compound, their seam at x = 0.
    let hulls = [-1.0, 1.0].map(|x| euc_physics_format::ConvexHull {
        vertices: (0..8)
            .map(|i| [corner(i).x + x, corner(i).y, corner(i).z])
            .collect(),
        #[rustfmt::skip]
        triangles: vec![
            [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
            [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
        ],
    });
    let pair = euc_physics_format::CookedShape::Compound(hulls.to_vec());
    let pair = euc_physics_format::encode(&pair, [0; 16]).expect("a compound");
    let pair = crate::CookedShapeRef::decode(&pair).expect("a compound");
    let square = [(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)];
    let middle = Vec3::ZERO;
    // A field and a mesh that end at x = 0, level with the slab beside them (PHYS-50).
    let field = ShapeRef::HeightField {
        rows: 5,
        cols: 5,
        heights: vec![0.5; 25],
        scale: Vec3::new(4.0, 1.0, 8.0),
    };
    let mesh = ShapeRef::TriMesh {
        vertices: square.map(|(x, z)| Vec3::new(x / 2.0, 0.5, z)).to_vec(),
        indices: vec![[0, 2, 1], [0, 3, 2]],
    };
    let beside = |sheet| {
        let slab = (Vec3::new(1.0, 0.0, 0.0), slab());
        vec![slab, (Vec3::new(-2.0, 0.0, 0.0), sheet)]
    };
    let scenes: [Vec<(Vec3, ShapeRef)>; 8] = [
        vec![(middle, slab())],
        vec![(
            middle,
            ShapeRef::ConvexHull {
                points: (0..8).map(corner).collect(),
            },
        )],
        vec![(middle, ShapeRef::Cooked(pair))],
        vec![(
            middle,
            ShapeRef::TriMesh {
                vertices: square.map(|(x, z)| Vec3::new(x, 0.5, z)).to_vec(),
                indices: vec![[0, 2, 1], [0, 3, 2]],
            },
        )],
        vec![(
            middle,
            ShapeRef::HeightField {
                rows: 5,
                cols: 5,
                heights: vec![0.5; 25],
                scale: Vec3::new(8.0, 1.0, 8.0),
            },
        )],
        vec![
            (Vec3::new(-1.0, 0.0, 0.0), slab()),
            (Vec3::new(1.0, 0.0, 0.0), slab()),
        ],
        beside(field),
        beside(mesh),
    ];
    // Each scene stands 20 m from the last, 1 km out.
    let place = |i: usize| WorldPos(DVec3::new(1000.0 + 20.0 * i as f64, 0.0, 1000.0));
    let count = scenes.len();
    let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).expect("a world");
    for (i, scene) in scenes.into_iter().enumerate() {
        for (off, shape) in scene {
            let body = BodyDesc::fixed(place(i).offset(off));
            let body = world.create_body(&body).expect("a body");
            let collider = ColliderDesc::new(shape);
            world.attach_collider(body, &collider).expect("a collider");
        }
    }
    world.step(&euc_kernel::JobSystem::new(0), 1.0 / 60.0);
    let query = world.query();
    let capsule = Capsule::new_y(0.55, 0.35);
    let filter = QueryFilter::default();
    let mut out = Vec::new();
    move || {
        let before = bands();
        let mut found = 0;
        for i in 0..count {
            for sunk in [1e-5f32, 0.01, 0.175] {
                let core = Vec3::new(0.0, 0.5 - sunk + 0.55, 0.3);
                let at = Pose::from_translation(query.local(place(i).offset(core)));
                query.contacts_local(&capsule, &at, 0.04, &filter, &mut out);
                found += usize::from(!out.is_empty());
            }
        }
        (bands() - before, found)
    }
}

/// Turns PHYS-29's D28 off on this thread (`true`), or back on: a composite's rebased parts then
/// hand over to the whole capsule within `CORE_HANDOVER` of the core, part by part, as before it.
pub fn set_handover_off(off: bool) -> bool {
    HANDOVER_OFF.with(|c| c.replace(off))
}

pub(crate) fn handover_off() -> bool {
    HANDOVER_OFF.with(Cell::get)
}

/// PHYS-34's G6: `per_class` precise queries (and face-plane lines) of every class the precise
/// mode covers: a cuboid, a lone triangle, a mesh triangle, a field triangle, a 255-point hull,
/// a capsule, a ball, a round cuboid, a round hull, and a compound child of each, at 1 km from
/// the origin. Each call returns how many queries were certified, and how many were made; a
/// warm call allocates nothing.
pub fn precise_queries(per_class: u32) -> impl FnMut() -> (usize, usize) {
    use crate::local_frame::precise;
    use rapier3d::math::{Pose, Rotation, Vector};
    use rapier3d::parry::shape::{
        Ball, Capsule, Compound, ConvexPolyhedron, Cuboid, HeightField, RoundConvexPolyhedron,
        RoundCuboid, Shape, SharedShape, TriMesh, Triangle,
    };
    use rapier3d::parry::utils::Array2;
    // 255 points on a sphere of radius 1.5: a golden-angle spiral, every one a hull vertex.
    let sphere: Vec<Vector> = (0..255)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / 255.0;
            let r = (1.0 - y * y).sqrt();
            let a = i as f32 * 2.399_963;
            Vector::new(r * a.cos(), y, r * a.sin()) * 1.5
        })
        .collect();
    let hull = ConvexPolyhedron::from_convex_hull(&sphere).expect("a hull");
    let small_hull = ConvexPolyhedron::from_convex_hull(&[
        Vector::new(-1.0, -0.8, -1.0),
        Vector::new(1.2, -1.0, -0.9),
        Vector::new(0.9, -0.7, 1.1),
        Vector::new(-1.1, -0.9, 0.8),
        Vector::new(0.1, 1.0, 0.2),
        Vector::new(-0.3, 0.6, -0.9),
    ])
    .expect("a hull");
    let tri = Triangle::new(
        Vector::new(-2.0, 0.0, -1.5),
        Vector::new(2.5, 0.1, -1.0),
        Vector::new(0.0, -0.1, 2.0),
    );
    let mesh = TriMesh::new(vec![tri.a, tri.b, tri.c], vec![[0, 1, 2]]).expect("a triangle");
    let field = HeightField::new(
        Array2::from_fn(5, 5, |i, j| ((i * 3 + j * 7) % 5) as f32 * 0.05),
        Vector::new(8.0, 1.0, 8.0),
    );
    let prims: Vec<SharedShape> = vec![
        SharedShape::new(Cuboid::new(Vector::new(1.0, 0.6, 1.4))),
        SharedShape::new(tri),
        SharedShape::new(hull.clone()),
        SharedShape::new(Capsule::new_y(0.6, 0.3)),
        SharedShape::new(Ball::new(0.7)),
        SharedShape::new(RoundCuboid {
            inner_shape: Cuboid::new(Vector::new(0.8, 0.5, 1.0)),
            border_radius: 0.1,
        }),
        SharedShape::new(RoundConvexPolyhedron {
            inner_shape: small_hull.clone(),
            border_radius: 0.1,
        }),
        SharedShape::new(small_hull),
    ];
    // (shape, part), each with the capsule placed above it.
    let mut shapes: Vec<(Box<dyn Shape>, Option<u32>)> =
        vec![(Box::new(mesh), Some(0)), (Box::new(field), Some(5))];
    for p in &prims {
        shapes.push((p.clone_dyn(), None));
        let filler = SharedShape::new(Ball::new(0.1));
        let child = Pose::from_parts(
            Vector::new(3.0, 0.2, -2.0),
            Rotation::from_axis_angle(Vector::new(0.3, 1.0, 0.2).normalize(), 0.7),
        );
        let compound = Compound::new(vec![(Pose::IDENTITY, filler), (child, p.clone())]);
        shapes.push((Box::new(compound), Some(1)));
    }
    let capsule = Capsule::new_y(0.5, 0.35);
    let pose2 = Pose::from_parts(
        Vector::new(1000.0, 0.0, -1000.0),
        Rotation::from_axis_angle(Vector::new(0.1, 1.0, -0.2).normalize(), 0.4),
    );
    move || {
        let (mut certified, mut made) = (0, 0);
        for (shape, part) in &shapes {
            // Above the part: a compound child is at its pose in the compound.
            let local = if matches!(part, Some(1)) {
                Vector::new(3.0, 0.2, -2.0)
            } else {
                Vector::ZERO
            };
            for i in 0..per_class {
                let k = i as f32 / per_class as f32;
                let off = Vector::new(0.6 * (k * 7.0).sin(), 3.2 + k, 0.5 * (k * 5.0).cos());
                let c = pose2 * (local + off);
                let centre = [f64::from(c.x), f64::from(c.y), f64::from(c.z)];
                let q = precise::contact_at(
                    centre,
                    Rotation::IDENTITY,
                    &capsule,
                    &pose2,
                    &**shape,
                    *part,
                );
                let lines = precise::face_lines(
                    centre,
                    Rotation::IDENTITY,
                    &capsule,
                    &pose2,
                    &**shape,
                    *part,
                );
                std::hint::black_box(&lines);
                certified += usize::from(q.is_some());
                made += 1;
            }
        }
        (certified, made)
    }
}

/// PHYS-42: the precise query's time per query by class, on this build: (name, queries,
/// certified, ns per query) for `n` queries of each of PHYS-34's ten classes, or of the one
/// named `only`. An integration test calls it, so the lib is built without `cfg(test)` and the
/// path hooks (`path_mutant`, `as_cut`) are constants, as in a game's build.
pub fn precise_time(n: u32, only: Option<&str>) -> Vec<(&'static str, u32, u32, f64)> {
    crate::local_frame::precise_time::run(n, only)
}

/// PHYS-34's G8 mutants of the precise query's hull buffer on this thread: 0 none, 1 the
/// buffer not cleared on take, 2 not put back. Returns the previous value.
pub fn set_precise_buffer_mutant(m: u8) -> u8 {
    crate::local_frame::precise::BUFFER_MUTANT.with(|c| c.replace(m))
}

thread_local! {
    static LAST_DEPENETRATION: Cell<Option<(crate::character::StaticPushes, Vector)>> =
        const { Cell::new(None) };
}

pub(crate) fn record_depenetration(statics: crate::character::StaticPushes, raw: Vector) {
    LAST_DEPENETRATION.with(|c| c.set(Some((statics, raw))));
}

/// One depenetration: its static pushes (unit normal, amount, steep) in order and its raw push.
pub type Depenetration = (Vec<(Vec3, f32, bool)>, Vec3);

/// Takes this thread's last depenetration: its pushes out of static bodies in the order it made
/// them (unit normal, amount, steep) and its raw push out of characters, before the credit rule.
/// R140 of `reviews/phys25-prb-measurement-plan-review.md` tests the move's report against it.
pub fn take_depenetration() -> Option<Depenetration> {
    LAST_DEPENETRATION.with(Cell::take).map(|(st, raw)| {
        (
            st.as_slice()
                .iter()
                .map(|s| (crate::convert::m3(s.normal), s.amount, s.steep))
                .collect(),
            crate::convert::m3(raw),
        )
    })
}

/// Puts a single flat-faced shape's handover back at `CORE_HANDOVER` on this thread (`true`), or
/// at PHYS-30's `CORE_EXACT_GAP` (`false`). Only for the pin proofs and the rows that show what
/// PHYS-30 moved.
pub fn set_exact_handover_off(off: bool) -> bool {
    EXACT_HANDOVER_OFF.with(|c| c.replace(off))
}

pub(crate) fn exact_handover_off() -> bool {
    EXACT_HANDOVER_OFF.with(Cell::get)
}

/// Takes a capsule overlapping a cylinder whose axis is parallel to its own back to the core's
/// segment query on this thread (`true`), or to PHYS-26's closed form (`false`). Only for the
/// pin proofs and the rows that show what PHYS-26 moved.
pub fn set_parallel_cylinder_off(off: bool) -> bool {
    PARALLEL_CYLINDER_OFF.with(|c| c.replace(off))
}

pub(crate) fn parallel_cylinder_off() -> bool {
    PARALLEL_CYLINDER_OFF.with(Cell::get)
}

/// Puts a flat-faced shape's contact below `CORE_EXACT_GAP` back on the rule before PHYS-31 on
/// this thread (`true`), or on PHYS-31's `f64` band and depenetration (`false`). Only for the pin
/// proofs and the rows that show what PHYS-31 moved.
pub fn set_band_off(off: bool) -> bool {
    BAND_OFF.with(|c| c.replace(off))
}

pub(crate) fn band_off() -> bool {
    BAND_OFF.with(Cell::get)
}

/// Asks parry for the whole capsule's contact before PHYS-31's band answers on this thread
/// (`true`), as before PHYS-49, or only where the band does not (`false`). The answers are the
/// same; the test that says so sets this.
pub fn set_probe_off(off: bool) -> bool {
    PROBE_OFF.with(|c| c.replace(off))
}

pub(crate) fn probe_off() -> bool {
    PROBE_OFF.with(Cell::get)
}

/// PHYS-31's path test: how many queries this thread answered from the band.
pub fn bands() -> u64 {
    BANDS.with(Cell::get)
}

pub(crate) fn count_band() {
    BANDS.with(|c| c.set(c.get() + 1));
}

/// Turns PHYS-31's band off on this thread until it is dropped, then puts the previous value
/// back: for the pins that show what PHYS-31 moved.
pub fn band_off_guard() -> BandOffGuard {
    BandOffGuard(set_band_off(true))
}

/// See [`band_off_guard`].
pub struct BandOffGuard(bool);

impl Drop for BandOffGuard {
    fn drop(&mut self) {
        set_band_off(self.0);
    }
}

thread_local! {
    static TREE_LEAVES: Cell<u64> = const { Cell::new(0) };
}

/// Counts `n` leaves built into a query tree on this thread (PHYS-06b's insert-cost test).
pub(crate) fn count_tree_leaves(n: usize) {
    TREE_LEAVES.with(|c| c.set(c.get() + n as u64));
}

/// Query-tree leaves this thread has built since it started: a test reads it before and after
/// a static batch's insert to show the insert builds no per-part tree work.
pub fn tree_leaves_built() -> u64 {
    TREE_LEAVES.with(Cell::get)
}

thread_local! {
    static BATCH_FORMS_OFF: Cell<bool> = Cell::new(before("phys84"));
    static FORMS_KEPT: Cell<bool> = const { Cell::new(false) };
    static CONTACT_FORMS: Cell<u64> = const { Cell::new(0) };
}

/// Leaves a static batch prepared or cut on this thread without its contact forms, so that the
/// insert makes them, as before PHYS-84.
pub fn set_batch_forms_off(off: bool) -> bool {
    BATCH_FORMS_OFF.with(|c| c.replace(off))
}

pub(crate) fn batch_forms_off() -> bool {
    BATCH_FORMS_OFF.with(Cell::get)
}

/// Keeps every contact form a world has had, for the control of the test that they are forgotten
/// (PHYS-84).
pub fn set_forms_kept(kept: bool) -> bool {
    FORMS_KEPT.with(|c| c.replace(kept))
}

pub(crate) fn forms_kept() -> bool {
    FORMS_KEPT.with(Cell::get)
}

/// Contact forms of hulls, meshes, height fields and compounds this thread has made since it started.
pub fn contact_forms_made() -> u64 {
    CONTACT_FORMS.with(Cell::get)
}

pub(crate) fn count_contact_form() {
    CONTACT_FORMS.with(|c| c.set(c.get() + 1));
}

/// How many shapes, and how many different ones, a world has contact forms of.
pub fn contact_forms_known(world: &crate::PhysicsWorld) -> (usize, usize) {
    world.contact_forms_known()
}
