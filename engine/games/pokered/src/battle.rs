//! Wild battles: the menus, turn order, damage, accuracy, stat stages, catching, running and
//! experience, by the first generation's rules. Each choice works out the whole turn at once
//! and queues what the player sees (messages, HP bars draining, a creature fainting), which
//! then plays out a tick at a time.

use std::collections::VecDeque;

use euc_math::{Rng, StreamId};
use euc_narrative::dialogue::{Break, Dialogue, TextBox};
use euc_renderer::{CanvasFrame, CanvasQuad};
use euc_ui::MenuCursor;

use crate::data::GameData;
use crate::gfx::{Ink, Palette, Textures};
use crate::input::Pad;
use crate::mon::{exp_reward, Gain, Mon};
use crate::pack::paths;
use crate::sound::{sfx, victory_music, BattleKind, SoundCue};
use crate::text_box_params;

/// How a battle ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Won,
    Ran,
    Caught(Box<Mon>),
    /// Every creature in the party fainted.
    Lost,
}

/// Stat stages: attack, defense, speed, special, accuracy, evasion; -6 to +6.
type Stages = [i32; 6];
const STAGE_NAMES: [&str; 6] = ["ATTACK", "DEFENSE", "SPEED", "SPECIAL", "ACCURACY", "EVADE"];

/// The stage multiplier, as the original's table of hundredths.
fn stage_mult(stage: i32) -> u32 {
    const TABLE: [u32; 13] = [25, 28, 33, 40, 50, 66, 100, 150, 200, 250, 300, 350, 400];
    TABLE[(stage.clamp(-6, 6) + 6) as usize]
}

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Text(Dialogue),
    /// Drain a side's shown HP to its real HP.
    Hp {
        enemy: bool,
    },
    /// Blink a side after a hit.
    Hit {
        enemy: bool,
    },
    Faint {
        enemy: bool,
    },
    /// Send out the party creature at this index.
    SendOut(usize),
    End(Outcome),
    /// Ask the player to pick another creature after theirs fainted.
    ForceSwitch,
    /// A sound, in its place among the steps.
    Sound(SoundCue),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Playing,
    Menu,
    Moves,
    Party { forced: bool },
    Bag,
    Done,
}

/// What a side does this turn.
#[derive(Clone, Debug)]
enum Action {
    Move(usize),
    Switch(usize),
    Item(String),
    Run,
}

/// A wild battle in progress.
pub struct Battle {
    pub enemy: Mon,
    /// The party's creature in front.
    pub active: usize,
    stages: [Stages; 2],
    queue: VecDeque<Step>,
    text: Option<TextBox>,
    mode: Mode,
    menu: MenuCursor,
    moves: MenuCursor,
    party_menu: MenuCursor,
    bag_menu: MenuCursor,
    shown_hp: [u32; 2],
    blink: (bool, u32),
    fainted_shown: [bool; 2],
    run_attempts: u32,
    rng: Rng,
    outcome: Option<Outcome>,
    /// Sounds since the session last took them.
    pub sounds: Vec<SoundCue>,
}

/// What the battle can see of the player.
pub struct PlayerSide<'a> {
    pub name: &'a str,
    pub party: &'a mut Vec<Mon>,
    pub bag: &'a mut Vec<(String, u32)>,
}

impl Battle {
    /// A battle against `enemy`, with the first creature that can fight in front.
    pub fn wild(data: &GameData, enemy: Mon, party: &[Mon], seed: u64) -> Self {
        let active = party.iter().position(|m| !m.fainted()).unwrap_or(0);
        let mut b = Self {
            shown_hp: [party.get(active).map_or(0, |m| m.hp), enemy.hp],
            enemy,
            active,
            stages: [[0; 6]; 2],
            queue: VecDeque::new(),
            text: None,
            mode: Mode::Playing,
            menu: MenuCursor::grid(4, 2),
            moves: MenuCursor::list(1).wrapping(),
            party_menu: MenuCursor::list(party.len().max(1)),
            bag_menu: MenuCursor::list(1),
            blink: (false, 0),
            fainted_shown: [false; 2],
            run_attempts: 0,
            rng: Rng::stream(seed, StreamId(0x4241_5454)),
            outcome: None,
            sounds: Vec::new(),
        };
        let enemy_name = b.enemy.nick.clone();
        b.sound(SoundCue::Cry(b.enemy.species.clone()));
        b.say(
            data.text("_WildMonAppearedText")
                .fill(|k| (k == "wEnemyMonNick").then(|| enemy_name.clone())),
        );
        if let Some(m) = party.get(active) {
            b.say(Dialogue::line(format!("Go! {}!", m.nick)));
            b.sound(SoundCue::Cry(m.species.clone()));
        }
        b
    }

