//! Battles, wild and against trainers: the menus, turn order, catching, running, trainer
//! AI items and switches, sending out the next creature, experience shared among the
//! creatures that fought, learning moves, prize money and fainting, by the first
//! generation's rules. The turn logic itself is in [`crate::fight`]. Each choice works out
//! the whole turn at once and queues what the player sees (messages, HP bars draining, a
//! creature fainting), which then plays out a tick at a time.

use std::collections::{BTreeSet, VecDeque};

use euc_math::{Rng, StreamId};
use euc_narrative::dialogue::{Break, Dialogue, End, TextBox};
use euc_renderer::{CanvasFrame, CanvasQuad};
use euc_ui::MenuCursor;

use crate::data::GameData;
use crate::fight::{self, Choice, Fight, ENEMY, PLAYER};
use crate::gfx::{Ink, Palette, Textures};
use crate::input::Pad;
use crate::learn::{draw_yes_no, Learner};
use crate::mon::{exp_share, stat_exp_share, status, Gain, Mon};
use crate::moves::Stat;
use crate::pack::{paths, TrainerClass};
use crate::party::draw_party_list;
use crate::sound::{sfx, victory_music, BattleKind, SoundCue};
use crate::text_box_params;
use crate::trainer::{self, AiAction};

/// How a battle ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Won,
    Ran,
    Caught(Box<Mon>),
    /// Every creature in the party fainted.
    Lost,
}

/// What the battle shows, in order.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Fight(fight::Step),
    /// Send out the party creature at this index.
    SendOut(usize),
    /// The opponent sends out its creature at this index.
    EnemySendOut(usize),
    /// Show or hide the trainer's picture.
    Trainer(bool),
    /// Ask the player to pick another creature after theirs fainted.
    ForceSwitch,
    /// A wild battle: "Use next creature?" (no tries to run).
    AskNextMon,
    /// The trainer is about to send out this creature: the player may switch first.
    AskSwitch(usize),
    /// A party creature tries to learn a move with four known.
    Learn {
        mon: usize,
        move_id: String,
    },
    End(Outcome),
    /// A sound, in its place among the steps.
    Sound(SoundCue),
}

impl Step {
    fn text(d: Dialogue) -> Self {
        Step::Fight(fight::Step::Text(d))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartyWhy {
    /// Switching as the turn's action.
    Turn,
    /// The creature in front fainted.
    Forced,
    /// A free switch before the trainer's next creature.
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    NextMon,
    Switch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Playing,
    Menu,
    Moves,
    /// Picking the opponent's move to copy, for Mimic in this slot.
    Mimic(usize),
    Party(PartyWhy),
    Bag,
    Ask(Ask),
    Learn,
    Done,
}

/// What a side does this turn.
#[derive(Clone, Debug)]
enum Action {
    Move(Choice),
    Switch(usize),
    Item(String),
    Run,
}

/// The trainer being fought.
struct Foe {
    class: TrainerClass,
    name: String,
    /// What the trainer says when beaten, and when the player loses.
    end_text: Option<Dialogue>,
    win_text: Option<Dialogue>,
    /// AI routine uses left for the creature in front.
    ai_left: u32,
}

/// A battle in progress.
pub struct Battle {
    /// The opponent's creatures (one for a wild battle).
    pub enemies: Vec<Mon>,
    pub enemy_index: usize,
    /// The party's creature in front.
    pub active: usize,
    fight: Fight,
    foe: Option<Foe>,
    queue: VecDeque<Step>,
    text: Option<TextBox>,
    held_rows: Vec<String>,
    mode: Mode,
    menu: MenuCursor,
    moves: MenuCursor,
    party_menu: MenuCursor,
    bag_menu: MenuCursor,
    yes_no: MenuCursor,
    learner: Option<Learner>,
    shown_hp: [u32; 2],
    shown_active: Option<usize>,
    shown_enemy: Option<usize>,
    trainer_shown: bool,
    blink: (usize, u32),
    fainted_shown: [bool; 2],
    run_attempts: u32,
    outcome: Option<Outcome>,
    /// Party creatures that have been in front against the opponent's current creature.
    participants: BTreeSet<usize>,
    /// Prize money and Pay Day money won, paid when the battle is won.
    money_won: u32,
    /// Party creatures that levelled up, for evolution after the battle.
    pub levelled: BTreeSet<usize>,
    /// Species the player saw, for the Pokédex.
    pub seen: Vec<String>,
    /// Sounds since the session last took them.
    pub sounds: Vec<SoundCue>,
    /// The options' battle style: with shift on, the player may switch before a trainer's
    /// next creature comes out; set skips the question.
    pub shift: bool,
    /// The options' battle animation: off, hits do not blink.
    pub animate: bool,
    /// A battle the story goes on after losing (the first rival battle): no blacking out.
    pub lose_ok: bool,
}

/// What the battle can see of the player.
pub struct PlayerSide<'a> {
    pub name: &'a str,
    pub party: &'a mut Vec<Mon>,
    pub bag: &'a mut Vec<(String, u32)>,
}

impl Battle {
    fn base(enemies: Vec<Mon>, party: &[Mon], seed: u64, wild: bool) -> Self {
        let active = party.iter().position(|m| !m.fainted()).unwrap_or(0);
        let rng = Rng::stream(seed, StreamId(0x4241_5454));
        let mut b = Self {
            shown_hp: [party.get(active).map_or(0, |m| m.hp), 0],
            enemies,
            enemy_index: 0,
            active,
            fight: Fight::new(rng, wild),
            foe: None,
            queue: VecDeque::new(),
            text: None,
            held_rows: Vec::new(),
            mode: Mode::Playing,
            menu: MenuCursor::grid(4, 2),
            moves: MenuCursor::list(1).wrapping(),
            party_menu: MenuCursor::list(party.len().max(1)),
            bag_menu: MenuCursor::list(1),
            yes_no: MenuCursor::list(2),
            learner: None,
            shown_active: Some(active),
            shown_enemy: None,
            trainer_shown: false,
            blink: (0, 0),
            fainted_shown: [false; 2],
            run_attempts: 0,
            outcome: None,
            participants: BTreeSet::from([active]),
            money_won: 0,
            levelled: BTreeSet::new(),
            seen: Vec::new(),
            sounds: Vec::new(),
            shift: true,
            animate: true,
            lose_ok: false,
        };
        if let Some(m) = party.get(active) {
            b.fight.send_out(PLAYER, m);
        }
        if let Some(e) = b.enemies.first() {
            b.fight.send_out(ENEMY, e);
            b.seen.push(e.species.clone());
        }
        b
    }

    /// A battle against a wild `enemy`, with the first creature that can fight in front.
    pub fn wild(data: &GameData, enemy: Mon, party: &[Mon], seed: u64) -> Self {
        let mut b = Self::base(vec![enemy], party, seed, true);
        b.shown_hp[1] = b.enemies[0].hp;
        b.shown_enemy = Some(0);
        let enemy_name = b.enemies[0].nick.clone();
        b.sound(SoundCue::Cry(b.enemies[0].species.clone()));
        b.say(
            data.text("_WildMonAppearedText")
                .fill(|k| (k == "wEnemyMonNick").then(|| enemy_name.clone())),
        );
        if let Some(m) = party.get(b.active) {
            b.say(Dialogue::line(format!("Go! {}!", m.nick)));
        }
        b
    }

