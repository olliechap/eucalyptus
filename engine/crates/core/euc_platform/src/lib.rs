//! `euc_platform`: window description and display modes, keyboard, mouse and gamepad input,
//! rumble, a monotonic clock, save storage, portable non-blocking UDP sockets, and dynamic
//! libraries.
//!
//! The `window` feature (winit) and the `gamepads` feature (gilrs) are on by default and are
//! the only external presentation dependencies here. Servers and sim crates depend on this
//! crate with `default-features = false`: every type stays, and only the functions that touch
//! a window or the OS gamepad backend go away.
//!
//! Event loops live in the apps because winit 0.30 creates windows inside the application
//! handler. Apps describe their window with [`WindowDesc`] and build it with
//! [`window_attributes`], or with [`DisplaySettings::window_attributes`] to honour the player's
//! display rows.
//!
//! Raw input goes through [`RawInput`]: apps push keyboard and mouse events from their window
//! (see [`raw_from_window_event`]), gamepads arrive from the native backend (gilrs, wrapped here
//! and nowhere else) or from injected events in headless runs, and every event carries a
//! timestamp on the [`now_ns`] timeline.

mod crash;
mod display;
#[cfg(feature = "gamepads")]
mod gamepad;
// Without the `gamepads` feature the native backend never starts, so servers link no gilrs.
#[cfg(not(feature = "gamepads"))]
#[path = "gamepad_off.rs"]
mod gamepad;
mod input;
mod keys;
mod net;
mod storage;
mod watchdog;
#[cfg(feature = "window")]
mod winit_input;

use std::path::Path;
use std::time::Instant;

pub use crash::CrashHook;
#[cfg(feature = "window")]
pub use display::monitors;
pub use display::{
    parse_resolution, pick_mode, DisplaySettings, MonitorInfo, VideoMode, WindowMode, MONITOR_KEY,
    REFRESH_KEY, RESOLUTION_KEY, WINDOW_MODE_KEY,
};
pub use input::{
    now_ns, DeviceDesc, DeviceEvent, DeviceId, DeviceInfo, DeviceKind, GamepadBackend,
    HapticsCommand, PadAxis, PadButton, RawInput, RawInputDesc, RawInputEvent, RawInputKind,
    RingStats, Side, INPUT_RING_KEY,
};
pub use keys::KeyCode;
pub use net::{open_udp, PlatformUdp, UdpOptions};
pub use storage::{known_dir, read_file, write_atomic, KnownDir};
pub use watchdog::{mark_zone, Watchdog, WatchdogClock};
#[cfg(feature = "window")]
pub use winit_input::{raw_from_device_event, raw_from_window_event};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDesc {
    pub title: String,
    pub width: u32,
    pub height: u32,
}

/// winit attributes for a window. Sizes are logical pixels.
#[cfg(feature = "window")]
pub fn window_attributes(desc: &WindowDesc) -> winit::window::WindowAttributes {
    winit::window::Window::default_attributes()
        .with_title(desc.title.clone())
        .with_inner_size(winit::dpi::LogicalSize::new(desc.width, desc.height))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl MouseButton {
    pub const ALL: [MouseButton; 5] = [
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Middle,
        MouseButton::Back,
        MouseButton::Forward,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MouseButton::Left => "Left",
            MouseButton::Right => "Right",
            MouseButton::Middle => "Middle",
            MouseButton::Back => "Back",
            MouseButton::Forward => "Forward",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.name() == name)
    }
}

/// The phase 1 gamepad button name. [`PadButton`] is the full set.
pub type GamepadButton = PadButton;
/// The phase 1 gamepad axis name. [`PadAxis`] is the full set.
pub type GamepadAxis = PadAxis;

/// A device event without a timestamp or device, as phase 1 apps report them.
/// [`InputEvent::to_raw`] turns one into a [`RawInputKind`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    KeyDown {
        key: KeyCode,
        mods: Modifiers,
    },
    KeyUp {
        key: KeyCode,
    },
    Pointer {
        x: i32,
        y: i32,
    },
    MouseDown {
        button: MouseButton,
    },
    MouseUp {
        button: MouseButton,
    },
    GamepadDown {
        button: GamepadButton,
    },
    GamepadUp {
        button: GamepadButton,
    },
    /// Axis in thousandths, from -1000 to 1000. Kept as an integer so events stay comparable.
    GamepadAxis {
        axis: GamepadAxis,
        thousandths: i16,
    },
}

impl InputEvent {
    /// The same event as a raw input kind.
    pub fn to_raw(&self) -> RawInputKind {
        match *self {
            InputEvent::KeyDown { key, .. } => RawInputKind::Key {
                key,
                pressed: true,
                repeat: false,
            },
            InputEvent::KeyUp { key } => RawInputKind::Key {
                key,
                pressed: false,
                repeat: false,
            },
            InputEvent::Pointer { x, y } => RawInputKind::MousePosition {
                x: x as f32,
                y: y as f32,
            },
            InputEvent::MouseDown { button } => RawInputKind::MouseButton {
                button,
                pressed: true,
            },
            InputEvent::MouseUp { button } => RawInputKind::MouseButton {
                button,
                pressed: false,
            },
            InputEvent::GamepadDown { button } => RawInputKind::PadButton {
                button,
                pressed: true,
            },
            InputEvent::GamepadUp { button } => RawInputKind::PadButton {
                button,
                pressed: false,
            },
            InputEvent::GamepadAxis { axis, thousandths } => RawInputKind::PadAxis {
                axis,
                value: f32::from(thousandths.clamp(-1000, 1000)) / 1000.0,
            },
        }
    }

