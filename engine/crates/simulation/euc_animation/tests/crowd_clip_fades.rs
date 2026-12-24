//! Crowd clip crossfades (ANIM-27): a `PhaseOnly` fades from one clip to another over a time,
//! the outgoing clip playing on at its own phase and its share falling linearly to 0; the crowd
//! step advances and counts fades, a promotion drops one, and all of it is the same on any
//! worker count.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, walker};
use euc_animation::*;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_physics::{SimJobs, WorldTransform};

/// Fade timing in the unit tests: 1/64 s ticks and 0.25 s fades make every weight an exact
/// binary fraction (16 ticks).
const DT64: f32 = 1.0 / 64.0;
const FADE_S: f32 = 0.25;
/// The world's own tick.
const DT: f32 = 1.0 / 60.0;

fn skeleton() -> Skeleton {
    Skeleton::from_ir(&biped()).unwrap()
}

fn clip(name: &str, duration: f32, swing: f32) -> Arc<AnimClip> {
    Arc::new(AnimClip::from_ir(&biped_cycle(name, duration, swing, 0.0), &skeleton()).unwrap())
}

fn clip_a() -> Arc<AnimClip> {
    clip("walk", 1.0, 0.5)
}

fn clip_b() -> Arc<AnimClip> {
    clip("jog", 0.75, 0.7)
}

fn clip_c() -> Arc<AnimClip> {
    clip("idle", 2.0, 0.1)
}

fn key(c: &AnimClip) -> u64 {
    crowd_clip_key(&c.name, c.skeleton)
}

fn phase_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

#[test]
fn a_crossfade_starts_where_the_clip_was_drawn() {
    let (a, b) = (clip_a(), clip_b());
    let mut p = PhaseOnly::new(Arc::clone(&a), 0.1, 1.0);
    for _ in 0..10 {
        p.advance(DT64);
    }
    let before: Vec<f32> = [0.0, 0.5, 1.0].iter().map(|&x| p.drawn_phase(x)).collect();
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    for (alpha, drawn) in [0.0, 0.5, 1.0].into_iter().zip(before) {
        let fade = p.drawn_fade(alpha).expect("a fade");
        assert_eq!(fade.clip_key, key(&a));
        assert_eq!(fade.phase.to_bits(), drawn.to_bits(), "alpha {alpha}");
        assert_eq!(fade.weight, 1.0);
        assert_eq!(p.drawn_phase(alpha), 0.4);
    }
    assert_eq!(p.clip_key(), key(&b));
    assert_eq!(p.fade_clip().map(|c| key(c)), Some(key(&a)));
    assert_eq!(p.fade_weight(), 1.0);
}

#[test]
fn crossfade_weights_fall_linearly_and_the_fade_ends() {
    let (a, b) = (clip_a(), clip_b());
    let mut p = PhaseOnly::new(Arc::clone(&a), 0.7, 1.0);
    let mut out_twin = p.clone();
    for _ in 0..3 {
        p.advance(DT64);
        out_twin.advance(DT64);
    }
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    let mut in_twin = PhaseOnly::new(Arc::clone(&a), 0.0, 1.0);
    in_twin.set_clip(Arc::clone(&b), 0.4);
    for n in 1..=16u32 {
        p.advance(DT64);
        out_twin.advance(DT64);
        in_twin.advance(DT64);
        let weight = 1.0 - n as f32 / 16.0;
        assert_eq!(p.fade_weight().to_bits(), weight.to_bits(), "tick {n}");
        let fade = p.drawn_fade(1.0).expect("the fade runs to weight 0");
        assert_eq!(fade.weight.to_bits(), weight.to_bits(), "tick {n}");
        assert_eq!(fade.phase.to_bits(), out_twin.phase.to_bits(), "tick {n}");
        assert_eq!(p.phase.to_bits(), in_twin.phase.to_bits(), "tick {n}");
    }
    assert_eq!(p.fade_weight(), 0.0);
    assert!(p.drawn_fade(1.0).is_some());
    p.advance(DT64);
    assert!(p.drawn_fade(1.0).is_none());
    assert!(p.fade_clip().is_none());
    assert_eq!(p.fade_weight(), 0.0);

    // The rate set after the call is the incoming clip's alone.
    let mut p = PhaseOnly::new(Arc::clone(&a), 0.7, 1.0);
    let mut out_twin = p.clone();
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    p.rate = 2.0;
    let mut in_twin = PhaseOnly::new(Arc::clone(&b), 0.4, 2.0);
    for n in 1..=8 {
        p.advance(DT64);
        out_twin.advance(DT64);
        in_twin.advance(DT64);
        let fade = p.drawn_fade(1.0).unwrap();
        assert_eq!(fade.phase.to_bits(), out_twin.phase.to_bits(), "tick {n}");
        assert_eq!(p.phase.to_bits(), in_twin.phase.to_bits(), "tick {n}");
    }
}

