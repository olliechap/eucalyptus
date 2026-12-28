//! Raw input: devices, timestamped events, and haptics output.
//!
//! [`RawInput`] keeps a bounded event ring. Apps push keyboard and mouse events from their
//! window, the gamepad backend's events move in when [`RawInput::pump`] runs, and tests or
//! agents [`inject`](RawInput::inject) events and simulate hot-plug. On overflow, motion
//! coalesces, then pad motion samples go, and button events are kept (PLAT-D9).
//!
//! Gamepads come from SDL3 on their own thread, `euc-pad-input` (PLAT-10), or on macOS from
//! gilrs, polled in `pump`, until SDL runs there (PLAT-13). In a browser they come from the
//! page's Gamepad API, polled in `pump` too (PLAT-25). Only one backend runs at a time.

use crate::time::Instant;
use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;

use euc_reflect::settings::SettingValue;

#[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
use crate::gamepad::GilrsPads;
use crate::pad_map::{PadLink, PadMsg};
use crate::raw_mouse::{MouseBackend, RawMouseThread};
use crate::{KeyCode, MouseButton, PlatformError};

/// The setting that sizes the event ring.
pub const INPUT_RING_KEY: &str = "plat.input_ring";

/// The setting that turns the raw input thread on (PLAT-05).
pub const MOUSE_RAW_KEY: &str = "plat.mouse_raw";

/// Nanoseconds on the engine's one monotonic timeline. Input timestamps use it.
pub fn now_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    u64::try_from(epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// A device, stable for the session. A pad that reconnects gets its old id back.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct DeviceId(pub u32);

impl DeviceId {
    /// The system keyboard. Keyboards are merged into one device.
    pub const KEYBOARD: DeviceId = DeviceId(0);
    /// The system mouse. Mice are merged into one device.
    pub const MOUSE: DeviceId = DeviceId(1);
    /// The first gamepad id handed out. Phase 1 events from "the pad" use it.
    pub const FIRST_PAD: DeviceId = DeviceId(2);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Keyboard,
    Mouse,
    Gamepad,
}

/// Who made a pad, for the letters and pictures its buttons carry (PLAT-45). [`PadButton`] names
/// a button by place, and `South` is A on one pad, Cross on another and B on a third.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PadMake {
    /// Not known, or not a pad.
    #[default]
    Generic,
    /// Xbox 360, One and Series pads, and the many that present themselves as one.
    Xbox,
    /// DualShock and DualSense.
    PlayStation,
    /// Switch Pro and Joy-Con: A is to the east and B to the south.
    Nintendo,
    /// Steam Deck and Steam Controller, lettered as an Xbox pad is.
    Steam,
}

impl PadMake {
    /// The make a USB vendor id tells. Other makers' pads are [`PadMake::Generic`].
    pub fn from_vendor(vendor: u16) -> Self {
        match vendor {
            0x045E => Self::Xbox,
            0x054C => Self::PlayStation,
            0x057E => Self::Nintendo,
            0x28DE => Self::Steam,
            _ => Self::Generic,
        }
    }

    /// The make a device's name tells: SDL's and the OS's names, and a browser's pad ids, which
    /// carry the vendor (`Wireless Controller (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)`,
    /// `054c-0ce6-Wireless Controller`).
    pub fn from_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let hex = |s: &str| u16::from_str_radix(s.get(..4)?, 16).ok();
        let vendor = match name.split_once("vendor: ") {
            Some((_, rest)) => hex(rest),
            // `vvvv-pppp-name`.
            None => (name.as_bytes().get(4) == Some(&b'-')
                && name.as_bytes().get(9) == Some(&b'-'))
            .then(|| hex(&name))
            .flatten(),
        };
        let told = vendor.map(Self::from_vendor).unwrap_or_default();
        if told != Self::Generic {
            return told;
        }
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        if has(&["xbox", "x-box", "xinput"]) {
            Self::Xbox
        } else if has(&["dualsense", "dualshock", "playstation", "ps3", "ps4", "ps5"]) {
            Self::PlayStation
        } else if has(&["nintendo", "switch", "joy-con"]) {
            Self::Nintendo
        } else if has(&["steam deck", "steam controller"]) {
            Self::Steam
        } else {
            Self::Generic
        }
    }
}

/// What a backend or a test knows about a device when it connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceDesc {
    pub name: String,
    pub kind: DeviceKind,
    /// Stable identity used to give a reconnecting device its old id (a gilrs UUID, a path).
    pub serial: String,
    /// True when the OS or Steam Input already presents a remapped virtual pad. Callers
    /// sample this device only, not the hardware underneath it.
    pub virtual_device: bool,
    pub rumble: bool,
    /// The pad reports [`RawInputKind::PadMotion`].
    pub motion: bool,
    /// A handheld's built-in controls (Steam Deck), for `input.gyro.mode` automatic.
    pub handheld: bool,
    /// Who made the pad, for its button letters and pictures.
    pub make: PadMake,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub virtual_device: bool,
    pub rumble: bool,
    /// The pad reports [`RawInputKind::PadMotion`].
    pub motion: bool,
    /// A handheld's built-in controls (Steam Deck), for `input.gyro.mode` automatic.
    pub handheld: bool,
    /// Who made the pad, for its button letters and pictures.
    pub make: PadMake,
}

/// Hot-plug notifications, drained with [`RawInput::drain_device_events`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceEvent {
    Added(DeviceInfo),
    Removed(DeviceId),
}

/// Gamepad buttons, named by position (`South` is A on Xbox, Cross on PlayStation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    Start,
    Select,
    Guide,
    LeftShoulder,
    RightShoulder,
    LeftStick,
    RightStick,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
}

impl PadButton {
    pub const ALL: [PadButton; 15] = [
        PadButton::South,
        PadButton::East,
        PadButton::West,
        PadButton::North,
        PadButton::Start,
        PadButton::Select,
        PadButton::Guide,
        PadButton::LeftShoulder,
        PadButton::RightShoulder,
        PadButton::LeftStick,
        PadButton::RightStick,
        PadButton::DPadUp,
        PadButton::DPadDown,
        PadButton::DPadLeft,
        PadButton::DPadRight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PadButton::South => "South",
            PadButton::East => "East",
            PadButton::West => "West",
            PadButton::North => "North",
            PadButton::Start => "Start",
            PadButton::Select => "Select",
            PadButton::Guide => "Guide",
            PadButton::LeftShoulder => "LeftShoulder",
            PadButton::RightShoulder => "RightShoulder",
            PadButton::LeftStick => "LeftStick",
            PadButton::RightStick => "RightStick",
            PadButton::DPadUp => "DPadUp",
            PadButton::DPadDown => "DPadDown",
            PadButton::DPadLeft => "DPadLeft",
            PadButton::DPadRight => "DPadRight",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.name() == name)
    }
}

/// Gamepad axes. Sticks run -1 to 1 with up and right positive; triggers run 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PadAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    LeftTrigger,
    RightTrigger,
}

impl PadAxis {
    pub const ALL: [PadAxis; 6] = [
        PadAxis::LeftX,
        PadAxis::LeftY,
        PadAxis::RightX,
        PadAxis::RightY,
        PadAxis::LeftTrigger,
        PadAxis::RightTrigger,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PadAxis::LeftX => "LeftX",
            PadAxis::LeftY => "LeftY",
            PadAxis::RightX => "RightX",
            PadAxis::RightY => "RightY",
            PadAxis::LeftTrigger => "LeftTrigger",
            PadAxis::RightTrigger => "RightTrigger",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|axis| axis.name() == name)
    }

    /// True for the two triggers, which rest at 0 rather than in the middle.
    pub fn is_trigger(self) -> bool {
        matches!(self, PadAxis::LeftTrigger | PadAxis::RightTrigger)
    }
}

/// Where a finger is in its touch: down, moving, lifted, or taken away by the system (a
/// gesture the OS claimed, the window losing focus).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TouchPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

impl TouchPhase {
    /// Ended or cancelled: the finger no longer touches.
    pub fn is_up(self) -> bool {
        matches!(self, TouchPhase::Ended | TouchPhase::Cancelled)
    }
}

/// What moved the cursor last: a mouse, or the first finger on a touch screen (PLAT-37).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerKind {
    #[default]
    Mouse,
    Touch,
}

/// Left or right: a stick, a trigger, a motor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RawInputKind {
    Key {
        key: KeyCode,
        pressed: bool,
        repeat: bool,
    },
    /// Raw counts, no OS acceleration.
    MouseMove {
        dx: f32,
        dy: f32,
    },
    /// The cursor position in physical window pixels (winit's `CursorMoved`, not scaled by
    /// the window's scale factor), from the top left, for UI hit testing and
    /// `Client::cursor_canvas`.
    MousePosition {
        x: f32,
        y: f32,
    },
    MouseButton {
        button: MouseButton,
        pressed: bool,
    },
    MouseWheel {
        dx: f32,
        dy: f32,
    },
    PadButton {
        button: PadButton,
        pressed: bool,
    },
    /// Raw, no dead zone applied.
    PadAxis {
        axis: PadAxis,
        value: f32,
    },
    /// One motion-sensor sample from a pad: angular velocity in radians per second and
    /// acceleration (specific force, so about 9.81 up at rest) in metres per second squared, on
    /// the pad's axes: +X right, +Y up out of its face, +Z towards the player (SDL3's
    /// convention). Rotation is right-handed: positive is counter-clockwise looking down the
    /// axis from its positive end. `t_ns` is the sample's own time, strictly increasing per
    /// device, so a report carrying several samples stamps each one. Uncalibrated:
    /// `euc_input`'s gyro removes the bias. Never coalesced, since rates do not add; on
    /// overflow the oldest sample goes before any press (PLAT-D9). The SDL backend reports it
    /// for pads with motion sensors (PLAT-10); gilrs has none.
    PadMotion {
        gyro: [f32; 3],
        accel: [f32; 3],
    },
    /// A typed character, after the keyboard layout and dead keys.
    Char(char),
    /// The IME's composition changed; its text (empty when cleared) is
    /// [`RawInput::ime_text`]`(id)`.
    ImePreedit {
        id: u32,
    },
    /// The IME committed text: [`RawInput::ime_text`]`(id)`.
    ImeCommit {
        id: u32,
    },
    /// One finger on a touch screen, in physical window pixels like
    /// [`RawInputKind::MousePosition`]. `id` stays the same from `Started` to `Ended` or
    /// `Cancelled`; the system may reuse it for a later touch. Touches come on
    /// [`DeviceId::MOUSE`], the pointer device, with every finger reported (PLAT-37).
    ///
    /// `primary` marks the finger that drives the pointer: [`RawInput::push`] sets it (a
    /// producer passes `false`) on the first finger down while no other is, and pushes that
    /// finger's moves as [`RawInputKind::MousePosition`] and its touch as a left button press
    /// and release beside it: before them when it starts and moves, after them when it lifts.
    /// Other fingers are not the pointer until the primary one lifts and a new touch starts.
    Touch {
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
        primary: bool,
    },
}

impl RawInputKind {
    /// Motion may coalesce on overflow; presses and releases may not.
    pub fn is_motion(&self) -> bool {
        matches!(
            self,
            RawInputKind::MouseMove { .. }
                | RawInputKind::MousePosition { .. }
                | RawInputKind::MouseWheel { .. }
                | RawInputKind::PadAxis { .. }
        )
    }
}

/// IME strings kept for [`RawInputKind::ImePreedit`] and [`RawInputKind::ImeCommit`] events.
/// Older strings are forgotten; drain events before this many more arrive.
pub const IME_TEXT_RING: usize = 256;

