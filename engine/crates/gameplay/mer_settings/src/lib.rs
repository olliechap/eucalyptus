//! `mer_settings`: the player's settings.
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
//! - The menu model lists the rows the engine reads, page by page, with `LocKey` names. The
//!   game draws it with UI widgets; this crate has no edge to the UI runtime.
//! - The phase 1 volume and binding files are imported once.

#![forbid(unsafe_code)]

mod document;
mod gpu;
mod menu;
mod probe;
mod store;

pub use document::{
    LoadReport, MachineSettings, ProbeCache, ProfileSettings, MACHINE_FILE, PROFILE_FILE,
    SCHEMA_VERSION,
};
pub use gpu::{adapter_facts, adapter_facts_with, facts_from_info};
pub use menu::{
    build_menu, row_keys, search, source_strings, MenuOptions, MenuPage, MenuRow, Page, RowOption,
    RowState, RowWidget,
};
pub use mer_reflect::settings::{Tier, PRESET_KEY};
pub use mer_rhi::{TimedPass, TimedPassDesc};
pub use probe::{recommend, timed_tier, AdapterCaps, AdapterFacts, AdapterKind, VENDOR_APPLE};
pub use store::{
    safe_video_values, write_cvar, DisplayChange, ImportReport, P1Files, QualityPreset,
    SettingsStore, BRIGHTNESS_KEY, CONFIRM_TIMEOUT_KEY, P1_VOLUME_KEYS, PRESENT_MODE_KEY,
    QUALITY_PRESET_KEY, SAFE_VIDEO_KEY,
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
}
