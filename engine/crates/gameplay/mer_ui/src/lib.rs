//! `mer_ui`: the game UI runtime.
//!
//! A retained widget tree ([`UiTree`]) with style sheets, flex and grid layout (taffy),
//! shaped text with a glyph atlas (swash), signals that update only the widgets bound to
//! them, spatial controller navigation with explicit overrides, pointer input, a screen
//! stack (HUD, menus, modals) and string tables keyed by [`LocKey`].
//!
//! A frame produces a [`DrawList`] of boxes, rounded boxes, images, glyph quads with atlas
//! UVs and clip rectangles. This crate does not depend on the renderer: a render feature
//! draws the list, and [`Canvas`] rasterises it on the CPU for tests and tools.
//!
//! ```text
//! signals changed -> bound widgets only -> style -> layout (dirty) -> paint (dirty nodes)
//! ```

#![forbid(unsafe_code)]

mod bridge;
mod draw;
mod geom;
mod loc;
mod raster;
mod reactive;
mod style;
mod text;
mod tree;
mod widgets;

pub use bridge::{
    menu_context, ui_actions, UiInputBridge, MENU_CONTEXT, MENU_PRIORITY, UI_ACCEPT, UI_BACK,
    UI_NAVIGATE, UI_POINT,
};
pub use draw::{DrawCmd, DrawList, ImageId, ImageStore, UiImage};
pub use geom::{Color, Dir, Edges, Rect, Size};
pub use loc::{LocArg, PseudoLoc, StringTable, Strings, LOCALE_KEY};
pub use mer_reflect::LocKey;
pub use raster::Canvas;
pub use reactive::{EffectId, Memo, ReactiveCx, Signal};
pub use style::{
    Align, Display, FlexDirection, Justify, Length, States, Style, StyleDiagnostic, StyleSheet,
    StyleTarget, TextAlign, Track, DEFAULT_THEME,
};
pub use text::{
    AtlasGlyph, AtlasPage, FontId, GlyphAtlas, PlacedGlyph, TextLayout, TextLine, TextSystem,
    ATLAS_PAGE,
};
pub use tree::{
    nav_score, ScreenId, ScreenLayer, UiAction, UiCommand, UiFrameInput, UiFrameOutput, UiNodeId,
    UiRootDesc, UiStats, UiTree,
};
pub use widgets::{
    A11yRole, AccessibilityNode, Button, Choice, EventResult, Image, List, MeasureCx, PaintCx,
    Panel, ProgressBar, PropValue, Screen, Slider, StickView, Text, TextSource, Toggle, UiEvent,
    Widget,
};

/// The UI scale setting.
pub const SCALE_KEY: &str = "ui.scale";

/// Errors at the crate boundary.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum UiError {
    #[error("string table: {0}")]
    Strings(String),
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
}

/// The live `ui.*` settings the runtime reads.
#[derive(Clone, Debug, PartialEq)]
pub struct UiSettings {
    /// `ui.locale`; empty means the system locale (the fallback table).
    pub locale: String,
    /// `ui.scale`, clamped to 0.5..=2.0.
    pub scale: f32,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            locale: String::new(),
            scale: 1.0,
        }
    }
}

impl UiSettings {
    /// Reads the settings through a lookup by key (a cvar registry or a settings document).
    pub fn from_settings(
        get: impl Fn(&str) -> Option<mer_reflect::settings::SettingValue>,
    ) -> Self {
        let mut s = Self::default();
        if let Some(v) = get(LOCALE_KEY).and_then(|v| v.as_str().map(str::to_string)) {
            s.locale = v;
        }
        if let Some(v) = get(SCALE_KEY).and_then(|v| v.as_f64()) {
            s.scale = (v as f32).clamp(0.5, 2.0);
        }
        s
    }

    /// Applies the settings to a tree: the scale (times the display's own `display_scale`)
    /// and the locale. An unknown locale is an error and leaves the locale unchanged.
    pub fn apply(&self, ui: &mut UiTree, display_scale: f32) -> Result<(), UiError> {
        let d = ui.desc();
        ui.set_viewport(d.width, d.height, self.scale * display_scale.max(0.1));
        ui.strings_mut().set_locale(&self.locale)
    }
}

/// Phase 1 menu model: a title and items with a wrapping selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<String>,
    pub selected: usize,
}

impl Menu {
    pub fn new(title: impl Into<String>, items: Vec<String>) -> Self {
        Self {
            title: title.into(),
            items,
            selected: 0,
        }
    }

    pub fn move_selection(&mut self, delta: i32) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as i32;
        self.selected = (self.selected as i32 + delta).rem_euclid(len) as usize;
    }

    pub fn selected_label(&self) -> Option<&str> {
        self.items.get(self.selected).map(String::as_str)
    }
}

/// Phase 1 HUD value: a key and a fallback text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudValue {
    pub key: String,
    pub text: String,
}

/// Phase 1 string bindings for HUD values. New code binds signals with [`UiTree::bind`].
#[derive(Clone, Debug, Default)]
pub struct Bindings {
    values: std::collections::BTreeMap<String, String>,
}

impl Bindings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.values.insert(key.into(), value.into());
    }

    /// The bound string when `hud.key` is set, otherwise the value's own text.
    pub fn resolve(&self, hud: &HudValue) -> String {
        self.values
            .get(&hud.key)
            .cloned()
            .unwrap_or_else(|| hud.text.clone())
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn menu_wraps_and_hud_binds_a_value() {
        let mut menu = Menu::new("Pause", vec!["Resume".into(), "Leave".into()]);
        menu.move_selection(-1);
        assert_eq!(menu.selected_label(), Some("Leave"));
        let hud = HudValue {
            key: "height".into(),
            text: "12".into(),
        };
        let mut bindings = Bindings::new();
        assert_eq!(bindings.resolve(&hud), "12");
        bindings.set("height", "40");
        assert_eq!(bindings.resolve(&hud), "40");
    }

    #[test]
    fn settings_read_by_key() {
        let s = UiSettings::from_settings(|k| match k {
            "ui.scale" => Some(mer_reflect::settings::SettingValue::Float(3.0)),
            "ui.locale" => Some(mer_reflect::settings::SettingValue::Text("fr".into())),
            _ => None,
        });
        assert_eq!(s.scale, 2.0);
        assert_eq!(s.locale, "fr");
    }
}
