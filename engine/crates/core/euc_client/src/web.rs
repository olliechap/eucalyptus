//! The browser build's (wasm32) console: a page has no stderr, so the client's errors and a
//! panic's message go to the console, where a player or a developer sees them.

use std::sync::Once;

/// Writes `message` to the browser's console as a warning: the client goes on after it.
pub(crate) fn warn(message: &str) {
    web_sys::console::warn_1(&message.into());
}

/// Writes `message` to the browser's console as an error: the game has stopped.
pub(crate) fn error(message: &str) {
    web_sys::console::error_1(&message.into());
}

/// Sends panic messages to the browser's console, once per page.
pub(crate) fn install_panic_hook() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| error(&info.to_string())));
    });
}

/// The page's `<canvas id="euc-canvas">`, when it has one.
pub(crate) fn page_canvas() -> Option<web_sys::HtmlCanvasElement> {
    use wasm_bindgen::JsCast;
    web_sys::window()?
        .document()?
        .get_element_by_id("euc-canvas")?
        .dyn_into()
        .ok()
}
