//! The browser page a web build (wasm32) runs in: fullscreen and pointer lock, which a browser
//! grants only during a player's gesture (a click or a key press) and takes back when the player
//! presses Esc.
//!
//! [`PageRequests`] keeps what the game wants and says what to ask for at the next gesture; it is
//! plain bookkeeping on every target, so its rules are tested natively. A page that can never
//! have the lock (a game inside another site's page) is told by its refusals, and
//! [`PageRequests::mouse_look`] then says the mouse is free (PLAT-43). The calls that reach the
//! browser (`set_fullscreen`, `is_fullscreen`, `set_pointer_lock`, `pointer_locked`) exist
//! on wasm32 with the `window` feature, and catch a refusal, so the console stays clean.
//!
//! The page can also be hidden (another tab, a minimised browser, a phone's home screen) and
//! shown again (PLAT-38): on wasm32 `PageWatch` turns the browser's `visibilitychange`,
//! `pagehide` and `pageshow` into [`PageEvent`]s, and cancels the browser's context menu over
//! the canvas so a right-button hold reaches the game. [`PagePause`] is the bookkeeping that
//! says when a game is paused, tested natively.
//!
//! A game that wants landscape can hold the screen there while the page is fullscreen, the only
//! time browsers allow `screen.orientation.lock` (PLAT-39): [`LandscapeLock`] says when to lock
//! and unlock, tested natively, and on wasm32 `PageOrientation` asks the page, catching a
//! refusal and a browser without the API (Safari on iPhone), each logged once.

/// What to ask the browser for during a gesture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GestureAsk {
    pub pointer_lock: bool,
    pub fullscreen: bool,
}

/// How the mouse turns the view now (PLAT-43), for a game to show "click to play" or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MouseLook {
    /// The game did not ask for mouse look, such as in a menu.
    #[default]
    Off,
    /// The mouse is captured: hidden, and every movement turns the view.
    Captured,
    /// A browser gives the mouse to a game only as the player clicks or presses a key: show
    /// "click to play".
    NeedsClick,
    /// The mouse cannot be captured here (most often a game inside another site's page). It
    /// stays free and visible, and turns the view near the screen's edges.
    Free,
}

/// How long after the page held the pointer lock a refusal says nothing: browsers refuse one for
/// a little over a second after the player let it go with Esc.
pub const RELOCK_WAIT_NS: u64 = 2_000_000_000;

/// Fullscreen and pointer lock as the game wants them, against what the page holds.
#[derive(Clone, Debug, Default)]
pub struct PageRequests {
    fullscreen: bool,
    pointer_lock: bool,
    /// The page was seen in fullscreen since the game last asked for it.
    seen_fullscreen: bool,
    /// The pointer lock was asked for during a gesture and has not been answered.
    asking_lock: bool,
    /// The page cannot have the lock, as far as its last answer says.
    lock_unavailable: bool,
    /// When the page last held the lock, on the `now_ns` timeline.
    held_lock_ns: Option<u64>,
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

    /// The browser refused a pointer lock at `now_ns` (PLAT-43). One refused outside a gesture
    /// says nothing, since browsers refuse every such request, and neither does one refused
    /// within [`RELOCK_WAIT_NS`] of the page holding the lock. Any other means the page cannot
    /// have it.
    pub fn lock_refused(&mut self, now_ns: u64) {
        let asked = std::mem::take(&mut self.asking_lock);
        let too_soon = self
            .held_lock_ns
            .is_some_and(|held| now_ns.saturating_sub(held) < RELOCK_WAIT_NS);
        if asked && !too_soon {
            self.lock_unavailable = true;
        }
    }

    /// Whether the page holds the pointer lock at `now_ns`, each frame.
    pub fn observe_pointer_lock(&mut self, locked: bool, now_ns: u64) {
        if locked {
            self.held_lock_ns = Some(now_ns);
            self.asking_lock = false;
            self.lock_unavailable = false;
        }
    }

