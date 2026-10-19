//! The world editor's settings, read by key from `world-editor.settings.ron` values.
//!
//! The studio passes a lookup that answers with the saved value or the declared default;
//! [`WorldEditorSettings::from_lookup`] keeps the default here when a key is missing or holds
//! the wrong kind, so a broken file never breaks the editor.

use euc_reflect::settings::SettingValue;

use crate::viewport::ViewMode;

pub const CAMERA_SPEED_SCALE: &str = "world_editor.camera_speed_scale";
pub const VIEW_MODE: &str = "world_editor.view_mode";
pub const UNITS: &str = "world_editor.units";
pub const PREVIEW_NIGHT: &str = "world_editor.preview.night";
pub const SNAP_GRID_M: &str = "world_editor.snap.grid_m";
pub const SNAP_ANGLE_DEG: &str = "world_editor.snap.angle_deg";
pub const SNAP_SCALE_STEP: &str = "world_editor.snap.scale_step";
pub const SNAP_SURFACE: &str = "world_editor.snap.surface";
pub const SNAP_ALIGN_TO_NORMAL: &str = "world_editor.snap.align_to_normal";
pub const OUTLINER_BUCKET_SIZE: &str = "world_editor.outliner_bucket_size";

/// Every key this crate reads.
pub const KEYS: [&str; 10] = [
    CAMERA_SPEED_SCALE,
    VIEW_MODE,
    UNITS,
    PREVIEW_NIGHT,
    SNAP_GRID_M,
    SNAP_ANGLE_DEG,
    SNAP_SCALE_STEP,
    SNAP_SURFACE,
    SNAP_ALIGN_TO_NORMAL,
    OUTLINER_BUCKET_SIZE,
];

/// How lengths are written (`world_editor.units`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Units {
    /// Millimetres, centimetres, metres or kilometres by size.
    #[default]
    Auto,
    /// Always metres.
    Metres,
}

impl Units {
    /// A length in metres, written for people.
    pub fn format(self, metres: f64) -> String {
        if !metres.is_finite() {
            return "—".into();
        }
        let a = metres.abs();
        match self {
            Units::Metres => format!("{} m", trim(metres, 3)),
            Units::Auto if a >= 1000.0 => format!("{} km", trim(metres / 1000.0, 3)),
            Units::Auto if a >= 1.0 || a == 0.0 => format!("{} m", trim(metres, 2)),
            Units::Auto if a >= 0.01 => format!("{} cm", trim(metres * 100.0, 1)),
            Units::Auto => format!("{} mm", trim(metres * 1000.0, 1)),
        }
    }
}

fn trim(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    };
    if text == "-0" {
        "0".into()
    } else {
        text
    }
}

/// Snapping steps and switches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapSettings {
    /// Metres; 0 is off.
    pub grid_m: f64,
    /// Degrees; 0 is off.
    pub angle_deg: f64,
    /// 0 is off.
    pub scale_step: f64,
    pub surface: bool,
    pub align_to_normal: bool,
}

impl Default for SnapSettings {
    fn default() -> Self {
        Self {
            grid_m: 0.1,
            angle_deg: 15.0,
            scale_step: 0.1,
            surface: false,
            align_to_normal: false,
        }
    }
}

/// The world editor's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldEditorSettings {
    pub camera_speed_scale: f64,
    pub view_mode: ViewMode,
    pub units: Units,
    pub preview_night: bool,
    pub snap: SnapSettings,
    pub outliner_bucket_size: usize,
}

impl Default for WorldEditorSettings {
    fn default() -> Self {
        Self {
            camera_speed_scale: 1.0,
            view_mode: ViewMode::Lit,
            units: Units::Auto,
            preview_night: false,
            snap: SnapSettings::default(),
            outliner_bucket_size: 1000,
        }
    }
}

impl WorldEditorSettings {
    /// Reads every key through `lookup`; a missing or mistyped value keeps its default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let d = Self::default();
        let float = |key: &str, default: f64, lo: f64, hi: f64| {
            lookup(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map_or(default, |v| v.clamp(lo, hi))
        };
        let toggle =
            |key: &str, default: bool| lookup(key).and_then(|v| v.as_bool()).unwrap_or(default);
        let text = |key: &str| lookup(key).and_then(|v| v.as_str().map(str::to_string));
        Self {
            camera_speed_scale: float(CAMERA_SPEED_SCALE, d.camera_speed_scale, 0.1, 10.0),
            view_mode: text(VIEW_MODE)
                .and_then(|v| ViewMode::parse(&v))
                .unwrap_or(d.view_mode),
            units: match text(UNITS).as_deref() {
                Some("m") => Units::Metres,
                _ => Units::Auto,
            },
            preview_night: toggle(PREVIEW_NIGHT, d.preview_night),
            snap: SnapSettings {
                grid_m: float(SNAP_GRID_M, d.snap.grid_m, 0.0, 100.0),
                angle_deg: float(SNAP_ANGLE_DEG, d.snap.angle_deg, 0.0, 90.0),
                scale_step: float(SNAP_SCALE_STEP, d.snap.scale_step, 0.0, 10.0),
                surface: toggle(SNAP_SURFACE, d.snap.surface),
                align_to_normal: toggle(SNAP_ALIGN_TO_NORMAL, d.snap.align_to_normal),
            },
            outliner_bucket_size: float(
                OUTLINER_BUCKET_SIZE,
                d.outliner_bucket_size as f64,
                100.0,
                100_000.0,
            ) as usize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_reads_keys_and_keeps_defaults() {
        let s = WorldEditorSettings::from_lookup(&|key| match key {
            SNAP_GRID_M => Some(SettingValue::Float(0.5)),
            VIEW_MODE => Some(SettingValue::Text("wireframe".into())),
            SNAP_SURFACE => Some(SettingValue::Bool(true)),
            CAMERA_SPEED_SCALE => Some(SettingValue::Text("fast".into())),
            _ => None,
        });
        assert_eq!(s.snap.grid_m, 0.5);
        assert_eq!(s.view_mode, ViewMode::Wireframe);
        assert!(s.snap.surface);
        assert_eq!(s.camera_speed_scale, 1.0);
        assert_eq!(Units::Auto.format(0.0042), "4.2 mm");
        assert_eq!(Units::Auto.format(0.25), "25 cm");
        assert_eq!(Units::Auto.format(12.5), "12.5 m");
        assert_eq!(Units::Auto.format(2500.0), "2.5 km");
        assert_eq!(Units::Metres.format(0.25), "0.25 m");
    }
}
