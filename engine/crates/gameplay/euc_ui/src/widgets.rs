//! The widget trait and the standard widgets.
//!
//! Widgets hold their own state (a toggle's value, a slider's position) and know how to
//! measure, paint and answer events. Containers ([`Panel`], [`List`], [`Screen`]) have
//! children laid out by flex or grid; the others are leaves measured from their text.
//! User-facing text is a [`TextSource`]: a localisation key, or raw data such as a number or
//! a player's name. Widgets never hold literal UI copy.

use std::any::Any;

use euc_input::StickPreview;
use euc_reflect::LocKey;

use crate::draw::{DrawCmd, DrawList, ImageId};
use crate::geom::{Color, Rect, Size};
use crate::loc::{LocArg, Strings};
use crate::style::{States, Style, TextAlign};
use crate::text::{FontId, TextSystem};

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
    Hud(crate::mission::HudData),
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

/// Screen-reader roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yRole {
    Screen,
    Group,
    Text,
    Button,
    CheckBox,
    Slider,
    ComboBox,
    List,
    ProgressBar,
    Image,
}

/// One entry of the accessibility tree, in paint order.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessibilityNode {
    pub role: A11yRole,
    /// The localised name's key, when there is one.
    pub name: Option<LocKey>,
    /// The name in the current locale.
    pub label: String,
    pub value: Option<String>,
    pub focused: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub bounds: Rect,
}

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

    /// The style's background, corner radius and border over the whole box.
    pub fn background(&mut self) {
        let s = self.style;
        let fill = s.background.with_alpha(s.background.a * s.opacity);
        self.list.rounded(
            self.rect,
            s.radius * self.scale,
            fill,
            s.border_width * self.scale,
            s.border_color,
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
        for line in &layout.lines {
            let start = match align {
                _ if wrap => area.x + line.offset,
                TextAlign::Start => area.x,
                TextAlign::Center => area.x + (area.w - line.width) * 0.5,
                TextAlign::End => area.right() - line.width,
            };
            let baseline = (top + line.baseline).round();
            for glyph in &line.glyphs {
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

/// Text, wrapped to its width.
#[derive(Clone, Debug)]
pub struct Text {
    pub text: TextSource,
}

impl Text {
    pub fn new(text: impl Into<TextSource>) -> Self {
        Self { text: text.into() }
    }
}

impl Widget for Text {
    fn type_name(&self) -> &'static str {
        "Text"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        cx.text_size(&self.text, max_width)
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        let align = cx.style.text_align;
        cx.label(&self.text, area, align, true);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("text", PropValue::Text(text)) => {
                let changed = self.text != text;
                self.text = text;
                changed
            }
            _ => false,
        }
    }
    fn role(&self) -> A11yRole {
        A11yRole::Text
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.text)
    }
    any_impl!();
}

/// A button. Activating it sends a command.
#[derive(Clone, Debug)]
pub struct Button {
    pub label: TextSource,
}

impl Button {
    pub fn new(label: impl Into<TextSource>) -> Self {
        Self {
            label: label.into(),
        }
    }
}

impl Widget for Button {
    fn type_name(&self) -> &'static str {
        "Button"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        cx.text_size(&self.label, max_width)
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        cx.label(&self.label, area, TextAlign::Center, false);
    }
    fn event(&mut self, ev: &UiEvent, _content: Rect, _scale: f32) -> EventResult {
        match ev {
            UiEvent::Activate => EventResult::Activated,
            _ => EventResult::Ignored,
        }
    }
    fn focusable(&self) -> bool {
        true
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("label" | "text", PropValue::Text(text)) => {
                let changed = self.label != text;
                self.label = text;
                changed
            }
            _ => false,
        }
    }
    fn role(&self) -> A11yRole {
        A11yRole::Button
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.label)
    }
    any_impl!();
}

/// An on/off switch with a label.
#[derive(Clone, Debug)]
pub struct Toggle {
    pub label: TextSource,
    pub on: bool,
}

impl Toggle {
    pub fn new(label: impl Into<TextSource>, on: bool) -> Self {
        Self {
            label: label.into(),
            on,
        }
    }
}

