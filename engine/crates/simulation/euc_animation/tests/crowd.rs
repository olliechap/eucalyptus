//! Crowd PhaseOnly LOD (ANIM-11): crowd characters get a graph seeked to their phase when they
//! come within the quarter-rate distance, go back to a phase past a band once their graph is
//! settled, never build a graph far away, and do the same on any worker count.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, walker};
use euc_animation::*;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_physics::{SimJobs, WorldTransform};
use euc_reflect::settings::SettingValue;

const DT: f32 = 1.0 / 60.0;

fn at(x: f64, z: f64) -> WorldTransform {
    WorldTransform::at(WorldPos(DVec3::new(x, 0.0, z)))
}

fn world_with(config: AnimConfig) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    AnimationPlugin {
        config: AnimConfig {
            deterministic: true,
            ..config
        },
    }
    .install(&mut world);
    world
}

fn world() -> World {
    world_with(AnimConfig::default())
}

fn walk_clip() -> Arc<AnimClip> {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    Arc::new(AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &skel).unwrap())
}

/// The walker as a crowd archetype: walking at 1.4 m/s plays `walk` alone at rate 1.
fn archetype() -> CrowdAnim {
    let (graph, _) = walker();
    CrowdAnim::new(graph, "moves", walk_clip(), 1.0)
        .unwrap()
        .with_param("speed", ParamValue::Float(1.4))
        .unwrap()
}

fn crowd_at(world: &mut World, crowd: &CrowdAnim, x: f64, z: f64, phase: f32) -> Entity {
    let e = world.spawn();
    world.insert(e, at(x, z)).unwrap();
    world.insert(e, crowd.clone()).unwrap();
    world.insert(e, crowd.phase_only(phase)).unwrap();
    e
}

fn stats(world: &World) -> AnimStats {
    world.resource::<AnimStats>().unwrap().clone()
}

fn quat_dot(a: euc_math::Quat, b: euc_math::Quat) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w
}

fn close(a: &Pose, b: &Pose, eps: f32) -> bool {
    a.len() == b.len()
        && (0..a.len()).all(|j| {
            let (x, y) = (a.local(j), b.local(j));
            (x.translation - y.translation).length() < eps
                && (quat_dot(x.rotation, y.rotation).abs() - 1.0).abs() < eps
        })
}

/// The largest angle any joint turns between two poses, radians.
fn largest_turn(a: &Pose, b: &Pose) -> f32 {
    (0..a.len())
        .map(|j| {
            let d = quat_dot(a.local(j).rotation, b.local(j).rotation)
                .abs()
                .min(1.0);
            2.0 * d.acos()
        })
        .fold(0.0, f32::max)
}

fn phase_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

/// The phase-only twin: same clip, phase and rate, never promoted.
struct Twin {
    phase: PhaseOnly,
    skeleton: Arc<Skeleton>,
}

impl Twin {
    fn new(crowd: &CrowdAnim, phase: f32) -> Self {
        Self {
            phase: crowd.phase_only(phase),
            skeleton: Arc::clone(&crowd.graph().skeleton),
        }
    }

    fn tick(&mut self) {
        self.phase.advance(DT);
    }

    fn pose(&self) -> Pose {
        let mut pose = Pose::default();
        self.phase.sample_pose(&self.skeleton, &mut pose).unwrap();
        pose
    }
}

fn promoted(world: &World, e: Entity) -> bool {
    world.get::<AnimGraphInstance>(e).is_some()
}

