//! The browser page a web build (wasm32) runs in: fullscreen and pointer lock, which a browser
//! grants only during a player's gesture (a click or a key press) and takes back when the player
//! presses Esc.
//!
//! [`PageRequests`] keeps what the game wants and says what to ask for at the next gesture; it is
//! plain bookkeeping on every target, so its rules are tested natively. The calls that reach the
//! browser (`set_fullscreen`, `is_fullscreen`, `set_pointer_lock`, `pointer_locked`) exist
//! on wasm32 with the `window` feature, and catch a refusal, so the console stays clean.
//!
//! The page can also be hidden (another tab, a minimised browser, a phone's home screen) and
//! shown again (PLAT-38): on wasm32 `PageWatch` turns the browser's `visibilitychange`,
//! `pagehide` and `pageshow` into [`PageEvent`]s, and cancels the browser's context menu over
//! the canvas so a right-button hold reaches the game. [`PagePause`] is the bookkeeping that
//! says when a game is paused, tested natively.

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

/// The page was hidden or shown again (PLAT-38).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageEvent {
    Hidden,
    Shown,
}

/// Whether a web game is paused because its page is hidden (PLAT-38). The browser's events come
/// in any number (`pagehide` after `visibilitychange`, `pageshow` on a page that was never
/// hidden); this keeps the one change they make. Paused, a client holds its sound and its frame
/// clock, and starts the clock afresh when the page is shown, so the hidden time is never
/// caught up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagePause {
    pause_when_hidden: bool,
    hidden: bool,
}

impl PagePause {
    /// A page that is shown; `pause_when_hidden` false keeps the game running while it is
    /// hidden (the browser still stops its animation frames).
    pub fn new(pause_when_hidden: bool) -> Self {
        Self {
            pause_when_hidden,
            hidden: false,
        }
    }

    /// Applies an event. Returns it when it changed whether the page is hidden, `None` for a
    /// repeat.
    pub fn apply(&mut self, event: PageEvent) -> Option<PageEvent> {
        let hidden = event == PageEvent::Hidden;
        if hidden == self.hidden {
            return None;
        }
        self.hidden = hidden;
        Some(event)
    }

    /// Whether the game pauses while its page is hidden.
    pub fn pauses(&self) -> bool {
        self.pause_when_hidden
    }

    /// Whether the page is hidden now.
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Hidden, with pausing on: the game's sound and clock hold.
    pub fn paused(&self) -> bool {
        self.pause_when_hidden && self.hidden
    }

