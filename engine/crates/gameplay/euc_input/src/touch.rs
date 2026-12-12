//! On-screen touch controls for phones and tablets (INPUT-19): floating sticks and buttons a
//! game lays out, bound to actions like any other control.
//!
//! A game sets a [`TouchLayout`] on the [`crate::ActionMap`] (in window pixels, the space of
//! the cursor) and binds `Control::TouchStick(id)`, `Control::TouchButton(id)` and
//! `Control::TouchAim(id)`, where an id is the control's index in the layout. Platform reports
//! every finger with its id (PLAT-37's `RawInputKind::Touch`), so several work at once:
//!
//! - A finger that starts in a stick's `region` (and no button) centres the stick where it
//!   touched. The stick reads the finger's offset over `radius_px` (up and right positive, as
//!   a pad's stick), zero inside `dead_zone` and at most 1, so speed follows how far it is
//!   pushed. Pushed past its radius, the stick's base follows the finger. On release the value
//!   is zero; [`TouchStickView::facing`] keeps the last direction for a game that keeps facing.
//! - A finger that lifts from a stick within `input.touch_tap_secs` of touching, never having
//!   left the dead zone, is a tap (INPUT-20): `Control::TouchTap(id)` is pressed and released
//!   in that sample and [`TouchStickView::tap`] says where, so a game that also walks by
//!   tapping needs no timing of its own. The stick read zero throughout.
//! - A finger that starts within a button's radius presses it, a digital control, so a hold
//!   is the trigger's `held_secs`. While held, its drag from where it touched, over
//!   `radius_px`, is the button's aim (`TouchAim`), kept through the sample it is released in
//!   so a cast that fires on release reads where it was aimed.
//! - A finger belongs to the control it started on until it lifts, wherever it moves.
//! - A button the game hides ([`crate::ActionMap::set_touch_button_hidden`], INPUT-20) takes
//!   no fingers, is released at once if a finger holds it, and its view says `hidden`, so it is
//!   not drawn. A game shows buttons by its state without swapping layouts.
//! - A finger that starts on no control is the pointer's, as PLAT-37 makes the first one; the
//!   pointer's finger that starts on a control does not also move the cursor or click.
//!
//! Whether the controls take fingers is [`TouchControls`] (`input.touch_controls`): `Auto`
//! takes them once the last pointer used was a finger, so a mouse player never sees them.
//! [`crate::ActionMap::touch_view`] gives what to draw.

use std::collections::{BTreeMap, BTreeSet};

use euc_math::Vec2;
use euc_platform::{MouseButton, RawInputKind, TouchPhase};
use euc_reflect::settings::SettingValue;

/// `input.touch_controls`: `auto`, `on` or `off`.
pub const TOUCH_CONTROLS_KEY: &str = "input.touch_controls";

/// `input.touch_tap_secs`: how quickly a finger lifts from a stick, never having left its dead
/// zone, for it to be a tap (INPUT-20).
pub const TOUCH_TAP_SECS_KEY: &str = "input.touch_tap_secs";

/// The default of `input.touch_tap_secs`.
pub const TOUCH_TAP_SECS_DEFAULT: f32 = 0.25;

/// `input.touch_tap_secs` from resolved settings: unset or not a number is the default, and it
/// is kept within 0.05 to 1 second, the range the setting declares.
pub fn touch_tap_secs(get: impl Fn(&str) -> Option<SettingValue>) -> f32 {
    get(TOUCH_TAP_SECS_KEY)
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .map_or(TOUCH_TAP_SECS_DEFAULT, |v| v.clamp(0.05, 1.0) as f32)
}

/// A stick of the layout: its index in [`TouchLayout::sticks`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TouchStickId(pub u8);

/// A button of the layout: its index in [`TouchLayout::buttons`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TouchButtonId(pub u8);

/// A rectangle in window pixels, `min` at its top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchRect {
    pub min: Vec2,
    pub max: Vec2,
}

impl TouchRect {
    pub fn new(min: Vec2, max: Vec2) -> Self {
        Self { min, max }
    }

    /// Whether `p` is inside, edges included.
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
}

/// A floating stick: it centres where a finger first touches inside `region`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchStick {
    pub region: TouchRect,
    /// The push, in window pixels, that reads as full.
    pub radius_px: f32,
    /// The share of the radius, 0 to 1, that reads as zero.
    pub dead_zone: f32,
}

/// A round button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchButton {
    pub center: Vec2,
    /// Its size, in window pixels, and the drag that reads as full aim.
    pub radius_px: f32,
    /// The share of the radius, 0 to 1, a drag must pass before it aims: a tap aims nowhere.
    pub dead_zone: f32,
}

