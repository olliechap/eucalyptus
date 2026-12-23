//! Styles and style sheets: a CSS subset with type, `.class`, `#id` and state selectors joined
//! by descendant (`Panel Text`) and child (`Panel > Text`) combinators, `--variables`, and
//! properties for layout, paint and text (`font-family`, `font-weight`, `text-shadow`,
//! `box-shadow`).
//!
//! Colour, accent colour and the text properties are inherited: an element starts from its
//! parent's computed values for them ([`Style::inherit_from`]). `inherit` on any property takes
//! the parent's value. A length may be given in `em`: the element's own font size times the
//! number, or the parent's in `font-size` itself.

use std::collections::BTreeMap;

use crate::anim::PropertyTrack;
use crate::geom::{Color, Edges};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Length {
    #[default]
    Auto,
    Px(f32),
    /// A share of the parent, 0 to 1.
    Percent(f32),
}

/// A grid track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    Px(f32),
    Fr(f32),
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Display {
    #[default]
    Flex,
    Grid,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlexDirection {
    Row,
    #[default]
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

/// How glyphs are drawn (`text-rendering`, inherited), UI-10.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextRendering {
    /// `auto`: distance-field glyphs at or above `ui.msdf.min_px`, hinted bitmaps below.
    #[default]
    Auto,
    /// `geometricPrecision`: always distance-field glyphs, for text that a `transform` scales
    /// or that is drawn into the world.
    Geometric,
    /// `optimizeLegibility` or `optimizeSpeed`: always hinted bitmaps at the drawn size.
    Hinted,
}

/// A shadow under text (`text-shadow: 0 1 3 #00000099`): an offset, a blur radius and a
/// colour. Lengths are reference pixels, scaled with the UI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextShadow {
    pub dx: f32,
    pub dy: f32,
    /// Blur radius; 0 is a hard shadow.
    pub blur: f32,
    pub color: Color,
}

/// A shadow under a box (`box-shadow: 0 4 12 2 #00000080`): an offset, a blur radius, a
/// spread and a colour. Lengths are reference pixels, scaled with the UI. The shadow is drawn
/// whole under the box, not cut out where the box covers it, so a see-through background
/// shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShadow {
    pub dx: f32,
    pub dy: f32,
    /// Blur radius; 0 is a sharp edge.
    pub blur: f32,
    /// Grows (or, negative, shrinks) the shadow's box on every side.
    pub spread: f32,
    pub color: Color,
}

/// Every style property a node can have.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub display: Display,
    pub direction: FlexDirection,
    pub wrap: bool,
    pub justify: Justify,
    pub align_items: Align,
    pub gap: f32,
    pub padding: Edges,
    pub margin: Edges,
    pub width: Length,
    pub height: Length,
    pub min_width: Length,
    pub min_height: Length,
    pub max_width: Length,
    pub max_height: Length,
    pub grow: f32,
    pub shrink: f32,
    pub columns: Vec<Track>,
    pub rows: Vec<Track>,
    /// Grid column start (1-based) and span.
    pub column: Option<(i16, u16)>,
    pub row: Option<(i16, u16)>,
    pub absolute: bool,
    pub left: Length,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
    /// Children are clipped to this node's box.
    pub clip: bool,
    pub background: Color,
    pub border_width: f32,
    pub border_color: Color,
    pub radius: f32,
    pub color: Color,
    /// Fill colour for slider tracks, progress bars, toggles and stick dots.
    pub accent: Color,
    /// Fill colour a meter switches to below its threshold (`alert-color`).
    pub alert: Color,
    pub font_size: f32,
    /// Font families to try in order (`font-family`). Empty uses the head of the font chain.
    pub font_family: Vec<String>,
    /// `font-weight`, 1 to 1000; picks the nearest weight among a family's fonts.
    pub font_weight: Option<u16>,
    pub text_shadow: Option<TextShadow>,
    pub box_shadow: Option<BoxShadow>,
    /// Line width for drawn strokes, such as a ring meter's band (`stroke-width`). 0 lets the
    /// widget choose.
    pub stroke_width: f32,
    pub text_align: TextAlign,
    /// `text-rendering`: distance-field or hinted glyphs.
    pub text_rendering: TextRendering,
    pub opacity: f32,
    /// `transform: translate(x, y) scale(s)`: moves and scales the element and everything in
    /// it about its centre when it is drawn. Layout and hit testing do not see it.
    pub translate: (f32, f32),
    pub scale: f32,
    /// `transition`: which properties ease to a new value, and how.
    pub transitions: Vec<Transition>,
    /// `animation`: the `@keyframes` the element plays, later ones over earlier ones.
    pub animations: Vec<Animation>,
}

/// A property that can transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionProperty {
    /// Every property below.
    All,
    Opacity,
    /// `translate` and `scale`.
    Transform,
    Color,
    Background,
    BorderColor,
    AccentColor,
}

/// An easing curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Easing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Easing {
    /// Progress at `t` in 0..1.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::EaseIn => t * t * t,
            Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
            Easing::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
        }
    }
}

/// One `transition` entry: a property eases over `duration` seconds after `delay` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    pub property: TransitionProperty,
    pub duration: f32,
    pub delay: f32,
    pub easing: Easing,
}

/// One `animation` entry (UI-42): plays the `@keyframes` called `name`.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub name: String,
    /// Seconds for one run of the keyframes.
    pub duration: f32,
    pub delay: f32,
    /// The curve between each pair of keyframes that sets none of its own.
    pub easing: Easing,
    /// How many times it runs; `None` runs until it is taken away.
    pub iterations: Option<u32>,
    /// Every second run goes backwards.
    pub alternate: bool,
    /// The first keyframe shows during the delay (`backwards` or `both`).
    pub fill_backwards: bool,
    /// The last keyframe stays after the end (`forwards` or `both`).
    pub fill_forwards: bool,
}

impl Style {
    /// The transition that covers `property`, if any: the last one naming it or `all`.
    pub fn transition_for(&self, property: TransitionProperty) -> Option<&Transition> {
        self.transitions
            .iter()
            .rev()
            .find(|t| t.property == property || t.property == TransitionProperty::All)
    }
}

impl Style {
    /// Takes the inherited properties from `parent`: colour, accent colour, font size, family
    /// and weight, text shadow, text alignment and text rendering.
    pub fn inherit_from(&mut self, parent: &Style) {
        self.color = parent.color;
        self.accent = parent.accent;
        self.font_size = parent.font_size;
        self.font_family.clone_from(&parent.font_family);
        self.font_weight = parent.font_weight;
        self.text_shadow = parent.text_shadow;
        self.text_align = parent.text_align;
        self.text_rendering = parent.text_rendering;
    }

