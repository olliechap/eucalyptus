//! A nine-body humanoid ragdoll, shared by the ragdoll tests.

use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

pub fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

pub fn at(x: f32, y: f32, z: f32) -> Transform {
    Transform {
        translation: Vec3::new(x, y, z),
        ..Transform::IDENTITY
    }
}

/// A nine-bone humanoid standing at the origin: pelvis, spine, head, two arms, two legs of two
/// bones each (model space, no rotation at rest).
pub fn humanoid() -> RagdollDesc {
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
pub fn placed(desc: &RagdollDesc, x: f64, y: f64, z: f64, yaw: f32) -> Vec<(WorldPos, Quat)> {
    let turn = Quat::from_axis_angle(Vec3::UP, yaw);
    desc.bones
        .iter()
        .map(|b| {
            let p = turn.rotate(b.rest.translation);
            (wp(x + p.x as f64, y + p.y as f64, z + p.z as f64), turn)
        })
        .collect()
}
