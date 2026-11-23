//! Sine and cosine together, from IEEE basic operations only, so they give the same bits on
//! every platform: one argument reduction for both, and the Taylor polynomials of
//! `euc_math::det::soft` on `[-pi/4, pi/4]`. The `f64` reference sum (ENV-02's, kept for the
//! tests) evaluates a sine and a cosine of the same phase for every wave; the kernel
//! (ENV-20) has its own `f32` one. `wrap_turns` reduces each wave's phase per tick.
//!
//! Rust neither fuses `a * b + c` into an FMA nor reassociates floating point, so the
//! rounding trick and the Cody-Waite split below compute exactly what they say everywhere.

#[cfg(test)]
use std::f64::consts::FRAC_2_PI;
use std::f64::consts::TAU;

/// 1.5 * 2^52: adding and subtracting it rounds a double of magnitude below 2^51 to the
/// nearest integer (ties to even), without a libm call.
const ROUND: f64 = 6_755_399_441_055_744.0;
// Cody-Waite split of pi/2, as `euc_math::det::soft` has it: `k * PIO2_HI` is exact for
// |k| < 2^20, so phases up to about 1.6e6 radians reduce to full precision.
#[cfg(test)]
const PIO2_HI: f64 = 1.570_796_326_734_125_6;
#[cfg(test)]
const PIO2_LO: f64 = 6.077_100_506_506_192e-11;

#[inline]
fn round(x: f64) -> f64 {
    (x + ROUND) - ROUND
}

#[cfg(test)]
#[inline]
fn sin_poly(r: f64, r2: f64) -> f64 {
    let mut p = -1.0 / 1_307_674_368_000.0;
    p = p * r2 + 1.0 / 6_227_020_800.0;
    p = p * r2 - 1.0 / 39_916_800.0;
    p = p * r2 + 1.0 / 362_880.0;
    p = p * r2 - 1.0 / 5040.0;
    p = p * r2 + 1.0 / 120.0;
    p = p * r2 - 1.0 / 6.0;
    r + r * r2 * p
}

#[cfg(test)]
#[inline]
fn cos_poly(r2: f64) -> f64 {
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

/// `(sin x, cos x)` for finite `x`: the reference evaluator's.
#[cfg(test)]
#[inline]
pub(crate) fn sin_cos(x: f64) -> (f64, f64) {
    let k = round(x * FRAC_2_PI);
    let r = (x - k * PIO2_HI) - k * PIO2_LO;
    let r2 = r * r;
    let (s, c) = (sin_poly(r, r2), cos_poly(r2));
    match (k as i64) & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// `x` less the whole turns nearest it: in `[-pi, pi]` up to rounding.
#[inline]
pub(crate) fn wrap_turns(x: f64) -> f64 {
    x - round(x * (1.0 / TAU)) * TAU
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::det::soft::{cos64, sin64};

    #[test]
    fn sin_cos_matches_the_soft_functions() {
        let mut x = -2.0e5_f64;
        while x < 2.0e5 {
            let (s, c) = sin_cos(x);
            assert!((s - sin64(x)).abs() < 1e-12, "{x}");
            assert!((c - cos64(x)).abs() < 1e-12, "{x}");
            assert!(
                (s - x.sin()).abs() < 1e-10 && (c - x.cos()).abs() < 1e-10,
                "{x}"
            );
            x += 0.987_654_321;
        }
        for x in [0.0, 1e-9, std::f64::consts::FRAC_PI_4, 1.0e6] {
            let (s, c) = sin_cos(x);
            assert!((s - x.sin()).abs() < 1e-9 && (c - x.cos()).abs() < 1e-9);
        }
    }

    #[test]
    fn wrap_turns_lands_in_one_turn() {
        for x in [-1.0e7, -7.0, 0.0, 3.2, 1.0e7] {
            let w = wrap_turns(x);
            assert!(w.abs() <= std::f64::consts::PI + 1e-9);
            assert!(((x - w) / TAU - ((x - w) / TAU).round()).abs() < 1e-9);
        }
    }
}
