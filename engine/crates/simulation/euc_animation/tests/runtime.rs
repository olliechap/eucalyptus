//! Animation v1 runtime: sampling, graphs, notifies, root motion, IK, palette, determinism.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose, biped_with_balls, two_bone};
use euc_animation::*;
use euc_asset_pipeline::ir::{
    mat_mul, AnimChannelIr, AnimPath, AnimationIr, Interpolation, Transform as IrTransform,
};
use euc_asset_pipeline::{compress_clip, AnimSettings};
use euc_math::{DVec3, Quat, Rng, StreamId, Transform, Vec3, WorldPos};

const DT: f32 = 1.0 / 60.0;

fn skeleton(ir: &euc_asset_pipeline::SkeletonIr) -> Arc<Skeleton> {
    Arc::new(Skeleton::from_ir(ir).unwrap())
}

fn models(pose: &Pose, skeleton: &Skeleton) -> Vec<Transform> {
    let mut out = vec![Transform::IDENTITY; skeleton.len()];
    pose.model_transforms(skeleton, &mut out);
    out
}

fn close(a: Vec3, b: Vec3, tol: f32) -> bool {
    (a - b).length() <= tol
}

/// Angle of a rotation about +X (the fixture's leg axis).
fn x_angle(q: Quat) -> f32 {
    2.0 * q.x.atan2(q.w)
}

fn library(skeleton: &Skeleton, clips: Vec<AnimationIr>) -> BTreeMap<String, Arc<AnimClip>> {
    clips
        .iter()
        .map(|c| {
            (
                c.name.clone(),
                Arc::new(AnimClip::from_ir(c, skeleton).unwrap()),
            )
        })
        .collect()
}

fn bind(
    text: &str,
    skeleton: &Arc<Skeleton>,
    clips: &BTreeMap<String, Arc<AnimClip>>,
) -> Arc<BoundGraph> {
    AnimGraph::from_ron(text)
        .unwrap()
        .bind(Arc::clone(skeleton), |name| clips.get(name).cloned())
        .unwrap()
}

// ---------------------------------------------------------------- sampling

fn arm_clip(rotation: Interpolation, translation: Interpolation) -> AnimationIr {
    let half = std::f32::consts::FRAC_PI_4;
    let q90 = [0.0, 0.0, half.sin(), half.cos()];
    let channel =
        |node, path: AnimPath, interpolation, times: Vec<f32>, values: Vec<f32>| AnimChannelIr {
            node,
            path,
            interpolation,
            times,
            values,
            components: path.components() as u32,
        };
    let tip_values = match translation {
        // in-tangent, value, out-tangent per key; zero tangents.
        Interpolation::CubicSpline => vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0,
        ],
        _ => vec![0.0, 1.0, 0.0, 0.0, 2.0, 0.0],
    };
    AnimationIr {
        name: "arm".into(),
        duration: 1.0,
        channels: vec![
            channel(
                0,
                AnimPath::Rotation,
                rotation,
                vec![0.0, 1.0],
                [[0.0, 0.0, 0.0, 1.0], q90].concat(),
            ),
            channel(
                1,
                AnimPath::Translation,
                translation,
                vec![0.0, 1.0],
                tip_values,
            ),
            channel(
                1,
                AnimPath::Scale,
                Interpolation::Step,
                vec![0.0, 0.5],
                vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            ),
            // A morph-weight channel is kept apart from the pose; a channel on a node outside
            // the skin is skipped.
            channel(
                1,
                AnimPath::Weights,
                Interpolation::Linear,
                vec![0.0],
                vec![0.5],
            ),
            channel(
                7,
                AnimPath::Translation,
                Interpolation::Linear,
                vec![0.0],
                vec![1.0; 3],
            ),
        ],
    }
}

#[test]
fn sampling_matches_hand_computed_poses_on_two_bones() {
    let skel = skeleton(&two_bone());
    let clip = AnimClip::from_ir(
        &arm_clip(Interpolation::Linear, Interpolation::Linear),
        &skel,
    )
    .unwrap();
    assert_eq!(clip.skipped_tracks, 1);
    assert_eq!(clip.track_count(), 3);
    assert_eq!(clip.morph_nodes().collect::<Vec<_>>(), [(1, 1)]);
    let mut pose = Pose::default();
    for (t, scale) in [(0.25f32, 1.0f32), (0.75, 2.0)] {
        clip.sample(&skel, t, &mut pose).unwrap();
        let angle = std::f32::consts::FRAC_PI_2 * t;
        let want_rot = Quat::from_axis_angle(Vec3::Z, angle);
        let got = pose.rotation[0];
        let dot =
            (got.x * want_rot.x + got.y * want_rot.y + got.z * want_rot.z + got.w * want_rot.w)
                .abs();
        assert!(dot > 1.0 - 1e-6, "t {t}: slerp rotation {got:?}");
        let tip_y = 1.0 + t;
        assert!(close(pose.translation[1], Vec3::new(0.0, tip_y, 0.0), 1e-6));
        assert!(
            close(pose.scale[1], Vec3::new(scale, scale, scale), 1e-6),
            "step scale"
        );
        let m = models(&pose, &skel);
        let want = Vec3::new(-tip_y * angle.sin(), tip_y * angle.cos(), 0.0);
        assert!(
            close(m[1].translation, want, 1e-5),
            "t {t}: {:?}",
            m[1].translation
        );
        assert_eq!(pose.flags[1], BoneFlag::Animated);
    }
    // Times outside the clip clamp.
    clip.sample(&skel, 5.0, &mut pose).unwrap();
    assert!(close(pose.translation[1], Vec3::new(0.0, 2.0, 0.0), 1e-6));
    clip.sample(&skel, -1.0, &mut pose).unwrap();
    assert!(close(pose.translation[1], Vec3::new(0.0, 1.0, 0.0), 1e-6));

    // Step rotation holds the first key; cubic with zero tangents eases.
    let stepped = AnimClip::from_ir(
        &arm_clip(Interpolation::Step, Interpolation::CubicSpline),
        &skel,
    )
    .unwrap();
    stepped.sample(&skel, 0.25, &mut pose).unwrap();
    assert!((pose.rotation[0].w - 1.0).abs() < 1e-6);
    assert!(
        (pose.translation[1].y - 1.156_25).abs() < 1e-5,
        "{:?}",
        pose.translation[1]
    );
    stepped.sample(&skel, 0.5, &mut pose).unwrap();
    assert!((pose.translation[1].y - 1.5).abs() < 1e-5);

    // A clip for another skeleton is refused.
    let other = Skeleton::from_ir(&biped()).unwrap();
    assert!(matches!(
        clip.sample(&other, 0.0, &mut pose),
        Err(AnimError::SkeletonMismatch { .. })
    ));
}

