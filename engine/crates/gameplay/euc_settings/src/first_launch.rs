//! The first-launch card (SET-03): one card before the title, never a wizard. It shows the
//! preset the probe recommends, the brightness pattern (two dark squares on black, one only just
//! visible) and the photosensitivity line the game supplies. Confirming it writes
//! `settings.brightness` once and marks the card done in the machine document, so it shows on
//! the first launch only, and again only if the player quit before confirming it.
//!
//! The pattern is drawn through [`apply_brightness`], the SDR curve the brightness row stands
//! for: at the default 0.5 it changes nothing. The renderer's output transform does not read
//! `settings.brightness` yet; until it does, the card stores the player's choice.

use euc_reflect::settings::{SettingValue, Tier};
use euc_reflect::LocKey;

use crate::store::{SettingsStore, BRIGHTNESS_KEY};
use crate::SettingsError;

/// The square the player should only just see, as an SDR signal (0 to 1) before brightness.
pub const PATTERN_VISIBLE: f32 = 0.06;
/// The square the player should not see.
pub const PATTERN_HIDDEN: f32 = 0.02;

/// `signal` (0 to 1) through the brightness curve at `brightness` (0 to 1): a power curve whose
/// exponent halves from the default to the top of the row and doubles to the bottom, so 0.5 is
/// the identity and black and white stay put.
pub fn apply_brightness(signal: f32, brightness: f32) -> f32 {
    let exponent = 2f32.powf((0.5 - brightness.clamp(0.0, 1.0)) * 2.0);
    signal.clamp(0.0, 1.0).powf(exponent)
}

/// The pattern's three levels at one brightness, as the card draws them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrightnessPattern {
    pub background: f32,
    /// The square that should be only just visible.
    pub visible: f32,
    /// The square that should blend into the background.
    pub hidden: f32,
}

impl BrightnessPattern {
    pub fn at(brightness: f32) -> Self {
        Self {
            background: apply_brightness(0.0, brightness),
            visible: apply_brightness(PATTERN_VISIBLE, brightness),
            hidden: apply_brightness(PATTERN_HIDDEN, brightness),
        }
    }
}

/// What the first-launch card shows.
#[derive(Clone, Debug, PartialEq)]
pub struct FirstLaunchCard {
    /// The preset the probe recommended, which the game already starts on; `None` when the
    /// probe could not tell this GPU apart.
    pub preset: Option<Tier>,
    /// The brightness the slider starts at.
    pub brightness: f32,
    pub pattern: BrightnessPattern,
    /// The game's photosensitivity line.
    pub photosensitivity: Option<LocKey>,
}

impl SettingsStore {
    /// The first-launch card, while it is pending: from the first launch until the player
    /// confirms it. `photosensitivity` is the game's line.
    pub fn first_launch_card(&self, photosensitivity: Option<LocKey>) -> Option<FirstLaunchCard> {
        if !self.machine().first_launch_card {
            return None;
        }
        let brightness = self
            .get(BRIGHTNESS_KEY)
            .and_then(|v| v.as_f64())
            .unwrap_or(0.5) as f32;
        Some(FirstLaunchCard {
            preset: self
                .machine()
                .probe
                .as_ref()
                .and_then(|p| Tier::parse(&p.recommended)),
            brightness,
            pattern: BrightnessPattern::at(brightness),
            photosensitivity,
        })
    }

    /// Closes the card with the brightness the player picked: writes `settings.brightness` and
    /// marks the card done, in one save.
    pub fn finish_first_launch(&mut self, brightness: f32) -> Result<(), SettingsError> {
        self.machine_mut().first_launch_card = false;
        self.set(
            BRIGHTNESS_KEY,
            SettingValue::Float(f64::from(brightness.clamp(0.0, 1.0))),
        )
    }
}
