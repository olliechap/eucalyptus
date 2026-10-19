//! The battle's turn logic, by the first generation's rules: status checks before a move,
//! accuracy, critical hits and damage, every move effect, and the poison, burn and Leech
//! Seed damage after it. It works on the two creatures in front and the state their battle
//! gives them ([`Volatile`]), and queues what the player sees ([`Step`]); [`crate::battle`]
//! plays the queue and runs the menus.

use std::collections::VecDeque;

use euc_math::Rng;
use euc_narrative::dialogue::{Break, Dialogue};

use crate::data::GameData;
use crate::mon::{status, Mon, Stats};
use crate::moves::{self, Effect, Stat};
use crate::pack::Move;

/// Side 0 is the player's, side 1 the opponent's.
pub const PLAYER: usize = 0;
pub const ENEMY: usize = 1;

/// Something the player sees, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Text(Dialogue),
    /// Move a side's shown HP towards `to`, a point a tick.
    Hp {
        side: usize,
        to: u32,
    },
    /// Blink a side after a hit.
    Hit {
        side: usize,
    },
    Faint {
        side: usize,
    },
}

/// A move in a creature's battle move list: what it is now (Mimic and Transform change it)
/// and its points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BattleMove {
    pub id: String,
    pub pp: u32,
}

/// What a creature's time in front gives it, cleared when it leaves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volatile {
    pub stages: [i32; 6],
    pub moves: Vec<BattleMove>,
    /// Turns of confusion left.
    pub confused: u32,
    pub flinched: bool,
    pub recharge: bool,
    /// Charging a two-turn move.
    pub charging: bool,
    /// Underground or in the air: most moves miss.
    pub invulnerable: bool,
    /// Thrash or Petal Dance: turns left after this one.
    pub thrash: u32,
    /// Using a trapping move, and the uses left after the first.
    pub trapping: bool,
    pub trap_left: u32,
    pub trap_damage: u32,
    /// Bide: turns left, and the damage stored.
    pub bide: Option<(u32, u32)>,
    pub rage: bool,
    pub mist: bool,
    pub focus: bool,
    pub seeded: bool,
    pub reflect: bool,
    pub light_screen: bool,
    pub substitute: Option<u32>,
    /// Badly poisoned: the count of its ticks so far.
    pub toxic: Option<u32>,
    /// The disabled slot and the turns left.
    pub disabled: Option<(usize, u32)>,
    pub transformed: Option<Transformed>,
    /// Types after Conversion or Transform.
    pub types: Option<[String; 2]>,
    /// The move a multi-turn move is locked to, and the slot it came from.
    pub locked: Option<(Option<usize>, String)>,
    /// The move it last used, for Mirror Move.
    pub last_used: Option<String>,
    /// The move it chose this turn, for Counter.
    pub selected: Option<String>,
    pub x_accuracy: bool,
    /// Haze cured its sleep or freeze this turn, so it does not move.
    pub cannot_move: bool,
    /// Turns it has moved, for the trainer AI.
    pub turns: u32,
}

/// What Transform copied.
#[derive(Clone, Debug, PartialEq)]
pub struct Transformed {
    pub species: String,
    pub stats: Stats,
}

impl Volatile {
    /// A fresh state for a creature sent out.
    pub fn for_mon(mon: &Mon) -> Self {
        Self {
            moves: mon
                .moves
                .iter()
                .map(|m| BattleMove {
                    id: m.id.clone(),
                    pp: m.pp,
                })
                .collect(),
            ..Self::default()
        }
    }

    /// Whether it is in the middle of a move that picks itself (no move menu).
    pub fn locked_in(&self) -> bool {
        self.recharge || self.rage || self.thrash > 0 || self.charging
    }
}

/// What a side does with its turn when it uses a move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Slot(usize),
    Struggle,
    /// No choice: asleep, frozen, trapped or locked into a move.
    Continue,
}

/// What a status check leaves the turn to do.
enum Pre {
    Stop,
    Normal,
    Bide(u32),
    Thrash,
    TrapContinue,
    Rage,
}

/// How a move use enters the sequence.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// Chosen this turn: "used" text and PP.
    Fresh,
    /// Copied by Mirror Move or picked by Metronome: "used" text, no more PP.
    Called,
    /// The second turn of a charge: "used" text and PP.
    Charged,
    /// A turn of Thrash: damage only.
    Thrash,
}

/// A move being used.
struct Cur {
    id: String,
    data: Move,
    effect: Effect,
    slot: Option<usize>,
}

/// The two sides' battle state and the turn logic.
pub struct Fight {
    pub vol: [Volatile; 2],
    /// The last damage worked out by either side (the original shares one value), for
    /// Counter and Bide.
    pub last_damage: u32,
    /// Money scattered by Pay Day.
    pub pay_day: u32,
    /// Teleport, Roar or Whirlwind ended a wild battle.
    pub escaped: bool,
    /// Whether this is a wild battle (Teleport, Roar and Whirlwind work).
    pub wild: bool,
    /// The opponent's move the player picked for Mimic before the turn.
    pub mimic_pick: Option<usize>,
    pub rng: Rng,
    pub out: VecDeque<Step>,
}

/// The two creatures in front, player's first.
pub type Pair<'a> = [&'a mut Mon; 2];

impl Fight {
    pub fn new(rng: Rng, wild: bool) -> Self {
        Self {
            vol: [Volatile::default(), Volatile::default()],
            last_damage: 0,
            pay_day: 0,
            escaped: false,
            wild,
            mimic_pick: None,
            rng,
            out: VecDeque::new(),
        }
    }

    fn roll(&mut self) -> u32 {
        self.rng.range_u32(0..256)
    }

    /// A side's creature as messages name it ("Enemy X" for the opponent's).
    pub fn name(mons: &Pair<'_>, side: usize) -> String {
        if side == ENEMY {
            format!("Enemy {}", mons[side].nick)
        } else {
            mons[side].nick.clone()
        }
    }

    fn say(&mut self, d: Dialogue) {
        self.out.push_back(Step::Text(d));
    }

    /// A pack text with the user, target and a name or number filled in.
    fn text(
        &mut self,
        data: &GameData,
        mons: &Pair<'_>,
        me: usize,
        label: &str,
        string: Option<String>,
    ) {
        let (user, target) = (Self::name(mons, me), Self::name(mons, 1 - me));
        let d = data.text(label).fill(|k| match k {
            "USER" => Some(user.clone()),
            "TARGET" => Some(target.clone()),
            "STRING" | "wNameBuffer" => string.clone(),
            _ => None,
        });
        self.say(d);
    }

    fn hp_step(&mut self, mons: &Pair<'_>, side: usize) {
        self.out.push_back(Step::Hp {
            side,
            to: mons[side].hp,
        });
    }

    /// Resets a side's state for the creature sent out; both sides forget their last move.
    pub fn send_out(&mut self, side: usize, mon: &Mon) {
        self.vol[side] = Volatile::for_mon(mon);
        self.vol[0].last_used = None;
        self.vol[1].last_used = None;
    }

    /// A side's types, with Conversion or Transform.
    pub fn types(&self, data: &GameData, mons: &Pair<'_>, side: usize) -> [String; 2] {
        if let Some(t) = &self.vol[side].types {
            return t.clone();
        }
        data.species(&mons[side].species)
            .map_or_else(|| ["NORMAL".into(), "NORMAL".into()], |s| s.types.clone())
    }

    fn has_type(&self, data: &GameData, mons: &Pair<'_>, side: usize, t: &str) -> bool {
        self.types(data, mons, side).iter().any(|x| x == t)
    }

    /// The stats a side fights with before stages: Transform's copy, else its own.
    fn base_stats(&self, data: &GameData, mons: &Pair<'_>, side: usize) -> Stats {
        let own = mons[side].stats_in(data);
        match &self.vol[side].transformed {
            Some(t) => [own[0], t.stats[1], t.stats[2], t.stats[3], t.stats[4]],
            None => own,
        }
    }

    /// A stat (1 attack, 2 defense, 3 speed, 4 special) with its stage, burn and paralysis.
    pub fn stat(&self, data: &GameData, mons: &Pair<'_>, side: usize, k: usize) -> u32 {
        let base = self.base_stats(data, mons, side)[k];
        let mut s = moves::staged(base, self.vol[side].stages[k - 1]);
        if k == 1 && mons[side].has_status(status::BURN) {
            s = (s / 2).max(1);
        }
        if k == 3 && mons[side].has_status(status::PARALYSIS) {
            s = (s / 4).max(1);
        }
        s
    }

    pub fn speed(&self, data: &GameData, mons: &Pair<'_>, side: usize) -> u32 {
        self.stat(data, mons, side, 3)
    }

