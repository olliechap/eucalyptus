//! ANIM-20b: predicted root motion in a full session (`reviews/p4m-b5-pr695-review-b.md` R12
//! to R17). The pawns play `net_pawn_root_graph` (root-motion locomotion and a root-motion
//! `lunge`); prediction steps each owned pawn's graph logic on the server and the client's own
//! pawn on the client, so both apply the same root motion every tick.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use euc_animation::{
    AnimExternalStep, AnimGraphInstance, AnimNotifies, AnimNotify, Pose, RootMotionDelta,
};
use euc_ecs::{Entity, Resource, With, World};
use euc_gameplay::PawnInput;
use euc_gameplay_net::{
    NetAnim, NetAnimLibrary, NetAnimMotion, NetAnimPredict, NetAnimStats, NetPawn, NetSide,
};
use euc_math::Transform;
use euc_netcode::{Drawn, Predicted, Prediction, PredictionContext};
use euc_replication::ReplicationRegistry;

/// Each side's predicted pawns' mirrors after every tick ANIM_PREDICT stepped (a re-simulated
/// tick overwrites its first prediction), and the notifies of first-time ticks.
#[derive(Default)]
struct AnimLog {
    rows: BTreeMap<u64, Vec<(NetAnim, NetAnimMotion)>>,
    /// Re-simulated ticks on which `gameplay_net.anim_predict` wrote `AnimNotifies` (the
    /// montage hook takes them off first): there must be none.
    resim_notifies: u64,
    /// The latest tick re-simulated after a rollback, if any (review S1: a clean link has none
    /// after the hand-over, so no re-simulation overwrote a compared row).
    last_resim: Option<u64>,
    footsteps: BTreeMap<u64, u32>,
    finished: BTreeMap<u64, u32>,
}

impl Resource for AnimLog {}

fn owned(world: &mut World) -> Vec<Entity> {
    let mut v: Vec<Entity> = world
        .query_filtered::<Entity, (With<Predicted>, With<NetAnimMotion>)>()
        .iter(world)
        .collect();
    v.sort_unstable_by_key(|e| e.to_bits());
    v
}

/// The montage from input, before the physics step (and so before `gameplay_net.anim_predict`):
/// `reload` held with nothing on the slot starts the `lunge`. A function of the tick's input
/// and the predicted state only, so a re-simulation starts it on the same tick (R13 on inputs).
/// Then the record, after `gameplay_net.anim_predict`. A re-simulated tick starts from the
/// tick before as netcode restored it, the server's state on the first one: that is recorded
/// for the tick before, which no re-simulation records again.
fn anim_predict(p: &mut Prediction, _side: NetSide) {
    p.add_system(
        "test.montage_from_input",
        |world: &mut World, cx: &PredictionContext<'_>| {
            if !cx.first_time_predicted && cx.tick > 0 {
                let rows = rows_of(world);
                let mut log = world.remove_resource::<AnimLog>().unwrap_or_default();
                log.rows.insert(cx.tick - 1, rows);
                world.insert_resource(log);
            }
            let mut pawns: Vec<Entity> = world
                .query_filtered::<Entity, (With<Predicted>, With<AnimGraphInstance>)>()
                .iter(world)
                .collect();
            pawns.sort_unstable_by_key(|e| e.to_bits());
            if !cx.first_time_predicted {
                for e in &pawns {
                    let _ = world.remove::<AnimNotifies>(*e);
                }
            }
            for e in pawns {
                let reload = world
                    .get::<PawnInput>(e)
                    .is_some_and(|i| i.0.actions.reload);
                if let Some(inst) = world.get_mut::<AnimGraphInstance>(e)
                    && reload
                    && inst.montage("body").is_none()
                    && inst.graph().is_networked()
                {
                    inst.play_montage("lunge").unwrap();
                }
            }
        },
    );
    p.add_after_physics(
        "test.anim_record",
        |world: &mut World, cx: &PredictionContext<'_>| {
            let pawns = owned(world);
            let rows = rows_of(world);
            let (mut steps, mut done) = (0, 0);
            if cx.first_time_predicted {
                for e in &pawns {
                    for n in world.get::<AnimNotifies>(*e).map_or(&[][..], |n| &n.0) {
                        match n {
                            AnimNotify::Footstep { .. } => steps += 1,
                            AnimNotify::ActionFinished { .. } => done += 1,
                            _ => {}
                        }
                    }
                }
            }
            let written = pawns
                .iter()
                .filter(|e| world.get::<AnimNotifies>(**e).is_some())
                .count() as u64;
            let mut log = world.remove_resource::<AnimLog>().unwrap_or_default();
            log.rows.insert(cx.tick, rows);
            if !cx.first_time_predicted {
                log.resim_notifies += written;
                log.last_resim = log.last_resim.max(Some(cx.tick));
            }
            if cx.first_time_predicted {
                log.footsteps.insert(cx.tick, steps);
                log.finished.insert(cx.tick, done);
            }
            world.insert_resource(log);
        },
    );
}

