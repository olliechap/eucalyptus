//! `euc_math::fp_environment` sees each change to the x86-64 control register (MXCSR) that
//! breaks determinism. `euc_math` may not use `unsafe`, so the register is set here, in a
//! crate that may (README §7.3). Each case runs on its own thread, which starts with the
//! default environment and takes its changed one with it when it ends.

#![cfg(target_arch = "x86_64")]

use euc_math::{fp_environment, FpProblem};

const FTZ: u32 = 1 << 15;
const DAZ: u32 = 1 << 6;
const ROUND_DOWN: u32 = 0b01 << 13;
const ROUND_UP: u32 = 0b10 << 13;
const ROUND_TOWARD_ZERO: u32 = 0b11 << 13;

/// `fp_environment()` on a fresh thread with `bits` set in MXCSR.
fn with_mxcsr(bits: u32) -> Result<(), FpProblem> {
    std::thread::spawn(move || {
        #[allow(deprecated)]
        // SAFETY: reading and writing MXCSR only changes how this thread's SSE float
        // operations round and treat denormals; the thread ends straight after, and no
        // exception mask is changed, so no operation can trap.
        unsafe {
            use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
            let saved = _mm_getcsr();
            _mm_setcsr(saved | bits);
            let seen = fp_environment();
            _mm_setcsr(saved);
            seen
        }
    })
    .join()
    .unwrap()
}

#[test]
fn the_default_environment_passes() {
    assert_eq!(with_mxcsr(0), Ok(()));
}

#[test]
fn each_changed_mode_is_named() {
    assert_eq!(with_mxcsr(FTZ), Err(FpProblem::FlushToZero));
    assert_eq!(with_mxcsr(DAZ), Err(FpProblem::DenormalsAreZero));
    assert_eq!(with_mxcsr(FTZ | DAZ), Err(FpProblem::DenormalsAreZero));
    assert_eq!(with_mxcsr(ROUND_UP), Err(FpProblem::Rounding("up")));
    assert_eq!(with_mxcsr(ROUND_DOWN), Err(FpProblem::Rounding("down")));
    assert_eq!(
        with_mxcsr(ROUND_TOWARD_ZERO),
        Err(FpProblem::Rounding("toward zero"))
    );
}
