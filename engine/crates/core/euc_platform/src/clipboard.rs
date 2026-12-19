//! The system clipboard, text only (PLAT-07, `reviews/plat07-ruling.md`).
//!
//! On the desktop, with the `window` feature, [`Clipboard::open`] reaches the OS clipboard through
//! `arboard` (Windows, macOS, and X11, which Wayland sessions reach through XWayland). Keep one
//! [`Clipboard`] for the session: on X11 it owns the thread that serves what was copied.
//! [`Clipboard::in_memory`] holds text in the process, for headless runs, tests and a machine
//! with no display. In a browser, `set_text` hands the text to the page's
//! `navigator.clipboard.writeText` and `get_text` has nothing to read (paste in a browser is
//! PLAT-42).

use crate::PlatformError;

/// The system clipboard, or an in-process one.
pub struct Clipboard {
    backend: Backend,
}

enum Backend {
    Memory(Option<String>),
    #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
    Os(Box<arboard::Clipboard>),
    #[cfg(target_arch = "wasm32")]
    Page {
        warned: bool,
    },
}

impl std::fmt::Debug for Clipboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match &self.backend {
            Backend::Memory(_) => "memory",
            #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
            Backend::Os(_) => "os",
            #[cfg(target_arch = "wasm32")]
            Backend::Page { .. } => "page",
        };
        f.debug_struct("Clipboard").field("backend", &kind).finish()
    }
}

impl Clipboard {
    /// The system clipboard. Without a display (no `DISPLAY` on Linux, say), or in a build
    /// without the `window` feature, it is an error, never a panic: fall back to
    /// [`Clipboard::in_memory`].
    pub fn open() -> Result<Self, PlatformError> {
        #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
        {
            arboard::Clipboard::new()
                .map(|clipboard| Self {
                    backend: Backend::Os(Box::new(clipboard)),
                })
                .map_err(|e| PlatformError::Clipboard(e.to_string()))
        }
        #[cfg(target_arch = "wasm32")]
        {
            Ok(Self {
                backend: Backend::Page { warned: false },
            })
        }
        #[cfg(not(any(feature = "window", target_arch = "wasm32")))]
        {
            Err(PlatformError::Clipboard(
                "this build has no system clipboard (euc_platform's `window` feature is off)"
                    .into(),
            ))
        }
    }

    /// A clipboard held in this process: what is set is what is got.
    pub fn in_memory() -> Self {
        Self {
            backend: Backend::Memory(None),
        }
    }

    /// Whether this is the in-process clipboard.
    pub fn is_in_memory(&self) -> bool {
        matches!(self.backend, Backend::Memory(_))
    }

    /// The clipboard's text: `None` when it holds no text (empty, or an image). In a browser,
    /// always `None` (PLAT-42).
    pub fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        match &mut self.backend {
            Backend::Memory(text) => Ok(text.clone()),
            #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
            Backend::Os(clipboard) => match clipboard.get_text() {
                Ok(text) => Ok(Some(text)),
                Err(arboard::Error::ContentNotAvailable) => Ok(None),
                Err(e) => Err(PlatformError::Clipboard(e.to_string())),
            },
            #[cfg(target_arch = "wasm32")]
            Backend::Page { .. } => Ok(None),
        }
    }

    /// Puts `text` on the clipboard. In a browser the page writes it as it can, inside the key
    /// press that asked for it; a page without the clipboard API logs once and goes on.
    pub fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        match &mut self.backend {
            Backend::Memory(held) => {
                *held = Some(text.to_owned());
                Ok(())
            }
            #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
            Backend::Os(clipboard) => clipboard
                .set_text(text)
                .map_err(|e| PlatformError::Clipboard(e.to_string())),
            #[cfg(target_arch = "wasm32")]
            Backend::Page { warned } => {
                if page::write_text(text).is_err() && !*warned {
                    *warned = true;
                    web_sys::console::warn_1(
                        &"euc: the page has no clipboard (navigator.clipboard): copied text stays in the game"
                            .into(),
                    );
                }
                Ok(())
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod page {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        /// `navigator.clipboard.writeText(text)`: a promise the client does not wait for.
        #[wasm_bindgen(catch, js_namespace = ["navigator", "clipboard"], js_name = writeText)]
        fn write_text_js(text: &str) -> Result<JsValue, JsValue>;
    }

    pub(super) fn write_text(text: &str) -> Result<(), JsValue> {
        write_text_js(text).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_clipboard_round_trips() {
        let mut clipboard = Clipboard::in_memory();
        assert!(clipboard.is_in_memory());
        assert_eq!(clipboard.get_text().unwrap(), None);
        clipboard.set_text("héllo, 世界").unwrap();
        assert_eq!(
            clipboard.get_text().unwrap().as_deref(),
            Some("héllo, 世界")
        );
        clipboard.set_text("").unwrap();
        assert_eq!(clipboard.get_text().unwrap().as_deref(), Some(""));
    }
}
