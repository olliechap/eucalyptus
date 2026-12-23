//! Device controls a binding reads, their text form, and per-player control state.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use euc_math::Vec2;
use euc_platform::{DeviceKind, KeyCode, MouseButton, PadAxis, PadButton, RawInputKind, Side};
use serde::{Deserialize, Serialize};

use crate::remap::{Routes, SHIFT_TAP_SECS};
use crate::touch::{TouchButtonId, TouchSetup, TouchState, TouchStickId};
use crate::InputError;

/// A device control. Its text form (`Key:W`, `Pad:South`, `PadStick:Left`) is what binding
/// files store.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Control {
    Key(KeyCode),
    MouseButton(MouseButton),
    /// Raw mouse motion this sample, in counts (2D).
    MouseDelta,
    /// Vertical wheel lines this sample (1D).
    MouseWheel,
    /// A gamepad button. Named `Gamepad` since phase 1.
    Gamepad(PadButton),
    /// A whole stick (2D), raw until a modifier applies a dead zone.
    PadStick(Side),
    /// One raw pad axis (1D): a stick axis or a trigger.
    PadAxis(PadAxis),
    /// An analog trigger (1D, 0 to 1). As a button it uses the player's trigger threshold.
    PadTrigger(Side),
    /// An on-screen floating stick of the touch layout (2D, at most 1 long; INPUT-19).
    TouchStick(TouchStickId),
    /// An on-screen button of the touch layout (digital).
    TouchButton(TouchButtonId),
    /// The drag of an on-screen button while it is held (2D, at most 1 long), kept through the
    /// sample it is released in.
    TouchAim(TouchButtonId),
    /// A tap on an on-screen stick (digital, INPUT-20): a finger that lifted within
    /// `input.touch_tap_secs` of touching and never left the dead zone. Pressed and released in
    /// the sample it lifts in, so bind it with `Trigger::Pressed`; the stick's view has where.
    TouchTap(TouchStickId),
    /// Four digital or 1D controls as one 2D value (WASD, a D-pad).
    Composite2D {
        up: Box<Control>,
        down: Box<Control>,
        left: Box<Control>,
        right: Box<Control>,
    },
}

/// Keyboard and mouse, or gamepad. Binding overrides for the two are stored apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DeviceFamily {
    KeyboardMouse,
    Gamepad,
}

impl DeviceFamily {
    pub fn of_kind(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Keyboard | DeviceKind::Mouse => DeviceFamily::KeyboardMouse,
            DeviceKind::Gamepad => DeviceFamily::Gamepad,
        }
    }
}

/// One raw control, the unit that contexts consume.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ControlKey {
    Key(KeyCode),
    Mouse(MouseButton),
    MouseDelta,
    MouseWheel,
    PadButton(PadButton),
    PadAxis(PadAxis),
    TouchStick(u8),
    TouchButton(u8),
    TouchAim(u8),
    TouchTap(u8),
}

impl Control {
    /// The device family this control belongs to.
    pub fn family(&self) -> DeviceFamily {
        match self {
            // A touch screen is the pointer device (PLAT-37), so its controls sit with the
            // mouse's.
            Control::Key(_)
            | Control::MouseButton(_)
            | Control::MouseDelta
            | Control::MouseWheel
            | Control::TouchStick(_)
            | Control::TouchButton(_)
            | Control::TouchAim(_)
            | Control::TouchTap(_) => DeviceFamily::KeyboardMouse,
            Control::Gamepad(_)
            | Control::PadStick(_)
            | Control::PadAxis(_)
            | Control::PadTrigger(_) => DeviceFamily::Gamepad,
            Control::Composite2D { up, .. } => up.family(),
        }
    }

    /// True for controls that read as on or off.
    pub fn is_digital(&self) -> bool {
        matches!(
            self,
            Control::Key(_)
                | Control::MouseButton(_)
                | Control::Gamepad(_)
                | Control::TouchButton(_)
                | Control::TouchTap(_)
        )
    }