    /// True when an inherited property differs, so the element's children must restyle.
    pub fn inherited_differs(&self, other: &Style) -> bool {
        self.color != other.color
            || self.accent != other.accent
            || self.font_size != other.font_size
            || self.font_family != other.font_family
            || self.font_weight != other.font_weight
            || self.text_shadow != other.text_shadow
            || self.text_align != other.text_align
            || self.text_rendering != other.text_rendering
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            display: Display::Flex,
            direction: FlexDirection::Column,
            wrap: false,
            justify: Justify::Start,
            align_items: Align::Stretch,
            gap: 0.0,
            padding: Edges::default(),
            margin: Edges::default(),
            width: Length::Auto,
            height: Length::Auto,
            min_width: Length::Auto,
            min_height: Length::Auto,
            max_width: Length::Auto,
            max_height: Length::Auto,
            grow: 0.0,
            shrink: 1.0,
            columns: Vec::new(),
            rows: Vec::new(),
            column: None,
            row: None,
            absolute: false,
            left: Length::Auto,
            top: Length::Auto,
            right: Length::Auto,
            bottom: Length::Auto,
            clip: false,
            background: Color::TRANSPARENT,
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
            radius: 0.0,
            color: Color::WHITE,
            accent: Color::WHITE,
            alert: Color::WHITE,
            font_size: 16.0,
            font_family: Vec::new(),
            font_weight: None,
            text_shadow: None,
            box_shadow: None,
            stroke_width: 0.0,
            text_align: TextAlign::Start,
            text_rendering: TextRendering::Auto,
            opacity: 1.0,
            translate: (0.0, 0.0),
            scale: 1.0,
            transitions: Vec::new(),
            animations: Vec::new(),
        }
    }
}

/// Interaction states a selector can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct States {
    pub focus: bool,
    pub hover: bool,
    pub pressed: bool,
    pub disabled: bool,
    pub checked: bool,
}

/// What a selector matches against.
pub struct StyleTarget<'a> {
    pub type_name: &'a str,
    pub id: Option<&'a str>,
    pub classes: &'a [String],
    pub states: States,
}

/// One compound selector: a type, an id, classes and states that one element must all match.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct Compound {
    type_name: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    states: Vec<String>,
}

impl Compound {
    fn parse(text: &str) -> Result<Self, String> {
        let mut sel = Compound::default();
        let mut rest = text;
        let take_name = |s: &str| -> usize { s.find(['.', '#', ':']).unwrap_or(s.len()) };
        let n = take_name(rest);
        if n > 0 {
            let name = &rest[..n];
            if name != "*" {
                sel.type_name = Some(name.to_string());
            }
            rest = &rest[n..];
        }
        while let Some(c) = rest.chars().next() {
            let body = &rest[1..];
            let n = take_name(body);
            let name = body[..n].to_string();
            if name.is_empty() {
                return Err(format!("empty name in selector {text}"));
            }
            match c {
                '.' => sel.classes.push(name),
                '#' => sel.id = Some(name),
                ':' => {
                    if name == "root" {
                        sel.type_name = Some(":root".into());
                    } else if ["focus", "hover", "pressed", "disabled", "checked"]
                        .contains(&name.as_str())
                    {
                        sel.states.push(name);
                    } else {
                        return Err(format!("unknown state :{name}"));
                    }
                }
                _ => unreachable!("take_name stops at . # :"),
            }
            rest = &body[n..];
        }
        Ok(sel)
    }

    fn specificity(&self) -> (u8, u8, u8) {
        (
            u8::from(self.id.is_some()),
            (self.classes.len() + self.states.len()).min(255) as u8,
            u8::from(self.type_name.is_some()),
        )
    }

    fn matches(&self, t: &StyleTarget) -> bool {
        if self.type_name.as_deref().is_some_and(|n| n != t.type_name) {
            return false;
        }
        if self.id.is_some() && self.id.as_deref() != t.id {
            return false;
        }
        if !self.classes.iter().all(|c| t.classes.contains(c)) {
            return false;
        }
        self.states.iter().all(|s| match s.as_str() {
            "focus" => t.states.focus,
            "hover" => t.states.hover,
            "pressed" => t.states.pressed,
            "disabled" => t.states.disabled,
            "checked" => t.states.checked,
            _ => false,
        })
    }
}

/// How a compound relates to the one on its right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    /// `A B`: any ancestor.
    Descendant,
    /// `A > B`: the parent.
    Child,
}

/// A complex selector: the subject (the rightmost compound) and the compounds to its left,
/// nearest first, each with its combinator.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct Selector {
    subject: Compound,
    ancestors: Vec<(Combinator, Compound)>,
}

impl Selector {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty selector".into());
        }
        let spaced = text.replace('>', " > ");
        let mut compounds: Vec<Compound> = Vec::new();
        let mut combinators: Vec<Combinator> = Vec::new();
        let mut pending: Option<Combinator> = None;
        for piece in spaced.split_whitespace() {
            if piece == ">" {
                if compounds.is_empty() || pending.is_some() {
                    return Err(format!("`>` needs a selector on each side: {text}"));
                }
                pending = Some(Combinator::Child);
                continue;
            }
            let compound = Compound::parse(piece)?;
            if !compounds.is_empty() {
                combinators.push(pending.take().unwrap_or(Combinator::Descendant));
            }
            compounds.push(compound);
        }
        if pending.is_some() || compounds.is_empty() {
            return Err(format!("`>` needs a selector on each side: {text}"));
        }
        if compounds.len() > 1
            && compounds
                .iter()
                .any(|c| c.type_name.as_deref() == Some(":root"))
        {
            return Err(format!(":root stands alone: {text}"));
        }
        let subject = compounds.pop().unwrap_or_default();
        let ancestors = combinators
            .into_iter()
            .rev()
            .zip(compounds.into_iter().rev())
            .collect();
        Ok(Selector { subject, ancestors })
    }

    fn is_root(&self) -> bool {
        self.subject.type_name.as_deref() == Some(":root")
    }

    fn has_combinators(&self) -> bool {
        !self.ancestors.is_empty()
    }

    fn specificity(&self) -> (u8, u8, u8) {
        let mut s = self.subject.specificity();
        for (_, c) in &self.ancestors {
            let (a, b, t) = c.specificity();
            s = (
                s.0.saturating_add(a),
                s.1.saturating_add(b),
                s.2.saturating_add(t),
            );
        }
        s
    }

    /// True when `target` matches, with its ancestors given nearest first.
    pub(crate) fn matches(&self, target: &StyleTarget, ancestors: &[StyleTarget]) -> bool {
        self.subject.matches(target) && Self::match_from(&self.ancestors, ancestors)
    }

    fn match_from(selectors: &[(Combinator, Compound)], ancestors: &[StyleTarget]) -> bool {
        let Some(((combinator, compound), rest)) = selectors.split_first() else {
            return true;
        };
        match combinator {
            Combinator::Child => ancestors
                .split_first()
                .is_some_and(|(parent, up)| compound.matches(parent) && Self::match_from(rest, up)),
            Combinator::Descendant => (0..ancestors.len()).any(|k| {
                compound.matches(&ancestors[k]) && Self::match_from(rest, &ancestors[k + 1..])
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    selector: Selector,
    order: usize,
    decls: Vec<(String, String)>,
    lines: Vec<usize>,
}

/// A problem in a style sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleDiagnostic {
    pub line: usize,
    pub message: String,
}

/// Compiled rules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleSheet {
    rules: Vec<Rule>,
    vars: BTreeMap<String, String>,
    keyframes: BTreeMap<String, Vec<Keyframe>>,
}

/// One block of a `@keyframes`: its declarations, checked when parsed, at one time (0 to 1).
#[derive(Clone, Debug, PartialEq)]
struct Keyframe {
    at: f32,
    decls: Vec<(String, String)>,
    lines: Vec<usize>,
}

/// The declarations of a rule's body, whose first line is `line`, each with its line.
fn declarations(
    body: &str,
    mut line: usize,
    problems: &mut Vec<StyleDiagnostic>,
) -> (Vec<(String, String)>, Vec<usize>) {
    let mut decls = Vec::new();
    let mut lines = Vec::new();
    for part in body.split(';') {
        let here = line + leading_lines(part);
        line += newlines(part);
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, value)) = part.split_once(':') else {
            problems.push(StyleDiagnostic {
                line: here,
                message: format!("expected `name: value`, found `{part}`"),
            });
            continue;
        };
        decls.push((name.trim().to_string(), value.trim().to_string()));
        lines.push(here);
    }
    (decls, lines)
}

