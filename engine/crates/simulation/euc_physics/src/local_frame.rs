//! PHYS-24's query-local frames (`reviews/phys24-plan-review.md`, Addenda 2 and 3).
//!
//! GJK works on the shapes' support points in `f32`. Against a cuboid whose faces reach far
//! from the query, the simplex has vertices that far away, their rounding leaks into the
//! distance, and past about 100 m the search stops on a simplex that is not yet the closest
//! feature (`ci-logs/phys24-distance-by-size.md`). Every cuboid is therefore queried against
//! the part of it near the capsule: the box cut, in its own axes, to the capsule's segment
//! loosened by the radius, the prediction and [`M_DEEP`]. That part is a box too, and every
//! point of the real box a reportable contact can reach is in it, so the result is the real
//! box's. Clipped, a box of any size from 0.5 m to 5 km is within 2.1e-7 m; unclipped, even a
//! 2 m cube is at 5.6e-7 (`ci-logs/phys24-cuboid-clip.md`), so there is no size threshold
//! (Addendum 3, T2).
//!
//! The frame change is done in `f64` (T1): the segment's endpoints go into the box's frame and
//! the results come back out with `+ − × ÷ sqrt` and conversions only (the `sqrt` normalises the
//! pose's rotation, so the frame is the rotation the pose stands for), which are correctly rounded
//! IEEE-754 on every target the engine builds, and never contracted to a fused multiply-add.
//! No `mul_add`, transcendental function or fast-math flag belongs in this module. The sub-box
//! is built so its real faces are the real box's: per axis, an uncut axis keeps the real
//! half-extent with no offset; an axis cut on one side takes a sub-box half-extent rounded to
//! `f32` and puts the sub-box's centre at the real bound minus that half-extent, which two
//! `f32` values give exactly in `f64`. The query runs with the sub-box as the first shape in
//! its own frame, on `f32` values handed to parry, and the contact is turned back into the
//! caller's order.

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::query as pq;
use rapier3d::parry::shape::{Capsule, Cuboid, Segment, Shape};

pub(crate) mod band;
pub(crate) mod composite;
pub(crate) mod precise;
#[cfg(any(test, feature = "test-faults"))]
pub(crate) mod precise_time;
pub(crate) mod probe;
pub(crate) use composite::composite_contact;

/// How much farther than the nearest real face every clip face is: PHYS-24's deepest supported
/// overlap is C5's 0.8 m row for the whole capsule (0.45 m for its core), so 1 m covers it (S1).
/// Deeper than that, the cut grows with the depth (`SubBox::cut`), so a capsule anywhere inside
/// a box is pushed out through its nearest real face, as on the unclipped path.
pub(crate) const M_DEEP: f32 = 1.0;

/// Whether cuboids are clipped: always, except under the `test-faults` switch that restores
/// the unclipped core path for the attribution test and the pin proofs (T2).
pub(crate) fn clips() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::cuboid_clip_off() {
        return false;
    }
    true
}

type D3 = [f64; 3];

/// What a query against one shape answers: its contact within the prediction, if any, or, only
/// while probing (PHYS-49), that the two overlap.
type Asked = Result<Option<pq::Contact>, probe::Overlap>;

fn d(v: Vector) -> D3 {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

fn f(v: D3) -> Vector {
    Vector::new(v[0] as f32, v[1] as f32, v[2] as f32)
}

fn add(a: D3, b: D3) -> D3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: D3, b: D3) -> D3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: D3, b: D3) -> D3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `q` (as `f64`, normalised there) applied to `v`, or its inverse when `inverse`. An `f32`
/// quaternion such as a product of two is off unit length by up to about 1.2e-7, and applying
/// it as given is neither the rotation it stands for nor glam's (which scales by `|q|²`): off by
/// about `(|q|² − 1)·|v|`, 1.2e-4 m at 1 km (PR #443's review, F1). The frame is the pose with
/// its rotation normalised; parry's own queries differ from it by a scaling of `|q|²` about the
/// shape's origin.
pub(crate) fn rotate(q: Rotation, v: D3, inverse: bool) -> D3 {
    rotate_by(normalised(q), v, inverse)
}

/// `q` as [`rotate`] applies it, for turning several vectors by it with [`rotate_by`].
pub(crate) fn normalised(q: Rotation) -> [f64; 4] {
    let [x, y, z, w] = [q.x, q.y, q.z, q.w].map(f64::from);
    let n = (x * x + y * y + z * z + w * w).sqrt();
    [x / n, y / n, z / n, w / n]
}

pub(crate) fn rotate_by([x, y, z, w]: [f64; 4], v: D3, inverse: bool) -> D3 {
    let s = if inverse { -1.0 } else { 1.0 };
    let u = [x * s, y * s, z * s];
    let t = cross(u, v);
    let t = [2.0 * t[0], 2.0 * t[1], 2.0 * t[2]];
    let c = cross(u, t);
    [
        v[0] + w * t[0] + c[0],
        v[1] + w * t[1] + c[1],
        v[2] + w * t[2] + c[2],
    ]
}

/// A query's local frame: a shape's own axes at `pose`, moved to `centre` (in those axes). A
/// compound's part has its own axes at `part` within the compound, composed in `f64`.
struct Frame {
    centre: D3,
    pose: Pose,
    part: Option<Pose>,
}

/// The sub-box of a cuboid near a segment, in its [`Frame`].
struct SubBox;

impl SubBox {
    /// The part of `b` (at `pose`) within `margin` of the segment `wa`–`wb` (world, `f64`), as
    /// a box in `b`'s axes with its frame and the segment in that frame, or `None` when none of
    /// `b` is that close.
    fn cut(
        b: &Cuboid,
        pose: &Pose,
        wa: D3,
        wb: D3,
        margin: f32,
    ) -> Option<(Cuboid, Frame, D3, D3)> {
        let t = d(pose.translation);
        let la = rotate(pose.rotation, sub(wa, t), true);
        let lb = rotate(pose.rotation, sub(wb, t), true);
        let (sub_box, centre, a, b2) = Self::cut_local(b, la, lb, margin)?;
        let frame = Frame {
            centre,
            pose: *pose,
            part: None,
        };
        Some((sub_box, frame, a, b2))
    }

    /// As [`SubBox::cut`], with the segment `la`–`lb` already in `b`'s frame: the sub-box, its
    /// centre in that frame and the segment moved to it.
    fn cut_local(b: &Cuboid, la: D3, lb: D3, margin: f32) -> Option<(Cuboid, D3, D3, D3)> {
        // Deep inside a thick box every face within `margin` could be a clip face, and the
        // query would push out through one of them. Each real face's push-out is the depth of
        // the segment's deeper end below it; the cut reaches past the smallest of those by
        // `M_DEEP`, so pushing out through any clip face is at least `M_DEEP` longer than
        // through that real face (PR #443's review, F2). Outside or shallow, `margin` stands.
        let mut nearest = f64::INFINITY;
        for i in 0..3 {
            let h = f64::from(b.half_extents[i]);
            nearest = nearest.min(h - la[i].min(lb[i])).min(la[i].max(lb[i]) + h);
        }
        let m = f64::from(margin).max(nearest + f64::from(M_DEEP));
        let mut half = [0.0f32; 3];
        let mut centre = [0.0f64; 3];
        for i in 0..3 {
            let h32 = b.half_extents[i];
            let h = f64::from(h32);
            let lo = (-h).max(la[i].min(lb[i]) - m);
            let hi = h.min(la[i].max(lb[i]) + m);
            if lo >= hi {
                return None;
            }
            let (real_lo, real_hi) = (lo == -h, hi == h);
            if real_lo && real_hi {
                half[i] = h32;
                centre[i] = 0.0;
            } else {
                let k = ((hi - lo) * 0.5) as f32;
                half[i] = k;
                // A real bound minus or plus an f32 half-extent: exact in f64, so the sub-box's
                // face is the real face.
                centre[i] = if real_lo {
                    lo + f64::from(k)
                } else if real_hi {
                    hi - f64::from(k)
                } else {
                    (lo + hi) * 0.5
                };
            }
        }
        Some((
            Cuboid::new(Vector::new(half[0], half[1], half[2])),
            centre,
            sub(la, centre),
            sub(lb, centre),
        ))
    }
}

impl Frame {
    /// A shape's own frame at `pose`, with the segment `wa`–`wb` (world, `f64`) in it.
    fn of(pose: &Pose, wa: D3, wb: D3) -> (Self, D3, D3) {
        let t = d(pose.translation);
        let la = rotate(pose.rotation, sub(wa, t), true);
        let lb = rotate(pose.rotation, sub(wb, t), true);
        (
            Frame {
                centre: [0.0; 3],
                pose: *pose,
                part: None,
            },
            la,
            lb,
        )
    }

    fn point_out(&self, p: Vector) -> Vector {
        let mut p = add(d(p), self.centre);
        if let Some(part) = &self.part {
            p = add(rotate(part.rotation, p, false), d(part.translation));
        }
        f(add(
            rotate(self.pose.rotation, p, false),
            d(self.pose.translation),
        ))
    }

