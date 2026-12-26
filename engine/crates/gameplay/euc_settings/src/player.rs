//! The player's settings as a game shows them: the engine's player rows and any the game
//! registers, narrowed to the rows the game honours, and the view the Settings screen
//! ([`crate::SettingsScreen`]) draws.
//!
//! A row is shown only when it would change something: the monitor row with more than one
//! monitor, the resolution row in a window or exclusive fullscreen, the refresh row in exclusive
//! fullscreen when the monitor offers more than one rate. Display rows stage a change the player
//! keeps or that reverts after `settings.confirm_timeout_s`; every other row applies and saves
//! as it changes.

use std::path::Path;

use euc_input::{DeviceFamily, InputRuntime, InputTuning, StickPreview};
use euc_math::Vec2;
use euc_platform::{
    DisplaySettings, MonitorInfo, Side, WindowMode, MONITOR_KEY, REFRESH_KEY, RESOLUTION_KEY,
    WINDOW_MODE_KEY,
};
use euc_reflect::settings::{
    Catalogue, Kind, ModuleSettings, Resolved, Setting, SettingValue, Tier,
};
use euc_reflect::{CVarRegistry, LocKey};
use euc_rhi::Device;
use euc_ui::{LocArg, SubtitleSettings, TextSource, UiSettings};

use crate::document::LoadReport;
use crate::game_values::GameValues;
use crate::locks::{LockRule, SessionLocks};
use crate::look::{LookUnits, CM_PER_360_KEY, DPI_KEY};
use crate::menu::{build_menu, source_strings, MenuOptions, MenuRow, Page, RowWidget};
use crate::probe::{AdapterFacts, AdapterKind};
use crate::screen::{ScreenCommand, ScreenState, SCREEN_STRINGS};
use crate::store::{QualityPreset, SettingsStore, QUALITY_PRESET_KEY};
use crate::SettingsError;

/// The engine's settings files that hold player rows, built in so a packaged game needs no
/// docs. A test checks the list against every `.settings.ron` with a player row.
pub const ENGINE_SETTINGS: [&str; 19] = [
    include_str!("../../../../../docs/game-engine/modules/audio/audio-engine.settings.ron"),
    include_str!(
        "../../../../../docs/game-engine/modules/build-ops/telemetry-liveops.settings.ron"
    ),
    include_str!("../../../../../docs/game-engine/modules/core/platform.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/core/runtime-kernel.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/game-ai/behavior.settings.ron"),
    include_str!(
        "../../../../../docs/game-engine/modules/gameplay/gameplay-framework.settings.ron"
    ),
    include_str!("../../../../../docs/game-engine/modules/gameplay/input.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/gameplay/player-settings.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/gameplay/ui-runtime.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/networking/online-services.settings.ron"),
    include_str!(
        "../../../../../docs/game-engine/modules/rendering/character-rendering.settings.ron"
    ),
    include_str!("../../../../../docs/game-engine/modules/rendering/environment.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/geometry.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/lighting-gi.settings.ron"),
    include_str!(
        "../../../../../docs/game-engine/modules/rendering/materials-shaders.settings.ron"
    ),
    include_str!("../../../../../docs/game-engine/modules/rendering/post-upscaling.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/rhi.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/vfx.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/world/terrain-foliage.settings.ron"),
];

/// The HDR output rows, shown only when the display reports HDR
/// ([`PlayerSettings::set_display_hdr`]): the output mode, then its calibration.
pub const HDR_KEYS: [&str; 3] = [
    "r.post.hdr_mode",
    "r.post.paper_white",
    "r.post.hdr_peak_nits",
];

/// The engine's modules with player rows ([`ENGINE_SETTINGS`]).
pub fn engine_modules() -> Vec<ModuleSettings> {
    ENGINE_SETTINGS
        .iter()
        .filter_map(|text| ModuleSettings::from_ron(text).ok())
        .collect()
}

/// What a game shows on its Settings screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerSettingsDesc {
    /// The rows the game honours, in the order its pages show them. A row the engine does not
    /// read yet (not `live`) stays hidden even when it is listed. Empty shows every live player
    /// row, in catalogue order.
    pub rows: Vec<String>,
    /// The game's own settings, in the `.settings.ron` format: rows it registers and applies
    /// itself. They join the engine's catalogue; list their keys in `rows` to show them.
    pub modules: Vec<ModuleSettings>,
    /// The game's saved values (its `config/<module>.ron`, SET-11): rows with no player scope
    /// take them, and player rows with no tiers start at them. Empty: every row starts at its
    /// default. See [`crate::SettingsStore::set_game_values`].
    pub game_values: GameValues,
    /// Gamepad slots per action on the Controls page: 1 when 0, at most
    /// [`crate::MAX_GAMEPAD_SLOTS`]. A game that binds two buttons to one action asks for 2 (SET-23).
    pub gamepad_slots: u8,
}

impl PlayerSettingsDesc {
    /// Shows `rows`, in that order, from the engine's catalogue.
    pub fn rows(rows: &[&str]) -> Self {
        Self {
            rows: rows.iter().map(|r| r.to_string()).collect(),
            modules: Vec::new(),
            game_values: GameValues::new(),
            gamepad_slots: 0,
        }
    }

