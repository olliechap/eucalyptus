//! Control remaps: stick swap and one-handed layouts (INPUT-21, `reviews/input11-ruling.md`
//! point 18).
//!
//! A [`ControlRemap`] is data that names only controls, never actions: each [`ControlPair`]
//! makes one physical control read as another, and an optional [`RemapLayer`] holds pairs that
//! apply while its shift control is held. It sits between the player's devices and every
//! binding ([`crate::ActionMap::set_control_remap`]), so contexts, consumption, triggers, hold
//! assists and recordings work unchanged. It runs on the client, before
//! [`crate::InputFrame`]; servers never run it.
//!
//! No remap makes a press the player did not make: a button or trigger keeps the control it
//! read as when it went down until it is let go, whatever the shift does meanwhile. Sticks
//! follow the shift at once.

use std::collections::BTreeMap;

use euc_platform::{PadAxis, PadButton, Side};
use serde::{Deserialize, Serialize};

use crate::control::{Control, ControlKey};
use euc_platform::PadMake;

use crate::glyphs::glyph_label_for;
use crate::InputError;

/// `input.access.stick_swap` (live): whether the left and right sticks trade places.
pub const STICK_SWAP_KEY: &str = "input.access.stick_swap";
/// `input.access.one_handed` (live): the hand that plays alone: `off`, `left` or `right`.
pub const ONE_HANDED_KEY: &str = "input.access.one_handed";

/// A shift released within this long, with nothing else pressed, is its own press; held past
/// it, it reads as its own pair in the layer, if it has one.
pub const SHIFT_TAP_SECS: f32 = 0.25;

/// The hand a one-handed layout is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hand {
    Left,
    Right,
}

/// The physical control `from` reads as `to`. Both are keys, mouse buttons or pad buttons of
/// one device family, or both sticks, both stick axes, or both triggers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlPair {
    pub from: Control,
    pub to: Control,
}

impl ControlPair {
    pub fn new(from: Control, to: Control) -> Self {
        Self { from, to }
    }
}

/// Pairs that apply while `shift` is held. A control the layer leaves out keeps its pair in
/// [`ControlRemap::pairs`], if any.
///
/// The shift itself stops being a plain button: tapped alone (released within
/// [`SHIFT_TAP_SECS`] with nothing else pressed) it is its own press and release, delivered
/// when it is let go. A pair whose `from` is the shift says what it reads as when held alone
/// past that time, until it is let go.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemapLayer {
    /// A key, mouse button or pad button.
    pub shift: Control,
    pub pairs: Vec<ControlPair>,
}

/// Which control each physical control reads as, as data (RON). See the module docs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRemap {
    #[serde(default)]
    pub pairs: Vec<ControlPair>,
    #[serde(default)]
    pub layer: Option<RemapLayer>,
}

impl ControlRemap {
    /// Swaps the sticks, their axes and their clicks (L3 and R3). Each player's dead zone
    /// stays with the physical stick.
    pub fn stick_swap() -> Self {
        let (l, r) = (PadButton::LeftStick, PadButton::RightStick);
        Self {
            pairs: vec![
                ControlPair::new(
                    Control::PadStick(Side::Left),
                    Control::PadStick(Side::Right),
                ),
                ControlPair::new(
                    Control::PadStick(Side::Right),
                    Control::PadStick(Side::Left),
                ),
                ControlPair::new(Control::Gamepad(l), Control::Gamepad(r)),
                ControlPair::new(Control::Gamepad(r), Control::Gamepad(l)),
            ],
            layer: None,
        }
    }

    /// Reaches the other half of the pad with one hand: with that hand's shoulder button held,
    /// its stick, stick click, trigger, D-pad or face buttons, and Select or Start read as the
    /// other side's, and the shoulder held alone reads as the other shoulder.
    pub fn one_handed(hand: Hand) -> Self {
        use PadButton as B;
        let (near, far) = match hand {
            Hand::Left => (Side::Left, Side::Right),
            Hand::Right => (Side::Right, Side::Left),
        };
        let buttons = [
            (B::DPadUp, B::North),
            (B::DPadDown, B::South),
            (B::DPadLeft, B::West),
            (B::DPadRight, B::East),
            (B::LeftStick, B::RightStick),
            (B::LeftShoulder, B::RightShoulder),
            (B::Select, B::Start),
        ];
        let mut pairs = vec![
            ControlPair::new(Control::PadStick(near), Control::PadStick(far)),
            ControlPair::new(Control::PadTrigger(near), Control::PadTrigger(far)),
        ];
        pairs.extend(buttons.map(|(left, right)| {
            let (from, to) = match hand {
                Hand::Left => (left, right),
                Hand::Right => (right, left),
            };
            ControlPair::new(Control::Gamepad(from), Control::Gamepad(to))
        }));
        let shift = match hand {
            Hand::Left => B::LeftShoulder,
            Hand::Right => B::RightShoulder,
        };
        Self {
            pairs: Vec::new(),
            layer: Some(RemapLayer {
                shift: Control::Gamepad(shift),
                pairs,
            }),
        }
    }