/// Morph-target weights keyed in an imported clip come back out of the clip as keyed, between
/// keys as glTF interpolates them (CHAR-04).
#[test]
fn blendshape_weight_round_trip() {
    let skel = skeleton(&two_bone());
    let weights = |node, interpolation, times: Vec<f32>, values: Vec<f32>| AnimChannelIr {
        node,
        path: AnimPath::Weights,
        interpolation,
        times,
        values,
        components: 2,
    };
    let ir = AnimationIr {
        name: "face".into(),
        duration: 1.0,
        channels: vec![
            // Two targets on node 4: (0, 1) at 0 s and (1, 0.5) at 1 s.
            weights(
                4,
                Interpolation::Linear,
                vec![0.0, 1.0],
                vec![0.0, 1.0, 1.0, 0.5],
            ),
            // Two targets on node 2, stepped.
            weights(
                2,
                Interpolation::Step,
                vec![0.0, 0.5],
                vec![0.25, 0.75, 1.0, 1.0],
            ),
            // Cubic keys: in-tangent, value, out-tangent of both weights per key.
            weights(
                6,
                Interpolation::CubicSpline,
                vec![0.0, 1.0],
                vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0],
            ),
        ],
    };
    let clip = AnimClip::from_ir(&ir, &skel).unwrap();
    assert_eq!(clip.skipped_tracks, 0);
    assert_eq!(
        clip.morph_nodes().collect::<Vec<_>>(),
        [(2, 2), (4, 2), (6, 2)]
    );
    let mut out = [9.0f32; 3];
    for (t, want) in [
        (0.0, [0.0, 1.0]),
        (0.5, [0.5, 0.75]),
        (1.0, [1.0, 0.5]),
        (3.0, [1.0, 0.5]),
    ] {
        assert!(clip.sample_morph_weights(4, t, &mut out));
        assert_eq!(out[..2], want, "linear at {t}");
        assert_eq!(out[2], 9.0, "past the target count stays as it was");
    }
    assert!(clip.sample_morph_weights(2, 0.49, &mut out));
    assert_eq!(out[..2], [0.25, 0.75]);
    assert!(clip.sample_morph_weights(2, 0.5, &mut out));
    assert_eq!(out[..2], [1.0, 1.0]);
    // Zero tangents: smoothstep between the keys.
    assert!(clip.sample_morph_weights(6, 0.5, &mut out));
    assert!(
        (out[0] - 0.5).abs() < 1e-6 && (out[1] - 1.0).abs() < 1e-6,
        "{out:?}"
    );
    let mut one = [0.0f32];
    assert!(
        clip.sample_morph_weights(4, 1.0, &mut one),
        "a shorter slice takes the first weights"
    );
    assert_eq!(one, [1.0]);
    assert!(
        !clip.sample_morph_weights(3, 0.5, &mut out),
        "no weights for node 3"
    );

    // A retarget carries the weights over: `retargeted_clip_matches_on_same_proportions`.

    let mut bad = ir.clone();
    bad.channels[0].values.pop();
    assert!(
        AnimClip::from_ir(&bad, &skel).is_err(),
        "values that do not match the keys"
    );
    let mut twice = ir.clone();
    twice.channels[1].node = 4;
    assert!(
        AnimClip::from_ir(&twice, &skel).is_err(),
        "two channels on one node"
    );
    let mut nan = ir;
    nan.channels[2].values[4] = f32::NAN;
    assert!(
        AnimClip::from_ir(&nan, &skel).is_err(),
        "a non-finite weight"
    );
}

#[test]
fn compressed_clips_decode_like_the_pipeline_and_track_the_keys() {
    let skel = skeleton(&biped());
    let ir = biped_cycle("walk", 1.0, 0.6, 1.0);
    let keyed = AnimClip::from_ir(&ir, &skel).unwrap();
    let settings = AnimSettings::default();
    let packed = compress_clip(&ir, &settings).unwrap();
    let cooked = AnimClip::from_compressed(&packed, &skel).unwrap();
    assert!(cooked.is_compressed());
    assert_eq!(cooked.track_count(), keyed.track_count());
    let back = euc_asset_pipeline::CompressedClip::decode(&packed.encode()).unwrap();
    assert_eq!(AnimClip::from_compressed(&back, &skel).unwrap(), cooked);
    let (mut a, mut b) = (Pose::default(), Pose::default());
    for f in 0..packed.frame_count {
        let t = f as f32 / settings.sample_rate;
        cooked.sample(&skel, t, &mut a).unwrap();
        // The pipeline's own decode of the thigh track (node 2, rotation).
        let track = packed.tracks.iter().position(|t| t.node == 2).unwrap();
        let want = packed.frame(track, f);
        let got = a.rotation[2];
        for (x, y) in [got.x, got.y, got.z, got.w].iter().zip(&want) {
            assert!((x - y).abs() < 1e-6, "frame {f}");
        }
    }
    for i in 0..=100 {
        let t = i as f32 * 0.01;
        keyed.sample(&skel, t, &mut a).unwrap();
        cooked.sample(&skel, t, &mut b).unwrap();
        let (ma, mb) = (models(&a, &skel), models(&b, &skel));
        for j in 0..skel.len() {
            assert!(
                close(ma[j].translation, mb[j].translation, 5e-4),
                "joint {j} at {t}: {:?} vs {:?}",
                ma[j].translation,
                mb[j].translation
            );
        }
    }
    let mut long = ir.clone();
    long.duration = 61.0;
    assert!(AnimClip::from_ir(&long, &skel).is_err());
    assert!(AnimClip::cook(&long, &skel, &settings).is_err());
}

// ---------------------------------------------------------------- graphs

const CROSSFADE: &str = r#"(
    version: 1,
    name: "crossfade",
    parameters: [(name: "go", kind: Bool(false))],
    nodes: [
        (name: "a", node: Clip((clip: "a"))),
        (name: "b", node: Clip((clip: "b"))),
        (name: "m", node: Machine("m")),
    ],
    machines: [(
        name: "m",
        default: "a",
        states: [(name: "a", node: "a"), (name: "b", node: "b")],
        transitions: [
            (from: "a", to: "b", duration: 0.25, when: [IsTrue("go")]),
            (from: "b", to: "a", duration: 0.25, when: [IsFalse("go")]),
        ],
    )],
    root: "m",
)"#;

#[test]
fn crossfade_weights_rise_linearly_and_interruptions_do_not_pop() {
    let skel = skeleton(&biped());
    let clips = library(
        &skel,
        vec![
            biped_pose("a", 1.0, 0.0, 0.0),
            biped_pose("b", 1.0, 0.6, 0.0),
        ],
    );
    let graph = bind(CROSSFADE, &skel, &clips);
    let mut inst = AnimGraphInstance::new(graph);
    let mut pose = Pose::default();
    let mut notes = Vec::new();
    inst.evaluate(DT, &mut pose, &mut notes).unwrap();
    assert_eq!(inst.state_name("m"), Some("a"));
    assert_eq!(inst.crossfade_weight(0), 1.0);
    inst.set_bool("go", true).unwrap();
    for k in 1..=20 {
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        let want = (k as f32 * DT / 0.25).min(1.0);
        assert_eq!(inst.state_name("m"), Some("b"));
        assert!((inst.crossfade_weight(0) - want).abs() < 1e-5, "tick {k}");
        assert!(
            (x_angle(pose.rotation[2]) - 0.6 * want).abs() < 2e-3,
            "tick {k}"
        );
    }
    // Back to a, then interrupt half way with a return to b.
    inst.set_bool("go", false).unwrap();
    for _ in 0..7 {
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
    }
    let before = x_angle(pose.rotation[2]);
    assert!(before > 0.2 && before < 0.4, "{before}");
    inst.set_bool("go", true).unwrap();
    inst.evaluate(DT, &mut pose, &mut notes).unwrap();
    let after = x_angle(pose.rotation[2]);
    assert!((after - before).abs() < 0.05, "no pop: {before} -> {after}");
    for _ in 0..15 {
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
    }
    assert!((x_angle(pose.rotation[2]) - 0.6).abs() < 1e-4);
    assert_eq!(inst.crossfade_weight(0), 1.0);
}