#[test]
fn drawn_fade_runs_between_ticks() {
    let (a, b) = (clip_a(), clip_b());
    // A 1 s clip at rate 6.4: a 0.1 step a 1/64 s tick, passing 1.0 on the tick after the call.
    let mut p = PhaseOnly::new(Arc::clone(&a), 0.95, 6.4);
    p.crossfade_to(Arc::clone(&b), 0.0, FADE_S);
    p.advance(DT64);
    let last = (p.drawn_fade(0.0).unwrap(), p.drawn_fade(1.0).unwrap());
    assert!(phase_gap(last.0.phase, 0.95) < 1e-6, "{:?}", last.0);
    assert!(phase_gap(last.1.phase, 0.05) < 1e-6, "{:?}", last.1);
    assert_eq!(last.0.weight, 1.0);
    assert_eq!(last.1.weight, 1.0 - 1.0 / 16.0);
    let mid = p.drawn_fade(0.5).unwrap();
    assert!(phase_gap(mid.phase, 0.0) < 1e-6, "{mid:?}");
    assert_eq!(mid.weight, 1.0 - 0.5 / 16.0);
    for alpha in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let d = p.drawn_fade(alpha).unwrap();
        assert!((0.0..1.0).contains(&d.phase), "{d:?}");
        assert_eq!(d.weight, 1.0 - alpha / 16.0, "alpha {alpha}");
    }
    // The tick after: from this tick's values to the next.
    let now = p.drawn_fade(1.0).unwrap();
    p.advance(DT64);
    let next = p.drawn_fade(0.0).unwrap();
    assert_eq!(next.weight.to_bits(), now.weight.to_bits());
    assert!(phase_gap(next.phase, now.phase) < 1e-6);
    // Backwards, the other way round.
    let mut back = PhaseOnly::new(Arc::clone(&a), 0.05, -6.4);
    back.crossfade_to(Arc::clone(&b), 0.0, FADE_S);
    back.advance(DT64);
    let d = back.drawn_fade(0.5).unwrap();
    assert!(phase_gap(d.phase, 0.0) < 1e-6, "{d:?}");
    assert!(phase_gap(back.drawn_fade(0.0).unwrap().phase, 0.05) < 1e-6);
}

fn same(p: &PhaseOnly, q: &PhaseOnly) -> bool {
    p.phase.to_bits() == q.phase.to_bits()
        && p.rate.to_bits() == q.rate.to_bits()
        && p.clip_key() == q.clip_key()
        && p.drawn_phase(0.5).to_bits() == q.drawn_phase(0.5).to_bits()
        && p.drawn_fade(0.5) == q.drawn_fade(0.5)
}

