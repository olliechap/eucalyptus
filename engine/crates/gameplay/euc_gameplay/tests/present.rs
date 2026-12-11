//! GAME-24: camera presentation runs each frame with input's late-latched look, and never
//! feeds back into simulation.

use euc_gameplay::camera::{CameraRig, CameraView};
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_input::{LatchedView, ViewAngles};
use euc_math::{Quat, Vec3};

const TICK: f32 = 1.0 / 60.0;

fn harness(rig: CameraRig, frame: bool) -> TraversalHarness {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world.insert(controller, rig).unwrap();
    if frame {
        h.world.insert_resource(CameraPresentation::Frame);
    }
    h
}

fn latched(yaw: f32, pitch: f32) -> LatchedView {
    LatchedView {
        view: ViewAngles { yaw, pitch },
        ..LatchedView::default()
    }
}

fn view(h: &TraversalHarness) -> CameraView {
    *h.world.get::<CameraView>(h.controller).unwrap()
}

fn yaw_of(q: Quat) -> Quat {
    // The test rigs keep pitch at zero, so the view is a turn about +Y only.
    Quat {
        x: 0.0,
        z: 0.0,
        ..q
    }
}

#[test]
fn presentation_never_feeds_back_into_simulation() {
    let lagged = CameraRig {
        params: camera::CameraParams {
            rotation_lag: 0.1,
            ..camera::CameraParams::default()
        },
        ..CameraRig::default()
    };
    let mut tick = harness(lagged.clone(), false);
    let mut frame = harness(lagged, true);
    let intents = [
        MoveIntent::forward_at(0.0),
        MoveIntent::forward_at(0.4).with_sprint(),
        MoveIntent::forward_at(FACE_PLUS_X).with_jump(),
        MoveIntent::idle_at(-0.7).with_crouch(),
    ];
    for i in 0..120 {
        let intent = intents[(i / 30) % intents.len()];
        let a = tick.step(intent);
        let b = frame.step(intent);
        // Four frames a tick, each looking somewhere the tick never did.
        for f in 0..4 {
            let look = latched(intent.look_yaw + 0.3 * f as f32, 0.2);
            present_cameras(
                &mut frame.world,
                TICK / 4.0,
                Some((frame.controller, &look)),
            );
        }
        assert_eq!(a, b, "tick {i}");
        let pa = tick.world.get::<PawnInput>(tick.pawn).unwrap().0;
        let pb = frame.world.get::<PawnInput>(frame.pawn).unwrap().0;
        assert_eq!(pa, pb, "tick {i}");
    }
    assert_eq!(tick.position().0, frame.position().0);
    // ECS-24: the rig and its view are cosmetic, so the frame-driven world keeps them in its
    // snapshot and the two worlds still hash the same.
    for name in ["euc_gameplay::CameraRig", "euc_gameplay::CameraView"] {
        assert!(frame.world.is_cosmetic(name), "{name}");
    }
    assert_ne!(
        tick.world.snapshot_ron().unwrap(),
        frame.world.snapshot_ron().unwrap(),
        "the frame world's camera differs"
    );
    assert_eq!(
        tick.world.state_hash().unwrap(),
        frame.world.state_hash().unwrap()
    );
}

#[test]
fn the_latched_look_reaches_the_view_and_not_the_pawn() {
    let mut h = harness(CameraRig::default(), true);
    h.step(MoveIntent::idle_at(0.0));
    // The tick system leaves the rig to the frame.
    assert!(h.world.get::<CameraView>(h.controller).is_none());
    let controller = h.controller;
    present_cameras(&mut h.world, TICK, Some((controller, &latched(0.5, 0.0))));
    let v = view(&h);
    let want = Quat::from_axis_angle(Vec3::UP, 0.5);
    assert!((v.rotation.y - want.y).abs() < 1e-6 && (v.rotation.w - want.w).abs() < 1e-6);
    // Behind the right shoulder of the latched yaw, not the tick's.
    let rel = v.position.relative_to(h.position());
    let back = want.rotate(Vec3::Z) * 3.2;
    let right = want.rotate(Vec3::X) * 0.55;
    let expect = back + right;
    assert!((rel.x - expect.x).abs() < 1e-3, "{rel:?} {expect:?}");
    assert!((rel.z - expect.z).abs() < 1e-3, "{rel:?} {expect:?}");
    assert_eq!(h.world.get::<PawnInput>(h.pawn).unwrap().0.look_yaw, 0.0);
}

