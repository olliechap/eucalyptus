//! `Quat::slerp` (MATH-11): its contract, and bit-for-bit agreement with the copies it replaced.
//! `Quat::from_axis_angle` on `det` (MATH-14): the `det` formula in both modes, the old bits
//! outside strict mode, and pinned strict-mode bits.

use crate::{det, Quat, Rng, StreamId, Vec3};

/// The slerp physics' `rewind.rs` kept before MATH-11, verbatim; netcode's `interp.rs` had the
/// same function on `Quat`. Physics' rewind and tick interpolation and netcode's snapshot
/// interpolation now call `Quat::slerp`, so it must give these bits for every input.
fn old_copy(a: [f32; 4], b: [f32; 4], f: f32) -> [f32; 4] {
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let mut b = b;
    if dot < 0.0 {
        b = [-b[0], -b[1], -b[2], -b[3]];
        dot = -dot;
    }
    let (wa, wb) = if dot > 0.9995 {
        (1.0 - f, f)
    } else {
        let sin = (1.0 - dot * dot).max(0.0).sqrt();
        let theta = det::atan2(sin, dot);
        (det::sin((1.0 - f) * theta) / sin, det::sin(f * theta) / sin)
    };
    let q = [
        a[0] * wa + b[0] * wb,
        a[1] * wa + b[1] * wb,
        a[2] * wa + b[2] * wb,
        a[3] * wa + b[3] * wb,
    ];
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 0.0 {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    } else {
        a
    }
}

