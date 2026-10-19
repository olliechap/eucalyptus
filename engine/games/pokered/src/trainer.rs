//! Trainers: their parties from the pack, the prize money, and the trainer AI (the move
//! choice modifications and each class's item and switch routine), by the original's rules.

use euc_math::Rng;

use crate::data::GameData;
use crate::fight::Volatile;
use crate::mon::{KnownMove, Mon};
use crate::moves::{self, Effect, Stat};
use crate::pack::TrainerClass;

/// Trainers' creatures have fixed hidden values (attack 9, the rest 8).
pub const TRAINER_DVS: [u32; 4] = [9, 8, 8, 8];

/// The gym leaders' signature moves: which `LoneMoves` entry (from 1) the map script picks
/// for each leader's class (and party number, for Giovanni's gym battle).
pub fn lone_move_index(class: &str, party: usize) -> Option<usize> {
    match (class, party) {
        ("BROCK", _) => Some(1),
        ("MISTY", _) => Some(2),
        ("LT_SURGE", _) => Some(3),
        ("ERIKA", _) => Some(4),
        ("KOGA", _) => Some(5),
        ("SABRINA", _) => Some(6),
        ("BLAINE", _) => Some(7),
        ("GIOVANNI", 3) => Some(8),
        _ => None,
    }
}

/// The name a trainer goes by in battle: the rival's own name for the rival classes, else
/// the class name.
pub fn trainer_name(class: &TrainerClass, rival: &str) -> String {
    if class.id.starts_with("RIVAL") {
        rival.to_string()
    } else {
        class.name.clone()
    }
}

/// Builds party `n` (from 1) of a class, with the signature moves the original adds.
pub fn party(data: &GameData, class: &TrainerClass, n: usize) -> Option<Vec<Mon>> {
    let list = class.parties.get(n.checked_sub(1)?)?;
    let mut out = Vec::new();
    for (level, species) in list {
        let sp = data.species(species)?;
        out.push(Mon::with_dvs(data, sp, *level, TRAINER_DVS));
    }
    let set_third = |mons: &mut Vec<Mon>, slot: usize, id: &str| {
        if let Some(m) = mons.get_mut(slot) {
            let pp = data.move_data(id).map_or(0, |d| d.pp);
            let km = KnownMove { id: id.into(), pp };
            if m.moves.len() > 2 {
                m.moves[2] = km;
            } else if !m.knows(id) {
                m.moves.push(km);
            }
        }
    };
    if let Some(i) = lone_move_index(&class.id, n) {
        if let Some((slot, id)) = data.trainers.lone_moves.get(i - 1) {
            set_third(&mut out, (*slot as usize).saturating_sub(1), id);
        }
    } else if let Some((_, id)) = data
        .trainers
        .team_moves
        .iter()
        .find(|(c, _)| *c == class.id)
    {
        set_third(&mut out, 4, id);
    } else if class.id == "RIVAL3" {
        set_third(&mut out, 0, "SKY_ATTACK");
        let starter_move = match out.get(5).map(|m| m.species.as_str()) {
            Some("VENUSAUR") => Some("MEGA_DRAIN"),
            Some("CHARIZARD") => Some("FIRE_BLAST"),
            Some("BLASTOISE") => Some("BLIZZARD"),
            _ => None,
        };
        if let Some(id) = starter_move {
            set_third(&mut out, 5, id);
        }
    }
    Some(out)
}

/// Prize money: the class's base times the last creature's level, over 100.
pub fn prize(class: &TrainerClass, last_level: u32) -> u32 {
    class.money * last_level / 100
}

