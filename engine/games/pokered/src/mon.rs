//! One creature: its species, level, hidden values, stats and moves, by the original's rules,
//! and the experience it earns.

use euc_math::Rng;
use serde::{Deserialize, Serialize};

use crate::data::GameData;
use crate::pack::Species;

/// A move a creature knows, and the points it has left.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownMove {
    pub id: String,
    pub pp: u32,
}

/// The status conditions a creature keeps out of battle, as the original's status byte.
pub mod status {
    pub const SLEEP: &str = "SLP";
    pub const POISON: &str = "PSN";
    pub const BURN: &str = "BRN";
    pub const FREEZE: &str = "FRZ";
    pub const PARALYSIS: &str = "PAR";
}

/// A creature in a party or a battle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mon {
    pub species: String,
    pub nick: String,
    pub level: u32,
    pub exp: u32,
    /// Attack, defense, speed and special hidden values, 0 to 15. HP's comes from them.
    pub dvs: [u32; 4],
    /// Effort for HP, attack, defense, speed and special.
    pub stat_exp: [u32; 5],
    pub hp: u32,
    pub moves: Vec<KnownMove>,
    /// Asleep, poisoned and the like (see [`status`]); `None` when healthy. Fainted is
    /// `hp == 0`.
    pub status: Option<String>,
    /// Turns of sleep left, while the status is [`status::SLEEP`].
    #[serde(default)]
    pub sleep: u32,
    /// The original trainer's name and ID number; a creature from another trainer earns
    /// boosted experience.
    #[serde(default)]
    pub ot: String,
    #[serde(default)]
    pub ot_id: u32,
}

/// HP, attack, defense, speed, special.
pub type Stats = [u32; 5];

/// The most a stat can be.
pub const MAX_STAT: u32 = 999;

impl Mon {
    /// A creature of `species` at `level` with random hidden values and the last four moves
    /// it would know by then.
    pub fn new(data: &GameData, species: &Species, level: u32, rng: &mut Rng) -> Self {
        let dvs = [0; 4].map(|_: u32| rng.range_u32(0..16));
        Self::with_dvs(data, species, level, dvs)
    }

    /// A creature with the given hidden values (a trainer's are fixed).
    pub fn with_dvs(data: &GameData, species: &Species, level: u32, dvs: [u32; 4]) -> Self {
        let mut mon = Self {
            species: species.id.clone(),
            nick: species.name.clone(),
            level,
            exp: exp_for_level(&species.growth, level),
            dvs,
            stat_exp: [0; 5],
            hp: 0,
            moves: Vec::new(),
            status: None,
            sleep: 0,
            ot: String::new(),
            ot_id: 0,
        };
        let mut ids: Vec<String> = species.start_moves.clone();
        for (lv, m) in &species.learnset {
            if *lv <= level && !ids.contains(m) {
                ids.push(m.clone());
            }
        }
        let skip = ids.len().saturating_sub(4);
        for id in ids.into_iter().skip(skip) {
            let pp = data.move_data(&id).map_or(0, |m| m.pp);
            mon.moves.push(KnownMove { id, pp });
        }
        mon.hp = mon.stats(species)[0];
        mon
    }

    pub fn hp_dv(&self) -> u32 {
        ((self.dvs[0] & 1) << 3)
            | ((self.dvs[1] & 1) << 2)
            | ((self.dvs[2] & 1) << 1)
            | (self.dvs[3] & 1)
    }

    /// The five stats at the current level.
    pub fn stats(&self, species: &Species) -> Stats {
        let dv = [
            self.hp_dv(),
            self.dvs[0],
            self.dvs[1],
            self.dvs[2],
            self.dvs[3],
        ];
        let mut out = [0; 5];
        for i in 0..5 {
            let effort = (f64::from(self.stat_exp[i]).sqrt().ceil() as u32).min(255) / 4;
            let core = ((species.base[i] + dv[i]) * 2 + effort) * self.level / 100;
            out[i] = if i == 0 {
                core + self.level + 10
            } else {
                core + 5
            }
            .min(MAX_STAT);
        }
        out
    }

    /// The stats, looked up by species (all ones when the pack lacks it).
    pub fn stats_in(&self, data: &GameData) -> Stats {
        data.species(&self.species)
            .map_or([1; 5], |s| self.stats(s))
    }

    pub fn max_hp(&self, data: &GameData) -> u32 {
        data.species(&self.species).map_or(1, |s| self.stats(s)[0])
    }

    pub fn fainted(&self) -> bool {
        self.hp == 0
    }

