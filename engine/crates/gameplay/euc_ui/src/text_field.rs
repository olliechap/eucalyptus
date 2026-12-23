//! Text entry (UI-02): the [`TextField`] widget, with a caret, a selection, the IME's
//! composition and the tree's clipboard, and [`TextInput`], which turns the platform's raw text
//! and key events into the tree's [`TextEdit`]s.
//!
//! A frame's text goes in [`crate::UiFrameInput::text`]. While a field has focus, turn the OS
//! text input on and place the IME's candidates with `euc_platform::set_text_input` and
//! [`crate::UiTree::text_input_area`]; turn it off when that is `None`.
//!
//! `NameEntry` stays: it is the grid entry for screens that a controller alone drives and that
//! draw their own keys, which a text field does not replace.

use std::any::Any;

use euc_platform::{KeyCode, RawInput, RawInputEvent, RawInputKind};
use euc_ui_core::widget::{EditKey, TextEdit};

use crate::geom::{Color, Rect, Size};
use crate::style::TextAlign;
use crate::widgets::{
    A11yRole, EventResult, MeasureCx, PaintCx, PropValue, TextSource, UiEvent, Widget,
};

/// A field's width in characters at scale 1, when the layout does not set one.
const FIELD_CHARS: f32 = 16.0;

/// One line of editable text.
#[derive(Clone, Debug, Default)]
pub struct TextField {
    text: String,
    /// The caret, a byte index on a character boundary.
    caret: usize,
    /// The other end of the selection; equal to `caret` when nothing is selected.
    anchor: usize,
    preedit: Option<(String, Option<(usize, usize)>)>,
    /// The most characters the field holds; 0 is no limit.
    pub max_chars: usize,
    /// Shown, dimmed, while the field is empty.
    pub placeholder: Option<TextSource>,
}

