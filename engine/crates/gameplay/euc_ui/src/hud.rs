//! HUD widgets: an interaction prompt, a meter with a threshold colour and its ring form, a
//! toast that fades in and out, a subtitle line with a speaker, and a compass bar with clamped
//! markers.
//!
//! Each is a [`Widget`] whose properties bind to signals with [`UiTree::bind`]. What they show
//! comes from the game; none of them holds UI copy. Their look comes from the style sheet
//! (`Prompt`, `Meter`, `RingMeter`, `Toast`, `Subtitle` and `Compass` in
//! [`crate::DEFAULT_THEME`]).

use std::any::Any;
use std::collections::VecDeque;

use euc_input::{Control, DeviceFamily};
use euc_platform::PadMake;
use euc_reflect::settings::SettingValue;

use crate::draw::DrawCmd;
use crate::geom::{Color, Rect, Size};
use crate::reactive::{ReactiveCx, Signal};
use crate::style::TextAlign;
use crate::tree::{UiNodeId, UiTree};
use crate::widgets::{
    unit_range, A11yLive, A11yRange, A11yRole, MeasureCx, PaintCx, PropValue, TextSource, Widget,
};
use crate::UiError;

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

fn set_text(slot: &mut TextSource, value: TextSource) -> bool {
    let changed = *slot != value;
    *slot = value;
    changed
}

/// The text for a prompt's key cap: the first of `controls` that belongs to `family` (the
/// device the player last used), or the first control at all. Control names are data from the
/// binding, such as `E` or `South` ([`euc_input::glyph_label`]); [`euc_input::InputGlyphs`] adds
/// the device's glyph image where a game supplies one.
pub fn control_label(controls: &[Control], family: DeviceFamily) -> TextSource {
    control_label_for(controls, family, PadMake::Generic)
}

/// [`control_label`] in the letters of the player's pad ([`euc_input::DeviceManager::last_make`]):
/// `A`, `Cross` or `B` for the south button.
pub fn control_label_for(controls: &[Control], family: DeviceFamily, make: PadMake) -> TextSource {
    let control = controls
        .iter()
        .find(|c| c.family() == family)
        .or_else(|| controls.first());
    TextSource::Raw(
        control
            .map(|c| euc_input::glyph_label_for(c, make))
            .unwrap_or_default(),
    )
}

/// An interaction prompt: the bound control in a key cap, then the action's name.
///
/// Properties: `action` and `control` (text). Bind `control` to the player's bindings with
/// [`control_label`] so a rebind shows at once. Style: `color` for text, `accent-color` for the
/// cap's fill, `border-color` for its outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Prompt {
    pub action: TextSource,
    pub control: TextSource,
}

impl Prompt {
    pub fn new(action: impl Into<TextSource>, control: TextSource) -> Self {
        Self {
            action: action.into(),
            control,
        }
    }

    fn cap_pad(cx_font: f32) -> f32 {
        (cx_font * 0.4).round()
    }
}

impl Widget for Prompt {
    fn type_name(&self) -> &'static str {
        "Prompt"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        let font = cx.style.font_size * cx.scale;
        let pad = Self::cap_pad(font);
        let gap = cx.style.gap * cx.scale;
        let cap = cx.text_size(&self.control, None);
        let cap_w = (cap.w + pad * 2.0).max(cap.h);
        let action = cx.text_size(&self.action, max_width.map(|w| (w - cap_w - gap).max(1.0)));
        Size {
            w: cap_w + gap + action.w,
            h: action.h.max(cap.h + pad),
        }
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let font = cx.style.font_size * cx.scale;
        let pad = Self::cap_pad(font);
        let gap = cx.style.gap * cx.scale;
        let area = cx.content;
        let control = self.control.resolve(cx.strings);
        let line = cx.line_height(font);
        let cap_text = cx.layout(&control, font, None, TextAlign::Start).width;
        let cap_w = (cap_text + pad * 2.0).ceil().max(line);
        let cap_h = (line + pad).min(area.h.max(line));
        let cap = Rect::new(
            area.x,
            area.y + ((area.h - cap_h) * 0.5).round(),
            cap_w,
            cap_h,
        );
        let opacity = cx.style.opacity;
        let fill = cx.style.accent.with_alpha(cx.style.accent.a * opacity);
        let outline = cx
            .style
            .border_color
            .with_alpha(cx.style.border_color.a * opacity);
        cx.list.rounded(
            cap,
            (font * 0.25).round(),
            fill,
            (1.5 * cx.scale).max(1.0),
            outline,
        );
        let color = cx.style.color;
        cx.raw_text(&control, cap, TextAlign::Center, false, color);
        let label = Rect::new(
            cap.right() + gap,
            area.y,
            (area.right() - cap.right() - gap).max(0.0),
            area.h,
        );
        cx.label(&self.action, label, TextAlign::Start, false);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("action" | "text", PropValue::Text(text)) => set_text(&mut self.action, text),
            ("control", PropValue::Text(text)) => set_text(&mut self.control, text),
            _ => false,
        }
    }
    fn role(&self) -> A11yRole {
        A11yRole::Text
    }
    fn label(&self) -> Option<&TextSource> {
        Some(&self.action)
    }
    any_impl!();
}

