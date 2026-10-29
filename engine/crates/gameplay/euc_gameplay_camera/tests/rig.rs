//! Camera goldens per mode (GAME-12): where each rig puts the camera for a given shoulder point
//! and eye, how the aim fraction pulls it in, and how the sweep keeps it out of a wall. The
//! shoulder point itself, and its blend and swap, are gameplay's authoritative aim rig.

use euc_gameplay_camera::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, SceneQuery,
    ShapeRef,
};
use std::sync::Arc;

const DT: f32 = 1.0 / 60.0;

/// Open ground, or a wall whose face is at z = `wall_z` behind the pawn, running along x.
fn scene(wall_z: Option<f32>) -> (PhysicsWorld, Arc<SceneQuery>) {
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    if let Some(z) = wall_z {
        let body = physics
            .create_body(&BodyDesc::new(
                BodyKind::Static,
                WorldPos::ORIGIN.offset(Vec3::new(0.0, 1.5, z + 0.5)),
            ))
            .unwrap();
        physics
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 1.5, 0.5))),
            )
            .unwrap();
    }
    let query = physics.query();
    (physics, query)
}

/// The default rig's hip shoulder point and eye for a pawn at the origin looking down -Z.
fn pose(aim: f32) -> CameraPose {
    CameraPose {
        shoulder: WorldPos::ORIGIN.offset(Vec3::new(0.55, 1.6, 0.0)),
        eye: WorldPos::ORIGIN.offset(Vec3::new(0.0, 1.65, 0.0)),
        yaw: 0.0,
        pitch: 0.0,
        aim,
    }
}

fn aiming_rig() -> CameraRig {
    let mut rig = CameraRig::default();
    rig.params.aim = Some(AimParams::default());
    rig
}

fn rel(v: &CameraView) -> Vec3 {
    v.position.relative_to(WorldPos::ORIGIN)
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-4
}

#[test]
fn goldens_per_mode() {
    let (_p, q) = scene(None);
    let f = QueryFilter::default();
    // Yaw 0 looks down -Z: the camera sits behind the shoulder (+Z).
    let goldens: [(&str, CameraRig, f32, Vec3, f32); 6] = [
        (
            "hip",
            CameraRig::default(),
            0.0,
            Vec3::new(0.55, 1.6, 3.2),
            70.0,
        ),
        // Without aim params, the aim fraction changes nothing: existing games keep their camera.
        (
            "no aim params",
            CameraRig::default(),
            1.0,
            Vec3::new(0.55, 1.6, 3.2),
            70.0,
        ),
        ("aimed", aiming_rig(), 1.0, Vec3::new(0.55, 1.6, 1.4), 55.0),
        (
            "half aimed",
            aiming_rig(),
            0.5,
            Vec3::new(0.55, 1.6, 2.3),
            62.5,
        ),
        (
            "first person",
            CameraRig::first_person(),
            0.0,
            Vec3::new(0.0, 1.65, 0.0),
            70.0,
        ),
        (
            "first person aimed",
            CameraRig {
                mode: CameraMode::FirstPerson,
                ..aiming_rig()
            },
            1.0,
            Vec3::new(0.0, 1.65, 0.0),
            55.0,
        ),
    ];
    for (name, mut rig, aim, want, fov) in goldens {
        for _ in 0..3 {
            let v = rig.update(&q, &f, &pose(aim), DT);
            assert!(near(rel(&v), want), "{name}: {:?}", rel(&v));
            assert!((v.fov_deg - fov).abs() < 1e-4, "{name}: fov {}", v.fov_deg);
            assert_eq!(v.rotation, Quat::IDENTITY);
        }
    }
}

