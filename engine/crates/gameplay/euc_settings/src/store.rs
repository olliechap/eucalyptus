//! The settings store: documents, presets, the cvar bridge, the display transaction, the
//! probe cache and the phase 1 import.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use euc_input::{BindingProfile, InputRuntime, InputTuning, StickPreview};
use euc_platform::{DisplaySettings, Side, WindowMode};
use euc_reflect::settings::{
    Catalogue, PlayerScope, Problem, Resolved, Scope, SettingValue, Tier, Values,
};
use euc_reflect::CVarRegistry;

use crate::document::{
    merged, parse_doc, read_doc, same, set_aside, write_doc, LoadReport, MachineSettings,
    ProbeCache, ProfileSettings, MACHINE_FILE, PROFILE_FILE,
};
use crate::locks::SessionLocks;
use crate::menu::Page;
use crate::probe::{recommend, AdapterFacts};
use crate::SettingsError;

/// The quality preset row. Reflection names the same key (`PRESET_KEY`) so the studio can
/// preview presets.
pub const QUALITY_PRESET_KEY: &str = "settings.preset";

/// Seconds a new display mode waits for confirmation before it reverts.
pub const CONFIRM_TIMEOUT_KEY: &str = "settings.confirm_timeout_s";
/// Boot with safe video (a session flag, never saved).
pub const SAFE_VIDEO_KEY: &str = "settings.safe_video";
/// Display brightness, written to its cvar for the renderer's output transform.
pub const BRIGHTNESS_KEY: &str = "settings.brightness";
/// Whether the profile may roam with the player's account.
pub const ROAMING_KEY: &str = "settings.roaming";
/// The roaming category of the bindings document.
pub const BINDINGS_CATEGORY: &str = "bindings";
/// The vsync row on the Display page, owned by the RHI.
pub const PRESENT_MODE_KEY: &str = "rhi.present_mode";
/// When each frame starts: the frame cap row on the Display page, owned by the kernel
/// (`euc_kernel::PACING_KEY`; settings does not depend on the kernel).
pub const PACING_KEY: &str = "kernel.pacing";
/// The frame cap's rate; 0 follows the display.
pub const PACING_HZ_KEY: &str = "kernel.pacing_hz";
/// The phase 1 audio buses the ring saves.
pub const P1_VOLUME_KEYS: [&str; 3] = ["snd.master_db", "snd.music_db", "snd.sfx_db"];

/// The preset in effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityPreset {
    Tier(Tier),
    /// Rows were edited after choosing `base`; they are stored one by one.
    Custom {
        base: Tier,
    },
}

/// A display change waiting for the player to confirm it.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayChange {
    /// The confirmed mode to go back to.
    pub previous: DisplaySettings,
    /// The mode on screen now.
    pub staged: DisplaySettings,
    pub remaining_s: f32,
}

/// Where the phase 1 game saved volume and bindings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct P1Files {
    /// Input's `BindingProfile`, RON or JSON.
    pub bindings: Option<PathBuf>,
    /// A RON map of the bus dB cvars (`snd.master_db` and so on).
    pub volumes: Option<PathBuf>,
}

/// What the phase 1 import did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    /// False when the import had already run.
    pub ran: bool,
    pub bindings: bool,
    pub volumes: Vec<String>,
    /// Files or keys that could not be read, in words.
    pub skipped: Vec<String>,
}

/// A roaming copy of the profile document: what may leave the machine. Unknown fields are
/// ignored when it is read, so a copy that carries a resolution or a GPU name still reads and those
/// fields are dropped.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RoamingProfile {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub values: Values,
    #[serde(default)]
    pub bindings: BindingProfile,
    #[serde(default)]
    pub stamps: BTreeMap<String, u64>,
}

/// What a roaming import did, by category.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoamingReport {
    /// Categories taken from the roaming copy (newer there).
    pub taken: Vec<String>,
    /// Categories kept from this machine (as new or newer here).
    pub kept: Vec<String>,
    /// Rows ignored: machine rows, unknown rows, values out of range.
    pub rejected: Vec<String>,
}