#[test]
fn a_crowd_character_gets_a_graph_inside_the_quarter_distance() {
    let crowd = archetype();
    let mut w = world();
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let e = crowd_at(&mut w, &crowd, 120.0, 0.0, 0.2);
    for _ in 0..30 {
        w.run_schedule();
        assert!(!promoted(&w, e));
        assert_eq!(stats(&w).lods[3], 1);
    }
    w.insert(e, at(79.0, 0.0)).unwrap();
    w.run_schedule();
    assert!(promoted(&w, e));
    assert!(w.get::<PhaseOnly>(e).is_none());
    assert_eq!(w.get::<AnimLodState>(e).unwrap().lod, AnimLod::Quarter);
    let s = stats(&w);
    assert_eq!((s.crowd_promoted, s.lods[3], s.evaluated), (1, 0, 1));
    // One that starts close is promoted at Full.
    let near = crowd_at(&mut w, &crowd, 5.0, 0.0, 0.0);
    w.run_schedule();
    assert!(promoted(&w, near));
    assert!(w.get::<AnimLodState>(near).is_none());
    assert!(w.get::<AnimLodPin>(near).is_none());
}

#[test]
fn promotion_seeks_the_phase_without_a_pop() {
    let crowd = archetype();
    for start in [0.0, 0.37, 0.99] {
        // Full: every tick from the promotion on is the clip at the twin's phase.
        let mut w = world();
        w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
        let e = crowd_at(&mut w, &crowd, 5.0, 0.0, start);
        let mut twin = Twin::new(&crowd, start);
        for t in 0..61 {
            w.run_schedule();
            twin.tick();
            assert!(promoted(&w, e));
            let pose = w.get::<Pose>(e).unwrap();
            assert!(close(pose, &twin.pose(), 1e-4), "start {start}, tick {t}");
            let phase = w
                .get::<AnimGraphInstance>(e)
                .unwrap()
                .node_phase("moves")
                .unwrap();
            assert!(
                phase_gap(phase, twin.phase.phase) < 1e-5,
                "start {start}, tick {t}: {phase} vs {}",
                twin.phase.phase
            );
        }

        // Quarter: the promotion tick shows the twin's pose, and no joint jumps after it.
        let mut w = world();
        w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
        let e = crowd_at(&mut w, &crowd, 60.0, 0.0, start);
        let mut twin = Twin::new(&crowd, start);
        w.run_schedule();
        twin.tick();
        assert_eq!(w.get::<AnimLodState>(e).unwrap().lod, AnimLod::Quarter);
        assert!(
            close(w.get::<Pose>(e).unwrap(), &twin.pose(), 1e-4),
            "start {start}"
        );
        let (mut ours, mut theirs) = (0.0f32, 0.0f32);
        let (mut last, mut twin_last) = (w.get::<Pose>(e).unwrap().clone(), twin.pose());
        for _ in 0..16 {
            w.run_schedule();
            twin.tick();
            let pose = w.get::<Pose>(e).unwrap().clone();
            let twin_pose = twin.pose();
            ours = ours.max(largest_turn(&last, &pose));
            theirs = theirs.max(largest_turn(&twin_last, &twin_pose));
            last = pose;
            twin_last = twin_pose;
        }
        assert!(
            ours <= 1.25 * theirs + 1e-4,
            "start {start}: a joint turned {ours} rad in a tick, the twin at most {theirs}"
        );
    }
}

#[test]
fn demotion_waits_past_the_margin_and_keeps_the_phase() {
    let crowd = archetype();
    let mut w = world();
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let e = crowd_at(&mut w, &crowd, 60.0, 0.0, 0.3);
    let mut twin = Twin::new(&crowd, 0.3);
    for _ in 0..10 {
        w.run_schedule();
        twin.tick();
    }
    assert!(promoted(&w, e));
    w.insert(e, at(90.0, 0.0)).unwrap();
    for _ in 0..120 {
        w.run_schedule();
        twin.tick();
        assert!(promoted(&w, e), "inside the band it keeps its graph");
        assert_eq!(stats(&w).crowd_demoted, 0);
    }
    w.insert(e, at(97.0, 0.0)).unwrap();
    w.run_schedule();
    twin.tick();
    assert_eq!(stats(&w).crowd_demoted, 1);
    let p = w.get::<PhaseOnly>(e).expect("a phase again").phase;
    assert!(
        phase_gap(p, twin.phase.phase) < 1e-4,
        "{p} vs {}",
        twin.phase.phase
    );
    assert!(!promoted(&w, e));
    assert!(w.get::<Pose>(e).is_none());
    assert!(w.get::<AnimLodState>(e).is_none());
    assert!(w.get::<PreviousPose>(e).is_none());
    assert!(w.get::<SkinningPalette>(e).is_none());
    assert!(w.get::<AnimNotifies>(e).is_none());
    assert!(w.get::<RootMotionDelta>(e).is_none());
    assert!(w.get::<CrowdAnim>(e).is_some());
}

