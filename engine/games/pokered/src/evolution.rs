//! Evolution: which species a creature becomes by level, item or trade, what changes when
//! it does, and the screen that shows it (which the player can stop with B).

use std::collections::VecDeque;

use euc_narrative::dialogue::{Dialogue, TextBox};
use euc_renderer::{CanvasFrame, CanvasQuad};

use crate::data::GameData;
use crate::gfx::{Ink, Textures};
use crate::input::Pad;
use crate::learn::Learner;
use crate::mon::{Gain, Mon};
use crate::pack::paths;
use crate::text_box_params;

/// What a creature would evolve into by `method` (`LEVEL`, `ITEM`, `TRADE`) when `ok`
/// accepts the method's parameter (a level or an item).
fn evolves_by(
    data: &GameData,
    mon: &Mon,
    method: &str,
    ok: impl Fn(&str) -> bool,
) -> Option<String> {
    data.species(&mon.species)?
        .evolutions
        .iter()
        .find(|(m, param, _)| m == method && ok(param))
        .map(|(_, _, into)| into.clone())
}

/// The species a creature evolves into at its level, if it has reached it.
pub fn level_evolution(data: &GameData, mon: &Mon) -> Option<String> {
    evolves_by(data, mon, "LEVEL", |lv| {
        lv.parse::<u32>().is_ok_and(|lv| mon.level >= lv)
    })
}

/// The species `item` (such as `MOON_STONE`) evolves a creature into, if any.
pub fn item_evolution(data: &GameData, mon: &Mon, item: &str) -> Option<String> {
    evolves_by(data, mon, "ITEM", |i| i == item)
}

/// The species a creature evolves into when traded, if any.
pub fn trade_evolution(data: &GameData, mon: &Mon) -> Option<String> {
    evolves_by(data, mon, "TRADE", |_| true)
}

/// Makes `mon` the species `into`: a nickname that was the old species' name follows the
/// new one, HP rises with the new max HP, and it learns its new species' moves for its level
/// (those with no room are returned to ask about).
pub fn evolve(data: &GameData, mon: &mut Mon, into: &str) -> Vec<Gain> {
    let Some(new) = data.species(into).cloned() else {
        return Vec::new();
    };
    let old_max = mon.max_hp(data);
    if mon.nick == data.species_name(&mon.species) {
        mon.nick = new.name.clone();
    }
    mon.species = new.id.clone();
    let new_max = mon.max_hp(data);
    if !mon.fainted() {
        mon.hp = (mon.hp + new_max.saturating_sub(old_max)).min(new_max);
    }
    mon.level_moves(data, &new)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Intro,
    Animating,
    /// Evolved: the messages, then the moves its new species learns.
    Learning,
    Closing,
}

/// The evolution screen for one party creature.
pub struct Evolution {
    pub mon: usize,
    from: String,
    into: String,
    stage: Stage,
    ticks: u32,
    text: Option<TextBox>,
    gains: VecDeque<Gain>,
    learner: Option<Learner>,
    /// Whether it evolved (false when the player stopped it).
    pub evolved: bool,
    done: bool,
}

/// How long the pictures flicker before the change.
const ANIMATION_TICKS: u32 = 200;

impl Evolution {
    pub fn new(data: &GameData, party: &[Mon], mon: usize, into: &str) -> Self {
        let m = &party[mon];
        let nick = m.nick.clone();
        let mut e = Self {
            mon,
            from: m.species.clone(),
            into: into.to_string(),
            stage: Stage::Intro,
            ticks: 0,
            text: None,
            gains: VecDeque::new(),
            learner: None,
            evolved: false,
            done: false,
        };
        e.say(
            data.text("_IsEvolvingText")
                .fill(|k| (k == "STRING").then(|| nick.clone())),
        );
        e
    }

    pub fn done(&self) -> bool {
        self.done
    }

    fn say(&mut self, d: Dialogue) {
        self.text = Some(TextBox::new(d, text_box_params()));
    }