/// The player's settings for one machine and one profile.
pub struct SettingsStore {
    catalogue: Catalogue,
    machine: MachineSettings,
    profile: ProfileSettings,
    dir: Option<PathBuf>,
    safe_video: bool,
    display: Option<DisplayChange>,
    /// Values last written to cvars, so restart rows keep their boot value.
    applied: BTreeMap<String, SettingValue>,
    /// The session's locks.
    locks: SessionLocks,
    /// A fixed clock for category stamps (tests); the system clock otherwise.
    now: Option<u64>,
    /// The game's saved values that apply (SET-11): rows with no player scope, and player
    /// rows with no tiers, where they are each row's starting value.
    game: Values,
    /// A document was committed since [`SettingsStore::take_committed`].
    committed: AtomicBool,
    /// Changes to the quality preset or a tiered row this session (SET-15), so a first launch
    /// that ranks its GPU late can tell whether the player chose in the meantime.
    quality_edits: u64,
}

impl SettingsStore {
    /// A store with no saved values and no directory (nothing is written).
    pub fn new(catalogue: Catalogue) -> Self {
        Self {
            catalogue,
            machine: MachineSettings::default(),
            profile: ProfileSettings::default(),
            dir: None,
            safe_video: false,
            display: None,
            applied: BTreeMap::new(),
            locks: SessionLocks::new(),
            now: None,
            game: Values::new(),
            committed: AtomicBool::new(false),
            quality_edits: 0,
        }
    }

    /// Loads both documents from `dir` (the platform config directory). Missing files mean
    /// first launch. A file that cannot be read is renamed aside and the session boots with
    /// safe video. Saved values that no longer fit the catalogue are dropped.
    pub fn open(catalogue: Catalogue, dir: &Path) -> (Self, LoadReport) {
        let mut store = Self::new(catalogue);
        store.dir = Some(dir.to_path_buf());
        let mut report = LoadReport::default();
        let machine_path = dir.join(MACHINE_FILE);
        let profile_path = dir.join(PROFILE_FILE);
        let mut found = 0;
        match read_doc::<MachineSettings>(&machine_path) {
            Ok(Some(doc)) => {
                store.machine = doc;
                found += 1;
            }
            Ok(None) => {}
            Err(_) => report.set_aside.extend(set_aside(&machine_path)),
        }
        match read_doc::<ProfileSettings>(&profile_path) {
            Ok(Some(doc)) => {
                store.profile = doc;
                found += 1;
            }
            Ok(None) => {}
            Err(_) => report.set_aside.extend(set_aside(&profile_path)),
        }
        report.first_launch = found == 0 && report.set_aside.is_empty();
        // The first-launch card waits until the player confirms it (`finish_first_launch`).
        if report.first_launch {
            store.machine.first_launch_card = true;
            store.write_first_launch();
        }
        report.dropped = store.sanitize();
        store.safe_video = report.safe_video();
        (store, report)
    }

    /// Writes each profile setting's `first_launch` value, without a roaming stamp: only a true
    /// first launch calls it, so a reset, a lost file or a missing row gives the default.
    fn write_first_launch(&mut self) {
        for (_, s) in self.catalogue.settings() {
            if s.player == Some(PlayerScope::Profile)
                && let Some(value) = &s.first_launch
            {
                self.profile.values.set(s.key.clone(), value.clone());
            }
        }
    }

    /// Removes every value that is not offered (`offered: false`) from `values`: only a first
    /// launch on this machine writes one, so one arriving from bytes is dropped.
    fn drop_unoffered(catalogue: &Catalogue, values: &mut Values) -> Vec<String> {
        let keys: Vec<String> = values
            .iter()
            .filter(|(k, v)| catalogue.setting(k).is_some_and(|s| s.settable(v).is_err()))
            .map(|(k, _)| k.clone())
            .collect();
        for k in &keys {
            values.remove(k);
        }
        keys
    }

    /// Imports a profile document from bytes (a roaming copy, a backup). Machine rows in it
    /// are ignored, and so is a value that is not offered, which only a first launch writes.
    pub fn import_profile(&mut self, text: &str) -> Result<Vec<String>, SettingsError> {
        let doc: ProfileSettings = parse_doc(text, "profile import")?;
        self.profile = doc;
        let mut dropped = self.sanitize();
        dropped.extend(Self::drop_unoffered(
            &self.catalogue,
            &mut self.profile.values,
        ));
        self.save()?;
        Ok(dropped)
    }

    /// The profile document as RON, for export.
    pub fn export_profile(&self) -> Result<String, SettingsError> {
        euc_reflect::to_ron(&self.profile).map_err(|e| SettingsError::Parse {
            path: "profile export".into(),
            message: e.to_string(),
        })
    }

