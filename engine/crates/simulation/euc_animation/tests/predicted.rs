//! Predicted animation, the animation side (ANIM-20a): the instance's step split into
//! `advance_logic` and `pose`, the predicted state and its grids, `load_predicted`, the
//! `bind_net` refusal and `AnimExternalStep` in `anim.evaluate`
//! (`reviews/p4m-b5-pr695-review-b.md` R12 to R14, R17).

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::*;
use euc_ecs::{ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs, WorldTransform};

const DT: f32 = 1.0 / 60.0;

/// Root-motion locomotion (an eased, networked `speed` over a blend space of root-motion
/// cycles), a held pose, an air state any state can cut to (so crossfades get interrupted),
/// a nested machine, and a slot with an in-place `wave` and a root-motion `lunge` in two
/// sections.
const GRAPH: &str = r#"(
    version: 1,
    name: "predicted",
    parameters: [
        (name: "speed", kind: Float(0.0), ease_s: 0.1, net: Some((0.0, 8.0))),
        (name: "still", kind: Bool(false)),
        (name: "grounded", kind: Bool(true)),
        (name: "busy", kind: Bool(false)),
    ],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk", root_motion: true, notifies: [(time: 0.1, kind: Footstep("foot_l"))]))),
        (name: "run", node: Clip((clip: "run", root_motion: true))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk"), (5.0, "run")], speed_sync: true)),
        (name: "rest", node: Clip((clip: "idle"))),
        (name: "air", node: Clip((clip: "air"))),
        (name: "step", node: Clip((clip: "walk", root_motion: true))),
        (name: "lean", node: Clip((clip: "lean", looping: false))),
        (name: "inner", node: Machine("inner")),
        (name: "main", node: Machine("main")),
        (name: "body", node: Slot(name: "body", input: "main")),
    ],
    machines: [
        (
            name: "main",
            default: "moves",
            states: [(name: "moves", node: "moves"), (name: "still", node: "rest"), (name: "air", node: "air"), (name: "busy", node: "inner")],
            transitions: [
                (from: "*", to: "air", duration: 0.15, when: [IsFalse("grounded")]),
                (from: "air", to: "moves", duration: 0.15, when: [IsTrue("grounded")]),
                (from: "moves", to: "still", duration: 0.2, when: [IsTrue("still")]),
                (from: "still", to: "moves", duration: 0.2, when: [IsFalse("still")]),
                (from: "moves", to: "busy", duration: 0.1, when: [IsTrue("busy")]),
                (from: "busy", to: "moves", duration: 0.1, when: [IsFalse("busy")]),
            ],
        ),
        (
            name: "inner",
            default: "step",
            states: [(name: "step", node: "step"), (name: "lean", node: "lean")],
            transitions: [(from: "step", to: "lean", duration: 0.1, when: [ExitTime(0.9)])],
        ),
    ],
    root: "body",
    montages: [
        (name: "wave", clip: "wave", slot: "body", blend_in: 0.1, blend_out: 0.2,
         notifies: [(time: 0.3, kind: Cue("hi"))]),
        (name: "lunge", clip: "lunge", slot: "body", blend_in: 0.1, blend_out: 0.15, root_motion: true,
         sections: [(name: "go", start: 0.0), (name: "end", start: 0.6)]),
    ],
)"#;

fn clips(skeleton: &Skeleton) -> Vec<Arc<AnimClip>> {
    [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 1.4),
        biped_cycle("run", 0.7, 0.8, 3.5),
        biped_pose("air", 0.5, 0.3, 0.5),
        biped_pose("lean", 0.8, 0.4, 0.6),
        biped_pose("wave", 1.0, -0.5, 0.3),
        biped_cycle("lunge", 1.0, 0.3, 2.0),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, skeleton).unwrap()))
    .collect()
}

fn bind(text: &str, net: bool) -> Result<Arc<BoundGraph>, AnimError> {
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips = clips(&skeleton);
    let graph = AnimGraph::from_ron(text)?;
    let find = |name: &str| clips.iter().find(|c| c.name == name).cloned();
    if net {
        graph.bind_net(skeleton, find)
    } else {
        graph.bind(skeleton, find)
    }
}

