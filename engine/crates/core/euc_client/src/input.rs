//! The player's input: raw devices, the game's action map, the menu bridge and prompt labels.

use euc_input::{
    ActionId, ActionMap, DeviceFamily, InputAction, InputContext, InputRecording, InputRuntime,
    PlayerSlot, TouchButtonId, TouchLayout, TouchView,
};
use euc_platform::{
    now_ns, GamepadBackend, PadMake, PointerKind, RawInput, RawInputDesc, RawInputEvent,
    MOUSE_RAW_KEY,
};
use euc_reflect::settings::SettingValue;
use euc_ui::{ui_actions, UiFrameInput, UiInputBridge};

/// The local player the client reads.
pub const PLAYER: PlayerSlot = PlayerSlot(0);

/// The game's actions and the contexts it starts with. The UI runtime's menu actions are
/// added after the game's.
#[derive(Clone, Debug, Default)]
pub struct InputDesc {
    pub actions: Vec<InputAction>,
    /// Pushed in this order, so the last is on top.
    pub contexts: Vec<InputContext>,
}

/// Raw devices, the action map with the game's actions, and the bridge that hands the menus
/// their navigation. The client pushes the window's keyboard and mouse events into `raw`, and
/// raw mouse motion while the cursor is captured; gamepads arrive from the native backend. With
/// `plat.mouse_raw` on, the raw input thread reads the mouse while the cursor is captured, and
/// the client then skips the window's mouse motion, buttons and wheel.
pub struct Input {
    pub raw: RawInput,
    pub runtime: InputRuntime,
    pub bridge: UiInputBridge,
    /// The game's own actions, in [`InputDesc`] order: the rows of the Controls page.
    actions: Vec<ActionId>,
    /// Why SDL gamepads did not start, kept across macOS's gilrs fallback.
    pad_error: Option<String>,
    /// A recorded session fed in place of the devices, one sample a frame (KERN-20).
    replay: Option<Replay>,
}

/// The fixed frame step of a replay past its end, and of a run that takes frame shots.
pub(crate) const FIXED_STEP_NS: u64 = 16_666_667;

struct Replay {
    recording: InputRecording,
    /// The sample the next frame feeds.
    next: usize,
    /// The time of the last sample fed, which a replay past its end steps on from.
    last_ns: Option<u64>,
}

impl Input {
    /// Input for `desc`, with native gamepads or, with `native_pads` false, a headless backend
    /// (screenshot runs and tests). Native gamepads are SDL3 (PLAT-10). When SDL cannot start,
    /// gamepads are off and [`Self::pad_error`] says why. On macOS, where SDL is not built yet
    /// (PLAT-13), the client runs gilrs instead and [`Self::pad_error`] keeps SDL's reason.
    ///
    /// `setting` reads the player's resolved settings: `plat.mouse_raw` (on unless set off)
    /// starts the raw input thread when `native_pads` is true too, so headless runs start none.
    pub fn new(
        desc: InputDesc,
        native_pads: bool,
        setting: impl Fn(&str) -> Option<SettingValue>,
    ) -> Self {
        let ids = desc.actions.iter().map(|a| a.id).collect();
        let mut actions = desc.actions;
        actions.extend(ui_actions());
        let mut map = ActionMap::new(&actions);
        for context in desc.contexts {
            map.push_context(context);
        }
        let gamepads = if native_pads {
            GamepadBackend::Native
        } else {
            GamepadBackend::Headless
        };
        let raw_mouse = native_pads
            && setting(MOUSE_RAW_KEY)
                .and_then(|value| value.as_bool())
                .unwrap_or(true);
        // The gamepad backend is chosen first and the raw input thread started once, after it.
        let open = |gamepads| {
            RawInput::new(RawInputDesc {
                gamepads,
                ..RawInputDesc::default()
            })
        };
        let mut raw = open(gamepads);
        let mut pad_error = raw.backend_error().map(str::to_string);
        // macOS has no SDL backend yet (PLAT-13): gilrs runs there. Linux and Windows have no
        // fallback since PLAT-11, so SDL failing leaves gamepads off with its reason.
        if cfg!(target_os = "macos")
            && gamepads == GamepadBackend::Native
            && raw.gamepad_backend() == GamepadBackend::Headless
        {
            drop(raw);
            raw = open(GamepadBackend::Gilrs);
            if let Some(gilrs) = raw.backend_error() {
                pad_error = Some(format!("{}; gilrs: {gilrs}", pad_error.unwrap_or_default()));
            }
        }
        if raw_mouse {
            raw.start_raw_mouse();
        }
        Self {
            raw,
            pad_error,
            runtime: InputRuntime::new(map),
            bridge: UiInputBridge::new(PLAYER),
            actions: ids,
            replay: None,
        }
    }

    /// Feeds `recording` from the next frame on, one sample a frame, in place of the devices;
    /// past its end each frame feeds nothing, `FIXED_STEP_NS` after the last. A recording made
    /// with the same actions and contexts gives the same actions on the same frames.
    pub fn replay(&mut self, recording: InputRecording) {
        self.replay = Some(Replay {
            recording,
            next: 0,
            last_ns: None,
        });
    }

    /// Whether a replay is feeding input.
    pub fn replaying(&self) -> bool {
        self.replay.is_some()
    }

