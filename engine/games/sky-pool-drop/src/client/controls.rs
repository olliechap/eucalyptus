//! Keyboard, mouse and gamepad through `mer_input`: the play context, the look angles, and the
//! step from action states to [`SpdInput`]. The client (`mer_client`) owns the devices, the
//! action map and the engine's menu context.

use mer_client::{Input, InputDesc, PLAYER as P0};
use mer_input::{Binding, Control, InputAction, InputContext, InputTuning, Modifier, Trigger};
use mer_math::Vec2;
use mer_platform::{KeyCode, MouseButton, PadButton, Side};

use crate::troy::SpdInput;

pub const MOVE: InputAction = InputAction::axis2d("spd.move").required();
pub const LOOK: InputAction = InputAction::axis2d("spd.look");
pub const MOUSE_LOOK: InputAction = InputAction::axis2d("spd.mouse_look");
pub const JUMP: InputAction = InputAction::button("spd.jump").required();
pub const CROUCH: InputAction = InputAction::button("spd.crouch");
pub const SPRINT: InputAction = InputAction::button("spd.sprint");
pub const INTERACT: InputAction = InputAction::button("spd.interact").required();
pub const PAUSE: InputAction = InputAction::button("spd.pause").required();

/// Radians per mouse count.
const MOUSE_RAD: f32 = 0.0025;
const PITCH_MIN: f32 = -1.3;
const PITCH_MAX: f32 = 0.9;

fn key(k: KeyCode) -> Control {
    Control::Key(k)
}

fn composite(up: Control, down: Control, left: Control, right: Control) -> Control {
    Control::Composite2D {
        up: Box::new(up),
        down: Box::new(down),
        left: Box::new(left),
        right: Box::new(right),
    }
}

/// The play context: what Troy does with each key and button.
pub fn play_context() -> InputContext {
    let held =
        |action: InputAction, control: Control| Binding::new(action.id, control, Trigger::Down);
    InputContext::new("spd.play", 10)
        .bind(held(MOVE, Control::PadStick(Side::Left)).with(Modifier::PlayerStick))
        .bind(held(
            MOVE,
            composite(
                key(KeyCode::W),
                key(KeyCode::S),
                key(KeyCode::A),
                key(KeyCode::D),
            ),
        ))
        .bind(held(
            MOVE,
            composite(
                key(KeyCode::Up),
                key(KeyCode::Down),
                key(KeyCode::Left),
                key(KeyCode::Right),
            ),
        ))
        .bind(held(LOOK, Control::PadStick(Side::Right)).with(Modifier::PlayerStick))
        .bind(held(MOUSE_LOOK, Control::MouseDelta))
        .bind(held(JUMP, key(KeyCode::Space)))
        .bind(held(JUMP, Control::Gamepad(PadButton::South)))
        .bind(held(CROUCH, key(KeyCode::C)))
        .bind(held(CROUCH, key(KeyCode::ControlLeft)))
        .bind(held(CROUCH, Control::Gamepad(PadButton::East)))
        .bind(held(SPRINT, key(KeyCode::ShiftLeft)))
        .bind(held(SPRINT, Control::Gamepad(PadButton::LeftStick)))
        .bind(held(SPRINT, Control::Gamepad(PadButton::LeftShoulder)))
        .bind(held(INTERACT, key(KeyCode::E)))
        .bind(held(INTERACT, Control::Gamepad(PadButton::West)))
        .bind(held(INTERACT, Control::MouseButton(MouseButton::Left)))
        .bind(held(PAUSE, key(KeyCode::Escape)))
        .bind(held(PAUSE, Control::Gamepad(PadButton::Start)))
}

/// Sky Pool Drop's actions and the play context, for the client's input.
pub fn input_desc() -> InputDesc {
    InputDesc {
        actions: vec![
            MOVE, LOOK, MOUSE_LOOK, JUMP, CROUCH, SPRINT, INTERACT, PAUSE,
        ],
        contexts: vec![play_context()],
    }
}

/// The look angles and the pause edge, read from the client's input.
pub struct Controls {
    pub look_yaw: f32,
    pub look_pitch: f32,
    pause_was: bool,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            look_yaw: 0.0,
            look_pitch: -0.25,
            pause_was: false,
        }
    }
}

impl Controls {
    /// True on the frame Pause is pressed.
    pub fn pause_pressed(&mut self, input: &Input) -> bool {
        let down = input.map().pressed(P0, PAUSE.id);
        let pressed = down && !self.pause_was;
        self.pause_was = down;
        pressed
    }

    /// Turns the camera from the mouse and the right stick, and builds Troy's input.
    pub fn play_input(&mut self, input: &Input, dt: f32) -> SpdInput {
        let map = input.map();
        let mouse = map.axis2d(P0, MOUSE_LOOK.id);
        let pad = map.axis2d(P0, LOOK.id);
        let (yaw, pitch) = look_turn(map.tuning(P0), mouse, pad, dt);
        self.look_yaw += yaw;
        self.look_pitch = (self.look_pitch + pitch).clamp(PITCH_MIN, PITCH_MAX);
        self.look_yaw = wrap_angle(self.look_yaw);
        let stick = map.axis2d(P0, MOVE.id);
        let len = stick.length();
        SpdInput {
            stick: if len > 1.0 {
                Vec2::new(stick.x / len, stick.y / len)
            } else {
                stick
            },
            look_yaw: self.look_yaw,
            look_pitch: self.look_pitch,
            jump: map.pressed(P0, JUMP.id),
            crouch: map.pressed(P0, CROUCH.id),
            sprint: map.pressed(P0, SPRINT.id),
            interact: map.pressed(P0, INTERACT.id),
            pause: false,
        }
    }
}

/// How far the camera turns this frame, in radians of yaw and pitch, from the mouse and the
/// right stick: the player's look speed at full stick, and their invert rows on both.
pub fn look_turn(tuning: &InputTuning, mouse: Vec2, pad: Vec2, dt: f32) -> (f32, f32) {
    let pad_rad_s = tuning.look_deg_per_s.to_radians();
    let x = if tuning.invert_x { -1.0 } else { 1.0 };
    let y = if tuning.invert_y { -1.0 } else { 1.0 };
    (
        -x * (mouse.x * MOUSE_RAD + pad.x * pad_rad_s * dt),
        -y * (mouse.y * MOUSE_RAD - pad.y * pad_rad_s * dt),
    )
}

fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_speed_and_invert_come_from_the_settings() {
        let mut tuning = InputTuning::default();
        let right = Vec2::new(1.0, 0.0);
        let (yaw, pitch) = look_turn(&tuning, Vec2::ZERO, right, 1.0);
        assert!((yaw + 180f32.to_radians()).abs() < 1e-5 && pitch == 0.0);
        tuning.look_deg_per_s = 90.0;
        let (yaw, _) = look_turn(&tuning, Vec2::ZERO, right, 1.0);
        assert!((yaw + 90f32.to_radians()).abs() < 1e-5);
        // Up on the stick looks up; inverted, down. The mouse follows the same rows.
        let up = Vec2::new(0.0, 1.0);
        assert!(look_turn(&tuning, Vec2::ZERO, up, 0.1).1 > 0.0);
        tuning.invert_y = true;
        assert!(look_turn(&tuning, Vec2::ZERO, up, 0.1).1 < 0.0);
        let mouse = Vec2::new(10.0, 0.0);
        let plain = look_turn(&InputTuning::default(), mouse, Vec2::ZERO, 0.1).0;
        tuning.invert_x = true;
        assert_eq!(look_turn(&tuning, mouse, Vec2::ZERO, 0.1).0, -plain);
    }
}
