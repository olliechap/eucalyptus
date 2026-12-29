//! MATH-15: the quaternion product, Euler angles and transform composition. The product and
//! composition against the copies they replaced, bit for bit; `from_euler` against the `det`
//! formula in both modes and against the old script copy outside strict mode; `to_euler` round
//! trips; strict-mode bits pinned by hashes.

use crate::{det, EulerOrder, Quat, Rng, StreamId, Transform, Vec3};
use std::f32::consts::{FRAC_PI_2, PI};

/// The Hamilton product as `euc_script`'s `rotation::mul` (SCRIPT-20) had it, verbatim; the
/// copies in world, VFX, gameplay, the camera, animation, the client and `euc_iso` are the same
/// four expressions (some list `w` first, which does not change a bit).
fn old_mul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

/// `euc_script`'s `rotation::normalize` (SCRIPT-20), verbatim.
fn old_normalize(q: Quat) -> Quat {
    let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if len > 0.0 && len.is_finite() {
        Quat {
            x: q.x / len,
            y: q.y / len,
            z: q.z / len,
            w: q.w / len,
        }
    } else {
        Quat::IDENTITY
    }
}

/// `euc_script`'s `rotation::transform_mul` (SCRIPT-20), verbatim but for `old_mul`.
fn old_transform_mul(parent: &Transform, child: &Transform) -> Transform {
    Transform {
        translation: parent.transform_point(child.translation),
        rotation: old_mul(parent.rotation, child.rotation),
        scale: Vec3::new(
            parent.scale.x * child.scale.x,
            parent.scale.y * child.scale.y,
            parent.scale.z * child.scale.z,
        ),
    }
}

/// One Euler factor written out on `det`: `(axis * det::sin(a/2), det::cos(a/2))`.
fn det_factor(axis: usize, angle: f32) -> Quat {
    let half = angle * 0.5;
    let s = det::sin(half);
    let mut v = [0.0f32 * s; 3];
    for (n, c) in v.iter_mut().enumerate() {
        *c = if n == axis { s } else { 0.0 * s };
    }
    Quat {
        x: v[0],
        y: v[1],
        z: v[2],
        w: det::cos(half),
    }
}

/// `euc_script`'s `from_euler_degrees` (SCRIPT-20) for finite input, verbatim but in radians
/// and with the factor on the platform's own `sin` and `cos`, as `from_axis_angle` was before
/// MATH-14: what a caller outside strict mode got before.
fn old_from_euler_yxz(yaw: f32, pitch: f32, roll: f32) -> Quat {
    let f = |axis: Vec3, radians: f32| {
        let axis = axis.normalize_or_zero();
        let half = radians * 0.5;
        let s = half.sin();
        Quat {
            x: axis.x * s,
            y: axis.y * s,
            z: axis.z * s,
            w: half.cos(),
        }
    };
    old_mul(
        old_mul(
            f(Vec3::new(0.0, 1.0, 0.0), yaw),
            f(Vec3::new(1.0, 0.0, 0.0), pitch),
        ),
        f(Vec3::new(0.0, 0.0, 1.0), roll),
    )
}

