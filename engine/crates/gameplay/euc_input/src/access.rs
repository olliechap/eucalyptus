//! Hold assists and timing leniency (INPUT-11, `reviews/input11-ruling.md`).
//!
//! A game marks the button actions a player may hold another way
//! ([`crate::InputAction::holdable`]). For each of them the player picks a [`HoldAssist`]: hold
//! as usual, press once to start and again to stop, or press repeatedly. The assist runs in the
//! client's mapper, before [`crate::InputFrame`]: one latch per action takes the physical
//! presses and releases of the action's live `Down` and `Hold` bindings and hands those
//! triggers its own virtual edges, so holds, charges, modifiers and consumption work unchanged.
//! Frames carry the result and [`crate::InputFrameFlags::ACCESSIBILITY_TOGGLE`]; servers never
//! run it. No assist makes a press the player did not make.
//!
//! Timing leniency multiplies the windows of `Tap` and `DoubleTap` triggers and of the input
//! buffer's default window ([`crate::Trigger`], [`crate::ActionMap::consume_buffered`]).

use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};

use crate::remap::{Hand, ONE_HANDED_KEY, STICK_SWAP_KEY};
use crate::trigger::Edges;

/// `input.access.hold_assist` (live): how holdable actions are held by default: `off`,
/// `toggle` or `repeated_press`.
pub const HOLD_ASSIST_KEY: &str = "input.access.hold_assist";
/// `input.access.repeat_press_secs` (live): how long a repeated-press hold lasts after each
/// release.
pub const REPEAT_PRESS_SECS_KEY: &str = "input.access.repeat_press_secs";
/// `input.access.timing_leniency` (live): the multiplier on tap, double-tap and buffer windows.
pub const TIMING_LENIENCY_KEY: &str = "input.access.timing_leniency";
/// `input.access.copilot` (live): whether a second pad drives this player too.
pub const COPILOT_KEY: &str = "input.access.copilot";

/// The repeated-press window when the setting is not read: the row's default.
pub const REPEAT_PRESS_SECS_DEFAULT: f32 = 0.5;
/// The largest timing leniency, the top of the row's range.
pub const TIMING_LENIENCY_MAX: f32 = 3.0;
/// How far below the shortest `Hold` on its control a lenient `Tap` window stops, so a
/// tap-or-hold pair never both fire.
pub(crate) const LENIENT_TAP_GAP_SECS: f32 = 0.001;

/// How a player holds a holdable button action.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum HoldAssist {
    /// Hold the button, as the game binds it.
    #[default]
    Off,
    /// Each press flips the action on or off; releases do nothing.
    Toggle,
    /// The first press starts the hold; it lasts while the button is down and for
    /// `input.access.repeat_press_secs` after each release, and a press inside that window
    /// keeps it going.
    RepeatedPress,
}

impl HoldAssist {
    /// The setting's value: `off`, `toggle` or `repeated_press`.
    pub fn as_str(self) -> &'static str {
        match self {
            HoldAssist::Off => "off",
            HoldAssist::Toggle => "toggle",
            HoldAssist::RepeatedPress => "repeated_press",
        }
    }

    /// Reads a setting value; anything else is `None`.
    pub fn from_setting(value: &str) -> Option<Self> {
        match value {
            "off" => Some(HoldAssist::Off),
            "toggle" => Some(HoldAssist::Toggle),
            "repeated_press" => Some(HoldAssist::RepeatedPress),
            _ => None,
        }
    }
}

/// A player's hold and timing assists, from the `input.access.*` rows
/// ([`crate::InputTuning::access`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AccessTuning {
    /// The assist for every holdable action the player made no choice for.
    pub hold_assist: HoldAssist,
    /// How long a repeated-press hold lasts after the last release, in seconds.
    pub repeat_press_secs: f32,
    /// The multiplier on tap, double-tap and buffer windows, 1 to 3.
    pub timing_leniency: f32,
    /// Whether the sticks trade places (INPUT-21).
    pub stick_swap: bool,
    /// The hand that plays alone, for a one-handed layout (INPUT-21).
    pub one_handed: Option<Hand>,
    /// Whether the player's copilot is on ([`crate::DeviceManager::seek_copilot`], INPUT-22).
    pub copilot: bool,
}