    fn dir_out(&self, n: Vector) -> Vector {
        match &self.part {
            Some(part) => self.pose.rotation * (part.rotation * n),
            None => self.pose.rotation * n,
        }
    }

    /// `shape` (first) against `other` (second), both in this frame, returned in the caller's
    /// order (`other` first), still in this frame.
    fn contact(shape: &dyn Shape, other: &dyn Shape, prediction: f32) -> Asked {
        let c = probe::contact(&Pose::IDENTITY, shape, &Pose::IDENTITY, other, prediction)?;
        Ok(c.map(Frame::swapped))
    }

    /// `c` (from the shape to the segment or capsule) seen from the capsule's side.
    fn swapped(c: pq::Contact) -> pq::Contact {
        pq::Contact {
            point1: c.point2,
            point2: c.point1,
            normal1: c.normal2,
            normal2: c.normal1,
            dist: c.dist,
            subshape1: c.subshape2,
            subshape2: c.subshape1,
        }
    }

    fn out(&self, c: pq::Contact) -> pq::Contact {
        pq::Contact {
            point1: self.point_out(c.point1),
            point2: self.point_out(c.point2),
            normal1: self.dir_out(c.normal1),
            normal2: self.dir_out(c.normal2),
            ..c
        }
    }
}

/// The capsule's segment endpoints in world space, in `f64`.
fn segment_world(at: &Pose, capsule: &Capsule) -> (D3, D3) {
    let world = |p: Vector| add(rotate(at.rotation, d(p), false), d(at.translation));
    (world(capsule.segment.a), world(capsule.segment.b))
}

/// `core_contact`'s steps in `frame`, against `shape` there: the segment `a`–`b` with the radius
/// added to the prediction, the whole capsule once the segment is within the handover distance.
fn core_steps(
    frame: &Frame,
    shape: &dyn Shape,
    (a, b): (D3, D3),
    r: f32,
    prediction: f32,
    handover: f32,
) -> Option<pq::Contact> {
    core_steps_with(frame, shape, (a, b), r, prediction, handover, true)
}

/// As [`core_steps`], handing over only when `hands_over` (a flat-faced shape: `query.rs`'s
/// `hands_over`); a round part of a compound stays on the core.
fn core_steps_with(
    frame: &Frame,
    shape: &dyn Shape,
    (a, b): (D3, D3),
    r: f32,
    prediction: f32,
    handover: f32,
    hands_over: bool,
) -> Option<pq::Contact> {
    let query = |other: &dyn Shape, p: f32| Frame::contact(shape, other, p);
    core_steps_by(frame, &query, (a, b), r, prediction, handover, hands_over)
}

/// As [`core_steps_with`], with the shape's query given as `query(other, prediction)`, the
/// contact from the shape to `other` (the segment, or the whole capsule at the handover).
fn core_steps_by(
    frame: &Frame,
    query: &dyn Fn(&dyn Shape, f32) -> Asked,
    (a, b): (D3, D3),
    r: f32,
    prediction: f32,
    handover: f32,
    hands_over: bool,
) -> Option<pq::Contact> {
    let (a, b) = (f(a), f(b));
    let mut c = match query(&Segment::new(a, b), prediction + r) {
        Ok(c) => c?,
        // Only while probing (PHYS-49).
        Err(probe::Overlap) => return probe::noted(),
    };
    #[cfg(feature = "test-faults")]
    if c.dist < r {
        crate::faults::count_old_epa();
    }
    if hands_over && c.dist < handover {
        // As `core_contact`: a box or hull hands over to the whole capsule's query.
        if probe::probing() {
            return probe::noted();
        }
        crate::query::note_handover();
        #[cfg(feature = "test-faults")]
        crate::faults::count_handover();
        return Some(frame.out(query(&Capsule::new(a, b, r), prediction).ok()??));
    }
    c.dist -= r;
    c.point1 += c.normal1 * r;
    Some(frame.out(c))
}

/// `core_contact` against a cuboid, on its sub-box near the capsule (Addenda 2 and 3).
pub(crate) fn cuboid_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    b: &Cuboid,
    prediction: f32,
    handover: f32,
) -> Option<pq::Contact> {
    #[cfg(feature = "test-faults")]
    crate::faults::count_clipped();
    let r = capsule.radius;
    let (wa, wb) = segment_world(at, capsule);
    let (sub_box, frame, a, b2) = SubBox::cut(b, pose2, wa, wb, r + prediction + M_DEEP)?;
    core_steps(&frame, &sub_box, (a, b2), r, prediction, handover)
}

/// Whether `shape` is a hull queried in its own frame built in `f64` (Addendum 3, T3: free, and
/// it removes the relative pose's share of the error).
pub(crate) fn rebases(shape: &dyn Shape) -> bool {
    clips()
        && (shape.as_convex_polyhedron().is_some() || shape.as_round_convex_polyhedron().is_some())
}

/// `core_contact` against a hull, in the hull's own frame built in `f64`.
pub(crate) fn hull_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    hull: &dyn Shape,
    prediction: f32,
    handover: f32,
) -> Option<pq::Contact> {
    #[cfg(feature = "test-faults")]
    crate::faults::count_clipped();
    let (wa, wb) = segment_world(at, capsule);
    let (frame, a, b) = Frame::of(pose2, wa, wb);
    hull_steps(
        &frame,
        hull,
        (a, b),
        capsule.radius,
        prediction,
        handover,
        true,
    )
}

/// [`core_steps_with`] against a hull in `frame` (its own frame, centred on its origin). Under
/// D6 the hull is queried through its support map moved to a centre on the query (the
/// segment's midpoint, rounded to `f32` once): near the contact, each support point minus the
/// centre is the difference of two nearby `f32` values, so a hull whose points sit far from its
/// own origin is as exact as one built around it.
fn hull_steps(
    frame: &Frame,
    hull: &dyn Shape,
    (a, b): (D3, D3),
    r: f32,
    prediction: f32,
    handover: f32,
    hands_over: bool,
) -> Option<pq::Contact> {
    let Some(poly) = hull
        .as_convex_polyhedron()
        .filter(|_| composite::hull_shifts())
    else {
        return core_steps_with(frame, hull, (a, b), r, prediction, handover, hands_over);
    };
    debug_assert_eq!(
        frame.centre, [0.0; 3],
        "a hull's frame is centred on its origin"
    );
    let c = f([0, 1, 2].map(|i| (a[i] + b[i]) * 0.5));
    let frame = Frame {
        centre: d(c),
        ..*frame
    };
    let moved = Moved { shape: poly, by: c };
    let query = |other: &dyn Shape, p: f32| {
        let Some(other) = other.as_support_map() else {
            return Ok(None);
        };
        let c = if probe::probing() {
            probe::apart(&Pose::IDENTITY, &moved, other, p)?
        } else {
            pq::details::contact_support_map_support_map(&Pose::IDENTITY, &moved, other, p)
        };
        Ok(c.map(Frame::swapped))
    };
    let (a, b) = (sub(a, frame.centre), sub(b, frame.centre));
    core_steps_by(&frame, &query, (a, b), r, prediction, handover, hands_over)
}

/// A hull's support map moved by `-by` (D6), with no copy of its points.
struct Moved<'a> {
    shape: &'a rapier3d::parry::shape::ConvexPolyhedron,
    by: Vector,
}

