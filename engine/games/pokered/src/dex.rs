//! The Pokédex: which species the player has seen and caught, the list, and each entry's
//! page (kind, height, weight and the pack's entry text).

use std::collections::BTreeSet;

use euc_narrative::dialogue::{TextBox, TextBoxParams};
use euc_renderer::{CanvasFrame, CanvasQuad};
use euc_ui::MenuCursor;

use crate::data::GameData;
use crate::gfx::{Ink, Textures};
use crate::input::Pad;
use crate::pack::{paths, Species};

/// Seen and caught species, by constant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DexMarks {
    pub seen: BTreeSet<String>,
    pub caught: BTreeSet<String>,
}

impl DexMarks {
    pub fn see(&mut self, species: &str) {
        self.seen.insert(species.to_string());
    }

    /// Caught (or received) is seen too.
    pub fn catch(&mut self, species: &str) {
        self.see(species);
        self.caught.insert(species.to_string());
    }
}

/// The species the list shows: by number, up to the highest one seen.
fn listed<'a>(data: &'a GameData, marks: &DexMarks) -> Vec<&'a Species> {
    let top = data
        .species
        .iter()
        .filter(|s| marks.seen.contains(&s.id))
        .map(|s| s.dex)
        .max()
        .unwrap_or(0);
    let mut out: Vec<&Species> = data
        .species
        .iter()
        .filter(|s| s.dex >= 1 && s.dex <= top)
        .collect();
    out.sort_by_key(|s| s.dex);
    out
}

/// The Pokédex screen.
pub struct Pokedex {
    cursor: MenuCursor,
    /// The entry open, and its text box.
    entry: Option<(String, Option<TextBox>)>,
}

impl Pokedex {
    pub fn new(data: &GameData, marks: &DexMarks) -> Self {
        let n = listed(data, marks).len();
        Self {
            cursor: MenuCursor::list(n.max(1)).windowed(7),
            entry: None,
        }
    }

    /// Whether an entry page is open (for bots and tests).
    pub fn entry_open(&self) -> bool {
        self.entry.is_some()
    }

    /// One tick. Returns true when the player closes the Pokédex.
    pub fn tick(&mut self, pad: &Pad, data: &GameData, marks: &DexMarks) -> bool {
        if let Some((_, text)) = &mut self.entry {
            match text {
                Some(tb) => {
                    tb.tick(pad.a_pressed || pad.b_pressed, false);
                    if tb.done() {
                        self.entry = None;
                    }
                }
                None => {
                    if pad.a_pressed || pad.b_pressed {
                        self.entry = None;
                    }
                }
            }
            return false;
        }
        if let Some((_, dy)) = pad.dir_pressed() {
            self.cursor.step(0, dy);
        }
        if pad.b_pressed {
            return true;
        }
        if pad.a_pressed {
            let list = listed(data, marks);
            if let Some(sp) = list.get(self.cursor.index()) {
                if marks.seen.contains(&sp.id) {
                    let text = data
                        .dex_entry(&sp.id)
                        .filter(|_| marks.caught.contains(&sp.id))
                        .map(|e| {
                            TextBox::new(
                                e.text.clone(),
                                TextBoxParams {
                                    rows: 3,
                                    ticks_per_char: 0,
                                    fast_ticks_per_char: 0,
                                    scroll_ticks: 0,
                                },
                            )
                        });
                    self.entry = Some((sp.id.clone(), text));
                }
            }
        }
        false
    }

