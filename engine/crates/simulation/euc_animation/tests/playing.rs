//! `AnimGraphInstance::playing` (CHAR-07): the clips a pose is blended from, for a renderer that
//! plays baked clips instead of it.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose, walker};
use euc_animation::{AnimClip, AnimGraph, AnimGraphInstance, PlayingClip, Pose, Skeleton};

fn playing(i: &AnimGraphInstance) -> Vec<PlayingClip> {
    let mut out = Vec::new();
    i.playing(&mut out);
    let sum: f32 = out.iter().map(|p| p.weight).sum();
    assert!((sum - 1.0).abs() < 1e-5, "{out:?}");
    out
}

fn step(i: &mut AnimGraphInstance, ticks: u32) {
    let (mut pose, mut notifies) = (Pose::default(), Vec::new());
    for _ in 0..ticks {
        i.evaluate(1.0 / 60.0, &mut pose, &mut notifies).unwrap();
    }
}

/// The blend space's members by weight at one phase, then both states of a crossfade.
#[test]
fn a_blend_space_and_a_crossfade_give_their_clips() {
    let (graph, _) = walker();
    let mut i = AnimGraphInstance::new(graph);
    i.set_float("speed", 0.35).unwrap();
    let before = i.evaluations();
    step(&mut i, 6);
    assert_eq!(i.evaluations(), before + 6);
    let p = playing(&i);
    assert_eq!(p.iter().map(|p| p.clip).collect::<Vec<_>>(), [0, 1]);
    assert!((p[1].weight - 0.25).abs() < 1e-5);
    assert_eq!(p[0].phase, p[1].phase);
    assert!(p.iter().all(|p| p.looping && !p.root_held));
    i.set_bool("still", true).unwrap();
    step(&mut i, 6);
    let p = playing(&i);
    // The still state's idle first, then what it fades from.
    assert_eq!(p.iter().map(|p| p.clip).collect::<Vec<_>>(), [0, 0, 1]);
    let still = i.crossfade_weight(0);
    assert!(still > 0.2 && still < 0.8, "{still}");
    assert!((p[0].weight - still).abs() < 1e-5);
    step(&mut i, 30);
    assert_eq!(playing(&i).len(), 1);
}

const GRAPH: &str = r#"(
    version: 1,
    name: "layers",
    parameters: [],
    nodes: [
        (name: "walk", node: Clip((clip: "walk", root_motion: true))),
        (name: "wave", node: Clip((clip: "wave"))),
        (name: "leg", node: Layered(base: "walk", layer: "wave", weight: Const(1.0), mask: ["calf_l"])),
        (name: "body", node: Slot(name: "body", input: "leg")),
    ],
    montages: [(name: "hit", clip: "hit", slot: "body", blend_in: 0.1, blend_out: 0.1)],
    root: "body",
)"#;

/// A layer on one leg does not count, a whole-body montage does by its blend, and a root-motion
/// clip says its root is held.
#[test]
fn a_masked_layer_counts_for_nothing_and_a_montage_by_its_blend() {
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: Vec<Arc<AnimClip>> = [
        biped_cycle("walk", 1.0, 0.5, 1.0),
        biped_pose("wave", 1.0, 0.1, 0.0),
        biped_pose("hit", 0.6, 0.4, 0.2),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, &skeleton).unwrap()))
    .collect();
    let graph = AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(Arc::clone(&skeleton), |name| {
            clips.iter().find(|c| c.name == name).cloned()
        })
        .unwrap();
    let index = |name: &str| {
        let at = graph.clips().iter().position(|c| c.name == name);
        at.unwrap() as u16
    };
    assert_eq!(graph.clip_roots(index("walk")), (true, false));
    assert_eq!(graph.clip_roots(index("hit")), (false, true));
    let mut i = AnimGraphInstance::new(Arc::clone(&graph));
    step(&mut i, 5);
    let p = playing(&i);
    assert_eq!(
        (p.len(), p[0].clip, p[0].root_held),
        (1, index("walk"), true)
    );
    i.root_motion_enabled = false;
    assert!(!playing(&i)[0].root_held);
    i.play_montage("hit").unwrap();
    step(&mut i, 3);
    let p = playing(&i);
    assert_eq!((p[0].clip, p[1].clip), (index("hit"), index("walk")));
    let weight = i.montage_weight("body");
    assert!(weight > 0.0 && weight < 1.0);
    assert!((p[0].weight - weight).abs() < 1e-5);
    assert!(!p[0].looping);
    assert!((p[0].phase - i.montage_time("hit").unwrap() / 0.6).abs() < 1e-5);
}