impl Widget for Toggle {
    fn type_name(&self) -> &'static str {
        "Toggle"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        let mark = cx.style.font_size * cx.scale;
        let text = cx.text_size(&self.label, max_width.map(|w| (w - mark * 2.0).max(1.0)));
        Size {
            w: text.w + mark * 2.0,
            h: text.h.max(mark),
        }
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let mark = cx.style.font_size * cx.scale;
        let area = cx.content;
        cx.label(&self.label, area, TextAlign::Start, false);
        let r = Rect::new(
            area.right() - mark,
            area.y + (area.h - mark) * 0.5,
            mark,
            mark,
        );
        let accent = cx.style.accent;
        let fill = if self.on { accent } else { Color::TRANSPARENT };
        cx.list
            .rounded(r, mark * 0.2, fill, (2.0 * cx.scale).max(1.0), accent);
    }
    fn event(&mut self, ev: &UiEvent, _content: Rect, _scale: f32) -> EventResult {
        match ev {
            UiEvent::Activate => {
                self.on = !self.on;
                EventResult::Changed(PropValue::Bool(self.on))
            }
            _ => EventResult::Ignored,
        }
    }
    fn focusable(&self) -> bool {
        true
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("value" | "checked", PropValue::Bool(on)) => {
                self.on = on;
                false
            }
            ("label", PropValue::Text(text)) => {
                self.label = text;
                true
            }
            _ => false,
        }
    }
    fn role(&self) -> A11yRole {
        A11yRole::CheckBox
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.label)
    }
    fn checked(&self) -> Option<bool> {
        Some(self.on)
    }
    any_impl!();
}

/// A value between `min` and `max`, moved in `step`s with left and right or by dragging.
#[derive(Clone, Debug)]
pub struct Slider {
    pub label: TextSource,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

/// Track width at scale 1.
const SLIDER_TRACK: f32 = 140.0;

impl Slider {
    pub fn new(label: impl Into<TextSource>, value: f32, min: f32, max: f32, step: f32) -> Self {
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        Self {
            label: label.into(),
            value: value.clamp(min, max),
            min,
            max,
            step: if step > 0.0 { step } else { (max - min) / 20.0 },
        }
    }

    /// The value as 0..1 along the track.
    pub fn fraction(&self) -> f32 {
        if self.max > self.min {
            (self.value - self.min) / (self.max - self.min)
        } else {
            0.0
        }
    }

    fn track(content: Rect, scale: f32) -> Rect {
        let w = (SLIDER_TRACK * scale).min(content.w);
        Rect::new(content.right() - w, content.y, w, content.h)
    }

    fn set(&mut self, value: f32) -> EventResult {
        let mut v = value.clamp(self.min, self.max);
        if self.step > 0.0 {
            v = self.min + ((v - self.min) / self.step).round() * self.step;
            v = v.clamp(self.min, self.max);
        }
        if (v - self.value).abs() < f32::EPSILON {
            return EventResult::Handled;
        }
        self.value = v;
        EventResult::Changed(PropValue::Float(v))
    }
}

impl Widget for Slider {
    fn type_name(&self) -> &'static str {
        "Slider"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        let track = SLIDER_TRACK * cx.scale;
        let gap = cx.style.gap * cx.scale;
        let text = cx.text_size(&self.label, max_width.map(|w| (w - track - gap).max(1.0)));
        Size {
            w: text.w + gap + track,
            h: text.h,
        }
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        cx.label(&self.label, area, TextAlign::Start, false);
        let track = Self::track(area, cx.scale);
        let bar_h = (4.0 * cx.scale).max(2.0);
        let bar = Rect::new(track.x, track.y + (track.h - bar_h) * 0.5, track.w, bar_h);
        cx.list.rounded(
            bar,
            bar_h * 0.5,
            cx.style.color.with_alpha(0.25),
            0.0,
            Color::TRANSPARENT,
        );
        let filled = Rect::new(bar.x, bar.y, bar.w * self.fraction(), bar.h);
        cx.list.rounded(
            filled,
            bar_h * 0.5,
            cx.style.accent,
            0.0,
            Color::TRANSPARENT,
        );
        cx.list.push(DrawCmd::Circle {
            center: (filled.right(), bar.y + bar_h * 0.5),
            radius: 7.0 * cx.scale,
            color: cx.style.color,
            stroke: 0.0,
        });
    }
    fn event(&mut self, ev: &UiEvent, content: Rect, scale: f32) -> EventResult {
        match ev {
            UiEvent::Adjust(d) => self.set(self.value + self.step * *d as f32),
            UiEvent::Pointer { x, .. } => {
                let track = Self::track(content, scale);
                if track.w <= 0.0 {
                    return EventResult::Ignored;
                }
                let t = ((x - track.x) / track.w).clamp(0.0, 1.0);
                self.set(self.min + t * (self.max - self.min))
            }
            UiEvent::Activate => EventResult::Ignored,
        }
    }
    fn focusable(&self) -> bool {
        true
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("value", PropValue::Float(v)) => {
                self.value = v.clamp(self.min, self.max);
                false
            }
            ("label", PropValue::Text(text)) => {
                self.label = text;
                true
            }
            _ => false,
        }
    }
    fn role(&self) -> A11yRole {
        A11yRole::Slider
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.label)
    }
    fn value(&self) -> Option<String> {
        Some(format!("{}", self.value))
    }
    any_impl!();
}

