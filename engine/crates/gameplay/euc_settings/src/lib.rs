//! `euc_settings`: the player's settings.
//!
//! Two documents, saved as versioned RON through the platform file layer: the machine
//! document (display, graphics, the GPU probe) and the profile document (controls, audio,
//! interface, bindings). Both hold only values that differ from their defaults.
//!
//! Rows come from the settings catalogue: every setting a module declares with `player` set.
//! The store resolves defaults, the preset and saved values, and writes the result to cvars
//! named by key ([`SettingsStore::apply_cvars`]). Nothing here scales anything itself; the
//! owning module reads its cvar.
//!
//! - Presets Low to Ultra come from each row's `tiers`. Editing a tiered row stores the rows
//!   one by one and the preset reads Custom.
//! - Display changes stage, count down `settings.confirm_timeout_s`, and revert unless
//!   confirmed. Safe video boots windowed 1280x720 at Low with vsync on.
//! - The GPU probe turns adapter facts (memory, kind, caps and the time of the RHI's canned
//!   timed pass) into a recommended preset and caches it with the GPU's name, so the pass runs
//!   once per GPU. With no adapter it is skipped.
//! - The menu model lists the rows the engine reads, page by page, with `LocKey` names.
//! - [`PlayerSettings`] is the menu as a game shows it: the engine's player rows (built in)
//!   and any the game registers, narrowed to the rows the game honours, with the display rows a
//!   monitor offers, volumes as 0 to 100 and the preset's Custom and Recommended notes.
//!   [`SettingsScreen`] draws it with `euc_ui` widgets on a menu screen any game can open from
//!   its menus; the game supplies its class names ([`ScreenStyle`]) and any rows of its own.
//! - Session locks ([`SessionLocks`]) pin, narrow or forbid rows for the length of a session; the
//!   rows stay on screen greyed with the reason and the player's own values stay saved. With the
//!   `post` feature, a post profile's rules become locks with `SessionLocks::from_post_rules`.
//! - The Controls page lists the game's actions with two keyboard slots and a gamepad slot
//!   ([`PlayerSettings::binding_rows`]) and rebinds them through input's listen mode, with a
//!   swap offered on a conflict; a lock on [`BINDINGS_LOCK_KEY`] keeps the bindings.
//! - Mouse look in centimetres per turn and DPI ([`LookUnits`]).
//! - The profile roams with the account (`settings.roaming`): [`SettingsStore::export_roaming`]
//!   and [`SettingsStore::import_roaming`], newest category wins, machine rows never travel.
//! - Each commit publishes the allow-listed [`SettingsApplied`] props for telemetry.
//! - The phase 1 volume and binding files are imported once.
//!
//! A game's Settings screen, in outline:
//!
//! ```no_run
//! use euc_settings::{PlayerSettings, PlayerSettingsDesc, ScreenEffect, ScreenStyle, SettingsScreen};
//! use euc_ui::{UiFrameInput, ReactiveCx, UiRootDesc, UiTree};
//!
//! let (mut settings, _report) =
//!     PlayerSettings::open(PlayerSettingsDesc::rows(&["snd.master_db", "ui.scale"]), None);
//! let mut ui = UiTree::new(UiRootDesc::default());
//! ui.add_style_sheet(euc_settings::SCREEN_STYLE).unwrap();
//! let mut screen = SettingsScreen::new(ScreenStyle::default());
//! let mut cx = ReactiveCx::new();
//! let mut page = None;
//! // Each frame while Settings is open:
//! let state = settings.screen_state(page, &[], [Default::default(); 2]);
//! screen.show(&mut ui, &state).unwrap();
//! for command in ui.update(&mut cx, &UiFrameInput::default()).commands {
//!     let Some(command) = screen.command(&command) else { continue };
//!     match settings.run(command, state.view.page, &[]).unwrap() {
//!         ScreenEffect::Page(p) => page = Some(p),
//!         ScreenEffect::Changed => { /* apply the settings to the renderer, mixer and input */ }
//!         ScreenEffect::Display(_mode) => { /* apply the mode to the window */ }
//!         ScreenEffect::Leave(_mode) => screen.close(&mut ui),
//!         // With the game's action map: `start_rebind`, then `poll_rebind` each frame.
//!         ScreenEffect::Rebind(_slot) => {}
//!         ScreenEffect::Conflict(_choice) => { /* answer_conflict */ }
//!         ScreenEffect::None => {}
//!     }
//! }
//! ```

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod auto_quality;
mod controls;
mod document;
#[cfg(feature = "tools")]
pub mod engine_catalogue;
mod first_launch;
mod game_values;
mod gpu;
mod locks;
mod look;
mod menu;
mod player;
mod probe;
mod screen;
mod store;

