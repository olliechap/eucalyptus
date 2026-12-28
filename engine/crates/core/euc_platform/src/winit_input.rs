//! Keyboard, mouse and touch from winit window events, as raw input kinds.
//!
//! Apps own the event loop, so they forward events here and push the result into
//! [`crate::RawInput`] with the [`crate::DeviceId::KEYBOARD`] or [`crate::DeviceId::MOUSE`] id.
//! Touches come on the mouse's id, every finger with its own id; [`crate::RawInput::push`]
//! makes the first finger the pointer (PLAT-37).

use winit::event::{DeviceEvent, ElementState, Ime, MouseScrollDelta, WindowEvent};
use winit::keyboard::PhysicalKey;

use crate::input::{DeviceId, RawInput, RawInputEvent, RawInputKind, TouchPhase};
use crate::{KeyCode, MouseButton};

/// Has the system hand this thread the mouse and keyboard input it holds, so that the next look
/// at the queue finds it. Call it on the window's thread before asking for the next frame.
///
/// A game that asks for a frame in each frame always has a paint message waiting. Windows gives
/// input first all the same. Wine looks for new input only when the queue is empty or after two
/// hundred messages, so a slow game there got its input many seconds late and all at once
/// (PLAT-53). It does nothing off Windows.
pub fn fetch_input() {
    #[cfg(windows)]
    // SAFETY: waits for no handles and for no time; it only looks at this thread's own queue.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT,
        };
        MsgWaitForMultipleObjectsEx(0, std::ptr::null(), 0, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }
}

/// Pixel scroll deltas (touchpads) count this many pixels per wheel line.
const PIXELS_PER_LINE: f32 = 40.0;

/// The raw input event for a window event, or `None` for events input does not read.
pub fn raw_from_window_event(event: &WindowEvent, t_ns: u64) -> Option<RawInputEvent> {
    let (device, kind) = match event {
        WindowEvent::KeyboardInput { event, .. } => {
            let PhysicalKey::Code(code) = event.physical_key else {
                return None;
            };
            (
                DeviceId::KEYBOARD,
                RawInputKind::Key {
                    key: KeyCode::from_winit(code),
                    pressed: event.state == ElementState::Pressed,
                    repeat: event.repeat,
                },
            )
        }
        WindowEvent::MouseInput { state, button, .. } => (
            DeviceId::MOUSE,
            RawInputKind::MouseButton {
                button: mouse_button(*button)?,
                pressed: *state == ElementState::Pressed,
            },
        ),
        WindowEvent::MouseWheel { delta, .. } => {
            let (dx, dy) = wheel_lines(*delta);
            (DeviceId::MOUSE, RawInputKind::MouseWheel { dx, dy })
        }
        WindowEvent::CursorMoved { position, .. } => (
            DeviceId::MOUSE,
            RawInputKind::MousePosition {
                x: position.x as f32,
                y: position.y as f32,
            },
        ),
        WindowEvent::Touch(touch) => (
            DeviceId::MOUSE,
            RawInputKind::Touch {
                id: touch.id,
                phase: touch_phase(touch.phase),
                x: touch.location.x as f32,
                y: touch.location.y as f32,
                primary: false,
            },
        ),
        _ => return None,
    };
    Some(RawInputEvent { device, t_ns, kind })
}

/// Pushes the text a window event carries into `input`: the characters a key press typed, and
/// IME composition and commits. Returns whether the event carried text. Call it beside
/// [`raw_from_window_event`], which gives the key itself.
pub fn push_text_from_window_event(input: &mut RawInput, event: &WindowEvent, t_ns: u64) -> bool {
    match event {
        WindowEvent::KeyboardInput { event, .. } => match (&event.text, event.state) {
            (Some(text), ElementState::Pressed) => {
                input.push_text(DeviceId::KEYBOARD, t_ns, text);
                true
            }
            _ => false,
        },
        WindowEvent::Ime(Ime::Preedit(text, cursor)) => {
            input.push_ime_preedit(t_ns, text, *cursor);
            true
        }
        WindowEvent::Ime(Ime::Commit(text)) => {
            input.push_ime_commit(t_ns, text);
            true
        }
        // Leaving composition clears it.
        WindowEvent::Ime(Ime::Disabled) => {
            input.push_ime_preedit(t_ns, "", None);
            true
        }
        _ => false,
    }
}

/// Turns text input (and the OS IME) on or off for `window`, and places the IME's candidate
/// box beside `area`, `(x, y, width, height)` in window pixels: the text field being edited.
pub fn set_text_input(
    window: &winit::window::Window,
    on: bool,
    area: Option<(i32, i32, u32, u32)>,
) {
    window.set_ime_allowed(on);
    if let (true, Some((x, y, w, h))) = (on, area) {
        window.set_ime_cursor_area(
            winit::dpi::PhysicalPosition::new(x, y),
            winit::dpi::PhysicalSize::new(w, h),
        );
    }
}