    /// The seconds the next replayed frame lasts: the gap between its sample and the one
    /// before, so a replay steps as the recorded run did, or the fixed step at the first sample
    /// and past the end. `None` without a replay.
    pub fn replay_dt(&self) -> Option<f32> {
        let replay = self.replay.as_ref()?;
        let samples = &replay.recording.samples;
        let step = FIXED_STEP_NS as f32 * 1e-9;
        Some(match (replay.next, samples.get(replay.next)) {
            (next, Some(sample)) if next > 0 => {
                sample.now_ns.saturating_sub(samples[next - 1].now_ns) as f32 * 1e-9
            }
            _ => step,
        })
    }

    /// Starts recording what every frame samples, for [`Self::take_recording`].
    pub fn record(&mut self) {
        self.runtime.recorder.start(0, 0);
    }

    /// The recording [`Self::record`] started, ended.
    pub fn take_recording(&mut self) -> Option<InputRecording> {
        self.runtime.recorder.stop()
    }

    /// Why SDL gamepads are not running, when they are not (on macOS gilrs may be running
    /// instead: [`Self::pad_backend`]).
    pub fn pad_error(&self) -> Option<&str> {
        self.pad_error.as_deref()
    }

    /// The gamepad backend that runs.
    pub fn pad_backend(&self) -> GamepadBackend {
        self.raw.gamepad_backend()
    }

    /// Why the raw input thread is not reading the mouse, when it was asked to.
    pub fn raw_mouse_error(&self) -> Option<&str> {
        self.raw.raw_mouse_error()
    }

    pub fn push(&mut self, event: RawInputEvent) {
        self.raw.push(event);
    }

    /// Sets the game's on-screen touch controls (INPUT-19), in window pixels, the cursor's
    /// space: a game sets them again when the window resizes, and binds
    /// `Control::TouchStick`, `TouchButton` and `TouchAim` to them in its contexts. Whether
    /// they take fingers is the player's `input.touch_controls` (automatic: once the last
    /// pointer used was a finger).
    pub fn set_touch_layout(&mut self, layout: TouchLayout) {
        self.runtime.map.set_touch_layout(layout);
    }

    /// The touch controls as they stand, for the game to draw: whether they show, each stick's
    /// base, knob and facing, and each button's press and aim.
    pub fn touch_view(&self) -> TouchView {
        self.runtime.map.touch_view(PLAYER)
    }

    /// Hides or shows one button of the touch layout (INPUT-20): a hidden button takes no
    /// fingers and its view says `hidden`, so neither drawing path draws it.
    pub fn set_touch_button_hidden(&mut self, button: TouchButtonId, hidden: bool) {
        self.runtime.map.set_touch_button_hidden(button, hidden);
    }

    /// What moved the cursor last: the mouse, or the first finger on a touch screen, which
    /// moves the cursor and presses the left button (PLAT-37). A game shows touch hints or
    /// on-screen controls by it.
    pub fn pointer_kind(&self) -> PointerKind {
        self.raw.pointer_kind()
    }

    /// Samples devices for this frame. With a menu open the menu context takes everything.
    /// A replay feeds its next sample instead.
    pub fn sample(&mut self, menu_open: bool) {
        self.bridge.sync(&mut self.runtime.map, menu_open);
        let Some(replay) = &mut self.replay else {
            self.runtime.sample(&mut self.raw, now_ns());
            return;
        };
        match replay.recording.samples.get(replay.next) {
            Some(sample) => {
                self.runtime
                    .feed(&sample.devices, &sample.events, sample.now_ns);
                replay.last_ns = Some(sample.now_ns);
                replay.next += 1;
            }
            None => {
                let now = replay.last_ns.map_or(0, |t| t + FIXED_STEP_NS);
                self.runtime.feed(&[], &[], now);
                replay.last_ns = Some(now);
            }
        }
    }

    pub fn map(&self) -> &ActionMap {
        &self.runtime.map
    }

    /// The game's own actions, without the menus', as [`InputDesc::actions`] lists them.
    pub fn game_actions(&self) -> &[ActionId] {
        &self.actions
    }

    /// The menus' input this frame.
    pub fn ui_frame(&mut self, dt: f32) -> UiFrameInput {
        self.bridge.frame(&self.runtime.map, dt)
    }

    /// The device family the player used last, for prompt labels.
    pub fn family(&self) -> DeviceFamily {
        self.runtime
            .devices
            .last_kind(PLAYER)
            .map_or(DeviceFamily::KeyboardMouse, DeviceFamily::of_kind)
    }

    /// The make of the pad the player used last, for its button names and pictures:
    /// `PadMake::Generic` on keyboard and mouse, and for a pad that does not say.
    pub fn pad_make(&self) -> PadMake {
        self.runtime.devices.last_make(PLAYER)
    }

    /// The label of an action's control for the device family in use, such as `Space` or `A`:
    /// the control the player reaches it with under a stick swap or a one-handed layout
    /// (INPUT-21), such as `LeftShoulder + DPadUp`.
    pub fn label(&self, action: InputAction) -> String {
        let controls = self.runtime.map.bindings_for(PLAYER, action.id);
        let family = self.family();
        controls
            .iter()
            .find(|c| c.family() == family)
            .or_else(|| controls.first())
            .map(|c| {
                self.runtime
                    .map
                    .reached_by(PLAYER, c)
                    .label_for(self.pad_make())
            })
            .unwrap_or_default()
    }
}
