//! The story layer on a [`Session`]: running the map scripts' steps ([`crate::script`]),
//! what talking to people, reading signs and finding hidden things does, trainers who see the
//! player and walk up, the centres' nurses, and items used in the field.

use std::collections::BTreeSet;

use euc_gameplay::grid::{find_path, sees, Cell, Dir4};
use euc_narrative::dialogue::{Break, Dialogue, End};
use euc_ui::MenuCursor;

use crate::battle::{battle_item, heals, BattleItem};
use crate::menus::{add_item, take_items, Mart, Pc, UseOn, BAG_KINDS};
use crate::mon::Mon;
use crate::pack::Speech;
use crate::script::{Facts, Fight, Step, Who};
use crate::session::{defeat_key, Act, Question, Scene, Session, TrainerFight, MACHINE_TICKS};
use crate::sound::{music, sfx, SoundCue};

/// Who a step means, on the current map: the player, or a person by object index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Player,
    Object(usize),
}

impl Facts for Session {
    fn flag(&self, flag: &str) -> bool {
        self.flags.contains(flag)
    }

    fn has_item(&self, item: &str) -> bool {
        self.bag.iter().any(|(id, n)| id == item && *n > 0)
    }

    fn has_mon(&self) -> bool {
        !self.party.is_empty()
    }

    fn player_at(&self) -> (i32, i32) {
        self.world.as_ref().map_or((-1, -1), |w| w.player.cell)
    }

    fn player_facing(&self) -> Dir4 {
        self.world.as_ref().map_or(Dir4::Down, |w| w.player.facing)
    }

    fn has_badge(&self, badge: &str) -> bool {
        self.badges.iter().any(|b| b == badge)
    }
}

/// How far a scripted path search looks.
const PATH_LIMIT: usize = 4000;

