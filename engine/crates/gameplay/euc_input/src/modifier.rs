//! Modifiers: dead zones, response curves, scale and invert, as binding data, plus the
//! player's own stick and look tuning read from the `input.*` settings by key.

use euc_math::Vec2;
use euc_platform::Side;
use euc_reflect::settings::SettingValue;
use euc_reflect::CVarRegistry;
use serde::{Deserialize, Serialize};

use crate::access::AccessTuning;
use crate::control::Control;

/// Radial treats the stick as one vector; axial treats each axis alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeadZoneKind {
    Radial,
    Axial,
}

/// Inner and outer dead zones as shares of travel. Inside `inner` reads 0; past `1 - outer`
/// reads full deflection; between, the value rescales linearly.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeadZone {
    pub kind: DeadZoneKind,
    pub inner: f32,
    pub outer: f32,
}

impl DeadZone {
    pub const NONE: DeadZone = DeadZone {
        kind: DeadZoneKind::Radial,
        inner: 0.0,
        outer: 0.0,
    };

    /// One axis.
    pub fn apply_1d(self, value: f32) -> f32 {
        let span = 1.0 - self.inner - self.outer;
        let mag = value.abs();
        if mag <= self.inner || span <= f32::EPSILON {
            return if span <= f32::EPSILON && mag > self.inner {
                value.signum()
            } else {
                0.0
            };
        }
        value.signum() * ((mag - self.inner) / span).clamp(0.0, 1.0)
    }

    /// A stick.
    pub fn apply_2d(self, value: Vec2) -> Vec2 {
        match self.kind {
            DeadZoneKind::Axial => Vec2::new(self.apply_1d(value.x), self.apply_1d(value.y)),
            DeadZoneKind::Radial => {
                let mag = value.length();
                if mag <= f32::EPSILON {
                    return Vec2::ZERO;
                }
                let scaled = self.apply_1d(mag);
                value * (scaled / mag)
            }
        }
    }
}

/// Maps deflection (0 to 1) to output (0 to 1). The sign is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ResponseCurve {
    Linear,
    /// `x^exponent`; above 1 gives finer control near the centre.
    Power(f32),
    /// Piecewise-linear through `(input, output)` points, sorted by input. Authored in binding
    /// assets.
    Points(Vec<(f32, f32)>),
}

/// The exponent the `power` choice of `input.pad.curve` uses. The spec names the curve and
/// gives no exponent; 2 is the chosen default.
pub const POWER_CURVE_EXPONENT: f32 = 2.0;

impl ResponseCurve {
    /// Applies the curve to a magnitude in 0..=1.
    pub fn apply(&self, x: f32) -> f32 {
        let sign = x.signum();
        let m = x.abs().min(1.0);
        let out = match self {
            ResponseCurve::Linear => m,
            ResponseCurve::Power(exponent) => euc_math::det::pow(m, exponent.max(0.01)),
            ResponseCurve::Points(points) => piecewise(points, m),
        };
        if x == 0.0 {
            0.0
        } else {
            sign * out
        }
    }

    /// Applies the curve to a stick's length, keeping its direction.
    pub fn apply_2d(&self, value: Vec2) -> Vec2 {
        let mag = value.length();
        if mag <= f32::EPSILON {
            return Vec2::ZERO;
        }
        value * (self.apply(mag.min(1.0)) / mag)
    }
}

fn piecewise(points: &[(f32, f32)], x: f32) -> f32 {
    let Some(&(x0, y0)) = points.first() else {
        return x;
    };
    if x <= x0 {
        return y0;
    }
    for pair in points.windows(2) {
        let ((a, fa), (b, fb)) = (pair[0], pair[1]);
        if x <= b {
            let t = if b - a > f32::EPSILON {
                (x - a) / (b - a)
            } else {
                1.0
            };
            return fa + (fb - fa) * t;
        }
    }
    points.last().map(|p| p.1).unwrap_or(x)
}

/// One step of a binding's modifier chain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Modifier {
    DeadZone(DeadZone),
    Curve(ResponseCurve),
    Scale {
        x: f32,
        y: f32,
    },
    Invert {
        x: bool,
        y: bool,
    },
    /// Swap x and y.
    Swizzle,
    /// The player's dead zone and curve for the bound stick, or threshold for the bound
    /// trigger (`input.pad.*`).
    PlayerStick,
    /// The player's dead zone and curve for a pedal, an analog trigger (`input.drive.pedal_*`).
    PlayerPedal,
    /// The player's dead zone for the bound stick, and their curve for steering with it
    /// (`input.drive.steer_curve`).
    PlayerSteer,
    /// The player's look invert (`input.look.invert_x`, `input.look.invert_y`).
    PlayerInvert,
    /// Full deflection becomes the player's stick look speed in degrees per second
    /// (`input.pad.look_deg_per_s`).
    PlayerLookSpeed,
}