    /// The raw controls this control reads.
    pub fn keys(&self, out: &mut Vec<ControlKey>) {
        match self {
            Control::Key(key) => out.push(ControlKey::Key(*key)),
            Control::MouseButton(button) => out.push(ControlKey::Mouse(*button)),
            Control::MouseDelta => out.push(ControlKey::MouseDelta),
            Control::MouseWheel => out.push(ControlKey::MouseWheel),
            Control::Gamepad(button) => out.push(ControlKey::PadButton(*button)),
            Control::PadStick(side) => {
                let (x, y) = stick_axes(*side);
                out.push(ControlKey::PadAxis(x));
                out.push(ControlKey::PadAxis(y));
            }
            Control::PadAxis(axis) => out.push(ControlKey::PadAxis(*axis)),
            Control::PadTrigger(side) => out.push(ControlKey::PadAxis(trigger_axis(*side))),
            Control::TouchStick(id) => out.push(ControlKey::TouchStick(id.0)),
            Control::TouchButton(id) => out.push(ControlKey::TouchButton(id.0)),
            Control::TouchAim(id) => out.push(ControlKey::TouchAim(id.0)),
            Control::TouchTap(id) => out.push(ControlKey::TouchTap(id.0)),
            Control::Composite2D {
                up,
                down,
                left,
                right,
            } => {
                for part in [up, down, left, right] {
                    part.keys(out);
                }
            }
        }
    }

    /// The stick or trigger side whose player dead zone applies, if any.
    pub(crate) fn pad_side(&self) -> Option<(Side, bool)> {
        match self {
            Control::PadStick(side) => Some((*side, false)),
            Control::PadTrigger(side) => Some((*side, true)),
            Control::PadAxis(axis) => match axis {
                PadAxis::LeftX | PadAxis::LeftY => Some((Side::Left, false)),
                PadAxis::RightX | PadAxis::RightY => Some((Side::Right, false)),
                PadAxis::LeftTrigger => Some((Side::Left, true)),
                PadAxis::RightTrigger => Some((Side::Right, true)),
            },
            _ => None,
        }
    }
}

/// The two axes of a stick.
pub fn stick_axes(side: Side) -> (PadAxis, PadAxis) {
    match side {
        Side::Left => (PadAxis::LeftX, PadAxis::LeftY),
        Side::Right => (PadAxis::RightX, PadAxis::RightY),
    }
}

/// The axis of a trigger.
pub fn trigger_axis(side: Side) -> PadAxis {
    match side {
        Side::Left => PadAxis::LeftTrigger,
        Side::Right => PadAxis::RightTrigger,
    }
}

/// The side an axis is on.
pub(crate) fn axis_side(axis: PadAxis) -> Side {
    match axis {
        PadAxis::LeftX | PadAxis::LeftY | PadAxis::LeftTrigger => Side::Left,
        PadAxis::RightX | PadAxis::RightY | PadAxis::RightTrigger => Side::Right,
    }
}

fn other_side(side: Side) -> Side {
    match side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Left => "Left",
        Side::Right => "Right",
    }
}

fn parse_side(text: &str) -> Option<Side> {
    match text {
        "Left" => Some(Side::Left),
        "Right" => Some(Side::Right),
        _ => None,
    }
}

impl fmt::Display for Control {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Control::Key(key) => write!(f, "Key:{}", key.name()),
            Control::MouseButton(button) => write!(f, "Mouse:{}", button.name()),
            Control::MouseDelta => f.write_str("MouseDelta"),
            Control::MouseWheel => f.write_str("MouseWheel"),
            Control::Gamepad(button) => write!(f, "Pad:{}", button.name()),
            Control::PadStick(side) => write!(f, "PadStick:{}", side_name(*side)),
            Control::PadAxis(axis) => write!(f, "PadAxis:{}", axis.name()),
            Control::PadTrigger(side) => write!(f, "PadTrigger:{}", side_name(*side)),
            Control::TouchStick(id) => write!(f, "TouchStick:{}", id.0),
            Control::TouchButton(id) => write!(f, "TouchButton:{}", id.0),
            Control::TouchAim(id) => write!(f, "TouchAim:{}", id.0),
            Control::TouchTap(id) => write!(f, "TouchTap:{}", id.0),
            Control::Composite2D {
                up,
                down,
                left,
                right,
            } => write!(f, "Composite2D({up},{down},{left},{right})"),
        }
    }
}

impl FromStr for Control {
    type Err = InputError;

