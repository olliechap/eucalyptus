//! Move effects, as data: each move's effect constant (`moves.ron`'s `effect`) read into an
//! [`Effect`], with the odds and the arithmetic the first generation uses. The battle's turn
//! logic ([`crate::fight`]) runs the handlers; the pure parts live here so they can be tested
//! on their own.

/// The stats a stage can change, in the original's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    Attack = 0,
    Defense = 1,
    Speed = 2,
    Special = 3,
    Accuracy = 4,
    Evasion = 5,
}

impl Stat {
    pub fn from_name(s: &str) -> Option<Stat> {
        Some(match s {
            "ATTACK" => Stat::Attack,
            "DEFENSE" => Stat::Defense,
            "SPEED" => Stat::Speed,
            "SPECIAL" => Stat::Special,
            "ACCURACY" => Stat::Accuracy,
            "EVASION" => Stat::Evasion,
            _ => return None,
        })
    }

    /// The name battle messages give it.
    pub fn shown(self) -> &'static str {
        ["ATTACK", "DEFENSE", "SPEED", "SPECIAL", "ACCURACY", "EVADE"][self as usize]
    }

    /// Its place in a creature's five stats (HP first), for the four that are stats.
    pub fn stat_index(self) -> Option<usize> {
        match self {
            Stat::Accuracy | Stat::Evasion => None,
            s => Some(s as usize + 1),
        }
    }
}

/// Out of 256: the first generation's `n percent` (`n * 255 / 100`).
pub const fn percent(n: u32) -> u32 {
    n * 255 / 100
}

/// What a move does besides (or instead of) damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Raises the user's stat this many stages.
    StatUp(Stat, i32),
    /// Lowers the target's stat this many stages (a move that does only that).
    StatDown(Stat, i32),
    /// A damaging move's chance (a third) to lower the target's stat a stage.
    StatDownSide(Stat),
    /// Chance out of 256 to poison, burn, freeze, paralyse or flinch after damage.
    PoisonSide(u32),
    BurnSide(u32),
    FreezeSide(u32),
    ParalyzeSide(u32),
    FlinchSide(u32),
    ConfusionSide,
    Sleep,
    Poison,
    Paralyze,
    Confusion,
    Drain,
    DreamEater,
    Explode,
    MirrorMove,
    PayDay,
    Swift,
    Conversion,
    Haze,
    Bide,
    Thrash,
    SwitchTeleport,
    MultiHit,
    AttackTwice,
    Twineedle,
    Ohko,
    Charge,
    Fly,
    SuperFang,
    SpecialDamage,
    Trapping,
    JumpKick,
    Mist,
    FocusEnergy,
    Recoil,
    Heal,
    Transform,
    LightScreen,
    Reflect,
    Substitute,
    HyperBeam,
    Rage,
    Mimic,
    Metronome,
    LeechSeed,
    Splash,
    Disable,
    /// A constant this build does not know (unused slots).
    Unknown,
}

