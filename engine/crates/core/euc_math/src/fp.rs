//! Float mode at boot and a check of the thread's floating-point environment.
//!
//! [`apply_settings`] takes `math.strict` as an app starts. [`assert_fp_environment`] panics in
//! debug builds when the thread's environment is not the default every platform starts with:
//! denormals kept (no flush-to-zero, no denormals-are-zero) and round-to-nearest-even. A driver,
//! plugin or audio library that changes MXCSR or FPCR on the sim thread breaks determinism
//! silently; this catches it. It checks by behaviour, with a few `black_box`ed operations, so
//! it needs no `unsafe` register read and works on every target.

use std::hint::black_box;

use crate::det;

/// The strict float mode setting's key.
pub const STRICT_SETTING: &str = "math.strict";

/// Applies [`STRICT_SETTING`] (`math.strict`): deterministic transcendentals process-wide when
/// true. Call it once as an app starts, before simulation. `euc_client` does, from
/// `ClientDesc::strict_math`, for windowed and headless clients.
pub fn apply_settings(strict: bool) {
    det::set_strict(strict);
}

/// A way this thread's floating-point environment differs from the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FpProblem {
    /// Results that should be denormal are flushed to zero (MXCSR FTZ, FPCR FZ).
    FlushToZero,
    /// Denormal inputs are read as zero (MXCSR DAZ).
    DenormalsAreZero,
    /// Rounding is not to nearest-even: `"up"`, `"down"` or `"toward zero"`.
    Rounding(&'static str),
}

impl std::fmt::Display for FpProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FlushToZero => write!(f, "denormal results are flushed to zero"),
            Self::DenormalsAreZero => write!(f, "denormal inputs are read as zero"),
            Self::Rounding(mode) => write!(f, "rounding is {mode}, not to nearest"),
        }
    }
}

/// This thread's floating-point environment, checked by behaviour.
pub fn fp_environment() -> Result<(), FpProblem> {
    // Adding the smallest denormal to the smallest normal gives the next float up, unless the
    // denormal input is read as zero. The result is normal, so flush-to-zero cannot hide it.
    let tiny = f32::from_bits(1);
    let sum = black_box(tiny) + black_box(f32::MIN_POSITIVE);
    if sum.to_bits() != f32::MIN_POSITIVE.to_bits() + 1 {
        return Err(FpProblem::DenormalsAreZero);
    }
    // Halving the smallest normal gives a denormal, unless results are flushed.
    if black_box(f32::MIN_POSITIVE) * black_box(0.5) == 0.0 {
        return Err(FpProblem::FlushToZero);
    }
    // Three sums that round differently under each mode.
    let eps = f32::EPSILON;
    let a = black_box(1.0f32) + black_box(eps * 0.25);
    let b = black_box(1.0f32) + black_box(eps * 0.75);
    let c = black_box(-1.0f32) - black_box(eps * 0.75);
    let above = 1.0 + eps;
    match (a == 1.0, b == above, c == -above) {
        (true, true, true) => Ok(()),
        (false, _, _) => Err(FpProblem::Rounding("up")),
        (true, false, true) => Err(FpProblem::Rounding("down")),
        _ => Err(FpProblem::Rounding("toward zero")),
    }
}

/// Panics in debug builds when this thread's floating-point environment is not the default
/// (see [`fp_environment`]). Release builds skip the check.
pub fn assert_fp_environment() {
    if cfg!(debug_assertions) {
        if let Err(problem) = fp_environment() {
            panic!("the floating-point environment of this thread changed: {problem}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_settings_sets_strict() {
        let _strict = det::STRICT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        apply_settings(true);
        assert!(det::is_strict());
        assert_eq!(det::sin(0.3).to_bits(), det::soft::sin(0.3).to_bits());
        apply_settings(false);
        assert!(!det::is_strict());
    }

    #[test]
    fn fp_environment_default_passes() {
        assert_eq!(fp_environment(), Ok(()));
        assert_fp_environment();
        // The same check passes on another thread, which starts with the default environment.
        std::thread::spawn(assert_fp_environment).join().unwrap();
    }
}