fn rows_of(world: &mut World) -> Vec<(NetAnim, NetAnimMotion)> {
    owned(world)
        .iter()
        .filter_map(|e| Some((*world.get::<NetAnim>(*e)?, *world.get::<NetAnimMotion>(*e)?)))
        .collect()
}

fn server(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = euc_gameplay_net::harness::net_pawn_root_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
}

fn client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![
        euc_gameplay_net::harness::net_pawn_root_graph(),
    ]));
}

/// The harness's course with the reload button held for a few ticks twice, to start a lunge
/// from input, and long walks for the root-motion cycles.
fn script(t: u64) -> &'static [&'static str] {
    match t {
        200..204 => &["move_forward", "reload"],
        480..484 => &["reload"],
        _ => held(t),
    }
}

fn setup() -> Setup {
    Setup {
        anim: true,
        server,
        client,
        script,
        anim_predict: Some(anim_predict),
        ..Setup::pawn()
    }
}

fn log_of(world: &mut World) -> AnimLog {
    world.remove_resource::<AnimLog>().unwrap_or_default()
}

/// The ticks after the client starts predicting its pawn's animation in which its rows may
/// differ from the server's: prediction starts from the last state the client was sent, a
/// few ticks old, and the first confirmed tick corrects it (one rollback, at most one fade).
const HAND_OVER_TICKS: u64 = 6;

/// The first tick the client logged its predicted pawn.
fn start_of(client: &AnimLog) -> u64 {
    client
        .rows
        .iter()
        .find(|(_, r)| !r.is_empty())
        .map_or(0, |(t, _)| *t)
}

/// Compares the owner's rows with the server's on every tick both logged the pawn, and returns
/// how many agreed. A row may differ only in the hand-over ticks; with `any`, the client's row
/// may equal any of the server's rows of that tick (several pawns).
fn agree(client: &AnimLog, server: &AnimLog, any: bool, what: &str) -> usize {
    let start = start_of(client);
    let mut compared = 0;
    for (tick, rows) in &client.rows {
        let (Some(c), Some(srv)) = (rows.first(), server.rows.get(tick)) else {
            continue;
        };
        let ok = if any {
            srv.contains(c)
        } else {
            srv.first() == Some(c)
        };
        if ok {
            compared += 1;
        } else {
            assert!(
                *tick < start + HAND_OVER_TICKS,
                "{what}, tick {tick} (prediction started at {start}): {c:?} against {srv:?}"
            );
        }
    }
    compared
}

fn stats(world: &World) -> NetAnimStats {
    world
        .resource::<NetAnimStats>()
        .copied()
        .unwrap_or_default()
}

