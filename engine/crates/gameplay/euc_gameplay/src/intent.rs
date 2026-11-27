//! The plain per-tick input a pawn acts on, and the adapter from `euc_input` actions.

use euc_input::{ActionId, ActionMap, ActionValue, InputFrame, InputFrameAssembler, PlayerSlot};
use euc_math::{det, Vec2, Vec3};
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
    /// The pawn's actions this tick: fire, aim, reload, use and melee. Weapons and interaction
    /// read them from the pawn's input, so a bot's fire is the same request as a player's.
    #[serde(default)]
    pub actions: PawnActions,
}

/// Held action buttons for a pawn. Like movement's buttons these are held state; whatever acts on
/// them finds the press edges itself against last tick's [`PawnActions`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PawnActions {
    pub fire: bool,
    /// Aim down sights or the over-the-shoulder zoom.
    pub aim: bool,
    pub reload: bool,
    /// Use the focused interactable.
    #[serde(rename = "use")]
    pub use_: bool,
    pub melee: bool,
}

impl PawnActions {
    /// The buttons held now that were not held in `previous`.
    pub fn pressed_since(&self, previous: &PawnActions) -> PawnActions {
        PawnActions {
            fire: self.fire && !previous.fire,
            aim: self.aim && !previous.aim,
            reload: self.reload && !previous.reload,
            use_: self.use_ && !previous.use_,
            melee: self.melee && !previous.melee,
        }
    }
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
        Vec3::new(-det::sin(self.look_yaw), 0.0, -det::cos(self.look_yaw))
    }

    /// Right on the ground plane for this yaw.
    pub fn right(&self) -> Vec3 {
        Vec3::new(det::cos(self.look_yaw), 0.0, -det::sin(self.look_yaw))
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
    pub fire: ActionId,
    pub aim: ActionId,
    pub reload: ActionId,
    pub use_: ActionId,
    pub melee: ActionId,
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
            fire: ActionId::from_name("fire"),
            aim: ActionId::from_name("aim"),
            reload: ActionId::from_name("reload"),
            use_: ActionId::from_name("use"),
            melee: ActionId::from_name("melee"),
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
    if let Some(id) = bindings.move_axis
        && let ActionValue::Axis2D(v) = map.state(slot, id).value
        && v.length() > axis.length()
    {
        axis = v;
    }
    MoveIntent {
        move_axis: axis,
        look_yaw,
        look_pitch,
        jump: held(bindings.jump),
        crouch: held(bindings.crouch),
        sprint: held(bindings.sprint),
        actions: PawnActions {
            fire: held(bindings.fire),
            aim: held(bindings.aim),
            reload: held(bindings.reload),
            use_: held(bindings.use_),
            melee: held(bindings.melee),
        },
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
        actions: PawnActions {
            fire: held(bindings.fire),
            aim: held(bindings.aim),
            reload: held(bindings.reload),
            use_: held(bindings.use_),
            melee: held(bindings.melee),
        },
    }
    .sanitized()
}

/// The [`InputFrame`] that [`intent_from_frame`] reads back as `intent`: the frame a server-side
/// bot hands netcode's server step in place of a received one (BEH-10), so it moves and fires
/// through the same input path as a client. The move axis goes on the move stick's axes when
/// `layout` has them (exact), else on the four move buttons, each held when its component is at
/// least 0.5 (the digital read gives -1, 0 or 1). The frame is quantised as a client's is on
/// the wire (`InputFrame::quantized`). Edges, aim assist and flags are left to the caller; the
/// device is `Keyboard`.
pub fn frame_from_intent(
    intent: &MoveIntent,
    tick: u64,
    layout: &InputFrameAssembler,
    bindings: &IntentBindings,
) -> InputFrame {
    let intent = intent.sanitized();
    let mut frame = InputFrame::new(tick, layout.schema().axes().len());
    let mut hold = |id: ActionId, down: bool| {
        if let Some(b) = layout.button_of(id) {
            frame.set_button(b, down);
        }
    };
    let axis = intent.move_axis;
    let stick = bindings.move_axis.and_then(|id| layout.axes_of(id));
    if stick.is_none_or(|(_, y)| y.is_none()) {
        hold(bindings.right, axis.x >= 0.5);
        hold(bindings.left, axis.x <= -0.5);
        hold(bindings.forward, axis.y >= 0.5);
        hold(bindings.back, axis.y <= -0.5);
    }
    hold(bindings.jump, intent.jump);
    hold(bindings.crouch, intent.crouch);
    hold(bindings.sprint, intent.sprint);
    hold(bindings.fire, intent.actions.fire);
    hold(bindings.aim, intent.actions.aim);
    hold(bindings.reload, intent.actions.reload);
    hold(bindings.use_, intent.actions.use_);
    hold(bindings.melee, intent.actions.melee);
    if let Some((x, Some(y))) = stick {
        if let Some(v) = frame.axes.get_mut(x) {
            *v = axis.x;
        }
        if let Some(v) = frame.axes.get_mut(y) {
            *v = axis.y;
        }
    }
    frame.view.yaw = intent.look_yaw;
    frame.view.pitch = intent.look_pitch;
    // Quantised as a client's frame is on the wire, so a bot's intent loses exactly the
    // precision a player's does (BEH-10 review, I1).
    frame.quantized(layout.schema())
}

/// What a behaviour brain asks its pawn to do, in world terms. [`PawnCommand::to_intent`] turns
/// it into the same [`MoveIntent`] a player's input makes, so a bot moves, fires and reloads
/// through the controller path players use, with no shortcut into movement or weapons.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PawnCommand {
    /// Where to move on the ground plane, length 0 to 1 (longer is clamped).
    pub move_dir: Vec3,
    /// A point to look at, relative to the pawn's eye. `None` keeps the current view.
    pub look_at: Option<Vec3>,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
    pub actions: PawnActions,
}

impl PawnCommand {
    /// The intent for this command, keeping `current`'s view angles when there is nothing to look
    /// at (or the target is at the eye).
    pub fn to_intent(&self, current: &MoveIntent) -> MoveIntent {
        let (look_yaw, look_pitch) = match self.look_at {
            Some(d) if d.length() > 1e-6 => look_angles(d),
            _ => (current.look_yaw, current.look_pitch),
        };
        let mut intent = MoveIntent {
            look_yaw,
            look_pitch,
            jump: self.jump,
            crouch: self.crouch,
            sprint: self.sprint,
            actions: self.actions,
            ..MoveIntent::default()
        };
        let flat = Vec3::new(self.move_dir.x, 0.0, self.move_dir.z);
        intent.move_axis = Vec2::new(flat.dot(intent.right()), flat.dot(intent.forward()));
        intent.sanitized()
    }
}

/// Yaw and pitch that look along `dir`, in [`MoveIntent`]'s convention (yaw 0 looks down -Z,
/// positive pitch looks up).
pub fn look_angles(dir: Vec3) -> (f32, f32) {
    let flat = (dir.x * dir.x + dir.z * dir.z).sqrt();
    (det::atan2(-dir.x, -dir.z), det::atan2(dir.y, flat))
}