    pub fn has_status(&self, s: &str) -> bool {
        self.status.as_deref() == Some(s)
    }

    /// Sets a status (and the sleep counter for sleep).
    pub fn set_status(&mut self, s: &str, sleep: u32) {
        self.status = Some(s.to_string());
        self.sleep = if s == status::SLEEP { sleep } else { 0 };
    }

    pub fn cure(&mut self) {
        self.status = None;
        self.sleep = 0;
    }

    /// Back to full HP, full PP, no status (a rest at home or a centre).
    pub fn heal(&mut self, data: &GameData) {
        self.hp = self.max_hp(data);
        self.cure();
        for m in &mut self.moves {
            m.pp = data.move_data(&m.id).map_or(m.pp, |d| d.pp);
        }
    }

    /// Adds stat experience (effort) from a beaten foe's (possibly shared) base stats.
    pub fn gain_stat_exp(&mut self, base: &[u32; 5]) {
        for (e, b) in self.stat_exp.iter_mut().zip(base) {
            *e = (*e + b).min(65535);
        }
    }

    /// Adds experience; returns the levels reached and the moves learned on the way, in
    /// order. A move it would learn with four already known is returned as
    /// [`Gain::CouldNotLearn`] for the game to ask about.
    pub fn gain_exp(&mut self, data: &GameData, exp: u32) -> Vec<Gain> {
        let Some(species) = data.species(&self.species).cloned() else {
            return Vec::new();
        };
        self.exp = self
            .exp
            .saturating_add(exp)
            .min(exp_for_level(&species.growth, 100));
        let mut out = Vec::new();
        while self.level < 100 && self.exp >= exp_for_level(&species.growth, self.level + 1) {
            let before = self.stats(&species)[0];
            self.level += 1;
            let after = self.stats(&species)[0];
            // HP rises with max HP, as the original adds the difference.
            if !self.fainted() {
                self.hp = (self.hp + after - before).min(after);
            }
            out.push(Gain::Level(self.level));
            out.extend(self.level_moves(data, &species));
        }
        out
    }

    /// The moves its species learns at its current level: learned when there is room,
    /// otherwise returned to ask about.
    pub fn level_moves(&mut self, data: &GameData, species: &Species) -> Vec<Gain> {
        let mut out = Vec::new();
        for (lv, m) in &species.learnset {
            if *lv == self.level && !self.knows(m) {
                if self.learn(data, m) {
                    out.push(Gain::Learned(m.clone()));
                } else {
                    out.push(Gain::CouldNotLearn(m.clone()));
                }
            }
        }
        out
    }

    /// Experience and effort from beating `foe` (the original's single-participant case).
    pub fn gain(&mut self, data: &GameData, exp: u32, foe: &Species) -> Vec<Gain> {
        self.gain_stat_exp(&foe.base);
        self.gain_exp(data, exp)
    }

    pub fn knows(&self, id: &str) -> bool {
        self.moves.iter().any(|k| k.id == id)
    }

    /// Learns `id` when it knows fewer than four moves; returns whether it did.
    pub fn learn(&mut self, data: &GameData, id: &str) -> bool {
        if self.moves.len() >= 4 || self.knows(id) {
            return false;
        }
        let pp = data.move_data(id).map_or(0, |d| d.pp);
        self.moves.push(KnownMove { id: id.into(), pp });
        true
    }

    /// Forgets the move in `slot` for `id`, with full PP.
    pub fn replace_move(&mut self, data: &GameData, slot: usize, id: &str) {
        let pp = data.move_data(id).map_or(0, |d| d.pp);
        if let Some(m) = self.moves.get_mut(slot) {
            *m = KnownMove { id: id.into(), pp };
        }
    }

    /// Experience still needed for the next level (0 at level 100).
    pub fn exp_to_next(&self, data: &GameData) -> u32 {
        match data.species(&self.species) {
            Some(s) if self.level < 100 => {
                exp_for_level(&s.growth, self.level + 1).saturating_sub(self.exp)
            }
            _ => 0,
        }
    }
}

/// What gaining experience did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gain {
    Level(u32),
    Learned(String),
    /// A move it would learn with four already; the game asks which to forget.
    CouldNotLearn(String),
}

/// Experience needed to reach `level`, by growth rate.
pub fn exp_for_level(growth: &str, level: u32) -> u32 {
    let n = i64::from(level.clamp(1, 100));
    let n3 = n * n * n;
    let v = match growth {
        "GROWTH_FAST" => n3 * 4 / 5,
        "GROWTH_SLOW" => n3 * 5 / 4,
        "GROWTH_MEDIUM_SLOW" => n3 * 6 / 5 - 15 * n * n + 100 * n - 140,
        "GROWTH_SLIGHTLY_FAST" => n3 * 3 / 4 + 10 * n * n - 30,
        "GROWTH_SLIGHTLY_SLOW" => n3 * 3 / 4 + 20 * n * n - 70,
        _ => n3,
    };
    v.max(0) as u32
}