/// R17, clean link: over the whole script (600 ticks and more) with root-motion locomotion and
/// a root-motion montage started from input in the prediction list, the owner's `NetAnim` and
/// `NetAnimMotion` equal the server's bit for bit on every tick, there are no rollbacks, the
/// pawn moves by root motion, and the footstep and `ActionFinished` counts equal the server's.
#[test]
fn a_clean_link_predicts_root_motion_bit_for_bit() {
    let mut scene = Scene::with(1, CLEAN, false, setup());
    run_script(&mut scene);
    let server = log_of(&mut scene.server_world.lock().unwrap());
    let own = scene.own_pawn(0).unwrap();
    let mut w = scene.clients[0].world.lock().unwrap();
    assert!(w.get::<AnimExternalStep>(own).is_some());
    let client = log_of(&mut w);
    let mut compared = 0;
    let mut moving = 0;
    let mut lunging = 0;
    let (mut steps, mut done) = ((0, 0), (0, 0));
    for (tick, rows) in client.rows.range(start_of(&client) + HAND_OVER_TICKS..) {
        let Some(s) = server.rows.get(tick) else {
            continue;
        };
        let (Some(c), Some(s)) = (rows.first(), s.first()) else {
            continue;
        };
        assert_eq!(
            c, s,
            "tick {tick}: the owner's animation is not the server's"
        );
        compared += 1;
        let root = c.1.root();
        moving += usize::from(root != RootMotionDelta::default());
        lunging += usize::from(c.0.montage);
        steps.0 += client.footsteps.get(tick).copied().unwrap_or(0);
        steps.1 += server.footsteps.get(tick).copied().unwrap_or(0);
        done.0 += client.finished.get(tick).copied().unwrap_or(0);
        done.1 += server.finished.get(tick).copied().unwrap_or(0);
    }
    drop(w);
    println!(
        "{compared} ticks compared, {moving} with root motion, {lunging} with a montage; \
         footsteps {steps:?}, finished {done:?}"
    );
    assert!(compared >= 600, "{compared} compared");
    assert!(moving > 300, "{moving} ticks of root motion");
    assert!(lunging > 50, "{lunging} ticks of the lunge");
    // The hand-over's one correction (HAND_OVER_TICKS), and none after it: no tick after the
    // hand-over was re-simulated, so every compared row is the one first predicted.
    assert!(scene.rollbacks(0) <= 1, "a clean link rolled back");
    assert!(
        client
            .last_resim
            .is_none_or(|t| t < start_of(&client) + HAND_OVER_TICKS),
        "a tick after the hand-over was re-simulated: {:?} (prediction started at {})",
        client.last_resim,
        start_of(&client)
    );
    assert!(steps.1 >= 2, "{steps:?}");
    assert_eq!(steps.0, steps.1, "footsteps");
    assert!(done.1 >= 2, "{done:?}");
    assert_eq!(done.0, done.1, "ActionFinished");
    let s = stats(&scene.clients[0].world.lock().unwrap());
    assert!(s.correction_fades <= 1, "{s:?}");
    assert!(s.predicted_ticks >= 600, "{s:?}");
}

/// The server's tick a drawn pose was made on, and the pose in model space.
#[derive(Default)]
struct PoseLog(BTreeMap<u64, Vec<Transform>>);

impl Resource for PoseLog {}

fn record_pose(world: &mut World, e: Entity) {
    let Some(tick) = world.get::<NetAnimPredict>(e).and_then(|p| p.last_tick()) else {
        return;
    };
    let (Some(pose), Some(inst)) = (world.get::<Pose>(e), world.get::<AnimGraphInstance>(e)) else {
        return;
    };
    let skeleton = Arc::clone(&inst.graph().skeleton);
    let mut out = vec![Transform::IDENTITY; skeleton.len()];
    pose.model_transforms(&skeleton, &mut out);
    let mut log = world.remove_resource::<PoseLog>().unwrap_or_default();
    log.0.insert(tick, out);
    world.insert_resource(log);
}

fn angle(a: euc_math::Quat, b: euc_math::Quat) -> f32 {
    let d = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w)
        .abs()
        .min(1.0);
    2.0 * d.acos()
}

/// The largest per-tick step of any bone, metres and radians, between two ticks' poses.
fn step(a: &[Transform], b: &[Transform]) -> (f32, f32) {
    a.iter().zip(b).fold((0.0f32, 0.0f32), |(m, r), (x, y)| {
        (
            m.max((x.translation - y.translation).length()),
            r.max(angle(x.rotation, y.rotation)),
        )
    })
}

/// Pushes the server's copy of the client's pawn:
/// its velocity, so its speed parameter and the phases it drives differ from the owner's.
fn push(scene: &mut Scene, pawn: Entity, dv: f32) {
    let mut s = scene.server_world.lock().unwrap();
    let mut n = *s.get::<NetPawn>(pawn).unwrap();
    n.vx += dv;
    s.insert(pawn, n).unwrap();
}

/// A scene where the server pushes the client's pawn once its crossfade into crouch is 5 ticks
/// in, and again once the lunge's blend-in is 3 ticks in, recording drawn poses on both sides.
fn corrected() -> (Scene, usize) {
    let mut scene = Scene::with(1, CLEAN, false, setup());
    scene.connect_and_own();
    let pawn = scene.pawns[0];
    let own = scene.own_pawn(0).unwrap();
    let mut pushed = [false; 2];
    for _ in 0..SCRIPT {
        scene.frame();
        let at = {
            let s = scene.server_world.lock().unwrap();
            s.get::<NetAnim>(pawn)
                .copied()
                .zip(s.get::<NetAnimMotion>(pawn).copied())
        };
        if let Some((a, m)) = at {
            if !pushed[0] && m.fade0 == 1 && m.fade_ticks0 == 5 {
                push(&mut scene, pawn, 1.5);
                pushed[0] = true;
            }
            if !pushed[1] && a.montage && m.blend_in_ticks == 3 {
                push(&mut scene, pawn, 1.5);
                pushed[1] = true;
            }
        }
        record_pose(&mut scene.server_world.lock().unwrap(), pawn);
        record_pose(&mut scene.clients[0].world.lock().unwrap(), own);
    }
    let n = pushed.iter().filter(|p| **p).count();
    (scene, n)
}