fn newlines(t: &str) -> usize {
    t.matches('\n').count()
}

/// The newlines before `t`'s first word.
fn leading_lines(t: &str) -> usize {
    newlines(&t[..t.len() - t.trim_start().len()])
}

/// The index of the brace that closes a block whose text starts at `text`, one level deep.
fn block_end(text: &str) -> Option<usize> {
    let mut depth = 1;
    for (i, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The blocks of a `@keyframes`, in time order; `line` is the line its body starts on.
fn keyframes(body: &str, mut line: usize, problems: &mut Vec<StyleDiagnostic>) -> Vec<Keyframe> {
    let mut frames = Vec::new();
    let mut rest = body;
    while !rest.trim().is_empty() {
        let block = rest
            .find('{')
            .and_then(|open| Some((open, open + 1 + rest[open + 1..].find('}')?)));
        let Some((open, close)) = block else {
            problems.push(StyleDiagnostic {
                line: line + leading_lines(rest),
                message: "@keyframes: expected `50% { ... }`".into(),
            });
            break;
        };
        let head = &rest[..open];
        let (decls, lines) = declarations(&rest[open + 1..close], line + newlines(head), problems);
        for time in head.split(',') {
            let time = time.trim();
            let at = match time {
                "from" => Some(0.0),
                "to" => Some(1.0),
                _ => time
                    .strip_suffix('%')
                    .and_then(|p| p.trim().parse::<f32>().ok())
                    .map(|p| p / 100.0)
                    .filter(|p| (0.0..=1.0).contains(p)),
            };
            match at {
                Some(at) => frames.push(Keyframe {
                    at,
                    decls: decls.clone(),
                    lines: lines.clone(),
                }),
                None => problems.push(StyleDiagnostic {
                    line: line + leading_lines(head),
                    message: format!("@keyframes: not `from`, `to` or a percentage: `{time}`"),
                }),
            }
        }
        line += newlines(&rest[..=close]);
        rest = &rest[close + 1..];
    }
    frames.sort_by(|a, b| a.at.total_cmp(&b.at));
    frames
}

/// The property a keyframe's declaration animates, or `None` for its own easing.
fn keyframe_property(name: &str) -> Result<Option<TransitionProperty>, String> {
    if name == "animation-timing-function" {
        return Ok(None);
    }
    transition_property(name)
        .filter(|p| *p != TransitionProperty::All)
        .map(Some)
        .ok_or_else(|| format!("{name} cannot be animated"))
}

impl StyleSheet {
    /// Parses a sheet. Every problem is reported with its line.
    pub fn parse(src: &str) -> Result<StyleSheet, Vec<StyleDiagnostic>> {
        let mut sheet = StyleSheet::default();
        let mut problems = Vec::new();
        let text = strip_comments(src);
        let mut line = 1;
        let mut rest = text.as_str();
        while !rest.trim().is_empty() {
            let Some(open) = rest.find('{') else {
                problems.push(StyleDiagnostic {
                    line,
                    message: "text after the last rule".into(),
                });
                break;
            };
            let at_rule = rest[..open].trim().strip_prefix('@').map(str::trim);
            let end = match at_rule {
                Some(_) => block_end(&rest[open + 1..]),
                None => rest[open + 1..].find('}'),
            };
            let Some(close) = end.map(|c| c + open + 1) else {
                problems.push(StyleDiagnostic {
                    line,
                    message: "a rule has no closing brace".into(),
                });
                break;
            };
            let head = &rest[..open];
            let body = &rest[open + 1..close];
            let rule_line = line + leading_lines(head);
            let body_line = line + newlines(head);
            line += newlines(&rest[..=close]);
            rest = &rest[close + 1..];
            if let Some(rule) = at_rule {
                match rule.split_once(char::is_whitespace) {
                    Some(("keyframes", name)) if is_animation_name(name.trim()) => {
                        let frames = keyframes(body, body_line, &mut problems);
                        sheet.keyframes.insert(name.trim().to_string(), frames);
                    }
                    _ => problems.push(StyleDiagnostic {
                        line: rule_line,
                        message: format!("expected `@keyframes name`, found `@{rule}`"),
                    }),
                }
                continue;
            }
            let (decls, lines) = declarations(body, body_line, &mut problems);
            for selector in head.split(',') {
                match Selector::parse(selector) {
                    Ok(sel) if sel.is_root() => {
                        for (name, value) in &decls {
                            if let Some(var) = name.strip_prefix("--") {
                                sheet.vars.insert(var.to_string(), value.clone());
                            }
                        }
                    }
                    Ok(sel) => {
                        let order = sheet.rules.len();
                        sheet.rules.push(Rule {
                            selector: sel,
                            order,
                            decls: decls.clone(),
                            lines: lines.clone(),
                        });
                    }
                    Err(message) => problems.push(StyleDiagnostic {
                        line: rule_line,
                        message,
                    }),
                }
            }
        }
        // Check every declaration against a scratch style.
        let mut checked = std::collections::BTreeSet::new();
        for rule in &sheet.rules {
            for ((name, value), line) in rule.decls.iter().zip(&rule.lines) {
                let mut scratch = Style::default();
                let parent = Style::default();
                let cx = Cx::new(&sheet.vars, &parent);
                if let Err(message) = apply(&mut scratch, name, value, &cx) {
                    // A rule with several selectors repeats its declarations; report once.
                    if checked.insert((*line, message.clone())) {
                        problems.push(StyleDiagnostic {
                            line: *line,
                            message,
                        });
                    }
                }
            }
        }
        for frame in sheet.keyframes.values().flatten() {
            for ((name, value), line) in frame.decls.iter().zip(&frame.lines) {
                let checked_value = keyframe_property(name).and_then(|property| {
                    let mut scratch = Style::default();
                    let parent = Style::default();
                    if value.trim() == "inherit" {
                        return Err("inherit does not work in @keyframes".into());
                    }
                    match property {
                        Some(_) => apply(&mut scratch, name, value, &Cx::new(&sheet.vars, &parent)),
                        None => easing(resolve_var(value, &sheet.vars)?)
                            .map(|_| ())
                            .ok_or_else(|| format!("{name}: {value}")),
                    }
                });
                if let Err(message) = checked_value
                    && checked.insert((*line, message.clone()))
                {
                    problems.push(StyleDiagnostic {
                        line: *line,
                        message,
                    });
                }
            }
        }
        if problems.is_empty() {
            Ok(sheet)
        } else {
            Err(problems)
        }
    }

    /// Adds another sheet's rules after this one's, so they win ties.
    pub fn extend(&mut self, other: StyleSheet) {
        let base = self.rules.len();
        for mut rule in other.rules {
            rule.order += base;
            self.rules.push(rule);
        }
        self.vars.extend(other.vars);
        self.keyframes.extend(other.keyframes);
    }

    /// The `@keyframes` called `name`, one track for each property it animates (UI-42).
    pub(crate) fn tracks(&self, name: &str) -> Option<Vec<PropertyTrack>> {
        let frames = self.keyframes.get(name)?;
        let parent = Style::default();
        let cx = Cx::new(&self.vars, &parent);
        let mut tracks: Vec<PropertyTrack> = Vec::new();
        for frame in frames {
            let own = frame
                .decls
                .iter()
                .rev()
                .find(|(n, _)| n == "animation-timing-function")
                .and_then(|(_, v)| easing(resolve_var(v, &self.vars).ok()?));
            for (name, value) in &frame.decls {
                let Ok(Some(property)) = keyframe_property(name) else {
                    continue;
                };
                let mut style = Style::default();
                if apply(&mut style, name, value, &cx).is_err() {
                    continue;
                }
                let i = tracks
                    .iter()
                    .position(|t| t.property == property)
                    .unwrap_or_else(|| {
                        tracks.push(PropertyTrack::new(property));
                        tracks.len() - 1
                    });
                tracks[i].set(frame.at, &style, own);
            }
        }
        Some(tracks)
    }

    /// The style for a target: matching rules by specificity, then source order, applied over
    /// the defaults, then `inline`. Rules with combinators match no target here; use
    /// [`StyleSheet::resolve_in`] with the target's ancestors.
    pub fn resolve(&self, target: &StyleTarget, inline: &[(String, String)]) -> Style {
        self.resolve_in(target, &[], inline)
    }

    /// Like [`StyleSheet::resolve`], for a target whose ancestors are given nearest first, so
    /// descendant and child selectors can match.
    pub fn resolve_in(
        &self,
        target: &StyleTarget,
        ancestors: &[StyleTarget],
        inline: &[(String, String)],
    ) -> Style {
        self.resolve_under(target, ancestors, &Style::default(), inline)
    }

    /// Like [`StyleSheet::resolve_in`], for a target whose parent's computed style is
    /// `parent`: the target inherits from it, `inherit` copies from it, and `em` in
    /// `font-size` is its font size. Font sizes resolve first, so `em` elsewhere is the
    /// target's own size whatever the declaration order.
    pub fn resolve_under(
        &self,
        target: &StyleTarget,
        ancestors: &[StyleTarget],
        parent: &Style,
        inline: &[(String, String)],
    ) -> Style {
        let mut matched: Vec<&Rule> = self
            .rules
            .iter()
            .filter(|r| r.selector.matches(target, ancestors))
            .collect();
        matched.sort_by_key(|r| (r.selector.specificity(), r.order));
        let decls: Vec<&(String, String)> = matched
            .into_iter()
            .flat_map(|rule| &rule.decls)
            .chain(inline)
            .collect();
        let mut style = Style::default();
        style.inherit_from(parent);
        let cx = Cx::new(&self.vars, parent);
        for (name, value) in decls.iter().filter(|(name, _)| name == "font-size") {
            let _ = apply(&mut style, name, value, &cx);
        }
        let cx = Cx {
            em: style.font_size,
            ..cx
        };
        for (name, value) in decls.iter().filter(|(name, _)| name != "font-size") {
            let _ = apply(&mut style, name, value, &cx);
        }
        style
    }

    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }

    /// True when a rule sets a property to `inherit`, so any change to an element's style can
    /// restyle its children.
    pub fn uses_inherit(&self) -> bool {
        self.rules
            .iter()
            .any(|r| r.decls.iter().any(|(_, v)| v.trim() == "inherit"))
    }

    /// True when a rule uses a descendant or child combinator, so a change to an element's
    /// classes, id or states can restyle the elements under it.
    pub fn has_combinators(&self) -> bool {
        self.rules.iter().any(|r| r.selector.has_combinators())
    }
}

fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start..].find("*/") {
            Some(end) => {
                // Keep line numbers.
                out.extend(rest[start..start + end].matches('\n').map(|_| '\n'));
                rest = &rest[start + end + 2..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn resolve_var<'a>(value: &'a str, vars: &'a BTreeMap<String, String>) -> Result<&'a str, String> {
    let v = value.trim();
    if let Some(inner) = v.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) {
        let name = inner.trim().trim_start_matches("--");
        return vars
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("unknown variable --{name}"));
    }
    Ok(v)
}

/// What a declaration is applied in: the sheet's variables, the font size `em` stands for,
/// and the parent's computed style.
#[derive(Clone, Copy)]
struct Cx<'a> {
    vars: &'a BTreeMap<String, String>,
    em: f32,
    parent: &'a Style,
}