/// Experience for beating a creature of `foe` at `level` alone (a trainer's gives half as
/// much again).
pub fn exp_reward(foe: &Species, level: u32, trainer: bool) -> u32 {
    exp_share(foe, level, 1, trainer, false)
}

/// The first generation's experience split: the foe's base experience is divided among the
/// `sharers` that fought it (whole numbers), times its level over 7, then half as much again
/// for a creature from another trainer and again in a trainer battle.
pub fn exp_share(foe: &Species, level: u32, sharers: u32, trainer: bool, traded: bool) -> u32 {
    let base = foe.base_exp / sharers.max(1);
    let mut exp = base * level / 7;
    if traded {
        exp += exp / 2;
    }
    if trainer {
        exp += exp / 2;
    }
    exp
}

/// The effort each of `sharers` gets: the foe's base stats divided among them.
pub fn stat_exp_share(foe: &Species, sharers: u32) -> [u32; 5] {
    foe.base.map(|b| b / sharers.max(1))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn pidgey() -> Species {
        Species {
            id: "PIDGEY".into(),
            name: "PIDGEY".into(),
            dex: 16,
            base: [40, 45, 40, 56, 35],
            types: ["NORMAL".into(), "FLYING".into()],
            catch_rate: 255,
            base_exp: 55,
            start_moves: vec!["GUST".into()],
            growth: "GROWTH_MEDIUM_SLOW".into(),
            learnset: vec![(5, "SAND_ATTACK".into())],
            evolutions: vec![("LEVEL".into(), "18".into(), "PIDGEOTTO".into())],
            pic: "pidgey".into(),
            palette: "PAL_BROWNMON".into(),
            tmhm: Vec::new(),
        }
    }

    pub fn bare(species: &str, level: u32) -> Mon {
        Mon {
            species: species.into(),
            nick: species.into(),
            level,
            exp: 0,
            dvs: [15, 15, 15, 15],
            stat_exp: [0; 5],
            hp: 0,
            moves: vec![],
            status: None,
            sleep: 0,
            ot: String::new(),
            ot_id: 0,
        }
    }

    #[test]
    fn stats_follow_the_original_formula() {
        let mut mon = bare("PIDGEY", 5);
        assert_eq!(mon.hp_dv(), 15);
        // HP: ((40 + 15) * 2 * 5 / 100) + 5 + 10 = 20; attack: (45 + 15) * 2 * 5 / 100 + 5 = 11.
        assert_eq!(mon.stats(&pidgey()), [20, 11, 10, 12, 10]);
        mon.dvs = [0; 4];
        assert_eq!(mon.stats(&pidgey())[0], 19);
    }

    #[test]
    fn growth_rates_match_their_curves() {
        assert_eq!(exp_for_level("GROWTH_MEDIUM_FAST", 5), 125);
        assert_eq!(exp_for_level("GROWTH_MEDIUM_SLOW", 5), 135);
        assert_eq!(exp_for_level("GROWTH_FAST", 10), 800);
        assert_eq!(exp_for_level("GROWTH_SLOW", 10), 1250);
        assert_eq!(exp_for_level("GROWTH_MEDIUM_SLOW", 1), 0);
        assert_eq!(exp_reward(&pidgey(), 3, false), 23);
    }

    #[test]
    fn experience_is_split_among_the_creatures_that_fought() {
        let p = pidgey();
        // Alone: 55 * 10 / 7 = 78; shared by two: 27 * 10 / 7 = 38 each.
        assert_eq!(exp_share(&p, 10, 1, false, false), 78);
        assert_eq!(exp_share(&p, 10, 2, false, false), 38);
        // A trainer's creature gives half as much again, and so does a traded one.
        assert_eq!(exp_share(&p, 10, 1, true, false), 117);
        assert_eq!(exp_share(&p, 10, 1, true, true), 175);
        assert_eq!(stat_exp_share(&p, 2), [20, 22, 20, 28, 17]);
        let mut m = bare("PIDGEY", 5);
        m.gain_stat_exp(&[65530, 1, 0, 0, 0]);
        m.gain_stat_exp(&[10, 1, 0, 0, 0]);
        assert_eq!(m.stat_exp[..2], [65535, 2]);
    }
}