    /// A battle against party `party_no` (from 1) of trainer class `class` (`YOUNGSTER` or
    /// `OPP_YOUNGSTER`), as a map object's `OPP_<CLASS>, <n>` names it. The trainer's
    /// picture shows, then each creature is sent out in turn. `rival` is the rival's name,
    /// which the rival classes go by.
    pub fn trainer(
        data: &GameData,
        class: &str,
        party_no: usize,
        party: &[Mon],
        rival: &str,
        seed: u64,
    ) -> Result<Self, String> {
        let class = data
            .trainer_class(class)
            .cloned()
            .ok_or_else(|| format!("no trainer class {class} in the pack"))?;
        let enemies = trainer::party(data, &class, party_no)
            .filter(|p| !p.is_empty())
            .ok_or_else(|| format!("trainer {} has no party {party_no}", class.id))?;
        let name = trainer::trainer_name(&class, rival);
        let mut b = Self::base(enemies, party, seed, false);
        b.seen.clear();
        b.foe = Some(Foe {
            ai_left: class.ai_uses,
            class,
            name: name.clone(),
            end_text: None,
            win_text: None,
        });
        b.trainer_shown = true;
        b.say(
            data.text("_TrainerWantsToFightText")
                .fill(|k| (k == "wTrainerName").then(|| name.clone())),
        );
        b.queue.push_back(Step::Trainer(false));
        b.enemy_out(data, 0);
        if let Some(m) = party.get(b.active) {
            b.say(Dialogue::line(format!("Go! {}!", m.nick)));
        }
        Ok(b)
    }

    /// What the trainer says when beaten (the map's end-of-battle text).
    pub fn with_end_text(mut self, d: Option<Dialogue>) -> Self {
        if let Some(f) = &mut self.foe {
            f.end_text = d;
        }
        self
    }

    /// What the trainer says if the player loses.
    pub fn with_win_text(mut self, d: Option<Dialogue>) -> Self {
        if let Some(f) = &mut self.foe {
            f.win_text = d;
        }
        self
    }

    /// Whether this is a trainer battle.
    pub fn is_trainer(&self) -> bool {
        self.foe.is_some()
    }

    /// How it ended, once it has.
    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// Money the player won (prize and Pay Day), once the battle is won.
    pub fn money_won(&self) -> u32 {
        self.money_won
    }

    /// The opponent's creature in front.
    pub fn enemy(&self) -> &Mon {
        &self.enemies[self.enemy_index]
    }

    fn say(&mut self, d: Dialogue) {
        self.queue.push_back(Step::text(d));
    }

    fn trainer_name(&self) -> String {
        self.foe
            .as_ref()
            .map_or_else(String::new, |f| f.name.clone())
    }

    /// Queues the opponent sending out creature `i`.
    fn enemy_out(&mut self, data: &GameData, i: usize) {
        self.enemy_index = i;
        self.fight.send_out(ENEMY, &self.enemies[i]);
        self.participants = BTreeSet::from([self.active]);
        if let Some(f) = &mut self.foe {
            f.ai_left = f.class.ai_uses;
        }
        let sp = self.enemies[i].species.clone();
        if !self.seen.contains(&sp) {
            self.seen.push(sp);
        }
        self.queue.push_back(Step::EnemySendOut(i));
        let (trainer, nick) = (self.trainer_name(), self.enemies[i].nick.clone());
        self.say(data.text("_TrainerSentOutText").fill(|k| match k {
            "wTrainerName" => Some(trainer.clone()),
            "wEnemyMonNick" => Some(nick.clone()),
            _ => None,
        }));
    }

    /// Queues a sound among the steps.
    fn sound(&mut self, cue: SoundCue) {
        self.queue.push_back(Step::Sound(cue));
    }

    fn flush(&mut self) {
        while let Some(s) = self.fight.out.pop_front() {
            self.queue.push_back(Step::Fight(s));
        }
    }

    /// One tick.
    pub fn tick(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>) {
        if self.outcome.is_some() {
            return;
        }
        if self.blink.1 > 0 {
            self.blink.1 -= 1;
            return;
        }
        match self.mode {
            Mode::Playing => self.play(data, pad, side),
            Mode::Menu => self.choose(data, pad, side),
            Mode::Moves => self.choose_move(data, pad, side),
            Mode::Mimic(slot) => self.choose_mimic(data, pad, side, slot),
            Mode::Party(why) => self.choose_mon(data, pad, side, why),
            Mode::Bag => self.choose_item(data, pad, side),
            Mode::Ask(ask) => self.answer(data, pad, side, ask),
            Mode::Learn => {
                if let Some(l) = &mut self.learner {
                    l.tick(data, pad, side.party);
                    if l.done() {
                        let mon = l.mon;
                        self.learner = None;
                        if mon == self.active {
                            self.resync_moves(side);
                        }
                        self.mode = Mode::Playing;
                    }
                } else {
                    self.mode = Mode::Playing;
                }
            }
            Mode::Done => {}
        }
    }

    /// After the party creature in front learns a move, its battle moves follow.
    fn resync_moves(&mut self, side: &PlayerSide<'_>) {
        if self.fight.vol[PLAYER].transformed.is_some() {
            return;
        }
        if let Some(m) = side.party.get(self.active) {
            self.fight.vol[PLAYER].moves = fight::Volatile::for_mon(m).moves;
        }
    }

    fn play(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>) {
        if let Some(tb) = &mut self.text {
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                self.held_rows = tb.rows().to_vec();
                self.text = None;
            }
            return;
        }
        let Some(step) = self.queue.pop_front() else {
            self.mode = Mode::Menu;
            self.held_rows.clear();
            return;
        };
        match step {
            Step::Fight(fight::Step::Text(d)) => {
                self.text = Some(TextBox::new(fill_player(d, side.name), text_box_params()))
            }
            Step::Fight(fight::Step::Hp { side: s, to }) => {
                if self.shown_hp[s] != to {
                    // One HP a tick, as the bar drains or fills.
                    self.shown_hp[s] = if self.shown_hp[s] > to {
                        self.shown_hp[s] - 1
                    } else {
                        self.shown_hp[s] + 1
                    };
                    self.queue
                        .push_front(Step::Fight(fight::Step::Hp { side: s, to }));
                }
            }
            Step::Fight(fight::Step::Hit { side: s }) => {
                self.sounds.push(SoundCue::Sfx(sfx::DAMAGE));
                self.blink = (s, if self.animate { 18 } else { 0 })
            }
            Step::Fight(fight::Step::Faint { side: s }) => {
                self.sounds.push(SoundCue::Sfx(if s == ENEMY {
                    sfx::FAINT_FALL
                } else {
                    sfx::FAINT_THUD
                }));
                self.fainted_shown[s] = true
            }
            Step::Sound(cue) => self.sounds.push(cue),
            Step::SendOut(i) => {
                if let Some(m) = side.party.get(i) {
                    self.sounds.push(SoundCue::Cry(m.species.clone()));
                }
                self.shown_active = Some(i);
                self.fainted_shown[0] = false;
                self.shown_hp[0] = side.party.get(i).map_or(0, |m| m.hp);
            }
            Step::EnemySendOut(i) => {
                if let Some(m) = self.enemies.get(i) {
                    self.sounds.push(SoundCue::Cry(m.species.clone()));
                }
                self.shown_enemy = Some(i);
                self.trainer_shown = false;
                self.fainted_shown[1] = false;
                self.shown_hp[1] = self.enemies.get(i).map_or(0, |m| m.hp);
            }
            Step::Trainer(shown) => self.trainer_shown = shown,
            Step::End(outcome) => {
                self.mode = Mode::Done;
                self.outcome = Some(outcome);
            }
            Step::ForceSwitch => {
                self.party_menu = MenuCursor::list(side.party.len().max(1));
                self.mode = Mode::Party(PartyWhy::Forced);
            }
            Step::AskNextMon => {
                self.text = Some(TextBox::new(
                    data.text("_UseNextMonText").with_end(End::Hold),
                    text_box_params(),
                ));
                self.yes_no.select(0);
                self.mode = Mode::Ask(Ask::NextMon);
            }
            Step::AskSwitch(next) => {
                let (trainer, nick, player) = (
                    self.trainer_name(),
                    self.enemies[next].nick.clone(),
                    side.name.to_string(),
                );
                let d = data
                    .text("_TrainerAboutToUseText")
                    .fill(|k| match k {
                        "wTrainerName" => Some(trainer.clone()),
                        "wEnemyMonNick" => Some(nick.clone()),
                        "PLAYER" => Some(player.clone()),
                        _ => None,
                    })
                    .with_end(End::Hold);
                self.text = Some(TextBox::new(d, text_box_params()));
                self.yes_no.select(0);
                self.mode = Mode::Ask(Ask::Switch);
            }
            Step::Learn { mon, move_id } => {
                self.learner = Some(Learner::new(data, side.party, mon, &move_id));
                self.mode = Mode::Learn;
            }
        }
    }