impl<'a> Cx<'a> {
    /// `em` is the parent's font size, as in `font-size`.
    fn new(vars: &'a BTreeMap<String, String>, parent: &'a Style) -> Self {
        Self {
            vars,
            em: parent.font_size,
            parent,
        }
    }
}

/// A length in reference pixels: a number, `Npx`, or `Nem` (`em` font sizes).
fn px(v: &str, em: f32) -> Result<f32, String> {
    match v.trim().strip_suffix("em") {
        Some(n) => n
            .parse::<f32>()
            .ok()
            .map(|n| n * em)
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("not a length: {v}")),
        None => number(v),
    }
}

fn number(v: &str) -> Result<f32, String> {
    v.trim()
        .trim_end_matches("px")
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("not a number: {v}"))
}

fn length(v: &str, em: f32) -> Result<Length, String> {
    let v = v.trim();
    if v == "auto" {
        return Ok(Length::Auto);
    }
    if let Some(p) = v.strip_suffix('%') {
        return Ok(Length::Percent(number(p)? / 100.0));
    }
    Ok(Length::Px(px(v, em)?))
}

fn color(v: &str) -> Result<Color, String> {
    match v.trim() {
        "transparent" => Ok(Color::TRANSPARENT),
        "white" => Ok(Color::WHITE),
        "black" => Ok(Color::BLACK),
        other => Color::parse_hex(other).ok_or_else(|| format!("not a colour: {other}")),
    }
}

fn edges(v: &str, vars: &BTreeMap<String, String>, em: f32) -> Result<Edges, String> {
    let parts: Vec<f32> = v
        .split_whitespace()
        .map(|p| resolve_var(p, vars).and_then(|p| px(p, em)))
        .collect::<Result<_, _>>()?;
    Ok(match parts.as_slice() {
        [a] => Edges::all(*a),
        [v, h] => Edges {
            top: *v,
            right: *h,
            bottom: *v,
            left: *h,
        },
        [t, r, b, l] => Edges {
            top: *t,
            right: *r,
            bottom: *b,
            left: *l,
        },
        _ => return Err(format!("expected 1, 2 or 4 values: {v}")),
    })
}

fn tracks(v: &str) -> Result<Vec<Track>, String> {
    v.split_whitespace()
        .map(|t| {
            if t == "auto" {
                Ok(Track::Auto)
            } else if let Some(fr) = t.strip_suffix("fr") {
                Ok(Track::Fr(number(fr)?))
            } else {
                Ok(Track::Px(number(t)?))
            }
        })
        .collect()
}

