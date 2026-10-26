//! Clip and graph cooking (ANIM-06): the `.mclip` format, the graph processor and hot reload.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose, WALKER_GRAPH};
use euc_animation::*;
use euc_asset_pipeline::ir::{AnimChannelIr, AnimPath, AnimationIr, Interpolation};
use euc_asset_pipeline::AnimSettings;
use euc_math::Transform;

const DT: f32 = 1.0 / 60.0;

fn skeleton() -> Arc<Skeleton> {
    Arc::new(Skeleton::from_ir(&biped()).unwrap())
}

fn models(pose: &Pose, skeleton: &Skeleton) -> Vec<Transform> {
    let mut out = vec![Transform::IDENTITY; skeleton.len()];
    pose.model_transforms(skeleton, &mut out);
    out
}

fn notify(time: f32, kind: NotifyKind) -> NotifyDecl {
    NotifyDecl { time, kind }
}

fn walk_notifies() -> Vec<NotifyDecl> {
    vec![
        notify(0.5, NotifyKind::Footstep("foot_r".into())),
        notify(0.0, NotifyKind::Footstep("foot_l".into())),
        notify(0.9, NotifyKind::Cue("land".into())),
        notify(1.0, NotifyKind::ActionFinished("stride".into())),
    ]
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Every joint of the cooked clip stays within 0.5 mm of the keyed clip, in model space, at
/// every tick of the cycle and between frames.
#[test]
fn mclip_error_within_half_a_millimetre() {
    let skel = skeleton();
    let ir = biped_cycle("walk", 1.0, 0.6, 1.2);
    let keyed = AnimClip::from_ir(&ir, &skel).unwrap();
    let bytes = cook_clip(&ir, &skel, &AnimSettings::default(), &[]).unwrap();
    let cooked = AnimClip::from_mclip(&bytes, &skel).unwrap();
    assert!(cooked.is_compressed());
    assert_eq!(cooked.track_count(), keyed.track_count());
    let (mut a, mut b) = (Pose::default(), Pose::default());
    let mut worst = 0.0f32;
    for i in 0..=137 {
        let t = i as f32 / 137.0;
        keyed.sample(&skel, t, &mut a).unwrap();
        cooked.sample(&skel, t, &mut b).unwrap();
        for (x, y) in models(&a, &skel).iter().zip(models(&b, &skel)) {
            worst = worst.max((x.translation - y.translation).length());
        }
    }
    assert!(worst <= 0.0005, "worst joint error {worst} m");
}

/// The header is the documented layout, notifies and the root track survive the cook, the
/// same inputs give the same bytes, and the bytes match the pinned golden hash.
#[test]
fn mclip_layout_notifies_and_golden() {
    let skel = skeleton();
    let ir = biped_cycle("walk", 1.0, 0.6, 1.2);
    let settings = AnimSettings::default();
    let bytes = cook_clip(&ir, &skel, &settings, &walk_notifies()).unwrap();
    assert_eq!(
        bytes,
        cook_clip(&ir, &skel, &settings, &walk_notifies()).unwrap(),
        "the cook is deterministic"
    );

    assert_eq!(bytes[..4], *b"MCLP");
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), MCLIP_VERSION);
    let header = MclipHeader::read(&bytes).unwrap();
    assert_eq!(header.skeleton_hash, skel.hash);
    assert_eq!(
        u64::from_le_bytes(bytes[6..14].try_into().unwrap()),
        skel.hash
    );
    assert_eq!(header.duration_s, 1.0);
    assert_eq!(header.rate, 30.0);
    assert_eq!(
        header.flags,
        MCLIP_RANGE_QUANTISED | MCLIP_ROOT_TRACK | MCLIP_NOTIFIES
    );
    let notify_section = 4 + 4 * 9;
    assert_eq!(
        bytes.len(),
        MCLIP_HEADER_BYTES
            + header.acl_bytes as usize
            + header.root_track_bytes as usize
            + notify_section
    );

    let mclip = Mclip::parse(&bytes).unwrap();
    let root = mclip.root_track.as_ref().expect("the walk moves its root");
    assert_eq!(root.tracks.len(), 1);
    assert_eq!(root.tracks[0].path, AnimPath::Translation);
    let end = root.sample(0, 1.0);
    assert!((end[2] - 1.2).abs() < 1e-3, "root travel {end:?}");

    let clip = AnimClip::from_mclip(&bytes, &skel).unwrap();
    let foot = |name| skel.find(name).unwrap();
    assert_eq!(
        clip.notifies,
        [
            ClipNotify {
                time_s: 0.0,
                notify: AnimNotify::Footstep {
                    bone: foot("foot_l")
                }
            },
            ClipNotify {
                time_s: 0.5,
                notify: AnimNotify::Footstep {
                    bone: foot("foot_r")
                }
            },
            ClipNotify {
                time_s: 0.9,
                notify: AnimNotify::Generic {
                    id: AnimNotify::cue_id("land")
                }
            },
            ClipNotify {
                time_s: 1.0,
                notify: AnimNotify::ActionFinished {
                    tag: AnimTag::from_name("stride")
                }
            },
        ]
    );

    // The golden: a change to these bytes is a format or codec change, which bumps
    // MCLIP_VERSION or the pipeline's ANIM_PROCESSOR_VERSION. Its keys are exact numbers, so
    // no platform's sine or cosine goes into it.
    let golden = cook_clip(&golden_ir(), &skel, &settings, &walk_notifies()).unwrap();
    assert_eq!(fnv(&golden), GOLDEN_STEP_MCLIP, "{:#018x}", fnv(&golden));
}

