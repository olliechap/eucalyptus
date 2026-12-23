//! Module settings: what each engine module lets a person, a player or an agent configure.
//!
//! Every module declares its settings once, in `<module>.settings.ron` beside its spec in
//! `docs/game-engine/modules/<group>/`. The studio's Settings page, the engine MCP server's
//! `settings_*` tools and the engine crates all read those declarations, so a setting has one
//! name, one default, one range and one set of rules everywhere. The format and the rules for
//! adding a setting are in `docs/game-engine/settings.md`.
//!
//! This module parses declarations ([`ModuleSettings`]), checks a whole [`Catalogue`], resolves
//! saved [`Values`] against it (default, then the quality preset, then the saved value), and
//! evaluates the [`Rule`]s that keep modules consistent with each other. It reads no files;
//! `files`, behind the `project-files` feature, finds and reads them for tools (REFL-09).

#[cfg(feature = "project-files")]
pub mod files;

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The cvar export's `format` ([`Catalogue::cvar_export`]).
pub const CVAR_EXPORT_FORMAT: &str = "euc.reflect.cvar_export";
/// The cvar export's `version`: 1 is REFL-23's shape; a new key or a changed meaning bumps it.
pub const CVAR_EXPORT_VERSION: u32 = 1;

/// The setting that picks the quality preset. Its choices are the [`Tier`] names.
pub const PRESET_KEY: &str = "settings.preset";

/// A setting's value. RON and JSON write it bare: `true`, `60`, `0.5`, `"hwrt"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

impl SettingValue {
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            SettingValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            SettingValue::Int(value) => Some(*value as f64),
            SettingValue::Float(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            SettingValue::Text(value) => Some(value),
            _ => None,
        }
    }

    /// The value as JSON, for agents.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    /// A JSON value, if it is a bool, a number or a string.
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        match value {
            serde_json::Value::Bool(value) => Some(SettingValue::Bool(*value)),
            serde_json::Value::Number(number) => number
                .as_i64()
                .map(SettingValue::Int)
                .or_else(|| number.as_f64().map(SettingValue::Float)),
            serde_json::Value::String(text) => Some(SettingValue::Text(text.clone())),
            _ => None,
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            SettingValue::Bool(_) => "a toggle",
            SettingValue::Int(_) => "a whole number",
            SettingValue::Float(_) => "a number",
            SettingValue::Text(_) => "text",
        }
    }
}

impl fmt::Display for SettingValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingValue::Bool(value) => write!(f, "{}", if *value { "on" } else { "off" }),
            SettingValue::Int(value) => write!(f, "{value}"),
            SettingValue::Float(value) => write!(f, "{}", trim_float(*value)),
            SettingValue::Text(value) => write!(f, "{value}"),
        }
    }
}

/// `1.50` is `1.5`, `2.0` is `2`.
pub fn trim_float(value: f64) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

/// One option of a [`Kind::Choice`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    /// What is saved: `"hwrt"`.
    pub value: String,
    /// What a person reads: `"Hardware ray tracing"`.
    pub name: String,
    /// The roadmap phase this option arrives in, when later than the setting's own.
    #[serde(default)]
    pub phase: Option<u8>,
    /// True once the engine supports this option. Only an option with its own `phase` needs
    /// it: the others are live when the setting is.
    #[serde(default)]
    pub live: bool,
    /// False for an option the menu never offers: it is shown only while it is the value in
    /// force, and no menu, tool, game or project value can set it. Only the setting's
    /// `first_launch` writes it.
    #[serde(default = "offered", skip_serializing_if = "is_offered")]
    pub offered: bool,
}

fn offered() -> bool {
    true
}

fn is_offered(offered: &bool) -> bool {
    *offered
}

/// What kind of value a setting holds, and its range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    /// On or off.
    Toggle,
    /// A whole number in `min..=max`.
    Int { min: i64, max: i64 },
    /// A number in `min..=max`.
    Float { min: f64, max: f64 },
    /// One of a fixed list.
    Choice(Vec<Choice>),
    /// Free text, such as a URL or a path. Never a secret.
    Text,
}

impl Kind {
    /// Checks `value` against this kind and returns it in canonical form: a whole number given
    /// for a [`Kind::Float`] becomes a float, and a whole float given for a [`Kind::Int`] an int.
    pub fn accept(&self, value: &SettingValue) -> Result<SettingValue, String> {
        match (self, value) {
            (Kind::Toggle, SettingValue::Bool(_)) | (Kind::Text, SettingValue::Text(_)) => {
                Ok(value.clone())
            }
            (Kind::Int { min, max }, SettingValue::Int(_) | SettingValue::Float(_)) => {
                let number = value.as_f64().unwrap_or_default();
                if number.fract() != 0.0 {
                    return Err(format!("{} is not a whole number", trim_float(number)));
                }
                let number = number as i64;
                if number < *min || number > *max {
                    return Err(format!("{number} is outside {min} to {max}"));
                }
                Ok(SettingValue::Int(number))
            }
            (Kind::Float { min, max }, SettingValue::Int(_) | SettingValue::Float(_)) => {
                let number = value.as_f64().unwrap_or_default();
                if !number.is_finite() || number < *min || number > *max {
                    return Err(format!(
                        "{} is outside {} to {}",
                        trim_float(number),
                        trim_float(*min),
                        trim_float(*max)
                    ));
                }
                Ok(SettingValue::Float(number))
            }
            (Kind::Choice(choices), SettingValue::Text(text)) => {
                if choices.iter().any(|choice| &choice.value == text) {
                    Ok(value.clone())
                } else {
                    let names: Vec<&str> =
                        choices.iter().map(|choice| choice.value.as_str()).collect();
                    Err(format!("\"{text}\" is not one of {}", names.join(", ")))
                }
            }
            _ => Err(format!(
                "expected {}, found {}",
                self.expects(),
                value.type_name()
            )),
        }
    }

    fn expects(&self) -> &'static str {
        match self {
            Kind::Toggle => "a toggle (true or false)",
            Kind::Int { .. } => "a whole number",
            Kind::Float { .. } => "a number",
            Kind::Choice(_) => "one of the choices, as text",
            Kind::Text => "text",
        }
    }

    /// The option with this value, for a choice.
    pub fn choice(&self, value: &str) -> Option<&Choice> {
        match self {
            Kind::Choice(choices) => choices.iter().find(|choice| choice.value == value),
            _ => None,
        }
    }

    /// A short description for lists: `toggle`, `10 to 240`, `4 choices`, `text`.
    pub fn summary(&self) -> String {
        match self {
            Kind::Toggle => "toggle".into(),
            Kind::Int { min, max } => format!("{min} to {max}"),
            Kind::Float { min, max } => format!("{} to {}", trim_float(*min), trim_float(*max)),
            Kind::Choice(choices) => format!("{} choices", choices.len()),
            Kind::Text => "text".into(),
        }
    }
}

/// Where a setting's value is kept, and who changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Scope {
    /// Saved with one game, in `engine/games/<game>/config/<module>.ron`, and shared through git.
    Game,
    /// Saved for the whole project, in `config/<module>.ron` at the project root.
    Project,
    /// One person's studio preference, in `.eucalyptus/studio.json`. Never shared.
    Studio,
    /// Set in a running session (Play, or an agent's headless session) and never saved.
    Session,
}

impl Scope {
    pub const ALL: [Scope; 4] = [Scope::Game, Scope::Project, Scope::Studio, Scope::Session];

    pub fn label(self) -> &'static str {
        match self {
            Scope::Game => "Game",
            Scope::Project => "Project",
            Scope::Studio => "Studio",
            Scope::Session => "While playing",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Game => "game",
            Scope::Project => "project",
            Scope::Studio => "studio",
            Scope::Session => "session",
        }
    }
}

/// Which of a player's documents a game setting is saved in, when the player may change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlayerScope {
    /// The player's machine document: display and graphics. Never uploaded.
    Machine,
    /// The player's profile document: controls, audio, accessibility. May roam with the account.
    Profile,
}

impl PlayerScope {
    pub fn label(self) -> &'static str {
        match self {
            PlayerScope::Machine => "Player, this machine",
            PlayerScope::Profile => "Player profile",
        }
    }
}

/// What a setting costs, shown beside player rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Cost {
    Gpu,
    Cpu,
    Vram,
    Latency,
}