impl Modifier {
    /// Applies the modifier. `control` is the bound control; 1D values live in `x`.
    pub fn apply(&self, value: Vec2, control: &Control, tuning: &InputTuning, two_d: bool) -> Vec2 {
        match self {
            Modifier::DeadZone(zone) => {
                if two_d {
                    zone.apply_2d(value)
                } else {
                    Vec2::new(zone.apply_1d(value.x), 0.0)
                }
            }
            Modifier::Curve(curve) => {
                if two_d {
                    curve.apply_2d(value)
                } else {
                    Vec2::new(curve.apply(value.x), 0.0)
                }
            }
            Modifier::Scale { x, y } => Vec2::new(value.x * x, value.y * y),
            Modifier::Invert { x, y } => Vec2::new(
                if *x { -value.x } else { value.x },
                if *y { -value.y } else { value.y },
            ),
            Modifier::Swizzle => Vec2::new(value.y, value.x),
            Modifier::PlayerStick => tuning.process(control, value, two_d),
            Modifier::PlayerPedal => Vec2::new(tuning.process_pedal(value.x), 0.0),
            Modifier::PlayerSteer => Vec2::new(tuning.process_steer(control, value.x), 0.0),
            Modifier::PlayerInvert => Vec2::new(
                if tuning.invert_x { -value.x } else { value.x },
                if tuning.invert_y { -value.y } else { value.y },
            ),
            Modifier::PlayerLookSpeed => value * tuning.look_deg_per_s,
        }
    }
}

/// What the dead-zone visualizer draws: where the stick is, what the game gets, and the zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StickPreview {
    pub raw: Vec2,
    pub processed: Vec2,
    pub zone: DeadZone,
}

/// The phase 1 axis curve: a symmetric dead zone and a power exponent.
#[derive(Clone, Copy, Debug)]
pub struct AxisCurve {
    pub deadzone: f32,
    pub exponent: f32,
}

impl AxisCurve {
    pub fn apply(self, raw: f32) -> f32 {
        let sign = if raw < 0.0 { -1.0 } else { 1.0 };
        let mag = raw.abs();
        if mag <= self.deadzone || self.deadzone >= 1.0 {
            return 0.0;
        }
        let scaled = ((mag - self.deadzone) / (1.0 - self.deadzone)).clamp(0.0, 1.0);
        sign * euc_math::det::pow(scaled, self.exponent.max(0.01))
    }
}

pub const LOOK_INVERT_X_KEY: &str = "input.look.invert_x";
pub const LOOK_INVERT_Y_KEY: &str = "input.look.invert_y";
pub const PAD_LOOK_SPEED_KEY: &str = "input.pad.look_deg_per_s";
pub const PAD_DEAD_ZONE_SHAPE_KEY: &str = "input.pad.dead_zone_shape";
pub const PAD_LEFT_INNER_KEY: &str = "input.pad.left_inner";
pub const PAD_LEFT_OUTER_KEY: &str = "input.pad.left_outer";
pub const PAD_RIGHT_INNER_KEY: &str = "input.pad.right_inner";
pub const PAD_RIGHT_OUTER_KEY: &str = "input.pad.right_outer";
pub const PAD_TRIGGER_THRESHOLD_KEY: &str = "input.pad.trigger_threshold";
pub const PAD_CURVE_KEY: &str = "input.pad.curve";
pub const DRIVE_PEDAL_CURVE_KEY: &str = "input.drive.pedal_curve";
pub const DRIVE_STEER_CURVE_KEY: &str = "input.drive.steer_curve";
pub const DRIVE_PEDAL_INNER_KEY: &str = "input.drive.pedal_inner";
pub const HAPTICS_VIBRATION_KEY: &str = "input.haptics.vibration";
pub const BUFFER_SECS_KEY: &str = "input.buffer_secs_default";
pub const BINDINGS_PRESET_KEY: &str = "input.bindings.preset";