/// What gameplay (or the prediction list, from input) sets before tick `tick`: speed ramps,
/// short `still` blips (a crossfade interrupted by its way back), jumps (crossfades cut by
/// `air`), a nested machine, a `wave` replaced mid-blend by a `lunge`, a lunge that plays to
/// its end, a section jump and a stop.
fn inputs(inst: &mut AnimGraphInstance, tick: u32) {
    let speed = match tick {
        0..=39 => tick as f32 * 0.1,
        40..=159 => 4.0,
        160..=299 => 1.2,
        _ => 2.5 + (tick as f32 * 0.05).sin(),
    };
    inst.set_float("speed", speed).unwrap();
    let still = (60..64).contains(&tick) || (200..230).contains(&tick);
    inst.set_bool("still", still).unwrap();
    let air =
        (100..104).contains(&tick) || (215..240).contains(&tick) || (350..354).contains(&tick);
    inst.set_bool("grounded", !air).unwrap();
    inst.set_bool("busy", (250..290).contains(&tick)).unwrap();
    match tick {
        120 | 300 => inst.play_montage("wave").unwrap(),
        124 | 330 => inst.play_montage("lunge").unwrap(),
        170 => inst.jump_to_section("body", "end").unwrap(),
        310 => inst.stop_montage("body", 0.13).unwrap(),
        _ => {}
    }
}

const TICKS: u32 = 420;

#[test]
fn the_split_is_bit_identical_for_entities_that_do_not_predict() {
    for net in [false, true] {
        let graph = bind(GRAPH, net).unwrap();
        let mut whole = AnimGraphInstance::new(Arc::clone(&graph));
        let mut split = AnimGraphInstance::new(Arc::clone(&graph));
        let (mut pa, mut pb) = (Pose::rest(&graph.skeleton), Pose::rest(&graph.skeleton));
        let (mut na, mut nb) = (Vec::new(), Vec::new());
        let mut moved = 0;
        for tick in 0..TICKS {
            inputs(&mut whole, tick);
            inputs(&mut split, tick);
            whole.evaluate(DT, &mut pa, &mut na).unwrap();
            let root = split.advance_logic(DT, &mut nb);
            split.pose(&mut pb).unwrap();
            assert_eq!(pa.hash(), pb.hash(), "pose at tick {tick} (net {net})");
            let ra = whole.root_motion();
            assert_eq!(
                (ra.translation_m.map(f32::to_bits), ra.yaw_rad.to_bits()),
                (root.translation_m.map(f32::to_bits), root.yaw_rad.to_bits()),
                "root motion at tick {tick}"
            );
            assert_eq!(root, split.root_motion());
            assert_eq!(na, nb, "notifies at tick {tick}");
            moved += usize::from(root.translation_m[2] != 0.0);
            assert!(!split.is_predicted());
        }
        assert!(moved > 300, "the graph gives root motion ({moved} ticks)");
        assert!(!na.is_empty());
    }
}

/// Field coverage of a run: each field of the stored state took a value other than its
/// default somewhere, so a load or store that dropped it would be seen.
#[derive(Default, Debug)]
struct Seen {
    previous: bool,
    previous_phase: bool,
    transition: bool,
    from_frozen: bool,
    fade_ticks: bool,
    state_ticks: bool,
    second_machine: bool,
    blend_in: bool,
    out_len: bool,
    out_ticks: bool,
    stopped: bool,
    montage_frozen: bool,
    root: bool,
    root_yaw_or_side: bool,
}

impl Seen {
    fn add(&mut self, m: &AnimNetMotion) {
        for mm in &m.machines {
            self.previous |= mm.previous.is_some();
            self.previous_phase |= mm.previous_phase != 0;
            self.transition |= mm.transition.is_some();
            self.from_frozen |= mm.from_frozen;
            self.fade_ticks |= mm.fade_ticks != 0;
            self.state_ticks |= mm.state_ticks != 0;
        }
        self.second_machine |= m.machines[1] != NetMachineMotion::default();
        self.blend_in |= m.montage.blend_in_ticks != 0;
        self.out_len |= m.montage.out_len_ticks != 0;
        self.out_ticks |= m.montage.out_ticks != 0;
        self.stopped |= m.montage.stopped;
        self.montage_frozen |= m.montage.from_frozen;
        self.root |= m.root.translation[2] != 0;
        self.root_yaw_or_side |=
            m.root.translation[0] != 0 || m.root.translation[1] != 0 || m.root.yaw != 0;
    }

    fn all(&self) -> bool {
        self.previous
            && self.previous_phase
            && self.transition
            && self.from_frozen
            && self.fade_ticks
            && self.state_ticks
            && self.second_machine
            && self.blend_in
            && self.out_len
            && self.out_ticks
            && self.stopped
            && self.montage_frozen
            && self.root
    }
}

/// A predicted instance: put in predicted mode by loading its own (fresh) state.
fn predicted(graph: &Arc<BoundGraph>) -> AnimGraphInstance {
    let mut inst = AnimGraphInstance::new(Arc::clone(graph));
    let fresh = AnimGraphInstance::new(Arc::clone(graph));
    let state = fresh.net_state().unwrap();
    inst.load_predicted(&state, &AnimNetMotion::default(), DT)
        .unwrap();
    assert!(inst.is_predicted());
    inst
}

