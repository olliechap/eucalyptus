//! Player settings through `mer_settings`: the engine's player rows, saved in the player's save
//! folder, shown on the Settings screen from the title and pause menus, and applied to the
//! window, the renderer, the mixer, input and the HUD.
//!
//! Only rows Sky Pool Drop honours are shown ([`ROWS`]), and only when they would change
//! something here: the monitor row with more than one monitor, the resolution row in a window or
//! exclusive fullscreen, the refresh row in exclusive fullscreen. Display rows stage a change the
//! player keeps or that reverts after `settings.confirm_timeout_s`; every other row applies and
//! saves as it changes.

use std::path::Path;

use mer_audio::MixSettings;
use mer_input::{InputRuntime, InputTuning, StickPreview};
use mer_math::Vec2;
use mer_platform::{
    DisplaySettings, MonitorInfo, Side, WindowMode, MONITOR_KEY, REFRESH_KEY, RESOLUTION_KEY,
    WINDOW_MODE_KEY,
};
use mer_reflect::settings::{Catalogue, Kind, ModuleSettings, SettingValue, Tier};
use mer_reflect::{CVarRegistry, LocKey};
use mer_rhi::{AdapterInfo, DeviceType};
use mer_settings::{
    build_menu, AdapterCaps, AdapterFacts, AdapterKind, LoadReport, MenuOptions, MenuRow, Page,
    QualityPreset, RowWidget, SettingsError, SettingsStore, QUALITY_PRESET_KEY,
};
use mer_ui::{LocArg, SubtitleSettings, TextSource};

/// The engine's settings files that hold player rows, built in so a packaged game needs no docs.
const MODULES: [&str; 13] = [
    include_str!("../../../../../docs/game-engine/modules/audio/audio-engine.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/core/platform.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/game-ai/behavior.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/gameplay/input.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/gameplay/player-settings.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/gameplay/ui-runtime.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/networking/online-services.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/environment.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/lighting-gi.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/post-upscaling.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/rhi.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/rendering/vfx.settings.ron"),
    include_str!("../../../../../docs/game-engine/modules/world/terrain-foliage.settings.ron"),
];

/// The rows Sky Pool Drop honours, in the order its pages show them. A row the engine does not
/// read yet (not `live`) stays hidden even when it is here.
///
/// Left out because nothing here would change: music (nothing plays on the music bus), the
/// output device and speaker layout (the mixer opens them once, at start), the trigger
/// threshold (no action is on a trigger), binding presets (the game's own bindings), the
/// language (English only), speaker colours (one speaker) and every row a later phase adds.
pub const ROWS: [&str; 28] = [
    WINDOW_MODE_KEY,
    MONITOR_KEY,
    RESOLUTION_KEY,
    REFRESH_KEY,
    QUALITY_PRESET_KEY,
    "vfx.tier",
    "snd.master_db",
    "snd.sfx_db",
    "snd.ambience_db",
    "snd.dialogue_db",
    "snd.ui_db",
    "snd.mute_unfocused",
    "snd.mono",
    "snd.dynamic_range",
    "input.look.invert_x",
    "input.look.invert_y",
    "input.pad.look_deg_per_s",
    "input.pad.dead_zone_shape",
    "input.pad.left_inner",
    "input.pad.left_outer",
    "input.pad.right_inner",
    "input.pad.right_outer",
    "input.pad.curve",
    "input.haptics.vibration",
    SubtitleSettings::ENABLED,
    SubtitleSettings::SIZE,
    SubtitleSettings::BACKGROUND,
    "ui.scale",
];

/// The engine's catalogue of the modules above.
pub fn catalogue() -> Catalogue {
    let mut modules = Vec::new();
    for text in MODULES {
        match ModuleSettings::from_ron(text) {
            Ok(module) => modules.push(module),
            Err(e) => eprintln!("sky-pool-drop: a settings file did not read: {e}"),
        }
    }
    Catalogue::new(modules)
}

/// The probe's facts from the RHI's adapter info, or `None` when the probe could not tell this
/// GPU apart: the RHI reports no video memory for a hardware GPU, which the probe would read as
/// the smallest card.
pub fn adapter_facts(info: &AdapterInfo) -> Option<AdapterFacts> {
    let kind = if info.is_software() {
        AdapterKind::Software
    } else {
        match info.device_type {
            DeviceType::Discrete => AdapterKind::Discrete,
            DeviceType::Integrated => AdapterKind::Integrated,
            DeviceType::Cpu => AdapterKind::Software,
            DeviceType::Virtual | DeviceType::Other => AdapterKind::Unknown,
        }
    };
    let caps = AdapterCaps {
        ray_tracing: info.caps.ray_query || info.caps.ray_pipelines,
        mesh_shaders: info.caps.mesh_shaders,
        bindless: info.caps.bindless,
    };
    facts(
        &info.name,
        info.vendor_id,
        kind,
        info.dedicated_memory_bytes,
        caps,
    )
}