    /// Shows `slots` gamepad slots per action on the Controls page, each rebound on its own.
    pub fn with_gamepad_slots(mut self, slots: u8) -> Self {
        self.gamepad_slots = slots;
        self
    }

    /// The game's saved values, usually from [`crate::game_values!`].
    pub fn with_game_values(mut self, values: GameValues) -> Self {
        self.game_values = values;
        self
    }

    /// Adds a settings module of the game's own.
    pub fn with_module(mut self, module: ModuleSettings) -> Self {
        self.modules.push(module);
        self
    }
}

/// The probe's facts for `device`: the RHI's adapter info and the engine's canned timed pass
/// ([`crate::adapter_facts`]). `None` when the probe could not tell this GPU apart: a hardware
/// GPU the RHI reports no video memory for whose timed pass did not run, which the probe would
/// read as a middling card.
pub fn device_facts(device: &Device) -> Option<AdapterFacts> {
    known_facts(crate::gpu::adapter_facts(device))
}

/// `facts` when the probe can rank the GPU from them (see [`device_facts`]).
pub fn known_facts(facts: AdapterFacts) -> Option<AdapterFacts> {
    let told = facts.kind == AdapterKind::Software || facts.vram_mb > 0 || facts.pass_us.is_some();
    told.then_some(facts)
}

/// The renderer's quality tier for a preset.
pub fn renderer_tier(tier: Tier) -> euc_renderer::QualityTier {
    match tier {
        // The renderer has no tier below Low; Phone's own values reach it as settings
        // ([`PlayerSettings::value`]).
        Tier::Phone | Tier::Low => euc_renderer::QualityTier::Low,
        Tier::Medium => euc_renderer::QualityTier::Medium,
        Tier::High => euc_renderer::QualityTier::High,
        Tier::Ultra => euc_renderer::QualityTier::Ultra,
    }
}

/// The settings in force at one moment ([`PlayerSettings::values`]).
pub struct PlayerValues<'a> {
    settings: &'a PlayerSettings,
    resolved: Resolved,
}

impl PlayerValues<'_> {
    /// [`PlayerSettings::value`].
    pub fn get(&self, key: &str) -> Option<SettingValue> {
        let setting = self.setting(key)?;
        if setting.phone.is_some() && self.resolved.tier == Some(Tier::Phone) {
            self.give(key);
        }
        (setting.player.is_none() || self.settings.honours(key) || self.settings.given(key))
            .then(|| self.in_force(key))
            .flatten()
    }

    /// Notes that the owner of `key`, a row the game may not show, was given a value: from now on
    /// it always gets one ([`PlayerSettings::value`]).
    pub(crate) fn give(&self, key: &str) {
        if !self.settings.honours(key) && !self.settings.given(key) {
            let mut given = self
                .settings
                .given
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            given.insert(key.into());
        }
    }

    pub(crate) fn locks(&self) -> &crate::SessionLocks {
        self.settings.store.locks()
    }

    /// The value of a row whether or not the game shows it: what its owner runs on.
    pub fn in_force(&self, key: &str) -> Option<SettingValue> {
        self.resolved.get(key).cloned()
    }

    pub(crate) fn setting(&self, key: &str) -> Option<&Setting> {
        self.settings.store.catalogue().setting(key)
    }
}

/// A row's control on the Settings screen.
#[derive(Clone, Debug, PartialEq)]
pub enum RowControl {
    Toggle(bool),
    Slider {
        value: f32,
        min: f32,
        max: f32,
        step: f32,
    },
    Choice {
        options: Vec<TextSource>,
        index: usize,
    },
}

impl RowControl {
    /// The control with its value left out: what has to match for a row to change in place.
    fn kind(&self) -> RowControl {
        match self {
            RowControl::Toggle(_) => RowControl::Toggle(false),
            RowControl::Slider { min, max, step, .. } => RowControl::Slider {
                value: 0.0,
                min: *min,
                max: *max,
                step: *step,
            },
            RowControl::Choice { options, .. } => RowControl::Choice {
                options: options.clone(),
                index: 0,
            },
        }
    }
}

/// How a control's value becomes the setting's.
#[derive(Clone, Debug, PartialEq)]
enum Mapping {
    /// The toggle or slider value is the setting (rounded for whole-number rows).
    Plain { int: bool },
    /// A 0 to 100 slider stored as dB: gain is (percent / 100)², 0 is silence.
    Percent,
    /// The choice's index picks one of these.
    Values(Vec<SettingValue>),
}

/// What a row's control sent back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RowInput {
    Bool(bool),
    Float(f32),
    Index(usize),
}

/// One row as the Settings screen draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewRow {
    pub key: String,
    pub name: LocKey,
    pub control: RowControl,
    /// A line under the row: Custom and Recommended on the preset row.
    pub note: Option<TextSource>,
    /// Dead-zone rows show this stick in the visualiser.
    pub stick: Option<Side>,
    /// A session lock pins the row: it is drawn greyed and takes no input; its note is the
    /// lock's reason.
    pub locked: bool,
    mapping: Mapping,
}

