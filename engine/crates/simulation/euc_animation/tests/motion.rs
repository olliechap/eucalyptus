//! Motion matching (ANIM-10): features follow their definition, the bounded search equals the
//! brute-force reference to the bit, the matcher's hysteresis and crossfades, and
//! `anim.motion_match`'s cap, LOD gating, drawing and determinism. Generated neutral data only.

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_locomotion, biped_with_arms, walker};
use euc_animation::*;
use euc_asset_pipeline::ir::AnimationIr;
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Quat, Rng, StreamId, WorldPos};
use euc_physics::{SimJobs, WorldTransform};
use euc_reflect::settings::SettingValue;

const DT: f32 = 1.0 / 60.0;
const WALK_V: f32 = 1.4;
const RUN_V: f32 = 3.5;

fn skel() -> Arc<Skeleton> {
    Arc::new(Skeleton::from_ir(&biped()).unwrap())
}

fn mclip(skel: &Skeleton, ir: &AnimationIr, looping: bool) -> MotionClip {
    MotionClip {
        clip: Arc::new(AnimClip::from_ir(ir, skel).unwrap()),
        looping,
    }
}

/// The swing at which a planted foot of the fixture's legs moves back at the root's speed: the
/// foot (0.8 m below the hip) swings `swing × 2π / duration` m/s at its lowest point.
fn stride(speed: f32, duration: f32) -> f32 {
    speed * duration / (0.8 * std::f32::consts::TAU)
}

/// The small set of the WP.
fn small_set(skel: &Skeleton) -> Vec<MotionClip> {
    vec![
        mclip(
            skel,
            &biped_locomotion("walk", 1.0, stride(WALK_V, 1.0), WALK_V, WALK_V, 0.0),
            true,
        ),
        mclip(
            skel,
            &biped_locomotion("run", 0.7, stride(RUN_V, 0.7), RUN_V, RUN_V, 0.0),
            true,
        ),
        mclip(
            skel,
            &biped_locomotion(
                "turn_l",
                1.0,
                stride(WALK_V, 1.0),
                WALK_V,
                WALK_V,
                FRAC_PI_2,
            ),
            true,
        ),
        mclip(
            skel,
            &biped_locomotion(
                "turn_r",
                1.0,
                stride(WALK_V, 1.0),
                WALK_V,
                WALK_V,
                -FRAC_PI_2,
            ),
            true,
        ),
        mclip(
            skel,
            &biped_locomotion("idle", 2.0, 0.0, 0.0, 0.0, 0.0),
            true,
        ),
        mclip(
            skel,
            &biped_locomotion("start", 1.5, stride(WALK_V, 1.0), 0.0, WALK_V, 0.0),
            false,
        ),
        mclip(
            skel,
            &biped_locomotion("stop", 1.5, stride(WALK_V, 1.0), WALK_V, 0.0, 0.0),
            false,
        ),
    ]
}

fn desc() -> MotionDbDesc {
    MotionDbDesc::new("foot_l", "foot_r", "pelvis")
}

/// The weights the small set is matched with: the trajectory over the current state, so a goal
/// can move a character out of a clip whose feet match its own exactly. With every weight 1,
/// the current-state half (19 values, the playing row's own) outweighs the goal and an idle
/// character never starts walking.
fn tuned() -> MotionDbDesc {
    let mut d = desc();
    d.weights = MotionWeights {
        foot_velocity: 0.5,
        hip_velocity: 0.5,
        future_position: 3.0,
        future_facing: 2.0,
        ..MotionWeights::default()
    };
    d
}

fn small_db() -> Arc<MotionDatabase> {
    let skel = skel();
    let clips = small_set(&skel);
    Arc::new(MotionDatabase::build(skel, &clips, &tuned()).unwrap())
}

fn rng(seed: u64) -> Rng {
    Rng::stream(seed, StreamId(0x4d4d))
}

fn uniform(r: &mut Rng, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * r.f32()
}

/// `count` seeded two-second clips: speeds 0 to 4 m/s, turns −π to π, swings, half looping.
fn generated(skel: &Skeleton, count: usize, seed: u64) -> Vec<MotionClip> {
    let mut r = rng(seed);
    (0..count)
        .map(|i| {
            let looping = i % 2 == 0;
            let s0 = uniform(&mut r, 0.0, 4.0);
            let s1 = if looping {
                s0
            } else {
                uniform(&mut r, 0.0, 4.0)
            };
            let turn = uniform(&mut r, -PI, PI);
            let swing = uniform(&mut r, 0.0, 0.8);
            mclip(
                skel,
                &biped_locomotion(&format!("gen_{i}"), 2.0, swing, s0, s1, turn),
                looping,
            )
        })
        .collect()
}

/// A database of `minutes` of generated two-second clips.
fn generated_db(minutes: f32, seed: u64) -> Arc<MotionDatabase> {
    let skel = skel();
    let clips = generated(&skel, (minutes * 30.0).round() as usize, seed);
    Arc::new(MotionDatabase::build(skel, &clips, &desc()).unwrap())
}