fn bits(d: RootMotionDelta) -> ([u32; 3], u32) {
    (d.translation_m.map(f32::to_bits), d.yaw_rad.to_bits())
}

#[test]
fn load_predicted_after_advance_logic_round_trips_every_field() {
    let graph = bind(GRAPH, true).unwrap();
    let mut a = predicted(&graph);
    let mut seen = Seen::default();
    let mut notes = Vec::new();
    for tick in 0..TICKS {
        // The state stored after the last tick, loaded into a fresh instance of the graph (as
        // another peer, or a rollback that reloads it, would): it stores the same thing back.
        let stored = a.predicted_state().unwrap();
        let mut b = AnimGraphInstance::new(Arc::clone(&graph));
        b.load_predicted(&stored.0, &stored.1, DT).unwrap();
        assert_eq!(
            b.predicted_state(),
            Some(stored),
            "store after load, tick {tick}"
        );
        // Loading its own state changes nothing.
        let before = a.clone();
        a.load_predicted(&stored.0, &stored.1, DT).unwrap();
        assert_eq!(a.predicted_state(), before.predicted_state());

        // Then both carry on exactly: the same state, root delta and notifies.
        inputs(&mut a, tick);
        inputs(&mut b, tick);
        let mut nb = Vec::new();
        notes.clear();
        let ra = a.advance_logic(DT, &mut notes);
        let rb = b.advance_logic(DT, &mut nb);
        assert_eq!(bits(ra), bits(rb), "root delta at tick {tick}");
        assert_eq!(notes, nb, "notifies at tick {tick}");
        let (sa, sb) = (a.predicted_state().unwrap(), b.predicted_state().unwrap());
        assert_eq!(sa, sb, "after one tick from a load at tick {tick}");
        // What the graph reads of the carried seconds is the same to the bit.
        for m in 0..2 {
            assert_eq!(a.time_in_state(m).to_bits(), b.time_in_state(m).to_bits());
            assert_eq!(
                a.crossfade_weight(m).to_bits(),
                b.crossfade_weight(m).to_bits()
            );
        }
        assert_eq!(
            a.montage_weight("body").to_bits(),
            b.montage_weight("body").to_bits()
        );
        // The root delta it returns is on the grid and is what it stores.
        assert_eq!(bits(sa.1.root.delta()), bits(ra));
        assert!(!a.root_motion_clamped());
        seen.add(&sa.1);
    }
    assert!(seen.all(), "every stored field was exercised: {seen:?}");
}

#[test]
fn a_predicted_instance_reloaded_at_any_tick_matches_one_that_was_never_reloaded() {
    // The owner's re-simulation: a twin that kept going on its own, and one that reloads the
    // stored state from a diverged instance every 7 ticks. Both see the same inputs.
    let graph = bind(GRAPH, true).unwrap();
    let mut truth = predicted(&graph);
    let mut stored = Vec::new();
    let (mut n, mut pose) = (Vec::new(), Pose::rest(&graph.skeleton));
    for tick in 0..TICKS {
        inputs(&mut truth, tick);
        truth.advance_logic(DT, &mut n);
        truth.pose(&mut pose).unwrap();
        stored.push(truth.predicted_state().unwrap());
    }
    for every in [1usize, 7, 31] {
        let mut wrong = predicted(&graph);
        for tick in 0..TICKS {
            // A diverged instance: other inputs, a montage the truth never played.
            inputs(&mut wrong, tick);
            wrong.set_float("speed", 0.3).unwrap();
            if tick % 50 == 3 {
                wrong.play_montage("wave").unwrap();
            }
            wrong.advance_logic(DT, &mut n);
            if tick as usize % every == every - 1 && tick + 1 < TICKS {
                let (s, m) = stored[tick as usize];
                wrong.load_predicted(&s, &m, DT).unwrap();
                let mut twin = wrong.clone();
                // The next tick from the load matches the truth's.
                inputs(&mut twin, tick + 1);
                let r = twin.advance_logic(DT, &mut n);
                assert_eq!(
                    twin.predicted_state(),
                    Some(stored[tick as usize + 1]),
                    "reloaded every {every}, tick {}",
                    tick + 1
                );
                assert_eq!(bits(r), bits(stored[tick as usize + 1].1.root.delta()));
            }
        }
    }
}