    /// How the mouse turns the view, with whether the page holds the lock now (PLAT-43). Each
    /// gesture asks again even when the mouse is [`MouseLook::Free`], so a lock granted late
    /// still counts.
    pub fn mouse_look(&self, locked_now: bool) -> MouseLook {
        if !self.pointer_lock {
            MouseLook::Off
        } else if locked_now {
            MouseLook::Captured
        } else if self.lock_unavailable {
            MouseLook::Free
        } else {
            MouseLook::NeedsClick
        }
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
        self.asking_lock = self.pointer_lock && !locked_now;
        GestureAsk {
            pointer_lock: self.asking_lock,
            fullscreen: self.fullscreen && !fullscreen_now,
        }
    }
}

/// What to ask of the screen's orientation (PLAT-39).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrientationAsk {
    /// Hold landscape.
    Lock,
    /// Let the screen turn again.
    Unlock,
}

/// When a game that wants landscape locks the screen's orientation: as the page enters
/// fullscreen, and unlocks it as the page leaves (PLAT-39). Each is asked once per change, so a
/// refused lock is not asked again every frame, only the next time the page enters fullscreen.
#[derive(Clone, Debug, Default)]
pub struct LandscapeLock {
    wanted: bool,
    fullscreen: bool,
}

impl LandscapeLock {
    /// Off (`wanted` false), it never asks.
    pub fn new(wanted: bool) -> Self {
        Self {
            wanted,
            fullscreen: false,
        }
    }

    pub fn wanted(&self) -> bool {
        self.wanted
    }

