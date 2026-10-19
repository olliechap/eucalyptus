//! The party screen from the start menu: the list with HP bars, each creature's summary
//! (stats, types, trainer and ID, then experience and moves), and switching the order.
//! The battle's party list draws with [`draw_party_list`] too.

use euc_renderer::{CanvasFrame, CanvasQuad};
use euc_ui::MenuCursor;

use crate::battle::hp_bar;
use crate::data::GameData;
use crate::gfx::{Ink, Textures};
use crate::input::Pad;
use crate::mon::Mon;
use crate::pack::paths;

/// The party list on a blank screen, with `prompt` (lines split on `\n`) in the box below.
pub fn draw_party_list(
    frame: &mut CanvasFrame,
    ink: &Ink,
    data: &GameData,
    party: &[Mon],
    cursor: &MenuCursor,
    prompt: &str,
) {
    draw_rows(frame, ink, data, party, None);
    if !party.is_empty() {
        ink.cursor(frame, 1, 1 + cursor.index() as i32 * 2);
    }
    ink.frame_box(frame, 0, 12, 19, 17);
    for (i, line) in prompt.lines().enumerate() {
        ink.text(frame, line, 1, 14 + i as i32 * 2);
    }
}

fn draw_rows(
    frame: &mut CanvasFrame,
    ink: &Ink,
    data: &GameData,
    party: &[Mon],
    marked: Option<usize>,
) {
    ink.rect(frame, 0, 0, 160, 144, 0);
    for (i, m) in party.iter().enumerate() {
        let row = 1 + i as i32 * 2;
        if marked == Some(i) {
            // The creature picked to swap, marked with a hollow cursor.
            ink.tile(frame, 0xec, 1, row);
        }
        ink.text(frame, &m.nick, 3, row);
        ink.tile(frame, 0x6e, 13, row);
        ink.text(frame, &m.level.to_string(), 14, row);
        if m.fainted() {
            ink.text(frame, "FNT", 17, row);
        } else if let Some(s) = &m.status {
            ink.text(frame, s, 17, row);
        }
        ink.text(frame, "HP:", 4, row + 1);
        let max = m.max_hp(data);
        hp_bar(frame, ink, m.hp, max, 7 * 8, (row + 1) * 8 + 2);
        ink.text(frame, &format!("{:>3}/{:>3}", m.hp, max), 13, row + 1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    List,
    /// STATS, SWITCH or CANCEL for the creature under the cursor.
    Sub,
    /// Picking where to move the marked creature.
    Swap(usize),
    /// A creature's summary, page 1 or 2.
    Summary(usize, u8),
}

/// The party screen.
pub struct PartyMenu {
    cursor: MenuCursor,
    sub: MenuCursor,
    view: View,
}

impl PartyMenu {
    pub fn new(party: &[Mon]) -> Self {
        Self {
            cursor: MenuCursor::list(party.len().max(1)),
            sub: MenuCursor::list(3),
            view: View::List,
        }
    }

    /// One tick. Returns true when the player leaves the screen.
    pub fn tick(&mut self, pad: &Pad, party: &mut [Mon]) -> bool {
        let step = |c: &mut MenuCursor| {
            if let Some((_, dy)) = pad.dir_pressed() {
                c.step(0, dy);
            }
        };
        match self.view {
            View::List => {
                step(&mut self.cursor);
                if pad.b_pressed || party.is_empty() && pad.a_pressed {
                    return true;
                }
                if pad.a_pressed {
                    self.sub.select(0);
                    self.view = View::Sub;
                }
            }
            View::Sub => {
                step(&mut self.sub);
                if pad.b_pressed {
                    self.view = View::List;
                } else if pad.a_pressed {
                    self.view = match self.sub.index() {
                        0 => View::Summary(self.cursor.index(), 1),
                        1 => View::Swap(self.cursor.index()),
                        _ => View::List,
                    };
                }
            }
            View::Swap(from) => {
                step(&mut self.cursor);
                if pad.b_pressed {
                    self.view = View::List;
                } else if pad.a_pressed {
                    let to = self.cursor.index();
                    if to < party.len() && from < party.len() {
                        party.swap(from, to);
                    }
                    self.view = View::List;
                }
            }
            View::Summary(i, page) => {
                if pad.a_pressed && page == 1 {
                    self.view = View::Summary(i, 2);
                } else if pad.a_pressed || pad.b_pressed {
                    self.view = View::List;
                } else if let Some((_, dy)) = pad.dir_pressed() {
                    // Up and down move between creatures, as the original does.
                    let n = party.len() as i32;
                    if n > 0 {
                        let j = (i as i32 + dy).rem_euclid(n) as usize;
                        self.cursor.select(j);
                        self.view = View::Summary(j, page);
                    }
                }
            }
        }
        false
    }

    /// Whether a summary page is showing (for bots and tests).
    pub fn summary_page(&self) -> Option<u8> {
        match self.view {
            View::Summary(_, p) => Some(p),
            _ => None,
        }
    }

    pub fn draw(
        &self,
        frame: &mut CanvasFrame,
        ink: &Ink,
        tex: &mut Textures,
        data: &GameData,
        party: &[Mon],
        player: &str,
    ) -> Result<(), String> {
        match self.view {
            View::List => {
                draw_party_list(frame, ink, data, party, &self.cursor, "Choose a\nPOKéMON.")
            }
            View::Sub => {
                draw_party_list(frame, ink, data, party, &self.cursor, "");
                ink.frame_box(frame, 11, 11, 19, 17);
                for (i, label) in ["STATS", "SWITCH", "CANCEL"].iter().enumerate() {
                    ink.text(frame, label, 13, 12 + i as i32 * 2);
                }
                ink.cursor(frame, 12, 12 + self.sub.index() as i32 * 2);
            }
            View::Swap(from) => {
                draw_rows(frame, ink, data, party, Some(from));
                ink.cursor(frame, 1, 1 + self.cursor.index() as i32 * 2);
                ink.frame_box(frame, 0, 12, 19, 17);
                ink.text(frame, "Move POKéMON", 1, 14);
                ink.text(frame, "where?", 1, 16);
            }
            View::Summary(i, page) => {
                if let Some(m) = party.get(i) {
                    summary(frame, ink, tex, data, m, page, player)?;
                }
            }
        }
        Ok(())
    }
}

/// A creature's summary page: 1 for stats, types and trainer, 2 for experience and moves.
pub fn summary(
    frame: &mut CanvasFrame,
    ink: &Ink,
    tex: &mut Textures,
    data: &GameData,
    m: &Mon,
    page: u8,
    player: &str,
) -> Result<(), String> {
    ink.rect(frame, 0, 0, 160, 144, 0);
    let sp = data.species(&m.species);
    if let Some(sp) = sp {
        let pal = data.palette(&sp.palette);
        let t = tex.get(&data.content, &paths::front(&sp.pic), &pal, false)?;
        // Mirrored, facing right, as the original shows it here.
        frame.push(
            CanvasQuad::new(
                t.id,
                [0, 0, t.w, t.h],
                [8 + (56 - t.w as i32) / 2, 56 - t.h as i32],
            )
            .flipped_x(true),
        );
        ink.text(frame, &format!("No.{:03}", sp.dex), 1, 7);
    }
    ink.text(frame, &m.nick, 9, 1);
    let max = m.max_hp(data);
    if page == 1 {
        ink.tile(frame, 0x6e, 14, 2);
        ink.text(frame, &m.level.to_string(), 15, 2);
        ink.text(frame, "HP:", 9, 3);
        hp_bar(frame, ink, m.hp, max, 12 * 8, 3 * 8 + 2);
        ink.text(frame, &format!("{:>3}/{:>3}", m.hp, max), 11, 4);
        let state = if m.fainted() {
            "FNT".to_string()
        } else {
            m.status.clone().unwrap_or_else(|| "OK".into())
        };
        ink.text(frame, &format!("STATUS/{state}"), 9, 6);
        ink.frame_box(frame, 0, 8, 9, 17);
        let stats = m.stats_in(data);
        for (k, name) in ["ATTACK", "DEFENSE", "SPEED", "SPECIAL"].iter().enumerate() {
            let row = 9 + k as i32 * 2;
            ink.text(frame, name, 1, row);
            ink.text(frame, &format!("{:>3}", stats[k + 1]), 6, row + 1);
        }
        ink.frame_box(frame, 9, 8, 19, 17);
        if let Some(sp) = sp {
            let name = |t: &str| data.types.names.get(t).cloned().unwrap_or_else(|| t.into());
            ink.text(frame, "TYPE1/", 10, 9);
            ink.text(frame, &name(&sp.types[0]), 11, 10);
            if sp.types[1] != sp.types[0] {
                ink.text(frame, "TYPE2/", 10, 11);
                ink.text(frame, &name(&sp.types[1]), 11, 12);
            }
        }
        ink.text(frame, "IDNo/", 10, 13);
        ink.text(frame, &format!("{:05}", m.ot_id), 12, 14);
        ink.text(frame, "OT/", 10, 15);
        let ot = if m.ot.is_empty() { player } else { &m.ot };
        ink.text(frame, ot, 12, 16);
    } else {
        ink.text(frame, "EXP POINTS", 9, 3);
        ink.text(frame, &format!("{:>9}", m.exp), 10, 4);
        ink.text(frame, "LEVEL UP", 9, 5);
        let next = (m.level + 1).min(100);
        ink.text(frame, &format!("{:>5} to", m.exp_to_next(data)), 9, 6);
        ink.tile(frame, 0x6e, 17, 6);
        ink.text(frame, &next.to_string(), 18, 6);
        ink.frame_box(frame, 0, 8, 19, 17);
        for slot in 0..4 {
            let row = 9 + slot as i32 * 2;
            match m.moves.get(slot) {
                Some(k) => {
                    ink.text(frame, &data.move_name(&k.id), 2, row);
                    let max = data.move_data(&k.id).map_or(0, |d| d.pp);
                    ink.text(frame, &format!("PP {:>2}/{:>2}", k.pp, max), 11, row + 1);
                }
                None => ink.text(frame, "-", 2, row),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fight::tests::{fixture, mon};
    use crate::input::Held;
    use euc_gameplay::grid::Dir4;

    fn press(m: &mut PartyMenu, party: &mut [Mon], held: Held) -> bool {
        m.tick(&Pad::next(&Pad::idle(), held), party)
    }

    #[test]
    fn the_party_screen_shows_a_summary_and_switches_order() {
        let data = fixture();
        let mut party = vec![
            mon(&data, "RATTATA", 5, &["TACKLE"]),
            mon(&data, "PIKACHU", 6, &["THUNDERSHOCK"]),
        ];
        let mut m = PartyMenu::new(&party);
        press(&mut m, &mut party, Held::a());
        press(&mut m, &mut party, Held::a());
        assert_eq!(m.summary_page(), Some(1));
        press(&mut m, &mut party, Held::a());
        assert_eq!(m.summary_page(), Some(2));
        press(&mut m, &mut party, Held::a());
        assert_eq!(m.summary_page(), None);
        // SWITCH the first with the second.
        press(&mut m, &mut party, Held::a());
        press(&mut m, &mut party, Held::toward(Dir4::Down));
        press(&mut m, &mut party, Held::a());
        press(&mut m, &mut party, Held::toward(Dir4::Down));
        press(&mut m, &mut party, Held::a());
        assert_eq!(party[0].species, "PIKACHU");
        assert!(press(&mut m, &mut party, Held::b()));
    }
}
