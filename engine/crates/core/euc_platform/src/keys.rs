//! Physical keys, named by their position on a US layout.

macro_rules! key_codes {
    ($($key:ident => $name:literal),+ $(,)?) => {
        /// A physical key. Names follow the US layout position, so `W` is the key above `S`
        /// on every layout.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum KeyCode {
            $($key,)+
            Unknown,
        }

        impl KeyCode {
            /// Every key except [`KeyCode::Unknown`].
            pub const ALL: &'static [KeyCode] = &[$(KeyCode::$key),+];

            /// The key's stable name, as binding files store it.
            pub fn name(self) -> &'static str {
                match self {
                    $(KeyCode::$key => $name,)+
                    KeyCode::Unknown => "Unknown",
                }
            }

            /// The key with this name. Single letters match in either case.
            pub fn from_name(name: &str) -> Self {
                if name.len() == 1 {
                    let upper = name.to_ascii_uppercase();
                    $(if upper == $name { return KeyCode::$key; })+
                }
                match name {
                    $($name => KeyCode::$key,)+
                    _ => KeyCode::Unknown,
                }
            }
        }
    };
}

key_codes! {
    A => "A", B => "B", C => "C", D => "D", E => "E", F => "F", G => "G", H => "H", I => "I",
    J => "J", K => "K", L => "L", M => "M", N => "N", O => "O", P => "P", Q => "Q", R => "R",
    S => "S", T => "T", U => "U", V => "V", W => "W", X => "X", Y => "Y", Z => "Z",
    Digit0 => "0", Digit1 => "1", Digit2 => "2", Digit3 => "3", Digit4 => "4",
    Digit5 => "5", Digit6 => "6", Digit7 => "7", Digit8 => "8", Digit9 => "9",
    Escape => "Escape", Space => "Space", Tab => "Tab", Enter => "Enter",
    Backspace => "Backspace", Delete => "Delete", Insert => "Insert",
    Home => "Home", End => "End", PageUp => "PageUp", PageDown => "PageDown",
    Up => "Up", Down => "Down", Left => "Left", Right => "Right",
    ShiftLeft => "ShiftLeft", ShiftRight => "ShiftRight",
    ControlLeft => "ControlLeft", ControlRight => "ControlRight",
    AltLeft => "AltLeft", AltRight => "AltRight",
    CapsLock => "CapsLock",
    Minus => "Minus", Equal => "Equal", Comma => "Comma", Period => "Period",
    Slash => "Slash", Backslash => "Backslash", Semicolon => "Semicolon", Quote => "Quote",
    BracketLeft => "BracketLeft", BracketRight => "BracketRight", Backquote => "Backquote",
    F1 => "F1", F2 => "F2", F3 => "F3", F4 => "F4", F5 => "F5", F6 => "F6",
    F7 => "F7", F8 => "F8", F9 => "F9", F10 => "F10", F11 => "F11", F12 => "F12",
}

#[cfg(feature = "window")]
impl KeyCode {
    /// The engine key for a winit physical key.
    pub fn from_winit(code: winit::keyboard::KeyCode) -> Self {
        use winit::keyboard::KeyCode as W;
        match code {
            W::KeyA => KeyCode::A,
            W::KeyB => KeyCode::B,
            W::KeyC => KeyCode::C,
            W::KeyD => KeyCode::D,
            W::KeyE => KeyCode::E,
            W::KeyF => KeyCode::F,
            W::KeyG => KeyCode::G,
            W::KeyH => KeyCode::H,
            W::KeyI => KeyCode::I,
            W::KeyJ => KeyCode::J,
            W::KeyK => KeyCode::K,
            W::KeyL => KeyCode::L,
            W::KeyM => KeyCode::M,
            W::KeyN => KeyCode::N,
            W::KeyO => KeyCode::O,
            W::KeyP => KeyCode::P,
            W::KeyQ => KeyCode::Q,
            W::KeyR => KeyCode::R,
            W::KeyS => KeyCode::S,
            W::KeyT => KeyCode::T,
            W::KeyU => KeyCode::U,
            W::KeyV => KeyCode::V,
            W::KeyW => KeyCode::W,
            W::KeyX => KeyCode::X,
            W::KeyY => KeyCode::Y,
            W::KeyZ => KeyCode::Z,
            W::Digit0 => KeyCode::Digit0,
            W::Digit1 => KeyCode::Digit1,
            W::Digit2 => KeyCode::Digit2,
            W::Digit3 => KeyCode::Digit3,
            W::Digit4 => KeyCode::Digit4,
            W::Digit5 => KeyCode::Digit5,
            W::Digit6 => KeyCode::Digit6,
            W::Digit7 => KeyCode::Digit7,
            W::Digit8 => KeyCode::Digit8,
            W::Digit9 => KeyCode::Digit9,
            W::Escape => KeyCode::Escape,
            W::Space => KeyCode::Space,
            W::Tab => KeyCode::Tab,
            W::Enter | W::NumpadEnter => KeyCode::Enter,
            W::Backspace => KeyCode::Backspace,
            W::Delete => KeyCode::Delete,
            W::Insert => KeyCode::Insert,
            W::Home => KeyCode::Home,
            W::End => KeyCode::End,
            W::PageUp => KeyCode::PageUp,
            W::PageDown => KeyCode::PageDown,
            W::ArrowUp => KeyCode::Up,
            W::ArrowDown => KeyCode::Down,
            W::ArrowLeft => KeyCode::Left,
            W::ArrowRight => KeyCode::Right,
            W::ShiftLeft => KeyCode::ShiftLeft,
            W::ShiftRight => KeyCode::ShiftRight,
            W::ControlLeft => KeyCode::ControlLeft,
            W::ControlRight => KeyCode::ControlRight,
            W::AltLeft => KeyCode::AltLeft,
            W::AltRight => KeyCode::AltRight,
            W::CapsLock => KeyCode::CapsLock,
            W::Minus => KeyCode::Minus,
            W::Equal => KeyCode::Equal,
            W::Comma => KeyCode::Comma,
            W::Period => KeyCode::Period,
            W::Slash => KeyCode::Slash,
            W::Backslash => KeyCode::Backslash,
            W::Semicolon => KeyCode::Semicolon,
            W::Quote => KeyCode::Quote,
            W::BracketLeft => KeyCode::BracketLeft,
            W::BracketRight => KeyCode::BracketRight,
            W::Backquote => KeyCode::Backquote,
            W::F1 => KeyCode::F1,
            W::F2 => KeyCode::F2,
            W::F3 => KeyCode::F3,
            W::F4 => KeyCode::F4,
            W::F5 => KeyCode::F5,
            W::F6 => KeyCode::F6,
            W::F7 => KeyCode::F7,
            W::F8 => KeyCode::F8,
            W::F9 => KeyCode::F9,
            W::F10 => KeyCode::F10,
            W::F11 => KeyCode::F11,
            W::F12 => KeyCode::F12,
            _ => KeyCode::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_for_every_key() {
        for key in KeyCode::ALL {
            assert_eq!(KeyCode::from_name(key.name()), *key, "{}", key.name());
        }
        assert_eq!(KeyCode::from_name("w"), KeyCode::W);
        assert_eq!(KeyCode::from_name("Enter"), KeyCode::Enter);
        assert_eq!(KeyCode::from_name("NoSuchKey"), KeyCode::Unknown);
    }

    #[test]
    #[cfg(feature = "window")]
    fn winit_keys_map_to_engine_keys() {
        assert_eq!(
            KeyCode::from_winit(winit::keyboard::KeyCode::ArrowLeft),
            KeyCode::Left
        );
    }
}
