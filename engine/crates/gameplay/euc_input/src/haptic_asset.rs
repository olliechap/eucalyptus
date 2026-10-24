//! Haptic assets (INPUT-07): a rumble authored per motor, with adaptive-trigger effects and a
//! fallback for pads that have fewer motors.
//!
//! A [`HapticAsset`] has up to four motors: the two in the pad's body (`low`, the heavy one, and
//! `high`) and one in each trigger (`left_trigger`, `right_trigger`, on pads with impulse
//! triggers). Each motor has its own strength and envelope over the asset's duration. Each
//! trigger can also carry an adaptive effect (resistance or vibration). A pad gets what it can
//! play ([`HapticCaps`]): on a two-motor pad the asset's `fallback` plays when it has one,
//! else each trigger motor and each trigger vibration folds into the `high` motor, the stronger
//! winning. Trigger resistance has no fallback.

use euc_platform::PadTriggerEffect;
use serde::{Deserialize, Serialize};

use crate::haptics::{HapticEffect, HapticEnvelope};
use crate::InputError;

/// One motor's part of an asset: a strength 0 to 1 shaped by an envelope.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotorTrack {
    pub strength: f32,
    #[serde(default)]
    pub envelope: HapticEnvelope,
}

impl MotorTrack {
    pub const fn new(strength: f32) -> Self {
        Self {
            strength,
            envelope: HapticEnvelope::FLAT,
        }
    }

    pub const fn with_envelope(mut self, attack_ms: u32, release_ms: u32) -> Self {
        self.envelope = HapticEnvelope {
            attack_ms,
            release_ms,
        };
        self
    }

    fn at(track: Option<Self>, elapsed_ms: f32, duration_ms: u32) -> f32 {
        track.map_or(0.0, |t| {
            t.strength.clamp(0.0, 1.0) * t.envelope.level(elapsed_ms, duration_ms)
        })
    }
}

/// An adaptive trigger's effect, as an asset authors it. Positions 0 (released) to 1 (fully
/// pulled); strengths and amplitudes 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum TriggerEffect {
    #[default]
    Off,
    Feedback {
        start: f32,
        strength: f32,
    },
    Weapon {
        start: f32,
        end: f32,
        strength: f32,
    },
    Vibration {
        frequency_hz: f32,
        amplitude: f32,
    },
}

impl TriggerEffect {
    /// The effect for the platform with its strength or amplitude scaled by `k`; nothing
    /// (`Off`) at 0.
    pub fn scaled(self, k: f32) -> PadTriggerEffect {
        let k = k.clamp(0.0, 1.0);
        let unit = |v: f32| v.clamp(0.0, 1.0);
        match self {
            _ if k <= 0.0 => PadTriggerEffect::Off,
            Self::Off => PadTriggerEffect::Off,
            Self::Feedback { start, strength } => PadTriggerEffect::Feedback {
                start: unit(start),
                strength: unit(strength) * k,
            },
            Self::Weapon {
                start,
                end,
                strength,
            } => PadTriggerEffect::Weapon {
                start: unit(start),
                end: unit(end).max(unit(start)),
                strength: unit(strength) * k,
            },
            Self::Vibration {
                frequency_hz,
                amplitude,
            } => PadTriggerEffect::Vibration {
                frequency_hz: frequency_hz.clamp(0.0, 1000.0),
                amplitude: unit(amplitude) * k,
            },
        }
    }

    /// How strongly a two-motor pad's `high` motor stands in for it: a vibration's amplitude;
    /// resistance has no stand-in.
    pub fn fallback_strength(self) -> f32 {
        match self {
            Self::Vibration { amplitude, .. } => amplitude.clamp(0.0, 1.0),
            _ => 0.0,
        }
    }
}

/// The two body motors for pads without trigger motors, when the author tunes them by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwoMotorFallback {
    #[serde(default)]
    pub low: Option<MotorTrack>,
    #[serde(default)]
    pub high: Option<MotorTrack>,
}