impl ViewRow {
    /// The setting value for what the control sent.
    pub fn value_of(&self, input: RowInput) -> Option<SettingValue> {
        match (&self.mapping, input) {
            (Mapping::Plain { .. }, RowInput::Bool(on)) => Some(SettingValue::Bool(on)),
            (Mapping::Plain { int: true }, RowInput::Float(v)) => {
                Some(SettingValue::Int(v.round() as i64))
            }
            (Mapping::Plain { int: false }, RowInput::Float(v)) => {
                Some(SettingValue::Float(round_to(f64::from(v), 1e-4)))
            }
            (Mapping::Percent, RowInput::Float(v)) => Some(SettingValue::Float(percent_to_db(v))),
            (Mapping::Values(values), RowInput::Index(i)) => values.get(i).cloned(),
            _ => None,
        }
    }
}

/// The Settings screen: the pages that have rows, the page open and its rows.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsView {
    pub pages: Vec<Page>,
    pub page: Page,
    pub rows: Vec<ViewRow>,
    /// A display change is on screen and waits for Keep.
    pub confirming: bool,
    /// The Controls page's binding rows, which the game fills from its action map
    /// ([`PlayerSettings::binding_rows`]); empty on other pages.
    pub bindings: Vec<crate::controls::BindingRow>,
}

impl SettingsView {
    /// Whether `other` draws the same tabs, rows, controls and notes, so that only values
    /// differ and the screen can change them in place, keeping its scroll and focus.
    pub fn same_layout(&self, other: &SettingsView) -> bool {
        self.pages == other.pages
            && self.page == other.page
            && self.confirming == other.confirming
            && self.rows.len() == other.rows.len()
            && self.rows.iter().zip(&other.rows).all(|(a, b)| {
                a.key == b.key
                    && a.note == b.note
                    && a.stick == b.stick
                    && a.locked == b.locked
                    && a.control.kind() == b.control.kind()
            })
            && self.bindings.len() == other.bindings.len()
            && self.bindings.iter().zip(&other.bindings).all(|(a, b)| {
                a.action == b.action
                    && a.note == b.note
                    && a.locked == b.locked
                    && a.conflict == b.conflict
                    && a.cells.len() == b.cells.len()
            })
    }
}

/// What the game does after [`PlayerSettings::run`].
#[derive(Clone, Debug, PartialEq)]
pub enum ScreenEffect {
    /// Nothing more to do.
    None,
    /// Show this page.
    Page(Page),
    /// A row changed and was saved: apply the settings again.
    Changed,
    /// Apply this display mode to the window now: a staged change, or the kept mode back.
    Display(DisplaySettings),
    /// Leave the Settings screen, applying this display mode first when there is one (a change
    /// that was not kept goes back).
    Leave(Option<DisplaySettings>),
    /// Listen for a control for this slot: [`PlayerSettings::start_rebind`] with the action map.
    Rebind(crate::controls::BindingSlot),
    /// Settle the conflict: [`PlayerSettings::answer_conflict`] with the action map.
    Conflict(euc_input::ConflictChoice),
}

fn round_to(v: f64, step: f64) -> f64 {
    (v / step).round() * step
}

/// A volume slider's percent as the stored dB: 40 log10(percent / 100), and -100 dB at 0.
pub fn percent_to_db(percent: f32) -> f64 {
    let p = f64::from(percent.clamp(0.0, 100.0));
    if p < 0.5 {
        -100.0
    } else {
        round_to(40.0 * (p / 100.0).log10(), 0.01)
    }
}

/// The percent a stored dB shows as, to the slider's step.
pub fn db_to_percent(db: f64) -> f32 {
    if db <= -99.5 {
        return 0.0;
    }
    let p = 100.0 * 10f64.powf(db / 40.0);
    ((p / 5.0).round() * 5.0).clamp(0.0, 100.0) as f32
}

fn is_display(key: &str) -> bool {
    [WINDOW_MODE_KEY, MONITOR_KEY, RESOLUTION_KEY, REFRESH_KEY].contains(&key)
}

/// Slider steps the menu uses, where the catalogue's hundredths are too fine.
fn slider_step(key: &str, min: f64, max: f64) -> f64 {
    match key {
        "ui.scale" => 0.1,
        "input.pad.look_deg_per_s" => 10.0,
        "input.haptics.vibration" | SubtitleSettings::SIZE | SubtitleSettings::BACKGROUND => 10.0,
        k if k.starts_with("input.pad.") => 0.01,
        _ => ((max - min) / 20.0).max(f64::EPSILON),
    }
}

/// The monitor the display rows describe: the named one, else the first.
fn monitor_of<'a>(monitors: &'a [MonitorInfo], name: &str) -> Option<&'a MonitorInfo> {
    monitors
        .iter()
        .find(|m| !name.is_empty() && m.name == name)
        .or_else(|| monitors.first())
}

/// The sizes a monitor offers, largest first.
fn sizes(monitor: &MonitorInfo) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = monitor.modes.iter().map(|m| (m.width, m.height)).collect();
    if out.is_empty() {
        out.push((monitor.width, monitor.height));
    }
    out.sort_by_key(|a| std::cmp::Reverse((a.0 * a.1, a.0)));
    out.dedup();
    out
}

/// The refresh rates (Hz, whole) a monitor offers at a size, highest first.
fn refreshes(monitor: &MonitorInfo, size: (u32, u32)) -> Vec<u32> {
    let mut out: Vec<u32> = monitor
        .modes
        .iter()
        .filter(|m| (m.width, m.height) == size)
        .map(|m| (m.refresh_mhz + 500) / 1000)
        .collect();
    out.sort_by(|a, b| b.cmp(a));
    out.dedup();
    out
}