/// One IME string in the side ring.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ImeText {
    id: u32,
    text: String,
    /// The preedit cursor as a byte range in `text`.
    cursor: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawInputEvent {
    pub device: DeviceId,
    /// On the [`now_ns`] timeline.
    pub t_ns: u64,
    pub kind: RawInputKind,
}

/// A haptics request for one device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HapticsCommand {
    /// Dual-motor rumble. Strengths are 0 to 1; the low motor is the heavy one.
    Rumble {
        low: f32,
        high: f32,
        duration_ms: u32,
    },
    /// Rumble in the triggers' own motors (impulse triggers), 0 to 1, on pads that have them.
    TriggerRumble {
        left: f32,
        right: f32,
        duration_ms: u32,
    },
    /// An adaptive trigger's resistance or vibration, on pads that have them. It holds until
    /// the next effect for that trigger; [`PadTriggerEffect::Off`] releases it.
    TriggerEffect {
        side: Side,
        effect: PadTriggerEffect,
    },
    /// Stops the motors and releases both triggers.
    Stop,
}

/// What an adaptive trigger does. Positions are 0 (released) to 1 (fully pulled); strengths
/// and amplitudes 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PadTriggerEffect {
    #[default]
    Off,
    /// Even resistance from `start` to the end of the pull.
    Feedback { start: f32, strength: f32 },
    /// Resistance from `start` that gives way at `end`, like a trigger's break.
    Weapon { start: f32, end: f32, strength: f32 },
    /// The trigger vibrates at `frequency_hz`.
    Vibration { frequency_hz: f32, amplitude: f32 },
}

/// Which gamepad backend [`RawInput`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadBackend {
    /// No OS gamepads: only injected and simulated devices. Servers, CI and agents use it.
    Headless,
    /// SDL3: joystick, HIDAPI and sensor subsystems (the `gamepads` feature), on the pad
    /// thread. Linux and Windows; macOS is PLAT-13. In a browser (wasm32, the `gamepads`
    /// feature), the page's Gamepad API, polled in [`RawInput::pump`] (PLAT-25).
    Native,
    /// gilrs, buttons and sticks only, no motion (the `gamepads-gilrs` feature). macOS only
    /// since PLAT-11, until PLAT-13: on Linux and Windows it runs nothing and
    /// [`RawInput::backend_error`] says so.
    Gilrs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawInputDesc {
    /// Events held between the device side and the game ([`INPUT_RING_KEY`]).
    pub ring: usize,
    pub gamepads: GamepadBackend,
    /// Read the mouse on the raw input thread ([`MOUSE_RAW_KEY`]); off by default, so headless
    /// sessions and tests start no thread.
    pub raw_mouse: bool,
}

impl Default for RawInputDesc {
    fn default() -> Self {
        Self {
            ring: 16384,
            gamepads: GamepadBackend::Headless,
            raw_mouse: false,
        }
    }
}

impl RawInputDesc {
    /// Reads the ring size and the raw mouse from resolved settings by key; a missing ring
    /// keeps the default, and a missing raw mouse means on, the setting's default.
    pub fn from_settings(
        gamepads: GamepadBackend,
        get: impl Fn(&str) -> Option<SettingValue>,
    ) -> Self {
        let ring = get(INPUT_RING_KEY)
            .and_then(|value| value.as_f64())
            .filter(|ring| *ring >= 1.0)
            .map(|ring| ring as usize)
            .unwrap_or(16384);
        let raw_mouse = get(MOUSE_RAW_KEY)
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        Self {
            ring,
            gamepads,
            raw_mouse,
        }
    }
}

/// Ring counters since creation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RingStats {
    /// Motion events merged into a later one because the ring was full.
    pub coalesced: u64,
    /// Events lost because the ring was full of presses, and pad messages for a pad the main
    /// thread no longer knows.
    pub dropped: u64,
    /// `PadMotion` samples dropped to make room for presses (PLAT-D9).
    pub motion_dropped: u64,
    /// Events the game's ring took past its size because it held only edges (key, button and
    /// text events) with no motion to merge or drop, up to [`RING_GROWTH`] times its size
    /// (PLAT-32). The ring shrinks back as it drains.
    pub grown: u64,
}

/// How far the game's ring grows past its size, as a multiple of it, before it drops its oldest
/// event (PLAT-32). A ring full of edges is input the game has not drained for many frames; the
/// bound keeps a stalled game's memory finite.
pub const RING_GROWTH: usize = 4;

/// Raw input devices, the event ring, and haptics output.
pub struct RawInput {
    ring: VecDeque<RawInputEvent>,
    capacity: usize,
    stats: RingStats,
    devices: BTreeMap<DeviceId, DeviceInfo>,
    serials: BTreeMap<String, DeviceId>,
    device_events: Vec<DeviceEvent>,
    next_device: u32,
    sent: Vec<(DeviceId, HapticsCommand)>,
    /// The last patterns sent to the phone, oldest first (INPUT-23).
    vibrations: Vec<Vec<u32>>,
    backend: GamepadBackend,
    /// The SDL pad thread's end: its message ring, device descriptions and haptics commands.
    pads: Option<PadLink>,
    /// SDL instance ids of the pads the pad thread reported, and back.
    pad_devices: BTreeMap<u32, DeviceId>,
    pad_instances: BTreeMap<DeviceId, u32>,
    #[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
    gilrs: Option<GilrsPads>,
    /// The page's Gamepad API, in a browser (PLAT-25).
    #[cfg(all(feature = "gamepads", target_arch = "wasm32"))]
    web_pads: Option<crate::pad_web::WebPads>,
    native_error: Option<String>,
    ime: VecDeque<ImeText>,
    next_ime: u32,
    raw_mouse: Option<RawMouseThread>,
    raw_mouse_error: Option<String>,
    mouse_captured: bool,
    window_focused: bool,
    /// Buttons the raw input thread has delivered as down, bit `button as u8`.
    raw_held: u8,
    /// Those of `raw_held` that [`RawInput::press_held_again`] pressed: the thread may still
    /// hand over the same press, which is then dropped.
    raw_pressed_again: u8,
    /// Buttons that were down as focus came back, until each is let go: the click that brings the
    /// window forward is not the game's, however soon the game captures the mouse after it.
    focus_clicks: u8,
    /// Keys pushed as down and not yet up, in the order they went down (UI-17).
    keys_held: Vec<KeyCode>,
    /// Mouse buttons pushed as down and not yet up, bit `button as u8` (UI-17).
    buttons_held: u8,
    /// Fingers down, in the order they touched, with their last position (PLAT-37).
    touches_held: Vec<(u64, f32, f32)>,
    /// The finger that drives the pointer while it is down.
    primary_touch: Option<u64>,
    pointer_kind: PointerKind,
}

/// How many patterns [`RawInput::sent_vibrations`] keeps.
const VIBRATIONS_KEPT: usize = 64;

/// Room for this many keys held at once before `keys_held` grows.
const KEYS_HELD: usize = 16;

impl RawInput {
    /// Opens the backend `desc` names, and only that one. If it cannot start (not built, no
    /// permission, SDL already open in this process), input runs headless and
    /// [`RawInput::backend_error`] says why.
    pub fn new(desc: RawInputDesc) -> Self {
        let mut input = Self::empty(desc.ring);
        match desc.gamepads {
            GamepadBackend::Headless => {}
            // In a browser, the page's Gamepad API (PLAT-25).
            #[cfg(all(feature = "gamepads", target_arch = "wasm32"))]
            GamepadBackend::Native => match crate::pad_web::WebPads::start() {
                Ok(pads) => {
                    input.web_pads = Some(pads);
                    input.backend = GamepadBackend::Native;
                }
                Err(err) => input.native_error = Some(err),
            },
            #[cfg(not(all(feature = "gamepads", target_arch = "wasm32")))]
            GamepadBackend::Native => match crate::pad_sdl::start(desc.ring) {
                Ok(link) => {
                    input.pads = Some(link);
                    input.backend = GamepadBackend::Native;
                }
                Err(err) => input.native_error = Some(err),
            },
            GamepadBackend::Gilrs => input.start_gilrs(),
        }
        if input.backend != GamepadBackend::Headless {
            input.pump();
        }
        if desc.raw_mouse {
            match RawMouseThread::spawn(desc.ring) {
                Ok(thread) => input.raw_mouse = Some(thread),
                Err(err) => input.raw_mouse_error = Some(err),
            }
        }
        input
    }

    #[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
    fn start_gilrs(&mut self) {
        match GilrsPads::new() {
            Ok(gilrs) => {
                self.gilrs = Some(gilrs);
                self.backend = GamepadBackend::Gilrs;
            }
            Err(err) => self.native_error = Some(err.to_string()),
        }
    }

    #[cfg(not(all(feature = "gamepads-gilrs", target_os = "macos")))]
    fn start_gilrs(&mut self) {
        self.native_error = Some(if cfg!(target_os = "macos") {
            "gilrs gamepads: euc_platform was built without the `gamepads-gilrs` feature".into()
        } else {
            "gilrs gamepads are built only on macOS (PLAT-11); this OS uses SDL3".into()
        });
    }

    /// Runs `link` as the pad thread's end (tests drive it with scripted messages).
    #[cfg(test)]
    pub(crate) fn set_pads(&mut self, link: PadLink) {
        self.pads = Some(link);
        self.backend = GamepadBackend::Native;
        self.native_error = None;
    }

    /// Keyboard and mouse only, plus whatever a test injects.
    pub fn headless() -> Self {
        Self::new(RawInputDesc::default())
    }

    fn empty(capacity: usize) -> Self {
        let mut devices = BTreeMap::new();
        for (id, name, kind) in [
            (DeviceId::KEYBOARD, "Keyboard", DeviceKind::Keyboard),
            (DeviceId::MOUSE, "Mouse", DeviceKind::Mouse),
        ] {
            devices.insert(
                id,
                DeviceInfo {
                    id,
                    name: name.into(),
                    kind,
                    virtual_device: false,
                    rumble: false,
                    motion: false,
                    handheld: false,
                    make: PadMake::default(),
                },
            );
        }
        Self {
            ring: VecDeque::with_capacity(capacity.min(4096)),
            capacity: capacity.max(1),
            stats: RingStats::default(),
            devices,
            serials: BTreeMap::new(),
            device_events: Vec::new(),
            next_device: DeviceId::FIRST_PAD.0,
            sent: Vec::new(),
            vibrations: Vec::new(),
            backend: GamepadBackend::Headless,
            pads: None,
            pad_devices: BTreeMap::new(),
            pad_instances: BTreeMap::new(),
            #[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
            gilrs: None,
            #[cfg(all(feature = "gamepads", target_arch = "wasm32"))]
            web_pads: None,
            native_error: None,
            ime: VecDeque::new(),
            next_ime: 0,
            raw_mouse: None,
            raw_mouse_error: None,
            mouse_captured: false,
            window_focused: true,
            raw_held: 0,
            raw_pressed_again: 0,
            focus_clicks: 0,
            keys_held: Vec::with_capacity(KEYS_HELD),
            buttons_held: 0,
            touches_held: Vec::new(),
            primary_touch: None,
            pointer_kind: PointerKind::Mouse,
        }
    }

    /// True when OS gamepads are being read, by either backend.
    pub fn native(&self) -> bool {
        self.backend != GamepadBackend::Headless
    }

    /// The gamepad backend that is running, `Headless` when none started.
    pub fn gamepad_backend(&self) -> GamepadBackend {
        self.backend
    }

    /// Why the gamepad backend did not start, if one was asked for and failed.
    pub fn backend_error(&self) -> Option<&str> {
        self.native_error.as_deref()
    }