/// R17, corrections mid-crossfade and mid-blend: after the re-simulation the mirrors equal the
/// server's at every tick, the drawn pose fades (one fade for each correction that changed the
/// animation), and no bone's per-tick step exceeds the server's (uncorrected) step at the same
/// tick by more than R6's bound.
#[test]
fn corrections_mid_crossfade_and_mid_blend_resimulate_exactly() {
    let (scene, pushes) = corrected();
    assert_eq!(pushes, 2, "the script did not crossfade and blend");
    let server = log_of(&mut scene.server_world.lock().unwrap());
    let own = scene.own_pawn(0).unwrap();
    let mut w = scene.clients[0].world.lock().unwrap();
    let client = log_of(&mut w);
    let s = stats(&w);
    let _ = own;
    let client_poses = w.remove_resource::<PoseLog>().unwrap_or_default();
    drop(w);
    let server_poses = scene
        .server_world
        .lock()
        .unwrap()
        .remove_resource::<PoseLog>()
        .unwrap_or_default();
    println!("{s:?}, {} rollbacks", scene.rollbacks(0));
    assert!(scene.rollbacks(0) >= 2, "the pushes forced no correction");
    assert!(s.corrections >= 2, "{s:?}");
    assert!(s.correction_fades >= 1, "{s:?}");
    let compared = agree(&client, &server, false, "after re-simulation");
    assert!(compared > 500, "{compared}");
    assert_eq!(
        client.resim_notifies, 0,
        "notifies written on a re-simulated tick"
    );
    // The drawn pose: each tick's bone step against the server's at the same tick.
    let mut worst = (0.0f32, 0.0f32);
    for (tick, c) in &client_poses.0 {
        let (Some(cp), Some(s), Some(sp)) = (
            client_poses.0.get(&(tick - 1)),
            server_poses.0.get(tick),
            server_poses.0.get(&(tick - 1)),
        ) else {
            continue;
        };
        let (cs, ss) = (step(cp, c), step(sp, s));
        worst = (worst.0.max(cs.0 - ss.0), worst.1.max(cs.1 - ss.1));
    }
    println!(
        "worst excess over the server's step: {:.2} mm, {:.2} deg",
        worst.0 * 1000.0,
        worst.1.to_degrees()
    );
    assert!(worst.0 <= 0.01, "{worst:?}");
    assert!(worst.1 <= 2f32.to_radians(), "{worst:?}");
}

/// R17, a correction of movement only: the server moves the standing pawn sideways, which its
/// animation does not read; the client rolls back, its animation mirrors match after the
/// re-simulation, and no fade starts.
#[test]
fn a_movement_only_correction_starts_no_fade() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            ..setup()
        },
    );
    scene.connect_and_own();
    scene.frames(60);
    let pawn = scene.pawns[0];
    {
        let mut s = scene.server_world.lock().unwrap();
        let mut n = *s.get::<NetPawn>(pawn).unwrap();
        n.z += 0.25;
        s.insert(pawn, n).unwrap();
    }
    scene.frames(60);
    let server = log_of(&mut scene.server_world.lock().unwrap());
    let w = &mut scene.clients[0].world.lock().unwrap();
    let client = log_of(w);
    let s = stats(w);
    println!("{s:?}");
    assert!(s.corrections >= 1, "the move forced no correction: {s:?}");
    assert_eq!(s.correction_fades, 0, "{s:?}");
    assert!(agree(&client, &server, false, "movement") > 50);
}

