//! GAME-28 on a networked client: the camera's follow pose is recorded before netcode's
//! prediction steps the local pawn, so the predicted pawn's crouch and aim move on every frame
//! between ticks, not once a tick.

mod common;

use common::*;

/// The largest change between two frames, and the range, of `values`.
fn steps(values: &[f64]) -> (f64, f64) {
    let largest = values
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f64::max);
    let (lo, hi) = values
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    (largest, hi - lo)
}

/// The harness pawns have the default rig, which never aims in: give each an aimed pose. The
/// server publishes the rig, so the clients' pawns follow.
fn aiming_rigs(
    world: &mut euc_ecs::World,
    _: &euc_replication::ReplicationRegistry,
    pawns: &[euc_ecs::Entity],
) {
    for pawn in pawns {
        let rig = euc_gameplay::AimRig {
            aim: Some(euc_gameplay::AimPose::default()),
            ..euc_gameplay::AimRig::default()
        };
        let _ = world.insert(*pawn, rig);
    }
}

#[test]
fn a_predicted_pawns_crouch_and_aim_move_on_every_frame() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            frame_presentation: true,
            frames_per_tick: 4,
            server: aiming_rigs,
            ..Setup::pawn()
        },
    );
    // The course script crouches, stands, and aims in and out.
    run_script(&mut scene);
    let presented = scene.clients[0].presented.lock().unwrap().clone();
    assert!(presented.len() > 4 * 500, "{} frames", presented.len());
    // Eye height above the drawn feet: the crouch drop alone, whatever the pawn's motion.
    let heights: Vec<f64> = presented
        .iter()
        .map(|(pose, feet)| pose.eye.0.y - feet.0.y)
        .collect();
    let (largest, range) = steps(&heights);
    println!("eye height: range {range:.3} m, largest frame step {largest:.3} m");
    assert!(range > 0.6, "the pawn crouched: {range}");
    // A tick moves the eye by the whole drop; four frames share it.
    assert!(
        largest < range / 4.0 + 0.01,
        "the eye stepped {largest} m in one frame"
    );
    let aims: Vec<f64> = presented
        .iter()
        .map(|(pose, _)| f64::from(pose.aim))
        .collect();
    let (largest, range) = steps(&aims);
    println!("aim fraction: range {range:.3}, largest frame step {largest:.4}");
    assert!(range > 0.99, "the pawn aimed in: {range}");
    // The eased blend moves at most 0.21 a tick (1.5 times a tick's share of 0.12 s).
    assert!(
        largest < 0.21 / 4.0 + 0.005,
        "the aim stepped {largest} in one frame"
    );
}

/// A steady turn, so a lagging rig's yaw trails the look by a steady angle: 0.005 rad a frame.
fn turning(_: &mut euc_ecs::World, _: usize) -> Option<(f32, f32)> {
    static FRAME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let frame = FRAME.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 400;
    Some((
        euc_gameplay::harness::FACE_PLUS_X + 0.005 * frame as f32,
        0.0,
    ))
}

fn lagged_rig() -> euc_gameplay::camera::CameraRig {
    euc_gameplay::camera::CameraRig {
        params: euc_gameplay::camera::CameraParams {
            rotation_lag: 0.1,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// West on the open strip between lanes A and B, with 30 m of clear floor ahead.
fn west(_: usize) -> (euc_math::WorldPos, f32) {
    (
        euc_gameplay::harness::wp(-15.0, 0.0, 3.0),
        euc_gameplay::harness::FACE_PLUS_X,
    )
}

/// G4 on a client (the #420 review, R1): a respawn or warp reaches the client as a correction
/// past `netcode.snap_distance_m`, which netcode marks on the pawn's `PreviousTransform`
/// (`shift(.., teleport)`), not through `gameplay.respawn`. The camera cuts with it: no frame
/// lies between the two places, and the rig's rotation lag is dropped on the correction's
/// frames.
#[test]
fn a_correction_past_the_snap_distance_cuts_the_camera() {
    const WARP: f32 = 30.0;
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            frame_presentation: true,
            frames_per_tick: 4,
            camera: Some(lagged_rig),
            aim: Some(turning),
            place: Some(west),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(60);
    let before = scene.clients[0].presented.lock().unwrap().len();
    {
        let pawn = scene.pawns[0];
        let mut w = scene.server_world.lock().unwrap();
        let mut net = *w.get::<euc_gameplay_net::NetPawn>(pawn).unwrap();
        net.x += WARP;
        w.insert(pawn, net).unwrap();
        let mut at = *w.get::<euc_physics::WorldTransform>(pawn).unwrap();
        at.position.0.x += f64::from(WARP);
        w.insert(pawn, at).unwrap();
        euc_gameplay_net::mark_discontinuity(&mut w, pawn);
    }
    scene.frames(60);
    let presented = scene.clients[0].presented.lock().unwrap().clone();
    let yaws = scene.clients[0].presented_yaw.lock().unwrap().clone();
    assert_eq!(presented.len(), yaws.len());
    let lag = |k: usize| (yaws[k] - presented[k].0.yaw).abs();
    // The frame the correction arrived on: the drawn pawn is at the new place.
    let x = |k: usize| presented[k].1 .0.x;
    let arrived = (before..presented.len())
        .find(|&k| x(k) - x(k - 1) > f64::from(WARP) / 2.0)
        .expect("the correction reached the client");
    // No frame lies between the two places: the pawn and its eye are at one or the other.
    for k in before..presented.len() {
        let (pose, feet) = &presented[k];
        let near = |v: f64| (v + 15.0).abs() < 1.0 || (v - 15.0).abs() < 1.0;
        assert!(near(feet.0.x), "frame {k}: the drawn pawn is at {feet:?}");
        assert!(
            near(pose.eye.0.x),
            "frame {k}: the eye is at {:?}",
            pose.eye
        );
        assert!(near(pose.shoulder.0.x), "frame {k}: {:?}", pose.shoulder);
    }
    // While it turns the rig trails the look; on the correction's frames it does not.
    assert!(
        lag(arrived - 1) > 0.02,
        "the rig lagged: {}",
        lag(arrived - 1)
    );
    assert!(
        lag(arrived) < 1e-5,
        "the rig cut on the correction: {} behind the look",
        lag(arrived)
    );
    // And it lags again afterwards: one discontinuity, not a camera with no lag.
    assert!(lag(arrived + 12) > 0.02, "{}", lag(arrived + 12));
}