/// The game's touch controls, in window pixels. A game sets a new one when the window resizes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TouchLayout {
    pub sticks: Vec<TouchStick>,
    pub buttons: Vec<TouchButton>,
}

/// Whether touch controls take fingers and show (`input.touch_controls`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TouchControls {
    /// Once the last pointer used was a finger: on a phone after its first touch, and gone
    /// again when a mouse moves.
    #[default]
    Auto,
    On,
    Off,
}

impl TouchControls {
    /// The player's choice from resolved settings; unset or unknown is `Auto`.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        match get(TOUCH_CONTROLS_KEY)
            .and_then(|v| v.as_str().map(str::to_owned))
            .as_deref()
        {
            Some("on") => Self::On,
            Some("off") => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// Whether a window `width` by `height` is upright, so a game that plays in landscape asks the
/// player to turn the phone.
pub fn turn_to_landscape(width: u32, height: u32) -> bool {
    height > width
}

/// A stick's value for a finger at `finger` over a base at `base`: the offset over the radius,
/// up and right positive, zero inside the dead zone and rescaled past it, at most 1 long.
pub fn stick_value(base: Vec2, finger: Vec2, radius_px: f32, dead_zone: f32) -> Vec2 {
    let offset = Vec2::new(finger.x - base.x, base.y - finger.y);
    reach(offset, radius_px, dead_zone)
}

/// `offset` over `radius`, with the dead zone, at most 1 long.
fn reach(offset: Vec2, radius_px: f32, dead_zone: f32) -> Vec2 {
    if !radius_px.is_finite() || radius_px <= 0.0 || !offset.x.is_finite() || !offset.y.is_finite()
    {
        return Vec2::ZERO;
    }
    let dead = dead_zone.clamp(0.0, 0.99);
    let len = offset.length() / radius_px;
    if len <= dead {
        return Vec2::ZERO;
    }
    let scaled = ((len - dead) / (1.0 - dead)).min(1.0);
    offset * (scaled / (len * radius_px))
}

/// What to draw for one stick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchStickView {
    /// The base: where the finger touched (or followed to), or the region's centre at rest.
    pub base: Vec2,
    /// The knob: the finger, at most the radius from the base.
    pub knob: Vec2,
    pub radius_px: f32,
    /// A finger holds it.
    pub active: bool,
    /// Its value now.
    pub value: Vec2,
    /// The last direction it was pushed in (a unit vector, up and right positive), kept on
    /// release; zero before the first push.
    pub facing: Vec2,
    /// Where a tap on the stick lifted, in window pixels, in the sample it lifted in
    /// (`Control::TouchTap`, INPUT-20); `None` otherwise.
    pub tap: Option<Vec2>,
}

/// What to draw for one button.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchButtonView {
    pub center: Vec2,
    pub radius_px: f32,
    pub pressed: bool,
    /// Its aim now (up and right positive, at most 1 long).
    pub aim: Vec2,
    /// The game hid it (INPUT-20): it takes no fingers and is not drawn.
    pub hidden: bool,
}

/// A player's touch controls as they stand, for drawing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TouchView {
    /// Whether the controls take fingers now; a game draws them only then.
    pub shown: bool,
    pub sticks: Vec<TouchStickView>,
    pub buttons: Vec<TouchButtonView>,
}

/// The control a finger started on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Stick(u8),
    Button(u8),
    /// No control: the pointer's, or nothing.
    Free,
}

#[derive(Clone, Copy, Debug, Default)]
struct StickState {
    finger: Option<u64>,
    base: Vec2,
    knob: Vec2,
    value: Vec2,
    facing: Vec2,
    /// When the finger touched.
    started_ns: u64,
    /// The finger has left the dead zone since it touched: it is no tap.
    pushed: bool,
    /// Where a tap lifted this sample.
    tap: Option<Vec2>,
}

#[derive(Clone, Copy, Debug, Default)]
struct ButtonState {
    finger: Option<u64>,
    start: Vec2,
    aim: Vec2,
}

/// What a touch event did to a player's controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TouchOutcome {
    pub stick: Option<u8>,
    /// A button pressed (`Some(true)`) or released.
    pub button: Option<(u8, bool)>,
    /// The button whose aim moved.
    pub aim: Option<u8>,
    /// The stick tapped.
    pub tap: Option<u8>,
}