#[test]
fn crossfade_cases() {
    let (a, b, c) = (clip_a(), clip_b(), clip_c());
    let start = || {
        let mut p = PhaseOnly::new(Arc::clone(&a), 0.3, 1.0);
        p.advance(DT64);
        p
    };
    // A time that is not a positive finite number cuts.
    for time in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let mut p = start();
        let mut twin = start();
        p.crossfade_to(Arc::clone(&b), 0.4, time);
        twin.set_clip(Arc::clone(&b), 0.4);
        assert!(same(&p, &twin), "time {time}");
        assert!(p.drawn_fade(0.5).is_none());
    }

    // set_clip during a fade clears it.
    let mut p = start();
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    p.advance(DT64);
    p.set_clip(Arc::clone(&c), 0.2);
    assert!(p.drawn_fade(1.0).is_none());
    assert_eq!(p.fade_weight(), 0.0);

    // Back to A at weight 0.75: B goes out at 0.25, both phases kept.
    let mut p = start();
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    for _ in 0..4 {
        p.advance(DT64);
    }
    assert_eq!(p.fade_weight(), 0.75);
    let (a_phase, b_phase) = (p.drawn_fade(1.0).unwrap().phase, p.phase);
    let (fade_before, phase_before) = (p.drawn_fade(1.0).unwrap(), p.drawn_phase(1.0));
    p.crossfade_to(Arc::clone(&a), 0.9, FADE_S);
    assert_eq!(p.clip_key(), key(&a));
    assert_eq!(p.phase.to_bits(), a_phase.to_bits(), "A keeps its phase");
    let fade = p.drawn_fade(1.0).unwrap();
    assert_eq!(fade.clip_key, key(&b));
    assert_eq!(fade.phase.to_bits(), b_phase.to_bits(), "B keeps its phase");
    assert_eq!(fade.weight, 0.25);
    assert_eq!(fade.phase.to_bits(), phase_before.to_bits());
    assert_eq!(p.drawn_phase(1.0).to_bits(), fade_before.phase.to_bits());
    assert_eq!(fade.weight, 1.0 - fade_before.weight);
    // It runs on to the end from there: 4 more ticks take B's share to 0.
    for _ in 0..4 {
        p.advance(DT64);
    }
    assert_eq!(p.fade_weight(), 0.0);

    // To a third clip at weight 0.5: B goes out at weight 1 and A is gone.
    let mut p = start();
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    for _ in 0..8 {
        p.advance(DT64);
    }
    assert_eq!(p.fade_weight(), 0.5);
    let b_phase = p.phase;
    p.crossfade_to(Arc::clone(&c), 0.1, FADE_S);
    assert_eq!(p.clip_key(), key(&c));
    let fade = p.drawn_fade(1.0).unwrap();
    assert_eq!(
        (fade.clip_key, fade.phase.to_bits(), fade.weight),
        (key(&b), b_phase.to_bits(), 1.0)
    );

    // A cut in the middle of a fade, to a third clip or back to the outgoing one, clears it.
    for to in [&c, &a] {
        let mut p = start();
        p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
        p.advance(DT64);
        p.crossfade_to(Arc::clone(to), 0.2, 0.0);
        assert_eq!((p.clip_key(), p.phase), (key(to), 0.2));
        assert!(p.drawn_fade(1.0).is_none());
    }

    // To a third clip right after turning round at 0.75: A shows more, and is the clip played.
    let mut p = start();
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    for _ in 0..4 {
        p.advance(DT64);
    }
    p.crossfade_to(Arc::clone(&a), 0.0, FADE_S);
    let a_phase = p.phase;
    p.crossfade_to(Arc::clone(&c), 0.1, FADE_S);
    let fade = p.drawn_fade(1.0).unwrap();
    assert_eq!(
        (fade.clip_key, fade.phase.to_bits(), fade.weight),
        (key(&a), a_phase.to_bits(), 1.0)
    );

    // set_clip restarts the clip it plays.
    let mut p = start();
    p.set_clip(Arc::clone(&a), 0.0);
    assert_eq!((p.clip_key(), p.phase), (key(&a), 0.0));
}

/// ANIM-36: a game may ask for the clip it wants every tick.
#[test]
fn asking_every_tick_for_the_clip_it_plays_changes_nothing() {
    let (a, b) = (clip_a(), clip_b());
    for time in [FADE_S, 0.0] {
        let mut asked = PhaseOnly::new(Arc::clone(&a), 0.3, 1.0);
        let mut twin = asked.clone();
        for tick in 0..60 {
            // It asks for A, and from tick 10 for B: the first ask starts a fade, which runs
            // and ends as if B was asked for once.
            if tick == 10 {
                twin.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
                asked.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
            }
            let want = if tick < 10 { &a } else { &b };
            asked.crossfade_to(Arc::clone(want), 0.4, time);
            asked.advance(DT64);
            twin.advance(DT64);
            assert!(same(&asked, &twin), "tick {tick}, time {time}");
        }
        assert!(asked.fade_clip().is_none());
    }
}

