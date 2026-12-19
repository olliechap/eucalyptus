//! Triggers: when an actuated binding counts. Each is a small state machine driven by event
//! timestamps, never by tick counts, so a hold fires at the same real time at any rate.

use serde::{Deserialize, Serialize};

use crate::action::ActionPhase;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Trigger {
    /// Active while actuated. Axis actions pass their value through while it is non-zero.
    Down,
    /// Fires once when actuated.
    Pressed,
    /// Fires once when released.
    Released,
    /// Fires once after being held for `secs`. Released early is `Canceled`.
    Hold { secs: f32 },
    /// Fires on release if held no longer than `max_secs`.
    Tap { max_secs: f32 },
    /// Fires on the second press within `window_secs` of the first.
    DoubleTap { window_secs: f32 },
    /// Fires on press and then every `interval_secs` while held.
    Pulse { interval_secs: f32 },
    /// Key repeat, for menus and text (INPUT-15): fires on press, again once held for
    /// `delay_secs`, then every `interval_secs` while held.
    Repeat { delay_secs: f32, interval_secs: f32 },
}

/// Per-binding trigger memory.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TriggerState {
    pub was_actuated: bool,
    pub since_ns: u64,
    pub fired: bool,
    pub pulses: u64,
    pub last_press_ns: Option<u64>,
}

/// What the binding did this sample, from the reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Edges {
    pub actuated: bool,
    /// A press inside this sample, with its timestamp.
    pub pressed_ns: Option<u64>,
    /// A release inside this sample, with its timestamp.
    pub released_ns: Option<u64>,
}

/// The trigger's verdict for one sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Outcome {
    pub phase: ActionPhase,
    /// Whether the action's value is live this sample.
    pub fire: bool,
    pub held_secs: f32,
}

/// Seconds to nanoseconds, rounded to whole microseconds so `0.1_f32` is exactly 100 ms.
pub(crate) fn secs_to_ns(secs: f32) -> u64 {
    ((f64::from(secs.max(0.0)) * 1e6).round() as u64).saturating_mul(1000)
}

fn held(now_ns: u64, since_ns: u64) -> f32 {
    (now_ns.saturating_sub(since_ns) as f64 / 1e9) as f32
}

impl Trigger {
    /// The trigger under timing leniency `l` (`input.access.timing_leniency`, clamped to 1 to
    /// 3; not a number is 1): a `Tap`'s `max_secs` and a `DoubleTap`'s `window_secs` are
    /// multiplied by it. `hold_cap` is the shortest `Hold.secs` on the same control in the same
    /// context: a lenient tap stops just under it, so a tap-or-hold pair never both fire, but
    /// never under the game's own window. Every other trigger is unchanged.
    pub(crate) fn lenient(self, l: f32, hold_cap: Option<f32>) -> Trigger {
        let l = if l.is_finite() {
            l.clamp(1.0, crate::access::TIMING_LENIENCY_MAX)
        } else {
            1.0
        };
        if l <= 1.0 {
            return self;
        }
        match self {
            Trigger::Tap { max_secs } => {
                let mut stretched = max_secs * l;
                if let Some(cap) = hold_cap {
                    stretched = stretched
                        .min(cap - crate::access::LENIENT_TAP_GAP_SECS)
                        .max(max_secs);
                }
                Trigger::Tap {
                    max_secs: stretched,
                }
            }
            Trigger::DoubleTap { window_secs } => Trigger::DoubleTap {
                window_secs: window_secs * l,
            },
            other => other,
        }
    }

    /// True for the triggers a hold assist feeds: `Down` and `Hold`.
    pub(crate) fn feeds_latch(self) -> bool {
        matches!(self, Trigger::Down | Trigger::Hold { .. })
    }