impl Session {
    /// Runs queued acts until one shows something or waits; returns whether one is under
    /// way.
    pub(crate) fn run_acts(&mut self) -> Result<bool, String> {
        while let Some(act) = self.acts.pop_front() {
            match act {
                Act::Say(d) => {
                    let d = self.hold_before_question(d);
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
                    self.sounds
                        .push(SoundCue::Jingle(music::PKMN_HEALED));
                    let data = &self.data;
                    for m in &mut self.party {
                        m.heal(data);
                    }
                }
                Act::GiveMon { species, level } => {
                    if let Some(sp) = self.data.species(&species).cloned() {
                        self.string = sp.name.clone();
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
                    self.string = self.data.item_name(&item);
                    if !add_item(&mut self.bag, &item, count, BAG_KINDS) {
                        add_item(&mut self.pc_items, &item, count, crate::menus::PC_KINDS);
                    }
                }
                Act::RemoveActor(i) => {
                    if let Some(w) = &mut self.world {
                        w.remove_actor(i);
                    }
                }
                Act::Flag(f) => {
                    self.flags.insert(f);
                }
                Act::Warp { map, cell, facing } => {
                    if let Some(w) = &mut self.world {
                        w.enter(&self.data, &map, cell, facing)?;
                    }
                    self.entered_map();
                }
                Act::Save => {
                    self.saved = self.save_data();
                }
                Act::Step(step) => {
                    if self.step(step)? {
                        return Ok(true);
                    }
                }
                Act::WaitWalks => {
                    let Some(w) = &mut self.world else {
                        continue;
                    };
                    if !w.walks_done() {
                        w.tick_scripted();
                        if !w.walks_done() {
                            self.acts.push_front(Act::WaitWalks);
                            return Ok(true);
                        }
                    }
                }
                Act::Wait(n) => {
                    if let Some(w) = &mut self.world {
                        w.tick_scripted();
                    }
                    if n > 1 {
                        self.acts.push_front(Act::Wait(n - 1));
                        return Ok(true);
                    }
                    if let Some(w) = &mut self.world {
                        w.emote = None;
                    }
                }
                Act::Machine(n) => {
                    if n == MACHINE_TICKS {
                        self.machine = MACHINE_TICKS;
                        self.sounds
                            .push(SoundCue::Jingle(music::PKMN_HEALED));
                    }
                    if n > 1 {
                        self.acts.push_front(Act::Machine(n - 1));
                        return Ok(true);
                    }
                }
                Act::UseOn(item) => {
                    self.scene = Scene::UseOn(UseOn::new(&item, &self.party));
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// A text followed by a question stays on screen while the question is asked.
    fn hold_before_question(&self, d: Dialogue) -> Dialogue {
        let asks = matches!(
            self.acts.front(),
            Some(Act::Ask { .. }) | Some(Act::Step(Step::Ask { .. }))
        );
        if asks {
            d.with_end(End::Hold)
        } else {
            d
        }
    }

    /// The current map's object index of `name`.
    fn object(&self, name: &str) -> Option<usize> {
        self.world.as_ref()?.object_index(name)
    }

    fn target(&self, who: &Who) -> Option<Target> {
        match who {
            Who::Player => Some(Target::Player),
            Who::Obj(name) => self.object(name).map(Target::Object),
        }
    }

    /// Where someone stands (or is going).
    fn cell_of(&self, t: Target) -> Option<Cell> {
        let w = self.world.as_ref()?;
        match t {
            Target::Player => Some(w.player.cell),
            Target::Object(i) => w.actor_of(i).map(|a| w.actors[a].mover.cell),
        }
    }

    fn set_path(&mut self, t: Target, path: &[Dir4]) {
        let Some(w) = &mut self.world else {
            return;
        };
        match t {
            Target::Player => path.iter().for_each(|d| w.player_path.push(*d)),
            Target::Object(i) => {
                if let Some(a) = w.actor_of(i) {
                    path.iter().for_each(|d| w.actors[a].path.push(*d));
                }
            }
        }
    }

    fn face(&mut self, t: Target, dir: Dir4) {
        let Some(w) = &mut self.world else {
            return;
        };
        match t {
            Target::Player => w.player.facing = dir,
            Target::Object(i) => {
                if let Some(a) = w.actor_of(i) {
                    w.actors[a].mover.facing = dir;
                }
            }
        }
    }

    /// A walk for `t` to a cell `goal` accepts, over open ground (people other than `t` and
    /// the player are in the way).
    fn path_for(&self, t: Target, goal: impl Fn(Cell) -> bool) -> Option<Vec<Dir4>> {
        let w = self.world.as_ref()?;
        let from = self.cell_of(t)?;
        let me = match t {
            Target::Object(i) => Some(i),
            Target::Player => None,
        };
        find_path(
            from,
            goal,
            |c| {
                if t == Target::Player {
                    w.walkable(c)
                } else {
                    w.open_for(c, me)
                }
            },
            PATH_LIMIT,
        )
    }

    /// Runs one script step; returns whether it waits for something (text, a question, a
    /// walk, a battle, a menu).
    fn step(&mut self, step: Step) -> Result<bool, String> {
        match step {
            Step::Text(label) => {
                let d = self.data.text(&label);
                self.acts.push_front(Act::Say(d));
            }
            Step::TextWith(label, pairs) => {
                let pairs: Vec<(String, String)> = pairs
                    .into_iter()
                    .map(|(k, v)| {
                        let shown = if let Some(sp) = self.data.species(&v) {
                            sp.name.clone()
                        } else if self.data.items.names.contains_key(&v) {
                            self.data.item_name(&v)
                        } else {
                            v
                        };
                        (k, shown)
                    })
                    .collect();
                let d = self.data.text(&label).fill(|k| {
                    pairs
                        .iter()
                        .find(|(key, _)| key == k)
                        .map(|(_, v)| v.clone())
                });
                self.acts.push_front(Act::Say(d));
            }
            Step::Line(text) => {
                let mut lines = text.split('\n');
                let mut d = Dialogue::line(lines.next().unwrap_or_default());
                for l in lines {
                    d = d.then(Break::Next, l);
                }
                self.acts.push_front(Act::Say(d));
            }
            Step::Ask { yes, no } => {
                let wrap = |steps: Vec<Step>| steps.into_iter().map(Act::Step).collect();
                self.acts.push_front(Act::Ask {
                    yes: wrap(yes),
                    no: wrap(no),
                });
            }
            Step::If {
                when,
                then,
                otherwise,
            } => {
                let branch = if when.holds(self) { then } else { otherwise };
                self.push_steps(branch);
            }
            Step::Call(name) => {
                let map = self
                    .world
                    .as_ref()
                    .map(|w| w.map_name().to_string())
                    .unwrap_or_default();
                if let Some(steps) = self
                    .scripts
                    .map(&map)
                    .and_then(|s| s.scripts.get(&name))
                    .cloned()
                {
                    self.push_steps(steps);
                }
            }
            Step::Stop => self.acts.clear(),
            Step::Set(f) => {
                self.flags.insert(f);
            }
            Step::Clear(f) => {
                self.flags.remove(&f);
            }
            Step::Show(name) => {
                let map = self.current_map();
                self.toggle(&map, &name, true);
            }
            Step::Hide(name) => {
                let map = self.current_map();
                self.toggle(&map, &name, false);
            }
            Step::ShowOn(map, name) => self.toggle(&map, &name, true),
            Step::HideOn(map, name) => self.toggle(&map, &name, false),
            Step::Walk(who, path) => {
                if let Some(t) = self.target(&who) {
                    self.set_path(t, &path);
                    self.acts.push_front(Act::WaitWalks);
                }
            }
            Step::WalkTogether(list) => {
                for (who, path) in list {
                    if let Some(t) = self.target(&who) {
                        self.set_path(t, &path);
                    }
                }
                self.acts.push_front(Act::WaitWalks);
            }
            Step::WalkTo(who, (x, y)) => {
                if let Some(t) = self.target(&who) {
                    let goal = (x, y);
                    let path = self.path_for(t, |c| c == goal).or_else(|| {
                        // Taken: as near as a free neighbour.
                        self.path_for(t, |c| {
                            (c.0 - goal.0).abs() + (c.1 - goal.1).abs() == 1
                                && self.world.as_ref().is_some_and(|w| w.walkable(c))
                        })
                    });
                    if let Some(path) = path {
                        self.set_path(t, &path);
                        self.acts.push_front(Act::WaitWalks);
                    }
                }
            }
            Step::Approach(who) => {
                if let Some(t @ Target::Object(_)) = self.target(&who) {
                    let player = self.cell_of(Target::Player).unwrap_or_default();
                    let near = |c: Cell| (c.0 - player.0).abs() + (c.1 - player.1).abs() == 1;
                    if let Some(path) = self.path_for(t, near) {
                        self.set_path(t, &path);
                    }
                    self.acts.push_front(Act::Step(Step::FaceEachOther(who)));
                    self.acts.push_front(Act::WaitWalks);
                }
            }
            Step::LeadTo(who, (x, y)) => {
                if let Some(t @ Target::Object(_)) = self.target(&who) {
                    self.lead(t, (x, y));
                }
            }
            Step::Place(who, cell, dir) => {
                if let Some(Target::Object(i)) = self.target(&who) {
                    if let Some(w) = &mut self.world {
                        // Shown later, it appears there: move the object itself.
                        if let Some(a) = w.actor_of(i) {
                            w.actors[a].mover.place(cell, dir);
                        }
                        self.placed = Some((i, cell, dir));
                    }
                } else if who == Who::Player {
                    if let Some(w) = &mut self.world {
                        w.player.place(cell, dir);
                    }
                }
            }
            Step::Face(who, dir) => {
                if let Some(t) = self.target(&who) {
                    self.face(t, dir);
                }
            }
            Step::FaceEachOther(who) => {
                if let (Some(t), Some(p)) = (self.target(&who), self.cell_of(Target::Player)) {
                    if let Some(c) = self.cell_of(t) {
                        if let Some(d) = toward(p, c) {
                            self.face(Target::Player, d);
                            self.face(t, d.opposite());
                        }
                    }
                }
            }
            Step::Emote(who, kind) => {
                if let Some(t) = self.target(&who) {
                    if let Some(w) = &mut self.world {
                        w.emote = Some((
                            match t {
                                Target::Player => None,
                                Target::Object(i) => Some(i),
                            },
                            kind,
                        ));
                    }
                    self.acts.push_front(Act::Wait(40));
                }
            }
            Step::GiveItem(item, n) => self.acts.push_front(Act::GiveItem { item, count: n }),
            Step::TakeItem(item, n) => {
                take_items(&mut self.bag, &item, n);
            }
            Step::GiveMoney(n) => self.money = (self.money + n).min(999_999),
            Step::GiveMon(species, level) => {
                self.acts.push_front(Act::GiveMon { species, level })
            }
            Step::Battle(f) => {
                let fight = self.script_fight(&f);
                self.acts.push_front(Act::Trainer(fight));
            }
            Step::Heal => self.acts.push_front(Act::Heal),
            Step::Nurse => {
                let acts = self.nurse_acts();
                for a in acts.into_iter().rev() {
                    self.acts.push_front(a);
                }
            }
            Step::Mart(items) => {
                let items = if items.is_empty() {
                    self.talking_mart()
                } else {
                    items
                };
                self.scene = Scene::Mart(Box::new(Mart::new(&self.data, items)));
                return Ok(true);
            }
            Step::Pc => {
                self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
                self.scene = Scene::Pc(Box::new(Pc::new(&self.data, &self.player_name)));
                return Ok(true);
            }
            Step::Warp(map, cell, facing) => self.acts.push_front(Act::Warp { map, cell, facing }),
            Step::Music(song) => self.music = Some(song),
            Step::MapMusic => self.music = None,
            Step::Sfx(name) => self.sounds.push(SoundCue::Sfx(leak(name))),
            Step::Jingle(name) => self.sounds.push(SoundCue::Jingle(leak(name))),
            Step::Wait(n) => self.acts.push_front(Act::Wait(n.max(1))),
            Step::Badge(b) => {
                if !self.badges.contains(&b) {
                    self.badges.push(b);
                }
            }
        }
        Ok(false)
    }

    fn current_map(&self) -> String {
        self.world
            .as_ref()
            .map(|w| w.map_name().to_string())
            .unwrap_or_default()
    }

    fn push_steps(&mut self, steps: Vec<Step>) {
        for s in steps.into_iter().rev() {
            self.acts.push_front(Act::Step(s));
        }
    }

    /// Shows or hides object `name` of `map`.
    fn toggle(&mut self, map: &str, name: &str, show: bool) {
        let Ok(m) = self.data.map(map) else {
            return;
        };
        let Some(index) = m.data.objects.iter().position(|o| o.name == name) else {
            return;
        };
        let hidden = m.data.objects[index].hidden;
        if let Some(w) = &mut self.world {
            w.set_visible(map, index, hidden, show);
            // A person a script placed before showing them stands there.
            if show {
                if let Some((i, cell, dir)) = self.placed.take() {
                    if i == index && w.map_name() == map {
                        if let Some(a) = w.actor_of(i) {
                            w.actors[a].mover.place(cell, dir);
                        }
                    } else {
                        self.placed = Some((i, cell, dir));
                    }
                }
            }
        }
    }

    /// `leader` walks to `goal` with the player one step behind: the player first walks up
    /// to them, then each follows the other's footsteps.
    fn lead(&mut self, leader: Target, goal: Cell) {
        let (Some(start), Some(me)) = (self.cell_of(leader), self.cell_of(Target::Player)) else {
            return;
        };
        let Some(path) = self.path_for(leader, |c| c == goal) else {
            return;
        };
        // Up to the leader first, when not beside them.
        let mut approach = Vec::new();
        let near = |c: Cell| (c.0 - start.0).abs() + (c.1 - start.1).abs() == 1;
        if !near(me) {
            approach = self.path_for(Target::Player, near).unwrap_or_default();
        }
        let mut beside = me;
        for d in &approach {
            beside = d.step(beside, 1);
        }
        let mut follow = Vec::new();
        if let Some(d) = toward(beside, start) {
            follow.push(d);
        }
        follow.extend(path.iter().take(path.len().saturating_sub(1)));
        let Target::Object(i) = leader else {
            return;
        };
        let Some(name) = self
            .world
            .as_ref()
            .and_then(|w| w.map.data.objects.get(i))
            .map(|o| o.name.clone())
        else {
            return;
        };
        // The approach, then both together.
        self.acts.push_front(Act::Step(Step::WalkTogether(vec![
            (Who::Obj(name), path),
            (Who::Player, follow),
        ])));
        if !approach.is_empty() {
            self.acts
                .push_front(Act::Step(Step::Walk(Who::Player, approach)));
        }
    }

    /// The shop of the person being talked to.
    fn talking_mart(&self) -> Vec<String> {
        let (Some(w), Some(i)) = (&self.world, self.talking) else {
            return Vec::new();
        };
        match w.map.data.objects.get(i).map(|o| &o.speech) {
            Some(Speech::Mart(items)) => items.clone(),
            _ => Vec::new(),
        }
    }

    fn script_fight(&self, f: &Fight) -> TrainerFight {
        let party = f
            .party_if
            .iter()
            .find(|(flag, _)| self.flags.contains(flag))
            .map_or(f.party, |(_, p)| *p)
            .max(1) as usize;
        let key = f.object.as_ref().and_then(|o| {
            let w = self.world.as_ref()?;
            Some(defeat_key(w.map_name(), w.object_index(o)?))
        });
        TrainerFight {
            class: f.class.clone(),
            party,
            key,
            event: f.event.clone(),
            end_text: f.end_text.as_ref().map(|l| self.data.text(l)),
            win_text: f.win_text.as_ref().map(|l| self.data.text(l)),
            lose_ok: f.lose_ok,
        }
    }

    /// The centre's healing: welcome, the question, the machine, and goodbye. The town
    /// becomes where a blackout returns to.
    pub(crate) fn nurse_acts(&mut self) -> Vec<Act> {
        if let Some(w) = &self.world {
            self.blackout = w.last_outdoor.clone();
        }
        let d = &self.data;
        let text = |label: &str| Act::Say(d.text(label));
        let mut yes = vec![text("_NeedYourPokemonText")];
        yes.push(Act::Step(Step::Face(
            Who::Obj(self.nurse_name()),
            Dir4::Left,
        )));
        yes.push(Act::Machine(MACHINE_TICKS));
        yes.push(Act::Heal);
        yes.push(Act::Step(Step::Face(
            Who::Obj(self.nurse_name()),
            Dir4::Down,
        )));
        yes.push(text("_PokemonFightingFitText"));
        yes.push(text("_PokemonCenterFarewellText"));
        vec![
            text("_PokemonCenterWelcomeText"),
            text("_ShallWeHealYourPokemonText"),
            Act::Ask {
                yes,
                no: vec![text("_PokemonCenterFarewellText")],
            },
        ]
    }

    fn nurse_name(&self) -> String {
        self.world
            .as_ref()
            .and_then(|w| {
                w.map
                    .data
                    .objects
                    .iter()
                    .find(|o| o.sprite == "nurse")
                    .map(|o| o.name.clone())
            })
            .unwrap_or_default()
    }

    /// What talking to a person or reading a sign does: the map's script for it, else an
    /// item on the ground, a trainer, or what the pack says they say.
    pub(crate) fn speech_acts(
        &mut self,
        speech: &Speech,
        text_id: &str,
        actor: Option<usize>,
    ) -> Vec<Act> {
        let d = &self.data;
        let object = actor.and_then(|a| self.world.as_ref().map(|w| w.actors[a].index));
        if actor.is_some() {
            self.talking = object;
        }
        let map = self
            .world
            .as_ref()
            .map(|w| w.map_name().to_string())
            .unwrap_or_default();
        if let Some(steps) = self
            .scripts
            .map(&map)
            .and_then(|s| s.talk.get(text_id))
            .cloned()
        {
            return steps.into_iter().map(Act::Step).collect();
        }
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
        if let Some(acts) = actor.and_then(|i| self.trainer_acts(i, false)) {
            return acts;
        }
        match speech {
            Speech::Text(label) => vec![Act::Say(d.text(label))],
            Speech::Special(kind) if kind == "pokecenter_nurse" => self.nurse_acts(),
            Speech::Mart(items) => vec![Act::Step(Step::Mart(items.clone()))],
            Speech::Script {
                fallback: Some(label),
                ..
            } => vec![Act::Say(d.text(label))],
            _ => Vec::new(),
        }
    }

    /// A trainer's fight, or what they say once beaten. `seen` when they spotted the player:
    /// the "!" and the walk up come first.
    fn trainer_acts(&self, actor: usize, seen: bool) -> Option<Vec<Act>> {
        let w = self.world.as_ref()?;
        let a = w.actors.get(actor)?;
        let class = a.object.extra.first().filter(|c| c.starts_with("OPP_"))?;
        let party: usize = a.object.extra.get(1)?.parse().ok()?;
        let key = defeat_key(w.map_name(), a.index);
        let header = a.object.trainer.clone();
        let d = &self.data;
        if self.trainer_beaten(w.map_name(), a) {
            return Some(match header.and_then(|h| h.after_text) {
                Some(label) => vec![Act::Say(d.text(&label))],
                None => self.fallback_speech(&a.object.speech),
            });
        }
        let mut acts = Vec::new();
        if seen {
            let name = a.object.name.clone();
            acts.push(Act::Step(Step::Emote(Who::Obj(name.clone()), "shock".into())));
            acts.push(Act::Step(Step::Approach(Who::Obj(name))));
        }
        acts.extend(match header.as_ref().and_then(|h| h.battle_text.clone()) {
            Some(label) => vec![Act::Say(d.text(&label))],
            None => self.fallback_speech(&a.object.speech),
        });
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
            lose_ok: false,
        }));
        Some(acts)
    }

    fn trainer_beaten(&self, map: &str, a: &crate::overworld::Actor) -> bool {
        self.defeated.contains(&defeat_key(map, a.index))
            || a
                .object
                .trainer
                .as_ref()
                .is_some_and(|h| self.flags.contains(&h.event))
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

    /// Finding something hidden: an item (once), a PC, or a text.
    pub(crate) fn hidden_acts(&mut self, index: usize) -> Vec<Act> {
        let Some(w) = &self.world else {
            return Vec::new();
        };
        let Some(h) = w.map.data.hidden.get(index).cloned() else {
            return Vec::new();
        };
        match h.kind.as_str() {
            "HiddenItems" => {
                let flag = format!("HIDDEN_{}_{}_{}", w.map_name(), h.x, h.y);
                if self.flags.contains(&flag) || !self.data.items.names.contains_key(&h.arg) {
                    return Vec::new();
                }
                vec![
                    Act::Flag(flag),
                    Act::GiveItem {
                        item: h.arg.clone(),
                        count: 1,
                    },
                    Act::Say(self.data.text("_FoundHiddenItemText")),
                ]
            }
            "OpenPokemonCenterPC" | "OpenRedsPC" => vec![Act::Step(Step::Pc)],
            _ => {
                let label = format!("_{}Text", h.arg);
                if self.data.texts.contains_key(&label) {
                    vec![Act::Say(self.data.text(&label))]
                } else {
                    Vec::new()
                }
            }
        }
    }

    /// The cells the player stops on: the current map's triggers that would run now, and
    /// the lines of sight of the trainers yet to be beaten.
    pub(crate) fn stop_cells(&self) -> BTreeSet<Cell> {
        let mut out = BTreeSet::new();
        let Some(w) = &self.world else {
            return out;
        };
        if let Some(s) = self.scripts.map(w.map_name()) {
            for t in &s.cells {
                if t.when.holds(self) {
                    out.extend(t.cells.iter().copied());
                }
            }
        }
        for a in &w.actors {
            let Some(h) = &a.object.trainer else {
                continue;
            };
            if h.sight == 0 || self.trainer_beaten(w.map_name(), a) {
                continue;
            }
            let (from, facing) = (a.mover.cell, a.mover.facing);
            for n in 1..=h.sight as i32 {
                let c = facing.step(from, n);
                if !w.in_bounds(c) || w.actors.iter().any(|o| o.mover.occupies(c)) {
                    break;
                }
                out.insert(c);
            }
        }
        out
    }

    /// The player stopped on a stop cell: a trigger's script, or a trainer who saw them.
    pub(crate) fn stepped(&mut self, cell: Cell) {
        let Some(w) = &self.world else {
            return;
        };
        let map = w.map_name().to_string();
        if let Some(s) = self.scripts.map(&map) {
            if let Some(t) = s
                .cells
                .iter()
                .find(|t| t.cells.contains(&cell) && t.when.holds(self))
            {
                let run = t.run.clone();
                self.acts.extend(run.into_iter().map(Act::Step));
                return;
            }
        }
        self.trainer_sight();
    }

    /// A trainer yet to be beaten who sees the player comes over.
    pub(crate) fn trainer_sight(&mut self) {
        let Some(w) = &self.world else {
            return;
        };
        let player = w.player.cell;
        let spotter = w.actors.iter().position(|a| {
            let Some(h) = &a.object.trainer else {
                return false;
            };
            h.sight > 0
                && !self.trainer_beaten(w.map_name(), a)
                && sees(a.mover.cell, a.mover.facing, h.sight, player, |c| {
                    w.in_bounds(c) && !w.actors.iter().any(|o| o.mover.occupies(c))
                })
                .is_some()
        });
        if let Some(i) = spotter {
            if let Some(acts) = self.trainer_acts(i, true) {
                self.acts.extend(acts);
            }
        }
    }

    /// The player arrived on a map: its entry scripts run, and a trainer may see them.
    pub(crate) fn entered_map(&mut self) {
        let Some(w) = &self.world else {
            return;
        };
        let map = w.map_name().to_string();
        self.entered = map.clone();
        self.music = None;
        if let Some(s) = self.scripts.map(&map) {
            let runs: Vec<Vec<Step>> = s
                .enter
                .iter()
                .filter(|r| r.when.holds(self))
                .map(|r| r.run.clone())
                .collect();
            for run in runs {
                self.acts.extend(run.into_iter().map(Act::Step));
            }
        }
    }

    /// The bag from the start menu: USE on the item under the cursor.
    pub(crate) fn tick_bag(&mut self, pad: &crate::input::Pad, mut menu: MenuCursor) -> Scene {
        if let Some((_, dy)) = pad.dir_pressed() {
            menu.step(0, dy);
        }
        if pad.b_pressed {
            return self.start_menu_scene("ITEM");
        }
        if !pad.a_pressed {
            return Scene::Bag(menu);
        }
        self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
        let Some((item, _)) = self.bag.get(menu.index()).cloned() else {
            return self.start_menu_scene("ITEM");
        };
        let field = field_use(&self.data, &item);
        match field {
            FieldUse::OnMon => {
                if self.party.is_empty() {
                    self.say(Dialogue::line("You don't have any").then(Break::Next, "POKéMON!"));
                    return Scene::Bag(menu);
                }
                Scene::UseOn(UseOn::new(&item, &self.party))
            }
            FieldUse::Machine(mv) => {
                let name = self.data.move_name(&mv);
                self.string = name;
                self.acts
                    .push_back(Act::Say(self.data.text("_BootedUpTMText")));
                self.acts
                    .push_back(Act::Say(self.data.text("_TeachMachineMoveText")));
                self.acts.push_back(Act::Ask {
                    yes: vec![Act::UseOn(item.clone())],
                    no: Vec::new(),
                });
                Scene::World
            }
            FieldUse::Repel(steps) => {
                take_items(&mut self.bag, &item, 1);
                self.repel = steps;
                self.say(
                    Dialogue::line(format!("{} used", self.player_name))
                        .then(Break::Next, format!("{}!", self.data.item_name(&item))),
                );
                menu.set_items(self.bag.len() + 1);
                Scene::Bag(menu)
            }
            FieldUse::EscapeRope => {
                let dungeon = self.world.as_ref().is_some_and(|w| {
                    !w.is_outdoor(&self.data)
                        && matches!(
                            w.tileset.rules.name.as_str(),
                            "cavern" | "forest" | "facility" | "cemetery" | "underground"
                        )
                });
                if !dungeon {
                    self.say(Dialogue::line("This isn't the").then(Break::Next, "time to use that!"));
                    return Scene::Bag(menu);
                }
                take_items(&mut self.bag, &item, 1);
                let town = self.blackout.clone();
                let cell = self.data.fly_warp(&town).unwrap_or((5, 6));
                self.acts.push_back(Act::Warp {
                    map: town,
                    cell,
                    facing: Dir4::Down,
                });
                Scene::World
            }
            FieldUse::No => {
                self.say(Dialogue::line("This isn't the").then(Break::Next, "time to use that!"));
                Scene::Bag(menu)
            }
        }
    }

    fn start_menu_scene(&self, item: &str) -> Scene {
        let items = {
            let mut v = vec!["POKéMON", "ITEM", "PLAYER", "SAVE", "OPTION", "EXIT"];
            if self.flags.contains("EVENT_GOT_POKEDEX") {
                v.insert(0, "POKéDEX");
            }
            v
        };
        let mut menu = MenuCursor::list(items.len()).wrapping();
        menu.select(items.iter().position(|i| *i == item).unwrap_or(0));
        Scene::StartMenu(menu)
    }

    /// Uses `item` on party creature `i` in the field.
    pub(crate) fn use_item_on(&mut self, item: &str, i: usize) -> Scene {
        let back = |s: &Self| {
            let mut menu = MenuCursor::list(s.bag.len() + 1).windowed(4);
            if let Some(k) = s.bag.iter().position(|(id, _)| id == item) {
                menu.select(k);
            }
            Scene::Bag(menu)
        };
        let Some(mon) = self.party.get(i) else {
            return back(self);
        };
        let nick = mon.nick.clone();
        let data = &self.data;
        let no_effect = Dialogue::line("It won't have any").then(Break::Next, "effect.");
        // Machines teach their move.
        if let Some(mv) = data.machine_move(item).map(str::to_string) {
            let can = data
                .species(&mon.species)
                .is_some_and(|sp| sp.tmhm.iter().any(|m| *m == mv));
            let name = data.move_name(&mv);
            if !can {
                self.say(
                    Dialogue::line(format!("{nick} is not"))
                        .then(Break::Next, format!("compatible with {name}.")),
                );
                return Scene::World;
            }
            if mon.knows(&mv) {
                self.say(
                    Dialogue::line(format!("{nick} knows"))
                        .then(Break::Next, format!("{name}.")),
                );
                return Scene::World;
            }
            // Machines are used up (HMs are not).
            if item.starts_with("TM_") {
                take_items(&mut self.bag, item, 1);
            }
            let learned_now = self.party[i].moves.len() < 4;
            self.teach(i, &mv);
            if learned_now {
                self.sounds.push(SoundCue::Sfx(sfx::LEVEL_UP));
                self.say(
                    Dialogue::line(format!("{nick} learned"))
                        .then(Break::Next, format!("{name}!")),
                );
                return Scene::World;
            }
            // The forget-a-move questions are open.
            return std::mem::replace(&mut self.scene, Scene::World);
        }
        let max = mon.max_hp(data);
        if self.evolve_with_item(i, item) {
            take_items(&mut self.bag, item, 1);
            return std::mem::replace(&mut self.scene, Scene::World);
        }
        let mon = &mut self.party[i];
        let line = match battle_item(item) {
            Some(BattleItem::Heal(n)) if !mon.fainted() && mon.hp < max => {
                let before = mon.hp;
                mon.hp = (mon.hp + n).min(max);
                Some(
                    Dialogue::line(format!("{nick} recovered"))
                        .then(Break::Next, format!("by {}!", mon.hp - before)),
                )
            }
            Some(BattleItem::FullRestore) if !mon.fainted() && (mon.hp < max || mon.status.is_some()) => {
                mon.hp = max;
                mon.cure();
                Some(Dialogue::line(format!("{nick}'s HP")).then(Break::Next, "was restored."))
            }
            Some(BattleItem::Cure(which)) if !mon.fainted() && mon.status.is_some() => {
                let cures = match which {
                    None => true,
                    Some(s) => mon.has_status(s),
                };
                cures.then(|| {
                    mon.cure();
                    Dialogue::line(format!("{nick} is")).then(Break::Next, "healthy again.")
                })
            }
            _ => match item {
                "REVIVE" | "MAX_REVIVE" if mon.fainted() => {
                    mon.hp = if item == "REVIVE" { (max / 2).max(1) } else { max };
                    Some(
                        Dialogue::line(format!("{nick} is"))
                            .then(Break::Next, "revitalized!"),
                    )
                }
                _ => None,
            },
        };
        match line {
            Some(d) => {
                take_items(&mut self.bag, item, 1);
                self.sounds.push(SoundCue::Jingle(music::PKMN_HEALED));
                self.say(d);
                Scene::World
            }
            None => {
                self.say(no_effect);
                back(self)
            }
        }
    }
}

/// What using an item from the bag in the field does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FieldUse {
    /// Used on a party creature (potions, cures, revives, stones).
    OnMon,
    /// A machine teaching this move.
    Machine(String),
    Repel(u32),
    EscapeRope,
    No,
}

fn field_use(data: &crate::data::GameData, item: &str) -> FieldUse {
    if let Some(mv) = data.machine_move(item) {
        return FieldUse::Machine(mv.to_string());
    }
    match item {
        "REPEL" => return FieldUse::Repel(100),
        "SUPER_REPEL" => return FieldUse::Repel(200),
        "MAX_REPEL" => return FieldUse::Repel(250),
        "ESCAPE_ROPE" => return FieldUse::EscapeRope,
        "REVIVE" | "MAX_REVIVE" | "MOON_STONE" | "FIRE_STONE" | "THUNDER_STONE"
        | "WATER_STONE" | "LEAF_STONE" => return FieldUse::OnMon,
        _ => {}
    }
    match battle_item(item) {
        Some(BattleItem::Heal(_) | BattleItem::FullRestore | BattleItem::Cure(_)) => {
            FieldUse::OnMon
        }
        _ if heals(item).is_some() => FieldUse::OnMon,
        _ => FieldUse::No,
    }
}

/// The direction from `from` to a neighbour `to`, or the main way towards a further one.
fn toward(from: Cell, to: Cell) -> Option<Dir4> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx == 0 && dy == 0 {
        return None;
    }
    Some(if dx.abs() >= dy.abs() {
        if dx > 0 {
            Dir4::Right
        } else {
            Dir4::Left
        }
    } else if dy > 0 {
        Dir4::Down
    } else {
        Dir4::Up
    })
}

/// Sound names from scripts, kept for the life of the program (a handful of short names).
fn leak(name: String) -> &'static str {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut names) = NAMES.lock() else {
        return "";
    };
    if let Some(n) = names.iter().find(|n| **n == name) {
        return n;
    }
    let n: &'static str = Box::leak(name.into_boxed_str());
    names.push(n);
    n
}
