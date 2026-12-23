//! The widget trait and the containers.
//!
//! Widgets hold their own state (a toggle's value, a slider's position) and know how to
//! measure, paint and answer events. Containers ([`Panel`], [`List`], [`Screen`]) have
//! children laid out by flex or grid; the standard leaves (text, buttons, toggles and the rest)
//! are in `euc_ui`.
//! User-facing text is a [`TextSource`]: a localisation key, or raw data such as a number or
//! a player's name. Widgets never hold literal UI copy.

use std::any::Any;

use euc_input::StickPreview;
use euc_reflect::LocKey;

use crate::draw::{DrawCmd, DrawList, ImageId};
use crate::geom::{Color, Rect, Size};
use crate::loc::{LocArg, Strings};
use crate::style::{States, Style, TextAlign};
use crate::text::{FieldState, FontId, TextSystem, FIELD_EM_PX, FIELD_RANGE};

/// Where a widget's text comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum TextSource {
    /// A key looked up in the string tables, with named arguments.
    Loc(LocKey, Vec<(String, LocArg)>),
    /// Data shown as is (a number, a name). Not for UI copy.
    Raw(String),
}

impl TextSource {
    /// A localised string with no arguments, from its namespaced id.
    pub fn key(id: &str) -> Self {
        Self::Loc(LocKey::from_id(id), Vec::new())
    }

    /// The text in the current locale.
    pub fn resolve(&self, strings: &Strings) -> String {
        match self {
            TextSource::Raw(text) => text.clone(),
            TextSource::Loc(key, args) => {
                let args: Vec<(&str, LocArg)> =
                    args.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                strings.format(*key, &args)
            }
        }
    }

    /// The key, when the text is localised.
    pub fn loc_key(&self) -> Option<LocKey> {
        match self {
            TextSource::Loc(key, _) => Some(*key),
            TextSource::Raw(_) => None,
        }
    }
}

impl From<LocKey> for TextSource {
    fn from(key: LocKey) -> Self {
        Self::Loc(key, Vec::new())
    }
}

/// A value written to a widget property by code or by a binding.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Text(TextSource),
    Bool(bool),
    Float(f32),
    Int(i64),
    Color(Color),
    Stick(StickPreview),
    Image(ImageId),
    /// List data for the mission HUD widgets.
    Hud(crate::hud_data::HudData),
}

/// What happened to a widget, in its own terms.
#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    /// Accept on the focused widget, or a click released over it.
    Activate,
    /// Left (-1) or right (+1) while focused.
    Adjust(i32),
    /// The pointer went down or moved while held, at an absolute position.
    Pointer { x: f32, y: f32 },
    /// Text editing, for a widget that [`Widget::accepts_text`] and has focus.
    Text(TextEdit),
    /// A screen reader set a numeric value (UI-12). A slider clamps and snaps it to its step;
    /// other widgets ignore it.
    SetValue(f32),
}

/// One text editing step, from typed characters, the IME or editing keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextEdit {
    /// Typed or committed text: replaces the selection.
    Insert(String),
    /// The IME's composition, shown at the caret until it commits; empty clears it. The
    /// cursor is a byte range in `text`.
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    /// An editing key. With `select` (Shift held) a caret move extends the selection.
    Key { key: EditKey, select: bool },
}

/// The keys a text field acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    SelectAll,
    /// The tree copies the selection to its clipboard.
    Copy,
    /// Copy, then delete the selection.
    Cut,
    /// The tree inserts its clipboard.
    Paste,
}

/// A widget's answer to an event.
#[derive(Clone, Debug, PartialEq)]
pub enum EventResult {
    Ignored,
    /// Used, nothing to report.
    Handled,
    /// A button was activated.
    Activated,
    /// The widget's value changed to this.
    Changed(PropValue),
}

/// What a widget did in [`Widget::advance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// Nothing moves: the tree leaves the widget alone until a property or event changes it.
    Still,
    /// It moved and has further to go.
    Moving,
    /// It got where it was going on this step: the tree sends `UiAction::Finished`.
    Ended,
}

/// Screen-reader roles and nodes live in `euc_platform::a11y` with the rest of the accessibility
/// tree (UI-12); they are re-exported here at their old paths.
pub use euc_platform::a11y::{A11yLive, A11yRange, A11yRole, AccessibilityNode};

