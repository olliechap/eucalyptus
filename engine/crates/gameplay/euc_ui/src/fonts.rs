//! The engine's bundled monospace font (UI-22): JetBrains Mono Regular, under the SIL Open Font
//! Licence 1.1, from `engine/content/fonts/` with its licence (`OFL.txt`) beside it.
//!
//! The bytes are built in only with the `mono-font` feature, so a game that does not ask for it
//! carries none of them (about 260 KiB). Added to a tree's text system (`add_mono_font`),
//! it is the font a style's `font-family: monospace` picks, and the default theme's `.mono`
//! class asks for it:
//!
//! ```
//! # #[cfg(feature = "mono-font")]
//! # fn main() -> Result<(), euc_ui::UiError> {
//! use euc_ui::{add_mono_font, UiRootDesc, UiTree};
//!
//! let mut ui = UiTree::new(UiRootDesc { width: 640.0, height: 360.0, scale: 1.0 });
//! let mono = add_mono_font(ui.text_system())?;
//! assert_eq!(ui.text().find_font(&["monospace".into()], None), Some(mono));
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "mono-font"))]
//! # fn main() {}
//! ```
//!
//! A package that links `euc_ui` carries the font's licence in its notices
//! (`engine/licence_texts/ported.ron`).

#[cfg(feature = "mono-font")]
use crate::{FontId, TextSystem, UiError};

/// The family name the monospace font's name table gives, which `font-family` also picks it by.
pub const MONO_FAMILY: &str = "JetBrains Mono";

/// The name `add_mono_font` adds the font under, its file name in `engine/content/fonts/`.
pub const MONO_FONT_FILE: &str = "JetBrainsMono-Regular.ttf";

/// The SPDX id of the monospace font's licence.
pub const MONO_FONT_LICENCE_ID: &str = "OFL-1.1";

/// The monospace font file, JetBrains Mono Regular 2.304 (`mono-font` feature).
#[cfg(feature = "mono-font")]
pub const MONO_FONT: &[u8] = include_bytes!("../../../../content/fonts/JetBrainsMono-Regular.ttf");

/// The monospace font's licence text, with its copyright line (`mono-font` feature).
#[cfg(feature = "mono-font")]
pub const MONO_FONT_LICENCE: &str = include_str!("../../../../content/fonts/OFL.txt");

/// Adds the bundled monospace font to the end of `text`'s fallback chain, under
/// [`MONO_FONT_FILE`] (`mono-font` feature). A style's `font-family: monospace`, or
/// `font-family: "JetBrains Mono"`, then picks it. Added first, it is the chain's head, and all
/// text without a family draws in it.
#[cfg(feature = "mono-font")]
pub fn add_mono_font(text: &mut TextSystem) -> Result<FontId, UiError> {
    text.add_font(MONO_FONT_FILE, MONO_FONT.to_vec())
}
