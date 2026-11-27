//! Memory's boot configuration from a game's settings and budget profile files (MEM-13).
//!
//! Memory is the bottom of the graph and reads neither settings nor files, so this crate, which
//! already mirrors memory's cvars (DIAG-D10), turns the `mem.*` settings and a game's
//! `budgets/<profile>.ron` into the [`MemoryConfig`] that `MemorySystem::configure` applies.
//!
//! A profile file has the memory spec's format, with an optional `base`:
//!
//! ```ron
//! BudgetProfile(
//!     base: "pc_high",                 // start from this built-in profile (optional)
//!     platform_limit_gb: 24.0,         // 0 or left out with no base: no limit
//!     reserve_headroom_gb: 2.0,
//!     tags: {
//!         "Renderer.Textures": (soft_mb: 6144, hard_mb: 7168),
//!         "Audio":             (soft_mb: 0, hard_mb: 0),   // hard 0: no budget
//!     },
//! )
//! ```
//!
//! With a base, the file changes only what it lists; without one, it is the whole profile.

use std::collections::BTreeMap;

use euc_memory::{
    auto_profile, BudgetProfile, MemTag, MemoryBudget, MemoryConfig, ProfileError,
    BUDGET_PROFILE_SETTING, BUILTIN_PROFILES, PLATFORM_LIMIT_SETTING, PRESSURE_CRITICAL_SETTING,
    PRESSURE_HARD_SETTING, PRESSURE_SOFT_SETTING, REFUSAL_HOLD_SETTING,
};
use euc_reflect::settings::SettingValue;
use serde::Deserialize;

const MIB: u64 = 1 << 20;
const GIB: f64 = (1u64 << 30) as f64;
/// The largest limit or headroom a file or setting may give, as `mem.platform_limit_gb` allows.
const MAX_GB: f64 = 1024.0;
/// The largest budget a file may give one tag: 1 TiB.
const MAX_MB: u64 = 1 << 20;

/// Why the memory configuration could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryConfigError {
    /// The profile file is not valid RON in the profile format.
    Parse { profile: String, message: String },
    /// The file names a tag that is neither fixed nor registered.
    UnknownTag { profile: String, tag: String },
    /// The file's `base` is not a built-in profile.
    UnknownBase { profile: String, base: String },
    /// A number in the file is out of range: a negative or huge limit, or soft over 1 TiB.
    BadNumber { profile: String, field: String },
    /// A `mem.*` setting is not a value its key accepts.
    BadSetting { key: &'static str, value: String },
    /// The profile, or the thresholds, break a rule.
    Profile {
        profile: String,
        error: ProfileError,
    },
}

impl std::fmt::Display for MemoryConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse { profile, message } => write!(f, "budget profile {profile}: {message}"),
            Self::UnknownTag { profile, tag } => {
                write!(
                    f,
                    "budget profile {profile}: no memory tag is named {tag:?}"
                )
            }
            Self::UnknownBase { profile, base } => write!(
                f,
                "budget profile {profile}: base {base:?} is not one of {BUILTIN_PROFILES:?}"
            ),
            Self::BadNumber { profile, field } => {
                write!(f, "budget profile {profile}: {field} is out of range")
            }
            Self::BadSetting { key, value } => write!(f, "{key}: {value} is not accepted"),
            Self::Profile { profile, error } => write!(f, "budget profile {profile}: {error}"),
        }
    }
}

impl std::error::Error for MemoryConfigError {}

