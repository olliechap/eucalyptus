//! FABRIK chains (ANIM-09): a chain of any length reaches a model-space target.

use euc_animation::fixture::biped_with_arms;
use euc_animation::*;
use euc_asset_pipeline::ir::{JointIr, SkeletonIr, Transform as IrTransform};
use euc_math::{Transform, Vec3};

/// A straight chain of `n` joints, 0.25 m apart up +Y, under a root at the origin.
fn tail(n: usize) -> Skeleton {
    let joints: Vec<JointIr> = (0..n)
        .map(|i| JointIr {
            name: format!("j{i}"),
            parent: i.checked_sub(1).map(|p| p as u32),
            rest: IrTransform {
                translation: [0.0, if i == 0 { 0.0 } else { 0.25 }, 0.0],
                ..IrTransform::IDENTITY
            },
            node: i as u32,
        })
        .collect();
    let inverse_bind = (0..n)
        .map(|i| {
            let mut m = IrTransform::IDENTITY.to_matrix();
            m[3] = [0.0, -0.25 * i as f32, 0.0, 1.0];
            m
        })
        .collect();
    Skeleton::from_ir(&SkeletonIr {
        name: "tail".into(),
        joints,
        inverse_bind,
    })
    .unwrap()
}

fn model(pose: &Pose, skel: &Skeleton) -> Vec<Transform> {
    let mut out = vec![Transform::IDENTITY; skel.len()];
    pose.model_transforms(skel, &mut out);
    out
}

fn bone_lengths(pose: &Pose, skel: &Skeleton, chain: &[u16]) -> Vec<f32> {
    let m = model(pose, skel);
    chain
        .windows(2)
        .map(|w| (m[w[1] as usize].translation - m[w[0] as usize].translation).length())
        .collect()
}

#[test]
fn fabrik_reaches_target_within_1mm() {
    let skel = tail(5);
    let ik = FabrikIk::new(&skel, 0, 4).unwrap();
    assert_eq!(ik.chain(), &[0, 1, 2, 3, 4]);
    for target in [
        Vec3::new(0.4, 0.6, 0.1),
        Vec3::new(-0.3, 0.2, 0.5),
        Vec3::new(0.0, 0.5, -0.6),
        Vec3::new(0.7, 0.1, 0.0),
    ] {
        let mut pose = Pose::rest(&skel);
        let report = ik.solve(&mut pose, &skel, target).unwrap();
        let tip = model(&pose, &skel)[4].translation;
        assert!(
            (tip - target).length() < 1e-3,
            "{target:?}: tip {tip:?}, {report:?}"
        );
        assert!(report.iterations <= ik.max_iters);
        assert_eq!(pose.flags[0], BoneFlag::Ik);
    }
}

#[test]
fn fabrik_keeps_bone_lengths() {
    let skel = tail(6);
    let ik = FabrikIk::new(&skel, 0, 5).unwrap();
    let mut pose = Pose::rest(&skel);
    let before = bone_lengths(&pose, &skel, ik.chain());
    ik.solve(&mut pose, &skel, Vec3::new(0.5, 0.4, 0.3))
        .unwrap();
    let after = bone_lengths(&pose, &skel, ik.chain());
    for (a, b) in before.iter().zip(&after) {
        assert!((a - b).abs() < 1e-5, "{before:?} vs {after:?}");
    }
}

#[test]
fn fabrik_straightens_toward_an_unreachable_target() {
    let skel = tail(4);
    let ik = FabrikIk::new(&skel, 0, 3).unwrap();
    let mut pose = Pose::rest(&skel);
    let target = Vec3::new(3.0, 0.0, 0.0);
    let report = ik.solve(&mut pose, &skel, target).unwrap();
    assert!(!report.reached);
    let m = model(&pose, &skel);
    for (j, t) in m.iter().enumerate().take(4).skip(1) {
        let p = t.translation;
        assert!(
            (p - Vec3::new(0.25 * j as f32, 0.0, 0.0)).length() < 1e-5,
            "joint {j} at {p:?}"
        );
    }
    assert!((report.error_m - 2.25).abs() < 1e-4);
}

