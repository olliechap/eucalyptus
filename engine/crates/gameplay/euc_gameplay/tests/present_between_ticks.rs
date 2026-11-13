//! GAME-28: under frame presentation with tick interpolation, the camera's follow target is
//! blended between the last two ticks, so the eye height, zoom and shoulder side move at the
//! frame rate; at alpha 1 and with no `TickAlpha` the view is the tick's, bit for bit.

use euc_gameplay::camera::{CameraMode, CameraParams, CameraPose, CameraRig, CameraView};
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_input::{LatchedView, ViewAngles};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    drawn_transform, publish_tick_alpha, record_previous, PreviousTransform, WorldTransform,
};

const TICK: f32 = 1.0 / 60.0;
/// Frames drawn for each tick: 240 Hz over 60 Hz.
const FRAMES: u32 = 4;

/// A pawn on the course with an aim rig that can aim in, a camera rig on its controller and
/// frame presentation. With `interpolate` the pawn is drawn between ticks.
fn harness(rig: CameraRig, interpolate: bool) -> TraversalHarness {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let (controller, pawn) = (h.controller, h.pawn);
    h.world.insert(controller, rig).unwrap();
    h.world
        .insert(
            pawn,
            AimRig {
                aim: Some(AimPose::default()),
                ..AimRig::default()
            },
        )
        .unwrap();
    h.world.insert_resource(CameraPresentation::Frame);
    if interpolate {
        assert!(PreviousTransform::track(&mut h.world, pawn));
    }
    h
}

/// One tick as a frame-driven client runs it: physics' record, the presentation record, then
/// the tick. A plain world just ticks.
fn tick(h: &mut TraversalHarness, intent: MoveIntent, interpolate: bool) {
    if interpolate {
        record_previous(&mut h.world);
        record_presentation(&mut h.world);
    }
    h.step(intent);
}

fn view(h: &TraversalHarness) -> CameraView {
    *h.world.get::<CameraView>(h.controller).unwrap()
}

fn pose(h: &TraversalHarness) -> CameraPose {
    camera_follow_pose(&h.world, h.controller, None).unwrap()
}

/// The frames after a tick: alpha 1/4, 2/4, 3/4 and 1. Returns each frame's pose and view.
fn frames(h: &mut TraversalHarness, interpolate: bool) -> Vec<(CameraPose, CameraView)> {
    (1..=FRAMES)
        .map(|k| {
            if interpolate {
                let ran = u32::from(k == 1);
                publish_tick_alpha(&mut h.world, k as f32 / FRAMES as f32, ran, ran);
            }
            present_cameras(&mut h.world, TICK / FRAMES as f32, None);
            (pose(h), view(h))
        })
        .collect()
}

fn aiming(mut intent: MoveIntent) -> MoveIntent {
    intent.actions.aim = true;
    intent
}

fn first_person() -> CameraRig {
    CameraRig {
        mode: CameraMode::FirstPerson,
        ..CameraRig::default()
    }
}

fn lagged() -> CameraRig {
    CameraRig {
        params: CameraParams {
            rotation_lag: 0.1,
            ..CameraParams::default()
        },
        ..CameraRig::default()
    }
}

/// A script that moves everything the camera reads: sprint, crouch, aim, turn.
fn busy(i: u32) -> MoveIntent {
    match i / 12 % 5 {
        0 => MoveIntent::forward_at(FACE_PLUS_X).with_sprint(),
        1 => MoveIntent::forward_at(FACE_PLUS_X + 0.3).with_crouch(),
        2 => aiming(MoveIntent::idle_at(FACE_PLUS_X + 0.6)),
        3 => aiming(MoveIntent::forward_at(FACE_PLUS_X).with_crouch()),
        _ => MoveIntent::idle_at(FACE_PLUS_X - 0.4),
    }
}

/// G1: with every frame at alpha 1, and in a world with no `TickAlpha`, the view is the one a
/// world without any of this draws, bit for bit.
#[test]
fn alpha_one_and_no_alpha_are_the_ticks_view_bit_for_bit() {
    for rig in [CameraRig::default(), first_person(), lagged()] {
        let mut plain = harness(rig.clone(), false);
        let mut recorded = harness(rig.clone(), true);
        let mut at_one = harness(rig, true);
        for i in 0..120 {
            let intent = busy(i);
            tick(&mut plain, intent, false);
            // Records kept, but no alpha is ever published: no `TickAlpha` below 1.
            tick(&mut recorded, intent, true);
            tick(&mut at_one, intent, true);
            for k in 0..FRAMES {
                let dt = TICK / FRAMES as f32;
                present_cameras(&mut plain.world, dt, None);
                present_cameras(&mut recorded.world, dt, None);
                publish_tick_alpha(&mut at_one.world, 1.0, u32::from(k == 0), u32::from(k == 0));
                present_cameras(&mut at_one.world, dt, None);
                assert_eq!(view(&recorded), view(&plain), "tick {i} frame {k}");
                assert_eq!(view(&at_one), view(&plain), "tick {i} frame {k}");
                assert_eq!(pose(&at_one), pose(&plain), "tick {i} frame {k}");
            }
        }
    }
}

