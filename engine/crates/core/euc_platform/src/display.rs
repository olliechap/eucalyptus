//! Display modes: windowed, borderless and exclusive fullscreen, the monitor, the resolution
//! and the refresh rate, read from the player's `plat.*` display rows by key.
//!
//! Player settings stages a change, the app calls [`DisplaySettings::apply`] on its window, and
//! player settings keeps or reverts the change after its confirm timer.

use euc_reflect::settings::SettingValue;
#[cfg(feature = "window")]
use winit::window::{Fullscreen, Window, WindowAttributes};

#[cfg(feature = "window")]
use crate::{window_attributes, PlatformError, WindowDesc};

/// Windowed, borderless or exclusive fullscreen.
pub const WINDOW_MODE_KEY: &str = "plat.window_mode";
/// The monitor name; empty means the primary monitor.
pub const MONITOR_KEY: &str = "plat.monitor";
/// `WIDTHxHEIGHT` in physical pixels; empty means the monitor's native size.
pub const RESOLUTION_KEY: &str = "plat.resolution";
/// Exclusive fullscreen refresh in Hz; 0 means the highest the monitor offers.
pub const REFRESH_KEY: &str = "plat.refresh_hz";
/// The most pixels per point a 3D page draws its canvas at; 0 means every pixel of the screen.
pub const MAX_PIXEL_RATIO_KEY: &str = "plat.max_pixel_ratio";

/// The pixels per point to draw at on a screen of `ratio` when no more than `cap` are wanted
/// ([`MAX_PIXEL_RATIO_KEY`], PLAT-44). A `cap` that is 0 or less, or not a number, is none.
pub fn capped_pixel_ratio(ratio: f64, cap: f64) -> f64 {
    if cap.is_finite() && cap > 0.0 && ratio > cap {
        cap
    } else {
        ratio
    }
}

/// The size to draw a picture of `size` pixels at when its short side may have at most `most`
/// pixels (`r.post.max_output_height`, POST-40): the same shape, never larger, each side at least
/// one pixel. The short side is the height of a wide screen and the width of an upright one, so
/// 1080 means 1920 by 1080 either way up. A limit of 0 is none.
pub fn capped_output_size(size: [u32; 2], most: u32) -> [u32; 2] {
    let short = size[0].min(size[1]);
    if most == 0 || short <= most {
        return size;
    }
    let scale = f64::from(most) / f64::from(short);
    size.map(|side| ((f64::from(side) * scale).round() as u32).max(1))
}

/// How the game window covers the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowMode {
    Windowed,
    /// A borderless window the size of the monitor, at the desktop mode.
    Borderless,
    /// Exclusive fullscreen at a chosen video mode.
    Exclusive,
}

impl WindowMode {
    /// The value the `plat.window_mode` row stores.
    pub fn name(self) -> &'static str {
        match self {
            WindowMode::Windowed => "windowed",
            WindowMode::Borderless => "borderless",
            WindowMode::Exclusive => "exclusive",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            WindowMode::Windowed,
            WindowMode::Borderless,
            WindowMode::Exclusive,
        ]
        .into_iter()
        .find(|mode| mode.name() == name)
    }
}

/// The display rows as one value.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplaySettings {
    pub mode: WindowMode,
    /// Empty means the primary monitor.
    pub monitor: String,
    /// Physical pixels; `None` means the monitor's native size.
    pub resolution: Option<(u32, u32)>,
    /// 0 means the highest refresh the monitor offers at that size.
    pub refresh_hz: f64,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            mode: WindowMode::Borderless,
            monitor: String::new(),
            resolution: None,
            refresh_hz: 0.0,
        }
    }
}