#[test]
fn no_flips_inside_the_band() {
    let crowd = archetype();
    let mut w = world();
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let e = crowd_at(&mut w, &crowd, 82.5, 0.0, 0.0);
    let (mut promotions, mut demotions) = (0, 0);
    for t in 0..600 {
        // Between 70 and 95 m, a 2 s period.
        let x = 82.5 + 12.5 * (std::f64::consts::TAU * t as f64 / 120.0).sin();
        w.insert(e, at(x, 0.0)).unwrap();
        w.run_schedule();
        let s = stats(&w);
        promotions += s.crowd_promoted;
        demotions += s.crowd_demoted;
    }
    assert_eq!((promotions, demotions), (1, 0));
}

#[test]
fn demotion_waits_for_the_default_state() {
    let crowd = archetype();
    let mut w = world();
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let e = crowd_at(&mut w, &crowd, 5.0, 0.0, 0.0);
    w.run_schedule();
    assert!(promoted(&w, e));
    w.get_mut::<AnimGraphInstance>(e)
        .unwrap()
        .set_bool("still", true)
        .unwrap();
    for _ in 0..30 {
        w.run_schedule();
    }
    w.insert(e, at(200.0, 0.0)).unwrap();
    for _ in 0..60 {
        w.run_schedule();
        assert!(promoted(&w, e));
        assert_eq!(stats(&w).crowd_demotions_waiting, 1);
    }
    w.get_mut::<AnimGraphInstance>(e)
        .unwrap()
        .set_bool("still", false)
        .unwrap();
    let mut ticks = 0;
    while promoted(&w, e) {
        w.run_schedule();
        ticks += 1;
        assert!(ticks <= 24, "still a graph after {ticks} ticks");
    }
    // At 200 m the graph runs at Quarter: its turn after the change carries up to 3 ticks of
    // time from before it, so the 0.2 s (12-tick) crossfade can end 3 ticks early.
    assert!(
        ticks >= 9,
        "demoted after {ticks} ticks, inside the 0.2 s crossfade"
    );
}

/// `n` crowd characters `first` to `first + n - 1` metres out, 1 m apart, on spread directions.
fn ring(world: &mut World, crowd: &CrowdAnim, n: usize, first: f64) -> Vec<Entity> {
    (0..n)
        .map(|i| {
            let angle = i as f64 * 2.399_963;
            let d = first + i as f64;
            crowd_at(world, crowd, d * angle.cos(), d * angle.sin(), 0.0)
        })
        .collect()
}

#[test]
fn promotions_are_capped_and_nearest_first() {
    let crowd = archetype();
    let mut w = world();
    let all = ring(&mut w, &crowd, 40, 41.0);
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    for (tick, deferred) in [32, 24, 16, 8, 0].into_iter().enumerate() {
        w.run_schedule();
        let s = stats(&w);
        assert_eq!(
            (s.crowd_promoted, s.crowd_promotions_deferred),
            (8, deferred),
            "tick {tick}"
        );
        for (i, e) in all.iter().enumerate() {
            assert_eq!(promoted(&w, *e), i < 8 * (tick + 1), "tick {tick}, {i}");
        }
    }

    let mut config = AnimConfig::default();
    config.apply_from(|key| match key {
        "anim.crowd_promotions_per_tick" => Some(SettingValue::Int(3)),
        _ => None,
    });
    let mut w = world_with(config);
    let all = ring(&mut w, &crowd, 40, 41.0);
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    w.run_schedule();
    assert_eq!(stats(&w).crowd_promoted, 3);
    assert_eq!(all.iter().filter(|e| promoted(&w, **e)).count(), 3);
    assert!(all[..3].iter().all(|e| promoted(&w, *e)));
}