    /// A frame's seconds: `dt` while playing, 0 while paused, so the clock holds.
    pub fn frame_dt(&self, dt: f32) -> f32 {
        if self.paused() {
            0.0
        } else {
            dt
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

    #[test]
    fn page_events_change_the_pause_once() {
        let mut page = PagePause::new(true);
        assert!(!page.paused());
        assert_eq!(page.apply(PageEvent::Shown), None, "never hidden");
        assert_eq!(page.apply(PageEvent::Hidden), Some(PageEvent::Hidden));
        // pagehide after visibilitychange.
        assert_eq!(page.apply(PageEvent::Hidden), None);
        assert!(page.paused() && page.hidden());
        assert_eq!(page.frame_dt(0.5), 0.0, "the clock holds");
        assert_eq!(page.apply(PageEvent::Shown), Some(PageEvent::Shown));
        assert_eq!(page.frame_dt(0.5), 0.5);
        // A game that keeps running while hidden.
        let mut running = PagePause::new(false);
        assert_eq!(running.apply(PageEvent::Hidden), Some(PageEvent::Hidden));
        assert!(running.hidden() && !running.paused());
        assert_eq!(running.frame_dt(0.5), 0.5);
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

#[cfg(target_arch = "wasm32")]
pub use watch::PageWatch;

/// The browser's page events, on wasm32 (PLAT-38).
#[cfg(target_arch = "wasm32")]
mod watch {
    use std::cell::RefCell;
    use std::rc::Rc;

    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::js_sys::Reflect;
    use web_sys::{Event, EventTarget};

    use super::PageEvent;

    struct Listener {
        target: EventTarget,
        kind: &'static str,
        capture: bool,
        closure: Closure<dyn FnMut(Event)>,
    }

    /// Watches a page for being hidden and shown, and cancels the browser's context menu over
    /// the game's canvas. Its listeners go when it is dropped.
    ///
    /// The document's `visibilitychange` gives [`PageEvent::Hidden`] or [`PageEvent::Shown`] by
    /// `document.hidden`; the window's `pagehide` gives `Hidden` (a page put in the back-forward
    /// cache, or a phone browser that skips `visibilitychange`) and `pageshow` gives `Shown`
    /// when the document is not hidden. Each event is queued for [`PageWatch::take`] and calls
    /// `wake`, which a client points at its event loop, since a hidden page draws no frames.
    ///
    /// `contextmenu` on the canvas is cancelled, so a right-button hold reaches the game, unless
    /// `context_menu` is true: then the listener, which runs in the capture phase ahead of the
    /// canvas's other listeners, stops the event reaching them, and the browser shows its menu.
    pub struct PageWatch {
        events: Rc<RefCell<Vec<PageEvent>>>,
        document: EventTarget,
        listeners: Vec<Listener>,
    }

    impl PageWatch {
        /// Watches the page's own document and window, and `canvas`. `None` outside a page
        /// (a worker, node).
        pub fn start(
            canvas: &EventTarget,
            context_menu: bool,
            wake: impl Fn() + 'static,
        ) -> Option<Self> {
            let window = web_sys::window()?;
            let document = window.document()?;
            Some(Self::on(&document, &window, canvas, context_menu, wake))
        }

        /// Watches these targets: the page's document, its window and the canvas, or stand-ins
        /// for them in a test.
        pub fn on(
            document: &EventTarget,
            window: &EventTarget,
            canvas: &EventTarget,
            context_menu: bool,
            wake: impl Fn() + 'static,
        ) -> Self {
            let events = Rc::new(RefCell::new(Vec::new()));
            let wake: Rc<dyn Fn()> = Rc::new(wake);
            let mut watch = Self {
                events: Rc::clone(&events),
                document: document.clone(),
                listeners: Vec::new(),
            };
            let raise = |event: Option<PageEvent>| {
                let events = Rc::clone(&events);
                let wake = Rc::clone(&wake);
                let document = document.clone();
                move |_: Event| {
                    let event = event.unwrap_or(if hidden(&document) {
                        PageEvent::Hidden
                    } else {
                        PageEvent::Shown
                    });
                    if event == PageEvent::Shown && hidden(&document) {
                        return;
                    }
                    events.borrow_mut().push(event);
                    wake();
                }
            };
            watch.listen(document, "visibilitychange", false, raise(None));
            watch.listen(window, "pagehide", false, raise(Some(PageEvent::Hidden)));
            watch.listen(window, "pageshow", false, raise(Some(PageEvent::Shown)));
            watch.listen(canvas, "contextmenu", true, move |event: Event| {
                if context_menu {
                    event.stop_immediate_propagation();
                } else {
                    event.prevent_default();
                }
            });
            watch
        }

        fn listen(
            &mut self,
            target: &EventTarget,
            kind: &'static str,
            capture: bool,
            handler: impl FnMut(Event) + 'static,
        ) {
            let closure = Closure::<dyn FnMut(Event)>::new(handler);
            // An EventTarget takes any listener; a refusal would only be a dead target.
            let _ = target.add_event_listener_with_callback_and_bool(
                kind,
                closure.as_ref().unchecked_ref(),
                capture,
            );
            self.listeners.push(Listener {
                target: target.clone(),
                kind,
                capture,
                closure,
            });
        }

        /// The events since the last call, oldest first.
        pub fn take(&self) -> Vec<PageEvent> {
            std::mem::take(&mut *self.events.borrow_mut())
        }

        /// Whether the document is hidden now (`document.hidden`).
        pub fn hidden_now(&self) -> bool {
            hidden(&self.document)
        }
    }

    impl Drop for PageWatch {
        fn drop(&mut self) {
            for listener in &self.listeners {
                let _ = listener
                    .target
                    .remove_event_listener_with_callback_and_bool(
                        listener.kind,
                        listener.closure.as_ref().unchecked_ref(),
                        listener.capture,
                    );
            }
        }
    }

    fn hidden(document: &EventTarget) -> bool {
        Reflect::get(document, &JsValue::from_str("hidden"))
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }
}

/// Browser tests, on stand-ins for the page in node (`xtask wasm-test`).
#[cfg(all(test, target_arch = "wasm32"))]
mod web_tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_test::wasm_bindgen_test;
    use web_sys::js_sys::Reflect;
    use web_sys::{Event, EventInit, EventTarget};

    use super::{PageEvent, PageWatch};

    struct Page {
        document: EventTarget,
        window: EventTarget,
        canvas: EventTarget,
    }

    impl Page {
        fn new() -> Self {
            Self {
                document: EventTarget::new().unwrap(),
                window: EventTarget::new().unwrap(),
                canvas: EventTarget::new().unwrap(),
            }
        }

        fn set_hidden(&self, hidden: bool) {
            Reflect::set(
                &self.document,
                &"hidden".into(),
                &JsValue::from_bool(hidden),
            )
            .unwrap();
        }

        fn watch(&self, context_menu: bool, wakes: &Rc<Cell<u32>>) -> PageWatch {
            let wakes = Rc::clone(wakes);
            PageWatch::on(
                &self.document,
                &self.window,
                &self.canvas,
                context_menu,
                move || wakes.set(wakes.get() + 1),
            )
        }
    }

    fn fire(target: &EventTarget, kind: &str) -> Event {
        let init = EventInit::new();
        init.set_cancelable(true);
        let event = Event::new_with_event_init_dict(kind, &init).unwrap();
        target.dispatch_event(&event).unwrap();
        event
    }

    #[wasm_bindgen_test]
    fn hidden_and_shown_raise_page_events() {
        let page = Page::new();
        let wakes = Rc::new(Cell::new(0));
        let watch = page.watch(false, &wakes);
        page.set_hidden(true);
        fire(&page.document, "visibilitychange");
        fire(&page.window, "pagehide");
        assert!(watch.hidden_now());
        assert_eq!(watch.take(), [PageEvent::Hidden, PageEvent::Hidden]);
        // A pageshow while still hidden (restored to a background tab) is not shown.
        fire(&page.window, "pageshow");
        page.set_hidden(false);
        fire(&page.document, "visibilitychange");
        fire(&page.window, "pageshow");
        assert_eq!(watch.take(), [PageEvent::Shown, PageEvent::Shown]);
        assert_eq!(wakes.get(), 4, "every raised event wakes the loop");
        // Dropped, it listens no more.
        drop(watch);
        fire(&page.document, "visibilitychange");
        assert_eq!(wakes.get(), 4);
    }

    #[wasm_bindgen_test]
    fn the_context_menu_is_cancelled_over_the_canvas() {
        let page = Page::new();
        let wakes = Rc::new(Cell::new(0));
        let watch = page.watch(false, &wakes);
        assert!(fire(&page.canvas, "contextmenu").default_prevented());
        drop(watch);
        assert!(!fire(&page.canvas, "contextmenu").default_prevented());
        // Allowed: the menu's event passes the canvas's other listeners by (winit's cancels
        // it), so the browser shows its menu.
        let watch = page.watch(true, &wakes);
        let other = Closure::<dyn FnMut(Event)>::new(|event: Event| event.prevent_default());
        page.canvas
            .add_event_listener_with_callback("contextmenu", other.as_ref().unchecked_ref())
            .unwrap();
        assert!(!fire(&page.canvas, "contextmenu").default_prevented());
        drop(watch);
        assert!(fire(&page.canvas, "contextmenu").default_prevented());
    }
}