/// The player's settings for a game: the store, the rows the game honours and the cvars they
/// are written to.
pub struct PlayerSettings {
    pub store: SettingsStore,
    rows: Vec<String>,
    cvars: CVarRegistry,
    pub(crate) rebinding: Option<crate::controls::Rebinding>,
    pub(crate) gamepad_slots: u8,
    /// The make of the player's pad, for the letters the Controls page shows
    /// (`InputRuntime`'s `devices.last_make`). The client keeps it.
    pub pad_make: euc_platform::PadMake,
    display_hdr: bool,
    /// Rows the game does not show that their owners were given values for, by the Phone preset
    /// or an automatic quality step. A lock because reading a value adds to it.
    given: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl PlayerSettings {
    /// Opens the two documents in `dir` (the player's save folder), or keeps them in memory with
    /// `None` (a screenshot run or a test, which uses the defaults and saves nothing).
    pub fn open(desc: PlayerSettingsDesc, dir: Option<&Path>) -> (Self, LoadReport) {
        let mut modules = engine_modules();
        modules.extend(desc.modules);
        let catalogue = Catalogue::new(modules);
        let (mut store, mut report) = match dir {
            Some(dir) => SettingsStore::open(catalogue, dir),
            None => (SettingsStore::new(catalogue), LoadReport::default()),
        };
        // Checked once, here: what a game may not save is dropped and reported.
        report.game_values = store.set_game_values(desc.game_values.values());
        (
            Self {
                store,
                rows: desc.rows,
                cvars: CVarRegistry::new(),
                rebinding: None,
                gamepad_slots: desc.gamepad_slots.clamp(1, crate::MAX_GAMEPAD_SLOTS),
                pad_make: Default::default(),
                display_hdr: false,
                given: Default::default(),
            },
            report,
        )
    }

    /// The rows the game honours; empty means every live player row.
    pub fn rows(&self) -> &[String] {
        &self.rows
    }

    /// Whether a row the game does not show has been given a value ([`PlayerValues::give`]).
    fn given(&self, key: &str) -> bool {
        let given = self.given.lock().unwrap_or_else(|e| e.into_inner());
        given.contains(key)
    }

    fn honours(&self, key: &str) -> bool {
        self.rows.is_empty() || self.rows.iter().any(|r| r == key)
    }

    /// The English text of the screen and of every row (names, help and options), to put under
    /// the game's own strings: a game string with the same id wins.
    pub fn strings(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = SCREEN_STRINGS
            .iter()
            .map(|(id, text)| (id.to_string(), text.to_string()))
            .collect();
        out.extend(source_strings(self.store.catalogue()));
        out
    }

    /// First launch: the probe recommends a preset for this GPU and the game starts on it. With
    /// no facts (the probe cannot tell this GPU apart) the preset stays at its default.
    pub fn first_launch(
        &mut self,
        facts: Option<&AdapterFacts>,
    ) -> Result<Option<Tier>, SettingsError> {
        match facts {
            Some(facts) => self.store.first_launch(facts).map(Some),
            None => Ok(None),
        }
    }

    /// [`crate::SettingsStore::first_launch_since`] through the player's settings (SET-15): the preset
    /// only when the player chose none since `since`; the recommendation is recorded either way.
    pub fn first_launch_since(
        &mut self,
        facts: Option<&AdapterFacts>,
        since: u64,
    ) -> Result<Option<(Tier, bool)>, SettingsError> {
        match facts {
            Some(facts) => self.store.first_launch_since(facts, since).map(Some),
            None => Ok(None),
        }
    }

    /// The GPU's recommended preset, once probed: a mark on the preset row, not a preset.
    pub fn recommended(&self) -> Option<Tier> {
        self.store.recommended()
    }

    /// [`crate::SettingsStore::quality_edits`]: changes to the preset or a tiered row this session.
    pub fn quality_edits(&self) -> u64 {
        self.store.quality_edits()
    }

    /// The first-launch card while it is pending (SET-03), with the game's photosensitivity
    /// line.
    pub fn first_launch_card(
        &self,
        photosensitivity: Option<LocKey>,
    ) -> Option<crate::FirstLaunchCard> {
        self.store.first_launch_card(photosensitivity)
    }

    /// Closes the first-launch card with the brightness the player picked.
    pub fn finish_first_launch(&mut self, brightness: f32) -> Result<(), SettingsError> {
        self.store.finish_first_launch(brightness)
    }

    /// The value of a row the game honours. Player rows it does not show read as unset, so
    /// their owners keep their own defaults. A row with no player scope is not a row of the
    /// Settings screen: it reads as the game's saved value, else its default, whether or not
    /// the game lists it (SET-11). At the Phone preset a hidden row with a phone value reads as
    /// that value, since no owner has defaults for a phone (SET-20); it reads as the preset's
    /// from then on, because an owner given no value keeps the one it has. Pass
    /// `|k| settings.value(k)` to a module's `from_settings` or `apply_settings`.
    pub fn value(&self, key: &str) -> Option<SettingValue> {
        self.values().get(key)
    }

    /// Every value of [`PlayerSettings::value`] worked out once, for reading many.
    pub fn values(&self) -> PlayerValues<'_> {
        PlayerValues {
            settings: self,
            resolved: self.store.resolved(),
        }
    }

