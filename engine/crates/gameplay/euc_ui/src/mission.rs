//! The mission HUD set: a crosshair, hit markers, damage direction indicators, a kill feed, an
//! objective tracker, a minimap and markers projected from world positions (waypoints and
//! nameplates).
//!
//! Each is a [`Widget`] like the rest of the HUD: its look comes from the style sheet
//! (`Crosshair`, `HitMarker`, `DamageIndicator`, `KillFeed`, `Objectives`, `Minimap` and
//! `WorldMarkers` in [`crate::DEFAULT_THEME`]), its data from properties the game binds to
//! signals. Lists travel as one [`PropValue::Hud`] value. The feeds ([`HitMarkerFeed`],
//! [`DamageFeed`], [`KillFeedModel`]) keep the timers and write the signals the widgets are
//! bound to, as [`crate::ToastFeed`] does. None of them holds UI copy: names, weapons and
//! objectives are the game's text.

use std::any::Any;

use euc_math::WorldPos;
use euc_reflect::settings::SettingValue;

use crate::draw::{turn, DrawCmd, ImageId, Occluder};
use crate::geom::{Color, Rect, Size};
use crate::reactive::{ReactiveCx, Signal};
use crate::style::TextAlign;
use crate::tree::{UiNodeId, UiTree};
use crate::widgets::{A11yRole, MeasureCx, PaintCx, PropValue, TextSource, Widget};
use crate::UiError;

pub use euc_ui_core::hud_data::{
    DamageArc, HudData, KillEntry, MapMarker, MapView, MarkerShape, Objective, ObjectiveState,
    ScreenMarker, WorldMarkerKind,
};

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

fn faded(c: Color, k: f32) -> Color {
    c.with_alpha(c.a * k.clamp(0.0, 1.0))
}

// ----- crosshair -----

/// The crosshair colours a player can pick (`ui.crosshair.color`).
pub const CROSSHAIR_COLORS: [(&str, [u8; 3]); 6] = [
    ("white", [255, 255, 255]),
    ("green", [0, 255, 0]),
    ("yellow", [255, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("magenta", [255, 0, 255]),
    ("red", [255, 0, 0]),
];

/// How the crosshair is drawn: the `ui.crosshair.*` settings, in reference pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrosshairStyle {
    /// From the centre to the start of each arm.
    pub gap: f32,
    /// Each arm's length; 0 draws no arms.
    pub length: f32,
    /// Each arm's thickness and the dot's size.
    pub thickness: f32,
    /// A centre dot.
    pub dot: bool,
    /// The outline around every part, in the style's `border-color`; 0 draws none.
    pub outline: f32,
    pub color: Color,
}

impl Default for CrosshairStyle {
    fn default() -> Self {
        Self {
            gap: 4.0,
            length: 8.0,
            thickness: 2.0,
            dot: false,
            outline: 1.0,
            color: Color::WHITE,
        }
    }
}

impl CrosshairStyle {
    pub const GAP: &'static str = "ui.crosshair.gap";
    pub const LENGTH: &'static str = "ui.crosshair.length";
    pub const THICKNESS: &'static str = "ui.crosshair.thickness";
    pub const DOT: &'static str = "ui.crosshair.dot";
    pub const OUTLINE: &'static str = "ui.crosshair.outline";
    pub const COLOR: &'static str = "ui.crosshair.color";

    /// Reads the settings by key; missing keys keep their defaults.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let num = |k: &str, lo: f32, hi: f32| {
            get(k)
                .and_then(|v| v.as_f64())
                .map(|v| (v as f32).clamp(lo, hi))
        };
        if let Some(v) = num(Self::GAP, 0.0, 32.0) {
            s.gap = v;
        }
        if let Some(v) = num(Self::LENGTH, 0.0, 32.0) {
            s.length = v;
        }
        if let Some(v) = num(Self::THICKNESS, 1.0, 8.0) {
            s.thickness = v;
        }
        if let Some(v) = num(Self::OUTLINE, 0.0, 4.0) {
            s.outline = v;
        }
        if let Some(v) = get(Self::DOT).and_then(|v| v.as_bool()) {
            s.dot = v;
        }
        if let Some(name) = get(Self::COLOR).and_then(|v| v.as_str().map(str::to_string))
            && let Some((_, [r, g, b])) = CROSSHAIR_COLORS.iter().find(|(n, _)| *n == name)
        {
            s.color = Color::rgba8(*r, *g, *b, 255);
        }
        s
    }

    /// The rectangles of the crosshair around `(cx, cy)` at `scale`, with `spread` pixels added
    /// to the gap, before outlines: right, left, bottom, top arms, then the dot.
    pub fn parts(&self, cx: f32, cy: f32, scale: f32, spread: f32) -> Vec<Rect> {
        let t = (self.thickness * scale).round().max(1.0);
        let gap = ((self.gap + spread.max(0.0)) * scale).round();
        let len = (self.length * scale).round();
        let (cx, cy) = (cx.round(), cy.round());
        let half = (t * 0.5).floor();
        let mut out = Vec::with_capacity(5);
        if len > 0.0 {
            out.push(Rect::new(cx + gap, cy - half, len, t));
            out.push(Rect::new(cx - gap - len, cy - half, len, t));
            out.push(Rect::new(cx - half, cy + gap, t, len));
            out.push(Rect::new(cx - half, cy - gap - len, t, len));
        }
        if self.dot {
            out.push(Rect::new(cx - half, cy - half, t, t));
        }
        out
    }
}