    /// Queues a sound among the steps.
    fn sound(&mut self, cue: SoundCue) {
        self.queue.push_back(Step::Sound(cue));
    }

    /// How it ended, once it has.
    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    fn say(&mut self, d: Dialogue) {
        self.queue.push_back(Step::Text(d));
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
        let menu = !matches!(self.mode, Mode::Playing | Mode::Done);
        let text = self.text.as_ref().is_some_and(|t| t.waiting());
        if (menu && pad.a_pressed) || (text && (pad.a_pressed || pad.b_pressed)) {
            self.sounds.push(SoundCue::Ui(sfx::PRESS_AB));
        }
        match self.mode {
            Mode::Playing => self.play(data, pad, side),
            Mode::Menu => self.choose(data, pad, side),
            Mode::Moves => self.choose_move(data, pad, side),
            Mode::Party { forced } => self.choose_mon(data, pad, side, forced),
            Mode::Bag => self.choose_item(data, pad, side),
            Mode::Done => {}
        }
    }

    fn play(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>) {
        if let Some(tb) = &mut self.text {
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                self.text = None;
            }
            return;
        }
        let Some(step) = self.queue.pop_front() else {
            self.mode = Mode::Menu;
            return;
        };
        match step {
            Step::Text(d) => {
                self.text = Some(TextBox::new(fill_player(d, side.name), text_box_params()))
            }
            Step::Hp { enemy } => {
                let i = usize::from(enemy);
                let target = if enemy {
                    self.enemy.hp
                } else {
                    side.party.get(self.active).map_or(0, |m| m.hp)
                };
                if self.shown_hp[i] != target {
                    // One HP a tick, as the bar drains or fills.
                    self.shown_hp[i] = if self.shown_hp[i] > target {
                        self.shown_hp[i] - 1
                    } else {
                        self.shown_hp[i] + 1
                    };
                    self.queue.push_front(Step::Hp { enemy });
                }
            }
            Step::Hit { enemy } => self.blink = (enemy, 18),
            Step::Faint { enemy } => self.fainted_shown[usize::from(enemy)] = true,
            Step::Sound(cue) => self.sounds.push(cue),
            Step::SendOut(i) => {
                if let Some(m) = side.party.get(i) {
                    self.sounds.push(SoundCue::Cry(m.species.clone()));
                }
                self.active = i;
                self.stages[0] = [0; 6];
                self.fainted_shown[0] = false;
                self.shown_hp[0] = side.party.get(i).map_or(0, |m| m.hp);
            }
            Step::End(outcome) => {
                self.mode = Mode::Done;
                self.outcome = Some(outcome);
            }
            Step::ForceSwitch => {
                self.party_menu = MenuCursor::list(side.party.len().max(1));
                self.mode = Mode::Party { forced: true };
            }
        }
        let _ = data;
    }

    fn choose(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>) {
        if let Some((dx, dy)) = pad.dir_pressed() {
            self.menu.step(dx, dy);
        }
        if !pad.a_pressed {
            return;
        }
        match self.menu.index() {
            0 => {
                let n = side
                    .party
                    .get(self.active)
                    .map_or(1, |m| m.moves.len().max(1));
                self.moves.set_items(n);
                self.mode = Mode::Moves;
            }
            1 => {
                self.party_menu = MenuCursor::list(side.party.len().max(1));
                self.mode = Mode::Party { forced: false };
            }
            2 => {
                self.bag_menu = MenuCursor::list(side.bag.len() + 1).windowed(3);
                self.mode = Mode::Bag;
            }
            _ => self.turn(data, side, Action::Run),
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
        if pad.a_pressed {
            let i = self.moves.index();
            let has_pp = side.party[self.active]
                .moves
                .get(i)
                .is_some_and(|m| m.pp > 0);
            let any_pp = side.party[self.active].moves.iter().any(|m| m.pp > 0);
            if !any_pp {
                // With no PP left anywhere the original struggles; this build skips the turn.
                self.say(Dialogue::line(format!(
                    "{} has no moves left!",
                    side.party[self.active].nick
                )));
                self.mode = Mode::Playing;
            } else if has_pp {
                self.turn(data, side, Action::Move(i));
            } else {
                self.say(Dialogue::line("No PP left for this move!"));
                self.mode = Mode::Playing;
            }
        }
    }

    fn choose_mon(&mut self, data: &GameData, pad: &Pad, side: &mut PlayerSide<'_>, forced: bool) {
        if let Some((_, dy)) = pad.dir_pressed() {
            self.party_menu.step(0, dy);
        }
        if pad.b_pressed && !forced {
            self.mode = Mode::Menu;
            return;
        }
        if !pad.a_pressed {
            return;
        }
        let i = self.party_menu.index();
        let Some(mon) = side.party.get(i) else {
            return;
        };
        if mon.fainted() {
            self.say(Dialogue::line("It can't fight now!"));
            self.mode = Mode::Playing;
            if forced {
                self.queue.push_back(Step::ForceSwitch);
            }
        } else if i == self.active && !forced {
            self.say(Dialogue::line(format!("{} is already out!", mon.nick)));
            self.mode = Mode::Playing;
        } else if forced {
            self.queue.push_back(Step::SendOut(i));
            self.say(Dialogue::line(format!("Go! {}!", mon.nick)));
            self.mode = Mode::Playing;
        } else {
            self.turn(data, side, Action::Switch(i));
        }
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
        if is_ball(&item) || heals(&item).is_some() {
            self.turn(data, side, Action::Item(item));
        } else {
            self.say(Dialogue::line("That can't be used now."));
            self.mode = Mode::Playing;
        }
    }

    /// Works out a whole turn: the player's action, then the enemy's move if it still can.
    fn turn(&mut self, data: &GameData, side: &mut PlayerSide<'_>, action: Action) {
        self.mode = Mode::Playing;
        let enemy_move = self.enemy_choice();
        match action {
            Action::Run => {
                if self.try_run(data, side) {
                    self.sound(SoundCue::Sfx(sfx::RUN));
                    self.say(data.text("_GotAwayText"));
                    self.queue.push_back(Step::End(Outcome::Ran));
                    return;
                }
                self.say(data.text("_CantEscapeText"));
                self.enemy_acts(data, side, enemy_move);
            }
            Action::Switch(i) => {
                let old = side.party[self.active].nick.clone();
                self.say(Dialogue::line(format!("{old}, come back!")));
                self.queue.push_back(Step::SendOut(i));
                self.say(Dialogue::line(format!("Go! {}!", side.party[i].nick)));
                self.active = i;
                self.stages[0] = [0; 6];
                self.enemy_acts(data, side, enemy_move);
            }
            Action::Item(item) => {
                take_item(side.bag, &item);
                self.say(
                    Dialogue::line(format!("{} used", side.name))
                        .then(Break::Next, format!("{}!", data.item_name(&item))),
                );
                if is_ball(&item) {
                    self.sound(SoundCue::Sfx(sfx::BALL_TOSS));
                    if self.throw_ball(data, &item) {
                        let caught = self.enemy.clone();
                        let name = caught.nick.clone();
                        self.sound(SoundCue::Jingle(sfx::CAUGHT_MON));
                        self.say(
                            data.text("_ItemUseBallText05")
                                .fill(|k| (k == "wEnemyMonNick").then(|| name.clone())),
                        );
                        self.queue
                            .push_back(Step::End(Outcome::Caught(Box::new(caught))));
                        return;
                    }
                    self.sound(SoundCue::Sfx(sfx::BALL_POOF));
                    self.say(Dialogue::line("Oh no! It got out").then(Break::Next, "of the ball!"));
                } else if let Some(amount) = heals(&item) {
                    let max = side.party[self.active].max_hp(data);
                    let mon = &mut side.party[self.active];
                    mon.hp = (mon.hp + amount).min(max);
                    self.queue.push_back(Step::Hp { enemy: false });
                    self.say(
                        Dialogue::line(format!("{}'s HP", mon.nick))
                            .then(Break::Next, "was restored."),
                    );
                }
                self.enemy_acts(data, side, enemy_move);
            }
            Action::Move(i) => {
                let player_first = self.player_goes_first(data, side, i, enemy_move);
                if player_first {
                    self.attack(data, side, false, i);
                    if !self.enemy.fainted() {
                        self.enemy_acts(data, side, enemy_move);
                    }
                } else {
                    self.enemy_acts(data, side, enemy_move);
                    if !side.party[self.active].fainted() {
                        self.attack(data, side, false, i);
                    }
                }
            }
        }
        self.after_turn(data, side);
    }

    fn enemy_choice(&mut self) -> Option<usize> {
        let usable: Vec<usize> = (0..self.enemy.moves.len())
            .filter(|&i| self.enemy.moves[i].pp > 0)
            .collect();
        if usable.is_empty() {
            None
        } else {
            Some(usable[self.rng.range_u32(0..usable.len() as u32) as usize])
        }
    }

    fn enemy_acts(&mut self, data: &GameData, side: &mut PlayerSide<'_>, choice: Option<usize>) {
        if self.enemy.fainted() {
            return;
        }
        match choice {
            Some(i) => self.attack(data, side, true, i),
            None => self.say(Dialogue::line(format!(
                "Enemy {} can't move!",
                self.enemy.nick
            ))),
        }
    }

    fn speed(&self, data: &GameData, mon: &Mon, enemy: bool) -> u32 {
        let base = data.species(&mon.species).map_or(1, |s| mon.stats(s)[3]);
        let mut s = base * stage_mult(self.stages[usize::from(enemy)][2]) / 100;
        if mon.status.as_deref() == Some("PAR") {
            s /= 4;
        }
        s.max(1)
    }

    fn player_goes_first(
        &mut self,
        data: &GameData,
        side: &PlayerSide<'_>,
        i: usize,
        enemy: Option<usize>,
    ) -> bool {
        let quick = |m: &Mon, k: Option<usize>| {
            k.and_then(|k| m.moves.get(k))
                .is_some_and(|m| m.id == "QUICK_ATTACK")
        };
        let (pq, eq) = (
            quick(&side.party[self.active], Some(i)),
            quick(&self.enemy, enemy),
        );
        if pq != eq {
            return pq;
        }
        let ps = self.speed(data, &side.party[self.active], false);
        let es = self.speed(data, &self.enemy, true);
        if ps != es {
            ps > es
        } else {
            self.rng.range_u32(0..2) == 0
        }
    }

    /// One side uses move `slot`.
    fn attack(
        &mut self,
        data: &GameData,
        side: &mut PlayerSide<'_>,
        enemy_side: bool,
        slot: usize,
    ) {
        let (atk_mon, def_mon) = if enemy_side {
            (self.enemy.clone(), side.party[self.active].clone())
        } else {
            (side.party[self.active].clone(), self.enemy.clone())
        };
        let Some(known) = atk_mon.moves.get(slot).cloned() else {
            return;
        };
        let Some(mv) = data.move_data(&known.id).cloned() else {
            return;
        };
        // Spend the PP.
        {
            let user = if enemy_side {
                &mut self.enemy
            } else {
                &mut side.party[self.active]
            };
            if let Some(m) = user.moves.get_mut(slot) {
                m.pp = m.pp.saturating_sub(1);
            }
        }
        let prefix = if enemy_side { "Enemy " } else { "" };
        self.say(
            Dialogue::line(format!("{prefix}{}", atk_mon.nick))
                .then(Break::Next, format!("used {}!", mv.name)),
        );
        let (ai, di) = (usize::from(enemy_side), usize::from(!enemy_side));
        // Accuracy, with the user's accuracy and the target's evasion stages.
        let mut acc = mv.accuracy * 255 / 100;
        acc = acc * stage_mult(self.stages[ai][4]) / 100;
        acc = acc * stage_mult(-self.stages[di][5]) / 100;
        let hit = self.rng.range_u32(0..256) < acc.min(255);
        if !hit {
            self.say(
                Dialogue::line(format!("{prefix}{}'s", atk_mon.nick))
                    .then(Break::Next, "attack missed!"),
            );
            return;
        }
        let (atk_species, def_species) = match (
            data.species(&atk_mon.species),
            data.species(&def_mon.species),
        ) {
            (Some(a), Some(d)) => (a.clone(), d.clone()),
            _ => return,
        };
        if mv.power > 0 {
            let special = data.is_special(&mv.kind);
            let (a_i, d_i) = if special { (4, 4) } else { (1, 2) };
            // Critical hits: a speed-based chance, eight times for the high-crit moves.
            let mut crit_chance = atk_species.base[3] / 2;
            if matches!(
                mv.id.as_str(),
                "KARATE_CHOP" | "RAZOR_LEAF" | "CRABHAMMER" | "SLASH"
            ) {
                crit_chance = (crit_chance * 8).min(255);
            }
            let crit = self.rng.range_u32(0..256) < crit_chance;
            let a_stats = atk_mon.stats(&atk_species);
            let d_stats = def_mon.stats(&def_species);
            let stage = |s: &Stages, k: usize| {
                if crit {
                    0
                } else {
                    s[if k == 4 { 3 } else { k - 1 }]
                }
            };
            let mut a = a_stats[a_i] * stage_mult(stage(&self.stages[ai], a_i)) / 100;
            let mut d = d_stats[d_i] * stage_mult(stage(&self.stages[di], d_i)) / 100;
            if a > 255 || d > 255 {
                a /= 4;
                d /= 4;
            }
            let level = if crit {
                atk_mon.level * 2
            } else {
                atk_mon.level
            };
            let mut dmg = ((2 * level / 5 + 2) * mv.power * a.max(1) / d.max(1)) / 50 + 2;
            if atk_species.types.contains(&mv.kind) {
                dmg = dmg * 3 / 2;
            }
            let mut eff = 10u32;
            let mut types = vec![def_species.types[0].clone()];
            if def_species.types[1] != def_species.types[0] {
                types.push(def_species.types[1].clone());
            }
            for t in &types {
                let m = data.matchup(&mv.kind, t);
                dmg = dmg * m / 10;
                eff = eff * m / 10;
            }
            if eff == 0 {
                self.say(Dialogue::line("It doesn't affect").then(
                    Break::Next,
                    format!(
                        "{}!",
                        if enemy_side {
                            def_mon.nick.clone()
                        } else {
                            format!("Enemy {}", def_mon.nick)
                        }
                    ),
                ));
                return;
            }
            if dmg > 1 {
                dmg = dmg * self.rng.range_u32(217..256) / 255;
            }
            let dmg = dmg.max(1);
            let target = if enemy_side {
                &mut side.party[self.active]
            } else {
                &mut self.enemy
            };
            target.hp = target.hp.saturating_sub(dmg);
            self.sound(SoundCue::Sfx(match eff {
                e if e > 10 => sfx::SUPER_EFFECTIVE,
                e if e < 10 => sfx::NOT_VERY_EFFECTIVE,
                _ => sfx::DAMAGE,
            }));
            self.queue.push_back(Step::Hit { enemy: !enemy_side });
            self.queue.push_back(Step::Hp { enemy: !enemy_side });
            if crit {
                self.say(data.text("_CriticalHitText"));
            }
            if eff > 10 {
                self.say(data.text("_SuperEffectiveText"));
            } else if eff < 10 {
                self.say(data.text("_NotVeryEffectiveText"));
            }
        }
        self.effect(data, &mv.effect, mv.power, enemy_side, &atk_mon, &def_mon);
    }

    /// The stat-stage effects; any other effect does nothing yet (and says so when the move
    /// does no damage either).
    fn effect(
        &mut self,
        data: &GameData,
        effect: &str,
        power: u32,
        enemy_side: bool,
        user: &Mon,
        target: &Mon,
    ) {
        let parse = |e: &str| -> Option<(usize, i32, bool)> {
            let e = e.strip_suffix("_EFFECT")?;
            let (stat, rest) = e.rsplit_once('_')?;
            let (dir, n) = rest.split_at(rest.len() - 1);
            let n: i32 = n.parse().ok()?;
            let k = match stat {
                "ATTACK" => 0,
                "DEFENSE" => 1,
                "SPEED" => 2,
                "SPECIAL" => 3,
                "ACCURACY" => 4,
                "EVASION" => 5,
                _ => return None,
            };
            match dir {
                "UP" => Some((k, n, true)),
                "DOWN" => Some((k, n, false)),
                _ => None,
            }
        };
        // Side effects of damaging moves (STAT_DOWN_SIDE_EFFECT and the like) are left out.
        let Some((k, n, up)) = parse(effect).filter(|_| !effect.contains("SIDE")) else {
            if power == 0 && effect != "NO_ADDITIONAL_EFFECT" {
                self.say(data.text("_NothingHappenedText"));
            }
            return;
        };
        let (who, name) = if up {
            (usize::from(enemy_side), mon_name(user, enemy_side))
        } else {
            (usize::from(!enemy_side), mon_name(target, !enemy_side))
        };
        let s = &mut self.stages[who][k];
        let before = *s;
        *s = (*s + if up { n } else { -n }).clamp(-6, 6);
        if *s == before {
            self.say(data.text("_NothingHappenedText"));
            return;
        }
        let how = match (up, n) {
            (true, 1) => "rose!",
            (true, _) => "greatly rose!",
            (false, 1) => "fell!",
            (false, _) => "greatly fell!",
        };
        self.say(
            Dialogue::line(format!("{name}'s"))
                .then(Break::Next, format!("{} {how}", STAGE_NAMES[k])),
        );
    }

    /// Faints, experience, and the end of the battle.
    fn after_turn(&mut self, data: &GameData, side: &mut PlayerSide<'_>) {
        if self.enemy.fainted() {
            self.sound(SoundCue::Sfx(sfx::FAINT_FALL));
            self.queue.push_back(Step::Faint { enemy: true });
            let name = self.enemy.nick.clone();
            self.say(
                data.text("_EnemyMonFaintedText")
                    .fill(|k| (k == "wEnemyMonNick").then(|| name.clone())),
            );
            self.sound(SoundCue::Music(victory_music(BattleKind::Wild)));
            if let Some(foe) = data.species(&self.enemy.species).cloned() {
                let exp = exp_reward(&foe, self.enemy.level, false);
                let mon = &mut side.party[self.active];
                self.queue.push_back(Step::Text(
                    Dialogue::line(format!("{} gained", mon.nick))
                        .then(Break::Next, format!("{exp} EXP. Points!")),
                ));
                for gain in mon.gain(data, exp, &foe) {
                    let nick = mon.nick.clone();
                    if matches!(gain, Gain::Level(_)) {
                        self.queue
                            .push_back(Step::Sound(SoundCue::Jingle(sfx::LEVEL_UP)));
                    }
                    let d = match gain {
                        Gain::Level(lv) => data.text("_GrewLevelText").fill(|k| match k {
                            "STRING" => Some(nick.clone()),
                            "NUM" => Some(lv.to_string()),
                            _ => None,
                        }),
                        Gain::Learned(m) => Dialogue::line(format!("{nick} learned")).then(
                            Break::Next,
                            format!(
                                "{}!",
                                data.move_data(&m).map_or(m.clone(), |d| d.name.clone())
                            ),
                        ),
                        Gain::CouldNotLearn(m) => Dialogue::line(format!("{nick} can't learn"))
                            .then(
                                Break::Next,
                                format!(
                                    "{}!",
                                    data.move_data(&m).map_or(m.clone(), |d| d.name.clone())
                                ),
                            ),
                    };
                    self.queue.push_back(Step::Text(d));
                }
                self.queue.push_back(Step::Hp { enemy: false });
            }
            self.queue.push_back(Step::End(Outcome::Won));
            return;
        }
        if side.party[self.active].fainted() {
            self.sound(SoundCue::Sfx(sfx::FAINT_THUD));
            self.queue.push_back(Step::Faint { enemy: false });
            let name = side.party[self.active].nick.clone();
            self.say(Dialogue::line(name).then(Break::Next, "fainted!"));
            if side.party.iter().any(|m| !m.fainted()) {
                self.queue.push_back(Step::ForceSwitch);
            } else {
                self.say(
                    Dialogue::line(format!("{} has no", side.name))
                        .then(Break::Next, "POKéMON able to fight!")
                        .then(Break::Page, format!("{} hurried", side.name))
                        .then(Break::Next, "home!"),
                );
                self.queue.push_back(Step::End(Outcome::Lost));
            }
        }
    }

    fn try_run(&mut self, data: &GameData, side: &PlayerSide<'_>) -> bool {
        self.run_attempts += 1;
        let ps = self.speed(data, &side.party[self.active], false);
        let es = self.speed(data, &self.enemy, true);
        if ps >= es {
            return true;
        }
        let div = (es / 4) % 256;
        if div == 0 {
            return true;
        }
        let f = ps * 32 / div + 30 * (self.run_attempts - 1);
        f > 255 || self.rng.range_u32(0..256) < f
    }

    /// The first generation's capture check.
    fn throw_ball(&mut self, data: &GameData, ball: &str) -> bool {
        if ball == "MASTER_BALL" {
            return true;
        }
        let range = match ball {
            "POKE_BALL" => 256,
            "GREAT_BALL" => 201,
            _ => 151,
        };
        let r1 = self.rng.range_u32(0..range);
        let status_bonus = match self.enemy.status.as_deref() {
            Some("SLP") | Some("FRZ") => 25,
            Some(_) => 12,
            None => 0,
        };
        if r1 < status_bonus {
            return true;
        }
        let Some(species) = data.species(&self.enemy.species) else {
            return false;
        };
        if r1 - status_bonus > species.catch_rate {
            return false;
        }
        let max = self.enemy.stats(species)[0];
        let ball_factor = if ball == "GREAT_BALL" { 8 } else { 12 };
        let f = (max * 255 / ball_factor) / (self.enemy.hp / 4).max(1);
        self.rng.range_u32(0..256) <= f.min(255)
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
        let blinking = |enemy: bool| {
            self.blink.1 > 0 && self.blink.0 == enemy && (self.blink.1 / 3).is_multiple_of(2)
        };
        // The enemy's picture, top right, standing on the bottom of a 7x7-tile square.
        if let Some(sp) = data.species(&self.enemy.species) {
            if !self.fainted_shown[1] && !blinking(true) {
                let pal: Palette = data.palette(&sp.palette);
                let t = tex.get(&data.content, &paths::front(&sp.pic), &pal, false)?;
                let x = 96 + (56 - t.w as i32) / 2;
                let y = 56 - t.h as i32;
                frame.push(CanvasQuad::new(t.id, [0, 0, t.w, t.h], [x, y]));
            }
            self.hud(
                frame,
                ink,
                &self.enemy,
                self.shown_hp[1],
                self.enemy.max_hp(data),
                1,
                0,
                false,
            );
        }
        // The player's creature, from behind, drawn at twice size bottom left.
        if let Some(mon) = party.get(self.active) {
            if let Some(sp) = data.species(&mon.species) {
                if !self.fainted_shown[0] && !blinking(false) {
                    let pal: Palette = data.palette(&sp.palette);
                    let t = tex.get(&data.content, &paths::back(&sp.pic), &pal, false)?;
                    frame.push(
                        CanvasQuad::new(t.id, [0, 0, t.w, t.h], [8, 96 - (t.h * 2) as i32])
                            .sized([t.w * 2, t.h * 2]),
                    );
                }
            }
            self.hud(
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
            Mode::Moves => {
                ink.frame_box(frame, 4, 12, 19, 17);
                if let Some(mon) = party.get(self.active) {
                    for (i, m) in mon.moves.iter().enumerate() {
                        let name = data
                            .move_data(&m.id)
                            .map_or(m.id.clone(), |d| d.name.clone());
                        ink.text(frame, &name, 6, 13 + i as i32);
                    }
                    ink.cursor(frame, 5, 13 + self.moves.index() as i32);
                    // The chosen move's type and PP, in a box above.
                    if let Some(m) = mon.moves.get(self.moves.index()) {
                        ink.frame_box(frame, 0, 8, 10, 12);
                        if let Some(d) = data.move_data(&m.id) {
                            ink.text(frame, "TYPE/", 1, 9);
                            let t = data.types.names.get(&d.kind).cloned().unwrap_or_default();
                            ink.text(frame, &t, 2, 10);
                            ink.text(frame, &format!("{:>2}/{:>2}", m.pp, d.pp), 5, 11);
                        }
                    }
                }
            }
            Mode::Party { .. } => {
                ink.rect(frame, 0, 0, 160, 144, 0);
                for (i, m) in party.iter().enumerate() {
                    let row = 1 + i as i32 * 2;
                    ink.text(frame, &m.nick, 3, row);
                    ink.tile(frame, 0x6e, 13, row);
                    ink.text(frame, &m.level.to_string(), 14, row);
                    ink.text(
                        frame,
                        &format!("{:>3}/{:>3}", m.hp, m.max_hp(data)),
                        12,
                        row + 1,
                    );
                }
                ink.cursor(frame, 1, 1 + self.party_menu.index() as i32 * 2);
                ink.frame_box(frame, 0, 13, 19, 17);
                ink.text(frame, "Bring out which", 1, 14);
                ink.text(frame, &format!("{}?", data_glyphs(ink, "POKéMON")), 1, 16);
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
            Mode::Playing | Mode::Done => {
                if let Some(tb) = &self.text {
                    for (i, row) in tb.rows().iter().enumerate() {
                        ink.text(frame, row, 1, 14 + i as i32 * 2);
                    }
                    if tb.waiting() {
                        ink.more(frame, 18, 16);
                    }
                }
            }
        }
        Ok(())
    }

    /// A creature's name, level and HP bar; the player's also shows HP as numbers.
    #[allow(clippy::too_many_arguments)]
    fn hud(
        &self,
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
        ink.tile(frame, 0x6e, col + 3, row + 1);
        ink.text(frame, &mon.level.to_string(), col + 4, row + 1);
        ink.text(frame, "HP:", col, row + 2);
        let (x, y) = ((col + 3) * 8, (row + 2) * 8 + 2);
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
        if numbers {
            ink.text(frame, &format!("{hp:>3}/{max:>3}",), col + 1, row + 3);
        }
    }
}

/// A word the font writes with special glyphs (`PKMN`, `POKéMON`), as pack text.
fn data_glyphs(ink: &Ink, word: &str) -> String {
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

fn mon_name(mon: &Mon, enemy: bool) -> String {
    if enemy {
        format!("Enemy {}", mon.nick)
    } else {
        mon.nick.clone()
    }
}

fn fill_player(d: Dialogue, player: &str) -> Dialogue {
    d.fill(|k| (k == "PLAYER").then(|| player.to_string()))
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

    #[test]
    fn stages_follow_the_original_table() {
        assert_eq!(stage_mult(0), 100);
        assert_eq!(stage_mult(-1), 66);
        assert_eq!(stage_mult(2), 200);
        assert_eq!(stage_mult(9), 400);
    }

    #[test]
    fn items_are_taken_from_the_bag() {
        let mut bag = vec![("POKE_BALL".to_string(), 2), ("POTION".to_string(), 1)];
        take_item(&mut bag, "POTION");
        assert_eq!(bag, vec![("POKE_BALL".to_string(), 2)]);
        take_item(&mut bag, "POKE_BALL");
        assert_eq!(bag[0].1, 1);
        assert!(is_ball("GREAT_BALL") && heals("POTION") == Some(20));
    }
}
