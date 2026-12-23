//! Files that hold only joints and clips (ANIM-27): a skeleton built from the nodes, and clips
//! matched by joint name to a skeleton from another file.

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::*;
use euc_asset_pipeline::ir::{NodeIr, SceneIr, SkeletonIr, Transform};
use euc_asset_pipeline::{compress_clip, encode_base64, import_gltf_scene, AnimSettings};
use euc_math::Vec3;

fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
    (a - b).length() < eps
}

/// A glTF with an armature node a metre up, a hip and two legs, and one clip that turns the
/// legs a quarter turn about X over a second. No mesh and no skin.
fn walk_only() -> SceneIr {
    let mut bin = Vec::new();
    for v in [0.0f32, 1.0] {
        bin.extend(v.to_le_bytes());
    }
    for v in [0.0f32, 0.0, 0.0, 1.0, 0.70710677, 0.0, 0.0, 0.70710677] {
        bin.extend(v.to_le_bytes());
    }
    let json = format!(
        r#"{{"asset": {{"version": "2.0"}}, "scene": 0, "scenes": [{{"nodes": [3, 5]}}],
  "nodes": [
    {{"name": "leg_l", "translation": [0.1, 0, 0]}},
    {{"name": "leg_r", "translation": [-0.1, 0, 0]}},
    {{"name": "hips", "children": [0, 1], "translation": [0, 0.5, 0]}},
    {{"name": "Armature", "children": [2, 4], "translation": [0, 1, 0]}},
    {{"name": "marker"}},
    {{"name": "Camera", "translation": [0, 0, 9]}}
  ],
  "animations": [{{"name": "walk",
    "channels": [{{"sampler": 0, "target": {{"node": 0, "path": "rotation"}}}},
                 {{"sampler": 0, "target": {{"node": 1, "path": "rotation"}}}}],
    "samplers": [{{"input": 0, "output": 1}}]}}],
  "accessors": [
    {{"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [1]}},
    {{"bufferView": 1, "componentType": 5126, "count": 2, "type": "VEC4"}}],
  "bufferViews": [{{"buffer": 0, "byteLength": 8}}, {{"buffer": 0, "byteOffset": 8, "byteLength": 32}}],
  "buffers": [{{"byteLength": 40, "uri": "data:application/octet-stream;base64,{}"}}]}}"#,
        encode_base64(&bin)
    );
    import_gltf_scene("anims/walk.gltf", json.as_bytes(), &mut |p| {
        panic!("unexpected read {p}")
    })
    .unwrap()
}

/// A scene whose nodes are `skeleton`'s joints in reverse order, with a node of its own first.
fn reversed(skeleton: &SkeletonIr) -> SceneIr {
    let n = skeleton.joints.len() as u32;
    let node = |name: &str, transform, parent| NodeIr {
        name: name.into(),
        parent,
        children: Vec::new(),
        transform,
        mesh: None,
        skin: None,
    };
    let mut nodes = vec![node("extra", Transform::IDENTITY, None)];
    for joint in skeleton.joints.iter().rev() {
        nodes.push(node(&joint.name, joint.rest, joint.parent.map(|p| n - p)));
    }
    SceneIr {
        name: "reversed".into(),
        nodes,
        ..SceneIr::default()
    }
}

#[test]
fn a_file_with_only_joints_and_clips_gives_a_skeleton() {
    let scene = walk_only();
    assert!(scene.skins.is_empty() && scene.meshes.is_empty());
    let skeleton = Skeleton::from_scene(&scene, 0).unwrap();
    // The hips hold both moved legs; the armature above them is the origin, as with a skin.
    assert_eq!(skeleton.names, ["hips", "leg_l", "leg_r"]);
    assert_eq!(skeleton.parents, [-1, 0, 0]);
    assert!(close(
        skeleton.origin.translation,
        Vec3::new(0.0, 1.0, 0.0),
        1e-6
    ));
    // The rest pose is the bind pose: the inverse binds undo it.
    let mut model = vec![Mat3x4::IDENTITY; 3];
    Pose::rest(&skeleton).model_matrices(&skeleton, &mut model);
    for (m, inverse) in model.iter().zip(&skeleton.inverse_bind) {
        let p = Vec3::new(0.3, -0.7, 0.2);
        assert!(close(m.mul(inverse).transform_point(p), p, 1e-5));
    }
    let clip = AnimClip::from_ir(&scene.animations[0], &skeleton).unwrap();
    assert_eq!((clip.track_count(), clip.skipped_tracks), (2, 0));

    // Only skin 0 of a file with none, and only when a clip moves something.
    assert!(Skeleton::from_scene(&scene, 1).is_err());
    let mut still = scene;
    still.animations.clear();
    let error = Skeleton::from_scene(&still, 0).unwrap_err().to_string();
    assert!(error.contains("no skin"), "{error}");
}