    fn answer(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>, ask: Ask) {
        if let Some(tb) = &mut self.text {
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                self.held_rows = tb.rows().to_vec();
                self.text = None;
            }
            return;
        }
        if let Some((_, dy)) = pad.dir_pressed() {
            self.yes_no.step(0, dy);
        }
        if !(pad.a_pressed || pad.b_pressed) {
            return;
        }
        let yes = pad.a_pressed && self.yes_no.index() == 0;
        self.held_rows.clear();
        match (ask, yes) {
            (Ask::NextMon, true) => {
                self.party_menu = MenuCursor::list(side.party.len().max(1));
                self.mode = Mode::Party(PartyWhy::Forced);
            }
            (Ask::NextMon, false) => {
                self.mode = Mode::Playing;
                if self.try_run(data, side) {
                    self.queue.push_front(Step::End(Outcome::Ran));
                    self.queue.push_front(Step::text(data.text("_GotAwayText")));
                } else {
                    self.queue.push_front(Step::ForceSwitch);
                    self.queue
                        .push_front(Step::text(data.text("_CantEscapeText")));
                }
            }
            (Ask::Switch, true) => {
                self.party_menu = MenuCursor::list(side.party.len().max(1));
                self.mode = Mode::Party(PartyWhy::Free);
            }
            (Ask::Switch, false) => self.mode = Mode::Playing,
        }
    }

    fn choose(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>) {
        // Locked into a move: no menu at all.
        if self.fight.vol[PLAYER].locked_in() {
            self.turn(data, side, Action::Move(Choice::Continue));
            return;
        }
        if let Some((dx, dy)) = pad.dir_pressed() {
            self.menu.step(dx, dy);
        }
        if !pad.a_pressed {
            return;
        }
        match self.menu.index() {
            0 => {
                let me = &side.party[self.active];
                let v = &self.fight.vol[PLAYER];
                // Asleep, frozen, trapped, storing energy or wrapping: the turn just goes.
                if me.has_status(status::SLEEP)
                    || me.has_status(status::FREEZE)
                    || v.bide.is_some()
                    || v.trapping
                    || self.fight.vol[ENEMY].trapping
                {
                    self.turn(data, side, Action::Move(Choice::Continue));
                } else if self.fight.must_struggle(PLAYER) {
                    let nick = me.nick.clone();
                    self.say(
                        data.text("_NoMovesLeftText")
                            .fill(|k| (k == "wBattleMonNick").then(|| nick.clone())),
                    );
                    self.turn(data, side, Action::Move(Choice::Struggle));
                } else {
                    self.moves.set_items(v.moves.len().max(1));
                    self.mode = Mode::Moves;
                }
            }
            1 => {
                self.party_menu = MenuCursor::list(side.party.len().max(1));
                self.party_menu.select(self.active);
                self.mode = Mode::Party(PartyWhy::Turn);
            }
            2 => {
                self.bag_menu = MenuCursor::list(side.bag.len() + 1).windowed(3);
                self.mode = Mode::Bag;
            }
            _ => {
                if self.foe.is_some() {
                    self.say(data.text("_NoRunningText"));
                    self.mode = Mode::Playing;
                } else {
                    self.turn(data, side, Action::Run);
                }
            }
        }
    }

    fn choose_move(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>) {
        if let Some((_, dy)) = pad.dir_pressed() {
            self.moves.step(0, dy);
        }
        if pad.b_pressed {
            self.mode = Mode::Menu;
            return;
        }
        if !pad.a_pressed {
            return;
        }
        let i = self.moves.index();
        let v = &self.fight.vol[PLAYER];
        let Some(m) = v.moves.get(i) else {
            return;
        };
        if v.disabled.map(|d| d.0) == Some(i) {
            self.say(data.text("_MoveDisabledText"));
            self.mode = Mode::Playing;
        } else if m.pp == 0 {
            self.say(data.text("_MoveNoPPText"));
            self.mode = Mode::Playing;
        } else if m.id == "MIMIC" && !self.fight.vol[ENEMY].moves.is_empty() {
            // The original asks which move to copy as Mimic hits; this asks before the turn.
            self.moves = MenuCursor::list(self.fight.vol[ENEMY].moves.len()).wrapping();
            self.mode = Mode::Mimic(i);
        } else {
            self.turn(data, side, Action::Move(Choice::Slot(i)));
        }
    }

    fn choose_mimic(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>, slot: usize) {
        if let Some((_, dy)) = pad.dir_pressed() {
            self.moves.step(0, dy);
        }
        if pad.b_pressed {
            self.moves = MenuCursor::list(self.fight.vol[PLAYER].moves.len().max(1)).wrapping();
            self.moves.select(slot);
            self.mode = Mode::Moves;
        } else if pad.a_pressed {
            self.fight.mimic_pick = Some(self.moves.index());
            self.moves = MenuCursor::list(self.fight.vol[PLAYER].moves.len().max(1)).wrapping();
            self.moves.select(slot);
            self.turn(data, side, Action::Move(Choice::Slot(slot)));
        }
    }

    fn choose_mon(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>, why: PartyWhy) {
        if let Some((_, dy)) = pad.dir_pressed() {
            self.party_menu.step(0, dy);
        }
        if pad.b_pressed && why != PartyWhy::Forced {
            self.mode = if why == PartyWhy::Free {
                Mode::Playing
            } else {
                Mode::Menu
            };
            return;
        }
        if !pad.a_pressed {
            return;
        }
        let i = self.party_menu.index();
        let Some(mon) = side.party.get(i) else {
            return;
        };
        let nick = mon.nick.clone();
        if mon.fainted() {
            self.mode = Mode::Playing;
            self.queue.push_front(match why {
                PartyWhy::Forced => Step::ForceSwitch,
                PartyWhy::Free => Step::AskSwitch(self.enemy_index),
                PartyWhy::Turn => Step::text(Dialogue::line("It can't fight now!")),
            });
            if why != PartyWhy::Turn {
                self.queue
                    .push_front(Step::text(Dialogue::line("There's no will to fight!")));
            }
        } else if i == self.active && why != PartyWhy::Forced {
            self.mode = Mode::Playing;
            self.say(Dialogue::line(format!("{nick} is already out!")));
        } else if why == PartyWhy::Turn {
            self.turn(data, side, Action::Switch(i));
        } else {
            // A switch that costs no turn: after fainting, or before the trainer's next.
            if why == PartyWhy::Free {
                let old = side.party[self.active].nick.clone();
                self.queue
                    .push_front(Step::text(Dialogue::line(format!("Go! {nick}!"))));
                self.queue.push_front(Step::SendOut(i));
                self.queue
                    .push_front(Step::text(Dialogue::line(format!("{old}, come back!"))));
            } else {
                self.queue
                    .push_front(Step::text(Dialogue::line(format!("Go! {nick}!"))));
                self.queue.push_front(Step::SendOut(i));
            }
            self.send_out(side, i);
            if why == PartyWhy::Free {
                self.participants = BTreeSet::from([i]);
            }
            self.mode = Mode::Playing;
        }
    }

    /// Puts party creature `i` in front.
    fn send_out(&mut self, side: &PlayerSide<'_>, i: usize) {
        self.active = i;
        self.fight.send_out(PLAYER, &side.party[i]);
        self.participants.insert(i);
    }

    fn choose_item(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>) {
        if let Some((_, dy)) = pad.dir_pressed() {
            self.bag_menu.step(0, dy);
        }
        if pad.b_pressed {
            self.mode = Mode::Menu;
            return;
        }
        if !pad.a_pressed {
            return;
        }
        let i = self.bag_menu.index();
        let Some((item, _)) = side.bag.get(i).cloned() else {
            // CANCEL.
            self.mode = Mode::Menu;
            return;
        };
        let usable = match battle_item(&item) {
            Some(BattleItem::Heal(_)) | Some(BattleItem::FullRestore) => {
                let m = &side.party[self.active];
                m.hp < m.max_hp(data) || (item == "FULL_RESTORE" && m.status.is_some())
            }
            Some(BattleItem::Cure(s)) => side.party[self.active]
                .status
                .as_deref()
                .is_some_and(|have| s.is_none_or(|want| want == have)),
            Some(_) => true,
            None => false,
        };
        if usable {
            self.turn(data, side, Action::Item(item));
        } else {
            let label = if battle_item(&item).is_some() {
                "It won't have any effect."
            } else {
                "That can't be used now."
            };
            self.say(Dialogue::line(label));
            self.mode = Mode::Playing;
        }
    }

    /// Works out a whole turn: the actions in order, the damage after each move, then
    /// fainting and the end of the battle.
    fn turn(&mut self, data: &GameData, side: &mut PlayerSide<'_>, action: Action) {
        self.mode = Mode::Playing;
        for v in &mut self.fight.vol {
            v.cannot_move = false;
        }
        if !(self.fight.vol[PLAYER].recharge || self.fight.vol[PLAYER].rage) {
            for v in &mut self.fight.vol {
                v.flinched = false;
            }
        }
        let enemy = self.enemy_choice(data, side);
        if let Action::Move(c) = &action {
            if let Some(id) = choice_id(&self.fight.vol[PLAYER], *c) {
                self.fight.vol[PLAYER].selected = Some(id);
            }
        }
        if let Some(id) = choice_id(&self.fight.vol[ENEMY], enemy) {
            self.fight.vol[ENEMY].selected = Some(id);
        }
        match action {
            Action::Run => {
                if self.try_run(data, side) {
                    self.say(data.text("_GotAwayText"));
                    self.queue.push_back(Step::End(Outcome::Ran));
                    return;
                }
                self.say(data.text("_CantEscapeText"));
                self.act(data, side, ENEMY, enemy);
            }
            Action::Switch(i) => {
                let old = side.party[self.active].nick.clone();
                self.say(Dialogue::line(format!("{old}, come back!")));
                self.queue.push_back(Step::SendOut(i));
                self.say(Dialogue::line(format!("Go! {}!", side.party[i].nick)));
                self.send_out(side, i);
                self.act(data, side, ENEMY, enemy);
            }
            Action::Item(item) => {
                if self.use_item(data, side, &item) {
                    return;
                }
                self.act(data, side, ENEMY, enemy);
            }
            Action::Move(choice) => {
                if self.player_first(data, side, choice, enemy) {
                    if self.act(data, side, PLAYER, choice) {
                        self.act(data, side, ENEMY, enemy);
                    }
                } else if self.act(data, side, ENEMY, enemy) {
                    self.act(data, side, PLAYER, choice);
                }
            }
        }
        self.fight.end_turn();
        self.after_turn(data, side);
    }

    /// One side acts (a move, or a trainer's item or switch), then takes its poison, burn
    /// or Leech Seed damage. Returns whether the turn goes on.
    fn act(
        &mut self,
        data: &GameData,
        side: &mut PlayerSide<'_>,
        who: usize,
        choice: Choice,
    ) -> bool {
        if self.fight.escaped {
            return false;
        }
        let acted = who == ENEMY && self.enemy_ai(data, side);
        if !acted {
            let mut pair = [
                &mut side.party[self.active],
                &mut self.enemies[self.enemy_index],
            ];
            self.fight.use_move(data, &mut pair, who, choice);
        }
        self.flush();
        if self.fight.escaped {
            self.queue.push_back(Step::End(Outcome::Ran));
            return false;
        }
        let other = 1 - who;
        let fainted = |b: &Self, s: &PlayerSide<'_>, w: usize| {
            if w == PLAYER {
                s.party[b.active].fainted()
            } else {
                b.enemies[b.enemy_index].fainted()
            }
        };
        if fainted(self, side, other) || fainted(self, side, who) {
            return false;
        }
        let mut pair = [
            &mut side.party[self.active],
            &mut self.enemies[self.enemy_index],
        ];
        self.fight.residual(data, &mut pair, who);
        self.flush();
        !fainted(self, side, who) && !fainted(self, side, other)
    }

    /// The opponent's move this turn.
    fn enemy_choice(&mut self, data: &GameData, side: &mut PlayerSide<'_>) -> Choice {
        let v = &self.fight.vol[ENEMY];
        let e = &self.enemies[self.enemy_index];
        if v.locked_in()
            || v.bide.is_some()
            || v.trapping
            || self.fight.vol[PLAYER].trapping
            || e.has_status(status::SLEEP)
            || e.has_status(status::FREEZE)
        {
            return Choice::Continue;
        }
        let pick = match &self.foe {
            Some(f) => {
                let mods = f.class.move_choices.clone();
                let target = side.party[self.active].clone();
                let types = {
                    let mut t = target.clone();
                    let mut e = self.enemies[self.enemy_index].clone();
                    self.fight.types(data, &[&mut t, &mut e], PLAYER)
                };
                trainer::choose_move(
                    data,
                    &mods,
                    &self.fight.vol[ENEMY],
                    &target,
                    &types,
                    &mut self.fight.rng,
                )
            }
            None => trainer::wild_move(&self.fight.vol[ENEMY], &mut self.fight.rng),
        };
        pick.map_or(Choice::Struggle, Choice::Slot)
    }

    /// A trainer's AI routine, which may use an item or switch instead of a move.
    fn enemy_ai(&mut self, data: &GameData, side: &mut PlayerSide<'_>) -> bool {
        let Some(f) = &self.foe else {
            return false;
        };
        if f.ai_left == 0 {
            return false;
        }
        let e = &self.enemies[self.enemy_index];
        let alive = self.enemies.iter().filter(|m| !m.fainted()).count();
        let roll = self.fight.rng.range_u32(0..256);
        let Some(action) = trainer::ai_action(
            &f.class.ai,
            roll,
            e.hp,
            e.max_hp(data),
            e.status.is_some(),
            alive,
        ) else {
            return false;
        };
        if let Some(f) = &mut self.foe {
            f.ai_left -= 1;
        }
        let trainer = self.trainer_name();
        let used = |b: &mut Self, item: &str| {
            let (t, nick, name) = (
                trainer.clone(),
                b.enemies[b.enemy_index].nick.clone(),
                data.item_name(item),
            );
            b.say(data.text("_AIBattleUseItemText").fill(|k| match k {
                "wTrainerName" => Some(t.clone()),
                "wEnemyMonNick" => Some(nick.clone()),
                "STRING" => Some(name.clone()),
                _ => None,
            }));
        };
        let i = self.enemy_index;
        match action {
            AiAction::Heal(amount, item) => {
                let max = self.enemies[i].max_hp(data);
                self.enemies[i].hp = (self.enemies[i].hp + amount).min(max);
                used(self, item);
                self.hp_to(ENEMY, self.enemies[i].hp);
            }
            AiAction::FullRestore => {
                let max = self.enemies[i].max_hp(data);
                self.enemies[i].hp = max;
                self.enemies[i].cure();
                self.fight.vol[ENEMY].toxic = None;
                used(self, "FULL_RESTORE");
                self.hp_to(ENEMY, max);
            }
            AiAction::FullHeal => {
                self.enemies[i].cure();
                self.fight.vol[ENEMY].toxic = None;
                used(self, "FULL_HEAL");
            }
            AiAction::XItem(stat, item) => {
                used(self, item);
                let mut pair = [&mut side.party[self.active], &mut self.enemies[i]];
                self.fight.raise(data, &mut pair, ENEMY, stat);
                self.flush();
            }
            AiAction::GuardSpec => {
                self.fight.vol[ENEMY].mist = true;
                used(self, "GUARD_SPEC");
            }
            AiAction::Switch => {
                let nick = self.enemies[i].nick.clone();
                self.say(data.text("_AIBattleWithdrawText").fill(|k| match k {
                    "wTrainerName" => Some(trainer.clone()),
                    "wEnemyMonNick" => Some(nick.clone()),
                    _ => None,
                }));
                let next = (0..self.enemies.len()).find(|&k| k != i && !self.enemies[k].fainted());
                if let Some(next) = next {
                    self.enemy_out(data, next);
                }
            }
        }
        true
    }

    fn hp_to(&mut self, side: usize, to: u32) {
        self.queue
            .push_back(Step::Fight(fight::Step::Hp { side, to }));
    }

    /// Quick Attack goes first and Counter last; otherwise the faster, or a coin toss.
    fn player_first(
        &mut self,
        data: &GameData,
        side: &mut PlayerSide<'_>,
        p: Choice,
        e: Choice,
    ) -> bool {
        let id = |v: &fight::Volatile, c: Choice| choice_id(v, c).unwrap_or_default();
        let (pm, em) = (
            id(&self.fight.vol[PLAYER], p),
            id(&self.fight.vol[ENEMY], e),
        );
        if pm == "QUICK_ATTACK" && em != "QUICK_ATTACK" {
            return true;
        }
        if em == "QUICK_ATTACK" && pm != "QUICK_ATTACK" {
            return false;
        }
        if pm == "COUNTER" && em != "COUNTER" {
            return false;
        }
        if em == "COUNTER" && pm != "COUNTER" {
            return true;
        }
        let pair = [
            &mut side.party[self.active],
            &mut self.enemies[self.enemy_index],
        ];
        let ps = self.fight.speed(data, &pair, PLAYER);
        let es = self.fight.speed(data, &pair, ENEMY);
        if ps != es {
            ps > es
        } else {
            self.fight.rng.range_u32(0..256) < crate::moves::percent(50) + 1
        }
    }

    /// The player's item. Returns whether it ended the battle (a catch).
    fn use_item(&mut self, data: &GameData, side: &mut PlayerSide<'_>, item: &str) -> bool {
        take_item(side.bag, item);
        self.say(
            Dialogue::line(format!("{} used", side.name))
                .then(Break::Next, format!("{}!", data.item_name(item))),
        );
        let Some(kind) = battle_item(item) else {
            return false;
        };
        let a = self.active;
        match kind {
            BattleItem::Ball => {
                if self.foe.is_some() {
                    self.say(data.text("_ThrowBallAtTrainerMonText1"));
                    self.say(data.text("_ThrowBallAtTrainerMonText2"));
                    return false;
                }
                self.sound(SoundCue::Sfx(sfx::BALL_TOSS));
                let (caught, shakes) = self.throw_ball(data, item);
                if caught {
                    self.sound(SoundCue::Jingle(sfx::CAUGHT_MON));
                    let mon = self.enemies[self.enemy_index].clone();
                    let name = mon.nick.clone();
                    self.say(
                        data.text("_ItemUseBallText05")
                            .fill(|k| (k == "wEnemyMonNick").then(|| name.clone())),
                    );
                    self.queue
                        .push_back(Step::End(Outcome::Caught(Box::new(mon))));
                    return true;
                }
                let label = match shakes {
                    0 => "_ItemUseBallText01",
                    1 => "_ItemUseBallText02",
                    2 => "_ItemUseBallText03",
                    _ => "_ItemUseBallText04",
                };
                self.sound(SoundCue::Sfx(sfx::BALL_POOF));
                self.say(data.text(label));
            }
            BattleItem::Heal(amount) => {
                let max = side.party[a].max_hp(data);
                side.party[a].hp = (side.party[a].hp + amount).min(max);
                self.hp_to(PLAYER, side.party[a].hp);
                self.restored(side);
            }
            BattleItem::FullRestore => {
                let max = side.party[a].max_hp(data);
                side.party[a].hp = max;
                side.party[a].cure();
                self.fight.vol[PLAYER].toxic = None;
                self.hp_to(PLAYER, max);
                self.restored(side);
            }
            BattleItem::Cure(_) => {
                side.party[a].cure();
                self.fight.vol[PLAYER].toxic = None;
                self.say(
                    Dialogue::line(format!("{} was", side.party[a].nick))
                        .then(Break::Next, "cured!"),
                );
            }
            BattleItem::X(stat) => {
                let mut pair = [&mut side.party[a], &mut self.enemies[self.enemy_index]];
                self.fight.raise(data, &mut pair, PLAYER, stat);
                self.flush();
            }
            BattleItem::GuardSpec => self.fight.vol[PLAYER].mist = true,
            BattleItem::DireHit => self.fight.vol[PLAYER].focus = true,
            BattleItem::XAccuracy => self.fight.vol[PLAYER].x_accuracy = true,
        }
        false
    }

    fn restored(&mut self, side: &PlayerSide<'_>) {
        self.say(
            Dialogue::line(format!("{}'s HP", side.party[self.active].nick))
                .then(Break::Next, "was restored."),
        );
    }

    /// Faints, experience, the next creatures, and the end of the battle.
    fn after_turn(&mut self, data: &GameData, side: &mut PlayerSide<'_>) {
        if self.outcome.is_some() || self.queue.iter().any(|s| matches!(s, Step::End(_))) {
            return;
        }
        let enemy_down = self.enemies[self.enemy_index].fainted();
        let player_down = side.party[self.active].fainted();
        if enemy_down {
            self.enemy_fainted(data, side);
        }
        let any_left = side.party.iter().any(|m| !m.fainted());
        if player_down {
            self.queue
                .push_back(Step::Fight(fight::Step::Faint { side: PLAYER }));
            let nick = side.party[self.active].nick.clone();
            self.say(
                data.text("_PlayerMonFaintedText")
                    .fill(|k| (k == "wBattleMonNick").then(|| nick.clone())),
            );
            self.participants.remove(&self.active);
            if !any_left {
                if let Some(d) = self.foe.as_ref().and_then(|f| f.win_text.clone()) {
                    self.queue.push_back(Step::Trainer(true));
                    self.say(d);
                }
                if !self.lose_ok {
                    self.say(data.text("_PlayerBlackedOutText2"));
                }
                self.queue.push_back(Step::End(Outcome::Lost));
                return;
            }
        }
        if enemy_down {
            match self.next_enemy() {
                Some(next) => {
                    if player_down {
                        self.queue.push_back(Step::ForceSwitch);
                    } else if self.shift {
                        self.queue.push_back(Step::AskSwitch(next));
                    }
                    self.enemy_out(data, next);
                }
                None => self.victory(data, side),
            }
        } else if player_down {
            self.queue.push_back(if self.foe.is_some() {
                Step::ForceSwitch
            } else {
                Step::AskNextMon
            });
        }
    }

    fn next_enemy(&self) -> Option<usize> {
        self.foe.as_ref()?;
        (0..self.enemies.len()).find(|&i| !self.enemies[i].fainted())
    }

    /// The opponent's creature fainted: experience and effort for the creatures that fought
    /// it and are still standing, split between them.
    fn enemy_fainted(&mut self, data: &GameData, side: &mut PlayerSide<'_>) {
        self.queue
            .push_back(Step::Fight(fight::Step::Faint { side: ENEMY }));
        let foe_mon = self.enemies[self.enemy_index].clone();
        self.say(
            data.text("_EnemyMonFaintedText")
                .fill(|k| (k == "wEnemyMonNick").then(|| foe_mon.nick.clone())),
        );
        let Some(foe) = data.species(&foe_mon.species).cloned() else {
            return;
        };
        let sharers: Vec<usize> = self
            .participants
            .iter()
            .copied()
            .filter(|&i| side.party.get(i).is_some_and(|m| !m.fainted()))
            .collect();
        let n = sharers.len() as u32;
        let trainer = self.foe.is_some();
        for i in sharers {
            let mon = &mut side.party[i];
            let traded = !mon.ot.is_empty() && mon.ot != side.name;
            let exp = exp_share(&foe, foe_mon.level, n, trainer, traded);
            mon.gain_stat_exp(&stat_exp_share(&foe, n));
            let nick = mon.nick.clone();
            let mut d = Dialogue::line(format!("{nick} gained"));
            if traded {
                d = d.then(Break::Next, "a boosted");
                d = d.then(Break::Scroll, format!("{exp} EXP. Points!"));
            } else {
                d = d.then(Break::Next, format!("{exp} EXP. Points!"));
            }
            self.say(d);
            for gain in mon.gain_exp(data, exp) {
                match gain {
                    Gain::Level(lv) => {
                        self.queue
                            .push_back(Step::Sound(SoundCue::Jingle(sfx::LEVEL_UP)));
                        self.levelled.insert(i);
                        let nick = nick.clone();
                        self.say(data.text("_GrewLevelText").fill(|k| match k {
                            "STRING" => Some(nick.clone()),
                            "NUM" => Some(lv.to_string()),
                            _ => None,
                        }));
                    }
                    Gain::Learned(m) => {
                        let (nick, name) = (nick.clone(), data.move_name(&m));
                        self.say(data.text("_LearnedMove1Text").fill(|k| match k {
                            "wLearnMoveMonName" => Some(nick.clone()),
                            "STRING" => Some(name.clone()),
                            _ => None,
                        }));
                    }
                    Gain::CouldNotLearn(m) => {
                        self.queue.push_back(Step::Learn { mon: i, move_id: m })
                    }
                }
            }
            if i == self.active {
                let hp = side.party[i].hp;
                self.hp_to(PLAYER, hp);
                self.resync_moves(side);
            }
        }
    }

    /// What kind of battle this is, for its music.
    pub fn kind(&self) -> BattleKind {
        match self.foe.as_ref().map(|f| f.class.id.as_str()) {
            None => BattleKind::Wild,
            Some(
                "BROCK" | "MISTY" | "LT_SURGE" | "ERIKA" | "KOGA" | "SABRINA" | "BLAINE"
                | "GIOVANNI",
            ) => BattleKind::GymLeader,
            Some("LANCE" | "RIVAL3") => BattleKind::Final,
            Some(_) => BattleKind::Trainer,
        }
    }

    fn victory(&mut self, data: &GameData, side: &PlayerSide<'_>) {
        self.sound(SoundCue::Music(victory_music(self.kind())));
        let player = side.name.to_string();
        if let Some(f) = &self.foe {
            let (trainer, end) = (f.name.clone(), f.end_text.clone());
            let last = self.enemies.last().map_or(1, |m| m.level);
            let prize = trainer::prize(&f.class, last);
            self.queue.push_back(Step::Trainer(true));
            self.say(data.text("_TrainerDefeatedText").fill(|k| match k {
                "wTrainerName" => Some(trainer.clone()),
                "PLAYER" => Some(player.clone()),
                _ => None,
            }));
            if let Some(d) = end {
                self.say(d);
            }
            self.say(
                data.text("_MoneyForWinningText")
                    .fill(|k| (k == "NUM").then(|| prize.to_string())),
            );
            self.money_won += prize;
        }
        let pay = self.fight.pay_day;
        if pay > 0 {
            self.say(
                data.text("_PickUpPayDayMoneyText")
                    .fill(|k| (k == "NUM").then(|| pay.to_string())),
            );
            self.money_won += pay;
        }
        self.queue.push_back(Step::End(Outcome::Won));
    }

    fn try_run(&mut self, data: &GameData, side: &mut PlayerSide<'_>) -> bool {
        self.run_attempts += 1;
        let pair = [
            &mut side.party[self.active],
            &mut self.enemies[self.enemy_index],
        ];
        let ps = self.fight.speed(data, &pair, PLAYER);
        let es = self.fight.speed(data, &pair, ENEMY);
        if ps >= es {
            return true;
        }
        let div = (es / 4) % 256;
        if div == 0 {
            return true;
        }
        let f = ps * 32 / div + 30 * (self.run_attempts - 1);
        f > 255 || self.fight.rng.range_u32(0..256) < f
    }

    /// The first generation's capture check; returns whether it was caught, and how many
    /// times the ball shook when not.
    fn throw_ball(&mut self, data: &GameData, ball: &str) -> (bool, u32) {
        if ball == "MASTER_BALL" {
            return (true, 3);
        }
        let enemy = self.enemies[self.enemy_index].clone();
        let rng = &mut self.fight.rng;
        let range = match ball {
            "POKE_BALL" => 256,
            "GREAT_BALL" => 201,
            _ => 151,
        };
        let r1 = rng.range_u32(0..range);
        let status_bonus = match enemy.status.as_deref() {
            Some(status::SLEEP) | Some(status::FREEZE) => 25,
            Some(_) => 12,
            None => 0,
        };
        if r1 < status_bonus {
            return (true, 3);
        }
        let Some(species) = data.species(&enemy.species) else {
            return (false, 0);
        };
        let max = enemy.stats(species)[0];
        let ball_factor = if ball == "GREAT_BALL" { 8 } else { 12 };
        let f = ((max * 255 / ball_factor) / (enemy.hp / 4).max(1)).min(255);
        let caught = r1 - status_bonus <= species.catch_rate && rng.range_u32(0..256) <= f;
        if caught {
            return (true, 3);
        }
        // How close it was, for the message: the original's shake count.
        let ball2 = match ball {
            "POKE_BALL" => 255,
            "GREAT_BALL" => 200,
            _ => 150,
        };
        let x = species.catch_rate * 100 / ball2;
        let z = x * f / 255
            + match status_bonus {
                25 => 10,
                12 => 5,
                _ => 0,
            };
        let shakes = match z {
            0..10 => 0,
            10..30 => 1,
            30..70 => 2,
            _ => 3,
        };
        (false, shakes)
    }

    /// What the battle waits for, for bots and tests: `menu` (FIGHT, PKMN, ITEM, RUN with the
    /// cursor at `cursor`), `moves` (the move list), `party`, `bag`, `ask`, `learn`, or `text`
    /// while it plays out.
    pub fn waiting_for(&self) -> (&'static str, usize) {
        match self.mode {
            Mode::Menu => ("menu", self.menu.index()),
            Mode::Moves => ("moves", self.moves.index()),
            Mode::Mimic(_) => ("mimic", self.moves.index()),
            Mode::Party(PartyWhy::Forced) => ("party-forced", self.party_menu.index()),
            Mode::Party(_) => ("party", self.party_menu.index()),
            Mode::Bag => ("bag", self.bag_menu.index()),
            Mode::Ask(Ask::Switch) if self.text.is_none() => ("ask-switch", self.yes_no.index()),
            Mode::Ask(Ask::NextMon) if self.text.is_none() => ("ask-next", self.yes_no.index()),
            Mode::Learn => ("learn", 0),
            _ => ("text", 0),
        }
    }

    /// The player's battle moves (after Transform or Mimic, the ones in use) with their PP.
    pub fn player_moves(&self) -> Vec<(String, u32)> {
        self.fight.vol[PLAYER]
            .moves
            .iter()
            .map(|m| (m.id.clone(), m.pp))
            .collect()
    }

    /// The trainer class fought (`BROCK`), or `None` in the wild.
    pub fn foe_class(&self) -> Option<&str> {
        self.foe.as_ref().map(|f| f.class.id.as_str())
    }

    /// Whether a learner inside the battle waits for an answer.
    pub fn learner_waiting(&self) -> bool {
        self.learner.as_ref().is_some_and(|l| l.awaiting())
    }

    /// Draws the battle screen.
    pub fn draw(
        &self,
        frame: &mut CanvasFrame,
        ink: &Ink,
        tex: &mut Textures,
        data: &GameData,
        party: &[Mon],
        bag: &[(String, u32)],
    ) -> Result<(), String> {
        let blinking = |side: usize| {
            self.blink.1 > 0 && self.blink.0 == side && (self.blink.1 / 3).is_multiple_of(2)
        };
        // The opponent: a trainer's picture or its creature, top right, standing on the
        // bottom of a 7x7-tile square.
        if self.trainer_shown {
            if let Some(f) = &self.foe {
                if !f.class.pic.is_empty() {
                    let pal: Palette = data.palette("PAL_MEWMON");
                    let t = tex.get(
                        &data.content,
                        &paths::trainer_pic(&f.class.pic),
                        &pal,
                        false,
                    )?;
                    let x = 96 + (56 - t.w as i32) / 2;
                    frame.push(CanvasQuad::new(
                        t.id,
                        [0, 0, t.w, t.h],
                        [x, 56 - t.h as i32],
                    ));
                }
            }
        } else if let Some(e) = self.shown_enemy.and_then(|i| self.enemies.get(i)) {
            let species = if self.shown_enemy == Some(self.enemy_index) {
                match &self.fight.vol[ENEMY].transformed {
                    Some(t) => t.species.clone(),
                    None => e.species.clone(),
                }
            } else {
                e.species.clone()
            };
            if let Some(sp) = data.species(&species) {
                if !self.fainted_shown[1] && !blinking(ENEMY) {
                    let pal: Palette = data.palette(&sp.palette);
                    let t = tex.get(&data.content, &paths::front(&sp.pic), &pal, false)?;
                    let x = 96 + (56 - t.w as i32) / 2;
                    let y = 56 - t.h as i32;
                    frame.push(CanvasQuad::new(t.id, [0, 0, t.w, t.h], [x, y]));
                }
            }
            if !self.fainted_shown[1] {
                hud(frame, ink, e, self.shown_hp[1], e.max_hp(data), 1, 0, false);
            }
        }
        // The player's creature, from behind, drawn at twice size bottom left.
        if let Some(mon) = self.shown_active.and_then(|i| party.get(i)) {
            let species = match (&self.fight.vol[PLAYER].transformed, self.shown_active) {
                (Some(t), Some(i)) if i == self.active => t.species.clone(),
                _ => mon.species.clone(),
            };
            if let Some(sp) = data.species(&species) {
                if !self.fainted_shown[0] && !blinking(PLAYER) {
                    let pal: Palette = data.palette(&sp.palette);
                    let t = tex.get(&data.content, &paths::back(&sp.pic), &pal, false)?;
                    frame.push(
                        CanvasQuad::new(t.id, [0, 0, t.w, t.h], [8, 96 - (t.h * 2) as i32])
                            .sized([t.w * 2, t.h * 2]),
                    );
                }
            }
            if !self.fainted_shown[0] {
                hud(
                    frame,
                    ink,
                    mon,
                    self.shown_hp[0],
                    mon.max_hp(data),
                    10,
                    7,
                    true,
                );
            }
        }
        ink.frame_box(frame, 0, 12, 19, 17);
        match self.mode {
            Mode::Menu => {
                ink.frame_box(frame, 8, 12, 19, 17);
                ink.text(frame, "FIGHT", 10, 14);
                ink.text(frame, &data_glyphs(ink, "PKMN"), 16, 14);
                ink.text(frame, "ITEM", 10, 16);
                ink.text(frame, "RUN", 16, 16);
                let (r, c) = self.menu.row_col();
                ink.cursor(frame, 9 + c as i32 * 6, 14 + r as i32 * 2);
            }
            Mode::Moves | Mode::Mimic(_) => {
                ink.frame_box(frame, 4, 12, 19, 17);
                let side = if matches!(self.mode, Mode::Mimic(_)) {
                    ENEMY
                } else {
                    PLAYER
                };
                let v = &self.fight.vol[side];
                for (i, m) in v.moves.iter().enumerate() {
                    ink.text(frame, &data.move_name(&m.id), 6, 13 + i as i32);
                }
                ink.cursor(frame, 5, 13 + self.moves.index() as i32);
                // The chosen move's type and PP, in a box above.
                if side == PLAYER {
                    if let Some(m) = v.moves.get(self.moves.index()) {
                        ink.frame_box(frame, 0, 8, 10, 12);
                        if v.disabled.map(|d| d.0) == Some(self.moves.index()) {
                            ink.text(frame, "disabled!", 1, 10);
                        } else if let Some(d) = data.move_data(&m.id) {
                            ink.text(frame, "TYPE/", 1, 9);
                            let t = data.types.names.get(&d.kind).cloned().unwrap_or_default();
                            ink.text(frame, &t, 2, 10);
                            ink.text(frame, &format!("{:>2}/{:>2}", m.pp, d.pp), 5, 11);
                        }
                    }
                }
            }
            Mode::Party(_) => {
                let prompt = format!("Bring out which\n{}?", data_glyphs(ink, "POKéMON"));
                draw_party_list(frame, ink, data, party, &self.party_menu, &prompt);
            }
            Mode::Bag => {
                ink.frame_box(frame, 4, 2, 19, 10);
                let range = self.bag_menu.visible();
                for (row, i) in range.clone().enumerate() {
                    let y = 4 + row as i32 * 2;
                    match bag.get(i) {
                        Some((id, n)) => {
                            ink.text(frame, &data.item_name(id), 6, y);
                            ink.text(frame, &format!("*{n:>2}"), 15, y + 1);
                        }
                        None => ink.text(frame, "CANCEL", 6, y),
                    }
                }
                ink.cursor(frame, 5, 4 + self.bag_menu.visible_index() as i32 * 2);
            }
            Mode::Learn => {
                if let Some(l) = &self.learner {
                    l.draw(frame, ink, data, party);
                }
            }
            Mode::Playing | Mode::Done | Mode::Ask(_) => {
                let rows = self
                    .text
                    .as_ref()
                    .map_or(self.held_rows.as_slice(), |t| t.rows());
                for (i, row) in rows.iter().enumerate() {
                    ink.text(frame, row, 1, 14 + i as i32 * 2);
                }
                if self.text.as_ref().is_some_and(|t| t.waiting()) {
                    ink.more(frame, 18, 16);
                }
                if matches!(self.mode, Mode::Ask(_)) && self.text.is_none() {
                    draw_yes_no(frame, ink, &self.yes_no);
                }
            }
        }
        Ok(())
    }
}