#[cfg(feature = "tools")]
pub use agent_surface::SettingsSurface;
pub use auto_quality::{
    AutoQuality, FrameTime, GpuPace, QualityLadder, QualityNote, QualityStep, StepChange,
    AUTO_QUALITY_FPS_KEY, AUTO_QUALITY_KEY,
};
pub use controls::{
    BindingCell, BindingRow, BindingSlot, RebindProgress, BINDINGS_LOCK_KEY, GAMEPAD_SLOTS,
    KEYBOARD_SLOTS, MAX_GAMEPAD_SLOTS,
};
pub use document::{
    LoadReport, MachineSettings, ProbeCache, ProfileSettings, MACHINE_FILE, PROFILE_FILE,
    SCHEMA_VERSION,
};
pub use euc_reflect::settings::{Tier, PRESET_KEY};
pub use euc_rhi::{TimedPass, TimedPassDesc};
pub use first_launch::{
    apply_brightness, BrightnessPattern, FirstLaunchCard, PATTERN_HIDDEN, PATTERN_VISIBLE,
};
pub use game_values::GameValues;
pub use gpu::{
    adapter_facts, adapter_facts_with, facts_from_info, start_device_facts,
    start_device_facts_with, PendingFacts, PROBE_GIVE_UP_POLLS,
};
pub use locks::{LockRule, SessionLock, SessionLocks};
pub use look::{
    cm_from_degrees_per_count, counts_per_turn, degrees_per_count, LookUnits, AIM_RATIO_KEY,
    CM_PER_360_KEY, CM_PER_INCH, DPI_KEY, MONITOR_MATCH_KEY,
};
pub use menu::{
    build_menu, row_keys, search, source_strings, MenuOptions, MenuPage, MenuRow, Page, RowOption,
    RowState, RowWidget,
};
pub use player::{
    db_to_percent, device_facts, engine_modules, known_facts, percent_to_db, renderer_tier,
    FrameCap, PlayerSettings, PlayerSettingsDesc, PlayerValues, RowControl, RowInput, ScreenEffect,
    SettingsApplied, SettingsView, ViewRow, ENGINE_SETTINGS, HDR_KEYS,
};
pub use probe::{
    is_phone, recommend, timed_tier, AdapterCaps, AdapterFacts, AdapterKind, INTEGRATED_MEDIUM_US,
    VENDOR_APPLE,
};
pub use screen::{
    ScreenCommand, ScreenState, ScreenStyle, SettingsScreen, BACK_ID, KEEP_ID, REVERT_ID,
    SCREEN_STRINGS, SCREEN_STYLE,
};
pub use store::{
    safe_video_values, write_cvar, DisplayChange, ImportReport, P1Files, QualityPreset,
    RoamingProfile, RoamingReport, SettingsStore, BINDINGS_CATEGORY, BRIGHTNESS_KEY,
    CONFIRM_TIMEOUT_KEY, P1_VOLUME_KEYS, PACING_HZ_KEY, PACING_KEY, PRESENT_MODE_KEY,
    QUALITY_PRESET_KEY, ROAMING_KEY, SAFE_VIDEO_KEY,
};

/// Errors at the crate boundary.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum SettingsError {
    #[error("unknown setting {0}")]
    Unknown(String),
    #[error("{0} is not a player setting")]
    NotPlayer(String),
    #[error("{key}: {message}")]
    Invalid { key: String, message: String },
    #[error("{0} is a display setting: stage it and confirm")]
    NeedsConfirm(String),
    #[error("no display change is waiting")]
    NoDisplayChange,
    #[error("{path}: {message}")]
    Io { path: String, message: String },
    #[error("{path}: {message}")]
    Parse { path: String, message: String },
    #[error("{path}: schema version {found} is newer than {supported}")]
    NewerSchema {
        path: String,
        found: u32,
        supported: u32,
    },
    #[error("cvar {key}: {message}")]
    CVar { key: String, message: String },
    #[error("{key} is locked for this session")]
    Locked {
        key: String,
        /// The reason the mode gave, for the screen.
        reason: euc_reflect::LocKey,
    },
    #[error("profile roaming is off (settings.roaming)")]
    RoamingOff,
}