/// One of several options, cycled with left and right (a carousel).
#[derive(Clone, Debug)]
pub struct Choice {
    pub label: TextSource,
    pub options: Vec<TextSource>,
    pub index: usize,
}

impl Choice {
    pub fn new(label: impl Into<TextSource>, options: Vec<TextSource>, index: usize) -> Self {
        let index = index.min(options.len().saturating_sub(1));
        Self {
            label: label.into(),
            options,
            index,
        }
    }

    fn step(&mut self, d: i32) -> EventResult {
        if self.options.is_empty() {
            return EventResult::Ignored;
        }
        let n = self.options.len() as i64;
        self.index = (self.index as i64 + i64::from(d)).rem_euclid(n) as usize;
        EventResult::Changed(PropValue::Int(self.index as i64))
    }
}

/// Arrow symbols drawn around a choice's value. Symbols, not copy.
const CHOICE_ARROWS: (&str, &str) = ("<", ">");

impl Widget for Choice {
    fn type_name(&self) -> &'static str {
        "Choice"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        let gap = cx.style.gap * cx.scale;
        let mut widest: f32 = 0.0;
        for option in &self.options {
            widest = widest.max(cx.text_size(option, None).w);
        }
        let arrows = cx.style.font_size * cx.scale * 2.0;
        let value_w = widest + arrows + gap;
        let text = cx.text_size(&self.label, max_width.map(|w| (w - value_w - gap).max(1.0)));
        Size {
            w: text.w + gap + value_w,
            h: text.h,
        }
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        cx.label(&self.label, area, TextAlign::Start, false);
        let arrow_w = cx.style.font_size * cx.scale;
        let color = cx.style.accent;
        let right = Rect::new(area.right() - arrow_w, area.y, arrow_w, area.h);
        cx.raw_text(CHOICE_ARROWS.1, right, TextAlign::Center, false, color);
        let Some(option) = self.options.get(self.index) else {
            return;
        };
        let value_area = Rect::new(area.x, area.y, area.w - arrow_w, area.h);
        let resolved = option.resolve(cx.strings);
        let fg = cx.style.color;
        let w = cx.raw_text(&resolved, value_area, TextAlign::End, false, fg);
        let left = Rect::new(value_area.right() - w - arrow_w, area.y, arrow_w, area.h);
        cx.raw_text(CHOICE_ARROWS.0, left, TextAlign::Center, false, color);
    }
    fn event(&mut self, ev: &UiEvent, _content: Rect, _scale: f32) -> EventResult {
        match ev {
            UiEvent::Adjust(d) => self.step(*d),
            UiEvent::Activate => self.step(1),
            UiEvent::Pointer { .. } => EventResult::Ignored,
        }
    }
    fn focusable(&self) -> bool {
        true
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("value" | "index", PropValue::Int(i)) => {
                self.index = (i.max(0) as usize).min(self.options.len().saturating_sub(1));
                false
            }
            ("label", PropValue::Text(text)) => {
                self.label = text;
                true
            }
            _ => false,
        }
    }
    fn role(&self) -> A11yRole {
        A11yRole::ComboBox
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.label)
    }
    fn value(&self) -> Option<String> {
        Some(self.index.to_string())
    }
    any_impl!();
}

