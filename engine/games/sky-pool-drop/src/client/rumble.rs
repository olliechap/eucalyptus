//! Rumble through `mer_input`'s haptics, as `06-feel.md` asks: a soft rumble in the water and a
//! hard short one on a slab, a light buzz when grip runs low, a rising buzz with the gust
//! whistle and a low rumble while the gust pushes, and a clunk when the hoist starts and stops.
//!
//! Every effect goes to player one through [`HapticsPlayer::play`], which scales it by the
//! player's Vibration row (`input.haptics.vibration`, applied by the Settings screen), so 0%
//! sends nothing. Input sends the result to the pads on its next sample.

use mer_input::{HapticEffect, HapticsPlayer, PlayerSlot};

use crate::session::GameEvent;
use crate::tuning::Tuning;

const P0: PlayerSlot = PlayerSlot(0);

/// Grip under this (of 100) warns once, as the grip ring turns to its alert colour.
pub const GRIP_LOW: f32 = 25.0;
/// Grip back over this arms the warning again.
pub const GRIP_REARM: f32 = 40.0;

/// Priorities: a landing beats everything, then the hoist and grip, then the wind.
const LANDING: u8 = 4;
const HOIST: u8 = 2;
const GRIP: u8 = 2;
const WARNING: u8 = 1;
const GUST: u8 = 0;

/// The water: heavy motor first, a little buzz for the spray.
pub const WATER: HapticEffect = HapticEffect {
    low: 1.0,
    high: 0.4,
    duration_ms: 350,
};

/// A slab: both motors hard, short.
pub const SLAB: HapticEffect = HapticEffect {
    low: 1.0,
    high: 0.8,
    duration_ms: 200,
};

/// Grip running low: a light tick on the fast motor.
pub const GRIP_TICK: HapticEffect = HapticEffect {
    low: 0.0,
    high: 0.4,
    duration_ms: 150,
};

/// The gust warning: a buzz on the fast motor for the whistle's 0.5 s.
pub const GUST_WARNING: HapticEffect = HapticEffect {
    low: 0.0,
    high: 0.25,
    duration_ms: 500,
};

/// The hoist starting or stopping: a clunk.
pub const HOIST_CLUNK: HapticEffect = HapticEffect {
    low: 0.6,
    high: 0.2,
    duration_ms: 180,
};

/// The gust's push: a low rumble for the gust's rise, hold and fall.
pub fn gust(tuning: &Tuning) -> HapticEffect {
    let w = &tuning.wind;
    HapticEffect {
        low: 0.3,
        high: 0.0,
        duration_ms: ((w.gust_rise_s + w.gust_hold_s + w.gust_fall_s) * 1000.0) as u32,
    }
}

/// The water rumble's strength for a score out of ten: a clean ten slips in at 0.25, a flat
/// entry slaps at up to 0.7. Always under a slab.
pub fn water_intensity(score: f32) -> f32 {
    let clean = (score / 10.0).clamp(0.0, 1.0);
    0.7 - 0.45 * clean
}

/// The rumble an event starts, with its intensity and priority.
pub fn cue(event: &GameEvent, tuning: &Tuning) -> Option<(HapticEffect, f32, u8)> {
    Some(match event {
        GameEvent::Splash(card) => (WATER, water_intensity(card.shown()), LANDING),
        GameEvent::Slab(_) => (SLAB, 1.0, LANDING),
        GameEvent::HoistStarted | GameEvent::HoistStopped => (HOIST_CLUNK, 1.0, HOIST),
        GameEvent::GustWarning => (GUST_WARNING, 1.0, WARNING),
        GameEvent::GustStarted => (gust(tuning), 1.0, GUST),
        _ => return None,
    })
}

/// Turns the frame's events and Troy's grip into rumble.
#[derive(Clone, Debug)]
pub struct Rumble {
    grip_armed: bool,
}

impl Default for Rumble {
    fn default() -> Self {
        Self { grip_armed: true }
    }
}