#[test]
fn a_rig_the_latch_does_not_name_follows_the_tick() {
    let mut h = harness(CameraRig::default(), true);
    // A second rig on the same pawn, such as a spectator's or a kill cam.
    let other = h.world.spawn();
    let pawn = h.pawn;
    h.world
        .insert(
            other,
            CameraRig {
                target: Some(pawn),
                ..CameraRig::default()
            },
        )
        .unwrap();
    h.step(MoveIntent::idle_at(0.0));
    let controller = h.controller;
    present_cameras(&mut h.world, TICK, Some((controller, &latched(0.5, 0.0))));
    let latched_view = view(&h);
    let other_view = *h.world.get::<CameraView>(other).unwrap();
    let want = Quat::from_axis_angle(Vec3::UP, 0.5);
    assert!((latched_view.rotation.y - want.y).abs() < 1e-6);
    assert!(
        yaw_of(other_view.rotation).y.abs() < 1e-6,
        "{:?}",
        other_view.rotation
    );
}

#[test]
fn present_does_nothing_in_tick_mode() {
    let lagged = CameraRig {
        params: camera::CameraParams {
            rotation_lag: 0.1,
            ..camera::CameraParams::default()
        },
        ..CameraRig::default()
    };
    let mut h = harness(lagged, false);
    h.step(MoveIntent::idle_at(0.0));
    h.step(MoveIntent::idle_at(1.0));
    let rig = h.world.get::<CameraRig>(h.controller).unwrap().clone();
    let before = view(&h);
    let controller = h.controller;
    present_cameras(&mut h.world, TICK, Some((controller, &latched(2.0, 0.0))));
    assert_eq!(*h.world.get::<CameraRig>(h.controller).unwrap(), rig);
    assert_eq!(view(&h), before);
}

#[test]
fn lag_runs_at_the_frame_rate() {
    let lagged = CameraRig {
        params: camera::CameraParams {
            rotation_lag: 0.1,
            ..camera::CameraParams::default()
        },
        ..CameraRig::default()
    };
    let mut at_60 = harness(lagged.clone(), true);
    let mut at_240 = harness(lagged, true);
    for h in [&mut at_60, &mut at_240] {
        h.step(MoveIntent::idle_at(0.0));
        present_cameras(&mut h.world, TICK, None);
    }
    // Turn a radian, then present one tick's worth of time at each rate.
    for _ in 0..3 {
        at_60.step(MoveIntent::idle_at(1.0));
        at_240.step(MoveIntent::idle_at(1.0));
        present_cameras(&mut at_60.world, TICK, None);
        for _ in 0..4 {
            present_cameras(&mut at_240.world, TICK / 4.0, None);
        }
        let a = at_60.world.get::<CameraRig>(at_60.controller).unwrap().yaw;
        let b = at_240
            .world
            .get::<CameraRig>(at_240.controller)
            .unwrap()
            .yaw;
        assert!(a > 0.0 && a < 1.0, "{a}");
        assert!((a - b).abs() < 1e-5, "{a} {b}");
    }
}

#[test]
fn tick_presentation_is_the_default() {
    let mut h = harness(CameraRig::default(), false);
    h.step(MoveIntent::idle_at(0.0));
    let rel = view(&h).position.relative_to(h.position());
    assert!((rel.z - 3.2).abs() < 1e-4, "{rel:?}");
}

#[test]
fn zero_frame_time_holds_the_lag() {
    let lagged = CameraRig {
        params: camera::CameraParams {
            rotation_lag: 0.1,
            ..camera::CameraParams::default()
        },
        ..CameraRig::default()
    };
    let mut h = harness(lagged, true);
    h.step(MoveIntent::idle_at(0.0));
    present_cameras(&mut h.world, TICK, None);
    h.step(MoveIntent::idle_at(1.0));
    present_cameras(&mut h.world, TICK, None);
    let yaw = h.world.get::<CameraRig>(h.controller).unwrap().yaw;
    assert!(yaw > 0.0 && yaw < 1.0, "{yaw}");
    for dt in [0.0, f32::NAN, f32::INFINITY, -1.0] {
        present_cameras(&mut h.world, dt, None);
        assert_eq!(
            h.world.get::<CameraRig>(h.controller).unwrap().yaw,
            yaw,
            "dt {dt}"
        );
        let v = view(&h);
        assert!(v.position.0.x.is_finite() && v.rotation.w.is_finite());
    }
}