/// A crosshair at the centre of its box. Properties: `spread` (float, reference pixels added to
/// the gap, for weapon bloom), `visible` (bool), `color` (colour). Style: `border-color` for
/// the outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Crosshair {
    pub style: CrosshairStyle,
    pub spread: f32,
    pub visible: bool,
}

impl Crosshair {
    pub fn new(style: CrosshairStyle) -> Self {
        Self {
            style,
            spread: 0.0,
            visible: true,
        }
    }
}

impl Widget for Crosshair {
    fn type_name(&self) -> &'static str {
        "Crosshair"
    }
    fn paint(&self, cx: &mut PaintCx) {
        if !self.visible {
            return;
        }
        let (x, y) = cx.content.center();
        let parts = self.style.parts(x, y, cx.scale, self.spread);
        let opacity = cx.style.opacity;
        let o = (self.style.outline * cx.scale).round();
        if o > 0.0 {
            let border = faded(cx.style.border_color, opacity);
            for r in &parts {
                cx.list.push(DrawCmd::Rect {
                    rect: Rect::new(r.x - o, r.y - o, r.w + 2.0 * o, r.h + 2.0 * o),
                    color: border,
                });
            }
        }
        let color = faded(self.style.color, opacity);
        for rect in parts {
            cx.list.push(DrawCmd::Rect { rect, color });
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("spread", PropValue::Float(v)) => self.spread = v.max(0.0),
            ("visible", PropValue::Bool(v)) => self.visible = v,
            ("color", PropValue::Color(c)) => self.style.color = c,
            _ => {}
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    any_impl!();
}

// ----- hit markers -----

/// Four short diagonal strokes around the centre when a shot lands; longer and in
/// `alert-color` for a kill. Properties: `alpha` (float), `kill` (bool). Style: `color` for a
/// hit, `alert-color` for a kill, `stroke-width` for the strokes (2 when 0).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HitMarker {
    /// From the centre to the start of each stroke, in reference pixels.
    pub gap: f32,
    /// Each stroke's length.
    pub length: f32,
    pub alpha: f32,
    pub kill: bool,
}

impl HitMarker {
    pub fn new(gap: f32, length: f32) -> Self {
        Self {
            gap,
            length,
            alpha: 0.0,
            kill: false,
        }
    }

    /// The strokes around `(cx, cy)` at `scale`.
    pub fn strokes(&self, cx: f32, cy: f32, scale: f32) -> [((f32, f32), (f32, f32)); 4] {
        let k = if self.kill { 1.5 } else { 1.0 };
        let (g, l) = (self.gap * scale, self.length * scale * k);
        let d = std::f32::consts::FRAC_1_SQRT_2;
        let stroke = |sx: f32, sy: f32| {
            (
                (cx + sx * d * g, cy + sy * d * g),
                (cx + sx * d * (g + l), cy + sy * d * (g + l)),
            )
        };
        [
            stroke(1.0, -1.0),
            stroke(1.0, 1.0),
            stroke(-1.0, 1.0),
            stroke(-1.0, -1.0),
        ]
    }
}