    /// The preset in effect (its base when rows were edited).
    pub fn quality(&self) -> Tier {
        match self.store.preset() {
            QualityPreset::Tier(tier) | QualityPreset::Custom { base: tier } => tier,
        }
    }

    pub fn subtitles(&self) -> SubtitleSettings {
        SubtitleSettings::from_settings(|k| self.value(k))
    }

    /// The menus' and HUD's scale on top of the display's (`ui.scale`).
    pub fn ui_scale(&self) -> f32 {
        UiSettings::from_settings(|k| self.value(k)).scale
    }

    pub fn input_tuning(&self) -> InputTuning {
        self.store.input_tuning()
    }

    /// Writes the cvars and has input read its tuning and rumble strength from them.
    pub fn apply_input(&mut self, input: &mut InputRuntime) -> Result<(), SettingsError> {
        self.store.apply_input(&mut self.cvars, input).map(|_| ())
    }

    /// The dead-zone visualiser for one stick at its raw position.
    pub fn stick(&self, side: Side, raw: Vec2) -> StickPreview {
        self.store.dead_zone_preview(side, raw)
    }

    /// The display mode on screen: the staged one while it waits, else the kept one.
    pub fn display(&self) -> DisplaySettings {
        self.store
            .display_change()
            .map_or_else(|| self.store.confirmed_display(), |c| c.staged.clone())
    }

    /// Seconds before a staged display change reverts.
    pub fn confirm_left_s(&self) -> Option<f32> {
        self.store.display_change().map(|c| c.remaining_s.max(0.0))
    }

    /// Counts the display confirmation down; returns the mode to go back to when it runs out.
    pub fn tick(&mut self, dt_s: f32) -> Option<DisplaySettings> {
        self.store.tick_display(dt_s)
    }

    /// Keeps the staged display mode and saves it.
    pub fn keep_display(&mut self) -> Result<(), SettingsError> {
        self.store.confirm_display()
    }

    /// Drops the staged display mode; returns the kept one to apply again, if one was staged.
    pub fn revert_display(&mut self) -> Option<DisplaySettings> {
        self.store.cancel_display().ok()
    }

    /// Changes one row. A display row stages the change and returns the mode to apply now;
    /// every other row is saved and applies at once.
    pub fn edit(
        &mut self,
        row: &ViewRow,
        input: RowInput,
    ) -> Result<Option<DisplaySettings>, SettingsError> {
        if row.locked
            && let Some(lock) = self.store.locks().get(&row.key)
        {
            return Err(SettingsError::Locked {
                key: row.key.clone(),
                reason: lock.reason,
            });
        }
        let value = row.value_of(input).ok_or_else(|| SettingsError::Invalid {
            key: row.key.clone(),
            message: "not a value for this row".into(),
        })?;
        self.apply(&row.key, value)
    }

    /// Writes one row by key as the screen does: a display row is staged, and the caller applies
    /// the returned mode and confirms or reverts it; any other row is saved. Session locks apply
    /// to both, so a tool cannot write what the screen would refuse.
    pub fn apply(
        &mut self,
        key: &str,
        value: SettingValue,
    ) -> Result<Option<DisplaySettings>, SettingsError> {
        if is_display(key) {
            let setting = self
                .store
                .catalogue()
                .setting(key)
                .ok_or_else(|| SettingsError::Unknown(key.to_string()))?;
            let value = setting
                .kind
                .accept(&value)
                .map_err(|message| SettingsError::Invalid {
                    key: key.to_string(),
                    message,
                })?;
            self.store
                .locks()
                .check(key, &value)
                .map_err(|reason| SettingsError::Locked {
                    key: key.to_string(),
                    reason,
                })?;
            let current = self.display().to_settings();
            let staged = DisplaySettings::from_settings(|k| {
                if k == key {
                    Some(value.clone())
                } else {
                    current
                        .iter()
                        .find(|(name, _)| *name == k)
                        .map(|(_, v)| v.clone())
                }
            });
            return Ok(Some(self.store.stage_display(staged)));
        }
        self.store.set(key, value)?;
        Ok(None)
    }

    /// Carries out what the player did on the Settings screen, open on `page` for `monitors`.
    pub fn run(
        &mut self,
        command: ScreenCommand,
        page: Page,
        monitors: &[MonitorInfo],
    ) -> Result<ScreenEffect, SettingsError> {
        Ok(match command {
            ScreenCommand::Page(page) => ScreenEffect::Page(page),
            ScreenCommand::Edit { row, input } => {
                let view = self.view(Some(page), monitors);
                let Some(row) = view.rows.get(row) else {
                    return Ok(ScreenEffect::None);
                };
                match self.edit(row, input)? {
                    Some(display) => ScreenEffect::Display(display),
                    None => ScreenEffect::Changed,
                }
            }
            ScreenCommand::KeepDisplay => {
                self.keep_display()?;
                ScreenEffect::None
            }
            ScreenCommand::RevertDisplay => self
                .revert_display()
                .map_or(ScreenEffect::None, ScreenEffect::Display),
            ScreenCommand::Back => ScreenEffect::Leave(self.revert_display()),
            ScreenCommand::Rebind(at) => ScreenEffect::Rebind(at),
            ScreenCommand::Conflict(choice) => ScreenEffect::Conflict(choice),
        })
    }

