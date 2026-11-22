//! Dialogue in text boxes: lines of text revealed a character at a time in a box a few rows
//! tall, which waits for the player to advance, scrolls, or starts a new page, as a game's
//! signs, people and battle messages talk.
//!
//! A [`Dialogue`] is data: lines, and how each one follows the last ([`Break`]). Names in
//! braces, such as `{PLAYER}`, are filled in by [`Dialogue::fill`] before it plays. A
//! [`TextBox`] plays one on the fixed tick and says what to draw: the rows shown, and whether
//! it waits for the player. A dialogue can end in a question ([`End::Choice`]): the box holds
//! its last page open, [`TextBox::choice`] gives the options and the selected one to draw, and
//! [`TextBox::answer`] moves the selection and returns the option the player picks. The option
//! text comes from the caller, as every line does.

use serde::{Deserialize, Serialize};

/// How a line follows the one before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Break {
    /// On the next row of the box. When the box is full it scrolls up without waiting.
    #[default]
    Next,
    /// Wait for the player, then scroll up one row and write it on the last row.
    Scroll,
    /// Wait for the player, then clear the box and write it on the first row.
    Page,
}

/// One option of a choice, as the player reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceText {
    pub text: String,
}

impl ChoiceText {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}

/// What happens after the last line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    /// Wait for the player before the box is done.
    #[default]
    Wait,
    /// Done as soon as the last character shows; the caller decides what comes next (a
    /// question, a menu).
    Hold,
    /// A question: the box stays open on its last page while the player picks one of
    /// `options`. `default` is selected first; `cancel`, when set, is the answer the cancel
    /// button gives (the "no" of a yes/no). Both are indexes into `options`.
    Choice {
        options: Vec<ChoiceText>,
        #[serde(default)]
        default: usize,
        #[serde(default)]
        cancel: Option<usize>,
    },
}

impl End {
    /// A yes/no question: `yes` first and selected, `no` the cancel answer.
    pub fn yes_no(yes: impl Into<String>, no: impl Into<String>) -> Self {
        End::Choice {
            options: vec![ChoiceText::new(yes), ChoiceText::new(no)],
            default: 0,
            cancel: Some(1),
        }
    }
}

/// What the player did on a choice this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceInput {
    /// Move the selection by one option, stopping at the ends.
    Up,
    Down,
    /// Select an option directly, as a game driving its own menu cursor does.
    Select(usize),
    /// Pick the selected option.
    Accept,
    /// Pick the cancel answer, when the choice has one.
    Cancel,
}

/// A choice to draw: its options in order, the selected one, and the cancel answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChoiceView<'a> {
    pub options: &'a [ChoiceText],
    pub selected: usize,
    pub cancel: Option<usize>,
}

/// One line and how it follows the last. The first line's break is ignored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogueLine {
    #[serde(default)]
    pub brk: Break,
    pub text: String,
}

/// Lines to show in a text box.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dialogue {
    pub lines: Vec<DialogueLine>,
    #[serde(default)]
    pub end: End,
}

impl Dialogue {
    /// One line that waits at the end.
    pub fn line(text: impl Into<String>) -> Self {
        Self {
            lines: vec![DialogueLine {
                brk: Break::Next,
                text: text.into(),
            }],
            end: End::Wait,
        }
    }

    /// Adds a line after the last.
    pub fn then(mut self, brk: Break, text: impl Into<String>) -> Self {
        self.lines.push(DialogueLine {
            brk,
            text: text.into(),
        });
        self
    }

    /// The same dialogue ending with `end`.
    pub fn with_end(mut self, end: End) -> Self {
        self.end = end;
        self
    }

    /// Joins `other` after this one: its first line starts a new page.
    pub fn append(&mut self, other: &Dialogue) {
        for (i, line) in other.lines.iter().enumerate() {
            self.lines.push(DialogueLine {
                brk: if i == 0 && !self.lines.is_empty() {
                    Break::Page
                } else {
                    line.brk
                },
                text: line.text.clone(),
            });
        }
        self.end = other.end.clone();
    }