/// A stamina-style meter: a bar filled to `value` (0 to 1) in `accent-color`, switching to
/// `alert-color` while the value is below `threshold`.
///
/// Properties: `value` and `threshold` (float).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meter {
    pub value: f32,
    pub threshold: f32,
}

impl Meter {
    pub fn new(value: f32, threshold: f32) -> Self {
        Self {
            value: value.clamp(0.0, 1.0),
            threshold: threshold.clamp(0.0, 1.0),
        }
    }

    /// True while the value is below the threshold.
    pub fn is_low(&self) -> bool {
        self.value < self.threshold
    }
}

impl Widget for Meter {
    fn type_name(&self) -> &'static str {
        "Meter"
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let rect = cx.rect;
        let fill = Rect::new(rect.x, rect.y, rect.w * self.value, rect.h);
        let color = if self.is_low() {
            cx.style.alert
        } else {
            cx.style.accent
        };
        let radius = cx.style.radius * cx.scale;
        let color = color.with_alpha(color.a * cx.style.opacity);
        cx.list
            .rounded(fill, radius, color, 0.0, Color::TRANSPARENT);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("value", PropValue::Float(v)) => self.value = v.clamp(0.0, 1.0),
            ("threshold", PropValue::Float(v)) => self.threshold = v.clamp(0.0, 1.0),
            _ => {}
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

/// A meter drawn as a ring: an arc from 12 o'clock clockwise to `value` (0 to 1) of a full turn
/// in `accent-color`, switching to `alert-color` below `threshold`, over a full ring in
/// `border-color` as its track. The ring fits the content box; its band is `stroke-width`
/// pixels wide (an eighth of the diameter when 0), with round ends.
///
/// Properties: `value` and `threshold` (float), as for [`Meter`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RingMeter {
    pub value: f32,
    pub threshold: f32,
}

impl RingMeter {
    pub fn new(value: f32, threshold: f32) -> Self {
        Self {
            value: value.clamp(0.0, 1.0),
            threshold: threshold.clamp(0.0, 1.0),
        }
    }

    /// True while the value is below the threshold.
    pub fn is_low(&self) -> bool {
        self.value < self.threshold
    }

    /// The ring's centre, radius to the middle of its band, and band width inside `area`.
    pub fn geometry(area: Rect, stroke_width: f32) -> ((f32, f32), f32, f32) {
        let d = area.w.min(area.h).max(0.0);
        let width = if stroke_width > 0.0 {
            stroke_width.min(d * 0.5)
        } else {
            d / 8.0
        };
        (area.center(), ((d - width) * 0.5).max(0.0), width)
    }
}

impl Widget for RingMeter {
    fn type_name(&self) -> &'static str {
        "RingMeter"
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let s = cx.style;
        let (center, radius, width) = RingMeter::geometry(cx.content, s.stroke_width * cx.scale);
        if radius <= 0.0 || width <= 0.0 {
            return;
        }
        let track = s.border_color.with_alpha(s.border_color.a * s.opacity);
        if track.a > 0.0 {
            cx.list.push(DrawCmd::Arc {
                center,
                radius,
                width,
                start: 0.0,
                sweep: std::f32::consts::TAU,
                color: track,
            });
        }
        if self.value > 0.0 {
            let fill = if self.is_low() { s.alert } else { s.accent };
            cx.list.push(DrawCmd::Arc {
                center,
                radius,
                width,
                start: 0.0,
                sweep: self.value * std::f32::consts::TAU,
                color: fill.with_alpha(fill.a * s.opacity),
            });
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("value", PropValue::Float(v)) => self.value = v.clamp(0.0, 1.0),
            ("threshold", PropValue::Float(v)) => self.threshold = v.clamp(0.0, 1.0),
            _ => {}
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

/// How a toast fades: seconds to fade in, to hold, and to fade out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub fade_in: f32,
    pub hold: f32,
    pub fade_out: f32,
}

impl Default for Fade {
    fn default() -> Self {
        Self {
            fade_in: 0.25,
            hold: 2.5,
            fade_out: 0.5,
        }
    }
}

impl Fade {
    /// Seconds from the start of the fade in to the end of the fade out.
    pub fn total(&self) -> f32 {
        self.fade_in.max(0.0) + self.hold.max(0.0) + self.fade_out.max(0.0)
    }

