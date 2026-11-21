//! PHYS-25 PR B's unit tests of the mover (R79(6), R79(7) of
//! `reviews/phys25-prb-measurement-plan-review.md`): the prefix on random envelopes (R54(1)),
//! the reuse of one call's samples (R75(1)), the end pose's `f32` P apart from the line's `f64`
//! point (H12), no shape cast (T7) and no libm call (R48). K1 is in `precise`'s own tests.

use euc_math::{Quat, Vec3};
use rapier3d::math::Vector;

use super::grader::*;
use super::mover::{self, env_at, env_prefix, Line, TAU};
use super::rows::{run_ticks, unsound_lines, Lcg};
use super::{CharacterShape, MoveSettings};
use crate::ShapeRef;

/// The envelope's first point under `thr` on `[a, b]`, exactly: between consecutive points of
/// every kink, every pairwise crossing of the lines' branches and every branch's crossing of
/// `thr`, the envelope is one line, so its sign against `thr` is its midpoint's.
fn first_under(ls: &[Line], a: f64, b: f64, thr: f64) -> Option<f64> {
    // Each line as its two branches c + (m ± es)(x − t): (slope, value at 0).
    let branches: Vec<(f64, f64)> = ls
        .iter()
        .flat_map(|l| [l.m + l.es, l.m - l.es].map(|k| (k, l.c - k * l.t)))
        .collect();
    let mut xs = vec![a, b];
    xs.extend(ls.iter().map(|l| l.t));
    for (i, p) in branches.iter().enumerate() {
        if p.0 != 0.0 {
            xs.push((thr - p.1) / p.0);
        }
        for q in &branches[i + 1..] {
            if p.0 != q.0 {
                xs.push((q.1 - p.1) / (p.0 - q.0));
            }
        }
    }
    xs.retain(|x| x.is_finite() && *x >= a && *x <= b);
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    if env_at(ls, a) < thr {
        return Some(a);
    }
    xs.windows(2)
        .find(|w| env_at(ls, 0.5 * (w[0] + w[1])) < thr)
        .map(|w| w[0])
}

/// R54(1): on random envelopes of 2 to 6 lines with kinks and random thresholds, the envelope is
/// at or above the threshold at 10⁴ points of [a, prefix], and the prefix is within 1e-12 of the
/// exact first crossing (or is `b` when there is none).
#[test]
fn the_prefix_of_random_envelopes_is_proven_and_exact() {
    let mut rng = Lcg(54);
    let (a, b) = (0.0, 1.0);
    let mut crossed = 0;
    for case in 0..2_000 {
        let n = 2 + (rng.next() * 5.0) as usize;
        let ls: Vec<Line> = (0..n)
            .map(|_| Line {
                t: rng.next(),
                c: 1.5 * rng.next() - 0.5,
                m: 2.0 * rng.sym(),
                es: if rng.next() < 0.3 {
                    0.0
                } else {
                    0.5 * rng.next()
                },
            })
            .collect();
        let thr = 1.5 * rng.next() - 0.5;
        let p = env_prefix(&ls, a, b, thr);
        assert!((a..=b).contains(&p), "case {case}: prefix {p}");
        if env_at(&ls, a) < thr {
            // Under the threshold at `a`: nothing is proven.
            assert_eq!(p, a, "case {case}");
            continue;
        }
        for k in 0..=10_000 {
            let x = a + (p - a) * f64::from(k) / 10_000.0;
            let v = env_at(&ls, x);
            assert!(
                v >= thr - 1e-12,
                "case {case}: {v} under {thr} at {x}, prefix {p}: {ls:?}"
            );
        }
        match first_under(&ls, a, b, thr) {
            Some(x) => {
                crossed += 1;
                assert!(
                    (p - x).abs() <= 1e-12,
                    "case {case}: prefix {p}, exact {x}, thr {thr}: {ls:?}"
                );
            }
            None => assert_eq!(p, b, "case {case}: {ls:?}"),
        }
    }
    // Both outcomes are exercised.
    assert!(crossed > 200 && crossed < 1_800, "{crossed}");
}

