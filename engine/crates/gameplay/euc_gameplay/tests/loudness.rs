//! Gameplay loudness (GAME-42): footsteps by gait, landings and the explosion entry point, each
//! with the radius its data gives.

use euc_audio_types::{GameplayLoudness, LoudnessKind};
use euc_gameplay::harness::{wp, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;

fn on_with(params: MovementParams) -> TraversalHarness {
    // The open floor west of the course's lanes.
    let (mut h, _) = TraversalHarness::on_course(0, params, |_| wp(-15.0, 0.0, 0.0)).unwrap();
    for _ in 0..5 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    // Drop anything the settling made.
    noises(&mut h, 2, idle());
    h
}

fn fwd() -> MoveIntent {
    MoveIntent::forward_at(FACE_PLUS_X)
}

fn idle() -> MoveIntent {
    MoveIntent::idle_at(FACE_PLUS_X)
}

/// The noises `ticks` steps of `intent` make.
fn noises(h: &mut TraversalHarness, ticks: u32, intent: MoveIntent) -> Vec<GameplayLoudness> {
    let mut out = Vec::new();
    for _ in 0..ticks {
        h.step(intent);
        out.extend(h.world.read_events::<GameplayLoudness>());
    }
    out
}

fn steps(h: &mut TraversalHarness, ticks: u32, intent: MoveIntent) -> Vec<GameplayLoudness> {
    let all = noises(h, ticks, intent);
    assert!(
        all.iter().all(|n| n.kind == LoudnessKind::Footstep),
        "{all:?}"
    );
    all
}

#[test]
fn a_walk_makes_a_footstep_each_stride_with_the_walk_radius() {
    let p = MovementParams::default();
    let mut h = on_with(p.clone());
    let from = h.position();
    let all = steps(&mut h, 120, fwd());
    let walked = h.position().distance(from) as f32;
    let expected = (walked / p.stride_m).floor() as usize;
    assert!(
        all.len().abs_diff(expected) <= 1,
        "{} steps over {walked} m",
        all.len()
    );
    assert!(all.len() >= 3);
    for n in &all {
        assert_eq!(n.radius_m, p.footstep_walk_m);
        assert_eq!(n.source, Some(h.pawn));
        assert!(n.pos.distance(from) <= f64::from(walked) + 0.01);
    }
    // One stride apart, give or take a tick of travel.
    for w in all.windows(2) {
        let gap = w[1].pos.distance(w[0].pos) as f32;
        assert!((gap - p.stride_m).abs() < 0.1, "{gap}");
        assert!(w[1].tick > w[0].tick);
    }
}

#[test]
fn a_sprint_is_louder_and_a_crouch_quieter_than_a_walk() {
    let p = MovementParams::default();
    let mut h = on_with(p.clone());
    let sprint = steps(&mut h, 60, fwd().with_sprint());
    noises(&mut h, 20, idle());
    let crouch = steps(&mut h, 120, fwd().with_crouch());
    assert!(!sprint.is_empty() && !crouch.is_empty());
    // The first sprint steps may be at a walk while it speeds up; the rest are sprints.
    assert_eq!(sprint.last().unwrap().radius_m, p.footstep_sprint_m);
    assert!(crouch.iter().all(|n| n.radius_m == p.footstep_crouch_m));
    assert!(p.footstep_crouch_m < p.footstep_walk_m);
    assert!(p.footstep_walk_m < p.footstep_sprint_m);
}

#[test]
fn every_radius_comes_from_the_params() {
    let p = MovementParams {
        footstep_walk_m: 7.5,
        stride_m: 0.5,
        landing_m: 33.0,
        ..MovementParams::default()
    };
    let mut h = on_with(p);
    let walk = steps(&mut h, 30, fwd());
    assert!(walk.len() >= 3);
    assert!(walk.iter().all(|n| n.radius_m == 7.5));
    noises(&mut h, 30, idle());
    let land = noises(&mut h, 90, idle().with_jump());
    let impacts: Vec<_> = land
        .iter()
        .filter(|n| n.kind == LoudnessKind::Impact)
        .collect();
    assert!(!impacts.is_empty(), "{land:?}");
    assert!(impacts.iter().all(|n| n.radius_m == 33.0));
}

#[test]
fn a_landing_makes_one_impact_and_a_hop_none() {
    let p = MovementParams::default();
    let mut h = on_with(p.clone());
    let jump = [
        noises(&mut h, 1, idle().with_jump()),
        noises(&mut h, 90, idle()),
    ]
    .concat();
    assert_eq!(jump.len(), 1, "{jump:?}");
    assert_eq!(jump[0].kind, LoudnessKind::Impact);
    assert_eq!(jump[0].radius_m, p.landing_m);
    assert_eq!(jump[0].source, Some(h.pawn));
    // A 1.1 m jump lands at about 4.6 m/s; above that floor, it is silent.
    let mut h = on_with(MovementParams {
        landing_min_speed: 5.0,
        ..p
    });
    let hop = [
        noises(&mut h, 1, idle().with_jump()),
        noises(&mut h, 90, idle()),
    ]
    .concat();
    assert!(hop.is_empty(), "{hop:?}");
}

#[test]
fn standing_still_is_silent() {
    let mut h = on_with(MovementParams::default());
    assert!(noises(&mut h, 120, idle()).is_empty());
}

#[test]
fn an_explosion_goes_through_the_one_entry_point() {
    let mut h = on_with(MovementParams::default());
    let at = wp(-10.0, 0.5, 2.0);
    emit_loudness(
        &mut h.world,
        LoudnessKind::Explosion,
        at,
        60.0,
        Some(h.pawn),
    );
    // Nothing: no radius, or one that is not a number.
    emit_loudness(&mut h.world, LoudnessKind::Explosion, at, 0.0, None);
    emit_loudness(&mut h.world, LoudnessKind::Explosion, at, f32::NAN, None);
    let tick = h
        .world
        .resource::<euc_physics::PhysicsWorld>()
        .unwrap()
        .tick();
    let all = noises(&mut h, 2, idle());
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].kind, LoudnessKind::Explosion);
    assert_eq!(all[0].radius_m, 60.0);
    assert_eq!(all[0].pos, at);
    assert_eq!(all[0].tick, tick);
}

