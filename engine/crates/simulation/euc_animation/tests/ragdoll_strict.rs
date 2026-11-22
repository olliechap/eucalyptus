//! PHYS-40: with strict maths on, a ragdoll's spawn velocities come out the same bits on every
//! OS. Its own test binary, since strict mode is process-wide.

use euc_animation::fixture::biped;
use euc_animation::*;
use euc_math::{DVec3, Quat, WorldPos};

const PROFILE: &str = r#"(bones: [
    (joint: "pelvis", end: Joint("spine"), radius: 0.12, mass: 12.0, swing: 0.0, twist: 0.0),
    (joint: "spine", end: Joint("head"), radius: 0.12, mass: 15.0),
    (joint: "head", end: Offset((0.0, 0.2, 0.0)), radius: 0.1, mass: 5.0),
    (joint: "thigh_l", end: Joint("calf_l"), radius: 0.07, mass: 8.0, swing: 0.9),
    (joint: "calf_l", end: Joint("foot_l"), radius: 0.05, mass: 4.0, swing: 0.05, twist: 0.05),
])"#;

/// A unit quaternion written as literals, so no platform maths makes the inputs.
fn q(x: f32, y: f32, z: f32, w: f32) -> Quat {
    let n = (x * x + y * y + z * z + w * w).sqrt();
    Quat {
        x: x / n,
        y: y / n,
        z: z / n,
        w: w / n,
    }
}

fn velocity_bits() -> Vec<u32> {
    let skeleton = Skeleton::from_ir(&biped()).unwrap();
    let rig = RagdollRig::new(&RagdollProfile::from_ron(PROFILE).unwrap(), &skeleton).unwrap();
    let before = Pose::rest(&skeleton);
    let mut now = Pose::rest(&skeleton);
    for (i, r) in now.rotation.iter_mut().enumerate() {
        let k = i as f32 * 0.01;
        *r = q(0.05 + k, -0.03, 0.02 + k, 1.0);
    }
    let turn = q(0.0, 0.29, 0.0, 0.96);
    let here = Placement::new(WorldPos(DVec3::new(4.0, 0.0, 0.025)), turn);
    let there = Placement::new(WorldPos(DVec3::new(4.0, 0.0, 0.0)), turn);
    let (_, velocities) = rig
        .spawn_state(&skeleton, &now, here, Some((&before, there)), 1.0 / 60.0)
        .unwrap();
    velocities
        .iter()
        .flat_map(|(l, a)| [l.x, l.y, l.z, a.x, a.y, a.z])
        .map(f32::to_bits)
        .collect()
}

#[test]
fn strict_spawn_velocities_are_golden_bits() {
    euc_math::det::set_strict(true);
    let bits = velocity_bits();
    let hash = bits
        .iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    println!("bits {bits:08x?}\nhash {hash:016x}");
    assert_eq!(bits.len(), 30);
    assert_eq!(hash, GOLDEN, "{bits:08x?}");
}

const GOLDEN: u64 = 0x646f_238d_2e29_682b;