#[test]
fn pins_and_the_missing_viewer_decide_for_crowds() {
    let crowd = archetype();
    // No viewer, as on a server: nothing moves by distance, pins still do.
    let mut w = world();
    let close_by = crowd_at(&mut w, &crowd, 2.0, 0.0, 0.0);
    let pinned = crowd_at(&mut w, &crowd, 300.0, 0.0, 0.0);
    w.insert(pinned, AnimLodPin(AnimLod::Full)).unwrap();
    for _ in 0..60 {
        w.run_schedule();
        assert!(!promoted(&w, close_by));
        assert!(promoted(&w, pinned));
        assert!(w.get::<AnimLodState>(pinned).is_none(), "the pin's rate");
    }

    let mut w = world();
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let kept = crowd_at(&mut w, &crowd, 2.0, 0.0, 0.0);
    w.insert(kept, AnimLodPin(AnimLod::PhaseOnly)).unwrap();
    let near = crowd_at(&mut w, &crowd, 3.0, 0.0, 0.0);
    for _ in 0..10 {
        w.run_schedule();
        assert!(!promoted(&w, kept));
    }
    assert!(promoted(&w, near));
    w.insert(near, AnimLodPin(AnimLod::PhaseOnly)).unwrap();
    w.run_schedule();
    assert!(!promoted(&w, near));
    assert!(w.get::<PhaseOnly>(near).is_some());
}

#[test]
fn phase_only_crowds_never_build_a_graph() {
    let crowd = archetype();
    let mut w = world();
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let all: Vec<Entity> = (0..1000)
        .map(|i| {
            let angle = i as f64 * 2.399_963;
            let d = 100.0 + (i % 200) as f64;
            crowd_at(
                &mut w,
                &crowd,
                d * angle.cos(),
                d * angle.sin(),
                (i as f32 * 0.37).fract(),
            )
        })
        .collect();
    for _ in 0..600 {
        w.run_schedule();
        let s = stats(&w);
        assert_eq!((s.evaluated, s.crowd_promoted, s.lods[3]), (0, 0, 1000));
    }
    assert!(all.iter().all(|e| !promoted(&w, *e)));
}

fn crowd_hash(world: &World, crowd: &[Entity]) -> u64 {
    // FNV-1a over (entity, form, phase or pose bits), in entity order.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        for b in v.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for e in crowd {
        mix(e.to_bits());
        if let Some(p) = world.get::<PhaseOnly>(*e) {
            mix(0);
            mix(u64::from(p.phase.to_bits()));
        } else if let Some(pose) = world.get::<Pose>(*e) {
            mix(1);
            for j in 0..pose.len() {
                let l = pose.local(j);
                for v in [
                    l.translation.x,
                    l.translation.y,
                    l.translation.z,
                    l.rotation.x,
                    l.rotation.y,
                    l.rotation.z,
                    l.rotation.w,
                ] {
                    mix(u64::from(v.to_bits()));
                }
            }
        }
    }
    h
}