const GOLDEN_STEP_MCLIP: u64 = 0xcf9e_38da_c188_4db5;

/// One step of the biped from exact keys: the root moves 1.2 m and the left leg swings.
fn golden_ir() -> AnimationIr {
    let key = |node, path: AnimPath, values: Vec<f32>| AnimChannelIr {
        node,
        path,
        interpolation: Interpolation::Linear,
        times: vec![0.0, 0.5, 1.0],
        components: path.components() as u32,
        values,
    };
    let rest = [0.0, 0.0, 0.0, 1.0];
    let swing = |q: [f32; 4]| [rest, q, rest].concat();
    AnimationIr {
        name: "step".into(),
        duration: 1.0,
        channels: vec![
            key(
                0,
                AnimPath::Translation,
                vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.6, 0.0, 0.0, 1.2],
            ),
            key(2, AnimPath::Rotation, swing([0.6, 0.0, 0.0, 0.8])),
            key(3, AnimPath::Rotation, swing([0.28, 0.0, 0.0, 0.96])),
        ],
    }
}

/// A clip with no root motion has no root track; a clip for another skeleton, one over 60 s
/// and a footstep on a joint that is not there are refused.
#[test]
fn mclip_refuses_mismatches() {
    let skel = skeleton();
    let settings = AnimSettings::default();
    let still = cook_clip(&biped_pose("idle", 2.0, 0.1, 0.2), &skel, &settings, &[]).unwrap();
    let header = MclipHeader::read(&still).unwrap();
    assert_eq!(header.flags, MCLIP_RANGE_QUANTISED);
    assert_eq!(header.root_track_bytes, 0);
    assert!(Mclip::parse(&still).unwrap().notifies.is_empty());

    let mut other = biped();
    other.joints[1].name = "spine_renamed".into();
    let other = Skeleton::from_ir(&other).unwrap();
    assert!(matches!(
        AnimClip::from_mclip(&still, &other),
        Err(AnimError::SkeletonMismatch { .. })
    ));
    assert!(
        cook_clip(&biped_pose("long", 61.0, 0.0, 0.0), &skel, &settings, &[]).is_err(),
        "over 60 s"
    );
    assert!(
        cook_clip(
            &biped_pose("idle", 2.0, 0.0, 0.0),
            &skel,
            &settings,
            &[notify(0.5, NotifyKind::Footstep("tail".into()))]
        )
        .is_err(),
        "a footstep on no joint"
    );
}

