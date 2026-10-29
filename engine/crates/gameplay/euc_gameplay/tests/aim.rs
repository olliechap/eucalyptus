//! Converging over-the-shoulder aim (GAME-12; delegated review of 2026-10-23): the shot lands on
//! what the reticle covers at any range, the shoulder probe keeps the aim line out of walls, a
//! corner between the pawn and the target takes the hit, and the solve is the same on every
//! machine.

use euc_gameplay::camera::{CameraPose, CameraRig, CameraView};
use euc_gameplay::harness::{wp, GreyboxBuilder, TraversalHarness};
use euc_gameplay::*;
use euc_math::{Vec3, WorldPos};
use euc_physics::{PhysicsWorld, QueryFilter, Ray};

const EYE: f32 = 1.6;

/// A floor, the pawn at the origin looking down -Z, and `blocks` (min, max).
fn scene(blocks: &[([f64; 3], [f64; 3])], rig: Option<AimRig>) -> TraversalHarness {
    let mut grey = GreyboxBuilder::new().block(wp(-60.0, -1.0, -80.0), wp(60.0, 0.0, 20.0), 0);
    for (a, b) in blocks {
        grey = grey.block(wp(a[0], a[1], a[2]), wp(b[0], b[1], b[2]), 0);
    }
    let mut h = TraversalHarness::new(
        0,
        MovementParams::default(),
        &grey,
        RespawnRules { kill_height: -50.0 },
        WorldPos::ORIGIN,
        0.0,
    )
    .unwrap();
    if let Some(rig) = rig {
        h.world.insert(h.pawn, rig).unwrap();
    }
    h.step(MoveIntent::idle_at(0.0));
    h.step(MoveIntent::idle_at(0.0));
    h
}

fn eye(h: &TraversalHarness) -> WorldPos {
    h.position().offset(Vec3::new(0.0, EYE, 0.0))
}

fn first_hit(h: &TraversalHarness, from: WorldPos, dir: Vec3) -> Option<WorldPos> {
    let physics = h.world.resource::<PhysicsWorld>().unwrap();
    let filter = match physics.body_of(h.pawn) {
        Some(b) => QueryFilter::default().exclude_body(b),
        None => QueryFilter::default(),
    };
    physics
        .query()
        .raycast(&Ray::new(from, dir, 2000.0), &filter)
        .map(|hit| hit.position)
}

/// The camera for the pawn as gameplay builds it, and where its screen centre lands.
fn reticle(h: &TraversalHarness, look: Vec3) -> (CameraView, WorldPos) {
    let physics = h.world.resource::<PhysicsWorld>().unwrap();
    let filter = physics.body_of(h.pawn).map_or(QueryFilter::default(), |b| {
        QueryFilter::default().exclude_body(b)
    });
    let query = physics.query();
    let rig = h.world.get::<AimRig>(h.pawn).copied().unwrap_or_default();
    let stance = h
        .world
        .get::<AimStance>(h.pawn)
        .copied()
        .unwrap_or_default();
    let (yaw, pitch) = look_angles(look);
    let pose = shoulder_pose(&query, &filter, &rig, &stance, h.position(), yaw, false);
    let mut cam = CameraRig::default();
    let view = cam.update(
        &query,
        &filter,
        &CameraPose {
            shoulder: pose.shoulder,
            eye: eye(h),
            yaw,
            pitch,
            aim: 0.0,
        },
        1.0 / 60.0,
    );
    let point = first_hit(h, view.position, look).unwrap();
    (view, point)
}

#[test]
fn shots_land_on_the_reticle_at_every_range() {
    for d in [2.0, 10.0, 50.0] {
        let wall = ([-30.0, 0.0, -d - 1.0], [30.0, 20.0, -d]);
        let look = look_dir(0.0, -0.05);
        // The old aim: from the eye along the look, 0.55 m left of the reticle at every range.
        let old = scene(&[wall], None);
        let (_, want) = reticle(&old, look);
        let shot = first_hit(&old, eye(&old), look).unwrap();
        assert!(
            (shot.relative_to(want).length() - 0.55).abs() < 0.02,
            "{d} m"
        );
        // With an aim rig the shot converges on the reticle point.
        let h = scene(&[wall], Some(AimRig::default()));
        let (_, want) = reticle(&h, look);
        let s = solve_aim(&h.world, h.pawn, look, eye(&h)).unwrap();
        assert!(s.hit);
        assert!(s.target.relative_to(want).length() < 1e-3, "{d} m");
        let shot = first_hit(&h, s.origin, s.dir).unwrap();
        assert!(
            shot.relative_to(want).length() < 1e-3,
            "{d} m: {shot:?} vs {want:?}"
        );
    }
}