    /// Whether a row would change anything here now.
    fn shown(&self, key: &str, monitors: &[MonitorInfo]) -> bool {
        let display = self.display();
        match key {
            MONITOR_KEY => monitors.len() > 1,
            RESOLUTION_KEY => display.mode != WindowMode::Borderless && !monitors.is_empty(),
            REFRESH_KEY => {
                display.mode == WindowMode::Exclusive
                    && monitor_of(monitors, &display.monitor).is_some_and(|m| {
                        let size = display.resolution.unwrap_or((m.width, m.height));
                        refreshes(m, size).len() > 1
                    })
            }
            k if HDR_KEYS.contains(&k) => self.display_hdr,
            _ => true,
        }
    }

    /// Whether the display reports HDR: the swapchain offers a format that carries an HDR
    /// output mode. Until the game says so, the [`HDR_KEYS`] rows stay hidden, since on an SDR
    /// display they would change nothing (player-settings spec, "Pages by phase").
    pub fn set_display_hdr(&mut self, hdr: bool) {
        self.display_hdr = hdr;
    }

    /// Whether the game said the display reports HDR ([`Self::set_display_hdr`]).
    pub fn display_hdr(&self) -> bool {
        self.display_hdr
    }

    /// The Settings screen on `page` (or the first page), for these monitors.
    pub fn view(&self, page: Option<Page>, monitors: &[MonitorInfo]) -> SettingsView {
        let menu = build_menu(
            &self.store,
            &MenuOptions {
                show_unbuilt: false,
                max_phase: u8::MAX,
            },
        );
        let mut by_page: Vec<(Page, Vec<&MenuRow>)> = Vec::new();
        for p in &menu {
            let mut rows: Vec<&MenuRow> = p
                .rows
                .iter()
                .filter(|r| self.honours(&r.key) && self.shown(&r.key, monitors))
                .collect();
            if !self.rows.is_empty() {
                rows.sort_by_key(|r| self.rows.iter().position(|k| *k == r.key));
            }
            if !rows.is_empty() {
                by_page.push((p.page, rows));
            }
        }
        let pages: Vec<Page> = by_page.iter().map(|(p, _)| *p).collect();
        let page = page
            .filter(|p| pages.contains(p))
            .or_else(|| pages.first().copied())
            .unwrap_or(Page::Display);
        let rows = by_page
            .iter()
            .find(|(p, _)| *p == page)
            .map(|(_, rows)| {
                rows.iter()
                    .filter_map(|r| self.view_row(r, monitors))
                    .collect()
            })
            .unwrap_or_default();
        SettingsView {
            pages,
            page,
            rows,
            confirming: self.store.display_change().is_some(),
            bindings: Vec::new(),
        }
    }

    /// Everything the screen shows this frame: the view on `page`, the display countdown and
    /// each stick (raw position, left then right) through the player's dead zone.
    pub fn screen_state(
        &self,
        page: Option<Page>,
        monitors: &[MonitorInfo],
        raw_sticks: [Vec2; 2],
    ) -> ScreenState {
        ScreenState {
            view: self.view(page, monitors),
            confirm_s: self.confirm_left_s(),
            sticks: [
                self.stick(Side::Left, raw_sticks[0]),
                self.stick(Side::Right, raw_sticks[1]),
            ],
        }
    }