/// A bar filled to `value` (0..1).
#[derive(Clone, Debug, Default)]
pub struct ProgressBar {
    pub value: f32,
}

impl ProgressBar {
    pub fn new(value: f32) -> Self {
        Self {
            value: value.clamp(0.0, 1.0),
        }
    }
}

impl Widget for ProgressBar {
    fn type_name(&self) -> &'static str {
        "Progress"
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let rect = cx.rect;
        let fill = Rect::new(rect.x, rect.y, rect.w * self.value, rect.h);
        let radius = cx.style.radius * cx.scale;
        cx.list
            .rounded(fill, radius, cx.style.accent, 0.0, Color::TRANSPARENT);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("value", PropValue::Float(v)) = (name, value) {
            self.value = v.clamp(0.0, 1.0);
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::ProgressBar
    }
    fn value(&self) -> Option<String> {
        Some(format!("{:.2}", self.value))
    }
    any_impl!();
}

/// An image from the [`crate::ImageStore`].
#[derive(Clone, Debug)]
pub struct Image {
    pub image: ImageId,
    pub tint: Color,
}

impl Image {
    pub fn new(image: ImageId) -> Self {
        Self {
            image,
            tint: Color::WHITE,
        }
    }
}

impl Widget for Image {
    fn type_name(&self) -> &'static str {
        "Image"
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        cx.list.push(DrawCmd::Image {
            rect: cx.content,
            image: self.image,
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            tint: self.tint.with_alpha(self.tint.a * cx.style.opacity),
        });
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("image", PropValue::Image(id)) => self.image = id,
            ("tint", PropValue::Color(c)) => self.tint = c,
            _ => {}
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    any_impl!();
}

/// A stick's raw and processed positions over its dead zone: the dead-zone visualiser.
///
/// The square is the stick's travel. The inner ring is the inner dead zone, the outer ring
/// where the outer dead zone starts. The hollow dot is the raw position (style `color`), the
/// filled dot the processed one (`accent-color`).
#[derive(Clone, Debug, PartialEq)]
pub struct StickView {
    pub preview: StickPreview,
}

impl StickView {
    pub fn new(preview: StickPreview) -> Self {
        Self { preview }
    }
}

impl Widget for StickView {
    fn type_name(&self) -> &'static str {
        "StickView"
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        let (cx0, cy0) = area.center();
        let half = area.w.min(area.h) * 0.5;
        let line = (1.5 * cx.scale).max(1.0);
        let ring = cx.style.border_color;
        let zone = self.preview.zone;
        cx.list.push(DrawCmd::Circle {
            center: (cx0, cy0),
            radius: half,
            color: ring,
            stroke: line,
        });
        if zone.inner > 0.0 {
            cx.list.push(DrawCmd::Circle {
                center: (cx0, cy0),
                radius: half * zone.inner,
                color: ring,
                stroke: line,
            });
        }
        if zone.outer > 0.0 {
            cx.list.push(DrawCmd::Circle {
                center: (cx0, cy0),
                radius: half * (1.0 - zone.outer),
                color: ring,
                stroke: line,
            });
        }
        let dot = 5.0 * cx.scale;
        let to_screen = |v: euc_math::Vec2| {
            (
                cx0 + v.x.clamp(-1.0, 1.0) * half,
                cy0 - v.y.clamp(-1.0, 1.0) * half,
            )
        };
        cx.list.push(DrawCmd::Circle {
            center: to_screen(self.preview.raw),
            radius: dot,
            color: cx.style.color,
            stroke: line,
        });
        cx.list.push(DrawCmd::Circle {
            center: to_screen(self.preview.processed),
            radius: dot * 0.8,
            color: cx.style.accent,
            stroke: 0.0,
        });
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("stick" | "value", PropValue::Stick(p)) = (name, value) {
            self.preview = p;
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    fn value(&self) -> Option<String> {
        let p = &self.preview;
        Some(format!(
            "{:.2},{:.2} -> {:.2},{:.2}",
            p.raw.x, p.raw.y, p.processed.x, p.processed.y
        ))
    }
    any_impl!();
}
