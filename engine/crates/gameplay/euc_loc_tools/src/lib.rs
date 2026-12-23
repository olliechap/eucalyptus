//! `euc_loc_tools`: the build's side of localisation (UI-34). It reads a game's string tables
//! from their folders ([`read_strings`]), cooks them to one `.mloc` a locale with the language
//! list `locales.ron` ([`cook()`]) and writes the result ([`write()`]). `xtask loc-check` and
//! `xtask loc-cook` are its commands. Nothing here ships in a game: `euc_ui_core` reads what it
//! writes.

#![forbid(unsafe_code)]

mod cook;
mod files;

pub use cook::{
    cook, write, CookError, CookInput, CookOutput, CookedFile, WriteReport, LOCALES_FILE, NAME_ID,
};
pub use files::{read_strings, LocaleFiles, ReadError, SourceFile};
