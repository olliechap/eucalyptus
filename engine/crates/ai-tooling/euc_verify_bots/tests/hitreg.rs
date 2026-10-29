//! Hit-registration scenarios (VER-04): 23 scripted shots and swings, each with its outcome
//! worked out by hand from the scene in `euc_verify_bots::hitreg` (eye at (0, 1.6, 0), or
//! (0, 0.9, 0) crouched; body box
//! ±0.3 × 0..1.8 × ±0.3 m about the target's feet; head box ±0.15 m at 1.8..2.1 m; the head
//! doubles damage). The geometry is chosen so every outcome has at least 2 cm to spare.
//!
//! Timing, from the scene's rules: a hitscan shot fired on tick `t` meets the target where it
//! is on tick `t`; a projectile fired on tick `f` at `s` metres a tick covers `[k-f, k-f+1]·s`
//! of its path on tick `k` and meets the target where it is on tick `k`; a swing's window is
//! open on ticks `f+12 ..= f+23` (0.2 to 0.4 s) and hits a target once.

use euc_gameplay::HitZone;
use euc_verify_bots::hitreg::{run_case, CaseWeapon, HitCase, RegisteredHit, TargetPath};

const RIFLE: CaseWeapon = CaseWeapon::Hitscan { range_m: 100.0 };
const BOLT: CaseWeapon = CaseWeapon::Projectile {
    speed_mps: 60.0,
    gravity_scale: 0.0,
    drag: 0.0,
    radius_m: 0.05,
};
const BLADE: CaseWeapon = CaseWeapon::Melee {
    reach_m: 2.0,
    radius_m: 0.3,
    window_s: (0.2, 0.4),
};

/// What a case must register: nothing, or one hit on a tick in a zone for an amount.
#[derive(Clone, Copy, Debug)]
enum Expect {
    Miss,
    Hit(u32, HitZone, f32),
}
use Expect::{Hit, Miss};
use HitZone::{Body, Head};

fn case(
    id: &str,
    weapon: CaseWeapon,
    aim_at: [f64; 3],
    fire_tick: u32,
    start: [f64; 3],
    velocity: [f32; 3],
) -> HitCase {
    HitCase {
        id: id.into(),
        weapon,
        base_damage: 25.0,
        falloff: Vec::new(),
        aim_at,
        fire_tick,
        target: TargetPath { start, velocity },
        ticks: 90,
        crouched: false,
    }
}