    /// The remap the `input.access.*` rows ask for. With both on, the sticks the one-handed
    /// layout gives are the ones swapped.
    pub(crate) fn from_rows(stick_swap: bool, one_handed: Option<Hand>) -> Option<Self> {
        let swap = stick_swap.then(Self::stick_swap);
        let Some(hand) = one_handed else {
            return swap;
        };
        let mut remap = Self::one_handed(hand);
        if let Some(swap) = swap {
            for pair in remap.layer.iter_mut().flat_map(|layer| &mut layer.pairs) {
                if let Some(swapped) = swap.pairs.iter().find(|s| s.from == pair.to) {
                    pair.to = swapped.to.clone();
                }
            }
            remap.pairs = swap.pairs;
        }
        Some(remap)
    }

    /// Reads and checks a remap.
    pub fn from_ron(text: &str) -> Result<Self, InputError> {
        let remap: Self =
            euc_reflect::from_ron(text).map_err(|e| InputError::Document(e.to_string()))?;
        remap.validate()?;
        Ok(remap)
    }

    pub fn to_ron(&self) -> Result<String, InputError> {
        euc_reflect::to_ron(self).map_err(|e| InputError::Document(e.to_string()))
    }

    /// Refuses a pair of unlike controls, a control remapped twice, and a shift that is not a
    /// button or key.
    pub fn validate(&self) -> Result<(), InputError> {
        Routes::new(self).map(|_| ())
    }
}

/// The physical control a player uses to reach a bound one
/// ([`crate::ActionMap::reached_by`]), for prompts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReachedBy {
    /// The shift to hold with it, when only the layer reaches it.
    pub shift: Option<Control>,
    pub control: Control,
    /// `control` is the shift, held alone.
    pub hold: bool,
}

impl ReachedBy {
    pub(crate) fn itself(control: Control) -> Self {
        Self {
            shift: None,
            control,
            hold: false,
        }
    }

    /// A short text label: `Right Stick`, `LeftShoulder + DPadUp`, `Hold LeftShoulder`.
    pub fn label(&self) -> String {
        self.label_for(PadMake::Generic)
    }

    /// [`Self::label`] in the words of a pad's make: `LB + A`.
    pub fn label_for(&self, make: PadMake) -> String {
        let label = glyph_label_for(&self.control, make);
        match &self.shift {
            Some(shift) => format!("{} + {label}", glyph_label_for(shift, make)),
            None if self.hold => format!("Hold {label}"),
            None => label,
        }
    }
}

type Pairs = BTreeMap<ControlKey, ControlKey>;

/// A [`ControlRemap`] by raw control, checked: what [`crate::control::PlayerControls`] reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Routes {
    base: Pairs,
    layer: Option<(ControlKey, Pairs)>,
}

fn bad(what: String) -> InputError {
    InputError::Document(format!("control remap: {what}"))
}

/// The one raw control of a button or key.
fn button_key(control: &Control) -> Option<ControlKey> {
    match control {
        Control::Key(k) => Some(ControlKey::Key(*k)),
        Control::MouseButton(b) => Some(ControlKey::Mouse(*b)),
        Control::Gamepad(b) => Some(ControlKey::PadButton(*b)),
        _ => None,
    }
}

