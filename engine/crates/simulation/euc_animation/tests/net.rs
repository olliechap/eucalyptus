//! Animation net state (ANIM-08): `AnimNetState`, `restore`, net binding, the stable graph
//! hash and replayed ticks.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose, WALKER_GRAPH};
use euc_animation::*;
use euc_math::{Quat, Transform};

const DT: f32 = 1.0 / 60.0;
const FADE: f32 = 0.25;

/// Two machines (`main`, and `inner` nested in `main`'s `busy` state), an eased networked
/// `speed`, a local bool and a slot with a montage.
const GRAPH: &str = r#"(
    version: 1,
    name: "net",
    parameters: [
        (name: "speed", kind: Float(0.0), ease_s: 0.15, net: Some((0.0, 4.0))),
        (name: "still", kind: Bool(false)),
        (name: "busy", kind: Bool(false)),
    ],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk", notifies: [(time: 0.1, kind: Footstep("foot_l"))]))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk")], speed_sync: true)),
        (name: "rest", node: Clip((clip: "idle"))),
        (name: "step", node: Clip((clip: "walk"))),
        (name: "pose", node: Clip((clip: "lean", looping: false))),
        (name: "inner", node: Machine("inner")),
        (name: "main", node: Machine("main")),
        (name: "body", node: Slot(name: "body", input: "main")),
    ],
    machines: [
        (
            name: "main",
            default: "moves",
            states: [(name: "moves", node: "moves"), (name: "still", node: "rest"), (name: "busy", node: "inner")],
            transitions: [
                (from: "moves", to: "still", duration: 0.2, when: [IsTrue("still")]),
                (from: "still", to: "moves", duration: 0.2, when: [IsFalse("still")]),
                (from: "*", to: "busy", duration: 0.1, when: [IsTrue("busy")]),
                (from: "busy", to: "moves", duration: 0.1, when: [IsFalse("busy")]),
            ],
        ),
        (
            name: "inner",
            default: "step",
            states: [(name: "step", node: "step"), (name: "pose", node: "pose")],
            transitions: [(from: "step", to: "pose", duration: 0.1, when: [ExitTime(0.9)])],
        ),
    ],
    root: "body",
    montages: [
        (name: "wave", clip: "wave", slot: "body", blend_in: 0.1, blend_out: 0.2,
         notifies: [(time: 0.3, kind: Cue("hi"))], sections: [
            (name: "up", start: 0.0),
            (name: "down", start: 0.5),
        ]),
    ],
)"#;

fn clips(skeleton: &Skeleton) -> Vec<Arc<AnimClip>> {
    [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 0.0),
        biped_pose("lean", 0.8, 0.4, 0.6),
        biped_pose("wave", 1.0, -0.5, 0.3),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, skeleton).unwrap()))
    .collect()
}

fn bind_net(text: &str) -> Result<Arc<BoundGraph>, AnimError> {
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips = clips(&skeleton);
    AnimGraph::from_ron(text)?.bind_net(skeleton, |name| {
        clips.iter().find(|c| c.name == name).cloned()
    })
}

fn bind_plain(text: &str) -> Result<Arc<BoundGraph>, AnimError> {
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips = clips(&skeleton);
    AnimGraph::from_ron(text)?.bind(skeleton, |name| {
        clips.iter().find(|c| c.name == name).cloned()
    })
}

struct Rig {
    inst: AnimGraphInstance,
    pose: Pose,
    notifies: Vec<AnimNotify>,
    /// Gameplay starts the montage at tick 110.
    plays_montage: bool,
}

impl Rig {
    fn new(graph: &Arc<BoundGraph>) -> Self {
        Self {
            inst: AnimGraphInstance::new(Arc::clone(graph)),
            pose: Pose::rest(&graph.skeleton),
            notifies: Vec::new(),
            plays_montage: true,
        }
    }