fn cases() -> Vec<(HitCase, Expect)> {
    let still = [0.0, 0.0, 0.0];
    let mut out = vec![
        // Hitscan.
        // Chest of a still target 10 m out: the ray meets the body's front face at x = 9.7,
        // y = 1.6 - 0.4 × 0.97 = 1.212.
        (
            case(
                "still_chest",
                RIFLE,
                [10.0, 1.2, 0.0],
                10,
                [10.0, 0.0, 0.0],
                still,
            ),
            Hit(10, Body, 25.0),
        ),
        // Head: at the body's face (x = 9.7) the ray is at 1.6 + 0.35 × 0.97 = 1.9395, over the
        // body's top (1.8); at the head's face (x = 9.85) it is at 1.945, inside 1.8..2.1. 25 × 2.
        (
            case(
                "still_head",
                RIFLE,
                [10.0, 1.95, 0.0],
                10,
                [10.0, 0.0, 0.0],
                still,
            ),
            Hit(10, Head, 50.0),
        ),
        // A target crossing at 6 m/s from z = -3 is at z = -3 + 6 × 30/60 = 0 on tick 30.
        (
            case(
                "crossing_on_time",
                RIFLE,
                [15.0, 1.2, 0.0],
                30,
                [15.0, 0.0, -3.0],
                [0.0, 0.0, 6.0],
            ),
            Hit(30, Body, 25.0),
        ),
        // Six ticks early it is at z = -3 + 6 × 24/60 = -0.6, its body over -0.9..-0.3: a shot at
        // z = 0 passes 0.3 m in front of it.
        (
            case(
                "crossing_early",
                RIFLE,
                [15.0, 1.2, 0.0],
                24,
                [15.0, 0.0, -3.0],
                [0.0, 0.0, 6.0],
            ),
            Miss,
        ),
        // Led to where it is: the ray is at z = -0.6 × 14.7/15 = -0.588 at its face.
        (
            case(
                "crossing_led",
                RIFLE,
                [15.0, 1.2, -0.6],
                24,
                [15.0, 0.0, -3.0],
                [0.0, 0.0, 6.0],
            ),
            Hit(24, Body, 25.0),
        ),
        // A target strafing at 12 m/s is at z = 3 - 12 × 15/60 = 0 on tick 15; a shot aimed at
        // z = 0.4 is at z = 0.394..0.406 across its depth (x 19.7..20.3), past its edge at 0.3.
        (
            case(
                "strafe_behind",
                RIFLE,
                [20.0, 1.2, 0.4],
                15,
                [20.0, 0.0, 3.0],
                [0.0, 0.0, -12.0],
            ),
            Miss,
        ),
        // A target 20 m out moving 3 m/s up from 1 m below the floor has its feet at
        // -1 + 3 × 20/60 = 0 on tick 20; the ray meets the head's face at y = 1.6 + 0.35 ×
        // 19.85/20 = 1.947.
        (
            case(
                "rising_head",
                RIFLE,
                [20.0, 1.95, 0.0],
                20,
                [20.0, -1.0, 0.0],
                [0.0, 3.0, 0.0],
            ),
            Hit(20, Head, 50.0),
        ),
        // Ten ticks earlier its feet are at -0.5: head 1.3..1.6 and body below it, while the ray
        // is above 1.93 from x = 19.7 on.
        (
            case(
                "rising_early",
                RIFLE,
                [20.0, 1.95, 0.0],
                10,
                [20.0, -1.0, 0.0],
                [0.0, 3.0, 0.0],
            ),
            Miss,
        ),
        // Moving diagonally from (12, 0, -2) at (-3, 0, 6) m/s: (11, 0, 0) on tick 20.
        (
            case(
                "diagonal",
                RIFLE,
                [11.0, 1.2, 0.0],
                20,
                [12.0, 0.0, -2.0],
                [-3.0, 0.0, 6.0],
            ),
            Hit(20, Body, 25.0),
        ),
        // A target behind the shooter is never hit.
        (
            case(
                "behind",
                RIFLE,
                [10.0, 1.2, 0.0],
                10,
                [-10.0, 0.0, 0.0],
                still,
            ),
            Miss,
        ),
        // Out of a 15 m range: the body's face is 19.7 m away.
        (
            {
                let mut c = case(
                    "out_of_range",
                    RIFLE,
                    [20.0, 1.2, 0.0],
                    10,
                    [20.0, 0.0, 0.0],
                    still,
                );
                c.weapon = CaseWeapon::Hitscan { range_m: 15.0 };
                c
            },
            Miss,
        ),
        // Projectiles, 1 m a tick with no gravity.
        // Still at 10 m: the path is 9.708 m to the face, 9.658 m less the 0.05 m radius, which
        // the shot fired on tick 5 reaches on tick 14 (it covers 9..10 m).
        (
            case(
                "bolt_still",
                BOLT,
                [10.0, 1.2, 0.0],
                5,
                [10.0, 0.0, 0.0],
                still,
            ),
            Hit(14, Body, 25.0),
        ),
        // Head: the sphere's bottom is at 1.6 + 0.35 × 9.65/10 - 0.05 = 1.888 over the body's top
        // edge, and it meets the head's face (x 9.85, centre 9.80, path 9.806 m) on tick 14.
        (
            case(
                "bolt_head",
                BOLT,
                [10.0, 1.95, 0.0],
                5,
                [10.0, 0.0, 0.0],
                still,
            ),
            Hit(14, Head, 50.0),
        ),
        // A target crossing at 6 m/s from z = -6, 30 m out: a flat shot fired on tick 31 reaches
        // the face (29.65 m with the radius) on tick 60 (it covers 29..30 m), when the target is
        // at z = -6 + 6 = 0.
        (
            case(
                "bolt_led",
                BOLT,
                [30.0, 1.6, 0.0],
                31,
                [30.0, 0.0, -6.0],
                [0.0, 0.0, 6.0],
            ),
            Hit(60, Body, 25.0),
        ),
        // Fired on tick 0 it reaches x = 29.65 on tick 29, when the target is at
        // z = -6 + 6 × 29/60 = -3.1, its body over -3.4..-2.8: a miss.
        (
            case(
                "bolt_unled",
                BOLT,
                [30.0, 1.6, 0.0],
                0,
                [30.0, 0.0, -6.0],
                [0.0, 0.0, 6.0],
            ),
            Miss,
        ),
        // Under gravity at 30 m/s, aimed at the head 15 m out: x advances 30 × cos(atan(0.35/15))
        // / 60 = 0.49986 m a tick and the face less the radius is at 14.65, reached on tick 29
        // (29.31 ticks); by then the shot has dropped about 1.2 m, to about 0.76 m: the body.
        (
            {
                let mut c = case(
                    "bolt_drop",
                    BOLT,
                    [15.0, 1.95, 0.0],
                    0,
                    [15.0, 0.0, 0.0],
                    still,
                );
                c.weapon = CaseWeapon::Projectile {
                    speed_mps: 30.0,
                    gravity_scale: 1.0,
                    drag: 0.0,
                    radius_m: 0.05,
                };
                c
            },
            Hit(29, Body, 25.0),
        ),
        // Melee: 2 m reach, 0.3 m radius, open on ticks 12..=23 after the press.
        // A still target 1.5 m out (face at 1.2) is hit as the window opens, once.
        (
            case(
                "blade_still",
                BLADE,
                [1.5, 1.2, 0.0],
                5,
                [1.5, 0.0, 0.0],
                still,
            ),
            Hit(17, Body, 25.0),
        ),
        // At 3 m (face 2.7) it is out of reach: the sweep reaches 2 + 0.3 = 2.3 m at most.
        (
            case(
                "blade_far",
                BLADE,
                [3.0, 1.6, 0.0],
                5,
                [3.0, 0.0, 0.0],
                still,
            ),
            Miss,
        ),
        // Walking in at 7.5 m/s from 5 m: its face is at 4.7 - 0.125k, inside 2.3 from tick 20
        // (2.2; 2.325 on tick 19), inside the window.
        (
            case(
                "blade_walk_in",
                BLADE,
                [2.0, 1.6, 0.0],
                0,
                [5.0, 0.0, 0.0],
                [-7.5, 0.0, 0.0],
            ),
            Hit(20, Body, 25.0),
        ),
        // From 8 m it arrives on tick 44, after the window shuts on tick 23.
        (
            case(
                "blade_too_late",
                BLADE,
                [2.0, 1.6, 0.0],
                0,
                [8.0, 0.0, 0.0],
                [-7.5, 0.0, 0.0],
            ),
            Miss,
        ),
    ];
    // Falloff of 1 out to 10 m and 0.5 from 30 m.
    let falloff = vec![(10.0, 1.0), (30.0, 0.5)];
    // A flat shot at a still target 20 m out meets its face at 19.7 m: 1 - 0.5 × 9.7/20 =
    // 0.7575 of 25.
    let mut mid = case(
        "falloff_mid",
        RIFLE,
        [20.0, 1.6, 0.0],
        10,
        [20.0, 0.0, 0.0],
        still,
    );
    mid.falloff = falloff.clone();
    out.push((mid, Hit(10, Body, 18.9375)));
    // A target closing at 6 m/s from 40 m is at 34 m on tick 60; its face is 33.7 m away, past
    // 30 m: half of 25.
    let mut far = case(
        "falloff_far",
        RIFLE,
        [34.0, 1.2, 0.0],
        60,
        [40.0, 0.0, 0.0],
        [-6.0, 0.0, 0.0],
    );
    far.falloff = falloff;
    out.push((far, Hit(60, Body, 12.5)));
    // Crouched (GAME-26), the eye is at 0.9: aimed at (9.85, 1.95, 0), the slope is
    // 1.05 / 9.85 = 0.1066, so the ray is at 1.934 at the body's face (x = 9.7, over its 1.8 top)
    // and at 1.95 at the head's face. From a standing eye the same look would pass 2.63 at the
    // body's face and miss everything.
    let mut low = case(
        "crouched_head",
        RIFLE,
        [9.85, 1.95, 0.0],
        10,
        [10.0, 0.0, 0.0],
        still,
    );
    low.crouched = true;
    out.push((low, Hit(10, Head, 50.0)));
    out
}