    pub fn draw(
        &self,
        frame: &mut CanvasFrame,
        ink: &Ink,
        tex: &mut Textures,
        data: &GameData,
        marks: &DexMarks,
    ) -> Result<(), String> {
        ink.rect(frame, 0, 0, 160, 144, 0);
        if let Some((id, text)) = &self.entry {
            return self.draw_entry(frame, ink, tex, data, marks, id, text.as_ref());
        }
        let list = listed(data, marks);
        ink.text(frame, "CONTENTS", 1, 1);
        for (row, i) in self.cursor.visible().enumerate() {
            let y = 3 + row as i32 * 2;
            let Some(sp) = list.get(i) else {
                continue;
            };
            ink.text(frame, &format!("{:03}", sp.dex), 1, y);
            if marks.caught.contains(&sp.id) {
                ball_icon(frame, ink, 4 * 8, (y + 1) * 8);
            }
            let name = if marks.seen.contains(&sp.id) {
                sp.name.clone()
            } else {
                "----------".into()
            };
            ink.text(frame, &name, 5, y + 1);
        }
        if !list.is_empty() {
            ink.cursor(frame, 0, 4 + self.cursor.visible_index() as i32 * 2);
        }
        if self.cursor.more_below() {
            ink.more(frame, 13, 16);
        }
        // Counts down the right, as the original.
        ink.rect(frame, 15 * 8 - 2, 0, 1, 144, 3);
        ink.text(frame, "SEEN", 16, 2);
        ink.text(frame, &format!("{:>3}", marks.seen.len()), 16, 3);
        ink.text(frame, "OWN", 16, 5);
        ink.text(frame, &format!("{:>3}", marks.caught.len()), 16, 6);
        ink.text(frame, "DATA", 16, 10);
        ink.text(frame, "QUIT", 16, 14);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_entry(
        &self,
        frame: &mut CanvasFrame,
        ink: &Ink,
        tex: &mut Textures,
        data: &GameData,
        marks: &DexMarks,
        id: &str,
        text: Option<&TextBox>,
    ) -> Result<(), String> {
        let Some(sp) = data.species(id) else {
            return Ok(());
        };
        let pal = data.palette(&sp.palette);
        let t = tex.get(&data.content, &paths::front(&sp.pic), &pal, false)?;
        frame.push(CanvasQuad::new(
            t.id,
            [0, 0, t.w, t.h],
            [8 + (56 - t.w as i32) / 2, 8 + 56 - t.h as i32],
        ));
        ink.text(frame, &format!("No.{:03}", sp.dex), 2, 8);
        ink.text(frame, &sp.name, 9, 2);
        let entry = data.dex_entry(id).filter(|_| marks.caught.contains(id));
        match entry {
            Some(e) => {
                ink.text(frame, &e.kind, 9, 4);
                ink.text(
                    frame,
                    &format!("HT  {}'{:02}\"", e.height.0, e.height.1),
                    9,
                    6,
                );
                ink.text(
                    frame,
                    &format!("WT {:>4}.{}lb", e.weight / 10, e.weight % 10),
                    9,
                    8,
                );
            }
            None => {
                ink.text(frame, "HT  ?'??\"", 9, 6);
                ink.text(frame, "WT   ???lb", 9, 8);
            }
        }
        ink.rect(frame, 0, 9 * 8 + 4, 160, 1, 3);
        if let Some(tb) = text {
            for (i, row) in tb.rows().iter().enumerate() {
                ink.text(frame, row, 1, 11 + i as i32 * 2);
            }
            if tb.waiting() {
                ink.more(frame, 18, 16);
            }
        }
        Ok(())
    }
}

/// The caught mark: a small ball, drawn in rectangles (the original's tile comes from a
/// tileset the pack's font page does not hold).
fn ball_icon(frame: &mut CanvasFrame, ink: &Ink, x: i32, y: i32) {
    ink.rect(frame, x + 1, y, 5, 1, 3);
    ink.rect(frame, x, y + 1, 7, 5, 3);
    ink.rect(frame, x + 1, y + 6, 5, 1, 3);
    ink.rect_rgb(frame, x + 1, y + 1, 5, 2, [0xd0, 0x30, 0x20]);
    ink.rect(frame, x + 1, y + 4, 5, 2, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fight::tests::fixture;
    use crate::input::Held;

    #[test]
    fn the_list_runs_to_the_highest_seen_and_entries_open_for_seen_species() {
        let mut data = fixture();
        for (i, s) in data.species.iter_mut().enumerate() {
            s.dex = i as u32 + 1;
        }
        let mut marks = DexMarks::default();
        marks.see("GEODUDE");
        marks.catch("RATTATA");
        assert_eq!(listed(&data, &marks).len(), 2);
        assert!(marks.seen.contains("RATTATA"));
        let mut dex = Pokedex::new(&data, &marks);
        let a = Pad::next(&Pad::idle(), Held::a());
        dex.tick(&a, &data, &marks);
        assert!(dex.entry_open());
        dex.tick(&a, &data, &marks);
        assert!(!dex.entry_open());
        assert!(dex.tick(&Pad::next(&Pad::idle(), Held::b()), &data, &marks));
    }
}