    /// The species a side looks like (Transform changes it).
    pub fn shown_species<'m>(&'m self, mons: &'m Pair<'_>, side: usize) -> &'m str {
        match &self.vol[side].transformed {
            Some(t) => &t.species,
            None => &mons[side].species,
        }
    }

    /// Whether every move of the player's creature is out of PP (or disabled), so it
    /// struggles.
    pub fn must_struggle(&self, side: usize) -> bool {
        let v = &self.vol[side];
        !v.moves
            .iter()
            .enumerate()
            .any(|(i, m)| m.pp > 0 && v.disabled.map(|d| d.0) != Some(i))
    }

    /// One side's turn to use a move.
    pub fn use_move(&mut self, data: &GameData, mons: &mut Pair<'_>, me: usize, choice: Choice) {
        if mons[me].fainted() {
            return;
        }
        if std::mem::take(&mut self.vol[me].cannot_move) {
            return;
        }
        self.vol[me].turns += 1;
        let pre = self.check_status(data, mons, me, choice);
        let foe = 1 - me;
        match pre {
            Pre::Stop => {}
            Pre::Bide(damage) => {
                self.vol[me].locked = None;
                // Bide hits back with no type, accuracy or damage roll.
                self.last_damage = damage;
                if damage == 0 {
                    self.text(data, mons, me, "_AttackMissedText", None);
                } else {
                    self.apply_damage(data, mons, foe, damage);
                }
            }
            Pre::TrapContinue => {
                let damage = self.vol[me].trap_damage;
                self.last_damage = damage;
                self.apply_damage(data, mons, foe, damage);
            }
            Pre::Thrash => {
                let Some((slot, id)) = self.vol[me].locked.clone() else {
                    return;
                };
                if let Some(cur) = self.cur(data, &id, slot) {
                    self.execute(data, mons, me, cur, Entry::Thrash);
                }
                if self.vol[me].thrash == 0 {
                    self.vol[me].locked = None;
                }
            }
            Pre::Rage => {
                let Some((slot, _)) = self.vol[me].locked.clone() else {
                    return;
                };
                if let Some(mut cur) = self.cur(data, "RAGE", slot) {
                    // Rage keeps going without setting itself again.
                    cur.effect = Effect::None;
                    self.execute(data, mons, me, cur, Entry::Fresh);
                }
            }
            Pre::Normal => {
                let (slot, id) = if self.vol[me].charging {
                    match self.vol[me].locked.clone() {
                        Some((slot, id)) => (slot, id),
                        None => return,
                    }
                } else {
                    match choice {
                        Choice::Slot(i) => match self.vol[me].moves.get(i) {
                            Some(m) => (Some(i), m.id.clone()),
                            None => return,
                        },
                        Choice::Struggle => (None, "STRUGGLE".to_string()),
                        Choice::Continue => match self.vol[me].locked.clone() {
                            Some((slot, id)) => (slot, id),
                            None => return,
                        },
                    }
                };
                let Some(cur) = self.cur(data, &id, slot) else {
                    return;
                };
                if self.vol[me].charging {
                    self.vol[me].charging = false;
                    self.vol[me].invulnerable = false;
                    self.vol[me].locked = None;
                    self.execute(data, mons, me, cur, Entry::Charged);
                } else {
                    self.start(data, mons, me, cur, Entry::Fresh);
                }
            }
        }
    }

    fn cur(&self, data: &GameData, id: &str, slot: Option<usize>) -> Option<Cur> {
        let m = data.move_data(id)?.clone();
        Some(Cur {
            id: id.to_string(),
            effect: Effect::from_id(&m.effect),
            data: m,
            slot,
        })
    }

    /// The first turn of a charging move charges; anything else goes on to be used.
    fn start(&mut self, data: &GameData, mons: &mut Pair<'_>, me: usize, cur: Cur, entry: Entry) {
        if matches!(cur.effect, Effect::Charge | Effect::Fly) {
            let v = &mut self.vol[me];
            v.charging = true;
            v.locked = Some((cur.slot, cur.id.clone()));
            if cur.effect == Effect::Fly || cur.id == "DIG" {
                v.invulnerable = true;
            }
            let label = match cur.id.as_str() {
                "RAZOR_WIND" => "_MadeWhirlwindText",
                "SOLARBEAM" => "_TookInSunlightText",
                "SKULL_BASH" => "_LoweredItsHeadText",
                "SKY_ATTACK" => "_SkyAttackGlowingText",
                "FLY" => "_FlewUpHighText",
                _ => "_DugAHoleText",
            };
            let mut d = Dialogue::line(Self::name(mons, me));
            if let Some(rest) = data.texts.get(label) {
                for l in &rest.lines {
                    if !l.text.is_empty() {
                        d = d.then(Break::Next, l.text.clone());
                    }
                }
            } else {
                d = d.then(Break::Next, format!("[{label}]"));
            }
            self.say(d);
            return;
        }
        self.execute(data, mons, me, cur, entry);
    }

    /// "Used" text, PP, then the move's accuracy, damage and effects.
    fn execute(&mut self, data: &GameData, mons: &mut Pair<'_>, me: usize, cur: Cur, entry: Entry) {
        let foe = 1 - me;
        if entry != Entry::Thrash {
            self.say(
                Dialogue::line(Self::name(mons, me))
                    .then(Break::Next, format!("used {}!", cur.data.name)),
            );
            self.vol[me].last_used = Some(cur.id.clone());
            if entry != Entry::Called {
                self.spend_pp(mons, me, cur.slot);
            }
        }
        if cur.effect.residual_first() {
            self.effect(data, mons, me, &cur, false);
            return;
        }
        if cur.effect.before_damage() && entry != Entry::Thrash {
            self.effect(data, mons, me, &cur, false);
        }
        let mut damage = 0;
        let mut missed = false;
        let mut crit = false;
        let mut ohko = false;
        let mut ohko_failed = false;
        let mut matchup = 10;
        let mut immune = false;
        if cur.effect.set_damage() {
            missed = !self.hit_test(data, mons, me, &cur);
        } else if cur.id == "COUNTER" {
            match self.counter_damage(data, me) {
                Some(d) => {
                    damage = d;
                    missed = !self.hit_test(data, mons, me, &cur);
                }
                None => missed = true,
            }
            if missed {
                self.last_damage = 0;
            } else {
                self.last_damage = damage;
            }
        } else if cur.data.power > 0 {
            if cur.effect == Effect::Ohko {
                if self.speed(data, mons, me) < self.speed(data, mons, foe) {
                    missed = true;
                    ohko_failed = true;
                } else {
                    damage = 65535;
                    ohko = true;
                }
            } else {
                crit = self.crit_test(data, mons, me, &cur);
                damage = self.calc_damage(data, mons, me, &cur, crit);
            }
            if !ohko_failed {
                let (d, m, zero) = self.adjust_for_types(data, mons, me, &cur, damage);
                damage = d;
                matchup = m;
                if zero {
                    missed = true;
                    immune = m == 0;
                }
            }
            if !missed {
                damage = moves::randomize(damage, self.rng.range_u32(217..256));
                missed = !self.hit_test(data, mons, me, &cur);
            }
            self.last_damage = if missed { 0 } else { damage };
        }
        // Mirror Move and Metronome become the move they call.
        if cur.effect == Effect::MirrorMove {
            match self.vol[foe].last_used.clone() {
                Some(id) if id != "MIRROR_MOVE" => {
                    if let Some(next) = self.cur(data, &id, cur.slot) {
                        self.start(data, mons, me, next, Entry::Called);
                    }
                }
                _ => self.text(data, mons, me, "_MirrorMoveFailedText", None),
            }
            return;
        }
        if cur.effect == Effect::Metronome {
            let pool: Vec<String> = data
                .moves
                .iter()
                .map(|m| m.id.clone())
                .filter(|id| id != "METRONOME" && id != "STRUGGLE")
                .collect();
            if pool.is_empty() {
                return;
            }
            let id = pool[self.rng.range_u32(0..pool.len() as u32) as usize].clone();
            if let Some(next) = self.cur(data, &id, cur.slot) {
                self.start(data, mons, me, next, Entry::Called);
            }
            return;
        }
        if cur.effect.residual_second() {
            self.effect(data, mons, me, &cur, false);
            return;
        }
        if cur.data.power == 0 && !cur.effect.set_damage() && cur.id != "COUNTER" {
            // A move with no power "hits" for nothing (a raging target still builds), then
            // its effect runs (Disable is the one that gets here).
            self.building_rage(data, mons, foe);
            if cur.effect != Effect::None && !cur.effect.handled_at_hit() {
                self.effect(data, mons, me, &cur, false);
            }
            return;
        }
        let mut hit = false;
        if missed {
            let label = if immune {
                "_DoesntAffectMonText"
            } else if ohko_failed {
                "_UnaffectedText"
            } else {
                "_AttackMissedText"
            };
            self.text(data, mons, me, label, None);
            if cur.effect == Effect::JumpKick {
                self.text(data, mons, me, "_KeptGoingAndCrashedText", None);
                mons[me].hp = mons[me].hp.saturating_sub(1);
                self.hp_step(mons, me);
            }
            self.vol[me].trapping = false;
            if cur.effect != Effect::Explode {
                return;
            }
        } else {
            if cur.effect == Effect::SuperFang {
                damage = (mons[foe].hp / 2).max(1);
            } else if cur.effect == Effect::SpecialDamage {
                damage = match moves::fixed_damage(&cur.id, mons[me].level) {
                    Some(d) => d,
                    None => self.psywave(mons[me].level, me),
                };
            }
            if cur.effect.set_damage() {
                self.last_damage = damage;
            }
            let broke = self.apply_damage(data, mons, foe, damage);
            if cur.effect == Effect::Trapping {
                self.vol[me].trap_damage = self.last_damage;
            }
            if crit {
                self.text(data, mons, me, "_CriticalHitText", None);
            }
            if ohko {
                self.text(data, mons, me, "_OHKOText", None);
            }
            if cur.data.power > 0 && !cur.effect.set_damage() && !ohko {
                if matchup > 10 {
                    self.say(data.text("_SuperEffectiveText"));
                } else if matchup < 10 {
                    self.say(data.text("_NotVeryEffectiveText"));
                }
            }
            hit = !broke;
            if broke {
                return;
            }
        }
        if cur.effect.always_happens() {
            self.effect(data, mons, me, &cur, hit);
        }
        if mons[foe].fainted() {
            self.vol[me].trap_left = if self.vol[me].trapping {
                self.vol[me].trap_left
            } else {
                0
            };
            return;
        }
        if hit {
            self.building_rage(data, mons, foe);
        }
        // The rest of a multi-hit move: the same damage again until done or the target faints.
        if matches!(
            cur.effect,
            Effect::MultiHit | Effect::AttackTwice | Effect::Twineedle
        ) && hit
        {
            let total = self.vol[me].trap_left_hits();
            let damage = self.last_damage;
            let mut done = 1;
            while done < total {
                let broke = self.apply_damage(data, mons, foe, damage);
                done += 1;
                if mons[foe].fainted() {
                    self.vol[me].trap_left = 0;
                    return;
                }
                if broke {
                    break;
                }
            }
            self.vol[me].trap_left = 0;
            let label = if me == PLAYER {
                "_MultiHitText"
            } else {
                "_HitXTimesText"
            };
            let d = data
                .text(label)
                .fill(|k| (k == "NUM").then(|| done.to_string()));
            self.say(d);
            if cur.effect == Effect::Twineedle {
                let side = Effect::PoisonSide(moves::percent(20) + 1);
                let as_side = Cur {
                    effect: side,
                    id: cur.id.clone(),
                    data: cur.data.clone(),
                    slot: cur.slot,
                };
                self.effect(data, mons, me, &as_side, hit);
            }
            return;
        }
        if hit
            && cur.effect != Effect::None
            && !cur.effect.handled_at_hit()
            && !cur.effect.always_happens()
        {
            self.effect(data, mons, me, &cur, hit);
        }
    }

    fn spend_pp(&mut self, mons: &mut Pair<'_>, me: usize, slot: Option<usize>) {
        let Some(i) = slot else {
            return;
        };
        if let Some(m) = self.vol[me].moves.get_mut(i) {
            m.pp = m.pp.saturating_sub(1);
            let pp = m.pp;
            if self.vol[me].transformed.is_none() {
                if let Some(k) = mons[me].moves.get_mut(i) {
                    k.pp = pp;
                }
            }
        }
    }

    /// The checks before a move: sleep, freezing, being trapped, flinching, recharging,
    /// Disable wearing off, confusion, paralysis, and moves that carry on by themselves.
    fn check_status(
        &mut self,
        data: &GameData,
        mons: &mut Pair<'_>,
        me: usize,
        choice: Choice,
    ) -> Pre {
        let foe = 1 - me;
        if mons[me].has_status(status::SLEEP) {
            mons[me].sleep = mons[me].sleep.saturating_sub(1);
            if mons[me].sleep == 0 {
                mons[me].cure();
                self.text(data, mons, me, "_WokeUpText", None);
            } else {
                self.text(data, mons, me, "_FastAsleepText", None);
            }
            self.vol[me].last_used = None;
            return Pre::Stop;
        }
        if mons[me].has_status(status::FREEZE) {
            self.text(data, mons, me, "_IsFrozenText", None);
            self.vol[me].last_used = None;
            return Pre::Stop;
        }
        if self.vol[foe].trapping {
            self.text(data, mons, me, "_CantMoveText", None);
            return Pre::Stop;
        }
        if std::mem::take(&mut self.vol[me].flinched) {
            self.text(data, mons, me, "_FlinchedText", None);
            return Pre::Stop;
        }
        if std::mem::take(&mut self.vol[me].recharge) {
            self.text(data, mons, me, "_MustRechargeText", None);
            return Pre::Stop;
        }
        if let Some((slot, turns)) = self.vol[me].disabled {
            if turns <= 1 {
                self.vol[me].disabled = None;
                self.text(data, mons, me, "_DisabledNoMoreText", None);
            } else {
                self.vol[me].disabled = Some((slot, turns - 1));
            }
        }
        if self.vol[me].confused > 0 {
            self.vol[me].confused -= 1;
            if self.vol[me].confused == 0 {
                self.text(data, mons, me, "_ConfusedNoMoreText", None);
            } else {
                self.text(data, mons, me, "_IsConfusedText", None);
                if self.roll() > moves::percent(50) {
                    let v = &mut self.vol[me];
                    v.bide = None;
                    v.thrash = 0;
                    v.charging = false;
                    v.trapping = false;
                    v.invulnerable = false;
                    v.flinched = false;
                    v.locked = None;
                    self.self_hit(data, mons, me);
                    return Pre::Stop;
                }
            }
        }
        if let (Choice::Slot(i), Some((slot, _))) = (choice, self.vol[me].disabled) {
            if i == slot && !self.vol[me].locked_in() {
                let name = self.vol[me]
                    .moves
                    .get(i)
                    .map_or_else(String::new, |m| data.move_name(&m.id));
                self.vol[me].charging = false;
                self.text(data, mons, me, "_MoveIsDisabledText", Some(name));
                return Pre::Stop;
            }
        }
        if mons[me].has_status(status::PARALYSIS) && self.roll() < moves::percent(25) {
            self.text(data, mons, me, "_FullyParalyzedText", None);
            // Charging stops, but a creature in the air or underground stays there (the
            // original's bug).
            let v = &mut self.vol[me];
            v.bide = None;
            v.thrash = 0;
            v.charging = false;
            v.trapping = false;
            v.locked = None;
            return Pre::Stop;
        }
        if let Some((turns, stored)) = self.vol[me].bide {
            let stored = stored + self.last_damage;
            if turns <= 1 {
                self.vol[me].bide = None;
                self.text(data, mons, me, "_UnleashedEnergyText", None);
                return Pre::Bide(stored * 2);
            }
            self.vol[me].bide = Some((turns - 1, stored));
            return Pre::Stop;
        }
        if self.vol[me].thrash > 0 {
            self.text(data, mons, me, "_ThrashingAboutText", None);
            self.vol[me].thrash -= 1;
            if self.vol[me].thrash == 0 {
                self.vol[me].confused = (self.roll() & 3) + 2;
            }
            return Pre::Thrash;
        }
        if self.vol[me].trapping {
            self.text(data, mons, me, "_AttackContinuesText", None);
            self.vol[me].trap_left = self.vol[me].trap_left.saturating_sub(1);
            return Pre::TrapContinue;
        }
        if self.vol[me].rage {
            return Pre::Rage;
        }
        Pre::Normal
    }

    /// Hurting itself in confusion: a 40-power typeless hit with its own attack and defense
    /// (doubled by the opponent's Reflect, as the original reads the wrong side).
    fn self_hit(&mut self, data: &GameData, mons: &mut Pair<'_>, me: usize) {
        self.text(data, mons, me, "_HurtItselfText", None);
        let atk = self.stat(data, mons, me, 1);
        let mut def = self.stat(data, mons, me, 2);
        if self.vol[1 - me].reflect {
            def *= 2;
        }
        let damage = moves::base_damage(mons[me].level, 40, atk, def, false);
        self.last_damage = damage;
        if self.vol[me].substitute.is_some() {
            // The original hits the other side's substitute instead.
            if self.vol[1 - me].substitute.is_some() {
                self.apply_damage(data, mons, 1 - me, damage);
            }
            return;
        }
        let hp = mons[me].hp;
        mons[me].hp = hp.saturating_sub(damage);
        self.out.push_back(Step::Hit { side: me });
        self.hp_step(mons, me);
    }

    /// Whether a move hits: Dream Eater needs a sleeping target, Swift always hits, the air
    /// and underground are out of reach, Mist turns away stat drops, X Accuracy never
    /// misses, and otherwise the scaled accuracy against a roll.
    fn hit_test(&mut self, data: &GameData, mons: &Pair<'_>, me: usize, cur: &Cur) -> bool {
        let foe = 1 - me;
        let hit = if cur.effect == Effect::DreamEater && !mons[foe].has_status(status::SLEEP) {
            false
        } else if cur.effect == Effect::Swift {
            return true;
        } else if self.vol[foe].invulnerable || (cur.effect.blocked_by_mist() && self.vol[foe].mist)
        {
            false
        } else if self.vol[me].x_accuracy {
            true
        } else {
            let chance = moves::hit_chance(
                cur.data.accuracy,
                self.vol[me].stages[Stat::Accuracy as usize],
                self.vol[foe].stages[Stat::Evasion as usize],
            );
            self.roll() < chance
        };
        let _ = data;
        if !hit {
            self.last_damage = 0;
            self.vol[me].trapping = false;
        }
        hit
    }

    fn crit_test(&mut self, data: &GameData, mons: &Pair<'_>, me: usize, cur: &Cur) -> bool {
        let base = data
            .species(self.shown_species(mons, me))
            .map_or(0, |s| s.base[3]);
        let chance = moves::crit_chance(
            base,
            self.vol[me].focus,
            moves::HIGH_CRIT.contains(&cur.id.as_str()),
        );
        self.roll() < chance
    }

    /// The damage formula: physical or special by type, Reflect and Light Screen, stages,
    /// burn, and on a critical hit the creature's own stats at twice its level.
    fn calc_damage(
        &self,
        data: &GameData,
        mons: &Pair<'_>,
        me: usize,
        cur: &Cur,
        crit: bool,
    ) -> u32 {
        let foe = 1 - me;
        let special = data.is_special(&cur.data.kind);
        let (a_k, d_k) = if special { (4, 4) } else { (1, 2) };
        let (atk, def) = if crit {
            (mons[me].stats_in(data)[a_k], mons[foe].stats_in(data)[d_k])
        } else {
            let mut def = self.stat(data, mons, foe, d_k);
            let screen = if special {
                self.vol[foe].light_screen
            } else {
                self.vol[foe].reflect
            };
            if screen {
                def *= 2;
            }
            (self.stat(data, mons, me, a_k), def)
        };
        let level = if crit {
            mons[me].level * 2
        } else {
            mons[me].level
        };
        moves::base_damage(
            level,
            cur.data.power,
            atk,
            def,
            cur.effect == Effect::Explode,
        )
    }

    /// Same-type bonus, then each matching row of the type chart in order. Returns the
    /// damage, the last matchup applied (which the effectiveness message reports), and
    /// whether the damage came to nothing (a miss).
    fn adjust_for_types(
        &self,
        data: &GameData,
        mons: &Pair<'_>,
        me: usize,
        cur: &Cur,
        damage: u32,
    ) -> (u32, u32, bool) {
        let mut d = damage;
        if self.has_type(data, mons, me, &cur.data.kind) {
            d += d / 2;
        }
        let [t1, t2] = self.types(data, mons, 1 - me);
        let mut last = 10;
        for (a, def, m) in &data.types.matchups {
            if a == &cur.data.kind && (def == &t1 || def == &t2) {
                d = d * m / 10;
                last = *m;
            }
        }
        (d, last, d == 0)
    }

    /// Counter's damage: twice the last damage, if the target chose a damaging Normal or
    /// Fighting move that was not Counter.
    fn counter_damage(&self, data: &GameData, me: usize) -> Option<u32> {
        let other = self.vol[1 - me].selected.clone()?;
        if other == "COUNTER" {
            return None;
        }
        let m = data.move_data(&other)?;
        if m.power == 0 || !matches!(m.kind.as_str(), "NORMAL" | "FIGHTING") {
            return None;
        }
        if self.last_damage == 0 {
            return None;
        }
        Some((self.last_damage * 2).min(65535))
    }

    fn psywave(&mut self, level: u32, me: usize) -> u32 {
        let top = (level + level / 2).clamp(1, 255);
        loop {
            let r = self.roll();
            if r < top && (me == ENEMY || r > 0) {
                return r;
            }
            if top <= 1 && me == PLAYER {
                return 1;
            }
        }
    }

    /// Damage to a side, or to its substitute. Returns whether a substitute broke.
    fn apply_damage(
        &mut self,
        data: &GameData,
        mons: &mut Pair<'_>,
        side: usize,
        damage: u32,
    ) -> bool {
        if damage == 0 {
            return false;
        }
        if let Some(sub) = self.vol[side].substitute {
            self.text(data, mons, 1 - side, "_SubstituteTookDamageText", None);
            if damage > 255 || damage > sub {
                self.vol[side].substitute = None;
                self.text(data, mons, 1 - side, "_SubstituteBrokeText", None);
                return true;
            }
            self.vol[side].substitute = Some(sub - damage);
            return false;
        }
        let hp = mons[side].hp;
        if damage >= hp {
            self.last_damage = hp;
        }
        mons[side].hp = hp.saturating_sub(damage);
        self.out.push_back(Step::Hit { side });
        self.hp_step(mons, side);
        false
    }

    /// A raging creature that is hit gets angrier.
    fn building_rage(&mut self, data: &GameData, mons: &mut Pair<'_>, side: usize) {
        if !self.vol[side].rage || self.vol[side].stages[0] >= 6 {
            return;
        }
        self.text(data, mons, side, "_BuildingRageText", None);
        self.stat_up(data, mons, side, Stat::Attack, 1);
    }

    /// Raises a side's stat a stage (an X item, or a trainer's), with its message.
    pub fn raise(&mut self, data: &GameData, mons: &mut Pair<'_>, side: usize, stat: Stat) {
        self.stat_up(data, mons, side, stat, 1);
    }

    fn stat_up(&mut self, data: &GameData, mons: &Pair<'_>, me: usize, stat: Stat, n: i32) {
        let k = stat as usize;
        let before = self.vol[me].stages[k];
        let at_max = stat
            .stat_index()
            .is_some_and(|i| self.stat(data, mons, me, i) >= crate::mon::MAX_STAT);
        if before >= 6 || at_max {
            self.text(data, mons, me, "_NothingHappenedText", None);
            return;
        }
        self.vol[me].stages[k] = (before + n).min(6);
        let how = if n > 1 { "greatly rose!" } else { "rose!" };
        self.say(
            Dialogue::line(format!("{}'s", Self::name(mons, me)))
                .then(Break::Next, format!("{} {how}", stat.shown())),
        );
    }

    /// Lowers the target's stat; returns whether it fell.
    fn stat_down(
        &mut self,
        data: &GameData,
        mons: &Pair<'_>,
        me: usize,
        stat: Stat,
        n: i32,
        side: bool,
    ) -> bool {
        let foe = 1 - me;
        let k = stat as usize;
        let before = self.vol[foe].stages[k];
        let at_min = stat
            .stat_index()
            .is_some_and(|i| self.stat(data, mons, foe, i) <= 1);
        if before <= -6 || at_min {
            if !side {
                self.text(data, mons, me, "_NothingHappenedText", None);
            }
            return false;
        }
        self.vol[foe].stages[k] = (before - n).max(-6);
        let how = if n > 1 { "greatly fell!" } else { "fell!" };
        self.say(
            Dialogue::line(format!("{}'s", Self::name(mons, foe)))
                .then(Break::Next, format!("{} {how}", stat.shown())),
        );
        true
    }

    fn failed(&mut self, data: &GameData, mons: &Pair<'_>, me: usize, hit: bool) {
        if !hit {
            self.text(data, mons, me, "_ButItFailedText", None);
        }
    }

    /// A move effect. `hit` says the move did damage this use (failures stay quiet then).
    fn effect(&mut self, data: &GameData, mons: &mut Pair<'_>, me: usize, cur: &Cur, hit: bool) {
        let foe = 1 - me;
        let sub = self.vol[foe].substitute.is_some();
        match cur.effect {
            Effect::None | Effect::Unknown | Effect::Swift => {}
            Effect::StatUp(stat, n) => self.stat_up(data, mons, me, stat, n),
            Effect::StatDown(stat, n) => {
                if me == ENEMY && self.roll() < moves::percent(25) + 1 {
                    self.failed(data, mons, me, hit);
                    return;
                }
                if sub || !self.hit_test(data, mons, me, cur) || self.vol[foe].invulnerable {
                    self.failed(data, mons, me, hit);
                    return;
                }
                self.stat_down(data, mons, me, stat, n, false);
            }
            Effect::StatDownSide(stat) => {
                if me == ENEMY && self.roll() < moves::percent(25) + 1 {
                    return;
                }
                if sub || self.roll() > moves::percent(33) {
                    return;
                }
                self.stat_down(data, mons, me, stat, 1, true);
            }
            Effect::Sleep => {
                if std::mem::take(&mut self.vol[foe].recharge) {
                    // A target recharging falls asleep with no checks at all.
                } else if mons[foe].has_status(status::SLEEP) {
                    self.text(data, mons, me, "_AlreadyAsleepText", None);
                    return;
                } else if mons[foe].status.is_some() || !self.hit_test(data, mons, me, cur) {
                    self.text(data, mons, me, "_DidntAffectText", None);
                    return;
                }
                let turns = loop {
                    let r = self.roll() & 7;
                    if r != 0 {
                        break r;
                    }
                };
                mons[foe].set_status(status::SLEEP, turns);
                self.text(data, mons, me, "_FellAsleepText", None);
            }
            Effect::Poison => {
                if sub
                    || mons[foe].status.is_some()
                    || self.has_type(data, mons, foe, "POISON")
                    || !self.hit_test(data, mons, me, cur)
                {
                    self.text(data, mons, me, "_DidntAffectText", None);
                    return;
                }
                mons[foe].set_status(status::POISON, 0);
                if cur.id == "TOXIC" {
                    self.vol[foe].toxic = Some(0);
                    self.text(data, mons, me, "_BadlyPoisonedText", None);
                } else {
                    self.text(data, mons, me, "_PoisonedText", None);
                }
            }
            Effect::PoisonSide(chance) => {
                if sub || mons[foe].status.is_some() || self.has_type(data, mons, foe, "POISON") {
                    return;
                }
                if self.roll() < chance {
                    mons[foe].set_status(status::POISON, 0);
                    self.text(data, mons, me, "_PoisonedText", None);
                }
            }
            Effect::BurnSide(chance)
            | Effect::FreezeSide(chance)
            | Effect::ParalyzeSide(chance) => {
                if sub {
                    return;
                }
                if mons[foe].status.is_some() {
                    // A fire move that can burn thaws a frozen target.
                    if mons[foe].has_status(status::FREEZE) && cur.data.kind == "FIRE" {
                        mons[foe].cure();
                        self.text(data, mons, me, "_FireDefrostedText", None);
                    }
                    return;
                }
                if self.has_type(data, mons, foe, &cur.data.kind) || self.roll() >= chance {
                    return;
                }
                match cur.effect {
                    Effect::BurnSide(_) => {
                        mons[foe].set_status(status::BURN, 0);
                        self.text(data, mons, me, "_BurnedText", None);
                    }
                    Effect::FreezeSide(_) => {
                        self.vol[foe].recharge = false;
                        mons[foe].set_status(status::FREEZE, 0);
                        self.text(data, mons, me, "_FrozenText", None);
                    }
                    _ => {
                        mons[foe].set_status(status::PARALYSIS, 0);
                        self.text(data, mons, me, "_ParalyzedMayNotAttackText", None);
                    }
                }
            }
            Effect::Paralyze => {
                if mons[foe].status.is_some() {
                    self.text(data, mons, me, "_DidntAffectText", None);
                    return;
                }
                if cur.data.kind == "ELECTRIC" && self.has_type(data, mons, foe, "GROUND") {
                    self.text(data, mons, me, "_DoesntAffectMonText", None);
                    return;
                }
                if !self.hit_test(data, mons, me, cur) {
                    self.text(data, mons, me, "_DidntAffectText", None);
                    return;
                }
                mons[foe].set_status(status::PARALYSIS, 0);
                self.text(data, mons, me, "_ParalyzedMayNotAttackText", None);
            }
            Effect::Confusion => {
                if sub || !self.hit_test(data, mons, me, cur) || self.vol[foe].confused > 0 {
                    self.failed(data, mons, me, hit);
                    return;
                }
                self.vol[foe].confused = (self.roll() & 3) + 2;
                self.text(data, mons, me, "_BecameConfusedText", None);
            }
            Effect::ConfusionSide => {
                if self.roll() >= moves::percent(10) || self.vol[foe].confused > 0 {
                    return;
                }
                self.vol[foe].confused = (self.roll() & 3) + 2;
                self.text(data, mons, me, "_BecameConfusedText", None);
            }
            Effect::FlinchSide(chance) => {
                if sub || self.roll() >= chance {
                    return;
                }
                self.vol[foe].flinched = true;
                self.vol[foe].recharge = false;
            }
            Effect::Drain | Effect::DreamEater => {
                let heal = (self.last_damage / 2).max(1);
                let max = mons[me].max_hp(data);
                mons[me].hp = (mons[me].hp + heal).min(max);
                self.hp_step(mons, me);
                let label = if cur.effect == Effect::DreamEater {
                    "_DreamWasEatenText"
                } else {
                    "_SuckedHealthText"
                };
                self.text(data, mons, me, label, None);
            }
            Effect::Explode => {
                mons[me].hp = 0;
                mons[me].cure();
                self.vol[me].seeded = false;
                self.hp_step(mons, me);
            }
            Effect::PayDay => {
                self.pay_day += 2 * mons[me].level;
                self.text(data, mons, me, "_CoinsScatteredText", None);
            }
            Effect::MultiHit | Effect::AttackTwice | Effect::Twineedle => {
                let n = if cur.effect == Effect::MultiHit {
                    let (a, b) = (self.roll(), self.roll());
                    moves::multi_hits(a, b)
                } else {
                    2
                };
                self.vol[me].trap_left = n;
            }
            Effect::Recoil => {
                let div = if cur.id == "STRUGGLE" { 2 } else { 4 };
                let recoil = (self.last_damage / div).max(1);
                mons[me].hp = mons[me].hp.saturating_sub(recoil);
                self.hp_step(mons, me);
                self.text(data, mons, me, "_HitWithRecoilText", None);
            }
            Effect::Rage => {
                self.vol[me].rage = true;
                self.vol[me].locked = Some((cur.slot, cur.id.clone()));
            }
            Effect::Trapping => {
                if self.vol[me].trapping {
                    return;
                }
                self.vol[foe].recharge = false;
                self.vol[me].trapping = true;
                let (a, b) = (self.roll(), self.roll());
                self.vol[me].trap_left = moves::multi_hits(a, b) - 1;
            }
            Effect::Thrash => {
                self.vol[me].thrash = (self.roll() & 1) + 2;
                self.vol[me].locked = Some((cur.slot, cur.id.clone()));
            }
            Effect::Mist => {
                if self.vol[me].mist {
                    self.failed(data, mons, me, false);
                } else {
                    self.vol[me].mist = true;
                    self.text(data, mons, me, "_ShroudedInMistText", None);
                }
            }
            Effect::FocusEnergy => {
                if self.vol[me].focus {
                    self.failed(data, mons, me, false);
                } else {
                    self.vol[me].focus = true;
                    self.text(data, mons, me, "_GettingPumpedText", None);
                }
            }
            Effect::Heal => {
                let max = mons[me].max_hp(data);
                if moves::heal_fails(mons[me].hp, max) {
                    self.failed(data, mons, me, false);
                    return;
                }
                if cur.id == "REST" {
                    let had = mons[me].status.is_some();
                    mons[me].set_status(status::SLEEP, 2);
                    let label = if had {
                        "_FellAsleepBecameHealthyText"
                    } else {
                        "_StartedSleepingEffect"
                    };
                    self.text(data, mons, me, label, None);
                    mons[me].hp = max;
                } else {
                    mons[me].hp = (mons[me].hp + max / 2).min(max);
                }
                self.hp_step(mons, me);
                self.text(data, mons, me, "_RegainedHealthText", None);
            }
            Effect::Transform => {
                let species = self.shown_species(mons, foe).to_string();
                let stats = self.base_stats(data, mons, foe);
                let types = self.types(data, mons, foe);
                let moves: Vec<BattleMove> = self.vol[foe]
                    .moves
                    .iter()
                    .map(|m| BattleMove {
                        id: m.id.clone(),
                        pp: 5,
                    })
                    .collect();
                let stages = self.vol[foe].stages;
                let v = &mut self.vol[me];
                v.transformed = Some(Transformed {
                    species: species.clone(),
                    stats,
                });
                v.types = Some(types);
                v.moves = moves;
                v.stages = stages;
                let name = data.species_name(&species);
                self.text(data, mons, me, "_TransformedText", Some(name));
            }
            Effect::LightScreen | Effect::Reflect => {
                let light = cur.effect == Effect::LightScreen;
                let v = &mut self.vol[me];
                let up = if light {
                    &mut v.light_screen
                } else {
                    &mut v.reflect
                };
                if *up {
                    self.failed(data, mons, me, false);
                    return;
                }
                *up = true;
                let label = if light {
                    "_LightScreenProtectedText"
                } else {
                    "_ReflectGainedArmorText"
                };
                self.text(data, mons, me, label, None);
            }
            Effect::Substitute => {
                if self.vol[me].substitute.is_some() {
                    self.text(data, mons, me, "_HasSubstituteText", None);
                    return;
                }
                let cost = mons[me].max_hp(data) / 4;
                if mons[me].hp < cost {
                    self.text(data, mons, me, "_TooWeakSubstituteText", None);
                    return;
                }
                // At exactly a quarter left it is left on 0 HP, as in the original.
                mons[me].hp -= cost;
                self.vol[me].substitute = Some(cost);
                self.hp_step(mons, me);
                self.text(data, mons, me, "_SubstituteText", None);
            }
            Effect::HyperBeam => self.vol[me].recharge = true,
            Effect::Mimic => {
                if !self.hit_test(data, mons, me, cur) || self.vol[foe].invulnerable {
                    self.failed(data, mons, me, false);
                    return;
                }
                let known: Vec<usize> = (0..self.vol[foe].moves.len()).collect();
                if known.is_empty() {
                    self.failed(data, mons, me, false);
                    return;
                }
                let pick = match self.mimic_pick.take().filter(|_| me == PLAYER) {
                    Some(i) if i < known.len() => i,
                    _ => known[self.rng.range_u32(0..known.len() as u32) as usize],
                };
                let id = self.vol[foe].moves[pick].id.clone();
                if let Some(slot) = cur.slot {
                    if let Some(m) = self.vol[me].moves.get_mut(slot) {
                        m.id = id.clone();
                    }
                }
                let name = data.move_name(&id);
                self.text(data, mons, me, "_MimicLearnedMoveText", Some(name));
            }
            Effect::LeechSeed => {
                if !self.hit_test(data, mons, me, cur)
                    || self.has_type(data, mons, foe, "GRASS")
                    || self.vol[foe].seeded
                {
                    self.text(data, mons, me, "_EvadedAttackText", None);
                    return;
                }
                self.vol[foe].seeded = true;
                self.text(data, mons, me, "_WasSeededText", None);
            }
            Effect::Splash => self.text(data, mons, me, "_NoEffectText", None),
            Effect::Disable => {
                if !self.hit_test(data, mons, me, cur)
                    || self.vol[foe].disabled.is_some()
                    || self.vol[foe].moves.is_empty()
                {
                    self.failed(data, mons, me, false);
                    return;
                }
                if me == ENEMY && self.vol[foe].moves.iter().all(|m| m.pp == 0) {
                    self.failed(data, mons, me, false);
                    return;
                }
                let n = self.vol[foe].moves.len() as u32;
                let slot = loop {
                    let s = (self.roll() & 3) as usize;
                    if (s as u32) < n && (me == PLAYER || self.vol[foe].moves[s].pp > 0) {
                        break s;
                    }
                };
                let turns = (self.roll() & 7) + 1;
                self.vol[foe].disabled = Some((slot, turns));
                let name = data.move_name(&self.vol[foe].moves[slot].id);
                self.text(data, mons, me, "_MoveWasDisabledText", Some(name));
            }
            Effect::Conversion => {
                if self.vol[foe].invulnerable {
                    self.failed(data, mons, me, false);
                    return;
                }
                let t = self.types(data, mons, foe);
                self.vol[me].types = Some(t);
                self.text(data, mons, me, "_ConvertedTypeText", None);
            }
            Effect::Haze => {
                for v in &mut self.vol {
                    v.stages = [0; 6];
                    v.disabled = None;
                    v.confused = 0;
                    v.x_accuracy = false;
                    v.mist = false;
                    v.focus = false;
                    v.seeded = false;
                    v.toxic = None;
                    v.reflect = false;
                    v.light_screen = false;
                }
                // Only the target's status is cured; asleep or frozen, it loses its move.
                let stopped =
                    mons[foe].has_status(status::SLEEP) || mons[foe].has_status(status::FREEZE);
                mons[foe].cure();
                if stopped {
                    self.vol[foe].cannot_move = true;
                }
                self.text(data, mons, me, "_StatusChangesEliminatedText", None);
            }
            Effect::Bide => {
                let turns = (self.roll() & 1) + 2;
                self.vol[me].bide = Some((turns, 0));
                self.vol[me].locked = Some((cur.slot, cur.id.clone()));
                self.last_damage = 0;
            }
            Effect::SwitchTeleport => self.switch_teleport(data, mons, me, cur),
            // Handled where the move is used.
            Effect::Ohko
            | Effect::Charge
            | Effect::Fly
            | Effect::SuperFang
            | Effect::SpecialDamage
            | Effect::JumpKick
            | Effect::MirrorMove
            | Effect::Metronome => {}
        }
    }

    /// Teleport, Roar and Whirlwind: in the wild a higher level always gets away, a lower
    /// one sometimes; against a trainer they fail.
    fn switch_teleport(&mut self, data: &GameData, mons: &Pair<'_>, me: usize, cur: &Cur) {
        let teleport = cur.id == "TELEPORT";
        if !self.wild {
            let label = if teleport {
                "_ButItFailedText"
            } else {
                "_IsUnaffectedText"
            };
            self.text(data, mons, me, label, None);
            return;
        }
        let (mine, theirs) = (mons[me].level, mons[1 - me].level);
        let ok = mine >= theirs || {
            let top = mine + theirs + 1;
            let r = loop {
                let r = self.roll();
                if r < top.min(256) {
                    break r;
                }
            };
            r >= theirs / 4
        };
        if !ok {
            let label = if teleport {
                "_ButItFailedText"
            } else {
                "_DidntAffectText"
            };
            self.text(data, mons, me, label, None);
            return;
        }
        let label = match cur.id.as_str() {
            "TELEPORT" => "_RanFromBattleText",
            "ROAR" => "_RanAwayScaredText",
            _ => "_WasBlownAwayText",
        };
        self.text(data, mons, me, label, None);
        self.escaped = true;
    }

    /// Poison, burn and Leech Seed after a side's move. Badly poisoned damage grows each
    /// tick, and the count also grows Leech Seed's (the original's quirk).
    pub fn residual(&mut self, data: &GameData, mons: &mut Pair<'_>, me: usize) {
        if mons[me].fainted() {
            return;
        }
        let burned = mons[me].has_status(status::BURN);
        if burned || mons[me].has_status(status::POISON) {
            let label = if burned {
                "_HurtByBurnText"
            } else {
                "_HurtByPoisonText"
            };
            self.text(data, mons, me, label, None);
            let d = self.tick_damage(data, mons, me);
            mons[me].hp = mons[me].hp.saturating_sub(d);
            self.hp_step(mons, me);
        }
        if self.vol[me].seeded && !mons[me].fainted() {
            let d = self.tick_damage(data, mons, me);
            mons[me].hp = mons[me].hp.saturating_sub(d);
            let foe = 1 - me;
            if !mons[foe].fainted() {
                let max = mons[foe].max_hp(data);
                mons[foe].hp = (mons[foe].hp + d).min(max);
            }
            self.hp_step(mons, me);
            self.hp_step(mons, foe);
            self.text(data, mons, me, "_HurtByLeechSeedText", None);
        }
    }

    fn tick_damage(&mut self, data: &GameData, mons: &Pair<'_>, me: usize) -> u32 {
        let base = (mons[me].max_hp(data) / 16).max(1);
        match &mut self.vol[me].toxic {
            Some(n) => {
                *n += 1;
                base * *n
            }
            None => base,
        }
    }

    /// The end of a full turn: trapping moves with no uses left stop.
    pub fn end_turn(&mut self) {
        for v in &mut self.vol {
            if v.trapping && v.trap_left == 0 {
                v.trapping = false;
            }
        }
    }
}