/// A seeded steady goal.
fn seeded_goal(r: &mut Rng) -> MotionGoal {
    let speed = uniform(r, 0.0, 4.0);
    let heading = uniform(r, -0.6, 0.6);
    MotionGoal::steady(
        [speed * heading.sin(), speed * heading.cos()],
        uniform(r, -2.0, 2.0),
    )
}

/// A query: a random row's current-state half and a seeded goal.
fn bench_query(db: &MotionDatabase, r: &mut Rng) -> MotionQuery {
    let row = r.range_u32(0..db.rows());
    let goal = seeded_goal(r);
    let mut features = db.features(row).unwrap();
    for i in 0..3 {
        features[19 + 2 * i] = goal.positions[i][0];
        features[20 + 2 * i] = goal.positions[i][1];
        features[25 + 2 * i] = goal.facings[i][0];
        features[26 + 2 * i] = goal.facings[i][1];
    }
    MotionQuery { features }
}

fn rows_of(db: &MotionDatabase, clip: MotionClipId) -> Vec<(u32, f32)> {
    (0..db.rows())
        .filter_map(|r| {
            let (c, t) = db.row_clip_time(r)?;
            (c == clip).then_some((r, t))
        })
        .collect()
}

#[test]
fn features_follow_the_definition() {
    let skel = skel();
    let v = WALK_V;
    // A straight walk with still legs: the trajectory and the hips are the root's.
    let straight = MotionDatabase::build(
        Arc::clone(&skel),
        &[mclip(
            &skel,
            &biped_locomotion("walk", 1.0, 0.0, v, v, 0.0),
            true,
        )],
        &desc(),
    )
    .unwrap();
    assert_eq!(straight.rows(), 30);
    for row in 0..straight.rows() {
        let f = straight.features(row).unwrap();
        let want = [
            (19, 0.0),
            (20, 0.2 * v),
            (21, 0.0),
            (22, 0.5 * v),
            (23, 0.0),
            (24, v),
            (25, 0.0),
            (26, 1.0),
            (27, 0.0),
            (28, 1.0),
            (29, 0.0),
            (30, 1.0),
            (15, 0.0),
            (16, -0.2 * v),
            (17, 0.0),
            (18, 1.0),
            (12, 0.0),
            (13, 0.0),
            (14, v),
        ];
        for (i, value) in want {
            assert!(
                (f[i] - value).abs() < 1e-3,
                "row {row} feature {i}: {} != {value}",
                f[i]
            );
        }
    }

    // Turning: the future facings are at ω × s.
    let db = small_db();
    let turn_l = db.find_clip("turn_l").unwrap();
    let w = FRAC_PI_2;
    for (row, _) in rows_of(&db, turn_l) {
        let f = db.features(row).unwrap();
        for (i, s) in MOTION_FUTURE_S.iter().enumerate() {
            let angle = f[25 + 2 * i].atan2(f[26 + 2 * i]);
            assert!(
                (angle - w * s).abs() < 1e-3,
                "row {row}: facing at {s} s is {angle}, not {}",
                w * s
            );
        }
    }

    // Standing still: the feet do not move.
    let idle = db.find_clip("idle").unwrap();
    for (row, _) in rows_of(&db, idle) {
        let f = db.features(row).unwrap();
        assert!(f[6..12].iter().all(|x| x.abs() < 1e-4), "row {row}: {f:?}");
    }

    // A walk whose stride matches its speed: each foot plants (root motion cancels the leg's
    // swing back), and swings forward faster than the walk.
    let walk = db.find_clip("walk").unwrap();
    for foot in 0..2 {
        let speeds: Vec<f32> = rows_of(&db, walk)
            .iter()
            .map(|(row, _)| {
                let f = db.features(*row).unwrap();
                let v3 = &f[6 + 3 * foot..9 + 3 * foot];
                (v3[0] * v3[0] + v3[1] * v3[1] + v3[2] * v3[2]).sqrt()
            })
            .collect();
        let planted = speeds.iter().filter(|s| **s < 0.1 * v).count();
        let swinging = speeds.iter().filter(|s| **s > v).count();
        println!("foot {foot}: {planted} planted rows, {swinging} swinging, speeds {speeds:?}");
        assert!(planted >= 2, "foot {foot}: {speeds:?}");
        assert!(swinging >= 2, "foot {foot}: {speeds:?}");
    }
}

#[test]
fn one_shot_ends_are_not_candidates() {
    let db = small_db();
    let start = db.find_clip("start").unwrap();
    for (row, t) in rows_of(&db, start) {
        let inside = t >= 0.2 && t + 1.0 <= 1.5;
        assert_eq!(db.is_candidate(row), inside, "start at {t}");
    }
    let walk = db.find_clip("walk").unwrap();
    assert!(rows_of(&db, walk).iter().all(|(r, _)| db.is_candidate(*r)));
    let mut r = rng(1);
    for _ in 0..200 {
        let hit = db.query_brute(&bench_query(&db, &mut r)).unwrap();
        assert!(db.is_candidate(hit.row));
    }
}

