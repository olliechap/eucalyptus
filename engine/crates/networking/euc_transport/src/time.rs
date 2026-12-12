//! Time as the sans-IO core sees it: a microsecond count passed in by the caller.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::{SystemTime, UNIX_EPOCH};
// std's `SystemTime::now` panics in a browser build; web-time reads the page's `Date.now()`
// (KERN-45).
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use web_time::{SystemTime, UNIX_EPOCH};

/// A point in time in microseconds. The core never reads a clock: callers pass `now` in.
///
/// Connect tokens carry Unix times, so an endpoint that accepts tokens from a backend must use
/// [`NetInstant::now`] (microseconds since the Unix epoch). Tests and simulations may start
/// from any value as long as tokens are minted on the same clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetInstant(pub u64);

impl NetInstant {
    pub const ZERO: NetInstant = NetInstant(0);

    pub const fn from_micros(us: u64) -> Self {
        Self(us)
    }

    pub const fn from_millis(ms: u64) -> Self {
        Self(ms.saturating_mul(1000))
    }

    pub const fn from_secs(s: u64) -> Self {
        Self(s.saturating_mul(1_000_000))
    }

    /// The wall clock as microseconds since the Unix epoch. Only the IO edge calls this.
    pub fn now() -> Self {
        let us = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_micros().min(u128::from(u64::MAX)) as u64)
            .unwrap_or(0);
        Self(us)
    }

    pub const fn as_micros(self) -> u64 {
        self.0
    }

    pub const fn as_secs(self) -> u64 {
        self.0 / 1_000_000
    }

    /// Microseconds since `earlier`, zero if `earlier` is later.
    pub const fn since(self, earlier: NetInstant) -> u64 {
        self.0.saturating_sub(earlier.0)
    }

    pub const fn add_micros(self, us: u64) -> Self {
        Self(self.0.saturating_add(us))
    }

    pub const fn add_millis(self, ms: u64) -> Self {
        self.add_micros(ms.saturating_mul(1000))
    }

    /// The low 16 bits of the time in quarter milliseconds, as packets carry it.
    pub const fn quarter_ms_u16(self) -> u16 {
        ((self.0 / 250) & 0xffff) as u16
    }
}
