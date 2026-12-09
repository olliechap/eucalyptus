//! PHYS-25 PR B's unit tests of the mover (R79(6), R79(7) of
//! `reviews/phys25-prb-measurement-plan-review.md`): the prefix on random envelopes (R54(1)),
//! the reuse of one call's samples (R75(1)), the end pose's `f32` P apart from the line's `f64`
//! point (H12), no shape cast (T7) and no libm call (R48). K1 is in `precise`'s own tests.

use euc_math::{Quat, Vec3};
use rapier3d::math::Vector;

use super::grader::*;
use super::mover::{self, env_at, env_prefix, i1_screen, on_line, pose_at, Line, Sample, TAU};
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
                u: [0.0; 3],
                cert: false,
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
/// 1,088 m. With PHYS-35's reach cull and without it: the cull leaves a wall out of reach
/// unsampled in the first advance, so fewer samples are reused with it on.
#[test]
fn reused_samples_are_lower_bounds_along_a_later_advance() {
    #[cfg(feature = "test-faults")]
    for off in [false, true] {
        let was = crate::faults::set_reach_cull_off(off);
        let reused = reused_samples_checked();
        crate::faults::set_reach_cull_off(was);
        let least = if off { 100 } else { 50 };
        assert!(reused > least, "cull off {off}: reused {reused}");
    }
    #[cfg(not(feature = "test-faults"))]
    assert!(reused_samples_checked() > 50);
}

/// The samples reused, each line checked against the grader's reference.
fn reused_samples_checked() -> u64 {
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
    assert!(checked >= reused, "reused {reused}, checked {checked}");
    reused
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
/// R159's shortcut is judged with R168's gate off in both arms (mutant 46 on, 40 off), since 40
/// turns both off.
#[test]
fn the_proven_shortcut_changes_no_output() {
    no_output_change(46, 40);
}

/// The I1 screen with each line's own shift u·(P − E) changes no output against ρ(P)'s screen
/// (mutant 42), over the same paths and moves.
#[test]
fn the_per_line_screen_changes_no_output() {
    no_output_change(0, 42);
}

/// R168: every stop R168's pose-resolution gate takes, over the same paths and moves, is the
/// stop detection without it takes, or (γ) one at another t with the same pose; nothing else.
/// Each is classed on a copy of the part's state, with the hooks and counters restored.
#[test]
fn the_pose_gate_stops_where_placement_assigns_the_same_pose() {
    let once = |f: &Outputs<'_>| {
        let _ = f();
    };
    mover::GAMMA.with(|g| g.set(([0; 5], true, 0.0)));
    over_paths_and_moves(&once);
    let (k, _, most) = mover::GAMMA.with(std::cell::Cell::get);
    mover::GAMMA.with(|g| g.set(([0; 5], false, 0.0)));
    println!(
        "R168 gate stops: the same stop {}, (γ) the same pose at another t {}, anything else {:?}; greatest t without the gate {most:.3e}",
        k[0], k[1], &k[2..]
    );
    assert_eq!(k[2..], [0; 3], "a gate stop outside γ: {k:?}");
    assert!(k[1] > 100, "the gate took {k:?}");
}

/// Addendum 22 (a): the four R26 paths (of 100,000) where R168's gate stops at the start and
/// detection without it ends a proven prefix, class (ε). With a raised budget (64 queries in
/// place of K − 1), detection without the gate finds the trigger and places at s0 itself: the
/// gap along the move is convex, under the skin from the start, so no sample is above it.
#[test]
fn the_pose_gates_prefix_ends_place_at_the_start_with_a_raised_budget() {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
    for seed in [1_048_191, 1_308_359, 2_565_598, 2_589_506] {
        let (w, c, dir, mv, _) = super::rows::r26_prop_case(seed, &shape).expect("a case");
        let q = w.query();
        let ctx = ctx_of(&q, &shape, &settings);
        mover::GAMMA.with(|g| g.set(([0; 5], true, 0.0)));
        mover::EPSILON.with(|e| e.set([0; 2]));
        mover::begin_call();
        let a = ctx.advance(c, dir, mv, None);
        let (k, _, _) = mover::GAMMA.with(std::cell::Cell::get);
        let eps = mover::EPSILON.with(std::cell::Cell::get);
        mover::GAMMA.with(|g| g.set(([0; 5], false, 0.0)));
        assert_eq!(k[4], 1, "seed {seed}: one prefix end, {k:?}");
        assert_eq!(
            eps,
            [1, 0],
            "seed {seed}: placed at s0 with a raised budget"
        );
        assert_eq!(a.t, 0.0, "seed {seed}: the gate stops at the start");
    }
}

