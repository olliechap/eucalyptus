//! Milestone 1 slice of `mer_platform`: window description, keyboard names, a timer, and dynamic libraries.
//!
//! Event loops live in the apps because winit 0.30 creates windows inside the application
//! handler. Apps describe their window with [`WindowDesc`] and build it with
//! [`window_attributes`].

use std::path::Path;
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDesc {
    pub title: String,
    pub width: u32,
    pub height: u32,
}

/// winit attributes for a window. Sizes are logical pixels.
pub fn window_attributes(desc: &WindowDesc) -> winit::window::WindowAttributes {
    winit::window::Window::default_attributes()
        .with_title(desc.title.clone())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_attributes_carry_the_title() {
        let desc = WindowDesc {
            title: "Eucalyptus".into(),
            width: 1280,
            height: 800,
        };
        assert_eq!(window_attributes(&desc).title, "Eucalyptus");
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
        assert!(!lib.contains(b"not_a_real_meridian_symbol"));
    }
}