    /// Drops saved keys that are unknown, in the wrong document, or out of range.
    fn sanitize(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        for (values, scope) in [
            (&mut self.machine.values, PlayerScope::Machine),
            (&mut self.profile.values, PlayerScope::Profile),
        ] {
            let keys: Vec<String> = values.iter().map(|(k, _)| k.clone()).collect();
            for key in keys {
                let ok = self.catalogue.setting(&key).is_some_and(|s| {
                    s.player == Some(scope)
                        && values.get(&key).is_some_and(|v| s.kind.accept(v).is_ok())
                });
                if !ok {
                    values.remove(&key);
                    dropped.push(key);
                }
            }
        }
        dropped
    }

    pub fn catalogue(&self) -> &Catalogue {
        &self.catalogue
    }

    pub(crate) fn machine_mut(&mut self) -> &mut MachineSettings {
        &mut self.machine
    }

    pub fn machine(&self) -> &MachineSettings {
        &self.machine
    }

    pub fn profile(&self) -> &ProfileSettings {
        &self.profile
    }

    /// Writes both documents. Without a directory nothing is written; either way the commit is
    /// noted for [`SettingsStore::take_committed`].
    pub fn save(&self) -> Result<(), SettingsError> {
        self.committed.store(true, Ordering::Relaxed);
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        write_doc(&dir.join(MACHINE_FILE), &self.machine)?;
        write_doc(&dir.join(PROFILE_FILE), &self.profile)
    }

    // ----- values -----

    /// Safe video for this session: windowed 1280x720, Low, vsync on. Never saved.
    pub fn set_safe_video(&mut self, on: bool) {
        self.safe_video = on;
    }

    pub fn safe_video(&self) -> bool {
        self.safe_video
    }

    /// Every setting's effective value: defaults, the preset, the documents, then safe video
    /// and a staged display mode.
    pub fn resolved(&self) -> Resolved {
        // The game's values under the player's, and over the catalogue (settings doc §3). The
        // player never holds a row with no player scope (`set` refuses it, `sanitize` drops it),
        // so those rows always take the game's value.
        let mut saved = self.game.clone();
        saved.extend(merged(&self.machine.values, &self.profile.values));
        let mut preset = None;
        if self.safe_video {
            preset = Some(Tier::Low);
            for (k, v) in safe_video_values() {
                saved.set(k, v);
            }
        }
        if let Some(change) = &self.display {
            for (k, v) in change.staged.to_settings() {
                saved.set(k, v);
            }
        }
        let resolved = self.catalogue.resolve(&saved, preset);
        if self.locks.is_empty() {
            return resolved;
        }
        // Locks last: each locked row takes the value its lock allows.
        for lock in self.locks.iter() {
            let Some(setting) = self.catalogue.setting(&lock.key) else {
                continue;
            };
            let current = resolved
                .get(&lock.key)
                .cloned()
                .unwrap_or_else(|| setting.default.clone());
            saved.set(
                lock.key.clone(),
                self.locks.enforce(&lock.key, &current, &setting.default),
            );
        }
        self.catalogue.resolve(&saved, preset)
    }

    // ----- the game's values -----

    /// Puts the game's saved values (its `config/<module>.ron`, SET-11) under the player's,
    /// replacing any before. Returns what was not applied:
    ///
    /// - values a game may not save (an unknown key, a setting of another scope, a value the
    ///   row refuses, a row the engine does not read yet), as the studio reports them;
    /// - a value for a player row with tiers: such a row follows the preset, whose tiers are
    ///   the game's values for it (settings doc §4), and one saved value would pin it under
    ///   every preset.
    ///
    /// A row with no player scope then takes the game's value, which nothing the player does
    /// changes. A player row with no tiers starts at it: the player's saved value wins, and a
    /// reset returns to it.
    pub fn set_game_values(&mut self, values: &Values) -> Vec<Problem> {
        let mut problems = self.catalogue.value_problems(values, Scope::Game);
        let mut game = Values::new();
        for (key, value) in values.iter() {
            if problems
                .iter()
                .any(|p| p.key.as_deref() == Some(key.as_str()))
            {
                continue;
            }
            let Some(setting) = self.catalogue.setting(key) else {
                continue;
            };
            if setting.player.is_some() && setting.tiers.is_some() {
                problems.push(Problem {
                    module: self
                        .catalogue
                        .owner(key)
                        .map(|m| m.module.clone())
                        .unwrap_or_default(),
                    key: Some(key.clone()),
                    message: "follows the quality preset: save its tiers instead".into(),
                });
                continue;
            }
            game.set(key.clone(), value.clone());
        }
        self.game = game;
        problems
    }

