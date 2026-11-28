//! What tells one kind of cooking host from another, for [`crate::Determinism::PerHost`] steps
//! (APIPE-30): the target triple, with the C runtime, and a fingerprint of the host's maths.
//!
//! A per-host step's output may differ between hosts only through floating-point code whose
//! results the platform decides: the C library's maths functions, and the code the compiler
//! picked for this target. Two hosts with the same triple and the same fingerprint are taken to
//! cook the same bytes; [`crate::StepRunner`] puts [`host_tag`] in every per-host step's key, so
//! a shared cache never serves one host's per-host output to another.

use std::sync::OnceLock;

/// The target this process runs on, as architecture, OS and C runtime (`x86_64-linux-gnu`).
/// The C runtime is part of it because a gnu and a musl build on one architecture link
/// different maths libraries. A target with no C runtime in its name says `none`.
pub fn host_triple() -> String {
    let env = if cfg!(target_env = "gnu") {
        "gnu"
    } else if cfg!(target_env = "musl") {
        "musl"
    } else if cfg!(target_env = "msvc") {
        "msvc"
    } else if cfg!(target_env = "uclibc") {
        "uclibc"
    } else if cfg!(target_env = "newlib") {
        "newlib"
    } else if cfg!(target_env = "ohos") {
        "ohos"
    } else if cfg!(target_env = "sgx") {
        "sgx"
    } else if cfg!(target_env = "p1") {
        "p1"
    } else if cfg!(target_env = "p2") {
        "p2"
    } else {
        "none"
    };
    format!("{}-{}-{env}", std::env::consts::ARCH, std::env::consts::OS)
}

/// Inputs per function in [`host_math_fingerprint`].
const HOST_MATH_INPUTS: u32 = 257;

/// What [`host_math_fingerprint`] hashes first, so a change to the set below changes every
/// fingerprint and with it every per-host key.
const HOST_MATH_DOMAIN: &[u8] = b"euc_ddc host math v1";

/// The platform functions [`host_math_fingerprint`] covers, each in `f32` and `f64`: the libm
/// calls a geometry, lighting or signal cook is most likely to make.
pub const HOST_MATH_FUNCTIONS: [&str; 15] = [
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "exp", "exp2", "ln", "log2", "log10",
    "powf", "cbrt", "hypot",
];

/// A fingerprint of this host's maths: the bit patterns of [`HOST_MATH_FUNCTIONS`] in `f32` and
/// `f64` over fixed inputs, hashed with BLAKE3. Two hosts whose maths library rounds any of them
/// differently get different fingerprints. It needs no feature and no codec, so every build
/// has one.
///
/// The inputs pass through [`std::hint::black_box`], so the compiler cannot fold the calls at
/// build time with the build machine's maths: the fingerprint is the running host's.
pub fn host_math_fingerprint() -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(HOST_MATH_DOMAIN);
    for i in 0..HOST_MATH_INPUTS {
        let unit = std::hint::black_box(f64::from(i) / f64::from(HOST_MATH_INPUTS - 1));
        for value in math_f64(unit) {
            hasher.update(&value.to_bits().to_le_bytes());
        }
        // Single precision rounds in its own libm entry points (sinf, cosf, ...).
        #[allow(clippy::cast_possible_truncation)]
        for value in math_f32(unit as f32) {
            hasher.update(&value.to_bits().to_le_bytes());
        }
    }
    *hasher.finalize().as_bytes()
}