const SPACES: &str = r#"(
    version: 1,
    name: "spaces",
    parameters: [
        (name: "x", kind: Float(0.0)),
        (name: "y", kind: Float(0.0)),
        (name: "speed", kind: Float(0.0)),
        (name: "two_d", kind: Float(1.0)),
    ],
    nodes: [
        (name: "sw", node: Clip((clip: "sw"))),
        (name: "se", node: Clip((clip: "se"))),
        (name: "nw", node: Clip((clip: "nw"))),
        (name: "ne", node: Clip((clip: "ne"))),
        (name: "plane", node: BlendSpace2D(x: "x", y: "y", points: [
            ((-1.0, -1.0), "sw"), ((1.0, -1.0), "se"), ((-1.0, 1.0), "nw"), ((1.0, 1.0), "ne"),
        ])),
        (name: "line", node: BlendSpace1D(param: "speed", points: [(2.0, "ne"), (0.0, "sw")])),
        (name: "root", node: Blend(a: "line", b: "plane", weight: Param("two_d"))),
    ],
    root: "root",
)"#;

#[test]
fn blend_spaces_hit_corners_exactly_and_average_at_the_centre() {
    let skel = skeleton(&biped());
    let angles = [("sw", 0.1), ("se", 0.2), ("nw", 0.3), ("ne", 0.4)];
    let clips = library(
        &skel,
        angles
            .iter()
            .map(|(n, a)| biped_pose(n, 1.0, *a, 0.0))
            .collect(),
    );
    let graph = bind(SPACES, &skel, &clips);
    let mut inst = AnimGraphInstance::new(graph);
    let mut pose = Pose::default();
    let mut notes = Vec::new();
    let mut at = |inst: &mut AnimGraphInstance, x: f32, y: f32| {
        inst.set_float("x", x).unwrap();
        inst.set_float("y", y).unwrap();
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        x_angle(pose.rotation[2])
    };
    for ((x, y), want) in [
        ((-1.0, -1.0), 0.1),
        ((1.0, -1.0), 0.2),
        ((-1.0, 1.0), 0.3),
        ((1.0, 1.0), 0.4),
    ] {
        assert!(
            (at(&mut inst, x, y) - want).abs() < 1e-5,
            "corner ({x}, {y})"
        );
    }
    assert!((at(&mut inst, 0.0, 0.0) - 0.25).abs() < 1e-3, "centre");
    // Half way along the south edge: only sw and se.
    assert!((at(&mut inst, 0.0, -1.0) - 0.15).abs() < 1e-3);
    // Far outside a corner: that corner alone.
    assert!((at(&mut inst, 9.0, 9.0) - 0.4).abs() < 1e-5);

    inst.set_float("two_d", 0.0).unwrap();
    for (speed, want) in [(-1.0, 0.1), (0.0, 0.1), (1.0, 0.25), (2.0, 0.4), (5.0, 0.4)] {
        inst.set_float("speed", speed).unwrap();
        let mut pose = Pose::default();
        inst.evaluate(DT, &mut pose, &mut Vec::new()).unwrap();
        assert!(
            (x_angle(pose.rotation[2]) - want).abs() < 2e-3,
            "speed {speed}"
        );
    }
}

#[test]
fn graphs_round_trip_and_bad_graphs_are_refused() {
    let skel = skeleton(&biped());
    let clips = library(
        &skel,
        vec![
            biped_pose("a", 1.0, 0.0, 0.0),
            biped_pose("b", 1.0, 0.6, 0.0),
        ],
    );
    let graph = AnimGraph::from_ron(CROSSFADE).unwrap();
    let text = graph.to_ron().unwrap();
    assert_eq!(AnimGraph::from_ron(&text).unwrap(), graph);
    let lookup = |name: &str| clips.get(name).cloned();
    let refused =
        |text: String| AnimGraph::from_ron(&text).and_then(|g| g.bind(Arc::clone(&skel), lookup));
    assert!(matches!(
        refused(CROSSFADE.replace("version: 1", "version: 9")),
        Err(AnimError::GraphVersion { found: 9, .. })
    ));
    assert!(refused(CROSSFADE.replace("to: \"b\", duration", "to: \"c\", duration")).is_err());
    assert!(refused(CROSSFADE.replace("(clip: \"b\")", "(clip: \"missing\")")).is_err());
    assert!(matches!(
        refused(CROSSFADE.replace("IsTrue(\"go\")", "Greater(\"go\", 1.0)")),
        Err(AnimError::ParamKind { .. })
    ));
    assert!(refused(CROSSFADE.replace("IsTrue(\"go\")", "IsTrue(\"nope\")")).is_err());
    // A machine whose state plays the machine itself is a cycle.
    assert!(
        refused(CROSSFADE.replace("(name: \"b\", node: \"b\")", "(name: \"b\", node: \"m\")"))
            .is_err()
    );
    assert!(refused("not ron".into()).is_err());
    // Another skeleton's clip.
    let two = Skeleton::from_ir(&two_bone()).unwrap();
    let foreign = Arc::new(
        AnimClip::from_ir(
            &arm_clip(Interpolation::Linear, Interpolation::Linear),
            &two,
        )
        .unwrap(),
    );
    let err = graph.bind(Arc::clone(&skel), |_| Some(Arc::clone(&foreign)));
    assert!(matches!(err, Err(AnimError::SkeletonMismatch { .. })));
    // Parameters are typed.
    let bound = graph.bind(Arc::clone(&skel), lookup).unwrap();
    let mut inst = AnimGraphInstance::new(bound);
    assert!(inst.set_float("go", 1.0).is_err());
    assert!(inst.set_bool("nope", true).is_err());
    assert!(inst.set_bool("go", true).is_ok());
}

const EASED: &str = r#"(
    version: 1,
    name: "eased",
    parameters: [
        (name: "speed", kind: Float(0.0), ease_s: 0.1),
        (name: "grab", kind: Bool(false)),
    ],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "run", node: Clip((clip: "run"))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (2.0, "run")])),
        (name: "hold", node: Clip((clip: "idle"))),
        (name: "m", node: Machine("m")),
    ],
    machines: [(
        name: "m",
        default: "moves",
        states: [(name: "moves", node: "moves"), (name: "hold", node: "hold")],
        transitions: [
            (from: "moves", to: "hold", duration: 0.25, when: [IsTrue("grab")]),
            (from: "hold", to: "moves", duration: 0.25, when: [IsFalse("grab"), Less("speed", 0.5)]),
        ],
    )],
    root: "m",
)"#;