    /// The inputs gameplay sets at `tick`, then one evaluated tick. `bias` is added to the
    /// speed, for a server that saw slightly different movement.
    fn inputs(&mut self, tick: u32, bias: f32) {
        let speed = match tick {
            0..=29 => tick as f32 * 0.05,
            30..=89 => 1.5,
            _ => 1.0,
        } + bias;
        self.inst.set_float("speed", speed).unwrap();
        let still = (60..64).contains(&tick) || (80..96).contains(&tick);
        self.inst.set_bool("still", still).unwrap();
        self.inst
            .set_bool("busy", (130..170).contains(&tick))
            .unwrap();
        if tick == 110 && self.plays_montage {
            self.inst.play_montage("wave").unwrap();
        }
    }

    fn tick(&mut self, tick: u32, bias: f32) {
        self.inputs(tick, bias);
        self.inst
            .evaluate(DT, &mut self.pose, &mut self.notifies)
            .unwrap();
    }

    fn replay(&mut self, tick: u32) {
        self.inputs(tick, 0.0);
        self.inst.evaluate_replay(DT, &mut self.pose).unwrap();
    }

    fn net(&self) -> AnimNetState {
        self.inst.net_state().unwrap()
    }

    fn models(&self) -> Vec<Transform> {
        let skeleton = &self.inst.graph().skeleton;
        let mut out = vec![Transform::IDENTITY; skeleton.len()];
        self.pose.model_transforms(skeleton, &mut out);
        out
    }
}

fn hash(g: &BoundGraph) -> u64 {
    g.net_hash().unwrap()
}

fn angle(a: Quat, b: Quat) -> f32 {
    let dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    2.0 * dot.abs().min(1.0).acos()
}

fn mul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

/// Largest per-bone distance (m) and angle (rad) between two model-space poses.
fn pose_gap(a: &[Transform], b: &[Transform]) -> (f32, f32) {
    a.iter().zip(b).fold((0.0f32, 0.0f32), |(d, r), (x, y)| {
        (
            d.max((x.translation - y.translation).length()),
            r.max(angle(x.rotation, y.rotation)),
        )
    })
}

/// How much more one tick moved each bone in `a` than in `b`: distance (m) and angle (rad).
fn step_excess(a: (&[Transform], &[Transform]), b: (&[Transform], &[Transform])) -> (f32, f32) {
    let mut out = (0.0f32, 0.0f32);
    for i in 0..a.0.len() {
        let da = a.1[i].translation - a.0[i].translation;
        let db = b.1[i].translation - b.0[i].translation;
        let ra = mul(a.1[i].rotation, a.0[i].rotation.inverse());
        let rb = mul(b.1[i].rotation, b.0[i].rotation.inverse());
        out.0 = out.0.max((da - db).length());
        out.1 = out.1.max(angle(ra, rb));
    }
    out
}

#[test]
fn the_net_state_round_trips_and_a_restored_instance_carries_on_exactly() {
    let graph = bind_net(GRAPH).unwrap();
    let mut server = Rig::new(&graph);
    let mut seen_busy = false;
    let mut seen_montage = false;
    for t in 0..220 {
        server.tick(t, 0.0);
        let net = server.net();
        seen_busy |= net.machines[0].unwrap().state == 2;
        seen_montage |= net.montage.is_some();
        let mut fresh = Rig::new(&graph);
        fresh.inst.restore(&net, hash(&graph), 0.0).unwrap();
        assert_eq!(
            fresh.net(),
            net,
            "tick {t}: restore then net_state is the identity"
        );
    }
    assert!(
        seen_busy && seen_montage,
        "the script reaches both machines and the montage"
    );

    // Restored at ticks outside and inside a crossfade (and a montage the client never
    // started), the client's net state is the server's at every later tick, and its pose is
    // within 1 mm of the server's outside a blend.
    for at in [20u32, 45, 61, 82, 112, 135] {
        let mut server = Rig::new(&graph);
        let mut client = Rig::new(&graph);
        // The client saw other movement, and never played the montage.
        client.plays_montage = false;
        for t in 0..=at {
            server.tick(t, 0.0);
            client.tick(t, 0.3);
        }
        client.plays_montage = true;
        client
            .inst
            .restore(&server.net(), hash(&graph), 0.0)
            .unwrap();
        assert_eq!(client.net(), server.net());
        let mut close_ticks = 0;
        for t in at + 1..220 {
            server.tick(t, 0.0);
            client.tick(t, 0.0);
            assert_eq!(client.net(), server.net(), "restored at {at}, tick {t}");
            let blending = (0..2).any(|m| server.inst.crossfade_weight(m) < 1.0)
                || (0..2).any(|m| client.inst.crossfade_weight(m) < 1.0)
                || server.inst.montage_weight("body") > 0.0
                || client.inst.montage_weight("body") > 0.0;
            if !blending {
                let (d, _) = pose_gap(&server.models(), &client.models());
                assert!(
                    d <= 1e-3,
                    "restored at {at}, tick {t}: {d} m from the server"
                );
                close_ticks += 1;
            }
        }
        assert!(
            close_ticks > 30,
            "restored at {at}: {close_ticks} ticks compared"
        );
    }
}