/// Per-tick hashes of a 16 × 16 crowd crossed by the viewer, and the promotions and demotions.
fn crossing(workers: Option<usize>) -> (Vec<u64>, u32, u32) {
    let crowd = archetype();
    let mut w = world_with(AnimConfig {
        deterministic: workers.is_none(),
        ..AnimConfig::default()
    });
    // `world_with` sets deterministic; undo it for the job runs.
    if let Some(n) = workers {
        let mut config = *w.resource::<AnimConfig>().unwrap();
        config.deterministic = false;
        w.insert_resource(config);
        w.insert_resource(SimJobs::new(n));
    }
    let mut all = Vec::new();
    for i in 0..16 {
        for j in 0..16 {
            let phase = ((i * 16 + j) as f32 * 0.37).fract();
            all.push(crowd_at(
                &mut w,
                &crowd,
                i as f64 * 8.0,
                j as f64 * 8.0,
                phase,
            ));
        }
    }
    all.sort_by_key(|e| e.to_bits());
    let (mut hashes, mut promotions, mut demotions) = (Vec::new(), 0, 0);
    for t in 0..1200 {
        let x = 40.0 + 6.0 * t as f64 / 60.0;
        w.insert_resource(AnimLodViewer(WorldPos(DVec3::new(x, 0.0, 60.0))));
        w.run_schedule();
        let s = stats(&w);
        promotions += s.crowd_promoted;
        demotions += s.crowd_demoted;
        hashes.push(crowd_hash(&w, &all));
    }
    (hashes, promotions, demotions)
}

#[test]
fn crowds_are_deterministic_across_worker_counts() {
    let (reference, promotions, demotions) = crossing(None);
    assert!(
        promotions >= 50 && demotions >= 50,
        "{promotions} promotions, {demotions} demotions"
    );
    for workers in [0, 1, 2, 4] {
        let (hashes, p, d) = crossing(Some(workers));
        assert_eq!((p, d), (promotions, demotions), "{workers} workers");
        let first = hashes.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(first, None, "{workers} workers differ from tick {first:?}");
    }
}

#[test]
fn crowd_anim_checks_what_it_names() {
    let (graph, _) = walker();
    let clip = walk_clip();
    let refused = |r: Result<CrowdAnim, AnimError>| r.expect_err("refused");
    assert!(matches!(
        refused(CrowdAnim::new(
            Arc::clone(&graph),
            "nope",
            Arc::clone(&clip),
            1.0
        )),
        AnimError::Graph(_)
    ));
    assert!(matches!(
        refused(CrowdAnim::new(
            Arc::clone(&graph),
            "main",
            Arc::clone(&clip),
            1.0
        )),
        AnimError::Graph(_)
    ));
    // A node only a state other than the default one plays:
    let two_states = r#"(
        version: 1,
        name: "two",
        parameters: [(name: "go", kind: Bool(false))],
        nodes: [
            (name: "idle", node: Clip((clip: "idle"))),
            (name: "walk", node: Clip((clip: "walk"))),
            (name: "main", node: Machine("main")),
        ],
        machines: [(
            name: "main",
            default: "rest",
            states: [(name: "rest", node: "idle"), (name: "going", node: "walk")],
            transitions: [(from: "rest", to: "going", duration: 0.2, when: [IsTrue("go")])],
        )],
        root: "main",
    )"#;
    let skeleton = Arc::clone(&graph.skeleton);
    let clips: Vec<Arc<AnimClip>> = [
        euc_animation::fixture::biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 0.0),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, &skeleton).unwrap()))
    .collect();
    let two = Arc::new(
        AnimGraph::from_ron(two_states)
            .unwrap()
            .bind(Arc::clone(&skeleton), |n| {
                clips.iter().find(|c| c.name == n).cloned()
            })
            .unwrap(),
    );
    assert!(matches!(
        refused(CrowdAnim::new(
            Arc::clone(&two),
            "walk",
            Arc::clone(&clip),
            1.0
        )),
        AnimError::Graph(_)
    ));
    assert!(CrowdAnim::new(Arc::clone(&two), "idle", Arc::clone(&clip), 1.0).is_ok());
    // A clip of another skeleton.
    let other = Skeleton::from_ir(&euc_animation::fixture::biped_with_arms()).unwrap();
    let foreign = Arc::new(AnimClip::from_ir(&biped_cycle("walk", 1.0, 0.5, 0.0), &other).unwrap());
    assert!(matches!(
        refused(CrowdAnim::new(Arc::clone(&graph), "moves", foreign, 1.0)),
        AnimError::SkeletonMismatch { .. }
    ));
    assert!(matches!(
        refused(CrowdAnim::new(
            Arc::clone(&graph),
            "moves",
            Arc::clone(&clip),
            f32::NAN
        )),
        AnimError::Graph(_)
    ));
    let ok = CrowdAnim::new(Arc::clone(&graph), "moves", Arc::clone(&clip), 1.0).unwrap();
    assert!(matches!(
        ok.clone()
            .with_param("pace", ParamValue::Float(1.0))
            .unwrap_err(),
        AnimError::UnknownParam(_)
    ));
    assert!(matches!(
        ok.with_param("speed", ParamValue::Bool(true)).unwrap_err(),
        AnimError::ParamKind { .. }
    ));
}