fn add_pairs(pairs: &[ControlPair], out: &mut Pairs) -> Result<(), InputError> {
    for ControlPair { from, to } in pairs {
        let alike = match (from, to) {
            (Control::PadStick(_), Control::PadStick(_))
            | (Control::PadTrigger(_), Control::PadTrigger(_)) => true,
            (Control::PadAxis(a), Control::PadAxis(b)) => a.is_trigger() == b.is_trigger(),
            _ => {
                button_key(from).is_some()
                    && button_key(to).is_some()
                    && from.family() == to.family()
            }
        };
        if !alike {
            return Err(bad(format!("{from} cannot read as {to}")));
        }
        let (mut a, mut b) = (Vec::new(), Vec::new());
        from.keys(&mut a);
        to.keys(&mut b);
        for (a, b) in a.into_iter().zip(b) {
            if out.insert(a, b).is_some() {
                return Err(bad(format!("{from} is remapped twice")));
            }
        }
    }
    Ok(())
}

/// How a bound raw control is reached.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Plain,
    Shifted,
    ShiftHeld,
}

impl Routes {
    pub fn new(remap: &ControlRemap) -> Result<Self, InputError> {
        let mut base = Pairs::new();
        add_pairs(&remap.pairs, &mut base)?;
        let layer = match &remap.layer {
            Some(layer) => {
                let shift = button_key(&layer.shift)
                    .ok_or_else(|| bad(format!("{} cannot be the shift", layer.shift)))?;
                let mut pairs = Pairs::new();
                add_pairs(&layer.pairs, &mut pairs)?;
                Some((shift, pairs))
            }
            None => None,
        };
        Ok(Self { base, layer })
    }

    pub fn shift(&self) -> Option<ControlKey> {
        self.layer.as_ref().map(|(shift, _)| *shift)
    }

    /// What the shift reads as when it is held alone.
    pub fn held_shift(&self) -> Option<ControlKey> {
        self.layer
            .as_ref()
            .and_then(|(shift, pairs)| pairs.get(shift).copied())
    }

    /// What a physical control reads as.
    pub fn read_as(&self, key: ControlKey, shifted: bool) -> ControlKey {
        let layered = match &self.layer {
            Some((_, pairs)) if shifted => pairs.get(&key),
            _ => None,
        };
        layered
            .or_else(|| self.base.get(&key))
            .copied()
            .unwrap_or(key)
    }

    /// What a physical control reads as with no shift held, for a rebind capture: binding it
    /// makes the control just used drive the action.
    pub fn unshifted(&self, control: &Control) -> Control {
        translate(control, &mut |key| (self.read_as(key, false), Way::Plain))
            .map_or_else(|| control.clone(), |(control, _)| control)
    }

    /// The physical control that reaches a bound one: through the layer when it has a pair for
    /// it, since that is the hand the player has, else through a plain pair, else itself. A
    /// control nothing reaches is itself.
    pub fn reached_by(&self, bound: &Control) -> ReachedBy {
        let from = |pairs: &Pairs, to: ControlKey| {
            pairs.iter().find(|(_, t)| **t == to).map(|(from, _)| *from)
        };
        let found = translate(bound, &mut |key| {
            if let Some((shift, pairs)) = &self.layer
                && let Some(physical) = from(pairs, key)
            {
                let way = if physical == *shift {
                    Way::ShiftHeld
                } else {
                    Way::Shifted
                };
                return (physical, way);
            }
            (from(&self.base, key).unwrap_or(key), Way::Plain)
        });
        let shift = self.shift().and_then(from_key);
        match found {
            Some((control, way)) => ReachedBy {
                shift: shift.filter(|_| way == Way::Shifted),
                control,
                hold: way == Way::ShiftHeld,
            },
            None => ReachedBy::itself(bound.clone()),
        }
    }
}

/// The control of one raw button, key or axis.
fn from_key(key: ControlKey) -> Option<Control> {
    match key {
        ControlKey::Key(k) => Some(Control::Key(k)),
        ControlKey::Mouse(b) => Some(Control::MouseButton(b)),
        ControlKey::PadButton(b) => Some(Control::Gamepad(b)),
        ControlKey::PadAxis(a) => Some(Control::PadAxis(a)),
        _ => None,
    }
}