    /// The page's fullscreen now, each frame: what to ask of the screen, if anything.
    pub fn observe(&mut self, fullscreen_now: bool) -> Option<OrientationAsk> {
        if fullscreen_now == self.fullscreen {
            return None;
        }
        self.fullscreen = fullscreen_now;
        if !self.wanted {
            return None;
        }
        Some(if fullscreen_now {
            OrientationAsk::Lock
        } else {
            OrientationAsk::Unlock
        })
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
    fn a_lock_refused_during_a_click_leaves_the_mouse_free() {
        let mut page = PageRequests::default();
        assert_eq!(page.mouse_look(false), MouseLook::Off);
        page.set_pointer_lock(true);
        // Asked at start and refused: any browser does that.
        page.lock_refused(0);
        assert_eq!(page.mouse_look(false), MouseLook::NeedsClick);
        page.gesture(false, false);
        assert_eq!(
            page.mouse_look(false),
            MouseLook::NeedsClick,
            "no answer yet"
        );
        page.lock_refused(0);
        assert_eq!(page.mouse_look(false), MouseLook::Free);
        // The page reports one refusal twice, by its promise and its event.
        page.lock_refused(0);
        // A menu opens and closes: still known.
        page.set_pointer_lock(false);
        assert_eq!(page.mouse_look(false), MouseLook::Off);
        page.set_pointer_lock(true);
        assert_eq!(page.mouse_look(false), MouseLook::Free);
        // The next click asks again, and this time it is granted.
        assert!(page.gesture(false, false).pointer_lock);
        page.observe_pointer_lock(true, 0);
        assert_eq!(page.mouse_look(true), MouseLook::Captured);
        page.observe_pointer_lock(false, 0);
        assert_eq!(page.mouse_look(false), MouseLook::NeedsClick);
    }

    #[test]
    fn asking_too_soon_after_esc_does_not_free_the_mouse() {
        const S: u64 = 1_000_000_000;
        let mut page = PageRequests::default();
        page.set_pointer_lock(true);
        page.gesture(false, false);
        page.observe_pointer_lock(true, 10 * S);
        // Esc, then two keys within the second or so the browser refuses.
        for ms in [100, 400] {
            page.gesture(false, false);
            page.lock_refused(10 * S + ms * 1_000_000);
            assert_eq!(page.mouse_look(false), MouseLook::NeedsClick);
        }
        // Refused long after: it is not coming back.
        page.gesture(false, false);
        page.lock_refused(13 * S);
        assert_eq!(page.mouse_look(false), MouseLook::Free);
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
    fn landscape_is_locked_in_fullscreen_and_unlocked_after() {
        let mut lock = LandscapeLock::new(true);
        assert_eq!(lock.observe(false), None);
        assert_eq!(lock.observe(true), Some(OrientationAsk::Lock));
        // Held: nothing more is asked while the page stays fullscreen, refused or not.
        for _ in 0..3 {
            assert_eq!(lock.observe(true), None);
        }
        assert_eq!(lock.observe(false), Some(OrientationAsk::Unlock));
        assert_eq!(lock.observe(false), None);
        assert_eq!(lock.observe(true), Some(OrientationAsk::Lock));
    }

    #[test]
    fn a_game_that_wants_no_landscape_asks_nothing() {
        let mut lock = LandscapeLock::new(false);
        assert!(!lock.wanted());
        for now in [true, true, false, true, false] {
            assert_eq!(lock.observe(now), None);
        }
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

#[cfg(target_arch = "wasm32")]
pub use lock::take_refused as take_lock_refused;

/// Asking the browser for the pointer lock and hearing that it refused, on wasm32 (PLAT-43).
#[cfg(target_arch = "wasm32")]
pub(crate) mod lock {
    use std::cell::Cell;

    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::js_sys::{Function, Promise, Reflect};

    thread_local! {
        static REFUSED: Cell<bool> = const { Cell::new(false) };
        /// Takes a refused request, so the browser logs no unhandled rejection.
        static ON_REFUSAL: Closure<dyn FnMut(JsValue)> = Closure::new(|_: JsValue| refused());
    }

    /// Notes a refusal: the request's promise was rejected, or the document raised
    /// `pointerlockerror`, which is all an older browser does.
    pub(crate) fn refused() {
        REFUSED.set(true);
    }

    /// Whether the browser refused a pointer lock since the last call.
    pub fn take_refused() -> bool {
        REFUSED.replace(false)
    }

    /// Calls `canvas.requestPointerLock()`. It returns a promise in browsers as they are now,
    /// and nothing in older ones. A browser without it (Safari on iPhone) refuses.
    pub(crate) fn request(canvas: &JsValue) {
        let method = Reflect::get(canvas, &"requestPointerLock".into());
        let Some(request) = method.ok().and_then(|m| m.dyn_into::<Function>().ok()) else {
            refused();
            return;
        };
        match request.call0(canvas) {
            Ok(answer) => {
                if let Some(promise) = answer.dyn_ref::<Promise>() {
                    ON_REFUSAL.with(|handler| {
                        let _ = promise.catch(handler);
                    });
                }
            }
            Err(_) => refused(),
        }
    }
}

#[cfg(all(target_arch = "wasm32", feature = "window"))]
mod web {
    use winit::platform::web::WindowExtWebSys;
    use winit::window::{Fullscreen, Window};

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
        super::lock::request(&canvas);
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
            watch.listen(document, "pointerlockerror", false, |_| {
                super::lock::refused()
            });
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

#[cfg(target_arch = "wasm32")]
pub use orientation::PageOrientation;

/// The screen's orientation lock, on wasm32 (PLAT-39).
#[cfg(target_arch = "wasm32")]
mod orientation {
    use std::cell::Cell;
    use std::rc::Rc;

    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::js_sys::{Function, Promise, Reflect};

    use super::{LandscapeLock, OrientationAsk};

    /// Holds landscape while the page is fullscreen, for a game that wants it: asks the page's
    /// `screen.orientation` as [`LandscapeLock`] says. A refused lock, a lock that throws and a
    /// browser without the API are caught and logged once; the game's turn-the-phone prompt
    /// stays the fallback.
    pub struct PageOrientation {
        lock: LandscapeLock,
        /// `screen.orientation`, or a stand-in; none when the page has no `screen`.
        target: Option<JsValue>,
        warned: Rc<Cell<u32>>,
        on_refusal: Closure<dyn FnMut(JsValue)>,
    }

    impl PageOrientation {
        /// The page's `screen.orientation`.
        pub fn page(wanted: bool) -> Self {
            let target = web_sys::window()
                .and_then(|window| Reflect::get(&window, &"screen".into()).ok())
                .filter(|screen| screen.is_object())
                .and_then(|screen| Reflect::get(&screen, &"orientation".into()).ok());
            Self::on(target, wanted)
        }

        /// An orientation object of the page's shape (`lock(kind)` returning a promise,
        /// `unlock()`), or none.
        pub fn on(target: Option<JsValue>, wanted: bool) -> Self {
            let warned = Rc::new(Cell::new(0));
            let seen = Rc::clone(&warned);
            let on_refusal = Closure::new(move |err: JsValue| {
                warn_once(&seen, &format!("the page refused it: {}", describe(&err)));
            });
            Self {
                lock: LandscapeLock::new(wanted),
                target: target.filter(JsValue::is_object),
                warned,
                on_refusal,
            }
        }

        /// The page's fullscreen now, each frame.
        pub fn observe(&mut self, fullscreen_now: bool) {
            match self.lock.observe(fullscreen_now) {
                Some(OrientationAsk::Lock) => self.lock_landscape(),
                Some(OrientationAsk::Unlock) => self.unlock(),
                None => {}
            }
        }

        /// How many warnings were logged: at most one.
        pub fn warnings(&self) -> u32 {
            self.warned.get()
        }

        fn method(&self, name: &str) -> Option<(&JsValue, Function)> {
            let target = self.target.as_ref()?;
            let method = Reflect::get(target, &name.into()).ok()?;
            Some((target, method.dyn_into::<Function>().ok()?))
        }

        fn lock_landscape(&self) {
            let Some((target, lock)) = self.method("lock") else {
                warn_once(&self.warned, "this browser has no screen.orientation.lock");
                return;
            };
            match lock.call1(target, &"landscape".into()) {
                Ok(promise) => {
                    if let Some(promise) = promise.dyn_ref::<Promise>() {
                        let _ = promise.catch(&self.on_refusal);
                    }
                }
                Err(err) => warn_once(&self.warned, &format!("it threw: {}", describe(&err))),
            }
        }

        fn unlock(&self) {
            if let Some((target, unlock)) = self.method("unlock") {
                // Unlocking what was never locked is harmless; a throw is ignored.
                let _ = unlock.call0(target);
            }
        }
    }

    fn warn_once(warned: &Cell<u32>, why: &str) {
        if warned.get() == 0 {
            warned.set(1);
            web_sys::console::warn_1(
                &format!(
                    "landscape lock: {why}; the screen turns with the phone, and the game's prompt to turn it stays"
                )
                .into(),
            );
        }
    }

    fn describe(err: &JsValue) -> String {
        err.dyn_ref::<web_sys::js_sys::Error>()
            .map(|e| String::from(e.message()))
            .or_else(|| err.as_string())
            .unwrap_or_else(|| format!("{err:?}"))
    }
}

/// Browser tests, on stand-ins for the page in node (`xtask wasm-test`).
#[cfg(all(test, target_arch = "wasm32"))]
mod web_tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use wasm_bindgen_test::wasm_bindgen_test;
    use web_sys::js_sys::{Array, Function, Object, Promise, Reflect};
    use web_sys::{Event, EventInit, EventTarget};

    use super::{lock, PageEvent, PageOrientation, PageWatch};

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
    async fn a_refused_pointer_lock_is_heard_with_and_without_a_promise() {
        let canvas = Object::new();
        let ask = |body: &str| {
            let method = Function::new_no_args(body);
            Reflect::set(&canvas, &"requestPointerLock".into(), &method).unwrap();
            lock::request(&canvas);
        };
        let settled = || JsFuture::from(Promise::resolve(&JsValue::NULL));
        assert!(!lock::take_refused());
        // Granted.
        ask("return Promise.resolve();");
        settled().await.unwrap();
        assert!(!lock::take_refused());
        // Refused, as browsers do now.
        ask("return Promise.reject(new Error('NotAllowedError'));");
        settled().await.unwrap();
        settled().await.unwrap();
        assert!(lock::take_refused());
        assert!(!lock::take_refused(), "told once");
        // An older browser returns nothing and raises an event on the document.
        let page = Page::new();
        let _watch = page.watch(false, &Rc::new(Cell::new(0)));
        ask("");
        assert!(!lock::take_refused());
        fire(&page.document, "pointerlockerror");
        assert!(lock::take_refused());
        // One that throws, and one without the call at all.
        ask("throw new Error('no');");
        assert!(lock::take_refused());
        lock::request(&Object::new());
        assert!(lock::take_refused());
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

    /// A stand-in `screen.orientation` whose `lock` records its kind and returns `reply`
    /// (JavaScript), and whose `unlock` counts.
    fn orientation(reply: &str) -> Object {
        let target = Object::new();
        Reflect::set(&target, &"locks".into(), &Array::new()).unwrap();
        Reflect::set(&target, &"unlocks".into(), &JsValue::from(0)).unwrap();
        let lock = Function::new_with_args("kind", &format!("this.locks.push(kind); {reply}"));
        let unlock = Function::new_no_args("this.unlocks += 1;");
        Reflect::set(&target, &"lock".into(), &lock).unwrap();
        Reflect::set(&target, &"unlock".into(), &unlock).unwrap();
        target
    }

    fn locks(target: &Object) -> Vec<String> {
        let locks: Array = Reflect::get(target, &"locks".into()).unwrap().into();
        locks.iter().filter_map(|kind| kind.as_string()).collect()
    }

    fn unlocks(target: &Object) -> f64 {
        Reflect::get(target, &"unlocks".into())
            .unwrap()
            .as_f64()
            .unwrap()
    }

    /// Lets the page's pending promise handlers run.
    async fn settle() {
        for _ in 0..4 {
            JsFuture::from(Promise::resolve(&JsValue::UNDEFINED))
                .await
                .unwrap();
        }
    }

    #[wasm_bindgen_test]
    async fn fullscreen_locks_landscape_and_leaving_unlocks() {
        let target = orientation("return Promise.resolve();");
        let mut screen = PageOrientation::on(Some(target.clone().into()), true);
        screen.observe(false);
        assert!(locks(&target).is_empty());
        screen.observe(true);
        screen.observe(true);
        assert_eq!(locks(&target), ["landscape"]);
        screen.observe(false);
        assert_eq!(unlocks(&target), 1.0);
        settle().await;
        assert_eq!(screen.warnings(), 0);
        // A game that does not want landscape never touches the screen.
        let target = orientation("return Promise.resolve();");
        let mut screen = PageOrientation::on(Some(target.clone().into()), false);
        for now in [true, false, true] {
            screen.observe(now);
        }
        assert!(locks(&target).is_empty());
        assert_eq!(unlocks(&target), 0.0);
    }

    #[wasm_bindgen_test]
    async fn a_refused_lock_is_caught_and_not_asked_every_frame() {
        let target = orientation("return Promise.reject(new Error('not now'));");
        let mut screen = PageOrientation::on(Some(target.clone().into()), true);
        for _ in 0..5 {
            screen.observe(true);
        }
        settle().await;
        assert_eq!(locks(&target), ["landscape"], "asked once, not every frame");
        assert_eq!(screen.warnings(), 1);
        // Entering fullscreen again asks again; the warning is not logged again.
        screen.observe(false);
        screen.observe(true);
        settle().await;
        assert_eq!(locks(&target), ["landscape", "landscape"]);
        assert_eq!(screen.warnings(), 1);
        // A lock that throws instead of rejecting is caught too.
        let target = orientation("throw new Error('no');");
        let mut screen = PageOrientation::on(Some(target.clone().into()), true);
        screen.observe(true);
        assert_eq!(locks(&target), ["landscape"]);
        assert_eq!(screen.warnings(), 1);
    }

    #[wasm_bindgen_test]
    fn a_page_without_the_api_is_skipped() {
        for target in [None, Some(Object::new().into()), Some(JsValue::UNDEFINED)] {
            let mut screen = PageOrientation::on(target, true);
            for now in [true, true, false, true] {
                screen.observe(now);
            }
            assert_eq!(screen.warnings(), 1, "logged once");
        }
        // Node has no `screen`: the page's own is none, and skipped the same way.
        let mut screen = PageOrientation::page(true);
        screen.observe(true);
        screen.observe(false);
        assert_eq!(screen.warnings(), 1);
    }
}