#[test]
fn parts_moved_in_separate_trees_keep_their_whole_trees() {
    let mut scene = walk_only();
    let camera = scene.nodes.iter().position(|n| n.name == "Camera").unwrap();
    scene.animations[0].channels[0].node = camera as u32;
    let skeleton = Skeleton::from_nodes(&scene).unwrap();
    let mut names = skeleton.names.clone();
    names.sort();
    assert_eq!(
        names,
        ["Armature", "Camera", "hips", "leg_l", "leg_r", "marker"]
    );
    assert_eq!(skeleton.parents.iter().filter(|p| **p < 0).count(), 2);
}

#[test]
fn a_clip_file_plays_on_another_files_skeleton_by_joint_name() {
    let ir = biped();
    let character = Skeleton::from_ir(&ir).unwrap();
    let cycle = biped_cycle("run", 1.0, 0.6, 1.5);
    let own = AnimClip::from_ir(&cycle, &character).unwrap();

    // The same clip in a file whose nodes are numbered differently, on fewer joints.
    let mut file = reversed(&ir);
    let mut moved = cycle.clone();
    for channel in &mut moved.channels {
        channel.node = ir.joints.len() as u32 - channel.node;
    }
    let head = character.find("head").unwrap();
    file.nodes[ir.joints.len() - head as usize].name = "top".into();
    file.animations.push(moved);
    let other = AnimClip::from_scene(&file, "run", &character).unwrap();
    assert_eq!(other.skipped_tracks, 0);
    // Compressed clips, as a package holds them, match the same way.
    let packed = compress_clip(&file.animations[0], &AnimSettings::default()).unwrap();
    let matched = character.matched_to(&file).unwrap();
    assert_eq!(matched.hash, character.hash);
    assert_eq!(matched.nodes[head as usize], NO_NODE);
    let cooked = AnimClip::from_compressed(&packed, &matched).unwrap();

    let (mut a, mut b, mut c) = (
        Pose::rest(&character),
        Pose::rest(&character),
        Pose::rest(&character),
    );
    for t in [0.0, 0.21, 0.5, 0.83, 1.0] {
        own.sample(&character, t, &mut a).unwrap();
        other.sample(&character, t, &mut b).unwrap();
        cooked.sample(&character, t, &mut c).unwrap();
        assert_eq!(a.hash(), b.hash(), "at {t} s");
        for j in 0..character.len() {
            assert!(
                close(a.translation[j], c.translation[j], 1e-2),
                "{j} at {t} s"
            );
            assert!(
                a.rotation[j].dot(c.rotation[j]).abs() > 0.9999,
                "{j} at {t} s"
            );
        }
    }
}

#[test]
fn a_clip_file_that_does_not_fit_says_why() {
    let character = Skeleton::from_ir(&biped()).unwrap();
    let mut scene = walk_only();
    let error = |scene: &SceneIr, clip: &str| {
        let made = AnimClip::from_scene(scene, clip, &character);
        made.unwrap_err().to_string()
    };
    assert!(error(&scene, "walk").contains("no node named"));
    assert!(error(&scene, "jump").contains("it has: walk"));
    // A shared name on a node the clip does not move is not enough.
    let marker = scene.nodes.iter().position(|n| n.name == "marker").unwrap();
    scene.nodes[marker].name = "head".into();
    assert!(error(&scene, "walk").contains("moves no joint"));
    // Two nodes of one name: the one the clip moves.
    let leg = scene.nodes.iter().position(|n| n.name == "leg_l").unwrap();
    scene.nodes[leg].name = "head".into();
    let clip = AnimClip::from_scene(&scene, "walk", &character).unwrap();
    assert_eq!((clip.track_count(), clip.skipped_tracks), (1, 1));
}
