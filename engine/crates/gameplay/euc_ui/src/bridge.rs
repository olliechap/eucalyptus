//! The UI input context: menu actions, their default bindings, and the step from action
//! states to a [`UiFrameInput`] with navigation repeat.

use euc_input::{
    ActionMap, Binding, ConsumePolicy, Control, InputAction, InputContext, PlayerSlot, Trigger,
};
use euc_platform::{KeyCode, MouseButton, PadButton, Side};

use crate::geom::Dir;
use crate::tree::UiFrameInput;

pub const UI_NAVIGATE: InputAction = InputAction::axis2d("ui.navigate").local();
pub const UI_ACCEPT: InputAction = InputAction::button("ui.accept").local();
pub const UI_BACK: InputAction = InputAction::button("ui.back").local();
pub const UI_POINT: InputAction = InputAction::button("ui.point").local();

/// The menu context's name and priority. It sits above gameplay contexts and consumes
/// everything, so the stick drives the menu and not the character.
pub const MENU_CONTEXT: &str = "menu";
pub const MENU_PRIORITY: i16 = 100;

/// The pointer context: the left mouse button points at the UI whether or not a menu is open
/// (UI-21), so HUD widgets can be clicked during play. It sits just under the menu context and
/// consumes nothing, so the game's own actions on the same button still fire; the game asks
/// [`crate::UiTree::pointer_over`] when a click should be the UI's alone.
pub const POINTER_CONTEXT: &str = "ui.pointer";
pub const POINTER_PRIORITY: i16 = MENU_PRIORITY - 1;

/// Stick deflection that counts as a navigation step.
const NAV_THRESHOLD: f32 = 0.5;
/// Delay before a held direction repeats, then the repeat interval, then the fast interval
/// after `NAV_FAST_AFTER` seconds held.
const NAV_DELAY: f32 = 0.4;
const NAV_REPEAT: f32 = 0.12;
const NAV_FAST: f32 = 0.06;
const NAV_FAST_AFTER: f32 = 1.5;

/// The UI actions, to add to the game's action map.
pub fn ui_actions() -> [InputAction; 4] {
    [UI_NAVIGATE, UI_ACCEPT, UI_BACK, UI_POINT]
}

fn composite(up: Control, down: Control, left: Control, right: Control) -> Control {
    Control::Composite2D {
        up: Box::new(up),
        down: Box::new(down),
        left: Box::new(left),
        right: Box::new(right),
    }
}

/// The default menu context: left stick, D-pad and arrows navigate; South, Enter and Space
/// accept; East and Escape go back; the left mouse button points.
pub fn menu_context() -> InputContext {
    let nav = UI_NAVIGATE.id;
    InputContext::new(MENU_CONTEXT, MENU_PRIORITY)
        .consuming(ConsumePolicy::All)
        .bind(Binding::new(
            nav,
            Control::PadStick(Side::Left),
            Trigger::Down,
        ))
        .bind(Binding::new(
            nav,
            composite(
                Control::Gamepad(PadButton::DPadUp),
                Control::Gamepad(PadButton::DPadDown),
                Control::Gamepad(PadButton::DPadLeft),
                Control::Gamepad(PadButton::DPadRight),
            ),
            Trigger::Down,
        ))
        .bind(Binding::new(
            nav,
            composite(
                Control::Key(KeyCode::Up),
                Control::Key(KeyCode::Down),
                Control::Key(KeyCode::Left),
                Control::Key(KeyCode::Right),
            ),
            Trigger::Down,
        ))
        .bind(Binding::new(
            UI_ACCEPT.id,
            Control::Gamepad(PadButton::South),
            Trigger::Down,
        ))
        .bind(Binding::new(
            UI_ACCEPT.id,
            Control::Key(KeyCode::Enter),
            Trigger::Down,
        ))
        .bind(Binding::new(
            UI_ACCEPT.id,
            Control::Key(KeyCode::Space),
            Trigger::Down,
        ))
        .bind(Binding::new(
            UI_BACK.id,
            Control::Gamepad(PadButton::East),
            Trigger::Down,
        ))
        .bind(Binding::new(
            UI_BACK.id,
            Control::Key(KeyCode::Escape),
            Trigger::Down,
        ))
        .bind(Binding::new(
            UI_POINT.id,
            Control::MouseButton(MouseButton::Left),
            Trigger::Down,
        ))
}