#[test]
fn restore_refuses_a_state_the_graph_does_not_have() {
    let graph = bind_net(GRAPH).unwrap();
    let mut rig = Rig::new(&graph);
    for t in 0..40 {
        rig.tick(t, 0.0);
    }
    let good = rig.net();
    let before = rig.net();
    let h = hash(&graph);
    let mut cases: Vec<(AnimNetState, u64)> = vec![(good, h ^ 1)];
    let mut s = good;
    s.machines[0] = Some(NetMachine { state: 3, phase: 0 });
    cases.push((s, h));
    let mut s = good;
    s.machines[1] = None;
    cases.push((s, h));
    let mut s = good;
    s.params[1] = Some(7);
    cases.push((s, h));
    let mut s = good;
    s.params[0] = None;
    cases.push((s, h));
    let mut s = good;
    s.montage = Some(NetMontage {
        montage: 1,
        section: 0,
        time: 0,
    });
    cases.push((s, h));
    let mut s = good;
    s.montage = Some(NetMontage {
        montage: 0,
        section: 2,
        time: 0,
    });
    cases.push((s, h));
    for (i, (state, h)) in cases.iter().enumerate() {
        let r = rig.inst.restore(state, *h, FADE);
        assert!(r.is_err(), "case {i} was accepted");
        assert_eq!(rig.net(), before, "case {i} changed the instance");
    }
    assert!(matches!(
        rig.inst.restore(&good, h ^ 1, FADE),
        Err(AnimError::NetGraphMismatch { .. })
    ));
    // A graph bound without `bind_net` has no net state and refuses one.
    let plain = bind_plain(GRAPH).unwrap();
    let mut local = AnimGraphInstance::new(plain);
    assert_eq!(local.net_state(), None);
    assert!(local.restore(&good, h, FADE).is_err());
}

