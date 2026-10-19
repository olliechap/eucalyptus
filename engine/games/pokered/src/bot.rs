//! A bot that plays through the pad, as a player would: from the title and the naming screen
//! through the story to the Boulder Badge. It travels between maps by their warps and
//! connections, talks to people, fights with the move that hits hardest, heals at centres
//! and with potions, and trains in the grass when it needs levels. Tests run it headless;
//! `--bot-shots` takes screenshots at its marks.

use std::collections::{HashMap, VecDeque};

use euc_gameplay::grid::{Cell, Dir4};

use crate::battle::Battle;
use crate::input::{Held, Pad};
use crate::pack::flags;
use crate::session::Session;

/// A test on the session, for goals that wait for something and for screenshot watchers.
pub type Check = fn(&Session) -> bool;

/// One thing the bot sets out to do.
#[derive(Clone, Debug)]
pub enum Goal {
    /// Press a button once (A, B, Start or a direction) and let go.
    Tap(Tap),
    /// Open the start menu and pick the item with this label.
    Menu(&'static str),
    /// Press A every other tick for this many ticks.
    Mash(u32),
    /// Change the session directly (a test hook, not something a player can do).
    Setup(fn(&mut Session) -> Result<(), String>),
    /// Walk to `cell` on `map`. Done there, or as soon as the map changes.
    WalkTo { map: &'static str, cell: Cell },
    /// Walk to the nearest walkable cell in row 0 of the current map.
    WalkToTopRow,
    /// Hold a direction until the map changes or text opens.
    Step(Dir4),
    /// Turn to face a direction.
    Face(Dir4),
    /// Press A once.
    PressA,
    /// Press A through text and say yes to questions until the player can walk.
    ClearText,
    /// Walk back and forth on grass until a battle starts.
    FindBattle,
    /// Fight until the battle ends.
    Fight,
    /// Press B until the overworld shows (out of any screen or menu).
    BackToWorld,
    /// Wait this many ticks.
    Wait(u32),
    /// A named moment, for screenshots.
    Mark(&'static str),
    /// Go to `map` (by its warps and connections, from a neighbouring map) and, when given,
    /// the cell; text, scripts and battles on the way are played through.
    Travel {
        map: &'static str,
        cell: Option<Cell>,
    },
    /// Walk up to a person (by object constant) on the current map and talk to them.
    TalkTo(&'static str),
    /// Heal at the centre the player is in.
    Nurse,
    /// Play on (text, scripts, battles) until the check holds.
    Until(Check),
    /// Train in the grass of the current map until the lead reaches `level`, going to a
    /// centre by `to_centre` (map names) and back by `back` when the party is worn out.
    Grind {
        level: u32,
        to_centre: &'static [&'static str],
        back: &'static [&'static str],
    },
    /// In a shop: buy `count` of the item.
    Buy { item: &'static str, count: u32 },
    /// Walk towards a cell that starts a script; done once the script has started.
    Provoke(Cell),
}

/// A button for [`Goal::Tap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    A,
    B,
    Start,
    Dir(Dir4),
}

/// Screenshot watchers: a mark taken once its check has held for a moment.
pub type Watcher = (&'static str, Check, u32);

/// Ticks the story plan may take (an hour of play at the most).
pub const STORY_TICKS: u64 = 60 * 60 * 120;

/// The start of the story plan, to Route 1, then a wild battle there.
pub fn opening_plan() -> Vec<Goal> {
    let mut plan: Vec<Goal> = story_plan()
        .into_iter()
        .take_while(|g| !matches!(g, Goal::Mark("route1")))
        .collect();
    plan.extend([
        Goal::Mark("route1"),
        Goal::FindBattle,
        Goal::Wait(60),
        Goal::Mark("battle"),
        Goal::Fight,
        Goal::Mark("after-battle"),
    ]);
    plan
}

/// The demo from the title to the Boulder Badge.
pub fn story_plan() -> Vec<Goal> {
    use Goal::*;
    let mut plan = vec![
        Mark("title"),
        Tap(self::Tap::A),
        Until(|s| s.scene_name() == "world"),
        Wait(20),
        Mark("bedroom"),
        // The options: fast text, and the classic screen for a look.
        Menu("OPTION"),
        Wait(10),
        Tap(self::Tap::Dir(Dir4::Left)),
        Wait(10),
        Mark("options"),
        BackToWorld,
        Travel {
            map: "RedsHouse1F",
            cell: None,
        },
        Wait(20),
        TalkTo("REDSHOUSE1F_MOM"),
        ClearText,
        Travel {
            map: "PalletTown",
            cell: None,
        },
        Wait(30),
        Mark("pallet"),
        // North into the grass: the professor stops the player and walks them to his lab.
        Provoke((10, 1)),
        Until(|s| s.text_rows().is_some()),
        Wait(30),
        Mark("oak-stops"),
        Until(|s| s.world.as_ref().is_some_and(|w| w.map_name() == "OaksLab") && s.walking()),
        Mark("lab"),
        // The grass starter; the rival takes the fire one.
        WalkTo {
            map: "OaksLab",
            cell: (8, 4),
        },
        Face(Dir4::Up),
        PressA,
        Until(|s| s.asking()),
        Mark("choose"),
        ClearText,
        Mark("chosen"),
        // Leaving, the rival challenges the player.
        Travel {
            map: "OaksLab",
            cell: Some((5, 8)),
        },
        Until(|s| s.walking() && s.flags.contains("EVENT_BATTLED_RIVAL_IN_OAKS_LAB")),
        Travel {
            map: "PalletTown",
            cell: None,
        },
        Travel {
            map: "Route1",
            cell: None,
        },
        Mark("route1"),
        TalkTo("ROUTE1_YOUNGSTER1"),
        ClearText,
        Travel {
            map: "ViridianCity",
            cell: None,
        },
        Mark("viridian"),
        Travel {
            map: "ViridianMart",
            cell: None,
        },
        Until(|s| s.bag.iter().any(|(i, _)| i == "OAKS_PARCEL")),
        Mark("parcel"),
        ClearText,
        Travel {
            map: "ViridianCity",
            cell: None,
        },
        Travel {
            map: "Route1",
            cell: None,
        },
        Travel {
            map: "PalletTown",
            cell: None,
        },
        Travel {
            map: "OaksLab",
            cell: None,
        },
        TalkTo("OAKSLAB_OAK1"),
        Until(|s| s.flags.contains("EVENT_GOT_POKEDEX")),
        ClearText,
        Menu("POKéDEX"),
        Wait(10),
        Mark("dex"),
        BackToWorld,
        // Back north, with balls from the shop.
        Travel {
            map: "PalletTown",
            cell: None,
        },
        Travel {
            map: "Route1",
            cell: None,
        },
        Travel {
            map: "ViridianCity",
            cell: None,
        },
        Travel {
            map: "ViridianMart",
            cell: None,
        },
        WalkTo {
            map: "ViridianMart",
            cell: (2, 5),
        },
        Face(Dir4::Left),
        PressA,
        Until(|s| s.mart().is_some_and(|m| m.view().0 == "top")),
        Buy {
            item: "POKE_BALL",
            count: 3,
        },
        BackToWorld,
        Travel {
            map: "ViridianCity",
            cell: None,
        },
        Travel {
            map: "ViridianPokecenter",
            cell: None,
        },
        Nurse,
        Travel {
            map: "ViridianCity",
            cell: None,
        },
        Travel {
            map: "Route2",
            cell: None,
        },
        Grind {
            level: 9,
            to_centre: &["ViridianCity", "ViridianPokecenter"],
            back: &["ViridianCity", "Route2"],
        },
        Travel {
            map: "ViridianForestSouthGate",
            cell: None,
        },
        Travel {
            map: "ViridianForest",
            cell: None,
        },
        Mark("forest"),
    ];
    plan.extend(vec![
        TalkTo("VIRIDIANFOREST_YOUNGSTER2"),
        ClearText,
        Grind {
            level: 11,
            to_centre: &[
                "ViridianForestSouthGate",
                "Route2",
                "ViridianCity",
                "ViridianPokecenter",
            ],
            back: &[
                "ViridianCity",
                "Route2",
                "ViridianForestSouthGate",
                "ViridianForest",
            ],
        },
        Travel {
            map: "ViridianForestNorthGate",
            cell: None,
        },
        Travel {
            map: "Route2",
            cell: None,
        },
        Travel {
            map: "PewterCity",
            cell: None,
        },
        Mark("pewter"),
        Travel {
            map: "PewterPokecenter",
            cell: None,
        },
        Nurse,
        // The PC: take out the potion stored at the start.
        WalkTo {
            map: "PewterPokecenter",
            cell: (13, 4),
        },
        Face(Dir4::Up),
        PressA,
        Until(|s| s.pc().is_some_and(|p| p.view().0 == "top")),
        Tap(self::Tap::Dir(Dir4::Down)),
        Tap(self::Tap::A),
        Until(|s| s.pc().is_some_and(|p| p.view().0 == "items")),
        Tap(self::Tap::A),
        Until(|s| s.pc().is_some_and(|p| p.view().0 == "list")),
        Wait(10),
        Mark("pc"),
        Tap(self::Tap::A),
        Tap(self::Tap::A),
        Until(|s| s.pc().is_some_and(|p| p.view().0 == "items")),
        BackToWorld,
        // More training in the forest, healing in Pewter.
        Travel {
            map: "PewterCity",
            cell: None,
        },
        Travel {
            map: "Route2",
            cell: None,
        },
        Travel {
            map: "ViridianForestNorthGate",
            cell: None,
        },
        Travel {
            map: "ViridianForest",
            cell: None,
        },
        Grind {
            level: 14,
            to_centre: &[
                "ViridianForestNorthGate",
                "Route2",
                "PewterCity",
                "PewterPokecenter",
            ],
            back: &[
                "PewterCity",
                "Route2",
                "ViridianForestNorthGate",
                "ViridianForest",
            ],
        },
        Travel {
            map: "ViridianForestNorthGate",
            cell: None,
        },
        Travel {
            map: "Route2",
            cell: None,
        },
        Travel {
            map: "PewterCity",
            cell: None,
        },
        Travel {
            map: "PewterPokecenter",
            cell: None,
        },
        Nurse,
        Travel {
            map: "PewterCity",
            cell: None,
        },
        // Leaving east without the badge: the youngster walks the player to the gym.
        Provoke((37, 18)),
        Until(|s| s.walking()),
        Mark("gym-guide"),
        Travel {
            map: "PewterGym",
            cell: None,
        },
        Wait(20),
        Mark("pewter-gym"),
        TalkTo("PEWTERGYM_BROCK"),
        Until(|s| s.badges.iter().any(|b| b == "BOULDERBADGE")),
        Mark("badge"),
        ClearText,
        Menu("PLAYER"),
        Wait(10),
        Mark("trainer-card"),
        BackToWorld,
        // The classic screen, then back to the wide one.
        Menu("OPTION"),
        Tap(self::Tap::Dir(Dir4::Down)),
        Tap(self::Tap::Dir(Dir4::Down)),
        Tap(self::Tap::Dir(Dir4::Down)),
        Tap(self::Tap::A),
        BackToWorld,
        Wait(10),
        Mark("classic"),
        Menu("OPTION"),
        Tap(self::Tap::Dir(Dir4::Down)),
        Tap(self::Tap::Dir(Dir4::Down)),
        Tap(self::Tap::Dir(Dir4::Down)),
        Tap(self::Tap::A),
        BackToWorld,
        Wait(10),
        Mark("widescreen"),
        Mark("end"),
    ]);
    plan
}

/// The watchers the story plan's screenshots use, for moments the plan cannot stop at.
pub fn story_watchers() -> Vec<Watcher> {
    vec![
        (
            "naming",
            |s| s.intro().is_some_and(|i| i.naming().is_some()),
            20,
        ),
        (
            "oak-walks",
            |s| {
                s.world.as_ref().is_some_and(|w| {
                    w.map_name() == "PalletTown"
                        && w.actors
                            .iter()
                            .any(|a| a.object.name == "PALLETTOWN_OAK" && a.mover.is_moving())
                })
            },
            8,
        ),
        (
            "rival-battle",
            |s| s.battle().is_some_and(|b| b.foe_class() == Some("RIVAL1")),
            150,
        ),
        (
            "wild-battle",
            |s| s.battle().is_some_and(|b| b.foe_class().is_none()),
            120,
        ),
        (
            "pokedex",
            |s| {
                s.text_rows().is_some()
                    && s.world.as_ref().is_some_and(|w| {
                        w.map_name() == "OaksLab"
                            && !w.actors.iter().any(|a| a.object.name == "OAKSLAB_POKEDEX1")
                            && w.actors.iter().any(|a| a.object.name == "OAKSLAB_RIVAL")
                    })
            },
            30,
        ),
        ("mart", |s| s.mart().is_some_and(|m| m.view().0 == "buy"), 2),
        (
            "forest-trainer",
            |s| {
                s.battle().is_some_and(|b| b.foe_class().is_some())
                    && s.world
                        .as_ref()
                        .is_some_and(|w| w.map_name() == "ViridianForest")
            },
            150,
        ),
        (
            "gym-trainer",
            |s| {
                s.battle()
                    .is_some_and(|b| b.foe_class() == Some("JR_TRAINER_M"))
            },
            150,
        ),
        (
            "brock",
            |s| s.battle().is_some_and(|b| b.foe_class() == Some("BROCK")),
            200,
        ),
        (
            "nurse",
            |s| {
                s.text_rows().is_some()
                    && s.scene_name() == "world"
                    && s.world
                        .as_ref()
                        .is_some_and(|w| w.map_name().ends_with("Pokecenter"))
                    && s.asking()
            },
            5,
        ),
    ]
}

/// Plays a plan.
pub struct Bot {
    goals: VecDeque<Goal>,
    tick: u64,
    /// Ticks spent on the current goal, to give up on one that is stuck.
    on_goal: u32,
    wait: u32,
    grass_dir: Dir4,
    /// Marks reached, for the caller to take screenshots.
    pub marks: Vec<&'static str>,
    start_map: Option<String>,
    watchers: Vec<(Watcher, u32)>,
    /// Battles the bot has fought, won and lost, for checks.
    pub won: u32,
    pub lost: u32,
    in_battle: bool,
    last_state: String,
    still: u32,
}

impl Bot {
    pub fn new(plan: Vec<Goal>) -> Self {
        Self {
            goals: plan.into(),
            tick: 0,
            on_goal: 0,
            wait: 0,
            grass_dir: Dir4::Up,
            marks: Vec::new(),
            start_map: None,
            watchers: Vec::new(),
            won: 0,
            lost: 0,
            in_battle: false,
            last_state: String::new(),
            still: 0,
        }
    }

    /// The same bot watching for moments to mark.
    pub fn watching(mut self, watchers: Vec<Watcher>) -> Self {
        self.watchers = watchers.into_iter().map(|w| (w, 0)).collect();
        self
    }

    pub fn done(&self) -> bool {
        self.goals.is_empty()
    }

    /// The goal it is on.
    pub fn goal(&self) -> Option<&Goal> {
        self.goals.front()
    }

    /// Moves on to the next goal (a driver that runs `Setup` goals itself calls it).
    pub fn next_goal(&mut self) {
        self.goals.pop_front();
        self.reset();
    }

    fn reset(&mut self) {
        self.on_goal = 0;
        self.wait = 0;
        self.start_map = None;
    }

    fn push_front(&mut self, goals: Vec<Goal>) {
        for g in goals.into_iter().rev() {
            self.goals.push_front(g);
        }
        self.reset();
    }

    fn pulse(&self, h: Held) -> Held {
        if self.tick.is_multiple_of(2) {
            h
        } else {
            Held::default()
        }
    }

    fn watch(&mut self, s: &Session) {
        let mut hit = Vec::new();
        for ((name, check, delay), count) in &mut self.watchers {
            if check(s) {
                *count += 1;
                if *count >= *delay {
                    hit.push(*name);
                }
            } else {
                *count = 0;
            }
        }
        for name in hit {
            self.marks.push(name);
            self.watchers.retain(|((n, _, _), _)| *n != name);
        }
        let fighting = s.in_battle();
        if self.in_battle && !fighting {
            // Back on the map, or home after losing.
            if s.party.iter().any(|m| !m.fainted()) {
                self.won += 1;
            } else {
                self.lost += 1;
            }
        }
        self.in_battle = fighting;
    }

    /// What to hold this tick. Fails when a goal has been stuck for a long time.
    pub fn held(&mut self, s: &Session) -> Result<Held, String> {
        self.tick += 1;
        self.on_goal += 1;
        self.watch(s);
        let limit = match self.goals.front() {
            Some(Goal::Grind { .. }) => 60 * 60 * 90,
            _ => 60 * 60 * 6,
        };
        // Nothing changing for two minutes of play is stuck too.
        let now = format!(
            "{:?} {} {} {:?}",
            s.world.as_ref().map(|w| (w.map_name(), w.player.cell)),
            s.scene_name(),
            s.battles,
            s.text_rows()
        );
        if now == self.last_state {
            self.still += 1;
        } else {
            self.still = 0;
            self.last_state = now;
        }
        if self.on_goal > limit || self.still > 60 * 120 {
            return Err(format!(
                "stuck on {:?}\n{}",
                self.goals.front(),
                walk_grid(s)
            ));
        }
        let Some(goal) = self.goals.front().cloned() else {
            return Ok(Held::default());
        };
        let map = s
            .world
            .as_ref()
            .map(|w| w.map_name().to_string())
            .unwrap_or_default();
        if self.start_map.is_none() {
            self.start_map = Some(map.clone());
        }
        let changed = self.start_map.as_deref() != Some(map.as_str());
        match goal {
            Goal::Setup(_) => Ok(Held::default()),
            Goal::Tap(button) => {
                if self.on_goal >= 4 {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if self.on_goal > 1 {
                    return Ok(Held::default());
                }
                Ok(match button {
                    Tap::A => Held::a(),
                    Tap::B => Held::b(),
                    Tap::Start => Held::start(),
                    Tap::Dir(d) => Held::toward(d),
                })
            }
            Goal::Menu(label) => {
                let pulse = self.tick.is_multiple_of(4);
                match s.start_menu() {
                    Some((index, items)) => {
                        let Some(want) = items.iter().position(|i| *i == label) else {
                            return Err(format!("no {label} in the start menu"));
                        };
                        if !pulse {
                            Ok(Held::default())
                        } else if index == want {
                            self.next_goal();
                            Ok(Held::a())
                        } else {
                            Ok(Held::toward(Dir4::Down))
                        }
                    }
                    None if s.walking() => Ok(if pulse {
                        Held::start()
                    } else {
                        Held::default()
                    }),
                    None => Ok(self.auto(s)),
                }
            }
            Goal::Mash(n) => {
                let held = self.pulse(Held::a());
                self.wait += 1;
                if self.wait >= n {
                    self.next_goal();
                }
                Ok(held)
            }
            Goal::BackToWorld => {
                if s.walking() && s.scene_name() == "world" {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if s.text_rows().is_some() || s.asking() {
                    return Ok(self.pulse(Held::a()));
                }
                Ok(self.pulse(Held::b()))
            }
            Goal::Mark(name) => {
                self.marks.push(name);
                self.next_goal();
                Ok(Held::default())
            }
            Goal::Wait(n) => {
                self.wait += 1;
                if self.wait >= n {
                    self.next_goal();
                }
                Ok(Held::default())
            }
            Goal::PressA => {
                self.next_goal();
                Ok(Held::a())
            }
            Goal::ClearText => {
                if s.walking() && self.on_goal > 4 {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(self.auto(s))
            }
            Goal::Until(check) => {
                if check(s) {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if s.walking() {
                    return Ok(Held::default());
                }
                Ok(self.auto(s))
            }
            Goal::Fight => {
                if !s.in_battle() && self.on_goal > 4 {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(self.auto(s))
            }
            Goal::Face(dir) => {
                let Some(w) = &s.world else {
                    return Ok(Held::default());
                };
                if !s.walking() {
                    return Ok(self.auto(s));
                }
                if w.player.facing == dir && w.player.is_idle() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(if self.tick.is_multiple_of(3) {
                    Held::toward(dir)
                } else {
                    Held::default()
                })
            }
            Goal::Step(dir) => {
                if changed || s.text_rows().is_some() || s.scripted() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(Held::toward(dir))
            }
            Goal::WalkTo { map: want, cell } => {
                let Some(w) = &s.world else {
                    return Ok(Held::default());
                };
                if map == want && w.player.cell == cell && w.player.is_idle() && s.walking() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if changed && map != want {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if !s.walking() {
                    return Ok(self.auto(s));
                }
                Ok(step_toward(s, |c| c == cell).map_or(Held::default(), Held::toward))
            }
            Goal::WalkToTopRow => {
                let Some(w) = &s.world else {
                    return Ok(Held::default());
                };
                if w.player.cell.1 == 0 && w.player.is_idle() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if !s.walking() {
                    return Ok(self.auto(s));
                }
                Ok(step_toward(s, |c| c.1 == 0).map_or(Held::default(), Held::toward))
            }
            Goal::Travel { map: want, cell } => self.travel(s, want, cell),
            Goal::TalkTo(name) => self.talk_to(s, name),
            Goal::Nurse => {
                self.goals.pop_front();
                self.push_front(vec![
                    Goal::WalkTo {
                        map: leak_map(&map),
                        cell: (3, 3),
                    },
                    Goal::Face(Dir4::Up),
                    Goal::PressA,
                    Goal::Until(|s| s.asking()),
                    Goal::ClearText,
                ]);
                Ok(Held::default())
            }
            Goal::FindBattle => {
                if s.in_battle() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if !s.walking() {
                    return Ok(self.auto(s));
                }
                Ok(self.pace(s))
            }
            Goal::Grind {
                level,
                to_centre,
                back,
            } => {
                if !s.walking() {
                    return Ok(self.auto(s));
                }
                let lead = s.party.first();
                if lead.is_none_or(|m| m.level >= level) {
                    self.next_goal();
                    return Ok(Held::default());
                }
                // Back to the grass after blacking out (to the town the way back starts in).
                if let (Some(grass), Some(w)) = (back.last(), &s.world) {
                    if w.map_name() != *grass && !worn_out(s) {
                        self.push_front(
                            back.iter()
                                .map(|m| Goal::Travel { map: m, cell: None })
                                .collect(),
                        );
                        return Ok(Held::default());
                    }
                }
                if worn_out(s) {
                    let mut g = Vec::new();
                    for m in to_centre {
                        g.push(Goal::Travel { map: m, cell: None });
                    }
                    g.push(Goal::Nurse);
                    for m in back {
                        g.push(Goal::Travel { map: m, cell: None });
                    }
                    self.push_front(g);
                    return Ok(Held::default());
                }
                Ok(self.pace(s))
            }
            Goal::Buy { item, count } => {
                let Some(m) = s.mart() else {
                    self.next_goal();
                    return Ok(Held::default());
                };
                let (view, cursor) = m.view();
                let want = m.items().iter().position(|i| i == item).unwrap_or(0);
                // `wait` is the phase: 0 choosing, 1 bought.
                let h = match (view, self.wait) {
                    ("text", _) => Held::a(),
                    ("top", 0) => {
                        if cursor == 0 {
                            Held::a()
                        } else {
                            Held::toward(Dir4::Up)
                        }
                    }
                    ("top", _) => {
                        self.next_goal();
                        return Ok(Held::default());
                    }
                    ("buy", 0) => {
                        if cursor == want {
                            Held::a()
                        } else {
                            Held::toward(Dir4::Down)
                        }
                    }
                    ("buy", _) => Held::b(),
                    ("count", _) => {
                        if cursor < count as usize {
                            Held::toward(Dir4::Up)
                        } else {
                            Held::a()
                        }
                    }
                    ("confirm", _) => {
                        self.wait = 1;
                        Held::a()
                    }
                    _ => Held::b(),
                };
                Ok(if self.tick.is_multiple_of(3) {
                    h
                } else {
                    Held::default()
                })
            }
            Goal::Provoke(cell) => {
                if !s.walking() && self.on_goal > 2 {
                    self.next_goal();
                    return Ok(self.auto(s));
                }
                if !s.walking() {
                    return Ok(self.auto(s));
                }
                Ok(step_toward(s, |c| c == cell).map_or(Held::default(), Held::toward))
            }
        }
    }

    /// Walking through the grass, back and forth, for wild battles.
    fn pace(&mut self, s: &Session) -> Held {
        let Some(w) = &s.world else {
            return Held::default();
        };
        let on_grass = |c: Cell| {
            w.map
                .foot_tile(c)
                .is_some_and(|t| w.tileset.set.has(t, flags::GRASS))
        };
        let here = w.player.cell;
        if !on_grass(here) {
            return step_toward(s, on_grass).map_or(Held::default(), Held::toward);
        }
        // Stay in the grass: a direction that leaves it would walk out and straight back in
        // for ever. Only turn where the next cell is grass too, and wait if none is.
        let stays = |d: Dir4| {
            let c = d.step(here, 1);
            on_grass(c) && w.walkable(c)
        };
        if !stays(self.grass_dir) {
            self.grass_dir = Dir4::ALL
                .into_iter()
                .find(|d| *d != self.grass_dir.opposite() && stays(*d))
                .or_else(|| Dir4::ALL.into_iter().find(|d| stays(*d)))
                .unwrap_or(self.grass_dir);
        }
        if stays(self.grass_dir) {
            Held::toward(self.grass_dir)
        } else {
            Held::default()
        }
    }

    /// One tick of travelling to `want` (a map next to this one, or this one).
    fn travel(&mut self, s: &Session, want: &str, cell: Option<Cell>) -> Result<Held, String> {
        if !s.walking() {
            return Ok(self.auto(s));
        }
        let Some(w) = &s.world else {
            return Ok(Held::default());
        };
        if w.map_name() == want {
            match cell {
                None => {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Some(c) if w.player.cell == c && w.player.is_idle() => {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Some(c) => {
                    return Ok(step_toward(s, |x| x == c).map_or(Held::default(), Held::toward))
                }
            }
        }
        let exits = exits(s, want);
        if exits.is_empty() {
            // Blacked out on the way to a centre: healed already, so on with the training.
            if self.goals.iter().any(|g| matches!(g, Goal::Grind { .. })) && !worn_out(s) {
                while !matches!(self.goals.front(), Some(Goal::Grind { .. }) | None) {
                    self.goals.pop_front();
                }
                self.reset();
                return Ok(Held::default());
            }
            return Err(format!("no way from {} to {want}", w.map_name()));
        }
        // On an exit: push on through it.
        if !w.player.is_moving() {
            if let Some((_, push)) = exits.iter().find(|(c, _)| *c == w.player.cell) {
                return Ok(Held::toward(*push));
            }
        }
        let goals: Vec<Cell> = exits.iter().map(|(c, _)| *c).collect();
        Ok(step_toward(s, |c| goals.contains(&c)).map_or_else(
            || {
                // Somebody in the way: wait a moment.
                Held::default()
            },
            Held::toward,
        ))
    }

    /// One tick of walking up to a person and talking to them.
    fn talk_to(&mut self, s: &Session, name: &str) -> Result<Held, String> {
        if !s.walking() {
            return Ok(self.auto(s));
        }
        let Some(w) = &s.world else {
            return Ok(Held::default());
        };
        let Some(a) = w.actors.iter().find(|a| a.object.name == name) else {
            return Err(format!("nobody called {name} on {}", w.map_name()));
        };
        let at = a.mover.cell;
        let me = w.player.cell;
        if !w.player.is_idle() || a.mover.is_moving() {
            return Ok(Held::default());
        }
        if let Some(d) = Dir4::between(me, at) {
            if w.player.facing == d {
                self.next_goal();
                self.push_front(vec![Goal::ClearText]);
                return Ok(Held::a());
            }
            return Ok(if self.tick.is_multiple_of(3) {
                Held::toward(d)
            } else {
                Held::default()
            });
        }
        Ok(
            step_toward(s, |c| Dir4::between(c, at).is_some())
                .map_or(Held::default(), Held::toward),
        )
    }

    /// Plays through whatever is not walking: text (A), questions (yes), battles, menus
    /// (out), the intro.
    fn auto(&mut self, s: &Session) -> Held {
        if let Some(b) = s.battle() {
            return self.fight(s, b);
        }
        match s.scene_name() {
            "title" => return self.pulse(Held::a()),
            "intro" => return self.intro(s),
            "transition" => return Held::default(),
            "evolution" | "learn" => return self.pulse(Held::a()),
            "world" => {}
            other => {
                let menu_text = match other {
                    "mart" => s.mart().is_some_and(|m| m.view().0 == "text"),
                    "pc" => s.pc().is_some_and(|p| p.view().0 == "text"),
                    _ => false,
                };
                if s.text_rows().is_some() || menu_text {
                    return self.pulse(Held::a());
                }
                return self.pulse(Held::b());
            }
        }
        if s.asking() {
            // Yes to questions: the cursor starts there.
            return self.pulse(Held::a());
        }
        if s.text_rows().is_some() {
            return self.pulse(Held::a());
        }
        Held::default()
    }

    /// The intro: through the text, typing the player's name, the rival's default.
    fn intro(&mut self, s: &Session) -> Held {
        let Some(intro) = s.intro() else {
            return Held::default();
        };
        if !self.tick.is_multiple_of(3) {
            return Held::default();
        }
        if let Some(e) = intro.naming() {
            let want: Vec<char> = "RED".chars().collect();
            let typed = e.name().chars().count();
            if typed >= want.len() {
                return Held {
                    start: true,
                    ..Held::default()
                };
            }
            let target = (want[typed] as u8 - b'A') as usize;
            let (r, c) = (e.index() / e.columns(), e.index() % e.columns());
            let (tr, tc) = (target / e.columns(), target % e.columns());
            return if (r, c) == (tr, tc) {
                Held::a()
            } else if r != tr {
                Held::toward(if tr > r { Dir4::Down } else { Dir4::Up })
            } else {
                Held::toward(if tc > c { Dir4::Right } else { Dir4::Left })
            };
        }
        if let Some(i) = intro.choosing() {
            // NEW NAME for the player (typed), the default for the rival.
            let want = usize::from(intro.player != "RED" || self.wait > 0);
            if i == want {
                if want == 0 {
                    self.wait = 1;
                }
                return Held::a();
            }
            return Held::toward(if want > i { Dir4::Down } else { Dir4::Up });
        }
        Held::a()
    }

    /// A battle: the hardest-hitting move, a potion when low, the next creature when one
    /// faints, no to switching.
    fn fight(&mut self, s: &Session, b: &Battle) -> Held {
        let (mode, cursor) = b.waiting_for();
        let me = s.party.get(b.active);
        let low = me.is_some_and(|m| m.hp * 3 < m.max_hp(&s.data) && !m.fainted());
        let potion = s
            .bag
            .iter()
            .position(|(i, _)| matches!(i.as_str(), "POTION" | "SUPER_POTION" | "HYPER_POTION"));
        let nav = |from: usize, to: usize, cols: usize| -> Held {
            let (fr, fc) = (from / cols, from % cols);
            let (tr, tc) = (to / cols, to % cols);
            if fr != tr {
                Held::toward(if tr > fr { Dir4::Down } else { Dir4::Up })
            } else if fc != tc {
                Held::toward(if tc > fc { Dir4::Right } else { Dir4::Left })
            } else {
                Held::a()
            }
        };
        let h = match mode {
            "menu" => {
                // Weak with nothing to heal: run from a wild one.
                let wild = b.foe_class().is_none();
                let want = if low && potion.is_some() {
                    2
                } else if low && wild {
                    3
                } else {
                    0
                };
                nav(cursor, want, 2)
            }
            "moves" => nav(cursor, best_move(s, b), 1),
            "bag" => match potion {
                Some(i) => nav(cursor, i, 1),
                None => Held::b(),
            },
            "party-forced" => {
                let next = s.party.iter().position(|m| !m.fainted()).unwrap_or(0);
                nav(cursor, next, 1)
            }
            "party" | "mimic" => Held::b(),
            "ask-switch" => nav(cursor, 1, 1),
            "ask-next" => nav(cursor, 0, 1),
            _ => Held::a(),
        };
        if self.tick.is_multiple_of(3) {
            h
        } else {
            Held::default()
        }
    }
}

/// Whether the party should go to a centre: the lead weak and no potion to help.
fn worn_out(s: &Session) -> bool {
    let Some(lead) = s.party.first() else {
        return false;
    };
    let max = lead.max_hp(&s.data);
    let potions = s
        .bag
        .iter()
        .any(|(i, _)| matches!(i.as_str(), "POTION" | "SUPER_POTION"));
    lead.fainted() || lead.hp * 2 < max && !potions || lead.hp * 3 < max
}

/// The move that hits hardest: power, same-type bonus and type matchups.
fn best_move(s: &Session, b: &Battle) -> usize {
    let data = &s.data;
    let me = s.party.get(b.active);
    let my_types = me
        .and_then(|m| data.species(&m.species))
        .map(|sp| sp.types.clone());
    let foe = data.species(&b.enemy().species);
    let mut best = (0usize, -1i64);
    for (i, (id, pp)) in b.player_moves().iter().enumerate() {
        if *pp == 0 {
            continue;
        }
        let Some(m) = data.move_data(id) else {
            continue;
        };
        let mut score = i64::from(m.power) * 10;
        if my_types.as_ref().is_some_and(|t| t.contains(&m.kind)) {
            score = score * 3 / 2;
        }
        if let Some(f) = foe {
            score = score * i64::from(data.matchup(&m.kind, &f.types[0])) / 10;
            if f.types[1] != f.types[0] {
                score = score * i64::from(data.matchup(&m.kind, &f.types[1])) / 10;
            }
        }
        if score > best.1 {
            best = (i, score);
        }
    }
    best.0
}

/// The cells on the current map that lead on to `want`, and the way to push from each:
/// warps to it, and edge cells with a connection to it whose cell beyond can be walked on.
fn exits(s: &Session, want: &str) -> Vec<(Cell, Dir4)> {
    let mut out = Vec::new();
    let Some(w) = &s.world else {
        return out;
    };
    let data = &s.data;
    let (cw, ch) = w.map.cells();
    for wp in &w.map.data.warps {
        let dest = if wp.dest_map == "LAST_MAP" {
            Some(w.last_outdoor.clone())
        } else {
            data.index.names.get(&wp.dest_map).cloned()
        };
        if dest.as_deref() == Some(want) {
            // A warp on an edge is left by stepping off the map, so push outwards; a mat
            // inside the map is left by walking off it.
            let push = if wp.y == 0 {
                Dir4::Up
            } else if wp.y == ch - 1 {
                Dir4::Down
            } else if wp.x == 0 {
                Dir4::Left
            } else if wp.x == cw - 1 {
                Dir4::Right
            } else {
                Dir4::Down
            };
            out.push(((wp.x, wp.y), push));
        }
    }
    for c in &w.map.data.connections {
        if c.map != want {
            continue;
        }
        let Ok(next) = data.map(&c.map) else {
            continue;
        };
        let Ok(tiles) = data.tileset(&next.data.tileset) else {
            continue;
        };
        let origin = crate::overworld::neighbour_origin(&w.map, &next, c);
        let (dir, cells): (Dir4, Vec<Cell>) = match c.dir.as_str() {
            "north" => (Dir4::Up, (0..cw).map(|x| (x, 0)).collect()),
            "south" => (Dir4::Down, (0..cw).map(|x| (x, ch - 1)).collect()),
            "west" => (Dir4::Left, (0..ch).map(|y| (0, y)).collect()),
            _ => (Dir4::Right, (0..ch).map(|y| (cw - 1, y)).collect()),
        };
        for cell in cells {
            let beyond = dir.step(cell, 1);
            let there = (beyond.0 - origin.0, beyond.1 - origin.1);
            let open = next
                .foot_tile(there)
                .is_some_and(|t| tiles.set.has(t, flags::PASSABLE));
            if open && w.walkable(cell) {
                out.push((cell, dir));
            }
        }
    }
    out
}

/// Map names kept for the life of the program, for goals made on the fly.
fn leak_map(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut names) = NAMES.lock() else {
        return "";
    };
    if let Some(n) = names.iter().find(|n| **n == name) {
        return n;
    }
    let n: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(n);
    n
}

/// The current map's cells as text: `.` walkable, `#` not, `@` the player, `W` a warp, with
/// each cell's foot tile number, for working out why a bot is stuck.
pub fn walk_grid(s: &Session) -> String {
    let Some(w) = &s.world else {
        return "no map".into();
    };
    let (cw, ch) = w.map.cells();
    let mut out = format!(
        "{} at {:?} facing {:?} (idle {} moving {} bumping {} target {:?} progress {}), scene {}, text {:?}, asking {}, party {:?}, acts {}\n",
        w.map_name(),
        w.player.cell,
        w.player.facing,
        w.player.is_idle(),
        w.player.is_moving(),
        w.player.is_bumping(),
        w.player.target(),
        w.player.progress(),
        s.scene_name(),
        s.text_rows(),
        s.asking(),
        s.party
            .iter()
            .map(|m| (m.species.clone(), m.level, m.hp))
            .collect::<Vec<_>>(),
        s.pending()
    );
    for y in 0..ch {
        for x in 0..cw {
            let c = (x, y);
            let mark = if c == w.player.cell {
                '@'
            } else if w.map.data.warps.iter().any(|wp| (wp.x, wp.y) == c) {
                'W'
            } else if w.walkable(c) {
                '.'
            } else {
                '#'
            };
            out.push(mark);
        }
        out.push('\n');
    }
    out
}

/// The first step of the shortest walk from the player to a cell `goal` accepts.
fn step_toward(s: &Session, goal: impl Fn(Cell) -> bool) -> Option<Dir4> {
    let w = s.world.as_ref()?;
    if w.player.is_moving() {
        // Holding the same way at the end of a step walks on, so look ahead from the cell
        // being entered: let go at the goal, and hold the next way otherwise.
        let target = w.player.target()?;
        return if goal(target) {
            None
        } else {
            first_step(w, target, &goal)
        };
    }
    first_step(w, w.player.cell, &goal)
}

fn first_step(
    w: &crate::overworld::Overworld,
    start: Cell,
    goal: &impl Fn(Cell) -> bool,
) -> Option<Dir4> {
    let mut came: HashMap<Cell, Cell> = HashMap::new();
    let mut queue = VecDeque::from([start]);
    came.insert(start, start);
    let mut found = None;
    while let Some(c) = queue.pop_front() {
        if c != start && goal(c) {
            found = Some(c);
            break;
        }
        for d in Dir4::ALL {
            let n = d.step(c, 1);
            // Warps take the player elsewhere: only step on one that is the goal.
            let warp = w.map.data.warps.iter().any(|wp| (wp.x, wp.y) == n);
            if !came.contains_key(&n) && w.walkable(n) && (!warp || goal(n)) {
                came.insert(n, c);
                queue.push_back(n);
            }
        }
        if came.len() > 6000 {
            break;
        }
    }
    let mut c = found?;
    while came.get(&c) != Some(&start) {
        c = *came.get(&c)?;
    }
    Dir4::between(start, c)
}

/// Runs `bot` on `session` for up to `max_ticks`, calling `mark` at each mark.
pub fn run(
    session: &mut Session,
    bot: &mut Bot,
    max_ticks: u64,
    mut mark: impl FnMut(&str, &mut Session) -> Result<(), String>,
) -> Result<u64, String> {
    let mut pad = Pad::idle();
    let mut seen = 0;
    // POKERED_BOT_TRACE prints each goal as the bot takes it up.
    let trace = std::env::var_os("POKERED_BOT_TRACE").is_some();
    let mut last = String::new();
    for t in 0..max_ticks {
        if bot.done() {
            return Ok(t);
        }
        if trace {
            let now = format!("{:?}", bot.goal());
            if now != last {
                let w = session.world.as_ref();
                eprintln!(
                    "{t:>7} {} {:?} lv{:?} {now}",
                    w.map_or("-", |w| w.map_name()),
                    w.map(|w| w.player.cell),
                    session.party.first().map(|m| (m.level, m.hp))
                );
                last = now;
            }
        }
        if let Some(Goal::Setup(f)) = bot.goal() {
            let f = *f;
            f(session)?;
            bot.next_goal();
            continue;
        }
        let held = bot.held(session)?;
        while seen < bot.marks.len() {
            mark(bot.marks[seen], session)?;
            seen += 1;
        }
        pad = Pad::next(&pad, held);
        session.tick(&pad)?;
    }
    Err(format!(
        "the bot did not finish in {max_ticks} ticks; stuck on {:?}\n{}",
        bot.goal(),
        walk_grid(session)
    ))
}