/// Raw mouse motion (no OS acceleration) from a device event.
pub fn raw_from_device_event(event: &DeviceEvent, t_ns: u64) -> Option<RawInputEvent> {
    match event {
        DeviceEvent::MouseMotion { delta } => Some(RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns,
            kind: RawInputKind::MouseMove {
                dx: delta.0 as f32,
                dy: delta.1 as f32,
            },
        }),
        _ => None,
    }
}

fn mouse_button(button: winit::event::MouseButton) -> Option<MouseButton> {
    use winit::event::MouseButton as W;
    Some(match button {
        W::Left => MouseButton::Left,
        W::Right => MouseButton::Right,
        W::Middle => MouseButton::Middle,
        W::Back => MouseButton::Back,
        W::Forward => MouseButton::Forward,
        W::Other(_) => return None,
    })
}

fn touch_phase(phase: winit::event::TouchPhase) -> TouchPhase {
    use winit::event::TouchPhase as W;
    match phase {
        W::Started => TouchPhase::Started,
        W::Moved => TouchPhase::Moved,
        W::Ended => TouchPhase::Ended,
        W::Cancelled => TouchPhase::Cancelled,
    }
}

fn wheel_lines(delta: MouseScrollDelta) -> (f32, f32) {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => (x, y),
        MouseScrollDelta::PixelDelta(p) => {
            (p.x as f32 / PIXELS_PER_LINE, p.y as f32 / PIXELS_PER_LINE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::PointerKind;

    #[test]
    fn ime_events_push_text() {
        let mut input = RawInput::headless();
        let preedit = WindowEvent::Ime(Ime::Preedit("か".into(), Some((0, 3))));
        assert!(push_text_from_window_event(&mut input, &preedit, 1));
        assert!(push_text_from_window_event(
            &mut input,
            &WindowEvent::Ime(Ime::Commit("漢字".into())),
            2
        ));
        assert!(!push_text_from_window_event(
            &mut input,
            &WindowEvent::Ime(Ime::Enabled),
            3
        ));
        let mut out = Vec::new();
        input.drain_until(10, &mut out);
        let RawInputKind::ImePreedit { id } = out[0].kind else {
            panic!("{:?}", out[0]);
        };
        assert_eq!(input.ime_cursor(id), Some((0, 3)));
        let RawInputKind::ImeCommit { id } = out[1].kind else {
            panic!("{:?}", out[1]);
        };
        assert_eq!(input.ime_text(id), Some("漢字"));
    }

    #[test]
    fn mouse_motion_buttons_and_wheel_convert() {
        let motion =
            raw_from_device_event(&DeviceEvent::MouseMotion { delta: (3.0, -2.0) }, 7).unwrap();
        assert_eq!(motion.device, DeviceId::MOUSE);
        assert_eq!(motion.kind, RawInputKind::MouseMove { dx: 3.0, dy: -2.0 });
        assert_eq!(motion.t_ns, 7);
        assert_eq!(
            mouse_button(winit::event::MouseButton::Back),
            Some(MouseButton::Back)
        );
        assert_eq!(mouse_button(winit::event::MouseButton::Other(9)), None);
        assert_eq!(
            wheel_lines(MouseScrollDelta::LineDelta(0.0, 1.0)),
            (0.0, 1.0)
        );
        assert_eq!(
            wheel_lines(MouseScrollDelta::PixelDelta(
                winit::dpi::PhysicalPosition::new(0.0, 80.0)
            )),
            (0.0, 2.0)
        );
    }

    /// A finger's window event, as [`raw_from_window_event`] gives it.
    fn finger(id: u64, phase: TouchPhase, x: f32, y: f32, t_ns: u64) -> RawInputEvent {
        use winit::event::TouchPhase as W;
        let phase = match phase {
            TouchPhase::Started => W::Started,
            TouchPhase::Moved => W::Moved,
            TouchPhase::Ended => W::Ended,
            TouchPhase::Cancelled => W::Cancelled,
        };
        let event = WindowEvent::Touch(winit::event::Touch {
            device_id: winit::event::DeviceId::dummy(),
            phase,
            location: winit::dpi::PhysicalPosition::new(f64::from(x), f64::from(y)),
            force: None,
            id,
        });
        let raw = raw_from_window_event(&event, t_ns).unwrap();
        assert_eq!(raw.device, DeviceId::MOUSE);
        raw
    }

    /// The pointer events in `out`: cursor moves and left presses, as text.
    fn pointer(out: &[RawInputEvent]) -> Vec<String> {
        out.iter()
            .filter_map(|e| match e.kind {
                RawInputKind::MousePosition { x, y } => Some(format!("at {x},{y}")),
                RawInputKind::MouseButton {
                    button: MouseButton::Left,
                    pressed,
                } => Some(if pressed { "down" } else { "up" }.to_string()),
                _ => None,
            })
            .collect()
    }

    fn drain(input: &mut RawInput) -> Vec<RawInputEvent> {
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        out
    }

    #[test]
    fn a_tap_presses_and_releases_at_its_position() {
        let mut input = RawInput::headless();
        assert_eq!(input.pointer_kind(), PointerKind::Mouse);
        input.push(finger(7, TouchPhase::Started, 10.0, 20.0, 1));
        assert_eq!(input.pointer_kind(), PointerKind::Touch);
        input.push(finger(7, TouchPhase::Moved, 12.0, 22.0, 2));
        input.push(finger(7, TouchPhase::Ended, 13.0, 23.0, 3));
        let out = drain(&mut input);
        assert_eq!(
            pointer(&out),
            ["at 10,20", "down", "at 12,22", "at 13,23", "up"]
        );
        // The touches stay, marked as the pointer's finger.
        let touches: Vec<_> = out
            .iter()
            .filter_map(|e| match e.kind {
                RawInputKind::Touch {
                    id, phase, primary, ..
                } => Some((id, phase, primary)),
                _ => None,
            })
            .collect();
        assert_eq!(
            touches,
            [
                (7, TouchPhase::Started, true),
                (7, TouchPhase::Moved, true),
                (7, TouchPhase::Ended, true)
            ]
        );
        // The press comes after the touch starts, and the release before it ends.
        assert!(matches!(out[0].kind, RawInputKind::Touch { .. }));
        assert!(matches!(
            out.last().unwrap().kind,
            RawInputKind::Touch { .. }
        ));
    }

    #[test]
    fn a_second_finger_is_ignored() {
        let mut input = RawInput::headless();
        input.push(finger(1, TouchPhase::Started, 10.0, 10.0, 1));
        input.push(finger(2, TouchPhase::Started, 50.0, 50.0, 2));
        input.push(finger(2, TouchPhase::Moved, 60.0, 60.0, 3));
        input.push(finger(1, TouchPhase::Ended, 11.0, 11.0, 4));
        // The second finger is still down, but the pointer waits for a new touch.
        input.push(finger(2, TouchPhase::Moved, 70.0, 70.0, 5));
        input.push(finger(2, TouchPhase::Ended, 70.0, 70.0, 6));
        input.push(finger(3, TouchPhase::Started, 90.0, 90.0, 7));
        let out = drain(&mut input);
        assert_eq!(
            pointer(&out),
            ["at 10,10", "down", "at 11,11", "up", "at 90,90", "down"]
        );
        // Every finger is still reported, the second one not as the pointer.
        let second: Vec<bool> = out
            .iter()
            .filter_map(|e| match e.kind {
                RawInputKind::Touch { id: 2, primary, .. } => Some(primary),
                _ => None,
            })
            .collect();
        assert_eq!(second, [false; 4]);
    }

    #[test]
    fn a_cancelled_touch_releases() {
        let mut input = RawInput::headless();
        input.push(finger(4, TouchPhase::Started, 5.0, 5.0, 1));
        input.push(finger(4, TouchPhase::Cancelled, 6.0, 6.0, 2));
        assert_eq!(pointer(&drain(&mut input)), ["at 5,5", "down", "up"]);
        // Losing focus cancels fingers still down, and so releases the pointer's press.
        input.push(finger(5, TouchPhase::Started, 1.0, 1.0, 3));
        input.push(finger(6, TouchPhase::Started, 2.0, 2.0, 4));
        input.set_window_focused(false);
        let out = drain(&mut input);
        assert_eq!(pointer(&out), ["at 1,1", "down", "up"]);
        let cancelled: Vec<u64> = out
            .iter()
            .filter_map(|e| match e.kind {
                RawInputKind::Touch {
                    id,
                    phase: TouchPhase::Cancelled,
                    ..
                } => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(cancelled, [5, 6]);
    }

    #[test]
    fn mouse_after_touch_switches_the_kind() {
        let mut input = RawInput::headless();
        input.push(finger(1, TouchPhase::Started, 5.0, 5.0, 1));
        input.push(finger(1, TouchPhase::Ended, 5.0, 5.0, 2));
        assert_eq!(input.pointer_kind(), PointerKind::Touch);
        let moved = raw_from_window_event(
            &WindowEvent::CursorMoved {
                device_id: winit::event::DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(3.0, 4.0),
            },
            3,
        );
        input.push(moved.unwrap());
        assert_eq!(input.pointer_kind(), PointerKind::Mouse);
    }
}
