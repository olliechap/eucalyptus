//! Contact and sweeps between two capsules from their segments (PHYS-22).
//!
//! parry 0.31.1's `query::contact` and `query::cast_shapes` have no capsule-capsule case: both
//! take its GJK and EPA path for any two support maps. Two parallel capsules level with each
//! other (two pawns on flat ground, the common case) give a Minkowski difference whose core is
//! flat, and EPA then returns an arbitrary normal with a distance near 0: a push out of another
//! pawn up to 90° off and far shorter than the overlap, and sweeps that miss or stop up to 3 mm
//! off (`ci-logs/phys22-measure.md`). A capsule yawed about its axis is only exact because
//! rounding breaks the tie.
//!
//! Here two capsules are measured from their segments instead, with the closest points of two
//! segments that parry's own capsule-capsule contact manifolds use
//! (`closest_points_segment_segment_with_locations_nD`), so tilted capsules (ragdolls, hit
//! capsules) are covered too. A sweep of two parallel capsules is a ray against one capsule:
//! their Minkowski difference is a capsule whose segment is the two segments' sum. Only
//! `+ - * /`, comparisons and `sqrt`, so results are the same on every build (C2 of
//! `reviews/phys22-plan-review.md`). No allocation.

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::query::details::closest_points_segment_segment_with_locations_nD;
use rapier3d::parry::query::{Ray, RayCast, ShapeCastOptions};
use rapier3d::parry::shape::{Capsule, Segment};

/// Under this, two segments' closest points are taken as one point: centres stacked.
const STACKED: f32 = 1e-6;

/// Two segments whose unit directions' cross product is under this are parallel.
const PARALLEL: f32 = 1e-6;

/// The closest approach of the query capsule and another, in the frame both poses are in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PairContact {
    /// Surface distance; negative when they overlap.
    pub dist: f32,
    /// Unit, out of the other capsule towards the query capsule (parry's `normal2`).
    pub normal: Vector,
    /// The other capsule's surface point.
    pub point: Vector,
}

/// A sweep of the query capsule into another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PairCast {
    pub toi: f32,
    /// Unit, out of the other capsule towards the query capsule.
    pub normal: Vector,
    /// The other capsule's surface point at impact.
    pub point: Vector,
    /// It started within the target distance.
    pub penetrating: bool,
}

/// Which way two capsules whose segments meet are pushed apart: `+X` for the query when
/// `query_first`, `-X` otherwise. Never up or down: lifting one pawn through another cannot
/// finish within a push's budget, and reads as upward motion to anti-cheat (C4).
pub(crate) fn stacked_normal(query_first: bool) -> Vector {
    if query_first {
        Vector::X
    } else {
        -Vector::X
    }
}

fn segment(at: &Pose, c: &Capsule) -> Segment {
    Segment::new(*at * c.segment.a, *at * c.segment.b)
}

/// The contact of `c1` at `at` and `c2` at `pose2`, or `None` when they are more than
/// `prediction` apart, as parry's `query::contact`. `query_first` orders the pair for the stacked
/// case (see [`stacked_normal`]).
pub(crate) fn contact(
    at: &Pose,
    c1: &Capsule,
    pose2: &Pose,
    c2: &Capsule,
    prediction: f32,
    query_first: bool,
) -> Option<PairContact> {
    let c = closest(
        &segment(at, c1),
        c1.radius,
        &segment(pose2, c2),
        c2.radius,
        query_first,
    );
    (c.dist <= prediction).then_some(c)
}

fn closest(s1: &Segment, r1: f32, s2: &Segment, r2: f32, query_first: bool) -> PairContact {
    let (l1, l2) = closest_points_segment_segment_with_locations_nD((&s1.a, &s1.b), (&s2.a, &s2.b));
    let p1 = s1.point_at(&l1);
    let p2 = s2.point_at(&l2);
    let d = p1 - p2;
    let len = d.length();
    let normal = if len > STACKED {
        d / len
    } else {
        stacked_normal(query_first)
    };
    PairContact {
        dist: len - r1 - r2,
        normal,
        point: p2 + normal * r2,
    }
}