impl DisplaySettings {
    /// Reads the four display rows by key. Missing or malformed values keep the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut out = Self::default();
        if let Some(mode) = get(WINDOW_MODE_KEY)
            .as_ref()
            .and_then(SettingValue::as_str)
            .and_then(WindowMode::from_name)
        {
            out.mode = mode;
        }
        if let Some(monitor) = get(MONITOR_KEY).as_ref().and_then(SettingValue::as_str) {
            out.monitor = monitor.to_string();
        }
        out.resolution = get(RESOLUTION_KEY)
            .as_ref()
            .and_then(SettingValue::as_str)
            .and_then(parse_resolution);
        if let Some(hz) = get(REFRESH_KEY).as_ref().and_then(SettingValue::as_f64)
            && hz.is_finite()
            && hz >= 0.0
        {
            out.refresh_hz = hz;
        }
        out
    }

    /// The rows these settings write, by key.
    pub fn to_settings(&self) -> Vec<(&'static str, SettingValue)> {
        vec![
            (WINDOW_MODE_KEY, SettingValue::Text(self.mode.name().into())),
            (MONITOR_KEY, SettingValue::Text(self.monitor.clone())),
            (
                RESOLUTION_KEY,
                SettingValue::Text(
                    self.resolution
                        .map(|(w, h)| format!("{w}x{h}"))
                        .unwrap_or_default(),
                ),
            ),
            (REFRESH_KEY, SettingValue::Float(self.refresh_hz)),
        ]
    }

    /// Window attributes for the first window. A windowed start uses the resolution if one is
    /// set; borderless starts on the current monitor. Exclusive mode needs a monitor handle,
    /// so it starts borderless and [`DisplaySettings::apply`] switches once the window exists.
    #[cfg(feature = "window")]
    pub fn window_attributes(&self, desc: &WindowDesc) -> WindowAttributes {
        let mut sized = desc.clone();
        if let (WindowMode::Windowed, Some((w, h))) = (self.mode, self.resolution) {
            sized.width = w;
            sized.height = h;
        }
        let attrs = window_attributes(&sized);
        match self.mode {
            WindowMode::Windowed => attrs,
            WindowMode::Borderless | WindowMode::Exclusive => {
                attrs.with_fullscreen(Some(Fullscreen::Borderless(None)))
            }
        }
    }

    /// Applies these settings to a live window and returns what was applied. Exclusive mode
    /// with no matching video mode falls back to borderless on that monitor.
    #[cfg(feature = "window")]
    pub fn apply(&self, window: &Window) -> Result<DisplaySettings, PlatformError> {
        let monitor = window
            .available_monitors()
            .find(|m| !self.monitor.is_empty() && m.name().as_deref() == Some(&self.monitor))
            .or_else(|| window.current_monitor())
            .or_else(|| window.primary_monitor());
        let mut applied = self.clone();
        match self.mode {
            WindowMode::Windowed => {
                window.set_fullscreen(None);
                if let Some((w, h)) = self.resolution {
                    let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(w, h));
                }
            }
            WindowMode::Borderless => {
                window.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
            }
            WindowMode::Exclusive => {
                let Some(monitor) = monitor else {
                    return Err(PlatformError::Unsupported(
                        "exclusive fullscreen without a monitor",
                    ));
                };
                let handles: Vec<_> = monitor.video_modes().collect();
                let modes: Vec<VideoMode> = handles.iter().map(VideoMode::from_winit).collect();
                let native = (monitor.size().width, monitor.size().height);
                match pick_mode(&modes, self.resolution.unwrap_or(native), self.refresh_hz) {
                    Some(i) => {
                        applied.resolution = Some((modes[i].width, modes[i].height));
                        applied.refresh_hz = f64::from(modes[i].refresh_mhz) / 1000.0;
                        window.set_fullscreen(Some(Fullscreen::Exclusive(handles[i].clone())));
                    }
                    None => {
                        applied.mode = WindowMode::Borderless;
                        window.set_fullscreen(Some(Fullscreen::Borderless(Some(monitor))));
                    }
                }
            }
        }
        Ok(applied)
    }
}

/// Parses `"2560x1440"`. Empty or malformed text is `None`.
pub fn parse_resolution(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(['x', 'X'])?;
    let w: u32 = w.trim().parse().ok()?;
    let h: u32 = h.trim().parse().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

/// One video mode a monitor offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoMode {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    pub bit_depth: u16,
}