/// [`HOST_MATH_FUNCTIONS`] in `f64` at `unit` in `0..=1`, spread over each function's range.
fn math_f64(unit: f64) -> [f64; 15] {
    let angle = unit * 400.0 - 200.0;
    let signed = unit * 2.0 - 1.0;
    let positive = 1e-6 + unit * 1e4;
    [
        angle.sin(),
        angle.cos(),
        (unit * 3.0 - 1.5).tan(),
        signed.asin(),
        signed.acos(),
        (unit * 200.0 - 100.0).atan(),
        signed.atan2(1.0 - unit * 3.0),
        (unit * 80.0 - 40.0).exp(),
        (unit * 120.0 - 60.0).exp2(),
        positive.ln(),
        positive.log2(),
        positive.log10(),
        (1e-3 + unit * 50.0).powf(unit * 8.0 - 4.0),
        (unit * 2e3 - 1e3).cbrt(),
        (unit * 7.0 - 3.0).hypot(unit * 1e3),
    ]
}

/// [`HOST_MATH_FUNCTIONS`] in `f32` at `unit` in `0..=1`, the same spread as [`math_f64`].
fn math_f32(unit: f32) -> [f32; 15] {
    let angle = unit * 400.0 - 200.0;
    let signed = unit * 2.0 - 1.0;
    let positive = 1e-6 + unit * 1e4;
    [
        angle.sin(),
        angle.cos(),
        (unit * 3.0 - 1.5).tan(),
        signed.asin(),
        signed.acos(),
        (unit * 200.0 - 100.0).atan(),
        signed.atan2(1.0 - unit * 3.0),
        (unit * 80.0 - 40.0).exp(),
        (unit * 120.0 - 60.0).exp2(),
        positive.ln(),
        positive.log2(),
        positive.log10(),
        (1e-3 + unit * 50.0).powf(unit * 8.0 - 4.0),
        (unit * 2e3 - 1e3).cbrt(),
        (unit * 7.0 - 3.0).hypot(unit * 1e3),
    ]
}

/// [`host_math_fingerprint`] in lowercase hex; computed once per process.
pub fn host_math_hex() -> &'static str {
    static HEX: OnceLock<String> = OnceLock::new();
    HEX.get_or_init(|| {
        host_math_fingerprint()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    })
}

/// The tag a [`crate::StepRunner`] puts in every per-host step's key unless it is given another:
/// `"<triple>; math <fingerprint hex>"`, computed once per process.
pub fn host_tag() -> &'static [u8] {
    static TAG: OnceLock<String> = OnceLock::new();
    TAG.get_or_init(|| format!("{}; math {}", host_triple(), host_math_hex()))
        .as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_triple_names_architecture_os_and_c_runtime() {
        let triple = host_triple();
        let parts: Vec<&str> = triple.split('-').collect();
        assert_eq!(parts.len(), 3, "{triple}");
        assert_eq!(parts[0], std::env::consts::ARCH);
        assert_eq!(parts[1], std::env::consts::OS);
        if cfg!(target_env = "gnu") {
            assert_eq!(parts[2], "gnu");
        }
        if cfg!(target_env = "musl") {
            assert_eq!(parts[2], "musl");
        }
    }

    #[test]
    fn the_fingerprint_is_real_and_stable_in_process() {
        let hex = host_math_hex();
        assert_eq!(hex.len(), 64);
        assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()), "{hex}");
        assert_ne!(hex, "none");
        assert_eq!(host_math_fingerprint(), host_math_fingerprint());
        // Every input gives a finite value, so no NaN payload decides the hash.
        for i in 0..HOST_MATH_INPUTS {
            let unit = f64::from(i) / f64::from(HOST_MATH_INPUTS - 1);
            assert!(
                math_f64(unit).iter().all(|v| v.is_finite()),
                "f64 at {unit}"
            );
            #[allow(clippy::cast_possible_truncation)]
            let single = math_f32(unit as f32);
            assert!(single.iter().all(|v| v.is_finite()), "f32 at {unit}");
        }
    }

    #[test]
    fn the_tag_is_the_full_triple_and_the_fingerprint() {
        let tag = std::str::from_utf8(host_tag()).unwrap();
        assert_eq!(tag, format!("{}; math {}", host_triple(), host_math_hex()));
        assert!(!tag.ends_with("math none"), "{tag}");
    }
}
