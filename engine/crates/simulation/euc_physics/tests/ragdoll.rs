//! Ragdolls (PHYS-05): capsule bodies joined with limited ball joints, a pile of them settling,
//! and limits that hold.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn at(x: f32, y: f32, z: f32) -> Transform {
    Transform {
        translation: Vec3::new(x, y, z),
        ..Transform::IDENTITY
    }
}

/// A ten-bone humanoid standing at the origin: pelvis, spine, head, two arms, two legs of two
/// bones each (model space, no rotation at rest).
fn humanoid() -> RagdollDesc {
    let cone = |swing: f32, twist: f32| RagdollLimits::cone(Vec3::new(0.0, 1.0, 0.0), swing, twist);
    let down = Vec3::new(0.0, -0.4, 0.0);
    let bone = |name: &str,
                parent: Option<usize>,
                rest: Transform,
                to: Vec3,
                r: f32,
                mass: f32,
                limits| {
        RagdollBone {
            name: name.into(),
            parent,
            rest,
            from: Vec3::ZERO,
            to,
            radius: r,
            mass,
            limits,
        }
    };
    let knee = RagdollLimits {
        axis: Vec3::new(0.0, 1.0, 0.0),
        twist: [-0.05, 0.05],
        swing_y: [-0.05, 0.05],
        swing_z: [-0.05, 0.05],
    };
    RagdollDesc::new(vec![
        bone(
            "pelvis",
            None,
            at(0.0, 0.9, 0.0),
            Vec3::new(0.0, 0.15, 0.0),
            0.12,
            12.0,
            cone(0.0, 0.0),
        ),
        bone(
            "spine",
            Some(0),
            at(0.0, 1.1, 0.0),
            Vec3::new(0.0, 0.3, 0.0),
            0.12,
            15.0,
            cone(0.5, 0.4),
        ),
        bone(
            "head",
            Some(1),
            at(0.0, 1.55, 0.0),
            Vec3::new(0.0, 0.1, 0.0),
            0.1,
            5.0,
            cone(0.6, 0.8),
        ),
        bone(
            "arm_l",
            Some(1),
            at(0.25, 1.4, 0.0),
            Vec3::new(0.0, -0.5, 0.0),
            0.05,
            4.0,
            cone(1.2, 0.8),
        ),
        bone(
            "arm_r",
            Some(1),
            at(-0.25, 1.4, 0.0),
            Vec3::new(0.0, -0.5, 0.0),
            0.05,
            4.0,
            cone(1.2, 0.8),
        ),
        bone(
            "thigh_l",
            Some(0),
            at(0.1, 0.85, 0.0),
            down,
            0.07,
            8.0,
            cone(0.9, 0.3),
        ),
        bone(
            "calf_l",
            Some(5),
            at(0.1, 0.45, 0.0),
            Vec3::new(0.0, -0.35, 0.0),
            0.05,
            4.0,
            knee,
        ),
        bone(
            "thigh_r",
            Some(0),
            at(-0.1, 0.85, 0.0),
            down,
            0.07,
            8.0,
            cone(0.9, 0.3),
        ),
        bone(
            "calf_r",
            Some(7),
            at(-0.1, 0.45, 0.0),
            Vec3::new(0.0, -0.35, 0.0),
            0.05,
            4.0,
            knee,
        ),
    ])
}

/// The humanoid's rest pose placed at `(x, y, z)` and turned `yaw` about up.
fn placed(desc: &RagdollDesc, x: f64, y: f64, z: f64, yaw: f32) -> Vec<(WorldPos, Quat)> {
    let turn = Quat::from_axis_angle(Vec3::UP, yaw);
    desc.bones
        .iter()
        .map(|b| {
            let p = turn.rotate(b.rest.translation);
            (wp(x + p.x as f64, y + p.y as f64, z + p.z as f64), turn)
        })
        .collect()
}

fn world() -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let ground = world
        .create_body(&BodyDesc::fixed(wp(0.0, -0.5, 0.0)))
        .unwrap();
    world
        .attach_collider(
            ground,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0))),
        )
        .unwrap();
    world
}

#[test]
fn ragdoll_spawns_at_the_pose_with_its_velocities() {
    let mut world = world();
    let desc = humanoid();
    let poses = placed(&desc, 3.0, 0.5, -2.0, 0.7);
    let push = Vec3::new(2.0, 0.0, 1.0);
    let spin = Vec3::new(0.0, 1.5, 0.0);
    let velocities = vec![(push, spin); desc.bones.len()];
    let doll = world.spawn_ragdoll(&desc, &poses, &velocities).unwrap();
    assert_eq!(doll.bodies.len(), 9);
    assert_eq!(doll.joints.len(), 8);
    for (i, b) in doll.bodies.iter().enumerate() {
        let (p, r) = world.body_pose(*b).unwrap();
        assert!(p.relative_to(poses[i].0).length() < 1e-5);
        assert!((r.x - poses[i].1.x).abs() < 1e-6 && (r.w - poses[i].1.w).abs() < 1e-6);
        // The body's centre of mass, halfway along its capsule, moves with the bone's origin
        // plus the spin about it.
        let (v, w) = world.body_velocity(*b).unwrap();
        let bone = &desc.bones[i];
        let centre = poses[i].1.rotate((bone.from + bone.to) * 0.5);
        assert!((v - (push + spin.cross(centre))).length() < 1e-4, "{v:?}");
        assert!((w - spin).length() < 1e-5);
        assert!((world.mass(*b).unwrap() - desc.bones[i].mass).abs() < 1e-4);
    }
    assert_eq!(world.ragdoll_pose(&doll).unwrap().len(), 9);
    // Bad descriptions and mismatched poses leave nothing behind.
    let before = world.bodies().len();
    let mut bad = desc.clone();
    bad.bones[3].parent = Some(5);
    assert!(world.spawn_ragdoll(&bad, &poses, &[]).is_err());
    assert!(world.spawn_ragdoll(&desc, &poses[..4], &[]).is_err());
    let mut heavy = desc.clone();
    heavy.bones[2].mass = 0.0;
    assert!(world.spawn_ragdoll(&heavy, &poses, &[]).is_err());
    assert_eq!(world.bodies().len(), before);
    world.destroy_ragdoll(&doll);
    assert!(doll.bodies.iter().all(|b| !world.contains_body(*b)));
}