    fn from_str(text: &str) -> Result<Self, InputError> {
        let bad = || InputError::BadControl(text.to_string());
        let text = text.trim();
        if let Some(inner) = text
            .strip_prefix("Composite2D(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            let parts: Vec<&str> = inner.split(',').collect();
            let [up, down, left, right] = parts.as_slice() else {
                return Err(bad());
            };
            let part = |p: &str| -> Result<Box<Control>, InputError> {
                let control: Control = p.parse()?;
                if matches!(control, Control::Composite2D { .. }) {
                    return Err(bad());
                }
                Ok(Box::new(control))
            };
            return Ok(Control::Composite2D {
                up: part(up)?,
                down: part(down)?,
                left: part(left)?,
                right: part(right)?,
            });
        }
        match text {
            "MouseDelta" => return Ok(Control::MouseDelta),
            "MouseWheel" => return Ok(Control::MouseWheel),
            _ => {}
        }
        let (kind, name) = text.split_once(':').ok_or_else(bad)?;
        match kind {
            "Key" => match KeyCode::from_name(name) {
                KeyCode::Unknown => Err(bad()),
                key => Ok(Control::Key(key)),
            },
            "Mouse" => MouseButton::from_name(name)
                .map(Control::MouseButton)
                .ok_or_else(bad),
            "Pad" => PadButton::from_name(name)
                .map(Control::Gamepad)
                .ok_or_else(bad),
            "PadStick" => parse_side(name).map(Control::PadStick).ok_or_else(bad),
            "PadAxis" => PadAxis::from_name(name)
                .map(Control::PadAxis)
                .ok_or_else(bad),
            "PadTrigger" => parse_side(name).map(Control::PadTrigger).ok_or_else(bad),
            "TouchStick" => name
                .parse()
                .map(|id| Control::TouchStick(TouchStickId(id)))
                .map_err(|_| bad()),
            "TouchButton" => name
                .parse()
                .map(|id| Control::TouchButton(TouchButtonId(id)))
                .map_err(|_| bad()),
            "TouchAim" => name
                .parse()
                .map(|id| Control::TouchAim(TouchButtonId(id)))
                .map_err(|_| bad()),
            "TouchTap" => name
                .parse()
                .map(|id| Control::TouchTap(TouchStickId(id)))
                .map_err(|_| bad()),
            _ => Err(bad()),
        }
    }
}

impl From<Control> for String {
    fn from(control: Control) -> String {
        control.to_string()
    }
}

impl TryFrom<String> for Control {
    type Error = InputError;

    fn try_from(text: String) -> Result<Self, InputError> {
        text.parse()
    }
}

/// A digital control's state within and across samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ButtonTrack {
    pub down: bool,
    /// Pressed during the current sample.
    pub pressed: bool,
    /// Released during the current sample.
    pub released: bool,
    pub pressed_ns: u64,
    pub released_ns: u64,
}

/// What a binding's control reads this sample, before modifiers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    pub value: Vec2,
    /// For digital controls: pressed and released within this sample, with timestamps.
    pub pressed_ns: Option<u64>,
    pub released_ns: Option<u64>,
    pub digital: bool,
    /// For digital controls: down at the end of the sample.
    pub down: bool,
    /// The physical stick an analog stick reading came from, whose dead zone applies.
    pub stick: Option<Side>,
}

impl Reading {
    /// The control whose player dead zone applies when a remap reads `bound` from the other
    /// stick (INPUT-21).
    pub fn tuned_as(&self, bound: &Control) -> Option<Control> {
        match (self.stick, bound.pad_side()) {
            (Some(stick), Some((side, false))) if stick != side => Some(Control::PadStick(stick)),
            _ => None,
        }
    }
}

/// The remap layer's shift while it is held (INPUT-21).
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeldShift {
    key: ControlKey,
    since_ns: u64,
    /// Something else was pressed or pushed since it went down, so it is no tap.
    used: bool,
    /// Its tap time ran out, and whether it reads as its own pair is settled.
    settled: bool,
}

