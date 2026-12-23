//! Widgets that move by themselves (UI-43): a [`Counter`] that counts to its new value and a
//! [`Reel`] that spins a strip of items and stops on the one the game chose. Each sends
//! [`crate::UiAction::Finished`] when it gets there.

use std::any::Any;

use euc_reflect::LocKey;

use crate::draw::DrawCmd;
use crate::geom::{Rect, Size};
use crate::loc::{LocArg, Strings};
use crate::style::{Easing, TextAlign};
use crate::widgets::{A11yRole, MeasureCx, Motion, PaintCx, PropValue, TextSource, Widget};

pub use euc_ui_core::hud_data::{HudData, ReelItem};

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

/// A whole or decimal number as a message's argument.
pub(crate) fn number_arg(value: f64, decimals: u8) -> LocArg {
    if decimals == 0 {
        LocArg::Int(value.round() as i64)
    } else {
        let k = 10f64.powi(i32::from(decimals));
        LocArg::Float((value * k).round() / k)
    }
}

/// `value` inside `message` as its argument `n`, or by itself in the locale's digits.
pub(crate) fn number_text(
    strings: &Strings,
    message: Option<LocKey>,
    value: f64,
    decimals: u8,
) -> String {
    match message {
        Some(key) => strings.format(key, &[("n", number_arg(value, decimals))]),
        None => strings.number(value, decimals),
    }
}

/// A number that counts to its new value. The first value shows at once; a later one counts
/// from the number on screen, over `seconds`.
///
/// Properties: `value` (int or float: count to it), `jump` (int or float: show it at once),
/// `seconds` (float), `message` (a text key whose message takes the number as `n`, such as
/// `{$n :integer} coins`). Style: as [`crate::Text`], on one line.
///
/// Its box fits the wider end of the count, so nothing beside it moves while it counts. A
/// screen reader reads the value it is going to.
#[derive(Clone, Debug, PartialEq)]
pub struct Counter {
    pub message: Option<LocKey>,
    /// Fraction digits shown.
    pub decimals: u8,
    pub seconds: f32,
    pub easing: Easing,
    from: f64,
    target: f64,
    shown: f64,
    elapsed: f32,
    counting: bool,
    /// Has been given a value, so the next one counts.
    set: bool,
    /// What a screen reader reads, when there is a message.
    label: Option<TextSource>,
}

impl Default for Counter {
    fn default() -> Self {
        Self {
            message: None,
            decimals: 0,
            seconds: 0.6,
            easing: Easing::EaseOut,
            from: 0.0,
            target: 0.0,
            shown: 0.0,
            elapsed: 0.0,
            counting: false,
            set: false,
            label: None,
        }
    }
}

impl Counter {
    /// A counter showing `value`, whose next value counts.
    pub fn new(value: f64) -> Self {
        let mut c = Self::default();
        c.jump(value);
        c
    }

    /// The same, inside `message`, which takes the number as `n`.
    pub fn with_message(mut self, message: LocKey) -> Self {
        self.message = Some(message);
        self.relabel();
        self
    }

    /// The number on screen now.
    pub fn shown(&self) -> f64 {
        self.shown
    }

    /// The value it shows or is counting to.
    pub fn target(&self) -> f64 {
        self.target
    }

    fn jump(&mut self, value: f64) {
        (self.from, self.target, self.shown) = (value, value, value);
        self.counting = false;
        self.set = true;
        self.relabel();
    }

    fn count_to(&mut self, value: f64) {
        self.from = self.shown;
        self.target = value;
        self.elapsed = 0.0;
        self.counting = true;
        self.relabel();
    }

    fn relabel(&mut self) {
        self.label = self.message.map(|key| {
            TextSource::Loc(
                key,
                vec![("n".into(), number_arg(self.target, self.decimals))],
            )
        });
    }
}

