//! Ready-made controls for whoever drives a vehicle, and the swap of contexts as a player gets in
//! and out (INPUT-10).
//!
//! This crate knows no vehicle: the driving context gives values to the actions of
//! [`driving_actions`], and gameplay makes a vehicle's input of them. A game takes the context as
//! it is, changes it, or loads its own ([`crate::ContextDef`]).

use std::borrow::Cow;
use std::collections::BTreeMap;

use euc_platform::{KeyCode, PadAxis, PadButton, Side};

use crate::{
    ActionMap, Binding, ConsumePolicy, Control, InputAction, InputContext, Modifier, PlayerSlot,
    Trigger,
};

pub const THROTTLE: InputAction = InputAction::axis1d("throttle").required();
pub const BRAKE: InputAction = InputAction::axis1d("brake").required();
/// Manual gearboxes only.
pub const CLUTCH: InputAction = InputAction::axis1d("clutch");
/// A stick, -1 (left) to 1 (right). Keys have an action for each side, so that both together
/// steer nowhere.
pub const STEER: InputAction = InputAction::axis1d("steer");
pub const STEER_LEFT: InputAction = InputAction::button("steer_left").required();
pub const STEER_RIGHT: InputAction = InputAction::button("steer_right").required();
pub const HANDBRAKE: InputAction = InputAction::button("handbrake");
pub const GEAR_UP: InputAction = InputAction::button("gear_up");
pub const GEAR_DOWN: InputAction = InputAction::button("gear_down");
pub const HORN: InputAction = InputAction::button("horn");

/// The driving context's name and priority: over what a pawn does on foot, under a menu.
pub const DRIVING_CONTEXT: &str = "driving";
pub const DRIVING_PRIORITY: i16 = 50;

/// What a driver does, to add to the game's actions.
pub fn driving_actions() -> [InputAction; 10] {
    [
        THROTTLE,
        BRAKE,
        CLUTCH,
        STEER,
        STEER_LEFT,
        STEER_RIGHT,
        HANDBRAKE,
        GEAR_UP,
        GEAR_DOWN,
        HORN,
    ]
}

/// The default bindings of a driver. It hides the controls that it uses from the contexts under
/// it, and leaves them the rest: the mouse, the right stick, E, F, and the pad's East, West and
/// North, so that looking about and getting out go on working.
///
/// | | Keys | Pad |
/// |---|---|---|
/// | Throttle, brake | W, S or the arrows | Right trigger, left trigger |
/// | Steer | A, D or the arrows | Left stick |
/// | Handbrake | Space | South |
/// | Gear up, down | Left Shift, left Ctrl | Right shoulder, left shoulder |
/// | Clutch | C | – |
/// | Horn | H | Left stick pressed |
pub fn driving_context() -> InputContext {
    let actions = driving_actions();
    let hides = actions.iter().map(|action| action.name.to_string());
    let mut context = InputContext::new(DRIVING_CONTEXT, DRIVING_PRIORITY)
        .consuming(ConsumePolicy::Listed(hides.collect()));
    for (action, key) in [
        (THROTTLE, KeyCode::W),
        (THROTTLE, KeyCode::Up),
        (BRAKE, KeyCode::S),
        (BRAKE, KeyCode::Down),
        (CLUTCH, KeyCode::C),
        (STEER_LEFT, KeyCode::A),
        (STEER_LEFT, KeyCode::Left),
        (STEER_RIGHT, KeyCode::D),
        (STEER_RIGHT, KeyCode::Right),
        (HANDBRAKE, KeyCode::Space),
        (HORN, KeyCode::H),
    ] {
        context = context.bind(Binding::new(action.id, Control::Key(key), Trigger::Down));
    }
    for (action, button) in [(HANDBRAKE, PadButton::South), (HORN, PadButton::LeftStick)] {
        let button = Control::Gamepad(button);
        context = context.bind(Binding::new(action.id, button, Trigger::Down));
    }
    // Pressed, not down: a key that ran or crouched as the player got in shifts nothing.
    for (action, key, button) in [
        (GEAR_UP, KeyCode::ShiftLeft, PadButton::RightShoulder),
        (GEAR_DOWN, KeyCode::ControlLeft, PadButton::LeftShoulder),
    ] {
        for control in [Control::Key(key), Control::Gamepad(button)] {
            context = context.bind(Binding::new(action.id, control, Trigger::Pressed));
        }
    }
    for (action, control, modifier) in [
        (
            THROTTLE,
            Control::PadTrigger(Side::Right),
            Modifier::PlayerPedal,
        ),
        (
            BRAKE,
            Control::PadTrigger(Side::Left),
            Modifier::PlayerPedal,
        ),
        (
            STEER,
            Control::PadAxis(PadAxis::LeftX),
            Modifier::PlayerSteer,
        ),
    ] {
        context = context.bind(Binding::new(action.id, control, Trigger::Down).with(modifier));
    }
    context
}

/// What a player's pawn does, as far as their controls go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ControlMode {
    #[default]
    OnFoot,
    /// At the wheel of a vehicle.
    Driving,
    /// In a vehicle that somebody else drives.
    Passenger,
    /// On a mount, which goes by the rider's own controls.
    Riding,
}

/// The context of each [`ControlMode`], and which one each player has.
///
/// The game's own context stays below, so what a mode does not use goes on working: the look, the
/// button that gets out, and also jump and fire where their controls are free. A game that wants
/// those quiet binds or hides them in the mode's context.
#[derive(Clone, Debug)]
pub struct ControlModes {
    contexts: BTreeMap<ControlMode, InputContext>,
    /// With the name of the context that was pushed for it.
    now: BTreeMap<PlayerSlot, (ControlMode, Option<Cow<'static, str>>)>,
}

impl Default for ControlModes {
    /// [`driving_context`] at the wheel, and nothing of their own for the other modes.
    fn default() -> Self {
        Self {
            contexts: BTreeMap::from([(ControlMode::Driving, driving_context())]),
            now: BTreeMap::new(),
        }
    }
}

impl ControlModes {
    /// Gives a mode a context of the game's own, from the next change to it on. Each needs a name
    /// that no other context of the player has.
    pub fn with(mut self, mode: ControlMode, context: InputContext) -> Self {
        self.contexts.insert(mode, context);
        self
    }

    /// Says what a player's pawn does. It may be called each tick: the contexts change only as
    /// the mode does, which it returns. A control that is held through the change is held on and
    /// no new press to the map; what the new mode has no use for reads `Canceled`. An
    /// `InputFrame` knows actions and not controls, so there an action that the held control
    /// begins with `Trigger::Down` is pressed: Space held while getting out jumps. Bind with
    /// `Trigger::Pressed` what must wait for a press of its own.
    pub fn set(&mut self, map: &mut ActionMap, player: PlayerSlot, mode: ControlMode) -> bool {
        if self.mode(player) == mode {
            return false;
        }
        if let Some((_, Some(name))) = self.now.get(&player) {
            map.remove_player_context(player, name);
        }
        let context = self.contexts.get(&mode);
        if let Some(context) = context {
            map.push_player_context(player, context.clone());
        }
        let name = context.map(|context| context.name.clone());
        self.now.insert(player, (mode, name));
        true
    }

    pub fn mode(&self, player: PlayerSlot) -> ControlMode {
        self.now
            .get(&player)
            .map_or(ControlMode::OnFoot, |now| now.0)
    }
}
