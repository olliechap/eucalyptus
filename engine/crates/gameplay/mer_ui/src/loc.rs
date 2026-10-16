//! String tables and lookup for [`LocKey`]s. Every user-facing string comes from a table.
//!
//! Source tables are RON maps from a namespaced id to text: `{"menu.play": "Play"}`. Text may
//! name arguments as `{name}`. A missing key is reported and drawn as a visible marker, never
//! as blank text.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use mer_reflect::LocKey;

use crate::UiError;

/// An argument value.
#[derive(Clone, Debug, PartialEq)]
pub enum LocArg {
    Str(String),
    Int(i64),
    Float(f64),
}

impl std::fmt::Display for LocArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocArg::Str(s) => f.write_str(s),
            LocArg::Int(v) => write!(f, "{v}"),
            LocArg::Float(v) => {
                if v.fract() == 0.0 && v.abs() < 1e15 {
                    write!(f, "{v:.0}")
                } else {
                    write!(f, "{v:.2}")
                }
            }
        }
    }
}

impl From<&str> for LocArg {
    fn from(v: &str) -> Self {
        LocArg::Str(v.to_string())
    }
}

impl From<String> for LocArg {
    fn from(v: String) -> Self {
        LocArg::Str(v)
    }
}

impl From<i64> for LocArg {
    fn from(v: i64) -> Self {
        LocArg::Int(v)
    }
}

impl From<u32> for LocArg {
    fn from(v: u32) -> Self {
        LocArg::Int(i64::from(v))
    }
}

impl From<i32> for LocArg {
    fn from(v: i32) -> Self {
        LocArg::Int(i64::from(v))
    }
}

impl From<f64> for LocArg {
    fn from(v: f64) -> Self {
        LocArg::Float(v)
    }
}

impl From<f32> for LocArg {
    fn from(v: f32) -> Self {
        LocArg::Float(f64::from(v))
    }
}

/// One locale's strings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringTable {
    pub locale: String,
    entries: BTreeMap<LocKey, String>,
    ids: BTreeMap<LocKey, String>,
}

impl StringTable {
    pub fn new(locale: impl Into<String>) -> Self {
        Self {
            locale: locale.into(),
            ..Self::default()
        }
    }

    /// Parses a RON map of id to text. Two ids that hash to one key are an error.
    pub fn from_ron(locale: impl Into<String>, text: &str) -> Result<Self, UiError> {
        let map: BTreeMap<String, String> =
            mer_reflect::from_ron(text).map_err(|err| UiError::Strings(err.to_string()))?;
        let mut table = Self::new(locale);
        for (id, text) in map {
            table.insert(&id, text)?;
        }
        Ok(table)
    }

    /// Adds one string.
    pub fn insert(&mut self, id: &str, text: impl Into<String>) -> Result<(), UiError> {
        let key = LocKey::from_id(id);
        if let Some(existing) = self.ids.get(&key) {
            if existing != id {
                return Err(UiError::Strings(format!(
                    "{id} and {existing} hash to the same key"
                )));
            }
        }
        self.ids.insert(key, id.to_string());
        self.entries.insert(key, text.into());
        Ok(())
    }

    pub fn get(&self, key: LocKey) -> Option<&str> {
        self.entries.get(&key).map(String::as_str)
    }