/// The move a choice stands for, for turn order and Counter.
fn choice_id(v: &fight::Volatile, c: Choice) -> Option<String> {
    match c {
        Choice::Slot(i) => v.moves.get(i).map(|m| m.id.clone()),
        Choice::Struggle => Some("STRUGGLE".into()),
        Choice::Continue => v.locked.as_ref().map(|(_, id)| id.clone()),
    }
}

/// A creature's name, level (or status) and HP bar; the player's also shows HP as numbers.
#[allow(clippy::too_many_arguments)]
pub fn hud(
    frame: &mut CanvasFrame,
    ink: &Ink,
    mon: &Mon,
    hp: u32,
    max: u32,
    col: i32,
    row: i32,
    numbers: bool,
) {
    ink.text(frame, &mon.nick, col, row);
    match &mon.status {
        Some(s) => ink.text(frame, s, col + 4, row + 1),
        None => {
            ink.tile(frame, 0x6e, col + 3, row + 1);
            ink.text(frame, &mon.level.to_string(), col + 4, row + 1);
        }
    }
    ink.text(frame, "HP:", col, row + 2);
    hp_bar(frame, ink, hp, max, (col + 3) * 8, (row + 2) * 8 + 2);
    if numbers {
        ink.text(frame, &format!("{hp:>3}/{max:>3}",), col + 1, row + 3);
    }
}