/// What the touch controls are, shared by every player: the layout, whether they take fingers,
/// the buttons the game hid and the tap time.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TouchSetup {
    pub layout: TouchLayout,
    pub mode: TouchControls,
    pub hidden: BTreeSet<u8>,
    pub tap_ns: u64,
}

impl Default for TouchSetup {
    fn default() -> Self {
        Self {
            layout: TouchLayout::default(),
            mode: TouchControls::default(),
            hidden: BTreeSet::new(),
            tap_ns: crate::trigger::secs_to_ns(TOUCH_TAP_SECS_DEFAULT),
        }
    }
}

/// One player's fingers on the touch controls.
#[derive(Clone, Debug, Default)]
pub(crate) struct TouchState {
    fingers: BTreeMap<u64, Owner>,
    sticks: Vec<StickState>,
    buttons: Vec<ButtonState>,
    /// The pointer's finger started on a control: the mouse events it makes are not the
    /// pointer's until it lifts.
    pointer_claimed: bool,
    /// The last pointer used was a finger, for `Auto`.
    touch_last: bool,
}

impl TouchState {
    /// Whether the controls take fingers now.
    pub fn shown(&self, mode: TouchControls) -> bool {
        match mode {
            TouchControls::On => true,
            TouchControls::Off => false,
            TouchControls::Auto => self.touch_last,
        }
    }

    /// Fits the state to `setup`'s layout: a control gone lets its finger go, and a hidden
    /// button lets its finger go to no control until it lifts. Returns the buttons that were
    /// held and are gone or hidden, which the caller releases (empty, with no allocation, when
    /// none was).
    pub(crate) fn fit(&mut self, setup: &TouchSetup) -> Vec<u8> {
        let layout = &setup.layout;
        let mut dropped = Vec::new();
        for (i, b) in self.buttons.iter_mut().enumerate() {
            let Some(f) = b.finger else { continue };
            if i >= layout.buttons.len() {
                self.fingers.remove(&f);
            } else if setup.hidden.contains(&(i as u8)) {
                self.fingers.insert(f, Owner::Free);
                b.finger = None;
                b.aim = Vec2::ZERO;
            } else {
                continue;
            }
            dropped.push(i as u8);
        }
        for s in self.sticks.iter().skip(layout.sticks.len()) {
            if let Some(f) = s.finger {
                self.fingers.remove(&f);
            }
        }
        self.sticks
            .resize(layout.sticks.len(), StickState::default());
        self.buttons
            .resize(layout.buttons.len(), ButtonState::default());
        dropped
    }

    /// The start of a sample: a button released last sample no longer aims, and a tap is
    /// over.
    pub fn begin_sample(&mut self) {
        for button in &mut self.buttons {
            if button.finger.is_none() {
                button.aim = Vec2::ZERO;
            }
        }
        for stick in &mut self.sticks {
            stick.tap = None;
        }
    }

    /// Whether the pointer event `kind` belongs to a finger on a control, and so is not the
    /// pointer's. Notes a mouse used with no finger down, for `Auto`.
    pub fn swallows(&mut self, kind: &RawInputKind) -> bool {
        let pointer = matches!(
            kind,
            RawInputKind::MousePosition { .. }
                | RawInputKind::MouseButton {
                    button: MouseButton::Left,
                    ..
                }
        );
        if pointer && self.pointer_claimed {
            return true;
        }
        let mouse = matches!(
            kind,
            RawInputKind::MouseMove { .. }
                | RawInputKind::MouseWheel { .. }
                | RawInputKind::MousePosition { .. }
                | RawInputKind::MouseButton { .. }
        );
        // A finger's own pointer events come while it is down; any other is a mouse's.
        if mouse && self.fingers.is_empty() {
            self.touch_last = false;
        }
        false
    }

