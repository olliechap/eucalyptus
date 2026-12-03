//! The crash handler writes diagnostics' report format (PLAT-02). Each case runs this test binary
//! again as a child that installs the handler and then crashes, and the parent reads the report.
//! The Unix cases (signals) and the Windows cases (exceptions, PLAT-21) are in `crash/`; each is
//! included at the top level, so a child is found by its test's plain name.

#[cfg(unix)]
include!("crash/unix.rs");

#[cfg(windows)]
include!("crash/windows.rs");