/// Mutant 45, R168's gate widened to a fixed 6e-5 in place of the pose condition, takes a stop
/// at t = 0 where detection without the gate assigns another pose.
#[test]
fn the_pose_gate_widened_to_a_fixed_width_is_caught() {
    let once = |f: &Outputs<'_>| {
        let _ = f();
    };
    mover::GAMMA.with(|g| g.set(([0; 5], true, 0.0)));
    mover::MUTANT.with(|c| c.set(45));
    over_paths_and_moves(&once);
    mover::MUTANT.with(|c| c.set(0));
    let (k, _, _) = mover::GAMMA.with(std::cell::Cell::get);
    mover::GAMMA.with(|g| g.set(([0; 5], false, 0.0)));
    println!("mutant 45's gate stops: {k:?}");
    assert!(
        k[2..].iter().sum::<u64>() > 0,
        "mutant 45 not caught: {k:?}"
    );
}

/// The outputs with mutant `on` and with mutant `arm` are bit for bit equal, and `arm` makes
/// more queries.
fn no_output_change(on: u8, arm: u8) {
    let saved = std::cell::Cell::new(0i64);
    let both = |f: &Outputs<'_>| {
        let _ = mover::take_counters();
        mover::MUTANT.with(|c| c.set(on));
        let first = f();
        let q_on = mover::take_counters().queries;
        mover::MUTANT.with(|c| c.set(arm));
        let off = f();
        mover::MUTANT.with(|c| c.set(0));
        let q_off = mover::take_counters().queries;
        saved.set(saved.get() + q_off as i64 - q_on as i64);
        assert_eq!(first, off);
    };
    over_paths_and_moves(&both);
    println!("mutant {arm}'s arm took {} more queries", saved.get());
    assert!(saved.get() > 1_000, "saved {} queries", saved.get());
}

/// One run's outputs as bits.
type Outputs<'a> = dyn Fn() -> Vec<u32> + 'a;

