//! Prediction and lag compensation (`euc_netcode`).
//!
//! Built so far (NETC-01): [`ClockSync`], the client's clock controller, which steers the
//! predicted lead by time dilation from the server's [`ServerTimingReport`] and owns the predicted
//! tick, and the report's bit-packed codec. Everything else in the module spec is still to come.

mod clock;
mod report;

pub use clock::{ClockSync, ClockSyncConfig, PredictedStep, ReportOutcome, RESYNC_ERROR_MS};
pub use report::{
    ServerTimingReport, MAX_WIRE_TICK, TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION,
};

/// Errors from netcode.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NetcodeError {
    /// A server timing report that is truncated, out of range or badly padded.
    #[error("malformed server timing report: {0}")]
    MalformedTimingReport(&'static str),
    /// Only 60 Hz is supported until the tick-rate handshake exists (128 Hz is P6).
    #[error("unsupported tick rate {0} Hz: clock sync runs at 60 Hz")]
    UnsupportedTickRate(u32),
}

/// The furthest ahead of the server a client's input may be, in whole ticks:
/// `⌊max_lead_ms × tick_hz / 1000⌋` (`netcode.max_lead_ms`). Clock sync holds the client inside
/// it, and the server's input window (NETC-02) drops inputs beyond it.
pub fn max_lead_ticks(max_lead_ms: u32, tick_hz: u32) -> u64 {
    u64::from(max_lead_ms) * u64::from(tick_hz) / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_lead_ticks_floors() {
        assert_eq!(max_lead_ticks(300, 60), 18);
        assert_eq!(max_lead_ticks(50, 60), 3);
        assert_eq!(max_lead_ticks(1000, 128), 128);
        assert_eq!(max_lead_ticks(0, 60), 0);
        assert_eq!(max_lead_ticks(u32::MAX, u32::MAX), 18_446_744_065_119_617);
    }
}
