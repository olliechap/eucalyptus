//! The pure-Rust half of the browser's gamepad backend (PLAT-25): no browser types, so every
//! part of it is tested natively with plain values.
//!
//! - [`WebPadSnapshot`]: one pad's state from `navigator.getGamepads()`, as plain values.
//! - [`WebPadMapper`]: diffs each poll against the last into the same [`PadMsg`]s the SDL
//!   backend hands over, on the [`crate::now_ns`] timeline.
//! - [`web_haptics`]: what a [`HapticsCommand`] asks of the pad's `vibrationActuator`.

use std::collections::BTreeMap;

use crate::input::{HapticsCommand, PadAxis, PadButton, RawInputKind};
use crate::pad_map::{PadMsg, PollClock};

/// The W3C standard mapping's buttons, by index. Buttons 6 and 7 are the triggers, read as axes
/// from their value; `None` marks them here.
pub(crate) const STANDARD_BUTTONS: [Option<PadButton>; 17] = [
    Some(PadButton::South),
    Some(PadButton::East),
    Some(PadButton::West),
    Some(PadButton::North),
    Some(PadButton::LeftShoulder),
    Some(PadButton::RightShoulder),
    None,
    None,
    Some(PadButton::Select),
    Some(PadButton::Start),
    Some(PadButton::LeftStick),
    Some(PadButton::RightStick),
    Some(PadButton::DPadUp),
    Some(PadButton::DPadDown),
    Some(PadButton::DPadLeft),
    Some(PadButton::DPadRight),
    Some(PadButton::Guide),
];

/// The standard mapping's trigger buttons, read as these axes.
pub(crate) const STANDARD_TRIGGERS: [(usize, PadAxis); 2] =
    [(6, PadAxis::LeftTrigger), (7, PadAxis::RightTrigger)];

/// The standard mapping's axes, by index.
pub(crate) const STANDARD_AXES: [PadAxis; 4] = [
    PadAxis::LeftX,
    PadAxis::LeftY,
    PadAxis::RightX,
    PadAxis::RightY,
];

/// One pad with the standard mapping, as one poll read it. Missing buttons and axes read as
/// released and centred.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WebPadSnapshot {
    /// The Gamepad API's `index`: the pad's slot while it stays connected.
    pub index: u32,
    /// The pad's `timestamp` in milliseconds on the page's `performance.now()` clock; 0 when
    /// the browser gives none.
    pub timestamp_ms: f64,
    /// Each standard button's `pressed`.
    pub pressed: [bool; 17],
    /// Each standard button's `value`, 0 to 1 (the triggers are read from it).
    pub values: [f32; 17],
    /// The standard axes as the browser gives them: -1 to 1, Y down.
    pub axes: [f32; 4],
}

/// What the game last saw of one pad.
#[derive(Clone, Copy, Debug, Default)]
struct PadState {
    pressed: [bool; 17],
    triggers: [f32; 2],
    sticks: [f32; 4],
    last_t_ns: u64,
}

/// Turns each poll's snapshots into connects, events and disconnects.
#[derive(Debug, Default)]
pub(crate) struct WebPadMapper {
    pads: BTreeMap<u32, PadState>,
}

impl WebPadMapper {
    /// One poll of every connected pad with the standard mapping. Calls `out` with, in order: for
    /// each known pad not in `pads`, a release for each held button and a 0 for each axis away
    /// from rest, at the read time, then its `Disconnected`; for each new pad its `Connected`
    /// and then whatever differs from released and centred; for each known pad what changed
    /// since the last poll. Buttons come first, then the triggers, then the sticks.
    pub(crate) fn poll(
        &mut self,
        pads: &[WebPadSnapshot],
        clock: PollClock,
        out: &mut impl FnMut(PadMsg),
    ) {
        let gone: Vec<u32> = self
            .pads
            .keys()
            .copied()
            .filter(|index| !pads.iter().any(|p| p.index == *index))
            .collect();
        for pad in gone {
            let Some(mut state) = self.pads.remove(&pad) else {
                continue;
            };
            let t_ns = clock.read_ns.max(state.last_t_ns);
            let rest = WebPadSnapshot {
                index: pad,
                ..WebPadSnapshot::default()
            };
            diff(&mut state, &rest, &mut |kind| {
                out(PadMsg::Event { pad, t_ns, kind })
            });
            out(PadMsg::Disconnected { pad });
        }
        for snapshot in pads {
            let pad = snapshot.index;
            if !self.pads.contains_key(&pad) {
                out(PadMsg::Connected { pad });
            }
            let state = self.pads.entry(pad).or_default();
            let t_ns = event_time(snapshot.timestamp_ms, clock).max(state.last_t_ns);
            if diff(state, snapshot, &mut |kind| {
                out(PadMsg::Event { pad, t_ns, kind })
            }) {
                state.last_t_ns = t_ns;
            }
        }
    }
}

