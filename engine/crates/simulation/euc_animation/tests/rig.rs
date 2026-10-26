//! Sockets and the retarget map (ANIM-05): socket transforms on an animated pose, and clips
//! baked from one biped onto another.

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::*;
use euc_asset_pipeline::ir::SkeletonIr;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};

const BIPED_RIG: &str = r#"(
    sockets: [
        (name: "visor", joint: "head", translation: (0.0, 0.1, 0.2)),
        (name: "grip", joint: "spine", rotation: (0.0, 0.7071068, 0.0, 0.7071068)),
    ],
    humanoid: {
        "root": "root", "hips": "pelvis", "spine": "spine", "head": "head",
        "upper_leg_l": "thigh_l", "lower_leg_l": "calf_l", "foot_l": "foot_l",
        "upper_leg_r": "thigh_r", "lower_leg_r": "calf_r", "foot_r": "foot_r",
    },
)"#;

fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
    (a - b).length() < eps
}

fn rigged(ir: &SkeletonIr, rig: &str) -> Skeleton {
    let mut s = Skeleton::from_ir(ir).unwrap();
    s.apply_rig(&SkeletonRig::from_ron(rig).unwrap()).unwrap();
    s
}

/// The biped with every joint renamed `mx_<name>` and every rest offset times `k`.
fn other_biped(k: f32) -> SkeletonIr {
    let mut ir = biped();
    ir.name = format!("other_biped_{k}");
    for j in &mut ir.joints {
        j.name = format!("mx_{}", j.name);
        for v in &mut j.rest.translation {
            *v *= k;
        }
    }
    ir
}

fn other_rig() -> String {
    let rig = SkeletonRig::from_ron(BIPED_RIG).unwrap();
    SkeletonRig {
        sockets: Vec::new(),
        humanoid: rig
            .humanoid
            .into_iter()
            .map(|(slot, joint)| (slot, format!("mx_{joint}")))
            .collect(),
    }
    .to_ron()
    .unwrap()
}

#[test]
fn socket_world_transform() {
    let skeleton = rigged(&biped(), BIPED_RIG);
    let placement = Placement::new(
        WorldPos(DVec3::new(10.0, 0.0, 5.0)),
        Quat::from_axis_angle(Vec3::UP, std::f32::consts::FRAC_PI_2),
    );
    let world = |pose: &Pose, name| {
        let (p, r) = skeleton.socket_world(name, pose, placement).unwrap();
        (p.relative_to(placement.position), r)
    };
    // At rest: the head is 1.6 m up; the visor 10 cm above it and 20 cm forward (+Z), which
    // the placement's quarter turn points along +X.
    let mut pose = Pose::rest(&skeleton);
    let (p, _) = world(&pose, "visor");
    assert!(close(p, Vec3::new(0.2, 1.7, 0.0), 1e-5), "{p:?}");
    // The spine pitched a quarter turn about X carries the head and the visor with it.
    let spine = skeleton.find("spine").unwrap() as usize;
    pose.rotation[spine] =
        Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2);
    let (p, r) = world(&pose, "visor");
    assert!(close(p, Vec3::new(0.6, 0.9, 0.0), 1e-5), "{p:?}");
    // Its forward (+Z) has pitched down to -Y.
    assert!(close(
        r.rotate(Vec3::new(0.0, 0.0, 1.0)),
        Vec3::new(0.0, -1.0, 0.0),
        1e-5
    ));
    // A socket's own rotation turns on top of its joint's.
    let mut model = vec![Transform::IDENTITY; skeleton.len()];
    Pose::rest(&skeleton).model_transforms(&skeleton, &mut model);
    let grip = skeleton.socket_model("grip", &model).unwrap();
    assert!(close(
        grip.rotation.rotate(Vec3::new(0.0, 0.0, 1.0)),
        Vec3::new(1.0, 0.0, 0.0),
        1e-5
    ));
    assert!(skeleton.socket_world("nowhere", &pose, placement).is_none());
}

#[test]
fn skeleton_rig_round_trips_and_refuses_bad_maps() {
    let rig = SkeletonRig::from_ron(BIPED_RIG).unwrap();
    assert_eq!(SkeletonRig::from_ron(&rig.to_ron().unwrap()).unwrap(), rig);
    let skeleton = rigged(&biped(), BIPED_RIG);
    assert_eq!(skeleton.sockets.len(), 2);
    assert_eq!(skeleton.humanoid.joint("hips"), skeleton.find("pelvis"));
    // Sockets and the map are not part of the skeleton's identity.
    assert_eq!(skeleton.hash, Skeleton::from_ir(&biped()).unwrap().hash);
    for bad in [
        BIPED_RIG.replace("joint: \"head\"", "joint: \"hat\""),
        BIPED_RIG.replace("\"spine\": \"spine\"", "\"spline\": \"spine\""),
        BIPED_RIG.replace("\"head\": \"head\"", "\"head\": \"spine\""),
        BIPED_RIG.replace("name: \"grip\"", "name: \"visor\""),
    ] {
        let mut s = Skeleton::from_ir(&biped()).unwrap();
        assert!(
            s.apply_rig(&SkeletonRig::from_ron(&bad).unwrap()).is_err(),
            "{bad}"
        );
        assert!(s.sockets.is_empty() && s.humanoid.is_empty());
    }
    assert!(SkeletonRig::from_ron("(sockets: [], humanoids: {})").is_err());
}

