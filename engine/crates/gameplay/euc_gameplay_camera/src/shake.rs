//! Camera shake (GAME-30): an additive, cosmetic layer on a rig.
//!
//! A [`Shake`] is data: its rotation and translation amplitudes, frequency, decay and length,
//! and a seed. A running shake is a continuous function of the time since it started, so a rig
//! presented at 60 Hz and one presented at 240 Hz show the same offset at the same moment, and a
//! replay shows the same shake. The offset turns the view and moves the point the third-person
//! sweep starts from, so the camera still stays out of walls; it never reaches the look, the aim
//! or `PawnInput`. [`ShakeSettings`] scales it, and reduced motion turns it off.

use euc_ecs::Resource;
use euc_math::{det, EulerOrder, Quat, Vec3};
use euc_reflect::settings::{Resolved, SettingValue};
use serde::{Deserialize, Serialize};

/// The player's shake scale (gameplay-framework settings).
pub const SHAKE_SCALE_KEY: &str = "gameplay.camera.shake_scale";
/// The player's reduced-motion profile (ui-runtime settings), which turns shake off.
pub const REDUCED_MOTION_KEY: &str = "ui.reduced_motion";

/// One shake, as data.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shake {
    /// Peak turn of the view about each axis, degrees.
    pub rotation_deg: f32,
    /// Peak move of the camera along each axis, metres (inside the collision sweep).
    pub translation_m: f32,
    /// How fast it shakes, hertz.
    pub frequency_hz: f32,
    /// How fast it dies away: the amplitude falls by `exp(-decay_per_s * t)`.
    pub decay_per_s: f32,
    /// Seconds after which it is gone.
    pub duration_s: f32,
    /// Seeds the phases, so two shakes of the same data differ.
    pub seed: u64,
}

impl Default for Shake {
    fn default() -> Self {
        Self {
            rotation_deg: 1.0,
            translation_m: 0.0,
            frequency_hz: 12.0,
            decay_per_s: 6.0,
            duration_s: 0.5,
            seed: 0,
        }
    }
}

/// A shake on a rig and the presentation time it started at, seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunningShake {
    pub shake: Shake,
    pub started_s: f64,
}

/// What the running shakes add to the view at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShakeOffset {
    /// Turns the view after the look: applied as `view * rotation`.
    pub rotation: Quat,
    /// Moves the camera, in world space.
    pub translation: Vec3,
}

impl Default for ShakeOffset {
    fn default() -> Self {
        Self {
            rotation: Quat::IDENTITY,
            translation: Vec3::ZERO,
        }
    }
}

/// How much shake the player wants: [`SHAKE_SCALE_KEY`] (0 to 2, default 1), and none under
/// reduced motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShakeSettings {
    pub scale: f32,
    pub reduced_motion: bool,
}

impl Default for ShakeSettings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            reduced_motion: false,
        }
    }
}

impl Resource for ShakeSettings {}

impl ShakeSettings {
    /// Reads the two settings by key: missing keys keep their defaults, the scale is clamped to
    /// 0 to 2.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        if let Some(v) = get(SHAKE_SCALE_KEY).and_then(|v| v.as_f64()) {
            s.scale = (v as f32).clamp(0.0, 2.0);
        }
        if let Some(v) = get(REDUCED_MOTION_KEY).and_then(|v| v.as_bool()) {
            s.reduced_motion = v;
        }
        s
    }

    /// Reads the two settings from resolved values.
    pub fn from_resolved(values: &Resolved) -> Self {
        Self::from_settings(|k| values.get(k).cloned())
    }

    /// The scale shakes are drawn at.
    pub fn effective(&self) -> f32 {
        if self.reduced_motion || !self.scale.is_finite() {
            0.0
        } else {
            self.scale.clamp(0.0, 2.0)
        }
    }
}

/// SplitMix64, for a shake's phases.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A phase in `[0, 2π)` from the seed and a channel.
fn phase(seed: u64, channel: u64) -> f32 {
    let bits = mix(seed ^ mix(channel)) >> 40;
    bits as f32 / (1u64 << 24) as f32 * std::f32::consts::TAU
}

