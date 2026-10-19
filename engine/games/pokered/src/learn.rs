//! Learning a move with four already known: the original's questions (forget one to make
//! room, or give up), as a small screen of its own that the battle (after a level up) and
//! the session (after an evolution, or a machine later) both run.

use euc_narrative::dialogue::{Dialogue, End, TextBox};
use euc_renderer::CanvasFrame;
use euc_ui::MenuCursor;

use crate::data::GameData;
use crate::gfx::Ink;
use crate::input::Pad;
use crate::mon::Mon;
use crate::text_box_params;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// "Delete an older move?" (yes or no).
    AskDelete,
    /// Which move to forget.
    Choose,
    /// "Abandon learning it?" (yes or no).
    AskAbandon,
    /// The last message; done when it closes.
    Closing,
}

/// A creature trying to learn a move.
pub struct Learner {
    /// The party slot of the creature.
    pub mon: usize,
    pub move_id: String,
    stage: Stage,
    text: Option<TextBox>,
    /// The rows of the last text, kept while a question is open.
    rows: Vec<String>,
    yes_no: MenuCursor,
    list: MenuCursor,
    /// Whether it learned the move (and in which slot).
    pub learned: Option<usize>,
    done: bool,
}

impl Learner {
    pub fn new(data: &GameData, party: &[Mon], mon: usize, move_id: &str) -> Self {
        let mut l = Self {
            mon,
            move_id: move_id.to_string(),
            stage: Stage::AskDelete,
            text: None,
            rows: Vec::new(),
            yes_no: MenuCursor::list(2),
            list: MenuCursor::list(4),
            learned: None,
            done: false,
        };
        l.say(l.trying(data, party));
        l
    }

    pub fn done(&self) -> bool {
        self.done
    }

    /// Whether a question or the move list waits for the player (no text showing).
    pub fn awaiting(&self) -> bool {
        self.text.is_none() && !self.done && self.stage != Stage::Closing
    }

    fn nick<'a>(&self, party: &'a [Mon]) -> &'a str {
        party.get(self.mon).map_or("", |m| m.nick.as_str())
    }

    fn fill(&self, data: &GameData, party: &[Mon], label: &str, string: &str) -> Dialogue {
        let nick = self.nick(party).to_string();
        let string = string.to_string();
        data.text(label).fill(|k| match k {
            "wLearnMoveMonName" => Some(nick.clone()),
            "STRING" => Some(string.clone()),
            _ => None,
        })
    }

    fn trying(&self, data: &GameData, party: &[Mon]) -> Dialogue {
        let name = data.move_name(&self.move_id);
        self.fill(data, party, "_TryingToLearnText", &name)
            .with_end(End::Hold)
    }

    fn say(&mut self, d: Dialogue) {
        self.rows.clear();
        self.text = Some(TextBox::new(d, text_box_params()));
    }

    /// One tick; the creature's moves change when it learns.
    pub fn tick(&mut self, data: &GameData, pad: &Pad, party: &mut [Mon]) {
        if self.done {
            return;
        }
        if let Some(tb) = &mut self.text {
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                self.rows = tb.rows().to_vec();
                self.text = None;
                if self.stage == Stage::Closing {
                    self.done = true;
                }
            }
            return;
        }
        let name = data.move_name(&self.move_id);
        match self.stage {
            Stage::AskDelete | Stage::AskAbandon => {
                if let Some((_, dy)) = pad.dir_pressed() {
                    self.yes_no.step(0, dy);
                }
                if !(pad.a_pressed || pad.b_pressed) {
                    return;
                }
                let yes = pad.a_pressed && self.yes_no.index() == 0;
                self.yes_no.select(0);
                match (self.stage, yes) {
                    (Stage::AskDelete, true) => {
                        self.stage = Stage::Choose;
                        self.list = MenuCursor::list(
                            party.get(self.mon).map_or(1, |m| m.moves.len().max(1)),
                        );
                        self.say(data.text("_WhichMoveToForgetText").with_end(End::Hold));
                    }
                    (Stage::AskDelete, false) => self.abandon(data, party),
                    (_, true) => {
                        self.stage = Stage::Closing;
                        let d = self.fill(data, party, "_DidNotLearnText", &name);
                        self.say(d);
                    }
                    (_, false) => {
                        self.stage = Stage::AskDelete;
                        let d = self.trying(data, party);
                        self.say(d);
                    }
                }
            }
            Stage::Choose => {
                if let Some((_, dy)) = pad.dir_pressed() {
                    self.list.step(0, dy);
                }
                if pad.b_pressed {
                    self.abandon(data, party);
                } else if pad.a_pressed {
                    let slot = self.list.index();
                    let Some(old) = party
                        .get(self.mon)
                        .and_then(|m| m.moves.get(slot))
                        .map(|k| data.move_name(&k.id))
                    else {
                        return;
                    };
                    if let Some(m) = party.get_mut(self.mon) {
                        m.replace_move(data, slot, &self.move_id);
                    }
                    self.learned = Some(slot);
                    let mut d = Dialogue::line(format!(
                        "{}{}",
                        first_line(&data.text("_OneTwoAndText")),
                        first_line(&data.text("_PoofText"))
                    ));
                    d.append(&self.fill(data, party, "_ForgotAndText", &old));
                    d.append(&self.fill(data, party, "_LearnedMove1Text", &name));
                    self.stage = Stage::Closing;
                    self.say(d);
                }
            }
            Stage::Closing => self.done = true,
        }
    }

    fn abandon(&mut self, data: &GameData, party: &[Mon]) {
        self.stage = Stage::AskAbandon;
        let name = data.move_name(&self.move_id);
        let d = self
            .fill(data, party, "_AbandonLearningText", &name)
            .with_end(End::Hold);
        self.say(d);
    }

    /// Draws the text box, and the question or the move list.
    pub fn draw(&self, frame: &mut CanvasFrame, ink: &Ink, data: &GameData, party: &[Mon]) {
        let rows = self
            .text
            .as_ref()
            .map_or(self.rows.as_slice(), |t| t.rows());
        ink.frame_box(frame, 0, 12, 19, 17);
        for (i, row) in rows.iter().enumerate() {
            ink.text(frame, row, 1, 14 + i as i32 * 2);
        }
        if self.text.as_ref().is_some_and(|t| t.waiting()) {
            ink.more(frame, 18, 16);
        }
        if self.text.is_some() {
            return;
        }
        match self.stage {
            Stage::AskDelete | Stage::AskAbandon => draw_yes_no(frame, ink, &self.yes_no),
            Stage::Choose => {
                ink.frame_box(frame, 4, 2, 19, 11);
                if let Some(m) = party.get(self.mon) {
                    for (i, k) in m.moves.iter().enumerate() {
                        ink.text(frame, &data.move_name(&k.id), 6, 3 + i as i32 * 2);
                    }
                }
                ink.cursor(frame, 5, 3 + self.list.index() as i32 * 2);
            }
            Stage::Closing => {}
        }
    }
}

