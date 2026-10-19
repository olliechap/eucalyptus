//! A play session: the title and intro, the overworld and battles, text boxes, the start
//! menu, the party and bag, shops and PCs, the story's scripts, and saves. It runs on the
//! fixed tick from a [`Pad`], with no window, so tests and bots drive it as the player does;
//! [`Session::draw`] draws a frame. The script runner is in [`crate::story`].

use std::collections::{BTreeSet, VecDeque};

use euc_gameplay::grid::{Cell, Dir4};
use euc_math::{Rng, StreamId};
use euc_narrative::dialogue::{Break, Dialogue, TextBox};
use euc_renderer::{CanvasFrame, CanvasQuad};
use euc_ui::MenuCursor;
use serde::{Deserialize, Serialize};

use crate::battle::{Battle, Outcome, PlayerSide};
use crate::data::GameData;
use crate::dex::{DexMarks, Pokedex};
use crate::evolution::{self, Evolution};
use crate::gfx::{Ink, Palette, Textures, SCREEN_H, SCREEN_W, WIDE_W};
use crate::input::Pad;
use crate::learn::{draw_yes_no, Learner};
use crate::menus::{Card, Intro, Mart, Options, OptionsMenu, Pc, PcSide, UseOn, BOXES};
use crate::mon::Mon;
use crate::overworld::{Overworld, WorldEvent};
use crate::pack::paths;
use crate::party::PartyMenu;
use crate::script::{Scripts, Step};
use crate::sound::{sfx, SoundCue};
use crate::text_box_params;

/// Cues kept for a game that does not take them (bots, tests).
const SOUNDS_KEPT: usize = 64;

/// The save format this build writes. Version 1 saves (the slice's) still load.
pub const SAVE_VERSION: u32 = 2;

/// Where a new game starts: upstairs at home.
pub const START_MAP: &str = "RedsHouse2F";
pub const START_CELL: Cell = (3, 6);

/// Where a blackout returns to before any centre has been used.
pub const HOME_TOWN: &str = "PalletTown";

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
    /// The PC's creature boxes, the box in use, and its item storage.
    #[serde(default)]
    pub boxes: Vec<Vec<Mon>>,
    #[serde(default)]
    pub current_box: usize,
    #[serde(default)]
    pub pc_items: Vec<(String, u32)>,
    #[serde(default)]
    pub badges: Vec<String>,
    /// The town a blackout returns to.
    #[serde(default)]
    pub blackout: String,
    /// Steps of repel left.
    #[serde(default)]
    pub repel: u32,
    #[serde(default)]
    pub options: Options,
    /// Ticks played.
    #[serde(default)]
    pub play_ticks: u64,
}

/// Something the session does, in order: the story's steps and what they come down to.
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
    /// A script's step (see [`crate::script`]).
    Step(Step),
    /// Waits for every scripted walk to finish.
    WaitWalks,
    /// Waits this many ticks.
    Wait(u32),
    /// The healing machine at a centre runs for this many ticks.
    Machine(u32),
    /// Opens the party list to use this item on a creature.
    UseOn(String),
}

/// A trainer battle to start, and what to record when the player wins.
#[derive(Clone, Debug, Default, PartialEq)]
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
    /// The story goes on if the player loses (healed, no blacking out).
    pub lose_ok: bool,
}

/// The key a beaten map trainer is recorded under.
pub fn defeat_key(map: &str, object: usize) -> String {
    format!("{map}:{object}")
}

pub(crate) enum Scene {
    Title {
        menu: MenuCursor,
        has_save: bool,
    },
    Intro(Box<Intro>),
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
    Options(OptionsMenu),
    Card,
    Mart(Box<Mart>),
    Pc(Box<Pc>),
    UseOn(UseOn),
}