    /// Opacity `t` seconds after the start: rises, holds at 1, falls, then 0.
    pub fn alpha(&self, t: f32) -> f32 {
        let (fade_in, hold, fade_out) = (
            self.fade_in.max(0.0),
            self.hold.max(0.0),
            self.fade_out.max(0.0),
        );
        if t < 0.0 || t >= self.total() {
            0.0
        } else if t < fade_in {
            t / fade_in
        } else if t < fade_in + hold {
            1.0
        } else if fade_out > 0.0 {
            (1.0 - (t - fade_in - hold) / fade_out).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// A toast or banner: a line of text on a box, drawn at `alpha` opacity. Fully transparent, it
/// draws nothing. [`ToastFeed`] queues messages and drives `alpha` over time.
///
/// Properties: `text` (text) and `alpha` (float).
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: TextSource,
    pub alpha: f32,
}

impl Toast {
    pub fn new(text: impl Into<TextSource>) -> Self {
        Self {
            text: text.into(),
            alpha: 0.0,
        }
    }
}

impl Widget for Toast {
    fn type_name(&self) -> &'static str {
        "Toast"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        cx.text_size(&self.text, max_width)
    }
    fn paint(&self, cx: &mut PaintCx) {
        if self.alpha <= 0.0 {
            return;
        }
        let s = cx.style;
        let k = s.opacity * self.alpha;
        cx.list.rounded(
            cx.rect,
            s.radius * cx.scale,
            s.background.with_alpha(s.background.a * k),
            s.border_width * cx.scale,
            s.border_color.with_alpha(s.border_color.a * k),
        );
        let text = self.text.resolve(cx.strings);
        let color = s.color.with_alpha(s.color.a * self.alpha);
        let (area, align) = (cx.content, s.text_align);
        cx.raw_text(&text, area, align, true, color);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("text", PropValue::Text(text)) => set_text(&mut self.text, text),
            ("alpha", PropValue::Float(a)) => {
                self.alpha = a.clamp(0.0, 1.0);
                false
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
    /// A polite live region: a screen reader reads each new line when it is idle (UI-12).
    fn live(&self) -> A11yLive {
        A11yLive::Polite
    }
    any_impl!();
}

/// Messages shown one at a time in a [`Toast`], each fading in, holding and fading out. The
/// game pushes messages and ticks the feed with its frame time; the feed writes the signals the
/// toast is bound to.
#[derive(Debug)]
pub struct ToastFeed {
    pub fade: Fade,
    text: Signal<TextSource>,
    alpha: Signal<f32>,
    queue: VecDeque<TextSource>,
    elapsed: Option<f32>,
}

impl ToastFeed {
    pub fn new(cx: &mut ReactiveCx, fade: Fade) -> Self {
        Self {
            fade,
            text: cx.signal(TextSource::Raw(String::new())),
            alpha: cx.signal(0.0),
            queue: VecDeque::new(),
            elapsed: None,
        }
    }

    /// Queues a message; it shows when the ones before it have faded out.
    pub fn push(&mut self, text: impl Into<TextSource>) {
        self.queue.push_back(text.into());
    }

    /// Advances by `dt` seconds.
    pub fn tick(&mut self, cx: &mut ReactiveCx, dt: f32) {
        let t = match self.elapsed {
            Some(t) => t + dt.max(0.0),
            None => match self.queue.pop_front() {
                Some(next) => {
                    self.text.set(cx, next);
                    0.0
                }
                None => {
                    self.alpha.set(cx, 0.0);
                    return;
                }
            },
        };
        if t >= self.fade.total() {
            self.elapsed = None;
            self.alpha.set(cx, 0.0);
        } else {
            self.elapsed = Some(t);
            self.alpha.set(cx, self.fade.alpha(t));
        }
    }

    /// True while a message is on screen.
    pub fn is_showing(&self) -> bool {
        self.elapsed.is_some()
    }

    /// Messages waiting behind the one showing.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub fn text(&self) -> Signal<TextSource> {
        self.text
    }

    pub fn alpha(&self) -> Signal<f32> {
        self.alpha
    }

    /// Binds a [`Toast`]'s `text` and `alpha` to this feed.
    pub fn bind(&self, ui: &mut UiTree, cx: &ReactiveCx, toast: UiNodeId) -> Result<(), UiError> {
        let (text, alpha) = (self.text, self.alpha);
        ui.bind(cx, toast, "text", move |cx| PropValue::Text(text.get(cx)))?;
        ui.bind(cx, toast, "alpha", move |cx| {
            PropValue::Float(alpha.get(cx))
        })
    }
}

/// The `ui.subtitles.*` settings a [`Subtitle`] follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubtitleSettings {
    /// `ui.subtitles.enabled`.
    pub enabled: bool,
    /// `ui.subtitles.size`, as a factor (1 to 2).
    pub size: f32,
    /// `ui.subtitles.background`, the box's opacity (0 to 1).
    pub background: f32,
    /// `ui.subtitles.speaker_names`.
    pub speaker_names: bool,
    /// `ui.subtitles.speaker_colors`.
    pub speaker_colors: bool,
}

impl Default for SubtitleSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            size: 1.0,
            background: 0.5,
            speaker_names: true,
            speaker_colors: false,
        }
    }
}