/// The first line of a text, for the pieces the original prints on one line.
fn first_line(d: &Dialogue) -> String {
    d.lines.first().map(|l| l.text.clone()).unwrap_or_default()
}

/// The YES/NO box the original asks with, at the right above the text box.
pub fn draw_yes_no(frame: &mut CanvasFrame, ink: &Ink, cursor: &MenuCursor) {
    ink.frame_box(frame, 14, 7, 19, 11);
    ink.text(frame, "YES", 16, 8);
    ink.text(frame, "NO", 16, 10);
    ink.cursor(frame, 15, 8 + cursor.index() as i32 * 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fight::tests::{fixture, mon};
    use crate::input::Held;

    fn press(l: &mut Learner, data: &GameData, party: &mut [Mon], held: Held) {
        // Let any text finish, then press once.
        for _ in 0..400 {
            if l.text.is_none() || l.done() {
                break;
            }
            let p = Pad::next(&Pad::idle(), Held::a());
            l.tick(data, &p, party);
            l.tick(data, &Pad::idle(), party);
        }
        let p = Pad::next(&Pad::idle(), held);
        l.tick(data, &p, party);
    }

    #[test]
    fn a_fifth_move_replaces_the_chosen_one_or_is_given_up() {
        let data = fixture();
        let mut party = vec![mon(
            &data,
            "RATTATA",
            20,
            &["TACKLE", "GROWL", "SPLASH", "BIDE"],
        )];
        let mut l = Learner::new(&data, &party, 0, "SLASH");
        press(&mut l, &data, &mut party, Held::a()); // yes, delete
        press(
            &mut l,
            &data,
            &mut party,
            Held::toward(euc_gameplay::grid::Dir4::Down),
        );
        press(&mut l, &data, &mut party, Held::a()); // forget GROWL
        assert_eq!(party[0].moves[1].id, "SLASH");
        assert_eq!(l.learned, Some(1));
        for _ in 0..800 {
            if l.done() {
                break;
            }
            press(&mut l, &data, &mut party, Held::a());
        }
        assert!(l.done());

        let mut l = Learner::new(&data, &party, 0, "SLASH");
        press(&mut l, &data, &mut party, Held::b()); // no
        press(&mut l, &data, &mut party, Held::a()); // abandon: yes
        for _ in 0..800 {
            if l.done() {
                break;
            }
            press(&mut l, &data, &mut party, Held::a());
        }
        assert!(l.done() && l.learned.is_none());
    }
}