impl Cost {
    pub fn label(self) -> &'static str {
        match self {
            Cost::Gpu => "GPU",
            Cost::Cpu => "CPU",
            Cost::Vram => "VRAM",
            Cost::Latency => "Latency",
        }
    }
}

/// A quality preset. A setting that scales with quality gives a value for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Below Low: what a phone or tablet starts on (SET-20). A setting gives it a value of its
    /// own in [`Setting::phone`]; the rest take their Low value.
    Phone,
    Low,
    Medium,
    High,
    Ultra,
}

impl Tier {
    pub const ALL: [Tier; 5] = [
        Tier::Phone,
        Tier::Low,
        Tier::Medium,
        Tier::High,
        Tier::Ultra,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Phone => "phone",
            Tier::Low => "low",
            Tier::Medium => "medium",
            Tier::High => "high",
            Tier::Ultra => "ultra",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tier::Phone => "Phone",
            Tier::Low => "Low",
            Tier::Medium => "Medium",
            Tier::High => "High",
            Tier::Ultra => "Ultra",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tier| tier.as_str() == name)
    }
}

/// A setting's value at each quality preset from Low up. Phone's is [`Setting::phone`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tiers {
    pub low: SettingValue,
    pub medium: SettingValue,
    pub high: SettingValue,
    pub ultra: SettingValue,
}

impl Tiers {
    /// The value at `tier`, Low's at Phone. [`Setting::at_tier`] also knows [`Setting::phone`].
    pub fn get(&self, tier: Tier) -> &SettingValue {
        match tier {
            Tier::Phone | Tier::Low => &self.low,
            Tier::Medium => &self.medium,
            Tier::High => &self.high,
            Tier::Ultra => &self.ultra,
        }
    }
}

/// One setting, as a module declares it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// The cvar name, unique in the engine: `r.gi.method`.
    pub key: String,
    /// A few words: `Global illumination`.
    pub name: String,
    /// One or two plain sentences on what it changes.
    pub help: String,
    /// A heading inside the module, such as `Shadows`. Empty puts it under the module itself.
    #[serde(default)]
    pub section: String,
    pub kind: Kind,
    /// The value with nothing saved. For a setting with `tiers`, the value at the default preset.
    pub default: SettingValue,
    /// The value at each quality preset, for settings that scale with quality.
    #[serde(default)]
    pub tiers: Option<Tiers>,
    /// The value at the Phone preset, where Low's (or the default, without `tiers`) is still too
    /// much for a phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<SettingValue>,
    /// `ms`, `Hz`, `m`, `MB`, `%`.
    #[serde(default)]
    pub unit: Option<String>,
    pub scope: Scope,
    /// Set when players may change it in the game's menu. The game's value is then their default.
    #[serde(default)]
    pub player: Option<PlayerScope>,
    #[serde(default)]
    pub cost: Vec<Cost>,
    /// The change takes effect at the next start.
    #[serde(default)]
    pub restart: bool,
    /// The roadmap phase (1 to 7) the module spec brings this setting in.
    pub phase: u8,
    /// True once the engine reads this setting. Until then the studio shows it greyed out and the
    /// `settings_set` tool refuses it. The settings check finds the key in the crate's source.
    #[serde(default)]
    pub live: bool,
    /// The heading in the module spec this setting comes from.
    pub spec: String,
    /// A value written into the player's profile when the game starts with neither settings
    /// file present (a true first launch, never after a file was set aside). It is written
    /// without a roaming stamp, so a profile from another device replaces it. Reset, a lost file
    /// and a missing row all give `default`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_launch: Option<SettingValue>,
}

/// The localisation id of a setting's name in a player menu: `setting.<key>.name` (REFL-06).
/// The menu and the build's key check both build ids here, so they cannot drift apart.
pub fn setting_name_id(key: &str) -> String {
    format!("setting.{key}.name")
}

/// The localisation id of a setting's help text: `setting.<key>.help`.
pub fn setting_help_id(key: &str) -> String {
    format!("setting.{key}.help")
}

/// The localisation id of one choice option's name: `setting.<key>.<value>`.
pub fn setting_option_id(key: &str, value: &str) -> String {
    format!("setting.{key}.{value}")
}

impl Setting {
    /// The localisation ids of this setting's menu row: name, help and each choice option, in
    /// that order. Only a setting with a player row has a row.
    pub fn loc_ids(&self) -> Vec<String> {
        let mut ids = vec![setting_name_id(&self.key), setting_help_id(&self.key)];
        if let Kind::Choice(options) = &self.kind {
            ids.extend(
                options
                    .iter()
                    .map(|o| setting_option_id(&self.key, &o.value)),
            );
        }
        ids
    }
}

impl Setting {
    /// The value at `tier`, or the default when the setting does not scale with quality.
    pub fn at_tier(&self, tier: Tier) -> &SettingValue {
        self.preset_value(tier).unwrap_or(&self.default)
    }

    /// The value the preset `tier` gives, or `None` when it leaves the default.
    pub fn preset_value(&self, tier: Tier) -> Option<&SettingValue> {
        let phone = self.phone.as_ref().filter(|_| tier == Tier::Phone);
        phone.or_else(|| self.tiers.as_ref().map(|tiers| tiers.get(tier)))
    }

    /// Whether any preset gives this setting a value.
    pub fn follows_preset(&self) -> bool {
        self.tiers.is_some() || self.phone.is_some()
    }

    /// The value as a person reads it: a choice's name, `on`, `16 ms`.
    pub fn display(&self, value: &SettingValue) -> String {
        if let SettingValue::Text(text) = value {
            if let Some(choice) = self.kind.choice(text) {
                return choice.name.clone();
            }
            if text.is_empty() {
                return "not set".into();
            }
        }
        match &self.unit {
            Some(unit) if !matches!(value, SettingValue::Bool(_) | SettingValue::Text(_)) => {
                if unit == "%" {
                    format!("{value}%")
                } else {
                    format!("{value} {unit}")
                }
            }
            _ => value.to_string(),
        }
    }

    /// True when the engine supports `option`: the setting is live, and so is the option when
    /// it arrives later than the setting.
    pub fn option_live(&self, option: &Choice) -> bool {
        self.live && (option.phase.is_none() || option.live)
    }

    /// Whether `value` may be set by a person, a player, a tool or a game file: anything the
    /// kind accepts except an option that is not offered (`offered: false`), which only
    /// `first_launch` writes.
    pub fn settable(&self, value: &SettingValue) -> Result<(), String> {
        if let Some(option) = value.as_str().and_then(|v| self.kind.choice(v))
            && !option.offered
        {
            return Err(format!(
                "\"{}\" is never offered: only a first launch writes it",
                option.value
            ));
        }
        Ok(())
    }

    /// The phase that brings `value`: an option's own phase, or the setting's.
    pub fn phase_of(&self, value: &SettingValue) -> u8 {
        value
            .as_str()
            .and_then(|value| self.kind.choice(value))
            .and_then(|option| option.phase)
            .unwrap_or(self.phase)
    }
}

/// A condition on the settings, used by [`Rule`]s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Cond {
    /// The toggle is on.
    On(String),
    /// The toggle is off.
    Off(String),
    /// The setting has this value.
    Is(String, SettingValue),
    /// The setting has one of these values.
    In(String, Vec<SettingValue>),
    /// The number is at least this.
    AtLeast(String, f64),
    /// The number is at most this.
    AtMost(String, f64),
    /// The first number is at most the second: `NoMoreThan("net.mtu_floor", "net.mtu_max")`.
    NoMoreThan(String, String),
    /// Both settings have the same value.
    SameAs(String, String),
    Not(Box<Cond>),
    All(Vec<Cond>),
    Any(Vec<Cond>),
}

impl Cond {
    /// The condition that always holds: `All([])`. A rule without `when` has it.
    pub fn always() -> Self {
        Cond::All(Vec::new())
    }

    /// The setting keys this condition reads.
    pub fn keys(&self) -> Vec<&str> {
        match self {
            Cond::On(key)
            | Cond::Off(key)
            | Cond::Is(key, _)
            | Cond::In(key, _)
            | Cond::AtLeast(key, _)
            | Cond::AtMost(key, _) => vec![key.as_str()],
            Cond::NoMoreThan(a, b) | Cond::SameAs(a, b) => vec![a.as_str(), b.as_str()],
            Cond::Not(cond) => cond.keys(),
            Cond::All(conds) | Cond::Any(conds) => conds.iter().flat_map(Cond::keys).collect(),
        }
    }

