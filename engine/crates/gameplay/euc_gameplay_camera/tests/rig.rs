//! Camera goldens per mode (GAME-12): where each rig puts the camera over open ground, how
//! aiming and a shoulder swap blend, and how the sweep keeps the rig out of a wall.

use euc_gameplay_camera::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, SceneQuery,
    ShapeRef,
};
use std::sync::Arc;

const DT: f32 = 1.0 / 60.0;

/// Open ground, or a wall whose face is at x = `wall_x`, running along z.
fn scene(wall_x: Option<f32>) -> (PhysicsWorld, Arc<SceneQuery>) {
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    if let Some(x) = wall_x {
        let body = physics
            .create_body(&BodyDesc::new(
                BodyKind::Static,
                WorldPos::ORIGIN.offset(Vec3::new(x + 0.5, 1.5, 0.0)),
            ))
            .unwrap();
        physics
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 1.5, 20.0))),
            )
            .unwrap();
    }
    let query = physics.query();
    (physics, query)
}

fn aiming_rig() -> CameraRig {
    let mut rig = CameraRig::default();
    rig.params.aim = Some(AimParams::default());
    rig
}

fn step(rig: &mut CameraRig, q: &SceneQuery, yaw: f32, aiming: bool) -> CameraView {
    rig.update(
        q,
        &QueryFilter::default(),
        WorldPos::ORIGIN,
        yaw,
        0.0,
        false,
        aiming,
        DT,
    )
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
    // Yaw 0 looks down -Z: the camera sits behind (+Z) and right (+X).
    let goldens: [(&str, CameraRig, bool, Vec3, f32); 6] = [
        (
            "hip",
            CameraRig::default(),
            false,
            Vec3::new(0.55, 1.6, 3.2),
            70.0,
        ),
        // Without an aiming rig, aiming changes nothing: existing games keep their camera.
        (
            "no aim rig",
            CameraRig::default(),
            true,
            Vec3::new(0.55, 1.6, 3.2),
            70.0,
        ),
        ("aimed", aiming_rig(), true, Vec3::new(0.7, 1.6, 1.4), 55.0),
        (
            "left shoulder",
            CameraRig {
                shoulder: Shoulder::Left,
                ..CameraRig::default()
            },
            false,
            Vec3::new(-0.55, 1.6, 3.2),
            70.0,
        ),
        (
            "first person",
            CameraRig::first_person(),
            false,
            Vec3::new(0.0, 1.65, 0.0),
            70.0,
        ),
        (
            "first person aimed",
            CameraRig {
                mode: CameraMode::FirstPerson,
                ..aiming_rig()
            },
            true,
            Vec3::new(0.0, 1.65, 0.0),
            55.0,
        ),
    ];
    for (name, mut rig, aiming, want, fov) in goldens {
        // The first update snaps; later ones hold still.
        for _ in 0..3 {
            let v = step(&mut rig, &q, 0.0, aiming);
            assert!(near(rel(&v), want), "{name}: {:?}", rel(&v));
            assert!((v.fov_deg - fov).abs() < 1e-4, "{name}: fov {}", v.fov_deg);
            assert_eq!(v.rotation, Quat::IDENTITY);
        }
    }
}

#[test]
fn aiming_blends_in_and_out() {
    let (_p, q) = scene(None);
    let mut rig = aiming_rig();
    let hip = rel(&step(&mut rig, &q, 0.0, false));
    // 0.12 s at 60 Hz: in over about seven ticks, closer each tick, and fully in after.
    let mut last = hip.z;
    let mut ticks = 0;
    loop {
        let v = step(&mut rig, &q, 0.0, true);
        ticks += 1;
        let z = rel(&v).z;
        assert!(z <= last + 1e-6, "tick {ticks}: {z} after {last}");
        last = z;
        if near(rel(&v), Vec3::new(0.7, 1.6, 1.4)) {
            break;
        }
        assert!(ticks < 20);
    }
    assert!((7..=8).contains(&ticks), "{ticks} ticks");
    // Out again over the same time, ending exactly at the hip.
    for _ in 0..8 {
        step(&mut rig, &q, 0.0, false);
    }
    assert!(near(rel(&step(&mut rig, &q, 0.0, false)), hip));
    // A zero blend time snaps.
    rig.params.aim = Some(AimParams {
        blend_s: 0.0,
        ..AimParams::default()
    });
    assert!(near(
        rel(&step(&mut rig, &q, 0.0, true)),
        Vec3::new(0.7, 1.6, 1.4)
    ));
}

