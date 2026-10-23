//! Keyboard and mouse from winit window events, as raw input kinds.
//!
//! Apps own the event loop, so they forward events here and push the result into
//! [`crate::RawInput`] with the [`crate::DeviceId::KEYBOARD`] or [`crate::DeviceId::MOUSE`] id.

use winit::event::{DeviceEvent, ElementState, Ime, MouseScrollDelta, WindowEvent};
use winit::keyboard::PhysicalKey;

use crate::input::{DeviceId, RawInput, RawInputEvent, RawInputKind};
use crate::{KeyCode, MouseButton};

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
}
