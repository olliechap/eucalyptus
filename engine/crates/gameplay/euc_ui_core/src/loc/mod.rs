//! String tables and lookup for [`LocKey`]s. Every user-facing string comes from a table.
//!
//! Source tables are RON maps from a namespaced id to a MessageFormat 2 message (the engine's
//! subset, parsed by the private `mf2` module):
//! `{"menu.play": "Play", "hud.ammo": "{$ammo}/{$reserve}"}`.
//! A value is either the message or an entry with notes for translators:
//! `(text: "…", comment: "…", max_chars: Some(24), context: "…")`. A game keeps one folder per
//! locale, `strings/<locale>/<feature>.ron`, named by its BCP-47 tag.
//!
//! Locale tags are normalised (`pt_br` is `pt-BR`), and a locale with no table of its own reads
//! through its CLDR parents (`fr-CA` reads `fr`). A key that only the fallback (source) table
//! has is drawn from it and reported missing, as is a key no table has, which draws as `⟦id⟧`.
//! Plural categories, digits and grouping come from ICU4X's compiled CLDR data, used here and
//! nowhere else in the engine; no ICU type is part of this API.
//!
//! A game ships its tables cooked, one `.mloc` a locale ([`StringTable::to_mloc`],
//! [`StringTable::from_mloc`], written by `xtask loc-cook`), and [`LocaleSet::switch`] loads the
//! language in use and the source, not every language (UI-34).

mod cooked;
mod lint;
mod locales;
mod mf2;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use euc_reflect::LocKey;
use icu_decimal::input::Decimal;
use icu_decimal::options::{DecimalFormatterOptions, GroupingStrategy};
use icu_decimal::DecimalFormatter;
use icu_locale::fallback::LocaleFallbacker;
use icu_locale::subtags::{Language, Script};
use icu_locale::{Locale, LocaleExpander};
use icu_plurals::{PluralRuleType, PluralRules};
use serde::Deserialize;

pub use lint::{lint_tables, LocIssue, LocIssueKind, LocSeverity};
pub use locales::{LocaleInfo, LocaleSet};
pub use mf2::{LocError, Message};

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

/// A CLDR plural category. The engine's own type, so no ICU type crosses the API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl PluralCategory {
    /// Every category, in CLDR order.
    pub const ALL: [PluralCategory; 6] = [
        PluralCategory::Zero,
        PluralCategory::One,
        PluralCategory::Two,
        PluralCategory::Few,
        PluralCategory::Many,
        PluralCategory::Other,
    ];

    /// The key a `.match` variant uses for it (`one`, `few`, …).
    pub fn name(self) -> &'static str {
        match self {
            PluralCategory::Zero => "zero",
            PluralCategory::One => "one",
            PluralCategory::Two => "two",
            PluralCategory::Few => "few",
            PluralCategory::Many => "many",
            PluralCategory::Other => "other",
        }
    }

    /// The category a variant key names, if it names one.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    fn from_icu(c: icu_plurals::PluralCategory) -> Self {
        match c {
            icu_plurals::PluralCategory::Zero => PluralCategory::Zero,
            icu_plurals::PluralCategory::One => PluralCategory::One,
            icu_plurals::PluralCategory::Two => PluralCategory::Two,
            icu_plurals::PluralCategory::Few => PluralCategory::Few,
            icu_plurals::PluralCategory::Many => PluralCategory::Many,
            icu_plurals::PluralCategory::Other => PluralCategory::Other,
        }
    }
}

/// One string as a table holds it: the MessageFormat 2 text and the notes translators read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StringEntry {
    pub text: String,
    /// What the string is for, for translators.
    #[serde(default)]
    pub comment: String,
    /// The most characters of literal text the string's box holds; the lint warns past it.
    #[serde(default)]
    pub max_chars: Option<u32>,
    /// Where the string shows (a screen, a button), for translators.
    #[serde(default)]
    pub context: String,
}

impl StringEntry {
    /// An entry with only its text.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// A table value in RON: a bare message or a full entry.
#[derive(Deserialize)]
#[serde(untagged)]
enum RonEntry {
    Text(String),
    Entry(StringEntry),
}

/// One locale's strings, each parsed as a message when it is added.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringTable {
    pub locale: String,
    entries: BTreeMap<LocKey, (StringEntry, Message)>,
    ids: BTreeMap<LocKey, String>,
    /// Entries that did not parse, kept only by [`StringTable::read_ron_lenient`] for the lint.
    invalid: BTreeMap<String, LocError>,
}