#[test]
fn shoulder_swap_moves_across_and_back() {
    let (_p, q) = scene(None);
    let mut rig = CameraRig::default();
    step(&mut rig, &q, 0.0, false);
    rig.swap_shoulder();
    let mut xs = Vec::new();
    for _ in 0..12 {
        xs.push(rel(&step(&mut rig, &q, 0.0, false)).x);
    }
    // 0.15 s: nine ticks from right to left, crossing the middle on the way.
    assert!(xs.windows(2).all(|w| w[1] <= w[0] + 1e-6), "{xs:?}");
    assert!(
        (xs[8] + 0.55).abs() < 1e-4 && (xs[7] + 0.55).abs() > 1e-3,
        "{xs:?}"
    );
    assert!(xs.iter().any(|x| x.abs() < 0.2));
    rig.swap_shoulder();
    for _ in 0..9 {
        step(&mut rig, &q, 0.0, false);
    }
    assert!(near(
        rel(&step(&mut rig, &q, 0.0, false)),
        Vec3::new(0.55, 1.6, 3.2)
    ));
}

#[test]
fn walls_pull_the_aimed_and_swapped_rig_in() {
    // A wall 0.4 m to the right: the shoulder offset stops short of it.
    let (_p, q) = scene(Some(0.4));
    let mut rig = aiming_rig();
    let v = step(&mut rig, &q, 0.0, true);
    let x = rel(&v).x;
    assert!(x < 0.4 - 0.19 && x > 0.0, "{x}");
    // Over the left shoulder the wall is behind the pawn's back, so the rig is free.
    rig.params.aim.as_mut().unwrap().blend_s = 0.0;
    rig.params.shoulder_swap_s = 0.0;
    rig.swap_shoulder();
    let v = step(&mut rig, &q, 0.0, true);
    assert!(near(rel(&v), Vec3::new(-0.7, 1.6, 1.4)), "{:?}", rel(&v));
    // Yaw +pi/2 looks down -X, which puts the wall behind the camera: the sweep stops it there.
    let mut rig = aiming_rig();
    let v = step(&mut rig, &q, std::f32::consts::FRAC_PI_2, false);
    assert!(rel(&v).x < 0.4 - 0.19, "{:?}", rel(&v));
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
    p.aim = Some(AimParams {
        blend_s: -1.0,
        ..AimParams::default()
    });
    assert!(p.validate().is_err());
    let p = CameraParams {
        shoulder_swap_s: f32::NAN,
        ..CameraParams::default()
    };
    assert!(p.validate().is_err());
}

#[test]
fn rigs_round_trip_and_old_rigs_load() {
    let mut rig = aiming_rig();
    rig.swap_shoulder();
    let text = serde_json::to_string(&rig).unwrap();
    assert_eq!(serde_json::from_str::<CameraRig>(&text).unwrap(), rig);
    // A rig saved before the aiming fields loads at the right shoulder, not aiming, with no
    // aiming rig.
    let mut old: serde_json::Value = serde_json::to_value(CameraRig::default()).unwrap();
    let map = old.as_object_mut().unwrap();
    for key in ["shoulder", "side", "aim_blend"] {
        map.remove(key);
    }
    let params = map["params"].as_object_mut().unwrap();
    params.remove("aim");
    params.remove("shoulder_swap_s");
    assert_eq!(
        serde_json::from_value::<CameraRig>(old).unwrap(),
        CameraRig::default()
    );
}