#[test]
fn an_eased_parameter_slows_a_stride_that_fades_out_instead_of_snapping_it() {
    let skel = skeleton(&biped());
    let clips = library(
        &skel,
        vec![
            biped_pose("idle", 1.0, 0.0, 0.0),
            biped_pose("run", 1.0, 0.6, 0.0),
        ],
    );
    // The same graph with the parameter read as set.
    let plain = EASED.replace(", ease_s: 0.1", "");
    let grab_drop = |text: &str| {
        let mut inst = AnimGraphInstance::new(bind(text, &skel, &clips));
        let mut pose = Pose::default();
        let mut notes = Vec::new();
        inst.set_float("speed", 2.0).unwrap();
        for _ in 0..90 {
            inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        }
        let running = x_angle(pose.rotation[2]);
        // A grab zeroes the speed and leaves the run in one tick.
        inst.set_float("speed", 0.0).unwrap();
        inst.set_bool("grab", true).unwrap();
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        assert_eq!(inst.state_name("m"), Some("hold"));
        (running, running - x_angle(pose.rotation[2]), inst)
    };
    let (running, eased_drop, inst) = grab_drop(EASED);
    assert!((running - 0.6).abs() < 1e-3, "{running}");
    // The fading run slows over the ease; read as set it is an idle at once.
    let k = 1.0 - (-DT / 0.1f32).exp();
    let left = 2.0 * (1.0 - k);
    assert!((inst.read_float("speed").unwrap() - left).abs() < 1e-5);
    assert_eq!(inst.param("speed"), Some(ParamValue::Float(0.0)));
    let want = 0.6 - 0.6 * (left / 2.0) * (1.0 - DT / 0.25);
    assert!((eased_drop - want).abs() < 3e-3, "{eased_drop} vs {want}");
    let (_, plain_drop, plain_inst) = grab_drop(&plain);
    assert!(plain_drop > 0.55, "{plain_drop}");
    assert_eq!(plain_inst.read_float("speed"), Some(0.0));

    // Conditions read the eased value too: the way back waits for it to fall under 0.5.
    let mut inst = inst;
    let mut pose = Pose::default();
    inst.set_bool("grab", false).unwrap();
    let mut ticks = 0;
    while inst.state_name("m") == Some("hold") {
        inst.evaluate(DT, &mut pose, &mut Vec::new()).unwrap();
        ticks += 1;
        assert!(ticks < 60);
    }
    // 2 e^(-t / 0.1) < 0.5 from t = 0.139 s: the ninth tick, one already spent.
    assert_eq!(ticks, 8);

    // With dt 0 nothing moves, and a parameter that is not a float cannot ease.
    let mut fresh = AnimGraphInstance::new(bind(EASED, &skel, &clips));
    fresh.set_float("speed", 2.0).unwrap();
    fresh.evaluate(0.0, &mut pose, &mut Vec::new()).unwrap();
    assert_eq!(fresh.read_float("speed"), Some(0.0));
    assert_eq!(fresh.read_float("grab"), None);
    let lookup = |name: &str| clips.get(name).cloned();
    let refused = |text: String| {
        AnimGraph::from_ron(&text)
            .unwrap()
            .bind(Arc::clone(&skel), lookup)
            .is_err()
    };
    assert!(refused(
        EASED.replace("Bool(false))", "Bool(false), ease_s: 0.2)")
    ));
    assert!(refused(EASED.replace("ease_s: 0.1", "ease_s: -0.1")));
    // Only an eased parameter writes its time.
    let graph = AnimGraph::from_ron(EASED).unwrap();
    assert_eq!(graph.parameters[0].ease_s, 0.1);
    let text = graph.to_ron().unwrap();
    assert_eq!(text.matches("ease_s").count(), 1);
    assert_eq!(AnimGraph::from_ron(&text).unwrap(), graph);
}

// ---------------------------------------------------------------- notifies

const STEPS: &str = r#"(
    version: 1,
    name: "steps",
    parameters: [(name: "speed", kind: Float(1.0)), (name: "done", kind: Event)],
    nodes: [
        (name: "walk", node: Clip((
            clip: "walk",
            speed_sync: Some((param: "speed", authored_speed: 1.0)),
            notifies: [(time: 0.0, kind: Cue("start")), (time: 0.3, kind: Footstep("foot_l"))],
        ))),
        (name: "act", node: Clip((
            clip: "act",
            looping: false,
            notifies: [(time: 0.5, kind: ActionFinished("reload"))],
        ))),
        (name: "m", node: Machine("m")),
    ],
    machines: [(
        name: "m",
        default: "walk",
        states: [(name: "walk", node: "walk"), (name: "act", node: "act")],
        transitions: [
            (from: "walk", to: "act", when: [Event("done")]),
            (from: "act", to: "walk", when: [Finished]),
        ],
    )],
    root: "m",
)"#;

#[test]
fn notifies_fire_once_per_loop_through_rate_changes() {
    let skel = skeleton(&biped());
    let clips = library(
        &skel,
        vec![
            biped_cycle("walk", 1.0, 0.5, 0.0),
            biped_pose("act", 0.5, 0.2, 0.2),
        ],
    );
    let graph = bind(STEPS, &skel, &clips);
    let mut inst = AnimGraphInstance::new(Arc::clone(&graph));
    let mut rng = Rng::stream(7, StreamId::from_name("notify-test"));
    let mut pose = Pose::default();
    let mut notes = Vec::new();
    let mut clip_time = 0.0f64;
    let foot_l = skel.find("foot_l").unwrap();
    for tick in 0..2000 {
        let dt = 0.001 + rng.f32() * 0.12;
        // Change the rate mid-state every so often.
        let speed = if tick % 300 < 150 {
            1.0
        } else {
            0.25 + rng.f32() * 2.5
        };
        inst.set_float("speed", speed).unwrap();
        inst.evaluate(dt, &mut pose, &mut notes).unwrap();
        clip_time += (dt * speed) as f64;
    }
    let steps = notes
        .iter()
        .filter(|n| **n == AnimNotify::Footstep { bone: foot_l })
        .count();
    let starts = notes
        .iter()
        .filter(|n| {
            **n == AnimNotify::Generic {
                id: AnimNotify::cue_id("start"),
            }
        })
        .count();
    // Markers at 0.3 and at 0 (which fires on the very first tick too).
    let want_steps = ((clip_time - 0.3).floor() + 1.0) as usize;
    let want_starts = (clip_time.floor() + 1.0) as usize;
    assert!(
        steps.abs_diff(want_steps) <= 1 && starts.abs_diff(want_starts) <= 1,
        "steps {steps} vs {want_steps}, starts {starts} vs {want_starts} over {clip_time} s"
    );

    // A one-shot action fires its end marker once, then the machine returns to walking.
    let mut inst = AnimGraphInstance::new(graph);
    inst.fire("done").unwrap();
    let mut notes = Vec::new();
    for _ in 0..120 {
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
    }
    let finished = notes
        .iter()
        .filter(|n| matches!(n, AnimNotify::ActionFinished { tag } if *tag == AnimTag::from_name("reload")))
        .count();
    assert_eq!(finished, 1);
    assert_eq!(inst.state_name("m"), Some("walk"));
}