/// One channel's smooth noise at `t` seconds: two sines at unrelated rates, -1 to 1.
fn channel(shake: &Shake, k: u64, t: f32) -> f32 {
    let w = std::f32::consts::TAU * shake.frequency_hz;
    0.6 * det::sin(w * t + phase(shake.seed, 2 * k))
        + 0.4 * det::sin(1.73 * w * t + phase(shake.seed, 2 * k + 1))
}

impl RunningShake {
    /// Whether the shake is over at `now_s`.
    pub fn done(&self, now_s: f64) -> bool {
        now_s - self.started_s >= f64::from(self.shake.duration_s)
    }

    /// Its envelope at `now_s`: 0 before it starts and after it ends.
    fn envelope(&self, now_s: f64) -> Option<f32> {
        let t = now_s - self.started_s;
        let s = &self.shake;
        if t.is_nan() || t < 0.0 || t >= f64::from(s.duration_s) {
            return None;
        }
        // Fade out over the last tenth so the end is continuous too.
        let t = t as f32;
        let tail = (s.duration_s * 0.1).max(1e-3);
        let fade = ((s.duration_s - t) / tail).clamp(0.0, 1.0);
        Some(det::exp(-s.decay_per_s.max(0.0) * t) * fade)
    }
}

/// What `shakes` add at presentation time `now_s`, scaled by `scale` (0 gives none). A pure
/// function of time: no step count or frame rate enters it.
pub fn shake_offset(shakes: &[RunningShake], now_s: f64, scale: f32) -> ShakeOffset {
    if scale.is_nan() || scale <= 0.0 {
        return ShakeOffset::default();
    }
    let (mut pitch, mut yaw, mut roll) = (0.0f32, 0.0f32, 0.0f32);
    let mut translation = Vec3::ZERO;
    for r in shakes {
        let Some(env) = r.envelope(now_s) else {
            continue;
        };
        let t = (now_s - r.started_s) as f32;
        let s = &r.shake;
        let a = s.rotation_deg.to_radians() * env * scale;
        pitch += a * channel(s, 0, t);
        yaw += a * channel(s, 1, t);
        roll += 0.5 * a * channel(s, 2, t);
        let m = s.translation_m * env * scale;
        translation += Vec3::new(
            m * channel(s, 3, t),
            m * channel(s, 4, t),
            m * channel(s, 5, t),
        );
    }
    // Yaw about up, pitch about X, roll about Z: `yaw * pitch * roll`, the same bits as the
    // products of `from_axis_angle` it was (MATH-15).
    let rotation = Quat::from_euler(EulerOrder::YAW_PITCH_ROLL, yaw, pitch, roll);
    ShakeOffset {
        rotation,
        translation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(started_s: f64) -> RunningShake {
        RunningShake {
            shake: Shake {
                rotation_deg: 2.0,
                translation_m: 0.05,
                seed: 7,
                ..Shake::default()
            },
            started_s,
        }
    }

    #[test]
    fn a_shake_is_a_continuous_function_of_time() {
        let s = [running(1.0)];
        let at = |t: f64| shake_offset(&s, t, 1.0);
        assert_eq!(at(0.5), ShakeOffset::default(), "before it starts");
        assert_eq!(at(1.6), ShakeOffset::default(), "after it ends");
        let mid = at(1.1);
        assert!(mid.translation.length() > 0.0 && mid.rotation != Quat::IDENTITY);
        // Small steps make small changes, up to its end.
        let mut prev = at(1.0);
        for i in 1..=600 {
            let next = at(1.0 + f64::from(i) / 1000.0);
            assert!((next.translation - prev.translation).length() < 0.01, "{i}");
            prev = next;
        }
    }

    #[test]
    fn scale_zero_and_reduced_motion_give_none() {
        let s = [running(0.0)];
        assert_eq!(shake_offset(&s, 0.1, 0.0), ShakeOffset::default());
        let settings = ShakeSettings::from_settings(|k| {
            (k == REDUCED_MOTION_KEY).then_some(SettingValue::Bool(true))
        });
        assert_eq!(settings.effective(), 0.0);
        let half = ShakeSettings::from_settings(|k| {
            (k == SHAKE_SCALE_KEY).then_some(SettingValue::Float(0.5))
        });
        assert_eq!(half.effective(), 0.5);
        let big = ShakeSettings::from_settings(|k| {
            (k == SHAKE_SCALE_KEY).then_some(SettingValue::Float(9.0))
        });
        assert_eq!(big.effective(), 2.0);
    }
}