    fn view_row(&self, row: &MenuRow, monitors: &[MonitorInfo]) -> Option<ViewRow> {
        let key = row.key.as_str();
        let int = self
            .store
            .catalogue()
            .setting(key)
            .is_some_and(|s| matches!(s.kind, Kind::Int { .. }));
        let display = self.display();
        let (control, mapping) = match (key, &row.widget) {
            (MONITOR_KEY, _) => {
                let names: Vec<String> = monitors.iter().map(|m| m.name.clone()).collect();
                let index = names
                    .iter()
                    .position(|n| *n == display.monitor)
                    .unwrap_or(0);
                (
                    RowControl::Choice {
                        options: names.iter().map(|n| TextSource::Raw(n.clone())).collect(),
                        index,
                    },
                    Mapping::Values(names.into_iter().map(SettingValue::Text).collect()),
                )
            }
            (RESOLUTION_KEY, _) => {
                let monitor = monitor_of(monitors, &display.monitor)?;
                let sizes = sizes(monitor);
                let current = display
                    .resolution
                    .unwrap_or((monitor.width, monitor.height));
                let index = sizes.iter().position(|s| *s == current).unwrap_or(0);
                (
                    RowControl::Choice {
                        options: sizes
                            .iter()
                            .map(|(w, h)| TextSource::Raw(format!("{w} x {h}")))
                            .collect(),
                        index,
                    },
                    Mapping::Values(
                        sizes
                            .iter()
                            .map(|(w, h)| SettingValue::Text(format!("{w}x{h}")))
                            .collect(),
                    ),
                )
            }
            (REFRESH_KEY, _) => {
                let monitor = monitor_of(monitors, &display.monitor)?;
                let size = display
                    .resolution
                    .unwrap_or((monitor.width, monitor.height));
                let rates = refreshes(monitor, size);
                let mut options = vec![TextSource::key("settings.refresh_highest")];
                let mut values = vec![SettingValue::Float(0.0)];
                for hz in &rates {
                    options.push(TextSource::Raw(format!("{hz} Hz")));
                    values.push(SettingValue::Float(f64::from(*hz)));
                }
                let index = values
                    .iter()
                    .position(|v| {
                        v.as_f64()
                            .is_some_and(|hz| (hz - display.refresh_hz).abs() < 0.6)
                    })
                    .unwrap_or(0);
                (
                    RowControl::Choice { options, index },
                    Mapping::Values(values),
                )
            }
            (k, RowWidget::Slider { min, max, .. }) if k.starts_with("snd.") => {
                let db = row.value.as_f64().unwrap_or(*max);
                (
                    RowControl::Slider {
                        value: db_to_percent(db.clamp(*min, *max)),
                        min: 0.0,
                        max: 100.0,
                        step: 5.0,
                    },
                    Mapping::Percent,
                )
            }
            (_, RowWidget::Slider { min, max, .. }) => (
                RowControl::Slider {
                    value: row.value.as_f64().unwrap_or(*min) as f32,
                    min: *min as f32,
                    max: *max as f32,
                    step: slider_step(key, *min, *max) as f32,
                },
                Mapping::Plain { int },
            ),
            (_, RowWidget::Toggle) => (
                RowControl::Toggle(row.value.as_bool().unwrap_or(false)),
                Mapping::Plain { int: false },
            ),
            (_, RowWidget::Choice(options)) => {
                let options: Vec<_> = options.iter().filter(|o| o.available).collect();
                let index = options
                    .iter()
                    .position(|o| Some(o.value.as_str()) == row.value.as_str())
                    .unwrap_or(0);
                (
                    RowControl::Choice {
                        options: options.iter().map(|o| TextSource::from(o.name)).collect(),
                        index,
                    },
                    Mapping::Values(
                        options
                            .iter()
                            .map(|o| SettingValue::Text(o.value.clone()))
                            .collect(),
                    ),
                )
            }
            (_, RowWidget::Text) => return None,
        };
        let mut note = match key {
            QUALITY_PRESET_KEY => self.preset_note(row),
            CM_PER_360_KEY | DPI_KEY => Some(self.look_note()),
            _ => None,
        };
        let (mut control, mut mapping) = (control, mapping);
        let mut locked = false;
        if let Some(lock) = self.store.locks().get(key) {
            note = Some(TextSource::from(lock.reason));
            match (&lock.rule, &mut control, &mut mapping) {
                (LockRule::Value(_), _, _) => locked = true,
                (
                    LockRule::Range { min: lo, max: hi },
                    RowControl::Slider {
                        value, min, max, ..
                    },
                    Mapping::Plain { .. },
                ) => {
                    *min = min.max(*lo as f32);
                    *max = max.min(*hi as f32).max(*min);
                    *value = value.clamp(*min, *max);
                }
                (
                    LockRule::Forbid(forbidden),
                    RowControl::Choice { options, index },
                    Mapping::Values(values),
                ) => {
                    let current = values.get(*index).cloned();
                    let keep: Vec<bool> = values.iter().map(|v| !forbidden.contains(v)).collect();
                    let mut k = keep.iter();
                    options.retain(|_| *k.next().unwrap_or(&true));
                    let mut k = keep.iter();
                    values.retain(|_| *k.next().unwrap_or(&true));
                    *index = current
                        .and_then(|c| values.iter().position(|v| *v == c))
                        .unwrap_or(0);
                }
                _ => {}
            }
        }
        Some(ViewRow {
            key: key.to_string(),
            name: row.name,
            control,
            note,
            stick: row.stick,
            locked,
            mapping,
        })
    }

    /// Under the look rows: the distance in mouse counts per turn at the DPI typed beside it.
    fn look_note(&self) -> TextSource {
        let look = self.look();
        TextSource::Loc(
            LocKey::from_id("settings.look.counts"),
            vec![(
                "counts".to_string(),
                LocArg::Int(look.counts_per_turn().round() as i64),
            )],
        )
    }

    /// The player's mouse look in physical units.
    pub fn look(&self) -> LookUnits {
        LookUnits::from_settings(|k| self.store.get(k))
    }

    /// Puts a session's locks in force: locked rows grey out with the reason, and the values in
    /// force follow the locks while the player's own stay saved.
    pub fn set_locks(&mut self, locks: SessionLocks) {
        self.store.set_locks(locks);
    }

    /// The `settings.applied` props for the settings in force, on a display of `monitors` and
    /// with the player's last device, or `None` when nothing was committed since the last call.
    /// The game client forwards it to telemetry, where consent applies.
    pub fn take_applied(
        &mut self,
        monitors: &[MonitorInfo],
        device: DeviceFamily,
    ) -> Option<SettingsApplied> {
        self.store
            .take_committed()
            .then(|| self.applied(monitors, device))
    }