/// What a widget gets when it is measured.
pub struct MeasureCx<'a> {
    pub text: &'a mut TextSystem,
    pub strings: &'a Strings,
    pub style: &'a Style,
    /// UI scale (`ui.scale` times the display scale).
    pub scale: f32,
}

impl MeasureCx<'_> {
    /// The font the style's `font-family` and `font-weight` pick (`None` is the chain's head).
    pub fn font(&self) -> Option<FontId> {
        self.text
            .find_font(&self.style.font_family, self.style.font_weight)
    }

    /// The size of `text` at the style's font size, wrapped to `max_width`.
    pub fn text_size(&mut self, text: &TextSource, max_width: Option<f32>) -> Size {
        let size = self.style.font_size * self.scale;
        self.text_size_px(text, max_width, size)
    }

    /// The size of `text` at `size_px` pixels, wrapped to `max_width`.
    pub fn text_size_px(
        &mut self,
        text: &TextSource,
        max_width: Option<f32>,
        size_px: f32,
    ) -> Size {
        let resolved = text.resolve(self.strings);
        let font = self.font();
        let layout = self
            .text
            .layout_in(font, &resolved, size_px, max_width, TextAlign::Start);
        Size {
            w: layout.width.ceil(),
            h: layout
                .height
                .max(self.text.line_height_in(font, size_px))
                .ceil(),
        }
    }
}

/// What a widget gets when it is painted.
pub struct PaintCx<'a> {
    pub list: &'a mut DrawList,
    pub text: &'a mut TextSystem,
    pub strings: &'a Strings,
    pub style: &'a Style,
    pub states: States,
    /// The border box.
    pub rect: Rect,
    /// The box inside padding and border.
    pub content: Rect,
    pub scale: f32,
}