fn number(value: &PropValue) -> Option<f64> {
    match value {
        PropValue::Int(v) => Some(*v as f64),
        PropValue::Float(v) if v.is_finite() => Some(f64::from(*v)),
        _ => None,
    }
}

impl Widget for Counter {
    fn type_name(&self) -> &'static str {
        "Counter"
    }
    fn measure(&self, cx: &mut MeasureCx, _max_width: Option<f32>) -> Size {
        // Every digit as wide as the font's widest, so no number on the way is wider.
        let mut widest = (0.0, String::new());
        for d in 0..10 {
            let digit = cx.strings.number(f64::from(d), 0);
            let w = cx.text_size(&TextSource::Raw(digit.clone()), None).w;
            if w > widest.0 {
                widest = (w, digit);
            }
        }
        let mut size = Size::default();
        for end in [self.from, self.target] {
            let text = number_text(cx.strings, self.message, end, self.decimals);
            let wide = text
                .chars()
                .map(|c| {
                    if c.is_numeric() {
                        widest.1.clone()
                    } else {
                        c.to_string()
                    }
                })
                .collect();
            let s = cx.text_size(&TextSource::Raw(wide), None);
            size = Size {
                w: size.w.max(s.w),
                h: size.h.max(s.h),
            };
        }
        size
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let text = number_text(cx.strings, self.message, self.shown, self.decimals);
        let (area, align, color) = (cx.content, cx.style.text_align, cx.style.color);
        cx.raw_text(&text, area, align, false, color);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, &value) {
            ("value", _) => match number(&value) {
                Some(v) if !self.set => self.jump(v),
                Some(v) if v != self.target => self.count_to(v),
                _ => return false,
            },
            ("jump", _) => match number(&value) {
                Some(v) => self.jump(v),
                None => return false,
            },
            ("seconds", PropValue::Float(v)) => {
                self.seconds = v.max(0.0);
                return false;
            }
            ("message", PropValue::Text(text)) => {
                self.message = text.loc_key();
                self.relabel();
            }
            _ => return false,
        }
        true
    }
    fn advance(&mut self, dt: f32, reduced_motion: bool) -> Motion {
        if !self.counting {
            return Motion::Still;
        }
        self.elapsed += dt;
        if reduced_motion || self.elapsed >= self.seconds {
            self.shown = self.target;
            self.counting = false;
            return Motion::Ended;
        }
        let k = f64::from(self.easing.apply(self.elapsed / self.seconds));
        self.shown = self.from + (self.target - self.from) * k;
        Motion::Moving
    }
    fn role(&self) -> A11yRole {
        A11yRole::Text
    }
    fn label(&self) -> Option<&TextSource> {
        self.label.as_ref()
    }
    fn value(&self) -> Option<String> {
        let decimals = usize::from(self.decimals);
        Some(format!("{:.decimals$}", self.target))
    }
    any_impl!();
}

/// How much of the strip's depth each middle tick takes.
const TICK: f32 = 0.12;

/// A strip of items that spins and stops with the item the game chose in the middle: a prize
/// wheel, a crate, a slot machine's column. The game picks the winner; the engine draws no
/// lots.
///
/// Properties: `items` ([`HudData::Reel`]), `stop` (int: the item to stop on), `spin` (int: any
/// new number spins again, so the same item can win twice), `show` (int: put this item in the
/// middle without a spin), `seconds` (float), `turns` (int). A change to `stop` or `spin` starts
/// a spin; change both together for one. A `stop` that is not an item is ignored, so a binding
/// can start at -1. Each spin runs at least `turns` whole times round the strip, then slows
/// onto its item. New items during a spin end it on its item at once.
///
/// Style: `accent-color` for a tile whose item has no colour, `color` for labels, `gap` between
/// tiles, `corner-radius` for them, `alert-color` and `stroke-width` for the two ticks that mark
/// the middle (none when 0).
#[derive(Clone, Debug, PartialEq)]
pub struct Reel {
    /// How many items show at once; an odd number puts whole tiles at both ends.
    pub visible: u32,
    /// Runs down instead of along.
    pub vertical: bool,
    pub seconds: f32,
    pub turns: u32,
    pub easing: Easing,
    items: Vec<ReelItem>,
    stop: i64,
    spin: i64,
    /// `stop` or `spin` changed since the last step.
    asked: bool,
    from: f64,
    to: f64,
    position: f64,
    elapsed: f32,
    spinning: bool,
    /// Ended by new items, not yet reported.
    landed: bool,
    stopped: Option<usize>,
}