/// G1: at alpha 0 the follow pose is built from the values recorded as the tick began.
/// G1's guard: at alpha 1 the blend is not entered at all, so the pose is the tick's bit for
/// bit even where `a + (b - a) * 1.0` does not round back to `b`.
#[test]
fn at_alpha_one_the_blend_is_not_entered() {
    let mut h = harness(CameraRig::default(), true);
    for _ in 0..5 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let pawn = h.pawn;
    let stance = *h.world.get::<AimStance>(pawn).unwrap();
    let mut differing = 0;
    for k in 0..200u32 {
        let (a, b) = (k as f32 / 211.0, (k * 7 % 199) as f32 / 197.0);
        // The record holds `a`; the tick's value is `b`.
        let with = |h: &mut TraversalHarness, aim_blend: f32, side: f32| {
            h.world
                .insert(
                    pawn,
                    AimStance {
                        aim_blend,
                        side,
                        ..stance
                    },
                )
                .unwrap();
        };
        with(&mut h, a, 1.0 - a);
        record_presentation(&mut h.world);
        with(&mut h, b, 1.0 - b);
        publish_tick_alpha(&mut h.world, 1.0, 0, 0);
        let stale_record = pose(&h);
        // The same frame with a record equal to the tick's values: nothing to blend.
        record_presentation(&mut h.world);
        let fresh_record = pose(&h);
        assert_eq!(stale_record, fresh_record, "aim blend {a} to {b}");
        if a + (b - a) * 1.0 != b {
            differing += 1;
        }
    }
    assert!(
        differing > 0,
        "some pair must not round back, or this proves nothing"
    );
}

#[test]
fn at_alpha_zero_the_pose_is_the_previous_ticks() {
    let mut h = harness(CameraRig::default(), true);
    for _ in 0..30 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
    }
    for (i, intent) in [
        MoveIntent::idle_at(FACE_PLUS_X).with_crouch(),
        aiming(MoveIntent::idle_at(FACE_PLUS_X).with_crouch()),
        aiming(MoveIntent::idle_at(FACE_PLUS_X)),
        MoveIntent::idle_at(FACE_PLUS_X),
    ]
    .into_iter()
    .enumerate()
    {
        // The tick's own pose before the next tick, at alpha 1.
        publish_tick_alpha(&mut h.world, 1.0, 1, 1);
        let before = pose(&h);
        tick(&mut h, intent, true);
        let after = {
            publish_tick_alpha(&mut h.world, 1.0, 1, 1);
            pose(&h)
        };
        assert_ne!(after, before, "step {i}: the tick changed the pose");
        publish_tick_alpha(&mut h.world, 0.0, 1, 1);
        let at_zero = pose(&h);
        let close = |a: WorldPos, b: WorldPos| a.relative_to(b).length() < 1e-5;
        assert!(
            close(at_zero.eye, before.eye),
            "step {i}: {at_zero:?} {before:?}"
        );
        assert!(
            close(at_zero.shoulder, before.shoulder),
            "step {i}: {at_zero:?} {before:?}"
        );
        assert!((at_zero.aim - before.aim).abs() < 1e-6, "step {i}");
        // The look is never blended: it is the frame's.
        assert_eq!((at_zero.yaw, at_zero.pitch), (after.yaw, after.pitch));
    }
}

