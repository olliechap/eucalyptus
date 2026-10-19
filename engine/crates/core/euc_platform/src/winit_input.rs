//! Keyboard and mouse from winit window events, as raw input kinds.
//!
//! Apps own the event loop, so they forward events here and push the result into
//! [`crate::RawInput`] with the [`crate::DeviceId::KEYBOARD`] or [`crate::DeviceId::MOUSE`] id.

use winit::event::{DeviceEvent, ElementState, MouseScrollDelta, WindowEvent};
use winit::keyboard::PhysicalKey;

use crate::input::{DeviceId, RawInputEvent, RawInputKind};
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