    /// The source id of a key, when the table knows it.
    pub fn id_of(&self, key: LocKey) -> Option<&str> {
        self.ids.get(&key).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Pseudo-localisation for testing layout (`ui.pseudo_loc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PseudoLoc {
    #[default]
    Off,
    /// Accented letters and about 40% more length.
    Expanded,
}

/// Every loaded locale and the current one.
#[derive(Debug, Default)]
pub struct Strings {
    tables: BTreeMap<String, StringTable>,
    current: String,
    fallback: Option<String>,
    pseudo: PseudoLoc,
    missing: RefCell<BTreeSet<LocKey>>,
    revision: u64,
}

/// The `ui.locale` setting: the text language. Empty follows the operating system.
pub const LOCALE_KEY: &str = "ui.locale";

impl Strings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a table. The first table added becomes current and the fallback.
    pub fn add(&mut self, table: StringTable) {
        if self.tables.is_empty() {
            self.current = table.locale.clone();
            self.fallback = Some(table.locale.clone());
        }
        self.tables.insert(table.locale.clone(), table);
        self.revision += 1;
    }

    /// Switches locale at runtime. Empty means the fallback locale.
    pub fn set_locale(&mut self, locale: &str) -> Result<(), UiError> {
        let locale = if locale.is_empty() {
            self.fallback.clone().unwrap_or_default()
        } else {
            locale.to_string()
        };
        if !self.tables.contains_key(&locale) {
            return Err(UiError::UnknownLocale(locale));
        }
        if self.current != locale {
            self.current = locale;
            self.revision += 1;
        }
        Ok(())
    }

    pub fn locale(&self) -> &str {
        &self.current
    }

    pub fn locales(&self) -> impl Iterator<Item = &str> {
        self.tables.keys().map(String::as_str)
    }

    pub fn set_fallback(&mut self, locale: &str) {
        self.fallback = Some(locale.to_string());
        self.revision += 1;
    }

    pub fn set_pseudo(&mut self, pseudo: PseudoLoc) {
        if self.pseudo != pseudo {
            self.pseudo = pseudo;
            self.revision += 1;
        }
    }

    /// Bumps on every change that alters lookups, so bound text knows to refresh.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The raw text for a key in the current locale, then the fallback.
    pub fn lookup(&self, key: LocKey) -> Option<&str> {
        self.tables
            .get(&self.current)
            .and_then(|t| t.get(key))
            .or_else(|| {
                self.fallback
                    .as_ref()
                    .and_then(|f| self.tables.get(f))
                    .and_then(|t| t.get(key))
            })
    }

    /// Formats a key with arguments. A missing key is recorded and drawn as `⟦id⟧`.
    pub fn format(&self, key: LocKey, args: &[(&str, LocArg)]) -> String {
        let Some(template) = self.lookup(key) else {
            self.missing.borrow_mut().insert(key);
            let id = self
                .tables
                .values()
                .find_map(|t| t.id_of(key).map(String::from))
                .unwrap_or_else(|| format!("{:016x}", key.0));
            return format!("\u{27e6}{id}\u{27e7}");
        };
        let text = substitute(template, args);
        match self.pseudo {
            PseudoLoc::Off => text,
            PseudoLoc::Expanded => pseudo_expand(&text),
        }
    }

    /// Text for a key with no arguments.
    pub fn get(&self, key: LocKey) -> String {
        self.format(key, &[])
    }

    /// Keys looked up but not found since the last call.
    pub fn take_missing(&self) -> Vec<LocKey> {
        std::mem::take(&mut *self.missing.borrow_mut())
            .into_iter()
            .collect()
    }

    /// Keys the fallback table has and `locale` lacks.
    pub fn audit(&self, locale: &str) -> Vec<String> {
        let (Some(table), Some(reference)) = (
            self.tables.get(locale),
            self.fallback.as_ref().and_then(|f| self.tables.get(f)),
        ) else {
            return Vec::new();
        };
        let mut missing: Vec<String> = reference
            .ids
            .iter()
            .filter(|(key, _)| table.get(**key).is_none())
            .map(|(_, id)| id.clone())
            .collect();
        missing.sort();
        missing
    }
}

/// Replaces `{name}` with the named argument. `{{` and `}}` are literal braces; an unknown name
/// stays as written so the gap is visible.
fn substitute(template: &str, args: &[(&str, LocArg)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(after) = tail.strip_prefix("{{") {
            out.push('{');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("}}") {
            out.push('}');
            rest = after;
        } else if tail.starts_with('{') {
            match tail.find('}') {
                Some(end) => {
                    let name = &tail[1..end];
                    match args.iter().find(|(n, _)| *n == name) {
                        Some((_, value)) => out.push_str(&value.to_string()),
                        None => out.push_str(&tail[..=end]),
                    }
                    rest = &tail[end + 1..];
                }
                None => {
                    out.push_str(tail);
                    rest = "";
                }
            }
        } else {
            out.push('}');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

fn pseudo_expand(text: &str) -> String {
    let accented: String = text
        .chars()
        .map(|c| match c {
            'a' => 'á',
            'e' => 'é',
            'i' => 'í',
            'o' => 'ö',
            'u' => 'ü',
            'A' => 'Å',
            'E' => 'É',
            'O' => 'Ö',
            'c' => 'ç',
            'n' => 'ñ',
            other => other,
        })
        .collect();
    let pad = (text.chars().count() * 2).div_ceil(5);
    format!("[{accented}{}]", "~".repeat(pad))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings() -> Strings {
        let mut s = Strings::new();
        s.add(
            StringTable::from_ron(
                "en",
                r#"{"hud.ammo": "{ammo}/{reserve}", "menu.play": "Play", "menu.quit": "Quit"}"#,
            )
            .unwrap(),
        );
        s.add(StringTable::from_ron("fr", r#"{"menu.play": "Jouer"}"#).unwrap());
        s
    }

    #[test]
    fn lookup_formats_switches_and_reports_missing() {
        let mut s = strings();
        let play = LocKey::from_id("menu.play");
        assert_eq!(s.get(play), "Play");
        assert_eq!(
            s.format(
                LocKey::from_id("hud.ammo"),
                &[("ammo", 30u32.into()), ("reserve", 90u32.into())]
            ),
            "30/90"
        );
        let before = s.revision();
        s.set_locale("fr").unwrap();
        assert!(s.revision() > before);
        assert_eq!(s.get(play), "Jouer");
        // Missing in French: the English fallback, and the audit names it.
        assert_eq!(s.get(LocKey::from_id("menu.quit")), "Quit");
        assert_eq!(s.audit("fr"), ["hud.ammo", "menu.quit"]);
        let nowhere = LocKey::from_id("menu.nowhere");
        assert!(s.get(nowhere).starts_with('\u{27e6}'));
        assert_eq!(s.take_missing(), [nowhere]);
        assert!(s.set_locale("de").is_err());
        s.set_pseudo(PseudoLoc::Expanded);
        let pseudo = s.get(play);
        assert!(pseudo.starts_with("[Jöüér") && pseudo.chars().count() > "Jouer".len() + 2);
        assert_eq!(substitute("{{a}} {b}", &[]), "{a} {b}");
    }
}