#[test]
fn bind_net_refuses_what_the_net_state_cannot_carry() {
    let edit = |from: &str, to: &str| {
        assert!(GRAPH.contains(from), "{from}");
        GRAPH.replacen(from, to, 1)
    };
    let three_machines = edit(
        r#"(name: "pose", node: Clip((clip: "lean", looping: false))),"#,
        r#"(name: "pose", node: Machine("third")),"#,
    )
    .replacen(
        "    ],\n    root:",
        r#"        (name: "third", default: "a", states: [(name: "a", node: "rest")], transitions: []),
    ],
    root:"#,
        1,
    );
    let five_params = edit(
        r#"(name: "still", kind: Bool(false)),"#,
        r#"(name: "still", kind: Bool(false)),
        (name: "a", kind: Float(0.0), net: Some((0.0, 1.0))),
        (name: "b", kind: Float(0.0), net: Some((0.0, 1.0))),
        (name: "c", kind: Float(0.0), net: Some((0.0, 1.0))),
        (name: "d", kind: Float(0.0), net: Some((0.0, 1.0))),"#,
    );
    let bool_param = edit(
        r#"(name: "still", kind: Bool(false)),"#,
        r#"(name: "still", kind: Bool(false), net: Some((0.0, 1.0))),"#,
    );
    let empty_range = edit("net: Some((0.0, 4.0))", "net: Some((4.0, 4.0))");
    let lerp_state = edit(
        r#"(name: "rest", node: Clip((clip: "idle"))),"#,
        r#"(name: "rest", node: Blend(a: "idle", b: "step", weight: Const(0.5))),"#,
    );
    let free_clip = edit(
        r#"(name: "body", node: Slot(name: "body", input: "main")),"#,
        r#"(name: "body", node: Slot(name: "body", input: "both")),
        (name: "extra", node: Clip((clip: "wave"))),
        (name: "both", node: Blend(a: "main", b: "extra", weight: Const(0.3))),"#,
    );
    let state_time = edit("[ExitTime(0.9)]", "[StateTime(0.5)]");
    let two_slots = edit(
        r#"(name: "body", node: Slot(name: "body", input: "main")),"#,
        r#"(name: "body", node: Slot(name: "body", input: "arms")),
        (name: "arms", node: Slot(name: "arms", input: "main")),"#,
    );
    for (name, text, why) in [
        ("three machines", three_machines, "machines"),
        ("five params", five_params, "networked parameters"),
        ("a bool param", bool_param, "not a float"),
        ("an empty range", empty_range, "range is empty"),
        ("a lerp state", lerp_state, "not locked"),
        ("a free clip", free_clip, "outside a machine state"),
        ("a StateTime", state_time, "StateTime"),
        ("two slots", two_slots, "slots"),
    ] {
        bind_plain(&text).unwrap_or_else(|e| panic!("{name} binds without the net: {e}"));
        match bind_net(&text) {
            Err(AnimError::Graph(msg)) => assert!(msg.contains(why), "{name}: {msg}"),
            other => panic!("{name}: {other:?}"),
        }
    }
    assert!(bind_net(GRAPH).unwrap().is_networked());
    assert!(!bind_plain(GRAPH).unwrap().is_networked());
}

#[test]
fn the_graph_hash_is_stable_and_follows_skeleton_and_clips() {
    // FNV-1a over the canonical RON: the same on every build and toolchain. Recorded once.
    let walker = AnimGraph::from_ron(WALKER_GRAPH).unwrap();
    assert_eq!(walker.content_hash(), 0x559b_9753_c274_1ce5);
    let canonical = AnimGraph::from_ron(&walker.to_ron().unwrap()).unwrap();
    assert_eq!(canonical.content_hash(), walker.content_hash());
    assert_eq!(
        AnimGraph::cook(WALKER_GRAPH).unwrap().hash,
        walker.content_hash()
    );

    let graph = bind_net(GRAPH).unwrap();
    assert_eq!(hash(&graph), hash(&bind_net(GRAPH).unwrap()));
    // A clip of another length changes what a phase means, so the identity changes.
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let mut other = clips(&skeleton);
    other[1] = Arc::new(AnimClip::from_ir(&biped_cycle("walk", 1.1, 0.5, 0.0), &skeleton).unwrap());
    let longer = AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind_net(skeleton, |n| other.iter().find(|c| c.name == n).cloned())
        .unwrap();
    assert_ne!(hash(&longer), hash(&graph));
    // So does the graph's content.
    let edited = bind_net(&GRAPH.replace("duration: 0.2", "duration: 0.25")).unwrap();
    assert_ne!(hash(&edited), hash(&graph));
}