/// The values a tick steps (crouch drop, aim blend, shoulder side) move on every frame.
#[test]
fn crouch_aim_and_shoulder_move_on_every_frame() {
    // Crouch: the eye drops over the frames of the tick that crouched, not in one step.
    let mut h = harness(first_person(), true);
    for _ in 0..30 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let standing = pose(&h).eye.0.y;
    tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X).with_crouch(), true);
    assert!(h.movement().unwrap().crouched, "the tick crouched");
    let eyes: Vec<f64> = frames(&mut h, true).iter().map(|f| f.0.eye.0.y).collect();
    let mut last = standing;
    for (k, y) in eyes.iter().enumerate() {
        assert!(*y < last - 0.05, "frame {k}: {eyes:?} from {standing}");
        last = *y;
    }
    assert!((standing - last - 0.7).abs() < 1e-4, "{eyes:?}");
    // The view moves with it.
    let views: Vec<f64> = {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true)
            .iter()
            .map(|f| f.1.position.0.y)
            .collect()
    };
    assert!(views.windows(2).all(|w| w[1] > w[0] + 0.05), "{views:?}");

    // Aim: the aim fraction rises on every frame until it is in.
    let mut h = harness(CameraRig::default(), true);
    for _ in 0..30 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let mut aims = vec![pose(&h).aim];
    for _ in 0..6 {
        tick(&mut h, aiming(MoveIntent::idle_at(FACE_PLUS_X)), true);
        aims.extend(frames(&mut h, true).iter().map(|f| f.0.aim));
    }
    assert_eq!(aims[0], 0.0);
    assert!(aims.windows(2).all(|w| w[1] > w[0]), "{aims:?}");

    // Shoulder swap: the shoulder point crosses over on every frame.
    let mut h = harness(CameraRig::default(), true);
    for _ in 0..30 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let feet = h.position();
    let side = |p: &CameraPose| {
        let rel = p.shoulder.relative_to(feet);
        // Facing +X, right is +Z.
        f64::from(rel.z)
    };
    let mut sides = vec![side(&pose(&h))];
    let pawn = h.pawn;
    h.world.get_mut::<AimStance>(pawn).unwrap().swap();
    for _ in 0..6 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        sides.extend(frames(&mut h, true).iter().map(|f| side(&f.0)));
    }
    let moving = sides.windows(2).filter(|w| w[1] != w[0]).count();
    assert!(moving >= 20, "{sides:?}");
    assert!(
        sides.windows(2).all(|w| w[1] <= w[0]) || sides.windows(2).all(|w| w[1] >= w[0]),
        "one way only: {sides:?}"
    );
}

/// A sprinting pawn's camera stays a fixed offset from where the pawn is drawn, on every frame.
#[test]
fn the_camera_keeps_its_offset_from_the_drawn_pawn() {
    let mut h = harness(first_person(), true);
    for _ in 0..60 {
        tick(
            &mut h,
            MoveIntent::forward_at(FACE_PLUS_X).with_sprint(),
            true,
        );
        frames(&mut h, true);
    }
    let mut offsets = Vec::new();
    let mut drawn_at = Vec::new();
    for _ in 0..4 {
        tick(
            &mut h,
            MoveIntent::forward_at(FACE_PLUS_X).with_sprint(),
            true,
        );
        for k in 1..=FRAMES {
            let ran = u32::from(k == 1);
            publish_tick_alpha(&mut h.world, k as f32 / FRAMES as f32, ran, ran);
            present_cameras(&mut h.world, TICK / FRAMES as f32, None);
            let drawn = drawn_transform(&h.world, h.pawn).unwrap().position;
            offsets.push(view(&h).position.relative_to(drawn));
            drawn_at.push(drawn.0.x);
        }
    }
    // The drawn pawn moves on every frame, and the camera with it.
    assert!(
        drawn_at.windows(2).all(|w| w[1] > w[0] + 0.005),
        "{drawn_at:?}"
    );
    for offset in &offsets {
        assert!((*offset - offsets[0]).length() < 1e-3, "{offsets:?}");
    }
}