#[test]
fn crossing_counts_match_the_closed_form() {
    let markers = [
        ClipNotify {
            time_s: 0.0,
            notify: AnimNotify::Generic { id: 1 },
        },
        ClipNotify {
            time_s: 0.5,
            notify: AnimNotify::Generic { id: 2 },
        },
    ];
    let count = |from: f32, adv: f32, looping: bool| {
        let mut out = Vec::new();
        notifies_crossed(&markers, 1.0, from, adv, looping, &mut out);
        out
    };
    assert_eq!(count(0.4, 0.2, true), vec![AnimNotify::Generic { id: 2 }]);
    assert_eq!(count(0.9, 0.2, true), vec![AnimNotify::Generic { id: 1 }]);
    assert_eq!(count(0.5, 0.0, true), vec![]);
    assert_eq!(count(0.4, 2.2, true).len(), 5);
    assert_eq!(count(0.4, 2.2, false), vec![AnimNotify::Generic { id: 2 }]);
    assert_eq!(
        count(-1e-6, 0.1, false),
        vec![AnimNotify::Generic { id: 1 }]
    );
}

// ---------------------------------------------------------------- root motion

const ROOTED: &str = r#"(
    version: 1,
    name: "rooted",
    nodes: [(name: "walk", node: Clip((clip: "walk", root_motion: true)))],
    root: "walk",
)"#;

#[test]
fn root_motion_is_extracted_and_the_root_stays_on_the_capsule() {
    let skel = skeleton(&biped());
    let clips = library(&skel, vec![biped_cycle("walk", 1.0, 0.4, 1.2)]);
    let graph = bind(ROOTED, &skel, &clips);
    let mut inst = AnimGraphInstance::new(Arc::clone(&graph));
    let mut pose = Pose::default();
    let mut notes = Vec::new();
    let mut total = RootMotionDelta::default();
    for _ in 0..150 {
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        total = total.then(&inst.root_motion());
        assert!(close(pose.translation[0], Vec3::ZERO, 1e-6), "root held");
    }
    // 2.5 loops of 1.2 m.
    let moved = total.translation();
    assert!((moved.z - 3.0).abs() < 1e-3, "{moved:?}");
    assert!(moved.x.abs() < 1e-6 && moved.y.abs() < 1e-6 && total.yaw_rad.abs() < 1e-6);

    // A closed loop gives the authored displacement.
    let clip = &clips["walk"];
    let d = clip.root_delta(&skel, 0.0, 1.0);
    assert!((d.translation_m[2] - 1.2).abs() < 1e-3);
    let wrapped = clip.root_delta_span(&skel, 0.75, 0.5, true);
    assert!((wrapped.translation_m[2] - 0.6).abs() < 1e-3);

    // With root motion off the root animates and no delta is published.
    let mut inst = AnimGraphInstance::new(graph);
    inst.root_motion_enabled = false;
    for _ in 0..30 {
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        assert_eq!(inst.root_motion(), RootMotionDelta::default());
    }
    assert!(
        (pose.translation[0].z - 0.6).abs() < 1e-3,
        "{:?}",
        pose.translation[0]
    );
}

// ---------------------------------------------------------------- IK

#[test]
fn two_bone_ik_reaches_reachable_targets_and_clamps_the_rest() {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    let chain = [
        skel.find("thigh_l").unwrap(),
        skel.find("calf_l").unwrap(),
        skel.find("foot_l").unwrap(),
    ];
    let ctx = IkCtx {
        skeleton: &skel,
        ground: &[],
    };
    let goal = |target| IkGoal {
        chain,
        target,
        pole: Vec3::Z,
        weight: 1.0,
    };
    let lengths = |pose: &Pose| {
        let m = models(pose, &skel);
        let p = |j: u16| m[j as usize].translation;
        (
            (p(chain[1]) - p(chain[0])).length(),
            (p(chain[2]) - p(chain[1])).length(),
        )
    };
    for target in [
        Vec3::new(0.1, 0.25, 0.2),
        Vec3::new(0.3, 0.4, -0.1),
        Vec3::new(0.1, 0.6, 0.3),
    ] {
        let mut pose = Pose::rest(&skel);
        TwoBoneIk.solve(&mut pose, &goal(target), &ctx).unwrap();
        let end = models(&pose, &skel)[chain[2] as usize].translation;
        assert!(close(end, target, 1e-3), "{target:?}: reached {end:?}");
        let (a, b) = lengths(&pose);
        assert!((a - 0.4).abs() < 1e-4 && (b - 0.4).abs() < 1e-4);
        assert_eq!(pose.flags[chain[0] as usize], BoneFlag::Ik);
    }
    // A straight rest leg bends its knee toward the pole.
    let mut pose = Pose::rest(&skel);
    TwoBoneIk
        .solve(&mut pose, &goal(Vec3::new(0.1, 0.35, 0.0)), &ctx)
        .unwrap();
    assert!(models(&pose, &skel)[chain[1] as usize].translation.z > 0.05);

    // Out of reach: the leg straightens toward the target, stopping just short.
    let hip = Vec3::new(0.1, 0.85, 0.0);
    let far = Vec3::new(0.1, -1.0, 0.4);
    let mut pose = Pose::rest(&skel);
    TwoBoneIk.solve(&mut pose, &goal(far), &ctx).unwrap();
    let end = models(&pose, &skel)[chain[2] as usize].translation;
    let want = hip + (far - hip).normalize_or_zero() * 0.8;
    assert!(close(end, want, 1e-3), "clamped at {end:?}, want {want:?}");
    // Bad input is an error, not a panic.
    assert!(TwoBoneIk
        .solve(&mut pose, &goal(Vec3::new(f32::NAN, 0.0, 0.0)), &ctx)
        .is_err());
    let wrong = IkGoal {
        chain: [chain[0], chain[2], chain[1]],
        ..goal(far)
    };
    assert!(TwoBoneIk.solve(&mut pose, &wrong, &ctx).is_err());
}

