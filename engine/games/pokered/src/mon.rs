//! One creature: its species, level, hidden values, stats and moves, by the original's rules.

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
    /// Asleep, poisoned and the like; `None` when healthy. Fainted is `hp == 0`.
    pub status: Option<String>,
}

/// HP, attack, defense, speed, special.
pub type Stats = [u32; 5];

impl Mon {
    /// A creature of `species` at `level` with random hidden values and the last four moves
    /// it would know by then.
    pub fn new(data: &GameData, species: &Species, level: u32, rng: &mut Rng) -> Self {
        let dvs = [0; 4].map(|_: u32| rng.range_u32(0..16));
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
            };
        }
        out
    }

    pub fn max_hp(&self, data: &GameData) -> u32 {
        data.species(&self.species).map_or(1, |s| self.stats(s)[0])
    }

    pub fn fainted(&self) -> bool {
        self.hp == 0
    }

    /// Back to full HP, full PP, no status (a rest at home or a centre).
    pub fn heal(&mut self, data: &GameData) {
        self.hp = self.max_hp(data);
        self.status = None;
        for m in &mut self.moves {
            m.pp = data.move_data(&m.id).map_or(m.pp, |d| d.pp);
        }
    }

    /// Adds experience and effort from beating `foe`; returns the levels reached and the
    /// moves learned on the way, in order.
    pub fn gain(&mut self, data: &GameData, exp: u32, foe: &Species) -> Vec<Gain> {
        let Some(species) = data.species(&self.species).cloned() else {
            return Vec::new();
        };
        for i in 0..5 {
            self.stat_exp[i] = (self.stat_exp[i] + foe.base[i]).min(65535);
        }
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
            self.hp = (self.hp + after - before).min(after);
            out.push(Gain::Level(self.level));
            for (lv, m) in &species.learnset {
                if *lv == self.level && !self.moves.iter().any(|k| &k.id == m) {
                    if self.moves.len() < 4 {
                        let pp = data.move_data(m).map_or(0, |d| d.pp);
                        self.moves.push(KnownMove { id: m.clone(), pp });
                        out.push(Gain::Learned(m.clone()));
                    } else {
                        out.push(Gain::CouldNotLearn(m.clone()));
                    }
                }
            }
        }
        out
    }
}

/// What gaining experience did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gain {
    Level(u32),
    Learned(String),
    /// A move it would learn with four already; the original asks which to forget.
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

/// Experience for beating a creature of `foe` at `level` in the wild (a trainer's gives half
/// as much again).
pub fn exp_reward(foe: &Species, level: u32, trainer: bool) -> u32 {
    let base = foe.base_exp * level / 7;
    if trainer {
        base * 3 / 2
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pidgey() -> Species {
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
            evolutions: vec![],
            pic: "pidgey".into(),
            palette: "PAL_BROWNMON".into(),
        }
    }

    #[test]
    fn stats_follow_the_original_formula() {
        let mut mon = Mon {
            species: "PIDGEY".into(),
            nick: "PIDGEY".into(),
            level: 5,
            exp: 0,
            dvs: [15, 15, 15, 15],
            stat_exp: [0; 5],
            hp: 0,
            moves: vec![],
            status: None,
        };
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
}