#[test]
fn seek_node_sets_a_phase_and_refuses_other_nodes() {
    let (graph, _) = walker();
    let mut instance = AnimGraphInstance::new(graph);
    instance.set_float("speed", 1.4).unwrap();
    instance.seek_node("moves", 1.3).unwrap();
    assert!((instance.node_phase("moves").unwrap() - 0.3).abs() < 1e-6);
    let mut pose = Pose::default();
    let mut notifies = Vec::new();
    instance.evaluate(DT, &mut pose, &mut notifies).unwrap();
    // The space is `walk` alone (1 s long) at 1.4 m/s.
    let want = 0.3 + DT;
    assert!(
        (instance.node_phase("moves").unwrap() - want).abs() < 1e-6,
        "{:?}",
        instance.node_phase("moves")
    );
    let before = instance.clone().node_phase("moves");
    assert!(matches!(
        instance.seek_node("main", 0.5).unwrap_err(),
        AnimError::Graph(_)
    ));
    assert!(instance.seek_node("nope", 0.5).is_err());
    assert_eq!(instance.node_phase("moves"), before);
}

#[test]
fn drawn_phase_runs_between_ticks_and_wraps() {
    let clip = walk_clip();
    // A 1 s clip at rate 6: a 0.1 step a tick.
    let mut p = PhaseOnly::new(Arc::clone(&clip), 0.95, 6.0);
    p.advance(DT);
    assert!(phase_gap(p.phase, 0.05) < 1e-6);
    assert!(phase_gap(p.drawn_phase(0.0), 0.95) < 1e-6);
    assert!(phase_gap(p.drawn_phase(0.5), 0.0) < 1e-6);
    assert!(phase_gap(p.drawn_phase(1.0), 0.05) < 1e-6);
    for a in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let d = p.drawn_phase(a);
        assert!((0.0..1.0).contains(&d), "{d}");
    }
    // Backwards, the other way round.
    let mut back = PhaseOnly::new(Arc::clone(&clip), 0.05, -6.0);
    back.advance(DT);
    assert!(phase_gap(back.phase, 0.95) < 1e-6);
    assert!(phase_gap(back.drawn_phase(0.5), 0.0) < 1e-6);
    assert!(phase_gap(back.drawn_phase(0.0), 0.05) < 1e-6);
    // After a cut there is nothing to draw between.
    p.set_clip(Arc::clone(&clip), 0.4);
    for a in [0.0, 0.5, 1.0] {
        assert_eq!(p.drawn_phase(a), 0.4);
    }
}

#[test]
fn clip_key_is_the_documented_hash() {
    let clip = walk_clip();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let bytes: Vec<u8> = clip
        .name
        .bytes()
        .chain([0u8])
        .chain(clip.skeleton.to_le_bytes())
        .collect();
    for b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let p = PhaseOnly::new(Arc::clone(&clip), 0.0, 1.0);
    assert_eq!(p.clip_key(), h);
    assert_eq!(crowd_clip_key("walk", clip.skeleton), h);
    assert_ne!(crowd_clip_key("idle", clip.skeleton), h);
    assert_eq!(p.clip().name, "walk");
}