/// One player's control state, merged across the devices assigned to the player.
///
/// Buttons are tracked by the control they read as: an event finds that control through the
/// player's remap when it goes down, and keeps it until it is let go. Axes are kept as the
/// device sends them and go through the remap when they are read.
#[derive(Clone, Debug, Default)]
pub(crate) struct PlayerControls {
    pub keys: BTreeMap<KeyCode, ButtonTrack>,
    pub mouse: BTreeMap<MouseButton, ButtonTrack>,
    pub pad: BTreeMap<PadButton, ButtonTrack>,
    pub axes: BTreeMap<PadAxis, f32>,
    pub mouse_delta: Vec2,
    pub wheel: f32,
    pub cursor: Option<Vec2>,
    /// Controls a rebind capture took. They read as released or centred until they rest.
    pub suppressed: BTreeSet<ControlKey>,
    /// Controls that had an event in the current sample.
    pub touched: BTreeSet<ControlKey>,
    /// The touch layout's buttons, by index (INPUT-19).
    pub touch_buttons: BTreeMap<u8, ButtonTrack>,
    /// Taps on the touch layout's sticks, by index (INPUT-20).
    pub touch_taps: BTreeMap<u8, ButtonTrack>,
    /// Fingers on the touch layout's controls.
    pub touch: TouchState,
    /// The player's remap (INPUT-21).
    remap: Option<Routes>,
    shift: Option<HeldShift>,
    /// Every physical button that is down, with the control it reads as.
    held: BTreeMap<ControlKey, ControlKey>,
    /// Every physical trigger off its rest, with the axis it reads as.
    pulled: BTreeMap<PadAxis, PadAxis>,
    /// Where bindings read the right stick after each event of the sample, for the flick
    /// stick. `None` when the device's own right-stick events say the same.
    look_stick: Option<Vec<(u64, Vec2)>>,
}

/// An axis this far from rest counts as moved, for capture and for un-suppressing.
pub(crate) const CAPTURE_AXIS: f32 = 0.5;
const REST_AXIS: f32 = 0.25;
/// A trigger past this is off its rest and keeps the axis it reads as.
const TRIGGER_REST: f32 = 0.05;

impl PlayerControls {
    pub fn begin_sample(&mut self) {
        for track in self
            .keys
            .values_mut()
            .chain(self.mouse.values_mut())
            .chain(self.pad.values_mut())
            .chain(self.touch_buttons.values_mut())
            .chain(self.touch_taps.values_mut())
        {
            track.pressed = false;
            track.released = false;
        }
        self.touch.begin_sample();
        self.mouse_delta = Vec2::ZERO;
        self.wheel = 0.0;
        self.touched.clear();
        match (&self.remap, &mut self.look_stick) {
            (Some(_), Some(log)) => log.clear(),
            (_, log) => *log = None,
        }
    }

    /// Changes the player's remap from `t_ns` on. A button or trigger already down keeps the
    /// control it reads as until it is let go; sticks change at once. A shift must be pressed
    /// again to count.
    pub fn set_remap(&mut self, remap: Option<Routes>, t_ns: u64) {
        self.remap = remap;
        self.shift = None;
        self.look_stick = Some(vec![(t_ns, self.stick(Side::Right).0)]);
    }

    pub fn remap(&self) -> Option<&Routes> {
        self.remap.as_ref()
    }

    /// See [`Self::look_stick`].
    pub fn look_stick(&self) -> Option<&[(u64, Vec2)]> {
        self.look_stick.as_deref()
    }

    /// Settles what fell due by the end of the sample.
    pub fn end_sample(&mut self, now_ns: u64) {
        self.settle_shift(now_ns);
        self.log_look_stick(now_ns);
    }

    /// Notes the right stick as bindings read it, when a remap moved it.
    pub fn log_look_stick(&mut self, t_ns: u64) {
        if self.remap.is_none() {
            return;
        }
        let value = self.stick(Side::Right).0;
        let log = self.look_stick.get_or_insert_default();
        if log.last().is_none_or(|(_, last)| *last != value) {
            log.push((t_ns, value));
        }
    }

    /// What a physical control reads as now.
    fn route(&self, key: ControlKey) -> ControlKey {
        match &self.remap {
            Some(remap) => remap.read_as(key, self.shift.is_some()),
            None => key,
        }
    }

    /// The control a physical button or key reads as: while it is down, the one it went down as.
    fn button_route(&self, key: ControlKey) -> ControlKey {
        self.held
            .get(&key)
            .copied()
            .unwrap_or_else(|| self.route(key))
    }