    /// Where mouse input comes from: the raw input thread's backend, or the window.
    pub fn mouse_backend(&self) -> MouseBackend {
        self.raw_mouse
            .as_ref()
            .map_or(MouseBackend::Window, RawMouseThread::backend)
    }

    /// Why the raw input thread did not start, if it was asked for and failed.
    pub fn raw_mouse_error(&self) -> Option<&str> {
        self.raw_mouse_error.as_deref()
    }

    /// Starts the raw input thread when [`RawInputDesc::raw_mouse`] was off, so a caller that
    /// tries one gamepad backend and falls back to another starts the thread once, after it has
    /// chosen. Does nothing if the thread already runs; a failure goes to
    /// [`RawInput::raw_mouse_error`].
    pub fn start_raw_mouse(&mut self) {
        if self.raw_mouse.is_some() {
            return;
        }
        match RawMouseThread::spawn(self.capacity) {
            Ok(thread) => self.set_raw_mouse(thread),
            Err(err) => self.raw_mouse_error = Some(err),
        }
    }

    /// Runs `thread` as the raw input thread (tests and other backends).
    pub fn set_raw_mouse(&mut self, thread: RawMouseThread) {
        thread.set_active(self.owns_mouse());
        self.raw_mouse = Some(thread);
        self.raw_mouse_error = None;
    }

    /// Whether the cursor is captured for mouse look. The game owns the mouse while it is and
    /// the window has focus; the raw input thread counts events only then, and otherwise the
    /// window's events drive the UI.
    ///
    /// Letting the mouse go releases the buttons the thread left down, and capturing it again
    /// presses those the player never let go of (PLAT-52), so a game that opens a page for a
    /// moment goes on shooting after it. Focus coming back does not: the click that brings it
    /// is for the window, not a shot.
    pub fn set_mouse_captured(&mut self, captured: bool) {
        let owned = self.owns_mouse();
        self.mouse_captured = captured;
        self.update_raw_mouse();
        if !owned && self.owns_mouse() {
            self.press_held_again();
        }
    }

    /// Pushes a press for each button that is down on the mouse and up in the game.
    fn press_held_again(&mut self) {
        // Read after the thread was made active: a button that changes from here on arrives as
        // an event.
        let Some(down) = self.raw_mouse.as_ref().map(RawMouseThread::buttons_down) else {
            return;
        };
        self.focus_clicks &= down;
        let t_ns = now_ns();
        for button in MouseButton::ALL {
            let bit = 1 << button as u8;
            if down & !self.buttons_held & !self.focus_clicks & bit != 0 {
                self.raw_held |= bit;
                self.raw_pressed_again |= bit;
                self.push(RawInputEvent {
                    device: DeviceId::MOUSE,
                    t_ns,
                    kind: RawInputKind::MouseButton {
                        button,
                        pressed: true,
                    },
                });
            }
        }
    }

    /// Whether the window has focus (on from the start). The raw input thread reads devices
    /// whatever has focus, so while the window has none its events are dropped: clicks in
    /// another app never reach the game, even with the cursor still captured.
    ///
    /// Losing focus releases every key and mouse button still down (UI-17): after Alt-Tab the
    /// Alt release usually goes to the other app, and so does the release of a movement key
    /// or a button held across it (macOS sends no synthetic releases), so without this they
    /// would stay down here. Buttons the raw input thread left down are released first, then
    /// any other, so none is released twice.
    pub fn set_window_focused(&mut self, focused: bool) {
        let lost = self.window_focused && !focused;
        if focused && !self.window_focused {
            let down = self.raw_mouse.as_ref().map(RawMouseThread::buttons_down);
            self.focus_clicks = down.unwrap_or(0);
        }
        self.window_focused = focused;
        self.update_raw_mouse();
        if lost {
            self.release_held();
        }
    }