    pub fn tick(&mut self, data: &GameData, pad: &Pad, party: &mut [Mon]) {
        if self.done {
            return;
        }
        if let Some(l) = &mut self.learner {
            l.tick(data, pad, party);
            if l.done() {
                self.learner = None;
            }
            return;
        }
        if let Some(tb) = &mut self.text {
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                self.text = None;
            } else {
                return;
            }
        }
        match self.stage {
            Stage::Intro => self.stage = Stage::Animating,
            Stage::Animating => {
                self.ticks += 1;
                if pad.b_pressed {
                    let nick = party[self.mon].nick.clone();
                    self.say(
                        data.text("_StoppedEvolvingText")
                            .fill(|k| (k == "STRING").then(|| nick.clone())),
                    );
                    self.stage = Stage::Closing;
                } else if self.ticks >= ANIMATION_TICKS {
                    let old = party[self.mon].nick.clone();
                    self.gains = evolve(data, &mut party[self.mon], &self.into).into();
                    self.evolved = true;
                    let name = data.species_name(&self.into);
                    let mut d = data
                        .text("_EvolvedText")
                        .fill(|k| (k == "STRING").then(|| old.clone()));
                    let into = data
                        .text("_IntoText")
                        .fill(|k| (k == "STRING").then(|| name.clone()));
                    for l in into.lines.into_iter().filter(|l| !l.text.is_empty()) {
                        d = d.then(l.brk, l.text);
                    }
                    self.say(d);
                    self.stage = Stage::Learning;
                }
            }
            Stage::Learning => match self.gains.pop_front() {
                Some(Gain::Learned(m)) => {
                    let (nick, name) = (party[self.mon].nick.clone(), data.move_name(&m));
                    self.say(data.text("_LearnedMove1Text").fill(|k| match k {
                        "wLearnMoveMonName" => Some(nick.clone()),
                        "STRING" => Some(name.clone()),
                        _ => None,
                    }));
                }
                Some(Gain::CouldNotLearn(m)) => {
                    self.learner = Some(Learner::new(data, party, self.mon, &m));
                }
                Some(Gain::Level(_)) => {}
                None => self.done = true,
            },
            Stage::Closing => self.done = true,
        }
    }

    /// The species shown: the old one, flickering to the new faster and faster.
    fn shown(&self) -> &str {
        match self.stage {
            Stage::Intro => &self.from,
            Stage::Animating => {
                let period = 16u32.saturating_sub(self.ticks / 14).max(2);
                if (self.ticks / period) % 2 == 1 {
                    &self.into
                } else {
                    &self.from
                }
            }
            _ if self.evolved => &self.into,
            _ => &self.from,
        }
    }

    pub fn draw(
        &self,
        frame: &mut CanvasFrame,
        ink: &Ink,
        tex: &mut Textures,
        data: &GameData,
        party: &[Mon],
    ) -> Result<(), String> {
        ink.rect(frame, 0, 0, 160, 144, 0);
        if let Some(sp) = data.species(self.shown()) {
            let pal = data.palette(&sp.palette);
            let t = tex.get(&data.content, &paths::front(&sp.pic), &pal, false)?;
            frame.push(CanvasQuad::new(
                t.id,
                [0, 0, t.w, t.h],
                [52 + (56 - t.w as i32) / 2, 24 + 56 - t.h as i32],
            ));
        }
        if let Some(l) = &self.learner {
            l.draw(frame, ink, data, party);
            return Ok(());
        }
        ink.frame_box(frame, 0, 12, 19, 17);
        if let Some(tb) = &self.text {
            for (i, row) in tb.rows().iter().enumerate() {
                ink.text(frame, row, 1, 14 + i as i32 * 2);
            }
            if tb.waiting() {
                ink.more(frame, 18, 16);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fight::tests::{fixture, mon};
    use crate::input::Held;

    fn evolving_data() -> GameData {
        let mut data = fixture();
        let raticate = {
            let mut s = data.species("RATTATA").unwrap().clone();
            s.id = "RATICATE".into();
            s.name = "RATICATE".into();
            s.base = [55, 81, 60, 97, 50];
            s.learnset = vec![(20, "SLASH".into())];
            s
        };
        let rattata = data.species.iter_mut().find(|s| s.id == "RATTATA").unwrap();
        rattata.evolutions = vec![
            ("LEVEL".into(), "20".into(), "RATICATE".into()),
            ("ITEM".into(), "MOON_STONE".into(), "GEODUDE".into()),
        ];
        let mut species = data.species.clone();
        species.push(raticate);
        GameData::from_parts(
            species,
            data.moves.clone(),
            data.types.clone(),
            Default::default(),
        )
    }

    #[test]
    fn creatures_evolve_by_level_and_item_and_keep_their_hp_share() {
        let data = evolving_data();
        let mut m = mon(&data, "RATTATA", 19, &["TACKLE"]);
        assert_eq!(level_evolution(&data, &m), None);
        m.level = 20;
        assert_eq!(level_evolution(&data, &m).as_deref(), Some("RATICATE"));
        assert_eq!(
            item_evolution(&data, &m, "MOON_STONE").as_deref(),
            Some("GEODUDE")
        );
        assert_eq!(item_evolution(&data, &m, "FIRE_STONE"), None);
        assert_eq!(trade_evolution(&data, &m), None);
        m.hp = m.max_hp(&data) - 3;
        let gains = evolve(&data, &mut m, "RATICATE");
        assert_eq!(m.species, "RATICATE");
        assert_eq!(m.nick, "RATICATE");
        assert_eq!(m.hp, m.max_hp(&data) - 3);
        assert_eq!(gains, vec![Gain::Learned("SLASH".into())]);
    }

    #[test]
    fn the_screen_evolves_or_is_stopped_with_b() {
        let data = evolving_data();
        let mut party = vec![mon(&data, "RATTATA", 20, &["TACKLE"])];
        let mut e = Evolution::new(&data, &party, 0, "RATICATE");
        let mut pad = Pad::idle();
        for t in 0..2000 {
            if e.done() {
                break;
            }
            pad = Pad::next(
                &pad,
                if t % 2 == 0 {
                    Held::a()
                } else {
                    Held::default()
                },
            );
            e.tick(&data, &pad, &mut party);
        }
        assert!(e.done() && e.evolved);
        assert_eq!(party[0].species, "RATICATE");
        assert!(party[0].knows("SLASH"));

        let mut party = vec![mon(&data, "RATTATA", 20, &["TACKLE"])];
        let mut e = Evolution::new(&data, &party, 0, "RATICATE");
        let mut pad = Pad::idle();
        for t in 0..2000 {
            if e.done() {
                break;
            }
            let held = if e.stage == Stage::Animating {
                Held::b()
            } else if t % 2 == 0 {
                Held::a()
            } else {
                Held::default()
            };
            pad = Pad::next(&pad, held);
            e.tick(&data, &pad, &mut party);
        }
        assert!(e.done() && !e.evolved);
        assert_eq!(party[0].species, "RATTATA");
    }
}