    /// Applies a finger's event at `t_ns`.
    pub fn apply(
        &mut self,
        setup: &TouchSetup,
        id: u64,
        phase: TouchPhase,
        at: Vec2,
        primary: bool,
        t_ns: u64,
    ) -> TouchOutcome {
        let (layout, mode) = (&setup.layout, setup.mode);
        self.fit(setup);
        let mut out = TouchOutcome::default();
        let shown = self.shown(mode);
        self.touch_last = true;
        // A second start for a finger already down (a lost lift) moves it: its control is
        // not claimed twice.
        let phase = if phase == TouchPhase::Started && self.fingers.contains_key(&id) {
            TouchPhase::Moved
        } else {
            phase
        };
        let owner = match phase {
            TouchPhase::Started => {
                let owner = if shown {
                    self.claim(setup, at)
                } else {
                    Owner::Free
                };
                self.fingers.insert(id, owner);
                if primary {
                    self.pointer_claimed = owner != Owner::Free;
                }
                match owner {
                    Owner::Stick(i) => {
                        let stick = &mut self.sticks[usize::from(i)];
                        *stick = StickState {
                            finger: Some(id),
                            base: at,
                            knob: at,
                            value: Vec2::ZERO,
                            facing: stick.facing,
                            started_ns: t_ns,
                            pushed: false,
                            tap: None,
                        };
                        out.stick = Some(i);
                    }
                    Owner::Button(i) => {
                        self.buttons[usize::from(i)] = ButtonState {
                            finger: Some(id),
                            start: at,
                            aim: Vec2::ZERO,
                        };
                        out.button = Some((i, true));
                        out.aim = Some(i);
                    }
                    Owner::Free => {}
                }
                return out;
            }
            _ => self.fingers.get(&id).copied().unwrap_or(Owner::Free),
        };
        let up = phase.is_up();
        if up {
            self.fingers.remove(&id);
            if primary {
                self.pointer_claimed = false;
            }
        }
        match owner {
            Owner::Stick(i) => {
                let (Some(spec), Some(stick)) = (
                    layout.sticks.get(usize::from(i)),
                    self.sticks.get_mut(usize::from(i)),
                ) else {
                    return out;
                };
                if stick.finger != Some(id) {
                    return out;
                }
                out.stick = Some(i);
                if up {
                    // A quick lift that never left the dead zone is a tap; a cancel (the
                    // system took the finger) is not.
                    let still =
                        stick_value(stick.base, at, spec.radius_px, spec.dead_zone) == Vec2::ZERO;
                    if phase == TouchPhase::Ended
                        && still
                        && !stick.pushed
                        && t_ns.saturating_sub(stick.started_ns) <= setup.tap_ns
                    {
                        stick.tap = Some(at);
                        out.tap = Some(i);
                    }
                    stick.finger = None;
                    stick.value = Vec2::ZERO;
                    stick.knob = stick.base;
                    return out;
                }
                // Past the radius, the base follows the finger.
                let offset = at - stick.base;
                let len = offset.length();
                if spec.radius_px > 0.0 && len > spec.radius_px {
                    stick.base = at - offset * (spec.radius_px / len);
                }
                stick.knob = at;
                stick.value = stick_value(stick.base, at, spec.radius_px, spec.dead_zone);
                if let Some(dir) = stick.value.try_normalize() {
                    stick.facing = dir;
                    stick.pushed = true;
                }
            }
            Owner::Button(i) => {
                let (Some(spec), Some(button)) = (
                    layout.buttons.get(usize::from(i)),
                    self.buttons.get_mut(usize::from(i)),
                ) else {
                    return out;
                };
                if button.finger != Some(id) {
                    return out;
                }
                // A lift keeps the aim it had; a cancel (the system took the finger) aims
                // nowhere.
                if phase != TouchPhase::Cancelled {
                    let drag = Vec2::new(at.x - button.start.x, button.start.y - at.y);
                    button.aim = reach(drag, spec.radius_px, spec.dead_zone);
                } else {
                    button.aim = Vec2::ZERO;
                }
                out.aim = Some(i);
                if up {
                    button.finger = None;
                    out.button = Some((i, false));
                }
            }
            Owner::Free => {}
        }
        out
    }

    /// The control a finger touching at `at` starts on: the nearest free shown button whose
    /// circle holds it, else the first free stick whose region does.
    fn claim(&self, setup: &TouchSetup, at: Vec2) -> Owner {
        let layout = &setup.layout;
        let button = layout
            .buttons
            .iter()
            .enumerate()
            .filter(|(i, b)| {
                self.buttons.get(*i).is_some_and(|s| s.finger.is_none())
                    && !setup.hidden.contains(&(*i as u8))
                    && at.distance(b.center) <= b.radius_px
            })
            .min_by(|(_, a), (_, b)| at.distance(a.center).total_cmp(&at.distance(b.center)));
        if let Some((i, _)) = button {
            return Owner::Button(i as u8);
        }
        layout
            .sticks
            .iter()
            .enumerate()
            .find(|(i, s)| {
                self.sticks.get(*i).is_some_and(|st| st.finger.is_none()) && s.region.contains(at)
            })
            .map_or(Owner::Free, |(i, _)| Owner::Stick(i as u8))
    }

    /// A stick's value now.
    pub fn stick(&self, id: u8) -> Vec2 {
        self.sticks
            .get(usize::from(id))
            .map_or(Vec2::ZERO, |s| s.value)
    }