impl StringTable {
    pub fn new(locale: impl Into<String>) -> Self {
        Self {
            locale: locale.into(),
            ..Self::default()
        }
    }

    /// Parses a RON map of id to message (or to a [`StringEntry`]). A message that is not valid
    /// is [`UiError::Loc`]; two ids that hash to one key are an error.
    pub fn from_ron(locale: impl Into<String>, text: &str) -> Result<Self, UiError> {
        let mut table = Self::new(locale);
        for (id, entry) in read_entries(text)? {
            table.insert_entry(&id, entry)?;
        }
        Ok(table)
    }

    /// Adds a RON map's entries for the lint: an entry whose message does not parse is kept
    /// aside ([`StringTable::invalid`]) instead of failing the table, so every problem in a
    /// file is reported at once. Unreadable RON and key collisions are still errors.
    pub fn read_ron_lenient(&mut self, text: &str) -> Result<(), UiError> {
        for (id, entry) in read_entries(text)? {
            match self.insert_entry(&id, entry) {
                Ok(()) => {}
                Err(UiError::Loc { id, error }) => {
                    self.invalid.insert(id, error);
                }
                Err(other) => return Err(other),
            }
        }
        Ok(())
    }

    /// Adds one string.
    pub fn insert(&mut self, id: &str, text: impl Into<String>) -> Result<(), UiError> {
        self.insert_entry(id, StringEntry::new(text))
    }

    /// Adds one string with its notes.
    pub fn insert_entry(&mut self, id: &str, entry: StringEntry) -> Result<(), UiError> {
        let key = LocKey::from_id(id);
        if let Some(existing) = self.ids.get(&key)
            && existing != id
        {
            return Err(UiError::Strings(format!(
                "{id} and {existing} hash to the same key"
            )));
        }
        let message = Message::parse(&entry.text).map_err(|error| UiError::Loc {
            id: id.to_string(),
            error,
        })?;
        self.ids.insert(key, id.to_string());
        self.entries.insert(key, (entry, message));
        Ok(())
    }

    /// The source text of a key.
    pub fn get(&self, key: LocKey) -> Option<&str> {
        self.entries.get(&key).map(|(e, _)| e.text.as_str())
    }

    /// The parsed message of a key.
    pub fn message(&self, key: LocKey) -> Option<&Message> {
        self.entries.get(&key).map(|(_, m)| m)
    }

    /// The entry of a key, with its notes.
    pub fn entry(&self, key: LocKey) -> Option<&StringEntry> {
        self.entries.get(&key).map(|(e, _)| e)
    }

    /// The source id of a key, when the table knows it.
    pub fn id_of(&self, key: LocKey) -> Option<&str> {
        self.ids.get(&key).map(String::as_str)
    }

