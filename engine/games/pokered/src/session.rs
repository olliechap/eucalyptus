//! A play session: the title, the overworld and battles, text boxes and the start menu, the
//! party and bag, scripted events, and saves. It runs on the fixed tick from a [`Pad`], with
//! no window, so tests and bots drive it as the player does; [`Session::draw`] draws a frame.

use std::collections::{BTreeSet, VecDeque};

use euc_gameplay::grid::{Cell, Dir4};
use euc_math::{Rng, StreamId};
use euc_narrative::dialogue::{Break, Dialogue, End, TextBox};
use euc_renderer::CanvasFrame;
use euc_ui::MenuCursor;
use serde::{Deserialize, Serialize};

use crate::battle::{heals, take_item, Battle, Outcome, PlayerSide};
use crate::data::GameData;
use crate::dex::{DexMarks, Pokedex};
use crate::evolution::{self, Evolution};
use crate::gfx::{Ink, Palette, Textures, SCREEN_H, SCREEN_W};
use crate::input::Pad;
use crate::learn::Learner;
use crate::mon::Mon;
use crate::overworld::{Overworld, WorldEvent};
use crate::pack::Speech;
use crate::party::PartyMenu;
use crate::sound::{music, sfx, SoundCue};
use crate::text_box_params;

/// Cues kept for a game that does not take them (bots, tests).
const SOUNDS_KEPT: usize = 64;

/// The save format this build writes.
pub const SAVE_VERSION: u32 = 1;

/// Where a new game starts: upstairs at home.
pub const START_MAP: &str = "RedsHouse2F";
pub const START_CELL: Cell = (3, 6);

/// What a save holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaveData {
    pub version: u32,
    pub player: String,
    pub rival: String,
    pub map: String,
    pub cell: Cell,
    pub facing: Dir4,
    pub last_outdoor: String,
    pub last_outdoor_index: u32,
    pub party: Vec<Mon>,
    pub bag: Vec<(String, u32)>,
    pub money: u32,
    pub gone: BTreeSet<String>,
    pub shown: BTreeSet<String>,
    pub flags: BTreeSet<String>,
    /// Steps and battles, for checks.
    pub steps: u64,
    /// Trainers beaten, as `Map:object index`.
    #[serde(default)]
    pub defeated: BTreeSet<String>,
    /// Species seen and caught, for the Pokédex.
    #[serde(default)]
    pub seen: BTreeSet<String>,
    #[serde(default)]
    pub caught: BTreeSet<String>,
    #[serde(default)]
    pub player_id: u32,
}

/// Something a script does, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Say(Dialogue),
    /// Asks yes or no after the text before it, then runs one list or the other.
    Ask {
        yes: Vec<Act>,
        no: Vec<Act>,
    },
    Heal,
    GiveMon {
        species: String,
        level: u32,
    },
    GiveItem {
        item: String,
        count: u32,
    },
    /// Removes a person on the current map for good.
    RemoveActor(usize),
    Flag(String),
    /// Moves the player to a map and cell.
    Warp {
        map: String,
        cell: Cell,
        facing: Dir4,
    },
    Save,
    /// Fights a trainer (see [`Session::start_trainer_battle`]).
    Trainer(TrainerFight),
}

/// A trainer battle to start, and what to record when the player wins.
#[derive(Clone, Debug, PartialEq)]
pub struct TrainerFight {
    /// The class (`YOUNGSTER` or `OPP_YOUNGSTER`) and party number from 1.
    pub class: String,
    pub party: usize,
    /// The beaten-trainer key, normally `Map:object index` ([`defeat_key`]).
    pub key: Option<String>,
    /// An event flag to set when beaten, such as the map header's `EVENT_BEAT_...`.
    pub event: Option<String>,
    /// What the trainer says when beaten, and when the player loses.
    pub end_text: Option<Dialogue>,
    pub win_text: Option<Dialogue>,
}

/// The key a beaten map trainer is recorded under.
pub fn defeat_key(map: &str, object: usize) -> String {
    format!("{map}:{object}")
}

enum Scene {
    Title {
        menu: MenuCursor,
        has_save: bool,
    },
    World,
    /// The flashes before a battle, then the battle.
    Transition {
        ticks: u32,
        battle: Box<Battle>,
    },
    Battle(Box<Battle>),
    StartMenu(MenuCursor),
    Party(PartyMenu),
    Bag(MenuCursor),
    Dex(Pokedex),
    Evolution(Box<Evolution>),
    Learn(Box<Learner>),
}

/// A yes/no question waiting for an answer.
struct Question {
    menu: MenuCursor,
    yes: Vec<Act>,
    no: Vec<Act>,
}

/// A play session.
pub struct Session {
    pub data: GameData,
    pub world: Option<Overworld>,
    pub party: Vec<Mon>,
    pub bag: Vec<(String, u32)>,
    pub money: u32,
    pub flags: BTreeSet<String>,
    pub player_name: String,
    pub rival_name: String,
    pub steps: u64,
    scene: Scene,
    text: Option<TextBox>,
    acts: VecDeque<Act>,
    question: Option<Question>,
    rng: Rng,
    seed: u64,
    /// A save the start menu's SAVE wrote, for the game to store.
    pub saved: Option<SaveData>,
    /// Battles fought, for checks.
    pub battles: u32,
    pending_save: Option<SaveData>,
    sounds: Vec<SoundCue>,
    /// Trainers beaten, as `Map:object index` ([`defeat_key`]).
    pub defeated: BTreeSet<String>,
    /// Species seen and caught.
    pub dex: DexMarks,
    /// The player's ID number, given to the creatures they catch.
    pub player_id: u32,
    /// The trainer battle under way, to record when won.
    fighting: Option<TrainerFight>,
    /// Party creatures to evolve after the battle, in order.
    evolutions: VecDeque<usize>,
}

