//! The meter's tests (GAME-36), moved here with the type (GAME-51, review N7) so the crate
//! tests alone.

use crate::{Stamina, StaminaParams};

fn stamina_params() -> StaminaParams {
    // Drains in 4 s, refills in 2 s after a 0.5 s rest, usable again at 50 %. Powers of two
    // keep the sums exact over 1/64 s ticks.
    StaminaParams {
        max: 1.0,
        drain: 0.25,
        regen: 0.5,
        regen_delay_s: 0.5,
        recover_fraction: 0.5,
    }
}

const STAMINA_DT: f32 = 1.0 / 64.0;

#[test]
fn stamina_drains_waits_then_refills() {
    let p = stamina_params();
    let mut s = Stamina::full(&p);
    assert_eq!(s.value(), 1.0);
    // One second of sprint drains a quarter.
    for _ in 0..64 {
        assert!(s.step(&p, true, STAMINA_DT));
    }
    assert_eq!(s.value(), 0.75);
    // Rest for the delay: nothing comes back yet (31 ticks is under 0.5 s).
    for _ in 0..31 {
        assert!(!s.step(&p, false, STAMINA_DT));
    }
    assert_eq!(s.value(), 0.75);
    // From the 32nd tick on it refills at 0.5 a second, and stops at max.
    s.step(&p, false, STAMINA_DT);
    assert_eq!(s.value(), 0.75 + 0.5 * STAMINA_DT);
    for _ in 0..200 {
        s.step(&p, false, STAMINA_DT);
    }
    assert_eq!(s.value(), 1.0);
    assert_eq!(s.fraction(&p), 1.0);
}

#[test]
fn stamina_exhaustion_holds_until_the_recovery_fraction() {
    let p = stamina_params();
    let mut s = Stamina::full(&p);
    let mut granted = 0;
    while s.step(&p, true, STAMINA_DT) {
        granted += 1;
        assert!(granted < 1000);
    }
    // Four seconds of use, then refused while the button is still held.
    assert_eq!(granted, 256);
    assert!(s.exhausted());
    assert!(!s.can_use());
    assert_eq!(s.value(), 0.0);
    // Still holding the button: refused, and the meter refills as if at rest, but use waits
    // for 50 %.
    let mut ticks = 1;
    while s.exhausted() {
        assert!(!s.step(&p, true, STAMINA_DT));
        ticks += 1;
        assert!(ticks < 1000);
    }
    // 0.5 s of delay, then 1 s of refill to reach 0.5: 32 + 64 ticks, give or take the tick
    // the delay ends on.
    assert!((95..=97).contains(&ticks), "{ticks}");
    assert!(s.value() >= 0.5);
    assert!(s.step(&p, true, STAMINA_DT));
}

#[test]
fn stamina_spend_and_bad_input() {
    let p = stamina_params();
    let mut s = Stamina::full(&p);
    assert!(s.spend(0.75));
    assert!(!s.spend(0.5), "not enough left");
    assert!(s.spend(0.25));
    assert!(s.exhausted());
    let before = s;
    assert!(!s.step(&p, false, 0.0));
    assert!(!s.step(&p, true, f32::NAN));
    assert_eq!(s, before);
    // Non-finite and negative parameters never run away.
    let bad = StaminaParams {
        max: f32::NAN,
        drain: -1.0,
        regen: f32::INFINITY,
        regen_delay_s: f32::NAN,
        recover_fraction: 7.0,
    };
    let mut s = Stamina::full(&bad);
    for i in 0..100 {
        s.step(&bad, i % 3 == 0, STAMINA_DT);
        assert!(s.value().is_finite());
        assert_eq!(s.fraction(&bad), 0.0);
    }
}

#[test]
fn stamina_round_trips_through_its_parts() {
    let p = stamina_params();
    let mut s = Stamina::full(&p);
    // A rested meter's `since_use_s` is `INFINITY`, and it comes back exactly.
    assert_eq!(s.parts(), (1.0, f32::INFINITY, false));
    let (v, since, ex) = s.parts();
    assert_eq!(Stamina::from_parts(v, since, ex), s);
    // Through a drain, an exhaustion, the delay and a recovery, every meter comes back exactly.
    for i in 0..600 {
        s.step(&p, i < 300, STAMINA_DT);
        let (v, since, ex) = s.parts();
        assert_eq!(Stamina::from_parts(v, since, ex), s, "tick {i}");
    }
    // Out-of-range parts are held as `step` holds them.
    let bad = Stamina::from_parts(f32::NAN, f32::NAN, true);
    assert_eq!(bad.parts(), (0.0, 0.0, true));
    let bad = Stamina::from_parts(-2.0, -1.0, false);
    assert_eq!(bad.parts(), (0.0, 0.0, false));
    assert_eq!(Stamina::from_parts(f32::INFINITY, 0.5, false).value(), 0.0);
}