    /// True when the condition holds. A missing key never holds.
    pub fn holds(&self, value: &dyn Fn(&str) -> Option<SettingValue>) -> bool {
        let number = |key: &str| value(key).and_then(|v| v.as_f64());
        match self {
            Cond::On(key) => value(key) == Some(SettingValue::Bool(true)),
            Cond::Off(key) => value(key) == Some(SettingValue::Bool(false)),
            Cond::Is(key, expected) => value(key).is_some_and(|v| same(&v, expected)),
            Cond::In(key, options) => {
                value(key).is_some_and(|v| options.iter().any(|option| same(&v, option)))
            }
            Cond::AtLeast(key, min) => number(key).is_some_and(|v| v >= *min),
            Cond::AtMost(key, max) => number(key).is_some_and(|v| v <= *max),
            Cond::NoMoreThan(a, b) => match (number(a), number(b)) {
                (Some(a), Some(b)) => a <= b,
                _ => false,
            },
            Cond::SameAs(a, b) => match (value(a), value(b)) {
                (Some(a), Some(b)) => same(&a, &b),
                _ => false,
            },
            Cond::Not(cond) => !cond.holds(value),
            Cond::All(conds) => conds.iter().all(|cond| cond.holds(value)),
            Cond::Any(conds) => conds.iter().any(|cond| cond.holds(value)),
        }
    }

    /// The single change that makes this condition hold, when there is an obvious one.
    pub fn fix(&self) -> Option<(&str, SettingValue)> {
        match self {
            Cond::On(key) => Some((key, SettingValue::Bool(true))),
            Cond::Off(key) => Some((key, SettingValue::Bool(false))),
            Cond::Is(key, value) => Some((key, value.clone())),
            Cond::Not(inner) => match inner.as_ref() {
                Cond::On(key) => Some((key, SettingValue::Bool(false))),
                Cond::Off(key) => Some((key, SettingValue::Bool(true))),
                _ => None,
            },
            _ => None,
        }
    }

    /// Plain words, naming settings through `name`: `Ray tracing is on`.
    pub fn describe(&self, catalogue: &Catalogue) -> String {
        let name = |key: &str| {
            catalogue
                .setting(key)
                .map(|setting| setting.name.clone())
                .unwrap_or_else(|| key.to_string())
        };
        let shown = |key: &str, value: &SettingValue| {
            catalogue
                .setting(key)
                .map(|setting| setting.display(value))
                .unwrap_or_else(|| value.to_string())
        };
        match self {
            Cond::On(key) => format!("{} is on", name(key)),
            Cond::Off(key) => format!("{} is off", name(key)),
            Cond::Is(key, value) => format!("{} is {}", name(key), shown(key, value)),
            Cond::In(key, values) => {
                let shown: Vec<String> = values.iter().map(|value| shown(key, value)).collect();
                format!("{} is {}", name(key), shown.join(" or "))
            }
            Cond::AtLeast(key, min) => format!("{} is at least {}", name(key), trim_float(*min)),
            Cond::AtMost(key, max) => format!("{} is at most {}", name(key), trim_float(*max)),
            Cond::NoMoreThan(a, b) => format!("{} is at most {}", name(a), name(b)),
            Cond::SameAs(a, b) => format!("{} is the same as {}", name(a), name(b)),
            Cond::All(conds) if conds.is_empty() => "always".into(),
            Cond::Not(cond) => match cond.as_ref() {
                Cond::On(key) => format!("{} is off", name(key)),
                Cond::Off(key) => format!("{} is on", name(key)),
                Cond::Is(key, value) => format!("{} is not {}", name(key), shown(key, value)),
                Cond::In(key, values) => {
                    let shown: Vec<String> = values.iter().map(|value| shown(key, value)).collect();
                    format!("{} is not {}", name(key), shown.join(" or "))
                }
                Cond::AtLeast(key, min) => {
                    format!("{} is below {}", name(key), trim_float(*min))
                }
                Cond::AtMost(key, max) => {
                    format!("{} is above {}", name(key), trim_float(*max))
                }
                Cond::NoMoreThan(a, b) => format!("{} is above {}", name(a), name(b)),
                Cond::SameAs(a, b) => format!("{} differs from {}", name(a), name(b)),
                other => format!("not ({})", other.describe(catalogue)),
            },
            Cond::All(conds) => conds
                .iter()
                .map(|cond| cond.describe(catalogue))
                .collect::<Vec<_>>()
                .join(" and "),
            Cond::Any(conds) => conds
                .iter()
                .map(|cond| cond.describe(catalogue))
                .collect::<Vec<_>>()
                .join(" or "),
        }
    }
}

/// Numbers compare by value, so `60` matches `60.0`.
fn same(a: &SettingValue, b: &SettingValue) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// How settings depend on each other: whenever `when` holds, `then` must hold too.
///
/// A dependency is `when: Is("r.gi.method", "hwrt"), then: On("r.ray_tracing")`. A conflict is
/// `when: On("a"), then: Off("b")`. A rule with no `when` always applies, such as
/// `then: NoMoreThan("a.min", "a.max")`. Rules may name settings of any module.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default = "Cond::always")]
    pub when: Cond,
    pub then: Cond,
    /// One sentence a person reads when the rule is broken.
    pub why: String,
}

/// One module's settings file: `docs/game-engine/modules/<group>/<module>.settings.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleSettings {
    /// The spec's file stem: `lighting-gi`.
    pub module: String,
    /// The key prefixes this module owns: `["r.gi.", "r.shadow."]`. A key belongs to the module
    /// with the longest prefix that matches it.
    pub prefixes: Vec<String>,
    #[serde(default)]
    pub settings: Vec<Setting>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// The spec's folder: `rendering`. Set by whoever reads the file.
    #[serde(skip)]
    pub group: String,
}

/// RON as the settings files write it: `unit: "ms"` for an `Option`, no `Some(...)`.
fn ron_options() -> ron::Options {
    ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
}

impl ModuleSettings {
    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron_options().from_str(text).map_err(|err| format!("{err}"))
    }
}

/// Something wrong with a declaration or with saved values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub module: String,
    pub key: Option<String>,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.key {
            Some(key) => write!(f, "{}: {key}: {}", self.module, self.message),
            None => write!(f, "{}: {}", self.module, self.message),
        }
    }
}

/// Every module's settings, indexed by key.
#[derive(Clone, Debug, Default)]
pub struct Catalogue {
    modules: Vec<ModuleSettings>,
    index: BTreeMap<String, (usize, usize)>,
}

impl Catalogue {
    /// Builds the index. Use [`Catalogue::problems`] to find duplicate keys and other mistakes.
    pub fn new(modules: Vec<ModuleSettings>) -> Self {
        let mut index = BTreeMap::new();
        for (m, module) in modules.iter().enumerate() {
            for (s, setting) in module.settings.iter().enumerate() {
                index.entry(setting.key.clone()).or_insert((m, s));
            }
        }
        Self { modules, index }
    }

    pub fn modules(&self) -> &[ModuleSettings] {
        &self.modules
    }

    pub fn module(&self, name: &str) -> Option<&ModuleSettings> {
        self.modules.iter().find(|module| module.module == name)
    }

    pub fn setting(&self, key: &str) -> Option<&Setting> {
        let (m, s) = self.index.get(key)?;
        Some(&self.modules[*m].settings[*s])
    }

    /// The module that declares `key`.
    pub fn owner(&self, key: &str) -> Option<&ModuleSettings> {
        self.index.get(key).map(|(m, _)| &self.modules[*m])
    }