/// An HP bar 48 pixels wide at `x`, `y`: green, yellow below half, red below a fifth.
pub fn hp_bar(frame: &mut CanvasFrame, ink: &Ink, hp: u32, max: u32, x: i32, y: i32) {
    ink.rect(frame, x - 1, y - 1, 50, 5, 3);
    ink.rect(frame, x, y, 48, 3, 0);
    let fill = (hp * 48).checked_div(max).unwrap_or(0).min(48);
    let colour = if hp * 2 > max {
        [0x30, 0xb0, 0x30]
    } else if hp * 5 > max {
        [0xe0, 0xb0, 0x20]
    } else {
        [0xd0, 0x30, 0x20]
    };
    if fill > 0 {
        ink.rect_rgb(frame, x, y, fill, 3, colour);
    }
}

/// A word the font writes with special glyphs (`PKMN`, `POKéMON`), as pack text.
pub fn data_glyphs(ink: &Ink, word: &str) -> String {
    match word {
        "PKMN" => {
            let pk = char::from_u32(0xE000 + 0xe1).unwrap_or('?');
            let mn = char::from_u32(0xE000 + 0xe2).unwrap_or('?');
            if ink.font.glyph(pk).is_some() {
                format!("{pk}{mn}")
            } else {
                "PKMN".into()
            }
        }
        other => other.to_string(),
    }
}