fn prev_boundary(s: &str, at: usize) -> usize {
    s[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next_boundary(s: &str, at: usize) -> usize {
    s[at..].chars().next().map_or(at, |c| at + c.len_utf8())
}

impl TextField {
    pub fn new(text: &str) -> Self {
        let mut field = Self::default();
        field.text = text.to_string();
        field.caret = field.text.len();
        field.anchor = field.caret;
        field
    }

    pub fn with_max_chars(mut self, max: usize) -> Self {
        self.max_chars = max;
        self
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<TextSource>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The caret as a byte index.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selected byte range, start before end.
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// The IME's composition, while one runs.
    pub fn preedit(&self) -> Option<&str> {
        self.preedit.as_ref().map(|(t, _)| t.as_str())
    }

    /// Replaces the selection with `insert`, cut short at `max_chars`.
    fn replace(&mut self, insert: &str) -> bool {
        let range = self.selection();
        let kept = self.text.chars().count() - self.text[range.clone()].chars().count();
        let room = if self.max_chars == 0 {
            usize::MAX
        } else {
            self.max_chars.saturating_sub(kept)
        };
        let insert: String = insert
            .chars()
            .filter(|c| !c.is_control())
            .take(room)
            .collect();
        if range.is_empty() && insert.is_empty() {
            return false;
        }
        self.text.replace_range(range.clone(), &insert);
        self.caret = range.start + insert.len();
        self.anchor = self.caret;
        true
    }

    fn move_to(&mut self, at: usize, select: bool) {
        self.caret = at;
        if !select {
            self.anchor = at;
        }
    }

    fn changed(&self) -> EventResult {
        EventResult::Changed(PropValue::Text(TextSource::Raw(self.text.clone())))
    }

    fn key(&mut self, key: EditKey, select: bool) -> EventResult {
        let text_changed = match key {
            EditKey::Backspace | EditKey::Delete if !self.selection().is_empty() => {
                self.replace("")
            }
            EditKey::Backspace => {
                if self.caret == 0 {
                    return EventResult::Handled;
                }
                self.anchor = prev_boundary(&self.text, self.caret);
                self.replace("")
            }
            EditKey::Delete => {
                if self.caret == self.text.len() {
                    return EventResult::Handled;
                }
                self.anchor = next_boundary(&self.text, self.caret);
                self.replace("")
            }
            EditKey::Left => {
                let at = if !select && !self.selection().is_empty() {
                    self.selection().start
                } else {
                    prev_boundary(&self.text, self.caret)
                };
                self.move_to(at, select);
                false
            }
            EditKey::Right => {
                let at = if !select && !self.selection().is_empty() {
                    self.selection().end
                } else {
                    next_boundary(&self.text, self.caret)
                };
                self.move_to(at, select);
                false
            }
            EditKey::Home => {
                self.move_to(0, select);
                false
            }
            EditKey::End => {
                self.move_to(self.text.len(), select);
                false
            }
            EditKey::SelectAll => {
                self.anchor = 0;
                self.caret = self.text.len();
                false
            }
            // The tree turns these into a selection read, a delete or an insert.
            EditKey::Copy | EditKey::Cut | EditKey::Paste => return EventResult::Ignored,
        };
        if text_changed {
            self.changed()
        } else {
            EventResult::Handled
        }
    }

    /// The text as drawn: the composition sits at the caret.
    fn shown(&self) -> String {
        match &self.preedit {
            Some((p, _)) if !p.is_empty() => {
                let mut s = self.text.clone();
                s.insert_str(self.caret, p);
                s
            }
            _ => self.text.clone(),
        }
    }
}

impl Widget for TextField {
    fn type_name(&self) -> &'static str {
        "TextField"
    }

    fn measure(&self, cx: &mut MeasureCx, _max_width: Option<f32>) -> Size {
        let size = cx.style.font_size * cx.scale;
        let line = cx.text_size(&TextSource::Raw("M".into()), None).h.max(size);
        Size {
            w: (size * 0.6 * FIELD_CHARS).ceil(),
            h: line.ceil(),
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let area = cx.content;
        let size = cx.style.font_size * cx.scale;
        let color = cx.style.color;
        // The marks; text takes the opacity as it is drawn.
        let mark = color.faded(cx.style.opacity);
        let shown = self.shown();
        if shown.is_empty()
            && let Some(placeholder) = &self.placeholder
        {
            let resolved = placeholder.resolve(cx.strings);
            let dim = color.with_alpha(color.a * 0.5);
            cx.text_px(&resolved, area, TextAlign::Start, false, dim, size);
        }
        let x_at = |cx: &mut PaintCx, s: &str| {
            if s.is_empty() {
                0.0
            } else {
                cx.layout(s, size, None, TextAlign::Start).width
            }
        };
        let line_h = cx.line_height(size).min(area.h).max(1.0);
        let top = area.y + (area.h - line_h) * 0.5;
        let sel = self.selection();
        if !sel.is_empty() {
            let x0 = x_at(cx, &self.text[..sel.start]);
            let x1 = x_at(cx, &self.text[..sel.end]);
            let accent = cx.style.accent;
            cx.list.rounded(
                Rect::new(area.x + x0, top, x1 - x0, line_h),
                0.0,
                accent.with_alpha(0.35 * cx.style.opacity),
                0.0,
                Color::TRANSPARENT,
            );
        }
        if !shown.is_empty() {
            cx.text_px(&shown, area, TextAlign::Start, false, color, size);
        }
        let before = x_at(cx, &self.text[..self.caret]);
        if let Some((p, cursor)) = &self.preedit
            && !p.is_empty()
        {
            // Underline the composition, and put the caret at its cursor.
            let w = x_at(cx, p);
            let thick = (cx.scale).max(1.0);
            cx.list.rounded(
                Rect::new(area.x + before, top + line_h - thick, w, thick),
                0.0,
                mark,
                0.0,
                Color::TRANSPARENT,
            );
            if cx.states.focus {
                let at = cursor.map_or(p.len(), |(s, _)| s.min(p.len()));
                let at = (0..=at).rev().find(|i| p.is_char_boundary(*i)).unwrap_or(0);
                let x = before + x_at(cx, &p[..at]);
                let caret = Rect::new(area.x + x, top, thick, line_h);
                cx.list.rounded(caret, 0.0, mark, 0.0, Color::TRANSPARENT);
            }
            return;
        }
        if cx.states.focus {
            let thick = (cx.scale).max(1.0);
            let caret = Rect::new(area.x + before, top, thick, line_h);
            cx.list.rounded(caret, 0.0, mark, 0.0, Color::TRANSPARENT);
        }
    }

    fn event(&mut self, ev: &UiEvent, _content: Rect, _scale: f32) -> EventResult {
        match ev {
            UiEvent::Activate => EventResult::Activated,
            UiEvent::Text(TextEdit::Insert(s)) => {
                self.preedit = None;
                if self.replace(s) {
                    self.changed()
                } else {
                    EventResult::Handled
                }
            }
            UiEvent::Text(TextEdit::Preedit { text, cursor }) => {
                self.preedit = (!text.is_empty()).then(|| (text.clone(), *cursor));
                EventResult::Handled
            }
            UiEvent::Text(TextEdit::Key { key, select }) => self.key(*key, *select),
            // Left and right on a controller leave the field.
            UiEvent::Adjust(_) | UiEvent::Pointer { .. } | UiEvent::SetValue(_) => {
                EventResult::Ignored
            }
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn selected_text(&self) -> Option<String> {
        let sel = self.selection();
        (!sel.is_empty()).then(|| self.text[sel].to_string())
    }

    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("text" | "value", PropValue::Text(TextSource::Raw(text))) => {
                self.text = text;
                self.caret = self.text.len();
                self.anchor = self.caret;
                self.preedit = None;
                false
            }
            ("placeholder", PropValue::Text(text)) => {
                self.placeholder = Some(text);
                false
            }
            _ => false,
        }
    }

    fn role(&self) -> A11yRole {
        A11yRole::TextField
    }

    fn label(&self) -> Option<&TextSource> {
        self.placeholder.as_ref()
    }

    fn value(&self) -> Option<String> {
        Some(self.text.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Turns a frame's raw keyboard and IME events into text edits, keeping Shift, Ctrl and Alt
/// state between frames. Ctrl with A, C, X and V selects all, copies, cuts and pastes. Ctrl and
/// Alt held together is AltGr on Windows (UI-15): its characters are text and it makes no
/// shortcut.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextInput {
    shift: bool,
    ctrl: bool,
    alt: bool,
}

impl TextInput {
    pub fn new() -> Self {
        Self::default()
    }

    /// The edits in `events`; `raw` holds the IME strings they point at.
    pub fn edits(&mut self, events: &[RawInputEvent], raw: &RawInput) -> Vec<TextEdit> {
        let mut out = Vec::new();
        for event in events {
            match event.kind {
                RawInputKind::Key { key, pressed, .. } => {
                    match key {
                        KeyCode::ShiftLeft | KeyCode::ShiftRight => self.shift = pressed,
                        KeyCode::ControlLeft | KeyCode::ControlRight => self.ctrl = pressed,
                        KeyCode::AltLeft | KeyCode::AltRight => self.alt = pressed,
                        _ => {}
                    }
                    if !pressed {
                        continue;
                    }
                    let edit = match (key, self.ctrl && !self.alt) {
                        (KeyCode::Backspace, _) => EditKey::Backspace,
                        (KeyCode::Delete, _) => EditKey::Delete,
                        (KeyCode::Left, _) => EditKey::Left,
                        (KeyCode::Right, _) => EditKey::Right,
                        (KeyCode::Home, _) => EditKey::Home,
                        (KeyCode::End, _) => EditKey::End,
                        (KeyCode::A, true) => EditKey::SelectAll,
                        (KeyCode::C, true) => EditKey::Copy,
                        (KeyCode::X, true) => EditKey::Cut,
                        (KeyCode::V, true) => EditKey::Paste,
                        _ => continue,
                    };
                    out.push(TextEdit::Key {
                        key: edit,
                        select: self.shift,
                    });
                }
                // With Ctrl held a letter is a shortcut, not text; with Alt too it is AltGr.
                RawInputKind::Char(c) if !self.ctrl || self.alt => match out.last_mut() {
                    Some(TextEdit::Insert(s)) => s.push(c),
                    _ => out.push(TextEdit::Insert(c.to_string())),
                },
                RawInputKind::ImePreedit { id } => out.push(TextEdit::Preedit {
                    text: raw.ime_text(id).unwrap_or_default().to_string(),
                    cursor: raw.ime_cursor(id),
                }),
                RawInputKind::ImeCommit { id } => {
                    if let Some(text) = raw.ime_text(id) {
                        out.push(TextEdit::Insert(text.to_string()));
                    }
                }
                _ => {}
            }
        }
        out
    }
}
