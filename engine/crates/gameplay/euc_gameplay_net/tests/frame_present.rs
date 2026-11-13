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
