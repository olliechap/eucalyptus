//! Process environment writes. Since Rust 2024 `std::env::set_var` is `unsafe`: on most
//! platforms another thread reading the environment at the same moment (Rust code, or C code
//! calling `getenv`, such as a GPU driver loader) is undefined behaviour. No engine library code
//! writes the environment: a value a library needs is passed to it. [`set_startup_var`] is for
//! a program's `main`, before it starts a thread or loads a driver.

use std::ffi::OsStr;

/// Sets `key` to `value` for this process.
///
/// # Safety
///
/// No other thread may read or write the environment while this runs, Rust or C: call it from
/// a program's `main` before it starts any thread (the engine's job system, an audio or window
/// thread, a test harness's threads) and before it loads a GPU, audio or other native driver,
/// which may start threads of its own. Library code never calls it.
pub unsafe fn set_startup_var(key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) {
    // SAFETY: the caller upholds this function's contract: nothing else reads or writes the
    // environment while it runs.
    unsafe { std::env::set_var(key, value) };
}