    /// The cvar export (REFL-23): every declared setting, whose key is its cvar name, as
    /// canonical JSON in key order, ending in a newline. `xtask codegen` writes it through
    /// `euc-cvar-export` for agents and the module catalogue.
    ///
    /// ```text
    /// { "format": "euc.reflect.cvar_export", "version": 1,
    ///   "cvars": [ { "name", "type", "default", "range", "choices", "unit", "doc",
    ///                "module", "group", "scope", "restart", "live" } ] }   // name order
    /// ```
    ///
    /// `type` is `bool`, `int`, `float`, `choice` or `text`; `range` is `[min, max]` for a
    /// number and `null` otherwise; `choices` the saved values of a choice, in declared order.
    pub fn cvar_export(&self) -> String {
        let mut cvars: Vec<(&ModuleSettings, &Setting)> = self.settings().collect();
        cvars.sort_by(|a, b| a.1.key.cmp(&b.1.key));
        let cvars: Vec<serde_json::Value> = cvars
            .into_iter()
            .map(|(module, setting)| {
                let (kind, range, choices) = match &setting.kind {
                    Kind::Toggle => ("bool", serde_json::Value::Null, Vec::new()),
                    Kind::Int { min, max } => ("int", serde_json::json!([min, max]), Vec::new()),
                    Kind::Float { min, max } => {
                        ("float", serde_json::json!([min, max]), Vec::new())
                    }
                    Kind::Choice(options) => (
                        "choice",
                        serde_json::Value::Null,
                        options.iter().map(|o| o.value.clone()).collect(),
                    ),
                    Kind::Text => ("text", serde_json::Value::Null, Vec::new()),
                };
                serde_json::json!({
                    "name": setting.key,
                    "type": kind,
                    "default": setting.default.to_json(),
                    "range": range,
                    "choices": choices,
                    "unit": setting.unit,
                    "doc": setting.help,
                    "module": module.module,
                    "group": module.group,
                    "scope": setting.scope.as_str(),
                    "restart": setting.restart,
                    "live": setting.live,
                })
            })
            .collect();
        let document = serde_json::json!({
            "format": CVAR_EXPORT_FORMAT,
            "version": CVAR_EXPORT_VERSION,
            "cvars": cvars,
        });
        let mut out = String::new();
        crate::schema::write_canonical(&document, 0, &mut out);
        out.push('\n');
        out
    }

    /// Every setting with the module that declares it.
    pub fn settings(&self) -> impl Iterator<Item = (&ModuleSettings, &Setting)> {
        self.modules
            .iter()
            .flat_map(|module| module.settings.iter().map(move |setting| (module, setting)))
    }

    /// Every rule with the module that declares it.
    pub fn rules(&self) -> impl Iterator<Item = (&ModuleSettings, &Rule)> {
        self.modules
            .iter()
            .flat_map(|module| module.rules.iter().map(move |rule| (module, rule)))
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// The preset with nothing saved: the default of [`PRESET_KEY`].
    pub fn default_tier(&self) -> Option<Tier> {
        self.setting(PRESET_KEY)
            .and_then(|setting| setting.default.as_str().and_then(Tier::parse))
    }

    /// The module whose longest prefix matches `key`.
    pub fn prefix_owner(&self, key: &str) -> Option<&str> {
        self.modules
            .iter()
            .flat_map(|module| {
                module
                    .prefixes
                    .iter()
                    .filter(|prefix| key.starts_with(prefix.as_str()))
                    .map(move |prefix| (prefix.len(), module.module.as_str()))
            })
            .max_by_key(|(len, _)| *len)
            .map(|(_, module)| module)
    }

    /// Mistakes in the declarations themselves. An empty list means the catalogue is sound.
    pub fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
        let mut prefixes: BTreeMap<&str, &str> = BTreeMap::new();
        let default_tier = self.default_tier();
        for module in &self.modules {
            let mut report = |key: Option<&str>, message: String| {
                problems.push(Problem {
                    module: module.module.clone(),
                    key: key.map(str::to_string),
                    message,
                })
            };
            if module.prefixes.is_empty() {
                report(None, "declares no key prefixes".into());
            }
            for prefix in &module.prefixes {
                if !prefix.ends_with('.') || !valid_words(&prefix[..prefix.len() - 1]) {
                    report(
                        None,
                        format!("prefix \"{prefix}\" must look like \"r.gi.\""),
                    );
                }
                if let Some(other) = prefixes.insert(prefix.as_str(), module.module.as_str()) {
                    report(
                        None,
                        format!("prefix \"{prefix}\" is also claimed by {other}"),
                    );
                }
            }
            for setting in &module.settings {
                let key = Some(setting.key.as_str());
                if !valid_key(&setting.key) {
                    report(key, "keys are lower-case words joined by dots".into());
                }
                if let Some(other) = seen.insert(setting.key.as_str(), module.module.as_str()) {
                    report(key, format!("also declared by {other}"));
                }
                if setting.name.trim().is_empty() || setting.help.trim().is_empty() {
                    report(key, "needs a name and help".into());
                }
                if setting.spec.trim().is_empty() {
                    report(key, "needs the spec heading it comes from".into());
                }
                if !(1..=7).contains(&setting.phase) {
                    report(key, format!("phase {} is not 1 to 7", setting.phase));
                }
                if setting.player.is_some() && setting.scope != Scope::Game {
                    report(key, "only game settings can be player settings".into());
                }
                match &setting.kind {
                    Kind::Int { min, max } if min > max => {
                        report(key, "min is above max".into());
                    }
                    Kind::Float { min, max } if min > max || !min.is_finite() => {
                        report(key, "min is above max".into());
                    }
                    Kind::Choice(choices) => {
                        if choices.iter().filter(|choice| choice.offered).count() < 2 {
                            report(key, "a choice needs at least two offered options".into());
                        }
                        for (i, choice) in choices.iter().enumerate() {
                            if choices[..i].iter().any(|other| other.value == choice.value) {
                                report(key, format!("option \"{}\" is listed twice", choice.value));
                            }
                            if choice.phase.is_some_and(|phase| {
                                phase < setting.phase || !(1..=7).contains(&phase)
                            }) {
                                report(
                                    key,
                                    format!(
                                        "option \"{}\" needs a phase after the setting's",
                                        choice.value
                                    ),
                                );
                            }
                            if !choice.offered
                                && same(&setting.default, &SettingValue::Text(choice.value.clone()))
                            {
                                report(
                                    key,
                                    format!(
                                        "option \"{}\" is not offered, so it cannot be the default",
                                        choice.value
                                    ),
                                );
                            }
                            if choice.live && (!setting.live || choice.phase.is_none()) {
                                report(
                                    key,
                                    format!(
                                        "option \"{}\" can be live only with its own phase, once the setting is",
                                        choice.value
                                    ),
                                );
                            }
                        }
                    }
                    _ => {}
                }
                if let Err(err) = setting.kind.accept(&setting.default) {
                    report(key, format!("default: {err}"));
                }
                if let Some(value) = &setting.first_launch {
                    if setting.player != Some(PlayerScope::Profile) {
                        report(
                            key,
                            "only a player profile setting can have first_launch".into(),
                        );
                    }
                    match &setting.kind {
                        Kind::Choice(_) => {
                            if let Err(err) = setting.kind.accept(value) {
                                report(key, format!("first_launch must name an option: {err}"));
                            }
                        }
                        _ => report(key, "only a choice can have first_launch".into()),
                    }
                    if same(value, &setting.default) {
                        report(
                            key,
                            "first_launch is the default, so it does nothing".into(),
                        );
                    }
                }
                if let Some(tiers) = &setting.tiers {
                    for tier in Tier::ALL.into_iter().filter(|t| *t != Tier::Phone) {
                        if let Err(err) = setting.kind.accept(tiers.get(tier)) {
                            report(key, format!("{} tier: {err}", tier.as_str()));
                        }
                    }
                    if let Some(tier) = default_tier
                        && !same(tiers.get(tier), &setting.default)
                    {
                        report(
                            key,
                            format!(
                                "default must equal the {} tier, the default preset",
                                tier.as_str()
                            ),
                        );
                    }
                }
                if let Some(phone) = &setting.phone {
                    let without = setting.tiers.as_ref().map_or(&setting.default, |t| &t.low);
                    if let Err(err) = setting.kind.accept(phone) {
                        report(key, format!("phone: {err}"));
                    } else if setting.player.is_none() && same(phone, without) {
                        // A player row's is worth giving: a game that hides the row leaves its
                        // owner on a default of its own, which may differ.
                        report(
                            key,
                            "phone is the value it would have anyway, so it does nothing".into(),
                        );
                    }
                }
                if let Some(unit) = &setting.unit
                    && unit.trim().is_empty()
                {
                    report(key, "unit is empty".into());
                }
            }
        }
        for (module, setting) in self.settings() {
            match self.prefix_owner(&setting.key) {
                Some(owner) if owner == module.module => {}
                Some(owner) => problems.push(Problem {
                    module: module.module.clone(),
                    key: Some(setting.key.clone()),
                    message: format!("the key's prefix belongs to {owner}"),
                }),
                None => problems.push(Problem {
                    module: module.module.clone(),
                    key: Some(setting.key.clone()),
                    message: "matches none of the module's prefixes".into(),
                }),
            }
        }
        if let Some(preset) = self.setting(PRESET_KEY) {
            let names: Vec<&str> = match &preset.kind {
                Kind::Choice(choices) => choices.iter().map(|c| c.value.as_str()).collect(),
                _ => Vec::new(),
            };
            if names != Tier::ALL.map(Tier::as_str) {
                problems.push(Problem {
                    module: self
                        .owner(PRESET_KEY)
                        .map(|m| m.module.clone())
                        .unwrap_or_default(),
                    key: Some(PRESET_KEY.into()),
                    message: "the preset's choices must be phone, low, medium, high and ultra"
                        .into(),
                });
            }
        }
        for (module, rule) in self.rules() {
            for cond in [&rule.when, &rule.then] {
                for problem in self.cond_problems(cond) {
                    problems.push(Problem {
                        module: module.module.clone(),
                        key: None,
                        message: format!("rule \"{}\": {problem}", rule.why),
                    });
                }
            }
            if rule.why.trim().is_empty() {
                problems.push(Problem {
                    module: module.module.clone(),
                    key: None,
                    message: "a rule needs a why".into(),
                });
            }
        }
        problems
    }

