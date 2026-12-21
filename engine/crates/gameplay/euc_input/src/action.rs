//! Actions: named, typed things a player can do, and their per-player state.

use euc_math::Vec2;

/// A stable hash of an action's qualified name (32-bit FNV-1a).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ActionId(pub u32);

impl ActionId {
    /// Hashes `name`. Usable in `const` items.
    pub const fn from_name(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut hash = 2_166_136_261u32;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u32;
            hash = hash.wrapping_mul(16_777_619);
            i += 1;
        }
        Self(hash)
    }
}

/// The shape of an action's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionValueKind {
    Button,
    Axis1D,
    Axis2D,
}

/// An action definition. Games declare these in code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputAction {
    pub id: ActionId,
    /// Qualified name; ui-runtime maps it to a `LocKey` for display.
    pub name: &'static str,
    pub kind: ActionValueKind,
    /// False for cosmetic or UI-only actions that never go into a network frame.
    pub net: bool,
    /// A device family with any binding for this action must keep one. Unbinding the last
    /// one is refused.
    pub required: bool,
    /// How long a press stays in the input buffer. 0 uses `input.buffer_secs_default`.
    pub buffer_secs: f32,
    /// The player may hold this button action another way: toggle it or press it repeatedly
    /// (INPUT-11, [`crate::HoldAssist`]). False by default; only a `Button` action takes an
    /// assist.
    pub holdable: bool,
}

impl InputAction {
    const fn with_kind(name: &'static str, kind: ActionValueKind) -> Self {
        Self {
            id: ActionId::from_name(name),
            name,
            kind,
            net: true,
            required: false,
            buffer_secs: 0.0,
            holdable: false,
        }
    }

    /// A button action.
    pub const fn button(name: &'static str) -> Self {
        Self::with_kind(name, ActionValueKind::Button)
    }

    /// A one-axis action (a throttle, a trigger, a scroll).
    pub const fn axis1d(name: &'static str) -> Self {
        Self::with_kind(name, ActionValueKind::Axis1D)
    }

    /// A two-axis action (move, look, menu navigation).
    pub const fn axis2d(name: &'static str) -> Self {
        Self::with_kind(name, ActionValueKind::Axis2D)
    }

    /// Marks the action as required on every device family that binds it.
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Marks the action as UI-only: it never goes into a network frame.
    pub const fn local(mut self) -> Self {
        self.net = false;
        self
    }

    /// Lets the player toggle this button action or hold it with repeated presses (INPUT-11).
    /// Leave it off where holding is the game's feel (a variable-height jump, fire, a dodge).
    pub const fn holdable(mut self) -> Self {
        self.holdable = true;
        self
    }

    /// Sets the buffer window in seconds.
    pub const fn buffered(mut self, secs: f32) -> Self {
        self.buffer_secs = secs;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActionValue {
    Button(bool),
    Axis1D(f32),
    Axis2D(Vec2),
}

impl ActionValue {
    /// The resting value of a kind. The phase 1 name for [`ActionValue::zero`].
    pub fn button(kind: ActionValueKind) -> Self {
        Self::zero(kind)
    }

    /// The resting value of a kind.
    pub fn zero(kind: ActionValueKind) -> Self {
        match kind {
            ActionValueKind::Button => Self::Button(false),
            ActionValueKind::Axis1D => Self::Axis1D(0.0),
            ActionValueKind::Axis2D => Self::Axis2D(Vec2::ZERO),
        }
    }

    /// True for a pressed button or a non-zero axis.
    pub fn is_active(self) -> bool {
        match self {
            Self::Button(down) => down,
            Self::Axis1D(v) => v != 0.0,
            Self::Axis2D(v) => v.x != 0.0 || v.y != 0.0,
        }
    }

    /// The value as one axis: a button is 0 or 1, a 2D value gives its x.
    pub fn as_f32(self) -> f32 {
        match self {
            Self::Button(down) => f32::from(u8::from(down)),
            Self::Axis1D(v) => v,
            Self::Axis2D(v) => v.x,
        }
    }

    /// The value as two axes: a button or 1D value fills x.
    pub fn as_vec2(self) -> Vec2 {
        match self {
            Self::Axis2D(v) => v,
            other => Vec2::new(other.as_f32(), 0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ActionPhase {
    Idle,
    Started,
    Ongoing,
    Triggered,
    Completed,
    /// The action stopped without completing: a context change took its binding mid-hold, or
    /// a hold or tap missed its timing.
    Canceled,
}

impl ActionPhase {
    /// Started, ongoing or triggered.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            ActionPhase::Started | ActionPhase::Ongoing | ActionPhase::Triggered
        )
    }
}

/// Per-player state of one action after the latest sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActionState {
    pub value: ActionValue,
    pub phase: ActionPhase,
    /// Seconds the binding has been actuated, from event timestamps.
    pub held_secs: f32,
    /// Timestamp of the latest press, on the platform clock.
    pub pressed_ns: Option<u64>,
    /// Timestamp of the latest release.
    pub released_ns: Option<u64>,
}

impl ActionState {
    pub(crate) fn idle(kind: ActionValueKind) -> Self {
        Self {
            value: ActionValue::zero(kind),
            phase: ActionPhase::Idle,
            held_secs: 0.0,
            pressed_ns: None,
            released_ns: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_hashes() {
        const JUMP: ActionId = ActionId::from_name("jump");
        assert_eq!(JUMP, ActionId::from_name("jump"));
        assert_ne!(JUMP, ActionId::from_name("fire"));
        // FNV-1a 32 of "a".
        assert_eq!(ActionId::from_name("a").0, 0xe40c_292c);
        let action = InputAction::axis2d("move").required().local();
        assert!(action.required && !action.net);
        assert_eq!(ActionValue::Axis1D(0.5).as_vec2(), Vec2::new(0.5, 0.0));
        assert!(!ActionValue::zero(ActionValueKind::Axis2D).is_active());
    }
}
