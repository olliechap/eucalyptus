//! A bot that plays the slice through the pad, as a player would: downstairs, out of the
//! house, stopped at the edge of town, a starter from the lab, out onto Route 1 and into a
//! wild battle. Tests run it headless; `--bot-shots` takes screenshots along the way.

use std::collections::{HashMap, VecDeque};

use euc_gameplay::grid::{Cell, Dir4};

use crate::input::{Held, Pad};
use crate::session::Session;

/// One thing the bot sets out to do.
#[derive(Clone, Debug)]
pub enum Goal {
    /// Press a button once (A, B, Start or a direction) and let go.
    Tap(Tap),
    /// Open the start menu and pick the item with this label.
    Menu(&'static str),
    /// Press A until a battle starts (talking to a trainer).
    TalkUntilBattle,
    /// Press A every other tick for this many ticks.
    Mash(u32),
    /// Press A through text until the move-learning screen asks something.
    UntilAsked,
    /// Change the session directly, standing in for story the slice does not have yet (a
    /// test and screenshot hook, not something a player can do).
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
    /// Press A through the battle until it ends.
    Fight,
    /// Press B until the overworld shows (out of any screen or menu).
    BackToWorld,
    /// Wait this many ticks.
    Wait(u32),
    /// A named moment, for screenshots.
    Mark(&'static str),
}

/// A button for [`Goal::Tap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    A,
    B,
    Start,
    Dir(Dir4),
}

/// The slice, then the party and Pokédex screens and a trainer battle on Route 3.
pub fn slice_plan() -> Vec<Goal> {
    let mut plan = wild_plan();
    plan.extend(screens_plan());
    plan.extend(trainer_plan());
    plan.extend(growth_plan());
    plan
}

/// Learning a fifth move (forgetting one) and an evolution, started directly as a machine
/// and a level-up would.
pub fn growth_plan() -> Vec<Goal> {
    use Goal::*;
    vec![
        Setup(|s| {
            let data = &s.data;
            if let Some(lead) = s.party.first_mut() {
                for id in ["SCRATCH", "GROWL", "EMBER", "LEER"] {
                    lead.learn(data, id);
                }
            }
            s.teach(0, "SLASH");
            Ok(())
        }),
        UntilAsked,
        Wait(10),
        Mark("learn-ask"),
        Tap(self::Tap::A),
        UntilAsked,
        Wait(10),
        Mark("learn-choose"),
        Tap(self::Tap::A),
        ClearText,
        Setup(|s| {
            let into = s
                .party
                .first()
                .and_then(|m| s.data.species(&m.species))
                .and_then(|sp| sp.evolutions.first())
                .map(|(_, _, into)| into.clone())
                .ok_or("the lead does not evolve")?;
            s.evolve(0, &into);
            Ok(())
        }),
        Mash(60),
        Wait(100),
        Mark("evolving"),
        Wait(120),
        Mash(30),
        Mark("evolved"),
        ClearText,
        Mark("end"),
    ]
}

/// The party menu with a summary, then the Pokédex with an entry.
pub fn screens_plan() -> Vec<Goal> {
    use Goal::*;
    vec![
        ClearText,
        Menu("POKéMON"),
        Wait(10),
        Mark("party"),
        Tap(self::Tap::A),
        Tap(self::Tap::A),
        Wait(10),
        Mark("summary"),
        Tap(self::Tap::A),
        Wait(10),
        Mark("summary-2"),
        Tap(self::Tap::B),
        Tap(self::Tap::B),
        Tap(self::Tap::B),
        Wait(10),
        // The Pokédex comes with the parcel errand, which is not built; give it here.
        Setup(|s| {
            s.flags.insert("got_pokedex".into());
            s.mark_caught("BULBASAUR");
            Ok(())
        }),
        Menu("POKéDEX"),
        Wait(10),
        Mark("dex"),
        Tap(self::Tap::A),
        Wait(10),
        Mark("dex-entry"),
        BackToWorld,
        Wait(10),
    ]
}

/// A trainer battle: the first youngster on Route 3, with the party's lead trained up to
/// level 20 as the routes before it are not played.
pub fn trainer_plan() -> Vec<Goal> {
    use Goal::*;
    vec![
        Setup(|s| {
            let data = &s.data;
            if let Some(lead) = s.party.first_mut() {
                let need = data
                    .species(&lead.species)
                    .map_or(0, |sp| crate::mon::exp_for_level(&sp.growth, 20));
                let _ = lead.gain_exp(data, need.saturating_sub(lead.exp));
                lead.heal(data);
                // The bot presses A on the first move: put the strongest first.
                lead.moves.sort_by_key(|m| {
                    std::cmp::Reverse(data.move_data(&m.id).map_or(0, |d| d.power))
                });
            }
            let w = s.world.as_mut().ok_or("no world")?;
            w.enter(&s.data, "Route3", (14, 5), Dir4::Up)
        }),
        Wait(10),
        TalkUntilBattle,
        Wait(60),
        Mark("trainer-battle"),
        Mash(150),
        Mark("trainer-sent-out"),
        Fight,
        Wait(10),
        Mark("after-trainer"),
        ClearText,
        Mark("trainer-done"),
    ]
}

/// The slice from the start of a new game to the end of the first wild battle.
pub fn wild_plan() -> Vec<Goal> {
    use Goal::*;
    vec![
        Mark("start"),
        WalkTo {
            map: "RedsHouse2F",
            cell: (7, 1),
        },
        Wait(20),
        Mark("downstairs"),
        WalkTo {
            map: "RedsHouse1F",
            cell: (3, 7),
        },
        Step(Dir4::Down),
        Wait(40),
        Mark("pallet"),
        WalkToTopRow,
        Step(Dir4::Up),
        Mark("oak-stops"),
        ClearText,
        Wait(10),
        Mark("lab"),
        WalkTo {
            map: "OaksLab",
            cell: (6, 4),
        },
        Face(Dir4::Up),
        PressA,
        Mark("choose"),
        ClearText,
        Mark("chosen"),
        WalkTo {
            map: "OaksLab",
            cell: (5, 11),
        },
        Step(Dir4::Down),
        Wait(40),
        WalkToTopRow,
        Step(Dir4::Up),
        Wait(30),
        Mark("route1"),
        FindBattle,
        Wait(60),
        Mark("battle"),
        Fight,
        Wait(20),
        Mark("after-battle"),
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
        }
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
        self.on_goal = 0;
        self.wait = 0;
        self.start_map = None;
    }