#[test]
fn a_wall_at_the_shoulder_pulls_the_aim_line_in() {
    // A wall 0.4 m to the right of the pawn, and a target wall 10 m ahead.
    let side = ([0.4, 0.0, -20.0], [1.4, 4.0, 5.0]);
    let front = ([-30.0, 0.0, -11.0], [30.0, 20.0, -10.0]);
    let h = scene(&[side, front], Some(AimRig::default()));
    let look = look_dir(0.0, 0.0);
    let s = solve_aim(&h.world, h.pawn, look, eye(&h)).unwrap();
    let x = s.shoulder.0.x;
    assert!(x > 0.0 && x < 0.4 - 0.19, "shoulder at x {x}");
    let (view, want) = reticle(&h, look);
    assert!(view.position.0.x < 0.4, "{:?}", view.position);
    let shot = first_hit(&h, s.origin, s.dir).unwrap();
    assert!(
        shot.relative_to(want).length() < 1e-3,
        "{shot:?} vs {want:?}"
    );
    // On the left shoulder the wall is out of the way.
    let mut stance = AimStance::default();
    stance.swap();
    stance.advance(&AimRig::default(), false, 1.0 / 60.0);
    let mut h = h;
    h.world.insert(h.pawn, stance).unwrap();
    let s = solve_aim(&h.world, h.pawn, look, eye(&h)).unwrap();
    assert!((s.shoulder.0.x + 0.55).abs() < 1e-4, "{:?}", s.shoulder);
}

#[test]
fn a_corner_between_the_pawn_and_the_target_takes_the_hit() {
    // The shoulder line (x = 0.55) passes a pillar the eye-to-target line crosses.
    let pillar = ([-0.3, 0.0, -2.2], [0.3, 4.0, -2.0]);
    let front = ([-30.0, 0.0, -11.0], [30.0, 20.0, -10.0]);
    let h = scene(&[pillar, front], Some(AimRig::default()));
    let look = look_dir(0.0, 0.0);
    let (_, want) = reticle(&h, look);
    assert!(
        (want.0.z + 10.0).abs() < 1e-3,
        "the camera sees the far wall: {want:?}"
    );
    let s = solve_aim(&h.world, h.pawn, look, eye(&h)).unwrap();
    assert!(s.target.relative_to(want).length() < 1e-3);
    let shot = first_hit(&h, s.origin, s.dir).unwrap();
    assert!(
        (shot.0.z + 2.0).abs() < 1e-3,
        "the pillar takes the shot: {shot:?}"
    );
}

#[test]
fn the_solve_is_bit_equal_on_server_and_client() {
    let blocks = [
        ([-30.0, 0.0, -31.0], [30.0, 20.0, -30.0]),
        ([1.0, 0.0, -8.0], [2.0, 3.0, -7.0]),
    ];
    let rig = AimRig {
        aim: Some(AimPose::default()),
        ..AimRig::default()
    };
    let solve = || {
        let mut h = scene(&blocks, Some(rig));
        let mut stance = AimStance::default();
        for i in 0..20 {
            if i == 5 {
                stance.swap();
            }
            stance.advance(&rig, i > 2, 1.0 / 60.0);
        }
        h.world.insert(h.pawn, stance).unwrap();
        let mut out = Vec::new();
        for k in 0..16 {
            let look = look_dir(0.2 * k as f32 - 1.5, 0.03 * k as f32 - 0.2);
            let s = solve_aim(&h.world, h.pawn, look, eye(&h)).unwrap();
            for v in [s.target.0.x, s.target.0.y, s.target.0.z] {
                out.push(v.to_bits());
            }
            for v in [s.dir.x, s.dir.y, s.dir.z] {
                out.push(u64::from(v.to_bits()));
            }
        }
        out
    };
    assert_eq!(solve(), solve());
}

#[test]
fn stance_blends_aim_and_swaps_shoulders_on_the_tick() {
    let dt = 1.0 / 60.0;
    let rig = AimRig {
        aim: Some(AimPose::default()),
        ..AimRig::default()
    };
    let mut s = AimStance::default();
    s.advance(&rig, false, dt);
    let mut ticks = 0;
    while s.aim_blend < 1.0 {
        s.advance(&rig, true, dt);
        ticks += 1;
        assert!(ticks < 20);
    }
    assert!((7..=8).contains(&ticks), "{ticks}");
    assert_eq!(s.aim_t(), 1.0);
    s.swap();
    let mut ticks = 0;
    while s.side > -1.0 {
        s.advance(&rig, true, dt);
        ticks += 1;
    }
    assert!((9..=10).contains(&ticks), "{ticks}");
    // Without an aimed pose, aiming never blends in.
    let mut plain = AimStance::default();
    for _ in 0..30 {
        plain.advance(&AimRig::default(), true, dt);
    }
    assert_eq!(plain.aim_blend, 0.0);
}