#[test]
fn a_respawn_makes_no_footsteps() {
    let mut h = on_with(MovementParams::default());
    // Most of a stride walked, then a respawn back at the start.
    let walked = steps(&mut h, 20, fwd());
    h.world.insert(h.pawn, RespawnRequest).unwrap();
    let after = noises(&mut h, 3, idle());
    assert!(after.is_empty(), "{walked:?} then {after:?}");
    assert_eq!(h.world.get::<FootstepState>(h.pawn).unwrap().travelled, 0.0);
}

#[test]
fn a_warp_makes_no_footstep_and_a_stride_shorter_than_a_tick_makes_one_a_tick() {
    let mut h = on_with(MovementParams::default());
    noises(&mut h, 10, fwd());
    let mut t = *h.world.get::<euc_physics::WorldTransform>(h.pawn).unwrap();
    t.position = wp(-15.0, 0.0, 15.0);
    h.world.insert(h.pawn, t).unwrap();
    let warped = noises(&mut h, 1, fwd());
    assert!(warped.is_empty(), "{warped:?}");

    let mut h = on_with(MovementParams {
        stride_m: 0.01,
        ..MovementParams::default()
    });
    let all = steps(&mut h, 30, fwd());
    let mut ticks: Vec<u64> = all.iter().map(|n| n.tick).collect();
    ticks.dedup();
    assert_eq!(ticks.len(), all.len(), "two steps in one tick");
}

#[test]
fn the_same_walk_makes_the_same_noises() {
    let run = || {
        let mut h = on_with(MovementParams::default());
        let mut all = steps(&mut h, 60, fwd().with_sprint());
        all.extend(noises(&mut h, 1, idle().with_jump()));
        all.extend(noises(&mut h, 90, fwd().with_crouch()));
        all.into_iter()
            .map(|n| {
                (
                    n.tick,
                    n.radius_m.to_bits(),
                    n.pos.0.x.to_bits(),
                    n.pos.0.z.to_bits(),
                )
            })
            .collect::<Vec<_>>()
    };
    let a = run();
    assert!(!a.is_empty());
    assert_eq!(a, run());
}

#[test]
fn movement_noise_is_the_gait_radius_while_moving_and_none_still() {
    let p = MovementParams::default();
    let mut h = on_with(p.clone());
    assert_eq!(movement_noise_radius(h.movement().unwrap(), &p), 0.0);
    noises(&mut h, 30, fwd());
    assert_eq!(
        movement_noise_radius(h.movement().unwrap(), &p),
        p.footstep_walk_m
    );
    noises(&mut h, 30, fwd().with_crouch());
    assert_eq!(
        movement_noise_radius(h.movement().unwrap(), &p),
        p.footstep_crouch_m
    );
    noises(&mut h, 30, idle());
    assert_eq!(movement_noise_radius(h.movement().unwrap(), &p), 0.0);
    noises(&mut h, 3, idle().with_jump());
    assert_eq!(movement_noise_radius(h.movement().unwrap(), &p), 0.0);
}