fn check(case: &HitCase, expect: Expect, hits: &[RegisteredHit]) {
    match expect {
        Miss => assert!(
            hits.is_empty(),
            "{}: expected a miss, got {hits:?}",
            case.id
        ),
        Hit(tick, zone, amount) => {
            assert_eq!(hits.len(), 1, "{}: expected one hit, got {hits:?}", case.id);
            let h = hits[0];
            assert_eq!((h.tick, h.zone), (tick, zone), "{}: {h:?}", case.id);
            assert!(
                (h.amount - amount).abs() < 1e-3,
                "{}: damage {} not {amount}",
                case.id,
                h.amount
            );
        }
    }
}

#[test]
fn hit_registration_scenarios() {
    // The scene's stated head multiplier is the damage pipeline's.
    assert_eq!(
        euc_gameplay::DamageTaker::default().zone_multiplier(Head),
        euc_verify_bots::hitreg::HEAD_MULTIPLIER
    );
    let cases = cases();
    assert!(cases.len() >= 20);
    let mut first = Vec::new();
    for (case, expect) in &cases {
        let run = run_case(case).expect("case world");
        // The pawn's one eye (GAME-26) is where the scene says, standing or crouched.
        let eye_y = if case.crouched { 0.9 } else { 1.6 };
        assert!(
            run.eye[0].abs() < 1e-5 && (run.eye[1] - eye_y).abs() < 1e-5 && run.eye[2].abs() < 1e-5,
            "{}: eye {:?}",
            case.id,
            run.eye
        );
        check(case, *expect, &run.hits);
        let taken: f32 = run.hits.iter().map(|h| h.amount).sum();
        assert_eq!(
            run.health,
            euc_verify_bots::hitreg::TARGET_HEALTH - taken,
            "{}",
            case.id
        );
        first.push(run);
    }
    // Run twice: the same hits on the same ticks, to the bit.
    for ((case, _), before) in cases.iter().zip(&first) {
        let again = run_case(case).unwrap();
        let bits = |r: &euc_verify_bots::hitreg::CaseRun| {
            r.hits
                .iter()
                .map(|h| (h.tick, h.zone, h.amount.to_bits()))
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(&again), bits(before), "{} diverged", case.id);
        assert_eq!(again.health.to_bits(), before.health.to_bits());
    }
}

#[test]
fn cases_round_trip_through_ron() {
    for (case, _) in cases() {
        let text = ron::to_string(&case).unwrap();
        let back: HitCase = ron::from_str(&text).unwrap();
        assert_eq!(back, case);
    }
}
