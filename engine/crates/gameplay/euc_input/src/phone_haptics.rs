//! Rumble on a phone (INPUT-23): the effects a [`HapticsPlayer`](crate::HapticsPlayer) plays,
//! as a pattern for a motor that is only on or off.
//!
//! A phone's browser takes a list of milliseconds on and off, with no strength. Strength
//! becomes how much of each short slot the motor is on, which a hand feels as weaker. The
//! pattern covers what is left of the effects, so it is sent when they change and not each
//! frame.

/// One slot of a pattern, milliseconds: long enough for a phone's motor to spin up in part of
/// it, short enough to be felt as one weaker buzz.
const SLOT_MS: u32 = 40;
/// The least the motor is on in a slot it is on in at all: less is not felt.
const LEAST_ON_MS: u32 = 10;
/// Strengths below this are nothing.
const LEAST_STRENGTH: f32 = 0.02;
/// The most entries a browser plays of a pattern (Chromium's limit), and the longest one entry
/// may be.
const MAX_ENTRIES: usize = 99;
const MAX_MS: u32 = 10_000;

/// A pattern for `duration_ms` of a rumble whose strength, 0 to 1, is `strength_at` some
/// milliseconds from now: on, off, on and so on, starting with on. The second value is how many
/// milliseconds it covers: less than `duration_ms` when a browser would not play it all.
pub(crate) fn pattern(duration_ms: u32, strength_at: impl Fn(u32) -> f32) -> (Vec<u32>, u32) {
    let end = duration_ms.min(MAX_MS);
    let mut out: Vec<u32> = Vec::new();
    // Adds to the last entry when it is of the same kind; entries at even places are on.
    let add = |out: &mut Vec<u32>, on: bool, ms: u32| {
        if ms == 0 {
            return;
        }
        if out.is_empty() && !on {
            out.push(0);
        }
        let last_is_on = out.len() % 2 == 1;
        match out.last_mut() {
            Some(last) if last_is_on == on => *last += ms,
            _ => out.push(ms),
        }
    };
    let mut at = 0;
    while at < end && out.len() + 2 <= MAX_ENTRIES {
        let slot = SLOT_MS.min(end - at);
        let strength = strength_at(at + slot / 2).clamp(0.0, 1.0);
        let on = if strength < LEAST_STRENGTH {
            0
        } else {
            ((strength * slot as f32).round() as u32)
                .max(LEAST_ON_MS)
                .min(slot)
        };
        add(&mut out, true, on);
        add(&mut out, false, slot - on);
        at += slot;
    }
    // A pause at the end does nothing, and neither does a pattern that is all pause.
    if out.len().is_multiple_of(2) {
        out.pop();
    }
    if out == [0] {
        out.clear();
    }
    (out, at)
}

/// What the phone was last sent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PhoneState {
    /// Which effects at which strength; `None` when the phone is still.
    pub playing: Option<u64>,
    /// When the pattern it was sent runs out.
    pub until_ns: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strength_is_the_share_of_time_the_motor_is_on() {
        assert_eq!(pattern(200, |_| 1.0), (vec![200], 200));
        assert_eq!(pattern(120, |_| 0.5), (vec![20, 20, 20, 20, 20], 120));
        // Weak is still felt, and nothing is nothing.
        assert_eq!(pattern(80, |_| 0.05).0, [10, 30, 10]);
        assert_eq!(pattern(200, |_| 0.0), (vec![], 200));
        assert_eq!(pattern(0, |_| 1.0), (vec![], 0));
        // A rumble that starts later keeps its silence, and one that fades gets shorter.
        assert_eq!(pattern(120, |ms| f32::from(ms > 40)).0, [0, 40, 80]);
        let fading = pattern(200, |ms| 1.0 - ms as f32 / 200.0).0;
        let on: Vec<u32> = fading.iter().step_by(2).copied().collect();
        assert!(on.windows(2).all(|w| w[1] <= w[0]), "{fading:?}");
    }

    #[test]
    fn a_long_rumble_is_cut_to_what_a_browser_plays() {
        assert_eq!(pattern(60_000, |_| 1.0), (vec![10_000], 10_000));
        let (weak, covered) = pattern(60_000, |_| 0.5);
        assert!(weak.len() <= 99, "{}", weak.len());
        assert!(covered >= 1_900, "{covered}");
        assert!(weak.iter().sum::<u32>() <= covered);
    }
}