impl Widget for HitMarker {
    fn type_name(&self) -> &'static str {
        "HitMarker"
    }
    fn paint(&self, cx: &mut PaintCx) {
        if self.alpha <= 0.0 {
            return;
        }
        let (x, y) = cx.content.center();
        let base = if self.kill {
            cx.style.alert
        } else {
            cx.style.color
        };
        let color = faded(base, self.alpha * cx.style.opacity);
        let width = if cx.style.stroke_width > 0.0 {
            cx.style.stroke_width
        } else {
            2.0
        } * cx.scale;
        for (from, to) in self.strokes(x, y, cx.scale) {
            cx.list.push(DrawCmd::Line {
                from,
                to,
                width,
                color,
            });
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("alpha", PropValue::Float(v)) => self.alpha = v.clamp(0.0, 1.0),
            ("kill", PropValue::Bool(v)) => self.kill = v,
            _ => {}
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    any_impl!();
}

/// Drives a [`HitMarker`]: each confirmed hit shows it at full opacity, and it fades over
/// `fade_s`. A kill keeps the kill look until the marker has faded.
#[derive(Debug)]
pub struct HitMarkerFeed {
    pub fade_s: f32,
    alpha: Signal<f32>,
    kill: Signal<bool>,
    left: f32,
}

impl HitMarkerFeed {
    pub fn new(cx: &mut ReactiveCx, fade_s: f32) -> Self {
        Self {
            fade_s: fade_s.max(0.01),
            alpha: cx.signal(0.0),
            kill: cx.signal(false),
            left: 0.0,
        }
    }

    /// A hit-confirm event from gameplay.
    pub fn hit(&mut self, cx: &mut ReactiveCx, kill: bool) {
        let was_kill = self.left > 0.0 && self.kill.get(cx);
        self.left = self.fade_s;
        self.kill.set(cx, kill || was_kill);
        self.alpha.set(cx, 1.0);
    }

    /// Advances by `dt` seconds.
    pub fn tick(&mut self, cx: &mut ReactiveCx, dt: f32) {
        if self.left <= 0.0 {
            return;
        }
        self.left = (self.left - dt.max(0.0)).max(0.0);
        self.alpha.set(cx, self.left / self.fade_s);
        if self.left <= 0.0 {
            self.kill.set(cx, false);
        }
    }

    /// Binds a [`HitMarker`]'s `alpha` and `kill` to this feed.
    pub fn bind(&self, ui: &mut UiTree, cx: &ReactiveCx, marker: UiNodeId) -> Result<(), UiError> {
        let (alpha, kill) = (self.alpha, self.kill);
        ui.bind(cx, marker, "alpha", move |cx| {
            PropValue::Float(alpha.get(cx))
        })?;
        ui.bind(cx, marker, "kill", move |cx| PropValue::Bool(kill.get(cx)))
    }
}

// ----- damage direction -----

/// Arcs around the centre pointing at where damage came from. Property: `arcs`
/// ([`HudData::Damage`]). Style: `alert-color`, `stroke-width` for the band (8 when 0).
#[derive(Clone, Debug, PartialEq)]
pub struct DamageIndicator {
    /// Degrees each arc covers.
    pub sweep: f32,
    pub arcs: Vec<DamageArc>,
}

impl DamageIndicator {
    pub fn new(sweep: f32) -> Self {
        Self {
            sweep: sweep.clamp(5.0, 180.0),
            arcs: Vec::new(),
        }
    }
}

impl Widget for DamageIndicator {
    fn type_name(&self) -> &'static str {
        "DamageIndicator"
    }
    fn paint(&self, cx: &mut PaintCx) {
        let area = cx.content;
        let width = if cx.style.stroke_width > 0.0 {
            cx.style.stroke_width
        } else {
            8.0
        } * cx.scale;
        let radius = (area.w.min(area.h) - width) * 0.5;
        if radius <= 0.0 {
            return;
        }
        let sweep = self.sweep.to_radians();
        for arc in &self.arcs {
            if arc.alpha <= 0.0 {
                continue;
            }
            cx.list.push(DrawCmd::Arc {
                center: area.center(),
                radius,
                width,
                start: arc.bearing.to_radians() - sweep * 0.5,
                sweep,
                color: faded(cx.style.alert, arc.alpha * cx.style.opacity),
            });
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("arcs", PropValue::Hud(HudData::Damage(arcs))) = (name, value) {
            self.arcs = arcs;
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    any_impl!();
}

/// Keeps damage sources as world bearings so an indicator turns with the player, and fades each
/// one over `hold_s`. At most `max` show; a new hit from close to an old one's direction
/// refreshes it.
#[derive(Debug)]
pub struct DamageFeed {
    pub hold_s: f32,
    pub max: usize,
    arcs: Signal<Vec<DamageArc>>,
    /// (world bearing, seconds left, strength)
    sources: Vec<(f32, f32, f32)>,
}

impl DamageFeed {
    pub fn new(cx: &mut ReactiveCx, hold_s: f32, max: usize) -> Self {
        Self {
            hold_s: hold_s.max(0.01),
            max: max.max(1),
            arcs: cx.signal(Vec::new()),
            sources: Vec::new(),
        }
    }

    /// Damage from `world_bearing` degrees (clockwise from north) with `strength` 0 to 1.
    pub fn hit(&mut self, world_bearing: f32, strength: f32) {
        let b = world_bearing.rem_euclid(360.0);
        let s = strength.clamp(0.0, 1.0);
        if let Some(src) = self
            .sources
            .iter_mut()
            .find(|(sb, _, _)| ((sb - b + 540.0).rem_euclid(360.0) - 180.0).abs() < 15.0)
        {
            *src = (b, self.hold_s, src.2.max(s));
            return;
        }
        if self.sources.len() >= self.max {
            self.sources.remove(0);
        }
        self.sources.push((b, self.hold_s, s));
    }

    /// Advances by `dt` and writes the arcs relative to the player's `heading` (degrees
    /// clockwise from north).
    pub fn tick(&mut self, cx: &mut ReactiveCx, dt: f32, heading: f32) {
        for s in &mut self.sources {
            s.1 -= dt.max(0.0);
        }
        self.sources.retain(|s| s.1 > 0.0);
        let hold = self.hold_s;
        let arcs = self
            .sources
            .iter()
            .map(|(b, left, strength)| DamageArc {
                bearing: (b - heading).rem_euclid(360.0),
                alpha: (left / hold).clamp(0.0, 1.0) * strength.max(0.25),
            })
            .collect();
        self.arcs.set(cx, arcs);
    }

    /// Binds a [`DamageIndicator`]'s `arcs` to this feed.
    pub fn bind(&self, ui: &mut UiTree, cx: &ReactiveCx, node: UiNodeId) -> Result<(), UiError> {
        let arcs = self.arcs;
        ui.bind(cx, node, "arcs", move |cx| {
            PropValue::Hud(HudData::Damage(arcs.get(cx)))
        })
    }
}

// ----- kill feed -----

fn row_text(cx: &mut MeasureCx, parts: &[&TextSource], gap: f32) -> Size {
    let mut w = 0.0;
    let mut h: f32 = 0.0;
    for (i, p) in parts.iter().enumerate() {
        let s = cx.text_size(p, None);
        w += s.w + if i > 0 { gap } else { 0.0 };
        h = h.max(s.h);
    }
    Size { w, h }
}

/// Rows of kills, newest at the bottom, each `killer [weapon] victim` with the weapon in
/// `accent-color`, aligned by `text-align`. Property: `entries` ([`HudData::Kills`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KillFeed {
    pub entries: Vec<KillEntry>,
}

impl Widget for KillFeed {
    fn type_name(&self) -> &'static str {
        "KillFeed"
    }
    fn measure(&self, cx: &mut MeasureCx, _max_width: Option<f32>) -> Size {
        let gap = cx.style.gap * cx.scale;
        let mut out = Size::default();
        for (i, e) in self.entries.iter().enumerate() {
            let s = row_text(cx, &[&e.killer, &e.weapon, &e.victim], gap);
            out.w = out.w.max(s.w + 2.0 * gap);
            out.h += s.h + if i > 0 { gap } else { 0.0 };
        }
        out
    }
    fn paint(&self, cx: &mut PaintCx) {
        let s = cx.style;
        let gap = s.gap * cx.scale;
        let size = s.font_size * cx.scale;
        let line = cx.line_height(size);
        let area = cx.content;
        let mut y = area.y;
        for e in &self.entries {
            if e.alpha <= 0.0 {
                y += line + gap;
                continue;
            }
            let texts = [
                e.killer.resolve(cx.strings),
                e.weapon.resolve(cx.strings),
                e.victim.resolve(cx.strings),
            ];
            let widths: Vec<f32> = texts
                .iter()
                .map(|t| cx.layout(t, size, None, TextAlign::Start).width.ceil())
                .collect();
            let total = widths.iter().sum::<f32>() + 2.0 * gap;
            let x0 = match s.text_align {
                TextAlign::Start => area.x + gap,
                TextAlign::Center => area.x + (area.w - total) * 0.5,
                TextAlign::End => area.right() - total - gap,
            };
            if e.highlight {
                let bg = faded(s.background, e.alpha * s.opacity);
                cx.list.rounded(
                    Rect::new(x0 - gap, y, total + 2.0 * gap, line),
                    s.radius * cx.scale,
                    bg,
                    0.0,
                    Color::TRANSPARENT,
                );
            }
            let colors = [s.color, s.accent, s.color];
            let mut x = x0;
            for ((t, w), c) in texts.iter().zip(&widths).zip(colors) {
                let at = Rect::new(x, y, *w + 1.0, line);
                cx.text_px(t, at, TextAlign::Start, false, faded(c, e.alpha), size);
                x += w + gap;
            }
            y += line + gap;
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("entries", PropValue::Hud(HudData::Kills(entries))) = (name, value) {
            let layout = entries.len() != self.entries.len()
                || entries.iter().zip(&self.entries).any(|(a, b)| {
                    a.killer != b.killer || a.weapon != b.weapon || a.victim != b.victim
                });
            self.entries = entries;
            return layout;
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::List
    }
    fn value(&self) -> Option<String> {
        Some(self.entries.len().to_string())
    }
    any_impl!();
}

/// Holds kill feed rows: each shows for `hold_s`, then fades over `fade_s`; at most `max` rows,
/// the oldest leaving first.
#[derive(Debug)]
pub struct KillFeedModel {
    pub hold_s: f32,
    pub fade_s: f32,
    pub max: usize,
    entries: Signal<Vec<KillEntry>>,
    rows: Vec<(KillEntry, f32)>,
}

impl KillFeedModel {
    pub fn new(cx: &mut ReactiveCx, hold_s: f32, fade_s: f32, max: usize) -> Self {
        Self {
            hold_s: hold_s.max(0.0),
            fade_s: fade_s.max(0.0),
            max: max.max(1),
            entries: cx.signal(Vec::new()),
            rows: Vec::new(),
        }
    }

    /// Adds a kill.
    pub fn push(
        &mut self,
        cx: &mut ReactiveCx,
        killer: TextSource,
        weapon: TextSource,
        victim: TextSource,
        highlight: bool,
    ) {
        if self.rows.len() >= self.max {
            self.rows.remove(0);
        }
        self.rows.push((
            KillEntry {
                killer,
                weapon,
                victim,
                highlight,
                alpha: 1.0,
            },
            0.0,
        ));
        self.publish(cx);
    }

    /// Advances by `dt` seconds.
    pub fn tick(&mut self, cx: &mut ReactiveCx, dt: f32) {
        if self.rows.is_empty() {
            return;
        }
        let (hold, fade) = (self.hold_s, self.fade_s);
        for (e, age) in &mut self.rows {
            *age += dt.max(0.0);
            e.alpha = if *age <= hold {
                1.0
            } else if fade > 0.0 {
                (1.0 - (*age - hold) / fade).clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        self.rows.retain(|(e, _)| e.alpha > 0.0);
        self.publish(cx);
    }

    /// Rows showing.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn publish(&self, cx: &mut ReactiveCx) {
        self.entries
            .set(cx, self.rows.iter().map(|(e, _)| e.clone()).collect());
    }

    /// Binds a [`KillFeed`]'s `entries` to this model.
    pub fn bind(&self, ui: &mut UiTree, cx: &ReactiveCx, node: UiNodeId) -> Result<(), UiError> {
        let entries = self.entries;
        ui.bind(cx, node, "entries", move |cx| {
            PropValue::Hud(HudData::Kills(entries.get(cx)))
        })
    }
}

// ----- objectives -----

/// The mission's objectives, one row each: a box (filled in `accent-color` when done, in
/// `alert-color` when failed), the text and its count. Done rows are dimmed. Property:
/// `objectives` ([`HudData::Objectives`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectiveTracker {
    pub objectives: Vec<Objective>,
}

fn objective_label(o: &Objective, strings: &crate::loc::Strings) -> String {
    let text = o.text.resolve(strings);
    match o.progress {
        Some((n, of)) => format!("{text} {n}/{of}"),
        None => text,
    }
}

impl Widget for ObjectiveTracker {
    fn type_name(&self) -> &'static str {
        "Objectives"
    }
    fn measure(&self, cx: &mut MeasureCx, max_width: Option<f32>) -> Size {
        let gap = cx.style.gap * cx.scale;
        let size = cx.style.font_size * cx.scale;
        let mut out = Size::default();
        for (i, o) in self.objectives.iter().enumerate() {
            let label = TextSource::Raw(objective_label(o, cx.strings));
            let box_w = (size * 0.8).round() + gap;
            let s = cx.text_size(&label, max_width.map(|w| (w - box_w).max(1.0)));
            out.w = out.w.max(box_w + s.w);
            out.h += s.h + if i > 0 { gap } else { 0.0 };
        }
        out
    }
    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let s = cx.style;
        let gap = s.gap * cx.scale;
        let size = s.font_size * cx.scale;
        let line = cx.line_height(size);
        let mark = (size * 0.8).round();
        let area = cx.content;
        let mut y = area.y;
        for o in &self.objectives {
            let label = objective_label(o, cx.strings);
            let text_area = Rect::new(area.x + mark + gap, y, (area.w - mark - gap).max(1.0), line);
            let h = cx
                .layout(&label, size, Some(text_area.w), TextAlign::Start)
                .height
                .max(line);
            let box_rect = Rect::new(area.x, y + ((line - mark) * 0.5).round(), mark, mark);
            let (fill, dim) = match o.state {
                ObjectiveState::Active => (Color::TRANSPARENT, 1.0),
                ObjectiveState::Done => (s.accent, 0.6),
                ObjectiveState::Failed => (s.alert, 0.6),
            };
            let outline = match o.state {
                ObjectiveState::Failed => s.alert,
                _ => s.color,
            };
            cx.list.rounded(
                box_rect,
                0.0,
                faded(fill, s.opacity),
                (1.5 * cx.scale).max(1.0),
                faded(outline, s.opacity),
            );
            let color = faded(s.color, dim);
            let at = Rect::new(text_area.x, y, text_area.w, h);
            cx.text_px(&label, at, TextAlign::Start, true, color, size);
            y += h + gap;
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("objectives", PropValue::Hud(HudData::Objectives(list))) = (name, value) {
            let layout = list.len() != self.objectives.len()
                || list
                    .iter()
                    .zip(&self.objectives)
                    .any(|(a, b)| a.text != b.text || a.progress != b.progress);
            self.objectives = list;
            return layout;
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::List
    }
    fn value(&self) -> Option<String> {
        let done = self
            .objectives
            .iter()
            .filter(|o| o.state == ObjectiveState::Done)
            .count();
        Some(format!("{done}/{}", self.objectives.len()))
    }
    any_impl!();
}

// ----- minimap -----

/// Where a map texture lies in the world: the world `(x, z)` at the image's top-left corner and
/// the metres the whole image covers on each axis. North is up (towards smaller `z`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapFrame {
    pub origin: (f64, f64),
    pub size_m: (f64, f64),
}

impl MapFrame {
    /// A world `(x, z)` in image UV (0 to 1 across the image).
    pub fn uv(&self, x: f64, z: f64) -> (f64, f64) {
        (
            (x - self.origin.0) / self.size_m.0.max(1e-6),
            (z - self.origin.1) / self.size_m.1.max(1e-6),
        )
    }
}

/// A minimap: the part of a map texture around the player, markers over it and the player's
/// arrow in the middle. North-up by default; with `rotate` the map turns so the player's
/// heading is up, and with `round` it is a disc, markers clamping to its rim. Properties:
/// `view` ([`HudData::Map`]), `image` (the map texture), `rotate` and `round` (booleans).
/// Style: `background` outside the map, `border-color` for the frame, `color` for the
/// player's arrow, `accent-color` for markers without a colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Minimap {
    pub image: Option<ImageId>,
    pub frame: MapFrame,
    pub view: MapView,
    /// Marker size in reference pixels.
    pub marker_px: f32,
    /// Turn the map with the player, heading up.
    pub rotate: bool,
    /// A round map with a round frame.
    pub round: bool,
}

impl Minimap {
    pub fn new(image: Option<ImageId>, frame: MapFrame) -> Self {
        Self {
            image,
            frame,
            view: MapView::default(),
            marker_px: 6.0,
            rotate: false,
            round: false,
        }
    }

    /// Turns the map with the player's heading, heading up.
    pub fn rotating(mut self) -> Self {
        self.rotate = true;
        self
    }

    /// A round map.
    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }

    /// The turn applied to the world, in radians clockwise: minus the heading when rotating.
    pub fn turn_angle(&self) -> f32 {
        if self.rotate {
            -self.view.heading.to_radians()
        } else {
            0.0
        }
    }

    /// Where a world `(x, z)` falls inside `area`, clamped to the edge (inset by `inset`) when
    /// `clamp` is set; `None` when out of range and not clamped. The bool says it was clamped.
    pub fn place(
        &self,
        area: Rect,
        x: f64,
        z: f64,
        clamp: bool,
        inset: f32,
    ) -> Option<((f32, f32), bool)> {
        let (cx, cy) = area.center();
        let r = self.view.range_m.max(1e-3);
        let d = (
            ((x - self.view.player.0) / r) as f32 * area.w * 0.5,
            ((z - self.view.player.1) / r) as f32 * area.h * 0.5,
        );
        let d = turn(d, self.turn_angle());
        let (px, py) = (cx + d.0, cy + d.1);
        if self.round {
            let radius = (area.w.min(area.h) * 0.5 - inset).max(0.0);
            let len = (d.0 * d.0 + d.1 * d.1).sqrt();
            if len <= radius {
                return Some(((px, py), false));
            }
            if !clamp {
                return None;
            }
            let k = radius / len;
            return Some(((cx + d.0 * k, cy + d.1 * k), true));
        }
        let (lo_x, hi_x) = (area.x + inset, area.right() - inset);
        let (lo_y, hi_y) = (area.y + inset, area.bottom() - inset);
        let inside = px >= lo_x && px <= hi_x && py >= lo_y && py <= hi_y;
        if inside {
            return Some(((px, py), false));
        }
        if !clamp {
            return None;
        }
        // Along the ray from the centre, to the edge it crosses first.
        let (dx, dy) = (px - cx, py - cy);
        let tx = if dx.abs() > 1e-6 {
            (hi_x - cx) / dx.abs()
        } else {
            f32::INFINITY
        };
        let ty = if dy.abs() > 1e-6 {
            (hi_y - cy) / dy.abs()
        } else {
            f32::INFINITY
        };
        let t = tx.min(ty).min(1.0);
        Some(((cx + dx * t, cy + dy * t), true))
    }
}