    /// The axis a physical axis reads as. A trigger keeps the one it was pulled as.
    fn axis_route(&self, axis: PadAxis) -> PadAxis {
        if let Some(to) = self.pulled.get(&axis) {
            return *to;
        }
        match self.route(ControlKey::PadAxis(axis)) {
            ControlKey::PadAxis(to) => to,
            _ => axis,
        }
    }

    /// Once the shift has been down longer than a tap by `t_ns` with nothing else in use, it
    /// reads as its own pair in the layer, from the instant the tap time ran out.
    fn settle_shift(&mut self, t_ns: u64) {
        let Some(shift) = self.shift else { return };
        let due_ns = shift
            .since_ns
            .saturating_add(crate::trigger::secs_to_ns(SHIFT_TAP_SECS));
        if shift.settled || t_ns <= due_ns {
            return;
        }
        self.shift = Some(HeldShift {
            settled: true,
            ..shift
        });
        let alone =
            !shift.used && self.held.is_empty() && self.axes.values().all(|v| v.abs() < REST_AXIS);
        if let Some(to) = self.remap.as_ref().and_then(Routes::held_shift)
            && alone
        {
            self.held.insert(shift.key, to);
            self.track_button(to, true, due_ns);
        }
    }

    /// True if any of `keys` had an event in the current sample.
    pub fn touched_any(&self, keys: &[ControlKey]) -> bool {
        keys.iter().any(|k| self.touched.contains(k))
    }

    /// Fits the touch state to `setup` and releases, at `t_ns`, the buttons held under a
    /// finger that the layout lost or the game hid.
    pub fn fit_touch(&mut self, setup: &TouchSetup, t_ns: u64) {
        for i in self.touch.fit(setup) {
            self.touched.insert(ControlKey::TouchButton(i));
            self.button(ControlKey::TouchButton(i), false, t_ns);
        }
    }

    /// Applies an event with the game's touch controls: a finger to the touch controls, and the
    /// pointer's mouse events, unless a finger on a control made them, to [`Self::apply`].
    pub fn apply_with_touch(&mut self, kind: &RawInputKind, t_ns: u64, setup: &TouchSetup) {
        if let RawInputKind::Touch {
            id,
            phase,
            x,
            y,
            primary,
        } = *kind
        {
            if !(x.is_finite() && y.is_finite()) {
                return;
            }
            // A button the layout lost, or the game hid, while a finger held it is released
            // now: its finger's lift would find no button to release.
            self.fit_touch(setup, t_ns);
            let out = self
                .touch
                .apply(setup, id, phase, Vec2::new(x, y), primary, t_ns);
            if let Some(i) = out.stick {
                self.touched.insert(ControlKey::TouchStick(i));
            }
            if let Some(i) = out.aim {
                self.touched.insert(ControlKey::TouchAim(i));
            }
            if let Some((i, pressed)) = out.button {
                self.touched.insert(ControlKey::TouchButton(i));
                self.button(ControlKey::TouchButton(i), pressed, t_ns);
            }
            if let Some(i) = out.tap {
                // A tap is a press and a release at its lift, as one click.
                self.touched.insert(ControlKey::TouchTap(i));
                self.button(ControlKey::TouchTap(i), true, t_ns);
                self.button(ControlKey::TouchTap(i), false, t_ns);
            }
            return;
        }
        if self.touch.swallows(kind) {
            return;
        }
        self.apply(kind, t_ns);
    }