/// R75(1): within one call, a later advance reuses every earlier sample of the same part as a
/// line along its own direction. Every reused line is at or under the part's exact gap (the
/// grader's f64 reference) along that advance, on a cuboid, a hull and a trimesh wall at 0 and
/// 1,088 m.
#[test]
fn reused_samples_are_lower_bounds_along_a_later_advance() {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r) = (f64::from(shape.half_height), f64::from(shape.radius));
    let mut rng = Lcg(75);
    let (mut reused, mut checked) = (0u64, 0u64);
    for kind in ["cuboid", "hull", "trimesh"] {
        for off in [0.0, 1088.0] {
            let w = world_of(&wall_bodies(kind, off));
            let q = w.query();
            let ctx = ctx_of(&q, &shape, &settings);
            for _ in 0..40 {
                let gap = 0.03 + 0.2 * rng.next();
                let feet = wp(
                    off - f64::from(shape.radius) - gap,
                    0.3,
                    off + 0.4 * rng.sym(),
                );
                let c = q.local(feet) + Vector::Y * shape.center_height();
                let a = 0.3 + 1.2 * rng.next();
                let d1 = Vector::new(a.cos() as f32, 0.0, a.sin() as f32);
                let b = rng.sym() * 1.4;
                let d2 = Vector::new(b.cos() as f32, 0.02 * rng.sym() as f32, b.sin() as f32)
                    .normalize();
                let _ = mover::take_counters();
                mover::begin_call();
                let first = ctx.advance(c, d1, 0.05, None);
                mover::LINE_LOG.with(|l| *l.borrow_mut() = Some(Vec::new()));
                let _ = ctx.advance(first.pose, d2, 0.3, None);
                let recs = mover::LINE_LOG
                    .with(|l| l.borrow_mut().take())
                    .unwrap_or_default();
                reused += mover::take_counters().reused_lines;
                let (n, bad, worst) = unsound_lines(&q, &recs, hh, r);
                checked += n;
                assert_eq!(
                    bad, 0,
                    "{kind} at {off}: {bad} of {n} lines over the gap by {worst:e}"
                );
            }
        }
    }
    assert!(
        reused > 100 && checked >= reused,
        "reused {reused}, checked {checked}"
    );
}

/// H12: the end pose's query at the `f32` P differs from the line's `f64` point E. A stop on a
/// wall 1,088 m out, where the pose's resolution is about 1.2e-4 m: P ≠ E, and the exact gap at
/// P is still at or above `skin − τ − ρ(P)`, the rounding from E to P accounted for.
#[test]
fn the_end_pose_rounded_to_f32_keeps_the_level() {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let (hh, r, skin) = (
        f64::from(shape.half_height),
        f64::from(shape.radius),
        f64::from(shape.skin),
    );
    let off = 1088.0;
    let w = world_of(&wall_bodies("cuboid", off));
    let q = w.query();
    let ctx = ctx_of(&q, &shape, &settings);
    let parts = all_parts(&q, pd(q.local(wp(off, 0.0, off))), 4.0);
    let mut differed = 0;
    for k in 0..24 {
        let feet = wp(
            off - f64::from(shape.radius) - 0.1 - 0.003 * f64::from(k),
            0.3,
            off,
        );
        let c = q.local(feet) + Vector::Y * shape.center_height();
        let th = (5.0 + 2.0 * k as f32).to_radians();
        let dir = Vector::new(th.cos(), 0.0, th.sin());
        mover::begin_call();
        let adv = ctx.advance(c, dir, 0.5, None);
        assert!(adv.stop.is_some(), "k {k}: no stop");
        let e = add(pd(c), mul(pd(dir), f64::from(adv.t)));
        let p = pd(adv.pose);
        differed += usize::from(e != p);
        let (g, n) = parts
            .iter()
            .map(|s| s.gap(p, hh, r))
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .expect("a part");
        let rho: f64 = (0..3)
            .map(|i| n[i].abs() * f64::from(mover::ulp(adv.pose[i])))
            .sum::<f64>()
            + 1e-6;
        assert!(
            g >= skin - f64::from(TAU) - rho,
            "k {k}: gap at P {g:e}, E {e:?}, P {p:?}"
        );
    }
    assert!(differed > 12, "P equals E in {} of 24", 24 - differed);
}