#[test]
fn load_predicted_refuses_what_is_never_stored() {
    let graph = bind(GRAPH, true).unwrap();
    let mut inst = predicted(&graph);
    let (state, _) = inst.predicted_state().unwrap();
    let mut bad = |f: &dyn Fn(&mut AnimNetMotion)| {
        let mut m = AnimNetMotion::default();
        f(&mut m);
        let before = inst.predicted_state();
        assert!(inst.load_predicted(&state, &m, DT).is_err(), "{m:?}");
        assert_eq!(
            inst.predicted_state(),
            before,
            "a refused load changed nothing"
        );
    };
    // A fade with no transition, a transition into another state, one out of range, a fade
    // from both a state and a frozen pose, blends with no montage.
    bad(&|m| m.machines[0].fade_ticks = 3);
    bad(&|m| m.machines[0].previous = Some(1));
    bad(&|m| {
        m.machines[0].transition = Some(0);
        m.machines[0].previous = Some(1);
    });
    bad(&|m| {
        m.machines[0].transition = Some(99);
        m.machines[0].from_frozen = true;
    });
    bad(&|m| {
        m.machines[0].transition = Some(3);
        m.machines[0].previous = Some(0);
        m.machines[0].from_frozen = true;
    });
    bad(&|m| m.montage.blend_in_ticks = 1);
    // A graph not bound for the network has no predicted state.
    let plain = AnimGraphInstance::new(bind(GRAPH, false).unwrap());
    assert!(plain.predicted_state().is_none());
    let mut plain = plain;
    assert!(plain
        .load_predicted(&state, &AnimNetMotion::default(), DT)
        .is_err());
}

#[test]
fn bind_net_refuses_an_eased_float_that_is_not_networked_on_a_root_motion_graph() {
    let local = GRAPH.replace(
        r#"(name: "busy", kind: Bool(false)),"#,
        r#"(name: "busy", kind: Bool(false)), (name: "lean", kind: Float(0.0), ease_s: 0.2),"#,
    );
    let err = bind(&local, true).unwrap_err().to_string();
    assert!(err.contains("eased but not networked"), "{err}");
    // Networked, or not eased, it binds; so does a graph with no root-motion content.
    assert!(bind(
        &local.replace("ease_s: 0.2)", "ease_s: 0.2, net: Some((0.0, 1.0)))"),
        true
    )
    .is_ok());
    assert!(bind(&local.replace(", ease_s: 0.2)", ")"), true).is_ok());
    assert!(bind(
        &local.replace("root_motion: true", "root_motion: false"),
        true
    )
    .is_ok());
    // Bound without the network, nothing is refused.
    assert!(bind(&local, false).is_ok());
}

#[test]
fn root_motion_out_of_the_grid_is_clamped_and_reported() {
    // A lunge that travels 200 m in a second moves far more than 2 m a tick.
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let mut list = clips(&skeleton);
    list.retain(|c| c.name != "lunge");
    list.push(Arc::new(
        AnimClip::from_ir(&biped_cycle("lunge", 1.0, 0.3, 200.0), &skeleton).unwrap(),
    ));
    let graph = AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind_net(skeleton, |n| list.iter().find(|c| c.name == n).cloned())
        .unwrap();
    let mut inst = predicted(&graph);
    inst.play_montage("lunge").unwrap();
    let mut clamped = 0;
    for _ in 0..20 {
        let r = inst.advance_logic(DT, &mut Vec::new());
        if inst.root_motion_clamped() {
            clamped += 1;
            assert_eq!(r.translation_m[2], 32767.0 * ROOT_TRANSLATION_STEP_M);
        }
    }
    assert!(clamped > 0);
}