    /// Pushes a release for each key still down, in the order they went down, then cancels
    /// each finger still down, then releases each mouse button still down.
    fn release_held(&mut self) {
        let t_ns = now_ns();
        for (id, x, y) in std::mem::take(&mut self.touches_held) {
            self.push(RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns,
                kind: RawInputKind::Touch {
                    id,
                    phase: TouchPhase::Cancelled,
                    x,
                    y,
                    primary: false,
                },
            });
        }
        let keys = std::mem::take(&mut self.keys_held);
        for &key in &keys {
            self.push(RawInputEvent {
                device: DeviceId::KEYBOARD,
                t_ns,
                kind: RawInputKind::Key {
                    key,
                    pressed: false,
                    repeat: false,
                },
            });
        }
        // Keep the list's room for the next time.
        self.keys_held = keys;
        self.keys_held.clear();
        for button in MouseButton::ALL {
            if self.buttons_held & (1 << button as u8) != 0 {
                self.push(RawInputEvent {
                    device: DeviceId::MOUSE,
                    t_ns,
                    kind: RawInputKind::MouseButton {
                        button,
                        pressed: false,
                    },
                });
            }
        }
        self.buttons_held = 0;
    }

    fn owns_mouse(&self) -> bool {
        self.mouse_captured && self.window_focused
    }

    /// Tells the thread whether events count. When the game stops owning the mouse, what the
    /// thread already delivered goes into the ring, then a release for each button it left
    /// down: the release itself happens while the window's events drive the mouse (or in
    /// another app), so without this the button would stay down. Whatever the thread hands
    /// over after that (an event caught mid-hand-off, a backlog emptying late) is dropped, so
    /// no press follows the release.
    fn update_raw_mouse(&mut self) {
        let owns = self.owns_mouse();
        let Some(thread) = &mut self.raw_mouse else {
            return;
        };
        let was = thread.active();
        if owns && !was {
            // What was handed over late, after the mouse was let go, is not for now.
            while thread.pop().is_some() {}
        }
        if !(was && !owns) {
            thread.set_active(owns);
            return;
        }
        self.pump_raw_mouse();
        if let Some(thread) = &self.raw_mouse {
            thread.set_active(false);
        }
        let t_ns = now_ns();
        for button in MouseButton::ALL {
            if self.raw_held & (1 << button as u8) != 0 {
                self.push(RawInputEvent {
                    device: DeviceId::MOUSE,
                    t_ns,
                    kind: RawInputKind::MouseButton {
                        button,
                        pressed: false,
                    },
                });
            }
        }
        self.raw_held = 0;
        self.raw_pressed_again = 0;
    }

    fn pump_raw_mouse(&mut self) {
        let Some(mut thread) = self.raw_mouse.take() else {
            return;
        };
        while let Some(event) = thread.pop() {
            if !thread.active() {
                continue;
            }
            if let RawInputKind::MouseButton { button, pressed } = event.kind {
                let bit = 1 << button as u8;
                let again = self.raw_pressed_again & bit != 0;
                self.raw_pressed_again &= !bit;
                if pressed {
                    if again {
                        continue;
                    }
                    self.raw_held |= bit;
                } else {
                    self.raw_held &= !bit;
                }
            }
            self.push(event);
        }
        self.raw_mouse = Some(thread);
    }

    /// True while the raw input thread delivers the mouse's motion, buttons and wheel: the
    /// app then skips winit's mouse motion, button and wheel events so none counts twice.
    pub fn raw_mouse_owns_mouse(&self) -> bool {
        self.owns_mouse() && self.raw_mouse.is_some()
    }

    /// Moves what the raw input thread and the pad thread read, or what gilrs has, into the
    /// ring. Call once per frame, before draining.
    pub fn pump(&mut self) {
        self.pump_raw_mouse();
        self.pump_pads();
        #[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
        if let Some(mut gilrs) = self.gilrs.take() {
            gilrs.poll(self);
            self.gilrs = Some(gilrs);
        }
        #[cfg(all(feature = "gamepads", target_arch = "wasm32"))]
        self.pump_web_pads();
    }

    /// Polls the page's pads once and applies what changed (PLAT-25).
    #[cfg(all(feature = "gamepads", target_arch = "wasm32"))]
    fn pump_web_pads(&mut self) {
        let Some(mut web) = self.web_pads.take() else {
            return;
        };
        web.poll();
        let mut msgs = std::mem::take(&mut web.msgs);
        for msg in msgs.drain(..) {
            self.apply_web_pad(msg, &mut |pad| web.take_desc(pad));
        }
        web.msgs = msgs;
        self.web_pads = Some(web);
    }

    /// Applies one message of the browser's gamepad backend, as `pump_pads` does the SDL
    /// thread's: `pad` is the Gamepad API's index, and `desc_for` describes a pad that connects.
    #[cfg(any(test, all(feature = "gamepads", target_arch = "wasm32")))]
    fn apply_web_pad(&mut self, msg: PadMsg, desc_for: &mut impl FnMut(u32) -> Option<DeviceDesc>) {
        match msg {
            PadMsg::Connected { pad } => {
                let Some(desc) = desc_for(pad) else {
                    self.stats.dropped += 1;
                    return;
                };
                let id = self.connect(desc);
                self.pad_devices.insert(pad, id);
                self.pad_instances.insert(id, pad);
            }
            PadMsg::Event { pad, t_ns, kind } => match self.pad_devices.get(&pad) {
                Some(&device) => self.push(RawInputEvent { device, t_ns, kind }),
                None => self.stats.dropped += 1,
            },
            PadMsg::Disconnected { pad } => match self.pad_devices.remove(&pad) {
                Some(id) => {
                    self.pad_instances.remove(&id);
                    self.disconnect(id);
                }
                None => self.stats.dropped += 1,
            },
        }
    }

    /// Applies the pad thread's messages in order: a `Connected` registers its device (so ids,
    /// and the old id for a reconnecting serial, are allocated here only), events go into the
    /// ring under their device, and a `Disconnected` removes the device after its last events,
    /// so the releases SDL sends on unplug reach the game before `Removed`.
    fn pump_pads(&mut self) {
        let Some(mut link) = self.pads.take() else {
            return;
        };
        while let Some(msg) = link.pop() {
            match msg {
                PadMsg::Connected { pad } => {
                    let Some(desc) = link.desc_for(pad) else {
                        self.stats.dropped += 1;
                        continue;
                    };
                    let id = self.connect(desc);
                    self.pad_devices.insert(pad, id);
                    self.pad_instances.insert(id, pad);
                }
                PadMsg::Event { pad, t_ns, kind } => match self.pad_devices.get(&pad) {
                    Some(&device) => self.push(RawInputEvent { device, t_ns, kind }),
                    None => self.stats.dropped += 1,
                },
                PadMsg::Disconnected { pad } => match self.pad_devices.remove(&pad) {
                    Some(id) => {
                        self.pad_instances.remove(&id);
                        self.disconnect(id);
                    }
                    None => self.stats.dropped += 1,
                },
            }
        }
        self.pads = Some(link);
    }

    /// What moved the cursor last: the mouse (the default), or the first finger on a touch
    /// screen. A mouse's motion, button or wheel switches it back (PLAT-37).
    pub fn pointer_kind(&self) -> PointerKind {
        self.pointer_kind
    }

    /// Adds one event (keyboard and mouse from the app's window, or a backend's). A
    /// [`RawInputKind::Touch`] is kept with its `primary` flag set, and the primary finger
    /// also moves the cursor and presses the left mouse button (PLAT-37).
    pub fn push(&mut self, event: RawInputEvent) {
        match event.kind {
            RawInputKind::Touch {
                id, phase, x, y, ..
            } => return self.push_touch(event.device, event.t_ns, id, phase, [x, y]),
            RawInputKind::MouseMove { .. }
            | RawInputKind::MousePosition { .. }
            | RawInputKind::MouseButton { .. }
            | RawInputKind::MouseWheel { .. } => self.pointer_kind = PointerKind::Mouse,
            _ => {}
        }
        self.push_event(event);
    }

    /// A finger: kept as a touch event, and the primary one as the pointer too.
    fn push_touch(
        &mut self,
        device: DeviceId,
        t_ns: u64,
        id: u64,
        phase: TouchPhase,
        at: [f32; 2],
    ) {
        let [x, y] = at;
        let held = self.touches_held.iter().position(|t| t.0 == id);
        // A second start for a finger already down (a lost lift) moves it: no second press.
        let phase = if phase == TouchPhase::Started && held.is_some() {
            TouchPhase::Moved
        } else {
            phase
        };
        match (phase, held) {
            (TouchPhase::Started, None) => self.touches_held.push((id, x, y)),
            (TouchPhase::Started | TouchPhase::Moved, Some(i)) => self.touches_held[i] = (id, x, y),
            (TouchPhase::Ended | TouchPhase::Cancelled, Some(i)) => {
                self.touches_held.remove(i);
            }
            // A move or a lift of a finger never seen down (it went down before focus came
            // back): kept as it is, and never the pointer.
            _ => {}
        }
        if phase == TouchPhase::Started && self.primary_touch.is_none() && held.is_none() {
            self.primary_touch = Some(id);
        }
        let primary = self.primary_touch == Some(id);
        let touch = RawInputEvent {
            device,
            t_ns,
            kind: RawInputKind::Touch {
                id,
                phase,
                x,
                y,
                primary,
            },
        };
        if !primary {
            self.push_event(touch);
            return;
        }
        self.pointer_kind = PointerKind::Touch;
        let mouse = |kind| RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns,
            kind,
        };
        let position = mouse(RawInputKind::MousePosition { x, y });
        let left = |pressed| {
            mouse(RawInputKind::MouseButton {
                button: MouseButton::Left,
                pressed,
            })
        };
        match phase {
            TouchPhase::Started => {
                self.push_event(touch);
                self.push_event(position);
                self.push_event(left(true));
            }
            TouchPhase::Moved => {
                self.push_event(touch);
                self.push_event(position);
            }
            TouchPhase::Ended => {
                self.push_event(position);
                self.push_event(left(false));
                self.push_event(touch);
                self.primary_touch = None;
            }
            TouchPhase::Cancelled => {
                self.push_event(left(false));
                self.push_event(touch);
                self.primary_touch = None;
            }
        }
    }

    /// Adds one event as it is, keeping the keys and buttons held.
    fn push_event(&mut self, event: RawInputEvent) {
        match event.kind {
            RawInputKind::Key { key, pressed, .. } => {
                let at = self.keys_held.iter().position(|&k| k == key);
                match (pressed, at) {
                    (true, None) => self.keys_held.push(key),
                    (false, Some(i)) => {
                        self.keys_held.remove(i);
                    }
                    _ => {}
                }
            }
            RawInputKind::MouseButton { button, pressed } => {
                let bit = 1 << button as u8;
                if pressed {
                    self.buttons_held |= bit;
                } else {
                    self.buttons_held &= !bit;
                    self.focus_clicks &= !bit;
                }
            }
            _ => {}
        }
        if self.ring.len() >= self.capacity && !self.make_room(&event) {
            // The new event merged into the ring, or was a `PadMotion` sample with none queued
            // to give way.
            return;
        }
        self.ring.push_back(event);
    }

    /// Typed text from the keyboard: one [`RawInputKind::Char`] event per character. Control
    /// characters (Backspace, Enter, Escape) are left to their key events.
    pub fn push_text(&mut self, device: DeviceId, t_ns: u64, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            self.push(RawInputEvent {
                device,
                t_ns,
                kind: RawInputKind::Char(c),
            });
        }
    }

    /// The IME's composition, with its cursor as a byte range; an empty `text` clears it.
    pub fn push_ime_preedit(
        &mut self,
        t_ns: u64,
        text: &str,
        cursor: Option<(usize, usize)>,
    ) -> u32 {
        let id = self.keep_ime(text, cursor);
        self.push(RawInputEvent {
            device: DeviceId::KEYBOARD,
            t_ns,
            kind: RawInputKind::ImePreedit { id },
        });
        id
    }

    /// Text the IME committed.
    pub fn push_ime_commit(&mut self, t_ns: u64, text: &str) -> u32 {
        let id = self.keep_ime(text, None);
        self.push(RawInputEvent {
            device: DeviceId::KEYBOARD,
            t_ns,
            kind: RawInputKind::ImeCommit { id },
        });
        id
    }

    fn keep_ime(&mut self, text: &str, cursor: Option<(usize, usize)>) -> u32 {
        let id = self.next_ime;
        self.next_ime = self.next_ime.wrapping_add(1);
        if self.ime.len() >= IME_TEXT_RING {
            self.ime.pop_front();
        }
        self.ime.push_back(ImeText {
            id,
            text: text.to_string(),
            cursor,
        });
        id
    }

    /// The text an IME event points at, while it is among the last [`IME_TEXT_RING`].
    pub fn ime_text(&self, id: u32) -> Option<&str> {
        self.ime_entry(id).map(|t| t.text.as_str())
    }

    /// A preedit event's cursor, as a byte range in its text.
    pub fn ime_cursor(&self, id: u32) -> Option<(usize, usize)> {
        self.ime_entry(id).and_then(|t| t.cursor)
    }

    fn ime_entry(&self, id: u32) -> Option<&ImeText> {
        self.ime.iter().rev().find(|t| t.id == id)
    }

    /// Test and agent injection. Events may arrive in any order; draining sorts them.
    pub fn inject(&mut self, events: &[RawInputEvent]) {
        for event in events {
            self.push(*event);
        }
    }

    /// Makes room for `incoming` in the full ring; `false` when it must not be pushed. Past
    /// PLAT-D9's motion steps, the game's ring never drops an edge (PLAT-32): a lost release
    /// would leave a key or button held down. It drops the oldest key repeat, which changes no
    /// held state, else grows, and only at [`RING_GROWTH`] times its size drops the oldest event.
    fn make_room(&mut self, incoming: &RawInputEvent) -> bool {
        match make_room_in(&mut self.ring, incoming, Edges::Keep) {
            Room::Coalesced => self.stats.coalesced += 1,
            Room::IncomingMerged => {
                self.stats.coalesced += 1;
                return false;
            }
            Room::MotionDropped => self.stats.motion_dropped += 1,
            Room::IncomingMotionDropped => {
                self.stats.motion_dropped += 1;
                return false;
            }
            Room::Dropped => self.stats.dropped += 1,
            Room::OnlyEdges => {
                let repeat = self
                    .ring
                    .iter()
                    .position(|e| matches!(e.kind, RawInputKind::Key { repeat: true, .. }));
                if let Some(i) = repeat {
                    self.ring.remove(i);
                    self.stats.coalesced += 1;
                } else if self.ring.len() < self.capacity.saturating_mul(RING_GROWTH) {
                    self.stats.grown += 1;
                } else {
                    self.ring.pop_front();
                    self.stats.dropped += 1;
                }
            }
        }
        true
    }

    /// Moves every event with `t_ns <= deadline_ns` into `out`, in timestamp order. Later
    /// events stay for the next drain.
    pub fn drain_until(&mut self, deadline_ns: u64, out: &mut Vec<RawInputEvent>) {
        let start = out.len();
        // In place, so a ring that never overflows allocates nothing here once `out` has room
        // (PLAT-32).
        self.ring.retain(|event| {
            if event.t_ns <= deadline_ns {
                out.push(*event);
                false
            } else {
                true
            }
        });
        // A ring that grew past its size for a burst of edges gives the memory back once the
        // burst has drained.
        if self.ring.capacity() > self.capacity && self.ring.len() <= self.capacity {
            self.ring.shrink_to(self.capacity);
        }
        out[start..].sort_by_key(|event| event.t_ns);
    }

    /// Copies every event with `t_ns <= deadline_ns` into `out`, in timestamp order, and leaves
    /// them in the ring for the next drain. Input's late latch reads look motion this way, so
    /// what it shows the camera still reaches the actions at the next sample.
    pub fn peek_until(&self, deadline_ns: u64, out: &mut Vec<RawInputEvent>) {
        let start = out.len();
        out.extend(self.ring.iter().filter(|event| event.t_ns <= deadline_ns));
        out[start..].sort_by_key(|event| event.t_ns);
    }

    /// Events waiting in the ring.
    pub fn pending(&self) -> usize {
        self.ring.len()
    }

    /// The ring's counters, with the raw input thread's and the pad thread's backlog counters
    /// added.
    pub fn stats(&self) -> RingStats {
        let mut stats = self.stats;
        if let Some(thread) = &self.raw_mouse {
            let (coalesced, dropped) = thread.backlog_stats();
            stats.coalesced += coalesced;
            stats.dropped += dropped;
        }
        if let Some(link) = &self.pads {
            let (coalesced, dropped, motion_dropped) = link.backlog_stats();
            stats.coalesced += coalesced;
            stats.dropped += dropped;
            stats.motion_dropped += motion_dropped;
        }
        stats
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Connected devices, keyboard and mouse first.
    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.devices.values().cloned().collect()
    }

    pub fn device(&self, id: DeviceId) -> Option<&DeviceInfo> {
        self.devices.get(&id)
    }

    /// Registers a device and queues [`DeviceEvent::Added`]. A serial seen before gets its old
    /// id back. Tests and agents use this to simulate hot-plug.
    pub fn connect(&mut self, desc: DeviceDesc) -> DeviceId {
        let id = match self.serials.get(&desc.serial) {
            Some(id) if !desc.serial.is_empty() => *id,
            _ => {
                let id = DeviceId(self.next_device);
                self.next_device += 1;
                if !desc.serial.is_empty() {
                    self.serials.insert(desc.serial.clone(), id);
                }
                id
            }
        };
        let info = DeviceInfo {
            id,
            name: desc.name,
            kind: desc.kind,
            virtual_device: desc.virtual_device,
            rumble: desc.rumble,
            motion: desc.motion,
            handheld: desc.handheld,
            make: desc.make,
        };
        self.devices.insert(id, info.clone());
        self.device_events.push(DeviceEvent::Added(info));
        id
    }

    /// Removes a device and queues [`DeviceEvent::Removed`]. Its queued events stay; a
    /// consumer may still read them. Returns false for an unknown device.
    pub fn disconnect(&mut self, id: DeviceId) -> bool {
        if id == DeviceId::KEYBOARD || id == DeviceId::MOUSE {
            return false;
        }
        if self.devices.remove(&id).is_none() {
            return false;
        }
        self.device_events.push(DeviceEvent::Removed(id));
        true
    }

    /// Hot-plug events since the last call, in order.
    pub fn drain_device_events(&mut self, out: &mut Vec<DeviceEvent>) {
        out.append(&mut self.device_events);
    }

    /// Sends haptics to a pad. Unknown devices fail; a device without rumble ignores the
    /// command. An SDL pad's command goes to the pad thread through a ring of
    /// `HAPTICS_RING` commands; when it is full the command is
    /// refused. Every accepted command is also kept in [`RawInput::sent_haptics`].
    pub fn send_haptics(
        &mut self,
        device: DeviceId,
        cmd: HapticsCommand,
    ) -> Result<(), PlatformError> {
        let info = self
            .devices
            .get(&device)
            .ok_or(PlatformError::DeviceGone(device))?;
        if info.kind != DeviceKind::Gamepad {
            return Err(PlatformError::Unsupported("haptics on a keyboard or mouse"));
        }
        if let (Some(link), Some(&pad)) = (&mut self.pads, self.pad_instances.get(&device)) {
            link.send_haptics(pad, cmd)
                .map_err(|_| PlatformError::Gamepad("haptics queue full".into()))?;
        }
        #[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
        if let Some(gilrs) = &mut self.gilrs {
            gilrs.send_haptics(device, &cmd)?;
        }
        #[cfg(all(feature = "gamepads", target_arch = "wasm32"))]
        if let (Some(web), Some(&pad)) = (&self.web_pads, self.pad_instances.get(&device)) {
            web.send_haptics(pad, cmd);
        }
        self.sent.push((device, cmd));
        Ok(())
    }

    /// Haptics commands accepted so far, oldest first. Headless tests read this.
    pub fn sent_haptics(&self) -> &[(DeviceId, HapticsCommand)] {
        &self.sent
    }

    /// Vibrates the phone the page is open on, where the browser allows it (INPUT-23):
    /// `pattern_ms` is milliseconds on, off, on and so on, and replaces what was playing. An
    /// empty pattern stops it. Does nothing but note the pattern natively, and in a browser
    /// without vibration (Safari, Firefox).
    pub fn vibrate(&mut self, pattern_ms: &[u32]) {
        #[cfg(target_arch = "wasm32")]
        crate::vibrate::vibrate(pattern_ms);
        if self.vibrations.len() == VIBRATIONS_KEPT {
            self.vibrations.remove(0);
        }
        self.vibrations.push(pattern_ms.to_vec());
    }

    /// The last 64 patterns given to [`RawInput::vibrate`], oldest first. Headless tests read
    /// this.
    pub fn sent_vibrations(&self) -> &[Vec<u32>] {
        &self.vibrations
    }

    /// Forgets the sent-haptics log.
    pub fn clear_sent_haptics(&mut self) {
        self.sent.clear();
    }
}