/// R17, hand-over: bot to player to bot. The marker comes and goes with the owner on the
/// server, and the animation is continuous: the state never jumps by more than a tick's
/// advance across either hand-over.
#[test]
fn a_hand_over_from_bot_to_player_to_bot_is_continuous() {
    let mut scene = Scene::with(1, CLEAN, false, setup());
    scene.connect_and_own();
    scene.frames(60);
    let pawn = scene.pawns[0];
    let owner = scene
        .server_world
        .lock()
        .unwrap()
        .get::<euc_replication::Owner>(pawn)
        .copied()
        .unwrap();
    // The state, and whether the pawn is marked and its instance in predicted mode (the two
    // come and go together).
    let state = |scene: &Scene| {
        let s = scene.server_world.lock().unwrap();
        let inst = s.get::<AnimGraphInstance>(pawn).unwrap();
        let marked = s.get::<AnimExternalStep>(pawn).is_some();
        assert_eq!(
            marked,
            inst.is_predicted(),
            "marked but not predicted, or the reverse"
        );
        (inst.net_state().unwrap(), marked)
    };
    assert!(
        state(&scene).1,
        "an owned pawn's graph is stepped by prediction"
    );
    fn check(
        scene: &mut Scene,
        state: &dyn Fn(&Scene) -> (euc_animation::AnimNetState, bool),
        frames: u64,
        external: bool,
    ) {
        let mut last = state(scene).0;
        for _ in 0..frames {
            scene.frame();
            let (now, marked) = state(scene);
            let (a, b) = (last.machines[0].unwrap(), now.machines[0].unwrap());
            if a.state == b.state {
                // Forward by at most a tick's worth of the fastest cycle, around the wrap.
                let d = b.phase.wrapping_sub(a.phase);
                assert!(d < 4000, "the phase jumped from {} to {}", a.phase, b.phase);
            }
            last = now;
            assert_eq!(marked, external);
        }
    }
    let _ = scene
        .server_world
        .lock()
        .unwrap()
        .remove::<euc_replication::Owner>(pawn);
    // The first frame may still be the owner's tick.
    scene.frame();
    check(&mut scene, &state, 60, false);
    assert!(scene
        .server_world
        .lock()
        .unwrap()
        .get::<NetAnimMotion>(pawn)
        .is_none());
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(pawn, owner)
        .unwrap();
    scene.frame();
    check(&mut scene, &state, 60, true);
}

/// R15, R17: `Drawn<NetAnim>` still reaches remote pawns, which `follow` drives, now that
/// `NetAnim` is predicted for the owner and interpolated for everyone else.
#[test]
fn remote_pawns_still_get_a_drawn_net_anim() {
    let mut scene = Scene::with(2, CLEAN, false, setup());
    scene.connect_and_own();
    scene.frames(60);
    let own = scene.own_pawn(1).unwrap();
    let mut w = scene.clients[1].world.lock().unwrap();
    let remotes: Vec<Entity> = w
        .query_filtered::<Entity, With<NetAnim>>()
        .iter(&w)
        .filter(|e| *e != own)
        .collect();
    assert!(!remotes.is_empty());
    for e in remotes {
        assert!(w.get::<Drawn<NetAnim>>(e).is_some(), "no drawn state");
        assert!(w.get::<AnimExternalStep>(e).is_none());
        assert!(w.get::<AnimGraphInstance>(e).unwrap().is_driven());
    }
    assert!(w.get::<Drawn<NetAnim>>(own).is_none(), "the owner is drawn");
    let _ = log_of(&mut w);
}

/// R17 server cost: `gameplay_net.anim_predict` plus the pose for 64 owned pawns against
/// `anim.evaluate` for 64, per tick. Run with `--ignored --nocapture`.
#[test]
#[ignore = "a benchmark"]
// A wall-clock benchmark, ignored by default: no test result depends on its timing.
#[allow(clippy::disallowed_methods)]
fn bench_anim_predict_64() {
    let _alone = euc_verify_harness::bench::exclusive();
    use std::time::Instant;
    let graph = euc_gameplay_net::harness::net_pawn_root_graph();
    let ticks = 600u32;
    let speed = |t: u32, i: u32| 1.0 + ((t + i * 7) as f32 * 0.05).sin().abs() * 3.0;
    let mut whole: Vec<AnimGraphInstance> = (0..64)
        .map(|_| AnimGraphInstance::new(Arc::clone(&graph)))
        .collect();
    let mut pose = Pose::rest(&graph.skeleton);
    let mut notes = Vec::new();
    let t0 = Instant::now();
    for t in 0..ticks {
        for (i, inst) in whole.iter_mut().enumerate() {
            inst.set_float("speed", speed(t, i as u32)).unwrap();
            notes.clear();
            inst.evaluate(1.0 / 60.0, &mut pose, &mut notes).unwrap();
        }
    }
    let evaluate = t0.elapsed().as_secs_f64() / f64::from(ticks);
    let mut split: Vec<AnimGraphInstance> = (0..64)
        .map(|_| {
            let mut i = AnimGraphInstance::new(Arc::clone(&graph));
            i.begin_predicting(1.0 / 60.0);
            i
        })
        .collect();
    let t0 = Instant::now();
    for t in 0..ticks {
        for (i, inst) in split.iter_mut().enumerate() {
            // What anim_predict does for a pawn: load the stored state, step the logic, store.
            let (s, m) = inst.predicted_state().unwrap();
            inst.load_predicted(&s, &m, 1.0 / 60.0).unwrap();
            inst.set_float("speed", speed(t, i as u32)).unwrap();
            notes.clear();
            inst.advance_logic(1.0 / 60.0, &mut notes);
            let (s, m) = inst.predicted_state().unwrap();
            std::hint::black_box((NetAnim::capture(&s, 0), NetAnimMotion::capture(&m)));
        }
        for inst in split.iter_mut() {
            inst.pose_drawn(1.0 / 60.0, &mut pose).unwrap();
        }
    }
    let predicted = t0.elapsed().as_secs_f64() / f64::from(ticks);
    println!(
        "64 pawns a tick: anim.evaluate {:.1} us, anim_predict + pose {:.1} us ({:.2}x)",
        evaluate * 1e6,
        predicted * 1e6,
        predicted / evaluate
    );
}