/// A sweep of `c1` from `start` along the unit `dir` into `c2` at `pose2`, as parry's
/// `query::cast_shapes` with a still target. `None` when the segments are not parallel: the
/// caller then uses parry, which is exact there (the measurements). `Some(None)` is a miss.
pub(crate) fn cast(
    start: &Pose,
    dir: Vector,
    c1: &Capsule,
    pose2: &Pose,
    c2: &Capsule,
    opts: &ShapeCastOptions,
    query_first: bool,
) -> Option<Option<PairCast>> {
    let s1 = segment(start, c1);
    let s2 = segment(pose2, c2);
    let axis = parallel_axis(&s1, &s2)?;
    let target = opts.target_distance.max(0.0);
    let now = closest(&s1, c1.radius, &s2, c2.radius, query_first);
    if now.dist < target {
        // As parry: a start within the target distance stops at once, unless the sweep moves
        // away and penetrations are not stops.
        if !opts.stop_at_penetration && now.normal.dot(dir) >= 0.0 {
            return Some(None);
        }
        return Some(Some(PairCast {
            toi: 0.0,
            normal: now.normal,
            point: now.point,
            penetrating: true,
        }));
    }
    // Where the query's centre may be with its segment within `r1 + r2 + target` of the other's:
    // a capsule about the other segment widened by the query's along the shared axis.
    let o = start.translation;
    let ends = [
        s2.a - (s1.a - o),
        s2.a - (s1.b - o),
        s2.b - (s1.a - o),
        s2.b - (s1.b - o),
    ];
    let (mut lo, mut hi) = (ends[0], ends[0]);
    for e in &ends[1..] {
        if e.dot(axis) < lo.dot(axis) {
            lo = *e;
        }
        if e.dot(axis) > hi.dot(axis) {
            hi = *e;
        }
    }
    let reach = Capsule::new(lo, hi, c1.radius + c2.radius + target);
    let Some(hit) =
        reach.cast_local_ray_and_get_normal(&Ray::new(o, dir), opts.max_time_of_impact, true)
    else {
        return Some(None);
    };
    let moved = Segment::new(
        s1.a + dir * hit.time_of_impact,
        s1.b + dir * hit.time_of_impact,
    );
    let at = closest(&moved, c1.radius, &s2, c2.radius, query_first);
    Some(Some(PairCast {
        toi: hit.time_of_impact,
        normal: at.normal,
        point: at.point,
        penetrating: false,
    }))
}