fn chevron(cx: &mut PaintCx, at: (f32, f32), heading_deg: f32, size: f32, color: Color) {
    let h = heading_deg.to_radians();
    let dir = (h.sin(), -h.cos());
    let side = (-dir.1, dir.0);
    let tip = (at.0 + dir.0 * size, at.1 + dir.1 * size);
    let back = |s: f32| {
        (
            at.0 - dir.0 * size * 0.6 + side.0 * size * 0.7 * s,
            at.1 - dir.1 * size * 0.6 + side.1 * size * 0.7 * s,
        )
    };
    let width = (size * 0.35).max(1.0);
    for b in [back(1.0), back(-1.0)] {
        cx.list.push(DrawCmd::Line {
            from: b,
            to: tip,
            width,
            color,
        });
    }
}

impl Widget for Minimap {
    fn type_name(&self) -> &'static str {
        "Minimap"
    }
    fn paint(&self, cx: &mut PaintCx) {
        let area = cx.content;
        let disc = self
            .round
            .then(|| (area.center(), area.w.min(area.h) * 0.5));
        if self.round {
            let s = cx.style;
            let fill = s.background.with_alpha(s.background.a * s.opacity);
            let half = cx.rect.w.min(cx.rect.h) * 0.5;
            cx.list
                .rounded(cx.rect, half, fill, 0.0, Color::TRANSPARENT);
        } else {
            cx.background();
        }
        let opacity = cx.style.opacity;
        let angle = self.turn_angle();
        cx.list.push(DrawCmd::PushClip(area));
        if let Some(image) = self.image {
            // The visible window in UV, cropped to the image so nothing outside it smears. A
            // turning map needs the window's corners too: √2 wider.
            let reach = if self.rotate {
                std::f64::consts::SQRT_2
            } else {
                1.0
            };
            let (u, v) = self.frame.uv(self.view.player.0, self.view.player.1);
            let du = reach * self.view.range_m / self.frame.size_m.0.max(1e-6);
            let dv = reach * self.view.range_m / self.frame.size_m.1.max(1e-6);
            let (w, h) = (area.w * reach as f32, area.h * reach as f32);
            let (mx, my) = area.center();
            let window = Rect::new(mx - w * 0.5, my - h * 0.5, w, h);
            let (u0, v0, u1, v1) = (u - du, v - dv, u + du, v + dv);
            let (cu0, cv0, cu1, cv1) = (u0.max(0.0), v0.max(0.0), u1.min(1.0), v1.min(1.0));
            if cu1 > cu0 && cv1 > cv0 {
                let to_x = |uu: f64| window.x + ((uu - u0) / (u1 - u0)) as f32 * window.w;
                let to_y = |vv: f64| window.y + ((vv - v0) / (v1 - v0)) as f32 * window.h;
                let rect = Rect::new(
                    to_x(cu0),
                    to_y(cv0),
                    to_x(cu1) - to_x(cu0),
                    to_y(cv1) - to_y(cv0),
                );
                let uv = Rect::new(
                    cu0 as f32,
                    cv0 as f32,
                    (cu1 - cu0) as f32,
                    (cv1 - cv0) as f32,
                );
                let tint = faded(Color::WHITE, opacity);
                if self.rotate || self.round {
                    cx.list.push(DrawCmd::TurnedImage {
                        rect,
                        pivot: area.center(),
                        angle,
                        image,
                        uv,
                        tint,
                        mask: disc,
                    });
                } else {
                    cx.list.push(DrawCmd::Image {
                        rect,
                        image,
                        uv,
                        tint,
                    });
                }
            }
        }
        let size = self.marker_px * cx.scale;
        for m in &self.view.markers {
            let Some((at, _)) = self.place(area, m.x, m.z, m.clamp, size) else {
                continue;
            };
            let color = faded(m.color.unwrap_or(cx.style.accent), opacity);
            match m.shape {
                MarkerShape::Dot => cx.list.push(DrawCmd::Circle {
                    center: at,
                    radius: size * 0.5,
                    color,
                    stroke: 0.0,
                }),
                MarkerShape::Square => cx.list.push(DrawCmd::Rect {
                    rect: Rect::new(at.0 - size * 0.5, at.1 - size * 0.5, size, size),
                    color,
                }),
                MarkerShape::Arrow(h) => chevron(cx, at, h + angle.to_degrees(), size, color),
                MarkerShape::Icon(image) => cx.list.push(DrawCmd::Image {
                    rect: Rect::new(at.0 - size, at.1 - size, size * 2.0, size * 2.0),
                    image,
                    uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                    tint: color,
                }),
            }
        }
        let me = faded(cx.style.color, opacity);
        let heading = if self.rotate { 0.0 } else { self.view.heading };
        chevron(cx, area.center(), heading, size * 1.2, me);
        cx.list.push(DrawCmd::PopClip);
        let s = cx.style;
        if s.border_width > 0.0 {
            let radius = if self.round {
                cx.rect.w.min(cx.rect.h) * 0.5
            } else {
                s.radius * cx.scale
            };
            cx.list.rounded(
                cx.rect,
                radius,
                Color::TRANSPARENT,
                s.border_width * cx.scale,
                faded(s.border_color, opacity),
            );
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("view", PropValue::Hud(HudData::Map(view))) => self.view = view,
            ("image", PropValue::Image(id)) => self.image = Some(id),
            ("rotate", PropValue::Bool(on)) => self.rotate = on,
            ("round", PropValue::Bool(on)) => self.round = on,
            _ => {}
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    fn value(&self) -> Option<String> {
        Some(format!("{:.0}", self.view.heading))
    }
    any_impl!();
}

// ----- markers projected from the world -----

/// A marker at a world position.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldMarker {
    pub pos: WorldPos,
    pub kind: WorldMarkerKind,
    pub label: TextSource,
    pub color: Option<Color>,
    /// A health bar under a nameplate, 0 to 1.
    pub health: Option<f32>,
}