/// Across a restore, how much more each bone moves in a tick than in an uncorrected twin, with
/// the fade and without it (m, rad). The server saw `bias` m/s more speed for the last
/// `diverged` ticks; the client gets its state `LAG` ticks old, restores it at `restore_at`
/// and replays to the present. With `again`, the server keeps the bias and the client restores
/// a second time that many ticks later, inside the first restore's fade.
fn restore_excess(
    restore_at: u32,
    diverged: u32,
    bias: f32,
    again: Option<u32>,
) -> ((f32, f32), (f32, f32)) {
    const LAG: u32 = 6;
    let graph = bind_net(GRAPH).unwrap();
    let mut server = Rig::new(&graph);
    let mut client = Rig::new(&graph);
    let mut twin = Rig::new(&graph);
    let mut confirmed = Vec::new();
    for t in 0..=restore_at {
        // The server saw faster movement for the last DIVERGED ticks: the owner compares
        // every confirmed tick, so it restores about a round trip after a divergence starts.
        server.tick(t, if t + diverged > restore_at { bias } else { 0.0 });
        confirmed.push(server.net());
        client.tick(t, 0.0);
        twin.tick(t, 0.0);
    }
    let mut cut = Rig::new(&graph);
    for t in 0..=restore_at {
        cut.tick(t, 0.0);
    }
    // The client gets the server's state LAG ticks old, restores it, replays to the present.
    let past = confirmed[(restore_at - LAG) as usize];
    let mut worst = (0.0f32, 0.0f32);
    let mut worst_cut = (0.0f32, 0.0f32);
    let (mut prev_c, mut prev_t, mut prev_x) = (client.models(), twin.models(), cut.models());
    for (rig, fade) in [(&mut client, FADE), (&mut cut, 0.0)] {
        rig.inst.restore(&past, hash(&graph), fade).unwrap();
        for t in restore_at - LAG + 1..=restore_at {
            rig.replay(t);
        }
    }
    assert_ne!(client.net(), twin.net(), "the correction changed nothing");
    for t in restore_at + 1..restore_at + 40 {
        // The second correction comes, like the first, before the tick that draws it: the
        // server state for LAG ticks ago, restored and replayed up to the last tick.
        if again.is_some_and(|k| t == restore_at + k + 1) {
            let past = confirmed[(t - 1 - LAG) as usize];
            for (rig, fade) in [(&mut client, FADE), (&mut cut, 0.0)] {
                let before = rig.net();
                rig.inst.restore(&past, hash(&graph), fade).unwrap();
                for r in t - LAG..t {
                    rig.replay(r);
                }
                assert_ne!(rig.net(), before, "the second correction changed nothing");
            }
        }
        if again.is_some_and(|k| t <= restore_at + k) {
            server.tick(t, bias);
            confirmed.push(server.net());
        }
        client.tick(t, 0.0);
        twin.tick(t, 0.0);
        cut.tick(t, 0.0);
        let (c, w, x) = (client.models(), twin.models(), cut.models());
        let e = step_excess((&prev_c, &c), (&prev_t, &w));
        let ex = step_excess((&prev_x, &x), (&prev_t, &w));
        worst = (worst.0.max(e.0), worst.1.max(e.1));
        worst_cut = (worst_cut.0.max(ex.0), worst_cut.1.max(ex.1));
        (prev_c, prev_t, prev_x) = (c, w, x);
    }
    (worst, worst_cut)
}

#[test]
fn a_restore_fades_from_the_drawn_pose_within_the_bound() {
    // The ruling's bound: across a restore, no bone's per-tick change exceeds that of an
    // uncorrected twin by more than 1 cm or 2 degrees. Steady locomotion, mid-crossfade (80
    // starts one into `still`), and fading out of a frozen pose (the `still` toggle at 60..64
    // interrupts a crossfade).
    // A speed mispredicted by 0.3 m/s, caught 12 ticks (200 ms) after it began.
    for (at, label) in [
        (50, "steady"),
        (84, "mid-crossfade"),
        (66, "from a frozen pose"),
    ] {
        let (faded, cut) = restore_excess(at, 12, 0.3, None);
        assert!(
            faded.0 <= 0.01 && faded.1 <= 2f32.to_radians(),
            "{label}: {:.4} m, {:.3} deg over the twin",
            faded.0,
            faded.1.to_degrees()
        );
        // Without the fade the same correction moves a bone much further in one tick: the
        // bound is the fade's doing, not a correction too small to see.
        assert!(
            cut.0 > faded.0 * 3.0,
            "{label}: cut {cut:?}, faded {faded:?}"
        );
    }
}