/// 20,000 of R26's property paths, one advance each, and the whole moves of an open field, a
/// wall, stairs, a box's top edge and standing capsules at 0, 1,000 and 1,088 m: `both` runs
/// each and gets its outputs as bits.
fn over_paths_and_moves(both: &dyn Fn(&Outputs<'_>)) {
    let settings = MoveSettings::default();
    let shape = CharacterShape::default();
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
    for off in [0.0, 1000.0, 1088.0] {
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
        // Standing capsules, as a crowd's other pawns.
        for (x, z) in [(1.0, 0.6), (1.6, -0.4), (-0.8, 1.2)] {
            bodies.push((
                wp(off + x, 0.9, off + z),
                Quat::IDENTITY,
                ShapeRef::capsule(0.5, 0.4),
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
}

/// R163(3)(i): ρ(n_p)'s screen accepts a line the per-line shift rejects, where the certified
/// bound at P is under the threshold. P at (1,000, 0.02, 1,000): ulp is 6.1e-5 on x and z but
/// 1.9e-9 on y, so ρ at a floor normal n_p is about 1.0e-6, while a line whose u is diagonal in
/// x–z moves by u·(P − E) = −ulp/√2 = −4.3e-5 when P is rounded half an ulp back on both axes.
#[test]
fn the_rho_screen_passes_a_line_the_shift_rejects() {
    let pose = Vector::new(1000.0, 0.02, 1000.0);
    let h = f64::from(mover::ulp(1000.0)) / 2.0;
    let pe = [-h, 0.0, -h];
    let dev = (2.0 * h * h).sqrt();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let u = [s, 0.0, s];
    let thr = 0.019_901_f32;
    let line = Line {
        t: 0.0,
        c: f64::from(thr) + 2e-6,
        m: 0.0,
        es: 0.0,
        u,
        cert: true,
    };
    let floor = Vector::new(0.0, 1.0, 0.0);
    let bound =
        line.at(0.0) + (u[0] * pe[0] + u[2] * pe[2]) - crate::local_frame::precise::SLOPE_PAD * dev;
    assert!(
        bound < f64::from(thr),
        "the bound at P {bound} is under thr"
    );
    let old = mover::screen_rho(&[], &[line], 0.0, floor, pose, thr);
    let new = i1_screen(&[], &[line], 0.0, pe, dev, floor, pose, thr);
    assert!(old, "ρ(n_p)'s screen accepts");
    assert!(!new, "the per-line screen rejects");
    // As a face line with the face's own normal: ρ at that normal holds here, and both reject.
    let n = Vector::new(s as f32, 0.0, s as f32);
    assert!(!mover::screen_rho(&[(line, n)], &[], 0.0, floor, pose, thr));
    assert!(!i1_screen(
        &[(line, n)],
        &[],
        0.0,
        pe,
        dev,
        floor,
        pose,
        thr
    ));
}

/// One random case of R163(3)(ii): a sample near a random move, its line, the move's pose P at a
/// random t and its exact point E, and a threshold near the bound at P. Returns (the bound at P
/// from the sample itself, the per-line screen's verdict (under the current mutant), ρ(n_p)'s).
fn screen_case(rng: &mut Lcg, k: u64) -> (f64, f32, bool, bool) {
    let off = [0.0f32, 1000.0, 1088.0][(k % 3) as usize];
    let xz_only = (k / 3) % 2 == 1;
    let sym = |rng: &mut Lcg, a: f64| (a * rng.sym()) as f32;
    let start = Vector::new(
        off + sym(rng, 2.0),
        if xz_only {
            sym(rng, 1.0)
        } else {
            off + sym(rng, 1.0)
        },
        off + sym(rng, 2.0),
    );
    let dir = loop {
        let v = Vector::new(sym(rng, 1.0), sym(rng, 1.0), sym(rng, 1.0));
        if v.length() > 0.1 {
            break v / v.length();
        }
    };
    let len = 1.5 * rng.next();
    let ts = (len * rng.next()) as f32;
    let cert = k % 5 != 4;
    // A values-only sample is as tight as its line gets on half its cases: taken on the move's
    // line, at the t it is screened at.
    let tight = !cert && rng.next() < 0.5;
    let t = if tight { ts } else { (len * rng.next()) as f32 };
    let e_s = on_line(start, dir, ts);
    let at = if tight {
        e_s
    } else {
        [0, 1, 2].map(|i| e_s[i] + 0.5 * rng.sym())
    };
    let u = if rng.next() < 0.5 {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        [
            if rng.next() < 0.5 { s } else { -s },
            0.0,
            if rng.next() < 0.5 { s } else { -s },
        ]
    } else {
        let v = [rng.sym(), rng.sym(), rng.sym()];
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-3);
        v.map(|x| x / n)
    };
    let lo = 0.02 + 0.01 * rng.sym();
    let sample = Sample {
        at,
        t: 0.0,
        d: lo as f32,
        lo: if cert { lo } else { f64::NAN },
        u,
        n: Vector::new(u[0] as f32, u[1] as f32, u[2] as f32),
        point: Vector::ZERO,
        w: [0.0; 3],
        w_err: f64::INFINITY,
    };
    let line = sample.line(start, dir);
    let pose = pose_at(start, dir, t);
    let e = on_line(start, dir, t);
    let pe = [0, 1, 2].map(|i| f64::from(pose[i]) - e[i]);
    let dev = (pe[0] * pe[0] + pe[1] * pe[1] + pe[2] * pe[2]).sqrt();
    let pa = [0, 1, 2].map(|i| f64::from(pose[i]) - at[i]);
    let dpa = (pa[0] * pa[0] + pa[1] * pa[1] + pa[2] * pa[2]).sqrt();
    let bound = if cert {
        lo + (u[0] * pa[0] + u[1] * pa[1] + u[2] * pa[2])
            - crate::local_frame::precise::SLOPE_PAD * dpa
    } else {
        f64::from(sample.d) - mover::VALUES_PAD - dpa
    };
    let thr = (line.at(f64::from(t)) + 1e-4 * rng.sym()) as f32;
    let n_p = if rng.next() < 0.5 {
        Vector::new(0.0, 1.0, 0.0)
    } else {
        sample.n
    };
    let x = f64::from(t);
    let new = i1_screen(&[], &[line], x, pe, dev, n_p, pose, thr);
    let old = mover::screen_rho(&[], &[line], x, n_p, pose, thr);
    (bound, thr, new, old)
}

/// The property over `n` cases under the current mutant: (accepts with the bound at P under
/// the threshold, ρ(n_p)'s such accepts, accepts).
fn screen_property(n: u64) -> (u64, u64, u64) {
    let mut rng = Lcg(163);
    let (mut bad, mut bad_old, mut acc) = (0, 0, 0);
    for k in 0..n {
        let (bound, thr, new, old) = screen_case(&mut rng, k);
        acc += u64::from(new);
        bad += u64::from(new && bound < f64::from(thr));
        bad_old += u64::from(old && bound < f64::from(thr));
    }
    (bad, bad_old, acc)
}

/// R163(3)(ii): over 100,000 random lines, moves and thresholds, at 0, 1,000 and 1,088 m on all
/// axes and on x and z only, the per-line screen never accepts where the bound at P is under
/// the threshold. ρ(n_p)'s screen does, which shows the property has power.
#[test]
fn the_per_line_screen_never_accepts_under_the_bound() {
    let (bad, bad_old, acc) = screen_property(100_000);
    println!("R163(3)(ii): 100000 cases, {acc} accepted, {bad} under the bound; ρ(n_p)'s screen accepts {bad_old} under it");
    assert_eq!(bad, 0);
    assert!(acc > 10_000, "{acc} accepted");
    assert!(bad_old > 0, "ρ(n_p)'s screen is caught too");
}

/// R163(3)(iii): the screen's four mutants are each caught by the property: the shift dropped
/// (3), ρ(n_p) restored (42), the shift's sign flipped (43), and a values-only line given
/// u·(P − E) instead of |P − E| (44).
#[test]
fn the_screens_mutants_are_caught() {
    for m in [3, 42, 43, 44] {
        mover::MUTANT.with(|c| c.set(m));
        let (bad, _, _) = screen_property(100_000);
        mover::MUTANT.with(|c| c.set(0));
        println!("mutant {m}: {bad} accepts under the bound");
        assert!(bad > 0, "mutant {m} is not caught");
    }
}
