//! GAME-22: the root camera paths are deprecated but still build what they built before, so a
//! game that used them gets a warning, not a broken build.

#![allow(deprecated)]

use euc_gameplay::camera;

#[test]
fn deprecated_root_paths_name_the_camera_types() {
    let params = euc_gameplay::CameraParams {
        follow_distance: 4.0,
        ..euc_gameplay::CameraParams::default()
    };
    let rig: camera::CameraRig = euc_gameplay::CameraRig {
        params,
        ..euc_gameplay::CameraRig::default()
    };
    assert_eq!(rig.params.follow_distance, 4.0);

    let mode = euc_gameplay::CameraMode::FirstPerson;
    assert!(matches!(mode, camera::CameraMode::FirstPerson));
    assert!(matches!(
        camera::CameraMode::ThirdPerson,
        euc_gameplay::CameraMode::ThirdPerson
    ));

    let aim: euc_gameplay::AimParams = camera::AimParams::default();
    assert_eq!(aim, camera::AimParams::default());

    fn takes_new(_: Option<camera::CameraPose>, _: Option<camera::CameraView>) {}
    let pose: Option<euc_gameplay::CameraPose> = None;
    let view: Option<euc_gameplay::CameraView> = None;
    takes_new(pose, view);
}