#[test]
fn foot_ik_plants_feet_on_uneven_ground_and_drops_the_pelvis() {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    let mut ik = FootIk::from_names(
        &skel,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .unwrap();
    ik.settings.follow_speed = 0.0;
    let mut pose = Pose::rest(&skel);
    let up = Vec3::UP;
    let ground = [
        Some(GroundHit {
            height: 0.1,
            normal: up,
        }),
        Some(GroundHit {
            height: -0.1,
            normal: up,
        }),
    ];
    let report = ik
        .solve(&mut pose, &skel, Placement::default(), &ground, DT)
        .unwrap();
    assert!((report.pelvis_offset + 0.1).abs() < 1e-6);
    let m = models(&pose, &skel);
    let at = |name: &str| m[skel.find(name).unwrap() as usize].translation;
    assert!((at("pelvis").y - 0.8).abs() < 1e-5);
    assert!(
        close(at("foot_l"), Vec3::new(0.1, 0.15, 0.0), 1e-3),
        "{:?}",
        at("foot_l")
    );
    assert!(
        close(at("foot_r"), Vec3::new(-0.1, -0.05, 0.0), 1e-3),
        "{:?}",
        at("foot_r")
    );
    // Feet keep their model-space rotation on flat normals.
    let foot = m[skel.find("foot_l").unwrap() as usize].rotation;
    assert!(foot.w.abs() > 1.0 - 1e-5);

    // No hits: nothing moves. Smoothing moves offsets at follow_speed.
    let mut pose = Pose::rest(&skel);
    let mut ik2 = ik.clone();
    ik2.offsets = [0.0; 3];
    ik2.solve(&mut pose, &skel, Placement::default(), &[None, None], DT)
        .unwrap();
    assert_eq!(pose, Pose::rest(&skel), "no ground, no change");
    ik2.settings.follow_speed = 1.2;
    let r = ik2
        .solve(
            &mut Pose::rest(&skel),
            &skel,
            Placement::default(),
            &ground,
            0.05,
        )
        .unwrap();
    assert!((r.foot_offsets[0] - 0.06).abs() < 1e-6 && (r.pelvis_offset + 0.06).abs() < 1e-6);
    assert!(FootIk::from_names(
        &skel,
        "pelvis",
        ["thigh_l", "foot_l", "calf_l"],
        ["thigh_r", "calf_r", "foot_r"]
    )
    .is_err());
}

/// The biped's foot rig with the balls of its feet.
fn feet_rig(skel: &Skeleton) -> FootIk {
    FootIk::from_names(
        skel,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .unwrap()
    .with_balls(skel, ["ball_l", "ball_r"])
    .unwrap()
}

const FLAT: [Option<GroundHit>; 2] = [
    Some(GroundHit {
        height: 0.0,
        normal: Vec3::UP,
    }),
    Some(GroundHit {
        height: 0.0,
        normal: Vec3::UP,
    }),
];

#[test]
fn the_sole_clamp_lifts_a_toe_or_a_heel_out_of_the_ground() {
    let skel = Skeleton::from_ir(&biped_with_balls()).unwrap();
    let joint = |n: &str| skel.find(n).unwrap() as usize;
    // The left foot points its toe 0.4 rad down, putting the ball 4.3 cm into the ground; the
    // right foot is flat, its ankle 5 cm up.
    let toe_down = || {
        let mut pose = Pose::rest(&skel);
        pose.rotation[joint("foot_l")] = Quat::from_axis_angle(Vec3::X, 0.4);
        pose
    };
    let at = |pose: &Pose, n: &str| models(pose, &skel)[joint(n)].translation;
    let ball_before = at(&toe_down(), "ball_l");
    assert!(ball_before.y < -0.04, "{ball_before:?}");

    // Off by default: the clip's height over the ground, toe in it.
    let mut ik = feet_rig(&skel);
    let mut pose = toe_down();
    ik.solve(&mut pose, &skel, Placement::default(), &FLAT, DT)
        .unwrap();
    assert!(close(at(&pose, "ball_l"), ball_before, 1e-5));

    // On, snapping: the ball on the ground and the ankle at least 7 cm up.
    ik.settings.sole = Some(SoleClamp {
        lift_speed: 0.0,
        ..SoleClamp::default()
    });
    let mut pose = toe_down();
    let report = ik
        .solve(&mut pose, &skel, Placement::default(), &FLAT, DT)
        .unwrap();
    assert!(
        at(&pose, "ball_l").y.abs() < 1e-3,
        "{:?}",
        at(&pose, "ball_l")
    );
    assert!((report.lifts[0] + ball_before.y).abs() < 1e-3);
    assert!(
        (at(&pose, "foot_r").y - 0.07).abs() < 1e-3,
        "the heel under the ankle"
    );
    assert!((report.lifts[1] - 0.02).abs() < 1e-3);
    // The foot keeps its turn: the ball is where the toe-down foot puts it over the ankle.
    let lifted = at(&pose, "ball_l") - at(&pose, "foot_l");
    assert!(close(lifted, ball_before - Vec3::new(0.1, 0.05, 0.0), 1e-3));

    // A lift follows at its speed, no further than its most, and only over ground found.
    ik.settings.sole = Some(SoleClamp {
        lift_speed: 1.2,
        max_lift: 0.03,
        ..SoleClamp::default()
    });
    ik.lifts = [0.0; 2];
    let r = ik
        .solve(&mut toe_down(), &skel, Placement::default(), &FLAT, 0.01)
        .unwrap();
    assert!((r.lifts[0] - 0.012).abs() < 1e-6, "{:?}", r.lifts);
    for _ in 0..10 {
        ik.solve(&mut toe_down(), &skel, Placement::default(), &FLAT, 0.01)
            .unwrap();
    }
    assert!((ik.lifts[0] - 0.03).abs() < 1e-6, "{:?}", ik.lifts);
    ik.settings.sole = Some(SoleClamp {
        lift_speed: 0.0,
        ..SoleClamp::default()
    });
    let r = ik
        .solve(
            &mut toe_down(),
            &skel,
            Placement::default(),
            &[None, None],
            DT,
        )
        .unwrap();
    assert_eq!(r.lifts, [0.0; 2]);
    // In the air (weight 0) nothing lifts.
    ik.weight = 0.0;
    let r = ik
        .solve(&mut toe_down(), &skel, Placement::default(), &FLAT, DT)
        .unwrap();
    assert_eq!(r.lifts, [0.0; 2]);
    // A ball must be under its ankle.
    let rig = FootIk::from_names(
        &skel,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .unwrap();
    assert!(rig.clone().with_balls(&skel, ["ball_r", "ball_l"]).is_err());
    assert!(rig.with_balls(&skel, ["ball_l", "nope"]).is_err());
}

#[test]
fn a_support_brings_the_feet_in_over_a_narrow_beam_and_lets_them_go() {
    let skel = Skeleton::from_ir(&biped_with_balls()).unwrap();
    let joint = |n: &str| skel.find(n).unwrap() as usize;
    let at = |pose: &Pose, n: &str| models(pose, &skel)[joint(n)].translation;
    // The stance is 20 cm wide; the beam lets the feet 5 cm either side of its line.
    let beam = FootSupport::new(WorldPos::ORIGIN, Vec3::Z, 0.05);
    let mut ik = feet_rig(&skel);
    ik.settings.support_ease_s = 0.0;
    ik.support = Some(beam);
    let mut pose = Pose::rest(&skel);
    let report = ik
        .solve(&mut pose, &skel, Placement::default(), &FLAT, DT)
        .unwrap();
    assert_eq!(report.support_weight, 1.0);
    // The rest pose's legs are straight, so a foot moved in reaches 1.7 mm short of the floor.
    for (ankle, ball, x) in [("foot_l", "ball_l", 0.05), ("foot_r", "ball_r", -0.05)] {
        let a = at(&pose, ankle);
        assert!(
            (a.x - x).abs() < 1e-3 && (a.y - 0.05).abs() < 2e-3,
            "{ankle} {a:?}"
        );
        assert!((at(&pose, ball).x - x).abs() < 1e-3);
    }
    // The probes look under where the feet go.
    let probes = ik.probes(&Pose::rest(&skel), &skel, Placement::default());
    assert!((probes[0].origin.0.x - 0.05).abs() < 1e-6);
    assert!((probes[1].origin.0.x + 0.05).abs() < 1e-6);

    // A toe turned out past the edge brings the whole foot in, ankle and ball.
    let mut splayed = Pose::rest(&skel);
    splayed.rotation[joint("foot_l")] =
        Quat::from_axis_angle(Vec3::UP, std::f32::consts::FRAC_PI_2);
    ik.support = Some(FootSupport::new(WorldPos::ORIGIN, Vec3::Z, 0.15));
    ik.solve(&mut splayed, &skel, Placement::default(), &FLAT, DT)
        .unwrap();
    assert!((at(&splayed, "ball_l").x - 0.15).abs() < 1e-3);
    assert!((at(&splayed, "foot_l").x - 0.03).abs() < 1e-3);
    assert!(
        (at(&splayed, "foot_r").x + 0.1).abs() < 1e-3,
        "inside already"
    );

    // Easing: a quarter of the way in a quarter of the ease, and back out after the game
    // clears the support, which is kept until the feet are out.
    ik.settings.support_ease_s = 0.2;
    ik.support = None;
    ik.solve(
        &mut Pose::rest(&skel),
        &skel,
        Placement::default(),
        &FLAT,
        0.2,
    )
    .unwrap();
    assert_eq!((ik.support_weight, ik.support_held), (0.0, None));
    ik.support = Some(beam);
    let mut pose = Pose::rest(&skel);
    ik.solve(&mut pose, &skel, Placement::default(), &FLAT, 0.05)
        .unwrap();
    assert!((at(&pose, "foot_l").x - 0.0875).abs() < 1e-3);
    for _ in 0..3 {
        ik.solve(
            &mut Pose::rest(&skel),
            &skel,
            Placement::default(),
            &FLAT,
            0.05,
        )
        .unwrap();
    }
    assert_eq!(ik.support_weight, 1.0);
    ik.support = None;
    // Out of the ground following too, as in a jump: the support still eases out.
    ik.weight = 0.0;
    let mut pose = Pose::rest(&skel);
    ik.solve(&mut pose, &skel, Placement::default(), &FLAT, 0.1)
        .unwrap();
    assert!((at(&pose, "foot_l").x - 0.075).abs() < 1e-3);
    assert_eq!(ik.support_held, Some(beam));
    ik.solve(
        &mut Pose::rest(&skel),
        &skel,
        Placement::default(),
        &FLAT,
        0.1,
    )
    .unwrap();
    assert_eq!((ik.support_weight, ik.support_held), (0.0, None));

    // The support is in world space: a character turned a quarter and standing at (5, 2, 0)
    // keeps its feet within a beam along world X through that point.
    let placement = Placement::new(
        WorldPos(DVec3::new(5.0, 2.0, 0.0)),
        Quat::from_axis_angle(Vec3::UP, std::f32::consts::FRAC_PI_2),
    );
    let mut ik = feet_rig(&skel);
    ik.settings.support_ease_s = 0.0;
    ik.support = Some(FootSupport::new(
        WorldPos(DVec3::new(0.0, 2.0, 0.0)),
        Vec3::X,
        0.05,
    ));
    let mut pose = Pose::rest(&skel);
    ik.solve(&mut pose, &skel, placement, &FLAT, DT).unwrap();
    for joint_name in ["foot_l", "foot_r", "ball_l", "ball_r"] {
        let world = placement.to_world(at(&pose, joint_name));
        assert!(world.0.z.abs() <= 0.05 + 1e-3, "{joint_name} at {world:?}");
    }
}

// ---------------------------------------------------------------- palette

#[test]
fn palette_equals_the_cpu_reference() {
    let ir = biped();
    let skel = skeleton(&ir);
    // Bind pose at the camera: every matrix is the identity.
    let mut palette = SkinningPalette::default();
    Pose::rest(&skel).write_palette(&skel, Placement::default(), WorldPos::ORIGIN, &mut palette);
    for m in &palette.current {
        for (a, b) in m
            .rows
            .iter()
            .flatten()
            .zip(Mat3x4::IDENTITY.rows.iter().flatten())
        {
            assert!((a - b).abs() < 1e-6);
        }
    }
    let clip = AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.7, 0.0), &skel).unwrap();
    let mut pose = Pose::default();
    clip.sample(&skel, 0.37, &mut pose).unwrap();
    let position = WorldPos(DVec3::new(10_000.5, 3.0, -5.25));
    let yaw = 0.7;
    let placement = Placement::new(position, Quat::from_axis_angle(Vec3::UP, yaw));
    let camera = WorldPos(DVec3::new(10_002.0, 4.5, -4.0));
    let previous = palette.current.clone();
    pose.write_palette(&skel, placement, camera, &mut palette);
    assert_eq!(palette.previous, previous);
    // Reference: 4x4 column-major products from the pipeline's own matrix code.
    let rel = position.relative_to(camera);
    let h = yaw * 0.5;
    let world = IrTransform {
        translation: [rel.x, rel.y, rel.z],
        rotation: [0.0, h.sin(), 0.0, h.cos()],
        scale: [1.0; 3],
    }
    .to_matrix();
    let mut model = vec![[[0.0f32; 4]; 4]; skel.len()];
    for i in 0..skel.len() {
        let q = pose.rotation[i];
        let local = IrTransform {
            translation: [
                pose.translation[i].x,
                pose.translation[i].y,
                pose.translation[i].z,
            ],
            rotation: [q.x, q.y, q.z, q.w],
            scale: [pose.scale[i].x, pose.scale[i].y, pose.scale[i].z],
        }
        .to_matrix();
        model[i] = match ir.joints[i].parent {
            Some(p) => mat_mul(model[p as usize], local),
            None => mat_mul(world, local),
        };
        let want = mat_mul(model[i], ir.inverse_bind[i]);
        let got = palette.current[i].to_cols();
        for c in 0..4 {
            for r in 0..3 {
                assert!(
                    (want[c][r] - got[c][r]).abs() < 1e-5,
                    "joint {i} [{c}][{r}]"
                );
            }
        }
    }
    assert!(palette.is_finite());
    let first = palette.current.clone();
    pose.write_palette(&skel, placement, camera, &mut palette);
    assert_eq!(palette.previous, first);
}

// ---------------------------------------------------------------- determinism

const LOCOMOTION: &str = r#"(
    version: 1,
    name: "locomotion",
    parameters: [
        (name: "speed", kind: Float(0.0)),
        (name: "falling", kind: Bool(false)),
        (name: "lean", kind: Float(0.0)),
    ],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk", notifies: [(time: 0.2, kind: Footstep("foot_l"))]))),
        (name: "run", node: Clip((clip: "run"))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk"), (3.5, "run")], speed_sync: true)),
        (name: "lean_pose", node: Clip((clip: "lean"))),
        (name: "ground", node: Additive(base: "moves", additive: "lean_pose", weight: Param("lean"))),
        (name: "fall", node: Clip((clip: "fall"))),
        (name: "main", node: Machine("main")),
    ],
    machines: [(
        name: "main",
        default: "ground",
        states: [(name: "ground", node: "ground"), (name: "air", node: "fall")],
        transitions: [
            (from: "ground", to: "air", duration: 0.2, when: [IsTrue("falling")]),
            (from: "air", to: "ground", duration: 0.1, when: [IsFalse("falling")]),
        ],
    )],
    root: "main",
)"#;