impl rapier3d::parry::shape::SupportMap for Moved<'_> {
    fn local_support_point(&self, dir: Vector) -> Vector {
        self.shape.local_support_point(dir) - self.by
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod phys29_rows;
    mod phys30_compound;
    mod phys30_cost;
    #[cfg(feature = "test-faults")]
    mod phys30_paths;
    mod phys30_rows;
    mod phys31_rows;
    mod phys32_precise;
    mod phys34_time;
    #[cfg(feature = "test-faults")]
    mod phys49_same;

    #[test]
    fn a_real_face_is_reproduced_bit_for_bit() {
        // S5's real-face bit test: for seeded half-extents and query points, the sub-box's face
        // on a real bound, mapped back into the box's frame, is the real bound exactly.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..20_000 {
            let h = [
                (8.0 + next() * 5000.0) as f32,
                (0.05 + next() * 300.0) as f32,
                (8.0 + next() * 5000.0) as f32,
            ];
            let b = Cuboid::new(Vector::new(h[0], h[1], h[2]));
            // A segment near the box, anywhere along it.
            let p = [
                (next() * 2.0 - 1.0) * f64::from(h[0]) * 1.05,
                f64::from(h[1]) + next() * 0.5 - 0.2,
                (next() * 2.0 - 1.0) * f64::from(h[2]) * 1.05,
            ];
            let q = [p[0] + 0.3, p[1] + 1.1, p[2] - 0.2];
            let Some((sub_box, s, _, _)) = SubBox::cut(&b, &Pose::IDENTITY, p, q, 1.5) else {
                continue;
            };
            for i in 0..3 {
                let k = f64::from(sub_box.half_extents[i]);
                let h = f64::from(h[i]);
                for (face, real) in [(s.centre[i] - k, -h), (s.centre[i] + k, h)] {
                    // A face of the sub-box within the real box's bounds is either the real
                    // bound exactly or a clip face strictly inside.
                    assert!(
                        face == real || face.abs() < h,
                        "axis {i}: {face} against {real}"
                    );
                }
                // The face the segment is nearest on y, the top, is always real.
                if i == 1 {
                    assert_eq!(s.centre[1] + k, h);
                }
            }
        }
    }

    // The size sweep (S5): the core contact against cuboids of every size, graded against the
    // exact `f64` distance of the `f32` poses the query is given.

    const R: f32 = 0.35;
    const HH: f32 = 0.55;
    const SKIN: f32 = 0.02;
    const TAU: f32 = 1e-4;
    /// The mover's prediction distance for these rows: a skin, plus a generous largest move in
    /// one iteration.
    const PREDICTION: f32 = 0.1;
    const GAPS: [f32; 9] = [
        0.0,
        TAU,
        SKIN - 2.0 * TAU,
        SKIN - TAU,
        SKIN,
        SKIN + TAU,
        1.5 * SKIN,
        2.0 * SKIN,
        PREDICTION - TAU,
    ];

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    fn seeded_rotations(n: usize) -> Vec<Rotation> {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        (0..n)
            .map(|_| {
                let v = Vector::new(
                    rng.next() as f32 - 0.5,
                    rng.next() as f32 - 0.5,
                    rng.next() as f32 - 0.5,
                );
                Rotation::from_axis_angle(
                    v.normalize(),
                    (rng.next() * std::f64::consts::TAU) as f32,
                )
            })
            .collect()
    }

    /// The grader's own rotation, written independently of the module's `rotate` (PR #443's
    /// review, F1): the 3 × 3 matrix of the quaternion normalised in `f64`, applied to `v`, or
    /// its transpose when `inverse`. The reference box is the pose with its rotation normalised.
    fn reference(q: Rotation, v: D3, inverse: bool) -> D3 {
        let (x, y, z, w) = (
            f64::from(q.x),
            f64::from(q.y),
            f64::from(q.z),
            f64::from(q.w),
        );
        let n = (x * x + y * y + z * z + w * w).sqrt();
        let (x, y, z, w) = (x / n, y / n, z / n, w / n);
        let m = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        let e = |i: usize, j: usize| if inverse { m[j][i] } else { m[i][j] };
        [0, 1, 2].map(|i| e(i, 0) * v[0] + e(i, 1) * v[1] + e(i, 2) * v[2])
    }

    /// The exact distance in `f64` between the segment `a`–`b` (world) and the box `half` at
    /// `pose`, less the radius, with the unit direction from the box's closest point to the
    /// segment's (world). The segment's distance to a box is convex along it, so a ternary
    /// search finds the minimum.
    fn exact(pose: &Pose, half: Vector, a: D3, b: D3) -> (f64, D3) {
        let t = add(
            d(pose.translation),
            reference(pose.rotation, d(SHIFT.with(|s| s.get())), false),
        );
        let la = reference(pose.rotation, sub(a, t), true);
        let lb = reference(pose.rotation, sub(b, t), true);
        let h = d(half);
        let at = |u: f64| -> (f64, D3, D3) {
            let p = [
                la[0] + (lb[0] - la[0]) * u,
                la[1] + (lb[1] - la[1]) * u,
                la[2] + (lb[2] - la[2]) * u,
            ];
            let q = [
                p[0].clamp(-h[0], h[0]),
                p[1].clamp(-h[1], h[1]),
                p[2].clamp(-h[2], h[2]),
            ];
            let v = sub(p, q);
            ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(), p, q)
        };
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        for _ in 0..200 {
            let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if at(m1).0 <= at(m2).0 {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        let (dist, p, q) = [at(0.0), at(1.0), at((lo + hi) * 0.5)]
            .into_iter()
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .unwrap();
        let v = sub(p, q);
        let n = if dist > 0.0 {
            [v[0] / dist, v[1] / dist, v[2] / dist]
        } else {
            [0.0; 3]
        };
        (dist - f64::from(R), reference(pose.rotation, n, false))
    }

    fn dot3(a: D3, b: D3) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    fn scaled(a: D3, s: f64) -> D3 {
        [a[0] * s, a[1] * s, a[2] * s]
    }

    /// The point of the triangle `t` nearest `p`, all in `f64` (Ericson's region test), written
    /// here so the grader shares no code with the query (D7).
    fn nearest_on_triangle(p: D3, [a, b, c]: [D3; 3]) -> D3 {
        let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
        let (d1, d2) = (dot3(ab, ap), dot3(ac, ap));
        if d1 <= 0.0 && d2 <= 0.0 {
            return a;
        }
        let bp = sub(p, b);
        let (d3, d4) = (dot3(ab, bp), dot3(ac, bp));
        if d3 >= 0.0 && d4 <= d3 {
            return b;
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            return add(a, scaled(ab, d1 / (d1 - d3)));
        }
        let cp = sub(p, c);
        let (d5, d6) = (dot3(ab, cp), dot3(ac, cp));
        if d6 >= 0.0 && d5 <= d6 {
            return c;
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            return add(a, scaled(ac, d2 / (d2 - d6)));
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            return add(b, scaled(sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6))));
        }
        let den = 1.0 / (va + vb + vc);
        add(a, add(scaled(ab, vb * den), scaled(ac, vc * den)))
    }

    /// The nearest points of segments `p1`–`q1` and `p2`–`q2`, and their distance, in `f64`
    /// (Ericson's closest points of two segments).
    fn segment_segment(p1: D3, q1: D3, p2: D3, q2: D3) -> (f64, D3, D3) {
        let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
        let (a, e, f2) = (dot3(d1, d1), dot3(d2, d2), dot3(d2, r));
        let (s, t) = if a <= f64::EPSILON && e <= f64::EPSILON {
            (0.0, 0.0)
        } else if a <= f64::EPSILON {
            (0.0, (f2 / e).clamp(0.0, 1.0))
        } else {
            let c = dot3(d1, r);
            if e <= f64::EPSILON {
                ((-c / a).clamp(0.0, 1.0), 0.0)
            } else {
                let b = dot3(d1, d2);
                let den = a * e - b * b;
                let mut s = if den > 0.0 {
                    ((b * f2 - c * e) / den).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mut t = (b * s + f2) / e;
                if t < 0.0 {
                    t = 0.0;
                    s = (-c / a).clamp(0.0, 1.0);
                } else if t > 1.0 {
                    t = 1.0;
                    s = ((b - c) / a).clamp(0.0, 1.0);
                }
                (s, t)
            }
        };
        let (c1, c2) = (add(p1, scaled(d1, s)), add(p2, scaled(d2, t)));
        (dot3(sub(c1, c2), sub(c1, c2)).sqrt(), c1, c2)
    }

    /// The nearest points of the segment `a`–`b` and the triangle `tri`, and their distance, in
    /// `f64`: the least of each end against the triangle and the segment against each edge, or
    /// zero where the segment passes through the triangle.
    fn segment_triangle(a: D3, b: D3, tri: [D3; 3]) -> (f64, D3, D3) {
        let point = |p: D3| {
            let q = nearest_on_triangle(p, tri);
            (dot3(sub(p, q), sub(p, q)).sqrt(), p, q)
        };
        let mut best = point(a);
        let mut take = |x: (f64, D3, D3)| {
            if x.0 < best.0 {
                best = x;
            }
        };
        take(point(b));
        for i in 0..3 {
            take(segment_segment(a, b, tri[i], tri[(i + 1) % 3]));
        }
        let n = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]));
        let (da, db) = (dot3(n, sub(a, tri[0])), dot3(n, sub(b, tri[0])));
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            // Where the segment meets the triangle's plane: inside the triangle when it is on
            // the inner side of all three edges (a sign test, not a nearest-point comparison,
            // which rounding defeats; #466's F1 fuzz found that).
            let p = add(a, scaled(sub(b, a), da / (da - db)));
            let side = |i: usize| dot3(n, cross(sub(tri[(i + 1) % 3], tri[i]), sub(p, tri[i])));
            if (0..3).all(|i| side(i) >= 0.0) || (0..3).all(|i| side(i) <= 0.0) {
                take((0.0, p, p));
            }
        }
        best
    }

    /// As [`exact`], against the actual triangles of `shape` (a triangle mesh or height field at
    /// `pose`, its `f32` vertices taken to `f64`), not the box: the least of the segment's
    /// distances to each nearby triangle ([`segment_triangle`]).
    /// `None` when `shape` has no triangles. parry is used only to list the nearby triangles.
    fn exact_triangles(
        pose: &Pose,
        shape: &dyn rapier3d::parry::shape::Shape,
        a: D3,
        b: D3,
    ) -> Option<(f64, D3)> {
        let t = d(pose.translation);
        let la = reference(pose.rotation, sub(a, t), true);
        let lb = reference(pose.rotation, sub(b, t), true);
        let reach = f64::from(R + PREDICTION) + 1.0;
        let lo = [0, 1, 2].map(|i| (la[i].min(lb[i]) - reach) as f32);
        let hi = [0, 1, 2].map(|i| (la[i].max(lb[i]) + reach) as f32);
        let near = rapier3d::parry::bounding_volume::Aabb::new(
            Vector::new(lo[0], lo[1], lo[2]),
            Vector::new(hi[0], hi[1], hi[2]),
        );
        let mut tris: Vec<[D3; 3]> = Vec::new();
        if let Some(mesh) = shape.as_trimesh() {
            for i in mesh.bvh().intersect_aabb(&near) {
                let tr = mesh.triangle(i);
                tris.push([d(tr.a), d(tr.b), d(tr.c)]);
            }
        } else {
            shape
                .as_heightfield()?
                .map_elements_in_local_aabb(&near, &mut |_, tr| {
                    tris.push([d(tr.a), d(tr.b), d(tr.c)]);
                });
        }
        let mut best = (f64::INFINITY, [0.0; 3], [0.0; 3]);
        for tri in tris {
            let x = segment_triangle(la, lb, tri);
            if x.0 < best.0 {
                best = x;
            }
        }
        if !best.0.is_finite() {
            return Some((f64::INFINITY, [0.0; 3]));
        }
        let v = sub(best.1, best.2);
        let n = if best.0 > 0.0 {
            scaled(v, 1.0 / best.0)
        } else {
            [0.0; 3]
        };
        Some((best.0 - f64::from(R), reference(pose.rotation, n, false)))
    }

    #[derive(Default, Debug)]
    struct Worst {
        cases: u32,
        missed: u32,
        dist: f64,
        band: f64,
        deg: f64,
        /// The witness on the shape: how far its distance from the core segment is from the
        /// exact `dist + R` (a witness that wandered along a face-parallel touch).
        witness: f64,
        /// With [`COMPARE`] set: the largest |dist| move from the query with `hullshift` off,
        /// and that query's own worst |dist error| (Amendment 2, T2's magnitude rule).
        moved: f64,
        old: f64,
    }

    /// The capsule (upright) placed `gap` off `feature` (a point on the box, box-local) along
    /// `out` (box-local, unit), graded.
    /// The capsule (upright) placed `gap` off `feature` (a point on the box, box-local) along
    /// `out` (box-local, unit), against `shape` (or the cuboid `half` when `None`), graded against the box
    /// `half`: the shape must share the box's surface where the capsule touches it. A missed
    /// contact counts in `missed` instead of failing.
    #[allow(clippy::too_many_arguments)]
    fn grade_on(
        shape: Option<&dyn rapier3d::parry::shape::Shape>,
        pose: &Pose,
        half: Vector,
        feature: Vector,
        out: Vector,
        gap: f32,
        offset: Vector,
        w: &mut Worst,
    ) {
        // A shape whose own origin is `SHIFT` from the graded box's centre (box-local): the box
        // is where the shape's points are, `R·SHIFT` from the pose, exactly in `f64`.
        let shift = reference(pose.rotation, d(SHIFT.with(|s| s.get())), false);
        let fw = *pose * feature + f(shift);
        let ow = pose.rotation * out;
        let reach = R + HH * ow.y.abs();
        let at = if END_ON.with(|e| e.get()) {
            // The end of the core facing the feature at `R + gap` along `out`, the core running
            // away from it: the feature is then the nearest point of an edge or corner too.
            let up = if ow.y >= 0.0 { HH } else { -HH };
            Pose::from_translation(offset + fw + ow * (R + gap) + Vector::Y * up)
        } else {
            Pose::from_translation(offset + fw + ow * (reach + gap))
        };
        let pose2 = Pose::from_parts(offset + pose.translation, pose.rotation);
        let capsule = Capsule::new_y(HH, R);
        let world = |p: Vector| add(reference(at.rotation, d(p), false), d(at.translation));
        let (wa, wb) = (world(capsule.segment.a), world(capsule.segment.b));
        // A mesh or height field is graded against its own triangles (D7): parry places a
        // height field's far edge a few ulps off the box it was built to fill.
        let (e, n) = shape
            .and_then(|s| exact_triangles(&pose2, s, wa, wb))
            .unwrap_or_else(|| exact(&pose2, half, wa, wb));
        if e > f64::from(PREDICTION) {
            return;
        }
        let b = Cuboid::new(half);
        let c = crate::query::core_contact(&at, &capsule, &pose2, shape.unwrap_or(&b), PREDICTION);
        let Some(c) = c else {
            assert!(
                shape.is_some(),
                "a contact within the prediction: {half:?} {feature:?} gap {gap} exact {e}"
            );
            w.missed += 1;
            return;
        };
        w.cases += 1;
        if let Some(part) = PART.with(|p| p.get()) {
            assert_eq!(c.subshape2, part, "the part's index: {c:?}");
        }
        let err = (f64::from(c.dist) - e).abs();
        w.dist = w.dist.max(err);
        #[cfg(feature = "test-faults")]
        if COMPARE.with(|x| x.get()) {
            let was = crate::faults::set_hullshift_off(true);
            let off =
                crate::query::core_contact(&at, &capsule, &pose2, shape.unwrap_or(&b), PREDICTION);
            crate::faults::set_hullshift_off(was);
            if let Some(o) = off {
                w.moved = w.moved.max((f64::from(c.dist) - f64::from(o.dist)).abs());
                w.old = w.old.max((f64::from(o.dist) - e).abs());
            }
        }
        if (f64::from(SKIN - 2.0 * TAU)..=f64::from(SKIN + TAU)).contains(&e) {
            w.band = w.band.max(err);
        }
        let want = if e > 1e-4 { f(n) } else { ow };
        let deg = f64::from(c.normal2.normalize_or_zero().dot(want).clamp(-1.0, 1.0))
            .acos()
            .to_degrees();
        w.deg = w.deg.max(deg);
        let p2 = d(c.point2);
        let off = segment_segment(wa, wb, p2, p2).0 - (e + f64::from(R));
        w.witness = w.witness.max(off.abs());
    }

    /// Every placement of S5 against one box size: the face's middle, near a real edge and over
    /// a real corner, at the tilts and yaws and seeded rotations, every gap, three offsets.
    fn sweep(half: Vector) -> Worst {
        sweep_on(None, half, 3)
    }

    /// As [`sweep`] against `shape`, with the first `features` of the face's middle, a real edge
    /// and a real corner.
    fn sweep_on(
        shape: Option<&dyn rapier3d::parry::shape::Shape>,
        half: Vector,
        features: usize,
    ) -> Worst {
        sweep_at(shape, half, features, &[0.0, 100.0, 1000.0])
    }

    /// As [`sweep_on`], at the world offsets given.
    fn sweep_at(
        shape: Option<&dyn rapier3d::parry::shape::Shape>,
        half: Vector,
        features: usize,
        offsets: &[f32],
    ) -> Worst {
        let corner_out = Vector::new(1.0, 1.0, 1.0).normalize();
        let all = [
            (Vector::new(0.37, half.y, -0.81), Vector::Y),
            (Vector::new(half.x - 0.2, half.y, 0.37), Vector::Y),
            (half, corner_out),
        ];
        sweep_features(shape, half, &all[..features], offsets)
    }

    /// The sweep over the given placements `(feature, out)`, box-local.
    fn sweep_features(
        shape: Option<&dyn rapier3d::parry::shape::Shape>,
        half: Vector,
        features: &[(Vector, Vector)],
        offsets: &[f32],
    ) -> Worst {
        let mut w = Worst::default();
        let mut rotations = Vec::new();
        for tilt in [0.0f32, 30.0, 60.0, 90.0] {
            for k in 0..24 {
                let yaw = Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0);
                rotations.push(yaw * Rotation::from_rotation_z(-tilt.to_radians()));
            }
        }
        rotations.extend(seeded_rotations(16));
        for &offset in offsets {
            let o = Vector::new(offset, 0.0, offset);
            for rot in &rotations {
                let pose = Pose::from_parts(Vector::new(0.0, -half.y, 0.0), *rot);
                for &(feature, out) in features {
                    for gap in GAPS {
                        grade_on(shape, &pose, half, feature, out, gap, o, &mut w);
                    }
                }
            }
        }
        w
    }

    const SIZES: [f32; 12] = [
        1.0, 2.0, 5.0, 8.0, 10.0, 20.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 5000.0,
    ];

    #[test]
    fn a_cuboid_of_any_size_is_exact_within_the_prediction() {
        // S4 and S5: within 1e-5 m everywhere, 1e-6 m in the band, normals within 0.1°, for
        // slabs and cubes (up to 200 m on the normal axis) of every size, clipped or not.
        for l in SIZES {
            for half in [Vector::new(l, 0.5, l), Vector::new(l, 200.0f32.min(l), l)] {
                let w = sweep(half);
                assert!(
                    w.cases > 0 && w.dist <= 1e-5 && w.band <= 1e-6 && w.deg <= 0.1,
                    "half {half:?}: {w:?}"
                );
            }
        }
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib cuboid_size_table -- --ignored --nocapture"]
    fn cuboid_size_table() {
        println!("| box half-extents (m) | clipped | cases | worst |dist error| (m) | in the band (m) | worst normal (deg) |");
        println!("|---|---|---|---|---|---|");
        for l in SIZES {
            for half in [Vector::new(l, 0.5, l), Vector::new(l, 200.0f32.min(l), l)] {
                let w = sweep(half);
                let clipped = clips();
                println!(
                    "| {} × {} × {} | {clipped} | {} | {:.2e} | {:.2e} | {:.3} |",
                    half.x, half.y, half.z, w.cases, w.dist, w.band, w.deg
                );
            }
        }
    }

    /// The core path before the clip, written out: the segment's contact with the radius added
    /// to the prediction, the whole capsule within the handover distance.
    fn unclipped(at: &Pose, capsule: &Capsule, pose2: &Pose, b: &Cuboid) -> Option<pq::Contact> {
        let r = capsule.radius;
        let mut c = pq::contact(at, &capsule.segment, pose2, b, PREDICTION + r).ok()??;
        if c.dist < 1e-2 {
            return pq::contact(at, capsule, pose2, b, PREDICTION).ok()?;
        }
        c.dist -= r;
        c.point1 += c.normal1 * r;
        Some(c)
    }

    fn bits(c: Option<pq::Contact>) -> Option<Vec<u32>> {
        c.map(|c| {
            [c.point1, c.point2, c.normal1, c.normal2]
                .map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()])
                .concat()
                .into_iter()
                .chain([c.dist.to_bits()])
                .collect()
        })
    }

    #[test]
    fn with_the_clip_off_a_cuboid_takes_the_unclipped_core_path_bit_for_bit() {
        // T2's attribution test: `set_cuboid_clip_off` reproduces the core path before the clip
        // exactly, over seeded sizes, poses and gaps, so a pin that moves with the clip on and
        // returns with it off is the clip's.
        let mut rng = Rng(0x5851_f42d_4c95_7f2d);
        let rotations = seeded_rotations(64);
        let capsule = Capsule::new_y(HH, R);
        let mut compared = 0;
        for i in 0..4000 {
            let size = [0.5, 2.0, 20.0, 500.0][i % 4];
            let half = Vector::new(
                (0.05 + rng.next() * size) as f32,
                (0.05 + rng.next() * size.min(5.0)) as f32,
                (0.05 + rng.next() * size) as f32,
            );
            let pose2 = Pose::from_parts(
                Vector::new(
                    rng.next() as f32 * 40.0 - 20.0,
                    rng.next() as f32 * 4.0 - 2.0,
                    rng.next() as f32 * 40.0 - 20.0,
                ),
                rotations[i % rotations.len()],
            );
            let b = Cuboid::new(half);
            // The capsule somewhere over the box's top, `gap` above it along the box's up.
            let up = pose2.rotation * Vector::Y;
            let gap = GAPS[i % GAPS.len()] - 0.3 * rng.next() as f32;
            let side = pose2.rotation
                * Vector::new(
                    (rng.next() as f32 * 2.0 - 1.0) * half.x,
                    0.0,
                    (rng.next() as f32 * 2.0 - 1.0) * half.z,
                );
            let at = Pose::from_translation(
                pose2.translation + up * (half.y + R + HH * up.y.abs() + gap) + side,
            );
            let was = crate::faults::set_cuboid_clip_off(true);
            let off = crate::query::core_contact(&at, &capsule, &pose2, &b, PREDICTION);
            crate::faults::set_cuboid_clip_off(was);
            compared += u32::from(off.is_some());
            assert_eq!(
                bits(off),
                bits(unclipped(&at, &capsule, &pose2, &b)),
                "half {half:?}, case {i}"
            );
        }
        assert!(compared > 2000, "{compared} contacts compared");
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib small_box_table -- --ignored --nocapture"]
    fn small_box_table() {
        println!("| box half-extents (m) | clip off: |dist error| | band | clipped: |dist error| | band |");
        println!("|---|---|---|---|---|");
        for l in [0.5f32, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0] {
            for half in [Vector::new(l, 0.5f32.min(l), l), Vector::new(l, l, l)] {
                let was = crate::faults::set_cuboid_clip_off(true);
                let off = sweep(half);
                crate::faults::set_cuboid_clip_off(was);
                let on = sweep(half);
                println!(
                    "| {} × {} × {} | {:.2e} | {:.2e} | {:.2e} | {:.2e} |",
                    half.x, half.y, half.z, off.dist, off.band, on.dist, on.band
                );
            }
        }
    }

    #[test]
    fn deep_in_a_large_box_pushes_out_through_the_real_face() {
        // S5's deep rows: the capsule 0.35, 0.5 and 0.8 m into a 500 m slab's top, at every yaw
        // and the seeded rotations, is pushed out along the real face's normal, never towards
        // a clip face.
        let half = Vector::new(500.0, 0.5, 500.0);
        let b = Cuboid::new(half);
        let capsule = Capsule::new_y(HH, R);
        let mut rotations: Vec<Rotation> = (0..24)
            .map(|k| Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0))
            .collect();
        rotations.extend(
            seeded_rotations(16)
                .into_iter()
                .filter(|q| (*q * Vector::Y).y > 0.5),
        );
        for depth in [0.35f32, 0.5, 0.8] {
            for rot in &rotations {
                let pose2 = Pose::from_parts(Vector::new(0.0, -0.5, 0.0), *rot);
                let n = rot * Vector::Y;
                let reach = R + HH * n.y.abs();
                let top = pose2 * Vector::new(37.0, 0.5, -81.0);
                let at = Pose::from_translation(top + n * (reach - depth));
                let c = crate::query::core_contact(&at, &capsule, &pose2, &b, PREDICTION)
                    .expect("overlapping");
                let deg = c
                    .normal2
                    .normalize_or_zero()
                    .dot(n)
                    .clamp(-1.0, 1.0)
                    .acos()
                    .to_degrees();
                assert!(
                    deg <= 0.1 && (c.dist + depth).abs() <= 1e-4,
                    "depth {depth}: {c:?}"
                );
            }
        }
    }

    #[test]
    fn a_contact_within_a_prediction_larger_than_m_deep_is_reported() {
        // PR #443's review, F5: the prediction is the caller's (T7: PHYS-25's probe passes its
        // snap distance), so the cut must cover it. A capsule 1.5 m above a 500 m box, with a
        // prediction of 2 m, at every yaw and the seeded rotations: reported, and within S4's
        // bar of the exact distance (the unclipped path on a box this size is not).
        let capsule = Capsule::new_y(HH, R);
        let b = Cuboid::new(Vector::new(500.0, 0.5, 500.0));
        let mut rotations: Vec<Rotation> = (0..24)
            .map(|k| Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0))
            .collect();
        rotations.extend(
            seeded_rotations(16)
                .into_iter()
                .filter(|q| (*q * Vector::Y).y > 0.5),
        );
        for rot in &rotations {
            let pose2 = Pose::from_parts(Vector::new(12.0, -0.5, -40.0), *rot);
            let n = rot * Vector::Y;
            let at =
                Pose::from_translation(pose2 * Vector::new(37.0, 0.5, -81.0) + n * (R + HH + 1.5));
            let world = |p: Vector| add(reference(at.rotation, d(p), false), d(at.translation));
            let (e, _) = exact(
                &pose2,
                b.half_extents,
                world(capsule.segment.a),
                world(capsule.segment.b),
            );
            assert!(e > 1.0 && e < 1.99, "the placement: {e}");
            let c = crate::query::core_contact(&at, &capsule, &pose2, &b, 2.0)
                .expect("within the prediction");
            assert!((f64::from(c.dist) - e).abs() <= 1e-5, "{c:?} against {e}");
        }
    }

    #[test]
    fn every_hull_takes_the_f64_frame() {
        // PR #443's review, F5: a lone hull, a round hull and each hull part of a compound are
        // queried in the hull frame, once each (the path, not only its precision).
        use rapier3d::parry::shape::{
            Compound, ConvexPolyhedron, RoundConvexPolyhedron, SharedShape,
        };
        let capsule = Capsule::new_y(HH, R);
        let hull = || ConvexPolyhedron::from_convex_hull(&box_points(Vector::splat(1.0))).unwrap();
        let round = RoundConvexPolyhedron {
            inner_shape: hull(),
            border_radius: 0.05,
        };
        let parts: Vec<(Pose, SharedShape)> = [-2.2f32, 0.0, 2.2]
            .into_iter()
            .map(|x| {
                (
                    Pose::from_translation(Vector::new(x, 0.0, 0.0)),
                    SharedShape::new(hull()),
                )
            })
            .collect();
        let compound = Compound::new(parts);
        // Over the middle part, within the prediction of all three.
        let at = Pose::from_translation(Vector::new(0.0, 1.0 + R + HH + 0.01, 0.0));
        let wide = Pose::from_parts(
            at.translation,
            Rotation::from_rotation_z(std::f32::consts::FRAC_PI_2),
        );
        for (label, shape, query_at, want) in [
            ("hull", &hull() as &dyn Shape, at, 1),
            ("round hull", &round as &dyn Shape, at, 1),
            ("compound of three hulls", &compound as &dyn Shape, wide, 3),
        ] {
            let before = crate::faults::clipped_queries();
            crate::query::core_contact(&query_at, &capsule, &Pose::IDENTITY, shape, 2.0)
                .expect("within the prediction");
            assert_eq!(crate::faults::clipped_queries() - before, want, "{label}");
        }
    }

    #[test]
    fn far_inside_a_thick_box_pushes_out_through_the_nearest_real_face() {
        // PR #443's review, F2: deeper than `M_DEEP` below every real face, the cut must still
        // reach the nearest real face, or the query pushes towards a clip face and the pawn
        // slides through the box (a spawn or teleport into a block). The capsule 2 and 5 m into
        // a cube of half-extent 10 m, and 2, 5 and 20 m into a 1000 × 50 × 1000 m block, at
        // every yaw and the seeded rotations: pushed out along the top face's normal by its
        // depth.
        let capsule = Capsule::new_y(HH, R);
        let mut rotations: Vec<Rotation> = (0..24)
            .map(|k| Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0))
            .collect();
        rotations.extend(
            seeded_rotations(16)
                .into_iter()
                .filter(|q| (*q * Vector::Y).y > 0.5),
        );
        for (half, over, depths) in [
            (
                Vector::splat(10.0),
                Vector::new(0.3, 10.0, -0.7),
                &[2.0f32, 5.0][..],
            ),
            (
                Vector::new(500.0, 25.0, 500.0),
                Vector::new(37.0, 25.0, -81.0),
                &[2.0, 5.0, 20.0][..],
            ),
        ] {
            let b = Cuboid::new(half);
            for &depth in depths {
                for rot in &rotations {
                    let pose2 = Pose::from_parts(Vector::new(3.0, -half.y, 7.0), *rot);
                    let n = rot * Vector::Y;
                    let reach = R + HH * n.y.abs();
                    let at = Pose::from_translation(pose2 * over + n * (reach - depth));
                    let c = crate::query::core_contact(&at, &capsule, &pose2, &b, PREDICTION)
                        .expect("overlapping");
                    let deg = c
                        .normal2
                        .normalize_or_zero()
                        .dot(n)
                        .clamp(-1.0, 1.0)
                        .acos()
                        .to_degrees();
                    assert!(
                        deg <= 0.1 && (c.dist + depth).abs() <= 1e-4,
                        "{half:?} depth {depth}: {c:?}"
                    );
                }
            }
        }
    }

    // S6: measured and reported, not adopted.

    fn box_points(half: Vector) -> Vec<Vector> {
        let mut p = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    p.push(Vector::new(x * half.x, y * half.y, z * half.z));
                }
            }
        }
        p
    }

    thread_local! {
        /// Where the graded shape's own origin is, box-local, from the graded box's centre:
        /// zero but in `far_hull_row`.
        static SHIFT: std::cell::Cell<Vector> = const { std::cell::Cell::new(Vector::ZERO) };
        /// Whether the capsule is placed by its core's end (PHYS-29's rows), so that an edge or
        /// corner placement's `out` is the exact normal at every tilt.
        static END_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// The compound part every graded contact must report (PHYS-29's compound row).
        static PART: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
        /// Whether each case is also queried with `hullshift` off, for the magnitude rule.
        static COMPARE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib far_hull_row -- --ignored --nocapture"]
    fn far_hull_row() {
        // PR #443's review, F3: a 2 m hull whose points sit 10, 20, 40 and 80 m from its own
        // origin (a level-chunk export), graded as S5 grades the box it is.
        use rapier3d::parry::shape::ConvexPolyhedron;
        println!("| 2 m cube hull, its points this far from its own origin (m) | cases | missed | worst |dist error| (m) | in the band (m) | worst normal (deg) |");
        println!("|---|---|---|---|---|---|");
        let half = Vector::splat(1.0);
        for far in [0.0f32, 10.0, 20.0, 40.0, 80.0] {
            let c = Vector::new(far * 0.6, 0.0, -far * 0.8);
            let points: Vec<Vector> = box_points(half).into_iter().map(|p| p + c).collect();
            let hull = ConvexPolyhedron::from_convex_hull(&points).unwrap();
            SHIFT.with(|s| s.set(c));
            let w = sweep_on(Some(&hull), half, 3);
            SHIFT.with(|s| s.set(Vector::ZERO));
            println!(
                "| {far} | {} | {} | {:.2e} | {:.2e} | {:.3} |",
                w.cases, w.missed, w.dist, w.band, w.deg
            );
        }
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib hull_cap_table -- --ignored --nocapture"]
    fn hull_cap_table() {
        use rapier3d::parry::shape::ConvexPolyhedron;
        println!("| hull | half-size (m) | cases | missed | worst |dist error| (m) | in the band (m) | worst normal (deg) |");
        println!("|---|---|---|---|---|---|---|");
        for l in [5.0f32, 10.0, 25.0, 32.0, 50.0] {
            let slab = Vector::new(l, 0.5, l);
            let cube = Vector::splat(l);
            let ramp = Vector::new(l, 0.25, 1.0);
            // A 16-sided prism (32 vertices), graded on its top face against the inscribed box.
            let k = 16;
            let mut prism = Vec::new();
            for i in 0..k {
                let a = (i as f32 + 0.5) * std::f32::consts::TAU / k as f32;
                for y in [-0.5f32, 0.5] {
                    prism.push(Vector::new(l * a.cos(), y, l * a.sin()));
                }
            }
            let inner = l * (std::f32::consts::PI / k as f32).cos() / std::f32::consts::SQRT_2;
            let rows: [(&str, Vec<Vector>, Vector, usize); 4] = [
                ("slab", box_points(slab), slab, 3),
                ("cube", box_points(cube), cube, 3),
                (
                    "16-sided prism (32 vertices)",
                    prism,
                    Vector::new(inner, 0.5, inner),
                    1,
                ),
                ("long thin ramp", box_points(ramp), ramp, 3),
            ];
            for (label, points, half, features) in rows {
                let hull = ConvexPolyhedron::from_convex_hull(&points).unwrap();
                let w = sweep_on(Some(&hull), half, features);
                println!(
                    "| {label} | {l} | {} | {} | {:.2e} | {:.2e} | {:.3} |",
                    w.cases, w.missed, w.dist, w.band, w.deg
                );
            }
        }
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib triangle_cliff_table -- --ignored --nocapture"]
    fn triangle_cliff_table() {
        use rapier3d::parry::shape::TriMesh;
        println!("| two-triangle mesh, longest edge (m) | cases | missed | worst |dist error| (m) | in the band (m) | worst normal (deg) |");
        println!("|---|---|---|---|---|---|");
        for edge in [100.0f32, 250.0, 500.0, 1000.0, 1500.0, 2000.0] {
            let s = edge / (2.0 * std::f32::consts::SQRT_2);
            let mesh = TriMesh::new(
                vec![
                    Vector::new(-s, 0.0, -s),
                    Vector::new(s, 0.0, -s),
                    Vector::new(s, 0.0, s),
                    Vector::new(-s, 0.0, s),
                ],
                vec![[0, 2, 1], [0, 3, 2]],
            )
            .unwrap();
            let w = sweep_on(Some(&mesh), Vector::new(s, 0.0, s), 3);
            println!(
                "| {edge} | {} | {} | {:.2e} | {:.2e} | {:.3} |",
                w.cases, w.missed, w.dist, w.band, w.deg
            );
        }
    }

    /// The full capsule cast with target 0 (as the ground probe and today's move casts do), from
    /// `start` off the face along `dir` (`down` into the face at `angle`), graded on the travel
    /// along the face's normal to the exact touch.
    fn cast_error(
        shape: &dyn rapier3d::parry::shape::Shape,
        pose2: &Pose,
        at: Pose,
        n: Vector,
        dir: Vector,
        start: f32,
    ) -> Option<f32> {
        let into = -dir.dot(n);
        let opts = pq::ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        let capsule = Capsule::new_y(HH, R);
        match pq::cast_shapes(&at, dir, &capsule, pose2, Vector::ZERO, shape, opts).ok()? {
            Some(h) => Some((h.time_of_impact * into - start).abs()),
            None if start / into > 1.0 => Some(0.0),
            None => None,
        }
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib cast_by_size_table -- --ignored --nocapture"]
    fn cast_by_size_table() {
        use rapier3d::parry::shape::{ConvexPolyhedron, HeightField, Shape, TriMesh};
        use rapier3d::parry::utils::Array2;
        println!("Target-0 cast of the whole capsule (r 0.35, half-height 0.55), unclipped shapes, error along the face's normal (m); missed counts casts with no hit that should have hit.");
        println!();
        println!("| surface | half-size (m) | ground probe from 2·skin | ground probe from skin | wall slides (C5 set): worst | missed |");
        println!("|---|---|---|---|---|---|");
        for l in [5.0f32, 25.0, 100.0, 250.0, 500.0, 1000.0] {
            let slab = Vector::new(l, 0.5, l);
            let cuboid = Cuboid::new(slab);
            let hull = ConvexPolyhedron::from_convex_hull(&box_points(slab)).unwrap();
            let mesh = TriMesh::new(
                vec![
                    Vector::new(-l, 0.5, -l),
                    Vector::new(l, 0.5, -l),
                    Vector::new(l, 0.5, l),
                    Vector::new(-l, 0.5, l),
                ],
                vec![[0, 2, 1], [0, 3, 2]],
            )
            .unwrap();
            let hf = HeightField::new(
                Array2::repeat(11, 11, 0.5),
                Vector::new(2.0 * l, 1.0, 2.0 * l),
            );
            let shapes: [(&str, &dyn Shape); 4] = [
                ("cuboid", &cuboid),
                ("hull", &hull),
                ("trimesh", &mesh),
                ("height field", &hf),
            ];
            for (label, shape) in shapes {
                // The face is local y = 0.5 above the shape's origin; as a floor, and turned to a
                // wall facing -X for the slides.
                let floor = Pose::from_translation(Vector::new(0.0, -0.5, 0.0));
                let top = |start: f32, along: Vector| {
                    Pose::from_translation(along + Vector::Y * (R + HH + start))
                };
                let mut probe = [0.0f32; 2];
                let mut missed = 0;
                for (k, start) in [2.0 * SKIN, SKIN].into_iter().enumerate() {
                    for along in [
                        Vector::new(0.37, 0.0, -0.81),
                        Vector::new(l * 0.6, 0.0, l * 0.3),
                    ] {
                        match cast_error(
                            shape,
                            &floor,
                            top(start, along),
                            Vector::Y,
                            -Vector::Y,
                            start,
                        ) {
                            Some(e) => probe[k] = probe[k].max(e),
                            None => missed += 1,
                        }
                    }
                }
                let wall = Pose::from_parts(
                    Vector::new(0.5, 0.0, 0.0),
                    Rotation::from_rotation_z(std::f32::consts::FRAC_PI_2),
                );
                let mut slide = 0.0f32;
                for gap in [
                    0.0f32,
                    0.5 * SKIN,
                    SKIN - TAU,
                    SKIN - 0.5 * TAU,
                    SKIN,
                    SKIN + TAU,
                ] {
                    for deg in [0.5f32, 1.0, 2.0, 3.0] {
                        for z in [0.37f32, l * 0.6] {
                            let a = deg.to_radians();
                            let at = Pose::from_translation(Vector::new(-R - gap, 0.0, z));
                            let dir = Vector::new(a.sin(), 0.0, a.cos());
                            match cast_error(shape, &wall, at, -Vector::X, dir, gap) {
                                Some(e) => slide = slide.max(e),
                                None => missed += 1,
                            }
                        }
                    }
                }
                println!(
                    "| {label} | {l} | {:.2e} | {:.2e} | {slide:.2e} | {missed} |",
                    probe[0], probe[1]
                );
            }
        }
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib height_field_cell_table -- --ignored --nocapture"]
    fn height_field_cell_table() {
        use rapier3d::parry::shape::HeightField;
        use rapier3d::parry::utils::Array2;
        println!("| height field, cell edge (m) | longest triangle edge (m) | cases | missed | worst |dist error| (m) | in the band (m) | worst normal (deg) |");
        println!("|---|---|---|---|---|---|---|");
        for cell in [5.0f32, 10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0] {
            // 11 × 11 heights, flat at y = 0: ten cells a side.
            let l = 5.0 * cell;
            let hf = HeightField::new(
                Array2::repeat(11, 11, 0.0),
                Vector::new(2.0 * l, 1.0, 2.0 * l),
            );
            for (o, f) in [(0.0f32, 1usize), (0.0, 3), (100.0, 3), (1000.0, 3)] {
                let w = sweep_at(Some(&hf), Vector::new(l, 0.0, l), f, &[o]);
                println!(
                    "BYOFFSET cell {cell} offset {o} features {f}: {:.2e} band {:.2e}",
                    w.dist, w.band
                );
            }
            let w = sweep_on(Some(&hf), Vector::new(l, 0.0, l), 3);
            println!(
                "| {cell} | {:.1} | {} | {} | {:.2e} | {:.2e} | {:.3} |",
                cell * std::f32::consts::SQRT_2,
                w.cases,
                w.missed,
                w.dist,
                w.band,
                w.deg
            );
        }
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib ramp_cliff_table -- --ignored --nocapture"]
    fn ramp_cliff_table() {
        use rapier3d::parry::shape::ConvexPolyhedron;
        println!("| long thin ramp hull (half 2L × 0.5 × 2 m), L (m) | cases | worst |dist error| (m) | in the band (m) |");
        println!("|---|---|---|---|");
        for l in [5.0f32, 7.5, 10.0, 12.5, 15.0, 17.5, 20.0, 25.0] {
            let ramp = Vector::new(l, 0.25, 1.0);
            let hull = ConvexPolyhedron::from_convex_hull(&box_points(ramp)).unwrap();
            let w = sweep_on(Some(&hull), ramp, 3);
            println!("| {l} | {} | {:.2e} | {:.2e} |", w.cases, w.dist, w.band);
        }
    }

    /// A flat grid mesh of `n` × `n` square cells of side `cell`, centred on its origin.
    fn grid(n: u32, cell: f32) -> rapier3d::parry::shape::TriMesh {
        let l = n as f32 * cell * 0.5;
        let mut v = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                v.push(Vector::new(-l + j as f32 * cell, 0.0, -l + i as f32 * cell));
            }
        }
        let mut t = Vec::new();
        let at = |i: u32, j: u32| i * (n + 1) + j;
        for i in 0..n {
            for j in 0..n {
                t.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
                t.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            }
        }
        rapier3d::parry::shape::TriMesh::new(v, t).unwrap()
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib mesh_extent_table -- --ignored --nocapture"]
    fn mesh_extent_table() {
        use rapier3d::parry::shape::{HeightField, Shape};
        use rapier3d::parry::utils::Array2;
        println!("Worst |dist error| (m), band in brackets, by placement. 'Near the origin': over the face 0.37, -0.81 from the shape's origin. 'Far inside': over the face at (0.6 L, 0.3 L), off every edge of the shape's outline. 'Edge': 0.2 m inside the outline's edge. 'Corner': over the outline's corner.");
        println!();
        println!("| shape | cell or triangle edge (m) | half-extent L (m) | near the origin | far inside | edge | corner |");
        println!("|---|---|---|---|---|---|---|");
        let corner_out = Vector::new(1.0, 1.0, 1.0).normalize();
        let mut rows: Vec<(String, f32, f32, Box<dyn Shape>)> = Vec::new();
        for (cell, n) in [
            (5.0f32, 2u32),
            (5.0, 10),
            (5.0, 40),
            (10.0, 10),
            (25.0, 4),
            (50.0, 2),
            (100.0, 1),
        ] {
            rows.push((
                "trimesh grid".into(),
                cell,
                n as f32 * cell * 0.5,
                Box::new(grid(n, cell)),
            ));
        }
        for (cell, n) in [(5.0f32, 10u32), (5.0, 40), (10.0, 10), (25.0, 4)] {
            let l = n as f32 * cell * 0.5;
            let hf = HeightField::new(
                Array2::repeat(n as usize + 1, n as usize + 1, 0.0),
                Vector::new(2.0 * l, 1.0, 2.0 * l),
            );
            rows.push(("height field".into(), cell, l, Box::new(hf)));
        }
        for (label, cell, l, shape) in &rows {
            let half = Vector::new(*l, 0.0, *l);
            let cells: Vec<String> = [
                (Vector::new(0.37, 0.0, -0.81), Vector::Y),
                (Vector::new(0.6 * l, 0.0, 0.3 * l), Vector::Y),
                (Vector::new(l - 0.2, 0.0, 0.37), Vector::Y),
                (half, corner_out),
            ]
            .into_iter()
            .map(|f| {
                let w = sweep_features(Some(&**shape), half, &[f], &[0.0, 100.0, 1000.0]);
                format!(
                    "{:.1e} ({:.1e}){}",
                    w.dist,
                    w.band,
                    if w.missed > 0 {
                        format!(", {} missed", w.missed)
                    } else {
                        String::new()
                    }
                )
            })
            .collect();
            println!("| {label} | {cell} | {l} | {} |", cells.join(" | "));
        }
    }

    #[test]
    fn a_hull_at_the_cap_is_within_the_bar() {
        // T5: hulls at the 10 m cap (largest half-extent) pass S4's 1e-5 m at every gap, with
        // normals within 0.1°; the band line (1e-6) is reported in `hull_cap_table`, not
        // required.
        use rapier3d::parry::shape::ConvexPolyhedron;
        let l = euc_physics_format::MAX_HULL_HALF_EXTENT_M;
        for half in [
            Vector::new(l, 0.5, l),
            Vector::splat(l),
            Vector::new(l, 0.25, 1.0),
        ] {
            let hull = ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap();
            let w = sweep_on(Some(&hull), half, 3);
            assert!(
                w.missed == 0 && w.dist <= 1e-5 && w.deg <= 0.1,
                "{half:?}: {w:?}"
            );
        }
    }

    #[test]
    fn the_local_frames_hash_the_same_on_every_build() {
        // T1: the frame change's outputs (the segment handed to parry, the sub-box, and the
        // contact brought back) over a seeded S5 set of cuboids and hulls, hashed bit for bit.
        // The same value in debug and release (and across builds once VER-14 lands). PHYS-29's
        // moved hull support map (D6) moved it; with `hullshift` off it is PHYS-24's. PHYS-30's
        // handover at `CORE_EXACT_GAP` moved it again; with `phys30` off it is PHYS-29's.
        // PHYS-31's band moved it again; with `phys31` off it is PHYS-30's (6bc5fda1…).
        assert_eq!(
            local_frames_hash(),
            "24c07ac0cf5f34dea230dd47d9f717f3aa90dbc095e059088fc562687426b3a4"
        );
        #[cfg(feature = "test-faults")]
        {
            let _band = crate::faults::band_off_guard();
            assert_eq!(
                local_frames_hash(),
                "6bc5fda18291ca4f2d251385d2f202d08f23407e8d2187c6b7fd8261c1853ce5"
            );
            let was30 = crate::faults::set_exact_handover_off(true);
            let phys29 = local_frames_hash();
            let was = crate::faults::set_hullshift_off(true);
            let before = local_frames_hash();
            crate::faults::set_hullshift_off(was);
            crate::faults::set_exact_handover_off(was30);
            assert_eq!(
                phys29,
                "54ade386bec24db510912d69bfe89a53478b719e99f92083c94269a580affd6d"
            );
            assert_eq!(
                before,
                "71716cee09ed7907c4e9c25174edb4ba1403c189906ced8b0fbb9ba211fa763d"
            );
        }
    }

    fn local_frames_hash() -> String {
        use rapier3d::parry::shape::ConvexPolyhedron;
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let rotations = seeded_rotations(32);
        let capsule = Capsule::new_y(HH, R);
        let mut h = blake3::Hasher::new();
        let mut put = |v: &[f32]| {
            for x in v {
                h.update(&x.to_bits().to_le_bytes());
            }
        };
        let mut contacts = 0;
        for i in 0..3000 {
            let l = [0.5f64, 5.0, 50.0, 1000.0, 5000.0][i % 5];
            let half = Vector::new(
                (l * (0.5 + rng.next())) as f32,
                (0.2 + rng.next() * l.min(200.0)) as f32,
                (l * (0.5 + rng.next())) as f32,
            );
            let offset = [0.0f32, 100.0, 1000.0][i % 3];
            let pose2 = Pose::from_parts(
                Vector::new(offset, -half.y, offset),
                rotations[i % rotations.len()],
            );
            let up = pose2.rotation * Vector::Y;
            let side = pose2.rotation
                * Vector::new(
                    (rng.next() as f32 * 2.0 - 1.0) * half.x,
                    0.0,
                    (rng.next() as f32 * 2.0 - 1.0) * half.z,
                );
            let gap = GAPS[i % GAPS.len()] - 0.5 * rng.next() as f32;
            let at = Pose::from_translation(
                pose2.translation + up * (half.y + R + HH * up.y.abs() + gap) + side,
            );
            let (wa, wb) = segment_world(&at, &capsule);
            if let Some((sub_box, frame, a, b)) =
                SubBox::cut(&Cuboid::new(half), &pose2, wa, wb, R + PREDICTION + M_DEEP)
            {
                let (fa, fb) = (f(a), f(b));
                put(&[fa.x, fa.y, fa.z, fb.x, fb.y, fb.z]);
                put(&[
                    sub_box.half_extents.x,
                    sub_box.half_extents.y,
                    sub_box.half_extents.z,
                ]);
                put(&frame.centre.map(|c| c as f32));
            }
            let c =
                crate::query::core_contact(&at, &capsule, &pose2, &Cuboid::new(half), PREDICTION);
            if half.max_element() <= 10.0
                && let Some(hull) = ConvexPolyhedron::from_convex_hull(&box_points(half))
                && let Some(c) =
                    crate::query::core_contact(&at, &capsule, &pose2, &hull, PREDICTION)
            {
                put(&[
                    c.dist,
                    c.normal2.x,
                    c.normal2.y,
                    c.normal2.z,
                    c.point2.x,
                    c.point2.y,
                    c.point2.z,
                ]);
            }
            if let Some(c) = c {
                contacts += 1;
                put(&[
                    c.dist,
                    c.normal2.x,
                    c.normal2.y,
                    c.normal2.z,
                    c.point1.x,
                    c.point1.y,
                    c.point1.z,
                    c.point2.x,
                    c.point2.y,
                    c.point2.z,
                ]);
            }
        }
        assert!(contacts > 1000, "{contacts}");
        h.finalize().to_hex().to_string()
    }

    /// C11 and T2's cost row: the helper per pair, clipped against the unclipped core path and
    /// the whole capsule's query, on boxes of 1 m, 10 m and 1 km and hulls of 2 m and 20 m, the
    /// capsule standing 1 cm above the top face and 1 cm off a side face. Run with
    /// `cargo test --release -p euc_physics --features test-faults --lib -- --ignored
    /// --nocapture contact_cost`.
    #[test]
    #[ignore = "a benchmark"]
    fn contact_cost_by_size() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        use euc_verify_harness::bench::measure;
        let capsule = Capsule::new_y(HH, R);
        let hull = |h: f32| -> rapier3d::parry::shape::ConvexPolyhedron {
            let p: Vec<Vector> = (0..8)
                .map(|i| {
                    let s = |bit: i32| if i & bit == 0 { -h } else { h };
                    Vector::new(s(1), s(2), s(4))
                })
                .collect();
            rapier3d::parry::shape::ConvexPolyhedron::from_convex_hull(&p).unwrap()
        };
        let mut shapes: Vec<(String, Box<dyn Shape>, f32)> = Vec::new();
        for (name, h) in [("1 m", 0.5f32), ("10 m", 5.0), ("1 km", 500.0)] {
            shapes.push((
                format!("box {name}"),
                Box::new(Cuboid::new(Vector::splat(h))),
                h,
            ));
        }
        for (name, h) in [("2 m", 1.0f32), ("20 m", 10.0)] {
            shapes.push((format!("hull {name}"), Box::new(hull(h)), h));
        }
        // F4: a 64-part compound of 1 m hulls on an 8 × 8 grid 1.2 m apart (a cooked
        // decomposition's shape), the capsule over the part at the origin and beside the grid.
        let parts = (0..64)
            .map(|k| {
                let at = Vector::new((k % 8 - 3) as f32 * 1.2, 0.0, (k / 8 - 3) as f32 * 1.2);
                (
                    Pose::from_translation(at),
                    rapier3d::parry::shape::SharedShape::new(hull(0.5)),
                )
            })
            .collect();
        shapes.push((
            "compound of 64 hulls".into(),
            Box::new(rapier3d::parry::shape::Compound::new(parts)),
            0.5,
        ));
        for (name, shape, h) in &shapes {
            for (place, at) in [
                (
                    "top",
                    Pose::from_translation(Vector::new(0.1, h + HH + R + 0.01, 0.2)),
                ),
                (
                    "side",
                    Pose::from_translation(Vector::new(h + R + 0.01, 0.0, 0.2)),
                ),
            ] {
                let pose2 = Pose::IDENTITY;
                let run = || {
                    for _ in 0..10_000 {
                        std::hint::black_box(crate::query::core_contact(
                            &at, &capsule, &pose2, &**shape, PREDICTION,
                        ));
                    }
                };
                let label = format!("euc_physics::contact_cost::{name}::{place}");
                measure(&format!("{label}::local_frame"), run);
                let was = crate::faults::set_cuboid_clip_off(true);
                measure(&format!("{label}::unclipped_core"), run);
                crate::faults::set_cuboid_clip_off(was);
                measure(&format!("{label}::whole_capsule"), || {
                    for _ in 0..10_000 {
                        std::hint::black_box(
                            pq::contact(&at, &capsule, &pose2, &**shape, PREDICTION).ok(),
                        );
                    }
                });
            }
        }
    }
}
