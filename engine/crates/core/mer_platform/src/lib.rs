//! Milestone 1 slice of `mer_platform`: window description, keyboard names, a timer, and dynamic libraries.
//!
//! The studio event loop lives in `mer_editor` because winit 0.30 creates the window inside
//! the application handler. The size and title still come from [`studio_window`].

use std::path::Path;
use std::time::Instant;

use mer_memory::MemTag;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDesc {
    pub title: String,
    pub width: u32,
    pub height: u32,
}

pub fn studio_window() -> WindowDesc {
    WindowDesc {
        title: "Eucalyptus".to_string(),
        width: 1280,
        height: 800,
    }
}

/// winit attributes for [`studio_window`]. This is the only place the editor should build them.
pub fn studio_window_attributes() -> winit::window::WindowAttributes {
    let desc = studio_window();
    winit::window::Window::default_attributes()
        .with_title(desc.title)
        .with_inner_size(winit::dpi::LogicalSize::new(desc.width, desc.height))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    W,
    A,
    S,
    D,
    Escape,
    Space,
    B,
    Tab,
    Enter,
    Backslash,
    Unknown,
}

impl KeyCode {
    pub fn from_name(name: &str) -> Self {
        match name {
            "W" | "w" => Self::W,
            "A" | "a" => Self::A,
            "S" | "s" => Self::S,
            "D" | "d" => Self::D,
            "Escape" => Self::Escape,
            "Space" => Self::Space,
            "B" | "b" => Self::B,
            "Tab" => Self::Tab,
            "Enter" => Self::Enter,
            "Backslash" => Self::Backslash,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GamepadButton {
    South,
    East,
    West,
    North,
    Start,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GamepadAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
}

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

pub fn is_sidebar_toggle(event: &InputEvent) -> bool {
    matches!(
        event,
        InputEvent::KeyDown {
            key: KeyCode::B,
            mods: Modifiers { ctrl: true, .. }
        }
    )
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

#[derive(Debug)]
pub enum PlatformError {
    Load(String),
}

impl std::fmt::Display for PlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(msg) => write!(f, "dynamic library: {msg}"),
        }
    }
}

impl std::error::Error for PlatformError {}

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

pub fn platform_tag() -> MemTag {
    MemTag::Platform
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_window_is_a_desktop_size() {
        let window = studio_window();
        assert_eq!(window.title, "Eucalyptus");
        assert!(window.width >= 960);
        assert!(window.height >= 600);
        let attrs = studio_window_attributes();
        assert_eq!(attrs.title, "Eucalyptus");
    }

    #[test]
    fn sidebar_toggle_is_ctrl_b() {
        let event = InputEvent::KeyDown {
            key: KeyCode::from_name("B"),
            mods: Modifiers {
                ctrl: true,
                shift: false,
                alt: false,
            },
        };
        assert!(is_sidebar_toggle(&event));
        assert!(!is_sidebar_toggle(&InputEvent::KeyUp { key: KeyCode::B }));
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
    fn libm_exposes_cos() {
        let lib = DynLib::open("libm.so.6").expect("libm");
        assert!(lib.contains(b"cos"));
        assert!(!lib.contains(b"not_a_real_meridian_symbol"));
    }
}