impl Default for Reel {
    fn default() -> Self {
        Self {
            visible: 5,
            vertical: false,
            seconds: 4.0,
            turns: 3,
            easing: Easing::EaseOut,
            items: Vec::new(),
            stop: -1,
            spin: 0,
            asked: false,
            from: 0.0,
            to: 0.0,
            position: 0.0,
            elapsed: 0.0,
            spinning: false,
            landed: false,
            stopped: None,
        }
    }
}

impl Reel {
    pub fn new(items: Vec<ReelItem>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }

    /// Where the middle of the strip is, in items. During a spin it only rises, past the
    /// strip's length on each turn, so a game plays a tick when `position().round()` changes.
    pub fn position(&self) -> f64 {
        self.position
    }

    /// The item in the middle, once a spin has stopped or `show` placed it.
    pub fn stopped_on(&self) -> Option<usize> {
        self.stopped
    }

    pub fn spinning(&self) -> bool {
        self.spinning
    }

    /// The item number `i` names, when there is one.
    fn item(&self, i: i64) -> Option<usize> {
        usize::try_from(i).ok().filter(|i| *i < self.items.len())
    }

    fn place(&mut self, item: usize) {
        self.position = item as f64;
        self.stopped = Some(item);
        self.spinning = false;
    }

    fn start(&mut self, item: usize) {
        let len = self.items.len() as f64;
        self.from = self.position.rem_euclid(len);
        let least = self.from + f64::from(self.turns) * len;
        self.to = least + (item as f64 - least).rem_euclid(len);
        self.position = self.from;
        self.elapsed = 0.0;
        self.spinning = true;
        self.stopped = None;
    }

    fn set_items(&mut self, items: Vec<ReelItem>) {
        if items == self.items {
            return;
        }
        self.items = items;
        if self.spinning {
            self.spinning = false;
            match self.item(self.stop) {
                Some(item) => {
                    self.place(item);
                    self.landed = true;
                }
                None => self.position = 0.0,
            }
        } else if self.stopped.is_none_or(|i| i >= self.items.len()) {
            self.stopped = None;
            self.position = 0.0;
        }
    }

    fn tile(&self, cx: &mut PaintCx, item: &ReelItem, tile: Rect) {
        let k = cx.style.opacity;
        let fill = item.color.unwrap_or(cx.style.accent).faded(k);
        let radius = cx.style.radius * cx.scale;
        cx.list
            .rounded(tile, radius, fill, 0.0, crate::Color::TRANSPARENT);
        let label = item.label.resolve(cx.strings);
        let mut text = tile;
        if let Some(image) = item.image {
            let line = if label.is_empty() {
                0.0
            } else {
                cx.line_height(cx.style.font_size * cx.scale)
            };
            let pad = 4.0 * cx.scale;
            let side = (tile.w - 2.0 * pad).min(tile.h - line - 2.0 * pad).max(0.0);
            let (mx, _) = tile.center();
            cx.list.push(DrawCmd::Image {
                rect: Rect::new(
                    mx - side * 0.5,
                    tile.y + pad + (tile.h - line - 2.0 * pad - side) * 0.5,
                    side,
                    side,
                ),
                image,
                uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                tint: crate::Color::WHITE.faded(k),
            });
            text = Rect::new(tile.x, tile.bottom() - line - pad * 0.5, tile.w, line);
        }
        if !label.is_empty() {
            let color = cx.style.color;
            cx.list.push(DrawCmd::PushClip(tile));
            cx.raw_text(&label, text, TextAlign::Center, false, color);
            cx.list.push(DrawCmd::PopClip);
        }
    }
}

