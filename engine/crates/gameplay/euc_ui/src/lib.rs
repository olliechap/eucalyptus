//! `euc_ui`: the game UI runtime.
//!
//! A retained widget tree ([`UiTree`]) with style sheets, flex and grid layout (taffy),
//! shaped text with a glyph atlas (swash), signals that update only the widgets bound to
//! them, spatial controller navigation with explicit overrides, pointer input, a screen
//! stack (HUD, menus, modals), string tables keyed by [`LocKey`] and HUD widgets ([`Prompt`],
//! [`Meter`], [`RingMeter`], [`Toast`], [`Subtitle`], [`Compass`]) and the mission HUD
//! set ([`Crosshair`], [`HitMarker`], [`DamageIndicator`], [`KillFeed`], [`ObjectiveTracker`],
//! [`Minimap`], [`WorldMarkers`] with [`project_markers`]), numbers that pop out of the world
//! ([`FloatingNumbers`] with [`NumberPops`], UI-41), widgets that move by themselves ([`Counter`],
//! [`Reel`], UI-43), and the drawn touch controls
//! ([`TouchOverlay`], [`TouchUi`] with its "turn your phone" prompt and [`thumb_layout`], UI-23).
//!
//! The `mono-font` feature builds in the engine's monospace font (JetBrains Mono, OFL-1.1),
//! which `add_mono_font` adds and `font-family: monospace` (the theme's `.mono`) picks
//! (UI-22).
//!
//! A frame produces a [`DrawList`] of boxes, rounded boxes, circles, arcs, images, glyph quads
//! with atlas UVs, soft glyph shadows and clip rectangles. [`UiFeature`] draws it on the GPU at the renderer's `Ui`
//! insertion point, after post-processing; [`UiRenderer`] draws it into any texture without
//! the 3D renderer; [`Canvas`] rasterises it on the CPU for tests and tools.
//!
//! ```text
//! signals changed -> bound widgets only -> style -> layout (dirty) -> paint (dirty nodes)
//!   -> draw list -> UiFrameHandle::submit -> UI feature (GPU) after post
//! ```
//!
//! # Showing the UI in a window
//!
//! Each frame the game updates its tree, then hands the frame to the feature through the
//! [`UiFrameHandle`] it kept. Only changed glyph pages and images are copied and uploaded.
//!
//! ```no_run
//! use euc_math::WorldPos;
//! use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
//! use euc_ui::{ReactiveCx, ScreenLayer, UiFeature, UiFrameInput, UiRootDesc, UiTree};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut renderer = Renderer::headless(RendererDesc::default())?;
//! let feature = UiFeature::new();
//! let ui_frame = feature.handle();
//! renderer.add_feature(Box::new(feature))?;
//!
//! let mut ui = UiTree::new(UiRootDesc { width: 1280.0, height: 720.0, scale: 1.0 });
//! let mut cx = ReactiveCx::new();
//! let (_, hud) = ui.push_screen(ScreenLayer::Hud);
//! // Insert widgets under `hud` and bind them to signals here.
//! # let _ = hud;
//! // A window's view targets its swapchain image: `.with_target(ViewTarget::Texture(..))`.
//! let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 1280, 720);
//! loop {
//!     ui.update(&mut cx, &UiFrameInput::default());
//!     ui_frame.submit(&ui);
//!     renderer.render(&FrameInput { views: std::slice::from_ref(&view), time: 0.0 })?;
//! #   break;
//! }
//! # Ok(())
//! # }
//! ```
//!
//! A menu-only screen does not need the 3D renderer. [`UiRenderer::render`] draws the tree
//! straight into a swapchain image:
//!
//! ```no_run
//! # fn frame(
//! #     device: &euc_rhi::Device,
//! #     swapchain: &mut euc_rhi::Swapchain,
//! #     ui: &euc_ui::UiTree,
//! # ) -> Result<(), Box<dyn std::error::Error>> {
//! let mut gpu = euc_ui::UiRenderer::new(device, swapchain.format())?;
//! if let Some(image) = swapchain.acquire()? {
//!     gpu.render(ui, image.texture(), Some(euc_ui::Color::BLACK))?;
//!     swapchain.present(image);
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod bridge;
mod driver;
mod feature;
mod fonts;
mod gpu;
mod hud;
mod keyed;
mod menu;
mod mission;
mod moving;
mod name_entry;
mod pops;
mod sample;
mod session_browser;
mod template;
mod text_field;
mod touch;
mod widgets;