/// `control` with each of its raw controls replaced by `f`, or `None` when the parts no longer
/// make one control (half a stick, or composite parts reached in different ways).
fn translate(
    control: &Control,
    f: &mut impl FnMut(ControlKey) -> (ControlKey, Way),
) -> Option<(Control, Way)> {
    let mut keys = Vec::new();
    match control {
        Control::Composite2D {
            up,
            down,
            left,
            right,
        } => {
            let (up, way) = translate(up, f)?;
            let mut part = |c: &Control| {
                translate(c, f)
                    .filter(|(_, w)| *w == way)
                    .map(|(c, _)| Box::new(c))
            };
            let (down, left, right) = (part(down)?, part(left)?, part(right)?);
            Some((
                Control::Composite2D {
                    up: Box::new(up),
                    down,
                    left,
                    right,
                },
                way,
            ))
        }
        Control::PadStick(side) => {
            let (x, y) = crate::control::stick_axes(*side);
            let (x, y) = (f(ControlKey::PadAxis(x)), f(ControlKey::PadAxis(y)));
            let side = match (x.0, y.0) {
                (ControlKey::PadAxis(PadAxis::LeftX), ControlKey::PadAxis(PadAxis::LeftY)) => {
                    Side::Left
                }
                (ControlKey::PadAxis(PadAxis::RightX), ControlKey::PadAxis(PadAxis::RightY)) => {
                    Side::Right
                }
                _ => return None,
            };
            (x.1 == y.1).then_some((Control::PadStick(side), x.1))
        }
        Control::PadTrigger(_) => {
            control.keys(&mut keys);
            let (key, way) = f(*keys.first()?);
            let side = match key {
                ControlKey::PadAxis(PadAxis::LeftTrigger) => Side::Left,
                ControlKey::PadAxis(PadAxis::RightTrigger) => Side::Right,
                _ => return None,
            };
            Some((Control::PadTrigger(side), way))
        }
        _ => {
            control.keys(&mut keys);
            let (key, way) = f(*keys.first()?);
            Some((from_key(key).unwrap_or_else(|| control.clone()), way))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(text: &str) -> Control {
        text.parse().unwrap()
    }

    #[test]
    fn a_remap_round_trips_as_ron_and_names_only_controls() {
        for remap in [
            ControlRemap::stick_swap(),
            ControlRemap::one_handed(Hand::Left),
            ControlRemap::one_handed(Hand::Right),
            ControlRemap::default(),
        ] {
            let text = remap.to_ron().unwrap();
            assert_eq!(ControlRemap::from_ron(&text).unwrap(), remap, "{text}");
        }
        let written = r#"(
            pairs: [(from: "Key:Q", to: "Mouse:Left")],
            layer: Some((shift: "Key:CapsLock", pairs: [(from: "Key:W", to: "Key:Up")])),
        )"#;
        let remap = ControlRemap::from_ron(written).unwrap();
        assert_eq!(remap.pairs[0].from, c("Key:Q"));
    }

    #[test]
    fn a_bad_remap_is_an_error() {
        for (text, why) in [
            (
                r#"(pairs: [(from: "PadStick:Left", to: "Pad:South")])"#,
                "read as",
            ),
            (
                r#"(pairs: [(from: "PadAxis:LeftX", to: "PadAxis:LeftTrigger")])"#,
                "read as",
            ),
            (r#"(pairs: [(from: "Key:Q", to: "Pad:South")])"#, "read as"),
            (
                r#"(pairs: [(from: "MouseDelta", to: "MouseDelta")])"#,
                "read as",
            ),
            (
                r#"(pairs: [(from: "PadStick:Left", to: "PadStick:Right"),
                    (from: "PadAxis:LeftX", to: "PadAxis:RightX")])"#,
                "twice",
            ),
            (
                r#"(layer: Some((shift: "PadTrigger:Left", pairs: [])))"#,
                "shift",
            ),
            (r#"(action: "play.jump")"#, ""),
        ] {
            let err = ControlRemap::from_ron(text).unwrap_err().to_string();
            assert!(err.contains(why), "{text}: {err}");
        }
    }

    #[test]
    fn swap_and_one_handed_compose() {
        assert_eq!(ControlRemap::from_rows(false, None), None);
        let both = ControlRemap::from_rows(true, Some(Hand::Left)).unwrap();
        let routes = Routes::new(&both).unwrap();
        let axis = |a| ControlKey::PadAxis(a);
        // The left stick looks, and with the shift moves.
        assert_eq!(
            routes.read_as(axis(PadAxis::LeftX), false),
            axis(PadAxis::RightX)
        );
        assert_eq!(
            routes.read_as(axis(PadAxis::LeftX), true),
            axis(PadAxis::LeftX)
        );
        assert_eq!(
            routes.reached_by(&c("PadStick:Right")).label(),
            "Left Stick"
        );
        assert_eq!(
            routes.reached_by(&c("PadStick:Left")).label(),
            "LeftShoulder + Left Stick"
        );
    }
}