/// `text-shadow`: `none`, or two or three lengths (x, y, blur) and a colour in either order.
fn text_shadow(
    v: &str,
    vars: &BTreeMap<String, String>,
    em: f32,
) -> Result<Option<TextShadow>, String> {
    if v.trim() == "none" {
        return Ok(None);
    }
    let mut lengths = Vec::new();
    let mut shadow_color = None;
    for token in v.split_whitespace() {
        let token = resolve_var(token, vars)?;
        if let Ok(n) = px(token, em) {
            lengths.push(n);
        } else if shadow_color.is_none() {
            shadow_color = Some(color(token)?);
        } else {
            return Err(format!("text-shadow: two colours in {v}"));
        }
    }
    let (dx, dy, blur) = match lengths.as_slice() {
        [x, y] => (*x, *y, 0.0),
        [x, y, b] => (*x, *y, b.max(0.0)),
        _ => return Err(format!("text-shadow: expected x y [blur] colour: {v}")),
    };
    Ok(Some(TextShadow {
        dx,
        dy,
        blur,
        color: shadow_color.unwrap_or(Color::BLACK),
    }))
}

/// `box-shadow`: `none`, or two to four lengths (x, y, blur, spread) and a colour in either
/// order.
fn box_shadow(
    v: &str,
    vars: &BTreeMap<String, String>,
    em: f32,
) -> Result<Option<BoxShadow>, String> {
    if v.trim() == "none" {
        return Ok(None);
    }
    let mut lengths = Vec::new();
    let mut shadow_color = None;
    for token in v.split_whitespace() {
        let token = resolve_var(token, vars)?;
        if let Ok(n) = px(token, em) {
            lengths.push(n);
        } else if shadow_color.is_none() {
            shadow_color = Some(color(token)?);
        } else {
            return Err(format!("box-shadow: two colours in {v}"));
        }
    }
    let (dx, dy, blur, spread) = match lengths.as_slice() {
        [x, y] => (*x, *y, 0.0, 0.0),
        [x, y, b] => (*x, *y, b.max(0.0), 0.0),
        [x, y, b, s] => (*x, *y, b.max(0.0), *s),
        _ => {
            return Err(format!(
                "box-shadow: expected x y [blur [spread]] colour: {v}"
            ))
        }
    };
    Ok(Some(BoxShadow {
        dx,
        dy,
        blur,
        spread,
        color: shadow_color.unwrap_or(Color::BLACK),
    }))
}

/// `font-family`: names separated by commas, quoted or not.
fn font_family(v: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = v
        .split(',')
        .map(|n| n.trim().trim_matches(['"', '\'']).trim().to_string())
        .collect();
    if names.iter().any(String::is_empty) {
        return Err(format!("font-family: empty name in {v}"));
    }
    Ok(names)
}

/// `font-weight`: `normal`, `bold` or a number from 1 to 1000.
fn font_weight(v: &str) -> Result<u16, String> {
    match v.trim() {
        "normal" => Ok(400),
        "bold" => Ok(700),
        other => other
            .parse::<u16>()
            .ok()
            .filter(|w| (1..=1000).contains(w))
            .ok_or_else(|| format!("font-weight: {other}")),
    }
}

/// `none`, or `translate(x, y)` and `scale(s)` in either order.
fn transform(v: &str) -> Result<((f32, f32), f32), String> {
    let mut translate = (0.0, 0.0);
    let mut scale = 1.0;
    let mut rest = v.trim();
    if rest == "none" {
        return Ok((translate, scale));
    }
    while !rest.is_empty() {
        let (name, after) = rest
            .split_once('(')
            .ok_or_else(|| format!("transform: {v}"))?;
        let (args, after) = after
            .split_once(')')
            .ok_or_else(|| format!("transform: {v}"))?;
        let args: Vec<&str> = args.split(',').map(str::trim).collect();
        match (name.trim(), args.as_slice()) {
            ("translate", [x, y]) => translate = (number(x)?, number(y)?),
            ("translate", [x]) => translate = (number(x)?, 0.0),
            ("scale", [s]) => scale = number(s)?.max(0.0),
            _ => return Err(format!("transform: {v}")),
        }
        rest = after.trim();
    }
    Ok((translate, scale))
}

/// `none`, or comma-separated `property duration [easing] [delay]`, as in CSS.
fn transitions(v: &str) -> Result<Vec<Transition>, String> {
    if v.trim() == "none" {
        return Ok(Vec::new());
    }
    v.split(',')
        .map(|entry| {
            let mut words = entry.split_whitespace();
            let name = words.next().unwrap_or("");
            let property =
                transition_property(name).ok_or_else(|| format!("transition: {name}"))?;
            let mut times = Vec::new();
            let mut curve = Easing::Linear;
            for word in words {
                match easing(word) {
                    Some(e) => curve = e,
                    None => times.push(seconds(word)?),
                }
            }
            match times[..] {
                [duration] | [duration, _] => Ok(Transition {
                    property,
                    duration,
                    delay: times.get(1).copied().unwrap_or(0.0),
                    easing: curve,
                }),
                _ => Err(format!("transition needs a duration: {entry}")),
            }
        })
        .collect()
}

/// A property's name in `transition` and `@keyframes`.
fn transition_property(name: &str) -> Option<TransitionProperty> {
    Some(match name {
        "all" => TransitionProperty::All,
        "opacity" => TransitionProperty::Opacity,
        "transform" => TransitionProperty::Transform,
        "color" => TransitionProperty::Color,
        "background" => TransitionProperty::Background,
        "border-color" => TransitionProperty::BorderColor,
        "accent-color" => TransitionProperty::AccentColor,
        _ => return None,
    })
}

fn easing(word: &str) -> Option<Easing> {
    Some(match word {
        "linear" => Easing::Linear,
        "ease-in" => Easing::EaseIn,
        "ease-out" => Easing::EaseOut,
        "ease" | "ease-in-out" => Easing::EaseInOut,
        _ => return None,
    })
}

/// A name for `@keyframes`: letters, digits, `-` and `_`, not starting with a digit.
fn is_animation_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_alphabetic() || c == '-' || c == '_')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// `none`, or comma-separated entries of a `@keyframes` name, a duration and, in any order, an
/// easing, a delay, a count or `infinite`, `alternate`, and `forwards`, `backwards` or `both`.
fn animations(v: &str) -> Result<Vec<Animation>, String> {
    if v.trim() == "none" {
        return Ok(Vec::new());
    }
    v.split(',')
        .map(|entry| {
            let mut a = Animation {
                name: String::new(),
                duration: 0.0,
                delay: 0.0,
                easing: Easing::Linear,
                iterations: Some(1),
                alternate: false,
                fill_backwards: false,
                fill_forwards: false,
            };
            let mut times = Vec::new();
            for word in entry.split_whitespace() {
                if let Some(e) = easing(word) {
                    a.easing = e;
                    continue;
                }
                match word {
                    "infinite" => a.iterations = None,
                    "alternate" => a.alternate = true,
                    "forwards" => a.fill_forwards = true,
                    "backwards" => a.fill_backwards = true,
                    "both" => (a.fill_forwards, a.fill_backwards) = (true, true),
                    _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                        match word.parse::<u32>() {
                            Ok(0) => return Err(format!("animation runs no times: {entry}")),
                            Ok(n) => a.iterations = Some(n),
                            Err(_) => times.push(seconds(word)?),
                        }
                    }
                    _ if a.name.is_empty() && is_animation_name(word) => a.name = word.into(),
                    _ => return Err(format!("animation: {word}")),
                }
            }
            match times[..] {
                [duration] => a.duration = duration,
                [duration, delay] => (a.duration, a.delay) = (duration, delay),
                _ => return Err(format!("animation needs a duration: {entry}")),
            }
            if a.name.is_empty() {
                return Err(format!("animation needs a name: {entry}"));
            }
            if a.iterations.is_none() && a.duration <= 0.0 {
                return Err(format!("an infinite animation needs a duration: {entry}"));
            }
            Ok(a)
        })
        .collect()
}