#[test]
fn bots_look_so_the_aim_line_meets_the_point() {
    let front = ([-30.0, 0.0, -21.0], [30.0, 20.0, -20.0]);
    let h = scene(&[front], Some(AimRig::default()));
    for point in [
        wp(3.0, 1.0, -20.0),
        wp(-5.0, 4.0, -20.0),
        wp(0.5, 0.2, -20.0),
    ] {
        let (yaw, pitch) = look_angles_to(&h.world, h.pawn, eye(&h), point);
        let s = solve_aim(&h.world, h.pawn, look_dir(yaw, pitch), eye(&h)).unwrap();
        assert!(
            s.target.relative_to(point).length() < 0.01,
            "{point:?}: {:?}",
            s.target
        );
    }
    // A pawn without a rig looks from the eye.
    let plain = scene(&[front], None);
    let p = wp(3.0, 1.0, -20.0);
    let (yaw, pitch) = look_angles_to(&plain.world, plain.pawn, eye(&plain), p);
    let want = look_angles(p.relative_to(eye(&plain)));
    assert!((yaw - want.0).abs() < 1e-6 && (pitch - want.1).abs() < 1e-6);
}

#[test]
fn eye_of_follows_crouch_and_pawn_eye() {
    // The default eye, standing.
    let mut h = scene(&[], None);
    let at = |h: &TraversalHarness| eye_of(&h.world, h.pawn).unwrap().relative_to(h.position());
    assert!((at(&h).y - 1.6).abs() < 1e-6 && at(&h).x == 0.0 && at(&h).z == 0.0);
    // A `PawnEye` overrides it.
    h.world
        .insert(h.pawn, PawnEye { eye_height_m: 1.75 })
        .unwrap();
    assert!((at(&h).y - 1.75).abs() < 1e-6);
    // Crouched, it drops the default rig's 0.7 m without an aim rig...
    for _ in 0..3 {
        h.step(MoveIntent::idle_at(0.0).with_crouch());
    }
    assert!(h.world.get::<CharacterMovement>(h.pawn).unwrap().crouched);
    assert!((at(&h).y - 1.05).abs() < 1e-6, "{:?}", at(&h));
    // ...and the rig's own drop with one.
    let rig = AimRig {
        crouch_drop: 0.5,
        ..AimRig::default()
    };
    h.world.insert(h.pawn, rig).unwrap();
    assert!((at(&h).y - 1.25).abs() < 1e-6);
}

#[test]
fn eye_of_reads_only_pawn_state() {
    // World 1: a crouched pawn with an eye and an aim rig, and a first-person camera whose own eye
    // height is something else.
    let mut h = scene(&[], None);
    h.world
        .insert(h.pawn, PawnEye { eye_height_m: 1.75 })
        .unwrap();
    let rig = AimRig {
        crouch_drop: 0.5,
        ..AimRig::default()
    };
    h.world.insert(h.pawn, rig).unwrap();
    let mut camera = CameraRig::first_person();
    camera.params.eye_height = 1.9;
    let controller = h.controller;
    h.world.insert(controller, camera).unwrap();
    for _ in 0..3 {
        h.step(MoveIntent::idle_at(0.0).with_crouch());
    }
    // World 2: a bare world holding only the pawn's replicated components.
    let mut bare = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    let pawn = bare.spawn();
    let t = *h.world.get::<euc_physics::WorldTransform>(h.pawn).unwrap();
    let m = h.world.get::<CharacterMovement>(h.pawn).unwrap().clone();
    bare.insert(pawn, t).unwrap();
    bare.insert(pawn, m).unwrap();
    bare.insert(pawn, PawnEye { eye_height_m: 1.75 }).unwrap();
    bare.insert(pawn, rig).unwrap();
    let a = eye_of(&h.world, h.pawn).unwrap();
    let b = eye_of(&bare, pawn).unwrap();
    assert_eq!(
        (a.0.x.to_bits(), a.0.y.to_bits(), a.0.z.to_bits()),
        (b.0.x.to_bits(), b.0.y.to_bits(), b.0.z.to_bits())
    );
    assert!((a.relative_to(h.position()).y - 1.25).abs() < 1e-6);
}