/// A yes/no question waiting for an answer.
pub(crate) struct Question {
    pub(crate) menu: MenuCursor,
    pub(crate) yes: Vec<Act>,
    pub(crate) no: Vec<Act>,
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
    pub(crate) scene: Scene,
    pub(crate) text: Option<TextBox>,
    /// The rows of the last text, kept on screen while a question is asked.
    pub(crate) held: Vec<String>,
    pub(crate) acts: VecDeque<Act>,
    pub(crate) question: Option<Question>,
    pub(crate) rng: Rng,
    seed: u64,
    /// A save the start menu's SAVE wrote, for the game to store.
    pub saved: Option<SaveData>,
    /// Battles fought, for checks.
    pub battles: u32,
    pending_save: Option<SaveData>,
    pub(crate) sounds: Vec<SoundCue>,
    /// Trainers beaten, as `Map:object index` ([`defeat_key`]).
    pub defeated: BTreeSet<String>,
    /// Species seen and caught.
    pub dex: DexMarks,
    /// The player's ID number, given to the creatures they catch.
    pub player_id: u32,
    /// The trainer battle under way, to record when won.
    pub(crate) fighting: Option<TrainerFight>,
    /// Party creatures to evolve after the battle, in order.
    evolutions: VecDeque<usize>,
    /// The PC's boxes of creatures, the box in use, and the player's stored items.
    pub boxes: Vec<Vec<Mon>>,
    pub current_box: usize,
    pub pc_items: Vec<(String, u32)>,
    /// Badges won, by item constant (`BOULDERBADGE`).
    pub badges: Vec<String>,
    /// The town a blackout (or an escape rope) returns to.
    pub blackout: String,
    /// Steps of repel left.
    pub repel: u32,
    pub options: Options,
    /// Set when the options change, for the game to store them in the player's settings.
    pub options_changed: bool,
    /// Ticks played.
    pub play_ticks: u64,
    /// The story's scripts.
    pub scripts: Scripts,
    /// What went wrong that did not stop play (a script file that did not read).
    pub warnings: Vec<String>,
    /// The map whose entry scripts have run.
    pub(crate) entered: String,
    /// The person being talked to (an object index), for a script's shop and the like.
    pub(crate) talking: Option<usize>,
    /// What `{STRING}` in a text shows: the last item or creature given.
    pub(crate) string: String,
    /// A song a script plays over the map's.
    pub music: Option<String>,
    /// The healing machine's ticks left, while it runs.
    pub(crate) machine: u32,
    /// Where a script put a person before showing them: object index, cell and facing.
    pub(crate) placed: Option<(usize, Cell, Dir4)>,
}

/// The start menu's items; POKéDEX shows once the story's `EVENT_GOT_POKEDEX` is set.
fn start_items(flags: &BTreeSet<String>) -> Vec<&'static str> {
    let mut items = vec!["POKéMON", "ITEM", "PLAYER", "SAVE", "OPTION", "EXIT"];
    if flags.contains("EVENT_GOT_POKEDEX") {
        items.insert(0, "POKéDEX");
    }
    items
}

/// Moves every quad from `from` on by `dx` pixels: a 160-pixel layout put on a wider screen.
pub(crate) fn shift(frame: &mut CanvasFrame, from: usize, dx: i32) {
    if dx != 0 {
        for q in &mut frame.quads[from..] {
            q.dst[0] += dx;
        }
    }
}