impl Default for AccessTuning {
    /// The defaults in `input.settings.ron`.
    fn default() -> Self {
        Self {
            hold_assist: HoldAssist::Off,
            repeat_press_secs: REPEAT_PRESS_SECS_DEFAULT,
            timing_leniency: 1.0,
            stick_swap: false,
            one_handed: None,
            copilot: false,
        }
    }
}

impl AccessTuning {
    /// Reads the rows by key. Missing or out-of-range values keep the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut t = Self::default();
        let num = |key: &str, min: f64, max: f64| {
            get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= min && *v <= max)
                .map(|v| v as f32)
        };
        if let Some(assist) = get(HOLD_ASSIST_KEY)
            .as_ref()
            .and_then(|v| v.as_str())
            .and_then(HoldAssist::from_setting)
        {
            t.hold_assist = assist;
        }
        if let Some(v) = num(REPEAT_PRESS_SECS_KEY, 0.2, 2.0) {
            t.repeat_press_secs = v;
        }
        if let Some(v) = num(TIMING_LENIENCY_KEY, 1.0, f64::from(TIMING_LENIENCY_MAX)) {
            t.timing_leniency = v;
        }
        if let Some(v) = get(STICK_SWAP_KEY).and_then(|v| v.as_bool()) {
            t.stick_swap = v;
        }
        if let Some(v) = get(COPILOT_KEY).and_then(|v| v.as_bool()) {
            t.copilot = v;
        }
        t.one_handed = match get(ONE_HANDED_KEY).as_ref().and_then(|v| v.as_str()) {
            Some("left") => Some(Hand::Left),
            Some("right") => Some(Hand::Right),
            _ => None,
        };
        t
    }

    /// The leniency to apply: 1 to 3, and 1 for a value that is not a number.
    pub fn leniency(&self) -> f32 {
        if self.timing_leniency.is_finite() {
            self.timing_leniency.clamp(1.0, TIMING_LENIENCY_MAX)
        } else {
            1.0
        }
    }
}

/// The per-action hold assists a player chose, kept in their [`crate::BindingProfile`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessibilityProfile {
    #[serde(default)]
    pub actions: Vec<ActionAssist>,
}

impl AccessibilityProfile {
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }
}

/// One action's hold assist, the action by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAssist {
    pub action: String,
    pub assist: HoldAssist,
}

/// One physical edge of a binding that feeds a latch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LatchEvent {
    pub t_ns: u64,
    pub pressed: bool,
    /// The binding's index in the sample's `down` list.
    pub binding: usize,
    /// The context of the binding.
    pub context: u64,
}

/// One action's hold assist state for one player.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Latch {
    /// The assist the latch last ran with; a change clears it.
    pub assist: HoldAssist,
    pub on: bool,
    /// The context whose binding turned the latch on.
    pub source: Option<u64>,
    /// A repeated-press hold's end, once every binding is up.
    pub deadline: Option<u64>,
    /// The virtual edges the action's `Down` and `Hold` bindings see this sample.
    pub edges: Edges,
    /// The latch was cleared this sample: its bindings sit the sample out.
    pub cleared: bool,
    /// The latch held the action at some point of this sample.
    pub assisted: bool,
}

impl Latch {
    /// Clears the latch: a virtual release at `now_ns` when it was on.
    pub fn clear(&mut self, now_ns: u64) {
        self.edges = Edges {
            actuated: false,
            pressed_ns: None,
            released_ns: Some(now_ns),
        };
        self.on = false;
        self.source = None;
        self.deadline = None;
        self.cleared = true;
        self.assisted = false;
    }