/// A player's stick, look and haptics tuning, plus the game's buffer window. Built from the
/// `input.*` settings by key; player settings writes those values into cvars.
#[derive(Clone, Debug, PartialEq)]
pub struct InputTuning {
    pub dead_zone_shape: DeadZoneKind,
    pub left_inner: f32,
    pub left_outer: f32,
    pub right_inner: f32,
    pub right_outer: f32,
    /// How far a trigger travels before it counts as pressed.
    pub trigger_threshold: f32,
    pub curve: ResponseCurve,
    /// Driving (INPUT-10): the exponents of how far a pedal and a stick that steers are moved, and
    /// how far a pedal moves before it does anything.
    pub pedal_curve: f32,
    pub steer_curve: f32,
    pub pedal_inner: f32,
    pub look_deg_per_s: f32,
    pub invert_x: bool,
    pub invert_y: bool,
    /// Rumble strength, 0 to 1. 0 is off, not a small rumble.
    pub vibration: f32,
    /// Seconds a press stays buffered when its action sets no window.
    pub buffer_secs_default: f32,
    /// The binding preset the player picked.
    pub bindings_preset: String,
    /// Hold assists, timing leniency (INPUT-11), control remaps (INPUT-21) and copilot (INPUT-22), from
    /// `input.access.*`.
    pub access: AccessTuning,
}

impl Default for InputTuning {
    /// The defaults in `input.settings.ron`.
    fn default() -> Self {
        Self {
            dead_zone_shape: DeadZoneKind::Radial,
            left_inner: 0.12,
            left_outer: 0.04,
            right_inner: 0.12,
            right_outer: 0.04,
            trigger_threshold: 0.1,
            curve: ResponseCurve::Linear,
            pedal_curve: 1.0,
            steer_curve: 1.5,
            pedal_inner: 0.05,
            look_deg_per_s: 180.0,
            invert_x: false,
            invert_y: false,
            vibration: 1.0,
            buffer_secs_default: 0.15,
            bindings_preset: "default".into(),
            access: AccessTuning::default(),
        }
    }
}