impl Session {
    /// A session at the title, with `save` to continue from when there is one.
    pub fn new(data: GameData, save: Option<SaveData>, seed: u64) -> Self {
        let has_save = save.is_some();
        let mut warnings = Vec::new();
        let scripts = Scripts::builtin().unwrap_or_else(|e| {
            warnings.push(e);
            Scripts::default()
        });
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
            held: Vec::new(),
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
            boxes: vec![Vec::new(); BOXES],
            current_box: 0,
            pc_items: vec![("POTION".into(), 1)],
            badges: Vec::new(),
            blackout: HOME_TOWN.into(),
            repel: 0,
            options: Options::default(),
            options_changed: false,
            play_ticks: 0,
            scripts,
            warnings,
            entered: String::new(),
            talking: None,
            string: String::new(),
            music: None,
            machine: 0,
            placed: None,
        };
        s.player_id = s.rng.range_u32(0..65536);
        if let Some(save) = save {
            s.options = save.options.clone();
            s.pending_save = Some(save);
        }
        s
    }

    /// Starts a new game at once with the names as they are, skipping the title and intro
    /// (for tests and bots).
    pub fn new_game(&mut self) -> Result<(), String> {
        self.party.clear();
        self.bag.clear();
        self.flags.clear();
        self.defeated.clear();
        self.dex = DexMarks::default();
        self.boxes = vec![Vec::new(); BOXES];
        self.current_box = 0;
        self.pc_items = vec![("POTION".into(), 1)];
        self.badges.clear();
        self.blackout = HOME_TOWN.into();
        self.repel = 0;
        self.money = 3000;
        self.acts.clear();
        self.music = None;
        let mut w = Overworld::new(&self.data, START_MAP, START_CELL, Dir4::Up, self.seed)?;
        // Home's palette and LAST_MAP warps lead to town.
        if let Ok(town) = self.data.map(HOME_TOWN) {
            w.last_outdoor = town.data.name.clone();
            w.last_outdoor_index = town.data.index;
        }
        self.entered = w.map_name().to_string();
        self.world = Some(w);
        self.scene = Scene::World;
        self.apply_options();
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
        if save.version < 2 {
            // The slice's own flags, by their event names.
            for (old, new) in [
                ("got_starter", "EVENT_GOT_STARTER"),
                ("got_pokedex", "EVENT_GOT_POKEDEX"),
            ] {
                if self.flags.remove(old) {
                    self.flags.insert(new.into());
                }
            }
        }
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
        self.boxes = save.boxes;
        self.boxes.resize(BOXES, Vec::new());
        self.current_box = save.current_box.min(BOXES - 1);
        self.pc_items = save.pc_items;
        self.badges = save.badges;
        self.blackout = if save.blackout.is_empty() {
            HOME_TOWN.into()
        } else {
            save.blackout
        };
        self.repel = save.repel;
        self.options = save.options;
        self.options_changed = true;
        self.play_ticks = save.play_ticks;
        self.entered = w.map_name().to_string();
        self.world = Some(w);
        self.scene = Scene::World;
        self.apply_options();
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
            boxes: self.boxes.clone(),
            current_box: self.current_box,
            pc_items: self.pc_items.clone(),
            badges: self.badges.clone(),
            blackout: self.blackout.clone(),
            repel: self.repel,
            options: self.options.clone(),
            play_ticks: self.play_ticks,
        })
    }

    /// The screen's width: 256 in the widescreen view, 160 in the classic one.
    pub fn screen_w(&self) -> u32 {
        if self.options.widescreen {
            WIDE_W
        } else {
            SCREEN_W
        }
    }

    /// The screen's size in pixels.
    pub fn screen_size(&self) -> (u32, u32) {
        (self.screen_w(), SCREEN_H)
    }

    /// Puts the options in force: the text speed, running and the view's width.
    pub fn apply_options(&mut self) {
        crate::set_text_speed(self.options.text_speed.ticks());
        let w = self.screen_w() as i32;
        if let Some(world) = &mut self.world {
            world.run = self.options.run;
            world.view_w = w;
        }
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
    /// the fight's key is recorded and its event flag set; when they lose, they black out
    /// (unless the fight goes on either way).
    pub fn start_trainer_battle(&mut self, fight: TrainerFight) -> Result<(), String> {
        let seed = self.rng.next_u64();
        let mut battle = Battle::trainer(
            &self.data,
            &fight.class,
            fight.party,
            &self.party,
            &self.rival_name,
            seed,
        )?
        .with_end_text(fight.end_text.clone().map(|d| self.fill(d)))
        .with_win_text(fight.win_text.clone().map(|d| self.fill(d)));
        battle.lose_ok = fight.lose_ok;
        self.start_battle(battle);
        self.fighting = Some(fight);
        Ok(())
    }

    fn start_battle(&mut self, mut battle: Battle) {
        battle.shift = self.options.shift;
        battle.animate = self.options.animation;
        self.battles += 1;
        self.scene = Scene::Transition {
            ticks: 40,
            battle: Box::new(battle),
        };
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
    /// marking it caught. When the party is full it goes to the PC's box in use; returns
    /// false when that is full too.
    pub fn add_to_party(&mut self, mut mon: Mon) -> bool {
        self.dex.catch(&mon.species);
        if mon.ot.is_empty() {
            mon.ot = self.player_name.clone();
            mon.ot_id = self.player_id;
        }
        if self.party.len() < 6 {
            self.party.push(mon);
            return true;
        }
        let b = &mut self.boxes[self.current_box.min(BOXES - 1)];
        if b.len() < crate::menus::BOX_SIZE {
            b.push(mon);
            return true;
        }
        false
    }

    /// The kind of the battle under way, for its music.
    pub fn battle_kind(&self) -> Option<crate::sound::BattleKind> {
        match &self.scene {
            Scene::Battle(b) | Scene::Transition { battle: b, .. } => Some(b.kind()),
            _ => None,
        }
    }

    /// The battle under way, for bots and tests.
    pub fn battle(&self) -> Option<&Battle> {
        match &self.scene {
            Scene::Battle(b) => Some(b),
            _ => None,
        }
    }

    pub fn in_battle(&self) -> bool {
        matches!(self.scene, Scene::Battle(_) | Scene::Transition { .. })
    }

    /// The scene showing, by name (`world`, `battle`, `party`, `dex`, `mart`, `pc` and so
    /// on), for bots and tests.
    pub fn scene_name(&self) -> &'static str {
        match self.scene {
            Scene::Title { .. } => "title",
            Scene::Intro(_) => "intro",
            Scene::World => "world",
            Scene::Transition { .. } => "transition",
            Scene::Battle(_) => "battle",
            Scene::StartMenu(_) => "start-menu",
            Scene::Party(_) => "party",
            Scene::Bag(_) => "bag",
            Scene::Dex(_) => "dex",
            Scene::Evolution(_) => "evolution",
            Scene::Learn(_) => "learn",
            Scene::Options(_) => "options",
            Scene::Card => "card",
            Scene::Mart(_) => "mart",
            Scene::Pc(_) => "pc",
            Scene::UseOn(_) => "use-on",
        }
    }

    /// The intro while it plays, for bots and tests.
    pub fn intro(&self) -> Option<&Intro> {
        match &self.scene {
            Scene::Intro(i) => Some(i),
            _ => None,
        }
    }

    /// The shop while it is open, for bots and tests.
    pub fn mart(&self) -> Option<&Mart> {
        match &self.scene {
            Scene::Mart(m) => Some(m),
            _ => None,
        }
    }

    /// The PC while it is on, for bots and tests.
    pub fn pc(&self) -> Option<&Pc> {
        match &self.scene {
            Scene::Pc(p) => Some(p),
            _ => None,
        }
    }

    /// The options screen's row while it is open.
    pub fn options_row(&self) -> Option<usize> {
        match &self.scene {
            Scene::Options(m) => Some(m.row()),
            _ => None,
        }
    }

    /// The bag's cursor while it is open, and the party list's when using an item.
    pub fn bag_cursor(&self) -> Option<usize> {
        match &self.scene {
            Scene::Bag(m) => Some(m.index()),
            Scene::UseOn(u) => Some(u.index()),
            _ => None,
        }
    }

    /// Whether the move-learning screen waits for an answer, for bots and tests.
    pub fn learner_waiting(&self) -> bool {
        matches!(&self.scene, Scene::Learn(l) if l.awaiting())
            || self.battle().is_some_and(|b| b.learner_waiting())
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

    /// Whether the player is free to walk: no text, menu, script or battle.
    pub fn walking(&self) -> bool {
        matches!(self.scene, Scene::World)
            && self.text.is_none()
            && self.acts.is_empty()
            && self.question.is_none()
    }

    /// The next few queued acts, for working out why a bot is stuck.
    pub fn pending(&self) -> String {
        format!("{:?}", self.acts.iter().take(3).collect::<Vec<_>>())
    }

    /// Whether a script (or anything queued) is running.
    pub fn scripted(&self) -> bool {
        !self.acts.is_empty()
    }

    /// The rows of the open text box, for tests and bots.
    pub fn text_rows(&self) -> Option<&[String]> {
        self.text.as_ref().map(|t| t.rows())
    }

    /// Whether a yes/no question is open, and its cursor.
    pub fn asking(&self) -> bool {
        self.question.is_some()
    }

    pub fn question_cursor(&self) -> Option<usize> {
        self.question.as_ref().map(|q| q.menu.index())
    }

    pub(crate) fn fill(&self, d: Dialogue) -> Dialogue {
        let (p, r, s) = (
            self.player_name.clone(),
            self.rival_name.clone(),
            self.string.clone(),
        );
        d.fill(move |k| match k {
            "PLAYER" => Some(p.clone()),
            "RIVAL" => Some(r.clone()),
            "STRING" => Some(s.clone()),
            _ => None,
        })
    }

    pub(crate) fn say(&mut self, d: Dialogue) {
        let d = self.fill(d);
        self.held.clear();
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
        self.play_ticks += 1;
        if self.machine > 0 {
            self.machine -= 1;
        }
        // Text first: everything waits for the box.
        if let Some(tb) = &mut self.text {
            if tb.waiting() && (pad.a_pressed || pad.b_pressed) {
                self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
            }
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                // The press that closed the box does nothing else (it would talk again).
                self.held = tb.rows().to_vec();
                self.text = None;
            } else if let (Some(w), Scene::World) = (&mut self.world, &self.scene) {
                // People keep walking while the player reads.
                w.tick(&self.data, pad, true)?;
            }
            return Ok(());
        }
        if let Some(q) = &mut self.question {
            if let Some((_, dy)) = pad.dir_pressed() {
                q.menu.step(0, dy);
            }
            if pad.a_pressed || pad.b_pressed {
                self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
                let yes = pad.a_pressed && q.menu.index() == 0;
                if let Some(q) = self.question.take() {
                    let branch = if yes { q.yes } else { q.no };
                    for act in branch.into_iter().rev() {
                        self.acts.push_front(act);
                    }
                }
                self.held.clear();
            }
            return Ok(());
        }
        self.held.clear();
        if matches!(self.scene, Scene::World) && self.run_acts()? {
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
                        _ => self.scene = Scene::Intro(Box::new(Intro::new(&self.data))),
                    }
                    return Ok(());
                }
                Scene::Title { menu, has_save }
            }
            Scene::Intro(mut intro) => {
                if intro.tick(pad) {
                    self.player_name = intro.player.clone();
                    self.rival_name = intro.rival.clone();
                    self.new_game()?;
                    return Ok(());
                }
                Scene::Intro(intro)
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
            Scene::Bag(menu) => self.tick_bag(pad, menu),
            Scene::UseOn(mut pick) => match pick.tick(pad) {
                None => Scene::UseOn(pick),
                Some(None) => {
                    let mut menu = MenuCursor::list(self.bag.len() + 1).windowed(4);
                    if let Some(i) = self.bag.iter().position(|(id, _)| *id == pick.item) {
                        menu.select(i);
                    }
                    Scene::Bag(menu)
                }
                Some(Some(i)) => {
                    self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
                    self.use_item_on(&pick.item, i)
                }
            },
            Scene::Options(mut menu) => {
                let before = self.options.clone();
                let done = menu.tick(pad, &mut self.options);
                if self.options != before {
                    self.options_changed = true;
                    self.apply_options();
                }
                if done {
                    self.start_menu_at("OPTION")
                } else {
                    Scene::Options(menu)
                }
            }
            Scene::Card => {
                if pad.a_pressed || pad.b_pressed || pad.start_pressed {
                    self.start_menu_at("PLAYER")
                } else {
                    Scene::Card
                }
            }
            Scene::Mart(mut mart) => {
                if mart.tick(pad, &self.data, &mut self.bag, &mut self.money) {
                    Scene::World
                } else {
                    Scene::Mart(mart)
                }
            }
            Scene::Pc(mut pc) => {
                let mut side = PcSide {
                    party: &mut self.party,
                    boxes: &mut self.boxes,
                    current_box: &mut self.current_box,
                    bag: &mut self.bag,
                    items: &mut self.pc_items,
                    met_bill: self.flags.contains("EVENT_MET_BILL"),
                    player: &self.player_name,
                };
                if pc.tick(pad, &self.data, &mut side) {
                    Scene::World
                } else {
                    Scene::Pc(pc)
                }
            }
        };
        Ok(())
    }

    fn tick_world(&mut self, pad: &Pad) -> Result<(), String> {
        self.scene = Scene::World;
        let stops = self.stop_cells();
        let Some(w) = &mut self.world else {
            return Ok(());
        };
        w.stops = stops;
        let before = w.player.cell;
        let event = w.tick(&self.data, pad, false)?;
        if w.player.cell != before {
            self.steps += 1;
        }
        let Some(event) = event else {
            return Ok(());
        };
        if matches!(event, WorldEvent::Step | WorldEvent::Stepped { .. }) && self.repel > 0 {
            self.repel -= 1;
            if self.repel == 0 {
                self.acts
                    .push_back(Act::Say(self.data.text("_RepelWoreOffText")));
            }
        }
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
                self.talking = None;
                let acts = self.speech_acts(&speech, &text_id, None);
                self.acts.extend(acts);
            }
            WorldEvent::Hidden { index } => {
                let acts = self.hidden_acts(index);
                self.acts.extend(acts);
            }
            WorldEvent::Encounter { species, level } => {
                let lead = self.party.iter().find(|m| !m.fainted()).map(|m| m.level);
                // A repel keeps away wild creatures weaker than the lead.
                let repelled = self.repel > 0 && lead.is_some_and(|l| level < l);
                if lead.is_some() && !repelled {
                    if let Some(sp) = self.data.species(&species).cloned() {
                        let enemy = Mon::new(&self.data, &sp, level, &mut self.rng);
                        let seed = self.rng.next_u64();
                        let battle = Battle::wild(&self.data, enemy, &self.party, seed);
                        self.start_battle(battle);
                    }
                }
            }
            WorldEvent::Entered { .. } => self.entered_map(),
            WorldEvent::Stepped { cell } => self.stepped(cell),
            WorldEvent::Blocked { .. } | WorldEvent::Step => {}
        }
        Ok(())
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
                "PLAYER" => Scene::Card,
                "OPTION" => Scene::Options(OptionsMenu::new()),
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

    fn end_battle(&mut self, battle: &Battle, outcome: Outcome) -> Result<Scene, String> {
        for sp in &battle.seen {
            self.dex.see(sp);
        }
        let fight = self.fighting.take();
        match outcome {
            Outcome::Caught(mon) => {
                let party_full = self.party.len() >= 6;
                if !self.add_to_party(*mon) {
                    self.acts.push_back(Act::Say(
                        Dialogue::line("There's no room").then(Break::Next, "for it anywhere."),
                    ));
                } else if party_full {
                    self.acts.push_back(Act::Say(
                        Dialogue::line("It was sent to").then(Break::Next, "the PC's box."),
                    ));
                }
            }
            Outcome::Lost => {
                let data = &self.data;
                for m in &mut self.party {
                    m.heal(data);
                }
                if fight.as_ref().is_some_and(|f| f.lose_ok) {
                    // The story goes on: the first rival battle can be lost.
                    return Ok(Scene::World);
                }
                self.black_out()?;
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

    /// Blacking out: half the money gone, the party healed, and back to the town of the last
    /// centre used (or home), in front of where the original's fly lands. Any script stops.
    pub fn black_out(&mut self) -> Result<(), String> {
        self.acts.clear();
        self.question = None;
        self.music = None;
        self.money /= 2;
        let data = &self.data;
        for m in &mut self.party {
            m.heal(data);
        }
        let town = self.blackout.clone();
        let cell = self.data.fly_warp(&town).unwrap_or((5, 6));
        if let Some(w) = &mut self.world {
            w.enter(&self.data, &town, cell, Dir4::Down)?;
        }
        self.entered = town;
        Ok(())
    }

    /// Whether this frame shows the overworld: walking, reading, the start menu, bag, shop and
    /// PC over it, and the flashes into a battle. The voxel view draws the world in 3D for
    /// these and the rest of the frame with [`Session::draw_overlay`].
    pub fn shows_world(&self) -> bool {
        self.world.is_some()
            && matches!(
                self.scene,
                Scene::World
                    | Scene::StartMenu(_)
                    | Scene::Transition { .. }
                    | Scene::Bag(_)
                    | Scene::Mart(_)
                    | Scene::Pc(_)
            )
    }

    /// Draws one frame onto `frame` (a canvas of [`Session::screen_size`]).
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
        let sw = frame.width as i32;
        let cols = sw / 8;
        // Full-screen layouts are centred; menus over the map keep to the right edge.
        let centre = (sw - SCREEN_W as i32) / 2;
        let right = sw - SCREEN_W as i32;
        let draw_world =
            |w: &Overworld, frame: &mut CanvasFrame, tex: &mut Textures| -> Result<(), String> {
                if world {
                    w.draw(frame, tex, &self.data, &palette)?;
                }
                Ok(())
            };
        let fill = |frame: &mut CanvasFrame| ink.rect(frame, 0, 0, sw as u32, SCREEN_H, 0);
        match &self.scene {
            Scene::Title { menu, has_save } => {
                fill(frame);
                let mark = frame.quads.len();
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
                shift(frame, mark, centre);
            }
            Scene::Intro(intro) => {
                fill(frame);
                let mark = frame.quads.len();
                intro.draw(frame, &ink, tex, &self.data, &grey(&self.data))?;
                shift(frame, mark, centre);
            }
            Scene::World
            | Scene::StartMenu(_)
            | Scene::Transition { .. }
            | Scene::Bag(_)
            | Scene::Mart(_)
            | Scene::Pc(_) => {
                if let Some(w) = &self.world {
                    draw_world(w, frame, tex)?;
                    if self.machine > 0 {
                        self.draw_machine(frame, tex, w, &palette)?;
                    }
                }
                let mark = frame.quads.len();
                match &self.scene {
                    Scene::StartMenu(menu) => {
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
                        shift(frame, mark, right);
                    }
                    Scene::Bag(menu) => {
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
                        shift(frame, mark, right);
                    }
                    Scene::Mart(mart) => {
                        mart.draw(frame, &ink, &self.data, &self.bag, self.money);
                        shift(frame, mark, centre);
                    }
                    Scene::Pc(pc) => {
                        // The PC draws from a copy of what it shows.
                        let (mut party, mut boxes, mut bag, mut items) = (
                            self.party.clone(),
                            self.boxes.clone(),
                            self.bag.clone(),
                            self.pc_items.clone(),
                        );
                        let mut current = self.current_box;
                        let side = PcSide {
                            party: &mut party,
                            boxes: &mut boxes,
                            current_box: &mut current,
                            bag: &mut bag,
                            items: &mut items,
                            met_bill: self.flags.contains("EVENT_MET_BILL"),
                            player: &self.player_name,
                        };
                        pc.draw(frame, &ink, &self.data, &side);
                        shift(frame, mark, centre);
                    }
                    Scene::Transition { ticks, .. } => {
                        // Flashes, then black bars closing in.
                        let w = sw as u32;
                        if *ticks > 20 && (ticks / 4) % 2 == 0 {
                            ink.rect(frame, 0, 0, w, SCREEN_H, 3);
                        } else if *ticks <= 20 {
                            let h = (20 - ticks) * 4;
                            ink.rect(frame, 0, 0, w, h, 3);
                            ink.rect(frame, 0, (SCREEN_H - h) as i32, w, h, 3);
                        }
                    }
                    _ => {}
                }
            }
            Scene::Battle(battle) => {
                fill(frame);
                let mark = frame.quads.len();
                battle.draw(frame, &ink, tex, &self.data, &self.party, &self.bag)?;
                shift(frame, mark, centre);
            }
            Scene::Party(menu) => {
                fill(frame);
                let mark = frame.quads.len();
                menu.draw(frame, &ink, tex, &self.data, &self.party, &self.player_name)?;
                shift(frame, mark, centre);
            }
            Scene::UseOn(pick) => {
                fill(frame);
                let mark = frame.quads.len();
                pick.draw(frame, &ink, &self.data, &self.party);
                shift(frame, mark, centre);
            }
            Scene::Dex(dex) => {
                fill(frame);
                let mark = frame.quads.len();
                dex.draw(frame, &ink, tex, &self.data, &self.dex)?;
                shift(frame, mark, centre);
            }
            Scene::Evolution(evo) => {
                fill(frame);
                let mark = frame.quads.len();
                evo.draw(frame, &ink, tex, &self.data, &self.party)?;
                shift(frame, mark, centre);
            }
            Scene::Learn(learner) => {
                if let Some(w) = &self.world {
                    w.draw(frame, tex, &self.data, &palette)?;
                }
                let mark = frame.quads.len();
                learner.draw(frame, &ink, &self.data, &self.party);
                shift(frame, mark, centre);
            }
            Scene::Options(menu) => {
                fill(frame);
                let mark = frame.quads.len();
                menu.draw(frame, &ink, &self.options);
                shift(frame, mark, centre);
            }
            Scene::Card => {
                fill(frame);
                let mark = frame.quads.len();
                Card::draw(
                    frame,
                    &ink,
                    tex,
                    &self.data,
                    &grey(&self.data),
                    &self.player_name,
                    self.money,
                    self.dex.caught.len(),
                    self.play_ticks,
                    &self.badges,
                )?;
                shift(frame, mark, centre);
            }
        }
        if let Some(tb) = &self.text {
            Overworld::draw_text_box(frame, &ink, tb.rows(), tb.waiting(), cols);
        }
        if let Some(q) = &self.question {
            if !self.held.is_empty() {
                Overworld::draw_text_box(frame, &ink, &self.held, false, cols);
            }
            let mark = frame.quads.len();
            draw_yes_no(frame, &ink, &q.menu);
            shift(frame, mark, right);
        }
        Ok(())
    }

    /// The healing machine's balls, one per party creature, flashing as it runs.
    fn draw_machine(
        &self,
        frame: &mut CanvasFrame,
        tex: &mut Textures,
        w: &Overworld,
        palette: &Palette,
    ) -> Result<(), String> {
        if !self.data.content.exists(paths::HEAL_MACHINE) {
            return Ok(());
        }
        // The machine stands left of the nurse, behind the counter.
        let Some(nurse) = w.actors.iter().find(|a| a.object.sprite == "nurse") else {
            return Ok(());
        };
        let (x, y) = w.screen_pos((nurse.object.x - 2, nurse.object.y));
        let t = tex.get(&self.data.content, paths::HEAL_MACHINE, palette, true)?;
        let shown = (self.party.len() as u32).min(6);
        let elapsed = MACHINE_TICKS.saturating_sub(self.machine);
        let placed = (elapsed / 8).min(shown);
        let flash = elapsed / 8 > shown && (self.machine / 6).is_multiple_of(2);
        for i in 0..placed {
            let (bx, by) = (x + 4 + (i as i32 % 2) * 8, y + 3 + (i as i32 / 2) * 4);
            let src = if flash { [0, 8, 8, 8] } else { [0, 0, 8, 8] };
            frame.push(CanvasQuad::new(t.id, src, [bx, by]));
        }
        Ok(())
    }

    /// The palette for this frame: the map's, or grey at the title.
    pub fn palette(&self) -> Palette {
        match (&self.scene, &self.world) {
            (Scene::Title { .. } | Scene::Intro(_), _) | (_, None) => {
                self.data.palette("PAL_ROUTE")
            }
            (_, Some(w)) => self.data.map_palette(&w.map.data, w.last_outdoor_index),
        }
    }
}

/// Ticks the healing machine runs (its jingle's length, about).
pub(crate) const MACHINE_TICKS: u32 = 150;

/// The plain greys pictures are drawn in on menu screens.
fn grey(data: &GameData) -> Palette {
    data.palette("PAL_MEWMON")
}