#[cfg(feature = "window")]
impl VideoMode {
    fn from_winit(mode: &winit::monitor::VideoModeHandle) -> Self {
        Self {
            width: mode.size().width,
            height: mode.size().height,
            refresh_mhz: mode.refresh_rate_millihertz(),
            bit_depth: mode.bit_depth(),
        }
    }
}

/// A monitor, for the display page's monitor and resolution lists.
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: Option<u32>,
    pub scale_factor: f64,
    pub modes: Vec<VideoMode>,
}

/// The monitors the window's display server reports.
#[cfg(feature = "window")]
pub fn monitors(window: &Window) -> Vec<MonitorInfo> {
    window
        .available_monitors()
        .map(|m| MonitorInfo {
            name: m.name().unwrap_or_default(),
            width: m.size().width,
            height: m.size().height,
            refresh_mhz: m.refresh_rate_millihertz(),
            scale_factor: m.scale_factor(),
            modes: m.video_modes().map(|v| VideoMode::from_winit(&v)).collect(),
        })
        .collect()
}

/// The best video mode at `size`: the deepest colour at the refresh nearest `refresh_hz`, or
/// the highest refresh when `refresh_hz` is 0.
pub fn pick_mode(modes: &[VideoMode], size: (u32, u32), refresh_hz: f64) -> Option<usize> {
    let target_mhz = (refresh_hz * 1000.0).round() as i64;
    modes
        .iter()
        .enumerate()
        .filter(|(_, m)| (m.width, m.height) == size)
        .min_by_key(|(_, m)| {
            let miss = if target_mhz <= 0 {
                -i64::from(m.refresh_mhz)
            } else {
                (i64::from(m.refresh_mhz) - target_mhz).abs()
            };
            (miss, std::cmp::Reverse(m.bit_depth))
        })
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_rows_read_by_key_and_round_trip() {
        let rows = [
            (WINDOW_MODE_KEY, SettingValue::Text("exclusive".into())),
            (MONITOR_KEY, SettingValue::Text("DP-1".into())),
            (RESOLUTION_KEY, SettingValue::Text("2560x1440".into())),
            (REFRESH_KEY, SettingValue::Float(143.9)),
        ];
        let get = |key: &str| rows.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone());
        let display = DisplaySettings::from_settings(get);
        assert_eq!(display.mode, WindowMode::Exclusive);
        assert_eq!(display.monitor, "DP-1");
        assert_eq!(display.resolution, Some((2560, 1440)));
        assert_eq!(display.to_settings(), rows.to_vec());
        assert_eq!(
            DisplaySettings::from_settings(|_| None),
            DisplaySettings::default()
        );
        assert_eq!(parse_resolution("1280 x 720"), Some((1280, 720)));
        assert_eq!(parse_resolution(""), None);
        assert_eq!(parse_resolution("0x720"), None);
    }

    #[test]
    fn mode_pick_prefers_the_nearest_refresh() {
        let mode = |w, h, hz: u32, depth| VideoMode {
            width: w,
            height: h,
            refresh_mhz: hz * 1000,
            bit_depth: depth,
        };
        let modes = [
            mode(1920, 1080, 60, 24),
            mode(1920, 1080, 144, 24),
            mode(1920, 1080, 144, 30),
            mode(2560, 1440, 165, 24),
        ];
        assert_eq!(pick_mode(&modes, (1920, 1080), 0.0), Some(2));
        assert_eq!(pick_mode(&modes, (1920, 1080), 59.94), Some(0));
        assert_eq!(pick_mode(&modes, (800, 600), 0.0), None);
    }

    #[test]
    #[cfg(feature = "window")]
    fn exclusive_starts_borderless() {
        let desc = WindowDesc {
            title: "t".into(),
            width: 800,
            height: 600,
        };
        let windowed = DisplaySettings {
            mode: WindowMode::Windowed,
            resolution: Some((1024, 768)),
            ..DisplaySettings::default()
        };
        assert!(windowed.window_attributes(&desc).fullscreen.is_none());
        let exclusive = DisplaySettings {
            mode: WindowMode::Exclusive,
            ..DisplaySettings::default()
        };
        assert!(matches!(
            exclusive.window_attributes(&desc).fullscreen,
            Some(Fullscreen::Borderless(None))
        ));
    }
}