    /// Every id, in key order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.ids.values().map(String::as_str)
    }

    /// Entries [`StringTable::read_ron_lenient`] could not parse, by id.
    pub fn invalid(&self) -> impl Iterator<Item = (&str, &LocError)> {
        self.invalid.iter().map(|(id, e)| (id.as_str(), e))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn read_entries(text: &str) -> Result<BTreeMap<String, StringEntry>, UiError> {
    let map: BTreeMap<String, RonEntry> =
        euc_reflect::from_ron(text).map_err(|err| UiError::Strings(err.to_string()))?;
    Ok(map
        .into_iter()
        .map(|(id, e)| {
            let entry = match e {
                RonEntry::Text(text) => StringEntry::new(text),
                RonEntry::Entry(entry) => entry,
            };
            (id, entry)
        })
        .collect())
}

/// A BCP-47 tag in its canonical form (`pt_br` and `PT-br` are `pt-BR`); `None` when it is not
/// a valid tag.
pub fn normalise_locale(tag: &str) -> Option<String> {
    let tag = tag.trim().replace('_', "-");
    Locale::try_from_str(&tag).ok().map(|l| l.to_string())
}

/// The CLDR fallback chain of a tag: itself (normalised by the fallback algorithm), then each
/// parent down to, not including, the root.
fn cldr_chain(tag: &str) -> Vec<String> {
    let Ok(locale) = Locale::try_from_str(tag) else {
        return Vec::new();
    };
    let fallbacker = LocaleFallbacker::new().for_config(Default::default());
    let mut it = fallbacker.fallback_for((&locale).into());
    let mut out = Vec::new();
    // A chain is a handful of steps; the cap only guards against data that never ends.
    for _ in 0..16 {
        let here = it.get();
        if here.is_unknown() {
            break;
        }
        out.push(here.to_string());
        it.step();
    }
    out
}

/// Those of `tables` that `tag` reads, nearest first: its own, then those of its CLDR parents. A
/// table matches a step when its tag, or its tag as the fallback algorithm normalises it
/// (`zh-Hans` is `zh`), is that step.
fn tables_for(tag: &str, tables: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if tables.contains(&tag) {
        out.push(tag.to_string());
    }
    let normalised: Vec<(&str, Option<String>)> = tables
        .iter()
        .map(|t| (*t, cldr_chain(t).into_iter().next()))
        .collect();
    for step in cldr_chain(tag) {
        for (t, norm) in &normalised {
            if (*t == step || norm.as_deref() == Some(step.as_str())) && !out.iter().any(|o| o == t)
            {
                out.push((*t).to_string());
            }
        }
    }
    out
}

/// The language and the likely script of a tag: `pt-PT` and `pt-BR` agree, `zh-TW` (traditional)
/// and `zh-Hans` do not.
fn language_and_script(expander: &LocaleExpander, tag: &str) -> Option<(Language, Option<Script>)> {
    let mut id = Locale::try_from_str(tag).ok()?.id;
    expander.maximize(&mut id);
    Some((id.language, id.script))
}

/// The locale to show a player whose system prefers `preferred`, most preferred first, in a game
/// with `tables` (their normalised tags, as [`Strings::locales`] gives them). Each preferred tag
/// is tried in turn:
///
/// - It reads a table, its own or a CLDR parent's. The answer is the preferred tag, normalised
///   and not the table's, so `en-GB` over an `en` table writes numbers the British way.
/// - Else a table of another region has its language and likely script (`pt-PT` over a `pt-BR`
///   table), the first in tag order. The answer is that table's tag, since
///   [`Strings::set_locale`] reads only parents.
///
/// A tag that is not valid is passed over. `None` when no preferred language has a table: the
/// game shows its source table.
pub fn match_locale(preferred: &[impl AsRef<str>], tables: &[&str]) -> Option<String> {
    let expander = LocaleExpander::new_common();
    preferred
        .iter()
        .filter_map(|tag| normalise_locale(tag.as_ref()))
        .find_map(|tag| {
            if !tables_for(&tag, tables).is_empty() {
                return Some(tag);
            }
            let wanted = language_and_script(&expander, &tag)?;
            tables
                .iter()
                .filter(|t| language_and_script(&expander, t) == Some(wanted))
                .min()
                .map(|t| t.to_string())
        })
}

/// The CLDR data one locale formats with. Built when a locale is chosen, so formatting reads it
/// and never loads anything.
#[derive(Debug, Default)]
struct Cldr {
    cardinal: Option<PluralRules>,
    ordinal: Option<PluralRules>,
    grouped: Option<DecimalFormatter>,
    ungrouped: Option<DecimalFormatter>,
}

impl Cldr {
    fn new(tag: &str) -> Self {
        let Ok(locale) = Locale::try_from_str(tag) else {
            return Self::default();
        };
        let rules = |kind: PluralRuleType| PluralRules::try_new((&locale).into(), kind.into()).ok();
        let decimal = |grouping: GroupingStrategy| {
            let mut options = DecimalFormatterOptions::default();
            options.grouping_strategy = Some(grouping);
            DecimalFormatter::try_new((&locale).into(), options).ok()
        };
        Self {
            cardinal: rules(PluralRuleType::Cardinal),
            ordinal: rules(PluralRuleType::Ordinal),
            grouped: decimal(GroupingStrategy::Auto),
            ungrouped: decimal(GroupingStrategy::Never),
        }
    }

    /// The categories the locale's rules use.
    fn categories(&self, ordinal: bool) -> BTreeSet<PluralCategory> {
        let rules = if ordinal {
            &self.ordinal
        } else {
            &self.cardinal
        };
        rules
            .as_ref()
            .map(|r| r.categories().map(PluralCategory::from_icu).collect())
            .unwrap_or_else(|| BTreeSet::from([PluralCategory::Other]))
    }
}

impl mf2::NumberData for Cldr {
    fn category(&self, number: &str, ordinal: bool) -> PluralCategory {
        let rules = if ordinal {
            &self.ordinal
        } else {
            &self.cardinal
        };
        match (rules, Decimal::try_from_str(number)) {
            (Some(rules), Ok(d)) => PluralCategory::from_icu(rules.category_for(&d)),
            _ => PluralCategory::Other,
        }
    }

    fn format_number(&self, number: &str, grouping: bool) -> Option<String> {
        let formatter = if grouping {
            self.grouped.as_ref()
        } else {
            self.ungrouped.as_ref()
        }?;
        let d = Decimal::try_from_str(number).ok()?;
        Some(formatter.format(&d).to_string())
    }
}

/// Pseudo-localisation for testing layout (`ui.pseudo_loc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PseudoLoc {
    #[default]
    Off,
    /// A message's literal text accented (argument values left as they are), and the result
    /// about 40% longer.
    Expanded,
}