// The tree, signals, layout, styling and text are `euc_ui_core`'s; these names keep the
// `crate::` paths the rest of the crate uses.
use euc_ui_core::{draw, geom, loc, raster, reactive, shape, style, text, tree};

#[cfg(feature = "tools")]
pub use agent_surface::{UiSurface, UI_SCREENS};
pub use euc_ui_core::UiError;
// The accessibility tree, its updates, requests and audit (UI-12).
pub use euc_ui_core::{
    a11y_audit, A11yAction, A11yActions, A11yIssue, A11yIssueKind, A11yLive, A11yNodeId, A11yRange,
    A11yRect, A11yRequest, A11yTracker, A11yUpdate,
};

pub use bridge::{
    menu_context, pointer_context, ui_actions, UiInputBridge, MENU_CONTEXT, MENU_PRIORITY,
    POINTER_CONTEXT, POINTER_PRIORITY, UI_ACCEPT, UI_BACK, UI_NAVIGATE, UI_POINT,
};
pub use draw::{turn, DrawCmd, DrawList, ImageId, ImageStore, Occluder, Placement, UiImage};
pub use driver::{UiDriver, UiKey, UiNodeInfo};
pub use euc_reflect::LocKey;
pub use euc_ui_core::{hud_data, widget};
pub use feature::UiFeature;
#[cfg(feature = "mono-font")]
pub use fonts::{add_mono_font, MONO_FONT, MONO_FONT_LICENCE};
pub use fonts::{MONO_FAMILY, MONO_FONT_FILE, MONO_FONT_LICENCE_ID};
pub use geom::{Color, Dir, Edges, Rect, Size};
pub use gpu::{
    instance_layout, layout_descs, UiDraw, UiFrameHandle, UiRenderError, UiRenderStats, UiRenderer,
    INSTANCE_BYTES,
};
pub use hud::{
    control_label, control_label_for, Compass, CompassMark, Fade, Meter, Prompt, RingMeter,
    Subtitle, SubtitleSettings, Toast, ToastFeed,
};
pub use keyed::KeyedRows;
pub use loc::{
    lint_tables, match_locale, normalise_locale, LocArg, LocError, LocIssue, LocIssueKind,
    LocSeverity, LocaleInfo, LocaleSet, Message, PluralCategory, PseudoLoc, StringEntry,
    StringTable, Strings, LOCALE_KEY,
};
// Menu narration: what is said, and the phrases a game translates (UI-31).
pub use euc_ui_core::{add_narration_strings, MenuNarrator, Utterance, NARRATION_STRINGS};
pub use menu::MenuCursor;
pub use mission::{
    nameplate_size, project_markers, project_markers_measured, Crosshair, CrosshairStyle,
    DamageArc, DamageFeed, DamageIndicator, HitMarker, HitMarkerFeed, HudData, KillEntry, KillFeed,
    KillFeedModel, MapFrame, MapMarker, MapView, MarkerShape, Minimap, Objective, ObjectiveState,
    ObjectiveTracker, Projected, ProjectionDesc, ScreenMarker, WorldMarker, WorldMarkerKind,
    WorldMarkers, CROSSHAIR_COLORS,
};
pub use moving::{Counter, Reel, ReelItem};
pub use name_entry::{EntryKey, EntryPress, NameEntry};
pub use pops::{FloatingNumbers, NumberPops, PopDesc, PopLook, ScreenPop};
pub use raster::Canvas;
pub use reactive::{EffectId, Memo, ReactiveCx, Signal};
pub use sample::{
    sample_bitmap_font, sample_glyph_ink, sample_hud, sample_menu, SAMPLE_GLYPH, SAMPLE_HEIGHT,
    SAMPLE_MENU_BUTTONS, SAMPLE_MENU_STRINGS, SAMPLE_WIDTH,
};
pub use session_browser::{
    add_browser_strings, sample_session_browser, BrowserCommand, BrowserStatus, BrowserStyle,
    LobbyMember, MemberPresence, SessionBrowser, SessionBrowserScreen, SessionFilter, SessionKey,
    SessionRow, SessionSort, BROWSER_BUTTON_STRINGS, BROWSER_STRINGS, BROWSER_STYLE,
    SAMPLE_BROWSER_HEIGHT, SAMPLE_BROWSER_WIDTH,
};
pub use style::{
    Align, Animation, Display, Easing, FlexDirection, Justify, Length, States, Style,
    StyleDiagnostic, StyleSheet, StyleTarget, TextAlign, TextRendering, TextShadow, Track,
    Transition, TransitionProperty, DEFAULT_THEME,
};
pub use template::{
    to_prop, BindKind, BindSource, BoundPath, ExtractStats, RowKey, TemplateA11y, TemplateBinding,
    TemplateEach, TemplateNode, TemplatePart, TemplateProps, TemplateRow, TemplateValue,
    TemplateWhen, UiBindings, UiTemplate, WhenTest, WidgetFactory, MAX_LIVE_NODES,
    MAX_TEMPLATE_DEPTH, MAX_TEMPLATE_NODES, MAX_TEMPLATE_PARTS, TEMPLATE_EXTENSION,
    TEMPLATE_VERSION,
};
pub use text::{
    AtlasGlyph, AtlasPage, BitmapFontDesc, FontId, GlyphAtlas, PlacedGlyph, TextLayout, TextLine,
    TextSystem, ATLAS_PAGE, FIELD_EM_PX, FIELD_MIN_PX, FIELD_RANGE,
};
pub use text_field::{TextField, TextInput};
pub use touch::{
    add_touch_strings, thumb_layout, ThumbLayout, TouchButtonLook, TouchOverlay, TouchUi,
    TurnPhoneIcon, TOUCH_STRINGS, TURN_PROMPT_CLASS,
};
pub use tree::{
    nav_score, LocAudit, LocAuditIssue, LocAuditKind, ScreenId, ScreenLayer, UiAction, UiCommand,
    UiFrameInput, UiFrameOutput, UiNodeId, UiRootDesc, UiStats, UiTree,
};
pub use widgets::{
    A11yRole, AccessibilityNode, Button, Choice, EditKey, EventResult, Image, List, MeasureCx,
    Motion, PaintCx, Panel, ProgressBar, PropValue, Screen, Slider, StickView, Text, TextEdit,
    TextSource, Toggle, UiEvent, Widget,
};

