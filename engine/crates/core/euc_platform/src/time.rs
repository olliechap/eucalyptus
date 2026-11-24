//! The wall clock for every target: [`Instant`] and [`SystemTime`] are std's own on native, and
//! read the page's `performance.now()` and `Date.now()` in a browser build (wasm32), where
//! std's panic. Client code that measures real time uses these, so it runs in a browser too.
//! Sim code still reads time from `euc_kernel` (README rule 7).

pub use web_time::{Duration, Instant, SystemTime, SystemTimeError, UNIX_EPOCH};