    /// What to hold this tick. Fails when a goal has been stuck for a long time.
    pub fn held(&mut self, s: &Session) -> Result<Held, String> {
        self.tick += 1;
        self.on_goal += 1;
        if self.on_goal > 60 * 120 {
            return Err(format!(
                "stuck on {:?}\n{}",
                self.goals.front(),
                walk_grid(s)
            ));
        }
        let alternate = |b: Held| {
            if self.tick.is_multiple_of(2) {
                b
            } else {
                Held::default()
            }
        };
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
            Goal::Setup(_) => {
                // Run by `run`, which has the session to change.
                Ok(Held::default())
            }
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
                    None if self.on_goal > 8 && s.scene_name() != "world" => {
                        self.next_goal();
                        Ok(Held::default())
                    }
                    None => Ok(alternate(Held::a())),
                }
            }
            Goal::UntilAsked => {
                if s.learner_waiting() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(alternate(Held::a()))
            }
            Goal::Mash(n) => {
                let held = alternate(Held::a());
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
                Ok(alternate(Held::b()))
            }
            Goal::TalkUntilBattle => {
                if s.in_battle() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(alternate(Held::a()))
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
                Ok(alternate(Held::a()))
            }
            Goal::Fight => {
                if !s.in_battle() && self.on_goal > 4 {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(alternate(Held::a()))
            }
            Goal::Face(dir) => {
                let Some(w) = &s.world else {
                    return Ok(Held::default());
                };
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
                if changed || s.text_rows().is_some() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                Ok(Held::toward(dir))
            }
            Goal::WalkTo { map: want, cell } => {
                let Some(w) = &s.world else {
                    return Ok(Held::default());
                };
                if changed || (map == want && w.player.cell == cell && w.player.is_idle()) {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if !s.walking() {
                    return Ok(alternate(Held::a()));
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
                    return Ok(alternate(Held::a()));
                }
                Ok(step_toward(s, |c| c.1 == 0).map_or(Held::default(), Held::toward))
            }
            Goal::FindBattle => {
                if s.in_battle() {
                    self.next_goal();
                    return Ok(Held::default());
                }
                if !s.walking() {
                    return Ok(alternate(Held::a()));
                }
                let Some(w) = &s.world else {
                    return Ok(Held::default());
                };
                let on_grass = |c: Cell| {
                    w.map
                        .foot_tile(c)
                        .is_some_and(|t| w.tileset.set.has(t, crate::pack::flags::GRASS))
                };
                if !on_grass(w.player.cell) {
                    return Ok(step_toward(s, on_grass).map_or(Held::default(), Held::toward));
                }
                // Pace on the grass: keep going while the next cell is grass, else turn back.
                if w.player.is_idle() {
                    let ahead = self.grass_dir.step(w.player.cell, 1);
                    if !(on_grass(ahead) && w.walkable(ahead)) {
                        self.grass_dir = Dir4::ALL
                            .into_iter()
                            .find(|d| {
                                let c = d.step(w.player.cell, 1);
                                *d != self.grass_dir && on_grass(c) && w.walkable(c)
                            })
                            .unwrap_or(self.grass_dir.opposite());
                    }
                }
                Ok(Held::toward(self.grass_dir))
            }
        }
    }
}

/// The current map's cells as text: `.` walkable, `#` not, `@` the player, `W` a warp, with
/// each cell's foot tile number, for working out why a bot is stuck.
pub fn walk_grid(s: &Session) -> String {
    let Some(w) = &s.world else {
        return "no map".into();
    };
    let (cw, ch) = w.map.cells();
    let mut out = format!(
        "{} at {:?} facing {:?}, scene {}, text {:?}, asking {}\n",
        w.map_name(),
        w.player.cell,
        w.player.facing,
        s.scene_name(),
        s.text_rows(),
        s.asking()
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
            out.push_str(&format!("{mark}{:02x} ", w.map.foot_tile(c).unwrap_or(0)));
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
        if came.len() > 4000 {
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
    for t in 0..max_ticks {
        if bot.done() {
            return Ok(t);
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
        "the bot did not finish in {max_ticks} ticks; stuck on {:?}",
        bot.goal()
    ))
}