/// The UI scale setting.
pub const SCALE_KEY: &str = "ui.scale";
/// The layout debug view setting.
pub const DEBUG_LAYOUT_KEY: &str = "ui.debug.layout";
/// Screen-reader support (UI-12): read by the client when it opens its window.
pub const SCREEN_READER_KEY: &str = "ui.screen_reader";
/// Menu narration (UI-31): menus read aloud with the system's voice, off by default. The client
/// applies it and the two below when settings change.
pub const NARRATION_KEY: &str = "ui.narration";
/// Menu narration's speed, in percent of the voice's own.
pub const NARRATION_RATE_KEY: &str = "ui.narration_rate";
/// Menu narration's volume, 0 to 100.
pub const NARRATION_VOLUME_KEY: &str = "ui.narration_volume";
/// The reduced-motion accessibility setting.
pub const REDUCED_MOTION_KEY: &str = "ui.reduced_motion";
/// The size at and above which text draws from distance-field glyphs (UI-10).
pub const FIELD_MIN_PX_KEY: &str = "ui.msdf.min_px";
/// Whether a font's printable ASCII fields are made on jobs as it loads (UI-18).
pub const FIELD_PREWARM_KEY: &str = "ui.msdf.prewarm";
/// The pseudo-locale for layout testing (UI-11): `off`, `expanded`; `rtl` reads as `off` until
/// UI-32.
pub const PSEUDO_LOC_KEY: &str = "ui.pseudo_loc";

/// The live `ui.*` settings the runtime reads.
#[derive(Clone, Debug, PartialEq)]
pub struct UiSettings {
    /// `ui.locale`; empty follows the system's preferred languages (UI-36).
    pub locale: String,
    /// `ui.scale`, clamped to 0.5..=2.0.
    pub scale: f32,
    /// `ui.debug.layout`: outline every widget's box.
    pub debug_layout: bool,
    /// `ui.reduced_motion`: style changes take effect without transitions.
    pub reduced_motion: bool,
    /// `ui.msdf.min_px`, clamped to 8..=64: `text-rendering: auto` text at or above this
    /// many pixels draws from distance-field glyphs.
    pub field_min_px: f32,
    /// `ui.msdf.prewarm`: with a job pool, each font's printable ASCII fields are made on jobs
    /// as it loads.
    pub field_prewarm: bool,
    /// `ui.pseudo_loc`: `expanded` accents and lengthens every message's text.
    pub pseudo_loc: PseudoLoc,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            locale: String::new(),
            scale: 1.0,
            debug_layout: false,
            reduced_motion: false,
            field_min_px: FIELD_MIN_PX,
            field_prewarm: true,
            pseudo_loc: PseudoLoc::Off,
        }
    }
}