    pub(crate) fn step(self, state: &mut TriggerState, e: Edges, now_ns: u64) -> Outcome {
        // A press seen this sample, or a rise of an analog control.
        let press_ns = e
            .pressed_ns
            .or((!state.was_actuated && e.actuated).then_some(now_ns));
        // A release seen this sample, or a fall of an analog control.
        let release_ns = e
            .released_ns
            .or((state.was_actuated && !e.actuated && press_ns.is_none()).then_some(now_ns));
        // A press and release both inside this sample.
        let tap_inside = press_ns.is_some() && release_ns.is_some() && !e.actuated;
        if let Some(t) = press_ns {
            state.since_ns = t;
            state.fired = false;
            state.pulses = 0;
        }
        let held_secs = if e.actuated || tap_inside {
            held(release_ns.unwrap_or(now_ns), state.since_ns)
        } else {
            0.0
        };
        let idle = Outcome {
            phase: ActionPhase::Idle,
            fire: false,
            held_secs: 0.0,
        };
        let out = |phase, fire| Outcome {
            phase,
            fire,
            held_secs,
        };
        let result = match self {
            Trigger::Down => {
                if tap_inside {
                    out(ActionPhase::Triggered, true)
                } else if e.actuated {
                    if press_ns.is_some() {
                        out(ActionPhase::Started, true)
                    } else {
                        out(ActionPhase::Ongoing, true)
                    }
                } else if release_ns.is_some() {
                    out(ActionPhase::Completed, false)
                } else {
                    idle
                }
            }
            Trigger::Pressed => {
                if press_ns.is_some() {
                    out(ActionPhase::Triggered, true)
                } else {
                    idle
                }
            }
            Trigger::Released => {
                if release_ns.is_some() {
                    out(ActionPhase::Triggered, false)
                } else {
                    idle
                }
            }
            Trigger::Hold { secs } => {
                let due = state.since_ns.saturating_add(secs_to_ns(secs));
                let end = release_ns.unwrap_or(now_ns);
                if (e.actuated || tap_inside) && !state.fired && end >= due {
                    state.fired = true;
                    out(ActionPhase::Triggered, true)
                } else if e.actuated {
                    if press_ns.is_some() {
                        out(ActionPhase::Started, false)
                    } else {
                        out(ActionPhase::Ongoing, false)
                    }
                } else if release_ns.is_some() {
                    if state.fired {
                        out(ActionPhase::Completed, false)
                    } else {
                        out(ActionPhase::Canceled, false)
                    }
                } else {
                    idle
                }
            }
            Trigger::Tap { max_secs } => {
                let limit = state.since_ns.saturating_add(secs_to_ns(max_secs));
                if let Some(released) = release_ns {
                    if released <= limit && !state.fired {
                        out(ActionPhase::Triggered, true)
                    } else {
                        idle
                    }
                } else if e.actuated {
                    if now_ns > limit {
                        if state.fired {
                            idle
                        } else {
                            state.fired = true;
                            out(ActionPhase::Canceled, false)
                        }
                    } else if press_ns.is_some() {
                        out(ActionPhase::Started, false)
                    } else {
                        out(ActionPhase::Ongoing, false)
                    }
                } else {
                    idle
                }
            }
            Trigger::DoubleTap { window_secs } => match press_ns {
                Some(t) => match state.last_press_ns {
                    Some(first) if t.saturating_sub(first) <= secs_to_ns(window_secs) => {
                        state.last_press_ns = None;
                        out(ActionPhase::Triggered, true)
                    }
                    _ => {
                        state.last_press_ns = Some(t);
                        out(ActionPhase::Started, false)
                    }
                },
                None => {
                    if let Some(first) = state.last_press_ns {
                        if now_ns.saturating_sub(first) > secs_to_ns(window_secs) {
                            state.last_press_ns = None;
                            out(ActionPhase::Canceled, false)
                        } else {
                            out(ActionPhase::Ongoing, false)
                        }
                    } else {
                        idle
                    }
                }
            },
            Trigger::Pulse { interval_secs } => {
                if press_ns.is_some() {
                    out(ActionPhase::Triggered, true)
                } else if e.actuated {
                    let interval = secs_to_ns(interval_secs).max(1);
                    let count = now_ns.saturating_sub(state.since_ns) / interval;
                    if count > state.pulses {
                        state.pulses = count;
                        out(ActionPhase::Triggered, true)
                    } else {
                        out(ActionPhase::Ongoing, false)
                    }
                } else if release_ns.is_some() {
                    out(ActionPhase::Completed, false)
                } else {
                    idle
                }
            }
            Trigger::Repeat {
                delay_secs,
                interval_secs,
            } => {
                if press_ns.is_some() {
                    out(ActionPhase::Triggered, true)
                } else if e.actuated {
                    let delay = secs_to_ns(delay_secs);
                    let interval = secs_to_ns(interval_secs).max(1);
                    let elapsed = now_ns.saturating_sub(state.since_ns);
                    let count = if elapsed < delay {
                        0
                    } else {
                        1 + (elapsed - delay) / interval
                    };
                    if count > state.pulses {
                        state.pulses = count;
                        out(ActionPhase::Triggered, true)
                    } else {
                        out(ActionPhase::Ongoing, false)
                    }
                } else if release_ns.is_some() {
                    out(ActionPhase::Completed, false)
                } else {
                    idle
                }
            }
        };
        state.was_actuated = e.actuated;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn run(trigger: Trigger, frames: &[(u64, Edges)]) -> Vec<ActionPhase> {
        let mut state = TriggerState::default();
        frames
            .iter()
            .map(|(now, e)| trigger.step(&mut state, *e, *now).phase)
            .collect()
    }

    fn press(t: u64) -> Edges {
        Edges {
            actuated: true,
            pressed_ns: Some(t),
            released_ns: None,
        }
    }

    fn held() -> Edges {
        Edges {
            actuated: true,
            pressed_ns: None,
            released_ns: None,
        }
    }

    fn release(t: u64) -> Edges {
        Edges {
            actuated: false,
            pressed_ns: None,
            released_ns: Some(t),
        }
    }

    #[test]
    fn hold_fires_at_the_same_real_time_at_any_rate() {
        use ActionPhase::*;
        // 400 ms hold, pressed at 5 ms, sampled at 60 Hz and at 128 Hz.
        for step in [16_667_000u64, 7_812_500] {
            let mut state = TriggerState::default();
            let trigger = Trigger::Hold { secs: 0.4 };
            let mut fired_at = None;
            let mut now = 0;
            while now < 600 * MS {
                now += step;
                let e = if now - step < 5 * MS && now >= 5 * MS {
                    press(5 * MS)
                } else if now >= 5 * MS {
                    held()
                } else {
                    Edges {
                        actuated: false,
                        pressed_ns: None,
                        released_ns: None,
                    }
                };
                if trigger.step(&mut state, e, now).phase == Triggered {
                    fired_at = Some(now);
                }
            }
            let fired_at = fired_at.expect("hold fired");
            assert!(fired_at >= 405 * MS && fired_at < 405 * MS + step);
        }
        assert_eq!(
            run(
                Trigger::Hold { secs: 0.4 },
                &[(10 * MS, press(MS)), (100 * MS, release(90 * MS))]
            ),
            [Started, Canceled]
        );
    }

    #[test]
    fn tap_double_tap_and_pulse() {
        use ActionPhase::*;
        assert_eq!(
            run(
                Trigger::Tap { max_secs: 0.2 },
                &[(10 * MS, press(5 * MS)), (50 * MS, release(40 * MS))]
            ),
            [Started, Triggered]
        );
        assert_eq!(
            run(
                Trigger::Tap { max_secs: 0.2 },
                &[
                    (10 * MS, press(5 * MS)),
                    (300 * MS, held()),
                    (310 * MS, release(305 * MS))
                ]
            ),
            [Started, Canceled, Idle]
        );
        assert_eq!(
            run(
                Trigger::DoubleTap { window_secs: 0.3 },
                &[
                    (10 * MS, press(5 * MS)),
                    (50 * MS, release(40 * MS)),
                    (120 * MS, press(110 * MS)),
                ]
            ),
            [Started, Ongoing, Triggered]
        );
        assert_eq!(
            run(
                Trigger::Pulse { interval_secs: 0.1 },
                &[
                    (0, press(0)),
                    (50 * MS, held()),
                    (100 * MS, held()),
                    (150 * MS, held()),
                    (210 * MS, held()),
                ]
            ),
            [Triggered, Ongoing, Triggered, Ongoing, Triggered]
        );
        // Key repeat: the press, nothing until the delay, then every interval.
        assert_eq!(
            run(
                Trigger::Repeat {
                    delay_secs: 0.4,
                    interval_secs: 0.1,
                },
                &[
                    (0, press(0)),
                    (100 * MS, held()),
                    (300 * MS, held()),
                    (400 * MS, held()),
                    (450 * MS, held()),
                    (500 * MS, held()),
                    (720 * MS, held()),
                    (750 * MS, release(740 * MS)),
                ]
            ),
            [Triggered, Ongoing, Ongoing, Triggered, Ongoing, Triggered, Triggered, Completed]
        );
        // A press and release inside one sample still counts.
        assert_eq!(
            run(
                Trigger::Pressed,
                &[(
                    10 * MS,
                    Edges {
                        actuated: false,
                        pressed_ns: Some(2 * MS),
                        released_ns: Some(4 * MS)
                    }
                )]
            ),
            [Triggered]
        );
    }
}