fn fill_player(d: Dialogue, player: &str) -> Dialogue {
    d.fill(|k| (k == "PLAYER").then(|| player.to_string()))
}

/// What an item does in battle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BattleItem {
    Ball,
    Heal(u32),
    FullRestore,
    /// Cures one status, or any (`None`).
    Cure(Option<&'static str>),
    X(Stat),
    GuardSpec,
    DireHit,
    XAccuracy,
}

/// The items the battle's ITEM menu can use.
pub fn battle_item(item: &str) -> Option<BattleItem> {
    if is_ball(item) {
        return Some(BattleItem::Ball);
    }
    if let Some(n) = heals(item) {
        return Some(BattleItem::Heal(n));
    }
    Some(match item {
        "FULL_RESTORE" => BattleItem::FullRestore,
        "ANTIDOTE" => BattleItem::Cure(Some(status::POISON)),
        "BURN_HEAL" => BattleItem::Cure(Some(status::BURN)),
        "ICE_HEAL" => BattleItem::Cure(Some(status::FREEZE)),
        "AWAKENING" => BattleItem::Cure(Some(status::SLEEP)),
        "PARLYZ_HEAL" => BattleItem::Cure(Some(status::PARALYSIS)),
        "FULL_HEAL" => BattleItem::Cure(None),
        "X_ATTACK" => BattleItem::X(Stat::Attack),
        "X_DEFEND" => BattleItem::X(Stat::Defense),
        "X_SPEED" => BattleItem::X(Stat::Speed),
        "X_SPECIAL" => BattleItem::X(Stat::Special),
        "GUARD_SPEC" => BattleItem::GuardSpec,
        "DIRE_HIT" => BattleItem::DireHit,
        "X_ACCURACY" => BattleItem::XAccuracy,
        _ => return None,
    })
}