impl Effect {
    /// The effect a `move_effect_constants` name stands for.
    pub fn from_id(id: &str) -> Effect {
        use Effect::*;
        match id {
            "NO_ADDITIONAL_EFFECT" => None,
            "POISON_SIDE_EFFECT1" => PoisonSide(percent(20) + 1),
            "POISON_SIDE_EFFECT2" => PoisonSide(percent(40) + 1),
            "BURN_SIDE_EFFECT1" => BurnSide(percent(10) + 1),
            "BURN_SIDE_EFFECT2" => BurnSide(percent(30) + 1),
            "FREEZE_SIDE_EFFECT1" => FreezeSide(percent(10) + 1),
            "FREEZE_SIDE_EFFECT2" => FreezeSide(percent(30) + 1),
            "PARALYZE_SIDE_EFFECT1" => ParalyzeSide(percent(10) + 1),
            "PARALYZE_SIDE_EFFECT2" => ParalyzeSide(percent(30) + 1),
            "FLINCH_SIDE_EFFECT1" => FlinchSide(percent(10) + 1),
            "FLINCH_SIDE_EFFECT2" => FlinchSide(percent(30) + 1),
            "CONFUSION_SIDE_EFFECT" => ConfusionSide,
            "SLEEP_EFFECT" => Sleep,
            "POISON_EFFECT" => Poison,
            "PARALYZE_EFFECT" => Paralyze,
            "CONFUSION_EFFECT" => Confusion,
            "DRAIN_HP_EFFECT" => Drain,
            "DREAM_EATER_EFFECT" => DreamEater,
            "EXPLODE_EFFECT" => Explode,
            "MIRROR_MOVE_EFFECT" => MirrorMove,
            "PAY_DAY_EFFECT" => PayDay,
            "SWIFT_EFFECT" => Swift,
            "CONVERSION_EFFECT" => Conversion,
            "HAZE_EFFECT" => Haze,
            "BIDE_EFFECT" => Bide,
            "THRASH_PETAL_DANCE_EFFECT" => Thrash,
            "SWITCH_AND_TELEPORT_EFFECT" => SwitchTeleport,
            "TWO_TO_FIVE_ATTACKS_EFFECT" => MultiHit,
            "ATTACK_TWICE_EFFECT" => AttackTwice,
            "TWINEEDLE_EFFECT" => Twineedle,
            "OHKO_EFFECT" => Ohko,
            "CHARGE_EFFECT" => Charge,
            "FLY_EFFECT" => Fly,
            "SUPER_FANG_EFFECT" => SuperFang,
            "SPECIAL_DAMAGE_EFFECT" => SpecialDamage,
            "TRAPPING_EFFECT" => Trapping,
            "JUMP_KICK_EFFECT" => JumpKick,
            "MIST_EFFECT" => Mist,
            "FOCUS_ENERGY_EFFECT" => FocusEnergy,
            "RECOIL_EFFECT" => Recoil,
            "HEAL_EFFECT" => Heal,
            "TRANSFORM_EFFECT" => Transform,
            "LIGHT_SCREEN_EFFECT" => LightScreen,
            "REFLECT_EFFECT" => Reflect,
            "SUBSTITUTE_EFFECT" => Substitute,
            "HYPER_BEAM_EFFECT" => HyperBeam,
            "RAGE_EFFECT" => Rage,
            "MIMIC_EFFECT" => Mimic,
            "METRONOME_EFFECT" => Metronome,
            "LEECH_SEED_EFFECT" => LeechSeed,
            "SPLASH_EFFECT" => Splash,
            "DISABLE_EFFECT" => Disable,
            other => stat_effect(other).unwrap_or(Unknown),
        }
    }

    /// Effects that skip damage and the usual accuracy check, and run on their own
    /// (`ResidualEffects1`).
    pub fn residual_first(self) -> bool {
        use Effect::*;
        matches!(
            self,
            Conversion
                | Haze
                | SwitchTeleport
                | Mist
                | FocusEnergy
                | Confusion
                | Heal
                | Transform
                | LightScreen
                | Reflect
                | Poison
                | Paralyze
                | Substitute
                | Mimic
                | LeechSeed
                | Splash
        )
    }

    /// Effects that run in place of the hit once damage is skipped: stat changes, sleep and
    /// Bide (`ResidualEffects2`).
    pub fn residual_second(self) -> bool {
        matches!(
            self,
            Effect::StatUp(..) | Effect::StatDown(..) | Effect::Bide | Effect::Sleep
        )
    }

    /// Damaging moves whose effect starts before the damage (`SpecialEffectsCont`).
    pub fn before_damage(self) -> bool {
        matches!(self, Effect::Thrash | Effect::Trapping)
    }

    /// Effects that still happen when the target faints (`AlwaysHappenSideEffects`).
    pub fn always_happens(self) -> bool {
        use Effect::*;
        matches!(
            self,
            Drain
                | Explode
                | DreamEater
                | PayDay
                | MultiHit
                | AttackTwice
                | Recoil
                | Twineedle
                | Rage
        )
    }

    /// Effects handled at the hit itself, so not run again after it (`SpecialEffects`).
    pub fn handled_at_hit(self) -> bool {
        use Effect::*;
        matches!(
            self,
            Drain
                | Explode
                | DreamEater
                | PayDay
                | Swift
                | MultiHit
                | Charge
                | SuperFang
                | SpecialDamage
                | Fly
                | AttackTwice
                | JumpKick
                | Recoil
                | Thrash
                | Trapping
        )
    }

    /// Moves whose damage is fixed rather than worked out (`SetDamageEffects`).
    pub fn set_damage(self) -> bool {
        matches!(self, Effect::SuperFang | Effect::SpecialDamage)
    }

    /// Effects a target's Mist turns away (the stat-lowering moves).
    pub fn blocked_by_mist(self) -> bool {
        matches!(self, Effect::StatDown(..))
    }

    /// Status-only effects the trainer AI avoids when the target already has a status.
    pub fn inflicts_status(self) -> bool {
        matches!(self, Effect::Sleep | Effect::Poison | Effect::Paralyze)
    }