/// The default pointer context: the left mouse button points, consuming nothing (UI-21).
pub fn pointer_context() -> InputContext {
    InputContext::new(POINTER_CONTEXT, POINTER_PRIORITY)
        .consuming(ConsumePolicy::None)
        .bind(Binding::new(
            UI_POINT.id,
            Control::MouseButton(MouseButton::Left),
            Trigger::Down,
        ))
}

/// Turns one player's menu actions into UI frames.
#[derive(Clone, Debug)]
pub struct UiInputBridge {
    pub player: PlayerSlot,
    context: InputContext,
    held: Option<(Dir, f32, f32)>,
    accept_was: bool,
    back_was: bool,
}

impl UiInputBridge {
    pub fn new(player: PlayerSlot) -> Self {
        Self::with_context(player, menu_context())
    }

    /// A bridge with a game's own menu context (its name and priority are kept).
    pub fn with_context(player: PlayerSlot, context: InputContext) -> Self {
        Self {
            player,
            context,
            held: None,
            accept_was: false,
            back_was: false,
        }
    }

    /// Pushes the menu context while a menu or modal is open and removes it when not, and
    /// keeps the pointer context ([`pointer_context`]) pushed, so the HUD's widgets take the
    /// pointer during play (UI-21).
    pub fn sync(&mut self, map: &mut ActionMap, menu_open: bool) {
        let name = self.context.name.to_string();
        let names = map.context_names(self.player);
        if !names.iter().any(|n| n == POINTER_CONTEXT) {
            map.push_player_context(self.player, pointer_context());
        }
        let active = names.contains(&name);
        if menu_open && !active {
            map.push_player_context(self.player, self.context.clone());
        } else if !menu_open && active {
            map.remove_player_context(self.player, &name);
            self.held = None;
        }
    }

    /// This frame's UI input, from the action map after it processed the frame's events.
    pub fn frame(&mut self, map: &ActionMap, dt: f32) -> UiFrameInput {
        let p = self.player;
        let v = map.axis2d(p, UI_NAVIGATE.id);
        let dir = if v.length() < NAV_THRESHOLD {
            None
        } else if v.x.abs() > v.y.abs() {
            Some(if v.x > 0.0 { Dir::Right } else { Dir::Left })
        } else {
            Some(if v.y > 0.0 { Dir::Up } else { Dir::Down })
        };
        let navigate = match (dir, self.held) {
            (None, _) => {
                self.held = None;
                None
            }
            (Some(d), Some((h, t, next))) if h == d => {
                let t = t + dt.max(0.0);
                if t >= next {
                    let step = if t >= NAV_FAST_AFTER {
                        NAV_FAST
                    } else {
                        NAV_REPEAT
                    };
                    self.held = Some((d, t, next + step));
                    Some(d)
                } else {
                    self.held = Some((d, t, next));
                    None
                }
            }
            (Some(d), _) => {
                self.held = Some((d, 0.0, NAV_DELAY));
                Some(d)
            }
        };
        let accept = map.pressed(p, UI_ACCEPT.id);
        let back = map.pressed(p, UI_BACK.id);
        let out = UiFrameInput {
            navigate,
            accept: accept && !self.accept_was,
            back: back && !self.back_was,
            pointer: map.cursor(p).map(|c| (c.x, c.y)),
            pointer_down: map.pressed(p, UI_POINT.id),
            text: Vec::new(),
            a11y: Vec::new(),
        };
        self.accept_was = accept;
        self.back_was = back;
        out
    }
}