#[derive(Deserialize)]
#[serde(rename = "BudgetProfile", deny_unknown_fields)]
struct ProfileFile {
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    platform_limit_gb: Option<f64>,
    #[serde(default)]
    reserve_headroom_gb: Option<f64>,
    #[serde(default)]
    tags: BTreeMap<String, TagRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TagRow {
    soft_mb: u64,
    hard_mb: u64,
}

/// Reads a profile file named `name`. Tags are looked up by name, so a game registers its
/// dynamic tags first. The profile is not validated here; [`memory_config`] does that.
pub fn parse_budget_profile(name: &str, text: &str) -> Result<BudgetProfile, MemoryConfigError> {
    let options =
        ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let file: ProfileFile = options
        .from_str(text)
        .map_err(|e| MemoryConfigError::Parse {
            profile: name.to_string(),
            message: e.to_string(),
        })?;
    let mut profile = match &file.base {
        Some(base) => {
            let mut profile =
                BudgetProfile::builtin(base).ok_or_else(|| MemoryConfigError::UnknownBase {
                    profile: name.to_string(),
                    base: base.clone(),
                })?;
            profile.name = name.to_string();
            profile
        }
        None => BudgetProfile::empty(name),
    };
    let gb = |field: &str, value: f64| -> Result<u64, MemoryConfigError> {
        if value.is_finite() && (0.0..=MAX_GB).contains(&value) {
            Ok((value * GIB) as u64)
        } else {
            Err(MemoryConfigError::BadNumber {
                profile: name.to_string(),
                field: field.to_string(),
            })
        }
    };
    if let Some(limit) = file.platform_limit_gb {
        profile.platform_limit_bytes = gb("platform_limit_gb", limit)?;
    }
    if let Some(headroom) = file.reserve_headroom_gb {
        profile.headroom_bytes = gb("reserve_headroom_gb", headroom)?;
    }
    for (tag_name, row) in &file.tags {
        let tag = MemTag::by_name(tag_name).ok_or_else(|| MemoryConfigError::UnknownTag {
            profile: name.to_string(),
            tag: tag_name.clone(),
        })?;
        if row.soft_mb > MAX_MB || row.hard_mb > MAX_MB {
            return Err(MemoryConfigError::BadNumber {
                profile: name.to_string(),
                field: tag_name.clone(),
            });
        }
        if row.hard_mb == 0 {
            profile.remove(tag);
        } else {
            profile.set(MemoryBudget {
                tag,
                soft_bytes: row.soft_mb * MIB,
                hard_bytes: row.hard_mb * MIB,
            });
        }
    }
    Ok(profile)
}

/// The memory configuration a process boots with, from its settings (`lookup`, by key) and a
/// game's profile files (`files`: a profile's name and its RON text):
///
/// - `mem.budget_profile`: `auto` picks `server` on a server, else `web` in a browser build,
///   else `pc_high` with 24 GiB of physical memory or more, else `pc_min` ([`auto_profile`]). A
///   file for that name replaces the built-in profile, or changes it when it names it as its
///   `base`.
/// - `mem.platform_limit_gb`: 0 takes the profile's limit, held to three quarters of
///   `physical_bytes` when that is known, so pressure still comes on a smaller machine.
/// - `mem.pressure_soft_pct`, `mem.pressure_hard_pct`, `mem.pressure_critical_pct` and
///   `mem.pressure_refusal_hold_frames`.
///
/// A key `lookup` does not give keeps its default. The result is validated.
pub fn memory_config(
    lookup: &dyn Fn(&str) -> Option<SettingValue>,
    server: bool,
    physical_bytes: Option<u64>,
    files: &[(String, String)],
) -> Result<MemoryConfig, MemoryConfigError> {
    let bad = |key: &'static str, value: &SettingValue| MemoryConfigError::BadSetting {
        key,
        value: value.to_string(),
    };
    let number =
        |key: &'static str, min: f64, max: f64| -> Result<Option<f64>, MemoryConfigError> {
            match lookup(key) {
                None => Ok(None),
                Some(value) => match value.as_f64() {
                    Some(n) if n.is_finite() && (min..=max).contains(&n) => Ok(Some(n)),
                    _ => Err(bad(key, &value)),
                },
            }
        };

    let choice = match lookup(BUDGET_PROFILE_SETTING) {
        None => "auto".to_string(),
        Some(value) => match value.as_str() {
            Some(name) if name == "auto" || BUILTIN_PROFILES.contains(&name) => name.to_string(),
            _ => return Err(bad(BUDGET_PROFILE_SETTING, &value)),
        },
    };
    let name = if choice == "auto" {
        auto_profile(server, physical_bytes).to_string()
    } else {
        choice
    };
    let profile = match files.iter().find(|(file, _)| *file == name) {
        Some((_, text)) => parse_budget_profile(&name, text)?,
        None => BudgetProfile::builtin(&name).expect("a built-in profile name"),
    };

    let mut config = MemoryConfig::new(profile);
    match number(PLATFORM_LIMIT_SETTING, 0.0, MAX_GB)? {
        Some(gb) if gb > 0.0 => config.platform_limit_bytes = (gb * GIB) as u64,
        _ => {
            let limit = config.profile.platform_limit_bytes;
            if let Some(physical) = physical_bytes
                && limit > 0
            {
                config.platform_limit_bytes = limit.min(physical / 4 * 3).max(1);
            }
        }
    }
    for (key, pct) in [
        (PRESSURE_SOFT_SETTING, &mut config.soft_pct),
        (PRESSURE_HARD_SETTING, &mut config.hard_pct),
        (PRESSURE_CRITICAL_SETTING, &mut config.critical_pct),
    ] {
        if let Some(n) = number(key, 1.0, 100.0)? {
            *pct = n as u8;
        }
    }
    if let Some(frames) = number(REFUSAL_HOLD_SETTING, 1.0, f64::from(u32::MAX))? {
        config.refusal_hold_frames = frames as u32;
    }
    config
        .validate()
        .map_err(|error| MemoryConfigError::Profile {
            profile: name,
            error,
        })?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn none(_: &str) -> Option<SettingValue> {
        None
    }

    #[test]
    fn a_profile_file_reads_in_the_specs_format() {
        let text = r#"BudgetProfile(
            platform_limit_gb: 24.0,
            reserve_headroom_gb: 2.0,
            tags: {
                "Renderer.Textures":  (soft_mb: 6144, hard_mb: 7168),
                "Renderer.Geometry":  (soft_mb: 3072, hard_mb: 3584),
                "Streaming":          (soft_mb: 2048, hard_mb: 2560),
                "Ecs":                (soft_mb: 1536, hard_mb: 2048),
                "Physics":            (soft_mb:  768, hard_mb: 1024),
                "Audio":              (soft_mb:  512, hard_mb:  640),
                "Untagged":           (soft_mb:  128, hard_mb:  256),
            },
        )"#;
        let profile = parse_budget_profile("console", text).unwrap();
        assert_eq!(profile.name, "console");
        assert_eq!(profile.platform_limit_bytes, 24 * GB);
        assert_eq!(profile.headroom_bytes, 2 * GB);
        assert_eq!(profile.budgets.len(), 7);
        let textures = profile.budget(MemTag::RendererTextures).unwrap();
        assert_eq!(textures.soft_bytes, 6144 * MIB);
        assert_eq!(textures.hard_bytes, 7168 * MIB);
        assert!(profile.budget(MemTag::Renderer).is_none());
        profile.validate().unwrap();
    }

    #[test]
    fn a_file_with_a_base_changes_only_its_lines() {
        let text = r#"BudgetProfile(base: "pc_high", tags: {
            "Renderer.Textures": (soft_mb: 6144, hard_mb: 7168),
            "Audio": (soft_mb: 0, hard_mb: 0),
        })"#;
        let profile = parse_budget_profile("pc_high", text).unwrap();
        let builtin = BudgetProfile::builtin("pc_high").unwrap();
        assert_eq!(profile.platform_limit_bytes, builtin.platform_limit_bytes);
        assert_eq!(
            profile.budget(MemTag::RendererTextures).unwrap().hard_bytes,
            7168 * MIB
        );
        assert!(profile.budget(MemTag::Audio).is_none(), "hard 0 removes it");
        assert_eq!(profile.budget(MemTag::Ecs), builtin.budget(MemTag::Ecs));
        assert_eq!(profile.budgets.len(), builtin.budgets.len() - 1);

        // Through the settings: the game's file replaces the built-in profile of its name.
        let lookup = |key: &str| {
            (key == BUDGET_PROFILE_SETTING).then(|| SettingValue::Text("pc_high".into()))
        };
        let files = [("pc_high".to_string(), text.to_string())];
        let config = memory_config(&lookup, false, None, &files).unwrap();
        assert_eq!(config.profile, profile);
        // Over its parent's 8 GiB: the file is read, then refused.
        let over = r#"BudgetProfile(base: "pc_high", tags: {
            "Renderer.Textures": (soft_mb: 0, hard_mb: 9000),
        })"#;
        let files = [("pc_high".to_string(), over.to_string())];
        assert!(matches!(
            memory_config(&lookup, false, None, &files),
            Err(MemoryConfigError::Profile {
                error: ProfileError::OverParent { .. },
                ..
            })
        ));
    }

    #[test]
    fn unknown_tags_and_bad_numbers_are_errors() {
        for (text, expect) in [
            (
                r#"BudgetProfile(tags: {"Nope": (soft_mb: 1, hard_mb: 2)})"#,
                "tag",
            ),
            (r#"BudgetProfile(base: "huge")"#, "base"),
            (r#"BudgetProfile(platform_limit_gb: -1.0)"#, "number"),
            (r#"BudgetProfile(reserve_headroom_gb: 5000.0)"#, "number"),
            (
                r#"BudgetProfile(tags: {"Ai": (soft_mb: 1, hard_mb: 99999999999)})"#,
                "number",
            ),
            (r#"BudgetProfile(limit: 3)"#, "parse"),
            (r#"BudgetProfile(tags: {"Ai": (soft_mb: 1)})"#, "parse"),
            ("not ron", "parse"),
        ] {
            let error = parse_budget_profile("x", text).unwrap_err();
            let kind = match error {
                MemoryConfigError::UnknownTag { .. } => "tag",
                MemoryConfigError::UnknownBase { .. } => "base",
                MemoryConfigError::BadNumber { .. } => "number",
                MemoryConfigError::Parse { .. } => "parse",
                _ => "other",
            };
            assert_eq!(kind, expect, "{text}: {error}");
        }
        assert!(parse_budget_profile("x", "BudgetProfile()")
            .unwrap()
            .budgets
            .is_empty());
    }

    #[test]
    fn the_settings_pick_the_profile_limit_and_thresholds() {
        // Nothing set: auto, defaults.
        let config = memory_config(&none, false, Some(32 * GB), &[]).unwrap();
        assert_eq!(config.profile.name, "pc_high");
        assert_eq!(config.platform_limit_bytes, 24 * GB);
        assert_eq!(
            (config.soft_pct, config.hard_pct, config.critical_pct),
            (85, 92, 97)
        );
        assert_eq!(config.refusal_hold_frames, euc_memory::REFUSAL_HOLD_FRAMES);
        assert_eq!(
            memory_config(&none, true, Some(64 * GB), &[])
                .unwrap()
                .profile
                .name,
            "server"
        );

        let lookup = |key: &str| match key {
            BUDGET_PROFILE_SETTING => Some(SettingValue::Text("console".into())),
            PLATFORM_LIMIT_SETTING => Some(SettingValue::Float(20.0)),
            PRESSURE_SOFT_SETTING => Some(SettingValue::Int(70)),
            PRESSURE_HARD_SETTING => Some(SettingValue::Int(80)),
            PRESSURE_CRITICAL_SETTING => Some(SettingValue::Int(90)),
            REFUSAL_HOLD_SETTING => Some(SettingValue::Int(120)),
            _ => None,
        };
        let config = memory_config(&lookup, false, Some(8 * GB), &[]).unwrap();
        assert_eq!(config.profile.name, "console");
        assert_eq!(
            config.platform_limit_bytes,
            20 * GB,
            "the setting is not held down"
        );
        assert_eq!(
            (config.soft_pct, config.hard_pct, config.critical_pct),
            (70, 80, 90)
        );
        assert_eq!(config.refusal_hold_frames, 120);

        for (key, value) in [
            (BUDGET_PROFILE_SETTING, SettingValue::Text("huge".into())),
            (PLATFORM_LIMIT_SETTING, SettingValue::Float(-1.0)),
            (PRESSURE_SOFT_SETTING, SettingValue::Int(0)),
            (REFUSAL_HOLD_SETTING, SettingValue::Text("x".into())),
        ] {
            let lookup = |k: &str| (k == key).then(|| value.clone());
            assert!(
                matches!(
                    memory_config(&lookup, false, None, &[]),
                    Err(MemoryConfigError::BadSetting { key: k, .. }) if k == key
                ),
                "{key}"
            );
        }
        // Soft above hard: each in range, together refused.
        let lookup = |key: &str| (key == PRESSURE_SOFT_SETTING).then_some(SettingValue::Int(95));
        assert!(matches!(
            memory_config(&lookup, false, None, &[]),
            Err(MemoryConfigError::Profile {
                error: ProfileError::BadThresholds,
                ..
            })
        ));
    }

    #[test]
    fn the_web_profile_is_a_setting_and_a_base() {
        let lookup =
            |key: &str| (key == BUDGET_PROFILE_SETTING).then(|| SettingValue::Text("web".into()));
        // A browser does not say how much memory the machine has: the profile's 2 GiB holds.
        let config = memory_config(&lookup, false, None, &[]).unwrap();
        assert_eq!(config.profile, BudgetProfile::builtin("web").unwrap());
        assert_eq!(config.pressure().platform_limit_bytes, 2 * GB);

        let text = r#"BudgetProfile(base: "web", tags: {
            "Renderer.Textures": (soft_mb: 400, hard_mb: 512),
        })"#;
        let files = [("web".to_string(), text.to_string())];
        let config = memory_config(&lookup, false, None, &files).unwrap();
        let builtin = BudgetProfile::builtin("web").unwrap();
        assert_eq!(config.profile.platform_limit_bytes, 2 * GB);
        assert_eq!(
            config
                .profile
                .budget(MemTag::RendererTextures)
                .unwrap()
                .hard_bytes,
            512 * MIB
        );
        assert_eq!(
            config.profile.budget(MemTag::Audio),
            builtin.budget(MemTag::Audio)
        );
        assert_eq!(config.profile.budgets.len(), builtin.budgets.len());
    }

    #[test]
    fn a_small_machine_holds_the_limit_down() {
        let lookup = |key: &str| {
            (key == BUDGET_PROFILE_SETTING).then(|| SettingValue::Text("pc_min".into()))
        };
        let config = memory_config(&lookup, false, Some(8 * GB), &[]).unwrap();
        assert_eq!(
            config.platform_limit_bytes,
            6 * GB,
            "three quarters of 8 GB"
        );
        assert_eq!(config.pressure().platform_limit_bytes, 6 * GB);
        // The budgets are the profile's: a small game never comes near them.
        assert_eq!(config.profile, BudgetProfile::builtin("pc_min").unwrap());
        // Unknown memory keeps the profile's limit.
        let config = memory_config(&lookup, false, None, &[]).unwrap();
        assert_eq!(config.pressure().platform_limit_bytes, 12 * GB);
    }
}