    /// Effects the AI's second modification slightly prefers (stat changes and the like, by
    /// the effect table's ranges).
    pub fn ai_prefers(self) -> bool {
        use Effect::*;
        matches!(
            self,
            StatUp(_, 1)
                | StatDown(_, 1)
                | PayDay
                | Swift
                | Conversion
                | Haze
                | StatUp(_, 2)
                | StatDown(_, 2)
                | Heal
                | Transform
                | LightScreen
                | Reflect
        )
    }
}

/// `ATTACK_UP1_EFFECT`, `SPEED_DOWN_SIDE_EFFECT` and the like.
fn stat_effect(id: &str) -> Option<Effect> {
    let e = id.strip_suffix("_EFFECT")?;
    if let Some(stat) = e.strip_suffix("_DOWN_SIDE") {
        return Some(Effect::StatDownSide(Stat::from_name(stat)?));
    }
    let (stat, rest) = e.rsplit_once('_')?;
    let (dir, n) = rest.split_at(rest.len().checked_sub(1)?);
    let n: i32 = n.parse().ok()?;
    let stat = Stat::from_name(stat)?;
    match dir {
        "UP" => Some(Effect::StatUp(stat, n)),
        "DOWN" => Some(Effect::StatDown(stat, n)),
        _ => None,
    }
}

/// Moves with a high critical-hit ratio.
pub const HIGH_CRIT: [&str; 4] = ["KARATE_CHOP", "RAZOR_LEAF", "CRABHAMMER", "SLASH"];

/// The stage multiplier, as the original's ratio table in hundredths.
pub fn stage_mult(stage: i32) -> u32 {
    const TABLE: [u32; 13] = [25, 28, 33, 40, 50, 66, 100, 150, 200, 250, 300, 350, 400];
    TABLE[(stage.clamp(-6, 6) + 6) as usize]
}

/// A stat with its stage applied, kept between 1 and 999.
pub fn staged(stat: u32, stage: i32) -> u32 {
    (stat * stage_mult(stage) / 100).clamp(1, crate::mon::MAX_STAT)
}

/// The chance out of 256 of a critical hit, from the attacker's base speed. Focus Energy
/// quarters it (the original shifts the wrong way); high-ratio moves multiply it by eight.
pub fn crit_chance(base_speed: u32, focus: bool, high: bool) -> u32 {
    let mut b = base_speed / 2;
    if focus {
        b /= 2;
    } else {
        b = (b * 2).min(255);
    }
    if high {
        b = (b * 2).min(255);
        b = (b * 2).min(255);
    } else {
        b /= 2;
    }
    b
}

/// The damage formula before type matchups and the random factor: level, power, attack and
/// defense, scaled down when either stat passes a byte, capped at 997 then plus 2.
pub fn base_damage(level: u32, power: u32, attack: u32, defense: u32, explode: bool) -> u32 {
    let (mut a, mut d) = (attack, defense);
    if a > 255 || d > 255 {
        // Divided by four into a byte; larger values wrap, as the original's do.
        a = ((a / 4) & 0xff).max(1);
        d = (d / 4) & 0xff;
    }
    if explode {
        d /= 2;
    }
    let d = d.max(1);
    let v = (2 * level / 5 + 2) * power * a / d / 50;
    v.min(997) + 2
}

/// The random factor: damage of 2 or more times 217 to 255, over 255.
pub fn randomize(damage: u32, roll: u32) -> u32 {
    if damage < 2 {
        damage
    } else {
        damage * roll.clamp(217, 255) / 255
    }
}

/// The scaled accuracy, out of 256: a move's percent, times the user's accuracy stage and
/// the target's evasion stage reversed, each step at least 1, at most 255.
pub fn hit_chance(accuracy_percent: u32, accuracy_stage: i32, evasion_stage: i32) -> u32 {
    let mut a = percent(accuracy_percent.min(100));
    for stage in [accuracy_stage, -evasion_stage] {
        a = (a * stage_mult(stage) / 100).max(1);
    }
    a.min(255)
}

/// Hits for a two-to-five move from two rolls of 0 to 3: 2 and 3 three times in eight, 4
/// and 5 once in eight.
pub fn multi_hits(first: u32, second: u32) -> u32 {
    let r = if first & 3 < 2 { first & 3 } else { second & 3 };
    r + 2
}