fn arr(q: Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

fn quat(v: [f32; 4]) -> Quat {
    Quat {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn neg(q: Quat) -> Quat {
    quat(arr(q).map(|c| -c))
}

/// A unit rotation about a random axis by up to `max_angle` radians, at a random sign.
fn random_rotation(rng: &mut Rng, max_angle: f32) -> Quat {
    let axis = Vec3::new(
        rng.f32() * 2.0 - 1.0,
        rng.f32() * 2.0 - 1.0,
        rng.f32() * 2.0 - 1.0,
    );
    let axis = if axis.length() < 1e-3 { Vec3::Y } else { axis };
    let q = Quat::from_axis_angle(axis, (rng.f32() * 2.0 - 1.0) * max_angle);
    if rng.f32() < 0.5 {
        neg(q)
    } else {
        q
    }
}

/// `count` pairs: `b` is `a` turned by up to `max_turn` radians.
fn pairs(seed: u64, count: usize, max_turn: f32) -> Vec<(Quat, Quat)> {
    let mut rng = Rng::stream(seed, StreamId::from_name("math.slerp.test"));
    (0..count)
        .map(|_| {
            let a = random_rotation(&mut rng, std::f32::consts::PI);
            let turn = random_rotation(&mut rng, max_turn);
            let b = quat(arr(compose(turn, a)));
            (a, b)
        })
        .collect()
}

/// Rotation `a` then rotation `b`: the Hamilton product `b * a`.
fn compose(b: Quat, a: Quat) -> Quat {
    Quat {
        x: b.w * a.x + b.x * a.w + b.y * a.z - b.z * a.y,
        y: b.w * a.y - b.x * a.z + b.y * a.w + b.z * a.x,
        z: b.w * a.z + b.x * a.y - b.y * a.x + b.z * a.w,
        w: b.w * a.w - b.x * a.x - b.y * a.y - b.z * a.z,
    }
}

fn ulps(a: f32, b: f32) -> u32 {
    if a == b {
        return 0;
    }
    let key = |v: f32| {
        let i = v.to_bits() as i32;
        if i < 0 {
            i32::MIN.wrapping_sub(i)
        } else {
            i
        }
    };
    key(a).abs_diff(key(b))
}

fn angle_between(a: Quat, b: Quat) -> f32 {
    2.0 * a.dot(b).abs().min(1.0).acos()
}

fn with_both_modes(mut f: impl FnMut(bool)) {
    let _guard = det::STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let was = det::is_strict();
    for strict in [false, true] {
        det::set_strict(strict);
        f(strict);
    }
    det::set_strict(was);
}

#[test]
fn slerp_matches_the_old_copies_bit_for_bit() {
    let ts: Vec<f32> = (0..=24).map(|i| i as f32 / 16.0 - 0.25).collect();
    with_both_modes(|strict| {
        let mut checked = 0u32;
        let mut trig = 0u32;
        for (seed, max_turn) in [(1, 0.02), (2, 0.5), (3, 2.0), (4, std::f32::consts::PI)] {
            for (a, b) in pairs(seed, 256, max_turn) {
                for &t in &ts {
                    let got = arr(a.slerp(b, t));
                    let want = old_copy(arr(a), arr(b), t);
                    assert_eq!(
                        got.map(f32::to_bits),
                        want.map(f32::to_bits),
                        "strict {strict}, a {a:?}, b {b:?}, t {t}"
                    );
                    checked += 1;
                }
                trig += u32::from(a.dot(b).abs() <= 0.9995);
            }
        }
        assert!(checked > 20_000);
        assert!(trig > 500, "too few pairs took the sine path: {trig}");
    });
    // Degenerate inputs: equal, opposite, zero and non-finite.
    let q = Quat::from_axis_angle(Vec3::new(0.3, -1.0, 0.2), 1.1);
    let nan = quat([f32::NAN, 0.0, 0.0, 1.0]);
    let zero = quat([0.0; 4]);
    for (a, b) in [
        (q, q),
        (q, neg(q)),
        (zero, zero),
        (q, zero),
        (nan, q),
        (q, nan),
    ] {
        for t in [0.0, 0.5, 1.0] {
            let got = arr(a.slerp(b, t));
            let want = old_copy(arr(a), arr(b), t);
            assert_eq!(
                got.map(f32::to_bits),
                want.map(f32::to_bits),
                "{a:?} {b:?} {t}"
            );
        }
    }
}

#[test]
fn slerp_endpoints() {
    with_both_modes(|strict| {
        for (a, b) in pairs(11, 512, std::f32::consts::PI) {
            let b_near = if a.dot(b) < 0.0 { neg(b) } else { b };
            for (got, want) in [(a.slerp(b, 0.0), a), (a.slerp(b, 1.0), b_near)] {
                for (g, w) in arr(got).into_iter().zip(arr(want)) {
                    assert!(
                        ulps(g, w) <= 2 || (g - w).abs() <= 2.0 * f32::EPSILON,
                        "strict {strict}: {got:?} against {want:?}"
                    );
                }
            }
        }
    });
}

#[test]
fn slerp_takes_the_short_arc() {
    with_both_modes(|_| {
        for (a, b) in pairs(21, 256, std::f32::consts::PI) {
            let full = angle_between(a, b);
            for t in [0.25, 0.5, 0.75] {
                let q = a.slerp(b, t);
                let flipped = a.slerp(neg(b), t);
                assert_eq!(arr(q).map(f32::to_bits), arr(flipped).map(f32::to_bits));
                assert!(
                    (angle_between(a, q) - t * full).abs() < 2e-3,
                    "{a:?} {b:?} at {t}: {} of {full}",
                    angle_between(a, q)
                );
                assert!(angle_between(a, q) <= std::f32::consts::PI * t + 1e-3);
            }
        }
    });
}

#[test]
fn slerp_small_angle() {
    with_both_modes(|_| {
        let a = Quat::from_axis_angle(Vec3::new(1.0, 2.0, -0.5), 0.8);
        for turn in [1e-6_f32, 1e-4, 0.03, 0.05] {
            let b = compose(Quat::from_axis_angle(Vec3::Z, turn), a);
            for i in 0..=8 {
                let t = i as f32 / 8.0;
                let q = a.slerp(b, t);
                assert!(q.is_normalized(), "{turn} {t}: {q:?}");
                assert!(angle_between(a, q) <= turn + 1e-3);
                assert!(angle_between(q, b) <= turn + 1e-3);
            }
        }
    });
}

#[test]
fn slerp_is_unit_and_monotonic() {
    with_both_modes(|_| {
        for (a, b) in pairs(31, 128, 3.0) {
            let mut last = -1.0;
            for i in 0..=32 {
                let q = a.slerp(b, i as f32 / 32.0);
                assert!(q.is_normalized(), "{q:?}");
                let from_a = angle_between(a, q);
                assert!(from_a + 1e-3 >= last, "went back: {from_a} after {last}");
                last = from_a;
            }
        }
    });
}

/// `Quat::from_axis_angle` as it was before MATH-14, verbatim: the platform's `sin` and `cos`.
/// Outside strict mode the `det` route must give these bits for every input.
fn old_from_axis_angle(axis: Vec3, radians: f32) -> Quat {
    let axis = axis.normalize_or_zero();
    let half = radians * 0.5;
    let s = half.sin();
    Quat {
        x: axis.x * s,
        y: axis.y * s,
        z: axis.z * s,
        w: half.cos(),
    }
}

/// The `det` formula, written out: what `from_axis_angle` must equal in both modes.
fn det_from_axis_angle(axis: Vec3, radians: f32) -> Quat {
    let axis = axis.normalize_or_zero();
    let half = radians * 0.5;
    let s = det::sin(half);
    Quat {
        x: axis.x * s,
        y: axis.y * s,
        z: axis.z * s,
        w: det::cos(half),
    }
}

/// Seeded axes (unnormalised, tiny, huge, zero and the unit axes) and angles (small, up to
/// ±64π, multiples of π/2, signed zeros and non-finite values), every axis with every angle.
fn axis_angle_cases() -> Vec<(Vec3, f32)> {
    let mut rng = Rng::stream(14, StreamId::from_name("math.axis_angle.test"));
    let mut axes = vec![
        Vec3::ZERO,
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::UP,
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(1e-20, 0.0, 0.0),
        Vec3::new(3e18, -2e18, 1e18),
    ];
    for _ in 0..56 {
        let scale = [1e-3, 1.0, 50.0][rng.range_u32(0..3) as usize];
        axes.push(Vec3::new(
            (rng.f32() * 2.0 - 1.0) * scale,
            (rng.f32() * 2.0 - 1.0) * scale,
            (rng.f32() * 2.0 - 1.0) * scale,
        ));
    }
    let mut angles = vec![
        0.0,
        -0.0,
        1e-7,
        -1e-7,
        std::f32::consts::FRAC_PI_2,
        std::f32::consts::PI,
        -std::f32::consts::PI,
        std::f32::consts::TAU,
        3.0 * std::f32::consts::FRAC_PI_2,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for _ in 0..244 {
        let reach =
            [0.01, std::f32::consts::PI, 64.0 * std::f32::consts::PI][rng.range_u32(0..3) as usize];
        angles.push((rng.f32() * 2.0 - 1.0) * reach);
    }
    let mut cases = Vec::with_capacity(axes.len() * angles.len());
    for &axis in &axes {
        for &angle in &angles {
            cases.push((axis, angle));
        }
    }
    cases
}

#[test]
fn from_axis_angle_is_the_det_formula_bit_for_bit() {
    let cases = axis_angle_cases();
    assert_eq!(cases.len(), 64 * 256);
    with_both_modes(|strict| {
        for &(axis, angle) in &cases {
            let got = arr(Quat::from_axis_angle(axis, angle)).map(f32::to_bits);
            let want = arr(det_from_axis_angle(axis, angle)).map(f32::to_bits);
            assert_eq!(got, want, "{axis:?} {angle} strict={strict}");
        }
    });
}

#[test]
fn from_axis_angle_keeps_its_old_bits_outside_strict_mode() {
    let _guard = det::STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let was = det::is_strict();
    det::set_strict(false);
    for (axis, angle) in axis_angle_cases() {
        let got = arr(Quat::from_axis_angle(axis, angle)).map(f32::to_bits);
        let want = arr(old_from_axis_angle(axis, angle)).map(f32::to_bits);
        assert_eq!(got, want, "{axis:?} {angle}");
    }
    det::set_strict(was);
}

/// In strict mode the bits come from `det::soft` alone, so they are pinned: the same hash on
/// every platform. A change here moves every strict-mode rotation built from an angle.
#[test]
fn from_axis_angle_strict_bits_are_pinned() {
    let _guard = det::STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let was = det::is_strict();
    det::set_strict(true);
    // FNV-1a over every component's bits, case by case.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for (axis, angle) in axis_angle_cases() {
        let q = Quat::from_axis_angle(axis, angle);
        for c in arr(q) {
            // A generated NaN's sign differs between x86 and ARM; only NaN-ness is pinned.
            let c = if c.is_nan() { f32::NAN } else { c };
            for b in c.to_bits().to_le_bytes() {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    det::set_strict(was);
    assert_eq!(
        hash, 0xffb5930e87dc681f,
        "strict from_axis_angle hash {hash:#018x}"
    );
}

/// `slerp_strict` is `slerp` in strict mode bit for bit, whatever mode the process is in
/// (APIPE-48).
#[test]
fn slerp_strict_is_slerp_in_strict_mode() {
    let ts: Vec<f32> = (0..=16).map(|i| i as f32 / 16.0).collect();
    // The inputs are made once: `pairs` builds them with `det::sin`, which follows the mode.
    let inputs: Vec<(Quat, Quat)> = [(5, 0.5), (6, 2.0), (7, std::f32::consts::PI)]
        .into_iter()
        .flat_map(|(seed, max_turn)| pairs(seed, 128, max_turn))
        .collect();
    let mut runs: Vec<Vec<[u32; 4]>> = Vec::new();
    with_both_modes(|strict| {
        let mut bits = Vec::new();
        for &(a, b) in &inputs {
            for &t in &ts {
                let got = arr(a.slerp_strict(b, t)).map(f32::to_bits);
                if strict {
                    assert_eq!(got, arr(a.slerp(b, t)).map(f32::to_bits), "{a:?} {b:?} {t}");
                }
                bits.push(got);
            }
        }
        runs.push(bits);
    });
    // The same bits in both modes.
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0], runs[1]);
}

#[test]
fn from_basis_gives_back_the_rotation_its_axes_came_from() {
    // Half turns about each axis reach the branches where `w` is near 0.
    let axes = [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::new(1.0, 2.0, -0.5),
        Vec3::new(-0.3, 0.2, 1.0),
    ];
    for axis in axes {
        for turn in [0.0, 0.4, 1.9, std::f32::consts::PI, 4.0, 6.0] {
            let want = Quat::from_axis_angle(axis, turn);
            let got = Quat::from_basis(
                want.rotate(Vec3::X),
                want.rotate(Vec3::Y),
                want.rotate(Vec3::Z),
            );
            assert!(got.is_normalized());
            assert!(got.dot(want).abs() > 1.0 - 1e-5, "{axis:?} {turn}");
        }
    }
    assert_eq!(Quat::from_basis(Vec3::X, Vec3::Y, Vec3::Z), Quat::IDENTITY);
}