    fn cond_problems(&self, cond: &Cond) -> Vec<String> {
        let mut problems = Vec::new();
        let mut check =
            |key: &str, test: &dyn Fn(&Setting) -> Result<(), String>| match self.setting(key) {
                None => problems.push(format!("no setting named {key}")),
                Some(setting) => {
                    if let Err(err) = test(setting) {
                        problems.push(format!("{key}: {err}"));
                    }
                }
            };
        match cond {
            Cond::On(key) | Cond::Off(key) => check(key, &|s| match s.kind {
                Kind::Toggle => Ok(()),
                _ => Err("On and Off need a toggle".into()),
            }),
            Cond::Is(key, value) => check(key, &|s| s.kind.accept(value).map(|_| ())),
            Cond::In(key, values) => check(key, &|s| {
                values
                    .iter()
                    .try_for_each(|value| s.kind.accept(value).map(|_| ()))
            }),
            Cond::AtLeast(key, _) | Cond::AtMost(key, _) => check(key, &|s| match s.kind {
                Kind::Int { .. } | Kind::Float { .. } => Ok(()),
                _ => Err("AtLeast and AtMost need a number".into()),
            }),
            Cond::NoMoreThan(a, b) => {
                for key in [a, b] {
                    check(key, &|s| match s.kind {
                        Kind::Int { .. } | Kind::Float { .. } => Ok(()),
                        _ => Err("NoMoreThan needs two numbers".into()),
                    });
                }
            }
            Cond::SameAs(a, b) => match (self.setting(a), self.setting(b)) {
                (Some(first), Some(second)) => {
                    let numbers =
                        |kind: &Kind| matches!(kind, Kind::Int { .. } | Kind::Float { .. });
                    let alike = numbers(&first.kind) && numbers(&second.kind)
                        || first.kind.accept(&second.default).is_ok()
                            && second.kind.accept(&first.default).is_ok();
                    if !alike {
                        problems.push(format!("{a} and {b} hold different kinds of value"));
                    }
                }
                (first, _) => {
                    let missing = if first.is_none() { a } else { b };
                    problems.push(format!("no setting named {missing}"));
                }
            },
            Cond::Not(inner) => problems.extend(self.cond_problems(inner)),
            Cond::All(conds) | Cond::Any(conds) => {
                for inner in conds {
                    problems.extend(self.cond_problems(inner));
                }
            }
        }
        problems
    }

    /// Mistakes in saved values for `scope`: unknown keys, keys of another scope, values the
    /// setting does not accept, and settings the engine does not read yet.
    pub fn value_problems(&self, values: &Values, scope: Scope) -> Vec<Problem> {
        let mut problems = Vec::new();
        for (key, value) in values.iter() {
            let module = self
                .owner(key)
                .map(|module| module.module.clone())
                .unwrap_or_default();
            let mut report = |message: String| {
                problems.push(Problem {
                    module: module.clone(),
                    key: Some(key.clone()),
                    message,
                })
            };
            let Some(setting) = self.setting(key) else {
                report("no module declares this setting".into());
                continue;
            };
            if setting.scope != scope {
                report(format!(
                    "is a {} setting, not a {} one",
                    setting.scope.as_str(),
                    scope.as_str()
                ));
            }
            if let Err(err) = setting.kind.accept(value) {
                report(err);
            } else if let Err(err) = setting.settable(value) {
                report(err);
            }
            if !setting.live {
                report("is not built yet, so the engine ignores it".into());
            } else if let Some(choice) = value.as_str().and_then(|v| setting.kind.choice(v))
                && !setting.option_live(choice)
            {
                report(format!(
                    "{} is not built yet, so the engine ignores it",
                    choice.name
                ));
            }
        }
        problems
    }

    /// Effective values: each setting's default, then its value at the preset, then what is
    /// saved. `preset` overrides the saved preset, which is how the studio previews one.
    pub fn resolve(&self, saved: &Values, preset: Option<Tier>) -> Resolved {
        let tier = preset.or_else(|| {
            saved
                .get(PRESET_KEY)
                .and_then(SettingValue::as_str)
                .and_then(Tier::parse)
                .or_else(|| self.default_tier())
        });
        let mut values = BTreeMap::new();
        for (_, setting) in self.settings() {
            let preset = tier.and_then(|tier| Some((setting.preset_value(tier)?, tier)));
            let (value, source) = match (saved.get(&setting.key), preset) {
                (Some(value), _) => match setting.kind.accept(value) {
                    Ok(value) => (value, Source::Saved),
                    Err(_) => (setting.default.clone(), Source::Default),
                },
                (None, Some((value, tier))) => (value.clone(), Source::Preset(tier)),
                (None, None) => (setting.default.clone(), Source::Default),
            };
            values.insert(setting.key.clone(), (value, source));
        }
        if let (Some(tier), Some(slot)) = (preset, values.get_mut(PRESET_KEY)) {
            *slot = (
                SettingValue::Text(tier.as_str().into()),
                Source::Preset(tier),
            );
        }
        Resolved { tier, values }
    }

    /// The rules `resolved` breaks.
    pub fn violations(&self, resolved: &Resolved) -> Vec<Violation> {
        let value = |key: &str| resolved.get(key).cloned();
        self.rules()
            .filter(|(_, rule)| rule.when.holds(&value) && !rule.then.holds(&value))
            .map(|(module, rule)| Violation {
                module: module.module.clone(),
                rule: rule.clone(),
                when: rule.when.describe(self),
                then: rule.then.describe(self),
            })
            .collect()
    }

    /// The rules that name `key`, on either side.
    pub fn rules_for(&self, key: &str) -> Vec<(&ModuleSettings, &Rule)> {
        self.rules()
            .filter(|(_, rule)| rule.when.keys().contains(&key) || rule.then.keys().contains(&key))
            .collect()
    }
}

/// `r.gi.method`: two or more lower-case words of letters, digits and `_`, joined by dots.
fn valid_key(key: &str) -> bool {
    key.split('.').count() >= 2 && valid_words(key)
}

fn valid_words(text: &str) -> bool {
    text.split('.').all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    })
}

/// Where an effective value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    Preset(Tier),
    Saved,
    /// The session's own value ([`SessionValues`]), layered over everything else.
    Session,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Default => "default",
            Source::Preset(_) => "preset",
            Source::Saved => "saved",
            Source::Session => "session",
        }
    }
}

/// Every setting's effective value.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    /// The preset in effect, if the catalogue has one.
    pub tier: Option<Tier>,
    values: BTreeMap<String, (SettingValue, Source)>,
}

impl Resolved {
    pub fn get(&self, key: &str) -> Option<&SettingValue> {
        self.values.get(key).map(|(value, _)| value)
    }

    pub fn source(&self, key: &str) -> Option<Source> {
        self.values.get(key).map(|(_, source)| *source)
    }
}

