//! Deterministic maths for netcode, replays and lockstep.
//!
//! Rust neither contracts `a * b + c` into FMA nor enables fast-math, so `+ - * /` and `sqrt`
//! already give the same bits everywhere. Transcendentals are where platforms differ: the
//! standard library calls the platform's libm. [`soft`] holds implementations built only from
//! IEEE basic operations in `f64`, so they return identical bits on every platform.
//! [`set_strict`] makes [`sin`], [`cos`], [`tan`], [`asin`], [`acos`], [`atan2`], [`exp`], [`ln`]
//! and [`pow`], and the `f64` forms [`tan_f64`], [`exp_f64`] and [`pow_f64`], use them process-wide; otherwise
//! they call the platform's faster functions, so turning strict mode off gives exactly the bits a
//! direct call would. Shared simulation crates call these, never the `f32`/`f64` methods:
//! `xtask check-det-math` refuses the methods there (VER-41). Each one's tested error
//! bound is a row of [`crate::error_bounds`].
//!
//! [`det_sum`] adds with a fixed pairwise tree, so the result does not depend on how a slice
//! was produced or split between jobs.

use std::sync::atomic::{AtomicBool, Ordering};

static STRICT: AtomicBool = AtomicBool::new(false);

/// Held by tests that switch strict mode, since it is process-wide.
#[cfg(test)]
pub(crate) static STRICT_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Selects deterministic transcendentals process-wide. Call at boot, before simulation.
pub fn set_strict(enabled: bool) {
    STRICT.store(enabled, Ordering::Relaxed);
}

pub fn is_strict() -> bool {
    STRICT.load(Ordering::Relaxed)
}

#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn sin(x: f32) -> f32 {
    if is_strict() {
        soft::sin(x)
    } else {
        x.sin()
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn cos(x: f32) -> f32 {
    if is_strict() {
        soft::cos(x)
    } else {
        x.cos()
    }
}

/// The tangent. Strict mode divides the soft sine by the soft cosine in `f64`.
#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn tan(x: f32) -> f32 {
    if is_strict() {
        soft::tan(x)
    } else {
        x.tan()
    }
}

/// The arcsine, in [-π/2, π/2]; NaN outside [-1, 1].
#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn asin(x: f32) -> f32 {
    if is_strict() {
        soft::asin(x)
    } else {
        x.asin()
    }
}

/// The arccosine, in [0, π]; NaN outside [-1, 1].
#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn acos(x: f32) -> f32 {
    if is_strict() {
        soft::acos(x)
    } else {
        x.acos()
    }
}

/// The tangent of an `f64`.
#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn tan_f64(x: f64) -> f64 {
    if is_strict() {
        soft::tan64(x)
    } else {
        x.tan()
    }
}

/// `e^x` of an `f64`.
#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn exp_f64(x: f64) -> f64 {
    if is_strict() {
        soft::exp64(x)
    } else {
        x.exp()
    }
}

