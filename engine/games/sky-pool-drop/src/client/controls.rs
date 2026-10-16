//! Keyboard, mouse and gamepad through `mer_input`: the play context, the engine's menu
//! context, the look angles, and the step from action states to [`SpdInput`].

use mer_input::{
    ActionMap, Binding, Control, DeviceFamily, InputAction, InputContext, InputRuntime, Modifier,
    PlayerSlot, Trigger,
};
use mer_math::Vec2;
use mer_platform::{
    now_ns, GamepadBackend, KeyCode, MouseButton, PadButton, RawInput, RawInputDesc, RawInputEvent,
    Side,
};
use mer_ui::{ui_actions, UiFrameInput, UiInputBridge};

use crate::troy::SpdInput;

const P0: PlayerSlot = PlayerSlot(0);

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
/// Radians per second at full right stick.
const PAD_LOOK_RAD_S: f32 = 3.2;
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

/// Raw devices, the action map, the menu bridge and the look angles.
pub struct Controls {
    pub raw: RawInput,
    pub runtime: InputRuntime,
    pub bridge: UiInputBridge,
    pub look_yaw: f32,
    pub look_pitch: f32,
    pause_was: bool,
}

impl Controls {
    pub fn new(native_pads: bool) -> Self {
        let mut actions = vec![
            MOVE, LOOK, MOUSE_LOOK, JUMP, CROUCH, SPRINT, INTERACT, PAUSE,
        ];
        actions.extend(ui_actions());
        let mut map = ActionMap::new(&actions);
        map.push_context(play_context());
        let gamepads = if native_pads {
            GamepadBackend::Native
        } else {
            GamepadBackend::Headless
        };
        let raw = RawInput::new(RawInputDesc {
            gamepads,
            ..RawInputDesc::default()
        });
        Self {
            raw,
            runtime: InputRuntime::new(map),
            bridge: UiInputBridge::new(P0),
            look_yaw: 0.0,
            look_pitch: -0.25,
            pause_was: false,
        }
    }

    /// Why gamepads are not available, when they are not.
    pub fn pad_error(&self) -> Option<&str> {
        self.raw.backend_error()
    }

    pub fn push(&mut self, event: RawInputEvent) {
        self.raw.push(event);
    }

    /// Samples devices for this frame. With a menu open the menu context takes everything.
    pub fn sample(&mut self, menu_open: bool) {
        self.bridge.sync(&mut self.runtime.map, menu_open);
        self.runtime.sample(&mut self.raw, now_ns());
    }

    pub fn map(&self) -> &ActionMap {
        &self.runtime.map
    }

    /// The device family the player used last, for prompt labels.
    pub fn family(&self) -> DeviceFamily {
        self.runtime
            .devices
            .last_kind(P0)
            .map_or(DeviceFamily::KeyboardMouse, DeviceFamily::of_kind)
    }

    /// The menu's input this frame.
    pub fn ui_frame(&mut self, dt: f32) -> UiFrameInput {
        self.bridge.frame(&self.runtime.map, dt)
    }

    /// True on the frame Pause is pressed.
    pub fn pause_pressed(&mut self) -> bool {
        let down = self.runtime.map.pressed(P0, PAUSE.id);
        let pressed = down && !self.pause_was;
        self.pause_was = down;
        pressed
    }

    /// Turns the camera from the mouse and the right stick, and builds Troy's input.
    pub fn play_input(&mut self, dt: f32) -> SpdInput {
        let map = &self.runtime.map;
        let mouse = map.axis2d(P0, MOUSE_LOOK.id);
        let pad = map.axis2d(P0, LOOK.id);
        self.look_yaw -= mouse.x * MOUSE_RAD + pad.x * PAD_LOOK_RAD_S * dt;
        self.look_pitch = (self.look_pitch - mouse.y * MOUSE_RAD + pad.y * PAD_LOOK_RAD_S * dt)
            .clamp(PITCH_MIN, PITCH_MAX);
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

    /// The labels of an action's first keyboard and first gamepad binding.
    pub fn label(&self, action: InputAction) -> String {
        let controls = self.runtime.map.bindings_for(P0, action.id);
        match mer_ui::control_label(&controls, self.family()) {
            mer_ui::TextSource::Raw(s) => s,
            mer_ui::TextSource::Loc(..) => String::new(),
        }
    }
}

fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}