/// G4: a teleport and a change of target cut the rig: no blend, and no lag carried over.
#[test]
fn a_teleport_and_a_new_target_cut() {
    // A teleport 200 m away, with a turn in the same tick.
    let mut h = harness(lagged(), true);
    for _ in 0..30 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let from = h.position();
    let to = from.offset(Vec3::new(200.0, 0.0, 0.0));
    tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
    let pawn = h.pawn;
    h.world
        .insert(
            pawn,
            WorldTransform {
                position: to,
                rotation: Quat::IDENTITY,
            },
        )
        .unwrap();
    PreviousTransform::snap(&mut h.world, pawn);
    h.world.get_mut::<PawnInput>(pawn).unwrap().0.look_yaw = FACE_PLUS_X + 2.0;
    for (k, (pose, view)) in frames(&mut h, true).into_iter().enumerate() {
        assert!(
            pose.eye.relative_to(to).length() < 3.0,
            "frame {k}: {pose:?}"
        );
        assert!(
            view.position.relative_to(to).length() < 6.0,
            "frame {k}: no frame lies between the two places: {view:?}"
        );
        // The cut drops the rotation lag: the rig looks along the new look at once.
        let yaw = h.world.get::<CameraRig>(h.controller).unwrap().yaw;
        assert!((yaw - (FACE_PLUS_X + 2.0)).abs() < 1e-5, "frame {k}: {yaw}");
    }

    // A new target: the rig frames another pawn, facing another way.
    let mut h = harness(lagged(), true);
    let (_, other) = h
        .add_player(
            2,
            MovementParams::default(),
            from.offset(Vec3::new(0.0, 0.0, 30.0)),
            FACE_PLUS_X + 2.5,
        )
        .unwrap();
    for _ in 0..30 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let controller = h.controller;
    h.world.get_mut::<CameraRig>(controller).unwrap().target = Some(other);
    let look = h
        .world
        .get::<PawnInput>(other)
        .map_or(0.0, |i| i.0.look_yaw);
    publish_tick_alpha(&mut h.world, 0.5, 0, 0);
    present_cameras(&mut h.world, TICK / FRAMES as f32, None);
    let yaw = h.world.get::<CameraRig>(controller).unwrap().yaw;
    assert!(
        (yaw - look).abs() < 1e-5,
        "the rig cut to the new target: {yaw} {look}"
    );
    let other_at = h.position_of(other);
    assert!(view(&h).position.relative_to(other_at).length() < 6.0);
    // The frame after it lags again from there: one cut, not one a frame.
    h.world.get_mut::<PawnInput>(other).unwrap().0.look_yaw = look + 1.0;
    present_cameras(&mut h.world, TICK / FRAMES as f32, None);
    let yaw = h.world.get::<CameraRig>(controller).unwrap().yaw;
    assert!(yaw > look && yaw < look + 1.0, "{yaw}");
}

/// The #420 review, R2: a rig that goes back to a pawn it followed before must not blend from
/// that pawn's record, which is as old as the last tick a rig followed it. Until the next
/// record the rig frames the tick's values.
#[test]
fn a_switch_back_to_an_earlier_target_frames_what_it_has_now() {
    let mut h = harness(first_person(), true);
    let from = h.position();
    let (_, other) = h
        .add_player(
            2,
            MovementParams::default(),
            from.offset(Vec3::new(0.0, 0.0, 30.0)),
            FACE_PLUS_X,
        )
        .unwrap();
    // The rig follows the standing pawn: its record says "standing".
    for _ in 0..10 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let standing = pose(&h).eye.0.y;
    // It follows the other pawn while the first crouches all the way down.
    let controller = h.controller;
    h.world.get_mut::<CameraRig>(controller).unwrap().target = Some(other);
    for _ in 0..40 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X).with_crouch(), true);
        frames(&mut h, true);
    }
    // Back to the first pawn, in the middle of a tick.
    tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X).with_crouch(), true);
    h.world.get_mut::<CameraRig>(controller).unwrap().target = None;
    let crouched = eye_of(&h.world, h.pawn).unwrap().0.y;
    assert!(
        standing - crouched > 0.3,
        "the pawn crouched: {standing} {crouched}"
    );
    for (k, (pose, _)) in frames(&mut h, true).into_iter().enumerate() {
        assert!(
            (pose.eye.0.y - crouched).abs() < 1e-4,
            "frame {k}: the eye is at {}, not the crouched {crouched}",
            pose.eye.0.y
        );
    }
    // From the next record on it blends again: standing up moves the eye on every frame.
    tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
    let rising: Vec<f64> = frames(&mut h, true)
        .iter()
        .map(|(p, _)| p.eye.0.y)
        .collect();
    assert!(
        rising.windows(2).all(|w| w[1] > w[0]) && rising[0] > crouched,
        "{rising:?} from {crouched}"
    );
}

/// G4: `gameplay.respawn` marks the discontinuity itself.
#[test]
fn a_respawn_is_drawn_at_once() {
    let mut h = harness(lagged(), true);
    for _ in 0..40 {
        tick(
            &mut h,
            MoveIntent::forward_at(FACE_PLUS_X).with_sprint(),
            true,
        );
        frames(&mut h, true);
    }
    let pawn = h.pawn;
    let away = h.position();
    let home = h.world.get::<RespawnPoint>(pawn).unwrap().position;
    assert!(
        away.relative_to(home).length() > 2.0,
        "the pawn left its respawn point"
    );
    h.world.insert(pawn, RespawnRequest).unwrap();
    tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
    assert!(
        h.position().relative_to(home).length() < 0.5,
        "it respawned"
    );
    assert!(h.world.get::<PreviousTransform>(pawn).unwrap().teleport);
    for (k, (pose, _)) in frames(&mut h, true).into_iter().enumerate() {
        let drawn = drawn_transform(&h.world, pawn).unwrap().position;
        assert!(drawn.relative_to(home).length() < 0.5, "frame {k}");
        assert!(
            pose.eye.relative_to(home).length() < 3.0,
            "frame {k}: {pose:?}"
        );
    }
}