fn facts(
    name: &str,
    vendor: u32,
    kind: AdapterKind,
    memory_bytes: u64,
    caps: AdapterCaps,
) -> Option<AdapterFacts> {
    let vram_mb = memory_bytes / (1024 * 1024);
    if vram_mb == 0 && kind != AdapterKind::Software {
        return None;
    }
    Some(AdapterFacts {
        name: name.to_string(),
        vendor,
        kind,
        vram_mb,
        caps,
        handheld: false,
        pass_us: None,
    })
}

/// The renderer's quality tier for a preset.
pub fn quality_tier(tier: Tier) -> mer_renderer::QualityTier {
    match tier {
        Tier::Low => mer_renderer::QualityTier::Low,
        Tier::Medium => mer_renderer::QualityTier::Medium,
        Tier::High => mer_renderer::QualityTier::High,
        Tier::Ultra => mer_renderer::QualityTier::Ultra,
    }
}

/// A row's control on the Settings screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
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

/// One row as the Settings screen draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewRow {
    pub key: String,
    pub name: LocKey,
    pub control: Control,
    /// A line under the row: Custom and Recommended on the preset row.
    pub note: Option<TextSource>,
    /// Dead-zone rows show this stick in the visualiser.
    pub stick: Option<Side>,
    mapping: Mapping,
}

/// What a control sent back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Bool(bool),
    Float(f32),
    Index(usize),
}

impl ViewRow {
    /// The setting value for what the control sent.
    pub fn value_of(&self, input: Input) -> Option<SettingValue> {
        match (&self.mapping, input) {
            (Mapping::Plain { .. }, Input::Bool(on)) => Some(SettingValue::Bool(on)),
            (Mapping::Plain { int: true }, Input::Float(v)) => {
                Some(SettingValue::Int(v.round() as i64))
            }
            (Mapping::Plain { int: false }, Input::Float(v)) => {
                Some(SettingValue::Float(round_to(f64::from(v), 1e-4)))
            }
            (Mapping::Percent, Input::Float(v)) => Some(SettingValue::Float(percent_to_db(v))),
            (Mapping::Values(values), Input::Index(i)) => values.get(i).cloned(),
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
}

impl Control {
    /// The control with its value left out: what has to match for a row to change in place.
    fn kind(&self) -> Control {
        match self {
            Control::Toggle(_) => Control::Toggle(false),
            Control::Slider { min, max, step, .. } => Control::Slider {
                value: 0.0,
                min: *min,
                max: *max,
                step: *step,
            },
            Control::Choice { options, .. } => Control::Choice {
                options: options.clone(),
                index: 0,
            },
        }
    }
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
                    && a.control.kind() == b.control.kind()
            })
    }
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

/// Slider ranges and steps the menu uses, where the catalogue's hundredths are too fine.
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

/// The player's settings and the cvars they are written to.
pub struct Settings {
    pub store: SettingsStore,
    cvars: CVarRegistry,
}

impl Settings {
    /// Opens the two documents in `dir` (the player's save folder), or keeps them in memory with
    /// `None` (the screenshot run, which uses the defaults and saves nothing).
    pub fn open(dir: Option<&Path>) -> (Self, LoadReport) {
        let (store, report) = match dir {
            Some(dir) => SettingsStore::open(catalogue(), dir),
            None => (SettingsStore::new(catalogue()), LoadReport::default()),
        };
        (
            Self {
                store,
                cvars: CVarRegistry::new(),
            },
            report,
        )
    }

    /// First launch: the probe recommends a preset for this GPU and the game starts on it. With
    /// no facts (the probe cannot tell this GPU apart) the preset stays at its default.
    pub fn first_launch(&mut self, facts: Option<&AdapterFacts>) -> Option<Tier> {
        let facts = facts?;
        match self.store.first_launch(facts) {
            Ok(tier) => Some(tier),
            Err(e) => {
                eprintln!("sky-pool-drop: settings: {e}");
                None
            }
        }
    }