#[test]
fn builds_are_bit_identical() {
    let skel = skel();
    let clips = small_set(&skel);
    let a = MotionDatabase::build(Arc::clone(&skel), &clips, &desc()).unwrap();
    let b = MotionDatabase::build(Arc::clone(&skel), &clips, &desc()).unwrap();
    assert_eq!(a.hash(), b.hash());
    assert_eq!(a.rows(), b.rows());
    for row in 0..a.rows() {
        let bits = |x: [f32; MOTION_FEATURES]| x.map(f32::to_bits);
        assert_eq!(
            bits(a.features(row).unwrap()),
            bits(b.features(row).unwrap())
        );
        assert_eq!(
            bits(a.normalised(row).unwrap()),
            bits(b.normalised(row).unwrap())
        );
    }
    let mut swapped = clips.clone();
    swapped.swap(0, 1);
    let c = MotionDatabase::build(Arc::clone(&skel), &swapped, &desc()).unwrap();
    assert_ne!(c.hash(), a.hash());
    let mut weighted = desc();
    weighted.weights.future_facing = 2.0;
    let d = MotionDatabase::build(skel, &clips, &weighted).unwrap();
    assert_ne!(d.hash(), a.hash());
    assert!(a.resident_bytes() > 0);
}

#[test]
fn bad_databases_are_refused() {
    let skel = skel();
    let clips = small_set(&skel);
    let motion = |r: Result<MotionDatabase, AnimError>| match r {
        Err(AnimError::Motion(m)) => m,
        other => panic!("expected a motion error, got {other:?}"),
    };
    motion(MotionDatabase::build(Arc::clone(&skel), &[], &desc()));

    let arms = Skeleton::from_ir(&biped_with_arms()).unwrap();
    let theirs = mclip(
        &arms,
        &biped_locomotion("walk", 1.0, 0.3, 1.4, 1.4, 0.0),
        true,
    );
    assert!(matches!(
        MotionDatabase::build(Arc::clone(&skel), &[theirs], &desc()),
        Err(AnimError::SkeletonMismatch { .. })
    ));

    let mut d = desc();
    d.hips = "tail".into();
    assert!(motion(MotionDatabase::build(Arc::clone(&skel), &clips, &d)).contains("tail"));
    for hz in [9.0, 121.0, f32::NAN] {
        let mut d = desc();
        d.sample_hz = hz;
        motion(MotionDatabase::build(Arc::clone(&skel), &clips, &d));
    }
    for w in [f32::NAN, -1.0] {
        let mut d = desc();
        d.weights.hip_velocity = w;
        motion(MotionDatabase::build(Arc::clone(&skel), &clips, &d));
    }

    // 37 one-minute clips at 120 Hz are 266,400 rows: refused before any is sampled.
    let minute = mclip(
        &skel,
        &biped_locomotion("long", 60.0, 0.3, 1.0, 1.0, 0.0),
        true,
    );
    let many = vec![minute; 37];
    let mut d = desc();
    d.sample_hz = 120.0;
    assert!(motion(MotionDatabase::build(Arc::clone(&skel), &many, &d)).contains("rows"));

    // One-shots too short for a whole trajectory.
    let short = mclip(
        &skel,
        &biped_locomotion("short", 1.1, 0.3, 1.0, 1.0, 0.0),
        false,
    );
    motion(MotionDatabase::build(
        skel,
        &[short.clone(), short],
        &desc(),
    ));
}

/// Queries around the data: rows with noise, random goals, some far outside.
fn noisy_queries(db: &MotionDatabase, n: usize, seed: u64) -> Vec<MotionQuery> {
    let mut r = rng(seed);
    (0..n)
        .map(|i| {
            let mut q = bench_query(db, &mut r);
            let noise = if i % 5 == 0 { 10.0 } else { 0.3 };
            for x in &mut q.features {
                *x += uniform(&mut r, -noise, noise);
            }
            if i % 7 == 0 {
                for x in &mut q.features[19..] {
                    *x = uniform(&mut r, -50.0, 50.0);
                }
            }
            q
        })
        .collect()
}

#[test]
fn the_bounded_search_equals_brute_force() {
    for (db, seed) in [(small_db(), 2), (generated_db(2.0, 3), 4)] {
        for q in noisy_queries(&db, 500, seed) {
            let fast = db.query(&q).unwrap();
            let slow = db.query_brute(&q).unwrap();
            assert_eq!(fast.row, slow.row, "{q:?}");
            assert_eq!(fast.cost.to_bits(), slow.cost.to_bits(), "{q:?}");
            assert_eq!(fast, slow);
            assert_eq!(db.cost(&q, fast.row).to_bits(), fast.cost.to_bits());
        }
    }
}

/// The mean fraction of candidates fully costed on the 2-minute set (measured, debug and
/// release alike: it counts work, not time).
const MEASURED_PRUNED_FRACTION: f64 = 0.0249;