    /// The game's values in force: those [`SettingsStore::set_game_values`] applied.
    pub fn game_values(&self) -> &Values {
        &self.game
    }

    /// The value a row has with nothing of the player's saved: the game's, else the default.
    fn base_value(&self, key: &str) -> Option<SettingValue> {
        self.game.get(key).cloned().or_else(|| {
            let setting = self.catalogue.setting(key)?;
            // Only Phone gives an untiered row a value of its own.
            Some(match self.phone_gives(key) {
                true => setting.at_tier(Tier::Phone).clone(),
                false => setting.default.clone(),
            })
        })
    }

    /// Whether the preset in effect is Phone and has a value of its own for `key`.
    fn phone_gives(&self, key: &str) -> bool {
        let phone = self
            .catalogue
            .setting(key)
            .is_some_and(|s| s.phone.is_some());
        phone && self.resolved().tier == Some(Tier::Phone)
    }

    // ----- session locks -----

    /// Puts a session's locks in force (replacing any before). The documents keep the player's
    /// values; the resolved values follow the locks.
    pub fn set_locks(&mut self, locks: SessionLocks) {
        self.locks = locks;
    }

    /// The locks in force.
    pub fn locks(&self) -> &SessionLocks {
        &self.locks
    }

    /// Lifts every lock: the player's values come back.
    pub fn clear_locks(&mut self) {
        self.locks = SessionLocks::new();
    }

    // ----- roaming -----

    /// Uses a fixed clock (seconds since 1970) for category stamps; `None` goes back to the
    /// system clock.
    pub fn set_clock(&mut self, now: Option<u64>) {
        self.now = now;
    }

    fn now(&self) -> u64 {
        self.now.unwrap_or_else(|| {
            web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        })
    }

    fn stamp(&mut self, category: &str) {
        let now = self.now();
        self.profile.stamps.insert(category.to_string(), now);
    }

