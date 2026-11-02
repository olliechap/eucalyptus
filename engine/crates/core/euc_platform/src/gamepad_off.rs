//! The SDL gamepad backend where it is not built: without the `gamepads` feature, and on macOS
//! (PLAT-13). It never starts, so [`crate::RawInput`] runs headless, or the client falls back to
//! gilrs, and [`crate::RawInput::backend_error`] says why.

use crate::pad_map::PadLink;

/// Never starts.
pub(crate) fn start(_capacity: usize) -> Result<PadLink, String> {
    if cfg!(all(feature = "gamepads", target_os = "macos")) {
        Err("the SDL backend is not built on macOS (PLAT-13)".into())
    } else if cfg!(feature = "gamepads") {
        Err("the SDL backend is not built for this OS".into())
    } else {
        Err("native gamepads: euc_platform was built without the `gamepads` feature".into())
    }
}