#[test]
fn fabrik_pole_picks_the_bend_side() {
    let skel = tail(4);
    let mut ik = FabrikIk::new(&skel, 0, 3).unwrap();
    // A target straight up and close: the chain must fold, and the pole says which way.
    let target = Vec3::new(0.0, 0.45, 0.0);
    for side in [1.0f32, -1.0] {
        ik.pole = Some(Vec3::new(0.0, 0.3, side));
        let mut pose = Pose::rest(&skel);
        let report = ik.solve(&mut pose, &skel, target).unwrap();
        assert!(report.error_m < 1e-3, "{report:?}");
        let m = model(&pose, &skel);
        for (j, t) in m.iter().enumerate().take(3).skip(1) {
            assert!(
                t.translation.z * side > 0.01,
                "side {side}: joint {j} at {:?}",
                t.translation
            );
        }
        let lengths = bone_lengths(&pose, &skel, ik.chain());
        assert!(lengths.iter().all(|l| (l - 0.25).abs() < 1e-5));
    }
}

#[test]
fn fabrik_weight_zero_leaves_the_pose() {
    let skel = tail(4);
    let mut ik = FabrikIk::new(&skel, 0, 3).unwrap();
    ik.weight = 0.0;
    let mut pose = Pose::rest(&skel);
    let rest = pose.hash();
    ik.solve(&mut pose, &skel, Vec3::new(0.3, 0.3, 0.0))
        .unwrap();
    assert_eq!(pose.hash(), rest);
    // Half weight aims half way from the animated tip.
    ik.weight = 0.5;
    let target = Vec3::new(0.5, 0.25, 0.0);
    ik.solve(&mut pose, &skel, target).unwrap();
    let tip = model(&pose, &skel)[3].translation;
    let want = Vec3::new(0.0, 0.75, 0.0).lerp(target, 0.5);
    assert!((tip - want).length() < 1e-3, "{tip:?}");
}

#[test]
fn fabrik_refuses_bad_chains() {
    let skel = Skeleton::from_ir(&biped_with_arms()).unwrap();
    // Not under the root.
    assert!(FabrikIk::from_names(&skel, "upperarm_l", "hand_r").is_err());
    // One joint.
    assert!(FabrikIk::from_names(&skel, "hand_l", "hand_l").is_err());
    assert!(FabrikIk::from_names(&skel, "nope", "hand_l").is_err());
    // Too long.
    let long = tail(MAX_FABRIK_JOINTS + 1);
    assert!(FabrikIk::new(&long, 0, MAX_FABRIK_JOINTS as u16).is_err());
    assert!(FabrikIk::new(&long, 0, MAX_FABRIK_JOINTS as u16 - 1).is_ok());
    // A non-finite target.
    let ik = FabrikIk::from_names(&skel, "spine", "hand_l").unwrap();
    assert_eq!(ik.chain().len(), 4);
    let mut pose = Pose::rest(&skel);
    assert!(ik
        .solve(&mut pose, &skel, Vec3::new(f32::NAN, 0.0, 0.0))
        .is_err());
}

#[test]
fn fabrik_arm_from_the_spine_reaches_and_repeats_bit_for_bit() {
    let skel = Skeleton::from_ir(&biped_with_arms()).unwrap();
    let ik = FabrikIk::from_names(&skel, "spine", "hand_l").unwrap();
    let target = Vec3::new(0.5, 1.2, 0.35);
    let run = || {
        let mut pose = Pose::rest(&skel);
        let report = ik.solve(&mut pose, &skel, target).unwrap();
        (pose.hash(), report)
    };
    let (hash, report) = run();
    assert!(report.reached, "{report:?}");
    assert_eq!(run(), (hash, report));
}