/// `x^y` of `f64`s (TRAN-36). Strict mode follows [`soft::pow64`]: IEEE `pow`'s special cases,
/// otherwise `e^(y ln |x|)` from [`soft::exp64`] and [`soft::ln64`], so its error grows with
/// `|y ln x|` (a few ulps of `f64` where that is below about 10). Off, it is `f64::powf`.
#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn pow_f64(x: f64, y: f64) -> f64 {
    if is_strict() {
        soft::pow64(x, y)
    } else {
        x.powf(y)
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn atan2(y: f32, x: f32) -> f32 {
    if is_strict() {
        soft::atan2(y, x)
    } else {
        y.atan2(x)
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn exp(x: f32) -> f32 {
    if is_strict() {
        soft::exp(x)
    } else {
        x.exp()
    }
}

/// The natural logarithm.
#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn ln(x: f32) -> f32 {
    if is_strict() {
        soft::ln(x)
    } else {
        x.ln()
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the non-strict branch is the platform call by design (VER-41)"
)]
pub fn pow(x: f32, y: f32) -> f32 {
    if is_strict() {
        soft::pow(x, y)
    } else {
        x.powf(y)
    }
}

/// Pairwise sum with a fixed tree shape: halves split at `len / 2` down to blocks of 8 added in
/// order. The same values in the same order always give the same bits.
pub fn det_sum(values: &[f32]) -> f32 {
    fn go(v: &[f32]) -> f64 {
        if v.len() <= 8 {
            return v.iter().fold(0.0f64, |acc, x| acc + f64::from(*x));
        }
        let (a, b) = v.split_at(v.len() / 2);
        go(a) + go(b)
    }
    go(values) as f32
}

/// Transcendentals from IEEE basic operations only. Accurate to within an `f32` ulp or so for
/// finite inputs of moderate size; non-finite inputs give NaN as the standard functions do.
pub mod soft {
    use std::f64::consts::{FRAC_PI_2, PI};

    // Cody-Waite split of pi/2: HI has trailing zero bits so `k * HI` is exact for |k| < 2^20.
    const PIO2_HI: f64 = 1.570_796_326_734_125_6;
    const PIO2_LO: f64 = 6.077_100_506_506_192e-11;

    /// Reduces `x` to `r` in about [-pi/4, pi/4] and the quadrant `k mod 4`.
    fn reduce(x: f64) -> (f64, i64) {
        let k = (x / FRAC_PI_2).round();
        let r = (x - k * PIO2_HI) - k * PIO2_LO;
        (r, (k as i64).rem_euclid(4))
    }

    fn sin_poly(r: f64) -> f64 {
        let r2 = r * r;
        // Taylor terms to r^15; the truncation error is below 1e-17 on [-pi/4, pi/4].
        let mut p = -1.0 / 1_307_674_368_000.0;
        p = p * r2 + 1.0 / 6_227_020_800.0;
        p = p * r2 - 1.0 / 39_916_800.0;
        p = p * r2 + 1.0 / 362_880.0;
        p = p * r2 - 1.0 / 5040.0;
        p = p * r2 + 1.0 / 120.0;
        p = p * r2 - 1.0 / 6.0;
        r + r * r2 * p
    }

    fn cos_poly(r: f64) -> f64 {
        let r2 = r * r;
        let mut p = 1.0 / 20_922_789_888_000.0;
        p = p * r2 - 1.0 / 87_178_291_200.0;
        p = p * r2 + 1.0 / 479_001_600.0;
        p = p * r2 - 1.0 / 3_628_800.0;
        p = p * r2 + 1.0 / 40_320.0;
        p = p * r2 - 1.0 / 720.0;
        p = p * r2 + 1.0 / 24.0;
        p = p * r2 - 0.5;
        1.0 + r2 * p
    }

    pub fn sin64(x: f64) -> f64 {
        if !x.is_finite() {
            return f64::NAN;
        }
        let (r, k) = reduce(x);
        match k {
            0 => sin_poly(r),
            1 => cos_poly(r),
            2 => -sin_poly(r),
            _ => -cos_poly(r),
        }
    }

    pub fn cos64(x: f64) -> f64 {
        if !x.is_finite() {
            return f64::NAN;
        }
        let (r, k) = reduce(x);
        match k {
            0 => cos_poly(r),
            1 => -sin_poly(r),
            2 => -cos_poly(r),
            _ => sin_poly(r),
        }
    }

    /// `tan` from one reduction: the sine over the cosine of the reduced angle, swapped and
    /// negated in odd quadrants.
    pub fn tan64(x: f64) -> f64 {
        if !x.is_finite() {
            return f64::NAN;
        }
        if x == 0.0 {
            return x; // keeps -0's sign, as IEEE tan does
        }
        let (r, k) = reduce(x);
        if k % 2 == 0 {
            sin_poly(r) / cos_poly(r)
        } else {
            -cos_poly(r) / sin_poly(r)
        }
    }

    /// `asin` as `atan2(x, sqrt(1 - x^2))`, with `1 - x^2` taken as `(1 - x)(1 + x)`.
    pub fn asin64(x: f64) -> f64 {
        if x.is_nan() || x.abs() > 1.0 {
            return f64::NAN;
        }
        if x == 0.0 {
            return x; // keeps -0's sign, as IEEE asin does
        }
        atan2_64(x, ((1.0 - x) * (1.0 + x)).sqrt())
    }

    /// `acos` as `atan2(sqrt(1 - x^2), x)`, with `1 - x^2` taken as `(1 - x)(1 + x)`.
    pub fn acos64(x: f64) -> f64 {
        if x.is_nan() || x.abs() > 1.0 {
            return f64::NAN;
        }
        atan2_64(((1.0 - x) * (1.0 + x)).sqrt(), x)
    }

    /// `atan` for any finite `x`.
    pub fn atan64(x: f64) -> f64 {
        if x.is_nan() {
            return f64::NAN;
        }
        if x.is_infinite() {
            return FRAC_PI_2.copysign(x);
        }
        let (neg, mut t) = (x < 0.0, x.abs());
        let invert = t > 1.0;
        if invert {
            t = 1.0 / t;
        }
        // Two half-angle steps: atan(t) = 2 atan(t / (1 + sqrt(1 + t^2))), leaving |t| <= 0.2.
        t /= 1.0 + (1.0 + t * t).sqrt();
        t /= 1.0 + (1.0 + t * t).sqrt();
        let t2 = t * t;
        let mut p = 0.0;
        for n in (1..=12).rev() {
            let term = 1.0 / f64::from(2 * n + 1);
            p = if n % 2 == 1 { -term } else { term } + t2 * p;
        }
        let mut a = 4.0 * (t + t * t2 * p);
        if invert {
            a = FRAC_PI_2 - a;
        }
        if neg {
            -a
        } else {
            a
        }
    }

    pub fn atan2_64(y: f64, x: f64) -> f64 {
        if x.is_nan() || y.is_nan() {
            return f64::NAN;
        }
        if x == 0.0 {
            return if y == 0.0 {
                if x.is_sign_negative() {
                    PI.copysign(y)
                } else {
                    0.0f64.copysign(y)
                }
            } else {
                FRAC_PI_2.copysign(y)
            };
        }
        let a = atan64(y / x);
        if x > 0.0 {
            a
        } else if y.is_sign_positive() {
            // The sign, not `>= 0.0`, so `(-0.0, -1.0)` gives -π as IEEE atan2 does.
            a + PI
        } else {
            a - PI
        }
    }

    // Cody-Waite split of ln 2: HI has trailing zero bits so `k * HI` is exact for |k| < 2^11.
    const LN2_HI: f64 = 6.931_471_803_691_238e-1;
    const LN2_LO: f64 = 1.908_214_929_270_587_7e-10;
    const LN2: f64 = std::f64::consts::LN_2;

    /// `2^k` for `k` in the normal exponent range.
    fn pow2(k: i64) -> f64 {
        f64::from_bits(((k + 1023) as u64) << 52)
    }

    /// `e^x`. Overflows to infinity above about 709.78 and flushes to 0 below about -745.1.
    pub fn exp64(x: f64) -> f64 {
        if x.is_nan() {
            return f64::NAN;
        }
        if x > 709.79 {
            return f64::INFINITY;
        }
        if x < -745.2 {
            return 0.0;
        }
        // x = k ln2 + r with |r| <= ln2 / 2.
        let k = (x / LN2).round();
        let r = (x - k * LN2_HI) - k * LN2_LO;
        // Taylor terms to r^14; the truncation error is below 5e-18 for |r| <= 0.35.
        let mut p = 1.0 / 87_178_291_200.0;
        for n in (1..=13).rev() {
            p = p * r + 1.0 / factorial(n);
        }
        let e = p * r + 1.0;
        let k = k as i64;
        // Two steps keep 2^k normal down to the subnormal results and up to the largest.
        if k < -1000 {
            e * pow2(k + 1000) * pow2(-1000)
        } else if k > 1000 {
            e * pow2(k - 1000) * pow2(1000)
        } else {
            e * pow2(k)
        }
    }

    /// `n!` for small `n`, exactly: every value up to 13! is an integer below 2^53.
    fn factorial(n: u32) -> f64 {
        (1..=n).fold(1.0, |acc, i| acc * f64::from(i))
    }

    /// The natural logarithm: NaN below 0, -infinity at 0.
    pub fn ln64(x: f64) -> f64 {
        if x.is_nan() || x < 0.0 {
            return f64::NAN;
        }
        if x == 0.0 {
            return f64::NEG_INFINITY;
        }
        if x.is_infinite() {
            return f64::INFINITY;
        }
        // x = m 2^e with m in [sqrt(1/2), sqrt(2)); subnormals are scaled up first.
        let (x, mut e) = if x < f64::MIN_POSITIVE {
            (x * pow2(54), -54i64)
        } else {
            (x, 0)
        };
        let bits = x.to_bits();
        e += ((bits >> 52) & 0x7ff) as i64 - 1023;
        let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
        if m > std::f64::consts::SQRT_2 {
            m *= 0.5;
            e += 1;
        }
        // ln m = 2 atanh(s) with s = (m - 1) / (m + 1), |s| <= 0.172: odd terms to s^25.
        let f = m - 1.0;
        let s = f / (2.0 + f);
        let s2 = s * s;
        let mut p = 1.0 / 25.0;
        for n in (0..12).rev() {
            p = p * s2 + 1.0 / f64::from(2 * n + 1);
        }
        let ln_m = 2.0 * s * p;
        let e = e as f64;
        e * LN2_HI + (e * LN2_LO + ln_m)
    }

    pub fn sin(x: f32) -> f32 {
        sin64(f64::from(x)) as f32
    }

    pub fn exp(x: f32) -> f32 {
        exp64(f64::from(x)) as f32
    }

    pub fn ln(x: f32) -> f32 {
        ln64(f64::from(x)) as f32
    }

    /// `x^y` with IEEE `pow`'s special cases: `pow(x, 0)` and `pow(1, y)` are 1 even for NaN, a
    /// negative base takes an integer power only (an odd one keeps the sign), and the zero and
    /// infinite cases follow C's `powf`. Otherwise `e^(y ln |x|)` in `f64`.
    pub fn pow(x: f32, y: f32) -> f32 {
        if y == 0.0 || x == 1.0 {
            return 1.0;
        }
        if x.is_nan() || y.is_nan() {
            return f32::NAN;
        }
        let integer = y.fract() == 0.0;
        // Every f32 at or above 2^24 is even.
        let odd = integer && y.abs() < 16_777_216.0 && (y as i64) % 2 != 0;
        if y.is_infinite() {
            let a = x.abs();
            return if a == 1.0 {
                1.0
            } else if (a > 1.0) == (y > 0.0) {
                f32::INFINITY
            } else {
                0.0
            };
        }
        if x == 0.0 || x.is_infinite() {
            // 0^y and inf^y: 0 or infinity, signed only for an odd power of a negative base.
            let big = (x == 0.0) == (y < 0.0);
            let mag = if big { f32::INFINITY } else { 0.0 };
            return if odd && x.is_sign_negative() {
                -mag
            } else {
                mag
            };
        }
        if x < 0.0 && !integer {
            return f32::NAN;
        }
        let r = exp64(f64::from(y) * ln64(f64::from(x.abs()))) as f32;
        if x < 0.0 && odd {
            -r
        } else {
            r
        }
    }

    /// [`pow`] in `f64`: the same special cases, with every `f64` at or above 2^53 even.
    pub fn pow64(x: f64, y: f64) -> f64 {
        if y == 0.0 || x == 1.0 {
            return 1.0;
        }
        if x.is_nan() || y.is_nan() {
            return f64::NAN;
        }
        let integer = y.fract() == 0.0;
        let odd = integer && y.abs() < 9_007_199_254_740_992.0 && (y as i64) % 2 != 0;
        if y.is_infinite() {
            let a = x.abs();
            return if a == 1.0 {
                1.0
            } else if (a > 1.0) == (y > 0.0) {
                f64::INFINITY
            } else {
                0.0
            };
        }
        if x == 0.0 || x.is_infinite() {
            let big = (x == 0.0) == (y < 0.0);
            let mag = if big { f64::INFINITY } else { 0.0 };
            return if odd && x.is_sign_negative() {
                -mag
            } else {
                mag
            };
        }
        if x < 0.0 && !integer {
            return f64::NAN;
        }
        let r = exp64(y * ln64(x.abs()));
        if x < 0.0 && odd {
            -r
        } else {
            r
        }
    }

    pub fn cos(x: f32) -> f32 {
        cos64(f64::from(x)) as f32
    }

    pub fn atan2(y: f32, x: f32) -> f32 {
        atan2_64(f64::from(y), f64::from(x)) as f32
    }

    pub fn tan(x: f32) -> f32 {
        tan64(f64::from(x)) as f32
    }

    pub fn asin(x: f32) -> f32 {
        asin64(f64::from(x)) as f32
    }

    pub fn acos(x: f32) -> f32 {
        acos64(f64::from(x)) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN_EXP: u64 = 0xc66c_88d5_4e03_21f0;
    const GOLDEN_LN: u64 = 0x6e6c_5417_1985_51ad;
    const GOLDEN_POW: u64 = 0x0504_23ea_4412_3600;
    const GOLDEN_POW64: u64 = 0x0bcf_07c6_58d7_404b;
    use crate::{Rng, StreamId};

    #[test]
    fn tan_asin_and_acos_follow_ieee_special_cases() {
        use std::f32::consts::{FRAC_PI_2, PI};
        assert_eq!(soft::tan(0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(soft::tan(-0.0).to_bits(), (-0.0f32).to_bits());
        assert!(soft::tan(f32::INFINITY).is_nan());
        assert!(soft::tan(f32::NAN).is_nan());
        assert_eq!(soft::asin(1.0), FRAC_PI_2);
        assert_eq!(soft::asin(-1.0), -FRAC_PI_2);
        assert_eq!(soft::asin(-0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(soft::acos(1.0), 0.0);
        assert_eq!(soft::acos(-1.0), PI);
        assert_eq!(soft::acos(0.0), FRAC_PI_2);
        for bad in [1.000_001, -1.000_001, f32::INFINITY, f32::NAN] {
            assert!(soft::asin(bad).is_nan(), "asin {bad}");
            assert!(soft::acos(bad).is_nan(), "acos {bad}");
        }
        let mut rng = Rng::stream(6, StreamId::from_name("det tan"));
        for _ in 0..100_000 {
            let x = (rng.f32() * 2.0 - 1.0) * 1000.0;
            let t = soft::tan(x);
            assert!(
                (t - x.tan()).abs() <= 2e-6 * x.tan().abs().max(1.0),
                "tan {x}"
            );
            let u = rng.f32() * 2.0 - 1.0;
            assert!((soft::asin(u) - u.asin()).abs() <= 2e-6, "asin {u}");
            assert!((soft::acos(u) - u.acos()).abs() <= 2e-6, "acos {u}");
        }
    }

    #[test]
    fn strict_off_gives_the_platform_bits_and_on_the_soft_bits() {
        let _guard = STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let was = is_strict();
        let mut rng = Rng::stream(7, StreamId::from_name("det switch"));
        for _ in 0..10_000 {
            let x = (rng.f32() * 2.0 - 1.0) * 100.0;
            let u = rng.f32() * 2.0 - 1.0;
            let d = f64::from(x) * 1.25;
            set_strict(false);
            let platform = [tan(x), asin(u), acos(u)].map(f32::to_bits);
            let p = f64::from(u.abs()).max(1e-9);
            let platform64 =
                [tan_f64(d), exp_f64(d / 20.0), pow_f64(p, d / 50.0)].map(f64::to_bits);
            assert_eq!(platform, [x.tan(), u.asin(), u.acos()].map(f32::to_bits));
            assert_eq!(
                platform64,
                [d.tan(), (d / 20.0).exp(), p.powf(d / 50.0)].map(f64::to_bits)
            );
            set_strict(true);
            let strict = [tan(x), asin(u), acos(u)].map(f32::to_bits);
            let strict64 = [tan_f64(d), exp_f64(d / 20.0), pow_f64(p, d / 50.0)].map(f64::to_bits);
            assert_eq!(
                strict,
                [soft::tan(x), soft::asin(u), soft::acos(u)].map(f32::to_bits)
            );
            assert_eq!(
                strict64,
                [
                    soft::tan64(d),
                    soft::exp64(d / 20.0),
                    soft::pow64(p, d / 50.0)
                ]
                .map(f64::to_bits)
            );
        }
        set_strict(was);
    }

    #[test]
    fn soft_functions_match_std_closely() {
        let mut rng = Rng::stream(5, StreamId::from_name("det"));
        for _ in 0..100_000 {
            let x = (rng.f32() * 2.0 - 1.0) * 1000.0;
            let y = (rng.f32() * 2.0 - 1.0) * 1000.0;
            assert!((soft::sin(x) - x.sin()).abs() <= 2e-6, "sin {x}");
            assert!((soft::cos(x) - x.cos()).abs() <= 2e-6, "cos {x}");
            assert!(
                (soft::atan2(y, x) - y.atan2(x)).abs() <= 1e-6,
                "atan2 {y} {x}"
            );
        }
        assert_eq!(soft::atan2(0.0, -1.0), std::f32::consts::PI);
        assert_eq!(soft::atan2(-0.0, -1.0), -std::f32::consts::PI);
        assert_eq!(soft::atan2(1.0, 0.0), std::f32::consts::FRAC_PI_2);
        assert!(soft::sin(f32::INFINITY).is_nan());
    }

    #[test]
    fn exp_ln_and_pow_follow_ieee_special_cases() {
        let nan = f32::NAN;
        let inf = f32::INFINITY;
        assert_eq!(soft::exp(0.0), 1.0);
        assert_eq!(soft::exp(-inf), 0.0);
        assert_eq!(soft::exp(inf), inf);
        assert_eq!(soft::exp(89.0), inf);
        assert_eq!(soft::exp(-104.0), 0.0);
        assert!(soft::exp(nan).is_nan());
        assert_eq!(soft::ln(1.0), 0.0);
        assert_eq!(soft::ln(0.0), -inf);
        assert_eq!(soft::ln(-0.0), -inf);
        assert_eq!(soft::ln(inf), inf);
        assert!(soft::ln(-1.0).is_nan());
        assert!(soft::ln(nan).is_nan());
        assert_eq!(
            soft::ln(f32::from_bits(1)).to_bits(),
            f32::from_bits(1).ln().to_bits(),
            "the smallest subnormal"
        );
        let cases: [(f32, f32); 24] = [
            (nan, 0.0),
            (1.0, nan),
            (2.0, nan),
            (-8.0, 1.0 / 3.0),
            (-2.0, 3.0),
            (-2.0, 2.0),
            (-2.0, -3.0),
            (0.0, 3.0),
            (-0.0, 3.0),
            (-0.0, 2.0),
            (-0.0, -3.0),
            (0.0, -2.0),
            (inf, 2.0),
            (inf, -2.0),
            (-inf, 3.0),
            (-inf, 2.0),
            (-inf, -3.0),
            (-1.0, inf),
            (0.5, inf),
            (0.5, -inf),
            (2.0, inf),
            (2.0, -inf),
            (-3.0, 1e30),
            (10.0, 50.0),
        ];
        for (x, y) in cases {
            let (got, want) = (soft::pow(x, y), x.powf(y));
            assert!(
                got.to_bits() == want.to_bits() || (got.is_nan() && want.is_nan()),
                "pow({x}, {y}) = {got}, std {want}"
            );
            // pow64 takes the same special cases; (10, 50) is finite in f64.
            let (got, want) = (soft::pow64(x.into(), y.into()), f64::from(x).powf(y.into()));
            assert!(
                got.to_bits() == want.to_bits()
                    || (got.is_nan() && want.is_nan())
                    || (got - want).abs() <= want.abs() * 1e-14,
                "pow64({x}, {y}) = {got}, std {want}"
            );
        }
        // The Pareto jitter's range (TRAN-36): u in [1e-9, 1), exponent -1/shape, shape >= 0.1.
        let mut rng = Rng::stream(13, StreamId::from_name("pow64"));
        for _ in 0..100_000 {
            let u = rng.f64().max(1e-9);
            let e = -1.0 / (0.1 + rng.f64() * 10.0);
            let (got, want) = (soft::pow64(u, e), u.powf(e));
            assert!((got - want).abs() <= want * 1e-12, "pow64({u}, {e})");
        }
    }

    #[test]
    fn soft_functions_are_pinned() {
        // Golden bits: these must never change without a reviewed golden update.
        assert_eq!(soft::sin(1.0).to_bits(), 1.0f32.sin().to_bits());
        assert_eq!(soft::cos(0.5).to_bits(), 0.877_582_55f32.to_bits());
        assert_eq!(
            soft::atan2(1.0, 1.0).to_bits(),
            std::f32::consts::FRAC_PI_4.to_bits()
        );
    }

    /// FNV-1a over the result bits of `f` at 1,000 fixed inputs per range.
    fn golden(ranges: &[(f32, f32)], f: impl Fn(f32) -> f32) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for &(lo, hi) in ranges {
            for i in 0..1000 {
                let x = lo + (hi - lo) * (i as f32 / 999.0);
                for b in f(x).to_bits().to_le_bytes() {
                    h ^= u64::from(b);
                    h = h.wrapping_mul(0x100_0000_01b3);
                }
            }
        }
        h
    }

    #[test]
    fn exp_ln_and_pow_are_pinned() {
        // Golden bits at 1,000 inputs per function and range: these must never change without
        // a reviewed golden update.
        let exp = golden(&[(-103.0, 88.0)], soft::exp);
        let ln = golden(&[(1e-30, 1e-3), (1e-3, 4.0), (4.0, 1e30)], soft::ln);
        let pow = golden(&[(0.01, 8.0)], |x| soft::pow(x, 2.75))
            ^ golden(&[(-20.0, 20.0)], |y| soft::pow(1.7, y))
            ^ golden(&[(-6.0, -1.0)], |x| soft::pow(x.round(), 3.0));
        assert_eq!(
            [exp, ln, pow],
            [GOLDEN_EXP, GOLDEN_LN, GOLDEN_POW],
            "{exp:#x} {ln:#x} {pow:#x}"
        );
    }

    /// `soft::pow64`'s edge vectors (#928 review, C1): each with its class and sign, and its value
    /// against `f64::powf` where the result is normal.
    const POW64_VECTORS: [(f64, f64); 22] = [
        (5e-324, 0.5),                    // the smallest subnormal x
        (2.5e-310, 0.25),                 // a subnormal x
        (1e-160, 2.0),                    // a subnormal result
        (1e-200, 1.6),                    // a subnormal result, non-integer y
        (-1.0, 9_007_199_254_740_991.0),  // 2^53 - 1: odd
        (-1.0, 9_007_199_254_740_992.0),  // 2^53: even
        (-1.0, -9_007_199_254_740_991.0), // -(2^53 - 1): odd
        (-2.0, 3.0),
        (-2.0, 4.0),
        (-2.0, -3.0),
        (-2.0, -4.0),
        (-7.0, 15.0),
        (-7.0, -16.0),
        (10.0, 308.0),    // near overflow
        (1.797e308, 1.0), // the largest finite, to the first power
        (10.0, 309.0),    // overflow: inf
        (2.0, 1023.99),   // just under 2^1024
        (10.0, -307.0),   // near the smallest normal
        (10.0, -320.0),   // a subnormal result
        (10.0, -330.0),   // underflow: 0
        (0.5, 1074.0),    // the smallest subnormal, 2^-1074
        (1e-9, -10.0),    // the Pareto range's extreme
    ];

    #[test]
    fn pow64_edges_follow_ieee_and_are_pinned() {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |v: f64| {
            for b in v.to_bits().to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x100_0000_01b3);
            }
        };
        for (x, y) in POW64_VECTORS {
            let (got, want) = (soft::pow64(x, y), x.powf(y));
            mix(got);
            assert_eq!(
                got.classify(),
                want.classify(),
                "pow64({x}, {y}) = {got}, std {want}"
            );
            assert_eq!(
                got.is_sign_negative(),
                want.is_sign_negative(),
                "pow64({x}, {y}) sign"
            );
            if want.is_normal() {
                assert!(
                    (got - want).abs() <= want.abs() * 1e-12,
                    "pow64({x}, {y}) = {got}, std {want}"
                );
            } else if want.is_subnormal() {
                // A subnormal keeps fewer bits: the absolute error is a few of its ulps.
                assert!(
                    (got - want).abs() <= f64::from_bits(1) * 64.0 + want.abs() * 1e-9,
                    "pow64({x}, {y}) = {got}, std {want}"
                );
            }
        }
        // The Pareto range (TRAN-36): u in [1e-9, 1), exponent -1/shape for shape in [0.1, 10].
        for i in 0..1000 {
            let u = 1e-9 + (1.0 - 1e-9) * (f64::from(i) / 1000.0);
            for shape in [0.1, 0.5, 1.0, 1.5, 3.0, 10.0] {
                mix(soft::pow64(u, -1.0 / shape));
            }
        }
        // Generic bases and powers.
        for i in 0..1000 {
            let t = f64::from(i) / 999.0;
            mix(soft::pow64(0.01 + 8.0 * t, 2.75));
            mix(soft::pow64(1.7, -40.0 + 80.0 * t));
        }
        // Golden bits: these must never change without a reviewed golden update.
        assert_eq!(h, GOLDEN_POW64, "{h:#x}");
    }

    #[test]
    fn strict_switches_and_sums_are_order_fixed() {
        let _strict = STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        set_strict(true);
        assert_eq!(sin(0.3).to_bits(), soft::sin(0.3).to_bits());
        assert_eq!(exp(0.3).to_bits(), soft::exp(0.3).to_bits());
        assert_eq!(ln(0.3).to_bits(), soft::ln(0.3).to_bits());
        assert_eq!(pow(0.3, 1.5).to_bits(), soft::pow(0.3, 1.5).to_bits());
        set_strict(false);
        let values: Vec<f32> = (0..1000).map(|i| (i as f32).sqrt() * 0.1).collect();
        assert_eq!(
            det_sum(&values).to_bits(),
            det_sum(&values.clone()).to_bits()
        );
        assert!((det_sum(&values) - values.iter().sum::<f32>()).abs() < 0.01);
        assert_eq!(det_sum(&[]), 0.0);
    }
}