/// Where the camera's projection put a point: screen pixels and the depth in front of the
/// camera (negative behind it, where `x` and `y` are the mirrored projection).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projected {
    pub x: f32,
    pub y: f32,
    pub depth: f32,
}

/// How markers are projected and laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectionDesc {
    /// The screen area markers live in (the HUD's safe area).
    pub viewport: Rect,
    /// Waypoint arrows stay this far inside the viewport.
    pub edge_margin: f32,
    pub camera: WorldPos,
    /// Nameplates start to fade at this distance and are gone at `fade_end_m`.
    pub fade_start_m: f32,
    pub fade_end_m: f32,
    /// The most nameplates shown (`ui.nameplates.max`).
    pub max_nameplates: usize,
    /// A nameplate's box for decluttering, in pixels.
    pub plate: (f32, f32),
}

impl ProjectionDesc {
    /// The nameplate cap setting.
    pub const NAMEPLATES_MAX: &'static str = "ui.nameplates.max";

    /// A description over `viewport` with the defaults: 64 nameplates fading from 30 m to 50 m.
    pub fn new(viewport: Rect, camera: WorldPos) -> Self {
        Self {
            viewport,
            edge_margin: 24.0,
            camera,
            fade_start_m: 30.0,
            fade_end_m: 50.0,
            max_nameplates: 64,
            plate: (120.0, 20.0),
        }
    }