/// An entry of a queue that [`make_room_in`] can make room in: the main ring's events, or the
/// pad thread's backlog, whose device messages are never chosen.
pub(crate) trait QueuedEvent {
    /// The event this entry carries, if it is one.
    fn event(&self) -> Option<RawInputEvent>;
    /// Replaces the event this entry carries.
    fn set_event(&mut self, event: RawInputEvent);
}

impl QueuedEvent for RawInputEvent {
    fn event(&self) -> Option<RawInputEvent> {
        Some(*self)
    }

    fn set_event(&mut self, event: RawInputEvent) {
        *self = event;
    }
}

/// What [`make_room_in`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Room {
    /// Two queued motion events merged; push the incoming one.
    Coalesced,
    /// The incoming motion merged into a queued one; do not push it.
    IncomingMerged,
    /// A queued `PadMotion` sample went; push the incoming event.
    MotionDropped,
    /// The incoming `PadMotion` sample went, since no queued one could; do not push it.
    IncomingMotionDropped,
    /// The oldest queued press went; push the incoming event.
    Dropped,
    /// With [`Edges::Keep`]: no motion could give way, and nothing was removed.
    OnlyEdges,
}

/// What [`make_room_in`] does once no motion can give way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edges {
    /// Drop the oldest event (the pad thread's backlog).
    Drop,
    /// Remove nothing and say so ([`Room::OnlyEdges`]): the game's ring decides (PLAT-32).
    Keep,
}

/// Makes room for `incoming` in a full queue (PLAT-D9), the one order the main ring and the
/// pad thread's backlog share:
/// 1. merge the oldest motion event into a later one of the same control;
/// 2. merge incoming motion into the newest queued event of the same control;
/// 3. drop the oldest `PadMotion` of the incoming event's device, else the oldest in the queue;
///    with none queued, an incoming `PadMotion` is itself dropped, so a press is never lost for
///    a motion sample;
/// 4. the queue is all presses: with [`Edges::Drop`] the oldest is lost; with [`Edges::Keep`]
///    nothing is removed and the caller decides.
pub(crate) fn make_room_in<T: QueuedEvent>(
    queue: &mut VecDeque<T>,
    incoming: &RawInputEvent,
    edges: Edges,
) -> Room {
    // 1.
    for i in 0..queue.len() {
        let Some(older) = queue[i].event() else {
            continue;
        };
        if !older.kind.is_motion() {
            continue;
        }
        let later = (i + 1..queue.len())
            .find(|&j| queue[j].event().is_some_and(|e| same_motion(&older, &e)));
        if let Some(j) = later
            && let Some(mut merged) = queue[j].event()
        {
            merge_motion(&older, &mut merged);
            queue[j].set_event(merged);
            queue.remove(i);
            return Room::Coalesced;
        }
    }
    // 2.
    if incoming.kind.is_motion()
        && let Some(latest) = queue
            .iter_mut()
            .rev()
            .find(|queued| queued.event().is_some_and(|e| same_motion(&e, incoming)))
        && let Some(queued) = latest.event()
    {
        let mut merged = *incoming;
        merge_motion(&queued, &mut merged);
        latest.set_event(merged);
        return Room::IncomingMerged;
    }
    // 3.
    let is_pad_motion = |e: &RawInputEvent| matches!(e.kind, RawInputKind::PadMotion { .. });
    let oldest_motion = queue
        .iter()
        .position(|q| {
            q.event()
                .is_some_and(|e| is_pad_motion(&e) && e.device == incoming.device)
        })
        .or_else(|| {
            queue
                .iter()
                .position(|q| q.event().is_some_and(|e| is_pad_motion(&e)))
        });
    if let Some(i) = oldest_motion {
        queue.remove(i);
        return Room::MotionDropped;
    }
    if is_pad_motion(incoming) {
        return Room::IncomingMotionDropped;
    }
    // 4.
    if edges == Edges::Keep {
        return Room::OnlyEdges;
    }
    if let Some(i) = queue.iter().position(|q| q.event().is_some()) {
        queue.remove(i);
    }
    Room::Dropped
}

pub(crate) fn same_motion(a: &RawInputEvent, b: &RawInputEvent) -> bool {
    if a.device != b.device {
        return false;
    }
    match (a.kind, b.kind) {
        (RawInputKind::MouseMove { .. }, RawInputKind::MouseMove { .. })
        | (RawInputKind::MousePosition { .. }, RawInputKind::MousePosition { .. })
        | (RawInputKind::MouseWheel { .. }, RawInputKind::MouseWheel { .. }) => true,
        (RawInputKind::PadAxis { axis: x, .. }, RawInputKind::PadAxis { axis: y, .. }) => x == y,
        _ => false,
    }
}