    /// The `settings.applied` props for the settings in force now.
    pub fn applied(&self, monitors: &[MonitorInfo], device: DeviceFamily) -> SettingsApplied {
        let display = self.display();
        let (width, height) = display.resolution.unwrap_or_else(|| {
            monitor_of(monitors, &display.monitor).map_or((0, 0), |m| (m.width, m.height))
        });
        let text = |k: &str| {
            self.store
                .get(k)
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        };
        let preset = match self.store.preset() {
            QualityPreset::Tier(t) => t.as_str().to_string(),
            QualityPreset::Custom { .. } => "custom".to_string(),
        };
        SettingsApplied {
            preset,
            width,
            height,
            upscaler: text("r.post.upscaler"),
            frame_cap: self.frame_cap().label(),
            hdr: !matches!(text(HDR_KEYS[0]).as_str(), "" | "sdr"),
            device_kind: match device {
                DeviceFamily::KeyboardMouse => "keyboard_mouse",
                DeviceFamily::Gamepad => "gamepad",
            }
            .to_string(),
        }
    }
}

/// The frame cap rows (`kernel.pacing` and `kernel.pacing_hz`): when each frame starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameCap {
    /// With the display: the swapchain's present mode paces frames.
    Vsync,
    /// At most `hz` frames a second; 0 follows the display's refresh rate.
    Cap { hz: f64 },
    /// As fast as frames finish.
    Unlimited,
    /// Started just in time for the display; the RHI's low-latency provider waits.
    LowLatency,
}

impl FrameCap {
    /// Reads the rows by key; a missing or unknown mode is [`FrameCap::Vsync`].
    pub fn from_lookup(get: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let hz = get(crate::PACING_HZ_KEY)
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .map_or(0.0, |v| v.clamp(0.0, 1000.0));
        match get(crate::PACING_KEY).as_ref().and_then(|v| v.as_str()) {
            Some("frame_cap") => FrameCap::Cap { hz },
            Some("unlimited") => FrameCap::Unlimited,
            Some("low_latency") => FrameCap::LowLatency,
            _ => FrameCap::Vsync,
        }
    }

    /// The rate frames are capped at: the row's rate, or the display's refresh rate (`refresh_hz`)
    /// when it is 0. `None` when frames are not capped.
    pub fn cap_hz(self, refresh_hz: Option<f64>) -> Option<f64> {
        match self {
            FrameCap::Cap { hz } if hz > 0.0 => Some(hz),
            FrameCap::Cap { .. } => Some(refresh_hz.filter(|r| *r > 0.0).unwrap_or(60.0)),
            _ => None,
        }
    }

    /// The `settings.applied` text: a whole rate, never more detail than that.
    pub fn label(self) -> String {
        match self {
            FrameCap::Vsync => "vsync".into(),
            FrameCap::Unlimited => "unlimited".into(),
            FrameCap::LowLatency => "low_latency".into(),
            FrameCap::Cap { hz } if hz <= 0.0 => "cap:display".into(),
            FrameCap::Cap { hz } => format!("cap:{}", hz.round() as i64),
        }
    }
}

impl PlayerSettings {
    /// The frame cap in force, locks applied.
    pub fn frame_cap(&self) -> FrameCap {
        FrameCap::from_lookup(&|k| self.value(k))
    }

    /// The refresh rate of the monitor the display rows describe, in Hz.
    pub fn refresh_hz(&self, monitors: &[MonitorInfo]) -> Option<f64> {
        monitor_of(monitors, &self.display().monitor)
            .and_then(|m| m.refresh_mhz)
            .map(|mhz| f64::from(mhz) / 1000.0)
    }
}

/// The props of the `settings.applied` event, and no others: no bindings, no centimetres per
/// turn, no DPI and no free text. Published when a document commits
/// ([`PlayerSettings::take_applied`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsApplied {
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub upscaler: String,
    /// [`FrameCap::label`]: `vsync`, `unlimited`, `low_latency`, `cap:<hz>` or `cap:display`.
    pub frame_cap: String,
    pub hdr: bool,
    pub device_kind: String,
}

impl SettingsApplied {
    /// The allow-listed prop names, in order.
    pub const PROPS: [&'static str; 7] = [
        "preset",
        "width",
        "height",
        "upscaler",
        "frame_cap",
        "hdr",
        "device_kind",
    ];

    /// The props by name, in [`SettingsApplied::PROPS`] order.
    pub fn props(&self) -> Vec<(&'static str, SettingValue)> {
        vec![
            ("preset", SettingValue::Text(self.preset.clone())),
            ("width", SettingValue::Int(i64::from(self.width))),
            ("height", SettingValue::Int(i64::from(self.height))),
            ("upscaler", SettingValue::Text(self.upscaler.clone())),
            ("frame_cap", SettingValue::Text(self.frame_cap.clone())),
            ("hdr", SettingValue::Bool(self.hdr)),
            ("device_kind", SettingValue::Text(self.device_kind.clone())),
        ]
    }
}

impl PlayerSettings {
    /// Custom when rows were edited after the preset; the probe's pick when there is one.
    fn preset_note(&self, row: &MenuRow) -> Option<TextSource> {
        let custom = matches!(self.store.preset(), QualityPreset::Custom { .. });
        let recommended = row.recommended.as_deref().map(|tier| {
            let name = self
                .store
                .catalogue()
                .setting(QUALITY_PRESET_KEY)
                .and_then(|s| s.kind.choice(tier))
                .map_or_else(|| tier.to_string(), |c| c.name.clone());
            TextSource::Loc(
                LocKey::from_id("settings.recommended"),
                vec![("preset".to_string(), LocArg::Str(name))],
            )
        });
        match (custom, recommended) {
            (true, _) => Some(TextSource::key("settings.custom")),
            (false, r) => r,
        }
    }
}