/// The start menu's items; POKéDEX shows once the story flag `got_pokedex` is set.
fn start_items(flags: &BTreeSet<String>) -> Vec<&'static str> {
    let mut items = vec!["POKéMON", "ITEM", "PLAYER", "SAVE", "EXIT"];
    if flags.contains("got_pokedex") {
        items.insert(0, "POKéDEX");
    }
    items
}

impl Session {
    /// A session at the title, with `save` to continue from when there is one.
    pub fn new(data: GameData, save: Option<SaveData>, seed: u64) -> Self {
        let has_save = save.is_some();
        let mut s = Self {
            data,
            world: None,
            party: Vec::new(),
            bag: Vec::new(),
            money: 3000,
            flags: BTreeSet::new(),
            player_name: "RED".into(),
            rival_name: "BLUE".into(),
            steps: 0,
            scene: Scene::Title {
                menu: MenuCursor::list(if has_save { 2 } else { 1 }),
                has_save,
            },
            text: None,
            acts: VecDeque::new(),
            question: None,
            rng: Rng::stream(seed, StreamId(0x5345_5353)),
            seed,
            saved: None,
            battles: 0,
            pending_save: None,
            sounds: Vec::new(),
            defeated: BTreeSet::new(),
            dex: DexMarks::default(),
            player_id: 0,
            fighting: None,
            evolutions: VecDeque::new(),
        };
        s.player_id = s.rng.range_u32(0..65536);
        if let Some(save) = save {
            s.pending_save = Some(save);
        }
        s
    }

    /// Starts a new game at once, skipping the title (for tests and bots).
    pub fn new_game(&mut self) -> Result<(), String> {
        self.party.clear();
        self.bag.clear();
        self.flags.clear();
        self.defeated.clear();
        self.dex = DexMarks::default();
        let mut w = Overworld::new(&self.data, START_MAP, START_CELL, Dir4::Up, self.seed)?;
        w.blocked.insert("Route1".into());
        // Home's palette and LAST_MAP warps lead to town.
        if let Ok(town) = self.data.map("PalletTown") {
            w.last_outdoor = town.data.name.clone();
            w.last_outdoor_index = town.data.index;
        }
        self.world = Some(w);
        self.scene = Scene::World;
        Ok(())
    }

    /// Continues from `save`.
    pub fn load(&mut self, save: SaveData) -> Result<(), String> {
        if save.version > SAVE_VERSION {
            return Err(format!(
                "the save is version {}, this build reads {SAVE_VERSION}",
                save.version
            ));
        }
        let mut w = Overworld::new(&self.data, &save.map, save.cell, save.facing, self.seed)?;
        w.gone = save.gone.clone();
        w.shown = save.shown.clone();
        w.last_outdoor = save.last_outdoor.clone();
        w.last_outdoor_index = save.last_outdoor_index;
        w.enter(&self.data, &save.map, save.cell, save.facing)?;
        self.party = save.party;
        self.bag = save.bag;
        self.money = save.money;
        self.flags = save.flags;
        self.player_name = save.player;
        self.rival_name = save.rival;
        self.steps = save.steps;
        self.defeated = save.defeated;
        self.dex = DexMarks {
            seen: save.seen,
            caught: save.caught,
        };
        if save.player_id != 0 {
            self.player_id = save.player_id;
        }
        if !self.flags.contains("got_starter") {
            w.blocked.insert("Route1".into());
        }
        self.world = Some(w);
        self.scene = Scene::World;
        Ok(())
    }

    /// The session as a save.
    pub fn save_data(&self) -> Option<SaveData> {
        let w = self.world.as_ref()?;
        Some(SaveData {
            version: SAVE_VERSION,
            player: self.player_name.clone(),
            rival: self.rival_name.clone(),
            map: w.map_name().to_string(),
            cell: w.player.cell,
            facing: w.player.facing,
            last_outdoor: w.last_outdoor.clone(),
            last_outdoor_index: w.last_outdoor_index,
            party: self.party.clone(),
            bag: self.bag.clone(),
            money: self.money,
            gone: w.gone.clone(),
            shown: w.shown.clone(),
            flags: self.flags.clone(),
            steps: self.steps,
            defeated: self.defeated.clone(),
            seen: self.dex.seen.clone(),
            caught: self.dex.caught.clone(),
            player_id: self.player_id,
        })
    }

    /// Whether the trainer at object `object` of `map` has been beaten.
    pub fn is_defeated(&self, map: &str, object: usize) -> bool {
        self.defeated.contains(&defeat_key(map, object))
    }

    /// Records a beaten trainer (by [`defeat_key`]) so they are not fought again.
    pub fn record_defeat(&mut self, key: &str) {
        self.defeated.insert(key.to_string());
    }