/// T7: the controller makes no shape cast with the mover on, over walls, a step, a ramp and a
/// floor, and the mover makes the queries.
#[test]
fn the_controller_makes_no_shape_cast() {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let bodies = vec![
        (
            wp(0.0, -0.5, 0.0),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
        ),
        (
            wp(3.0, 1.0, 0.0),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(0.5, 1.0, 4.0)),
        ),
        (
            wp(0.0, 0.1, 2.0),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(1.0, 0.1, 0.5)),
        ),
        (
            wp(-3.0, 0.0, 0.0),
            Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), 0.4),
            ShapeRef::cuboid(Vec3::new(1.5, 0.2, 1.5)),
        ),
    ];
    let w = world_of(&bodies);
    let q = w.query();
    let step = |i: usize| {
        let a = i as f32 * 0.02;
        Vector::new(a.cos(), -0.2, a.sin()) * (4.0 / 60.0)
    };
    let (res, acc, casts) = run_ticks(&q, &shape, &settings, wp(0.0, 0.0, 0.0), step, 600);
    assert_eq!(casts, 0, "{} casts", casts);
    assert!(acc.queries > 600, "{} queries", acc.queries);
    assert!(res.iter().all(|m| m.position.0.x.is_finite()
        && m.position.0.y.is_finite()
        && m.position.0.z.is_finite()));
}

/// R48: no libm call in the mover, so it is deterministic across platforms (PHYS-32 H3). Square
/// roots are exact IEEE operations, and `powi(2)` is a multiply; both are allowed.
#[test]
fn the_mover_calls_no_libm_function() {
    let src = include_str!("mover.rs");
    let code = src
        .split("#[cfg(test)]\nmod tests")
        .next()
        .expect("the mover's code");
    for f in [
        ".sin(",
        ".cos(",
        ".tan(",
        ".asin(",
        ".acos(",
        ".atan(",
        ".atan2(",
        ".sin_cos(",
        ".exp(",
        ".exp2(",
        ".exp_m1(",
        ".ln(",
        ".log(",
        ".log2(",
        ".log10(",
        ".ln_1p(",
        ".powf(",
        ".hypot(",
        ".cbrt(",
        ".sinh(",
        ".cosh(",
        ".tanh(",
        "libm",
    ] {
        assert!(!code.contains(f), "the mover calls {f}");
    }
}

