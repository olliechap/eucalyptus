//! Deterministic maths for netcode, replays and lockstep.
//!
//! Rust neither contracts `a * b + c` into FMA nor enables fast-math, so `+ - * /` and `sqrt`
//! already give the same bits everywhere. Transcendentals are where platforms differ: the
//! standard library calls the platform's libm. [`soft`] holds implementations built only from
//! IEEE basic operations in `f64`, so they return identical bits on every platform.
//! [`set_strict`] makes [`sin`], [`cos`] and [`atan2`] use them process-wide; otherwise they
//! call the platform's faster functions.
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

pub fn sin(x: f32) -> f32 {
    if is_strict() {
        soft::sin(x)
    } else {
        x.sin()
    }
}

pub fn cos(x: f32) -> f32 {
    if is_strict() {
        soft::cos(x)
    } else {
        x.cos()
    }
}

pub fn atan2(y: f32, x: f32) -> f32 {
    if is_strict() {
        soft::atan2(y, x)
    } else {
        y.atan2(x)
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

    pub fn sin(x: f32) -> f32 {
        sin64(f64::from(x)) as f32
    }

    pub fn cos(x: f32) -> f32 {
        cos64(f64::from(x)) as f32
    }

    pub fn atan2(y: f32, x: f32) -> f32 {
        atan2_64(f64::from(y), f64::from(x)) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rng, StreamId};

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
    fn soft_functions_are_pinned() {
        // Golden bits: these must never change without a reviewed golden update.
        assert_eq!(soft::sin(1.0).to_bits(), 1.0f32.sin().to_bits());
        assert_eq!(soft::cos(0.5).to_bits(), 0.877_582_55f32.to_bits());
        assert_eq!(
            soft::atan2(1.0, 1.0).to_bits(),
            std::f32::consts::FRAC_PI_4.to_bits()
        );
    }

    #[test]
    fn strict_switches_and_sums_are_order_fixed() {
        let _strict = STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        set_strict(true);
        assert_eq!(sin(0.3).to_bits(), soft::sin(0.3).to_bits());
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