    /// Reads `ui.nameplates.max` by key.
    pub fn with_settings(mut self, get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        if let Some(v) = get(Self::NAMEPLATES_MAX).and_then(|v| v.as_f64()) {
            self.max_nameplates = v.clamp(0.0, 512.0) as usize;
        }
        self
    }
}

/// Projects markers with the camera's `project` callback, clamps waypoints that are off screen
/// or behind to the edge, fades and caps nameplates (nearest first) and moves overlapping ones
/// up until they are clear (or hides them after three tries). Every nameplate is taken to be
/// `desc.plate` in size; [`project_markers_measured`] measures each one.
pub fn project_markers(
    markers: &[WorldMarker],
    desc: &ProjectionDesc,
    project: impl Fn(WorldPos) -> Option<Projected>,
) -> Vec<ScreenMarker> {
    project_markers_measured(markers, desc, project, |_| desc.plate)
}

/// [`project_markers`], decluttering each nameplate by the box `measure` gives it, such as
/// [`nameplate_size`]: its width centred on the point and its height above it. Nameplates
/// carry an [`Occluder`] at their projected point, so a renderer can hide them behind the
/// scene; waypoints show through.
pub fn project_markers_measured(
    markers: &[WorldMarker],
    desc: &ProjectionDesc,
    project: impl Fn(WorldPos) -> Option<Projected>,
    mut measure: impl FnMut(&ScreenMarker) -> (f32, f32),
) -> Vec<ScreenMarker> {
    let vp = desc.viewport;
    let (cx, cy) = vp.center();
    let inner = Rect::new(
        vp.x + desc.edge_margin,
        vp.y + desc.edge_margin,
        (vp.w - 2.0 * desc.edge_margin).max(0.0),
        (vp.h - 2.0 * desc.edge_margin).max(0.0),
    );
    let mut waypoints = Vec::new();
    let mut plates: Vec<ScreenMarker> = Vec::new();
    for m in markers {
        let distance = desc.camera.distance(m.pos) as f32;
        let Some(p) = project(m.pos) else {
            continue;
        };
        let on_screen = p.depth > 0.0 && vp.contains(p.x, p.y);
        let base = ScreenMarker {
            kind: m.kind,
            x: p.x,
            y: p.y,
            distance,
            label: m.label.clone(),
            color: m.color,
            health: m.health,
            alpha: 1.0,
            offscreen: false,
            angle: 0.0,
            occluder: None,
        };
        match m.kind {
            WorldMarkerKind::Waypoint => {
                if on_screen && inner.contains(p.x, p.y) {
                    waypoints.push(base);
                    continue;
                }
                let (mut dx, mut dy) = (p.x - cx, p.y - cy);
                if p.depth <= 0.0 {
                    dx = -dx;
                    dy = -dy;
                    if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
                        dy = 1.0;
                    }
                }
                let half = (inner.w * 0.5, inner.h * 0.5);
                let t = (half.0 / dx.abs().max(1e-6)).min(half.1 / dy.abs().max(1e-6));
                let t = if p.depth > 0.0 { t.min(1.0) } else { t };
                waypoints.push(ScreenMarker {
                    x: cx + dx * t,
                    y: cy + dy * t,
                    offscreen: true,
                    angle: dx.atan2(-dy).to_degrees().rem_euclid(360.0),
                    ..base
                });
            }
            WorldMarkerKind::Nameplate => {
                if !on_screen || distance > desc.fade_end_m {
                    continue;
                }
                let span = (desc.fade_end_m - desc.fade_start_m).max(1e-3);
                let alpha = (1.0 - (distance - desc.fade_start_m) / span).clamp(0.0, 1.0);
                plates.push(ScreenMarker {
                    alpha,
                    occluder: Some(Occluder {
                        anchor: (p.x, p.y),
                        depth: p.depth,
                    }),
                    ..base
                });
            }
        }
    }
    plates.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    let rect_of =
        |m: &ScreenMarker, (pw, ph): (f32, f32)| Rect::new(m.x - pw * 0.5, m.y - ph, pw, ph);
    let mut placed: Vec<(ScreenMarker, Rect)> = Vec::new();
    for mut m in plates {
        if placed.len() >= desc.max_nameplates {
            break;
        }
        let size = measure(&m);
        for _ in 0..4 {
            let r = rect_of(&m, size);
            if !placed.iter().any(|(_, o)| !o.intersect(r).is_empty()) {
                placed.push((m, r));
                break;
            }
            m.y -= size.1;
        }
    }
    waypoints.extend(placed.into_iter().map(|(m, _)| m));
    waypoints
}

