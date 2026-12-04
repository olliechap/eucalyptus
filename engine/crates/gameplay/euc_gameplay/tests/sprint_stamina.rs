//! Sprint stamina for 3D pawns on the shared `Stamina` meter (GAME-51).

use euc_gameplay::harness::{wp, Script, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;

/// Lane A from well back, so a sprint and a walk never reach the vault box.
fn harness() -> TraversalHarness {
    let (mut h, _) = TraversalHarness::on_course(0, MovementParams::default(), |c| {
        wp(-18.0, 0.0, c.vault.0.z)
    })
    .unwrap();
    for _ in 0..5 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    h
}

/// A one-second sprint that refills at 2 a second after a quarter second, usable at half.
fn params() -> StaminaParams {
    StaminaParams {
        max: 1.0,
        drain: 1.0,
        regen: 2.0,
        regen_delay_s: 0.25,
        recover_fraction: 0.5,
    }
}

fn sprint() -> MoveIntent {
    MoveIntent::forward_at(FACE_PLUS_X).with_sprint()
}

fn meter(h: &TraversalHarness) -> SprintStamina {
    *h.world
        .get::<SprintStamina>(h.pawn)
        .expect("sprint stamina")
}

#[test]
fn sprint_drains_the_shared_meter_then_walks_until_it_recovers() {
    let mut h = harness();
    let _ = h.world.insert(h.pawn, SprintStamina::full(params()));
    let dt = 1.0 / 60.0;
    // The same meter, stepped by hand: the pawn's must match it tick for tick, as the top-down
    // walker's does (it is the same type, re-exported by `euc_gameplay_topdown`).
    let mut shadow = Stamina::full(&params());
    // Runs of one mode, in order.
    let mut runs: Vec<(MovementMode, u32)> = Vec::new();
    for _ in 0..120 {
        let sample = h.step(sprint());
        // The pawn stays on flat ground, moving, so every tick it would sprint.
        let granted = shadow.step(&params(), true, dt);
        assert_eq!(meter(&h).meter, shadow, "the 3D meter is the shared meter");
        let want = if granted {
            MovementMode::Sprinting
        } else {
            MovementMode::Walking
        };
        assert_eq!(
            sample.mode, want,
            "the pawn sprints exactly when the meter grants it"
        );
        match runs.last_mut() {
            Some((mode, n)) if *mode == sample.mode => *n += 1,
            _ => runs.push((sample.mode, 1)),
        }
    }
    // One second of sprint at 60 Hz; then, sprint still held, the exhausted meter refills as at
    // rest (0.25 s delay, then 0.5 at 2 a second: 30 ticks) and the pawn walks; then it sprints
    // again. Each give or take the tick a threshold falls on.
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!(runs[0].0, MovementMode::Sprinting);
    assert!((59..=61).contains(&runs[0].1), "{runs:?}");
    assert_eq!(runs[1].0, MovementMode::Walking);
    assert!((29..=31).contains(&runs[1].1), "{runs:?}");
    assert_eq!(runs[2].0, MovementMode::Sprinting);
    // Released, the meter refills to full and the pawn walks.
    for _ in 0..60 {
        let sample = h.step(MoveIntent::forward_at(FACE_PLUS_X));
        shadow.step(&params(), false, dt);
        assert_eq!(meter(&h).meter, shadow);
        assert_eq!(sample.mode, MovementMode::Walking);
    }
    assert_eq!(meter(&h).meter.fraction(&params()), 1.0);
}

#[test]
fn a_meter_that_never_empties_leaves_movement_unchanged() {
    // With stamina off (no component) or never limiting, a scripted run is bit-identical.
    let script = Script::new()
        .hold(30, MoveIntent::forward_at(FACE_PLUS_X))
        .hold(90, sprint())
        .hold(20, MoveIntent::idle_at(FACE_PLUS_X).with_jump())
        .hold(30, sprint());
    let plain = harness().run(&script);
    let mut h = harness();
    let unlimited = StaminaParams {
        max: 1.0e6,
        ..params()
    };
    let _ = h.world.insert(h.pawn, SprintStamina::full(unlimited));
    let gated = h.run(&script);
    assert_eq!(plain.hash(), gated.hash());
    assert_eq!(plain, gated);
    assert!(plain.first_in(MovementMode::Sprinting).is_some());
}

#[test]
fn set_sprint_meter_refills_a_pawn_before_its_next_step() {
    // GAME-55: a pickup's refill, offline. The request is read once, before the step gates.
    let mut h = harness();
    let _ = h.world.insert(h.pawn, SprintStamina::full(params()));
    for _ in 0..70 {
        h.step(sprint());
    }
    assert!(meter(&h).meter.exhausted(), "the sprint emptied the meter");
    let full = Stamina::full(&params());
    h.world.insert(h.pawn, SetSprintMeter(full)).unwrap();
    let sample = h.step(sprint());
    assert_eq!(
        sample.mode,
        MovementMode::Sprinting,
        "the refill granted it"
    );
    let mut shadow = full;
    shadow.step(&params(), true, 1.0 / 60.0);
    assert_eq!(
        meter(&h).meter,
        shadow,
        "the step drained the refilled meter"
    );
    assert!(
        h.world.get::<SetSprintMeter>(h.pawn).is_none(),
        "the request was read once"
    );
    // A pawn without sprint stamina drops the request.
    let _ = h.world.remove::<SprintStamina>(h.pawn);
    h.world.insert(h.pawn, SetSprintMeter(full)).unwrap();
    h.step(sprint());
    assert!(h.world.get::<SetSprintMeter>(h.pawn).is_none());
    assert!(h.world.get::<SprintStamina>(h.pawn).is_none());
}