/// ANIM-36: a third clip mid-fade fades out of whichever clip shows more.
#[test]
fn a_third_clip_fades_out_of_the_clip_that_shows_more() {
    let (a, b, c) = (clip_a(), clip_b(), clip_c());
    for (ticks, share, from_a) in [(4, 0.75, true), (12, 0.25, false)] {
        let mut p = PhaseOnly::new(Arc::clone(&a), 0.3, 1.5);
        p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
        p.rate = 0.5;
        for _ in 0..ticks {
            p.advance(DT64);
        }
        assert_eq!(p.fade_weight(), share);
        // What it fades out of, playing on alone at its own rate.
        let mut twin = match from_a {
            true => PhaseOnly::new(Arc::clone(&a), p.drawn_fade(1.0).unwrap().phase, 1.5),
            false => PhaseOnly::new(Arc::clone(&b), p.phase, 0.5),
        };
        p.crossfade_to(Arc::clone(&c), 0.1, 2.0 * FADE_S);
        assert_eq!((p.clip_key(), p.phase), (key(&c), 0.1));
        for tick in 0..=32 {
            let fade = p.drawn_fade(1.0).unwrap();
            assert_eq!(fade.clip_key, twin.clip_key(), "share {share}");
            assert_eq!(fade.phase.to_bits(), twin.phase.to_bits(), "tick {tick}");
            assert_eq!(fade.weight, 1.0 - tick as f32 / 32.0, "tick {tick}");
            p.advance(DT64);
            twin.advance(DT64);
        }
        assert!(p.fade_clip().is_none());
    }
}

/// ANIM-36: on the tick a fade's share reaches 0, going back is a new fade.
#[test]
fn going_back_once_a_fade_has_ended_starts_from_the_phase_given() {
    let (a, b) = (clip_a(), clip_b());
    let mut p = PhaseOnly::new(Arc::clone(&a), 0.3, 1.0);
    p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    for _ in 0..16 {
        p.advance(DT64);
    }
    assert_eq!(p.drawn_fade(1.0).unwrap().weight, 0.0);
    let b_phase = p.phase;
    p.crossfade_to(Arc::clone(&a), 0.9, FADE_S);
    assert_eq!((p.clip_key(), p.phase), (key(&a), 0.9));
    let fade = p.drawn_fade(1.0).unwrap();
    assert_eq!(
        (fade.clip_key, fade.phase.to_bits(), fade.weight),
        (key(&b), b_phase.to_bits(), 1.0)
    );
}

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

