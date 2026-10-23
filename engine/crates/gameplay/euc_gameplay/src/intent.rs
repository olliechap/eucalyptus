//! The plain per-tick input a pawn acts on, and the adapter from `euc_input` actions.

use euc_input::{ActionId, ActionMap, ActionValue, InputFrame, InputFrameAssembler, PlayerSlot};
use euc_math::{Vec2, Vec3};
use euc_physics::serde_math;
use serde::{Deserialize, Serialize};

/// What a controller wants its pawn to do this tick. Buttons are held state; movement finds
/// the press edges itself, so a script, a bot or a replay only has to say what is held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MoveIntent {
    /// Move stick: `x` is right, `y` is forward. Longer than 1 is clamped to 1.
    #[serde(with = "serde_math::vec2")]
    pub move_axis: Vec2,
    /// View yaw in radians about +Y. Yaw 0 looks down -Z.
    pub look_yaw: f32,
    /// View pitch in radians, positive looks up.
    pub look_pitch: f32,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
}

impl MoveIntent {
    /// Non-finite values become 0 and the move axis is clamped to unit length.
    pub fn sanitized(mut self) -> Self {
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        let axis = Vec2::new(fin(self.move_axis.x), fin(self.move_axis.y));
        let len = axis.length();
        self.move_axis = if len > 1.0 { axis * (1.0 / len) } else { axis };
        self.look_yaw = fin(self.look_yaw);
        self.look_pitch = fin(self.look_pitch);
        self
    }

    /// Forward on the ground plane for this yaw.
    pub fn forward(&self) -> Vec3 {
        Vec3::new(-self.look_yaw.sin(), 0.0, -self.look_yaw.cos())
    }

    /// Right on the ground plane for this yaw.
    pub fn right(&self) -> Vec3 {
        Vec3::new(self.look_yaw.cos(), 0.0, -self.look_yaw.sin())
    }

    /// The move axis turned into a world direction on the ground plane, length 0 to 1.
    pub fn wish(&self) -> Vec3 {
        self.right() * self.move_axis.x + self.forward() * self.move_axis.y
    }
}

/// Which `euc_input` actions feed a [`MoveIntent`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntentBindings {
    /// An `Axis2D` action for the move stick, if the game has one.
    pub move_axis: Option<ActionId>,
    pub forward: ActionId,
    pub back: ActionId,
    pub left: ActionId,
    pub right: ActionId,
    pub jump: ActionId,
    pub crouch: ActionId,
    pub sprint: ActionId,
}

impl Default for IntentBindings {
    fn default() -> Self {
        Self {
            move_axis: None,
            forward: ActionId::from_name("move_forward"),
            back: ActionId::from_name("move_back"),
            left: ActionId::from_name("move_left"),
            right: ActionId::from_name("move_right"),
            jump: ActionId::from_name("jump"),
            crouch: ActionId::from_name("crouch"),
            sprint: ActionId::from_name("sprint"),
        }
    }
}

/// Builds this tick's intent from sampled actions. The view angles come from the camera or
/// look system. `euc_input` is read only; it is not changed.
pub fn intent_from_actions(
    map: &ActionMap,
    slot: PlayerSlot,
    bindings: &IntentBindings,
    look_yaw: f32,
    look_pitch: f32,
) -> MoveIntent {
    let held = |id: ActionId| matches!(map.state(slot, id).value, ActionValue::Button(true));
    let axis_of = |pos: ActionId, neg: ActionId| {
        f32::from(u8::from(held(pos))) - f32::from(u8::from(held(neg)))
    };
    let mut axis = Vec2::new(
        axis_of(bindings.right, bindings.left),
        axis_of(bindings.forward, bindings.back),
    );
    if let Some(id) = bindings.move_axis {
        if let ActionValue::Axis2D(v) = map.state(slot, id).value {
            if v.length() > axis.length() {
                axis = v;
            }
        }
    }
    MoveIntent {
        move_axis: axis,
        look_yaw,
        look_pitch,
        jump: held(bindings.jump),
        crouch: held(bindings.crouch),
        sprint: held(bindings.sprint),
    }
    .sanitized()
}

/// Builds this tick's intent from an [`InputFrame`], the same frame a server receives, with
/// `layout` saying which frame button and axes carry each action. The frame's view angles are
/// the look. Needs no devices, so a server or a replay reads input the same way a client does.
pub fn intent_from_frame(
    frame: &InputFrame,
    layout: &InputFrameAssembler,
    bindings: &IntentBindings,
) -> MoveIntent {
    let held = |id: ActionId| layout.button_of(id).is_some_and(|b| frame.button(b));
    let axis_of = |pos: ActionId, neg: ActionId| {
        f32::from(u8::from(held(pos))) - f32::from(u8::from(held(neg)))
    };
    let mut axis = Vec2::new(
        axis_of(bindings.right, bindings.left),
        axis_of(bindings.forward, bindings.back),
    );
    if let Some((x, Some(y))) = bindings.move_axis.and_then(|id| layout.axes_of(id)) {
        let read = |i: usize| frame.axes.get(i).copied().unwrap_or(0.0);
        let v = Vec2::new(read(x), read(y));
        if v.length() > axis.length() {
            axis = v;
        }
    }
    MoveIntent {
        move_axis: axis,
        look_yaw: frame.view.yaw,
        look_pitch: frame.view.pitch,
        jump: held(bindings.jump),
        crouch: held(bindings.crouch),
        sprint: held(bindings.sprint),
    }
    .sanitized()
}