/// A running session's values for `Session` settings: what Play, `session_open`, a test or a
/// server's launch arguments open it with, and changes while it runs. They are layered last over
/// the game's resolved values ([`Self::apply`]) and never saved: nothing here writes a file.
///
/// Every value is checked against the catalogue: the key exists, it is a `Session` setting, the
/// engine reads it (`live`), and the value fits its kind. A setting with `restart` is fixed once
/// the session opens ([`Self::open`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionValues {
    values: Values,
    open: bool,
}

impl SessionValues {
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks every value of `values`, as [`Self::set`] does, before the session opens. On a
    /// refusal nothing is kept and every problem is returned.
    pub fn from_values(catalogue: &Catalogue, values: &Values) -> Result<Self, Vec<Problem>> {
        let mut session = Self::new();
        let problems: Vec<Problem> = values
            .iter()
            .filter_map(|(key, value)| {
                session
                    .set(catalogue, key, value.clone())
                    .err()
                    .map(|message| Problem {
                        module: catalogue
                            .owner(key)
                            .map(|m| m.module.clone())
                            .unwrap_or_default(),
                        key: Some(key.clone()),
                        message,
                    })
            })
            .collect();
        if problems.is_empty() {
            Ok(session)
        } else {
            Err(problems)
        }
    }

    /// Sets `key` for this session, after the catalogue checks. Once the session is open a
    /// setting with `restart` refuses a change.
    pub fn set(
        &mut self,
        catalogue: &Catalogue,
        key: &str,
        value: SettingValue,
    ) -> Result<(), String> {
        let Some(setting) = catalogue.setting(key) else {
            return Err("no module declares this setting".into());
        };
        if setting.scope != Scope::Session {
            return Err(format!(
                "is a {} setting, not a session one",
                setting.scope.as_str()
            ));
        }
        if !setting.live {
            return Err("is not built yet, so the engine ignores it".into());
        }
        let value = setting.kind.accept(&value)?;
        setting.settable(&value)?;
        if self.open && setting.restart && self.get(key) != Some(&value) {
            return Err("is fixed when the session opens".into());
        }
        self.values.set(key, value);
        Ok(())
    }

    /// Marks the session open: from now on a `restart` setting keeps its value.
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn get(&self, key: &str) -> Option<&SettingValue> {
        self.values.get(key)
    }

    pub fn values(&self) -> &Values {
        &self.values
    }

    /// Layers the session's values over `resolved`, as [`Source::Session`].
    pub fn apply(&self, resolved: &mut Resolved) {
        for (key, value) in self.values.iter() {
            resolved
                .values
                .insert(key.clone(), (value.clone(), Source::Session));
        }
    }
}

/// A broken [`Rule`], in words.
#[derive(Clone, Debug, PartialEq)]
pub struct Violation {
    pub module: String,
    pub rule: Rule,
    /// `Global illumination is Hardware ray tracing`.
    pub when: String,
    /// `Ray tracing is on`.
    pub then: String,
}

/// Saved values that differ from the defaults, keyed by setting.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Values(BTreeMap<String, SettingValue>);