/// Every loaded locale and the current one.
#[derive(Debug, Default)]
pub struct Strings {
    /// By normalised tag.
    tables: BTreeMap<String, StringTable>,
    /// The normalised tag asked for, which may have no table of its own (`fr-CA`).
    current: String,
    /// The tables `current` reads, nearest first, through CLDR parents.
    chain: Vec<String>,
    fallback: Option<String>,
    pseudo: PseudoLoc,
    missing: RefCell<BTreeSet<LocKey>>,
    revision: u64,
    cldr: Cldr,
    fallback_cldr: Cldr,
    /// Every string formatted while an audit runs (UI-35). While it is set, `missing` is left
    /// alone, so an audit never adds to what the game reads with `take_missing`.
    uses: RefCell<Option<Vec<LocUse>>>,
}

/// One string formatted while [`crate::UiTree::loc_audit`] runs.
#[derive(Clone, Debug)]
pub(crate) struct LocUse {
    pub key: LocKey,
    pub text: String,
    /// The locale and its CLDR parents lack the key.
    pub missing: bool,
    /// No table has the key, so `text` is the `⟦id⟧` stand-in.
    pub undefined: bool,
}

/// The locale an audit left, to put back.
pub(crate) struct SavedLocale {
    current: String,
    chain: Vec<String>,
    /// Set when the audit changed locale.
    cldr: Option<Cldr>,
    revision: u64,
}

/// The `ui.locale` setting: the text language. Empty follows the operating system (UI-36).
pub const LOCALE_KEY: &str = "ui.locale";