#[test]
fn anim_evaluate_only_poses_an_entity_whose_logic_steps_elsewhere() {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    AnimationPlugin::default().install(&mut world);
    // The viewer is far away, and a pin asks for Quarter: an external entity is posed at Full.
    world.insert_resource(AnimLodViewer(WorldPos(DVec3::new(500.0, 0.0, 0.0))));
    let graph = bind(GRAPH, true).unwrap();
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(WorldPos(DVec3::new(0.0, 0.0, 0.0))))
        .unwrap();
    let mut inst = predicted(&graph);
    inst.set_float("speed", 3.0).unwrap();
    world.insert(e, inst).unwrap();
    world.insert(e, Pose::default()).unwrap();
    world.insert(e, AnimLodPin(AnimLod::Quarter)).unwrap();
    world.insert(e, AnimExternalStep).unwrap();
    let marker = RootMotionDelta {
        translation_m: [0.5, 0.0, 0.0],
        yaw_rad: 0.0,
    };
    world.insert(e, marker).unwrap();
    for tick in 0..30 {
        // The prediction step's part, by hand: the logic, every tick.
        let mut notes = Vec::new();
        let inst = world.get_mut::<AnimGraphInstance>(e).unwrap();
        inputs(inst, tick);
        inst.advance_logic(DT, &mut notes);
        let logic = inst.predicted_state();
        let mut expected = Pose::default();
        inst.clone().pose(&mut expected).unwrap();
        world.run_schedule();
        let inst = world.get::<AnimGraphInstance>(e).unwrap();
        assert_eq!(
            inst.predicted_state(),
            logic,
            "anim.evaluate stepped the logic"
        );
        assert_eq!(world.get::<Pose>(e).unwrap().hash(), expected.hash());
        assert_eq!(world.get::<RootMotionDelta>(e), Some(&marker));
        assert!(world.get::<AnimNotifies>(e).is_none());
        let stats = world.resource::<AnimStats>().unwrap();
        assert_eq!(stats.lods[AnimLod::Full.index()], 1);
        assert_eq!(stats.interpolated, 0);
    }
    // Without the marker the same entity evaluates, at the pinned rate.
    world.remove::<AnimExternalStep>(e).unwrap();
    let before = world.get::<AnimGraphInstance>(e).unwrap().net_state();
    for _ in 0..4 {
        world.run_schedule();
    }
    assert_ne!(
        world.get::<AnimGraphInstance>(e).unwrap().net_state(),
        before
    );
    assert_eq!(
        world.resource::<AnimStats>().unwrap().lods[AnimLod::Quarter.index()],
        1
    );
}

/// A pawn that starts being predicted (a bot handed to a player): `begin_predicting` puts an
/// instance stepped by `step` in predicted mode from its own state, at any tick, mid-crossfade
/// or mid-montage, so that its stored state reloads exactly and the twin that reloads it
/// steps on like the original. It does nothing to an instance already predicted, or to a
/// graph not bound for the network.
#[test]
fn begin_predicting_puts_a_stepped_instance_on_the_predicted_grid() {
    let graph = bind(GRAPH, true).unwrap();
    let (mut n, mut pose) = (Vec::new(), Pose::rest(&graph.skeleton));
    let mut out = Pose::rest(&graph.skeleton);
    for start in [0u32, 1, 17, 52, 90, 151] {
        let mut inst = AnimGraphInstance::new(Arc::clone(&graph));
        for tick in 0..start {
            inputs(&mut inst, tick);
            if tick == 50 {
                inst.play_montage("wave").unwrap();
            }
            inst.evaluate(DT, &mut out, &mut n).unwrap();
        }
        inst.begin_predicting(DT);
        assert!(inst.is_predicted(), "start {start}");
        let stored = inst.predicted_state().unwrap();
        // Already predicted: nothing changes.
        inst.begin_predicting(DT);
        assert_eq!(inst.predicted_state(), Some(stored), "start {start}");
        let mut twin = AnimGraphInstance::new(Arc::clone(&graph));
        twin.load_predicted(&stored.0, &stored.1, DT).unwrap();
        assert_eq!(twin.predicted_state(), Some(stored), "start {start}");
        // On the grid already: what the graph reads, and the pose, are the reloaded twin's to
        // the bit before either steps.
        for m in 0..2 {
            assert_eq!(
                inst.time_in_state(m).to_bits(),
                twin.time_in_state(m).to_bits(),
                "start {start}"
            );
            assert_eq!(
                inst.crossfade_weight(m).to_bits(),
                twin.crossfade_weight(m).to_bits(),
                "start {start}"
            );
        }
        assert_eq!(
            inst.montage_weight("body").to_bits(),
            twin.montage_weight("body").to_bits(),
            "start {start}"
        );
        inst.pose(&mut pose).unwrap();
        twin.pose(&mut out).unwrap();
        assert_eq!(pose.hash(), out.hash(), "start {start}");
        for tick in start..start + 40 {
            inputs(&mut inst, tick);
            inputs(&mut twin, tick);
            let a = inst.advance_logic(DT, &mut n);
            let b = twin.advance_logic(DT, &mut n);
            assert_eq!(bits(a), bits(b), "start {start}, tick {tick}");
            assert_eq!(
                inst.predicted_state(),
                twin.predicted_state(),
                "start {start}, tick {tick}"
            );
            inst.pose(&mut pose).unwrap();
            twin.pose(&mut out).unwrap();
            assert_eq!(pose.hash(), out.hash(), "start {start}, tick {tick}");
        }
    }
    let local = bind(GRAPH, false).unwrap();
    let mut inst = AnimGraphInstance::new(local);
    inst.begin_predicting(DT);
    assert!(!inst.is_predicted());
}