impl PaintCx<'_> {
    /// The font the style's `font-family` and `font-weight` pick (`None` is the chain's head).
    pub fn font(&self) -> Option<FontId> {
        self.text
            .find_font(&self.style.font_family, self.style.font_weight)
    }

    /// Lays `text` out in the style's font.
    pub fn layout(
        &mut self,
        text: &str,
        size_px: f32,
        max_width: Option<f32>,
        align: TextAlign,
    ) -> std::rc::Rc<crate::text::TextLayout> {
        let font = self.font();
        self.text.layout_in(font, text, size_px, max_width, align)
    }

    /// The line height of the style's font at `size_px`.
    pub fn line_height(&self, size_px: f32) -> f32 {
        self.text.line_height_in(self.font(), size_px)
    }

    /// The style's box shadow, then its background, corner radius and border over the whole
    /// box.
    pub fn background(&mut self) {
        let s = self.style;
        if let Some(shadow) = s.box_shadow.filter(|b| b.color.a > 0.0 && s.opacity > 0.0) {
            let k = self.scale;
            let spread = shadow.spread * k;
            let rect = Rect::new(
                self.rect.x + shadow.dx * k - spread,
                self.rect.y + shadow.dy * k - spread,
                self.rect.w + spread * 2.0,
                self.rect.h + spread * 2.0,
            );
            if !rect.is_empty() {
                self.list.push(DrawCmd::BoxShadow {
                    rect,
                    radius: (s.radius * k + spread).max(0.0),
                    blur: shadow.blur * k,
                    color: shadow.color.with_alpha(shadow.color.a * s.opacity),
                });
            }
        }
        let fill = s.background.with_alpha(s.background.a * s.opacity);
        self.list.rounded(
            self.rect,
            s.radius * self.scale,
            fill,
            s.border_width * self.scale,
            s.border_color.faded(s.opacity),
        );
    }

    /// Draws `text` inside `area`, vertically centred, aligned by `align`, wrapped to the
    /// area's width when `wrap` is set. Returns the drawn width.
    pub fn label(&mut self, text: &TextSource, area: Rect, align: TextAlign, wrap: bool) -> f32 {
        let resolved = text.resolve(self.strings);
        self.raw_text(&resolved, area, align, wrap, self.style.color)
    }

    /// Draws a plain string. Used for symbols and data, never UI copy.
    pub fn raw_text(
        &mut self,
        text: &str,
        area: Rect,
        align: TextAlign,
        wrap: bool,
        color: Color,
    ) -> f32 {
        let size = self.style.font_size * self.scale;
        self.text_px(text, area, align, wrap, color, size)
    }

    /// Draws a resolved string at `size` pixels in the style's font, under the style's
    /// `text-shadow` when it has one. The shadow fades with the text's alpha. Returns the drawn
    /// width.
    pub fn text_px(
        &mut self,
        text: &str,
        area: Rect,
        align: TextAlign,
        wrap: bool,
        color: Color,
        size: f32,
    ) -> f32 {
        let max = Some(area.w.max(1.0));
        let layout = self.layout(text, size, if wrap { max } else { None }, align);
        if self.text.probe_text(text, area, &layout, wrap) {
            return layout.width;
        }
        let color = color.with_alpha(color.a * self.style.opacity);
        let top = if wrap {
            area.y
        } else {
            area.y + ((area.h - layout.height) * 0.5).max(0.0)
        };
        let shadow = self
            .style
            .text_shadow
            .filter(|s| s.color.a > 0.0 && color.a > 0.0);
        let first = self.list.len();
        // A run swaps to fields in one frame: while any field it needs is being made on a job,
        // every glyph of it draws from hinted bitmaps (UI-18).
        let rendering = self.style.text_rendering;
        let mut fields = true;
        for glyph in layout.lines.iter().flat_map(|l| &l.glyphs) {
            if self.text.uses_field(glyph.font, size, rendering)
                && self.text.request_field(glyph.font, glyph.id) == FieldState::Pending
            {
                fields = false;
            }
        }
        if !fields {
            self.text.note_awaiting();
        }
        for line in &layout.lines {
            let start = match align {
                _ if wrap => area.x + line.offset,
                TextAlign::Start => area.x,
                TextAlign::Center => area.x + (area.w - line.width) * 0.5,
                TextAlign::End => area.right() - line.width,
            };
            let baseline = (top + line.baseline).round();
            for glyph in &line.glyphs {
                // A distance-field glyph keeps its fractional pen position and scales its
                // field's box from the field's em size.
                if fields
                    && self.text.uses_field(glyph.font, size, rendering)
                    && let FieldState::Ready(entry) = self.text.request_field(glyph.font, glyph.id)
                {
                    let k = size / FIELD_EM_PX;
                    let x = start + glyph.x + entry.left as f32 * k;
                    let y = baseline + glyph.dy - entry.top as f32 * k;
                    self.list.push(DrawCmd::FieldGlyph {
                        rect: Rect::new(x, y, entry.w as f32 * k, entry.h as f32 * k),
                        page: entry.page,
                        uv: Rect::new(
                            entry.x as f32,
                            entry.y as f32,
                            entry.w as f32,
                            entry.h as f32,
                        ),
                        color,
                        range: FIELD_RANGE,
                        blur: 0.0,
                    });
                    continue;
                }
                let Some(entry) = self.text.glyph(glyph.font, glyph.id, size) else {
                    continue;
                };
                let x = (start + glyph.x).round() + entry.left as f32;
                let y = baseline + glyph.dy - entry.top as f32;
                self.list.push(DrawCmd::Glyph {
                    rect: Rect::new(x, y, entry.w as f32, entry.h as f32),
                    page: entry.page,
                    uv: Rect::new(
                        entry.x as f32,
                        entry.y as f32,
                        entry.w as f32,
                        entry.h as f32,
                    ),
                    color,
                });
            }
        }
        if let Some(s) = shadow {
            // Every shadow goes under every glyph of the run, so no shadow darkens a neighbour.
            let (dx, dy) = ((s.dx * self.scale).round(), (s.dy * self.scale).round());
            let blur = s.blur * self.scale;
            let shade = s.color.with_alpha(s.color.a * color.a);
            let shadows: Vec<DrawCmd> = self.list.cmds[first..]
                .iter()
                .filter_map(|cmd| match cmd {
                    DrawCmd::Glyph { rect, page, uv, .. } if blur > 0.0 => {
                        Some(DrawCmd::GlyphShadow {
                            rect: rect.translate(dx, dy),
                            page: *page,
                            uv: *uv,
                            color: shade,
                            blur,
                        })
                    }
                    DrawCmd::Glyph { rect, page, uv, .. } => Some(DrawCmd::Glyph {
                        rect: rect.translate(dx, dy),
                        page: *page,
                        uv: *uv,
                        color: shade,
                    }),
                    DrawCmd::FieldGlyph {
                        rect,
                        page,
                        uv,
                        range,
                        ..
                    } => Some(DrawCmd::FieldGlyph {
                        rect: rect.translate(dx, dy),
                        page: *page,
                        uv: *uv,
                        color: shade,
                        range: *range,
                        blur: blur.max(0.0),
                    }),
                    _ => None,
                })
                .collect();
            self.list.cmds.splice(first..first, shadows);
        }
        layout.width
    }
}