    /// Replaces each `{NAME}` with what `value(NAME)` gives. Names it does not know stay as
    /// they are, so a missing value shows up rather than vanishing.
    pub fn fill(&self, value: impl Fn(&str) -> Option<String>) -> Dialogue {
        let lines = self
            .lines
            .iter()
            .map(|line| DialogueLine {
                brk: line.brk,
                text: fill_text(&line.text, &value),
            })
            .collect();
        let end = match &self.end {
            End::Choice {
                options,
                default,
                cancel,
            } => End::Choice {
                options: options
                    .iter()
                    .map(|o| ChoiceText::new(fill_text(&o.text, &value)))
                    .collect(),
                default: *default,
                cancel: *cancel,
            },
            other => other.clone(),
        };
        Dialogue { lines, end }
    }
}

/// Replaces each `{NAME}` in `text`.
pub fn fill_text(text: &str, value: &impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                match value(name) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// How a text box reveals and moves its text, in fixed ticks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextBoxParams {
    /// Rows the box shows.
    pub rows: usize,
    /// Ticks per character. 0 shows each line at once.
    pub ticks_per_char: u32,
    /// Ticks per character while the player holds the speed-up button.
    pub fast_ticks_per_char: u32,
    /// Ticks a scroll takes before the next line starts.
    pub scroll_ticks: u32,
}

impl Default for TextBoxParams {
    fn default() -> Self {
        Self {
            rows: 2,
            ticks_per_char: 3,
            fast_ticks_per_char: 1,
            scroll_ticks: 4,
        }
    }
}

/// What the box is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextBoxState {
    /// Revealing a line.
    Typing,
    /// Waiting for the player; the game draws its "more" marker.
    Waiting,
    /// Moving the rows up before the next line.
    Scrolling,
    /// The last page is shown and the player is picking an option ([`End::Choice`]).
    Choosing,
    /// Every line is shown and the box needs nothing more ([`End::Hold`], the player advanced
    /// past the last [`End::Wait`], or answered the [`End::Choice`]).
    Done,
}

/// Plays a [`Dialogue`].
#[derive(Clone, Debug)]
pub struct TextBox {
    dialogue: Dialogue,
    pub params: TextBoxParams,
    rows: Vec<String>,
    /// The line being typed and how many characters of it show.
    line: usize,
    shown: usize,
    /// Ticks since the last character.
    clock: u32,
    state: TextBoxState,
    scroll_left: u32,
    /// The break to carry out when the player advances or the scroll ends.
    pending: Option<Break>,
    /// The selected option while choosing, and the answer once picked.
    selected: usize,
    answer: Option<usize>,
}

impl TextBox {
    pub fn new(dialogue: Dialogue, params: TextBoxParams) -> Self {
        let rows = params.rows.max(1);
        let mut tb = Self {
            dialogue,
            params: TextBoxParams { rows, ..params },
            rows: vec![String::new()],
            line: 0,
            shown: 0,
            clock: 0,
            state: TextBoxState::Typing,
            scroll_left: 0,
            pending: None,
            selected: 0,
            answer: None,
        };
        if tb.dialogue.lines.is_empty() {
            tb.rows.clear();
            tb.state = tb.end_state();
        }
        tb
    }

    /// The state after the last line, by how the dialogue ends.
    fn end_state(&mut self) -> TextBoxState {
        match &self.dialogue.end {
            End::Wait => TextBoxState::Waiting,
            End::Hold => TextBoxState::Done,
            End::Choice {
                options, default, ..
            } => {
                self.selected = (*default).min(options.len().saturating_sub(1));
                TextBoxState::Choosing
            }
        }
    }

