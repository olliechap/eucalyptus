//! The player's input: raw devices, the game's action map, the menu bridge and prompt labels.

use euc_input::{
    ActionId, ActionMap, DeviceFamily, InputAction, InputContext, InputRuntime, PlayerSlot,
};
use euc_platform::{now_ns, GamepadBackend, RawInput, RawInputDesc, RawInputEvent, MOUSE_RAW_KEY};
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
    /// Why SDL gamepads did not start, kept across the gilrs fallback.
    pad_error: Option<String>,
}

impl Input {
    /// Input for `desc`, with native gamepads or, with `native_pads` false, a headless backend
    /// (screenshot runs and tests). Native gamepads are SDL3 (PLAT-10); when SDL cannot start, or
    /// is not built for this OS (macOS, PLAT-13), the client falls back to gilrs until PLAT-11, and
    /// [`Self::pad_error`] keeps SDL's reason.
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
        if gamepads == GamepadBackend::Native && raw.gamepad_backend() == GamepadBackend::Headless {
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
        }
    }

    /// Why SDL gamepads are not running, when they are not (gilrs may be running instead:
    /// [`Self::pad_backend`]).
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

    /// Samples devices for this frame. With a menu open the menu context takes everything.
    pub fn sample(&mut self, menu_open: bool) {
        self.bridge.sync(&mut self.runtime.map, menu_open);
        self.runtime.sample(&mut self.raw, now_ns());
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

    /// The label of an action's control for the device family in use, such as `Space` or `A`.
    pub fn label(&self, action: InputAction) -> String {
        let controls = self.runtime.map.bindings_for(PLAYER, action.id);
        match euc_ui::control_label(&controls, self.family()) {
            euc_ui::TextSource::Raw(s) => s,
            euc_ui::TextSource::Loc(..) => String::new(),
        }
    }
}
