//! Process environment writes. Since Rust 2024 `std::env::set_var` is `unsafe`: on most
//! platforms another thread reading the environment at the same moment (Rust code or C code
//! calling `getenv`) is undefined behaviour. The engine writes the environment in two places
//! only, through [`set_startup_var`]: once before the first GPU device is made, and in tests for
//! variables nothing else in the process reads.

use std::ffi::OsStr;

/// Sets `key` to `value` for this process. Call it only before other threads read the
/// environment: during start-up, or in a test for a variable only that test reads.
pub fn set_startup_var(key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) {
    // SAFETY: callers keep to the contract above, the rule Rust 2021 code followed without the
    // keyword: the engine's two uses run before the GPU loader or any other reader starts
    // (`euc_rhi`'s software fallback, under a `OnceLock` ahead of instance creation) or set a
    // variable no other thread reads (tests).
    unsafe { std::env::set_var(key, value) };
}