/// The ruling's bound for any correction (R6 b): the faded excess is at most 1 cm or 30% of
/// the cut's, whichever is larger, and likewise 2 degrees or 30% of the cut's angle.
fn within_scaled_bound(label: &str, faded: (f32, f32), cut: (f32, f32)) {
    println!(
        "{label}: faded {:.4} m {:.3} deg, cut {:.4} m {:.3} deg",
        faded.0,
        faded.1.to_degrees(),
        cut.0,
        cut.1.to_degrees()
    );
    assert!(
        faded.0 <= 0.01f32.max(0.3 * cut.0) && faded.1 <= 2f32.to_radians().max(0.3 * cut.1),
        "{label}: faded {faded:?}, cut {cut:?}"
    );
}

/// The excess over the twin for larger corrections: the fade's excess grows with the
/// correction, and stays within the scaled bound. `cargo test -p euc_animation --test net
/// restore_fade_sweep -- --nocapture` prints the table.
#[test]
fn restore_fade_sweep() {
    for (d, b) in [(9, 0.3), (12, 0.3), (12, 0.5), (24, 0.3), (50, 0.12)] {
        for (at, label) in [
            (50, "steady"),
            (84, "mid-crossfade"),
            (66, "from a frozen pose"),
        ] {
            let (f, c) = restore_excess(at, d, b, None);
            within_scaled_bound(
                &format!("{label:>18}, diverged {d:>2} ticks, +{b} m/s"),
                f,
                c,
            );
        }
    }
}

#[test]
fn a_restore_inside_a_fade_fades_from_what_is_drawn() {
    // A second correction 2 to 6 ticks into the first one's fade: the drawn pose fades on
    // from the first fade's blend, it does not cut to the second fade's start.
    for k in 2..=6 {
        for (at, label) in [(50, "steady"), (84, "mid-crossfade")] {
            let (f, c) = restore_excess(at, 12, 0.3, Some(k));
            within_scaled_bound(&format!("{label:>13}, again after {k} ticks"), f, c);
        }
    }
}

#[test]
fn an_eased_networked_param_reaches_its_target() {
    // Eased toward the same speed from below and from above, both land on the target's grid
    // step: neither stalls a step short of it.
    let graph = bind_net(GRAPH).unwrap();
    let settle = |from: f32| {
        let mut rig = Rig::new(&graph);
        rig.inst.set_float("speed", from).unwrap();
        for _ in 0..300 {
            rig.inst
                .evaluate(DT, &mut rig.pose, &mut rig.notifies)
                .unwrap();
        }
        rig.inst.set_float("speed", 1.234_567).unwrap();
        for _ in 0..600 {
            rig.inst
                .evaluate(DT, &mut rig.pose, &mut rig.notifies)
                .unwrap();
        }
        rig.net().params[0]
    };
    assert_eq!(settle(0.0), settle(4.0));
}

#[test]
fn replayed_ticks_fire_no_notifies() {
    let graph = bind_net(GRAPH).unwrap();
    let mut rig = Rig::new(&graph);
    for t in 0..100 {
        rig.tick(t, 0.0);
    }
    let start = rig.net();
    rig.notifies.clear();
    // Replay 40 ticks with the montage: footsteps, its cue and its end all cross.
    for t in 100..180 {
        rig.replay(t);
    }
    assert!(rig.notifies.is_empty(), "{:?}", rig.notifies);
    // Nor does the next live tick report what ended during the replay.
    rig.tick(180, 0.0);
    assert!(
        !rig.notifies
            .iter()
            .any(|n| matches!(n, AnimNotify::ActionFinished { .. })),
        "{:?}",
        rig.notifies
    );
    rig.notifies.clear();
    // The same ticks evaluated do fire them, so the replay really crossed them.
    let mut live = Rig::new(&graph);
    live.inst.restore(&start, hash(&graph), 0.0).unwrap();
    for t in 100..=180 {
        live.tick(t, 0.0);
    }
    assert_eq!(live.net(), rig.net());
    let footsteps = live
        .notifies
        .iter()
        .filter(|n| matches!(n, AnimNotify::Footstep { .. }))
        .count();
    let finished = live
        .notifies
        .iter()
        .filter(|n| matches!(n, AnimNotify::ActionFinished { .. }))
        .count();
    assert!(footsteps > 0 && finished == 1, "{:?}", live.notifies);
}