/// NETC-15: on the frame of a correction a smoothed pawn is drawn away from its simulated pose,
/// and the camera that follows it moves by the same amount; simulation never sees it.
#[test]
fn the_camera_follows_the_drawn_pawn() {
    use euc_physics::VisualOffset;
    for mode in [
        camera::CameraMode::FirstPerson,
        camera::CameraMode::ThirdPerson,
    ] {
        let rig = CameraRig {
            mode,
            ..CameraRig::default()
        };
        let mut plain = harness(rig.clone(), false);
        let mut smoothed = harness(rig, false);
        for _ in 0..10 {
            plain.step(MoveIntent::idle_at(0.0));
            smoothed.step(MoveIntent::idle_at(0.0));
        }
        // The correction's offset: what netcode writes when it smooths a snap.
        let offset = Vec3::new(0.2, 0.05, -0.1);
        smoothed
            .world
            .insert(
                smoothed.pawn,
                VisualOffset {
                    translation: offset,
                    rotation: Quat::IDENTITY,
                },
            )
            .unwrap();
        plain.step(MoveIntent::idle_at(0.0));
        smoothed.step(MoveIntent::idle_at(0.0));
        assert_eq!(plain.position().0, smoothed.position().0, "{mode:?}");
        let moved = view(&smoothed).position.relative_to(view(&plain).position);
        assert!((moved - offset).length() < 1e-5, "{mode:?}: {moved:?}");
        assert_eq!(view(&smoothed).rotation, view(&plain).rotation, "{mode:?}");
    }
}

/// ANIM-18: the camera's owner writes animation's LOD viewer, only in a world with a
/// `CameraLodViewer`: from `gameplay.camera` under `Tick`, from the presenter under `Frame`.
/// ANIM-22: `GameplayPlugin` gives every world one, offline ones too, so an offline world gets a
/// viewer with no opt-in; a world that removes its `CameraLodViewer` (the opt-out) gets none.
#[test]
fn the_lod_viewer_follows_the_camera_only_where_a_world_opts_in() {
    use euc_animation::AnimLodViewer;
    let offline = {
        let mut h = harness(CameraRig::default(), false);
        assert!(
            h.world.resource::<CameraLodViewer>().is_some(),
            "an offline world has no CameraLodViewer"
        );
        for _ in 0..3 {
            h.step(MoveIntent::forward_at(0.0));
            let viewer = h.world.resource::<AnimLodViewer>().expect("a viewer").0;
            assert_eq!(viewer, view(&h).position);
        }
        h.world.remove_resource::<CameraLodViewer>().unwrap();
        h.world.remove_resource::<AnimLodViewer>().unwrap();
        for _ in 0..3 {
            h.step(MoveIntent::forward_at(0.0));
        }
        h.world.resource::<AnimLodViewer>().copied()
    };
    assert_eq!(offline, None, "a world that opted out got a viewer");

    let mut tick = harness(CameraRig::default(), false);
    tick.world.insert_resource(CameraLodViewer::new());
    for _ in 0..3 {
        tick.step(MoveIntent::forward_at(0.0));
        let viewer = tick.world.resource::<AnimLodViewer>().expect("a viewer").0;
        assert_eq!(viewer, view(&tick).position);
    }

    let mut frame = harness(CameraRig::default(), true);
    frame.world.insert_resource(CameraLodViewer::new());
    let mut presenter = FramePresenter::new();
    for _ in 0..3 {
        frame.step(MoveIntent::forward_at(0.0));
        assert!(
            frame.world.resource::<AnimLodViewer>().is_none(),
            "gameplay.camera wrote the viewer under Frame"
        );
    }
    for f in 0..3 {
        presenter.present(&mut frame.world, TICK / 4.0, None);
        let viewer = frame.world.resource::<AnimLodViewer>().expect("a viewer").0;
        assert_eq!(viewer, view(&frame).position, "frame {f}");
    }
    let rig = frame.controller;
    frame.world.remove::<CameraView>(rig).unwrap();
    frame.world.remove::<CameraRig>(rig).unwrap();
    presenter.present(&mut frame.world, TICK / 4.0, None);
    assert!(
        frame.world.resource::<AnimLodViewer>().is_none(),
        "no camera, still a viewer"
    );
}