impl SubtitleSettings {
    pub const ENABLED: &'static str = "ui.subtitles.enabled";
    pub const SIZE: &'static str = "ui.subtitles.size";
    pub const BACKGROUND: &'static str = "ui.subtitles.background";
    pub const SPEAKER_NAMES: &'static str = "ui.subtitles.speaker_names";
    pub const SPEAKER_COLORS: &'static str = "ui.subtitles.speaker_colors";

    /// Reads the settings by key; missing keys keep their defaults.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        if let Some(v) = get(Self::ENABLED).and_then(|v| v.as_bool()) {
            s.enabled = v;
        }
        if let Some(v) = get(Self::SIZE).and_then(|v| v.as_f64()) {
            s.size = (v as f32 / 100.0).clamp(1.0, 2.0);
        }
        if let Some(v) = get(Self::BACKGROUND).and_then(|v| v.as_f64()) {
            s.background = (v as f32 / 100.0).clamp(0.0, 1.0);
        }
        if let Some(v) = get(Self::SPEAKER_NAMES).and_then(|v| v.as_bool()) {
            s.speaker_names = v;
        }
        if let Some(v) = get(Self::SPEAKER_COLORS).and_then(|v| v.as_bool()) {
            s.speaker_colors = v;
        }
        s
    }

    /// Writes the settings into a subtitle widget.
    pub fn apply(&self, ui: &mut UiTree, subtitle: UiNodeId) {
        ui.set_prop(subtitle, "enabled", PropValue::Bool(self.enabled));
        ui.set_prop(subtitle, "size", PropValue::Float(self.size));
        ui.set_prop(subtitle, "background", PropValue::Float(self.background));
        ui.set_prop(
            subtitle,
            "speaker-names",
            PropValue::Bool(self.speaker_names),
        );
        ui.set_prop(
            subtitle,
            "speaker-colors",
            PropValue::Bool(self.speaker_colors),
        );
    }
}

/// A subtitle: the speaker's name on its own line, then the line itself, wrapped, on a box
/// whose opacity is the player's setting. Narrative (or the game) decides what is said and
/// when; this draws the current line.
///
/// Properties: `speaker` and `text` (text; an empty speaker hides the name), `speaker-color`
/// (colour), and the settings `enabled`, `size`, `background`, `speaker-names` and
/// `speaker-colors` ([`SubtitleSettings::apply`]). Style: `color` for the line,
/// `accent-color` for the name unless speaker colours are on.
#[derive(Clone, Debug, PartialEq)]
pub struct Subtitle {
    pub speaker: TextSource,
    pub text: TextSource,
    pub speaker_color: Option<Color>,
    pub settings: SubtitleSettings,
}