/// `200ms` or `0.2s`.
fn seconds(v: &str) -> Result<f32, String> {
    let n = |t: &str| t.parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.0);
    if let Some(ms) = v.strip_suffix("ms") {
        return n(ms)
            .map(|ms| ms / 1000.0)
            .ok_or_else(|| format!("not a time: {v}"));
    }
    v.strip_suffix('s')
        .and_then(n)
        .ok_or_else(|| format!("not a time: {v}"))
}

fn placement(v: &str) -> Result<(i16, u16), String> {
    // `2` or `2 / span 3`.
    let (start, span) = match v.split_once('/') {
        Some((s, rest)) => (
            s.trim(),
            rest.trim()
                .strip_prefix("span")
                .map(str::trim)
                .unwrap_or("1"),
        ),
        None => (v.trim(), "1"),
    };
    let start: i16 = start.parse().map_err(|_| format!("not a grid line: {v}"))?;
    let span: u16 = span.parse().map_err(|_| format!("not a span: {v}"))?;
    Ok((start, span.max(1)))
}

/// Applies one declaration.
fn apply(style: &mut Style, name: &str, value: &str, cx: &Cx) -> Result<(), String> {
    if name.starts_with("--") {
        return Ok(());
    }
    let vars = cx.vars;
    let em = cx.em;
    let v = resolve_var(value, vars)?;
    if v == "inherit" {
        return inherit(style, name, cx.parent);
    }
    match name {
        "display" => {
            style.display = match v {
                "flex" => Display::Flex,
                "grid" => Display::Grid,
                "none" => Display::None,
                _ => return Err(format!("display: {v}")),
            }
        }
        "flex-direction" => {
            style.direction = match v {
                "row" => FlexDirection::Row,
                "column" => FlexDirection::Column,
                _ => return Err(format!("flex-direction: {v}")),
            }
        }
        "flex-wrap" => style.wrap = v == "wrap",
        "justify-content" => {
            style.justify = match v {
                "start" | "flex-start" => Justify::Start,
                "center" => Justify::Center,
                "end" | "flex-end" => Justify::End,
                "space-between" => Justify::SpaceBetween,
                "space-around" => Justify::SpaceAround,
                _ => return Err(format!("justify-content: {v}")),
            }
        }
        "align-items" => {
            style.align_items = match v {
                "start" | "flex-start" => Align::Start,
                "center" => Align::Center,
                "end" | "flex-end" => Align::End,
                "stretch" => Align::Stretch,
                _ => return Err(format!("align-items: {v}")),
            }
        }
        "gap" => style.gap = px(v, em)?,
        "padding" => style.padding = edges(v, vars, em)?,
        "margin" => style.margin = edges(v, vars, em)?,
        "width" => style.width = length(v, em)?,
        "height" => style.height = length(v, em)?,
        "min-width" => style.min_width = length(v, em)?,
        "min-height" => style.min_height = length(v, em)?,
        "max-width" => style.max_width = length(v, em)?,
        "max-height" => style.max_height = length(v, em)?,
        "flex-grow" => style.grow = number(v)?,
        "flex-shrink" => style.shrink = number(v)?,
        "grid-template-columns" => style.columns = tracks(v)?,
        "grid-template-rows" => style.rows = tracks(v)?,
        "grid-column" => style.column = Some(placement(v)?),
        "grid-row" => style.row = Some(placement(v)?),
        "position" => {
            style.absolute = match v {
                "absolute" => true,
                "relative" => false,
                _ => return Err(format!("position: {v}")),
            }
        }
        "left" => style.left = length(v, em)?,
        "top" => style.top = length(v, em)?,
        "right" => style.right = length(v, em)?,
        "bottom" => style.bottom = length(v, em)?,
        "overflow" => style.clip = v == "hidden",
        "background" => style.background = color(v)?,
        "border-width" => style.border_width = px(v, em)?,
        "border-color" => style.border_color = color(v)?,
        "corner-radius" | "border-radius" => style.radius = px(v, em)?,
        "color" => style.color = color(v)?,
        "accent-color" => style.accent = color(v)?,
        "alert-color" => style.alert = color(v)?,
        "font-size" => style.font_size = px(v, em)?.max(1.0),
        "font-family" => style.font_family = font_family(v)?,
        "font-weight" => style.font_weight = Some(font_weight(v)?),
        "text-shadow" => style.text_shadow = text_shadow(v, vars, em)?,
        "box-shadow" => style.box_shadow = box_shadow(v, vars, em)?,
        "stroke-width" => style.stroke_width = px(v, em)?.max(0.0),
        "text-align" => {
            style.text_align = match v {
                "start" | "left" => TextAlign::Start,
                "center" => TextAlign::Center,
                "end" | "right" => TextAlign::End,
                _ => return Err(format!("text-align: {v}")),
            }
        }
        "text-rendering" => {
            style.text_rendering = match v {
                "auto" => TextRendering::Auto,
                "geometricPrecision" => TextRendering::Geometric,
                "optimizeLegibility" | "optimizeSpeed" => TextRendering::Hinted,
                _ => return Err(format!("text-rendering: {v}")),
            }
        }
        "opacity" => style.opacity = number(v)?.clamp(0.0, 1.0),
        "transform" => (style.translate, style.scale) = transform(v)?,
        "transition" => style.transitions = transitions(v)?,
        "animation" => style.animations = animations(v)?,
        _ => return Err(format!("unknown property {name}")),
    }
    Ok(())
}