/// Fixed damage for `SPECIAL_DAMAGE_EFFECT` moves other than Psywave.
pub fn fixed_damage(move_id: &str, level: u32) -> Option<u32> {
    match move_id {
        "SEISMIC_TOSS" | "NIGHT_SHADE" => Some(level),
        "SONICBOOM" => Some(20),
        "DRAGON_RAGE" => Some(40),
        _ => None,
    }
}

/// Whether Recover, Softboiled or Rest fail: the original compares only the low bytes of
/// HP and max HP (with the borrow from the high bytes), so it also fails 255 or 511 short.
pub fn heal_fails(hp: u32, max: u32) -> bool {
    let borrow = i32::from((hp >> 8) < (max >> 8));
    ((hp & 0xff) as i32 - (max & 0xff) as i32 - borrow).rem_euclid(256) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_constants_read_into_effects() {
        assert_eq!(
            Effect::from_id("ATTACK_UP1_EFFECT"),
            Effect::StatUp(Stat::Attack, 1)
        );
        assert_eq!(
            Effect::from_id("EVASION_DOWN2_EFFECT"),
            Effect::StatDown(Stat::Evasion, 2)
        );
        assert_eq!(
            Effect::from_id("SPEED_DOWN_SIDE_EFFECT"),
            Effect::StatDownSide(Stat::Speed)
        );
        assert_eq!(Effect::from_id("BURN_SIDE_EFFECT2"), Effect::BurnSide(77));
        assert_eq!(
            Effect::from_id("POISON_SIDE_EFFECT1"),
            Effect::PoisonSide(52)
        );
        assert_eq!(Effect::from_id("EFFECT_1E"), Effect::Unknown);
        assert!(Effect::Heal.residual_first() && Effect::Sleep.residual_second());
        assert!(Effect::Recoil.always_happens() && !Effect::HyperBeam.handled_at_hit());
    }

    #[test]
    fn stages_follow_the_original_table() {
        assert_eq!(stage_mult(0), 100);
        assert_eq!(stage_mult(-1), 66);
        assert_eq!(stage_mult(2), 200);
        assert_eq!(stage_mult(9), 400);
        assert_eq!(staged(600, 6), 999);
        assert_eq!(staged(2, -6), 1);
    }

    #[test]
    fn critical_hits_follow_base_speed_with_the_focus_energy_bug() {
        // Base speed 100: 50 out of 256 normally, 255 (capped) for Slash.
        assert_eq!(crit_chance(100, false, false), 50);
        assert_eq!(crit_chance(100, false, true), 255);
        // Focus Energy makes it a quarter of the usual chance.
        assert_eq!(crit_chance(100, true, false), 12);
        assert_eq!(crit_chance(40, false, true), 160);
    }

    #[test]
    fn damage_scales_large_stats_and_caps() {
        // Level 10, power 40, attack 20, defense 15: (6 * 40 * 20 / 15) / 50 + 2 = 8.
        assert_eq!(base_damage(10, 40, 20, 15, false), 8);
        // Explosion halves defense.
        assert_eq!(base_damage(10, 40, 20, 16, true), 14);
        // Big stats are divided by four together.
        assert_eq!(
            base_damage(50, 100, 400, 300, false),
            base_damage(50, 100, 100, 75, false)
        );
        // At most 997 + 2 before matchups.
        assert_eq!(base_damage(100, 250, 255, 1, false), 999);
        assert_eq!(randomize(100, 217), 85);
        assert_eq!(randomize(1, 217), 1);
    }

    #[test]
    fn accuracy_uses_both_stages_and_never_reaches_certainty() {
        assert_eq!(hit_chance(100, 0, 0), 255);
        assert_eq!(hit_chance(100, 0, 1), 168);
        assert_eq!(hit_chance(70, -1, 0), 117);
        assert_eq!(hit_chance(100, 6, 0), 255);
    }

    #[test]
    fn multi_hits_and_fixed_damage() {
        assert_eq!(multi_hits(0, 3), 2);
        assert_eq!(multi_hits(1, 3), 3);
        assert_eq!(multi_hits(2, 3), 5);
        assert_eq!(multi_hits(3, 2), 4);
        assert_eq!(fixed_damage("SONICBOOM", 50), Some(20));
        assert_eq!(fixed_damage("SEISMIC_TOSS", 37), Some(37));
        assert_eq!(fixed_damage("PSYWAVE", 37), None);
    }

    #[test]
    fn recovery_fails_at_full_hp_and_255_short() {
        assert!(heal_fails(100, 100));
        assert!(!heal_fails(99, 100));
        assert!(heal_fails(45, 300));
        assert!(heal_fails(44, 299));
        assert!(!heal_fails(46, 300));
    }
}