impl Rumble {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts the rumble for `events`, and the grip tick when `grip` (of 100, `None` outside a
    /// round) falls under [`GRIP_LOW`].
    pub fn play(
        &mut self,
        events: &[GameEvent],
        grip: Option<f32>,
        tuning: &Tuning,
        haptics: &mut HapticsPlayer,
        now_ns: u64,
    ) {
        for event in events {
            if let Some((effect, intensity, priority)) = cue(event, tuning) {
                haptics.play(P0, effect, intensity, priority, now_ns);
            }
        }
        match grip {
            Some(g) if g < GRIP_LOW && self.grip_armed => {
                self.grip_armed = false;
                haptics.play(P0, GRIP_TICK, 1.0, GRIP, now_ns);
            }
            Some(g) if g >= GRIP_REARM => self.grip_armed = true,
            None => self.grip_armed = true,
            _ => {}
        }
    }

    /// Stops all rumble, for the pause menu.
    pub fn stop(&mut self, haptics: &mut HapticsPlayer) {
        haptics.stop_all(P0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score::ScoreCard;
    use crate::session::Miss;
    use mer_input::{ActionMap, InputRuntime};
    use mer_platform::{DeviceDesc, DeviceKind, HapticsCommand, RawInput};

    const MS: u64 = 1_000_000;

    /// A headless pad with rumble, given to player one.
    fn pad() -> (RawInput, InputRuntime) {
        let mut raw = RawInput::headless();
        raw.connect(DeviceDesc {
            name: "Pad".into(),
            kind: DeviceKind::Gamepad,
            serial: "pad-1".into(),
            virtual_device: false,
            rumble: true,
        });
        let mut input = InputRuntime::new(ActionMap::new(&[]));
        input.sample(&mut raw, 0);
        assert_eq!(input.devices.pads_for(P0).len(), 1);
        (raw, input)
    }

    /// What the pad was last sent, as (low, high).
    fn sent(raw: &RawInput) -> Option<(f32, f32)> {
        match raw.sent_haptics().last()?.1 {
            HapticsCommand::Rumble { low, high, .. } => Some((low, high)),
            _ => Some((0.0, 0.0)),
        }
    }

    fn card(score: f32) -> ScoreCard {
        ScoreCard {
            score,
            line_loss: 0.0,
            speed_loss: 0.0,
            tilt_loss: 0.0,
            ten: score >= 9.5,
            offset_m: 0.0,
            speed_m_s: 0.0,
            tilt_deg: 0.0,
        }
    }

    fn slab_miss() -> Miss {
        Miss {
            at: mer_math::WorldPos(mer_math::DVec3::new(0.0, 0.0, 6.0)),
            distance_m: 1.0,
            speed_m_s: 30.0,
            surface: None,
        }
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
    }

    #[test]
    fn events_rumble_the_pad_at_their_strengths() {
        let tuning = Tuning::default();
        let (mut raw, mut input) = pad();
        let mut rumble = Rumble::new();
        let mut t = 0;
        let mut fire = |events: &[GameEvent], grip: Option<f32>, raw: &mut RawInput| {
            // A second on: what played before has ended and the pad has stopped.
            t += 1000 * MS;
            input.sample(raw, t - MS);
            raw.clear_sent_haptics();
            rumble.play(events, grip, &tuning, &mut input.haptics, t);
            input.sample(raw, t);
            sent(raw)
        };

        // Water: softer the cleaner the entry, and under a slab.
        let ten = fire(&[GameEvent::Splash(card(10.0))], None, &mut raw).unwrap();
        assert!(close(ten, (0.25, 0.1)), "{ten:?}");
        let flat = fire(&[GameEvent::Splash(card(2.0))], None, &mut raw).unwrap();
        assert!(close(flat, (0.61, 0.244)), "{flat:?}");
        let slab = fire(&[GameEvent::Slab(slab_miss())], None, &mut raw).unwrap();
        assert!(close(slab, (1.0, 0.8)), "{slab:?}");
        assert!(slab.0 > flat.0 && flat.0 > ten.0);

        // The hoist both ways, the gust warning and the gust.
        for e in [GameEvent::HoistStarted, GameEvent::HoistStopped] {
            let clunk = fire(&[e], None, &mut raw).unwrap();
            assert!(close(clunk, (0.6, 0.2)), "{clunk:?}");
        }
        let warn = fire(&[GameEvent::GustWarning], None, &mut raw).unwrap();
        assert!(close(warn, (0.0, 0.25)), "{warn:?}");
        let push = fire(&[GameEvent::GustStarted], None, &mut raw).unwrap();
        assert!(close(push, (0.3, 0.0)), "{push:?}");
        assert_eq!(gust(&tuning).duration_ms, 3000);
        // Other events send nothing new.
        assert_eq!(fire(&[GameEvent::Jumped], None, &mut raw), None);

        // Grip: one tick on the way under 25, none while it stays low, again after 40.
        assert_eq!(fire(&[], Some(30.0), &mut raw), None);
        let tick = fire(&[], Some(24.0), &mut raw).unwrap();
        assert!(close(tick, (0.0, 0.4)), "{tick:?}");
        let _ = fire(&[], Some(20.0), &mut raw);
        assert!(!input_rumbles(&raw));
        let _ = fire(&[], Some(41.0), &mut raw);
        let again = fire(&[], Some(10.0), &mut raw).unwrap();
        assert!(close(again, (0.0, 0.4)), "{again:?}");
    }

    /// Whether the last frame sent the pad a rumble (not a stop or nothing).
    fn input_rumbles(raw: &RawInput) -> bool {
        matches!(
            raw.sent_haptics().last(),
            Some((_, HapticsCommand::Rumble { .. }))
        )
    }

    #[test]
    fn the_vibration_row_scales_every_rumble_and_zero_is_off() {
        let tuning = Tuning::default();
        let (mut raw, mut input) = pad();
        let mut rumble = Rumble::new();
        // Vibration at 50%, as the Settings row stores it.
        input.haptics.set_vibration(P0, 0.5);
        rumble.play(
            &[GameEvent::Slab(slab_miss())],
            None,
            &tuning,
            &mut input.haptics,
            MS,
        );
        input.sample(&mut raw, MS);
        assert!(close(sent(&raw).unwrap(), (0.5, 0.4)));

        input.haptics.set_vibration(P0, 0.0);
        raw.clear_sent_haptics();
        rumble.play(
            &[GameEvent::Slab(slab_miss())],
            None,
            &tuning,
            &mut input.haptics,
            2000 * MS,
        );
        input.sample(&mut raw, 2000 * MS);
        assert!(!input_rumbles(&raw));

        // Pausing stops what is playing.
        input.haptics.set_vibration(P0, 1.0);
        rumble.play(
            &[GameEvent::GustStarted],
            None,
            &tuning,
            &mut input.haptics,
            4000 * MS,
        );
        input.sample(&mut raw, 4000 * MS);
        assert!(input_rumbles(&raw));
        rumble.stop(&mut input.haptics);
        input.sample(&mut raw, 4010 * MS);
        assert_eq!(raw.sent_haptics().last().unwrap().1, HapticsCommand::Stop);
    }
}
