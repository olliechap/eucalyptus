//! The languages a game ships, and loading one of them at a time (UI-34). `xtask loc-cook` writes
//! the list, `locales.ron`, beside the cooked tables; a language menu shows it, and
//! [`LocaleSet::switch`] reads only the tables the chosen language needs and the source.

use serde::Deserialize;

use super::{normalise_locale, tables_for, StringTable, Strings};
use crate::UiError;

/// One language of a [`LocaleSet`].
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocaleInfo {
    /// The normalised BCP-47 tag; the table is `<tag>.mloc`.
    pub tag: String,
    /// The language's own name for itself, for a language menu.
    pub name: String,
    /// How many strings its table holds.
    pub strings: u32,
    /// The size of its table in bytes, before the package compresses it.
    pub bytes: u32,
}

/// The languages a game has cooked tables for: `locales.ron`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleSet {
    source: String,
    locales: Vec<LocaleInfo>,
}

/// `locales.ron` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalesFile {
    source: String,
    locales: Vec<LocaleInfo>,
}

impl LocaleSet {
    /// Reads `locales.ron`: `(source: "en", locales: [(tag: "en", name: "English", strings: 512,
    /// bytes: 30210), …])`. Tags are normalised. An error when one is not valid or is listed
    /// twice, or the source is not in the list.
    pub fn from_ron(text: &str) -> Result<Self, UiError> {
        let bad = |what: String| UiError::Strings(format!("locales: {what}"));
        let LocalesFile {
            source,
            mut locales,
        } = euc_reflect::from_ron(text).map_err(|err| bad(err.to_string()))?;
        let normal =
            |tag: &str| normalise_locale(tag).ok_or_else(|| bad(format!("{tag:?} is not a tag")));
        let source = normal(&source)?;
        for at in 0..locales.len() {
            let tag = normal(&locales[at].tag)?;
            if locales[..at].iter().any(|l| l.tag == tag) {
                return Err(bad(format!("{tag} is listed twice")));
            }
            locales[at].tag = tag;
        }
        if !locales.iter().any(|l| l.tag == source) {
            return Err(bad(format!("the source {source} is not listed")));
        }
        Ok(Self { source, locales })
    }

    /// The source language's tag: the fallback, and the one an empty locale means.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Every language, in the file's order.
    pub fn locales(&self) -> &[LocaleInfo] {
        &self.locales
    }

    /// Loads the tables `wanted` needs and switches to it: the source's (the fallback, so it
    /// always stays loaded), its own and those of its CLDR parents (`fr-CA` reads `fr`). `read`
    /// is given a file name, `<tag>.mloc`, the source's first, and only for tables not loaded
    /// yet. An empty `wanted` is the source language.
    ///
    /// It is all or nothing. Once every read has succeeded the tables are added, the locale is
    /// set and the set's other tables are unloaded: `Ok(true)`. When a read fails or a file is
    /// not that locale's table, that first error is returned and `strings` is as it was, so with
    /// a read that is still pending (a browser's fetch) the caller keeps the old language and
    /// calls again on a later frame. Every read is asked for before an error is returned, so
    /// pending ones run together. `Ok(false)` means the language was already current.
    /// [`UiError::UnknownLocale`] means the set has no table `wanted` reads.
    ///
    /// To follow the system's language, choose `wanted` with [`super::match_locale`] over this
    /// set's tags, not over [`Strings::locales`], which lists only what is loaded.
    pub fn switch<E: From<UiError>>(
        &self,
        strings: &mut Strings,
        wanted: &str,
        read: &mut dyn FnMut(&str) -> Result<Vec<u8>, E>,
    ) -> Result<bool, E> {
        let tag = if wanted.is_empty() {
            self.source.clone()
        } else {
            normalise_locale(wanted).ok_or_else(|| UiError::UnknownLocale(wanted.to_string()))?
        };
        let tags: Vec<&str> = self.locales.iter().map(|l| l.tag.as_str()).collect();
        let chain = tables_for(&tag, &tags);
        if chain.is_empty() {
            return Err(UiError::UnknownLocale(tag).into());
        }
        let mut needed = vec![self.source.clone()];
        needed.extend(chain.into_iter().filter(|t| *t != self.source));

        let missing: Vec<&String> = needed
            .iter()
            .filter(|t| !strings.tables.contains_key(*t))
            .collect();
        let is_fallback = strings.fallback.as_ref() == Some(&self.source);
        if missing.is_empty() && is_fallback && strings.current == tag {
            return Ok(false);
        }

        let reads: Vec<Result<Vec<u8>, E>> =
            missing.iter().map(|t| read(&format!("{t}.mloc"))).collect();
        let files = reads.into_iter().collect::<Result<Vec<_>, E>>()?;
        let mut tables = Vec::with_capacity(files.len());
        for (tag, bytes) in missing.into_iter().zip(files) {
            let table = StringTable::from_mloc(&bytes)?;
            if table.locale != *tag {
                return Err(UiError::CookedTable(format!(
                    "{tag}.mloc holds the locale {}",
                    table.locale
                ))
                .into());
            }
            tables.push(table);
        }

        // Nothing below fails: `tag` reads at least one table of `needed`, and all are loaded.
        for table in tables {
            strings.add(table);
        }
        if strings.fallback.as_ref() != Some(&self.source) {
            strings.set_fallback(&self.source);
        }
        strings.set_locale(&tag)?;
        for tag in tags {
            if !needed.iter().any(|n| n == tag) {
                strings.remove(tag);
            }
        }
        Ok(true)
    }
}