    pub fn apply(&mut self, kind: &RawInputKind, t_ns: u64) {
        let key = match *kind {
            RawInputKind::Key { key, .. } => Some(ControlKey::Key(key)),
            RawInputKind::MouseButton { button, .. } => Some(ControlKey::Mouse(button)),
            RawInputKind::PadButton { button, .. } => Some(ControlKey::PadButton(button)),
            RawInputKind::PadAxis { axis, .. } => Some(ControlKey::PadAxis(axis)),
            RawInputKind::MouseMove { .. } => Some(ControlKey::MouseDelta),
            RawInputKind::MouseWheel { .. } => Some(ControlKey::MouseWheel),
            RawInputKind::MousePosition { .. }
            | RawInputKind::PadMotion { .. }
            | RawInputKind::Char(_)
            | RawInputKind::ImePreedit { .. }
            | RawInputKind::ImeCommit { .. }
            | RawInputKind::Touch { .. } => None,
        };
        self.touched.extend(key.map(|key| match key {
            ControlKey::PadAxis(axis) => ControlKey::PadAxis(self.axis_route(axis)),
            key => self.button_route(key),
        }));
        match *kind {
            RawInputKind::Key {
                key,
                pressed,
                repeat,
            } => {
                if !repeat {
                    self.button(ControlKey::Key(key), pressed, t_ns);
                }
            }
            RawInputKind::MouseButton { button, pressed } => {
                self.button(ControlKey::Mouse(button), pressed, t_ns)
            }
            RawInputKind::PadButton { button, pressed } => {
                self.button(ControlKey::PadButton(button), pressed, t_ns)
            }
            RawInputKind::PadAxis { axis, value } => {
                let key = ControlKey::PadAxis(axis);
                let value = if value.is_finite() { value } else { 0.0 };
                if self.suppressed.contains(&key) {
                    if value.abs() < REST_AXIS {
                        self.suppressed.remove(&key);
                    } else {
                        self.axes.insert(axis, 0.0);
                        return;
                    }
                }
                self.settle_shift(t_ns);
                let was = self.axes.insert(axis, value).unwrap_or(0.0);
                if let Some(shift) = &mut self.shift
                    && was.abs() < REST_AXIS
                    && value.abs() >= REST_AXIS
                {
                    shift.used = true;
                }
                if axis.is_trigger() {
                    if value.abs() > TRIGGER_REST {
                        let to = self.axis_route(axis);
                        self.pulled.insert(axis, to);
                    } else {
                        self.pulled.remove(&axis);
                    }
                }
            }
            RawInputKind::MouseMove { dx, dy } => {
                if dx.is_finite() && dy.is_finite() {
                    self.mouse_delta += Vec2::new(dx, dy);
                }
            }
            RawInputKind::MouseWheel { dy, .. } => {
                if dy.is_finite() {
                    self.wheel += dy;
                }
            }
            RawInputKind::MousePosition { x, y } => self.cursor = Some(Vec2::new(x, y)),
            // Motion goes to the gyro look, and text to text fields, not to actions. The
            // pointer's finger reaches actions as the cursor and the left button.
            RawInputKind::PadMotion { .. }
            | RawInputKind::Char(_)
            | RawInputKind::ImePreedit { .. }
            | RawInputKind::ImeCommit { .. }
            | RawInputKind::Touch { .. } => {}
        }
    }

    fn track_mut(&mut self, key: ControlKey) -> Option<&mut ButtonTrack> {
        match key {
            ControlKey::Key(k) => Some(self.keys.entry(k).or_default()),
            ControlKey::Mouse(b) => Some(self.mouse.entry(b).or_default()),
            ControlKey::PadButton(b) => Some(self.pad.entry(b).or_default()),
            ControlKey::TouchButton(b) => Some(self.touch_buttons.entry(b).or_default()),
            ControlKey::TouchTap(s) => Some(self.touch_taps.entry(s).or_default()),
            _ => None,
        }
    }

    /// A physical button or key went down or was let go.
    fn button(&mut self, key: ControlKey, pressed: bool, t_ns: u64) {
        if self.suppressed.contains(&key) {
            if !pressed {
                self.suppressed.remove(&key);
            }
            return;
        }
        self.settle_shift(t_ns);
        if pressed {
            if self.held.contains_key(&key) || self.shift.is_some_and(|s| s.key == key) {
                return;
            }
            if self.remap.as_ref().and_then(Routes::shift) == Some(key) {
                self.shift = Some(HeldShift {
                    key,
                    since_ns: t_ns,
                    used: false,
                    settled: false,
                });
                return;
            }
            if let Some(shift) = &mut self.shift {
                shift.used = true;
            }
            let to = self.route(key);
            self.held.insert(key, to);
            self.track_button(to, true, t_ns);
            return;
        }
        let shift = self.shift.take_if(|s| s.key == key);
        if let Some(to) = self.held.remove(&key) {
            // Another button that reads as the same control may still hold it.
            if !self.held.values().any(|held| *held == to) {
                self.track_button(to, false, t_ns);
            }
        } else if let Some(shift) = shift
            && !shift.used
            && !shift.settled
        {
            // Tapped alone: its own press and release, at the times they were made.
            let to = self.route(key);
            self.touched.insert(to);
            self.track_button(to, true, shift.since_ns);
            if !self.held.values().any(|held| *held == to) {
                self.track_button(to, false, t_ns);
            }
        }
    }