    /// The device a phase 1 event comes from: the keyboard, the mouse, or the first pad.
    pub fn device(&self) -> DeviceId {
        match self {
            InputEvent::KeyDown { .. } | InputEvent::KeyUp { .. } => DeviceId::KEYBOARD,
            InputEvent::Pointer { .. }
            | InputEvent::MouseDown { .. }
            | InputEvent::MouseUp { .. } => DeviceId::MOUSE,
            InputEvent::GamepadDown { .. }
            | InputEvent::GamepadUp { .. }
            | InputEvent::GamepadAxis { .. } => DeviceId::FIRST_PAD,
        }
    }
}

pub struct Timer {
    start: Instant,
}

impl Timer {
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
        }
    }

    pub fn elapsed_secs(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("dynamic library: {0}")]
    Load(String),
    #[error("platform feature unsupported on this backend: {0}")]
    Unsupported(&'static str),
    #[error("device {0:?} is not connected")]
    DeviceGone(DeviceId),
    #[error("gamepad backend: {0}")]
    Gamepad(String),
    #[error("io error on {path}: {message}")]
    Io { path: String, message: String },
}

impl PlatformError {
    pub(crate) fn io(path: &Path, err: impl std::fmt::Display) -> Self {
        PlatformError::Io {
            path: path.display().to_string(),
            message: err.to_string(),
        }
    }
}

pub struct DynLib {
    lib: libloading::Library,
}

impl DynLib {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, PlatformError> {
        // SAFETY: the caller names the library path. A missing or invalid file returns an error
        // from the loader. Symbol use stays inside this type.
        let lib = unsafe { libloading::Library::new(path.as_ref()) }
            .map_err(|err| PlatformError::Load(err.to_string()))?;
        Ok(Self { lib })
    }

    pub fn contains(&self, name: &[u8]) -> bool {
        // SAFETY: we only test for the symbol's presence and immediately drop the symbol.
        unsafe { self.lib.get::<*mut ()>(name).is_ok() }
    }

    /// Calls a nullary `extern "C"` symbol that returns `u32`.
    pub fn symbol_u32(&self, name: &[u8]) -> Result<u32, PlatformError> {
        // SAFETY: the symbol is invoked as the declared C ABI and the result is copied out.
        // The library stays loaded for the lifetime of `self`.
        unsafe {
            let symbol: libloading::Symbol<unsafe extern "C" fn() -> u32> = self
                .lib
                .get(name)
                .map_err(|err| PlatformError::Load(err.to_string()))?;
            Ok(symbol())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "window")]
    fn window_attributes_carry_the_title() {
        let desc = WindowDesc {
            title: "Eucalyptus".into(),
            width: 1280,
            height: 800,
        };
        assert_eq!(window_attributes(&desc).title, "Eucalyptus");
    }

    #[test]
    fn key_names_parse() {
        assert_eq!(KeyCode::from_name("b"), KeyCode::B);
        assert_eq!(KeyCode::from_name("F13"), KeyCode::Unknown);
    }

    #[test]
    fn mouse_and_gamepad_events_round_trip() {
        let mouse = InputEvent::MouseDown {
            button: MouseButton::Left,
        };
        let pad = InputEvent::GamepadAxis {
            axis: GamepadAxis::LeftX,
            thousandths: -250,
        };
        assert_eq!(
            mouse,
            InputEvent::MouseDown {
                button: MouseButton::Left
            }
        );
        assert_ne!(
            mouse,
            InputEvent::MouseUp {
                button: MouseButton::Left
            }
        );
        assert_eq!(
            pad,
            InputEvent::GamepadAxis {
                axis: GamepadAxis::LeftX,
                thousandths: -250
            }
        );
        assert!(matches!(
            InputEvent::GamepadDown {
                button: GamepadButton::South
            },
            InputEvent::GamepadDown { .. }
        ));
    }

    #[test]
    fn phase_one_events_become_raw_kinds() {
        let pad = InputEvent::GamepadAxis {
            axis: PadAxis::LeftX,
            thousandths: -250,
        };
        assert_eq!(
            pad.to_raw(),
            RawInputKind::PadAxis {
                axis: PadAxis::LeftX,
                value: -0.25
            }
        );
        assert_eq!(pad.device(), DeviceId::FIRST_PAD);
        let key = InputEvent::KeyUp {
            key: KeyCode::Space,
        };
        assert_eq!(key.device(), DeviceId::KEYBOARD);
        assert_eq!(
            key.to_raw(),
            RawInputKind::Key {
                key: KeyCode::Space,
                pressed: false,
                repeat: false
            }
        );
        assert_eq!(MouseButton::from_name("Middle"), Some(MouseButton::Middle));
    }

    #[test]
    fn timer_moves_forward() {
        let timer = Timer::start();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(timer.elapsed_secs() >= 0.004);
    }

    #[test]
    fn missing_library_errors() {
        match DynLib::open("/no/such/meridian/lib.so") {
            Err(err) => assert!(err.to_string().contains("dynamic library")),
            Ok(_) => panic!("missing library should not open"),
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn libm_exposes_cos() {
        let lib = DynLib::open("libm.so.6").expect("libm");
        assert!(lib.contains(b"cos"));
        assert!(!lib.contains(b"not_a_real_eucalyptus_symbol"));
    }
}