/// The shared unit axis of two parallel segments (either one's, when the other is a point), or
/// `None` when they are not parallel.
fn parallel_axis(s1: &Segment, s2: &Segment) -> Option<Vector> {
    let (d1, d2) = (s1.b - s1.a, s2.b - s2.a);
    let (u1, u2) = (d1.normalize_or_zero(), d2.normalize_or_zero());
    match (u1 == Vector::ZERO, u2 == Vector::ZERO) {
        (true, true) => Some(Vector::Y),
        (true, false) => Some(u2),
        (false, true) => Some(u1),
        (false, false) => (u1.cross(u2).length() <= PARALLEL).then_some(u1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(h: f32, r: f32) -> Capsule {
        Capsule::new_y(h, r)
    }

    #[test]
    fn level_capsules_push_along_the_centre_offset_by_the_overlap() {
        for deg in (0..360).step_by(5) {
            let a = (deg as f32).to_radians();
            let off = Vector::new(a.cos(), 0.0, a.sin()) * 0.6;
            let c = contact(
                &Pose::IDENTITY,
                &up(0.55, 0.33),
                &Pose::from_translation(off),
                &up(0.55, 0.35),
                0.04,
                true,
            )
            .unwrap();
            assert!(
                c.normal.dot(-off.normalize()) > 0.999_999,
                "{deg}°: {:?}",
                c.normal
            );
            assert!((c.dist + 0.08).abs() < 1e-5, "{deg}°: {}", c.dist);
        }
    }

    #[test]
    fn stacked_centres_push_sideways_and_apart() {
        let (a, b) = (up(0.55, 0.33), up(0.55, 0.35));
        let at = Pose::from_translation(Vector::new(1.0, 2.0, 3.0));
        let first = contact(&at, &a, &at, &b, 0.04, true).unwrap();
        let second = contact(&at, &a, &at, &b, 0.04, false).unwrap();
        assert_eq!(first.normal, Vector::X);
        assert_eq!(second.normal, -Vector::X);
        assert!((first.dist + 0.68).abs() < 1e-6);
    }

    #[test]
    fn a_capsule_standing_on_another_is_pushed_up() {
        let at = Pose::from_translation(Vector::new(0.0, 1.7, 0.0));
        let c = contact(
            &at,
            &up(0.55, 0.33),
            &Pose::IDENTITY,
            &up(0.55, 0.35),
            0.04,
            false,
        )
        .unwrap();
        assert_eq!(c.normal, Vector::Y);
        assert!((c.dist - (1.7 - 1.1 - 0.68)).abs() < 1e-5);
    }

    #[test]
    fn apart_beyond_the_prediction_is_no_contact() {
        let c = contact(
            &Pose::IDENTITY,
            &up(0.55, 0.33),
            &Pose::from_translation(Vector::new(0.73, 0.0, 0.0)),
            &up(0.55, 0.35),
            0.04,
            true,
        );
        assert!(c.is_none());
    }

    fn opts(stop: bool) -> ShapeCastOptions {
        ShapeCastOptions {
            max_time_of_impact: 2.0,
            target_distance: 0.02,
            stop_at_penetration: stop,
            compute_impact_geometry_on_penetration: true,
        }
    }

    #[test]
    fn a_level_sweep_stops_at_the_target_distance() {
        for deg in (0..360).step_by(5) {
            let a = (deg as f32).to_radians();
            let u = Vector::new(a.cos(), 0.0, a.sin());
            let other = Pose::from_translation(u * 1.5 + Vector::new(-u.z, 0.0, u.x) * 0.3);
            let hit = cast(
                &Pose::IDENTITY,
                u,
                &up(0.55, 0.35),
                &other,
                &up(0.55, 0.35),
                &opts(true),
                true,
            )
            .unwrap()
            .unwrap();
            let gap = (other.translation - u * hit.toi).length();
            assert!((gap - 0.72).abs() < 1e-5, "{deg}°: gap {gap}");
            let want = (u * hit.toi - other.translation).normalize();
            assert!(hit.normal.dot(want) > 0.999_999, "{deg}°");
            assert!(!hit.penetrating);
        }
    }

    #[test]
    fn a_sweep_past_another_misses() {
        let other = Pose::from_translation(Vector::new(1.0, 0.0, 0.75));
        let hit = cast(
            &Pose::IDENTITY,
            Vector::X,
            &up(0.55, 0.35),
            &other,
            &up(0.55, 0.35),
            &opts(true),
            true,
        );
        assert_eq!(hit, Some(None));
    }

    #[test]
    fn a_sweep_starting_inside_stops_unless_it_moves_away() {
        let other = Pose::from_translation(Vector::new(0.6, 0.0, 0.0));
        let c = (up(0.55, 0.35), up(0.55, 0.35));
        let into = cast(
            &Pose::IDENTITY,
            Vector::X,
            &c.0,
            &other,
            &c.1,
            &opts(false),
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(into.toi, 0.0);
        assert!(into.penetrating);
        assert_eq!(
            cast(
                &Pose::IDENTITY,
                -Vector::X,
                &c.0,
                &other,
                &c.1,
                &opts(false),
                true
            ),
            Some(None)
        );
        let stop = cast(
            &Pose::IDENTITY,
            -Vector::X,
            &c.0,
            &other,
            &c.1,
            &opts(true),
            true,
        )
        .unwrap()
        .unwrap();
        assert!(stop.penetrating);
    }

    #[test]
    fn tilted_capsules_are_left_to_parry_for_sweeps() {
        let tilted = Pose::from_parts(
            Vector::new(1.5, 0.0, 0.0),
            rapier3d::math::Rotation::from_rotation_z(0.5),
        );
        assert_eq!(
            cast(
                &Pose::IDENTITY,
                Vector::X,
                &up(0.55, 0.35),
                &tilted,
                &up(0.55, 0.35),
                &opts(true),
                true
            ),
            None
        );
    }

    /// A small deterministic generator for the sweeps (SplitMix64).
    struct Seq(u64);
    impl Seq {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
        }
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * self.next()
        }
    }

    #[test]
    fn parry_still_gets_level_capsules_wrong() {
        // Canary (PHYS-22, C7). parry 0.31.1's general contact is more than 10° off for two
        // level capsules. When a parry upgrade fixes it this fails: decide then whether to keep
        // this module (docs/game-engine/build/simulation/physics.md, PHYS-22;
        // reviews/phys22-plan-review.md).
        use rapier3d::parry::query as pq;
        for deg in [77.0f32, 13.0, 283.0] {
            let a = deg.to_radians();
            let off = Vector::new(a.cos(), 0.0, a.sin()) * 0.6;
            let c = pq::contact(
                &Pose::IDENTITY,
                &up(0.55, 0.33),
                &Pose::from_translation(off),
                &up(0.55, 0.35),
                0.04,
            )
            .unwrap()
            .unwrap();
            let angle = c
                .normal2
                .normalize_or_zero()
                .dot(-off.normalize())
                .clamp(-1.0, 1.0)
                .acos();
            assert!(
                angle.to_degrees() > 10.0,
                "parry now gets level capsules right at {deg}°: see PHYS-22 and \
                 reviews/phys22-plan-review.md before keeping capsule_pair.rs"
            );
        }
    }

    #[test]
    fn upright_capsules_get_the_exact_answer() {
        // Upright capsules at any height difference, yaw and size, level ones included, against
        // the closed form: horizontal offset, vertical gap past the segments, less the radii.
        // (parry's general path, even off level, stops within its EPA tolerance: up to 1.7 mm
        // off in this sweep when they overlap. ci-logs/phys22-measure.md.)
        let mut seq = Seq(0x0022_5eed);
        for _ in 0..5_000 {
            let (h1, h2) = (seq.range(0.2, 0.8), seq.range(0.2, 0.8));
            let (r1, r2) = (seq.range(0.2, 0.4), seq.range(0.2, 0.4));
            let a = seq.range(0.0, std::f32::consts::TAU);
            let horiz = seq.range(0.05, r1 + r2 + 0.03);
            let dy = match seq.next() {
                x if x < 0.3 => 0.0,
                _ => seq.range(-1.6, 1.6),
            };
            let yaw = |v: f32| rapier3d::math::Rotation::from_rotation_y(v);
            let base = Vector::new(
                seq.range(-5.0, 5.0),
                seq.range(0.0, 2.0),
                seq.range(-5.0, 5.0),
            );
            let at = Pose::from_parts(base, yaw(seq.range(0.0, 6.0)));
            let off = Vector::new(a.cos() * horiz, dy, a.sin() * horiz);
            let pose2 = Pose::from_parts(base + off, yaw(seq.range(0.0, 6.0)));
            let gap = (dy.abs() - h1 - h2).max(0.0);
            let exact = (horiz * horiz + gap * gap).sqrt() - r1 - r2;
            let towards = -Vector::new(off.x, dy.signum() * gap, off.z).normalize();
            let got = contact(&at, &up(h1, r1), &pose2, &up(h2, r2), 0.04, true);
            if exact > 0.04 + 1e-5 {
                assert!(got.is_none(), "{got:?}, exact {exact}");
                continue;
            }
            if exact < 0.04 - 1e-5 {
                let c = got.unwrap();
                assert!((c.dist - exact).abs() < 1e-5, "{c:?}, exact {exact}");
                assert!(
                    c.normal.dot(towards) > 0.99999,
                    "{c:?}, towards {towards:?}"
                );
            }
        }
    }

    #[test]
    fn a_yawed_level_capsule_is_measured_the_same() {
        // A pawn's capsule yawed to face its walk is still upright; it takes the same path.
        for yaw in [0.0f32, 0.52, 1.9, -2.7] {
            let rot = rapier3d::math::Rotation::from_rotation_y(yaw);
            let off = Vector::new(-0.22, 0.0, 0.976).normalize() * 0.6;
            let c = contact(
                &Pose::from_parts(Vector::ZERO, rot),
                &up(0.55, 0.33),
                &Pose::from_parts(off, rot),
                &up(0.55, 0.35),
                0.04,
                true,
            )
            .unwrap();
            assert!(c.normal.dot(-off.normalize()) > 0.999_999, "{yaw}: {c:?}");
            assert!((c.dist + 0.08).abs() < 1e-5, "{yaw}: {c:?}");
        }
    }

    #[test]
    fn tilted_capsules_meet_at_their_segments_closest_points() {
        // Two capsules crossed at right angles, one over the other.
        let lying = Pose::from_parts(
            Vector::new(0.0, 0.5, 0.0),
            rapier3d::math::Rotation::from_rotation_z(std::f32::consts::FRAC_PI_2),
        );
        let standing = Pose::from_parts(
            Vector::new(0.0, 0.0, 0.0),
            rapier3d::math::Rotation::from_rotation_x(std::f32::consts::FRAC_PI_2),
        );
        let c = contact(&lying, &up(1.0, 0.3), &standing, &up(1.0, 0.3), 0.04, true).unwrap();
        assert!((c.normal - Vector::Y).length() < 1e-6, "{c:?}");
        assert!((c.dist + 0.1).abs() < 1e-5, "{c:?}");
    }

    #[test]
    fn the_results_hash_the_same_on_every_build() {
        // Determinism (C2): a seeded sweep of contacts and casts, hashed bit for bit. The hash is
        // the same in debug and release builds, with or without debug info.
        let mut seq = Seq(0x0022_d0d0);
        let mut h = blake3::Hasher::new();
        for _ in 0..2_000 {
            let a = seq.range(0.0, std::f32::consts::TAU);
            let horiz = seq.range(0.0, 0.8);
            let dy = if seq.next() < 0.5 {
                0.0
            } else {
                seq.range(-1.5, 1.5)
            };
            let at = Pose::from_translation(Vector::new(
                seq.range(-50.0, 50.0),
                seq.range(0.0, 5.0),
                seq.range(-50.0, 50.0),
            ));
            let pose2 = Pose::from_translation(
                at.translation + Vector::new(a.cos() * horiz, dy, a.sin() * horiz),
            );
            let (c1, c2) = (up(0.55, 0.33), up(0.55, 0.35));
            if let Some(c) = contact(&at, &c1, &pose2, &c2, 0.04, seq.next() < 0.5) {
                for v in [
                    c.dist, c.normal.x, c.normal.y, c.normal.z, c.point.x, c.point.y, c.point.z,
                ] {
                    h.update(&v.to_bits().to_le_bytes());
                }
            }
            let b = seq.range(0.0, std::f32::consts::TAU);
            let dir = Vector::new(b.cos(), 0.0, b.sin());
            if let Some(Some(hit)) = cast(&at, dir, &c1, &pose2, &c2, &opts(seq.next() < 0.5), true)
            {
                for v in [
                    hit.toi,
                    hit.normal.x,
                    hit.normal.y,
                    hit.normal.z,
                    hit.point.x,
                    hit.point.y,
                    hit.point.z,
                ] {
                    h.update(&v.to_bits().to_le_bytes());
                }
                h.update(&[u8::from(hit.penetrating)]);
            }
        }
        assert_eq!(
            h.finalize().to_hex().as_str(),
            "a1e573d58ed0bfe9a43b9b46cdcc3b4901182d0b9e0cc040debf17370987e7e8"
        );
    }

    #[test]
    #[ignore = "a benchmark"]
    fn bench_capsule_pair_contact() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        // 10,000 level pairs a sample: the segments, then parry's general path.
        use rapier3d::parry::query as pq;
        let pairs: Vec<Pose> = (0..10_000)
            .map(|i| {
                let a = i as f32 * 0.000_7;
                Pose::from_translation(Vector::new(a.cos(), 0.0, a.sin()) * 0.6)
            })
            .collect();
        let (c1, c2) = (up(0.55, 0.33), up(0.55, 0.35));
        euc_verify_harness::bench::measure("euc_physics::bench_capsule_pair_contact", || {
            pairs
                .iter()
                .filter_map(|p| contact(&Pose::IDENTITY, &c1, p, &c2, 0.04, true))
                .count()
        });
        euc_verify_harness::bench::measure("euc_physics::bench_capsule_pair_contact_parry", || {
            pairs
                .iter()
                .filter_map(|p| {
                    pq::contact(&Pose::IDENTITY, &c1, p, &c2, 0.04)
                        .ok()
                        .flatten()
                })
                .count()
        });
    }
}