#[test]
fn crowd_settings_are_read() {
    let defaults = AnimConfig::default();
    assert_eq!(
        (
            defaults.crowd_demote_margin_m,
            defaults.crowd_promotions_per_tick
        ),
        (16.0, 8)
    );
    let mut config = AnimConfig::default();
    config.apply_from(|key| match key {
        "anim.crowd_demote_margin_m" => Some(SettingValue::Int(30)),
        "anim.crowd_promotions_per_tick" => Some(SettingValue::Int(12)),
        _ => None,
    });
    assert_eq!(
        (
            config.crowd_demote_margin_m,
            config.crowd_promotions_per_tick
        ),
        (30.0, 12)
    );
    config.apply_from(|key| match key {
        "anim.crowd_demote_margin_m" => Some(SettingValue::Int(500)),
        "anim.crowd_promotions_per_tick" => Some(SettingValue::Int(0)),
        _ => None,
    });
    assert_eq!(
        (
            config.crowd_demote_margin_m,
            config.crowd_promotions_per_tick
        ),
        (200.0, 1)
    );
    for key in [
        "anim.crowd_demote_margin_m",
        "anim.crowd_promotions_per_tick",
    ] {
        assert!(SETTING_KEYS.contains(&key));
    }
}

fn clip(name: &str, seconds: f32, swing: f32) -> Arc<AnimClip> {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    Arc::new(AnimClip::from_ir(&biped_cycle(name, seconds, swing, 0.0), &skel).unwrap())
}

/// ANIM-27: a crowd character that changes clip blends over the fade, with no jump at either
/// end or between ticks, and the old clip plays on under it at its own rate.
#[test]
fn a_crowd_clip_fades_out_without_a_pop() {
    let (walk, run) = (clip("walk", 1.0, 0.3), clip("run", 0.6, 0.9));
    let skeleton = Skeleton::from_ir(&biped()).unwrap();
    let pose = |p: &PhaseOnly| {
        let mut out = Pose::default();
        p.sample_pose(&skeleton, &mut out).unwrap();
        out
    };
    let mut cut = PhaseOnly::new(Arc::clone(&walk), 0.2, 1.0);
    cut.advance(DT);
    let mut fading = cut.clone();
    let mut old = cut.clone();
    let before = pose(&fading);
    cut.set_clip(Arc::clone(&run), 0.7);
    let pop = largest_turn(&before, &pose(&cut));
    fading.fade_to(Arc::clone(&run), 0.7, 0.2);
    fading.rate = 1.5;
    assert!(fading.is_fading());
    assert!(close(&before, &pose(&fading), 1e-5), "it starts as it was");

    let mut last = before;
    let mut weight = 1.0;
    let mut most = 0.0f32;
    for tick in 1..=12 {
        fading.advance(DT);
        old.advance(DT);
        let next = pose(&fading);
        most = most.max(largest_turn(&last, &next));
        last = next;
        // Between ticks the weight falls from the last tick's to this one's.
        let start = fading.drawn_fade(0.0).expect("drawn until the tick ends");
        assert!((start.weight - weight).abs() < 1e-5, "tick {tick}");
        assert_eq!(start.clip_key, old.clip_key());
        assert!(phase_gap(start.phase, old.drawn_phase(0.0)) < 1e-5);
        weight = fading.drawn_fade(1.0).map_or(0.0, |f| {
            assert!(phase_gap(f.phase, old.phase) < 1e-5);
            f.weight
        });
        assert!(weight < start.weight);
    }
    assert!(weight < 1e-4 && !fading.is_fading(), "0.2 s is 12 ticks");
    fading.advance(DT);
    assert_eq!(fading.drawn_fade(0.0), None);
    eprintln!("a cut turns a joint by {pop} rad; the fade by at most {most} a tick");
    assert!(pop > 0.3 && most < 0.5 * pop, "{most} against {pop}");
    // The new clip kept its own time.
    let mut twin = PhaseOnly::new(run, 0.7, 1.5);
    for _ in 0..13 {
        twin.advance(DT);
    }
    assert!(phase_gap(twin.phase, fading.phase) < 1e-5);
    assert!(close(&pose(&twin), &pose(&fading), 1e-5));
}