/// The trainer AI's move choice. Every known move starts at 10 (a disabled one at 80); the
/// class's modifications add to or take from them; then one of the lowest is picked by the
/// usual quarter rolls. Returns a slot, or `None` to struggle.
pub fn choose_move(
    data: &GameData,
    mods: &[u32],
    me: &Volatile,
    target: &Mon,
    target_types: &[String; 2],
    rng: &mut Rng,
) -> Option<usize> {
    let n = me.moves.len();
    if n == 0 {
        return None;
    }
    let disabled = me.disabled.map(|d| d.0);
    if n == 1 && disabled == Some(0) {
        return None;
    }
    let mut score = [10i32; 4];
    if let Some(d) = disabled {
        score[d] = 0x50;
    }
    let info: Vec<(Effect, u32, String)> = me
        .moves
        .iter()
        .map(|m| match data.move_data(&m.id) {
            Some(d) => (Effect::from_id(&d.effect), d.power, d.kind.clone()),
            None => (Effect::Unknown, 0, String::new()),
        })
        .collect();
    for &modification in mods {
        match modification {
            1 if target.status.is_some() => {
                for (i, (effect, power, _)) in info.iter().enumerate() {
                    if *power == 0 && effect.inflicts_status() {
                        score[i] += 5;
                    }
                }
            }
            2 if me.turns == 1 => {
                for (i, (effect, _, _)) in info.iter().enumerate() {
                    if effect.ai_prefers() {
                        score[i] -= 1;
                    }
                }
            }
            3 => {
                for (i, (_, _, kind)) in info.iter().enumerate() {
                    match ai_effectiveness(data, kind, target_types) {
                        None => {}
                        Some(m) if m > 10 => score[i] -= 1,
                        Some(_) => {
                            let better = info.iter().any(|(e, p, k)| {
                                matches!(e, Effect::SuperFang | Effect::SpecialDamage | Effect::Fly)
                                    || (k != kind && *p > 0)
                            });
                            if better {
                                score[i] += 1;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let best = score[..n].iter().copied().min().unwrap_or(10);
    let allowed: Vec<bool> = (0..4)
        .map(|i| i < n && (mods.is_empty() || score[i] == best))
        .collect();
    Some(pick_slot(&allowed, disabled, rng))
}

/// The first matching row of the type chart for a move type against either of the target's
/// types (the original's AI looks no further), or `None` when none matches.
pub fn ai_effectiveness(data: &GameData, kind: &str, target: &[String; 2]) -> Option<u32> {
    data.types
        .matchups
        .iter()
        .find(|(a, d, _)| a == kind && (d == &target[0] || d == &target[1]))
        .map(|(_, _, m)| *m)
}

/// A wild creature's move: any it knows, at random by quarters, never a disabled one.
pub fn wild_move(me: &Volatile, rng: &mut Rng) -> Option<usize> {
    let n = me.moves.len();
    let disabled = me.disabled.map(|d| d.0);
    if n == 0 || (n == 1 && disabled == Some(0)) {
        return None;
    }
    let allowed: Vec<bool> = (0..4).map(|i| i < n).collect();
    Some(pick_slot(&allowed, disabled, rng))
}

fn pick_slot(allowed: &[bool], disabled: Option<usize>, rng: &mut Rng) -> usize {
    for _ in 0..1000 {
        let r = rng.range_u32(0..256);
        let slot = if r < moves::percent(25) {
            0
        } else if r < moves::percent(50) {
            1
        } else if r < moves::percent(75) - 1 {
            2
        } else {
            3
        };
        if allowed.get(slot) == Some(&true) && disabled != Some(slot) {
            return slot;
        }
    }
    allowed.iter().position(|a| *a).unwrap_or(0)
}

/// Something a trainer does instead of a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiAction {
    /// Heals this much HP with the item.
    Heal(u32, &'static str),
    FullRestore,
    FullHeal,
    XItem(Stat, &'static str),
    GuardSpec,
    Switch,
}

/// A class's AI routine, given a roll out of 256, its creature's HP, whether it has a status
/// and how many of its creatures can still fight.
pub fn ai_action(
    routine: &str,
    roll: u32,
    hp: u32,
    max: u32,
    statused: bool,
    alive: usize,
) -> Option<AiAction> {
    let below = |frac: u32| hp < max / frac;
    let chance = |n: u32| roll < n;
    let quarter = moves::percent(25) + 1;
    let half = moves::percent(50) + 1;
    let thirteenth = moves::percent(13) - 1;
    let switch = (alive >= 2).then_some(AiAction::Switch);
    match routine {
        "JugglerAI" if chance(quarter) => switch,
        "BlackbeltAI" if chance(thirteenth) => Some(AiAction::XItem(Stat::Attack, "X_ATTACK")),
        "CooltrainerMAI" | "KogaAI" if chance(quarter) => {
            Some(AiAction::XItem(Stat::Attack, "X_ATTACK"))
        }
        "GiovanniAI" if chance(quarter) => Some(AiAction::GuardSpec),
        "CooltrainerFAI" => {
            if below(10) {
                Some(AiAction::Heal(200, "HYPER_POTION"))
            } else if below(5) {
                switch
            } else {
                None
            }
        }
        "BrockAI" if statused => Some(AiAction::FullHeal),
        "MistyAI" | "BrunoAI" if chance(quarter) => {
            Some(AiAction::XItem(Stat::Defense, "X_DEFEND"))
        }
        "LtSurgeAI" if chance(quarter) => Some(AiAction::XItem(Stat::Speed, "X_SPEED")),
        "ErikaAI" if chance(half) && below(10) => Some(AiAction::Heal(50, "SUPER_POTION")),
        "BlaineAI" if chance(quarter) => Some(AiAction::Heal(50, "SUPER_POTION")),
        "SabrinaAI" if chance(quarter) && below(10) => Some(AiAction::Heal(200, "HYPER_POTION")),
        "Rival2AI" if chance(thirteenth) && below(5) => Some(AiAction::Heal(20, "POTION")),
        "Rival3AI" if chance(thirteenth) && below(5) => Some(AiAction::FullRestore),
        "LoreleiAI" if chance(half) && below(5) => Some(AiAction::Heal(50, "SUPER_POTION")),
        "AgathaAI" => {
            if chance(moves::percent(8)) && switch.is_some() {
                switch
            } else if chance(half) && below(4) {
                Some(AiAction::Heal(50, "SUPER_POTION"))
            } else {
                None
            }
        }
        "LanceAI" if chance(half) && below(5) => Some(AiAction::Heal(200, "HYPER_POTION")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fight::tests::{fixture, mon};
    use crate::mon::status;
    use euc_math::StreamId;

    fn class(mods: Vec<u32>) -> TrainerClass {
        TrainerClass {
            id: "LASS".into(),
            name: "LASS".into(),
            pic: "lass".into(),
            money: 1500,
            move_choices: mods,
            ai_uses: 3,
            ai: "GenericAI".into(),
            parties: vec![vec![(9, "RATTATA".into()), (11, "PIKACHU".into())]],
        }
    }

    #[test]
    fn parties_build_with_fixed_hidden_values_and_prize_money() {
        let data = fixture();
        let c = class(vec![1]);
        let p = party(&data, &c, 1).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].level, 11);
        assert_eq!(p[0].dvs, TRAINER_DVS);
        assert!(party(&data, &c, 2).is_none());
        assert_eq!(prize(&c, 11), 165);
    }

    #[test]
    fn the_ai_avoids_status_moves_on_a_statused_target_and_ineffective_moves() {
        let data = fixture();
        let me = mon(&data, "PIKACHU", 20, &["THUNDER_WAVE", "TACKLE"]);
        let vol = Volatile::for_mon(&me);
        let mut target = mon(&data, "RATTATA", 20, &["TACKLE"]);
        target.set_status(status::PARALYSIS, 0);
        let types = ["NORMAL".to_string(), "NORMAL".to_string()];
        let mut rng = Rng::stream(1, StreamId(2));
        for _ in 0..50 {
            assert_eq!(
                choose_move(&data, &[1], &vol, &target, &types, &mut rng),
                Some(1)
            );
        }
        // Against a ground type the electric move is discouraged when another can hit.
        let me = mon(&data, "PIKACHU", 20, &["THUNDERSHOCK", "TACKLE"]);
        let vol = Volatile::for_mon(&me);
        let ground = ["GROUND".to_string(), "GROUND".to_string()];
        let healthy = mon(&data, "GEODUDE", 20, &["TACKLE"]);
        for _ in 0..50 {
            assert_eq!(
                choose_move(&data, &[3], &vol, &healthy, &ground, &mut rng),
                Some(1)
            );
        }
        // With no modifications (a youngster) either move may come.
        let picks: std::collections::BTreeSet<_> = (0..100)
            .filter_map(|_| choose_move(&data, &[], &vol, &healthy, &ground, &mut rng))
            .collect();
        assert_eq!(picks.len(), 2);
    }

    #[test]
    fn disabled_moves_are_never_picked() {
        let data = fixture();
        let me = mon(&data, "RATTATA", 20, &["TACKLE", "GROWL"]);
        let mut vol = Volatile::for_mon(&me);
        vol.disabled = Some((0, 3));
        let mut rng = Rng::stream(3, StreamId(2));
        for _ in 0..50 {
            assert_eq!(wild_move(&vol, &mut rng), Some(1));
        }
        let one = mon(&data, "RATTATA", 20, &["TACKLE"]);
        let mut vol = Volatile::for_mon(&one);
        vol.disabled = Some((0, 3));
        assert_eq!(wild_move(&vol, &mut rng), None);
    }

    #[test]
    fn class_routines_use_items_by_their_rules() {
        assert_eq!(
            ai_action("BrockAI", 255, 10, 40, true, 2),
            Some(AiAction::FullHeal)
        );
        assert_eq!(ai_action("BrockAI", 0, 10, 40, false, 2), None);
        assert_eq!(
            ai_action("CooltrainerFAI", 255, 3, 40, false, 2),
            Some(AiAction::Heal(200, "HYPER_POTION"))
        );
        assert_eq!(
            ai_action("CooltrainerFAI", 255, 7, 40, false, 2),
            Some(AiAction::Switch)
        );
        assert_eq!(ai_action("CooltrainerFAI", 255, 7, 40, false, 1), None);
        assert_eq!(ai_action("LanceAI", 200, 1, 40, false, 1), None);
        assert!(ai_action("MistyAI", 10, 40, 40, false, 1).is_some());
        assert_eq!(ai_action("GenericAI", 0, 1, 40, true, 3), None);
    }
}