#[test]
fn ragdoll_pile_settles() {
    let mut world = world();
    let jobs = JobSystem::new(0);
    let desc = humanoid();
    let mut dolls = Vec::new();
    for i in 0..20 {
        let (col, layer) = (i % 5, i / 5);
        let x = (col as f64 - 2.0) * 0.6;
        let poses = placed(
            &desc,
            x,
            0.3 + layer as f64 * 1.0,
            (layer as f64 - 1.5) * 0.3,
            i as f32 * 1.3,
        );
        // Lying down: tip each one over so the pile is a heap, not a row of standing dolls.
        let tip = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2);
        let centre = poses[0].0;
        let lying: Vec<(WorldPos, Quat)> = poses
            .iter()
            .map(|(p, r)| {
                let rel = p.relative_to(centre);
                let q = Quat {
                    x: tip.w * r.x + tip.x * r.w + tip.y * r.z - tip.z * r.y,
                    y: tip.w * r.y - tip.x * r.z + tip.y * r.w + tip.z * r.x,
                    z: tip.w * r.z + tip.x * r.y - tip.y * r.x + tip.z * r.w,
                    w: tip.w * r.w - tip.x * r.x - tip.y * r.y - tip.z * r.z,
                };
                (centre.offset(tip.rotate(rel)), q)
            })
            .collect();
        dolls.push(world.spawn_ragdoll(&desc, &lying, &[]).unwrap());
    }
    let mut settled_at = None;
    for tick in 0..(8.0 / DT) as usize {
        world.step(&jobs, DT);
        if dolls.iter().all(|d| world.ragdoll_asleep(d)) {
            settled_at = Some(tick as f64 * DT);
            break;
        }
    }
    let settled = settled_at.expect("the pile is still moving after 8 s");
    assert!(settled < 8.0, "{settled}");
    eprintln!("ragdoll pile asleep after {settled:.2} s");
    for d in &dolls {
        for (b, bone) in d.bodies.iter().zip(&desc.bones) {
            let (p, _) = world.body_pose(*b).unwrap();
            assert!(p.0.y > -0.05, "{} sank to {}", bone.name, p.0.y);
            assert!(p.0.y < 3.0, "{} is floating at {}", bone.name, p.0.y);
        }
        // The joints held: every child is still where its parent says it hangs.
        for (i, bone) in desc.bones.iter().enumerate().skip(1) {
            let parent = bone.parent.unwrap();
            let (pp, pr) = world.body_pose(d.bodies[parent]).unwrap();
            let (cp, _) = world.body_pose(d.bodies[i]).unwrap();
            let offset = bone.rest.translation - desc.bones[parent].rest.translation;
            let want = pp.offset(pr.rotate(offset));
            let gap = cp.relative_to(want).length();
            assert!(gap < 0.02, "{} is {gap} m from its joint", bone.name);
        }
    }
}

#[test]
fn ragdoll_joint_limits_hold() {
    // A thigh and a stiff knee hung from a fixed pelvis, the calf kicked hard sideways.
    let mut world = world();
    let jobs = JobSystem::new(0);
    let full = humanoid();
    let mut desc = RagdollDesc::new(vec![
        full.bones[0].clone(),
        full.bones[5].clone(),
        full.bones[6].clone(),
    ]);
    desc.bones[1].parent = Some(0);
    desc.bones[2].parent = Some(1);
    let poses = placed(&desc, 0.0, 2.0, 0.0, 0.0);
    let doll = world.spawn_ragdoll(&desc, &poses, &[]).unwrap();
    world
        .create_joint(&JointDesc {
            frame_b: at(0.0, 2.9, 0.0),
            ..JointDesc::new(doll.bodies[0], None, JointKind::Fixed)
        })
        .unwrap();
    world
        .set_velocity(
            doll.bodies[2],
            Vec3::new(0.0, 0.0, 6.0),
            Vec3::new(20.0, 0.0, 0.0),
        )
        .unwrap();
    let mut worst: f32 = 0.0;
    for _ in 0..120 {
        world.step(&jobs, DT);
        let (_, thigh) = world.body_pose(doll.bodies[1]).unwrap();
        let (_, calf) = world.body_pose(doll.bodies[2]).unwrap();
        // The knee's bend is the angle between the two bones' down axes.
        let a = thigh.rotate(Vec3::new(0.0, -1.0, 0.0));
        let b = calf.rotate(Vec3::new(0.0, -1.0, 0.0));
        worst = worst.max(a.dot(b).clamp(-1.0, 1.0).acos());
    }
    // Limits of 0.05 rad: soft constraints may overshoot a little under a hard kick.
    assert!(worst < 0.15, "the knee bent {worst} rad");
}
