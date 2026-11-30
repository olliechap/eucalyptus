//! Mouse look sensitivity in physical units (INPUT-04): centimetres of mouse travel for one
//! full turn, and the mouse's DPI, which raw input does not report so the player types it.
//!
//! Look reads raw mouse counts (`RawInputKind::MouseMove`, no operating system acceleration)
//! and turns them at one fixed rate: the same counts always give the same turn, however fast
//! they arrive. There is no acceleration curve.
//!
//! Aiming (SET-03) turns at the aim ratio times the hip rate, and through a zoom the ratio
//! blends towards the ratio of the zoomed and hip fields of view by the monitor-match share. It
//! is the aim ratio alone (0%) unless the player sets it.

use std::f64::consts::TAU;

use euc_reflect::settings::SettingValue;

use crate::LookLatch;

/// Centimetres in an inch.
pub const CM_PER_INCH: f64 = 2.54;

/// `input.mouse.cm_per_360`.
pub const CM_PER_360_KEY: &str = "input.mouse.cm_per_360";
/// `input.mouse.dpi`.
pub const DPI_KEY: &str = "input.mouse.dpi";
/// `input.mouse.aim_ratio`.
pub const AIM_RATIO_KEY: &str = "input.mouse.aim_ratio";
/// `input.mouse.monitor_match`, in percent.
pub const MONITOR_MATCH_KEY: &str = "input.mouse.monitor_match";

/// Mouse counts in one full turn at `cm_per_360` and `dpi`.
pub fn counts_per_turn(cm_per_360: f64, dpi: f64) -> f64 {
    cm_per_360 / CM_PER_INCH * dpi
}

/// Degrees the view turns per mouse count.
pub fn degrees_per_count(cm_per_360: f64, dpi: f64) -> f64 {
    let counts = counts_per_turn(cm_per_360, dpi);
    if counts > 0.0 {
        360.0 / counts
    } else {
        0.0
    }
}

/// The rate multiplier while aiming through a zoom from `hip_fov_deg` to `zoom_fov_deg`
/// (horizontal): `aim_ratio`, blended towards the field-of-view ratio by `monitor_match` (0 to
/// 1).
pub fn aim_scale(aim_ratio: f64, monitor_match: f64, hip_fov_deg: f64, zoom_fov_deg: f64) -> f64 {
    let half = |d: f64| euc_math::det::tan_f64(d.clamp(1.0, 179.0).to_radians() * 0.5);
    let fov_ratio = half(zoom_fov_deg) / half(hip_fov_deg);
    aim_ratio * (1.0 + (fov_ratio - 1.0) * monitor_match)
}

/// The player's mouse look: distance and DPI at the hip, and the aim ratio and monitor match
/// for aiming.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseSensitivity {
    pub cm_per_360: f64,
    pub dpi: f64,
    /// Aim and zoom turn rate as a multiple of the hip rate.
    pub aim_ratio: f64,
    /// Monitor-distance matching for zoom, 0 to 1.
    pub monitor_match: f64,
}

impl Default for MouseSensitivity {
    fn default() -> Self {
        Self {
            cm_per_360: 28.0,
            dpi: 800.0,
            aim_ratio: 1.0,
            monitor_match: 0.0,
        }
    }
}

impl MouseSensitivity {
    /// Reads the `input.mouse.*` look settings by key. Missing keys keep their defaults and
    /// values clamp to the typed ranges (0.5 to 200 cm, 100 to 32,000 DPI, an aim ratio of 0.1
    /// to 4, monitor match 0 to 100%).
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let num = |k: &str| get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
        if let Some(v) = num(CM_PER_360_KEY) {
            s.cm_per_360 = v.clamp(0.5, 200.0);
        }
        if let Some(v) = num(DPI_KEY) {
            s.dpi = v.clamp(100.0, 32_000.0);
        }
        if let Some(v) = num(AIM_RATIO_KEY) {
            s.aim_ratio = v.clamp(0.1, 4.0);
        }
        if let Some(v) = num(MONITOR_MATCH_KEY) {
            s.monitor_match = (v / 100.0).clamp(0.0, 1.0);
        }
        s
    }

    /// Mouse counts in one full turn.
    pub fn counts_per_turn(&self) -> f64 {
        counts_per_turn(self.cm_per_360, self.dpi)
    }

    /// Degrees per count.
    pub fn degrees_per_count(&self) -> f64 {
        degrees_per_count(self.cm_per_360, self.dpi)
    }

    /// Radians per count, the rate [`LookLatch`] turns at.
    pub fn radians_per_count(&self) -> f32 {
        let counts = self.counts_per_turn();
        if counts > 0.0 {
            (TAU / counts) as f32
        } else {
            0.0
        }
    }

    /// Degrees per count while aiming through a zoom from `hip_fov_deg` to `zoom_fov_deg`.
    pub fn aim_degrees_per_count(&self, hip_fov_deg: f64, zoom_fov_deg: f64) -> f64 {
        self.degrees_per_count()
            * aim_scale(
                self.aim_ratio,
                self.monitor_match,
                hip_fov_deg,
                zoom_fov_deg,
            )
    }

    /// Radians per count while aiming, or at the hip for `None`.
    pub fn radians_per_count_for(&self, aim: Option<AimZoom>) -> f32 {
        match aim {
            None => self.radians_per_count(),
            Some(zoom) => {
                let scale = aim_scale(
                    self.aim_ratio,
                    self.monitor_match,
                    zoom.hip_fov_deg,
                    zoom.zoom_fov_deg,
                );
                (f64::from(self.radians_per_count()) * scale) as f32
            }
        }
    }
}