/// R75(1)'s mutation: the cache kept across calls (mutant 32) lets a crouched call's samples
/// seed a standing call's lines over a floor, and the grader catches it; with the cache dropped
/// at each call, every line is sound.
#[test]
fn reuse_across_calls_and_a_shape_change_is_caught() {
    let settings = MoveSettings::default();
    let standing = CharacterShape::default();
    let crouched = CharacterShape {
        half_height: standing.half_height * 0.5,
        ..standing
    };
    let (hh, r) = (f64::from(standing.half_height), f64::from(standing.radius));
    let w = world_of(&[(
        wp(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        ShapeRef::cuboid(Vec3::new(10.0, 0.5, 10.0)),
    )]);
    let q = w.query();
    let bad_under = |m: u8| {
        mover::MUTANT.with(|c| c.set(m));
        let mut bad = 0;
        for k in 0..16 {
            let a = k as f32 * 0.4;
            let dir = Vector::new(a.cos(), -0.4, a.sin()).normalize();
            // The standing capsule 3 cm over its skin above the floor; the crouched one first,
            // lowered by the half heights' difference so that its bottom is where the standing
            // one's is. Its sample, translated to the standing centre, claims that much more gap.
            let c = q.local(wp(0.0, 0.03, 0.0)) + Vector::Y * standing.center_height();
            let low = c - Vector::Y * (standing.half_height - crouched.half_height);
            mover::begin_call();
            let _ = ctx_of(&q, &crouched, &settings).advance(low, dir, 0.1, None);
            mover::begin_call();
            mover::LINE_LOG.with(|l| *l.borrow_mut() = Some(Vec::new()));
            let _ = ctx_of(&q, &standing, &settings).advance(c, dir, 0.1, None);
            let recs = mover::LINE_LOG
                .with(|l| l.borrow_mut().take())
                .unwrap_or_default();
            bad += unsound_lines(&q, &recs, hh, r).1;
        }
        mover::MUTANT.with(|c| c.set(0));
        bad
    };
    assert_eq!(bad_under(0), 0);
    assert!(bad_under(32) > 0, "mutant 32 not caught");
}

/// Review addendum 19: detection's shortcut at the skin stops at t = 0 only when an upper bound
/// proves the path reaches the level, and then its outputs are bit for bit the ones without it
/// (mutant 40 turns it off). Over 20,000 of R26's property paths and the whole moves of an open
/// field, a wall, stairs and a box's top edge, at 0 and 1,088 m: every advance's t, pose and stop,
/// and every move's position, are equal; the shortcut saves queries.
#[test]
fn the_proven_shortcut_changes_no_output() {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    let saved = std::cell::Cell::new(0i64);
    let both = |f: &dyn Fn() -> Vec<u32>| {
        let _ = mover::take_counters();
        let on = f();
        let q_on = mover::take_counters().queries;
        mover::MUTANT.with(|c| c.set(40));
        let off = f();
        mover::MUTANT.with(|c| c.set(0));
        let q_off = mover::take_counters().queries;
        saved.set(saved.get() + q_off as i64 - q_on as i64);
        assert_eq!(on, off);
    };
    let (mut seed, mut done) = (0u64, 0u32);
    while done < 20_000 {
        seed += 1;
        let Some((w, c, dir, mv, _)) = super::rows::r26_prop_case(seed, &shape) else {
            continue;
        };
        done += 1;
        let q = w.query();
        let ctx = ctx_of(&q, &shape, &settings);
        both(&|| {
            mover::begin_call();
            let a = ctx.advance(c, dir, mv, None);
            let mut v = vec![a.t.to_bits(), u32::from(a.stop.is_some())];
            v.extend([a.pose.x, a.pose.y, a.pose.z].map(f32::to_bits));
            if let Some(s) = a.stop {
                v.push(s.t.to_bits());
            }
            v
        });
    }
    for off in [0.0, 1088.0] {
        let mut bodies = vec![(
            wp(off, -0.5, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
        )];
        bodies.push((
            wp(off + 4.0, 2.0, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(0.5, 2.0, 10.0)),
        ));
        for i in 0..6 {
            let h = 0.15 * f64::from(i + 1);
            bodies.push((
                wp(off - 6.0 - 0.5 * f64::from(i), h, off),
                Quat::IDENTITY,
                ShapeRef::cuboid(Vec3::new(0.25, h as f32, 3.0)),
            ));
        }
        let w = world_of(&bodies);
        let q = w.query();
        for (from, step) in [
            ((off, off), Vector::new(0.05, -0.05, 0.02)),
            ((off + 2.0, off - 3.0), Vector::new(0.06, -0.03, 0.03)),
            ((off - 3.0, off), Vector::new(-0.06, -0.06, 0.0)),
            ((off + 1.0, off + 1.0), Vector::new(-0.04, 0.0, -0.05)),
        ] {
            both(&|| {
                let (res, _, _) = run_ticks(
                    &q,
                    &shape,
                    &settings,
                    wp(from.0, f64::from(shape.skin), from.1),
                    |i| {
                        if (i / 100) % 2 == 0 {
                            step
                        } else {
                            -step + Vector::Y * (2.0 * step.y)
                        }
                    },
                    400,
                );
                res.iter()
                    .flat_map(|m| [m.position.0.x, m.position.0.y, m.position.0.z])
                    .flat_map(|x| [x.to_bits() as u32, (x.to_bits() >> 32) as u32])
                    .collect()
            });
        }
    }
    assert!(
        saved.get() > 1_000,
        "the shortcut saved {} queries",
        saved.get()
    );
}
