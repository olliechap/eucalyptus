//! The system clipboard (PLAT-07): a machine with no display gets an error, never a panic, and
//! where there is a display, text round-trips through the OS clipboard.

#![cfg(all(feature = "window", target_os = "linux"))]

use euc_platform::Clipboard;

const CHILD: &str = "EUC_CLIPBOARD_TEST_CHILD";

/// In a child process with neither `DISPLAY` nor `WAYLAND_DISPLAY`, opening the clipboard fails
/// with a clipboard error, and the in-memory one still works.
#[test]
#[cfg_attr(miri, ignore)]
fn clipboard_without_a_display_fails_cleanly() {
    if std::env::var_os(CHILD).is_some() {
        let err = Clipboard::open().unwrap_err();
        assert!(
            matches!(err, euc_platform::PlatformError::Clipboard(_)),
            "{err}"
        );
        let mut fallback = Clipboard::in_memory();
        fallback.set_text("kept").unwrap();
        assert_eq!(fallback.get_text().unwrap().as_deref(), Some("kept"));
        return;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "clipboard_without_a_display_fails_cleanly",
            "--exact",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .status()
        .unwrap();
    assert!(status.success(), "the child failed: {status}");
}

/// Where there is an X display, text set on the OS clipboard is read back. Skipped, saying so,
/// where there is none (CI containers).
#[test]
#[cfg_attr(miri, ignore)]
fn os_clipboard_round_trips() {
    if std::env::var_os("DISPLAY").is_none() {
        eprintln!("os_clipboard_round_trips: skipped, no DISPLAY");
        return;
    }
    let mut clipboard = Clipboard::open().unwrap();
    assert!(!clipboard.is_in_memory());
    clipboard.set_text("euc clipboard test").unwrap();
    assert_eq!(
        clipboard.get_text().unwrap().as_deref(),
        Some("euc clipboard test")
    );
}