/// The `now_ns` time of a pad's `timestamp`: by its age at the poll, never after the read. A
/// pad without one is stamped at the read.
fn event_time(timestamp_ms: f64, clock: PollClock) -> u64 {
    if timestamp_ms <= 0.0 || !timestamp_ms.is_finite() {
        return clock.read_ns;
    }
    clock.map(ms_to_ns(timestamp_ms)).min(clock.read_ns)
}

/// Milliseconds on the page's clock as whole nanoseconds.
pub(crate) fn ms_to_ns(ms: f64) -> u64 {
    if ms.is_finite() && ms > 0.0 {
        (ms * 1e6) as u64
    } else {
        0
    }
}

/// Reports what differs between `state` and `now`, and takes `now` into `state`. Returns
/// whether anything changed.
fn diff(state: &mut PadState, now: &WebPadSnapshot, out: &mut impl FnMut(RawInputKind)) -> bool {
    let mut changed = false;
    for (i, button) in STANDARD_BUTTONS.iter().enumerate() {
        let Some(button) = *button else {
            continue;
        };
        if state.pressed[i] != now.pressed[i] {
            state.pressed[i] = now.pressed[i];
            changed = true;
            out(RawInputKind::PadButton {
                button,
                pressed: now.pressed[i],
            });
        }
    }
    for (slot, &(i, axis)) in STANDARD_TRIGGERS.iter().enumerate() {
        let value = now.values[i].clamp(0.0, 1.0);
        if state.triggers[slot] != value {
            state.triggers[slot] = value;
            changed = true;
            out(RawInputKind::PadAxis { axis, value });
        }
    }
    for (i, &axis) in STANDARD_AXES.iter().enumerate() {
        let value = stick_value(axis, now.axes[i]);
        if state.sticks[i] != value {
            state.sticks[i] = value;
            changed = true;
            out(RawInputKind::PadAxis { axis, value });
        }
    }
    changed
}

/// A stick axis as `PadAxis` wants it: -1 to 1 with up positive (the browser's Y runs down).
fn stick_value(axis: PadAxis, value: f32) -> f32 {
    let v = if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    match axis {
        PadAxis::LeftY | PadAxis::RightY => -v,
        _ => v,
    }
}

/// What one haptics command asks of a pad's `vibrationActuator`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WebHaptics {
    /// `playEffect("dual-rumble", { duration, strongMagnitude, weakMagnitude })`.
    DualRumble {
        strong: f64,
        weak: f64,
        duration_ms: u32,
    },
    /// `reset()`: stops the motors.
    Reset,
}

/// The actuator call for `cmd`. The low motor is the strong one. A rumble of no strength or no
/// duration, and `Stop`, reset; trigger rumble and trigger effects ask nothing of a browser.
pub(crate) fn web_haptics(cmd: HapticsCommand) -> Option<WebHaptics> {
    match cmd {
        HapticsCommand::Rumble {
            low,
            high,
            duration_ms,
        } => {
            let strong = f64::from(low.clamp(0.0, 1.0));
            let weak = f64::from(high.clamp(0.0, 1.0));
            if duration_ms == 0 || (strong == 0.0 && weak == 0.0) {
                Some(WebHaptics::Reset)
            } else {
                Some(WebHaptics::DualRumble {
                    strong,
                    weak,
                    duration_ms,
                })
            }
        }
        HapticsCommand::Stop => Some(WebHaptics::Reset),
        HapticsCommand::TriggerRumble { .. } | HapticsCommand::TriggerEffect { .. } => None,
    }
}