/// `inherit`: takes property `name` from the parent's computed style.
fn inherit(style: &mut Style, name: &str, p: &Style) -> Result<(), String> {
    match name {
        "display" => style.display = p.display,
        "flex-direction" => style.direction = p.direction,
        "flex-wrap" => style.wrap = p.wrap,
        "justify-content" => style.justify = p.justify,
        "align-items" => style.align_items = p.align_items,
        "gap" => style.gap = p.gap,
        "padding" => style.padding = p.padding,
        "margin" => style.margin = p.margin,
        "width" => style.width = p.width,
        "height" => style.height = p.height,
        "min-width" => style.min_width = p.min_width,
        "min-height" => style.min_height = p.min_height,
        "max-width" => style.max_width = p.max_width,
        "max-height" => style.max_height = p.max_height,
        "flex-grow" => style.grow = p.grow,
        "flex-shrink" => style.shrink = p.shrink,
        "grid-template-columns" => style.columns.clone_from(&p.columns),
        "grid-template-rows" => style.rows.clone_from(&p.rows),
        "grid-column" => style.column = p.column,
        "grid-row" => style.row = p.row,
        "position" => style.absolute = p.absolute,
        "left" => style.left = p.left,
        "top" => style.top = p.top,
        "right" => style.right = p.right,
        "bottom" => style.bottom = p.bottom,
        "overflow" => style.clip = p.clip,
        "background" => style.background = p.background,
        "border-width" => style.border_width = p.border_width,
        "border-color" => style.border_color = p.border_color,
        "corner-radius" | "border-radius" => style.radius = p.radius,
        "color" => style.color = p.color,
        "accent-color" => style.accent = p.accent,
        "alert-color" => style.alert = p.alert,
        "font-size" => style.font_size = p.font_size,
        "font-family" => style.font_family.clone_from(&p.font_family),
        "font-weight" => style.font_weight = p.font_weight,
        "text-shadow" => style.text_shadow = p.text_shadow,
        "box-shadow" => style.box_shadow = p.box_shadow,
        "stroke-width" => style.stroke_width = p.stroke_width,
        "text-align" => style.text_align = p.text_align,
        "text-rendering" => style.text_rendering = p.text_rendering,
        "opacity" => style.opacity = p.opacity,
        "transform" => (style.translate, style.scale) = (p.translate, p.scale),
        "transition" => style.transitions.clone_from(&p.transitions),
        "animation" => style.animations.clone_from(&p.animations),
        _ => return Err(format!("unknown property {name}")),
    }
    Ok(())
}