/// Folds `older` into `later`: deltas add, absolute values keep the later one.
pub(crate) fn merge_motion(older: &RawInputEvent, later: &mut RawInputEvent) {
    match (older.kind, &mut later.kind) {
        (RawInputKind::MouseMove { dx, dy }, RawInputKind::MouseMove { dx: lx, dy: ly })
        | (RawInputKind::MouseWheel { dx, dy }, RawInputKind::MouseWheel { dx: lx, dy: ly }) => {
            *lx += dx;
            *ly += dy;
        }
        _ => {}
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Mutex, MutexGuard};

    use super::*;
    use crate::pad_map::pad_channel;

    /// Tests that start SDL hold this, so they never race for the process's one SDL backend.
    pub(crate) fn sdl_lock() -> MutexGuard<'static, ()> {
        static SDL_TESTS: Mutex<()> = Mutex::new(());
        SDL_TESTS.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn desc(serial: &str) -> DeviceDesc {
        DeviceDesc {
            name: "Test pad".into(),
            kind: DeviceKind::Gamepad,
            serial: serial.into(),
            virtual_device: false,
            rumble: true,
            motion: true,
            handheld: false,
            make: PadMake::default(),
        }
    }

    fn pad(input: &mut RawInput, serial: &str) -> DeviceId {
        input.connect(desc(serial))
    }

    fn motion(device: DeviceId, t: u64) -> RawInputEvent {
        ev(
            device,
            t,
            RawInputKind::PadMotion {
                gyro: [t as f32; 3],
                accel: [0.0; 3],
            },
        )
    }

    fn press(device: DeviceId, t: u64, pressed: bool) -> RawInputEvent {
        ev(
            device,
            t,
            RawInputKind::PadButton {
                button: PadButton::South,
                pressed,
            },
        )
    }

    fn small(ring: usize) -> RawInput {
        RawInput::new(RawInputDesc {
            ring,
            gamepads: GamepadBackend::Headless,
            raw_mouse: false,
        })
    }

    fn drained(input: &mut RawInput) -> Vec<RawInputEvent> {
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        out
    }

    #[test]
    fn web_pads_feed_the_ring_and_device_events() {
        let mut input = small(64);
        let mut descs = |pad: u32| Some(desc(&crate::pad_web_map::web_serial(pad, "Pad")));
        let south = |pressed| RawInputKind::PadButton {
            button: PadButton::South,
            pressed,
        };
        for msg in [
            PadMsg::Connected { pad: 0 },
            PadMsg::Event {
                pad: 0,
                t_ns: 10,
                kind: south(true),
            },
            PadMsg::Event {
                pad: 0,
                t_ns: 20,
                kind: south(false),
            },
            PadMsg::Disconnected { pad: 0 },
            // An event for a pad no one connected is dropped and counted.
            PadMsg::Event {
                pad: 5,
                t_ns: 30,
                kind: south(true),
            },
        ] {
            input.apply_web_pad(msg, &mut descs);
        }
        let mut devices = Vec::new();
        input.drain_device_events(&mut devices);
        let id = match devices.as_slice() {
            [DeviceEvent::Added(info), DeviceEvent::Removed(gone)] if info.id == *gone => info.id,
            other => panic!("expected Added then Removed, got {other:?}"),
        };
        // The pad's events stay in the ring under its device after it is removed.
        assert_eq!(
            drained(&mut input),
            [ev(id, 10, south(true)), ev(id, 20, south(false))]
        );
        assert_eq!(input.stats().dropped, 1);
        assert!(input.device(id).is_none());
        // Replugged into the same slot: the same serial, so the same device.
        input.apply_web_pad(PadMsg::Connected { pad: 0 }, &mut descs);
        input.drain_device_events(&mut devices);
        assert!(matches!(devices.last(), Some(DeviceEvent::Added(info)) if info.id == id));
        // A pad the backend cannot describe does not connect.
        input.apply_web_pad(PadMsg::Connected { pad: 1 }, &mut |_| None);
        assert_eq!(input.stats().dropped, 2);
    }

    #[test]
    fn oldest_pad_motion_goes_before_any_press() {
        let mut input = small(4);
        let a = pad(&mut input, "a");
        let b = pad(&mut input, "b");
        input.inject(&[motion(b, 1), motion(a, 2), press(a, 3, true), motion(a, 4)]);
        // A new press of pad a: a's oldest sample goes, not b's, never a press.
        input.push(press(a, 5, false));
        assert_eq!(
            drained(&mut input),
            [
                motion(b, 1),
                press(a, 3, true),
                motion(a, 4),
                press(a, 5, false)
            ]
        );
        assert_eq!(input.stats().motion_dropped, 1);
        // With none of the device's own, the oldest sample of any device goes.
        input.inject(&[
            motion(b, 6),
            press(a, 7, true),
            press(a, 8, false),
            press(a, 9, true),
        ]);
        input.push(press(a, 10, false));
        assert_eq!(
            drained(&mut input),
            [
                press(a, 7, true),
                press(a, 8, false),
                press(a, 9, true),
                press(a, 10, false)
            ]
        );
        assert_eq!(input.stats().motion_dropped, 2);
        // With no sample left, the ring grows rather than lose a press (PLAT-32).
        input.inject(&[
            press(a, 11, true),
            press(a, 12, false),
            press(a, 13, true),
            press(a, 14, false),
        ]);
        input.push(press(a, 15, true));
        assert_eq!(input.stats().dropped, 0);
        assert_eq!(input.stats().grown, 1);
        assert_eq!(input.stats().motion_dropped, 2);
    }

    #[test]
    fn pad_motion_never_coalesces() {
        let mut input = small(4);
        let a = pad(&mut input, "a");
        input.inject(&[motion(a, 1), motion(a, 2), motion(a, 3), motion(a, 4)]);
        input.push(motion(a, 5));
        // The oldest sample goes; every kept sample's rate is its own.
        assert_eq!(
            drained(&mut input),
            [motion(a, 2), motion(a, 3), motion(a, 4), motion(a, 5)]
        );
        assert_eq!(input.stats().coalesced, 0);
        assert_eq!(input.stats().motion_dropped, 1);
    }

    #[test]
    fn an_incoming_pad_motion_never_costs_a_press() {
        let mut input = small(4);
        let a = pad(&mut input, "a");
        let presses = [
            press(a, 1, true),
            press(a, 2, false),
            press(a, 3, true),
            press(a, 4, false),
        ];
        input.inject(&presses);
        input.push(motion(a, 5));
        assert_eq!(drained(&mut input), presses);
        assert_eq!(input.stats().motion_dropped, 1);
        assert_eq!(input.stats().dropped, 0);
    }

    #[test]
    fn unplug_releases_reach_the_game_before_removed() {
        let mut input = RawInput::headless();
        let (mut sink, link) = pad_channel(64);
        input.set_pads(link);
        let held = |pressed| RawInputKind::PadButton {
            button: PadButton::South,
            pressed,
        };
        sink.connect(11, desc("serial-11"));
        sink.offer(PadMsg::Event {
            pad: 11,
            t_ns: 1,
            kind: held(true),
        });
        input.pump();
        let mut devices = Vec::new();
        input.drain_device_events(&mut devices);
        let id = match &devices[..] {
            [DeviceEvent::Added(info)] => info.id,
            other => panic!("{other:?}"),
        };
        assert!(input.device(id).unwrap().motion);
        // Unplugged with the button held: SDL sends the release, then the removal.
        sink.offer(PadMsg::Event {
            pad: 11,
            t_ns: 2,
            kind: held(false),
        });
        sink.offer(PadMsg::Disconnected { pad: 11 });
        // A late event for the gone instance is dropped and counted.
        sink.offer(PadMsg::Event {
            pad: 11,
            t_ns: 3,
            kind: held(true),
        });
        input.pump();
        let events = drained(&mut input);
        assert_eq!(events, [press(id, 1, true), press(id, 2, false)]);
        devices.clear();
        input.drain_device_events(&mut devices);
        assert_eq!(devices, [DeviceEvent::Removed(id)]);
        assert!(input.device(id).is_none());
        assert_eq!(input.stats().dropped, 1);
        // Replugged: the same serial gets the same id back.
        sink.connect(12, desc("serial-11"));
        input.pump();
        devices.clear();
        input.drain_device_events(&mut devices);
        assert!(matches!(&devices[..], [DeviceEvent::Added(info)] if info.id == id));
    }

    #[test]
    fn a_full_haptics_ring_refuses_and_does_not_log() {
        let mut input = RawInput::headless();
        let (mut sink, link) = pad_channel(64);
        input.set_pads(link);
        sink.connect(5, desc("five"));
        input.pump();
        let id = input.devices().last().unwrap().id;
        let rumble = |i| HapticsCommand::Rumble {
            low: 0.5,
            high: 0.0,
            duration_ms: i,
        };
        for i in 0..crate::pad_map::HAPTICS_RING as u32 {
            input.send_haptics(id, rumble(i)).unwrap();
        }
        let refused = input.send_haptics(id, rumble(99));
        assert!(
            matches!(&refused, Err(PlatformError::Gamepad(msg)) if msg == "haptics queue full"),
            "{refused:?}"
        );
        assert_eq!(input.sent_haptics().len(), crate::pad_map::HAPTICS_RING);
        assert!(!input.sent_haptics().iter().any(|(_, c)| *c == rumble(99)));
        // Once the pad thread drains it, commands go through again.
        while sink.haptics.pop().is_some() {}
        input.send_haptics(id, rumble(99)).unwrap();
    }

    #[test]
    fn haptics_reach_the_pad_thread() {
        let mut input = RawInput::headless();
        let (mut sink, link) = pad_channel(64);
        input.set_pads(link);
        sink.connect(21, desc("x"));
        sink.connect(22, desc("y"));
        input.pump();
        let ids: Vec<_> = input.devices().iter().skip(2).map(|d| d.id).collect();
        let simulated = pad(&mut input, "simulated");
        let a = HapticsCommand::Rumble {
            low: 1.0,
            high: 0.25,
            duration_ms: 100,
        };
        let b = HapticsCommand::TriggerRumble {
            left: 0.5,
            right: 0.0,
            duration_ms: 20,
        };
        input.send_haptics(ids[1], a).unwrap();
        input.send_haptics(ids[0], b).unwrap();
        // A simulated device sends nothing to the thread and is still logged.
        input.send_haptics(simulated, HapticsCommand::Stop).unwrap();
        assert_eq!(sink.haptics.pop(), Some((22, a)));
        assert_eq!(sink.haptics.pop(), Some((21, b)));
        assert_eq!(sink.haptics.pop(), None);
        assert_eq!(
            input.sent_haptics(),
            &[(ids[1], a), (ids[0], b), (simulated, HapticsCommand::Stop)]
        );
        assert_eq!(
            crate::pad_map::haptics_call(a)[0],
            Some(crate::pad_map::HapticsCall::Rumble {
                low: 0xFFFF,
                high: 0x4000,
                ms: 100
            })
        );
    }

    #[test]
    fn one_backend_runs() {
        let _sdl = sdl_lock();
        let native = RawInput::new(RawInputDesc {
            ring: 64,
            gamepads: GamepadBackend::Native,
            raw_mouse: false,
        });
        // SDL runs, or nothing does: `Native` never starts gilrs.
        assert!(matches!(
            native.gamepad_backend(),
            GamepadBackend::Native | GamepadBackend::Headless
        ));
        #[cfg(all(feature = "gamepads-gilrs", target_os = "macos"))]
        assert!(native.gilrs.is_none());
        drop(native);
        let gilrs = RawInput::new(RawInputDesc {
            ring: 64,
            gamepads: GamepadBackend::Gilrs,
            raw_mouse: false,
        });
        // gilrs runs, or nothing does: `Gilrs` never starts SDL.
        assert!(matches!(
            gilrs.gamepad_backend(),
            GamepadBackend::Gilrs | GamepadBackend::Headless
        ));
        assert!(gilrs.pads.is_none());
        // gilrs is built only on macOS (PLAT-11): everywhere else asking for it runs nothing and
        // says why, whatever features are on.
        if !cfg!(target_os = "macos") {
            assert_eq!(gilrs.gamepad_backend(), GamepadBackend::Headless);
            assert!(gilrs.backend_error().unwrap().contains("only on macOS"));
        } else if !cfg!(feature = "gamepads-gilrs") {
            assert!(gilrs.backend_error().unwrap().contains("gamepads-gilrs"));
        }
    }

    #[test]
    fn a_second_native_backend_is_refused() {
        let _sdl = sdl_lock();
        let native = || {
            RawInput::new(RawInputDesc {
                ring: 64,
                gamepads: GamepadBackend::Native,
                raw_mouse: false,
            })
        };
        let first = native();
        if first.gamepad_backend() != GamepadBackend::Native {
            // SDL is not built here (no `gamepads` feature, or macOS) or could not start.
            assert!(first.backend_error().is_some());
            return;
        }
        let second = native();
        assert_eq!(second.gamepad_backend(), GamepadBackend::Headless);
        assert_eq!(
            second.backend_error(),
            Some("SDL gamepads are already open in this process")
        );
        drop(second);
        drop(first);
        // Released with the first: SDL opens again.
        assert_eq!(native().gamepad_backend(), GamepadBackend::Native);
    }

    #[test]
    fn raw_input_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<RawInput>();
    }

    fn ev(device: DeviceId, t_ns: u64, kind: RawInputKind) -> RawInputEvent {
        RawInputEvent { device, t_ns, kind }
    }

    #[test]
    fn hot_plug_reuses_ids_and_reports_events() {
        let mut input = RawInput::headless();
        let first = pad(&mut input, "pad-a");
        let second = pad(&mut input, "pad-b");
        assert_eq!(first, DeviceId::FIRST_PAD);
        assert_ne!(first, second);
        assert!(input.disconnect(first));
        assert!(!input.disconnect(first));
        assert!(!input.disconnect(DeviceId::KEYBOARD));
        assert_eq!(pad(&mut input, "pad-a"), first);
        let mut events = Vec::new();
        input.drain_device_events(&mut events);
        assert_eq!(events.len(), 4);
        assert!(matches!(&events[2], DeviceEvent::Removed(id) if *id == first));
        assert!(matches!(&events[3], DeviceEvent::Added(info) if info.id == first));
        assert_eq!(input.devices().len(), 4);
    }

    #[test]
    fn drain_sorts_by_time_and_keeps_later_events() {
        let mut input = RawInput::headless();
        let id = pad(&mut input, "pad");
        let press = RawInputKind::PadButton {
            button: PadButton::South,
            pressed: true,
        };
        input.inject(&[
            ev(id, 30, press),
            ev(
                id,
                10,
                RawInputKind::PadAxis {
                    axis: PadAxis::LeftX,
                    value: 0.5,
                },
            ),
            ev(id, 50, press),
        ]);
        let mut out = Vec::new();
        input.drain_until(40, &mut out);
        assert_eq!(out.iter().map(|e| e.t_ns).collect::<Vec<_>>(), [10, 30]);
        assert_eq!(input.pending(), 1);
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn overflow_coalesces_motion_and_keeps_buttons() {
        let mut input = RawInput::new(RawInputDesc {
            ring: 4,
            gamepads: GamepadBackend::Headless,
            raw_mouse: false,
        });
        let mouse = DeviceId::MOUSE;
        let click = |t, pressed| {
            ev(
                mouse,
                t,
                RawInputKind::MouseButton {
                    button: MouseButton::Left,
                    pressed,
                },
            )
        };
        let mv = |t| ev(mouse, t, RawInputKind::MouseMove { dx: 1.0, dy: 2.0 });
        input.inject(&[mv(1), click(2, true), mv(3), click(4, false)]);
        input.inject(&[mv(5), mv(6)]);
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        let clicks = out
            .iter()
            .filter(|e| matches!(e.kind, RawInputKind::MouseButton { .. }))
            .count();
        assert_eq!(clicks, 2);
        let (dx, dy) = out.iter().fold((0.0, 0.0), |(x, y), e| match e.kind {
            RawInputKind::MouseMove { dx, dy } => (x + dx, y + dy),
            _ => (x, y),
        });
        assert_eq!((dx, dy), (4.0, 8.0), "no motion is lost, only merged");
        assert_eq!(input.stats().coalesced, 2);
        assert_eq!(input.stats().dropped, 0);

        // A ring of presses grows and drops none (PLAT-32).
        input.inject(&[
            click(10, true),
            click(11, false),
            click(12, true),
            click(13, false),
        ]);
        input.push(click(14, true));
        assert_eq!(input.stats().dropped, 0);
        assert_eq!(input.stats().grown, 1);
        assert_eq!(input.pending(), 5);
    }

    /// PLAT-19: in the game's ring too, a full ring merges motion to make room and keeps every
    /// key press, release and repeat, in order.
    #[test]
    fn a_full_ring_merges_motion_and_keeps_key_order() {
        let mut input = RawInput::new(RawInputDesc {
            ring: 4,
            gamepads: GamepadBackend::Headless,
            raw_mouse: false,
        });
        let key = |t, key, pressed, repeat| {
            ev(
                DeviceId::KEYBOARD,
                t,
                RawInputKind::Key {
                    key,
                    pressed,
                    repeat,
                },
            )
        };
        let mv = |t| {
            ev(
                DeviceId::MOUSE,
                t,
                RawInputKind::MouseMove { dx: 1.0, dy: 0.0 },
            )
        };
        // Three keys and a merged motion fill the four slots; a fifth kind of event would
        // have to drop the oldest, which the ring counts in `dropped` (PLAT-D9).
        let sent = [
            key(2, KeyCode::W, true, false),
            key(5, KeyCode::W, true, true),
            key(8, KeyCode::W, false, false),
        ];
        input.inject(&[mv(1), sent[0], mv(3), mv(4)]);
        input.inject(&[sent[1], mv(6), mv(7), sent[2], mv(9)]);
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        let keys: Vec<_> = out
            .iter()
            .filter(|e| matches!(e.kind, RawInputKind::Key { .. }))
            .copied()
            .collect();
        assert_eq!(keys, sent);
        let dx: f32 = out
            .iter()
            .map(|e| match e.kind {
                RawInputKind::MouseMove { dx, .. } => dx,
                _ => 0.0,
            })
            .sum();
        assert_eq!(dx, 6.0, "the motion merged, none lost");
        assert_eq!(input.stats().dropped, 0);
    }

    /// PLAT-32: a ring full of key and button edges, with no motion to give way, grows and
    /// keeps every edge, so no release is lost and no key is left held down.
    #[test]
    fn a_full_ring_of_edges_keeps_every_release() {
        let mut input = RawInput::new(RawInputDesc {
            ring: 8,
            gamepads: GamepadBackend::Headless,
            raw_mouse: false,
        });
        let keys = [
            KeyCode::W,
            KeyCode::A,
            KeyCode::S,
            KeyCode::D,
            KeyCode::Space,
        ];
        let mut sent = Vec::new();
        for (i, &key) in keys.iter().enumerate() {
            let t = i as u64 * 10;
            for (dt, pressed) in [(1, true), (2, false)] {
                sent.push(ev(
                    DeviceId::KEYBOARD,
                    t + dt,
                    RawInputKind::Key {
                        key,
                        pressed,
                        repeat: false,
                    },
                ));
            }
            for (dt, pressed) in [(3, true), (4, false)] {
                sent.push(ev(
                    DeviceId::MOUSE,
                    t + dt,
                    RawInputKind::MouseButton {
                        button: MouseButton::Left,
                        pressed,
                    },
                ));
            }
        }
        input.inject(&sent);
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out, sent, "every press and release, in order");
        assert_eq!(input.stats().dropped, 0);
        assert_eq!(input.stats().grown, 12);
    }

    /// PLAT-32: a ring that never overflows allocates nothing, pushing or draining, once warm;
    /// one that grew for a burst gives the memory back when the burst drains.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_ring_that_never_overflows_allocates_nothing() {
        use crate::raw_mouse_evdev::tests::count;
        let mut input = RawInput::new(RawInputDesc {
            ring: 64,
            gamepads: GamepadBackend::Headless,
            raw_mouse: false,
        });
        let key = |t, pressed| {
            ev(
                DeviceId::KEYBOARD,
                t,
                RawInputKind::Key {
                    key: KeyCode::W,
                    pressed,
                    repeat: false,
                },
            )
        };
        let mv = |t| {
            ev(
                DeviceId::MOUSE,
                t,
                RawInputKind::MouseMove { dx: 1.0, dy: 0.0 },
            )
        };
        let mut out = Vec::with_capacity(64);
        let mut allocs = 0;
        for frame in 0..200u64 {
            let t = frame * 100;
            let before = count::allocations();
            for i in 0..8 {
                input.push(if i % 4 == 0 {
                    key(t + i, i % 8 == 0)
                } else {
                    mv(t + i)
                });
            }
            out.clear();
            // Half the frames leave events for the next drain.
            input.drain_until(if frame % 2 == 0 { t + 3 } else { t + 99 }, &mut out);
            allocs += count::allocations() - before;
        }
        assert_eq!(allocs, 0);
        assert_eq!(input.stats().grown, 0);

        // A burst of edges past the ring's size grows it; draining it gives the memory back.
        let mut t = 1_000_000;
        for _ in 0..100 {
            input.push(key(t, true));
            input.push(key(t + 1, false));
            t += 2;
        }
        assert_eq!(input.stats().grown, 200 - 64);
        out = Vec::with_capacity(256);
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out.len(), 200);
        assert!(input.ring.capacity() <= 64 * 2, "{}", input.ring.capacity());
    }

    /// PLAT-32: before growing, the ring drops the oldest key repeat, which changes no held
    /// state; at `RING_GROWTH` times its size it drops the oldest event and counts it.
    #[test]
    fn a_full_ring_drops_repeats_then_grows_to_its_bound() {
        let mut input = RawInput::new(RawInputDesc {
            ring: 2,
            gamepads: GamepadBackend::Headless,
            raw_mouse: false,
        });
        let key = |t, pressed, repeat| {
            ev(
                DeviceId::KEYBOARD,
                t,
                RawInputKind::Key {
                    key: KeyCode::W,
                    pressed,
                    repeat,
                },
            )
        };
        input.inject(&[
            key(1, true, false),
            key(2, true, true),
            key(3, false, false),
        ]);
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out, [key(1, true, false), key(3, false, false)]);
        assert_eq!(input.stats().coalesced, 1, "the repeat went");
        assert_eq!(input.stats().grown, 0);

        let edges: Vec<_> = (10..10 + 2 * RING_GROWTH as u64 + 1)
            .map(|t| key(t, t % 2 == 0, false))
            .collect();
        input.inject(&edges);
        assert_eq!(input.pending(), 2 * RING_GROWTH);
        assert_eq!(input.stats().grown, 2 * RING_GROWTH as u64 - 2);
        assert_eq!(
            input.stats().dropped,
            1,
            "past the bound, the oldest is dropped"
        );
        out.clear();
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out, edges[1..]);
    }

    #[test]
    fn haptics_go_to_pads_only() {
        let mut input = RawInput::headless();
        let id = pad(&mut input, "pad");
        let rumble = HapticsCommand::Rumble {
            low: 0.5,
            high: 0.25,
            duration_ms: 100,
        };
        input.send_haptics(id, rumble).unwrap();
        assert!(input.send_haptics(DeviceId::KEYBOARD, rumble).is_err());
        assert!(matches!(
            input.send_haptics(DeviceId(99), rumble),
            Err(PlatformError::DeviceGone(_))
        ));
        assert_eq!(input.sent_haptics(), &[(id, rumble)]);
    }

    #[test]
    fn ring_size_reads_its_setting() {
        let desc = RawInputDesc::from_settings(GamepadBackend::Headless, |key| {
            (key == INPUT_RING_KEY).then_some(SettingValue::Int(2048))
        });
        assert_eq!(desc.ring, 2048);
        assert_eq!(RawInput::new(desc).capacity(), 2048);
        let fallback = RawInputDesc::from_settings(GamepadBackend::Headless, |_| None);
        assert_eq!(fallback.ring, 16384);
    }

    #[test]
    fn native_backend_starts_or_reports_why_not() {
        let _sdl = sdl_lock();
        let mut input = RawInput::new(RawInputDesc {
            ring: 64,
            gamepads: GamepadBackend::Native,
            raw_mouse: false,
        });
        input.pump();
        assert!(input.native() || input.backend_error().is_some());
    }

    #[test]
    fn clock_is_monotonic() {
        let a = now_ns();
        let b = now_ns();
        assert!(b >= a);
    }

    #[test]
    fn peek_leaves_events_for_the_drain() {
        let mut input = RawInput::headless();
        for t in [30, 10, 20] {
            input.push(RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: t,
                kind: RawInputKind::MouseMove { dx: 1.0, dy: 0.0 },
            });
        }
        let mut seen = Vec::new();
        input.peek_until(25, &mut seen);
        assert_eq!(seen.iter().map(|e| e.t_ns).collect::<Vec<_>>(), [10, 20]);
        assert_eq!(input.pending(), 3);
        let mut drained = Vec::new();
        input.drain_until(25, &mut drained);
        assert_eq!(drained, seen);
    }

    #[test]
    fn text_events_round_trip_through_ring() {
        let mut input = RawInput::headless();
        input.push_text(DeviceId::KEYBOARD, 5, "hé\u{8}!");
        let pre = input.push_ime_preedit(6, "にほ", Some((3, 6)));
        let mut out = Vec::new();
        input.drain_until(10, &mut out);
        let kinds: Vec<_> = out.iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            [
                RawInputKind::Char('h'),
                RawInputKind::Char('é'),
                RawInputKind::Char('!'),
                RawInputKind::ImePreedit { id: pre },
            ],
            "the backspace is left to its key event"
        );
        assert_eq!(input.ime_text(pre), Some("にほ"));
        assert_eq!(input.ime_cursor(pre), Some((3, 6)));
        // The side ring forgets the oldest strings, never the events' order.
        for i in 0..IME_TEXT_RING {
            input.push_ime_preedit(20 + i as u64, "x", None);
        }
        assert_eq!(input.ime_text(pre), None);
        assert_eq!(input.ime_text(pre + IME_TEXT_RING as u32), Some("x"));
    }

    #[test]
    fn ime_commit_reaches_drain() {
        let mut input = RawInput::new(RawInputDesc {
            ring: 4,
            ..RawInputDesc::default()
        });
        // A full ring of motion makes room for text; text never coalesces away.
        for t in 0..4 {
            input.push(RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: t,
                kind: RawInputKind::MouseMove { dx: 1.0, dy: 0.0 },
            });
        }
        let id = input.push_ime_commit(9, "日本");
        input.push_text(DeviceId::KEYBOARD, 10, "ab");
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        let text: Vec<_> = out
            .iter()
            .filter(|e| !e.kind.is_motion())
            .map(|e| e.kind)
            .collect();
        assert_eq!(
            text,
            [
                RawInputKind::ImeCommit { id },
                RawInputKind::Char('a'),
                RawInputKind::Char('b')
            ]
        );
        assert_eq!(input.ime_text(id), Some("日本"));
        assert_eq!(input.stats().dropped, 0);
    }

    #[test]
    fn raw_mouse_thread_feeds_the_ring_only_while_captured_and_focused() {
        use std::sync::{Arc, Mutex};

        use crate::raw_mouse::tests::Script;
        use crate::raw_mouse::{MouseBackend, RawMouseThread, RawSource};

        let mut input = RawInput::headless();
        assert_eq!(input.mouse_backend(), MouseBackend::Window);
        assert!(!input.raw_mouse_owns_mouse());
        let script = Arc::new(Mutex::new(VecDeque::new()));
        let source = Script(script.clone());
        let thread = RawMouseThread::spawn_with(
            MouseBackend::Test,
            64,
            Box::new(move || Ok(Box::new(source) as Box<dyn RawSource>)),
        )
        .unwrap();
        input.set_raw_mouse(thread);
        assert_eq!(input.mouse_backend(), MouseBackend::Test);
        let mv = |t| {
            ev(
                DeviceId::MOUSE,
                t,
                RawInputKind::MouseMove { dx: 1.0, dy: 0.0 },
            )
        };
        let wait_read = |input: &RawInput, n: u64| {
            for _ in 0..2000 {
                if input.raw_mouse.as_ref().unwrap().read_count() >= n {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("the raw input thread did not read {n} events");
        };
        // Not captured: read and dropped, so the window's events drive the cursor.
        script.lock().unwrap().push_back(mv(1));
        wait_read(&input, 1);
        input.pump();
        assert_eq!(input.pending(), 0);
        // Captured: they reach the ring, and the app skips winit's mouse events.
        input.set_mouse_captured(true);
        assert!(input.raw_mouse_owns_mouse());
        script.lock().unwrap().extend([mv(2), mv(3)]);
        wait_read(&input, 3);
        let mut out = Vec::new();
        for _ in 0..2000 {
            input.pump();
            if input.pending() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out, [mv(2), mv(3)]);
        // Focus lost with the cursor still captured: read and dropped, so input meant for
        // another app never reaches the game.
        input.set_window_focused(false);
        assert!(!input.raw_mouse_owns_mouse());
        script.lock().unwrap().push_back(mv(4));
        wait_read(&input, 4);
        input.pump();
        assert_eq!(input.pending(), 0);
        // Focus back: the thread owns the mouse again.
        input.set_window_focused(true);
        assert!(input.raw_mouse_owns_mouse());
        script.lock().unwrap().push_back(mv(5));
        wait_read(&input, 5);
        out.clear();
        for _ in 0..2000 {
            input.pump();
            if input.pending() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out, [mv(5)]);
        input.set_mouse_captured(false);
        assert!(!input.raw_mouse_owns_mouse());
    }

    /// UI-17: losing focus releases the modifiers still down, once, and nothing else.
    #[test]
    fn losing_focus_releases_every_key_and_button_left_down() {
        let mut input = RawInput::headless();
        let key = |t, key, pressed| {
            ev(
                DeviceId::KEYBOARD,
                t,
                RawInputKind::Key {
                    key,
                    pressed,
                    repeat: false,
                },
            )
        };
        let button = |t, button, pressed| {
            ev(
                DeviceId::MOUSE,
                t,
                RawInputKind::MouseButton { button, pressed },
            )
        };
        input.inject(&[
            key(1, KeyCode::ShiftRight, true),
            key(2, KeyCode::ControlLeft, true),
            key(3, KeyCode::W, true),
            button(4, MouseButton::Right, true),
            key(5, KeyCode::AltRight, true),
            key(6, KeyCode::ShiftRight, false),
            button(7, MouseButton::Left, true),
            button(8, MouseButton::Left, false),
            // A repeat of a held key is not a second hold.
            ev(
                DeviceId::KEYBOARD,
                9,
                RawInputKind::Key {
                    key: KeyCode::W,
                    pressed: true,
                    repeat: true,
                },
            ),
        ]);
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        assert_eq!(out.len(), 9);
        input.set_window_focused(false);
        out.clear();
        input.drain_until(u64::MAX, &mut out);
        let released: Vec<_> = out
            .iter()
            .map(|e| match e.kind {
                RawInputKind::Key {
                    key,
                    pressed: false,
                    ..
                } => format!("{key:?}"),
                RawInputKind::MouseButton {
                    button,
                    pressed: false,
                } => format!("{button:?}"),
                other => panic!("{other:?}"),
            })
            .collect();
        // The movement key and the held button too, each once, in the order they went down.
        assert_eq!(released, ["ControlLeft", "W", "AltRight", "Right"]);
        // Losing focus again, or getting it back, releases nothing more.
        input.set_window_focused(false);
        input.set_window_focused(true);
        out.clear();
        input.drain_until(u64::MAX, &mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn losing_the_mouse_releases_the_buttons_the_thread_left_down() {
        use std::sync::{Arc, Mutex};

        use crate::raw_mouse::tests::Script;
        use crate::raw_mouse::{MouseBackend, RawMouseThread, RawSource};

        let mut input = RawInput::headless();
        let script = Arc::new(Mutex::new(VecDeque::new()));
        let source = Script(script.clone());
        let thread = RawMouseThread::spawn_with(
            MouseBackend::Test,
            64,
            Box::new(move || Ok(Box::new(source) as Box<dyn RawSource>)),
        )
        .unwrap();
        input.set_raw_mouse(thread);
        input.set_mouse_captured(true);
        let button = |t, button, pressed| {
            ev(
                DeviceId::MOUSE,
                t,
                RawInputKind::MouseButton { button, pressed },
            )
        };
        script.lock().unwrap().extend([
            button(1, MouseButton::Left, true),
            button(2, MouseButton::Right, true),
            button(3, MouseButton::Right, false),
        ]);
        // Wait for the three events to be in the ring itself, not for the thread's read count:
        // the thread counts a read just before it pushes it. The loop is a bounded hang guard.
        for _ in 0..2000 {
            if input.raw_mouse.as_ref().unwrap().pending() >= 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(
            input.raw_mouse.as_ref().unwrap().pending(),
            3,
            "the raw input thread pushed the three events"
        );
        // Focus goes before the next pump: what the thread read still arrives, then Left,
        // still down, is released; Right was released already.
        input.set_window_focused(false);
        let mut out = Vec::new();
        input.drain_until(u64::MAX, &mut out);
        let kinds: Vec<_> = out.iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            [
                RawInputKind::MouseButton {
                    button: MouseButton::Left,
                    pressed: true
                },
                RawInputKind::MouseButton {
                    button: MouseButton::Right,
                    pressed: true
                },
                RawInputKind::MouseButton {
                    button: MouseButton::Right,
                    pressed: false
                },
                RawInputKind::MouseButton {
                    button: MouseButton::Left,
                    pressed: false
                },
            ]
        );
        // Nothing is held now, so losing capture too sends nothing more.
        input.set_window_focused(true);
        input.set_mouse_captured(false);
        assert_eq!(input.pending(), 0);
    }

    /// PLAT-52: a button held while the game lets the mouse go and takes it back is down again,
    /// and one let go meanwhile, or pressed in the window, is not pressed twice.
    #[test]
    fn capturing_the_mouse_again_presses_what_is_still_held() {
        use std::sync::{Arc, Mutex};

        use crate::raw_mouse::tests::Script;
        use crate::raw_mouse::{MouseBackend, RawMouseThread, RawSource};

        let mut input = RawInput::headless();
        let script = Arc::new(Mutex::new(VecDeque::new()));
        let source = Script(script.clone());
        let thread = RawMouseThread::spawn_with(
            MouseBackend::Test,
            64,
            Box::new(move || Ok(Box::new(source) as Box<dyn RawSource>)),
        )
        .unwrap();
        input.set_raw_mouse(thread);
        input.set_mouse_captured(true);
        let button = |button, pressed| {
            ev(
                DeviceId::MOUSE,
                1,
                RawInputKind::MouseButton { button, pressed },
            )
        };
        let (left, right, middle) = (MouseButton::Left, MouseButton::Right, MouseButton::Middle);
        let mut seen = 0;
        // Hands the thread `events` and waits, up to a hang guard, until it has read them.
        let mut feed = |input: &RawInput, events: &[RawInputEvent]| {
            seen += events.len() as u64;
            script.lock().unwrap().extend(events.iter().copied());
            for _ in 0..2000 {
                let thread = input.raw_mouse.as_ref().unwrap();
                if thread.read_count() >= seen && script.lock().unwrap().is_empty() {
                    // The count goes up just before the event is kept or dropped.
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("the raw input thread did not read the events");
        };
        let got = |input: &mut RawInput| {
            input.pump();
            let mut out = Vec::new();
            input.drain_until(u64::MAX, &mut out);
            out.iter()
                .map(|e| match e.kind {
                    RawInputKind::MouseButton { button, pressed } => (button, pressed),
                    other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        feed(&input, &[button(left, true), button(right, true)]);
        assert_eq!(got(&mut input), [(left, true), (right, true)]);

        // A page opens: both are released. Right is let go over it, Left never.
        input.set_mouse_captured(false);
        assert_eq!(got(&mut input), [(left, false), (right, false)]);
        feed(&input, &[button(right, false)]);
        // Middle goes down in the window, whose events the game sees.
        feed(&input, &[button(middle, true)]);
        input.inject(&[button(middle, true)]);
        assert_eq!(got(&mut input), [(middle, true)]);
        input.set_mouse_captured(true);
        assert_eq!(got(&mut input), [(left, true)]);
        feed(&input, &[button(left, false), button(left, true)]);
        assert_eq!(got(&mut input), [(left, false), (left, true)]);

        // Focus coming back presses nothing, and capturing with nothing down does not either.
        input.set_window_focused(false);
        assert_eq!(got(&mut input), [(left, false), (middle, false)]);
        input.set_window_focused(true);
        assert_eq!(got(&mut input), []);
        feed(&input, &[button(left, false), button(middle, false)]);
        got(&mut input);
        input.set_mouse_captured(false);
        input.set_mouse_captured(true);
        assert_eq!(got(&mut input), []);

        // A game that lets the mouse go without focus and takes it back at once: the click that
        // brought the window forward is not a shot. Once let go, that button is like any other.
        input.set_window_focused(false);
        input.set_mouse_captured(false);
        feed(&input, &[button(left, true)]);
        input.set_window_focused(true);
        input.set_mouse_captured(true);
        assert_eq!(got(&mut input), []);
        input.set_mouse_captured(false);
        input.set_mouse_captured(true);
        assert_eq!(got(&mut input), [], "still the same click");
        feed(&input, &[button(left, false), button(left, true)]);
        assert_eq!(got(&mut input), [(left, false), (left, true)]);
        input.set_mouse_captured(false);
        input.set_mouse_captured(true);
        assert_eq!(got(&mut input), [(left, false), (left, true)]);
        feed(&input, &[button(left, false)]);
        got(&mut input);

        // The thread hands over the very press the state already told of: once is enough.
        input.raw_pressed_again = 1 << left as u8;
        input.raw_held = 1 << left as u8;
        feed(&input, &[button(left, true), button(left, false)]);
        assert_eq!(got(&mut input), [(left, false)]);
    }

    #[test]
    fn raw_mouse_reads_its_setting_and_reports_why_it_did_not_start() {
        let off = RawInputDesc::from_settings(GamepadBackend::Headless, |key| {
            (key == MOUSE_RAW_KEY).then_some(SettingValue::Bool(false))
        });
        assert!(!off.raw_mouse);
        assert!(RawInputDesc::from_settings(GamepadBackend::Headless, |_| None).raw_mouse);
        let input = RawInput::new(RawInputDesc {
            raw_mouse: true,
            ..RawInputDesc::default()
        });
        // Either a backend runs, or the window feeds the mouse and the error says why.
        match input.mouse_backend() {
            crate::raw_mouse::MouseBackend::Window => assert!(input.raw_mouse_error().is_some()),
            _ => assert!(input.raw_mouse_error().is_none()),
        }
    }

    #[test]
    fn a_pads_make_is_told_by_its_name_or_its_vendor() {
        for (name, make) in [
            ("Xbox Series X Controller", PadMake::Xbox),
            ("DualSense Wireless Controller", PadMake::PlayStation),
            ("PS4 Controller", PadMake::PlayStation),
            ("Nintendo Switch Pro Controller", PadMake::Nintendo),
            ("Steam Deck", PadMake::Steam),
            // A browser's ids: the vendor tells where the name does not.
            (
                "Wireless Controller (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)",
                PadMake::PlayStation,
            ),
            ("057e-2009-Pro Controller", PadMake::Nintendo),
            ("Wireless Controller", PadMake::Generic),
            ("Vendor: 05", PadMake::Generic),
            ("", PadMake::Generic),
            ("\u{e9}\u{e9}\u{e9}-\u{e9}\u{e9}-x", PadMake::Generic),
        ] {
            assert_eq!(PadMake::from_name(name), make, "{name:?}");
        }
        assert_eq!(PadMake::from_vendor(0x046D), PadMake::Generic);
    }
}