/// The box a nameplate takes when [`WorldMarkers`] node `node` draws it: its label's width
/// (or the health bar's, if wider) and the label's line plus the bar. For
/// [`project_markers_measured`].
pub fn nameplate_size(ui: &mut UiTree, node: UiNodeId, marker: &ScreenMarker) -> (f32, f32) {
    let Some(style) = ui.style(node).cloned() else {
        return (0.0, 0.0);
    };
    let scale = ui.desc().scale;
    let label = marker.label.resolve(ui.strings());
    let size = style.font_size * scale;
    let text = ui.text_system();
    let font = text.find_font(&style.font_family, style.font_weight);
    let line = text.line_height_in(font, size);
    let w = text
        .layout_in(font, &label, size, None, TextAlign::Start)
        .width
        .ceil()
        + 2.0;
    match marker.health {
        Some(_) => (w.max(40.0 * scale), line + (3.0 * scale).max(1.0) + 1.0),
        None => (w, line),
    }
}

/// Draws [`ScreenMarker`]s over the whole HUD: waypoints as a ring with the label and distance
/// under it (an arrow on the edge when off screen), nameplates as a label with an optional
/// health bar under it. Give it a box that covers the screen. Property: `markers`
/// ([`HudData::Markers`]). Style: `accent-color` for waypoints, `color` for labels,
/// `alert-color` for health, `border-color` for the health track.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldMarkers {
    pub markers: Vec<ScreenMarker>,
}