    /// The choice to draw while the player is picking, or `None`.
    pub fn choice(&self) -> Option<ChoiceView<'_>> {
        if self.state != TextBoxState::Choosing {
            return None;
        }
        match &self.dialogue.end {
            End::Choice {
                options, cancel, ..
            } => Some(ChoiceView {
                options,
                selected: self.selected,
                cancel: *cancel,
            }),
            _ => None,
        }
    }

    /// Applies the player's input to the choice. Returns the picked option's index on the
    /// input that picks it, after which the box is done; `None` otherwise, and always when
    /// no choice is open. A choice with no options is answered by nothing.
    pub fn answer(&mut self, input: ChoiceInput) -> Option<usize> {
        let (count, cancel) = match (&self.dialogue.end, self.state) {
            (
                End::Choice {
                    options, cancel, ..
                },
                TextBoxState::Choosing,
            ) => (options.len(), *cancel),
            _ => return None,
        };
        if count == 0 {
            return None;
        }
        let picked = match input {
            ChoiceInput::Up => {
                self.selected = self.selected.saturating_sub(1);
                None
            }
            ChoiceInput::Down => {
                self.selected = (self.selected + 1).min(count - 1);
                None
            }
            ChoiceInput::Select(i) => {
                self.selected = i.min(count - 1);
                None
            }
            ChoiceInput::Accept => Some(self.selected),
            ChoiceInput::Cancel => cancel.filter(|&c| c < count),
        };
        if let Some(index) = picked {
            self.answer = Some(index);
            self.state = TextBoxState::Done;
        }
        picked
    }

    /// The option the player picked, once they have.
    pub fn answered(&self) -> Option<usize> {
        self.answer
    }

    /// The rows to draw, top first, with the text revealed so far.
    pub fn rows(&self) -> &[String] {
        &self.rows
    }

    pub fn state(&self) -> TextBoxState {
        self.state
    }

    /// Whether it waits for the player (draw the "more" marker).
    pub fn waiting(&self) -> bool {
        self.state == TextBoxState::Waiting
    }

    pub fn done(&self) -> bool {
        self.state == TextBoxState::Done
    }

    /// Whether the player is at the last line and the box only waits to close.
    pub fn at_end(&self) -> bool {
        self.line + 1 >= self.dialogue.lines.len()
            && matches!(
                self.state,
                TextBoxState::Waiting | TextBoxState::Choosing | TextBoxState::Done
            )
    }

    /// Shows every line at once, as when the player skips (the last page stays). A choice
    /// stays open for the player to answer.
    pub fn finish(&mut self) {
        while !matches!(self.state, TextBoxState::Done | TextBoxState::Choosing) {
            if self.state == TextBoxState::Waiting && self.at_end() {
                self.state = TextBoxState::Done;
                break;
            }
            self.tick(true, true);
        }
    }

    /// One tick. `advance` is true on the tick the player presses the advance button; `fast`
    /// while they hold the speed-up button.
    pub fn tick(&mut self, advance: bool, fast: bool) {
        match self.state {
            TextBoxState::Done | TextBoxState::Choosing => {}
            TextBoxState::Waiting => {
                if advance {
                    match self.pending.take() {
                        Some(brk) => self.start_next(brk),
                        None => self.state = TextBoxState::Done,
                    }
                }
            }
            TextBoxState::Scrolling => {
                if self.scroll_left <= 1 {
                    self.scroll_up();
                    self.state = TextBoxState::Typing;
                } else {
                    self.scroll_left -= 1;
                }
            }
            TextBoxState::Typing => self.type_chars(fast),
        }
    }

    fn type_chars(&mut self, fast: bool) {
        let Some(line) = self.dialogue.lines.get(self.line) else {
            self.state = TextBoxState::Done;
            return;
        };
        let total = line.text.chars().count();
        let per = if fast {
            self.params.fast_ticks_per_char
        } else {
            self.params.ticks_per_char
        };
        if per == 0 {
            self.shown = total;
        } else {
            self.clock += 1;
            if self.clock >= per {
                self.clock = 0;
                self.shown = (self.shown + 1).min(total);
            }
        }
        let text: String = line.text.chars().take(self.shown).collect();
        if let Some(last) = self.rows.last_mut() {
            *last = text;
        }
        if self.shown >= total {
            self.line_finished();
        }
    }

    fn line_finished(&mut self) {
        match self.dialogue.lines.get(self.line + 1).map(|l| l.brk) {
            Some(Break::Next) => {
                if self.rows.len() < self.params.rows {
                    self.advance_line();
                    self.rows.push(String::new());
                } else {
                    self.advance_line();
                    self.begin_scroll();
                }
            }
            Some(brk) => {
                self.pending = Some(brk);
                self.state = TextBoxState::Waiting;
            }
            None => {
                self.state = self.end_state();
            }
        }
    }

    fn start_next(&mut self, brk: Break) {
        self.advance_line();
        match brk {
            Break::Page => {
                self.rows.clear();
                self.rows.push(String::new());
                self.state = TextBoxState::Typing;
            }
            Break::Scroll | Break::Next => {
                if self.rows.len() < self.params.rows {
                    self.rows.push(String::new());
                    self.state = TextBoxState::Typing;
                } else {
                    self.begin_scroll();
                }
            }
        }
    }

    fn advance_line(&mut self) {
        self.line += 1;
        self.shown = 0;
        self.clock = 0;
    }

    fn begin_scroll(&mut self) {
        if self.params.scroll_ticks == 0 {
            self.scroll_up();
            self.state = TextBoxState::Typing;
        } else {
            self.scroll_left = self.params.scroll_ticks;
            self.state = TextBoxState::Scrolling;
        }
    }

    fn scroll_up(&mut self) {
        if !self.rows.is_empty() {
            self.rows.remove(0);
        }
        self.rows.push(String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instant() -> TextBoxParams {
        TextBoxParams {
            rows: 2,
            ticks_per_char: 0,
            fast_ticks_per_char: 0,
            scroll_ticks: 0,
        }
    }

    fn run_until_wait(tb: &mut TextBox) {
        for _ in 0..1000 {
            if matches!(
                tb.state(),
                TextBoxState::Waiting | TextBoxState::Choosing | TextBoxState::Done
            ) {
                return;
            }
            tb.tick(false, false);
        }
        panic!("never waited");
    }

    #[test]
    fn names_in_braces_are_filled_and_unknown_ones_stay() {
        let d = Dialogue::line("{PLAYER} waits by {NOBODY}'s {")
            .fill(|n| (n == "PLAYER").then(|| "Player 1".to_string()));
        assert_eq!(d.lines[0].text, "Player 1 waits by {NOBODY}'s {");
    }

    #[test]
    fn characters_appear_one_at_a_time_and_faster_when_held() {
        let p = TextBoxParams {
            ticks_per_char: 2,
            fast_ticks_per_char: 1,
            ..instant()
        };
        let mut tb = TextBox::new(Dialogue::line("Hello"), p);
        tb.tick(false, false);
        assert_eq!(tb.rows(), [""]);
        tb.tick(false, false);
        assert_eq!(tb.rows(), ["H"]);
        tb.tick(false, true);
        assert_eq!(tb.rows(), ["He"]);
        run_until_wait(&mut tb);
        assert_eq!(tb.rows(), ["Hello"]);
        assert!(tb.waiting() && tb.at_end());
        tb.tick(true, false);
        assert!(tb.done());
    }

    #[test]
    fn lines_fill_the_box_then_scroll_and_pages_clear_it() {
        let d = Dialogue::line("one")
            .then(Break::Next, "two")
            .then(Break::Scroll, "three")
            .then(Break::Page, "four")
            .then(Break::Next, "five");
        let mut tb = TextBox::new(d, instant());
        run_until_wait(&mut tb);
        assert_eq!(tb.rows(), ["one", "two"]);
        assert!(tb.waiting() && !tb.at_end());
        tb.tick(true, false);
        run_until_wait(&mut tb);
        assert_eq!(tb.rows(), ["two", "three"]);
        tb.tick(true, false);
        run_until_wait(&mut tb);
        assert_eq!(tb.rows(), ["four", "five"]);
        assert!(tb.at_end());
        tb.tick(true, false);
        assert!(tb.done());
    }

    #[test]
    fn a_full_box_scrolls_on_a_next_line_without_waiting_and_hold_ends_at_once() {
        let d = Dialogue::line("a")
            .then(Break::Next, "b")
            .then(Break::Next, "c")
            .with_end(End::Hold);
        let mut tb = TextBox::new(
            d,
            TextBoxParams {
                scroll_ticks: 3,
                ..instant()
            },
        );
        run_until_wait(&mut tb);
        assert!(tb.done());
        assert_eq!(tb.rows(), ["b", "c"]);
    }

    #[test]
    fn appending_starts_a_new_page_and_finish_skips_to_the_end() {
        let mut d = Dialogue::line("first");
        d.append(&Dialogue::line("second").then(Break::Next, "third"));
        assert_eq!(d.lines[1].brk, Break::Page);
        let mut tb = TextBox::new(d, TextBoxParams::default());
        tb.finish();
        assert!(tb.done());
        assert_eq!(tb.rows(), ["second", "third"]);
    }

    /// A choice of `n` generated options.
    fn options(n: usize) -> Vec<ChoiceText> {
        (0..n)
            .map(|i| ChoiceText::new(format!("option {i}")))
            .collect()
    }

    fn asking(default: usize, cancel: Option<usize>) -> TextBox {
        let d = Dialogue::line("line one")
            .then(Break::Next, "line two")
            .with_end(End::Choice {
                options: options(3),
                default,
                cancel,
            });
        let mut tb = TextBox::new(d, instant());
        run_until_wait(&mut tb);
        tb
    }

    #[test]
    fn default_selected_first() {
        let tb = asking(2, None);
        assert_eq!(tb.state(), TextBoxState::Choosing);
        let view = tb.choice().unwrap();
        assert_eq!(view.selected, 2);
        assert_eq!(view.options.len(), 3);
        // The question stays on screen under the options.
        assert_eq!(tb.rows(), ["line one", "line two"]);
        // A default past the end selects the last option.
        assert_eq!(asking(9, None).choice().unwrap().selected, 2);
    }

    #[test]
    fn choice_returns_selected_index() {
        let mut tb = asking(0, None);
        // Advancing does not close a question.
        tb.tick(true, false);
        assert!(tb.choice().is_some());
        assert_eq!(tb.answer(ChoiceInput::Down), None);
        assert_eq!(tb.answer(ChoiceInput::Down), None);
        assert_eq!(tb.answer(ChoiceInput::Down), None);
        assert_eq!(tb.choice().unwrap().selected, 2, "stops at the last option");
        assert_eq!(tb.answer(ChoiceInput::Up), None);
        assert_eq!(tb.answer(ChoiceInput::Accept), Some(1));
        assert!(tb.done() && tb.choice().is_none());
        assert_eq!(tb.answered(), Some(1));
        // Nothing more is answered once done.
        assert_eq!(tb.answer(ChoiceInput::Accept), None);
        let mut tb = asking(0, None);
        tb.answer(ChoiceInput::Select(2));
        assert_eq!(tb.answer(ChoiceInput::Accept), Some(2));
    }

    #[test]
    fn cancel_returns_cancel_option() {
        let mut tb = asking(0, Some(2));
        assert_eq!(tb.answer(ChoiceInput::Cancel), Some(2));
        assert!(tb.done());
        // Without a cancel answer, cancel does nothing.
        let mut tb = asking(0, None);
        assert_eq!(tb.answer(ChoiceInput::Cancel), None);
        assert_eq!(tb.state(), TextBoxState::Choosing);
    }

    #[test]
    fn a_yes_no_question_answers_through_the_text_box() {
        // A box that types, waits, pages, then asks, driven tick by tick as a game does.
        let d = Dialogue::line("q {N}")
            .then(Break::Page, "second page")
            .with_end(End::yes_no("{Y}", "no"))
            .fill(|name| match name {
                "N" => Some("1".into()),
                "Y" => Some("yes".into()),
                _ => None,
            });
        let mut tb = TextBox::new(d, TextBoxParams::default());
        let mut ticks = 0;
        let mut answer = None;
        while answer.is_none() && ticks < 10_000 {
            ticks += 1;
            // The player presses advance whenever the box waits, then says no.
            let advance = tb.waiting();
            tb.tick(advance, false);
            if let Some(view) = tb.choice() {
                assert_eq!(view.options[0].text, "yes");
                assert_eq!(view.selected, 0);
                answer = tb.answer(ChoiceInput::Cancel);
            }
        }
        assert_eq!(answer, Some(1));
        assert_eq!(tb.rows(), ["second page"]);
        // finish() stops at an open question rather than skipping it.
        let mut tb = TextBox::new(
            Dialogue::line("ask").with_end(End::yes_no("a", "b")),
            TextBoxParams::default(),
        );
        tb.finish();
        assert_eq!(tb.state(), TextBoxState::Choosing);
        assert_eq!(tb.answer(ChoiceInput::Accept), Some(0));
        // It reads from RON with a default and cancel.
        let ron = "(lines: [(text: \"x\")], end: Choice(options: [(text: \"a\"), (text: \"b\")], cancel: Some(1)))";
        let d: Dialogue = euc_reflect::from_ron(ron).unwrap();
        assert_eq!(
            d.end,
            End::Choice {
                options: vec![ChoiceText::new("a"), ChoiceText::new("b")],
                default: 0,
                cancel: Some(1)
            }
        );
    }
}