    /// A button's aim now.
    pub fn aim(&self, id: u8) -> Vec2 {
        self.buttons
            .get(usize::from(id))
            .map_or(Vec2::ZERO, |b| b.aim)
    }

    /// What to draw.
    pub fn view(&self, setup: &TouchSetup) -> TouchView {
        let (layout, mode) = (&setup.layout, setup.mode);
        let sticks = layout
            .sticks
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let rest = (spec.region.min + spec.region.max) * 0.5;
                match self.sticks.get(i).filter(|s| s.finger.is_some()) {
                    Some(s) => TouchStickView {
                        base: s.base,
                        knob: s.knob,
                        radius_px: spec.radius_px,
                        active: true,
                        value: s.value,
                        facing: s.facing,
                        tap: s.tap,
                    },
                    None => TouchStickView {
                        base: rest,
                        knob: rest,
                        radius_px: spec.radius_px,
                        active: false,
                        value: Vec2::ZERO,
                        facing: self.sticks.get(i).map_or(Vec2::ZERO, |s| s.facing),
                        tap: self.sticks.get(i).and_then(|s| s.tap),
                    },
                }
            })
            .collect();
        let buttons = layout
            .buttons
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let state = self.buttons.get(i);
                TouchButtonView {
                    center: spec.center,
                    radius_px: spec.radius_px,
                    pressed: state.is_some_and(|b| b.finger.is_some()),
                    aim: state.map_or(Vec2::ZERO, |b| b.aim),
                    hidden: setup.hidden.contains(&(i as u8)),
                }
            })
            .collect();
        TouchView {
            shown: self.shown(mode),
            sticks,
            buttons,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_math_reads_push_distance_with_a_dead_zone() {
        let base = Vec2::new(100.0, 100.0);
        // Half way right, no dead zone.
        let v = stick_value(base, Vec2::new(150.0, 100.0), 100.0, 0.0);
        assert!((v.x - 0.5).abs() < 1e-6 && v.y == 0.0);
        // Up on screen is up.
        assert!(stick_value(base, Vec2::new(100.0, 50.0), 100.0, 0.0).y > 0.0);
        // Inside the dead zone: zero; at the edge of the radius: full; past it: still 1.
        assert_eq!(
            stick_value(base, Vec2::new(105.0, 100.0), 100.0, 0.1),
            Vec2::ZERO
        );
        let full = stick_value(base, Vec2::new(100.0, 200.0), 100.0, 0.1);
        assert!((full.length() - 1.0).abs() < 1e-6 && full.y < 0.0);
        let past = stick_value(base, Vec2::new(400.0, 100.0), 100.0, 0.1);
        assert!((past.length() - 1.0).abs() < 1e-6);
        // Rescaled past the dead zone: half way between it and the edge reads a half.
        let half = stick_value(base, Vec2::new(155.0, 100.0), 100.0, 0.1);
        assert!((half.x - 0.5).abs() < 1e-5, "{half:?}");
        assert_eq!(
            stick_value(base, Vec2::new(f32::NAN, 0.0), 100.0, 0.0),
            Vec2::ZERO
        );
        assert_eq!(stick_value(base, base, 0.0, 0.0), Vec2::ZERO);
    }

    #[test]
    fn upright_windows_ask_to_turn() {
        assert!(turn_to_landscape(390, 844));
        assert!(!turn_to_landscape(844, 390));
        assert!(!turn_to_landscape(500, 500));
    }

    #[test]
    fn the_tap_time_reads_from_settings() {
        assert_eq!(touch_tap_secs(|_| None), TOUCH_TAP_SECS_DEFAULT);
        let read = |v: f64| {
            touch_tap_secs(move |k| (k == TOUCH_TAP_SECS_KEY).then_some(SettingValue::Float(v)))
        };
        assert_eq!(read(0.4), 0.4f64 as f32);
        assert_eq!(read(9.0), 1.0);
        assert_eq!(read(0.0), 0.05);
        assert_eq!(read(f64::NAN), TOUCH_TAP_SECS_DEFAULT);
    }

    #[test]
    fn the_setting_reads_auto_on_and_off() {
        let read = |v: &'static str| {
            TouchControls::from_settings(move |k| {
                (k == TOUCH_CONTROLS_KEY).then(|| SettingValue::Text(v.into()))
            })
        };
        assert_eq!(read("on"), TouchControls::On);
        assert_eq!(read("off"), TouchControls::Off);
        assert_eq!(read("auto"), TouchControls::Auto);
        assert_eq!(TouchControls::from_settings(|_| None), TouchControls::Auto);
    }
}