#[test]
fn the_bounded_search_prunes() {
    let db = generated_db(2.0, 3);
    let mut r = rng(5);
    let mut total = 0.0f64;
    for _ in 0..500 {
        let q = bench_query(&db, &mut r);
        let mut stats = MotionSearchStats::default();
        db.query_with_stats(&q, &mut stats);
        total += f64::from(stats.rows) / f64::from(db.candidates());
    }
    let mean = total / 500.0;
    println!(
        "the_bounded_search_prunes: {} candidates, mean fraction fully costed {mean:.4}",
        db.candidates()
    );
    assert!(
        mean <= MEASURED_PRUNED_FRACTION * 1.3,
        "{mean} against a measured {MEASURED_PRUNED_FRACTION}"
    );
}

/// Ticks one matcher: searches when it needs to, then advances.
fn tick(
    m: &mut MotionMatcher,
    goal: &MotionGoal,
    pose: &mut Pose,
) -> (Option<MatchDecision>, RootMotionDelta) {
    let decision = (m.need() != MotionSearchNeed::No).then(|| m.search(goal));
    let delta = m.advance(DT, true, pose).unwrap();
    (decision, delta)
}

#[test]
fn no_switch_for_gains_under_ten_percent() {
    let db = small_db();
    let walk = db.find_clip("walk").unwrap();
    let run = db.find_clip("run").unwrap();
    let m = MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.5).unwrap();
    let q = m.query_for(&MotionGoal::steady([0.0, RUN_V], 0.0));
    let c = db.cost(&q, db.row_at(walk, 0.5).unwrap());
    assert!(c > 0.0);
    let hit = |clip, time_s, cost| MatchHit {
        clip,
        time_s,
        row: db.row_at(clip, time_s).unwrap(),
        cost,
    };
    for k in [0.92, 0.905] {
        assert_eq!(
            m.decide(&q, Some(hit(run, 0.3, c * k))),
            MatchDecision::Keep { current_cost: c },
            "{k}"
        );
    }
    for k in [0.895, 0.5] {
        match m.decide(&q, Some(hit(run, 0.3, c * k))) {
            MatchDecision::Switch { gain, forced, .. } => {
                assert!(!forced);
                assert!((gain - (1.0 - k)).abs() < 1e-5, "{k}: {gain}");
            }
            other => panic!("{k}: {other:?}"),
        }
    }
    // Close in the playing clip keeps, at any cost.
    assert!(matches!(
        m.decide(&q, Some(hit(walk, 0.65, 0.0))),
        MatchDecision::Keep { .. }
    ));
    assert!(matches!(
        m.decide(&q, Some(hit(walk, 0.35, 0.0))),
        MatchDecision::Keep { .. }
    ));
    assert_eq!(m.decide(&q, None), MatchDecision::NoCandidate);

    // A one-shot ending must switch.
    let stop = db.find_clip("stop").unwrap();
    let ending =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), stop, 1.4).unwrap();
    assert_eq!(ending.need(), MotionSearchNeed::Forced);
    let q = ending.query_for(&MotionGoal::steady([0.0, 0.0], 0.0));
    let c = db.cost(&q, db.row_at(stop, 1.4).unwrap());
    assert!(matches!(
        ending.decide(&q, Some(hit(run, 0.3, c * 0.99))),
        MatchDecision::Switch { forced: true, .. }
    ));

    // A run following changing goals: every switch gains 10% or was forced.
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.0).unwrap();
    let mut pose = Pose::default();
    let mut r = rng(6);
    let mut goal = seeded_goal(&mut r);
    let mut switches = 0;
    for t in 0..600 {
        if t % 90 == 0 {
            goal = seeded_goal(&mut r);
        }
        if let (Some(MatchDecision::Switch { gain, forced, .. }), _) =
            tick(&mut m, &goal, &mut pose)
        {
            switches += 1;
            assert!(forced || gain >= 0.1 - 1e-6, "tick {t}: gain {gain}");
        }
    }
    println!("{switches} switches in 600 ticks");
    assert!(switches > 0);
}

fn clip_name(m: &MotionMatcher) -> String {
    m.database().clips()[usize::from(m.current().0 .0)]
        .clip
        .name
        .clone()
}