fn locomotion(skel: &Arc<Skeleton>) -> Arc<BoundGraph> {
    let clips = library(
        skel,
        vec![
            biped_pose("idle", 2.0, 0.0, 0.05),
            biped_cycle("walk", 1.2, 0.5, 0.0),
            biped_cycle("run", 0.8, 0.9, 0.0),
            biped_pose("lean", 1.0, 0.1, 0.1),
            biped_pose("fall", 1.0, -0.3, 0.6),
        ],
    );
    bind(LOCOMOTION, skel, &clips)
}

fn run_script(graph: &Arc<BoundGraph>, ticks: u32) -> (u64, u64) {
    let mut inst = AnimGraphInstance::new(Arc::clone(graph));
    let mut pose = Pose::default();
    let mut notes = Vec::new();
    let mut palette = SkinningPalette::default();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for tick in 0..ticks {
        let t = tick as f32 * DT;
        inst.set_float("speed", 2.0 + 2.0 * (t * 0.7).sin())
            .unwrap();
        inst.set_float("lean", (0.5 + 0.5 * (t * 1.3).cos()).clamp(0.0, 1.0))
            .unwrap();
        inst.set_bool("falling", tick % 400 > 330).unwrap();
        inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        pose.write_palette(
            &graph.skeleton,
            Placement::new(WorldPos(DVec3::new(t as f64, 0.0, 0.0)), Quat::IDENTITY),
            WorldPos::ORIGIN,
            &mut palette,
        );
        h = (h ^ pose.hash() ^ palette.hash()).wrapping_mul(0x0000_0100_0000_01b3);
    }
    (h, notes.len() as u64)
}