#[test]
fn retargeted_clip_matches_on_same_proportions() {
    let from = rigged(&biped(), BIPED_RIG);
    let to = rigged(&other_biped(1.0), &other_rig());
    let mut walk_ir = biped_cycle("walk", 1.0, 0.5, 1.2);
    // Morph weights belong to a mesh, not the skeleton: the bake carries them as they are.
    walk_ir
        .channels
        .push(euc_asset_pipeline::ir::AnimChannelIr {
            node: 40,
            path: euc_asset_pipeline::ir::AnimPath::Weights,
            interpolation: euc_asset_pipeline::ir::Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![0.0, 1.0],
            components: 1,
        });
    let walk = AnimClip::from_ir(&walk_ir, &from).unwrap();
    let retarget = Retarget::new(&from, &to).unwrap();
    assert!((retarget.scale - 1.0).abs() < 1e-6);
    let baked = walk.retarget(&retarget, &from, &to, 30.0).unwrap();
    let mut weight = [0.0f32];
    assert!(baked.sample_morph_weights(40, 0.25, &mut weight));
    assert_eq!(weight, [0.25]);
    assert_eq!(baked.skeleton, to.hash);
    assert_ne!(baked.skeleton, walk.skeleton);
    let (mut a, mut b) = (Pose::rest(&from), Pose::rest(&to));
    for i in 0..=20 {
        let t = i as f32 * 0.05;
        walk.sample(&from, t, &mut a).unwrap();
        baked.sample(&to, t, &mut b).unwrap();
        for (j, name) in from.names.iter().enumerate() {
            let k = to.find(&format!("mx_{name}")).unwrap() as usize;
            assert!(
                close(a.translation[j], b.translation[k], 1e-4),
                "{name} at {t}"
            );
            let dot = a.rotation[j].x * b.rotation[k].x
                + a.rotation[j].y * b.rotation[k].y
                + a.rotation[j].z * b.rotation[k].z
                + a.rotation[j].w * b.rotation[k].w;
            assert!(dot.abs() > 1.0 - 1e-5, "{name} at {t}");
        }
    }
    let (d0, d1) = (
        walk.root_delta(&from, 0.1, 0.6),
        baked.root_delta(&to, 0.1, 0.6),
    );
    assert!(close(d0.translation(), d1.translation(), 1e-4));
    // Baking is deterministic.
    assert_eq!(walk.retarget(&retarget, &from, &to, 30.0).unwrap(), baked);
}

#[test]
fn retarget_scales_by_hip_height_and_keeps_unmapped_joints_at_rest() {
    let from = rigged(&biped(), BIPED_RIG);
    let rig = other_rig().replace("\"spine\": \"mx_spine\",", "");
    let to = rigged(&other_biped(1.2), &rig);
    let retarget = Retarget::new(&from, &to).unwrap();
    assert!((retarget.scale - 1.2).abs() < 1e-5);
    let walk = AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 1.2), &from).unwrap();
    let baked = walk.retarget(&retarget, &from, &to, 60.0).unwrap();
    // Root travel grows with the legs; the swing angles do not.
    let (d0, d1) = (
        walk.root_delta(&from, 0.0, 0.5),
        baked.root_delta(&to, 0.0, 0.5),
    );
    assert!(close(d0.translation() * 1.2, d1.translation(), 1e-4));
    let (mut a, mut b) = (Pose::rest(&from), Pose::rest(&to));
    walk.sample(&from, 0.25, &mut a).unwrap();
    baked.sample(&to, 0.25, &mut b).unwrap();
    let thigh = (
        from.find("thigh_l").unwrap() as usize,
        to.find("mx_thigh_l").unwrap() as usize,
    );
    let q = (a.rotation[thigh.0], b.rotation[thigh.1]);
    assert!((q.0.x - q.1.x).abs() < 1e-4 && (q.0.w - q.1.w).abs() < 1e-4);
    // The unmapped spine keeps its rest pose, and its rest offset is the destination's.
    let spine = to.find("mx_spine").unwrap() as usize;
    assert_eq!(b.local(spine), to.bind_local[spine]);
    assert!(close(b.translation[spine], Vec3::new(0.0, 0.24, 0.0), 1e-6));
}

#[test]
fn retarget_refuses_mismatches() {
    let from = rigged(&biped(), BIPED_RIG);
    let to = rigged(&other_biped(1.0), &other_rig());
    let bare = Skeleton::from_ir(&other_biped(1.0)).unwrap();
    assert!(Retarget::new(&from, &bare).is_err());
    let retarget = Retarget::new(&from, &to).unwrap();
    // A clip made for the destination cannot be baked from the source.
    let theirs = AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &to).unwrap();
    assert!(theirs.retarget(&retarget, &from, &to, 30.0).is_err());
    let walk = AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &from).unwrap();
    assert!(walk.retarget(&retarget, &from, &to, 0.0).is_err());
    // Poses on the wrong skeleton are refused.
    let mut out = Pose::rest(&to);
    assert!(retarget
        .apply(&from, &to, &Pose::rest(&to), &mut out)
        .is_err());
}