    /// A control as bindings read it went down or was let go.
    fn track_button(&mut self, key: ControlKey, pressed: bool, t_ns: u64) {
        let Some(track) = self.track_mut(key) else {
            return;
        };
        if pressed {
            if !track.down {
                track.pressed = true;
                track.pressed_ns = t_ns;
            }
            track.down = true;
        } else {
            if track.down {
                track.released = true;
                track.released_ns = t_ns;
            }
            track.down = false;
        }
    }

    /// Forgets a physical control taken by a rebind capture until it returns to rest.
    pub fn suppress(&mut self, key: ControlKey) {
        let to = self.button_route(key);
        self.held.remove(&key);
        self.shift.take_if(|s| s.key == key);
        if !self.held.values().any(|held| *held == to)
            && let Some(track) = self.track_mut(to)
        {
            *track = ButtonTrack::default();
        }
        if let ControlKey::PadAxis(axis) = key {
            self.axes.insert(axis, 0.0);
            self.pulled.remove(&axis);
        }
        self.suppressed.insert(key);
    }

    /// A physical axis, before any remap.
    pub fn axis(&self, axis: PadAxis) -> f32 {
        self.axes.get(&axis).copied().unwrap_or(0.0)
    }

    /// One axis as bindings read it: of the physical axes that read as it, the one pushed
    /// furthest.
    fn read_axis(&self, axis: PadAxis) -> (f32, PadAxis) {
        if self.remap.is_none() && self.pulled.iter().all(|(from, to)| from == to) {
            return (self.axis(axis), axis);
        }
        let mut best = (0.0f32, axis);
        for (&from, &value) in &self.axes {
            if self.axis_route(from) == axis && value.abs() > best.0.abs() {
                best = (value, from);
            }
        }
        best
    }

    /// A stick as bindings read it, and the physical stick it came from: of the physical
    /// sticks that read as it, the one pushed furthest.
    fn stick(&self, side: Side) -> (Vec2, Side) {
        let (x, y) = stick_axes(side);
        let physical = |s: Side| {
            let (x, y) = stick_axes(s);
            Vec2::new(self.axis(x), self.axis(y))
        };
        if self.remap.is_none() {
            return (physical(side), side);
        }
        let mut best = (Vec2::ZERO, side);
        let mut whole = false;
        for from in [side, other_side(side)] {
            let (fx, fy) = stick_axes(from);
            if (self.axis_route(fx), self.axis_route(fy)) == (x, y) {
                whole = true;
                let value = physical(from);
                if value.length() > best.0.length() {
                    best = (value, from);
                }
            }
        }
        if !whole {
            // Axes remapped one by one.
            let ((vx, from), (vy, _)) = (self.read_axis(x), self.read_axis(y));
            best = (Vec2::new(vx, vy), axis_side(from));
        }
        best
    }

    fn track(&self, key: ControlKey) -> ButtonTrack {
        match key {
            ControlKey::Key(k) => self.keys.get(&k).copied().unwrap_or_default(),
            ControlKey::Mouse(b) => self.mouse.get(&b).copied().unwrap_or_default(),
            ControlKey::PadButton(b) => self.pad.get(&b).copied().unwrap_or_default(),
            ControlKey::TouchButton(b) => self.touch_buttons.get(&b).copied().unwrap_or_default(),
            ControlKey::TouchTap(s) => self.touch_taps.get(&s).copied().unwrap_or_default(),
            _ => ButtonTrack::default(),
        }
    }

    fn digital(&self, key: ControlKey) -> Reading {
        let track = self.track(key);
        let live = track.down || track.pressed;
        Reading {
            value: Vec2::new(f32::from(u8::from(live)), 0.0),
            pressed_ns: track.pressed.then_some(track.pressed_ns),
            released_ns: track.released.then_some(track.released_ns),
            digital: true,
            down: track.down,
            stick: None,
        }
    }