/// A UI element.
pub trait Widget: Any {
    /// The style sheet type selector, such as `Button`.
    fn type_name(&self) -> &'static str;

    /// Intrinsic content size for a leaf, given the width it must fit when known.
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        let _ = (cx, max_width);
        Size { w: 0.0, h: 0.0 }
    }

    /// Adds the widget's own draw commands. Children paint after it.
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
    }

    /// Answers an event. `content` is the box inside padding and border; `scale` the UI scale.
    fn event(&mut self, ev: &UiEvent, content: Rect, scale: f32) -> EventResult {
        let _ = (ev, content, scale);
        EventResult::Ignored
    }

    /// Moves the widget's own animation on by `dt` seconds (UI-43). The tree asks once, with a
    /// `dt` of 0, in the update after the widget is inserted, given a property or sent an
    /// event, and then in each [`crate::UiTree::advance`] while the answer is
    /// [`Motion::Moving`]. With `reduced_motion` it should go straight to its end. It cannot
    /// change the widget's measured size.
    fn advance(&mut self, dt: f32, reduced_motion: bool) -> Motion {
        let _ = (dt, reduced_motion);
        Motion::Still
    }

    fn focusable(&self) -> bool {
        false
    }

    /// True for widgets that lay out children.
    fn is_container(&self) -> bool {
        false
    }

    /// Sets a property by name. Returns whether layout may have changed.
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        let _ = (name, value);
        false
    }

    fn role(&self) -> A11yRole {
        A11yRole::Group
    }

    /// The label or text, when the widget has one.
    fn label(&self) -> Option<&TextSource> {
        None
    }

    /// The value for screen readers and tests.
    fn value(&self) -> Option<String> {
        None
    }

    fn checked(&self) -> Option<bool> {
        None
    }

    /// The numeric value and its range, for screen readers: sliders and meters.
    fn range(&self) -> Option<A11yRange> {
        None
    }

    /// How a screen reader announces changes: toasts and subtitles are polite live regions.
    fn live(&self) -> A11yLive {
        A11yLive::Off
    }

    /// True when the widget's text is already heard, as a subtitle's line is: menu narration
    /// leaves it out (UI-31). Screen readers still read it.
    fn spoken(&self) -> bool {
        false
    }

    /// True for a text field: while it has focus the tree sends it [`UiEvent::Text`].
    fn accepts_text(&self) -> bool {
        false
    }

    /// The selected text, for copy and cut.
    fn selected_text(&self) -> Option<String> {
        None
    }

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

macro_rules! any_impl {
    () => {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    };
}

/// A box that lays out children. Use classes for its look.
#[derive(Clone, Debug, Default)]
pub struct Panel;

impl Widget for Panel {
    fn type_name(&self) -> &'static str {
        "Panel"
    }
    fn is_container(&self) -> bool {
        true
    }
    any_impl!();
}

/// The root of a screen. Fills the viewport.
#[derive(Clone, Debug, Default)]
pub struct Screen;

impl Widget for Screen {
    fn type_name(&self) -> &'static str {
        "Screen"
    }
    fn is_container(&self) -> bool {
        true
    }
    fn role(&self) -> A11yRole {
        A11yRole::Screen
    }
    any_impl!();
}

/// A column of children that clips and scrolls to keep the focused child visible.
#[derive(Clone, Debug, Default)]
pub struct List;

impl Widget for List {
    fn type_name(&self) -> &'static str {
        "List"
    }
    fn is_container(&self) -> bool {
        true
    }
    fn role(&self) -> A11yRole {
        A11yRole::List
    }
    any_impl!();
}