/// The engine's default look. Games extend or replace it with their own sheet.
pub const DEFAULT_THEME: &str = r#"
:root {
    --fg: #e8eaf0;
    --muted: #9aa0ae;
    --panel: #1d2129f0;
    --control: #2b3140;
    --control-pressed: #3b4558;
    --accent: #4fa3ff;
    --focus: #ffd24a;
    --alert: #ff5a4f;
}
Screen { position: absolute; left: 0; top: 0; width: 100%; height: 100%; color: var(--fg); font-size: 18; }
Panel { padding: 16; gap: 8; background: var(--panel); corner-radius: 8; }
Button, Toggle, Slider, Choice {
    flex-direction: row; align-items: center; gap: 8; padding: 8 12; min-height: 40;
    background: var(--control); corner-radius: 6; border-width: 2; border-color: transparent;
    color: var(--fg); font-size: 18; accent-color: var(--accent);
}
Button { justify-content: center; }
Button:pressed, Toggle:pressed { background: var(--control-pressed); }
Button:focus, Toggle:focus, Slider:focus, Choice:focus { border-color: var(--focus); }
Button:hover, Toggle:hover, Slider:hover, Choice:hover { background: var(--control-pressed); }
List { gap: 4; overflow: hidden; }
Progress { height: 12; min-width: 80; background: var(--control); corner-radius: 6; accent-color: var(--accent); color: #ffffff; font-size: 16; }
StickView { width: 120; height: 120; background: var(--control); border-color: var(--muted); accent-color: var(--accent); color: var(--focus); font-size: 16; }
TextField { color: #ffffff; font-size: 16; }
Image { width: 32; height: 32; color: #ffffff; font-size: 16; }
Prompt { color: var(--fg); font-size: 18; gap: 8; accent-color: var(--control); border-color: var(--fg); border-width: 0; }
Meter { height: 10; min-width: 120; background: var(--control); corner-radius: 5; accent-color: var(--accent); alert-color: var(--alert); color: #ffffff; font-size: 16; }
RingMeter { width: 56; height: 56; stroke-width: 6; border-color: #ffffff40; accent-color: var(--accent); alert-color: var(--alert); color: #ffffff; font-size: 16; }
Toast { padding: 8 16; background: var(--panel); corner-radius: 6; color: var(--fg); font-size: 18; }
Subtitle { padding: 6 12; gap: 2; background: #000000; color: var(--fg); font-size: 20; accent-color: var(--focus); text-align: center; }
Compass { height: 28; min-width: 240; background: var(--panel); corner-radius: 4; color: var(--fg); accent-color: var(--focus); border-color: var(--muted); font-size: 14; }
Crosshair { width: 64; height: 64; border-color: #000000c0; color: #ffffff; font-size: 16; }
HitMarker { width: 64; height: 64; stroke-width: 2; color: #ffffff; alert-color: var(--alert); font-size: 16; }
DamageIndicator { width: 240; height: 240; stroke-width: 8; alert-color: var(--alert); color: #ffffff; font-size: 16; }
KillFeed { min-width: 160; gap: 6; color: var(--fg); accent-color: var(--muted); background: var(--panel); corner-radius: 3; font-size: 14; text-align: end; }
Objectives { padding: 6 10; gap: 4; color: var(--fg); accent-color: var(--accent); alert-color: var(--alert); font-size: 16; }
Minimap { width: 160; height: 160; background: var(--panel); border-width: 1; border-color: var(--muted); color: var(--fg); accent-color: var(--focus); font-size: 16; }
WorldMarkers { position: absolute; left: 0; top: 0; width: 100%; height: 100%; color: var(--fg); accent-color: var(--focus); alert-color: var(--alert); border-color: #00000080; font-size: 13; }
FloatingNumbers { position: absolute; left: 0; top: 0; width: 100%; height: 100%; color: #ffffff; alert-color: var(--focus); font-size: 20; text-shadow: 0 1 3 #000000c0; text-rendering: geometricPrecision; }
Counter { color: var(--fg); font-size: 18; }
Reel { height: 96; min-width: 320; gap: 6; background: var(--panel); corner-radius: 6; stroke-width: 2; accent-color: var(--control); alert-color: var(--focus); color: var(--fg); font-size: 14; }
.mono { font-family: monospace; }
TouchOverlay { position: absolute; left: 0; top: 0; width: 100%; height: 100%; background: #1d212980; border-color: #ffffffa0; accent-color: var(--accent); color: var(--fg); font-size: 16; }
.touch-turn { position: absolute; left: 0; top: 0; width: 100%; height: 100%; padding: 24; gap: 16; corner-radius: 0; background: #0c0e12; align-items: center; justify-content: center; }
.touch-turn Text { font-size: 22; text-align: center; }
TurnPhoneIcon { width: 120; height: 120; color: var(--fg); accent-color: var(--accent); }
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn target<'a>(type_name: &'a str, classes: &'a [String], states: States) -> StyleTarget<'a> {
        StyleTarget {
            type_name,
            id: Some("play"),
            classes,
            states,
        }
    }

    #[test]
    fn specificity_order_states_and_variables() {
        let sheet = StyleSheet::parse(
            r#"
            :root { --gold: #ffcc00; }
            Button { padding: 4 8; color: #ffffff; width: 50%; }
            .primary { color: var(--gold); }
            Button:focus { border-width: 3; }
            #play { height: 44; }
            Button { color: #000000; } /* later, but less specific than .primary */
            "#,
        )
        .unwrap();
        let classes = vec!["primary".to_string()];
        let plain = sheet.resolve(&target("Button", &classes, States::default()), &[]);
        assert_eq!(plain.color, Color::parse_hex("#ffcc00").unwrap());
        assert_eq!(plain.padding.left, 8.0);
        assert_eq!(plain.width, Length::Percent(0.5));
        assert_eq!(plain.height, Length::Px(44.0));
        assert_eq!(plain.border_width, 0.0);
        let focused = sheet.resolve(
            &target(
                "Button",
                &classes,
                States {
                    focus: true,
                    ..States::default()
                },
            ),
            &[("height".into(), "50".into())],
        );
        assert_eq!(focused.border_width, 3.0);
        assert_eq!(focused.height, Length::Px(50.0), "inline wins");
        assert!(StyleSheet::parse(DEFAULT_THEME).is_ok());
    }

    #[test]
    fn bad_sheets_report_every_problem() {
        let errors =
            StyleSheet::parse("Button { colour: red; width: wide }\nPanel:shiny { gap: 1 }")
                .unwrap_err();
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(StyleSheet::parse("Button { gap: 1 ").is_err());
        assert!(StyleSheet::parse("Panel > { gap: 1 }").is_err());
        assert!(StyleSheet::parse("> Text { gap: 1 }").is_err());
        assert!(StyleSheet::parse("Panel :root { gap: 1 }").is_err());
        assert!(StyleSheet::parse("Text { text-shadow: 1 }").is_err());
        assert!(StyleSheet::parse("Text { text-shadow: 1 2 red blue }").is_err());
        assert!(StyleSheet::parse("Text { font-weight: heavy }").is_err());
        assert!(StyleSheet::parse("Text { font-family: a,,b }").is_err());
    }

    fn plain<'a>(type_name: &'a str, classes: &'a [String]) -> StyleTarget<'a> {
        StyleTarget {
            type_name,
            id: None,
            classes,
            states: States::default(),
        }
    }

    #[test]
    fn descendant_and_child_selectors_match_through_ancestors() {
        let sheet = StyleSheet::parse(
            r#"
            .hud Text { color: #ffffff; font-size: 20; }
            .hud > Text { font-size: 30; }
            Panel.card Text { gap: 3; }
            .hud Panel > Text { opacity: 0.5; }
            Text { color: #000000; padding: 1; }
            "#,
        )
        .unwrap();
        assert!(sheet.has_combinators());
        let hud = vec!["hud".to_string()];
        let card = vec!["card".to_string()];
        let none: Vec<String> = Vec::new();
        let text = plain("Text", &none);

        // Text directly under .hud: both .hud rules, and the child rule wins on order.
        let s = sheet.resolve_in(&text, &[plain("Panel", &hud)], &[]);
        assert_eq!(
            s.color,
            Color::WHITE,
            "more specific than the bare Text rule"
        );
        assert_eq!(s.font_size, 30.0);
        assert_eq!(s.padding.left, 1.0);
        assert_eq!(s.opacity, 1.0);

        // Text under a card under .hud: descendant rules match, the child rule does not.
        let s = sheet.resolve_in(&text, &[plain("Panel", &card), plain("Screen", &hud)], &[]);
        assert_eq!(s.color, Color::WHITE);
        assert_eq!(s.font_size, 20.0);
        assert_eq!(s.gap, 3.0);
        assert_eq!(
            s.opacity, 0.5,
            "`.hud Panel > Text` with a gap between .hud and Panel"
        );

        // Outside the HUD only the bare rule applies, and `resolve` sees no ancestors.
        let s = sheet.resolve_in(&text, &[plain("Panel", &card)], &[]);
        assert_eq!((s.color, s.font_size, s.gap), (Color::BLACK, 16.0, 3.0));
        let s = sheet.resolve(&text, &[]);
        assert_eq!((s.color, s.gap), (Color::BLACK, 0.0));
    }

    #[test]
    fn text_properties_parse() {
        let sheet = StyleSheet::parse(
            r#"
            :root { --shade: #00000099; }
            Text { text-shadow: 0 1 3 var(--shade); font-family: "Barlow Condensed", sans-serif;
                   font-weight: bold; stroke-width: 4; }
            .hard { text-shadow: white 2 2; font-weight: 300; }
            .plain { text-shadow: none; }
            "#,
        )
        .unwrap();
        let none: Vec<String> = Vec::new();
        let s = sheet.resolve(&plain("Text", &none), &[]);
        let shadow = s.text_shadow.unwrap();
        assert_eq!((shadow.dx, shadow.dy, shadow.blur), (0.0, 1.0, 3.0));
        assert_eq!(shadow.color, Color::parse_hex("#00000099").unwrap());
        assert_eq!(s.font_family, vec!["Barlow Condensed", "sans-serif"]);
        assert_eq!(s.font_weight, Some(700));
        assert_eq!(s.stroke_width, 4.0);
        let hard = vec!["hard".to_string()];
        let s = sheet.resolve(&plain("Text", &hard), &[]);
        let shadow = s.text_shadow.unwrap();
        assert_eq!(
            (shadow.dx, shadow.blur, shadow.color),
            (2.0, 0.0, Color::WHITE)
        );
        assert_eq!(s.font_weight, Some(300));
        let flat = vec!["plain".to_string()];
        assert_eq!(sheet.resolve(&plain("Text", &flat), &[]).text_shadow, None);
    }

    #[test]
    fn em_lengths_box_shadows_and_inherit_parse() {
        let sheet = StyleSheet::parse(
            "Panel { font-size: 1.5em; padding: 1em 0.5em; box-shadow: 2 4 0.5em 1 #00000080; border-width: inherit; }",
        )
        .unwrap();
        let parent = Style {
            font_size: 10.0,
            border_width: 3.0,
            color: Color::BLACK,
            ..Style::default()
        };
        let style =
            sheet.resolve_under(&target("Panel", &[], States::default()), &[], &parent, &[]);
        assert_eq!(
            style.font_size, 15.0,
            "em in font-size is the parent's size"
        );
        assert_eq!((style.padding.top, style.padding.left), (15.0, 7.5));
        assert_eq!(style.border_width, 3.0);
        assert_eq!(style.color, Color::BLACK, "colour is inherited");
        assert_eq!(
            style.box_shadow,
            Some(BoxShadow {
                dx: 2.0,
                dy: 4.0,
                blur: 7.5,
                spread: 1.0,
                color: Color::rgba8(0, 0, 0, 128),
            })
        );
        // Without a parent the defaults stand in.
        let alone = sheet.resolve(&target("Panel", &[], States::default()), &[]);
        assert_eq!(alone.font_size, 24.0);
        assert_eq!(alone.color, Style::default().color);

        for bad in [
            "Panel { opacity: 1em; }",
            "Panel { padding: 1rem; }",
            "Panel { box-shadow: 1 #000000; }",
            "Panel { box-shadow: 1 2 3 4 5 #000000; }",
            "Panel { box-shadow: 1 2 #000000 #ffffff; }",
            "Panel { margin: inherit; nonsense: inherit; }",
        ] {
            assert!(StyleSheet::parse(bad).is_err(), "{bad}");
        }
        let none = StyleSheet::parse("Panel { box-shadow: none; }").unwrap();
        assert_eq!(
            none.resolve(&target("Panel", &[], States::default()), &[])
                .box_shadow,
            None
        );
    }
}
