//! Mouse look sensitivity in physical units (INPUT-04): centimetres of mouse travel for one
//! full turn, and the mouse's DPI, which raw input does not report so the player types it.
//!
//! Look reads raw mouse counts (`RawInputKind::MouseMove`, no operating system acceleration)
//! and turns them at one fixed rate: the same counts always give the same turn, however fast
//! they arrive. There is no acceleration curve.

use std::f64::consts::TAU;

use euc_reflect::settings::SettingValue;

use crate::LookLatch;

/// Centimetres in an inch.
pub const CM_PER_INCH: f64 = 2.54;

/// `input.mouse.cm_per_360`.
pub const CM_PER_360_KEY: &str = "input.mouse.cm_per_360";
/// `input.mouse.dpi`.
pub const DPI_KEY: &str = "input.mouse.dpi";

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

/// The player's mouse look distance and DPI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseSensitivity {
    pub cm_per_360: f64,
    pub dpi: f64,
}

impl Default for MouseSensitivity {
    fn default() -> Self {
        Self {
            cm_per_360: 28.0,
            dpi: 800.0,
        }
    }
}

impl MouseSensitivity {
    /// Reads `input.mouse.cm_per_360` and `input.mouse.dpi` by key. Missing keys keep their
    /// defaults and values clamp to the typed ranges (0.5 to 200 cm, 100 to 32,000 DPI).
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let num = |k: &str| get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
        if let Some(v) = num(CM_PER_360_KEY) {
            s.cm_per_360 = v.clamp(0.5, 200.0);
        }
        if let Some(v) = num(DPI_KEY) {
            s.dpi = v.clamp(100.0, 32_000.0);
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
}

impl LookLatch {
    /// Turns at `sensitivity` from now on; motion already sampled turns at the new rate too.
    pub fn set_sensitivity(&mut self, sensitivity: &MouseSensitivity) {
        self.radians_per_count = sensitivity.radians_per_count();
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
            _ => None,
        };
        let s = MouseSensitivity::from_settings(get);
        assert_eq!(s.cm_per_360, 40.0);
        assert_eq!(s.dpi, 32_000.0);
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
}
