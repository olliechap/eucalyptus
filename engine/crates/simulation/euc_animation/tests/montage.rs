//! Montages and slot nodes (ANIM-03): one-shot clips over the graph with blend in and out,
//! sections and notifies, started by gameplay.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::*;

const DT: f32 = 1.0 / 60.0;

const GRAPH: &str = r#"(
    version: 1,
    name: "brawler",
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "body", node: Slot(name: "full", input: "idle")),
    ],
    root: "body",
    montages: [
        (name: "attack", clip: "attack", slot: "full", blend_in: 0.1, blend_out: 0.2,
         notifies: [(time: 0.5, kind: Cue("hit"))]),
        (name: "reload", clip: "reload", slot: "full", blend_in: 0.1, blend_out: 0.1, sections: [
            (name: "start", start: 0.0),
            (name: "loop", start: 0.4, next: Section("loop")),
            (name: "end", start: 0.8),
        ]),
        (name: "lunge", clip: "lunge", slot: "full", blend_in: 0.0, blend_out: 0.0,
         root_motion: true),
    ],
)"#;

fn clips(skeleton: &Skeleton) -> Vec<Arc<AnimClip>> {
    [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_pose("attack", 1.0, 0.6, 0.3),
        biped_pose("reload", 1.2, -0.4, 0.2),
        biped_cycle("lunge", 1.0, 0.3, 1.0),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, skeleton).unwrap()))
    .collect()
}

fn bind(text: &str) -> Result<Arc<BoundGraph>, AnimError> {
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips = clips(&skeleton);
    AnimGraph::from_ron(text)?.bind(skeleton, |name| {
        clips.iter().find(|c| c.name == name).cloned()
    })
}

struct Rig {
    graph: Arc<BoundGraph>,
    inst: AnimGraphInstance,
    pose: Pose,
    notifies: Vec<AnimNotify>,
}

impl Rig {
    fn new() -> Self {
        let graph = bind(GRAPH).unwrap();
        Self {
            inst: AnimGraphInstance::new(Arc::clone(&graph)),
            pose: Pose::rest(&graph.skeleton),
            notifies: Vec::new(),
            graph,
        }
    }

    fn tick(&mut self, dt: f32) {
        self.inst
            .evaluate(dt, &mut self.pose, &mut self.notifies)
            .unwrap();
    }

    fn clip_pose(&self, clip: &str, t: f32) -> Pose {
        let skeleton = &self.graph.skeleton;
        let clip = clips(skeleton)
            .into_iter()
            .find(|c| c.name == clip)
            .unwrap();
        let mut p = Pose::rest(skeleton);
        clip.sample(skeleton, t, &mut p).unwrap();
        p
    }

    fn count(&self, n: AnimNotify) -> usize {
        self.notifies.iter().filter(|x| **x == n).count()
    }
}

fn finished(name: &str) -> AnimNotify {
    AnimNotify::ActionFinished {
        tag: AnimTag::from_name(name),
    }
}

fn close(a: &Pose, b: &Pose, eps: f32) -> bool {
    a.rotation.iter().zip(&b.rotation).all(|(p, q)| {
        let d = p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w;
        d.abs() > 1.0 - eps
    }) && a
        .translation
        .iter()
        .zip(&b.translation)
        .all(|(p, q)| (*p - *q).length() < eps)
}

#[test]
fn montage_blends_in_and_out() {
    let mut r = Rig::new();
    let idle = r.clip_pose("idle", 0.0);
    let attack = r.clip_pose("attack", 0.0);
    r.tick(DT);
    assert!(close(&r.pose, &idle, 1e-6));
    r.inst.play_montage("attack").unwrap();
    assert_eq!(r.inst.montage_weight("full"), 0.0);
    // Three ticks into a 0.1 s blend in: half way, and the pose is half way.
    for _ in 0..3 {
        r.tick(DT);
    }
    let w = r.inst.montage_weight("full");
    assert!((w - 0.5).abs() < 1e-3, "{w}");
    let mut half = idle.clone();
    half.blend_toward(&attack, w);
    assert!(close(&r.pose, &half, 1e-6));
    // Fully in: the montage's pose.
    for _ in 3..30 {
        r.tick(DT);
    }
    assert_eq!(r.inst.montage_weight("full"), 1.0);
    assert!(close(&r.pose, &attack, 1e-6));
    // The blend out starts 0.2 s before the end and is half done 0.1 s before it.
    for _ in 30..54 {
        r.tick(DT);
    }
    let w = r.inst.montage_weight("full");
    assert!((w - 0.5).abs() < 0.02, "{w}");
    assert_eq!(r.count(finished("attack")), 0);
    // At the end it is gone, back on the input, reported finished once.
    for _ in 54..62 {
        r.tick(DT);
    }
    assert!(r.inst.montage("full").is_none());
    assert!(close(&r.pose, &idle, 1e-6));
    for _ in 0..30 {
        r.tick(DT);
    }
    assert_eq!(r.count(finished("attack")), 1);
    assert!(r.inst.state_view().montages.is_empty());
}

