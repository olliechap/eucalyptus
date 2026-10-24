//! Ragdolls from skeletons (PHYS-05): a profile bound to the fixture biped, spawned from a
//! walking pose with its velocities, and read back into a pose.

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::*;
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, PhysicsWorldDesc};

const PROFILE: &str = r#"(bones: [
    (joint: "pelvis", end: Joint("spine"), radius: 0.12, mass: 12.0, swing: 0.0, twist: 0.0),
    (joint: "spine", end: Joint("head"), radius: 0.12, mass: 15.0),
    (joint: "head", end: Offset((0.0, 0.2, 0.0)), radius: 0.1, mass: 5.0),
    (joint: "thigh_l", end: Joint("calf_l"), radius: 0.07, mass: 8.0, swing: 0.9),
    (joint: "calf_l", end: Joint("foot_l"), radius: 0.05, mass: 4.0, swing: 0.05, twist: 0.05),
    (joint: "thigh_r", end: Joint("calf_r"), radius: 0.07, mass: 8.0, swing: 0.9),
    (joint: "calf_r", end: Joint("foot_r"), radius: 0.05, mass: 4.0, swing: 0.05, twist: 0.05),
])"#;

const DT: f32 = 1.0 / 60.0;

fn walk_pose(skeleton: &Skeleton, t: f32) -> Pose {
    let walk = AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), skeleton).unwrap();
    let mut pose = Pose::rest(skeleton);
    walk.sample(skeleton, t, &mut pose).unwrap();
    pose
}

fn placement(z: f64) -> Placement {
    Placement::new(
        WorldPos(DVec3::new(4.0, 0.0, z)),
        Quat::from_axis_angle(Vec3::UP, 0.6),
    )
}

#[test]
fn ragdoll_matches_pose_at_spawn() {
    let skeleton = Skeleton::from_ir(&biped()).unwrap();
    let rig = RagdollRig::new(&RagdollProfile::from_ron(PROFILE).unwrap(), &skeleton).unwrap();
    assert_eq!(rig.desc.bones.len(), 7);
    assert_eq!(
        rig.desc.bones[3].parent,
        Some(0),
        "the thigh hangs from the pelvis"
    );
    // A walking pose, moving forward at 1.5 m/s.
    let (now, before) = (walk_pose(&skeleton, 0.3), walk_pose(&skeleton, 0.3 - DT));
    let (here, there) = (placement(1.5 * DT as f64), placement(0.0));
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let doll = rig
        .spawn(
            &mut world,
            &skeleton,
            &now,
            here,
            Some((&before, there)),
            DT,
        )
        .unwrap();
    // Each body sits exactly on its joint.
    let mut model = vec![euc_math::Transform::IDENTITY; skeleton.len()];
    now.model_transforms(&skeleton, &mut model);
    for (b, j) in doll.bodies.iter().zip(&rig.joints) {
        let (p, r) = world.body_pose(*b).unwrap();
        let want = here.to_world(model[*j as usize].translation);
        assert!(
            p.relative_to(want).length() < 1e-5,
            "{}",
            skeleton.names[*j as usize]
        );
        let up = r.rotate(Vec3::UP);
        let want_up = here
            .rotation
            .rotate(model[*j as usize].rotation.rotate(Vec3::UP));
        assert!((up - want_up).length() < 1e-5);
    }
    // Velocities: the pelvis carries the walk forward; a swinging thigh turns about X.
    let (v, _) = world.body_velocity(doll.bodies[0]).unwrap();
    assert!(
        (v.dot(Vec3::new(0.0, 0.0, 1.0)) - 1.5).abs() < 1e-3,
        "{v:?}"
    );
    let (_, w) = world.body_velocity(doll.bodies[3]).unwrap();
    assert!(w.length() > 0.5, "{w:?}");
    // One tick on, with no gravity, the bodies are where the animation goes next.
    let jobs = JobSystem::new(0);
    world.step(&jobs, f64::from(DT));
    let next = walk_pose(&skeleton, 0.3 + DT);
    let ahead = placement(2.0 * 1.5 * DT as f64);
    let (expect, _) = rig.spawn_state(&skeleton, &next, ahead, None, DT).unwrap();
    for (b, (p, _)) in doll.bodies.iter().zip(&expect) {
        let (got, _) = world.body_pose(*b).unwrap();
        assert!(got.relative_to(*p).length() < 0.01);
    }
    // Read back at spawn: the pose comes back joint for joint.
    let bodies = rig.spawn_state(&skeleton, &now, here, None, DT).unwrap().0;
    let mut back = Pose::rest(&skeleton);
    rig.write_pose(&skeleton, &bodies, here, &mut back).unwrap();
    for j in rig.joints.iter().map(|j| *j as usize) {
        let (a, b) = (now.rotation[j], back.rotation[j]);
        let dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
        assert!(dot.abs() > 1.0 - 1e-5, "{}", skeleton.names[j]);
        assert!((now.translation[j] - back.translation[j]).length() < 1e-5);
        assert_eq!(back.flags[j], BoneFlag::Physics);
    }
    let foot = skeleton.find("foot_l").unwrap() as usize;
    assert_ne!(back.flags[foot], BoneFlag::Physics);
}

#[test]
fn bad_profiles_are_refused() {
    let skeleton = Skeleton::from_ir(&biped()).unwrap();
    for (from, to) in [
        ("joint: \"spine\", end", "joint: \"chest\", end"),
        ("joint: \"thigh_r\"", "joint: \"thigh_l\""),
        ("radius: 0.1,", "radius: 0.0,"),
        ("end: Joint(\"head\")", "end: Joint(\"hat\")"),
        (
            "swing: 0.9),\n    (joint: \"calf_r\"",
            "swing: -1.0),\n    (joint: \"calf_r\"",
        ),
    ] {
        let text = PROFILE.replace(from, to);
        assert_ne!(text, PROFILE, "{from}");
        let profile = RagdollProfile::from_ron(&text).unwrap();
        assert!(RagdollRig::new(&profile, &skeleton).is_err(), "{to}");
    }
    // The root must come first.
    let mut profile = RagdollProfile::from_ron(PROFILE).unwrap();
    profile.bones.swap(0, 3);
    assert!(RagdollRig::new(&profile, &skeleton).is_err());
    let profile = RagdollProfile::from_ron(PROFILE).unwrap();
    assert_eq!(
        RagdollProfile::from_ron(&profile.to_ron().unwrap()).unwrap(),
        profile
    );
    // Poses of another skeleton are refused.
    let rig = RagdollRig::new(&profile, &skeleton).unwrap();
    let other = Skeleton::from_ir(&euc_animation::fixture::two_bone()).unwrap();
    let pose = Pose::rest(&other);
    assert!(rig
        .spawn_state(&skeleton, &pose, Placement::default(), None, DT)
        .is_err());
}