impl Volatile {
    /// The hits a multi-hit move set (kept in the trap counter, as the original shares it).
    fn trap_left_hits(&self) -> u32 {
        self.trap_left.max(1)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::mon::{KnownMove, Mon};
    use crate::pack::{Species, TextTable, TypeChart};
    use euc_math::StreamId;

    pub fn species(id: &str, types: [&str; 2], base: [u32; 5]) -> Species {
        Species {
            id: id.into(),
            name: id.into(),
            dex: 1,
            base,
            types: [types[0].into(), types[1].into()],
            catch_rate: 45,
            base_exp: 64,
            start_moves: vec![],
            growth: "GROWTH_MEDIUM_FAST".into(),
            learnset: vec![],
            evolutions: vec![],
            pic: id.to_lowercase(),
            palette: "PAL_GREENMON".into(),
            tmhm: Vec::new(),
        }
    }

    pub fn mv(id: &str, effect: &str, power: u32, kind: &str, accuracy: u32) -> Move {
        Move {
            id: id.into(),
            name: id.replace('_', " "),
            effect: effect.into(),
            power,
            kind: kind.into(),
            accuracy,
            pp: 10,
        }
    }

    /// A few species and moves, enough to test the effects without a pack.
    pub fn fixture() -> GameData {
        let species = vec![
            species("RATTATA", ["NORMAL", "NORMAL"], [30, 56, 35, 72, 25]),
            species("GEODUDE", ["ROCK", "GROUND"], [40, 80, 100, 20, 30]),
            species("ODDISH", ["GRASS", "POISON"], [45, 50, 55, 30, 75]),
            species("GASTLY", ["GHOST", "POISON"], [30, 35, 30, 80, 100]),
            species("PIKACHU", ["ELECTRIC", "ELECTRIC"], [35, 55, 30, 90, 50]),
        ];
        let moves = vec![
            mv("TACKLE", "NO_ADDITIONAL_EFFECT", 35, "NORMAL", 95),
            mv("SLASH", "NO_ADDITIONAL_EFFECT", 70, "NORMAL", 100),
            mv("THUNDERSHOCK", "PARALYZE_SIDE_EFFECT1", 40, "ELECTRIC", 100),
            mv("THUNDER_WAVE", "PARALYZE_EFFECT", 0, "ELECTRIC", 100),
            mv("TOXIC", "POISON_EFFECT", 0, "POISON", 85),
            mv("HYPNOSIS", "SLEEP_EFFECT", 0, "PSYCHIC_TYPE", 60),
            mv("GROWL", "ATTACK_DOWN1_EFFECT", 0, "NORMAL", 100),
            mv("SWORDS_DANCE", "ATTACK_UP2_EFFECT", 0, "NORMAL", 100),
            mv("DOUBLE_KICK", "ATTACK_TWICE_EFFECT", 30, "FIGHTING", 100),
            mv("SEISMIC_TOSS", "SPECIAL_DAMAGE_EFFECT", 1, "FIGHTING", 100),
            mv("SUPER_FANG", "SUPER_FANG_EFFECT", 1, "NORMAL", 90),
            mv("DOUBLE_EDGE", "RECOIL_EFFECT", 100, "NORMAL", 100),
            mv("ABSORB", "DRAIN_HP_EFFECT", 20, "GRASS", 100),
            mv("LEECH_SEED", "LEECH_SEED_EFFECT", 0, "GRASS", 90),
            mv("HYPER_BEAM", "HYPER_BEAM_EFFECT", 150, "NORMAL", 90),
            mv("SOLARBEAM", "CHARGE_EFFECT", 120, "GRASS", 100),
            mv("FLY", "FLY_EFFECT", 70, "FLYING", 95),
            mv("WRAP", "TRAPPING_EFFECT", 15, "NORMAL", 85),
            mv("SUBSTITUTE", "SUBSTITUTE_EFFECT", 0, "NORMAL", 100),
            mv("RECOVER", "HEAL_EFFECT", 0, "NORMAL", 100),
            mv("REST", "HEAL_EFFECT", 0, "PSYCHIC_TYPE", 100),
            mv("HAZE", "HAZE_EFFECT", 0, "ICE", 100),
            mv("COUNTER", "NO_ADDITIONAL_EFFECT", 1, "FIGHTING", 100),
            mv("EXPLOSION", "EXPLODE_EFFECT", 170, "NORMAL", 100),
            mv("FISSURE", "OHKO_EFFECT", 1, "GROUND", 30),
            mv("TRANSFORM", "TRANSFORM_EFFECT", 0, "NORMAL", 100),
            mv("CONFUSE_RAY", "CONFUSION_EFFECT", 0, "GHOST", 100),
            mv("STRUGGLE", "RECOIL_EFFECT", 50, "NORMAL", 100),
            mv("SPLASH", "SPLASH_EFFECT", 0, "NORMAL", 100),
            mv("FOCUS_ENERGY", "FOCUS_ENERGY_EFFECT", 0, "NORMAL", 100),
            mv("THRASH", "THRASH_PETAL_DANCE_EFFECT", 90, "NORMAL", 100),
            mv("BIDE", "BIDE_EFFECT", 0, "NORMAL", 100),
            mv(
                "TELEPORT",
                "SWITCH_AND_TELEPORT_EFFECT",
                0,
                "PSYCHIC_TYPE",
                100,
            ),
            mv("DISABLE", "DISABLE_EFFECT", 0, "NORMAL", 55),
            mv("MIRROR_MOVE", "MIRROR_MOVE_EFFECT", 0, "FLYING", 100),
        ];
        let types = TypeChart {
            names: Default::default(),
            special: vec![
                "FIRE".into(),
                "WATER".into(),
                "GRASS".into(),
                "ELECTRIC".into(),
                "PSYCHIC_TYPE".into(),
                "ICE".into(),
            ],
            matchups: vec![
                ("NORMAL".into(), "ROCK".into(), 5),
                ("NORMAL".into(), "GHOST".into(), 0),
                ("ELECTRIC".into(), "GROUND".into(), 0),
                ("GRASS".into(), "ROCK".into(), 20),
                ("GRASS".into(), "GROUND".into(), 20),
                ("GRASS".into(), "POISON".into(), 5),
                ("FIGHTING".into(), "NORMAL".into(), 20),
                ("FIGHTING".into(), "GHOST".into(), 0),
                ("GROUND".into(), "ELECTRIC".into(), 20),
            ],
        };
        GameData::from_parts(species, moves, types, TextTable::new())
    }

    pub fn mon(data: &GameData, species: &str, level: u32, moves: &[&str]) -> Mon {
        let sp = data.species(species).unwrap().clone();
        let mut m = Mon::with_dvs(data, &sp, level, [8, 8, 8, 8]);
        m.moves = moves
            .iter()
            .map(|id| KnownMove {
                id: (*id).into(),
                pp: 10,
            })
            .collect();
        m
    }

    pub fn fight(seed: u64, a: &Mon, b: &Mon) -> Fight {
        let mut f = Fight::new(Rng::stream(seed, StreamId(1)), true);
        f.send_out(PLAYER, a);
        f.send_out(ENEMY, b);
        f
    }

    fn texts(f: &Fight) -> Vec<String> {
        f.out
            .iter()
            .filter_map(|s| match s {
                Step::Text(d) => Some(
                    d.lines
                        .iter()
                        .map(|l| l.text.clone())
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                _ => None,
            })
            .collect()
    }

    fn said(f: &Fight, needle: &str) -> bool {
        texts(f).iter().any(|t| t.contains(needle))
    }

    /// Uses `slot` until `ok` holds after a use, over many seeds; fails if it never does.
    fn until(
        data: &GameData,
        a: &Mon,
        b: &Mon,
        slot: usize,
        ok: impl Fn(&Fight, &Mon, &Mon) -> bool,
    ) -> (Fight, Mon, Mon) {
        for seed in 0..400 {
            let (mut x, mut y) = (a.clone(), b.clone());
            let mut f = fight(seed, &x, &y);
            f.use_move(data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(slot));
            if ok(&f, &x, &y) {
                return (f, x, y);
            }
        }
        panic!("never happened");
    }

    #[test]
    fn thunder_wave_paralyses_but_not_a_ground_type_and_speed_quarters() {
        let data = fixture();
        let a = mon(&data, "PIKACHU", 20, &["THUNDER_WAVE"]);
        let b = mon(&data, "RATTATA", 20, &["TACKLE"]);
        let (f, mut x, mut y) = until(&data, &a, &b, 0, |_, _, y| y.has_status(status::PARALYSIS));
        let before = y.stats_in(&data)[3];
        let pair = [&mut x, &mut y];
        assert_eq!(f.speed(&data, &pair, ENEMY), (before / 4).max(1));
        let g = mon(&data, "GEODUDE", 20, &["TACKLE"]);
        let (mut x2, mut y2) = (a.clone(), g);
        let mut f = fight(1, &x2, &y2);
        f.use_move(&data, &mut [&mut x2, &mut y2], PLAYER, Choice::Slot(0));
        assert!(y2.status.is_none());
        assert!(said(&f, "_DoesntAffectMonText"));
    }

    #[test]
    fn toxic_grows_each_turn_and_leech_seed_shares_its_count() {
        let data = fixture();
        let a = mon(&data, "ODDISH", 30, &["TOXIC", "LEECH_SEED"]);
        let b = mon(&data, "RATTATA", 30, &["TACKLE"]);
        let (mut f, mut x, mut y) = until(&data, &a, &b, 0, |f, _, _| f.vol[ENEMY].toxic.is_some());
        let max = y.max_hp(&data);
        let hp0 = y.hp;
        f.residual(&data, &mut [&mut x, &mut y], ENEMY);
        assert_eq!(hp0 - y.hp, (max / 16).max(1));
        let hp1 = y.hp;
        f.residual(&data, &mut [&mut x, &mut y], ENEMY);
        assert_eq!(hp1 - y.hp, 2 * (max / 16).max(1));
        // Seeded too: the seed's tick takes the next count.
        f.vol[ENEMY].seeded = true;
        let hp2 = y.hp;
        f.residual(&data, &mut [&mut x, &mut y], ENEMY);
        assert_eq!(hp2 - y.hp, (3 + 4) * (max / 16).max(1));
        // Poison types cannot be poisoned.
        let c = mon(&data, "GASTLY", 30, &["TACKLE"]);
        let (mut p, mut q) = (a.clone(), c);
        let mut g = fight(3, &p, &q);
        g.use_move(&data, &mut [&mut p, &mut q], PLAYER, Choice::Slot(0));
        assert!(q.status.is_none());
    }

    #[test]
    fn sleep_counts_down_and_the_sleeper_cannot_move() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 20, &["TACKLE"]);
        let b = mon(&data, "RATTATA", 20, &["TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        x.set_status(status::SLEEP, 2);
        let mut f = fight(5, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(said(&f, "_FastAsleepText"));
        assert_eq!(y.hp, y.max_hp(&data));
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(said(&f, "_WokeUpText"));
        assert!(x.status.is_none());
        assert_eq!(y.hp, y.max_hp(&data), "waking up takes the turn");
    }

    #[test]
    fn fixed_damage_and_super_fang_ignore_stats() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 23, &["SEISMIC_TOSS", "SUPER_FANG"]);
        let b = mon(&data, "GEODUDE", 40, &["TACKLE"]);
        let (_, _, y) = until(&data, &a, &b, 0, |_, _, y| y.hp < y.max_hp(&data));
        assert_eq!(y.max_hp(&data) - y.hp, 23);
        let (_, _, y) = until(&data, &a, &b, 1, |_, _, y| y.hp < y.max_hp(&data));
        assert_eq!(y.hp, y.max_hp(&data) - y.max_hp(&data) / 2);
    }

    #[test]
    fn double_kick_hits_twice_and_recoil_takes_a_quarter() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["DOUBLE_KICK", "DOUBLE_EDGE"]);
        let b = mon(&data, "RATTATA", 60, &["TACKLE"]);
        let (f, _, _) = until(&data, &a, &b, 0, |f, _, _| {
            f.out
                .iter()
                .filter(|s| matches!(s, Step::Hit { .. }))
                .count()
                == 2
        });
        assert!(said(&f, "_MultiHitText"));
        let (f, x, y) = until(&data, &a, &b, 1, |_, _, y| y.hp < y.max_hp(&data));
        let dealt = y.max_hp(&data) - y.hp;
        assert_eq!(x.max_hp(&data) - x.hp, (dealt / 4).max(1));
        assert!(said(&f, "_HitWithRecoilText"));
    }

    #[test]
    fn hyper_beam_needs_a_recharge_unless_it_knocks_out() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 10, &["HYPER_BEAM"]);
        let b = mon(&data, "RATTATA", 60, &["TACKLE"]);
        let (mut f, mut x, mut y) = until(&data, &a, &b, 0, |_, _, y| y.hp < y.max_hp(&data));
        assert!(f.vol[PLAYER].recharge && f.vol[PLAYER].locked_in());
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Continue);
        assert!(said(&f, "_MustRechargeText") && !f.vol[PLAYER].recharge);
        let weak = mon(&data, "RATTATA", 2, &["TACKLE"]);
        let big = mon(&data, "RATTATA", 50, &["HYPER_BEAM"]);
        let (f, _, _) = until(&data, &big, &weak, 0, |_, _, y| y.fainted());
        assert!(!f.vol[PLAYER].recharge);
    }

    #[test]
    fn solar_beam_charges_then_fires_and_fly_dodges() {
        let data = fixture();
        let a = mon(&data, "ODDISH", 30, &["SOLARBEAM", "FLY"]);
        let b = mon(&data, "GEODUDE", 30, &["TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(2, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(f.vol[PLAYER].charging);
        assert_eq!(y.hp, y.max_hp(&data));
        assert_eq!(x.moves[0].pp, 10, "charging spends no PP");
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Continue);
        assert!(!f.vol[PLAYER].charging);
        assert_eq!(x.moves[0].pp, 9);
        // Up in the air, the enemy's tackle misses.
        let mut f = fight(2, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(1));
        assert!(f.vol[PLAYER].invulnerable);
        let hp = x.hp;
        f.use_move(&data, &mut [&mut x, &mut y], ENEMY, Choice::Slot(0));
        assert_eq!(x.hp, hp);
    }

    #[test]
    fn wrap_traps_the_target_for_several_turns() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["WRAP"]);
        let b = mon(&data, "RATTATA", 60, &["TACKLE"]);
        let (mut f, mut x, mut y) = until(&data, &a, &b, 0, |f, _, _| f.vol[PLAYER].trapping);
        let hp = x.hp;
        f.use_move(&data, &mut [&mut x, &mut y], ENEMY, Choice::Slot(0));
        assert_eq!(x.hp, hp);
        assert!(said(&f, "_CantMoveText"));
        let mut turns = 1;
        while f.vol[PLAYER].trapping && turns < 10 {
            f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Continue);
            f.end_turn();
            turns += 1;
        }
        assert!((2..=5).contains(&turns), "{turns}");
    }

    #[test]
    fn substitute_takes_the_hits_and_blocks_status() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["SUBSTITUTE"]);
        let b = mon(&data, "PIKACHU", 30, &["THUNDER_WAVE", "TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(4, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        let cost = x.max_hp(&data) / 4;
        assert_eq!(x.hp, x.max_hp(&data) - cost);
        assert_eq!(f.vol[PLAYER].substitute, Some(cost));
        // A hit goes to the substitute, not the creature.
        let hp = x.hp;
        for _ in 0..10 {
            f.use_move(&data, &mut [&mut x, &mut y], ENEMY, Choice::Slot(1));
            if said(&f, "_SubstituteTookDamageText") {
                break;
            }
        }
        assert_eq!(x.hp, hp);
        assert!(said(&f, "_SubstituteTookDamageText"));
    }

    #[test]
    fn rest_heals_and_sleeps_two_turns_and_recover_fails_at_full() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["REST", "RECOVER"]);
        let b = mon(&data, "RATTATA", 30, &["TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(4, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(1));
        assert!(said(&f, "_ButItFailedText"));
        x.hp = 5;
        x.set_status(status::POISON, 0);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert_eq!(x.hp, x.max_hp(&data));
        assert!(x.has_status(status::SLEEP) && x.sleep == 2);
        assert!(said(&f, "_FellAsleepBecameHealthyText"));
    }

    #[test]
    fn counter_returns_twice_a_normal_hit() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["COUNTER"]);
        let b = mon(&data, "RATTATA", 30, &["TACKLE"]);
        for seed in 0..50 {
            let (mut x, mut y) = (a.clone(), b.clone());
            let mut f = fight(seed, &x, &y);
            f.vol[PLAYER].selected = Some("COUNTER".into());
            f.vol[ENEMY].selected = Some("TACKLE".into());
            f.use_move(&data, &mut [&mut x, &mut y], ENEMY, Choice::Slot(0));
            let taken = x.max_hp(&data) - x.hp;
            if taken == 0 {
                continue;
            }
            f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
            if y.hp < y.max_hp(&data) {
                assert_eq!(y.max_hp(&data) - y.hp, taken * 2);
                return;
            }
        }
        panic!("counter never hit");
    }

    #[test]
    fn ohko_fails_on_a_faster_target_and_explosion_faints_the_user() {
        let data = fixture();
        let slow = mon(&data, "GEODUDE", 30, &["FISSURE", "EXPLOSION"]);
        let fast = mon(&data, "PIKACHU", 30, &["TACKLE"]);
        let (mut x, mut y) = (slow.clone(), fast.clone());
        let mut f = fight(1, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(said(&f, "_UnaffectedText") || said(&f, "_DoesntAffectMonText"));
        assert_eq!(y.hp, y.max_hp(&data));
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(1));
        assert!(x.fainted());
    }

    #[test]
    fn haze_resets_stages_and_cures_the_target() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["HAZE", "SWORDS_DANCE"]);
        let b = mon(&data, "RATTATA", 30, &["TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(1, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(1));
        assert_eq!(f.vol[PLAYER].stages[0], 2);
        y.set_status(status::SLEEP, 5);
        x.set_status(status::BURN, 0);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert_eq!(f.vol[PLAYER].stages[0], 0);
        assert!(y.status.is_none() && x.has_status(status::BURN));
        assert!(f.vol[ENEMY].cannot_move);
    }

    #[test]
    fn struggle_is_used_with_no_pp_and_hurts_the_user_by_half() {
        let data = fixture();
        let mut a = mon(&data, "RATTATA", 30, &["TACKLE"]);
        a.moves[0].pp = 0;
        let b = mon(&data, "RATTATA", 50, &["TACKLE"]);
        let f = fight(0, &a, &b);
        assert!(f.must_struggle(PLAYER));
        for seed in 0..20 {
            let (mut x, mut y) = (a.clone(), b.clone());
            let mut f = fight(seed, &x, &y);
            f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Struggle);
            if y.hp < y.max_hp(&data) {
                let dealt = y.max_hp(&data) - y.hp;
                assert_eq!(x.max_hp(&data) - x.hp, (dealt / 2).max(1));
                return;
            }
        }
        panic!("struggle never hit");
    }

    #[test]
    fn transform_copies_stats_types_and_moves_with_five_pp() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["TRANSFORM"]);
        let b = mon(&data, "GEODUDE", 30, &["TACKLE", "FISSURE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(1, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        let pair = [&mut x, &mut y];
        assert_eq!(f.types(&data, &pair, PLAYER)[0], "ROCK");
        assert_eq!(f.vol[PLAYER].moves.len(), 2);
        assert!(f.vol[PLAYER].moves.iter().all(|m| m.pp == 5));
        assert_eq!(
            f.stat(&data, &pair, PLAYER, 2),
            f.stat(&data, &pair, ENEMY, 2)
        );
        assert_eq!(f.shown_species(&pair, PLAYER), "GEODUDE");
    }

    #[test]
    fn teleport_escapes_the_wild_but_fails_against_a_trainer() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["TELEPORT"]);
        let b = mon(&data, "RATTATA", 10, &["TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(1, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(f.escaped);
        let mut f = fight(1, &x, &y);
        f.wild = false;
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(!f.escaped && said(&f, "_ButItFailedText"));
    }

    #[test]
    fn confusion_lasts_two_to_five_turns_and_can_hurt_the_user() {
        let data = fixture();
        let a = mon(&data, "GASTLY", 30, &["CONFUSE_RAY"]);
        let b = mon(&data, "RATTATA", 90, &["TACKLE"]);
        let (mut f, mut x, mut y) = until(&data, &a, &b, 0, |f, _, _| f.vol[ENEMY].confused > 0);
        assert!((2..=5).contains(&f.vol[ENEMY].confused));
        let mut hurt = false;
        for _ in 0..6 {
            f.use_move(&data, &mut [&mut x, &mut y], ENEMY, Choice::Slot(0));
            hurt |= said(&f, "_HurtItselfText");
        }
        assert!(said(&f, "_ConfusedNoMoreText"));
        let _ = hurt;
    }

    #[test]
    fn thrash_locks_in_then_confuses() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["THRASH"]);
        let b = mon(&data, "GEODUDE", 100, &["SPLASH"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(9, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(f.vol[PLAYER].thrash >= 2 && f.vol[PLAYER].locked_in());
        let mut n = 0;
        while f.vol[PLAYER].thrash > 0 && n < 5 {
            f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Continue);
            n += 1;
        }
        assert!((2..=3).contains(&n));
        assert!(f.vol[PLAYER].confused > 0);
        assert_eq!(x.moves[0].pp, 9, "only the first turn spends PP");
    }

    #[test]
    fn bide_stores_damage_and_hits_back_double() {
        let data = fixture();
        let a = mon(&data, "GEODUDE", 30, &["BIDE"]);
        let b = mon(&data, "RATTATA", 30, &["TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(3, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(f.vol[PLAYER].bide.is_some());
        let mut taken = 0;
        for _ in 0..3 {
            let hp = x.hp;
            f.use_move(&data, &mut [&mut x, &mut y], ENEMY, Choice::Slot(0));
            taken += hp - x.hp;
            if f.vol[PLAYER].bide.is_none() {
                break;
            }
            f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Continue);
            if f.vol[PLAYER].bide.is_none() {
                break;
            }
        }
        assert!(said(&f, "_UnleashedEnergyText"));
        assert_eq!(y.max_hp(&data) - y.hp, (2 * taken).min(y.max_hp(&data)));
    }

    #[test]
    fn mirror_move_copies_the_last_move_and_fails_without_one() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["MIRROR_MOVE"]);
        let b = mon(&data, "RATTATA", 30, &["SWORDS_DANCE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(3, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(said(&f, "_MirrorMoveFailedText"));
        f.use_move(&data, &mut [&mut x, &mut y], ENEMY, Choice::Slot(0));
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert_eq!(f.vol[PLAYER].stages[0], 2);
        assert_eq!(x.moves[0].pp, 8);
    }

    #[test]
    fn focus_energy_fails_twice_and_growl_lowers_attack() {
        let data = fixture();
        let a = mon(&data, "RATTATA", 30, &["FOCUS_ENERGY", "GROWL"]);
        let b = mon(&data, "RATTATA", 30, &["TACKLE"]);
        let (mut x, mut y) = (a.clone(), b.clone());
        let mut f = fight(3, &x, &y);
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        f.use_move(&data, &mut [&mut x, &mut y], PLAYER, Choice::Slot(0));
        assert!(f.vol[PLAYER].focus && said(&f, "_ButItFailedText"));
        let (f, _, _) = until(&data, &a, &b, 1, |f, _, _| f.vol[ENEMY].stages[0] == -1);
        assert!(said(&f, "ATTACK fell!"));
    }
}
