//! Raw input: devices, timestamped events, and haptics output.
//!
//! [`RawInput`] keeps a bounded event ring. Apps push keyboard and mouse events from their
//! window, the gamepad backend pushes pad events when [`RawInput::pump`] runs, and tests or
//! agents [`inject`](RawInput::inject) events and simulate hot-plug. On overflow, motion
//! coalesces and button events are kept (PLAT-D9).

use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;
use std::time::Instant;

use euc_reflect::settings::SettingValue;

use crate::gamepad::NativePads;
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub virtual_device: bool,
    pub rumble: bool,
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
    /// The cursor position in window pixels, for UI hit testing.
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
    /// `euc_input`'s gyro removes the bias. Never coalesced, since rates do not add. No backend
    /// reports it yet (gilrs has no motion sensors); tools and tests inject it.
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
#[derive(Clone, Debug, PartialEq)]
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
    /// The desktop backend (gilrs: evdev and udev on Linux, Windows.Gaming.Input, IOKit).
    Native,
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
    /// Events lost because the ring was full of presses.
    pub dropped: u64,
}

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
    native: Option<NativePads>,
    native_error: Option<String>,
    ime: VecDeque<ImeText>,
    next_ime: u32,
    raw_mouse: Option<RawMouseThread>,
    raw_mouse_error: Option<String>,
    mouse_captured: bool,
    window_focused: bool,
    /// Buttons the raw input thread has delivered as down, bit `button as u8`.
    raw_held: u8,
}

impl RawInput {
    /// Opens the backend `desc` names. If the native backend cannot start (no udev, no
    /// permission), input runs headless and [`RawInput::backend_error`] says why.
    pub fn new(desc: RawInputDesc) -> Self {
        let mut input = Self::empty(desc.ring);
        if desc.gamepads == GamepadBackend::Native {
            match NativePads::new() {
                Ok(native) => input.native = Some(native),
                Err(err) => input.native_error = Some(err.to_string()),
            }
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
            native: None,
            native_error: None,
            ime: VecDeque::new(),
            next_ime: 0,
            raw_mouse: None,
            raw_mouse_error: None,
            mouse_captured: false,
            window_focused: true,
            raw_held: 0,
        }
    }

    /// True when OS gamepads are being read.
    pub fn native(&self) -> bool {
        self.native.is_some()
    }

    /// Why the native backend did not start, if it was asked for and failed.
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

    /// Runs `thread` as the raw input thread (tests and other backends).
    pub fn set_raw_mouse(&mut self, thread: RawMouseThread) {
        thread.set_active(self.owns_mouse());
        self.raw_mouse = Some(thread);
        self.raw_mouse_error = None;
    }

    /// Whether the cursor is captured for mouse look. The game owns the mouse while it is and
    /// the window has focus; the raw input thread counts events only then, and otherwise the
    /// window's events drive the UI.
    pub fn set_mouse_captured(&mut self, captured: bool) {
        self.mouse_captured = captured;
        self.update_raw_mouse();
    }

    /// Whether the window has focus (on from the start). The raw input thread reads devices
    /// whatever has focus, so while the window has none its events are dropped: clicks in
    /// another app never reach the game, even with the cursor still captured.
    pub fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.update_raw_mouse();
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
        let Some(thread) = &self.raw_mouse else {
            return;
        };
        let was = thread.active();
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
                if pressed {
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

    /// Moves what the raw input thread read and the native gamepad backend into the ring. Call
    /// once per frame, before draining.
    pub fn pump(&mut self) {
        self.pump_raw_mouse();
        let Some(mut native) = self.native.take() else {
            return;
        };
        native.poll(self);
        self.native = Some(native);
    }

    /// Adds one event (keyboard and mouse from the app's window, or a backend's).
    pub fn push(&mut self, event: RawInputEvent) {
        if self.ring.len() >= self.capacity {
            self.make_room(&event);
        }
        if self.ring.len() >= self.capacity {
            // Nothing could coalesce: the new event is motion that merged into the ring.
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

    fn make_room(&mut self, incoming: &RawInputEvent) {
        // 1. Merge the oldest motion event into a later one of the same control.
        for i in 0..self.ring.len() {
            let older = self.ring[i];
            if !older.kind.is_motion() {
                continue;
            }
            let later = (i + 1..self.ring.len())
                .find(|&j| same_motion(&older, &self.ring[j]))
                .map(|j| (j, &mut self.ring[j]));
            if let Some((_, later)) = later {
                merge_motion(&older, later);
                self.ring.remove(i);
                self.stats.coalesced += 1;
                return;
            }
        }
        // 2. Merge the incoming motion into the newest queued event of the same control.
        if incoming.kind.is_motion()
            && let Some(latest) = self
                .ring
                .iter_mut()
                .rev()
                .find(|queued| same_motion(queued, incoming))
        {
            let mut merged = *incoming;
            merge_motion(latest, &mut merged);
            *latest = merged;
            self.stats.coalesced += 1;
            return;
        }
        // 3. The ring is all presses: the oldest is lost.
        self.ring.pop_front();
        self.stats.dropped += 1;
    }

    /// Moves every event with `t_ns <= deadline_ns` into `out`, in timestamp order. Later
    /// events stay for the next drain.
    pub fn drain_until(&mut self, deadline_ns: u64, out: &mut Vec<RawInputEvent>) {
        let start = out.len();
        let mut kept = VecDeque::with_capacity(self.ring.len());
        for event in self.ring.drain(..) {
            if event.t_ns <= deadline_ns {
                out.push(event);
            } else {
                kept.push_back(event);
            }
        }
        self.ring = kept;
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

    /// The ring's counters, with the raw input thread's backlog counters added.
    pub fn stats(&self) -> RingStats {
        let mut stats = self.stats;
        if let Some(thread) = &self.raw_mouse {
            let (coalesced, dropped) = thread.backlog_stats();
            stats.coalesced += coalesced;
            stats.dropped += dropped;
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
    /// command. Every accepted command is also kept in [`RawInput::sent_haptics`].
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
        if let Some(native) = &mut self.native {
            native.send_haptics(device, &cmd)?;
        }
        self.sent.push((device, cmd));
        Ok(())
    }

    /// Haptics commands accepted so far, oldest first. Headless tests read this.
    pub fn sent_haptics(&self) -> &[(DeviceId, HapticsCommand)] {
        &self.sent
    }

    /// Forgets the sent-haptics log.
    pub fn clear_sent_haptics(&mut self) {
        self.sent.clear();
    }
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
mod tests {
    use super::*;

    fn pad(input: &mut RawInput, serial: &str) -> DeviceId {
        input.connect(DeviceDesc {
            name: "Test pad".into(),
            kind: DeviceKind::Gamepad,
            serial: serial.into(),
            virtual_device: false,
            rumble: true,
        })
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

        // A ring of presses only drops the oldest.
        input.inject(&[
            click(10, true),
            click(11, false),
            click(12, true),
            click(13, false),
        ]);
        input.push(click(14, true));
        assert_eq!(input.stats().dropped, 1);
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
        input.send_haptics(id, rumble.clone()).unwrap();
        assert!(input
            .send_haptics(DeviceId::KEYBOARD, rumble.clone())
            .is_err());
        assert!(matches!(
            input.send_haptics(DeviceId(99), rumble.clone()),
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
        for _ in 0..2000 {
            if input.raw_mouse.as_ref().unwrap().read_count() >= 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // The thread counts a read just before it pushes it.
        std::thread::sleep(std::time::Duration::from_millis(20));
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
}