/// G5: the reticle follows the frame's look and changes nothing.
#[test]
fn the_reticle_reads_the_frames_look_and_writes_nothing() {
    let mut h = harness(CameraRig::default(), true);
    for _ in 0..30 {
        tick(&mut h, MoveIntent::idle_at(FACE_PLUS_X), true);
        frames(&mut h, true);
    }
    let before = h.world.snapshot_ron().unwrap();
    let on_tick = reticle(&h.world, h.controller, None).unwrap();
    let latched = LatchedView {
        view: ViewAngles {
            yaw: FACE_PLUS_X + 0.2,
            pitch: 0.1,
        },
        ..LatchedView::default()
    };
    let on_frame = reticle(&h.world, h.controller, Some(&latched)).unwrap();
    assert_eq!(h.world.snapshot_ron().unwrap(), before, "a pure read");
    // Both leave from the simulated eye, the one shots use.
    let eye = eye_of(&h.world, h.pawn).unwrap();
    assert_eq!(on_tick.origin, eye);
    assert_eq!(on_frame.origin, eye);
    // The tick's reticle is the tick's aim; the frame's follows the latched look.
    let look = look_of(&h.world, h.pawn).unwrap();
    assert_eq!(Some(on_tick), solve_aim(&h.world, h.pawn, look, eye));
    let want = look_dir(FACE_PLUS_X + 0.2, 0.1);
    let along = on_frame
        .target
        .relative_to(on_frame.shoulder)
        .normalize_or_zero();
    assert!((along - want).length() < 1e-3, "{along:?} {want:?}");
    assert_ne!(on_frame.target, on_tick.target);
    // Tolerance: the reticle is solved from the simulated eye and drawn through a camera
    // that follows the drawn pawn, up to one tick of motion behind. Standing still they
    // agree: the target sits on the camera's forward axis within a centimetre at 10 m.
    publish_tick_alpha(&mut h.world, 0.5, 0, 0);
    present_cameras(
        &mut h.world,
        TICK / FRAMES as f32,
        Some((h.controller, &latched)),
    );
    let v = view(&h);
    let to_target = on_frame.target.relative_to(v.position);
    let forward = look_dir(FACE_PLUS_X + 0.2, 0.1);
    let off_axis = (to_target - forward * to_target.dot(forward)).length();
    let shoulder_gap = on_frame.shoulder.relative_to(v.position);
    let gap = (shoulder_gap - forward * shoulder_gap.dot(forward)).length();
    assert!(off_axis <= gap + 0.01, "{off_axis} {gap}");
}

/// G3: the records are cosmetic. A world that keeps them and draws between ticks simulates
/// exactly what a plain world does, and its snapshot differs only by the camera's own state.
#[test]
fn the_records_never_reach_simulation_or_a_snapshot() {
    let mut plain = harness(CameraRig::default(), false);
    let mut drawn = harness(CameraRig::default(), true);
    // The plain world moves its rig on the tick, so both snapshots hold a rig and a view.
    for i in 0..150 {
        let intent = busy(i);
        tick(&mut plain, intent, false);
        tick(&mut drawn, intent, true);
        frames(&mut plain, false);
        frames(&mut drawn, true);
        assert_eq!(
            plain.sample(plain.pawn),
            drawn.sample(drawn.pawn),
            "tick {i}"
        );
        assert_eq!(
            plain.world.get::<PawnInput>(plain.pawn),
            drawn.world.get::<PawnInput>(drawn.pawn)
        );
        assert_eq!(
            plain.world.get::<AimStance>(plain.pawn),
            drawn.world.get::<AimStance>(drawn.pawn)
        );
    }
    assert!(drawn.world.get::<PreviousAimPose>(drawn.pawn).is_some());
    let text = drawn.world.snapshot_ron().unwrap();
    assert!(!text.contains("PreviousAimPose"), "never in a snapshot");
    assert!(!text.contains("CameraLastTarget"), "never in a snapshot");
    assert!(!text.contains("PreviousTransform"), "never in a snapshot");
}