/// Morph-target weights go through the cook and come back within the weight tolerance.
#[test]
fn mclip_keeps_morph_weights() {
    let skel = skeleton();
    let mut ir = biped_cycle("talk", 1.0, 0.2, 0.0);
    ir.channels.push(AnimChannelIr {
        node: 40,
        path: AnimPath::Weights,
        interpolation: Interpolation::Linear,
        times: vec![0.0, 1.0],
        values: vec![0.0, 1.0, 1.0, 0.5],
        components: 2,
    });
    let bytes = cook_clip(&ir, &skel, &AnimSettings::default(), &[]).unwrap();
    let clip = AnimClip::from_mclip(&bytes, &skel).unwrap();
    assert_eq!(clip.morph_nodes().collect::<Vec<_>>(), [(40, 2)]);
    let mut out = [0.0f32; 2];
    for (t, want) in [(0.0, [0.0, 1.0]), (0.5, [0.5, 0.75]), (1.0, [1.0, 0.5])] {
        assert!(clip.sample_morph_weights(40, t, &mut out));
        for (got, want) in out.iter().zip(want) {
            assert!((got - want).abs() <= 1e-3, "{out:?} at {t}");
        }
    }
}

/// Random bytes, every truncation and every single-byte change of a real `.mclip` give a
/// clip or an error, never a panic.
#[test]
fn mclip_random_bytes_never_panic() {
    let skel = skeleton();
    let ir = biped_cycle("walk", 1.0, 0.6, 1.2);
    let good = cook_clip(&ir, &skel, &AnimSettings::default(), &walk_notifies()).unwrap();
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..2_000 {
        let len = (next() % 512) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        if bytes.len() >= 6 && next() % 2 == 0 {
            // Past the magic and version, so the rest gets read.
            bytes[..4].copy_from_slice(b"MCLP");
            bytes[4..6].copy_from_slice(&MCLIP_VERSION.to_le_bytes());
        }
        let _ = AnimClip::from_mclip(&bytes, &skel);
    }
    for len in 0..good.len() {
        assert!(
            AnimClip::from_mclip(&good[..len], &skel).is_err(),
            "cut at {len}"
        );
    }
    for at in 0..good.len() {
        for flip in [0x01u8, 0x80, 0xff] {
            let mut bytes = good.clone();
            bytes[at] ^= flip;
            if let Ok(clip) = AnimClip::from_mclip(&bytes, &skel) {
                let mut pose = Pose::default();
                let _ = clip.sample(&skel, 0.5, &mut pose);
            }
        }
    }
}

/// The graph processor checks names without a skeleton, writes canonical text, and lists the
/// clips the graph needs and states it never reaches.
#[test]
fn graph_cook_checks_and_canonicalises() {
    let cooked = AnimGraph::cook(WALKER_GRAPH).unwrap();
    assert_eq!(cooked.clips, ["idle", "walk"]);
    assert!(cooked.unreachable.is_empty());
    let again = AnimGraph::cook(&cooked.ron).unwrap();
    assert_eq!(again.ron, cooked.ron, "canonical text is a fixed point");
    assert_eq!(again.hash, cooked.hash);

    let bad = |from: &str, to: &str, why: &str| {
        let text = WALKER_GRAPH.replacen(from, to, 1);
        assert!(AnimGraph::cook(&text).is_err(), "{why}");
    };
    bad(
        r#"(from: "moves", to: "still""#,
        r#"(from: "moves", to: "sitting""#,
        "a transition to no state",
    );
    bad(
        r#"(from: "still", to: "moves""#,
        r#"(from: "standing", to: "moves""#,
        "a transition from no state",
    );
    bad(
        r#"default: "moves""#,
        r#"default: "running""#,
        "a default that is not a state",
    );
    bad(
        r#"IsTrue("still")"#,
        r#"IsTrue("speed")"#,
        "a float read as a bool",
    );
    bad(
        r#"root: "main""#,
        r#"root: "trunk""#,
        "a root that is no node",
    );
    bad(
        r#"(name: "main", node: Machine("main"))"#,
        r#"(name: "main", node: Machine("mane"))"#,
        "a machine that is not declared",
    );

    let any = WALKER_GRAPH.replacen(r#"(from: "moves""#, r#"(from: "*""#, 1);
    assert!(AnimGraph::cook(&any).is_ok(), "\"*\" is any state");
    let one_way = WALKER_GRAPH.replacen(
        r#"(from: "moves", to: "still""#,
        r#"(from: "still", to: "still""#,
        1,
    );
    assert_eq!(
        AnimGraph::cook(&one_way).unwrap().unreachable,
        ["main/still"]
    );
}

fn walker_bound(text: &str) -> Arc<BoundGraph> {
    let skel = skeleton();
    let clips: Vec<Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 0.0),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, &skel).unwrap()))
    .collect();
    AnimGraph::from_ron(text)
        .unwrap()
        .bind(skel, |name| clips.iter().find(|c| c.name == name).cloned())
        .unwrap()
}