#[test]
fn the_matcher_follows_its_goal() {
    let db = small_db();
    let idle = db.find_clip("idle").unwrap();
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), idle, 0.0).unwrap();
    let mut pose = Pose::default();
    let mut trace = Vec::new();
    let mut follow =
        |m: &mut MotionMatcher, goal: MotionGoal, ticks: usize, trace: &mut Vec<String>| {
            (0..ticks)
                .map(|_| {
                    tick(m, &goal, &mut pose);
                    let name = clip_name(m);
                    trace.push(name.clone());
                    name
                })
                .collect::<Vec<_>>()
        };
    let walking = follow(
        &mut m,
        MotionGoal::steady([0.0, WALK_V], 0.0),
        180,
        &mut trace,
    );
    let first = walking.iter().position(|n| n == "walk");
    println!("walk from tick {first:?}");
    let first = first.expect("never walked");
    assert!(first < 60, "walk after {first} ticks: {walking:?}");
    assert!(
        walking[first..first + 120].iter().all(|n| n == "walk"),
        "{walking:?}"
    );
    let turning = follow(
        &mut m,
        MotionGoal::steady([0.0, WALK_V], FRAC_PI_2),
        60,
        &mut trace,
    );
    let first = turning.iter().position(|n| n == "turn_l");
    println!("turn_l from tick {first:?}");
    assert!(first.is_some_and(|f| f < 15), "{turning:?}");
    let stopping = follow(&mut m, MotionGoal::steady([0.0, 0.0], 0.0), 90, &mut trace);
    println!("stopping: {stopping:?}");
    assert_eq!(
        stopping.last().map(String::as_str),
        Some("idle"),
        "{stopping:?}"
    );
}

fn quat_angle(a: Quat, b: Quat) -> f32 {
    let d = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w)
        .abs()
        .min(1.0);
    2.0 * d.acos()
}

fn largest_turn(a: &Pose, b: &Pose) -> f32 {
    (0..a.len().min(b.len()))
        .map(|j| quat_angle(a.rotation[j], b.rotation[j]))
        .fold(0.0, f32::max)
}

/// A clip's own largest per-tick joint turn at 60 Hz, root held.
fn own_turn(db: &MotionDatabase, clip: MotionClipId) -> f32 {
    let skel = db.skeleton();
    let c = &db.clips()[usize::from(clip.0)].clip;
    let (mut a, mut b) = (Pose::default(), Pose::default());
    let steps = (c.duration_s / DT).ceil() as usize;
    let mut most = 0.0f32;
    for k in 0..steps {
        let (t0, t1) = (k as f32 * DT, ((k + 1) as f32 * DT).min(c.duration_s));
        c.sample(skel, t0, &mut a).unwrap();
        c.strip_root(skel, t0, &mut a);
        c.sample(skel, t1, &mut b).unwrap();
        c.strip_root(skel, t1, &mut b);
        most = most.max(largest_turn(&a, &b));
    }
    most
}

/// Where a fade's outgoing pose comes from, as the matcher samples it.
enum Outgoing {
    Clip(MotionClipId, f32),
    Frozen(Pose),
}

fn sample_stripped(db: &MotionDatabase, clip: MotionClipId, time: f32, out: &mut Pose) {
    let c = &db.clips()[usize::from(clip.0)].clip;
    c.sample(db.skeleton(), time, out).unwrap();
    c.strip_root(db.skeleton(), time, out);
}

