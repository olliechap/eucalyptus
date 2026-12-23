//! The standard widgets: text, buttons, toggles, sliders, choices, progress bars, images and the
//! dead-zone view. The trait, the contexts and the containers are in `euc_ui_core`.

use std::any::Any;

use euc_input::StickPreview;

pub use euc_ui_core::widget::{
    A11yLive, A11yRange, A11yRole, AccessibilityNode, EditKey, EventResult, List, MeasureCx,
    Motion, PaintCx, Panel, PropValue, Screen, TextEdit, TextSource, UiEvent, Widget,
};

use crate::draw::{DrawCmd, ImageId};
use crate::geom::{Color, Rect, Size};
use crate::style::TextAlign;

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

/// A 0..1 value as a screen reader's range: progress bars and meters.
pub(crate) fn unit_range(value: f32) -> A11yRange {
    A11yRange {
        value: f64::from(value),
        min: 0.0,
        max: 1.0,
        step: 0.0,
    }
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
        // The label keeps clear of the box, which takes the last two marks of the width.
        let text = Rect::new(area.x, area.y, (area.w - mark * 2.0).max(0.0), area.h);
        cx.label(&self.label, text, TextAlign::Start, false);
        let r = Rect::new(
            area.right() - mark,
            area.y + (area.h - mark) * 0.5,
            mark,
            mark,
        );
        let accent = cx.style.accent.faded(cx.style.opacity);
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
            cx.style.color.with_alpha(0.25 * cx.style.opacity),
            0.0,
            Color::TRANSPARENT,
        );
        let filled = Rect::new(bar.x, bar.y, bar.w * self.fraction(), bar.h);
        cx.list.rounded(
            filled,
            bar_h * 0.5,
            cx.style.accent.faded(cx.style.opacity),
            0.0,
            Color::TRANSPARENT,
        );
        cx.list.push(DrawCmd::Circle {
            center: (filled.right(), bar.y + bar_h * 0.5),
            radius: 7.0 * cx.scale,
            color: cx.style.color.faded(cx.style.opacity),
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
            // A screen reader's value (UI-12), clamped and snapped like a drag.
            UiEvent::SetValue(v) => self.set(*v),
            UiEvent::Activate | UiEvent::Text(_) => EventResult::Ignored,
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
    fn range(&self) -> Option<A11yRange> {
        Some(A11yRange {
            value: f64::from(self.value),
            min: f64::from(self.min),
            max: f64::from(self.max),
            step: f64::from(self.step),
        })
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
            UiEvent::Pointer { .. } | UiEvent::Text(_) | UiEvent::SetValue(_) => {
                EventResult::Ignored
            }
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
        let color = cx.style.accent.faded(cx.style.opacity);
        cx.list
            .rounded(fill, radius, color, 0.0, Color::TRANSPARENT);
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
    fn range(&self) -> Option<A11yRange> {
        Some(unit_range(self.value))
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
        let ring = cx.style.border_color.faded(cx.style.opacity);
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
            color: cx.style.color.faded(cx.style.opacity),
            stroke: line,
        });
        cx.list.push(DrawCmd::Circle {
            center: to_screen(self.preview.processed),
            radius: dot * 0.8,
            color: cx.style.accent.faded(cx.style.opacity),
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