    /// Starts a trainer battle now, with the screen's flashes first. When the player wins,
    /// the fight's key is recorded and its event flag set; when they lose, they black out.
    pub fn start_trainer_battle(&mut self, fight: TrainerFight) -> Result<(), String> {
        let seed = self.rng.next_u64();
        let battle = Battle::trainer(
            &self.data,
            &fight.class,
            fight.party,
            &self.party,
            &self.rival_name,
            seed,
        )?
        .with_end_text(fight.end_text.clone().map(|d| self.fill(d)))
        .with_win_text(fight.win_text.clone().map(|d| self.fill(d)));
        self.battles += 1;
        self.fighting = Some(fight);
        self.scene = Scene::Transition {
            ticks: 40,
            battle: Box::new(battle),
        };
        Ok(())
    }

    /// Marks a species seen in the Pokédex.
    pub fn mark_seen(&mut self, species: &str) {
        self.dex.see(species);
    }

    /// Marks a species caught (and seen).
    pub fn mark_caught(&mut self, species: &str) {
        self.dex.catch(species);
    }

    /// Uses an evolution item on party creature `index`: starts its evolution screen and
    /// returns true when the item works on it (the caller takes the item).
    pub fn evolve_with_item(&mut self, index: usize, item: &str) -> bool {
        let Some(into) = self
            .party
            .get(index)
            .and_then(|m| evolution::item_evolution(&self.data, m, item))
        else {
            return false;
        };
        self.scene = Scene::Evolution(Box::new(Evolution::new(
            &self.data,
            &self.party,
            index,
            &into,
        )));
        true
    }

    /// Starts the evolution screen for party creature `index` into `into` (a trade, say).
    pub fn evolve(&mut self, index: usize, into: &str) -> bool {
        if index >= self.party.len() || self.data.species(into).is_none() {
            return false;
        }
        self.scene = Scene::Evolution(Box::new(Evolution::new(
            &self.data,
            &self.party,
            index,
            into,
        )));
        true
    }

    /// Teaches party creature `index` a move (a machine, say): learned at once when it knows
    /// fewer than four, else the forget-a-move questions open. Returns false when it already
    /// knows the move.
    pub fn teach(&mut self, index: usize, move_id: &str) -> bool {
        let Some(mon) = self.party.get_mut(index) else {
            return false;
        };
        if mon.knows(move_id) {
            return false;
        }
        if !mon.learn(&self.data, move_id) {
            self.scene = Scene::Learn(Box::new(Learner::new(
                &self.data,
                &self.party,
                index,
                move_id,
            )));
        }
        true
    }

    /// Adds a creature to the party as the player's own (their name and ID as its trainer's),
    /// marking it caught. Returns false when the party is full.
    pub fn add_to_party(&mut self, mut mon: Mon) -> bool {
        self.dex.catch(&mon.species);
        if mon.ot.is_empty() {
            mon.ot = self.player_name.clone();
            mon.ot_id = self.player_id;
        }
        if self.party.len() >= 6 {
            return false;
        }
        self.party.push(mon);
        true
    }

    /// The kind of the battle under way, for its music.
    pub fn battle_kind(&self) -> Option<crate::sound::BattleKind> {
        match &self.scene {
            Scene::Battle(b) | Scene::Transition { battle: b, .. } => Some(b.kind()),
            _ => None,
        }
    }

    pub fn in_battle(&self) -> bool {
        matches!(self.scene, Scene::Battle(_) | Scene::Transition { .. })
    }

