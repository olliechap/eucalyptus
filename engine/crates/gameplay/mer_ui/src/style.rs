//! Styles and style sheets: a CSS subset with type, `.class`, `#id` and state selectors,
//! `--variables`, and properties for layout and paint.

use std::collections::BTreeMap;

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
    pub text_align: TextAlign,
    pub opacity: f32,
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
            text_align: TextAlign::Start,
            opacity: 1.0,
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

#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct Selector {
    type_name: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    states: Vec<String>,
}

impl Selector {
    fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty selector".into());
        }
        if text.contains(char::is_whitespace) || text.contains('>') {
            return Err(format!("combinators are not supported: {text}"));
        }
        let mut sel = Selector::default();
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
            let Some(close) = rest[open..].find('}').map(|c| c + open) else {
                problems.push(StyleDiagnostic {
                    line,
                    message: "a rule has no closing brace".into(),
                });
                break;
            };
            let head = &rest[..open];
            let body = &rest[open + 1..close];
            let lead = |t: &str| t[..t.len() - t.trim_start().len()].matches('\n').count();
            let rule_line = line + lead(head);
            let mut decls = Vec::new();
            let mut lines = Vec::new();
            let mut decl_line = line + head.matches('\n').count();
            for part in body.split(';') {
                let here = decl_line + lead(part);
                decl_line += part.matches('\n').count();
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
            for selector in head.split(',') {
                match Selector::parse(selector) {
                    Ok(sel) if sel.type_name.as_deref() == Some(":root") => {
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
            line += rest[..=close].matches('\n').count();
            rest = &rest[close + 1..];
        }
        // Check every declaration against a scratch style.
        let mut checked = std::collections::BTreeSet::new();
        for rule in &sheet.rules {
            for ((name, value), line) in rule.decls.iter().zip(&rule.lines) {
                let mut scratch = Style::default();
                if let Err(message) = apply(&mut scratch, name, value, &sheet.vars) {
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
    }

    /// The style for a target: matching rules by specificity, then source order, applied over
    /// the defaults, then `inline`.
    pub fn resolve(&self, target: &StyleTarget, inline: &[(String, String)]) -> Style {
        let mut matched: Vec<&Rule> = self
            .rules
            .iter()
            .filter(|r| r.selector.matches(target))
            .collect();
        matched.sort_by_key(|r| (r.selector.specificity(), r.order));
        let mut style = Style::default();
        for rule in matched {
            for (name, value) in &rule.decls {
                let _ = apply(&mut style, name, value, &self.vars);
            }
        }
        for (name, value) in inline {
            let _ = apply(&mut style, name, value, &self.vars);
        }
        style
    }

    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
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

fn number(v: &str) -> Result<f32, String> {
    v.trim()
        .trim_end_matches("px")
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("not a number: {v}"))
}

fn length(v: &str) -> Result<Length, String> {
    let v = v.trim();
    if v == "auto" {
        return Ok(Length::Auto);
    }
    if let Some(p) = v.strip_suffix('%') {
        return Ok(Length::Percent(number(p)? / 100.0));
    }
    Ok(Length::Px(number(v)?))
}

fn color(v: &str) -> Result<Color, String> {
    match v.trim() {
        "transparent" => Ok(Color::TRANSPARENT),
        "white" => Ok(Color::WHITE),
        "black" => Ok(Color::BLACK),
        other => Color::parse_hex(other).ok_or_else(|| format!("not a colour: {other}")),
    }
}

fn edges(v: &str, vars: &BTreeMap<String, String>) -> Result<Edges, String> {
    let parts: Vec<f32> = v
        .split_whitespace()
        .map(|p| resolve_var(p, vars).and_then(number))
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
fn apply(
    style: &mut Style,
    name: &str,
    value: &str,
    vars: &BTreeMap<String, String>,
) -> Result<(), String> {
    if name.starts_with("--") {
        return Ok(());
    }
    let v = resolve_var(value, vars)?;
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
        "gap" => style.gap = number(v)?,
        "padding" => style.padding = edges(v, vars)?,
        "margin" => style.margin = edges(v, vars)?,
        "width" => style.width = length(v)?,
        "height" => style.height = length(v)?,
        "min-width" => style.min_width = length(v)?,
        "min-height" => style.min_height = length(v)?,
        "max-width" => style.max_width = length(v)?,
        "max-height" => style.max_height = length(v)?,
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
        "left" => style.left = length(v)?,
        "top" => style.top = length(v)?,
        "right" => style.right = length(v)?,
        "bottom" => style.bottom = length(v)?,
        "overflow" => style.clip = v == "hidden",
        "background" => style.background = color(v)?,
        "border-width" => style.border_width = number(v)?,
        "border-color" => style.border_color = color(v)?,
        "corner-radius" | "border-radius" => style.radius = number(v)?,
        "color" => style.color = color(v)?,
        "accent-color" => style.accent = color(v)?,
        "alert-color" => style.alert = color(v)?,
        "font-size" => style.font_size = number(v)?.max(1.0),
        "text-align" => {
            style.text_align = match v {
                "start" | "left" => TextAlign::Start,
                "center" => TextAlign::Center,
                "end" | "right" => TextAlign::End,
                _ => return Err(format!("text-align: {v}")),
            }
        }
        "opacity" => style.opacity = number(v)?.clamp(0.0, 1.0),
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
Screen { position: absolute; left: 0; top: 0; width: 100%; height: 100%; }
Panel { padding: 16; gap: 8; background: var(--panel); corner-radius: 8; }
Text { color: var(--fg); font-size: 18; }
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
Progress { height: 12; min-width: 80; background: var(--control); corner-radius: 6; accent-color: var(--accent); }
StickView { width: 120; height: 120; background: var(--control); border-color: var(--muted); accent-color: var(--accent); color: var(--focus); }
Image { width: 32; height: 32; }
Prompt { color: var(--fg); font-size: 18; gap: 8; accent-color: var(--control); border-color: var(--fg); border-width: 0; }
Meter { height: 10; min-width: 120; background: var(--control); corner-radius: 5; accent-color: var(--accent); alert-color: var(--alert); }
Toast { padding: 8 16; background: var(--panel); corner-radius: 6; color: var(--fg); font-size: 18; }
Subtitle { padding: 6 12; gap: 2; background: #000000; color: var(--fg); font-size: 20; accent-color: var(--focus); text-align: center; }
Compass { height: 28; min-width: 240; background: var(--panel); corner-radius: 4; color: var(--fg); accent-color: var(--focus); border-color: var(--muted); font-size: 14; }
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
        assert!(StyleSheet::parse("Panel Button { gap: 1 }").is_err());
    }
}