fn arr(q: Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

fn bits(q: Quat) -> [u32; 4] {
    arr(q).map(f32::to_bits)
}

fn with_strict(strict: bool, f: impl FnOnce()) {
    let _guard = det::STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let was = det::is_strict();
    det::set_strict(strict);
    f();
    det::set_strict(was);
}

fn rng(stream: u64) -> Rng {
    Rng::stream(0x004d_4154_482d_3135, StreamId(stream))
}

fn signed(rng: &mut Rng, max: f32) -> f32 {
    (rng.f32() * 2.0 - 1.0) * max
}

fn random_unit(rng: &mut Rng) -> Quat {
    loop {
        let q = Quat {
            x: signed(rng, 1.0),
            y: signed(rng, 1.0),
            z: signed(rng, 1.0),
            w: signed(rng, 1.0),
        };
        if q.dot(q) > 1e-2 && q.dot(q) <= 1.0 {
            return q.normalize_or_identity();
        }
    }
}

/// Quaternions of every kind for the bit-for-bit tests: unit, unnormalised, tiny, huge, zero,
/// signed zeros, infinities and NaN.
fn awkward_quats() -> Vec<Quat> {
    let mut r = rng(1);
    let mut out = vec![
        Quat::IDENTITY,
        Quat {
            x: -0.0,
            y: 0.0,
            z: -0.0,
            w: -0.0,
        },
        Quat {
            x: f32::INFINITY,
            y: 1.0,
            z: 0.0,
            w: 0.5,
        },
        Quat {
            x: f32::NAN,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        },
        Quat {
            x: 1e-30,
            y: -1e-30,
            z: 1e-38,
            w: 1e-30,
        },
        Quat {
            x: 3e19,
            y: -2e19,
            z: 1e19,
            w: 3e19,
        },
    ];
    for _ in 0..500 {
        out.push(random_unit(&mut r));
        let s = [1e-3, 1.0, 7.5, 1e4][r.range_u32(0..4) as usize];
        out.push(Quat {
            x: signed(&mut r, s),
            y: signed(&mut r, s),
            z: signed(&mut r, s),
            w: signed(&mut r, s),
        });
    }
    out
}

/// Angles for `from_euler`: signed zeros, multiples of PI/2, non-finite values and seeded
/// values up to ±8 PI.
fn angles() -> Vec<f32> {
    let mut r = rng(2);
    let mut out = vec![
        0.0,
        -0.0,
        FRAC_PI_2,
        -FRAC_PI_2,
        PI,
        -PI,
        3.0 * FRAC_PI_2,
        f32::INFINITY,
        f32::NAN,
        1e-7,
    ];
    out.extend((0..54).map(|_| signed(&mut r, 8.0 * PI)));
    out
}

fn angle_triples() -> Vec<(f32, f32, f32)> {
    let a = angles();
    let mut r = rng(3);
    (0..4096)
        .map(|_| {
            let mut pick = || a[r.range_u32(0..a.len() as u32) as usize];
            (pick(), pick(), pick())
        })
        .collect()
}

fn fnv(hash: &mut u64, x: f32) {
    // A generated NaN's sign differs between x86 and ARM; only NaN-ness is pinned.
    let x = if x.is_nan() { f32::NAN } else { x };
    for b in x.to_bits().to_le_bytes() {
        *hash = (*hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
}

/// The largest component difference between two rotations, up to the sign of the quaternion.
fn rotation_error(p: Quat, q: Quat) -> f32 {
    let s = if p.dot(q) < 0.0 { -1.0 } else { 1.0 };
    arr(p)
        .iter()
        .zip(arr(q))
        .map(|(a, b)| (a - s * b).abs())
        .fold(0.0, f32::max)
}

#[test]
fn product_is_the_old_formula_bit_for_bit() {
    let qs = awkward_quats();
    for (n, &a) in qs.iter().enumerate() {
        for &b in qs.iter().skip(n % 7).step_by(7) {
            assert_eq!(bits(a * b), bits(old_mul(a, b)), "{a:?} * {b:?}");
            let mut c = a;
            c *= b;
            assert_eq!(bits(c), bits(old_mul(a, b)));
        }
    }
}

#[test]
fn product_composes_rotations_right_first() {
    let mut r = rng(4);
    let v = Vec3::new(0.3, -1.2, 2.0);
    for _ in 0..1000 {
        let (a, b) = (random_unit(&mut r), random_unit(&mut r));
        let both = (a * b).rotate(v);
        let one_by_one = a.rotate(b.rotate(v));
        assert!(
            (both - one_by_one).length() < 1e-5,
            "{both:?} {one_by_one:?}"
        );
        assert!((a * Quat::IDENTITY) == a && (Quat::IDENTITY * a) == a);
        assert!(rotation_error(a * a.inverse(), Quat::IDENTITY) < 1e-6);
    }
}

#[test]
fn normalize_or_identity_is_the_old_function_bit_for_bit() {
    for q in awkward_quats() {
        assert_eq!(
            bits(q.normalize_or_identity()),
            bits(old_normalize(q)),
            "{q:?}"
        );
    }
    let zero = Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };
    assert_eq!(zero.normalize_or_identity(), Quat::IDENTITY);
}

#[test]
fn from_euler_is_the_det_formula_bit_for_bit() {
    for strict in [false, true] {
        with_strict(strict, || {
            for order in EulerOrder::ALL {
                let [i, j, k] = order.axes();
                for (a, b, c) in angle_triples() {
                    let want = old_mul(
                        old_mul(det_factor(i, a), det_factor(j, b)),
                        det_factor(k, c),
                    );
                    let got = Quat::from_euler(order, a, b, c);
                    assert_eq!(
                        bits(got),
                        bits(want),
                        "{order:?} {a} {b} {c} strict {strict}"
                    );
                }
            }
        });
    }
}

// The angles include NaN, and this compares the signs of the NaNs that come out, which Rust does not
// promise: it passes in debug builds and fails in optimised ones. No finite number differs (BUILD-52).
#[test]
fn from_euler_keeps_the_old_script_bits_outside_strict_mode() {
    with_strict(false, || {
        for (yaw, pitch, roll) in angle_triples() {
            let got = Quat::from_euler(EulerOrder::YAW_PITCH_ROLL, yaw, pitch, roll);
            let want = old_from_euler_yxz(yaw, pitch, roll);
            assert_eq!(bits(got), bits(want), "{yaw} {pitch} {roll}");
        }
    });
}

#[test]
fn from_euler_follows_the_axis_conventions() {
    // A zero angle is exactly the identity factor, so one angle alone is that axis's rotation.
    for order in EulerOrder::ALL {
        let [i, j, k] = order.axes();
        let unit = |n: usize| [Vec3::X, Vec3::Y, Vec3::Z][n];
        assert_eq!(
            Quat::from_euler(order, 0.7, 0.0, 0.0),
            Quat::from_axis_angle(unit(i), 0.7)
        );
        assert_eq!(
            Quat::from_euler(order, 0.0, 0.7, 0.0),
            Quat::from_axis_angle(unit(j), 0.7)
        );
        assert_eq!(
            Quat::from_euler(order, 0.0, 0.0, 0.7),
            Quat::from_axis_angle(unit(k), 0.7)
        );
        assert_eq!(Quat::from_euler(order, 0.0, 0.0, 0.0), Quat::IDENTITY);
    }
    // Yaw-pitch-roll: a quarter yaw turns forward (−Z) to −X; then a pitch up raises it.
    let yaw = Quat::from_euler(EulerOrder::YAW_PITCH_ROLL, FRAC_PI_2, 0.0, 0.0);
    assert!((yaw.rotate(Vec3::FORWARD) - Vec3::new(-1.0, 0.0, 0.0)).length() < 1e-6);
    let look = Quat::from_euler(EulerOrder::YAW_PITCH_ROLL, FRAC_PI_2, 0.5, 0.0);
    let f = look.rotate(Vec3::FORWARD);
    assert!(f.y > 0.47 && f.y < 0.48 && f.x < -0.87, "{f:?}");
    // Roll turns about the view axis, so it leaves forward where it was.
    let rolled = Quat::from_euler(EulerOrder::YAW_PITCH_ROLL, FRAC_PI_2, 0.5, 1.1);
    assert!((rolled.rotate(Vec3::FORWARD) - f).length() < 1e-6);
}

#[test]
fn euler_round_trips_away_from_gimbal_lock() {
    // Angles in, angles out: middle angle at least 0.05 rad from the lock; within 2e-4 rad.
    let mut r = rng(5);
    let mut worst = 0.0f32;
    for order in EulerOrder::ALL {
        for _ in 0..4000 {
            let a = signed(&mut r, PI * 0.999);
            let b = signed(&mut r, FRAC_PI_2 - 0.05);
            let c = signed(&mut r, PI * 0.999);
            let (a2, b2, c2) = Quat::from_euler(order, a, b, c).to_euler(order);
            let e = (a - a2).abs().max((b - b2).abs()).max((c - c2).abs());
            worst = worst.max(e);
            assert!(e < 2e-4, "{order:?} ({a}, {b}, {c}) -> ({a2}, {b2}, {c2})");
            assert!(a2.abs() <= PI && c2.abs() <= PI && b2.abs() <= FRAC_PI_2 + 1e-6);
        }
    }
    // Rotation in, rotation out, any rotation: within 2e-6 per component, up to sign.
    for order in EulerOrder::ALL {
        for _ in 0..4000 {
            let q = random_unit(&mut r);
            let (a, b, c) = q.to_euler(order);
            let back = Quat::from_euler(order, a, b, c);
            assert!(
                rotation_error(q, back) < 2e-6,
                "{order:?} {q:?} -> {back:?}"
            );
        }
    }
    assert!(worst > 0.0);
}

#[test]
fn euler_at_gimbal_lock_keeps_the_rotation_and_puts_the_turn_first() {
    let mut r = rng(6);
    for order in EulerOrder::ALL {
        for b in [FRAC_PI_2, -FRAC_PI_2] {
            for _ in 0..200 {
                let (a, c) = (signed(&mut r, PI * 0.99), signed(&mut r, PI * 0.99));
                let q = Quat::from_euler(order, a, b, c);
                let (a2, b2, c2) = q.to_euler(order);
                assert!((b2 - b).abs() < 2e-3, "{order:?} {b} -> {b2}");
                assert_eq!(c2, 0.0, "{order:?}: the last angle is zero at the lock");
                let back = Quat::from_euler(order, a2, b2, c2);
                assert!(
                    rotation_error(q, back) < 1e-5,
                    "{order:?} {q:?} -> {back:?}"
                );
            }
        }
    }
    // A camera looking straight up keeps its yaw.
    let up = Quat::from_euler(EulerOrder::YAW_PITCH_ROLL, 0.8, FRAC_PI_2, 0.0);
    let (yaw, pitch, roll) = up.to_euler(EulerOrder::YAW_PITCH_ROLL);
    assert!((yaw - 0.8).abs() < 1e-5 && (pitch - FRAC_PI_2).abs() < 1e-3 && roll == 0.0);
}

#[test]
fn to_euler_reads_single_axis_turns_and_ignores_length() {
    for order in EulerOrder::ALL {
        let [i, j, k] = order.axes();
        let unit = |n: usize| [Vec3::X, Vec3::Y, Vec3::Z][n];
        let (a, b, c) = Quat::from_axis_angle(unit(i), 0.9).to_euler(order);
        assert!(
            (a - 0.9).abs() < 1e-6 && b.abs() < 1e-6 && c.abs() < 1e-6,
            "{order:?}"
        );
        let (a, b, c) = Quat::from_axis_angle(unit(j), -0.4).to_euler(order);
        assert!(
            a.abs() < 1e-6 && (b + 0.4).abs() < 1e-6 && c.abs() < 1e-6,
            "{order:?}"
        );
        let (a, b, c) = Quat::from_axis_angle(unit(k), 2.5).to_euler(order);
        assert!(
            a.abs() < 1e-6 && b.abs() < 1e-6 && (c - 2.5).abs() < 1e-6,
            "{order:?}"
        );
        let q = Quat::from_euler(order, 0.3, -0.2, 1.4);
        let scaled = Quat {
            x: q.x * 3.0,
            y: q.y * 3.0,
            z: q.z * 3.0,
            w: q.w * 3.0,
        };
        let (a, b, c) = scaled.to_euler(order);
        assert!((a - 0.3).abs() < 1e-5 && (b + 0.2).abs() < 1e-5 && (c - 1.4).abs() < 1e-5);
    }
}

/// In strict mode `from_euler` and `to_euler` come from `det::soft` and IEEE basic operations
/// alone, so their bits are pinned: the same hashes on every platform (taken on x86-64 Linux).
#[test]
fn euler_strict_bits_are_pinned() {
    let mut from = 0xcbf2_9ce4_8422_2325_u64;
    let mut to = 0xcbf2_9ce4_8422_2325_u64;
    with_strict(true, || {
        for order in EulerOrder::ALL {
            for (a, b, c) in angle_triples().into_iter().take(1024) {
                arr(Quat::from_euler(order, a, b, c))
                    .into_iter()
                    .for_each(|x| fnv(&mut from, x));
            }
            for q in awkward_quats() {
                let (a, b, c) = q.to_euler(order);
                [a, b, c].into_iter().for_each(|x| fnv(&mut to, x));
            }
        }
    });
    assert_eq!(
        (from, to),
        (0xbb409551cd9ecf35, 0x907546743e75e286),
        "strict from_euler {from:#018x}, to_euler {to:#018x}"
    );
}

fn random_transform(r: &mut Rng, uniform: bool) -> Transform {
    let s = 0.25 + r.f32() * 3.0;
    Transform {
        translation: Vec3::new(signed(r, 50.0), signed(r, 50.0), signed(r, 50.0)),
        rotation: random_unit(r),
        scale: if uniform {
            Vec3::new(s, s, s)
        } else {
            Vec3::new(0.25 + r.f32() * 3.0, s, 0.25 + r.f32() * 3.0)
        },
    }
}

#[test]
fn mul_transform_is_the_old_composition_bit_for_bit() {
    let mut r = rng(7);
    for n in 0..4000 {
        let (p, c) = (
            random_transform(&mut r, n % 2 == 0),
            random_transform(&mut r, n % 3 == 0),
        );
        let old = old_transform_mul(&p, &c);
        for got in [p.mul_transform(&c), p * c] {
            assert_eq!(bits(got.rotation), bits(old.rotation));
            assert_eq!(
                [got.translation, got.scale].map(|v| [v.x, v.y, v.z].map(f32::to_bits)),
                [old.translation, old.scale].map(|v| [v.x, v.y, v.z].map(f32::to_bits))
            );
        }
    }
}

#[test]
fn compose_then_inverse_round_trips() {
    let mut r = rng(8);
    for _ in 0..2000 {
        let (p, c) = (
            random_transform(&mut r, true),
            random_transform(&mut r, true),
        );
        let pc = p.mul_transform(&c);
        let pt = Vec3::new(
            signed(&mut r, 10.0),
            signed(&mut r, 10.0),
            signed(&mut r, 10.0),
        );
        // Composing is applying the child, then the parent.
        let a = pc.transform_point(pt);
        let b = p.transform_point(c.transform_point(pt));
        assert!((a - b).length() < 1e-3 * (1.0 + b.length()), "{a:?} {b:?}");
        // A transform composed with its inverse, either side, is the identity.
        for id in [p.mul_transform(&p.inverse()), p.inverse().mul_transform(&p)] {
            assert!(id.translation.length() < 1e-3, "{id:?}");
            assert!(rotation_error(id.rotation, Quat::IDENTITY) < 1e-6, "{id:?}");
            assert!((id.scale - Vec3::ONE).length() < 1e-5, "{id:?}");
        }
        // The inverse of a product is the product of the inverses, reversed.
        let lhs = pc.inverse().transform_point(a);
        assert!(
            (lhs - pt).length() < 2e-3 * (1.0 + pt.length()),
            "{lhs:?} {pt:?}"
        );
        let rhs = c.inverse().mul_transform(&p.inverse()).transform_point(a);
        assert!(
            (rhs - pt).length() < 2e-3 * (1.0 + pt.length()),
            "{rhs:?} {pt:?}"
        );
    }
}