    /// The scene showing, by name (`world`, `battle`, `party`, `dex`, `evolution` and so
    /// on), for bots and tests.
    pub fn scene_name(&self) -> &'static str {
        match self.scene {
            Scene::Title { .. } => "title",
            Scene::World => "world",
            Scene::Transition { .. } => "transition",
            Scene::Battle(_) => "battle",
            Scene::StartMenu(_) => "start-menu",
            Scene::Party(_) => "party",
            Scene::Bag(_) => "bag",
            Scene::Dex(_) => "dex",
            Scene::Evolution(_) => "evolution",
            Scene::Learn(_) => "learn",
        }
    }

    /// Whether the move-learning screen waits for an answer, for bots and tests.
    pub fn learner_waiting(&self) -> bool {
        matches!(&self.scene, Scene::Learn(l) if l.awaiting())
    }

    /// The start menu's cursor and items while it is open, for bots and tests.
    pub fn start_menu(&self) -> Option<(usize, Vec<&'static str>)> {
        match &self.scene {
            Scene::StartMenu(m) if self.text.is_none() => {
                Some((m.index(), start_items(&self.flags)))
            }
            _ => None,
        }
    }

    pub fn at_title(&self) -> bool {
        matches!(self.scene, Scene::Title { .. })
    }

    /// Whether the player is free to walk: no text, menu or battle.
    pub fn walking(&self) -> bool {
        matches!(self.scene, Scene::World)
            && self.text.is_none()
            && self.acts.is_empty()
            && self.question.is_none()
    }

    /// The rows of the open text box, for tests and bots.
    pub fn text_rows(&self) -> Option<&[String]> {
        self.text.as_ref().map(|t| t.rows())
    }

    /// Whether a yes/no question is open.
    pub fn asking(&self) -> bool {
        self.question.is_some()
    }

    fn fill(&self, d: Dialogue) -> Dialogue {
        let (p, r) = (self.player_name.clone(), self.rival_name.clone());
        d.fill(move |k| match k {
            "PLAYER" => Some(p.clone()),
            "RIVAL" => Some(r.clone()),
            _ => None,
        })
    }

    fn say(&mut self, d: Dialogue) {
        let d = self.fill(d);
        self.text = Some(TextBox::new(d, text_box_params()));
    }

    /// What to hear since the last call: cues from the session, the overworld and the battle,
    /// in order. See [`crate::sound`].
    pub fn take_sounds(&mut self) -> Vec<SoundCue> {
        self.gather_sounds();
        std::mem::take(&mut self.sounds)
    }

    fn gather_sounds(&mut self) {
        if let Some(w) = &mut self.world {
            self.sounds.append(&mut w.sounds);
        }
        if let Scene::Battle(b) | Scene::Transition { battle: b, .. } = &mut self.scene {
            self.sounds.append(&mut b.sounds);
        }
        let over = self.sounds.len().saturating_sub(SOUNDS_KEPT);
        self.sounds.drain(..over);
    }

    /// One tick of play.
    pub fn tick(&mut self, pad: &Pad) -> Result<(), String> {
        self.gather_sounds();
        // Text first: everything waits for the box.
        if let Some(tb) = &mut self.text {
            if tb.waiting() && (pad.a_pressed || pad.b_pressed) {
                self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
            }
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                // The press that closed the box does nothing else (it would talk again).
                self.text = None;
                return Ok(());
            } else {
                // People keep walking while the player reads.
                if let (Some(w), Scene::World) = (&mut self.world, &self.scene) {
                    w.tick(&self.data, pad, true)?;
                }
                return Ok(());
            }
        }
        if let Some(q) = &mut self.question {
            if let Some((_, dy)) = pad.dir_pressed() {
                q.menu.step(0, dy);
            }
            if pad.a_pressed || pad.b_pressed {
                self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
                let yes = pad.a_pressed && q.menu.index() == 0;
                let q = self.question.take().expect("question");
                let branch = if yes { q.yes } else { q.no };
                for act in branch.into_iter().rev() {
                    self.acts.push_front(act);
                }
            }
            return Ok(());
        }
        if self.run_acts()? {
            return Ok(());
        }
        let scene = std::mem::replace(&mut self.scene, Scene::World);
        self.scene = match scene {
            Scene::Title { mut menu, has_save } => {
                if let Some((_, dy)) = pad.dir_pressed() {
                    menu.step(0, dy);
                }
                if pad.a_pressed {
                    self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
                    let cont = has_save && menu.index() == 0;
                    match (cont, self.pending_save.take()) {
                        (true, Some(save)) => self.load(save)?,
                        _ => self.new_game()?,
                    }
                    return Ok(());
                }
                Scene::Title { menu, has_save }
            }
            Scene::World => return self.tick_world(pad),
            Scene::Transition { ticks, battle } => {
                if ticks == 0 {
                    Scene::Battle(battle)
                } else {
                    Scene::Transition {
                        ticks: ticks - 1,
                        battle,
                    }
                }
            }
            Scene::Battle(mut battle) => {
                let mut side = PlayerSide {
                    name: &self.player_name,
                    party: &mut self.party,
                    bag: &mut self.bag,
                };
                battle.tick(&self.data, pad, &mut side);
                match battle.outcome().cloned() {
                    Some(outcome) => self.end_battle(&battle, outcome)?,
                    None => Scene::Battle(battle),
                }
            }
            Scene::StartMenu(mut menu) => self
                .tick_start_menu(pad, &mut menu)?
                .unwrap_or(Scene::StartMenu(menu)),
            Scene::Party(mut menu) => {
                if menu.tick(pad, &mut self.party) {
                    self.start_menu_at("POKéMON")
                } else {
                    Scene::Party(menu)
                }
            }
            Scene::Dex(mut dex) => {
                if dex.tick(pad, &self.data, &self.dex) {
                    self.start_menu_at("POKéDEX")
                } else {
                    Scene::Dex(dex)
                }
            }
            Scene::Evolution(mut evo) => {
                evo.tick(&self.data, pad, &mut self.party);
                if evo.done() {
                    if evo.evolved {
                        let sp = self.party[evo.mon].species.clone();
                        self.dex.catch(&sp);
                    }
                    self.next_evolution()
                } else {
                    Scene::Evolution(evo)
                }
            }
            Scene::Learn(mut learner) => {
                learner.tick(&self.data, pad, &mut self.party);
                if learner.done() {
                    Scene::World
                } else {
                    Scene::Learn(learner)
                }
            }
            Scene::Bag(mut menu) => {
                if let Some((_, dy)) = pad.dir_pressed() {
                    menu.step(0, dy);
                }
                if pad.b_pressed {
                    self.start_menu_at("ITEM")
                } else if pad.a_pressed {
                    self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
                    match self.bag.get(menu.index()).cloned() {
                        Some((item, _)) => {
                            if let Some(amount) = heals(&item) {
                                let data = &self.data;
                                if let Some(m) = self
                                    .party
                                    .iter_mut()
                                    .find(|m| !m.fainted() && m.hp < m.max_hp(data))
                                {
                                    let max = m.max_hp(data);
                                    m.hp = (m.hp + amount).min(max);
                                    let line = Dialogue::line(format!("{}'s HP", m.nick))
                                        .then(Break::Next, "was restored.");
                                    take_item(&mut self.bag, &item);
                                    self.say(line);
                                } else {
                                    self.say(Dialogue::line("It won't have any effect."));
                                }
                            } else {
                                self.say(Dialogue::line("That can't be used now."));
                            }
                            menu.set_items(self.bag.len() + 1);
                            Scene::Bag(menu)
                        }
                        None => self.start_menu_at("ITEM"),
                    }
                } else {
                    Scene::Bag(menu)
                }
            }
        };
        Ok(())
    }

    fn tick_world(&mut self, pad: &Pad) -> Result<(), String> {
        self.scene = Scene::World;
        let Some(w) = &mut self.world else {
            return Ok(());
        };
        let before = w.player.cell;
        let event = w.tick(&self.data, pad, false)?;
        if w.player.cell != before {
            self.steps += 1;
        }
        let Some(event) = event else {
            return Ok(());
        };
        match event {
            WorldEvent::Menu => {
                self.sounds.push(SoundCue::Ui(sfx::START_MENU));
                self.scene = self.start_menu_at("");
            }
            WorldEvent::Talk {
                actor,
                speech,
                text_id,
            } => {
                let acts = self.speech_acts(&speech, &text_id, Some(actor));
                self.acts.extend(acts);
            }
            WorldEvent::Read { speech, text_id } => {
                let acts = self.speech_acts(&speech, &text_id, None);
                self.acts.extend(acts);
            }
            WorldEvent::Encounter { species, level } => {
                if self.party.iter().any(|m| !m.fainted()) {
                    if let Some(sp) = self.data.species(&species).cloned() {
                        let enemy = Mon::new(&self.data, &sp, level, &mut self.rng);
                        let seed = self.rng.next_u64();
                        let battle = Battle::wild(&self.data, enemy, &self.party, seed);
                        self.battles += 1;
                        self.scene = Scene::Transition {
                            ticks: 40,
                            battle: Box::new(battle),
                        };
                    }
                }
            }
            WorldEvent::Blocked { map } => {
                // Leaving town with no creature: the professor stops the player and takes
                // them to the lab, as the story does.
                if map == "Route1" && !self.flags.contains("got_starter") {
                    let mut d = self.data.text("_PalletTownOakHeyWaitDontGoOutText");
                    d.append(&self.data.text("_PalletTownOakItsUnsafeText"));
                    self.acts.push_back(Act::Say(d));
                    self.acts.push_back(Act::Warp {
                        map: "OaksLab".into(),
                        cell: (5, 4),
                        facing: Dir4::Up,
                    });
                }
            }
            WorldEvent::Entered { .. } => {}
        }
        Ok(())
    }

    /// What talking to a person or reading a sign does.
    fn speech_acts(&self, speech: &Speech, text_id: &str, actor: Option<usize>) -> Vec<Act> {
        let d = &self.data;
        // An item lying on the ground.
        if let (Some(i), Some(w)) = (actor, &self.world) {
            let obj = &w.actors[i].object;
            if obj.sprite == "poke_ball"
                && obj.extra.len() == 1
                && d.items.names.contains_key(&obj.extra[0])
            {
                let item = obj.extra[0].clone();
                return vec![
                    Act::GiveItem {
                        item: item.clone(),
                        count: 1,
                    },
                    Act::Say(
                        Dialogue::line(format!("{} found", self.player_name))
                            .then(Break::Next, format!("{}!", d.item_name(&item))),
                    ),
                    Act::RemoveActor(i),
                ];
            }
        }
        if let Some(acts) = actor.and_then(|i| self.trainer_acts(i)) {
            return acts;
        }
        match speech {
            Speech::Text(label) => vec![Act::Say(d.text(label))],
            Speech::Special(kind) if kind == "pokecenter_nurse" => {
                let mut acts = Vec::new();
                for label in ["_PokemonCenterWelcomeText", "_ShallWeHealYourPokemonText"] {
                    if d.texts.contains_key(label) {
                        acts.push(Act::Say(d.text(label)));
                    }
                }
                acts.push(Act::Heal);
                for label in ["_PokemonFightingFitText", "_PokemonCenterFarewellText"] {
                    if d.texts.contains_key(label) {
                        acts.push(Act::Say(d.text(label)));
                    }
                }
                acts
            }
            Speech::Script { label, fallback } => {
                self.script(label, fallback.as_deref(), actor, text_id)
            }
            _ => Vec::new(),
        }
    }

    /// Scripts the game supplies for the slice; any other script shows its first text.
    fn script(
        &self,
        label: &str,
        fallback: Option<&str>,
        actor: Option<usize>,
        text_id: &str,
    ) -> Vec<Act> {
        let d = &self.data;
        let _ = text_id;
        let starter = |name: &str| -> Option<&str> {
            match name {
                "OaksLabCharmanderPokeBallText" => Some("CHARMANDER"),
                "OaksLabSquirtlePokeBallText" => Some("SQUIRTLE"),
                "OaksLabBulbasaurPokeBallText" => Some("BULBASAUR"),
                _ => None,
            }
        };
        if label == "RedsHouse1FMomText" {
            if self.party.is_empty() {
                return vec![Act::Say(d.text("_RedsHouse1FMomWakeUpText"))];
            }
            return vec![
                Act::Say(d.text("_RedsHouse1FMomYouShouldRestText")),
                Act::Heal,
                Act::Say(d.text("_RedsHouse1FMomLookingGreatText")),
            ];
        }
        if let Some(species) = starter(label) {
            if self.flags.contains("got_starter") {
                return vec![Act::Say(d.text("_OaksLabLastMonText"))];
            }
            let ask = {
                let mut q = d.text(&format!("_OaksLabYouWant{}Text", title_case(species)));
                q.end = End::Hold;
                q
            };
            let name = d
                .species(species)
                .map_or(species.to_string(), |s| s.name.clone());
            let received = d
                .text("_OaksLabReceivedMonText")
                .fill(|k| (k == "STRING").then(|| name.clone()));
            let mut yes = vec![
                Act::Say(d.text("_OaksLabMonEnergeticText")),
                Act::GiveMon {
                    species: species.to_string(),
                    level: 5,
                },
                Act::Say(received),
                Act::Flag("got_starter".into()),
                // This slice hands over balls and a potion with the starter, so Route 1 can be
                // played without the parcel errand.
                Act::GiveItem {
                    item: "POKE_BALL".into(),
                    count: 5,
                },
                Act::GiveItem {
                    item: "POTION".into(),
                    count: 1,
                },
                Act::Say(
                    Dialogue::line(format!("{} got 5", self.player_name))
                        .then(Break::Next, "POKé BALLs!"),
                ),
            ];
            if let Some(i) = actor {
                yes.insert(2, Act::RemoveActor(i));
            }
            return vec![
                Act::Say(ask),
                Act::Ask {
                    yes,
                    no: Vec::new(),
                },
            ];
        }
        match fallback {
            Some(label) => vec![Act::Say(d.text(label))],
            None => Vec::new(),
        }
    }

    /// Runs queued acts until one shows text or asks; returns whether something is showing.
    fn run_acts(&mut self) -> Result<bool, String> {
        while let Some(act) = self.acts.pop_front() {
            match act {
                Act::Say(d) => {
                    self.say(d);
                    return Ok(true);
                }
                Act::Ask { yes, no } => {
                    self.question = Some(Question {
                        menu: MenuCursor::list(2),
                        yes,
                        no,
                    });
                    return Ok(true);
                }
                Act::Heal => {
                    self.sounds.push(SoundCue::Jingle(music::PKMN_HEALED));
                    let data = &self.data;
                    for m in &mut self.party {
                        m.heal(data);
                    }
                }
                Act::GiveMon { species, level } => {
                    if let Some(sp) = self.data.species(&species).cloned() {
                        let mon = Mon::new(&self.data, &sp, level, &mut self.rng);
                        self.add_to_party(mon);
                    }
                    self.sounds.push(SoundCue::Jingle(sfx::GET_KEY_ITEM));
                }
                Act::Trainer(fight) => {
                    if self.party.iter().any(|m| !m.fainted()) {
                        self.start_trainer_battle(fight)?;
                        return Ok(true);
                    }
                }
                Act::GiveItem { item, count } => {
                    self.sounds.push(SoundCue::Jingle(sfx::GET_ITEM));
                    give_item(&mut self.bag, &item, count)
                }
                Act::RemoveActor(i) => {
                    if let Some(w) = &mut self.world {
                        w.remove_actor(i);
                    }
                }
                Act::Flag(f) => {
                    if f == "got_starter" {
                        if let Some(w) = &mut self.world {
                            w.blocked.remove("Route1");
                        }
                    }
                    self.flags.insert(f);
                }
                Act::Warp { map, cell, facing } => {
                    if let Some(w) = &mut self.world {
                        w.enter(&self.data, &map, cell, facing)?;
                    }
                }
                Act::Save => {
                    self.saved = self.save_data();
                }
            }
        }
        Ok(false)
    }

    fn tick_start_menu(
        &mut self,
        pad: &Pad,
        menu: &mut MenuCursor,
    ) -> Result<Option<Scene>, String> {
        if let Some((_, dy)) = pad.dir_pressed() {
            menu.step(0, dy);
        }
        if pad.b_pressed || pad.start_pressed {
            return Ok(Some(Scene::World));
        }
        if !pad.a_pressed {
            return Ok(None);
        }
        self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
        let items = start_items(&self.flags);
        Ok(Some(
            match items.get(menu.index()).copied().unwrap_or("EXIT") {
                "POKéDEX" => Scene::Dex(Pokedex::new(&self.data, &self.dex)),
                "POKéMON" => Scene::Party(PartyMenu::new(&self.party)),
                "ITEM" => Scene::Bag(MenuCursor::list(self.bag.len() + 1).windowed(4)),
                "PLAYER" => {
                    let money = self.money;
                    self.say(
                        Dialogue::line(format!("NAME/{}", self.player_name))
                            .then(Break::Next, format!("MONEY/${money}")),
                    );
                    Scene::StartMenu(menu.clone())
                }
                "SAVE" => {
                    self.acts.push_back(Act::Save);
                    let saved = self.data.text("_GameSavedText");
                    self.acts.push_back(Act::Say(saved));
                    Scene::World
                }
                _ => Scene::World,
            },
        ))
    }

    /// The start menu with the cursor on `item` (or the top).
    fn start_menu_at(&self, item: &str) -> Scene {
        let items = start_items(&self.flags);
        let mut menu = MenuCursor::list(items.len()).wrapping();
        menu.select(items.iter().position(|i| *i == item).unwrap_or(0));
        Scene::StartMenu(menu)
    }

    /// The next evolution waiting after a battle, or back to the world.
    fn next_evolution(&mut self) -> Scene {
        while let Some(i) = self.evolutions.pop_front() {
            if let Some(into) = self
                .party
                .get(i)
                .filter(|m| !m.fainted())
                .and_then(|m| evolution::level_evolution(&self.data, m))
            {
                return Scene::Evolution(Box::new(Evolution::new(
                    &self.data,
                    &self.party,
                    i,
                    &into,
                )));
            }
        }
        Scene::World
    }

    /// Talking to a trainer: a fight if they have not been beaten, else what they say after.
    fn trainer_acts(&self, actor: usize) -> Option<Vec<Act>> {
        let w = self.world.as_ref()?;
        let a = w.actors.get(actor)?;
        let class = a.object.extra.first().filter(|c| c.starts_with("OPP_"))?;
        let party: usize = a.object.extra.get(1)?.parse().ok()?;
        let key = defeat_key(w.map_name(), a.index);
        let header = a.object.trainer.clone();
        let d = &self.data;
        let event_done = header
            .as_ref()
            .is_some_and(|h| self.flags.contains(&h.event));
        if self.defeated.contains(&key) || event_done {
            return Some(match header.and_then(|h| h.after_text) {
                Some(label) => vec![Act::Say(d.text(&label))],
                None => self.fallback_speech(&a.object.speech),
            });
        }
        let mut acts = match header.as_ref().and_then(|h| h.battle_text.clone()) {
            Some(label) => vec![Act::Say(d.text(&label))],
            None => self.fallback_speech(&a.object.speech),
        };
        acts.push(Act::Trainer(TrainerFight {
            class: class.clone(),
            party,
            key: Some(key),
            event: header.as_ref().map(|h| h.event.clone()),
            end_text: header
                .as_ref()
                .and_then(|h| h.end_text.as_ref())
                .map(|l| d.text(l)),
            win_text: None,
        }));
        Some(acts)
    }

    fn fallback_speech(&self, speech: &Speech) -> Vec<Act> {
        match speech {
            Speech::Text(label) => vec![Act::Say(self.data.text(label))],
            Speech::Script {
                fallback: Some(label),
                ..
            } => vec![Act::Say(self.data.text(label))],
            _ => Vec::new(),
        }
    }

    fn end_battle(&mut self, battle: &Battle, outcome: Outcome) -> Result<Scene, String> {
        for sp in &battle.seen {
            self.dex.see(sp);
        }
        let fight = self.fighting.take();
        match outcome {
            Outcome::Caught(mon) => {
                if !self.add_to_party(*mon) {
                    self.acts.push_back(Act::Say(
                        Dialogue::line("There's no room").then(Break::Next, "for it in the party."),
                    ));
                }
            }
            Outcome::Lost => {
                // Home again, healed, with half the money gone, as the original does before
                // any centre is visited.
                self.money /= 2;
                let data = &self.data;
                for m in &mut self.party {
                    m.heal(data);
                }
                if let Some(w) = &mut self.world {
                    w.enter(&self.data, "RedsHouse1F", (3, 6), Dir4::Up)?;
                }
                return Ok(Scene::World);
            }
            Outcome::Won => {
                self.money = (self.money + battle.money_won()).min(999_999);
                if let Some(f) = fight {
                    if let Some(key) = f.key {
                        self.defeated.insert(key);
                    }
                    if let Some(event) = f.event {
                        self.flags.insert(event);
                    }
                }
            }
            Outcome::Ran => {}
        }
        // Creatures that levelled up evolve now, one after another.
        self.evolutions = battle.levelled.iter().copied().collect();
        Ok(self.next_evolution())
    }

    /// Whether this frame shows the overworld: walking, reading, the start menu and bag over
    /// it, and the flashes into a battle. The voxel view draws the world in 3D for these and
    /// the rest of the frame with [`Session::draw_overlay`].
    pub fn shows_world(&self) -> bool {
        self.world.is_some()
            && matches!(
                self.scene,
                Scene::World | Scene::StartMenu(_) | Scene::Transition { .. } | Scene::Bag(_)
            )
    }

    /// Draws one frame onto `frame` (a 160x144 canvas).
    pub fn draw(&mut self, frame: &mut CanvasFrame, tex: &mut Textures) -> Result<(), String> {
        self.draw_with(frame, tex, true)
    }

    /// Draws everything but the map and its people, as an overlay frame
    /// (`CanvasFrame::overlay`): text boxes, menus and the flashes into a battle, for the
    /// voxel view to put over its 3D world. Scenes that do not show the world draw whole.
    pub fn draw_overlay(
        &mut self,
        frame: &mut CanvasFrame,
        tex: &mut Textures,
    ) -> Result<(), String> {
        frame.overlay = self.shows_world();
        self.draw_with(frame, tex, !frame.overlay)
    }

    fn draw_with(
        &mut self,
        frame: &mut CanvasFrame,
        tex: &mut Textures,
        world: bool,
    ) -> Result<(), String> {
        let palette = self.palette();
        frame.clear = crate::gfx::linear(palette[0]);
        let ink = Ink::new(tex, &self.data.content, &self.data.font, &palette)?;
        let draw_world =
            |w: &Overworld, frame: &mut CanvasFrame, tex: &mut Textures| -> Result<(), String> {
                if world {
                    w.draw(frame, tex, &self.data, &palette)?;
                }
                Ok(())
            };
        match &self.scene {
            Scene::Title { menu, has_save } => {
                ink.rect(frame, 0, 0, SCREEN_W, SCREEN_H, 0);
                ink.text(frame, "EUCALYPTUS", 5, 3);
                ink.text(frame, "pokered data pack", 1, 5);
                ink.frame_box(frame, 0, 8, 14, if *has_save { 13 } else { 11 });
                let mut row = 10;
                if *has_save {
                    ink.text(frame, "CONTINUE", 2, row);
                    row += 2;
                }
                ink.text(frame, "NEW GAME", 2, row);
                ink.cursor(frame, 1, 10 + menu.index() as i32 * 2);
            }
            Scene::World | Scene::StartMenu(_) | Scene::Transition { .. } => {
                if let Some(w) = &self.world {
                    draw_world(w, frame, tex)?;
                }
                if let Scene::StartMenu(menu) = &self.scene {
                    let items = start_items(&self.flags);
                    let n = items.len() as i32;
                    ink.frame_box(frame, 10, 0, 19, n * 2 + 1);
                    for (i, item) in items.iter().enumerate() {
                        let label = if *item == "PLAYER" {
                            self.player_name.clone()
                        } else {
                            (*item).to_string()
                        };
                        ink.text(frame, &label, 12, 2 + i as i32 * 2);
                    }
                    ink.cursor(frame, 11, 2 + menu.index() as i32 * 2);
                }
                if let Scene::Transition { ticks, .. } = &self.scene {
                    // Flashes, then black bars closing in.
                    if *ticks > 20 && (ticks / 4) % 2 == 0 {
                        ink.rect(frame, 0, 0, SCREEN_W, SCREEN_H, 3);
                    } else if *ticks <= 20 {
                        let h = (20 - ticks) * 4;
                        ink.rect(frame, 0, 0, SCREEN_W, h, 3);
                        ink.rect(frame, 0, (SCREEN_H - h) as i32, SCREEN_W, h, 3);
                    }
                }
            }
            Scene::Battle(battle) => {
                ink.rect(frame, 0, 0, SCREEN_W, SCREEN_H, 0);
                battle.draw(frame, &ink, tex, &self.data, &self.party, &self.bag)?;
            }
            Scene::Party(menu) => {
                menu.draw(frame, &ink, tex, &self.data, &self.party, &self.player_name)?;
            }
            Scene::Dex(dex) => dex.draw(frame, &ink, tex, &self.data, &self.dex)?,
            Scene::Evolution(evo) => evo.draw(frame, &ink, tex, &self.data, &self.party)?,
            Scene::Learn(learner) => {
                if let Some(w) = &self.world {
                    w.draw(frame, tex, &self.data, &palette)?;
                }
                learner.draw(frame, &ink, &self.data, &self.party);
            }
            Scene::Bag(menu) => {
                if let Some(w) = &self.world {
                    draw_world(w, frame, tex)?;
                }
                ink.frame_box(frame, 4, 2, 19, 12);
                for (row, i) in menu.visible().enumerate() {
                    let y = 4 + row as i32 * 2;
                    match self.bag.get(i) {
                        Some((id, n)) => {
                            ink.text(frame, &self.data.item_name(id), 6, y);
                            ink.text(frame, &format!("*{n:>2}"), 15, y + 1);
                        }
                        None => ink.text(frame, "CANCEL", 6, y),
                    }
                }
                ink.cursor(frame, 5, 4 + menu.visible_index() as i32 * 2);
            }
        }
        if let Some(tb) = &self.text {
            Overworld::draw_text_box(frame, &ink, tb.rows(), tb.waiting());
        }
        if let Some(q) = &self.question {
            ink.frame_box(frame, 14, 7, 19, 11);
            ink.text(frame, "YES", 16, 8);
            ink.text(frame, "NO", 16, 10);
            ink.cursor(frame, 15, 8 + q.menu.index() as i32 * 2);
        }
        Ok(())
    }

    /// The palette for this frame: the map's, or grey at the title.
    pub fn palette(&self) -> Palette {
        match (&self.scene, &self.world) {
            (Scene::Title { .. }, _) | (_, None) => self.data.palette("PAL_ROUTE"),
            (_, Some(w)) => self.data.map_palette(&w.map.data, w.last_outdoor_index),
        }
    }
}

fn give_item(bag: &mut Vec<(String, u32)>, item: &str, count: u32) {
    match bag.iter_mut().find(|(id, _)| id == item) {
        Some(entry) => entry.1 = (entry.1 + count).min(99),
        None => bag.push((item.to_string(), count)),
    }
}

fn title_case(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