/// The view's horizontal field of view at the hip and through the current zoom, while aiming.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimZoom {
    pub hip_fov_deg: f64,
    pub zoom_fov_deg: f64,
}

impl LookLatch {
    /// Turns at `sensitivity` from now on; motion already sampled turns at the new rate too.
    pub fn set_sensitivity(&mut self, sensitivity: &MouseSensitivity) {
        self.radians_per_count = sensitivity.radians_per_count();
    }

    /// Turns at `sensitivity`'s aim rate through `aim`, or at the hip for `None`.
    pub fn set_aim(&mut self, sensitivity: &MouseSensitivity, aim: Option<AimZoom>) {
        self.radians_per_count = sensitivity.radians_per_count_for(aim);
    }
}

#[cfg(test)]
mod tests {
    use euc_platform::{DeviceId, RawInputEvent, RawInputKind};

    use super::*;
    use crate::{PlayerSlot, ViewAngles};

    fn moves(dx: f32, n: u32) -> Vec<RawInputEvent> {
        (0..n)
            .map(|i| RawInputEvent {
                device: DeviceId(0),
                t_ns: u64::from(i),
                kind: RawInputKind::MouseMove { dx, dy: 0.0 },
            })
            .collect()
    }

    /// One turn's worth of counts, in steps of any size and over any number of ticks, turns
    /// the view exactly once, and the rate does not depend on how fast the counts come.
    #[test]
    fn cm360_turns_exactly_once() {
        for (cm, dpi) in [(25.4, 800.0), (30.48, 1600.0), (12.7, 400.0)] {
            let s = MouseSensitivity {
                cm_per_360: cm,
                dpi,
                ..MouseSensitivity::default()
            };
            let counts = s.counts_per_turn().round() as u32;
            assert!((s.counts_per_turn() - f64::from(counts)).abs() < 1e-9);
            assert!((s.degrees_per_count() * f64::from(counts) - 360.0).abs() < 1e-9);
            for step in [1u32, 4, 25, 100] {
                let mut look = LookLatch::new(PlayerSlot(0), 0.0);
                look.set_sensitivity(&s);
                let start = ViewAngles {
                    yaw: 0.3,
                    pitch: 0.0,
                };
                look.set_view(start);
                // Slow and fast: one event a tick, or every event in one tick.
                for chunk in moves(step as f32, counts / step).chunks(7) {
                    look.observe(chunk, 0);
                    look.cut();
                }
                let end = look.tick_view();
                assert!(
                    (end.yaw - start.yaw).abs() < 1e-4,
                    "{cm} cm at {dpi} DPI in steps of {step}: {end:?}"
                );
                // Half the counts turn half way round.
                let mut half = LookLatch::new(PlayerSlot(0), s.radians_per_count());
                half.set_view(start);
                half.observe(&moves(1.0, counts / 2), 0);
                let turned = half.cut().yaw - start.yaw;
                let turned = turned.rem_euclid(std::f32::consts::TAU);
                assert!((turned - std::f32::consts::PI).abs() < 1e-4, "{turned}");
            }
        }
    }

    #[test]
    fn settings_set_the_distance_and_dpi() {
        let get = |k: &str| match k {
            CM_PER_360_KEY => Some(SettingValue::Float(40.0)),
            DPI_KEY => Some(SettingValue::Int(1_000_000)),
            AIM_RATIO_KEY => Some(SettingValue::Float(0.05)),
            MONITOR_MATCH_KEY => Some(SettingValue::Int(50)),
            _ => None,
        };
        let s = MouseSensitivity::from_settings(get);
        assert_eq!(s.cm_per_360, 40.0);
        assert_eq!(s.dpi, 32_000.0);
        assert_eq!(s.aim_ratio, 0.1);
        assert_eq!(s.monitor_match, 0.5);
        assert_eq!(
            MouseSensitivity::from_settings(|_| None),
            MouseSensitivity::default()
        );
        // A higher DPI at the same distance turns less per count.
        let fast = MouseSensitivity { dpi: 1600.0, ..s };
        assert!(
            (fast.radians_per_count() * 2.0
                - MouseSensitivity { dpi: 800.0, ..s }.radians_per_count())
            .abs()
                < 1e-9
        );
    }

    /// Aiming turns at the aim ratio of the hip rate; monitor match blends it towards the
    /// field-of-view ratio, all the way at 100%.
    #[test]
    fn aim_ratio_and_monitor_match_scale_the_hip_rate() {
        let hip = MouseSensitivity::default();
        let zoom = AimZoom {
            hip_fov_deg: 90.0,
            zoom_fov_deg: 45.0,
        };
        assert_eq!(hip.radians_per_count_for(None), hip.radians_per_count());
        assert!((hip.radians_per_count_for(Some(zoom)) - hip.radians_per_count()).abs() < 1e-9);
        let half = MouseSensitivity {
            aim_ratio: 0.5,
            ..hip
        };
        let rate = f64::from(half.radians_per_count_for(Some(zoom)));
        assert!((rate - f64::from(hip.radians_per_count()) * 0.5).abs() < 1e-9);
        let matched = MouseSensitivity {
            monitor_match: 1.0,
            ..hip
        };
        let fov_ratio = (22.5f64.to_radians()).tan() / (45.0f64.to_radians()).tan();
        assert!(
            (matched.aim_degrees_per_count(90.0, 45.0) - hip.degrees_per_count() * fov_ratio).abs()
                < 1e-12
        );
        let mut look = LookLatch::new(PlayerSlot(0), 0.0);
        look.set_aim(&half, Some(zoom));
        assert_eq!(
            look.radians_per_count,
            half.radians_per_count_for(Some(zoom))
        );
        look.set_aim(&half, None);
        assert_eq!(look.radians_per_count, half.radians_per_count());
    }
}