    fn roaming_on(&self) -> bool {
        self.get(ROAMING_KEY)
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    /// The profile document for the player's account (`settings.roaming`): profile rows,
    /// bindings and the category stamps. Machine rows are never in it.
    pub fn export_roaming(&self) -> Result<String, SettingsError> {
        if !self.roaming_on() {
            return Err(SettingsError::RoamingOff);
        }
        // A value only a first launch writes stays on this machine.
        let mut values = self.profile.values.clone();
        Self::drop_unoffered(&self.catalogue, &mut values);
        let doc = RoamingProfile {
            schema_version: crate::document::SCHEMA_VERSION,
            values,
            bindings: self.profile.bindings.clone(),
            stamps: self.profile.stamps.clone(),
        };
        euc_reflect::to_ron(&doc).map_err(|e| SettingsError::Parse {
            path: "roaming export".into(),
            message: e.to_string(),
        })
    }

    /// Merges a roaming copy from the account: for each category (menu page, or bindings) the
    /// newer stamp wins. Machine rows, unknown rows, values that are not offered and fields that
    /// are not part of the profile (a resolution, a GPU) are ignored and reported. A value a
    /// first launch wrote here always gives way to the copy: it is removed, so the setting reads
    /// as its default unless the copy carries a choice.
    pub fn import_roaming(&mut self, text: &str) -> Result<RoamingReport, SettingsError> {
        if !self.roaming_on() {
            return Err(SettingsError::RoamingOff);
        }
        let doc: RoamingProfile =
            euc_reflect::from_ron(text).map_err(|e| SettingsError::Parse {
                path: "roaming import".into(),
                message: e.to_string(),
            })?;
        if doc.schema_version > crate::document::SCHEMA_VERSION {
            return Err(SettingsError::NewerSchema {
                path: "roaming import".into(),
                found: doc.schema_version,
                supported: crate::document::SCHEMA_VERSION,
            });
        }
        let mut report = RoamingReport::default();
        let mut incoming: BTreeMap<String, Vec<(String, SettingValue)>> = BTreeMap::new();
        for (key, value) in doc.values.iter() {
            let ok = self.catalogue.setting(key).is_some_and(|s| {
                s.player == Some(PlayerScope::Profile)
                    && s.kind.accept(value).is_ok()
                    && s.settable(value).is_ok()
            });
            if ok {
                incoming
                    .entry(Page::of(key).id().to_string())
                    .or_default()
                    .push((key.clone(), value.clone()));
            } else {
                report.rejected.push(key.clone());
            }
        }
        let mut categories: Vec<String> = doc.stamps.keys().cloned().collect();
        categories.extend(incoming.keys().cloned());
        categories.sort();
        categories.dedup();
        for category in categories {
            let theirs = doc.stamps.get(&category).copied().unwrap_or(0);
            let ours = self.profile.stamps.get(&category).copied();
            if ours.is_some_and(|o| o >= theirs) {
                report.kept.push(category);
                continue;
            }
            if category == BINDINGS_CATEGORY {
                self.profile.bindings = doc.bindings.clone();
            } else {
                let keys: Vec<String> = self
                    .profile
                    .values
                    .iter()
                    .map(|(k, _)| k.clone())
                    .filter(|k| Page::of(k).id() == category)
                    .collect();
                for k in keys {
                    self.profile.values.remove(&k);
                }
                for (k, v) in incoming.remove(&category).unwrap_or_default() {
                    self.profile.values.set(k, v);
                }
            }
            self.profile.stamps.insert(category.clone(), theirs);
            report.taken.push(category);
        }
        Self::drop_unoffered(&self.catalogue, &mut self.profile.values);
        self.save()?;
        Ok(report)
    }

    /// Whether a document was committed since the last call: the time to publish
    /// [`crate::SettingsApplied`].
    pub fn take_committed(&mut self) -> bool {
        self.committed.swap(false, Ordering::Relaxed)
    }

    /// One effective value.
    pub fn get(&self, key: &str) -> Option<SettingValue> {
        self.resolved().get(key).cloned()
    }

    /// The preset in effect, Custom when tiered rows were edited.
    pub fn preset(&self) -> QualityPreset {
        let base = self
            .resolved()
            .tier
            .or_else(|| self.catalogue.default_tier())
            .unwrap_or(Tier::High);
        if self
            .tiered_rows()
            .any(|k| self.machine.values.get(k).is_some())
        {
            QualityPreset::Custom { base }
        } else {
            QualityPreset::Tier(base)
        }
    }

    fn tiered_rows(&self) -> impl Iterator<Item = &str> {
        self.catalogue
            .settings()
            .filter(|(_, s)| s.tiers.is_some() && s.player.is_some() && s.key != QUALITY_PRESET_KEY)
            .map(|(_, s)| s.key.as_str())
    }

    /// Chooses a preset: every tiered row follows it again.
    pub fn apply_preset(&mut self, tier: Tier) -> Result<(), SettingsError> {
        let mut rows: Vec<String> = self.tiered_rows().map(str::to_string).collect();
        if tier == Tier::Phone {
            // The untiered rows Phone has a value for follow it too.
            let phone = self.catalogue.settings().filter(|(_, s)| s.phone.is_some());
            rows.extend(phone.map(|(_, s)| s.key.clone()));
        }
        for key in rows {
            self.machine.values.remove(&key);
            self.profile.values.remove(&key);
        }
        let value = SettingValue::Text(tier.as_str().to_string());
        self.store_row(QUALITY_PRESET_KEY, PlayerScope::Machine, value);
        self.quality_edits += 1;
        self.save()
    }

    /// How many times this session the quality preset or a tiered row was set or reset, or
    /// at Phone a row Phone gives a value
    /// (SET-15). Compare two readings to tell whether the player chose between them.
    pub fn quality_edits(&self) -> u64 {
        self.quality_edits
    }

    /// Changes one row and saves. Editing a tiered row stores every tiered row at the current
    /// preset first, so the edit is the only change (Custom). Display rows go through
    /// [`SettingsStore::stage_display`] instead.
    pub fn set(&mut self, key: &str, value: SettingValue) -> Result<(), SettingsError> {
        let setting = self
            .catalogue
            .setting(key)
            .ok_or_else(|| SettingsError::Unknown(key.to_string()))?;
        let scope = setting
            .player
            .ok_or_else(|| SettingsError::NotPlayer(key.to_string()))?;
        if is_display_key(key) {
            return Err(SettingsError::NeedsConfirm(key.to_string()));
        }
        let value = setting
            .kind
            .accept(&value)
            .map_err(|message| SettingsError::Invalid {
                key: key.to_string(),
                message,
            })?;
        setting
            .settable(&value)
            .map_err(|message| SettingsError::Invalid {
                key: key.to_string(),
                message,
            })?;
        self.locks
            .check(key, &value)
            .map_err(|reason| SettingsError::Locked {
                key: key.to_string(),
                reason,
            })?;
        if key == QUALITY_PRESET_KEY {
            let tier =
                value
                    .as_str()
                    .and_then(Tier::parse)
                    .ok_or_else(|| SettingsError::Invalid {
                        key: key.to_string(),
                        message: "not a preset".into(),
                    })?;
            return self.apply_preset(tier);
        }
        if setting.tiers.is_some() {
            let resolved = self.resolved();
            let rows: Vec<String> = self.tiered_rows().map(str::to_string).collect();
            for row in rows {
                if row != key
                    && self.machine.values.get(&row).is_none()
                    && let Some(v) = resolved.get(&row)
                {
                    self.machine.values.set(row, v.clone());
                }
            }
            self.machine.values.set(key, value);
            self.quality_edits += 1;
        } else {
            if scope == PlayerScope::Profile {
                self.stamp(Page::of(key).id());
            }
            self.quality_edits += u64::from(self.phone_gives(key));
            self.store_row(key, scope, value);
        }
        self.save()
    }

    /// Stores a non-tiered row, or removes it when it equals its base: the game's value, else
    /// the default.
    fn store_row(&mut self, key: &str, scope: PlayerScope, value: SettingValue) {
        let default = self.base_value(key);
        let values = match scope {
            PlayerScope::Machine => &mut self.machine.values,
            PlayerScope::Profile => &mut self.profile.values,
        };
        if default.is_some_and(|d| same(&d, &value)) {
            values.remove(key);
        } else {
            values.set(key, value);
        }
    }

    /// Restores one row to the game's value, else its default (or its preset value).
    pub fn reset(&mut self, key: &str) -> Result<(), SettingsError> {
        if key == QUALITY_PRESET_KEY
            || self
                .catalogue
                .setting(key)
                .is_some_and(|s| s.tiers.is_some() && s.player.is_some())
            || self.phone_gives(key)
        {
            self.quality_edits += 1;
        }
        self.machine.values.remove(key);
        if self.profile.values.remove(key).is_some() {
            self.stamp(Page::of(key).id());
        }
        self.save()
    }

    // ----- the cvar bridge -----

    /// Writes every player row's effective value to its cvar, by key. A row marked
    /// `restart` keeps the value it booted with until the next launch. Returns the keys
    /// written.
    pub fn apply_cvars(&mut self, cvars: &mut CVarRegistry) -> Result<Vec<String>, SettingsError> {
        let resolved = self.resolved();
        let mut written = Vec::new();
        let rows: Vec<(String, bool)> = self
            .catalogue
            .settings()
            .filter(|(_, s)| s.player.is_some())
            .map(|(_, s)| (s.key.clone(), s.restart))
            .collect();
        for (key, restart) in rows {
            let Some(value) = resolved.get(&key) else {
                continue;
            };
            if let Some(old) = self.applied.get(&key)
                && (restart || same(old, value))
            {
                continue;
            }
            write_cvar(cvars, &key, value)?;
            self.applied.insert(key.clone(), value.clone());
            written.push(key);
        }
        Ok(written)
    }

    /// Restart rows whose saved value differs from the one running.
    pub fn pending_restart(&self) -> Vec<String> {
        let resolved = self.resolved();
        self.catalogue
            .settings()
            .filter(|(_, s)| s.restart && s.player.is_some())
            .filter(|(_, s)| {
                matches!((self.applied.get(&s.key), resolved.get(&s.key)), (Some(a), Some(b)) if !same(a, b))
            })
            .map(|(_, s)| s.key.clone())
            .collect()
    }

    /// Applies the profile to input: writes the cvars, then lets input read its tuning and
    /// vibration strength from them, and applies the bindings document to every player.
    pub fn apply_input(
        &mut self,
        cvars: &mut CVarRegistry,
        input: &mut InputRuntime,
    ) -> Result<Vec<String>, SettingsError> {
        self.apply_cvars(cvars)?;
        input.apply_cvars(cvars);
        let mut skipped = Vec::new();
        let mut players = input.devices.players();
        if players.is_empty() {
            players.push(euc_input::PlayerSlot(0));
        }
        for player in players {
            skipped.extend(input.map.apply_profile(player, &self.profile.bindings));
        }
        Ok(skipped)
    }

    /// The input tuning the profile describes.
    pub fn input_tuning(&self) -> InputTuning {
        let resolved = self.resolved();
        InputTuning::from_settings(|k| resolved.get(k).cloned())
    }

    /// The dead-zone visualiser's data: a raw stick position through the player's dead
    /// zone and curve as they are now (unsaved edits included).
    pub fn dead_zone_preview(&self, side: Side, raw: euc_math::Vec2) -> StickPreview {
        self.input_tuning().preview(side, raw)
    }

    /// Stores the player's bindings (after a rebind) and saves.
    pub fn set_bindings(&mut self, profile: BindingProfile) -> Result<(), SettingsError> {
        self.profile.bindings = profile;
        self.stamp(BINDINGS_CATEGORY);
        self.save()
    }

    // ----- display transaction -----

    /// The confirmed display settings.
    pub fn confirmed_display(&self) -> DisplaySettings {
        let saved = merged(&self.machine.values, &Values::new());
        let mut lookup = self.catalogue.resolve(&saved, None);
        if self.safe_video {
            let mut s = saved.clone();
            for (k, v) in safe_video_values() {
                s.set(k, v);
            }
            lookup = self.catalogue.resolve(&s, Some(Tier::Low));
        }
        DisplaySettings::from_settings(|k| lookup.get(k).cloned())
    }

    /// Stages a display mode: the caller applies the returned settings now, and the store
    /// reverts after `settings.confirm_timeout_s` unless confirmed. Nothing is saved yet.
    pub fn stage_display(&mut self, staged: DisplaySettings) -> DisplaySettings {
        let previous = match self.display.take() {
            Some(change) => change.previous,
            None => self.confirmed_display(),
        };
        let timeout = self
            .resolved()
            .get(CONFIRM_TIMEOUT_KEY)
            .and_then(SettingValue::as_f64)
            .unwrap_or(15.0) as f32;
        self.display = Some(DisplayChange {
            previous,
            staged: staged.clone(),
            remaining_s: timeout.max(1.0),
        });
        staged
    }

    pub fn display_change(&self) -> Option<&DisplayChange> {
        self.display.as_ref()
    }

    /// Keeps the staged mode and saves the machine document.
    pub fn confirm_display(&mut self) -> Result<(), SettingsError> {
        let change = self.display.take().ok_or(SettingsError::NoDisplayChange)?;
        for (key, value) in change.staged.to_settings() {
            self.store_row(key, PlayerScope::Machine, value);
        }
        self.safe_video = false;
        self.save()
    }

    /// Drops the staged mode. Returns the confirmed settings to apply again.
    pub fn cancel_display(&mut self) -> Result<DisplaySettings, SettingsError> {
        let change = self.display.take().ok_or(SettingsError::NoDisplayChange)?;
        Ok(change.previous)
    }

    /// Counts the confirmation down. Returns the settings to apply when it runs out.
    pub fn tick_display(&mut self, dt_s: f32) -> Option<DisplaySettings> {
        let change = self.display.as_mut()?;
        change.remaining_s -= dt_s.max(0.0);
        if change.remaining_s > 1e-3 {
            return None;
        }
        self.display.take().map(|c| c.previous)
    }

    // ----- probe -----

    /// The recommended preset for this GPU, from the cache when the GPU is the same.
    /// A new GPU is probed and cached (and saved).
    pub fn probe(&mut self, facts: &AdapterFacts) -> Result<Tier, SettingsError> {
        self.probe_with(&facts.name, || facts.clone())
    }

    /// The recommended preset for the GPU called `gpu_name`: the cache answers when it is the
    /// GPU probed before, and only a new GPU calls `measure` (which runs the timed pass) and
    /// is cached and saved.
    pub fn probe_with(
        &mut self,
        gpu_name: &str,
        measure: impl FnOnce() -> AdapterFacts,
    ) -> Result<Tier, SettingsError> {
        if let Some(cache) = &self.machine.probe
            && cache.gpu_name == gpu_name
            && let Some(tier) = Tier::parse(&cache.recommended)
        {
            return Ok(tier);
        }
        let facts = measure();
        let tier = recommend(&facts);
        self.machine.probe = Some(ProbeCache {
            gpu_name: gpu_name.to_string(),
            recommended: tier.as_str().to_string(),
        });
        self.save()?;
        Ok(tier)
    }

    /// The cached recommendation, a mark on the preset row and not a preset.
    pub fn recommended(&self) -> Option<Tier> {
        self.machine
            .probe
            .as_ref()
            .and_then(|p| Tier::parse(&p.recommended))
    }

    /// First launch: probe, choose the recommended preset, save.
    pub fn first_launch(&mut self, facts: &AdapterFacts) -> Result<Tier, SettingsError> {
        let tier = self.probe(facts)?;
        self.apply_preset(tier)?;
        Ok(tier)
    }

    /// A first launch whose GPU was ranked late (SET-15): the recommendation is recorded
    /// either way, but the preset is applied only when no quality row or preset changed since
    /// [`SettingsStore::quality_edits`] read `since` (a startup option, the first-launch card, a
    /// URL parameter). Returns the recommended tier and whether it was applied.
    pub fn first_launch_since(
        &mut self,
        facts: &AdapterFacts,
        since: u64,
    ) -> Result<(Tier, bool), SettingsError> {
        let tier = self.probe(facts)?;
        if self.quality_edits != since {
            return Ok((tier, false));
        }
        self.apply_preset(tier)?;
        Ok((tier, true))
    }

    // ----- phase 1 import -----

    /// Reads the phase 1 bindings and volume files into the profile, once. Later calls do
    /// nothing, even if the files are still there.
    pub fn import_p1(&mut self, files: &P1Files) -> Result<ImportReport, SettingsError> {
        let mut report = ImportReport::default();
        if self.profile.imported_p1 {
            return Ok(report);
        }
        report.ran = true;
        if let Some(path) = files.bindings.as_deref().filter(|p| p.exists()) {
            match std::fs::read_to_string(path) {
                Ok(text) => {
                    let parsed = BindingProfile::from_ron(&text)
                        .or_else(|_| BindingProfile::from_json(&text));
                    match parsed {
                        Ok(profile) => {
                            self.profile.bindings = profile;
                            report.bindings = true;
                        }
                        Err(e) => report.skipped.push(format!("{}: {e}", path.display())),
                    }
                }
                Err(e) => report.skipped.push(format!("{}: {e}", path.display())),
            }
        }
        if let Some(path) = files.volumes.as_deref().filter(|p| p.exists()) {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            match Values::from_ron(&text) {
                Ok(values) => {
                    for (key, value) in values.iter() {
                        if !P1_VOLUME_KEYS.contains(&key.as_str()) {
                            report.skipped.push(key.clone());
                            continue;
                        }
                        match self.set(key, value.clone()) {
                            Ok(()) => report.volumes.push(key.clone()),
                            Err(e) => report.skipped.push(e.to_string()),
                        }
                    }
                }
                Err(e) => report.skipped.push(format!("{}: {e}", path.display())),
            }
        }
        self.profile.imported_p1 = true;
        self.save()?;
        Ok(report)
    }
}

fn is_display_key(key: &str) -> bool {
    use euc_platform::{MONITOR_KEY, REFRESH_KEY, RESOLUTION_KEY, WINDOW_MODE_KEY};
    [WINDOW_MODE_KEY, MONITOR_KEY, RESOLUTION_KEY, REFRESH_KEY].contains(&key)
}

/// Safe video: windowed 1280x720 at the Low preset with vsync on.
pub fn safe_video_values() -> Vec<(&'static str, SettingValue)> {
    let mut out = DisplaySettings {
        mode: WindowMode::Windowed,
        resolution: Some((1280, 720)),
        ..DisplaySettings::default()
    }
    .to_settings();
    out.push((PRESENT_MODE_KEY, SettingValue::Text("fifo".into())));
    out.push((
        QUALITY_PRESET_KEY,
        SettingValue::Text(Tier::Low.as_str().into()),
    ));
    out
}

/// Writes one value to its cvar with the type its value has.
pub fn write_cvar(
    cvars: &mut CVarRegistry,
    key: &str,
    value: &SettingValue,
) -> Result<(), SettingsError> {
    let result = match value {
        SettingValue::Bool(v) => cvars.set(key, "bool", v),
        SettingValue::Int(v) => cvars.set(key, "i64", v),
        SettingValue::Float(v) => cvars.set(key, "f64", v),
        SettingValue::Text(v) => cvars.set(key, "String", v),
    };
    result.map_err(|e| SettingsError::CVar {
        key: key.to_string(),
        message: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn preset_key_matches_reflection() {
        assert_eq!(super::QUALITY_PRESET_KEY, euc_reflect::settings::PRESET_KEY);
    }
}