impl Subtitle {
    pub fn new(speaker: TextSource, text: TextSource) -> Self {
        Self {
            speaker,
            text,
            speaker_color: None,
            settings: SubtitleSettings::default(),
        }
    }

    fn visible(&self) -> bool {
        self.settings.enabled && self.text != TextSource::Raw(String::new())
    }

    fn shows_speaker(&self) -> bool {
        self.settings.speaker_names && self.speaker != TextSource::Raw(String::new())
    }
}

impl Widget for Subtitle {
    fn type_name(&self) -> &'static str {
        "Subtitle"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        if !self.visible() {
            return Size::default();
        }
        let px = cx.style.font_size * cx.scale * self.settings.size;
        let line = cx.text_size_px(&self.text, max_width, px);
        if !self.shows_speaker() {
            return line;
        }
        let name = cx.text_size_px(&self.speaker, max_width, px);
        Size {
            w: line.w.max(name.w),
            h: name.h + cx.style.gap * cx.scale + line.h,
        }
    }
    fn paint(&self, cx: &mut PaintCx) {
        if !self.visible() {
            return;
        }
        let s = cx.style;
        let bg = s
            .background
            .with_alpha(self.settings.background * s.opacity);
        cx.list
            .rounded(cx.rect, s.radius * cx.scale, bg, 0.0, Color::TRANSPARENT);
        let px = s.font_size * cx.scale * self.settings.size;
        let mut area = cx.content;
        let align = s.text_align;
        if self.shows_speaker() {
            let color = match (self.settings.speaker_colors, self.speaker_color) {
                (true, Some(c)) => c,
                _ => s.accent,
            };
            let name = self.speaker.resolve(cx.strings);
            let h = cx.layout(&name, px, Some(area.w.max(1.0)), align).height;
            cx.text_px(&name, area, align, true, color, px);
            let step = h + s.gap * cx.scale;
            area = Rect::new(area.x, area.y + step, area.w, (area.h - step).max(0.0));
        }
        let text = self.text.resolve(cx.strings);
        let color = s.color;
        cx.text_px(&text, area, align, true, color, px);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        let s = &mut self.settings;
        match (name, value) {
            ("speaker", PropValue::Text(t)) => set_text(&mut self.speaker, t),
            ("text", PropValue::Text(t)) => set_text(&mut self.text, t),
            ("speaker-color", PropValue::Color(c)) => {
                self.speaker_color = Some(c);
                false
            }
            ("enabled", PropValue::Bool(v)) => std::mem::replace(&mut s.enabled, v) != v,
            ("size", PropValue::Float(v)) => {
                let v = v.clamp(1.0, 2.0);
                std::mem::replace(&mut s.size, v) != v
            }
            ("background", PropValue::Float(v)) => {
                s.background = v.clamp(0.0, 1.0);
                false
            }
            ("speaker-names", PropValue::Bool(v)) => {
                std::mem::replace(&mut s.speaker_names, v) != v
            }
            ("speaker-colors", PropValue::Bool(v)) => {
                s.speaker_colors = v;
                false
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
    /// A polite live region: a screen reader reads each new line when it is idle (UI-12).
    fn live(&self) -> A11yLive {
        A11yLive::Polite
    }
    /// The line is being spoken already, so menu narration never reads it (UI-31).
    fn spoken(&self) -> bool {
        true
    }
    any_impl!();
}

/// A fixed mark on a [`Compass`]: a bearing in degrees (0 is north, clockwise), an optional
/// label (the game's localised `N`, `E` and so on) and an optional colour.
#[derive(Clone, Debug, PartialEq)]
pub struct CompassMark {
    pub bearing: f32,
    pub label: Option<TextSource>,
    pub color: Option<Color>,
}

/// A compass bar: the strip of bearings around the player's heading, with ticks, fixed marks
/// and one target marker (a waypoint) that sticks to the nearer edge when it is out of view.
///
/// Properties: `heading` and `target` (float degrees), `has-target` (bool). Style: `color`
/// for labels and the centre line, `border-color` for ticks, `accent-color` for the target.
#[derive(Clone, Debug, PartialEq)]
pub struct Compass {
    pub heading: f32,
    /// Degrees from the left edge to the right edge.
    pub span: f32,
    /// Degrees between ticks; 0 draws none.
    pub tick_step: f32,
    pub marks: Vec<CompassMark>,
    pub target: Option<f32>,
}

impl Compass {
    pub fn new(span: f32) -> Self {
        Self {
            heading: 0.0,
            span: span.clamp(10.0, 360.0),
            tick_step: 15.0,
            marks: Vec::new(),
            target: None,
        }
    }

    pub fn with_mark(mut self, bearing: f32, label: Option<TextSource>) -> Self {
        self.marks.push(CompassMark {
            bearing,
            label,
            color: None,
        });
        self
    }

    /// Where `bearing` falls across the bar, from -0.5 (left edge) to 0.5 (right edge); outside
    /// that range it is out of view.
    pub fn offset(&self, bearing: f32) -> f32 {
        let d = (bearing - self.heading + 180.0).rem_euclid(360.0) - 180.0;
        d / self.span
    }

    /// The x of the target marker's centre inside `area`, clamped to the edges, with whether
    /// it was clamped.
    pub fn target_x(&self, area: Rect, radius: f32) -> Option<(f32, bool)> {
        let t = self.target?;
        let (cx, _) = area.center();
        let x = cx + self.offset(t) * area.w;
        let (lo, hi) = (
            area.x + radius,
            (area.right() - radius).max(area.x + radius),
        );
        let clamped = x.clamp(lo, hi);
        Some((clamped, clamped != x))
    }
}

impl Widget for Compass {
    fn type_name(&self) -> &'static str {
        "Compass"
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        let (mid, _) = area.center();
        let line = (1.0 * cx.scale).max(1.0).round();
        let opacity = cx.style.opacity;
        let tick = cx
            .style
            .border_color
            .with_alpha(cx.style.border_color.a * opacity);
        cx.list.push(DrawCmd::PushClip(cx.rect));
        if self.tick_step > 0.0 {
            let first = ((self.heading - self.span * 0.5) / self.tick_step).floor() as i32;
            let last = ((self.heading + self.span * 0.5) / self.tick_step).ceil() as i32;
            for i in first..=last {
                let x = mid + self.offset(i as f32 * self.tick_step) * area.w;
                if x < area.x || x > area.right() {
                    continue;
                }
                let h = (area.h * 0.3).round();
                cx.list.push(DrawCmd::Rect {
                    rect: Rect::new((x - line * 0.5).round(), area.bottom() - h, line, h),
                    color: tick,
                });
            }
        }
        for mark in &self.marks {
            let o = self.offset(mark.bearing);
            if o.abs() > 0.5 {
                continue;
            }
            let x = mid + o * area.w;
            let color = mark.color.unwrap_or(cx.style.color);
            match &mark.label {
                Some(label) => {
                    let text = label.resolve(cx.strings);
                    let w = area.h * 2.0;
                    let at = Rect::new(x - w * 0.5, area.y, w, area.h);
                    cx.raw_text(&text, at, TextAlign::Center, false, color);
                }
                None => {
                    let h = (area.h * 0.6).round();
                    cx.list.push(DrawCmd::Rect {
                        rect: Rect::new((x - line).round(), area.bottom() - h, line * 2.0, h),
                        color: color.faded(opacity),
                    });
                }
            }
        }
        let centre = cx.style.color.with_alpha(cx.style.color.a * opacity);
        cx.list.push(DrawCmd::Rect {
            rect: Rect::new(
                (mid - line * 0.5).round(),
                area.y,
                line,
                (area.h * 0.25).round(),
            ),
            color: centre,
        });
        let radius = (area.h * 0.2).max(2.0);
        if let Some((x, _)) = self.target_x(area, radius) {
            let accent = cx.style.accent.with_alpha(cx.style.accent.a * opacity);
            cx.list.push(DrawCmd::Circle {
                center: (x, area.y + area.h * 0.5),
                radius,
                color: accent,
                stroke: 0.0,
            });
        }
        cx.list.push(DrawCmd::PopClip);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("heading", PropValue::Float(v)) => self.heading = v.rem_euclid(360.0),
            ("target", PropValue::Float(v)) => self.target = Some(v.rem_euclid(360.0)),
            ("has-target", PropValue::Bool(false)) => self.target = None,
            _ => {}
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    fn value(&self) -> Option<String> {
        Some(format!("{:.0}", self.heading))
    }
    any_impl!();
}