impl Values {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron_options().from_str(text).map_err(|err| format!("{err}"))
    }

    /// One `"key": value,` line per setting, sorted, after `header` as `//` comment lines.
    pub fn to_ron(&self, header: &str) -> String {
        let mut out = String::new();
        for line in header.lines() {
            out.push_str("// ");
            out.push_str(line);
            out.push('\n');
        }
        out.push_str("{\n");
        for (key, value) in &self.0 {
            let value = match value {
                SettingValue::Float(number) if number.fract() == 0.0 && number.is_finite() => {
                    format!("{number:.1}")
                }
                other => ron::to_string(other).unwrap_or_default(),
            };
            out.push_str(&format!("    \"{key}\": {value},\n"));
        }
        out.push_str("}\n");
        out
    }

    pub fn get(&self, key: &str) -> Option<&SettingValue> {
        self.0.get(key)
    }

    pub fn set(&mut self, key: impl Into<String>, value: SettingValue) {
        self.0.insert(key.into(), value);
    }

    pub fn remove(&mut self, key: &str) -> Option<SettingValue> {
        self.0.remove(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &SettingValue)> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds every value of `other`, replacing any already here.
    pub fn extend(&mut self, other: Values) {
        self.0.extend(other.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RHI: &str = r#"
// A comment, as the files have.
(
    module: "rhi",
    prefixes: ["rhi."],
    settings: [
        (
            key: "rhi.ray_tracing",
            name: "Ray tracing",
            help: "Build ray tracing pipelines.",
            kind: Toggle,
            default: true,
            tiers: (low: false, medium: false, high: true, ultra: true),
            scope: Game,
            player: Machine,
            cost: [Gpu, Vram],
            restart: true,
            phase: 5,
            spec: "What to build",
        ),
        (
            key: "rhi.frames_in_flight",
            name: "Frames in flight",
            help: "How far the CPU runs ahead.",
            kind: Int(min: 1, max: 3),
            default: 2,
            unit: "frames",
            scope: Game,
            phase: 1,
            live: true,
            spec: "What to build",
        ),
    ],
)
"#;

    const LIGHT: &str = r#"
(
    module: "lighting-gi",
    prefixes: ["r.gi."],
    settings: [
        (
            key: "r.gi.method",
            name: "Global illumination",
            help: "How bounced light is found.",
            section: "Global illumination",
            kind: Choice([
                (value: "baked", name: "Baked probes"),
                (value: "sdf", name: "Software ray tracing", phase: 4),
                (value: "hwrt", name: "Hardware ray tracing", phase: 5),
            ]),
            default: "hwrt",
            tiers: (low: "baked", medium: "sdf", high: "hwrt", ultra: "hwrt"),
            scope: Game,
            phase: 2,
            spec: "What to build",
        ),
        (
            key: "r.gi.probe_spacing",
            name: "Probe spacing",
            help: "Distance between probes.",
            kind: Float(min: 0.5, max: 8),
            default: 2,
            unit: "m",
            scope: Game,
            phase: 2,
            spec: "What to build",
        ),
    ],
    rules: [
        (
            when: Is("r.gi.method", "hwrt"),
            then: On("rhi.ray_tracing"),
            why: "Hardware ray-traced GI needs ray tracing.",
        ),
    ],
)
"#;

    const SETTINGS: &str = r#"
(
    module: "player-settings",
    prefixes: ["settings."],
    settings: [
        (
            key: "settings.preset",
            name: "Quality preset",
            help: "Sets every setting that scales with quality.",
            kind: Choice([
                (value: "phone", name: "Phone"),
                (value: "low", name: "Low"),
                (value: "medium", name: "Medium"),
                (value: "high", name: "High"),
                (value: "ultra", name: "Ultra"),
            ]),
            default: "high",
            scope: Game,
            player: Machine,
            phase: 2,
            spec: "Practice",
        ),
    ],
)
"#;

    const NET: &str = r#"
(
    module: "transport",
    prefixes: ["net."],
    settings: [
        (
            key: "net.dev_tokens",
            name: "Dev tokens",
            help: "Accepts dev connect tokens for the session.",
            kind: Toggle,
            default: false,
            scope: Session,
            restart: true,
            phase: 3,
            live: true,
            spec: "What to build",
        ),
        (
            key: "net.lag_ms",
            name: "Added lag",
            help: "Delays every packet.",
            kind: Int(min: 0, max: 500),
            default: 0,
            unit: "ms",
            scope: Session,
            phase: 3,
            live: true,
            spec: "What to build",
        ),
        (
            key: "net.later",
            name: "Later",
            help: "Not read yet.",
            kind: Toggle,
            default: false,
            scope: Session,
            phase: 6,
            spec: "What to build",
        ),
    ],
)
"#;

    fn session_catalogue() -> Catalogue {
        Catalogue::new(
            [RHI, NET]
                .iter()
                .map(|text| ModuleSettings::from_ron(text).unwrap())
                .collect(),
        )
    }

    #[test]
    fn session_values_override_resolved_values() {
        let catalogue = session_catalogue();
        let mut saved = Values::new();
        saved.set("rhi.frames_in_flight", SettingValue::Int(3));
        let mut resolved = catalogue.resolve(&saved, None);
        let mut session = SessionValues::new();
        session
            .set(&catalogue, "net.lag_ms", SettingValue::Int(120))
            .unwrap();
        session.apply(&mut resolved);
        assert_eq!(resolved.get("net.lag_ms"), Some(&SettingValue::Int(120)));
        assert_eq!(resolved.source("net.lag_ms"), Some(Source::Session));
        assert_eq!(
            resolved.get("net.dev_tokens"),
            Some(&SettingValue::Bool(false))
        );
        assert_eq!(resolved.source("net.dev_tokens"), Some(Source::Default));
        assert_eq!(resolved.source("rhi.frames_in_flight"), Some(Source::Saved));
    }

    #[test]
    fn session_values_refuse_other_scopes_unknown_keys_and_bad_values() {
        let catalogue = session_catalogue();
        let mut session = SessionValues::new();
        let err = session
            .set(&catalogue, "rhi.frames_in_flight", SettingValue::Int(2))
            .unwrap_err();
        assert!(err.contains("game setting"), "{err}");
        let err = session
            .set(&catalogue, "net.nope", SettingValue::Bool(true))
            .unwrap_err();
        assert!(err.contains("no module"), "{err}");
        assert!(session
            .set(&catalogue, "net.lag_ms", SettingValue::Int(900))
            .is_err());
        assert!(session
            .set(&catalogue, "net.lag_ms", SettingValue::Text("x".into()))
            .is_err());
        let err = session
            .set(&catalogue, "net.later", SettingValue::Bool(true))
            .unwrap_err();
        assert!(err.contains("not built yet"), "{err}");
        assert!(session.values().is_empty());

        let mut values = Values::new();
        values.set("net.lag_ms", SettingValue::Int(40));
        values.set("rhi.frames_in_flight", SettingValue::Int(2));
        let problems = SessionValues::from_values(&catalogue, &values).unwrap_err();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].key.as_deref(), Some("rhi.frames_in_flight"));
    }

    #[test]
    fn a_restart_setting_is_fixed_when_the_session_opens() {
        let catalogue = session_catalogue();
        let mut values = Values::new();
        values.set("net.dev_tokens", SettingValue::Bool(true));
        let mut session = SessionValues::from_values(&catalogue, &values).unwrap();
        session
            .set(&catalogue, "net.dev_tokens", SettingValue::Bool(false))
            .unwrap();
        session.open();
        let err = session
            .set(&catalogue, "net.dev_tokens", SettingValue::Bool(true))
            .unwrap_err();
        assert!(err.contains("fixed when the session opens"), "{err}");
        assert_eq!(
            session.get("net.dev_tokens"),
            Some(&SettingValue::Bool(false))
        );
        // The same value is not a change; a setting without `restart` still changes.
        session
            .set(&catalogue, "net.dev_tokens", SettingValue::Bool(false))
            .unwrap();
        session
            .set(&catalogue, "net.lag_ms", SettingValue::Int(80))
            .unwrap();
        assert_eq!(session.get("net.lag_ms"), Some(&SettingValue::Int(80)));
    }

    #[test]
    fn a_live_session_setting_is_not_refused_by_the_catalogue() {
        // The usual rule applies instead: a live setting needs a crate that reads it, which
        // the project check (euc_knowledge) looks for.
        let problems = session_catalogue().problems();
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_value_file_holding_a_session_key_stays_an_error() {
        let catalogue = session_catalogue();
        let mut values = Values::new();
        values.set("net.lag_ms", SettingValue::Int(10));
        let problems = catalogue.value_problems(&values, Scope::Game);
        assert!(
            problems
                .iter()
                .any(|p| p.message.contains("is a session setting, not a game one")),
            "{problems:?}"
        );
    }

    fn catalogue() -> Catalogue {
        Catalogue::new(
            [RHI, LIGHT, SETTINGS]
                .iter()
                .map(|text| ModuleSettings::from_ron(text).unwrap())
                .collect(),
        )
    }

    #[test]
    fn parses_declarations() {
        let catalogue = catalogue();
        assert_eq!(catalogue.len(), 5);
        let rt = catalogue.setting("rhi.ray_tracing").unwrap();
        assert_eq!(rt.player, Some(PlayerScope::Machine));
        assert_eq!(rt.cost, [Cost::Gpu, Cost::Vram]);
        assert!(rt.restart && !rt.live);
        let spacing = catalogue.setting("r.gi.probe_spacing").unwrap();
        assert_eq!(spacing.kind, Kind::Float { min: 0.5, max: 8.0 });
        assert_eq!(spacing.unit.as_deref(), Some("m"));
        assert_eq!(
            catalogue.owner("r.gi.method").unwrap().module,
            "lighting-gi"
        );
        assert_eq!(catalogue.default_tier(), Some(Tier::High));
        assert_eq!(catalogue.problems(), Vec::new());
    }

    #[test]
    fn finds_mistakes() {
        let mut modules: Vec<ModuleSettings> = [RHI, LIGHT, SETTINGS]
            .iter()
            .map(|text| ModuleSettings::from_ron(text).unwrap())
            .collect();
        let light = &mut modules[1];
        light.settings[0].default = SettingValue::Text("sdf".into());
        light.settings[1].kind = Kind::Float { min: 4.0, max: 1.0 };
        light.settings.push(Setting {
            key: "rhi.ray_tracing".into(),
            ..light.settings[1].clone()
        });
        light.rules.push(Rule {
            when: Cond::On("r.gi.method".into()),
            then: Cond::Is("r.nothing".into(), SettingValue::Bool(true)),
            why: "x".into(),
        });
        let messages: Vec<String> = Catalogue::new(modules)
            .problems()
            .iter()
            .map(ToString::to_string)
            .collect();
        let has = |text: &str| messages.iter().any(|message| message.contains(text));
        assert!(has("default must equal the high tier"), "{messages:?}");
        assert!(has("min is above max"), "{messages:?}");
        assert!(has("rhi.ray_tracing: also declared by rhi"), "{messages:?}");
        assert!(has("the key's prefix belongs to rhi"), "{messages:?}");
        assert!(has("On and Off need a toggle"), "{messages:?}");
        assert!(has("no setting named r.nothing"), "{messages:?}");
    }

    #[test]
    fn resolves_defaults_presets_and_saved_values() {
        let catalogue = catalogue();
        let none = catalogue.resolve(&Values::new(), None);
        assert_eq!(none.tier, Some(Tier::High));
        assert_eq!(
            none.get("r.gi.method"),
            Some(&SettingValue::Text("hwrt".into()))
        );
        assert_eq!(none.source("r.gi.method"), Some(Source::Preset(Tier::High)));
        assert_eq!(none.source("r.gi.probe_spacing"), Some(Source::Default));

        let mut saved = Values::new();
        saved.set("settings.preset", SettingValue::Text("low".into()));
        saved.set("r.gi.probe_spacing", SettingValue::Int(4));
        let low = catalogue.resolve(&saved, None);
        assert_eq!(low.tier, Some(Tier::Low));
        assert_eq!(low.get("rhi.ray_tracing"), Some(&SettingValue::Bool(false)));
        assert_eq!(
            low.get("r.gi.probe_spacing"),
            Some(&SettingValue::Float(4.0))
        );
        assert_eq!(low.source("r.gi.probe_spacing"), Some(Source::Saved));

        let preview = catalogue.resolve(&saved, Some(Tier::Ultra));
        assert_eq!(
            preview.get("r.gi.method"),
            Some(&SettingValue::Text("hwrt".into()))
        );
        assert_eq!(
            preview.get(PRESET_KEY),
            Some(&SettingValue::Text("ultra".into()))
        );
    }

    #[test]
    fn a_phone_takes_its_own_value_else_lows_else_the_default() {
        let mut modules: Vec<ModuleSettings> = [RHI, LIGHT, SETTINGS]
            .iter()
            .map(|text| ModuleSettings::from_ron(text).unwrap())
            .collect();
        modules[0].settings[1].phone = Some(SettingValue::Int(1));
        let catalogue = Catalogue::new(modules.clone());
        assert_eq!(catalogue.problems(), Vec::new());
        let phone = catalogue.resolve(&Values::new(), Some(Tier::Phone));
        let low = catalogue.resolve(&Values::new(), Some(Tier::Low));
        let frames = "rhi.frames_in_flight";
        assert_eq!(phone.get(frames), Some(&SettingValue::Int(1)));
        assert_eq!(phone.source(frames), Some(Source::Preset(Tier::Phone)));
        assert_eq!(low.get(frames), Some(&SettingValue::Int(2)));
        assert_eq!(phone.get("r.gi.method"), low.get("r.gi.method"));
        assert_eq!(phone.source("r.gi.probe_spacing"), Some(Source::Default));
        let mut saved = Values::new();
        saved.set(frames, SettingValue::Int(3));
        let saved = catalogue.resolve(&saved, Some(Tier::Phone));
        assert_eq!(saved.get(frames), Some(&SettingValue::Int(3)));

        // A player row may give its default again; a row the player never sees has no need to.
        modules[0].settings[0].phone = Some(SettingValue::Bool(false));
        assert_eq!(Catalogue::new(modules.clone()).problems(), Vec::new());
        modules[0].settings[0].player = None;
        modules[0].settings[1].phone = Some(SettingValue::Int(9));
        let messages: Vec<String> = Catalogue::new(modules)
            .problems()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages[0].contains("phone is the value it would have anyway"));
        assert!(messages[1].contains("phone: "), "{messages:?}");
    }

    #[test]
    fn rules_find_settings_that_do_not_work_together() {
        let catalogue = catalogue();
        for tier in Tier::ALL {
            let resolved = catalogue.resolve(&Values::new(), Some(tier));
            assert_eq!(catalogue.violations(&resolved), Vec::new(), "{tier:?}");
        }
        let mut saved = Values::new();
        saved.set("rhi.ray_tracing", SettingValue::Bool(false));
        let broken = catalogue.violations(&catalogue.resolve(&saved, None));
        assert_eq!(broken.len(), 1);
        assert_eq!(
            broken[0].when,
            "Global illumination is Hardware ray tracing"
        );
        assert_eq!(broken[0].then, "Ray tracing is on");
        assert_eq!(
            broken[0].rule.then.fix(),
            Some(("rhi.ray_tracing", SettingValue::Bool(true)))
        );
        assert_eq!(catalogue.rules_for("rhi.ray_tracing").len(), 1);
    }

    #[test]
    fn saved_values_round_trip_and_are_checked() {
        let catalogue = catalogue();
        let mut values = Values::new();
        values.set("r.gi.probe_spacing", SettingValue::Float(3.0));
        values.set("r.gi.method", SettingValue::Text("sdf".into()));
        values.set("rhi.frames_in_flight", SettingValue::Int(3));
        let text = values.to_ron("Settings for a game.");
        assert!(text.starts_with("// Settings for a game.\n{\n"), "{text}");
        assert!(text.contains("\"r.gi.probe_spacing\": 3.0,"), "{text}");
        assert_eq!(Values::from_ron(&text).unwrap(), values);

        values.set("rhi.frames_in_flight", SettingValue::Int(9));
        values.set("r.unknown", SettingValue::Bool(true));
        let problems: Vec<String> = catalogue
            .value_problems(&values, Scope::Game)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert!(problems.contains(&"rhi: rhi.frames_in_flight: 9 is outside 1 to 3".to_string()));
        assert!(problems.contains(&": r.unknown: no module declares this setting".to_string()));
        assert!(problems
            .iter()
            .any(|p| p.contains("r.gi.method: is not built yet")));
        assert!(catalogue
            .value_problems(&values, Scope::Project)
            .iter()
            .any(|p| p.message.contains("is a game setting")));
    }

    #[test]
    fn kinds_accept_and_display_values() {
        let int = Kind::Int { min: 10, max: 240 };
        assert_eq!(
            int.accept(&SettingValue::Float(60.0)),
            Ok(SettingValue::Int(60))
        );
        assert!(int.accept(&SettingValue::Float(60.5)).is_err());
        assert!(int.accept(&SettingValue::Bool(true)).is_err());
        let float = Kind::Float { min: 0.0, max: 1.0 };
        assert_eq!(
            float.accept(&SettingValue::Int(1)),
            Ok(SettingValue::Float(1.0))
        );
        assert!(float.accept(&SettingValue::Float(f64::NAN)).is_err());
        let catalogue = catalogue();
        let method = catalogue.setting("r.gi.method").unwrap();
        assert_eq!(
            method.display(&SettingValue::Text("sdf".into())),
            "Software ray tracing"
        );
        let spacing = catalogue.setting("r.gi.probe_spacing").unwrap();
        assert_eq!(spacing.display(&SettingValue::Float(2.5)), "2.5 m");
        assert_eq!(
            SettingValue::from_json(&serde_json::json!(2)),
            Some(SettingValue::Int(2))
        );
        assert_eq!(SettingValue::from_json(&serde_json::json!([1])), None);
    }

    #[test]
    fn rules_compare_two_settings() {
        let mut modules: Vec<ModuleSettings> = [RHI, LIGHT, SETTINGS]
            .iter()
            .map(|text| ModuleSettings::from_ron(text).unwrap())
            .collect();
        modules[1].rules.push(
            ron::from_str(
                r#"(then: NoMoreThan("rhi.frames_in_flight", "r.gi.probe_spacing"), why: "x")"#,
            )
            .unwrap(),
        );
        let catalogue = Catalogue::new(modules);
        assert_eq!(catalogue.problems(), Vec::new());
        let rule = &catalogue.module("lighting-gi").unwrap().rules[1];
        assert_eq!(rule.when, Cond::always());
        assert_eq!(rule.when.describe(&catalogue), "always");
        assert_eq!(
            rule.then.describe(&catalogue),
            "Frames in flight is at most Probe spacing"
        );

        let mut saved = Values::new();
        saved.set("rhi.frames_in_flight", SettingValue::Int(3));
        saved.set("r.gi.probe_spacing", SettingValue::Float(2.5));
        let broken = catalogue.violations(&catalogue.resolve(&saved, None));
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].rule.then.fix(), None);

        let same = Cond::SameAs("rhi.frames_in_flight".into(), "r.gi.probe_spacing".into());
        let resolved = catalogue.resolve(&Values::new(), None);
        assert!(same.holds(&|key| resolved.get(key).cloned()));
        let mismatched = Cond::SameAs("rhi.ray_tracing".into(), "r.gi.method".into());
        assert_eq!(
            catalogue.cond_problems(&mismatched),
            ["rhi.ray_tracing and r.gi.method hold different kinds of value"]
        );
    }

    #[test]
    fn later_options_are_live_on_their_own() {
        let mut modules: Vec<ModuleSettings> = [RHI, LIGHT, SETTINGS]
            .iter()
            .map(|text| ModuleSettings::from_ron(text).unwrap())
            .collect();
        let method = &mut modules[1].settings[0];
        method.live = true;
        if let Kind::Choice(options) = &mut method.kind {
            options[1].live = true;
        }
        let catalogue = Catalogue::new(modules);
        assert_eq!(catalogue.problems(), Vec::new());
        let method = catalogue.setting("r.gi.method").unwrap();
        let Kind::Choice(options) = &method.kind else {
            unreachable!()
        };
        let live: Vec<bool> = options.iter().map(|o| method.option_live(o)).collect();
        assert_eq!(live, [true, true, false]);
        assert_eq!(method.phase_of(&SettingValue::Text("hwrt".into())), 5);
        assert_eq!(method.phase_of(&SettingValue::Text("baked".into())), 2);

        let mut values = Values::new();
        values.set("r.gi.method", SettingValue::Text("hwrt".into()));
        let problems = catalogue.value_problems(&values, Scope::Game);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].message,
            "Hardware ray tracing is not built yet, so the engine ignores it"
        );

        let not_in = Cond::Not(Box::new(Cond::In(
            "r.gi.method".into(),
            vec![
                SettingValue::Text("sdf".into()),
                SettingValue::Text("hwrt".into()),
            ],
        )));
        assert_eq!(
            not_in.describe(&catalogue),
            "Global illumination is not Software ray tracing or Hardware ray tracing"
        );
    }

    #[test]
    fn the_cvar_export_is_canonical_and_in_key_order() {
        let catalogue = catalogue();
        let text = catalogue.cvar_export();
        assert_eq!(text, catalogue.cvar_export());
        assert!(text.ends_with("}\n"));
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc["format"], CVAR_EXPORT_FORMAT);
        let names: Vec<&str> = doc["cvars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
        assert_eq!(names.len(), catalogue.len());
        for cvar in doc["cvars"].as_array().unwrap() {
            let key = cvar["name"].as_str().unwrap();
            assert_eq!(
                cvar["module"],
                catalogue.owner(key).unwrap().module.as_str()
            );
        }
    }
}