impl Widget for Reel {
    fn type_name(&self) -> &'static str {
        "Reel"
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        if self.items.is_empty() || area.is_empty() {
            return;
        }
        let visible = self.visible.max(1);
        let along = if self.vertical { area.h } else { area.w };
        let pitch = along / visible as f32;
        let gap = (cx.style.gap * cx.scale).min(pitch * 0.5);
        let (mx, my) = area.center();
        cx.list.push(DrawCmd::PushClip(area));
        let reach = f64::from(visible) * 0.5 + 0.5;
        let first = (self.position - reach).ceil() as i64;
        let last = (self.position + reach).floor() as i64;
        for i in first..=last {
            let item = &self.items[i.rem_euclid(self.items.len() as i64) as usize];
            let off = (i as f64 - self.position) as f32 * pitch;
            let tile = if self.vertical {
                let h = pitch - gap;
                Rect::new(area.x, my + off - h * 0.5, area.w, h)
            } else {
                let w = pitch - gap;
                Rect::new(mx + off - w * 0.5, area.y, w, area.h)
            };
            self.tile(cx, item, tile);
        }
        let width = cx.style.stroke_width * cx.scale;
        if width > 0.0 {
            let color = cx.style.alert.faded(cx.style.opacity);
            // A short tick at each edge, so the item it stops on is not crossed out.
            let ticks = if self.vertical {
                let long = area.w * TICK;
                let y = my - width * 0.5;
                [area.x, area.right() - long].map(|x| Rect::new(x, y, long, width))
            } else {
                let long = area.h * TICK;
                let x = mx - width * 0.5;
                [area.y, area.bottom() - long].map(|y| Rect::new(x, y, width, long))
            };
            for rect in ticks {
                cx.list.push(DrawCmd::Rect { rect, color });
            }
        }
        cx.list.push(DrawCmd::PopClip);
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("items", PropValue::Hud(HudData::Reel(items))) => self.set_items(items),
            ("stop", PropValue::Int(i)) if i != self.stop => {
                self.stop = i;
                self.asked = true;
            }
            ("spin", PropValue::Int(i)) if i != self.spin => {
                self.spin = i;
                self.asked = true;
            }
            ("show", PropValue::Int(i)) => {
                if let Some(item) = self.item(i) {
                    self.place(item);
                }
            }
            ("seconds", PropValue::Float(v)) => self.seconds = v.max(0.0),
            ("turns", PropValue::Int(v)) => self.turns = v.clamp(0, 100) as u32,
            _ => {}
        }
        false
    }
    fn advance(&mut self, dt: f32, reduced_motion: bool) -> Motion {
        let landed = std::mem::take(&mut self.landed);
        if std::mem::take(&mut self.asked)
            && let Some(item) = self.item(self.stop)
        {
            self.start(item);
        }
        if !self.spinning {
            return if landed { Motion::Ended } else { Motion::Still };
        }
        self.elapsed += dt;
        if reduced_motion || self.elapsed >= self.seconds || self.to <= self.from {
            let len = self.items.len() as f64;
            let position = self.to;
            self.place(position.rem_euclid(len) as usize);
            // Kept unwrapped, so the last tick is a step up like the others.
            self.position = position;
            return Motion::Ended;
        }
        let k = f64::from(self.easing.apply(self.elapsed / self.seconds));
        self.position = self.from + (self.to - self.from) * k;
        Motion::Moving
    }
    fn role(&self) -> A11yRole {
        A11yRole::Text
    }
    /// The item it stopped on; nothing while it spins.
    fn label(&self) -> Option<&TextSource> {
        self.stopped
            .and_then(|i| self.items.get(i))
            .map(|i| &i.label)
    }
    any_impl!();
}