    /// The value of a row the game honours. Rows it does not show read as unset, so their
    /// owners keep their own defaults.
    pub fn value(&self, key: &str) -> Option<SettingValue> {
        ROWS.contains(&key).then(|| self.store.get(key)).flatten()
    }

    /// The preset in effect (its base when rows were edited).
    pub fn quality(&self) -> Tier {
        match self.store.preset() {
            QualityPreset::Tier(tier) | QualityPreset::Custom { base: tier } => tier,
        }
    }

    pub fn mix(&self) -> MixSettings {
        MixSettings::from_settings(|k| self.value(k))
    }

    pub fn subtitles(&self) -> SubtitleSettings {
        SubtitleSettings::from_settings(|k| self.value(k))
    }

    /// The menus' and HUD's scale on top of the display's.
    pub fn ui_scale(&self) -> f32 {
        self.value("ui.scale")
            .and_then(|v| v.as_f64())
            .map_or(1.0, |v| (v as f32).clamp(0.5, 2.0))
    }

    pub fn input_tuning(&self) -> InputTuning {
        self.store.input_tuning()
    }

    /// Writes the cvars and has input read its tuning and rumble strength from them.
    pub fn apply_input(&mut self, input: &mut InputRuntime) {
        if let Err(e) = self.store.apply_input(&mut self.cvars, input) {
            eprintln!("sky-pool-drop: settings: {e}");
        }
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
        input: Input,
    ) -> Result<Option<DisplaySettings>, SettingsError> {
        let value = row.value_of(input).ok_or_else(|| SettingsError::Invalid {
            key: row.key.clone(),
            message: "not a value for this row".into(),
        })?;
        if is_display(&row.key) {
            let current = self.display().to_settings();
            let staged = DisplaySettings::from_settings(|k| {
                if k == row.key {
                    Some(value.clone())
                } else {
                    current
                        .iter()
                        .find(|(key, _)| *key == k)
                        .map(|(_, v)| v.clone())
                }
            });
            return Ok(Some(self.store.stage_display(staged)));
        }
        self.store.set(&row.key, value)?;
        Ok(None)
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
            _ => true,
        }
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
                .filter(|r| ROWS.contains(&r.key.as_str()) && self.shown(&r.key, monitors))
                .collect();
            rows.sort_by_key(|r| ROWS.iter().position(|k| *k == r.key));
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
                    Control::Choice {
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
                    Control::Choice {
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
                (Control::Choice { options, index }, Mapping::Values(values))
            }
            (k, RowWidget::Slider { min, max, .. }) if k.starts_with("snd.") => {
                let db = row.value.as_f64().unwrap_or(*max);
                (
                    Control::Slider {
                        value: db_to_percent(db.clamp(*min, *max)),
                        min: 0.0,
                        max: 100.0,
                        step: 5.0,
                    },
                    Mapping::Percent,
                )
            }
            (_, RowWidget::Slider { min, max, .. }) => (
                Control::Slider {
                    value: row.value.as_f64().unwrap_or(*min) as f32,
                    min: *min as f32,
                    max: *max as f32,
                    step: slider_step(key, *min, *max) as f32,
                },
                Mapping::Plain { int },
            ),
            (_, RowWidget::Toggle) => (
                Control::Toggle(row.value.as_bool().unwrap_or(false)),
                Mapping::Plain { int: false },
            ),
            (_, RowWidget::Choice(options)) => {
                let options: Vec<_> = options.iter().filter(|o| o.available).collect();
                let index = options
                    .iter()
                    .position(|o| Some(o.value.as_str()) == row.value.as_str())
                    .unwrap_or(0);
                (
                    Control::Choice {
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
        let note = (key == QUALITY_PRESET_KEY)
            .then(|| self.preset_note(row))
            .flatten();
        Some(ViewRow {
            key: key.to_string(),
            name: row.name,
            control,
            note,
            stick: row.stick,
            mapping,
        })
    }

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

#[cfg(test)]
mod tests {
    use mer_input::{ActionMap, HapticEffect, PlayerSlot};
    use mer_platform::{DeviceDesc, DeviceKind, HapticsCommand, RawInput, VideoMode};

    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("spd_settings_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mode(width: u32, height: u32, hz: u32) -> VideoMode {
        VideoMode {
            width,
            height,
            refresh_mhz: hz * 1000,
            bit_depth: 32,
        }
    }

    /// One 1080p monitor at 60 and 144 Hz, with a 720p mode.
    fn monitors() -> Vec<MonitorInfo> {
        vec![MonitorInfo {
            name: "Fake 24".into(),
            width: 1920,
            height: 1080,
            refresh_mhz: Some(144_000),
            scale_factor: 1.0,
            modes: vec![
                mode(1920, 1080, 60),
                mode(1920, 1080, 144),
                mode(1280, 720, 60),
            ],
        }]
    }

    fn row<'a>(view: &'a SettingsView, key: &str) -> &'a ViewRow {
        view.rows
            .iter()
            .find(|r| r.key == key)
            .unwrap_or_else(|| panic!("{key} is not on {:?}", view.page))
    }

    fn keys(view: &SettingsView) -> Vec<&str> {
        view.rows.iter().map(|r| r.key.as_str()).collect()
    }

    #[test]
    fn every_settings_file_reads_and_every_row_is_a_live_player_row() {
        let catalogue = catalogue();
        assert_eq!(catalogue.modules().len(), MODULES.len());
        for key in ROWS {
            let s = catalogue.setting(key).unwrap_or_else(|| panic!("{key}"));
            assert!(s.player.is_some(), "{key} is not a player row");
            assert!(s.live, "{key}: the engine does not read it");
        }
    }

    #[test]
    fn the_pages_show_only_rows_that_change_something() {
        let (settings, _) = Settings::open(None);
        let monitors = monitors();
        let view = settings.view(None, &monitors);
        assert_eq!(
            view.pages,
            [
                Page::Display,
                Page::Graphics,
                Page::Audio,
                Page::Controls,
                Page::Accessibility,
                Page::Interface
            ]
        );
        // Borderless by default: one monitor, no size or refresh to pick.
        assert_eq!(keys(&view), [WINDOW_MODE_KEY]);
        let graphics = settings.view(Some(Page::Graphics), &monitors);
        assert_eq!(keys(&graphics), [QUALITY_PRESET_KEY, "vfx.tier"]);
        let audio = settings.view(Some(Page::Audio), &monitors);
        assert!(
            !keys(&audio).contains(&"snd.music_db"),
            "nothing plays music"
        );
        assert!(!keys(&audio).contains(&"snd.output"));
        // Every bus the bank plays on has a slider.
        for bus in ["master", "sfx", "ambience", "dialogue", "ui"] {
            assert!(keys(&audio).contains(&format!("snd.{bus}_db").as_str()));
        }
        let controls = settings.view(Some(Page::Controls), &monitors);
        assert!(!keys(&controls).contains(&"input.pad.trigger_threshold"));
        assert!(!keys(&controls).contains(&"input.bindings.preset"));
        assert_eq!(
            row(&controls, "input.pad.left_inner").stick,
            Some(Side::Left)
        );
        assert_eq!(
            row(&controls, "input.pad.right_outer").stick,
            Some(Side::Right)
        );
        assert!(keys(&controls).contains(&"input.haptics.vibration"));
        let access = settings.view(Some(Page::Accessibility), &monitors);
        assert_eq!(
            keys(&access),
            [
                SubtitleSettings::ENABLED,
                SubtitleSettings::SIZE,
                SubtitleSettings::BACKGROUND
            ]
        );
        let interface = settings.view(Some(Page::Interface), &monitors);
        assert_eq!(keys(&interface), ["ui.scale"]);
        // Two monitors bring the monitor row.
        let mut two = monitors.clone();
        two.push(MonitorInfo {
            name: "Fake 27".into(),
            ..monitors[0].clone()
        });
        assert!(keys(&settings.view(None, &two)).contains(&MONITOR_KEY));
    }

    #[test]
    fn a_changed_setting_applies_and_persists() {
        let dir = temp_dir("persist");
        let monitors = monitors();
        {
            let (mut settings, report) = Settings::open(Some(&dir));
            assert!(report.first_launch);
            // Half volume is (1/2)², -12 dB, on the master bus.
            let audio = settings.view(Some(Page::Audio), &monitors);
            let master = row(&audio, "snd.master_db").clone();
            assert_eq!(
                master.control,
                Control::Slider {
                    value: 100.0,
                    min: 0.0,
                    max: 100.0,
                    step: 5.0
                }
            );
            assert_eq!(settings.edit(&master, Input::Float(50.0)).unwrap(), None);
            assert!((settings.mix().bus_db[0] + 12.04).abs() < 0.01);
            // Low preset: the renderer's tier and the effects row follow.
            let graphics = settings.view(Some(Page::Graphics), &monitors);
            settings
                .edit(row(&graphics, QUALITY_PRESET_KEY), Input::Index(0))
                .unwrap();
            assert_eq!(settings.quality(), Tier::Low);
            assert_eq!(
                settings.value("vfx.tier"),
                Some(SettingValue::Text("low".into()))
            );
            // One edit after the preset reads Custom and keeps the tier.
            let graphics = settings.view(Some(Page::Graphics), &monitors);
            settings
                .edit(row(&graphics, "vfx.tier"), Input::Index(2))
                .unwrap();
            assert_eq!(settings.quality(), Tier::Low);
            let graphics = settings.view(Some(Page::Graphics), &monitors);
            assert_eq!(
                row(&graphics, QUALITY_PRESET_KEY).note,
                Some(TextSource::key("settings.custom"))
            );
            // Subtitles off, inverted look and half rumble.
            let access = settings.view(Some(Page::Accessibility), &monitors);
            settings
                .edit(row(&access, SubtitleSettings::ENABLED), Input::Bool(false))
                .unwrap();
            assert!(!settings.subtitles().enabled);
            let controls = settings.view(Some(Page::Controls), &monitors);
            settings
                .edit(row(&controls, "input.look.invert_y"), Input::Bool(true))
                .unwrap();
            settings
                .edit(
                    row(&controls, "input.haptics.vibration"),
                    Input::Float(50.0),
                )
                .unwrap();
            let mut input = InputRuntime::new(ActionMap::new(&[]));
            settings.apply_input(&mut input);
            assert!(input.map.tuning(PlayerSlot(0)).invert_y);
            assert_eq!(input.haptics.vibration(PlayerSlot(0)), 0.5);
            let interface = settings.view(Some(Page::Interface), &monitors);
            settings
                .edit(row(&interface, "ui.scale"), Input::Float(1.3))
                .unwrap();
            assert!((settings.ui_scale() - 1.3).abs() < 1e-4);
        }
        // Back after a restart: everything is as it was left.
        let (settings, report) = Settings::open(Some(&dir));
        assert!(!report.first_launch);
        assert!((settings.mix().bus_db[0] + 12.04).abs() < 0.01);
        assert_eq!(settings.quality(), Tier::Low);
        assert_eq!(
            settings.value("vfx.tier"),
            Some(SettingValue::Text("high".into()))
        );
        assert!(!settings.subtitles().enabled);
        assert!(settings.input_tuning().invert_y);
        assert_eq!(settings.input_tuning().vibration, 0.5);
        assert!((settings.ui_scale() - 1.3).abs() < 1e-4);
        let audio = settings.view(Some(Page::Audio), &monitors);
        assert_eq!(
            row(&audio, "snd.master_db").control,
            Control::Slider {
                value: 50.0,
                min: 0.0,
                max: 100.0,
                step: 5.0
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_display_change_reverts_unless_kept() {
        let dir = temp_dir("display");
        let monitors = monitors();
        let (mut settings, _) = Settings::open(Some(&dir));
        let kept = settings.display();
        assert_eq!(kept.mode, WindowMode::Borderless);

        // Windowed: staged and shown at once, with the size row it brings.
        let view = settings.view(None, &monitors);
        let staged = settings
            .edit(row(&view, WINDOW_MODE_KEY), Input::Index(0))
            .unwrap()
            .expect("a display change to apply");
        assert_eq!(staged.mode, WindowMode::Windowed);
        let view = settings.view(None, &monitors);
        assert!(view.confirming);
        assert_eq!(keys(&view), [WINDOW_MODE_KEY, RESOLUTION_KEY]);
        // The size row restages; the countdown keeps the mode to go back to.
        let staged = settings
            .edit(row(&view, RESOLUTION_KEY), Input::Index(1))
            .unwrap()
            .unwrap();
        assert_eq!(staged.resolution, Some((1280, 720)));
        assert_eq!(staged.mode, WindowMode::Windowed);

        // No confirmation: nothing goes back at 14.9 s, the kept mode returns at 15 s.
        assert_eq!(settings.tick(14.9), None);
        assert_eq!(settings.tick(0.2), Some(kept.clone()));
        assert_eq!(settings.display(), kept);
        assert!(!settings.view(None, &monitors).confirming);
        let (reopened, _) = Settings::open(Some(&dir));
        assert_eq!(
            reopened.display().mode,
            WindowMode::Borderless,
            "nothing was saved"
        );

        // Revert does the same at once.
        let view = settings.view(None, &monitors);
        settings
            .edit(row(&view, WINDOW_MODE_KEY), Input::Index(0))
            .unwrap();
        assert_eq!(settings.revert_display(), Some(kept.clone()));
        assert_eq!(settings.display(), kept);

        // Exclusive at 144 Hz, kept: saved, and the refresh row shows.
        let view = settings.view(None, &monitors);
        settings
            .edit(row(&view, WINDOW_MODE_KEY), Input::Index(2))
            .unwrap();
        let view = settings.view(None, &monitors);
        assert_eq!(keys(&view), [WINDOW_MODE_KEY, RESOLUTION_KEY, REFRESH_KEY]);
        let refresh = row(&view, REFRESH_KEY);
        let at_144 = match &refresh.control {
            Control::Choice { options, .. } => options
                .iter()
                .position(|o| *o == TextSource::Raw("144 Hz".into()))
                .unwrap(),
            other => panic!("{other:?}"),
        };
        let staged = settings
            .edit(refresh, Input::Index(at_144))
            .unwrap()
            .unwrap();
        assert_eq!(staged.refresh_hz, 144.0);
        settings.tick(3.0);
        settings.keep_display().unwrap();
        assert_eq!(settings.tick(30.0), None);
        let (reopened, _) = Settings::open(Some(&dir));
        assert_eq!(reopened.display().mode, WindowMode::Exclusive);
        assert_eq!(reopened.display().refresh_hz, 144.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn volume_percent_is_gain_squared_in_db() {
        assert_eq!(percent_to_db(100.0), 0.0);
        assert!((percent_to_db(50.0) + 12.04).abs() < 0.01);
        assert_eq!(percent_to_db(0.0), -100.0);
        for p in [0.0, 5.0, 25.0, 50.0, 75.0, 100.0] {
            assert_eq!(db_to_percent(percent_to_db(p)), p);
        }
    }

    #[test]
    fn the_probe_starts_a_software_gpu_on_low_and_leaves_an_unknown_one() {
        let caps = AdapterCaps::default();
        let (mut settings, _) = Settings::open(None);
        let software = facts("llvmpipe", 0x10005, AdapterKind::Software, 0, caps);
        assert!(software.is_some());
        assert_eq!(settings.first_launch(software.as_ref()), Some(Tier::Low));
        assert_eq!(settings.quality(), Tier::Low);
        let view = settings.view(Some(Page::Graphics), &[]);
        assert!(
            row(&view, QUALITY_PRESET_KEY).note.is_some(),
            "the probe's pick"
        );
        // A hardware GPU the RHI reports no memory for is left at the default.
        assert_eq!(facts("GPU", 0x10de, AdapterKind::Discrete, 0, caps), None);
        let (mut settings, _) = Settings::open(None);
        assert_eq!(settings.first_launch(None), None);
        assert_eq!(settings.quality(), Tier::High);
        // With its memory known, a 12 GB card is recommended High.
        let big = facts("GPU", 0x10de, AdapterKind::Discrete, 12 << 30, caps);
        assert_eq!(settings.first_launch(big.as_ref()), Some(Tier::High));
    }

    #[test]
    fn rumble_strength_follows_the_haptics_row() {
        let (mut settings, _) = Settings::open(None);
        let view = settings.view(Some(Page::Controls), &[]);
        settings
            .edit(row(&view, "input.haptics.vibration"), Input::Float(30.0))
            .unwrap();
        let mut raw = RawInput::headless();
        let pad = raw.connect(DeviceDesc {
            name: "Pad".into(),
            kind: DeviceKind::Gamepad,
            serial: "pad".into(),
            virtual_device: false,
            rumble: true,
        });
        let mut input = InputRuntime::new(ActionMap::new(&[]));
        let now = input.now_ns();
        input.sample(&mut raw, now);
        settings.apply_input(&mut input);
        input.haptics.play(
            PlayerSlot(0),
            HapticEffect {
                low: 1.0,
                high: 1.0,
                duration_ms: 100,
            },
            1.0,
            0,
            now,
        );
        input.sample(&mut raw, now + 1);
        match raw.sent_haptics().first() {
            Some((device, HapticsCommand::Rumble { low, .. })) => {
                assert_eq!(*device, pad);
                assert!((low - 0.3).abs() < 1e-5, "{low}");
            }
            other => panic!("expected a rumble, got {other:?}"),
        }
    }
}