impl Widget for WorldMarkers {
    fn type_name(&self) -> &'static str {
        "WorldMarkers"
    }
    fn paint(&self, cx: &mut PaintCx) {
        let s = cx.style;
        let size = s.font_size * cx.scale;
        let line = cx.line_height(size);
        let ring = 6.0 * cx.scale;
        for m in &self.markers {
            let k = m.alpha * s.opacity;
            if k <= 0.0 {
                continue;
            }
            match m.kind {
                WorldMarkerKind::Waypoint => {
                    let color = faded(m.color.unwrap_or(s.accent), k);
                    if m.offscreen {
                        chevron(cx, (m.x, m.y), m.angle, ring * 1.5, color);
                        continue;
                    }
                    cx.list.push(DrawCmd::Circle {
                        center: (m.x, m.y),
                        radius: ring,
                        color,
                        stroke: (2.0 * cx.scale).max(1.0),
                    });
                    let label = m.label.resolve(cx.strings);
                    let text = if label.is_empty() {
                        format!("{:.0} m", m.distance)
                    } else {
                        format!("{label} {:.0} m", m.distance)
                    };
                    let w = cx.layout(&text, size, None, TextAlign::Start).width.ceil() + 2.0;
                    let at = Rect::new(m.x - w * 0.5, m.y + ring + 2.0, w, line);
                    cx.text_px(&text, at, TextAlign::Center, false, faded(s.color, k), size);
                }
                WorldMarkerKind::Nameplate => {
                    if let Some(o) = m.occluder {
                        cx.list.push(DrawCmd::Occlude(Some(o)));
                    }
                    let label = m.label.resolve(cx.strings);
                    let w = cx.layout(&label, size, None, TextAlign::Start).width.ceil() + 2.0;
                    let mut y = m.y - line;
                    if let Some(h) = m.health {
                        let bar_h = (3.0 * cx.scale).max(1.0);
                        let bar_w = w.max(40.0 * cx.scale);
                        let bar = Rect::new(m.x - bar_w * 0.5, m.y - bar_h, bar_w, bar_h);
                        cx.list.push(DrawCmd::Rect {
                            rect: bar,
                            color: faded(s.border_color, k),
                        });
                        cx.list.push(DrawCmd::Rect {
                            rect: Rect::new(bar.x, bar.y, bar.w * h.clamp(0.0, 1.0), bar.h),
                            color: faded(s.alert, k),
                        });
                        y -= bar_h + 1.0;
                    }
                    let color = faded(m.color.unwrap_or(s.color), k);
                    let at = Rect::new(m.x - w * 0.5, y, w, line);
                    cx.text_px(&label, at, TextAlign::Center, false, color, size);
                    if m.occluder.is_some() {
                        cx.list.push(DrawCmd::Occlude(None));
                    }
                }
            }
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("markers", PropValue::Hud(HudData::Markers(m))) = (name, value) {
            self.markers = m;
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Group
    }
    any_impl!();
}