#[test]
fn a_remote_follows_the_drawn_state_and_crossfades_locally() {
    let graph = bind_net(GRAPH).unwrap();
    let mut server = Rig::new(&graph);
    // The remote gets no inputs: only the state drawn for it, here the server's own each tick.
    let mut remote = Rig::new(&graph);
    let (mut close_ticks, mut changes, mut crossfaded) = (0, 0, 0);
    for t in 0..220 {
        server.tick(t, 0.0);
        let drawn = server.net();
        let before = remote.inst.net_state().unwrap();
        remote.inst.follow(&drawn, hash(&graph)).unwrap();
        remote
            .inst
            .evaluate(DT, &mut remote.pose, &mut remote.notifies)
            .unwrap();
        let shown = remote.net();
        assert_eq!(shown.machines, drawn.machines, "tick {t}");
        assert_eq!(shown.params, drawn.params, "tick {t}");
        if drawn.montage.is_some() {
            assert_eq!(shown.montage, drawn.montage, "tick {t}");
        }
        if before.machines[0].map(|m| m.state) != drawn.machines[0].map(|m| m.state) {
            changes += 1;
            // A state change crossfades on the remote with the graph's transition time.
            if remote.inst.crossfade_weight(0) < 1.0 {
                crossfaded += 1;
            }
        }
        let blending = (0..2).any(|m| server.inst.crossfade_weight(m) < 1.0)
            || (0..2).any(|m| remote.inst.crossfade_weight(m) < 1.0)
            || server.inst.montage_weight("body") > 0.0
            || remote.inst.montage_weight("body") > 0.0;
        if !blending {
            let (d, _) = pose_gap(&server.models(), &remote.models());
            assert!(d <= 1e-3, "tick {t}: the remote is {d} m from the server");
            close_ticks += 1;
        }
    }
    assert!(
        changes >= 4 && crossfaded == changes,
        "{changes} changes, {crossfaded} faded"
    );
    assert!(close_ticks > 100, "{close_ticks} ticks compared");
    // It plays: footsteps fire on the remote as on the server, give or take one at a change.
    let steps = |r: &Rig| {
        r.notifies
            .iter()
            .filter(|n| matches!(n, AnimNotify::Footstep { .. }))
            .count() as i64
    };
    assert!(steps(&server) >= 2, "{}", steps(&server));
    assert!((steps(&server) - steps(&remote)).abs() <= 1);
    // Driving holds until it is released: a tick with no new state runs no transitions,
    // although `busy` set locally would fire one.
    assert!(remote.inst.is_driven());
    let held = remote.net().machines[0].map(|m| m.state);
    remote.inst.set_bool("busy", true).unwrap();
    for _ in 0..5 {
        remote
            .inst
            .evaluate(DT, &mut remote.pose, &mut remote.notifies)
            .unwrap();
        assert_eq!(remote.net().machines[0].map(|m| m.state), held);
    }
    remote.inst.release();
    assert!(!remote.inst.is_driven());
    remote
        .inst
        .evaluate(DT, &mut remote.pose, &mut remote.notifies)
        .unwrap();
    assert_ne!(remote.net().machines[0].map(|m| m.state), held);
    // A state for another graph is refused and changes nothing.
    let now = remote.net();
    assert!(remote.inst.follow(&now, hash(&graph) ^ 1).is_err());
    remote
        .inst
        .evaluate(0.0, &mut remote.pose, &mut remote.notifies)
        .unwrap();
}