#[test]
fn crossfades_do_not_pop_and_end_on_the_clip() {
    // The bound (reviews/p5/anim10-crossfade-weights-ruling.md, Q1): per joint and tick,
    // 1.25 × the larger of the two sources' own largest per-tick turn (0 for a frozen pose),
    // plus Δw × that joint's angle between the outgoing and incoming poses at that tick, plus
    // 1e-4 rad. The Δw term is what a linear crossfade adds by construction.
    let db = small_db();
    let own: Vec<f32> = (0..db.clips().len())
        .map(|i| own_turn(&db, MotionClipId(i as u16)))
        .collect();
    let walk = db.find_clip("walk").unwrap();
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.0).unwrap();
    let mut pose = Pose::default();
    m.advance(DT, true, &mut pose).unwrap();
    let mut prev = pose.clone();
    let mut r = rng(7);
    let mut goal = seeded_goal(&mut r);
    let (mut fades, mut ends, mut worst, mut largest_gap_term) = (0, 0, 0.0f32, 0.0f32);
    let mut outgoing: Option<Outgoing> = None;
    let (mut out_pose, mut in_pose) = (Pose::default(), Pose::default());
    let mut w_before = 1.0f32;
    for t in 0..1200 {
        if t % 45 == 0 {
            goal = seeded_goal(&mut r);
        }
        let (before, before_time) = m.current();
        let was_fading = m.fade_weight() < 1.0;
        let (decision, _) = tick(&mut m, &goal, &mut pose);
        if let Some(MatchDecision::Switch { .. }) = decision {
            fades += 1;
            outgoing = Some(if was_fading {
                Outgoing::Frozen(prev.clone())
            } else {
                Outgoing::Clip(before, before_time)
            });
            w_before = 0.0;
        } else if let Some(Outgoing::Clip(clip, time)) = &mut outgoing {
            let c = &db.clips()[usize::from(clip.0)];
            *time = if c.looping {
                (*time + DT).rem_euclid(c.clip.duration_s)
            } else {
                (*time + DT).min(c.clip.duration_s)
            };
        }
        if let Some(source) = &outgoing {
            // Advance the outgoing clip's time on the switch tick too.
            if let (Some(MatchDecision::Switch { .. }), Outgoing::Clip(clip, time)) =
                (&decision, source)
            {
                let c = &db.clips()[usize::from(clip.0)];
                let t1 = if c.looping {
                    (*time + DT).rem_euclid(c.clip.duration_s)
                } else {
                    (*time + DT).min(c.clip.duration_s)
                };
                outgoing = Some(Outgoing::Clip(*clip, t1));
            }
        }
        if let Some(source) = &outgoing {
            let (incoming, time) = m.current();
            sample_stripped(&db, incoming, time, &mut in_pose);
            let own_out = match source {
                Outgoing::Clip(clip, time) => {
                    sample_stripped(&db, *clip, *time, &mut out_pose);
                    own[usize::from(clip.0)]
                }
                Outgoing::Frozen(frozen) => {
                    out_pose.copy_from(frozen);
                    0.0
                }
            };
            let w = m.fade_weight();
            let dw = w - w_before;
            w_before = w;
            let base = 1.25 * own_out.max(own[usize::from(incoming.0)]);
            for j in 0..pose.len() {
                let gap = dw * quat_angle(out_pose.rotation[j], in_pose.rotation[j]);
                let bound = base + gap + 1e-4;
                let turn = quat_angle(prev.rotation[j], pose.rotation[j]);
                worst = worst.max(turn / bound);
                largest_gap_term = largest_gap_term.max(gap);
                assert!(
                    turn <= bound,
                    "tick {t} joint {j}: turn {turn} over {bound}"
                );
            }
            if w >= 1.0 {
                // The fade ended this tick: the pose is the incoming clip's own sample.
                assert_eq!(pose, in_pose, "tick {t}");
                outgoing = None;
                ends += 1;
            }
        }
        prev.copy_from(&pose);
    }
    println!(
        "{fades} switches, {ends} fades ended, worst turn {worst:.3} of the bound, largest \
         Δw term {largest_gap_term:.4} rad"
    );
    assert!(fades >= 10 && ends >= 5);

    // A switch during a fade fades out of the frozen pose.
    let run = db.find_clip("run").unwrap();
    let idle = db.find_clip("idle").unwrap();
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.0).unwrap();
    let mut pose = Pose::default();
    m.advance(DT, true, &mut pose).unwrap();
    let mut prev = pose.clone();
    let bound = 1.25
        * [walk, run, idle]
            .iter()
            .map(|c| own[usize::from(c.0)])
            .fold(0.0, f32::max)
        + 1e-4;
    let mut interrupted = false;
    for (k, goal) in [
        MotionGoal::steady([0.0, RUN_V], 0.0),
        MotionGoal::steady([0.0, 0.0], 0.0),
    ]
    .iter()
    .enumerate()
    {
        let fading = m.fade_weight() < 1.0;
        assert!(
            matches!(m.search(goal), MatchDecision::Switch { .. }),
            "switch {k}"
        );
        interrupted |= fading;
        for _ in 0..if k == 0 { 5 } else { 20 } {
            m.advance(DT, true, &mut pose).unwrap();
            let turn = largest_turn(&prev, &pose);
            assert!(turn <= bound, "switch {k}: {turn} over {bound}");
            prev.copy_from(&pose);
        }
    }
    assert!(interrupted);
}

#[test]
fn root_motion_follows_the_clips() {
    let db = small_db();
    let skel = Arc::clone(db.skeleton());
    let walk = db.find_clip("walk").unwrap();
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.25).unwrap();
    let mut pose = Pose::default();
    let mut sum = RootMotionDelta::default();
    for _ in 0..60 {
        sum = sum.then(&m.advance(DT, true, &mut pose).unwrap());
    }
    let want = db.clips()[usize::from(walk.0)]
        .clip
        .root_delta_span(&skel, 0.25, 1.0, true);
    for i in 0..3 {
        assert!(
            (sum.translation_m[i] - want.translation_m[i]).abs() < 1e-4,
            "{sum:?} != {want:?}"
        );
    }

    // During a fade the delta is the weight blend of the two clips' deltas.
    let run = db.find_clip("run").unwrap();
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.25).unwrap();
    assert!(matches!(
        m.search(&MotionGoal::steady([0.0, RUN_V], 0.0)),
        MatchDecision::Switch { .. }
    ));
    let (to, mut t_in) = m.current();
    assert_eq!(to, run);
    let mut t_out = 0.25f32;
    let clip = |id: MotionClipId| &db.clips()[usize::from(id.0)].clip;
    for _ in 0..8 {
        let d_out = clip(walk).root_delta_span(&skel, t_out, DT, true);
        let d_in = clip(run).root_delta_span(&skel, t_in, DT, true);
        let got = m.advance(DT, true, &mut pose).unwrap();
        let w = m.fade_weight();
        assert!(w < 1.0);
        for i in 0..3 {
            let want = d_out.translation_m[i] * (1.0 - w) + d_in.translation_m[i] * w;
            assert!((got.translation_m[i] - want).abs() < 1e-6, "{got:?}");
        }
        t_out = (t_out + DT).rem_euclid(clip(walk).duration_s);
        t_in = (t_in + DT).rem_euclid(clip(run).duration_s);
    }

    // Root motion off: no delta, and the root moves in the pose.
    let mut m =
        MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), walk, 0.0).unwrap();
    let mut a = Pose::default();
    let d = m.advance(DT, false, &mut a).unwrap();
    assert_eq!(d, RootMotionDelta::default());
    let mut b = Pose::default();
    m.advance(DT, false, &mut b).unwrap();
    let root = skel.root_motion_joint as usize;
    assert!(b.translation[root].z > a.translation[root].z);
}