    fn analog(value: Vec2) -> Reading {
        Reading {
            value,
            pressed_ns: None,
            released_ns: None,
            digital: false,
            down: false,
            stick: None,
        }
    }

    /// Reads a control. Composite parts combine to a 2D value no longer than 1.
    pub fn read(&self, control: &Control) -> Reading {
        match control {
            Control::Key(key) => self.digital(ControlKey::Key(*key)),
            Control::MouseButton(button) => self.digital(ControlKey::Mouse(*button)),
            Control::Gamepad(button) => self.digital(ControlKey::PadButton(*button)),
            Control::MouseDelta => Self::analog(self.mouse_delta),
            Control::MouseWheel => Self::analog(Vec2::new(self.wheel, 0.0)),
            Control::PadStick(side) => {
                let (value, from) = self.stick(*side);
                Reading {
                    stick: Some(from),
                    ..Self::analog(value)
                }
            }
            Control::PadAxis(axis) => {
                let (value, from) = self.read_axis(*axis);
                Reading {
                    stick: (!from.is_trigger()).then(|| axis_side(from)),
                    ..Self::analog(Vec2::new(value, 0.0))
                }
            }
            Control::PadTrigger(side) => {
                let (value, _) = self.read_axis(trigger_axis(*side));
                Self::analog(Vec2::new(value.max(0.0), 0.0))
            }
            Control::TouchStick(id) => Self::analog(self.touch.stick(id.0)),
            Control::TouchButton(id) => self.digital(ControlKey::TouchButton(id.0)),
            Control::TouchAim(id) => Self::analog(self.touch.aim(id.0)),
            Control::TouchTap(id) => self.digital(ControlKey::TouchTap(id.0)),
            Control::Composite2D {
                up,
                down,
                left,
                right,
            } => {
                let part = |c: &Control| self.read(c).value.x.abs().min(1.0);
                let v = Vec2::new(part(right) - part(left), part(up) - part(down));
                let len = v.length();
                Self::analog(if len > 1.0 { v * (1.0 / len) } else { v })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_text_round_trips() {
        let controls = [
            Control::Key(KeyCode::W),
            Control::MouseButton(MouseButton::Right),
            Control::MouseDelta,
            Control::MouseWheel,
            Control::Gamepad(PadButton::South),
            Control::PadStick(Side::Left),
            Control::PadAxis(PadAxis::RightY),
            Control::PadTrigger(Side::Right),
            Control::TouchStick(TouchStickId(0)),
            Control::TouchButton(TouchButtonId(3)),
            Control::TouchAim(TouchButtonId(255)),
            Control::TouchTap(TouchStickId(1)),
            Control::Composite2D {
                up: Box::new(Control::Key(KeyCode::W)),
                down: Box::new(Control::Key(KeyCode::S)),
                left: Box::new(Control::Key(KeyCode::A)),
                right: Box::new(Control::Key(KeyCode::D)),
            },
        ];
        for control in controls {
            let text = control.to_string();
            assert_eq!(text.parse::<Control>().unwrap(), control, "{text}");
        }
        assert!("Key:NoSuchKey".parse::<Control>().is_err());
        assert!("Pad".parse::<Control>().is_err());
        assert!("TouchButton:256".parse::<Control>().is_err());
        assert!("Composite2D(Key:W)".parse::<Control>().is_err());
        assert_eq!(
            Control::PadStick(Side::Left).family(),
            DeviceFamily::Gamepad
        );
    }

    #[test]
    fn composite_diagonals_stay_inside_the_unit_circle() {
        let mut controls = PlayerControls::default();
        controls.apply(
            &RawInputKind::Key {
                key: KeyCode::W,
                pressed: true,
                repeat: false,
            },
            1,
        );
        controls.apply(
            &RawInputKind::Key {
                key: KeyCode::D,
                pressed: true,
                repeat: false,
            },
            2,
        );
        let wasd: Control = "Composite2D(Key:W,Key:S,Key:A,Key:D)".parse().unwrap();
        let v = controls.read(&wasd).value;
        assert!((v.length() - 1.0).abs() < 1e-6);
        assert!(v.x > 0.0 && v.y > 0.0);
    }
}