impl Strings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a table under its normalised tag (as written when the tag is not valid; the lint
    /// reports that). The first table added becomes current and the fallback.
    pub fn add(&mut self, mut table: StringTable) {
        let tag = normalise_locale(&table.locale).unwrap_or_else(|| table.locale.clone());
        table.locale = tag.clone();
        let first = self.tables.is_empty();
        self.tables.insert(tag.clone(), table);
        if first {
            self.current = tag.clone();
            self.fallback = Some(tag.clone());
            self.cldr = Cldr::new(&tag);
            self.fallback_cldr = Cldr::new(&tag);
        }
        self.chain = self.chain_for(&self.current);
        self.revision += 1;
    }

    /// The loaded tables `tag` reads, nearest first: its own, then those of its CLDR parents.
    fn chain_for(&self, tag: &str) -> Vec<String> {
        let tables: Vec<&str> = self.locales().collect();
        tables_for(tag, &tables)
    }

    /// Switches locale at runtime. Empty means the fallback locale. The tag is normalised, and
    /// a locale with no table reads its nearest CLDR parent's (`fr-CA` reads `fr`); it is an
    /// error only when no table in that chain is loaded, and then nothing changes.
    pub fn set_locale(&mut self, locale: &str) -> Result<(), UiError> {
        let asked = if locale.is_empty() {
            self.fallback.clone().unwrap_or_default()
        } else {
            locale.to_string()
        };
        let tag = normalise_locale(&asked).ok_or_else(|| UiError::UnknownLocale(asked.clone()))?;
        let chain = self.chain_for(&tag);
        if chain.is_empty() {
            return Err(UiError::UnknownLocale(tag));
        }
        if self.current != tag || self.chain != chain {
            self.cldr = Cldr::new(&tag);
            self.current = tag;
            self.chain = chain;
            self.revision += 1;
        }
        Ok(())
    }

    /// The current locale's normalised tag, as asked for (`fr-CA` even when it reads `fr`).
    pub fn locale(&self) -> &str {
        &self.current
    }

    /// The tags of the loaded tables.
    pub fn locales(&self) -> impl Iterator<Item = &str> {
        self.tables.keys().map(String::as_str)
    }

    /// Unloads a locale's table and returns it. `None`, and nothing changes, when it is not
    /// loaded, is the fallback, or is one the current locale reads (its own or a CLDR parent's).
    pub fn remove(&mut self, locale: &str) -> Option<StringTable> {
        let tag = normalise_locale(locale).unwrap_or_else(|| locale.to_string());
        if self.fallback.as_ref() == Some(&tag) || self.chain.contains(&tag) {
            return None;
        }
        let table = self.tables.remove(&tag)?;
        self.revision += 1;
        Some(table)
    }

    pub fn set_fallback(&mut self, locale: &str) {
        let tag = normalise_locale(locale).unwrap_or_else(|| locale.to_string());
        self.fallback_cldr = Cldr::new(&tag);
        self.fallback = Some(tag);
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

    /// The CLDR plural category of `n` in the current locale (ordinal: 1st, 2nd, …).
    pub fn plural_category(&self, n: f64, ordinal: bool) -> PluralCategory {
        match mf2::plain_decimal(n) {
            Some(text) => mf2::NumberData::category(&self.cldr, &text, ordinal),
            None => PluralCategory::Other,
        }
    }

    /// The categories the current locale's plural (or ordinal) rules use.
    pub fn plural_categories(&self, ordinal: bool) -> Vec<PluralCategory> {
        self.cldr.categories(ordinal).into_iter().collect()
    }

    /// The table that serves a key and whether that is the fallback standing in for the
    /// current locale.
    fn find(&self, key: LocKey) -> Option<(&StringTable, bool)> {
        for tag in &self.chain {
            if let Some(table) = self.tables.get(tag)
                && table.entries.contains_key(&key)
            {
                return Some((table, false));
            }
        }
        let fallback = self.fallback.as_ref()?;
        let table = self.tables.get(fallback)?;
        table
            .entries
            .contains_key(&key)
            .then(|| (table, !self.chain.contains(fallback)))
    }

    /// The raw text for a key in the current locale, its CLDR parents, then the fallback.
    pub fn lookup(&self, key: LocKey) -> Option<&str> {
        self.find(key).and_then(|(t, _)| t.get(key))
    }

    /// Formats a key with arguments. A missing key is recorded and drawn as `⟦id⟧`; a key
    /// served from the fallback table while another locale is current, and a message missing
    /// an argument (drawn as `{$name}`), are drawn and recorded too.
    pub fn format(&self, key: LocKey, args: &[(&str, LocArg)]) -> String {
        let Some((table, from_fallback)) = self.find(key) else {
            let text = format!("\u{27e6}{}\u{27e7}", self.id_text(key));
            if !self.record_use(key, &text, true, true) {
                self.missing.borrow_mut().insert(key);
            }
            return text;
        };
        let Some(message) = table.message(key) else {
            return String::new();
        };
        let data = if from_fallback {
            &self.fallback_cldr
        } else {
            &self.cldr
        };
        let accent = self.pseudo == PseudoLoc::Expanded;
        let mut text = String::new();
        let complete = message.format_into(data, args, accent, &mut text);
        let text = match self.pseudo {
            PseudoLoc::Off => text,
            PseudoLoc::Expanded => {
                let pad = (text.chars().count() * 2).div_ceil(5);
                format!("[{text}{}]", "~".repeat(pad))
            }
        };
        if !self.record_use(key, &text, from_fallback, false) && (from_fallback || !complete) {
            self.missing.borrow_mut().insert(key);
        }
        text
    }

    /// Formats a string the engine carries English for (menu narration's phrases, UI-31): the
    /// tables' text when they serve the key, as [`Self::format`] does, else `english`, without
    /// the pseudo-locale. A key that no table has is not reported missing; one that some table
    /// has and the current locale and the fallback lack is.
    pub(crate) fn format_or(
        &self,
        key: LocKey,
        english: &Message,
        args: &[(&str, LocArg)],
    ) -> String {
        if self.find(key).is_some() {
            return self.format(key, args);
        }
        if self.tables.values().any(|t| t.entries.contains_key(&key)) {
            self.missing.borrow_mut().insert(key);
        }
        let mut text = String::new();
        english.format_into(&self.cldr, args, false, &mut text);
        text
    }

    /// The source id of a key in any table, or its hash in hex when no table knows it.
    pub(crate) fn id_text(&self, key: LocKey) -> String {
        self.tables
            .values()
            .find_map(|t| t.id_of(key).map(String::from))
            .unwrap_or_else(|| format!("{:016x}", key.0))
    }

    /// Records a formatted string for the audit that is running; `false` when none is.
    fn record_use(&self, key: LocKey, text: &str, missing: bool, undefined: bool) -> bool {
        let mut uses = self.uses.borrow_mut();
        let Some(uses) = uses.as_mut() else {
            return false;
        };
        uses.push(LocUse {
            key,
            text: text.to_string(),
            missing,
            undefined,
        });
        true
    }

    /// Starts an audit in `locale` (the current one for `None`): strings are recorded instead
    /// of reported missing until [`Self::end_audit`] puts the locale back. An error changes
    /// nothing.
    pub(crate) fn begin_audit(&mut self, locale: Option<&str>) -> Result<SavedLocale, UiError> {
        let mut saved = SavedLocale {
            current: self.current.clone(),
            chain: self.chain.clone(),
            cldr: None,
            revision: self.revision,
        };
        if let Some(locale) = locale {
            let cldr = std::mem::take(&mut self.cldr);
            let switched = self.set_locale(locale);
            if self.revision == saved.revision {
                self.cldr = cldr;
                switched?;
            } else {
                saved.cldr = Some(cldr);
            }
        }
        *self.uses.borrow_mut() = Some(Vec::new());
        Ok(saved)
    }

    /// The strings formatted since the last call.
    pub(crate) fn take_uses(&self) -> Vec<LocUse> {
        self.uses
            .borrow_mut()
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    pub(crate) fn end_audit(&mut self, saved: SavedLocale) {
        *self.uses.borrow_mut() = None;
        self.current = saved.current;
        self.chain = saved.chain;
        self.revision = saved.revision;
        if let Some(cldr) = saved.cldr {
            self.cldr = cldr;
        }
    }

    /// `value` with exactly `decimals` fraction digits, in the current locale's digits and
    /// grouping: for a number shown with no message around it.
    pub fn number(&self, value: f64, decimals: u8) -> String {
        let mut text = format!("{value:.prec$}", prec = usize::from(decimals));
        if text.starts_with('-') && !text.contains(|c| matches!(c, '1'..='9')) {
            text.remove(0);
        }
        mf2::NumberData::format_number(&self.cldr, &text, true).unwrap_or(text)
    }

    /// Text for a key with no arguments.
    pub fn get(&self, key: LocKey) -> String {
        self.format(key, &[])
    }

    /// Keys looked up but not found (or found only in the fallback, or missing an argument)
    /// since the last call.
    pub fn take_missing(&self) -> Vec<LocKey> {
        std::mem::take(&mut *self.missing.borrow_mut())
            .into_iter()
            .collect()
    }

    /// Keys the fallback table has and `locale` lacks, by id (the hash in hex for a key whose
    /// id no table knows, as in a table cooked without ids).
    pub fn audit(&self, locale: &str) -> Vec<String> {
        let tag = normalise_locale(locale).unwrap_or_else(|| locale.to_string());
        let (Some(table), Some(reference)) = (
            self.tables.get(&tag),
            self.fallback.as_ref().and_then(|f| self.tables.get(f)),
        ) else {
            return Vec::new();
        };
        let mut missing: Vec<String> = reference
            .entries
            .keys()
            .filter(|key| table.get(**key).is_none())
            .map(|key| self.id_text(*key))
            .collect();
        missing.sort();
        missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings() -> Strings {
        let mut s = Strings::new();
        s.add(
            StringTable::from_ron(
                "en",
                r#"{"hud.ammo": "{$ammo}/{$reserve}", "menu.play": "Play", "menu.quit": "Quit"}"#,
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
        let quit = LocKey::from_id("menu.quit");
        assert_eq!(s.get(quit), "Quit");
        assert_eq!(s.audit("fr"), ["hud.ammo", "menu.quit"]);
        let nowhere = LocKey::from_id("menu.nowhere");
        assert!(s.get(nowhere).starts_with('\u{27e6}'));
        // Served from the fallback, `menu.quit` is reported too (UI-11).
        let mut missing = s.take_missing();
        missing.sort();
        let mut expected = vec![quit, nowhere];
        expected.sort();
        assert_eq!(missing, expected);
        assert!(s.set_locale("de").is_err());
        s.set_pseudo(PseudoLoc::Expanded);
        let pseudo = s.get(play);
        assert!(pseudo.starts_with("[Jöüér") && pseudo.chars().count() > "Jouer".len() + 2);
    }
}