fn world_with(config: AnimConfig) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    AnimationPlugin { config }.install(&mut world);
    world
}

fn matched(
    world: &mut World,
    db: &Arc<MotionDatabase>,
    x: f64,
    z: f64,
    goal: MotionGoal,
) -> Entity {
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(WorldPos(DVec3::new(x, 0.0, z))))
        .unwrap();
    let idle = db.find_clip("idle").unwrap();
    world
        .insert(
            e,
            MotionMatcher::new(Arc::clone(db), MotionMatchConfig::default(), idle, 0.0).unwrap(),
        )
        .unwrap();
    world.insert(e, goal).unwrap();
    e
}

fn stats(world: &World) -> AnimStats {
    world.resource::<AnimStats>().unwrap().clone()
}

#[test]
fn queries_are_capped_and_nobody_starves() {
    let db = small_db();
    let mut w = world_with(AnimConfig::default());
    let mut r = rng(8);
    let crowd: Vec<Entity> = (0..20)
        .map(|i| matched(&mut w, &db, i as f64, 0.0, seeded_goal(&mut r)))
        .collect();
    let mut waiting = vec![0u32; crowd.len()];
    let mut most = 0;
    for t in 0..300 {
        w.run_schedule();
        let s = stats(&w);
        assert_eq!(s.motion_matched, 20);
        assert!(s.motion_queries <= 8, "tick {t}: {}", s.motion_queries);
        most = most.max(s.motion_queries);
        let mut due = 0;
        for (i, e) in crowd.iter().enumerate() {
            let m = w.get::<MotionMatcher>(*e).unwrap();
            if m.since_search_s() <= DT * 1.01 {
                waiting[i] = 0;
            } else if m.need() != MotionSearchNeed::No {
                waiting[i] += 1;
                due += 1;
                assert!(
                    waiting[i] < 3,
                    "tick {t}: character {i} waited {}",
                    waiting[i]
                );
            }
        }
        let _ = due;
        if t == 0 {
            assert_eq!((s.motion_queries, s.motion_queries_deferred), (8, 12));
        }
    }
    assert_eq!(most, 8);

    for (cap, want) in [(3.0, 3), (0.0, 0)] {
        let mut config = AnimConfig::default();
        config.apply_from(|k| {
            (k == "anim.motion_queries_per_tick").then_some(SettingValue::Float(cap))
        });
        let mut w = world_with(config);
        for i in 0..20 {
            matched(&mut w, &db, i as f64, 0.0, seeded_goal(&mut r));
        }
        for _ in 0..30 {
            w.run_schedule();
            let s = stats(&w);
            assert_eq!(s.motion_queries, want);
            assert_eq!(s.motion_matched, 20);
            assert!(s.motion_queries_deferred > 0);
        }
    }
}

#[test]
fn only_full_rate_characters_search() {
    let db = small_db();
    let mut w = world_with(AnimConfig::default());
    w.insert_resource(AnimLodViewer(WorldPos(DVec3::new(0.0, 0.0, 0.0))));
    let goal = MotionGoal::steady([0.0, WALK_V], 0.0);
    let far = matched(&mut w, &db, 30.0, 0.0, goal);
    let pinned = matched(&mut w, &db, 0.0, 30.0, goal);
    w.insert(pinned, AnimLodPin(AnimLod::Full)).unwrap();
    let near = matched(&mut w, &db, 2.0, 0.0, goal);
    for _ in 0..30 {
        w.run_schedule();
    }
    let since = |e| w.get::<MotionMatcher>(e).unwrap().since_search_s();
    assert!(since(far).is_infinite());
    assert!(w.get::<Pose>(far).is_some_and(|p| !p.is_empty()));
    assert!(since(pinned).is_finite());
    assert!(since(near).is_finite());
}

