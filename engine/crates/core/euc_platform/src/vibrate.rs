//! A phone's vibration through the browser page's `navigator.vibrate` (INPUT-23), wasm32 only.
//! The Android browsers built on Chromium have it. Safari and Firefox do not, and the call is
//! skipped there. A browser also ignores it until the player has tapped the page, and while the
//! page is hidden.

use web_sys::js_sys::{global, Array, Function, Reflect};
use web_sys::wasm_bindgen::{JsCast, JsValue};

/// Plays `pattern_ms` on the page's navigator: milliseconds on, off, on and so on, in place of
/// what was playing. An empty pattern stops it. Says whether the browser took it.
pub(crate) fn vibrate(pattern_ms: &[u32]) -> bool {
    Reflect::get(&global(), &"navigator".into())
        .is_ok_and(|navigator| vibrate_on(&navigator, pattern_ms))
}

/// [`vibrate`] on a navigator, or a stand-in for one in a test.
pub(crate) fn vibrate_on(navigator: &JsValue, pattern_ms: &[u32]) -> bool {
    if !navigator.is_object() {
        return false;
    }
    let method = Reflect::get(navigator, &"vibrate".into());
    let Some(vibrate) = method.ok().and_then(|m| m.dyn_into::<Function>().ok()) else {
        return false;
    };
    let pattern: Array = pattern_ms.iter().map(|&ms| JsValue::from(ms)).collect();
    vibrate
        .call1(navigator, &pattern)
        .is_ok_and(|taken| taken.is_truthy())
}

#[cfg(test)]
mod web_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test;
    use web_sys::js_sys::Object;

    #[wasm_bindgen_test]
    fn the_page_is_asked_to_vibrate_with_the_pattern() {
        let navigator = Object::new();
        // Keeps what it was given on itself, as a method would see its navigator.
        let vibrate = Function::new_with_args("p", "this.got = p.join(); return true;");
        Reflect::set(&navigator, &"vibrate".into(), &vibrate).unwrap();
        let got = || Reflect::get(&navigator, &"got".into()).unwrap().as_string();
        assert!(vibrate_on(&navigator, &[40, 20, 60]));
        assert_eq!(got().as_deref(), Some("40,20,60"));
        assert!(vibrate_on(&navigator, &[]));
        assert_eq!(got().as_deref(), Some(""));
    }

    #[wasm_bindgen_test]
    fn a_browser_without_vibration_is_skipped() {
        assert!(!vibrate_on(&Object::new(), &[40]));
        assert!(!vibrate_on(&JsValue::UNDEFINED, &[40]));
        let throws = Object::new();
        let vibrate = Function::new_no_args("throw new Error('no');");
        Reflect::set(&throws, &"vibrate".into(), &vibrate).unwrap();
        assert!(!vibrate_on(&throws, &[40]));
        // Node's own navigator has none either.
        assert!(!vibrate(&[40]));
    }
}