#[test]
fn montage_section_jump() {
    let mut r = Rig::new();
    r.inst.play_montage("reload").unwrap();
    for _ in 0..36 {
        r.tick(DT);
    }
    assert_eq!(r.inst.montage_section("full"), Some("loop"));
    // The loop section repeats until gameplay moves on; no blend out starts.
    for _ in 0..180 {
        r.tick(DT);
        let m = r.inst.montage("full").unwrap();
        assert!((0.4..=0.8).contains(&m.time_s), "{}", m.time_s);
    }
    assert_eq!(r.inst.montage_weight("full"), 1.0);
    let view = r.inst.state_view();
    assert_eq!(view.montages[0].montage, "reload");
    assert_eq!(view.montages[0].section, "loop");
    // Jump to the end: it plays the last 0.4 s, blends out over the last 0.1 s and finishes.
    r.inst.jump_to_section("full", "end").unwrap();
    assert_eq!(r.inst.montage("full").unwrap().time_s, 0.8);
    assert!(r.inst.jump_to_section("full", "middle").is_err());
    for _ in 0..18 {
        r.tick(DT);
    }
    assert_eq!(r.inst.montage_section("full"), Some("end"));
    assert_eq!(r.inst.montage_weight("full"), 1.0);
    for _ in 18..26 {
        r.tick(DT);
    }
    assert!(r.inst.montage("full").is_none());
    assert_eq!(r.count(finished("reload")), 1);
    // Stopping blends out from wherever it is, and a jump does not undo the stop.
    r.inst.play_montage("reload").unwrap();
    for _ in 0..40 {
        r.tick(DT);
    }
    r.inst.stop_montage("full", 0.1).unwrap();
    r.inst.jump_to_section("full", "start").unwrap();
    for _ in 0..7 {
        r.tick(DT);
    }
    assert!(r.inst.montage("full").is_none());
    assert_eq!(r.count(finished("reload")), 2);
}

#[test]
fn montage_notifies_fire_once() {
    let hit = AnimNotify::Generic {
        id: AnimNotify::cue_id("hit"),
    };
    for dt in [DT, 0.25, 0.5] {
        let mut r = Rig::new();
        r.inst.play_montage("attack").unwrap();
        for _ in 0..(3.0 / dt) as usize {
            r.tick(dt);
        }
        assert_eq!(r.count(hit), 1, "dt {dt}");
        assert_eq!(r.count(finished("attack")), 1, "dt {dt}");
    }
    // Cut off before the hit by a second attack: the first is finished, only the second hits,
    // and the second blends in from where the first had got to.
    let mut r = Rig::new();
    r.inst.play_montage("attack").unwrap();
    for _ in 0..18 {
        r.tick(DT);
    }
    let before = r.pose.clone();
    r.inst.play_montage("attack").unwrap();
    r.tick(DT);
    assert!(close(&r.pose, &before, 1e-3));
    assert_eq!(r.count(finished("attack")), 1);
    for _ in 0..120 {
        r.tick(DT);
    }
    assert_eq!(r.count(hit), 1);
    assert_eq!(r.count(finished("attack")), 2);
}

#[test]
fn montage_root_motion_replaces_the_graphs() {
    let mut r = Rig::new();
    r.inst.play_montage("lunge").unwrap();
    let mut z = 0.0;
    for _ in 0..70 {
        r.tick(DT);
        z += r.inst.root_motion().translation_m[2];
    }
    assert!((z - 1.0).abs() < 1e-3, "{z}");
    assert!(r.inst.montage("full").is_none());
    assert_eq!(r.count(finished("lunge")), 1);
    // The root joint is held while the motion goes to gameplay.
    let root = r.graph.skeleton.root_motion_joint as usize;
    assert_eq!(
        r.pose.translation[root],
        r.graph.skeleton.bind_local[root].translation
    );
}

#[test]
fn montage_state_is_deterministic_and_restores() {
    let (mut a, mut b) = (Rig::new(), Rig::new());
    for r in [&mut a, &mut b] {
        r.inst.play_montage("reload").unwrap();
    }
    for _ in 0..50 {
        a.tick(DT);
        b.tick(DT);
        assert_eq!(a.pose.hash(), b.pose.hash());
    }
    // A fresh instance given the montage state evaluates the same pose.
    let mut c = Rig::new();
    c.inst.set_montage("full", a.inst.montage("full")).unwrap();
    for _ in 0..30 {
        a.tick(DT);
        c.tick(DT);
        assert_eq!(a.pose.hash(), c.pose.hash());
        assert_eq!(a.inst.montage("full"), c.inst.montage("full"));
    }
}

#[test]
fn bad_montages_are_refused() {
    for (from, to) in [
        ("slot: \"full\", blend_in: 0.1, blend_out: 0.2", "slot: \"upper\", blend_in: 0.1, blend_out: 0.2"),
        ("(name: \"loop\", start: 0.4", "(name: \"loop\", start: 0.9"),
        ("Section(\"loop\")", "Section(\"middle\")"),
        ("(name: \"start\", start: 0.0)", "(name: \"start\", start: 0.1)"),
        ("clip: \"lunge\"", "clip: \"jump\""),
        ("(name: \"lunge\"", "(name: \"attack\""),
        (
            "(name: \"body\", node: Slot(name: \"full\", input: \"idle\")),",
            "(name: \"body\", node: Slot(name: \"full\", input: \"idle\")), (name: \"again\", node: Slot(name: \"full\", input: \"idle\")),",
        ),
    ] {
        let text = GRAPH.replace(from, to);
        assert_ne!(text, GRAPH, "{from}");
        assert!(bind(&text).is_err(), "{to}");
    }
    let mut r = Rig::new();
    assert!(r.inst.play_montage("dance").is_err());
    assert!(r.inst.stop_montage("upper", 0.1).is_err());
    assert!(r.inst.jump_to_section("full", "loop").is_err());
    // The graph round-trips with its montages.
    let graph = AnimGraph::from_ron(GRAPH).unwrap();
    assert_eq!(
        AnimGraph::from_ron(&graph.to_ron().unwrap()).unwrap(),
        graph
    );
}
