//! The browser page a web build (wasm32) runs in: fullscreen and pointer lock, which a browser
//! grants only during a player's gesture (a click or a key press) and takes back when the player
//! presses Esc.
//!
//! [`PageRequests`] keeps what the game wants and says what to ask for at the next gesture; it is
//! plain bookkeeping on every target, so its rules are tested natively. The calls that reach the
//! browser ([`set_fullscreen`], [`is_fullscreen`], [`set_pointer_lock`], [`pointer_locked`]) exist
//! on wasm32 with the `window` feature, and catch a refusal, so the console stays clean.

/// What to ask the browser for during a gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GestureAsk {
    pub pointer_lock: bool,
    pub fullscreen: bool,
}

/// Fullscreen and pointer lock as the game wants them, against what the page holds.
#[derive(Clone, Debug, Default)]
pub struct PageRequests {
    fullscreen: bool,
    pointer_lock: bool,
    /// The page was seen in fullscreen since the game last asked for it.
    seen_fullscreen: bool,
}

impl PageRequests {
    /// Wants fullscreen, or not. Asking again for what is already wanted changes nothing.
    pub fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen != on {
            self.fullscreen = on;
            self.seen_fullscreen = false;
        }
    }

    /// Wants the pointer locked (mouse look), or not.
    pub fn set_pointer_lock(&mut self, on: bool) {
        self.pointer_lock = on;
    }

    pub fn fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub fn pointer_lock(&self) -> bool {
        self.pointer_lock
    }

    /// The page's fullscreen now. A fullscreen the browser ended (the player pressed Esc) is no
    /// longer wanted, so the next click does not put the page back.
    pub fn observe_fullscreen(&mut self, now: bool) {
        if self.seen_fullscreen && !now {
            self.fullscreen = false;
        }
        self.seen_fullscreen = now;
    }

    /// During a gesture, with what the page holds now: each thing wanted and not held. A lost
    /// pointer lock is asked for again, as a game resumes mouse look on a click. Pointer lock
    /// comes first, since entering fullscreen uses up the gesture.
    pub fn gesture(&mut self, fullscreen_now: bool, locked_now: bool) -> GestureAsk {
        self.observe_fullscreen(fullscreen_now);
        GestureAsk {
            pointer_lock: self.pointer_lock && !locked_now,
            fullscreen: self.fullscreen && !fullscreen_now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: GestureAsk = GestureAsk {
        pointer_lock: false,
        fullscreen: false,
    };

    #[test]
    fn a_request_before_a_gesture_is_asked_at_the_next_one() {
        let mut page = PageRequests::default();
        assert_eq!(page.gesture(false, false), NOTHING, "nothing wanted yet");
        // Asked at start, outside any gesture: the browser refused both.
        page.set_pointer_lock(true);
        page.set_fullscreen(true);
        assert_eq!(
            page.gesture(false, false),
            GestureAsk {
                pointer_lock: true,
                fullscreen: true
            }
        );
        // Granted: the next gesture asks for nothing.
        assert_eq!(page.gesture(true, true), NOTHING);
    }

    #[test]
    fn fullscreen_the_player_left_is_not_asked_again() {
        let mut page = PageRequests::default();
        page.set_fullscreen(true);
        page.observe_fullscreen(true);
        // Esc: the browser leaves fullscreen.
        page.observe_fullscreen(false);
        assert!(!page.fullscreen());
        assert_eq!(page.gesture(false, false), NOTHING);
        // Asking again for what is already wanted does not forget what was seen.
        page.set_fullscreen(true);
        page.observe_fullscreen(true);
        page.set_fullscreen(true);
        assert_eq!(page.gesture(false, false), NOTHING, "left with Esc again");
        // A new ask after leaving is asked at the next gesture.
        page.set_fullscreen(true);
        assert!(page.gesture(false, false).fullscreen);
    }

    #[test]
    fn a_lost_pointer_lock_is_asked_again_at_the_next_gesture() {
        let mut page = PageRequests::default();
        page.set_pointer_lock(true);
        assert_eq!(page.gesture(false, true), NOTHING, "held");
        // Esc let the lock go; the game still wants mouse look, so a click takes it back.
        assert!(page.gesture(false, false).pointer_lock);
        page.set_pointer_lock(false);
        assert_eq!(page.gesture(false, false), NOTHING);
    }

    #[test]
    fn nothing_held_is_asked_again() {
        let mut page = PageRequests::default();
        page.set_fullscreen(true);
        page.set_pointer_lock(true);
        assert_eq!(page.gesture(true, true), NOTHING);
        assert!(page.fullscreen() && page.pointer_lock());
        // A fullscreen not yet seen (the request still on its way) stays wanted.
        let mut page = PageRequests::default();
        page.set_fullscreen(true);
        page.observe_fullscreen(false);
        assert!(page.fullscreen());
    }
}

#[cfg(all(target_arch = "wasm32", feature = "window"))]
pub(crate) use web::canvas_css_size;
#[cfg(all(target_arch = "wasm32", feature = "window"))]
pub use web::{is_fullscreen, pointer_locked, set_fullscreen, set_pointer_lock};

#[cfg(all(target_arch = "wasm32", feature = "window"))]
mod web {
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen::{JsCast, JsValue};
    use winit::platform::web::WindowExtWebSys;
    use winit::window::{Fullscreen, Window};

    #[wasm_bindgen]
    extern "C" {
        /// The canvas, for `requestPointerLock` as browsers have it now: it returns a promise
        /// (older ones return nothing), which web-sys's binding drops unhandled.
        type LockTarget;
        #[wasm_bindgen(method, js_name = requestPointerLock)]
        fn request_pointer_lock(this: &LockTarget) -> JsValue;

        /// A promise, for its `catch`.
        type Refusable;
        #[wasm_bindgen(method, js_name = catch)]
        fn on_refusal(this: &Refusable, handler: &Closure<dyn FnMut(JsValue)>) -> JsValue;
    }

    thread_local! {
        /// Takes a refused request, so the browser logs no unhandled rejection.
        static IGNORE_REFUSAL: Closure<dyn FnMut(JsValue)> = Closure::new(|_: JsValue| {});
    }

    fn document() -> Option<web_sys::Document> {
        web_sys::window()?.document()
    }

    /// The canvas's CSS box, in CSS pixels.
    pub(crate) fn canvas_css_size(window: &Window) -> Option<[f64; 2]> {
        let rect = window.canvas()?.get_bounding_client_rect();
        Some([rect.width(), rect.height()])
    }

    /// Asks the browser to show the canvas fullscreen, or leaves fullscreen. Entering is granted
    /// only during a player's gesture; a refusal is caught.
    pub fn set_fullscreen(window: &Window, on: bool) {
        if on {
            // winit catches the request's refusal itself.
            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
        } else if is_fullscreen(window) {
            // Leaving when not fullscreen would reject unhandled.
            window.set_fullscreen(None);
        }
    }

    /// Whether the canvas is fullscreen now.
    pub fn is_fullscreen(window: &Window) -> bool {
        window.fullscreen().is_some()
    }

    /// Asks the browser to lock the pointer to the canvas (hidden, motion as deltas), or lets it
    /// go. Locking is granted only during a player's gesture; a refusal is caught.
    pub fn set_pointer_lock(window: &Window, on: bool) {
        if !on {
            if pointer_locked(window)
                && let Some(document) = document()
            {
                document.exit_pointer_lock();
            }
            return;
        }
        let Some(canvas) = window.canvas() else {
            return;
        };
        let request = canvas.unchecked_ref::<LockTarget>().request_pointer_lock();
        if request.is_object() {
            IGNORE_REFUSAL.with(|ignore| {
                let _ = request.unchecked_ref::<Refusable>().on_refusal(ignore);
            });
        }
    }

    /// Whether the canvas holds the pointer lock now.
    pub fn pointer_locked(window: &Window) -> bool {
        let (Some(document), Some(canvas)) = (document(), window.canvas()) else {
            return false;
        };
        let canvas: &web_sys::Element = &canvas;
        document.pointer_lock_element().as_ref() == Some(canvas)
    }
}