/// The walker as a crowd archetype, as `tests/crowd.rs` has it.
fn archetype() -> CrowdAnim {
    let (graph, _) = walker();
    CrowdAnim::new(graph, "moves", clip_a(), 1.0)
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

fn promoted(world: &World, e: Entity) -> bool {
    world.get::<AnimGraphInstance>(e).is_some()
}

fn same_fade(p: &PhaseOnly, q: &PhaseOnly) -> bool {
    p.phase.to_bits() == q.phase.to_bits()
        && p.clip_key() == q.clip_key()
        && p.drawn_fade(1.0) == q.drawn_fade(1.0)
}

#[test]
fn the_crowd_step_fades_drops_on_promotion_and_demotes_clean() {
    let crowd = archetype();
    let b = clip_b();
    let mut w = world_with(AnimConfig::default());
    w.insert_resource(AnimLodViewer(WorldPos::ORIGIN));
    let all: Vec<Entity> = (0..8)
        .map(|i| crowd_at(&mut w, &crowd, 120.0 + i as f64, 0.0, 0.1 * i as f32))
        .collect();
    // A plain PhaseOnly, with no CrowdAnim, fades too.
    let plain = w.spawn();
    w.insert(plain, PhaseOnly::new(clip_a(), 0.2, 1.0)).unwrap();
    w.run_schedule();
    let mut twins: Vec<PhaseOnly> = all[..5]
        .iter()
        .chain([&plain])
        .map(|e| {
            let p = w.get_mut::<PhaseOnly>(*e).unwrap();
            p.crossfade_to(Arc::clone(&b), 0.4, FADE_S);
            p.clone()
        })
        .collect();
    let mut ended = false;
    for t in 0..40 {
        w.run_schedule();
        for twin in &mut twins {
            twin.advance(DT);
        }
        for (i, e) in all[..5].iter().chain([&plain]).enumerate() {
            let p = w.get::<PhaseOnly>(*e).unwrap();
            assert!(same_fade(p, &twins[i]), "tick {t}, body {i}");
        }
        let fading = twins.iter().filter(|p| p.fade_clip().is_some()).count() as u32;
        assert_eq!(stats(&w).crowd_fading, fading, "tick {t}");
        assert!(fading == 6 || fading == 0, "tick {t}: {fading}");
        ended |= fading == 0;
        assert_eq!(stats(&w).crowd_fades_dropped, 0);
    }
    assert!(ended, "the fades end");

    // A fading one moved inside 80 m is promoted that tick and its fade dropped.
    let e = all[6];
    w.get_mut::<PhaseOnly>(e)
        .unwrap()
        .crossfade_to(Arc::clone(&b), 0.4, FADE_S);
    w.run_schedule();
    assert_eq!(stats(&w).crowd_fading, 1);
    let incoming = w.get::<PhaseOnly>(e).unwrap().phase;
    w.insert(e, at(5.0, 0.0)).unwrap();
    w.run_schedule();
    assert!(promoted(&w, e));
    let s = stats(&w);
    assert_eq!(
        (s.crowd_promoted, s.crowd_fades_dropped, s.crowd_fading),
        (1, 1, 0)
    );
    let node = w
        .get::<AnimGraphInstance>(e)
        .unwrap()
        .node_phase("moves")
        .unwrap();
    // ANIM-11's seek: the phase before this tick's advance, then the tick's time.
    let expected = (incoming + DT / clip_a().duration_s).rem_euclid(1.0);
    assert!(phase_gap(node, expected) < 1e-5, "{node} vs {expected}");

    // Back past 96 m it demotes once settled, with no fade.
    w.insert(e, at(150.0, 0.0)).unwrap();
    let mut ticks = 0;
    while promoted(&w, e) {
        w.run_schedule();
        ticks += 1;
        assert!(ticks < 120, "still a graph after {ticks} ticks");
    }
    let p = w.get::<PhaseOnly>(e).unwrap();
    assert!(p.drawn_fade(1.0).is_none());
    assert!(p.fade_clip().is_none());
    assert_eq!(stats(&w).crowd_fading, 0);
}

fn fade_hash(world: &World, crowd: &[Entity]) -> u64 {
    // FNV-1a over (entity, form, phase, fade phase and weight, or pose bits), in entity order.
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
            mix(p.clip_key());
            if let Some(f) = p.drawn_fade(1.0) {
                mix(f.clip_key);
                mix(u64::from(f.phase.to_bits()));
                mix(u64::from(f.weight.to_bits()));
            }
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

/// `tests/crowd.rs`'s crossing, with a crossfade started every tick: per-tick hashes, fades
/// started and fades dropped.
fn crossing(workers: Option<usize>) -> (Vec<u64>, u32, u32) {
    let crowd = archetype();
    let (a, b) = (clip_a(), clip_b());
    let mut w = world_with(AnimConfig {
        deterministic: workers.is_none(),
        ..AnimConfig::default()
    });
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
    let (mut hashes, mut started, mut dropped) = (Vec::new(), 0, 0);
    for t in 0..1200usize {
        let e = all[(t * 7919) % all.len()];
        if let Some(p) = w.get_mut::<PhaseOnly>(e) {
            let to = if p.clip_key() == key(&a) { &b } else { &a };
            p.crossfade_to(Arc::clone(to), 0.0, FADE_S);
            started += 1;
        }
        let x = 40.0 + 6.0 * t as f64 / 60.0;
        w.insert_resource(AnimLodViewer(WorldPos(DVec3::new(x, 0.0, 60.0))));
        w.run_schedule();
        dropped += stats(&w).crowd_fades_dropped;
        hashes.push(fade_hash(&w, &all));
    }
    (hashes, started, dropped)
}

#[test]
fn crowd_fades_are_deterministic_across_worker_counts() {
    let (reference, started, dropped) = crossing(None);
    println!("{started} crossfades started, {dropped} dropped by a promotion");
    assert!(
        started >= 200 && dropped >= 1,
        "{started} fades started, {dropped} dropped"
    );
    for workers in [0, 1, 2, 4] {
        let (hashes, s, d) = crossing(Some(workers));
        assert_eq!((s, d), (started, dropped), "{workers} workers");
        let first = hashes.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(first, None, "{workers} workers differ from tick {first:?}");
    }
}