/// An edit that leaves the behaviour alone (a new parameter and node) keeps everything: the
/// reloaded instance goes on exactly like one that never reloaded, mid-crossfade included.
/// An edit that removes the current state sends its machine back to the default.
#[test]
fn graph_hot_reload_keeps_state() {
    let graph = walker_bound(WALKER_GRAPH);
    let mut twin = AnimGraphInstance::new(Arc::clone(&graph));
    let (mut pose, mut notifies) = (Pose::default(), Vec::new());
    twin.set_float("speed", 1.4).unwrap();
    for _ in 0..40 {
        twin.evaluate(DT, &mut pose, &mut notifies).unwrap();
    }
    twin.set_bool("still", true).unwrap();
    for _ in 0..5 {
        twin.evaluate(DT, &mut pose, &mut notifies).unwrap();
    }
    let main = graph.machine_index("main").unwrap();
    assert!(twin.crossfade_weight(main) < 1.0, "mid-crossfade");

    let edited = WALKER_GRAPH
        .replacen(
            r#"parameters: ["#,
            r#"parameters: [(name: "lean", kind: Float(0.25)), "#,
            1,
        )
        .replacen(
            r#"nodes: ["#,
            r#"nodes: [(name: "spare", node: Clip((clip: "idle"))), "#,
            1,
        );
    let mut reloaded = twin.clone();
    let report = reloaded.hot_reload(walker_bound(&edited));
    assert_eq!(report.params_dropped, Vec::<String>::new());
    assert!(report.states_lost.is_empty() && report.montages_dropped.is_empty());
    assert_eq!(report.nodes_kept, 4);
    assert!(!report.skeleton_changed);
    assert_eq!(reloaded.state_name("main"), Some("still"));
    assert_eq!(reloaded.param("lean"), Some(ParamValue::Float(0.25)));
    assert_eq!(reloaded.param("speed"), Some(ParamValue::Float(1.4)));
    assert_eq!(reloaded.node_phase("walk"), twin.node_phase("walk"));
    let main_after = reloaded.graph().machine_index("main").unwrap();
    assert_eq!(
        reloaded.crossfade_weight(main_after),
        twin.crossfade_weight(main)
    );
    assert_eq!(reloaded.time_in_state(main_after), twin.time_in_state(main));

    let (mut a, mut b) = (Pose::default(), Pose::default());
    let (mut na, mut nb) = (Vec::new(), Vec::new());
    for i in 0..90 {
        if i == 30 {
            twin.set_bool("still", false).unwrap();
            reloaded.set_bool("still", false).unwrap();
        }
        twin.evaluate(DT, &mut a, &mut na).unwrap();
        reloaded.evaluate(DT, &mut b, &mut nb).unwrap();
        assert_eq!(a.hash(), b.hash(), "tick {i} after the reload");
    }
    assert_eq!(na, nb);

    // Remove the `still` state while the machine is in it.
    let mut in_still = AnimGraphInstance::new(Arc::clone(&graph));
    in_still.set_bool("still", true).unwrap();
    for _ in 0..30 {
        in_still.evaluate(DT, &mut pose, &mut notifies).unwrap();
    }
    assert_eq!(in_still.state_name("main"), Some("still"));
    let no_still = WALKER_GRAPH
        .replacen(r#", (name: "still", node: "idle")"#, "", 1)
        .replacen(
            r#"(from: "moves", to: "still", duration: 0.2, when: [IsTrue("still")]),"#,
            "",
            1,
        )
        .replacen(
            r#"(from: "still", to: "moves", duration: 0.2, when: [IsFalse("still")]),"#,
            "",
            1,
        )
        .replacen(r#", (name: "still", kind: Bool(false))"#, "", 1);
    let report = in_still.hot_reload(walker_bound(&no_still));
    assert_eq!(report.states_lost, ["main/still"]);
    assert_eq!(report.params_dropped, ["still"]);
    assert_eq!(in_still.state_name("main"), Some("moves"));
    in_still.evaluate(DT, &mut pose, &mut notifies).unwrap();
}