impl UiSettings {
    /// Reads the settings through a lookup by key (a cvar registry or a settings document).
    pub fn from_settings(
        get: impl Fn(&str) -> Option<euc_reflect::settings::SettingValue>,
    ) -> Self {
        let mut s = Self::default();
        if let Some(v) = get(LOCALE_KEY).and_then(|v| v.as_str().map(str::to_string)) {
            s.locale = v;
        }
        if let Some(v) = get(SCALE_KEY).and_then(|v| v.as_f64()) {
            s.scale = (v as f32).clamp(0.5, 2.0);
        }
        if let Some(v) = get(DEBUG_LAYOUT_KEY).and_then(|v| v.as_bool()) {
            s.debug_layout = v;
        }
        if let Some(v) = get(REDUCED_MOTION_KEY).and_then(|v| v.as_bool()) {
            s.reduced_motion = v;
        }
        if let Some(v) = get(FIELD_MIN_PX_KEY).and_then(|v| v.as_f64()) {
            s.field_min_px = (v as f32).clamp(8.0, 64.0);
        }
        if let Some(v) = get(FIELD_PREWARM_KEY).and_then(|v| v.as_bool()) {
            s.field_prewarm = v;
        }
        if let Some(v) = get(PSEUDO_LOC_KEY).and_then(|v| v.as_str().map(str::to_string)) {
            s.pseudo_loc = match v.as_str() {
                "expanded" => PseudoLoc::Expanded,
                _ => PseudoLoc::Off,
            };
        }
        s
    }

    /// Applies the settings to a tree: the scale (times the display's own `display_scale`),
    /// the layout debug view, reduced motion, the distance-field threshold and prewarm (for
    /// fonts loaded from now on), the pseudo-locale and the locale. A locale with no table in
    /// its CLDR chain is an error and leaves the locale unchanged.
    ///
    /// With `ui.locale` empty, the locale is the first of the system's preferred languages
    /// ([`euc_platform::preferred_locales`]) that a loaded table serves ([`match_locale`]), or
    /// the fallback table when none does, so add the game's tables first. The system is asked on
    /// every call: apply settings when they change, not every frame. A test that must not depend
    /// on the machine's language calls [`Self::apply_with_locales`].
    pub fn apply(&self, ui: &mut UiTree, display_scale: f32) -> Result<(), UiError> {
        let preferred = if self.locale.is_empty() {
            euc_platform::preferred_locales()
        } else {
            Vec::new()
        };
        self.apply_with_locales(ui, display_scale, &preferred)
    }

    /// [`Self::apply`] with the system's preferred languages given: `&[]` is a system that names
    /// none.
    pub fn apply_with_locales(
        &self,
        ui: &mut UiTree,
        display_scale: f32,
        preferred: &[String],
    ) -> Result<(), UiError> {
        let d = ui.desc();
        ui.set_viewport(d.width, d.height, self.scale * display_scale.max(0.1));
        ui.set_debug_layout(self.debug_layout);
        ui.set_reduced_motion(self.reduced_motion);
        ui.set_field_min_px(self.field_min_px);
        ui.set_field_prewarm(self.field_prewarm);
        ui.strings_mut().set_pseudo(self.pseudo_loc);
        let strings = ui.strings_mut();
        if self.locale.is_empty() {
            let tables: Vec<&str> = strings.locales().collect();
            let matched = match_locale(preferred, &tables).unwrap_or_default();
            strings.set_locale(&matched)
        } else {
            strings.set_locale(&self.locale)
        }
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
            "ui.scale" => Some(euc_reflect::settings::SettingValue::Float(3.0)),
            "ui.locale" => Some(euc_reflect::settings::SettingValue::Text("fr".into())),
            "ui.msdf.min_px" => Some(euc_reflect::settings::SettingValue::Int(100)),
            "ui.msdf.prewarm" => Some(euc_reflect::settings::SettingValue::Bool(false)),
            _ => None,
        });
        assert_eq!(s.scale, 2.0);
        assert_eq!(s.locale, "fr");
        assert_eq!(s.field_min_px, 64.0);
        assert!(!s.field_prewarm);
        assert_eq!(UiSettings::default().field_min_px, 24.0);
        assert!(UiSettings::default().field_prewarm);
    }
}