/// What a pad's haptics can play beyond its two body motors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HapticCaps {
    /// A motor in each trigger (impulse triggers).
    pub trigger_motors: bool,
    /// Adaptive trigger resistance and vibration.
    pub adaptive_triggers: bool,
}

/// A haptic effect as an asset (RON): per-motor tracks, trigger effects and a fallback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HapticAsset {
    pub name: String,
    pub duration_ms: u32,
    #[serde(default)]
    pub low: Option<MotorTrack>,
    #[serde(default)]
    pub high: Option<MotorTrack>,
    #[serde(default)]
    pub left_trigger: Option<MotorTrack>,
    #[serde(default)]
    pub right_trigger: Option<MotorTrack>,
    #[serde(default)]
    pub left_effect: TriggerEffect,
    #[serde(default)]
    pub right_effect: TriggerEffect,
    /// Played instead on pads without trigger motors.
    #[serde(default)]
    pub fallback: Option<TwoMotorFallback>,
}

impl From<HapticEffect> for HapticAsset {
    fn from(e: HapticEffect) -> Self {
        let track = |strength| {
            Some(MotorTrack {
                strength,
                envelope: e.envelope,
            })
        };
        Self {
            name: String::new(),
            duration_ms: e.duration_ms,
            low: track(e.low),
            high: track(e.high),
            left_trigger: None,
            right_trigger: None,
            left_effect: TriggerEffect::Off,
            right_effect: TriggerEffect::Off,
            fallback: None,
        }
    }
}

impl HapticAsset {
    pub fn from_ron(text: &str) -> Result<Self, InputError> {
        let asset: Self =
            euc_reflect::from_ron(text).map_err(|e| InputError::Document(e.to_string()))?;
        asset.validate()?;
        Ok(asset)
    }

    pub fn to_ron(&self) -> Result<String, InputError> {
        euc_reflect::to_ron(self).map_err(|e| InputError::Document(e.to_string()))
    }

    pub fn validate(&self) -> Result<(), InputError> {
        let bad = |why: &str| {
            Err(InputError::Document(format!(
                "haptic {:?}: {why}",
                self.name
            )))
        };
        if self.duration_ms == 0 {
            return bad("its duration is 0");
        }
        let mut tracks = vec![self.low, self.high, self.left_trigger, self.right_trigger];
        if let Some(f) = self.fallback {
            tracks.extend([f.low, f.high]);
        }
        if tracks
            .into_iter()
            .flatten()
            .any(|t| !(0.0..=1.0).contains(&t.strength))
        {
            return bad("a motor strength is outside 0 to 1");
        }
        Ok(())
    }

    /// All four motors `elapsed_ms` in: low, high, left trigger, right trigger.
    pub fn motors_at(&self, elapsed_ms: f32) -> [f32; 4] {
        let d = self.duration_ms;
        [
            MotorTrack::at(self.low, elapsed_ms, d),
            MotorTrack::at(self.high, elapsed_ms, d),
            MotorTrack::at(self.left_trigger, elapsed_ms, d),
            MotorTrack::at(self.right_trigger, elapsed_ms, d),
        ]
    }

    /// The two body motors for a pad without trigger motors: the fallback when the asset has
    /// one, else the trigger motors and trigger vibrations folded into `high`. Without
    /// adaptive triggers (`adaptive`), a trigger vibration also folds in.
    pub fn two_motors_at(&self, elapsed_ms: f32, adaptive: bool) -> [f32; 2] {
        let d = self.duration_ms;
        if let Some(f) = self.fallback {
            return [
                MotorTrack::at(f.low, elapsed_ms, d),
                MotorTrack::at(f.high, elapsed_ms, d),
            ];
        }
        let [low, high, left, right] = self.motors_at(elapsed_ms);
        let mut folded = high.max(left).max(right);
        if !adaptive && (0.0..d as f32).contains(&elapsed_ms) {
            folded = folded
                .max(self.left_effect.fallback_strength())
                .max(self.right_effect.fallback_strength());
        }
        [low, folded]
    }
}
