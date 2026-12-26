//! `euc_ui_core`: the UI's tree, signals, layout, styling and text, with no renderer and no game
//! code, so the editor can share them.
//!
//! A retained widget tree ([`UiTree`]) with style sheets, flex and grid layout (taffy), shaped
//! text and bitmap fonts with a glyph atlas (swash), signals that update only the widgets bound
//! to them ([`ReactiveCx`]), string tables keyed by [`LocKey`], the [`Widget`] trait with the
//! containers, and the [`DrawList`] a frame produces with its CPU reference rasteriser
//! ([`Canvas`]). The accessibility tree ([`UiTree::accessibility_tree`]), its incremental
//! updates ([`A11yTracker`]) and audit ([`a11y_audit`]) are here too (UI-12), and so is what
//! menu narration says ([`MenuNarrator`], UI-31). The standard
//! widgets, the HUD, input and the GPU pass are in `euc_ui`, which re-exports all of this.

#![forbid(unsafe_code)]

pub mod a11y;
mod anim;
pub mod draw;
pub mod field;
pub mod geom;
pub mod hud_data;
pub mod loc;
pub mod narration;
pub mod raster;
pub mod reactive;
pub mod shape;
pub mod style;
pub mod text;
pub mod tree;
pub mod widget;

pub use a11y::{a11y_audit, A11yIssue, A11yIssueKind, A11yTracker};
pub use draw::{turn, DrawCmd, DrawList, ImageId, ImageStore, Occluder, Placement, UiImage};
pub use euc_platform::a11y::{
    A11yAction, A11yActions, A11yLive, A11yNodeId, A11yRange, A11yRect, A11yRequest, A11yUpdate,
};
pub use euc_platform::speech::Utterance;
pub use euc_reflect::LocKey;
pub use geom::{Color, Dir, Edges, Rect, Size};
pub use hud_data::{
    DamageArc, HudData, KillEntry, MapMarker, MapView, MarkerShape, Objective, ObjectiveState,
    ReelItem, ScreenMarker, ScreenPop, TouchButtonLook, WorldMarkerKind,
};
pub use loc::{
    lint_tables, match_locale, normalise_locale, LocArg, LocError, LocIssue, LocIssueKind,
    LocSeverity, LocaleInfo, LocaleSet, Message, PluralCategory, PseudoLoc, StringEntry,
    StringTable, Strings, LOCALE_KEY,
};
pub use narration::{add_narration_strings, MenuNarrator, NARRATION_STRINGS};
pub use raster::Canvas;
pub use reactive::{EffectId, Memo, ReactiveCx, Signal};
pub use style::{
    Align, Animation, BoxShadow, Display, Easing, FlexDirection, Justify, Length, States, Style,
    StyleDiagnostic, StyleSheet, StyleTarget, TextAlign, TextRendering, TextShadow, Track,
    Transition, TransitionProperty, DEFAULT_THEME,
};
pub use text::{
    AtlasGlyph, AtlasPage, BitmapFontDesc, FieldState, FieldStats, FontId, GlyphAtlas, PlacedGlyph,
    TextLayout, TextLine, TextSystem, ATLAS_PAGE, FIELD_EM_PX, FIELD_JOB, FIELD_MIN_PX,
    FIELD_RANGE,
};
pub use tree::{
    nav_score, LocAudit, LocAuditIssue, LocAuditKind, ScreenId, ScreenLayer, UiAction, UiCommand,
    UiFrameInput, UiFrameOutput, UiNodeId, UiRootDesc, UiStats, UiTree,
};
pub use widget::{
    A11yRole, AccessibilityNode, EditKey, EventResult, List, MeasureCx, Motion, PaintCx, Panel,
    PropValue, Screen, TextEdit, TextSource, UiEvent, Widget,
};

/// Errors at the crate boundary.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum UiError {
    #[error("string table: {0}")]
    Strings(String),
    /// A string that is not a valid message (UI-11's MessageFormat 2 subset).
    #[error("string {id}: {error}")]
    Loc { id: String, error: LocError },
    /// A cooked string table (`.mloc`) that cannot be written or read; the text says why.
    #[error("cooked string table: {0}")]
    CookedTable(String),
    #[error("no string table for locale {0}")]
    UnknownLocale(String),
    #[error("font: {0}")]
    Font(String),
    #[error("style sheet: {0}")]
    Style(String),
    #[error("layout: {0}")]
    Layout(String),
    #[error("the node was removed")]
    DeadNode,
    #[error("{0} cannot hold children")]
    NotAContainer(&'static str),
    #[error("template: {0}")]
    Template(String),
    #[error("binding type mismatch at {path}: expected {expected}, schema has {found}")]
    BindingType {
        path: String,
        expected: &'static str,
        found: String,
    },
}