    /// Runs one sample's physical edges, in timestamp order, through the latch. `down` holds
    /// whether each feeding binding was down at the start of the sample and is updated as the
    /// edges go by. `window_ns` is the repeated-press window. Sets `edges` and `assisted`.
    pub fn step(&mut self, events: &[LatchEvent], down: &mut [bool], window_ns: u64, now_ns: u64) {
        let mut pressed_ns = None;
        let mut released_ns = None;
        for event in events {
            match self.assist {
                HoldAssist::Off => {}
                HoldAssist::Toggle => {
                    if event.pressed {
                        if self.on {
                            self.on = false;
                            self.source = None;
                            released_ns = Some(event.t_ns);
                        } else {
                            self.on = true;
                            self.source = Some(event.context);
                            pressed_ns = Some(event.t_ns);
                        }
                    }
                }
                HoldAssist::RepeatedPress => {
                    // A window that ran out before this edge ends the hold where it ran out.
                    if let Some(deadline) = self.deadline
                        && deadline < event.t_ns
                    {
                        self.on = false;
                        self.source = None;
                        self.deadline = None;
                        released_ns = Some(deadline);
                    }
                    if let Some(d) = down.get_mut(event.binding) {
                        *d = event.pressed;
                    }
                    if event.pressed {
                        self.deadline = None;
                        if !self.on {
                            self.on = true;
                            self.source = Some(event.context);
                            pressed_ns = Some(event.t_ns);
                        }
                    } else if self.on && !down.iter().any(|d| *d) {
                        self.deadline = Some(event.t_ns.saturating_add(window_ns));
                    }
                }
            }
        }
        if self.assist == HoldAssist::RepeatedPress
            && let Some(deadline) = self.deadline
            && deadline <= now_ns
        {
            self.on = false;
            self.source = None;
            self.deadline = None;
            released_ns = Some(deadline);
        }
        self.edges = Edges {
            actuated: self.on,
            pressed_ns,
            released_ns,
        };
        self.cleared = false;
        self.assisted = self.on || pressed_ns.is_some();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionPhase;
    use crate::trigger::{secs_to_ns, Trigger, TriggerState};

    const MS: u64 = 1_000_000;

    fn press(t_ns: u64) -> LatchEvent {
        LatchEvent {
            t_ns,
            pressed: true,
            binding: 0,
            context: 1,
        }
    }

    fn release(t_ns: u64) -> LatchEvent {
        LatchEvent {
            t_ns,
            pressed: false,
            binding: 0,
            context: 1,
        }
    }

    fn latch(assist: HoldAssist) -> Latch {
        Latch {
            assist,
            ..Latch::default()
        }
    }

    #[test]
    fn toggle_latches_on_one_press_and_clears_on_the_next() {
        let mut l = latch(HoldAssist::Toggle);
        let mut down = [false];
        l.step(&[press(5 * MS)], &mut down, 0, 10 * MS);
        assert_eq!(
            l.edges,
            Edges {
                actuated: true,
                pressed_ns: Some(5 * MS),
                released_ns: None
            }
        );
        assert!(l.assisted && l.source == Some(1));
        // The physical release does nothing.
        l.step(&[release(20 * MS)], &mut down, 0, 30 * MS);
        assert_eq!(
            l.edges,
            Edges {
                actuated: true,
                pressed_ns: None,
                released_ns: None
            }
        );
        // The next press turns it off at its own time.
        l.step(&[press(40 * MS)], &mut down, 0, 50 * MS);
        assert_eq!(
            l.edges,
            Edges {
                actuated: false,
                pressed_ns: None,
                released_ns: Some(40 * MS)
            }
        );
        assert!(!l.assisted);
        // Two presses in one sample are a press and a release: a tap inside the sample.
        l.step(
            &[press(60 * MS), release(61 * MS), press(62 * MS)],
            &mut down,
            0,
            70 * MS,
        );
        assert_eq!(
            l.edges,
            Edges {
                actuated: false,
                pressed_ns: Some(60 * MS),
                released_ns: Some(62 * MS)
            }
        );
        assert!(l.assisted);
        let mut state = TriggerState::default();
        assert_eq!(
            Trigger::Down.step(&mut state, l.edges, 70 * MS).phase,
            ActionPhase::Triggered
        );
    }

    #[test]
    fn repeated_presses_hold_until_the_window_after_the_last_release() {
        let w = secs_to_ns(0.5);
        let mut l = latch(HoldAssist::RepeatedPress);
        let mut down = [false];
        l.step(&[press(0), release(100 * MS)], &mut down, w, 110 * MS);
        assert!(l.edges.actuated && l.edges.pressed_ns == Some(0));
        assert_eq!(l.deadline, Some(600 * MS));
        // A press at exactly the window's end keeps it on.
        l.step(&[press(600 * MS)], &mut down, w, 610 * MS);
        assert!(l.edges.actuated && l.edges.pressed_ns.is_none());
        assert_eq!(l.deadline, None);
        // Held for a long time: still on.
        l.step(&[], &mut down, w, 5_000 * MS);
        assert!(l.edges.actuated);
        l.step(&[release(5_100 * MS)], &mut down, w, 5_200 * MS);
        assert!(l.edges.actuated);
        l.step(&[], &mut down, w, 5_599 * MS);
        assert!(l.edges.actuated);
        l.step(&[], &mut down, w, 5_700 * MS);
        assert!(!l.edges.actuated);
        // A press after the window is a new hold.
        l.step(&[press(6_000 * MS)], &mut down, w, 6_010 * MS);
        assert_eq!(l.edges.pressed_ns, Some(6_000 * MS));
    }

    #[test]
    fn the_repeated_press_release_is_stamped_at_release_plus_window() {
        let w = secs_to_ns(0.5);
        for step in [33_333_333u64, 16_666_667, 7_812_500] {
            let mut l = latch(HoldAssist::RepeatedPress);
            let mut down = [false];
            l.step(
                &[press(MS), release(50 * MS)],
                &mut down,
                w,
                step.max(60 * MS),
            );
            let mut now = step.max(60 * MS);
            let released = loop {
                now += step;
                l.step(&[], &mut down, w, now);
                if let Some(t) = l.edges.released_ns {
                    break (t, now);
                }
            };
            assert_eq!(released.0, 550 * MS, "stamped at release + window");
            assert!(released.1 >= 550 * MS && released.1 < 550 * MS + step);
        }
        // A press after the window ran out, inside the same sample: the release keeps its
        // stamp and the press starts a new hold.
        let mut l = latch(HoldAssist::RepeatedPress);
        let mut down = [false];
        l.step(&[press(0), release(10 * MS)], &mut down, w, 20 * MS);
        l.step(&[press(700 * MS)], &mut down, w, 710 * MS);
        assert_eq!(
            l.edges,
            Edges {
                actuated: true,
                pressed_ns: Some(700 * MS),
                released_ns: Some(510 * MS)
            }
        );
    }

    #[test]
    fn leniency_scales_tap_double_tap_and_buffer_windows() {
        assert_eq!(
            Trigger::Tap { max_secs: 0.2 }.lenient(2.0, None),
            Trigger::Tap { max_secs: 0.4 }
        );
        assert_eq!(
            Trigger::DoubleTap { window_secs: 0.3 }.lenient(3.0, None),
            Trigger::DoubleTap {
                window_secs: 0.3 * 3.0
            }
        );
        // Holds, pulses, repeats and the rest never change, and 1 changes nothing.
        for trigger in [
            Trigger::Hold { secs: 0.4 },
            Trigger::Pulse { interval_secs: 0.1 },
            Trigger::Repeat {
                delay_secs: 0.4,
                interval_secs: 0.1,
            },
            Trigger::Down,
            Trigger::Pressed,
        ] {
            assert_eq!(trigger.lenient(2.0, None), trigger);
        }
        assert_eq!(
            Trigger::Tap { max_secs: 0.2 }.lenient(1.0, None),
            Trigger::Tap { max_secs: 0.2 }
        );
        // Out of range is clamped: below 1 is 1, above 3 is 3, not a number is 1.
        assert_eq!(
            Trigger::Tap { max_secs: 0.2 }.lenient(f32::NAN, None),
            Trigger::Tap { max_secs: 0.2 }
        );
        assert_eq!(
            Trigger::Tap { max_secs: 0.1 }.lenient(9.0, None),
            Trigger::Tap { max_secs: 0.1 }.lenient(3.0, None)
        );
        assert_eq!(
            Trigger::Tap { max_secs: 0.1 }.lenient(0.5, None),
            Trigger::Tap { max_secs: 0.1 }
        );
        let tuning = AccessTuning {
            timing_leniency: 0.5,
            ..AccessTuning::default()
        };
        assert_eq!(tuning.leniency(), 1.0);
        // A tap held 0.3 s misses at 1 and counts at 2.
        let run = |trigger: Trigger| {
            let mut state = TriggerState::default();
            let e = |actuated, pressed_ns, released_ns| Edges {
                actuated,
                pressed_ns,
                released_ns,
            };
            trigger.step(&mut state, e(true, Some(0), None), 10 * MS);
            trigger
                .step(&mut state, e(false, None, Some(300 * MS)), 310 * MS)
                .phase
        };
        assert_eq!(run(Trigger::Tap { max_secs: 0.2 }), ActionPhase::Idle);
        assert_eq!(
            run(Trigger::Tap { max_secs: 0.2 }.lenient(2.0, None)),
            ActionPhase::Triggered
        );
        // The buffer window is the map's; `tests/access.rs` covers it end to end.
    }

    #[test]
    fn a_lenient_tap_never_reaches_a_hold_on_the_same_control() {
        // Tap 0.2 s and Hold 0.3 s on one key, at leniency 3: the tap stops under the hold.
        let tap = Trigger::Tap { max_secs: 0.2 }.lenient(3.0, Some(0.3));
        let Trigger::Tap { max_secs } = tap else {
            panic!("still a tap");
        };
        assert!(max_secs < 0.3 && max_secs > 0.29, "{max_secs}");
        // A tap the game already made longer than its hold keeps the game's own window.
        assert_eq!(
            Trigger::Tap { max_secs: 0.5 }.lenient(3.0, Some(0.3)),
            Trigger::Tap { max_secs: 0.5 }
        );
        // For every hold length, a press held exactly as long as the hold fires the hold and
        // never the tap.
        for hold_ms in [100u64, 250, 300, 400, 1000] {
            let hold = Trigger::Hold {
                secs: hold_ms as f32 / 1000.0,
            };
            let tap = Trigger::Tap { max_secs: 0.2 }.lenient(3.0, Some(hold_ms as f32 / 1000.0));
            for held_ms in [hold_ms - 1, hold_ms, hold_ms + 1] {
                let e = |actuated, pressed_ns, released_ns| Edges {
                    actuated,
                    pressed_ns,
                    released_ns,
                };
                let (mut hs, mut ts) = (TriggerState::default(), TriggerState::default());
                let mut fired = (false, false);
                for (now, edges) in [
                    (MS, e(true, Some(MS), None)),
                    ((held_ms + 2) * MS, e(false, None, Some((held_ms + 1) * MS))),
                ] {
                    fired.0 |= hold.step(&mut hs, edges, now).phase == ActionPhase::Triggered;
                    fired.1 |= tap.step(&mut ts, edges, now).phase == ActionPhase::Triggered;
                }
                assert!(
                    !(fired.0 && fired.1),
                    "hold {hold_ms} ms, held {held_ms} ms"
                );
            }
        }
    }
}