#[test]
fn a_fade_turns_round_and_takes_a_third_clip() {
    let (walk, run, idle) = (
        clip("walk", 1.0, 0.3),
        clip("run", 0.6, 0.9),
        clip("idle", 2.0, 0.05),
    );
    let start = PhaseOnly::new(Arc::clone(&walk), 0.2, 1.0);
    let faded = |ticks: usize| {
        let mut p = start.clone();
        p.fade_to(Arc::clone(&run), 0.7, 0.2);
        for _ in 0..ticks {
            p.advance(DT);
        }
        p
    };
    // Asked again for the clip it plays, it carries on.
    let mut p = faded(4);
    let was = p.drawn_fade(1.0);
    p.fade_to(Arc::clone(&run), 0.0, 0.2);
    assert_eq!(p.drawn_fade(1.0), was);
    // Back to the clip fading out: the same two clips, phases and weights, the other way.
    let was = p.clone();
    p.fade_to(Arc::clone(&walk), 0.9, 0.2);
    assert_eq!((p.clip_key(), p.rate), (start.clip_key(), 1.0));
    for alpha in [0.0, 0.5, 1.0] {
        let (now, then) = (p.drawn_fade(alpha).unwrap(), was.drawn_fade(alpha).unwrap());
        assert_eq!(p.drawn_phase(alpha), then.phase);
        assert_eq!(
            (now.clip_key, now.phase),
            (was.clip_key(), was.drawn_phase(alpha))
        );
        assert!((now.weight + then.weight - 1.0).abs() < 1e-5);
    }
    for _ in 0..5 {
        p.advance(DT);
    }
    assert!(
        !p.is_fading(),
        "a third of the way back takes a third of the time"
    );
    // Once the fade has ended, going back is a new fade, from the phase asked for.
    let mut p = faded(12);
    assert!(!p.is_fading());
    p.fade_to(Arc::clone(&walk), 0.0, 0.2);
    assert_eq!((p.phase, p.rate), (0.0, 1.0));
    let fade = p.drawn_fade(1.0).unwrap();
    assert_eq!((fade.clip_key, fade.weight), (was.clip_key(), 1.0));
    // A third clip fades out of the one that shows more.
    for (ticks, shows) in [(3, &walk), (9, &run)] {
        let mut p = faded(ticks);
        p.fade_to(Arc::clone(&idle), 0.0, 0.2);
        let fade = p.drawn_fade(1.0).unwrap();
        assert_eq!(fade.clip_key, crowd_clip_key(&shows.name, shows.skeleton));
        assert_eq!(fade.weight, 1.0);
        assert_eq!(p.clip().name, "idle");
    }
    // No time is a cut, and a cut ends a fade.
    for seconds in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let mut p = faded(3);
        p.fade_to(Arc::clone(&idle), 0.4, seconds);
        assert_eq!((p.drawn_fade(1.0), p.phase), (None, 0.4), "{seconds}");
    }
}

/// A graph starts with no fade, so a character in the middle of one gets its graph after it.
#[test]
fn a_fading_crowd_character_waits_for_its_graph() {
    let crowd = archetype();
    let mut w = world();
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let e = crowd_at(&mut w, &crowd, 40.0, 0.0, 0.2);
    let mut p = PhaseOnly::new(clip("idle", 2.0, 0.05), 0.2, 1.0);
    p.fade_to(walk_clip(), 0.0, 0.1);
    w.insert(e, p).unwrap();
    for tick in 0..6 {
        w.run_schedule();
        assert!(!promoted(&w, e), "tick {tick}");
        assert_eq!(stats(&w).crowd_promotions_deferred, 1);
    }
    w.run_schedule();
    assert!(promoted(&w, e));
}