#[test]
fn evaluation_hash_is_the_same_on_every_run() {
    let skel = skeleton(&biped());
    let graph = locomotion(&skel);
    let a = run_script(&graph, 2000);
    let b = run_script(&locomotion(&skel), 2000);
    assert_eq!(a, b);
    assert!(a.1 > 3, "footsteps fired: {}", a.1);
}

#[test]
fn settings_file_declares_what_the_crate_reads() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/simulation/animation.settings.ron"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let catalogue = Catalogue::new(vec![ModuleSettings::from_ron(&text).unwrap()]);
    for key in SETTING_KEYS {
        assert!(catalogue.setting(key).is_some(), "{key} is not declared");
    }
    let defaults = AnimConfig::from_settings(&catalogue.resolve(&Values::new(), None));
    assert_eq!(defaults, AnimConfig::default());
    let mut saved = Values::new();
    saved.set("anim.root_motion", SettingValue::Bool(false));
    saved.set("anim.ik_budget_per_tick", SettingValue::Int(4));
    saved.set("anim.deterministic", SettingValue::Bool(true));
    let tuned = AnimConfig::from_settings(&catalogue.resolve(&saved, None));
    assert!(!tuned.root_motion && tuned.deterministic);
    assert_eq!(tuned.ik_budget_per_tick, 4);
    let mut cvars = euc_reflect::CVarRegistry::new();
    cvars.set("anim.ik_budget_per_tick", "i64", &10i64).unwrap();
    let mut c = AnimConfig::default();
    c.apply_cvars(&cvars);
    assert_eq!(c.ik_budget_per_tick, 10);
}

#[test]
fn every_node_kind_has_a_template_a_name_and_a_summary() {
    let templates = euc_animation::GraphNode::templates();
    let kinds: std::collections::BTreeSet<&str> = templates.iter().map(|t| t.kind()).collect();
    assert_eq!(kinds.len(), templates.len(), "one template per kind");
    assert_eq!(kinds.len(), 8);
    assert!(templates.iter().all(|t| !t.summary().is_empty()));
}

fn nested_graph(reset: bool) -> String {
    format!(
        r#"(
    version: 1,
    name: "nested",
    parameters: [(name: "step", kind: Bool(false)), (name: "leave", kind: Bool(false))],
    nodes: [
        (name: "a", node: Clip((clip: "a"))),
        (name: "b", node: Clip((clip: "b"))),
        (name: "inner", node: Machine("inner")),
        (name: "outer", node: Machine("outer")),
    ],
    machines: [
        (
            name: "inner",
            default: "first",
            states: [(name: "first", node: "a"), (name: "second", node: "b")],
            transitions: [(from: "first", to: "second", when: [IsTrue("step")])],
        ),
        (
            name: "outer",
            default: "playing",
            states: [
                (name: "playing", node: "inner", reset_on_enter: {reset}),
                (name: "away", node: "a"),
            ],
            transitions: [
                (from: "playing", to: "away", when: [IsTrue("leave")]),
                (from: "away", to: "playing", when: [IsFalse("leave")]),
            ],
        ),
    ],
    root: "outer",
)"#
    )
}

#[test]
fn nested_machine_resets_when_flagged() {
    let skel = skeleton(&biped());
    let clips = library(
        &skel,
        vec![
            biped_pose("a", 1.0, 0.0, 0.0),
            biped_pose("b", 1.0, 0.6, 0.0),
        ],
    );
    let run = |reset: bool| {
        let mut inst = AnimGraphInstance::new(bind(&nested_graph(reset), &skel, &clips));
        let mut pose = Pose::default();
        let mut notes = Vec::new();
        let mut tick =
            |inst: &mut AnimGraphInstance| inst.evaluate(DT, &mut pose, &mut notes).unwrap();
        tick(&mut inst);
        inst.set_bool("step", true).unwrap();
        tick(&mut inst);
        inst.set_bool("step", false).unwrap();
        assert_eq!(inst.state_name("inner"), Some("second"));
        inst.set_bool("leave", true).unwrap();
        tick(&mut inst);
        assert_eq!(inst.state_name("outer"), Some("away"));
        inst.set_bool("leave", false).unwrap();
        tick(&mut inst);
        assert_eq!(inst.state_name("outer"), Some("playing"));
        inst.state_name("inner").map(str::to_string)
    };
    // The default keeps the nested machine where it was; the flag starts it over.
    assert_eq!(run(false).as_deref(), Some("second"));
    assert_eq!(run(true).as_deref(), Some("first"));
    // A graph that does not say keeps the old behaviour.
    let unflagged = nested_graph(false).replace(", reset_on_enter: false", "");
    let graph = AnimGraph::from_ron(&unflagged).unwrap();
    assert!(!graph.machines[1].states[0].reset_on_enter);
}