#[test]
fn a_matcher_beside_a_graph_is_refused() {
    let db = small_db();
    let (graph, _) = walker();
    let mut w = world_with(AnimConfig::default());
    let mut both = Vec::new();
    for with_matcher in [false, true] {
        let e = w.spawn();
        w.insert(e, WorldTransform::default()).unwrap();
        w.insert(e, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
        w.insert(e, Pose::default()).unwrap();
        if with_matcher {
            let idle = db.find_clip("idle").unwrap();
            w.insert(
                e,
                MotionMatcher::new(Arc::clone(&db), MotionMatchConfig::default(), idle, 0.0)
                    .unwrap(),
            )
            .unwrap();
            w.insert(e, MotionGoal::steady([0.0, 1.0], 0.0)).unwrap();
        }
        both.push(e);
    }
    for _ in 0..10 {
        w.run_schedule();
        let s = stats(&w);
        assert_eq!(s.evaluated, 2);
        assert_eq!(s.errors, 1);
        assert_eq!(s.motion_matched, 0);
        assert!(s.last_error.as_deref().unwrap().contains("MotionMatcher"));
        assert_eq!(w.get::<Pose>(both[0]), w.get::<Pose>(both[1]));
    }
}

#[test]
fn matched_characters_are_drawn() {
    let db = small_db();
    let mut w = world_with(AnimConfig::default());
    let camera = WorldPos(DVec3::new(1.0, 1.6, -3.0));
    w.insert_resource(PaletteCamera(camera));
    let e = matched(
        &mut w,
        &db,
        2.0,
        0.0,
        MotionGoal::steady([0.0, WALK_V], 0.0),
    );
    for _ in 0..2 {
        w.run_schedule();
        w.run_label(ScheduleLabel::Extract);
    }
    let pose = w.get::<Pose>(e).unwrap().clone();
    let palette = w.get::<SkinningPalette>(e).unwrap();
    let mut want = SkinningPalette::default();
    pose.write_palette(
        db.skeleton(),
        Placement::new(WorldPos(DVec3::new(2.0, 0.0, 0.0)), Quat::IDENTITY),
        camera,
        &mut want,
    );
    assert_eq!(palette.current, want.current);
    assert!(w.get::<PreviousPose>(e).is_some());
}

fn determinism_run(workers: Option<usize>) -> (Vec<u64>, u32) {
    let db = small_db();
    let mut w = world_with(AnimConfig {
        deterministic: workers.is_none(),
        ..AnimConfig::default()
    });
    if let Some(n) = workers {
        w.insert_resource(SimJobs::new(n));
    }
    let mut r = rng(9);
    let mut crowd: Vec<Entity> = (0..16)
        .map(|i| matched(&mut w, &db, i as f64 * 0.5, 0.0, seeded_goal(&mut r)))
        .collect();
    crowd.sort_by_key(|e| e.to_bits());
    let (mut hashes, mut switches) = (Vec::new(), 0);
    for t in 0..1200 {
        if t % 60 == 0 {
            for e in &crowd {
                let g = seeded_goal(&mut r);
                w.insert(*e, g).unwrap();
            }
        }
        w.run_schedule();
        switches += stats(&w).motion_switches;
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            for b in v.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for e in &crowd {
            let m = w.get::<MotionMatcher>(*e).unwrap();
            let (clip, time) = m.current();
            mix(e.to_bits());
            mix(u64::from(clip.0));
            mix(u64::from(time.to_bits()));
            mix(w.get::<Pose>(*e).unwrap().hash());
            let d = w.get::<RootMotionDelta>(*e).unwrap();
            for v in d.translation_m {
                mix(u64::from(v.to_bits()));
            }
            mix(u64::from(d.yaw_rad.to_bits()));
        }
        hashes.push(h);
    }
    (hashes, switches)
}

#[test]
fn matched_characters_are_deterministic() {
    let (reference, switches) = determinism_run(None);
    assert!(switches >= 40, "{switches} switches");
    for workers in [0, 4] {
        let (hashes, s) = determinism_run(Some(workers));
        assert_eq!(s, switches);
        let first = hashes.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(first, None, "{workers} workers differ from tick {first:?}");
    }
}

#[test]
fn the_motion_setting_is_read() {
    assert_eq!(AnimConfig::default().motion_queries_per_tick, 8);
    assert!(SETTING_KEYS.contains(&"anim.motion_queries_per_tick"));
    for (value, want) in [(3.0, 3), (9.0, 8), (-1.0, 0), (f64::NAN, 8)] {
        let mut config = AnimConfig::default();
        config.apply_from(|k| {
            (k == "anim.motion_queries_per_tick").then_some(SettingValue::Float(value))
        });
        assert_eq!(config.motion_queries_per_tick, want, "{value}");
    }
}

#[test]
#[ignore]
#[allow(clippy::disallowed_methods)]
fn bench_motion_query() {
    // Ten minutes at 30 Hz: 300 two-second clips.
    let db = generated_db(10.0, 11);
    let mut r = rng(12);
    let queries: Vec<MotionQuery> = (0..1000).map(|_| bench_query(&db, &mut r)).collect();
    let _alone = euc_verify_harness::bench::exclusive();
    let mut samples = Vec::new();
    for chunk in queries.chunks(100) {
        let started = std::time::Instant::now();
        for q in chunk {
            std::hint::black_box(db.query(std::hint::black_box(q)));
        }
        samples.push(started.elapsed().as_secs_f64() * 1e6 / chunk.len() as f64);
    }
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_motion_query"),
        "µs",
        &samples,
    );
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    println!(
        "bench_motion_query: {} rows, {} candidates, {} KiB, median {:.2} µs a query",
        db.rows(),
        db.candidates(),
        db.resident_bytes() / 1024,
        sorted[sorted.len() / 2]
    );
}