pub fn is_ball(item: &str) -> bool {
    matches!(
        item,
        "POKE_BALL" | "GREAT_BALL" | "ULTRA_BALL" | "MASTER_BALL" | "SAFARI_BALL"
    )
}

/// HP an item restores.
pub fn heals(item: &str) -> Option<u32> {
    match item {
        "POTION" => Some(20),
        "SUPER_POTION" => Some(50),
        "HYPER_POTION" => Some(200),
        "MAX_POTION" => Some(999),
        _ => None,
    }
}

pub fn take_item(bag: &mut Vec<(String, u32)>, item: &str) {
    if let Some(i) = bag.iter().position(|(id, _)| id == item) {
        bag[i].1 -= 1;
        if bag[i].1 == 0 {
            bag.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fight::tests::{fixture, mon};
    use crate::input::Held;
    use crate::pack::TrainerClass;

    #[test]
    fn items_are_taken_from_the_bag() {
        let mut bag = vec![("POKE_BALL".to_string(), 2), ("POTION".to_string(), 1)];
        take_item(&mut bag, "POTION");
        assert_eq!(bag, vec![("POKE_BALL".to_string(), 2)]);
        take_item(&mut bag, "POKE_BALL");
        assert_eq!(bag[0].1, 1);
        assert!(is_ball("GREAT_BALL") && heals("POTION") == Some(20));
        assert_eq!(battle_item("X_SPEED"), Some(BattleItem::X(Stat::Speed)));
        assert_eq!(battle_item("TOWN_MAP"), None);
    }

    fn with_trainer(data: &mut GameData) {
        data.trainers.classes.push(TrainerClass {
            id: "YOUNGSTER".into(),
            name: "YOUNGSTER".into(),
            pic: String::new(),
            money: 1500,
            move_choices: vec![],
            ai_uses: 3,
            ai: "GenericAI".into(),
            parties: vec![vec![(3, "RATTATA".into()), (4, "RATTATA".into())]],
        });
    }

    /// Plays a battle by pressing A (FIGHT, the first move, through every message).
    fn play_out(data: &GameData, b: &mut Battle, side: &mut PlayerSide<'_>) {
        let mut pad = Pad::idle();
        for t in 0..60 * 60 * 10 {
            if b.outcome().is_some() {
                return;
            }
            let held = if t % 2 == 0 {
                Held::a()
            } else {
                Held::default()
            };
            pad = Pad::next(&pad, held);
            b.tick(data, &pad, side);
        }
        panic!("the battle did not end");
    }

    #[test]
    fn a_trainer_sends_out_each_creature_and_pays_prize_money() {
        let mut data = fixture();
        with_trainer(&mut data);
        let mut party = vec![mon(&data, "RATTATA", 30, &["SLASH"])];
        party[0].ot = "RED".into();
        let mut bag = vec![];
        let mut b = Battle::trainer(&data, "OPP_YOUNGSTER", 1, &party, "BLUE", 3).unwrap();
        assert!(b.is_trainer());
        let mut side = PlayerSide {
            name: "RED",
            party: &mut party,
            bag: &mut bag,
        };
        play_out(&data, &mut b, &mut side);
        assert_eq!(b.outcome(), Some(&Outcome::Won));
        assert!(b.enemies.iter().all(Mon::fainted));
        // 1500 times the last creature's level (4), over 100.
        assert_eq!(b.money_won(), 60);
        assert!(party[0].exp > crate::mon::exp_for_level("GROWTH_MEDIUM_FAST", 30));
        assert!(Battle::trainer(&data, "YOUNGSTER", 9, &party, "BLUE", 3).is_err());
    }

    #[test]
    fn running_from_a_trainer_is_refused() {
        let mut data = fixture();
        with_trainer(&mut data);
        let party = vec![mon(&data, "RATTATA", 5, &["TACKLE"])];
        let mut b = Battle::trainer(&data, "YOUNGSTER", 1, &party, "BLUE", 3).unwrap();
        b.mode = Mode::Menu;
        b.queue.clear();
        b.menu.select(3);
        let mut party = party;
        let mut bag = vec![];
        let mut side = PlayerSide {
            name: "RED",
            party: &mut party,
            bag: &mut bag,
        };
        let pad = Pad::next(&Pad::idle(), Held::a());
        b.tick(&data, &pad, &mut side);
        assert!(b.queue.iter().any(|s| matches!(s, Step::Fight(fight::Step::Text(d)) if d.lines[0].text.contains("_NoRunningText"))));
        assert!(b.outcome().is_none());
    }

    #[test]
    fn experience_is_shared_by_the_creatures_that_fought() {
        let data = fixture();
        let mut party = vec![
            mon(&data, "RATTATA", 20, &["SLASH"]),
            mon(&data, "RATTATA", 20, &["SLASH"]),
        ];
        let enemy = mon(&data, "RATTATA", 10, &["TACKLE"]);
        let mut b = Battle::wild(&data, enemy, &party, 4);
        b.participants.insert(1);
        b.enemies[0].hp = 0;
        let before = [party[0].exp, party[1].exp];
        let mut bag = vec![];
        let mut side = PlayerSide {
            name: "RED",
            party: &mut party,
            bag: &mut bag,
        };
        b.enemy_fainted(&data, &mut side);
        let foe = data.species("RATTATA").unwrap();
        let each = exp_share(foe, 10, 2, false, false);
        assert_eq!(party[0].exp - before[0], each);
        assert_eq!(party[1].exp - before[1], each);
        assert_eq!(party[0].stat_exp, stat_exp_share(foe, 2));
    }
}