#[test]
fn the_camera_sits_on_the_aim_line() {
    // Whatever the look, the camera is behind the shoulder along the look, so the screen centre
    // is the line the shot converges on.
    let (_p, q) = scene(None);
    let mut rig = CameraRig::default();
    for (yaw, pitch) in [(0.7f32, 0.2f32), (-2.0, -0.4), (3.0, 0.6)] {
        let p = CameraPose {
            yaw,
            pitch,
            ..pose(0.0)
        };
        let v = rig.update(&q, &QueryFilter::default(), &p, DT);
        let look = v.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
        let back = p.shoulder.relative_to(v.position);
        assert!((back.length() - 3.2).abs() < 1e-4);
        assert!(
            (back.normalize_or_zero() - look).length() < 1e-4,
            "{yaw} {pitch}"
        );
    }
}

#[test]
fn walls_pull_the_camera_in_and_offsets_move_it() {
    let (_p, q) = scene(Some(2.0));
    let mut rig = CameraRig::default();
    let v = rig.update(&q, &QueryFilter::default(), &pose(0.0), DT);
    assert!(rel(&v).z < 2.0 - 0.19 && rel(&v).z > 1.0, "{:?}", rel(&v));
    // Layers the rig does not collide with let it through.
    rig.params.collision_layers = euc_physics::LayerMask::NONE;
    let v = rig.update(&q, &QueryFilter::default(), &pose(0.0), DT);
    assert!(near(rel(&v), Vec3::new(0.55, 1.6, 3.2)));
    let (_p, q) = scene(None);
    let mut rig = CameraRig {
        pivot_offset: Vec3::new(0.0, 1.0, -0.5),
        ..CameraRig::default()
    };
    let v = rig.update(&q, &QueryFilter::default(), &pose(0.0), DT);
    assert!(near(rel(&v), Vec3::new(0.55, 2.6, 2.7)), "{:?}", rel(&v));
}

#[test]
fn params_validate() {
    assert!(CameraParams::default().validate().is_ok());
    let mut p = CameraParams {
        aim: Some(AimParams::default()),
        ..CameraParams::default()
    };
    assert!(p.validate().is_ok());
    p.aim.as_mut().unwrap().fov_deg = 0.0;
    assert!(p.validate().is_err());
    let p = CameraParams {
        follow_distance: f32::NAN,
        ..CameraParams::default()
    };
    assert!(p.validate().is_err());
}

#[test]
fn rigs_round_trip_and_old_rigs_load() {
    let rig = aiming_rig();
    let text = serde_json::to_string(&rig).unwrap();
    assert_eq!(serde_json::from_str::<CameraRig>(&text).unwrap(), rig);
    // A rig saved before GAME-12 carried the shoulder in its params and no aim: it still loads.
    let mut old: serde_json::Value = serde_json::to_value(CameraRig::default()).unwrap();
    let params = old["params"].as_object_mut().unwrap();
    params.remove("aim");
    params.insert("shoulder_offset".into(), 0.55.into());
    params.insert("pivot_height".into(), 1.6.into());
    params.insert("crouch_drop".into(), 0.7.into());
    assert_eq!(
        serde_json::from_value::<CameraRig>(old).unwrap(),
        CameraRig::default()
    );
}

#[test]
fn no_time_holds_the_lag_and_a_cut_snaps() {
    let (_physics, query) = scene(None);
    let filter = QueryFilter::default();
    let mut rig = CameraRig::default();
    rig.params.rotation_lag = 0.1;
    rig.update(&query, &filter, &pose(0.0), DT);
    let turned = CameraPose {
        yaw: 1.0,
        pitch: 0.3,
        ..pose(0.0)
    };
    rig.update(&query, &filter, &turned, DT);
    let (yaw, pitch) = (rig.yaw, rig.pitch);
    assert!(yaw > 0.0 && yaw < 1.0, "{yaw}");
    for dt in [0.0, f32::NAN, -1.0] {
        let view = rig.update(&query, &filter, &turned, dt);
        assert_eq!((rig.yaw, rig.pitch), (yaw, pitch), "dt {dt}");
        assert!(view.rotation.w.is_finite() && view.position.0.x.is_finite());
    }
    // A cut snaps whatever the time.
    rig.started = false;
    rig.update(&query, &filter, &turned, 0.0);
    assert_eq!((rig.yaw, rig.pitch), (1.0, 0.3));
}
