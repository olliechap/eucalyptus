//! Mouse look in physical units: centimetres of mouse travel per full turn and the mouse's DPI.
//!
//! The stored numbers are the distance and the DPI the player typed; the game turns them into
//! degrees per mouse count. Changing the DPI keeps the distance (the scale is recomputed), and
//! aiming and each zoom step are ratios on it. Monitor-distance matching for zoom blends the aim
//! ratio towards the ratio of the zoomed and hip fields of view; it is 0% (the aim ratio alone)
//! unless the player sets it.

use euc_reflect::settings::SettingValue;

pub use euc_input::{AIM_RATIO_KEY, CM_PER_360_KEY, CM_PER_INCH, DPI_KEY, MONITOR_MATCH_KEY};

pub use euc_input::{counts_per_turn, degrees_per_count};

/// The centimetres per turn that a game turning `degrees_per_count` per count gives at `dpi`:
/// for carrying a sensitivity over from another game (its sensitivity times its yaw).
pub fn cm_from_degrees_per_count(degrees_per_count: f64, dpi: f64) -> f64 {
    if degrees_per_count <= 0.0 || dpi <= 0.0 {
        return 0.0;
    }
    360.0 / degrees_per_count / dpi * CM_PER_INCH
}

/// The player's look settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookUnits {
    pub cm_per_360: f64,
    pub dpi: f64,
    /// Aim and zoom sensitivity as a multiple of the hip distance's turn rate.
    pub aim_ratio: f64,
    /// Monitor-distance matching for zoom, 0 to 1.
    pub monitor_match: f64,
}

impl Default for LookUnits {
    fn default() -> Self {
        Self {
            cm_per_360: 28.0,
            dpi: 800.0,
            aim_ratio: 1.0,
            monitor_match: 0.0,
        }
    }
}

impl LookUnits {
    /// Reads the `input.mouse.*` look settings by key, as input does
    /// ([`euc_input::MouseSensitivity::from_settings`]): missing keys keep their defaults and
    /// values are clamped to the typed ranges (0.5 to 200 cm, 100 to 32,000 DPI).
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        Self::from(euc_input::MouseSensitivity::from_settings(get))
    }

    /// Mouse counts in one full turn at the hip.
    pub fn counts_per_turn(&self) -> f64 {
        counts_per_turn(self.cm_per_360, self.dpi)
    }

    /// Degrees per count at the hip.
    pub fn hip_degrees_per_count(&self) -> f64 {
        degrees_per_count(self.cm_per_360, self.dpi)
    }

    /// Degrees per count while aiming through a zoom from `hip_fov_deg` to `zoom_fov_deg`
    /// (horizontal): the aim ratio, blended towards the field-of-view ratio by monitor matching,
    /// with input's formula.
    pub fn zoom_degrees_per_count(&self, hip_fov_deg: f64, zoom_fov_deg: f64) -> f64 {
        euc_input::MouseSensitivity::from(*self).aim_degrees_per_count(hip_fov_deg, zoom_fov_deg)
    }

    /// The same look at a new DPI: the distance stays and the scale follows.
    pub fn with_dpi(self, dpi: f64) -> Self {
        Self {
            dpi: dpi.clamp(100.0, 32_000.0),
            ..self
        }
    }
}

impl From<euc_input::MouseSensitivity> for LookUnits {
    fn from(s: euc_input::MouseSensitivity) -> Self {
        Self {
            cm_per_360: s.cm_per_360,
            dpi: s.dpi,
            aim_ratio: s.aim_ratio,
            monitor_match: s.monitor_match,
        }
    }
}

impl From<LookUnits> for euc_input::MouseSensitivity {
    fn from(s: LookUnits) -> Self {
        Self {
            cm_per_360: s.cm_per_360,
            dpi: s.dpi,
            aim_ratio: s.aim_ratio,
            monitor_match: s.monitor_match,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centimetres_and_dpi_convert_exactly() {
        let look = LookUnits::default();
        // 28 cm at 800 DPI: 11.02 inches, 8,818.9 counts, 0.04082 degrees per count.
        assert!((look.counts_per_turn() - 28.0 / 2.54 * 800.0).abs() < 1e-9);
        assert!((look.hip_degrees_per_count() - 360.0 * 2.54 / (28.0 * 800.0)).abs() < 1e-12);
        // Doubling DPI keeps the distance and halves degrees per count.
        let fast = look.with_dpi(1600.0);
        assert_eq!(fast.cm_per_360, 28.0);
        assert!((fast.hip_degrees_per_count() * 2.0 - look.hip_degrees_per_count()).abs() < 1e-12);
        // Carrying a sensitivity over: 2.0 at 0.022 degrees per count on 800 DPI.
        let cm = cm_from_degrees_per_count(2.0 * 0.022, 800.0);
        assert!((degrees_per_count(cm, 800.0) - 0.044).abs() < 1e-12);
        assert!((cm - 25.977).abs() < 1e-3, "{cm}");
        assert_eq!(cm_from_degrees_per_count(0.0, 800.0), 0.0);
    }

    #[test]
    fn zoom_uses_the_aim_ratio_unless_monitor_matching_is_on() {
        let look = LookUnits::from_settings(|k| match k {
            AIM_RATIO_KEY => Some(SettingValue::Float(0.5)),
            DPI_KEY => Some(SettingValue::Int(400)),
            _ => None,
        });
        let hip = look.hip_degrees_per_count();
        assert!((look.zoom_degrees_per_count(103.0, 40.0) - hip * 0.5).abs() < 1e-12);
        let matched = LookUnits {
            monitor_match: 1.0,
            aim_ratio: 1.0,
            ..look
        };
        let want = hip * (20.0f64.to_radians().tan() / 51.5f64.to_radians().tan());
        assert!((matched.zoom_degrees_per_count(103.0, 40.0) - want).abs() < 1e-12);
        let clamped = LookUnits::from_settings(|k| {
            (k == CM_PER_360_KEY).then_some(SettingValue::Float(900.0))
        });
        assert_eq!(clamped.cm_per_360, 200.0);
    }
}