/// R13: a montage a world system starts on the server only (a hit reaction) plays there, is a
/// misprediction the next correction fixes, fades the owner's drawn pose once, and the owner
/// agrees with the server again after it.
#[test]
fn a_server_only_montage_is_corrected_with_a_fade() {
    let mut scene = Scene::with(1, CLEAN, false, setup());
    scene.connect_and_own();
    scene.frames(100);
    let pawn = scene.pawns[0];
    scene
        .server_world
        .lock()
        .unwrap()
        .get_mut::<AnimGraphInstance>(pawn)
        .unwrap()
        .play_montage("wave")
        .unwrap();
    let mut played = false;
    for _ in 0..120 {
        scene.frame();
        played |= scene
            .server_world
            .lock()
            .unwrap()
            .get::<NetAnim>(pawn)
            .is_some_and(|n| n.montage);
    }
    assert!(played, "the server's montage did not play");
    let server = log_of(&mut scene.server_world.lock().unwrap());
    let w = &mut scene.clients[0].world.lock().unwrap();
    let client = log_of(w);
    let s = stats(w);
    println!("{s:?}");
    assert!(s.corrections >= 1, "{s:?}");
    assert!(s.correction_fades >= 1, "{s:?}");
    assert!(
        s.correction_fades <= 3,
        "faded on every tick it played: {s:?}"
    );
    let compared = agree(&client, &server, false, "after re-simulation");
    assert!(compared > 150, "{compared}");
}

/// Under loss and a budget too tight for every entity every tick, each owner's animation
/// mirrors after its last re-simulation of a tick are the server's for that tick, and the
/// owner fades no more often than its movement rolls back or takes a teleport (NETC-41).
#[test]
fn owners_match_the_server_under_loss_and_a_tight_budget() {
    let mut scene = Scene::with(
        3,
        Link {
            latency_ms: 60.0,
            loss: 0.1,
        },
        false,
        setup(),
    );
    scene.connect_and_own();
    scene.replication.lock().unwrap().set_budget_kbps(12, 16);
    scene.frames(SCRIPT + 60);
    let server = log_of(&mut scene.server_world.lock().unwrap());
    for i in 0..3 {
        let rollbacks = scene.rollbacks(i);
        let teleports = scene.clients[i]
            .netcode
            .inspect(|p, _, _| p.stats().teleports)
            .unwrap();
        let w = &mut scene.clients[i].world.lock().unwrap();
        let client = log_of(w);
        let s = stats(w);
        println!("client {i}: {s:?}, {rollbacks} rollbacks, {teleports} teleports");
        // A respawn re-simulates as a teleport, not a rollback, since NETC-41: this script's
        // pawn that falls into the gap respawns ten times.
        assert!(
            s.correction_fades <= rollbacks + teleports,
            "client {i}: {s:?}"
        );
        // The newest ticks may not be confirmed yet.
        let mut client = client;
        let newest = *client.rows.keys().last().unwrap();
        client.rows.retain(|t, _| *t + 30 < newest);
        let compared = agree(&client, &server, true, &format!("client {i}"));
        assert!(compared > 500, "client {i}: {compared}");
    }
}
