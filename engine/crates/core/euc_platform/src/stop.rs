//! A stop request from outside the process: SIGINT or SIGTERM, recorded in a flag that a
//! long-running tool polls (MCP-23 C16: `net-soak` closes its session and exits when asked).
//!
//! The handler only stores the signal's number in an atomic, which is async-signal-safe. It
//! sets no other signal: the crash handler's (`SIGSEGV`, `SIGBUS`, `SIGILL`, `SIGFPE`,
//! `SIGABRT`) are left as they are, whichever is installed first.
//!
//! Windows: not supported yet. [`install_stop_signals`] returns
//! [`PlatformError::Unsupported`], so a tool that needs it says so instead of running without
//! a way to stop cleanly.

use std::sync::atomic::{AtomicI32, Ordering};

use crate::PlatformError;

/// The signal that asked the process to stop, or 0.
static STOP: AtomicI32 = AtomicI32::new(0);

/// Why the process was asked to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopSignal {
    /// SIGINT (Ctrl+C).
    Interrupt,
    /// SIGTERM.
    Terminate,
}

impl StopSignal {
    /// The signal's number, for an exit status of 128 plus it.
    pub fn number(self) -> i32 {
        match self {
            Self::Interrupt => 2,
            Self::Terminate => 15,
        }
    }
}

/// Records SIGINT and SIGTERM in the stop flag from now on, instead of ending the process.
pub fn install_stop_signals() -> Result<(), PlatformError> {
    imp::install()
}

/// The stop request so far, if any.
pub fn stop_requested() -> Option<StopSignal> {
    match STOP.load(Ordering::Relaxed) {
        2 => Some(StopSignal::Interrupt),
        15 => Some(StopSignal::Terminate),
        _ => None,
    }
}

#[cfg(unix)]
mod imp {
    use std::sync::atomic::Ordering;

    use super::STOP;
    use crate::PlatformError;

    extern "C" fn record(signal: libc::c_int) {
        // Async-signal-safe: one atomic store, nothing else.
        let number = if signal == libc::SIGINT { 2 } else { 15 };
        STOP.store(number, Ordering::Relaxed);
    }

    pub(super) fn install() -> Result<(), PlatformError> {
        for signal in [libc::SIGINT, libc::SIGTERM] {
            // SAFETY: `sigaction` is given a zeroed struct with a valid plain handler that only
            // stores to an atomic, an empty mask and `SA_RESTART`, for SIGINT or SIGTERM only;
            // the old action is not needed. No crash signal is touched.
            let failed = unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = record as extern "C" fn(libc::c_int) as *const () as usize;
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(signal, &action, std::ptr::null_mut()) != 0
            };
            if failed {
                return Err(PlatformError::Unsupported(
                    "sigaction for SIGINT or SIGTERM failed",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(not(unix))]
mod imp {
    use crate::PlatformError;

    pub(super) fn install() -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported(
            "stop signals (SIGINT and SIGTERM) are not handled on this platform yet",
        ))
    }
}