impl InputTuning {
    /// Reads every tuning row by key. Missing or out-of-range values keep the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut t = Self::default();
        let num = |key: &str, min: f64, max: f64| {
            get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= min && *v <= max)
                .map(|v| v as f32)
        };
        let flag = |key: &str| get(key).and_then(|v| v.as_bool());
        if let Some(shape) = get(PAD_DEAD_ZONE_SHAPE_KEY) {
            match shape.as_str() {
                Some("radial") => t.dead_zone_shape = DeadZoneKind::Radial,
                Some("axial") => t.dead_zone_shape = DeadZoneKind::Axial,
                _ => {}
            }
        }
        if let Some(v) = num(PAD_LEFT_INNER_KEY, 0.0, 0.5) {
            t.left_inner = v;
        }
        if let Some(v) = num(PAD_LEFT_OUTER_KEY, 0.0, 0.5) {
            t.left_outer = v;
        }
        if let Some(v) = num(PAD_RIGHT_INNER_KEY, 0.0, 0.5) {
            t.right_inner = v;
        }
        if let Some(v) = num(PAD_RIGHT_OUTER_KEY, 0.0, 0.5) {
            t.right_outer = v;
        }
        if let Some(v) = num(PAD_TRIGGER_THRESHOLD_KEY, 0.0, 0.9) {
            t.trigger_threshold = v;
        }
        if let Some(curve) = get(PAD_CURVE_KEY) {
            match curve.as_str() {
                Some("linear") => t.curve = ResponseCurve::Linear,
                Some("power") => t.curve = ResponseCurve::Power(POWER_CURVE_EXPONENT),
                _ => {}
            }
        }
        if let Some(v) = num(DRIVE_PEDAL_CURVE_KEY, 0.5, 3.0) {
            t.pedal_curve = v;
        }
        if let Some(v) = num(DRIVE_STEER_CURVE_KEY, 0.5, 3.0) {
            t.steer_curve = v;
        }
        if let Some(v) = num(DRIVE_PEDAL_INNER_KEY, 0.0, 0.5) {
            t.pedal_inner = v;
        }
        if let Some(v) = num(PAD_LOOK_SPEED_KEY, 30.0, 720.0) {
            t.look_deg_per_s = v;
        }
        if let Some(v) = flag(LOOK_INVERT_X_KEY) {
            t.invert_x = v;
        }
        if let Some(v) = flag(LOOK_INVERT_Y_KEY) {
            t.invert_y = v;
        }
        if let Some(v) = num(HAPTICS_VIBRATION_KEY, 0.0, 100.0) {
            t.vibration = v / 100.0;
        }
        if let Some(v) = num(BUFFER_SECS_KEY, 0.0, 10.0) {
            t.buffer_secs_default = v;
        }
        if let Some(preset) = get(BINDINGS_PRESET_KEY).and_then(|v| v.as_str().map(String::from)) {
            t.bindings_preset = preset;
        }
        t.access = AccessTuning::from_settings(&get);
        t
    }

    /// Reads the tuning rows from live cvars.
    pub fn from_cvars(cvars: &CVarRegistry) -> Self {
        Self::from_settings(|key| cvars.get::<SettingValue>(key).ok())
    }

    /// The player's dead zone for one stick.
    pub fn stick(&self, side: Side) -> DeadZone {
        let (inner, outer) = match side {
            Side::Left => (self.left_inner, self.left_outer),
            Side::Right => (self.right_inner, self.right_outer),
        };
        DeadZone {
            kind: self.dead_zone_shape,
            inner,
            outer,
        }
    }

    /// The player's dead zone and curve applied to a raw stick, for gameplay and for the
    /// dead-zone visualizer.
    pub fn process_stick(&self, side: Side, raw: Vec2) -> Vec2 {
        self.curve.apply_2d(self.stick(side).apply_2d(raw))
    }

    /// Raw and processed stick positions with the zone that produced them, for the
    /// dead-zone visualizer.
    pub fn preview(&self, side: Side, raw: Vec2) -> StickPreview {
        StickPreview {
            raw,
            processed: self.process_stick(side, raw),
            zone: self.stick(side),
        }
    }

    /// The player's trigger threshold applied to a raw trigger.
    pub fn process_trigger(&self, raw: f32) -> f32 {
        DeadZone {
            kind: DeadZoneKind::Axial,
            inner: self.trigger_threshold,
            outer: 0.0,
        }
        .apply_1d(raw.max(0.0))
    }

    /// How far a pedal is down, 0 to 1, for how far its trigger is.
    pub fn process_pedal(&self, raw: f32) -> f32 {
        let zone = DeadZone {
            kind: DeadZoneKind::Axial,
            inner: self.pedal_inner,
            outer: 0.0,
        };
        ResponseCurve::Power(self.pedal_curve).apply(zone.apply_1d(raw.max(0.0)))
    }

    /// How far a stick steers, -1 to 1: its own dead zones, and the curve for steering.
    fn process_steer(&self, control: &Control, raw: f32) -> f32 {
        let zone = match control.pad_side() {
            Some((side, false)) => self.stick(side),
            _ => DeadZone::NONE,
        };
        ResponseCurve::Power(self.steer_curve).apply(zone.apply_1d(raw))
    }

    pub(crate) fn process(&self, control: &Control, value: Vec2, two_d: bool) -> Vec2 {
        match control.pad_side() {
            Some((_, true)) => Vec2::new(self.process_trigger(value.x), 0.0),
            Some((side, false)) if two_d => self.process_stick(side, value),
            Some((side, false)) => {
                let zone = self.stick(side);
                Vec2::new(self.curve.apply(zone.apply_1d(value.x)), 0.0)
            }
            None => value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn radial_dead_zone_keeps_direction_and_rescales() {
        let zone = DeadZone {
            kind: DeadZoneKind::Radial,
            inner: 0.2,
            outer: 0.1,
        };
        assert_eq!(zone.apply_2d(Vec2::new(0.1, 0.1)), Vec2::ZERO);
        let out = zone.apply_2d(Vec2::new(0.6, 0.0));
        assert!(close(out.x, (0.6 - 0.2) / 0.7) && out.y == 0.0);
        assert!(close(zone.apply_2d(Vec2::new(0.0, 0.95)).y, 1.0));
        // A diagonal keeps its angle.
        let d = zone.apply_2d(Vec2::new(0.4, 0.4));
        assert!(close(d.x, d.y) && d.x > 0.0);
    }

    #[test]
    fn axial_dead_zone_cuts_each_axis_alone() {
        let zone = DeadZone {
            kind: DeadZoneKind::Axial,
            inner: 0.2,
            outer: 0.0,
        };
        // Radial would pass this (length 0.81); axial zeroes the small x.
        let out = zone.apply_2d(Vec2::new(0.15, 0.8));
        assert_eq!(out.x, 0.0);
        assert!(close(out.y, 0.75));
        let radial = DeadZone {
            kind: DeadZoneKind::Radial,
            ..zone
        };
        assert!(radial.apply_2d(Vec2::new(0.15, 0.8)).x > 0.0);
    }

    #[test]
    fn curves_shape_magnitude_and_keep_sign() {
        assert!(close(ResponseCurve::Power(2.0).apply(-0.5), -0.25));
        assert!(close(ResponseCurve::Linear.apply(0.3), 0.3));
        let points = ResponseCurve::Points(vec![(0.0, 0.0), (0.5, 0.2), (1.0, 1.0)]);
        assert!(close(points.apply(0.25), 0.1));
        assert!(close(points.apply(0.75), 0.6));
        let v = ResponseCurve::Power(2.0).apply_2d(Vec2::new(0.0, 0.5));
        assert!(close(v.y, 0.25));
        let legacy = AxisCurve {
            deadzone: 0.2,
            exponent: 1.0,
        };
        assert_eq!(legacy.apply(0.1), 0.0);
    }

    #[test]
    fn tuning_reads_input_rows_by_key() {
        let rows = [
            (PAD_DEAD_ZONE_SHAPE_KEY, SettingValue::Text("axial".into())),
            (PAD_LEFT_INNER_KEY, SettingValue::Float(0.2)),
            (PAD_CURVE_KEY, SettingValue::Text("power".into())),
            (HAPTICS_VIBRATION_KEY, SettingValue::Int(40)),
            (LOOK_INVERT_Y_KEY, SettingValue::Bool(true)),
            (PAD_LOOK_SPEED_KEY, SettingValue::Float(9999.0)),
        ];
        let tuning = InputTuning::from_settings(|key| {
            rows.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
        });
        assert_eq!(tuning.dead_zone_shape, DeadZoneKind::Axial);
        assert!(close(tuning.left_inner, 0.2));
        assert_eq!(tuning.curve, ResponseCurve::Power(POWER_CURVE_EXPONENT));
        assert!(close(tuning.vibration, 0.4));
        assert!(tuning.invert_y && !tuning.invert_x);
        assert_eq!(
            tuning.look_deg_per_s, 180.0,
            "out of range keeps the default"
        );
        assert_eq!(tuning.stick(Side::Left).inner, 0.2);
        assert_eq!(tuning.process_trigger(0.05), 0.0);

        let mut cvars = CVarRegistry::new();
        cvars.set(PAD_RIGHT_OUTER_KEY, "f64", &0.1f64).unwrap();
        assert!(close(InputTuning::from_cvars(&cvars).right_outer, 0.1));
    }

    #[test]
    fn access_rows_read_from_settings() {
        use crate::access::{
            HoldAssist, HOLD_ASSIST_KEY, REPEAT_PRESS_SECS_KEY, TIMING_LENIENCY_KEY,
        };
        let read = |rows: &[(&str, SettingValue)]| {
            InputTuning::from_settings(|key| {
                rows.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
            })
            .access
        };
        let none = read(&[]);
        assert_eq!(none, AccessTuning::default());
        assert_eq!(none.hold_assist, HoldAssist::Off);
        assert!(close(none.repeat_press_secs, 0.5) && close(none.timing_leniency, 1.0));
        let set = read(&[
            (HOLD_ASSIST_KEY, SettingValue::Text("repeated_press".into())),
            (REPEAT_PRESS_SECS_KEY, SettingValue::Float(0.8)),
            (TIMING_LENIENCY_KEY, SettingValue::Float(2.5)),
        ]);
        assert_eq!(set.hold_assist, HoldAssist::RepeatedPress);
        assert!(close(set.repeat_press_secs, 0.8) && close(set.timing_leniency, 2.5));
        let toggle = read(&[(HOLD_ASSIST_KEY, SettingValue::Text("toggle".into()))]);
        assert_eq!(toggle.hold_assist, HoldAssist::Toggle);
        use crate::remap::{Hand, ONE_HANDED_KEY, STICK_SWAP_KEY};
        assert!(!none.stick_swap && none.one_handed.is_none() && !none.copilot);
        assert!(read(&[(crate::access::COPILOT_KEY, SettingValue::Bool(true))]).copilot);
        let swapped = read(&[
            (STICK_SWAP_KEY, SettingValue::Bool(true)),
            (ONE_HANDED_KEY, SettingValue::Text("right".into())),
        ]);
        assert!(swapped.stick_swap);
        assert_eq!(swapped.one_handed, Some(Hand::Right));
        // Out of range or unknown values keep the defaults.
        let bad = read(&[
            (ONE_HANDED_KEY, SettingValue::Text("both".into())),
            (HOLD_ASSIST_KEY, SettingValue::Text("sometimes".into())),
            (REPEAT_PRESS_SECS_KEY, SettingValue::Float(0.1)),
            (TIMING_LENIENCY_KEY, SettingValue::Float(4.0)),
        ]);
        assert_eq!(bad, AccessTuning::default());
    }
}