/// The serial a pad connects with: its slot and the browser's id, so a pad replugged into the
/// same slot gets its old device id.
pub(crate) fn web_serial(index: u32, id: &str) -> String {
    format!("web:{index}:{id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{PadTriggerEffect, Side};

    const CLOCK: PollClock = PollClock {
        sdl_now: 10_000_000_000,
        read_ns: 50_000_000_000,
    };

    fn pad(index: u32, timestamp_ms: f64) -> WebPadSnapshot {
        WebPadSnapshot {
            index,
            timestamp_ms,
            ..WebPadSnapshot::default()
        }
    }

    fn poll(mapper: &mut WebPadMapper, pads: &[WebPadSnapshot], clock: PollClock) -> Vec<PadMsg> {
        let mut out = Vec::new();
        mapper.poll(pads, clock, &mut |msg| out.push(msg));
        out
    }

    fn kinds(msgs: &[PadMsg]) -> Vec<RawInputKind> {
        msgs.iter()
            .filter_map(|m| match *m {
                PadMsg::Event { kind, .. } => Some(kind),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn standard_mapping_reaches_every_control() {
        let mut mapper = WebPadMapper::default();
        poll(&mut mapper, &[pad(0, 0.0)], CLOCK);
        let mut held = pad(0, 0.0);
        held.pressed = [true; 17];
        held.values = [1.0; 17];
        held.axes = [0.5, 0.25, -1.0, -0.75];
        let got = kinds(&poll(&mut mapper, &[held], CLOCK));
        let mut want: Vec<RawInputKind> = STANDARD_BUTTONS
            .iter()
            .flatten()
            .map(|&button| RawInputKind::PadButton {
                button,
                pressed: true,
            })
            .collect();
        assert_eq!(want.len(), 15);
        let axis = |axis, value| RawInputKind::PadAxis { axis, value };
        want.extend([
            axis(PadAxis::LeftTrigger, 1.0),
            axis(PadAxis::RightTrigger, 1.0),
            axis(PadAxis::LeftX, 0.5),
            axis(PadAxis::LeftY, -0.25),
            axis(PadAxis::RightX, -1.0),
            axis(PadAxis::RightY, 0.75),
        ]);
        assert_eq!(got, want);
        // Every PadButton is reachable.
        for button in PadButton::ALL {
            assert!(STANDARD_BUTTONS.contains(&Some(button)), "{button:?}");
        }
    }

    #[test]
    fn a_new_pad_connects_then_reports_its_held_controls() {
        let mut mapper = WebPadMapper::default();
        let mut first = pad(1, 9_990.0);
        first.pressed[0] = true;
        first.values[0] = 1.0;
        first.values[6] = 0.5;
        let msgs = poll(&mut mapper, &[first], CLOCK);
        // 10 ms old at the poll: 50 s on the now_ns timeline, less 10 ms.
        let t_ns = 49_990_000_000;
        assert_eq!(
            msgs,
            vec![
                PadMsg::Connected { pad: 1 },
                PadMsg::Event {
                    pad: 1,
                    t_ns,
                    kind: RawInputKind::PadButton {
                        button: PadButton::South,
                        pressed: true,
                    },
                },
                PadMsg::Event {
                    pad: 1,
                    t_ns,
                    kind: RawInputKind::PadAxis {
                        axis: PadAxis::LeftTrigger,
                        value: 0.5,
                    },
                },
            ]
        );
    }

    #[test]
    fn only_changes_are_reported() {
        let mut mapper = WebPadMapper::default();
        let mut p = pad(0, 1.0);
        p.pressed[1] = true;
        p.axes[0] = 0.2;
        poll(&mut mapper, &[p], CLOCK);
        assert!(poll(&mut mapper, &[p], CLOCK).is_empty());
        p.pressed[1] = false;
        p.axes[0] = 0.3;
        assert_eq!(
            kinds(&poll(&mut mapper, &[p], CLOCK)),
            vec![
                RawInputKind::PadButton {
                    button: PadButton::East,
                    pressed: false,
                },
                RawInputKind::PadAxis {
                    axis: PadAxis::LeftX,
                    value: 0.3,
                },
            ]
        );
    }

    #[test]
    fn a_pad_that_goes_releases_what_it_held_before_it_disconnects() {
        let mut mapper = WebPadMapper::default();
        let mut p = pad(2, 9_999.0);
        p.pressed[9] = true;
        p.values[7] = 0.8;
        p.axes[3] = 1.0;
        let other = pad(0, 9_999.0);
        poll(&mut mapper, &[other, p], CLOCK);
        let later = PollClock {
            sdl_now: 10_016_000_000,
            read_ns: 50_016_000_000,
        };
        let msgs = poll(&mut mapper, &[other], later);
        let at = |kind| PadMsg::Event {
            pad: 2,
            t_ns: later.read_ns,
            kind,
        };
        assert_eq!(
            msgs,
            vec![
                at(RawInputKind::PadButton {
                    button: PadButton::Start,
                    pressed: false,
                }),
                at(RawInputKind::PadAxis {
                    axis: PadAxis::RightTrigger,
                    value: 0.0,
                }),
                at(RawInputKind::PadAxis {
                    axis: PadAxis::RightY,
                    value: 0.0,
                }),
                PadMsg::Disconnected { pad: 2 },
            ]
        );
        // It comes back in the same slot: a new connection from rest.
        assert_eq!(
            poll(&mut mapper, &[other, pad(2, 0.0)], later),
            vec![PadMsg::Connected { pad: 2 }]
        );
    }

    #[test]
    fn event_times_follow_the_pads_timestamp_and_never_go_back() {
        // 4 ms old at the poll.
        assert_eq!(event_time(9_996.0, CLOCK), 49_996_000_000);
        // A timestamp after the poll's clock read is clamped to the read.
        assert_eq!(event_time(10_005.0, CLOCK), CLOCK.read_ns);
        // No timestamp: the read time.
        assert_eq!(event_time(0.0, CLOCK), CLOCK.read_ns);
        assert_eq!(event_time(f64::NAN, CLOCK), CLOCK.read_ns);

        let mut mapper = WebPadMapper::default();
        let mut p = pad(0, 9_990.0);
        p.pressed[0] = true;
        poll(&mut mapper, &[p], CLOCK);
        // An older timestamp on a later change still stamps after the previous event.
        p.pressed[0] = false;
        p.timestamp_ms = 9_980.0;
        let msgs = poll(&mut mapper, &[p], CLOCK);
        assert_eq!(
            msgs,
            vec![PadMsg::Event {
                pad: 0,
                t_ns: 49_990_000_000,
                kind: RawInputKind::PadButton {
                    button: PadButton::South,
                    pressed: false,
                },
            }]
        );
        assert_eq!(ms_to_ns(1.5), 1_500_000);
        assert_eq!(ms_to_ns(-1.0), 0);
    }

    #[test]
    fn rumble_maps_to_dual_rumble_or_reset() {
        assert_eq!(
            web_haptics(HapticsCommand::Rumble {
                low: 1.5,
                high: 0.25,
                duration_ms: 200,
            }),
            Some(WebHaptics::DualRumble {
                strong: 1.0,
                weak: 0.25,
                duration_ms: 200,
            })
        );
        for silent in [
            HapticsCommand::Rumble {
                low: 0.0,
                high: 0.0,
                duration_ms: 200,
            },
            HapticsCommand::Rumble {
                low: 1.0,
                high: 1.0,
                duration_ms: 0,
            },
            HapticsCommand::Stop,
        ] {
            assert_eq!(web_haptics(silent), Some(WebHaptics::Reset), "{silent:?}");
        }
        assert_eq!(
            web_haptics(HapticsCommand::TriggerRumble {
                left: 1.0,
                right: 1.0,
                duration_ms: 100,
            }),
            None
        );
        assert_eq!(
            web_haptics(HapticsCommand::TriggerEffect {
                side: Side::Left,
                effect: PadTriggerEffect::Off,
            }),
            None
        );
        assert_eq!(
            web_serial(1, "Pad (STANDARD GAMEPAD)"),
            "web:1:Pad (STANDARD GAMEPAD)"
        );
    }
}
