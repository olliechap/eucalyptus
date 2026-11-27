//! Perception (BEH-05): sight with batched rays, hearing and damage stimuli, awareness and
//! memory, the ray budget, and the information-hiding property: a brain's memory never changes
//! with what it could not perceive.

use euc_audio_types::{GameplayLoudness, LoudnessKind};
use euc_behavior::*;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{Collider, PhysicsPlugin, PhysicsWorldDesc, RigidBody, ShapeRef, WorldTransform};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// An observer at the origin looking along +X, and a wall 10 m out spanning z -2..2.
fn arena() -> (World, Entity) {
    let mut w = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    BehaviorPlugin.install(&mut w);
    let wall = w.spawn();
    w.insert(wall, WorldTransform::at(wp(10.0, 2.0, 0.0)))
        .unwrap();
    w.insert(wall, RigidBody::fixed()).unwrap();
    w.insert(
        wall,
        Collider::new(ShapeRef::cuboid(Vec3::new(0.25, 2.0, 2.0))),
    )
    .unwrap();
    let obs = w.spawn();
    w.insert(obs, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    w.insert(
        obs,
        Perception {
            look_dir: Vec3::new(1.0, 0.0, 0.0),
            ..Perception::default()
        },
    )
    .unwrap();
    (w, obs)
}

fn target(w: &mut World, at: WorldPos) -> Entity {
    let t = w.spawn();
    w.insert(t, WorldTransform::at(at)).unwrap();
    w.insert(
        t,
        Perceivable {
            faction: FactionId(1),
            ..Perceivable::default()
        },
    )
    .unwrap();
    t
}

fn memory(w: &World, obs: Entity) -> PerceptionMemory {
    w.get::<PerceptionMemory>(obs).cloned().unwrap_or_default()
}

fn move_to(w: &mut World, e: Entity, at: WorldPos) {
    w.insert(e, WorldTransform::at(at)).unwrap();
}

#[test]
fn sight_needs_range_cone_and_a_clear_line() {
    let (mut w, obs) = arena();
    let near = target(&mut w, wp(5.0, 0.0, 1.0));
    let behind = target(&mut w, wp(-5.0, 0.0, 0.0));
    let far = target(&mut w, wp(45.0, 0.0, 6.0));
    let walled = target(&mut w, wp(15.0, 0.0, 0.0));
    let friend = w.spawn();
    w.insert(friend, WorldTransform::at(wp(4.0, 0.0, -1.0)))
        .unwrap();
    w.insert(friend, Perceivable::default()).unwrap();
    let mut combat_at = None;
    for t in 0..60 {
        w.run_schedule();
        if combat_at.is_none() && memory(&w, obs).awareness(near) == Awareness::Combat {
            combat_at = Some(t);
        }
    }
    let m = memory(&w, obs);
    let r = m.last_known(near).unwrap();
    assert!(r.visible && r.confidence == 1.0);
    assert_eq!(r.last_pos, wp(5.0, 0.0, 1.0));
    // About 0.4 s of full sight at 2.5 a second.
    let ticks = combat_at.unwrap();
    assert!((20..=35).contains(&ticks), "{ticks}");
    for e in [behind, far, walled, friend] {
        assert!(m.last_known(e).is_none(), "{e:?}");
    }
    // Step out from behind the wall and it is seen.
    move_to(&mut w, walled, wp(15.0, 0.0, 4.0));
    w.run_schedule();
    assert!(memory(&w, obs)
        .last_known(walled)
        .is_some_and(|r| r.visible));
}

#[test]
fn memory_decays_and_forgets() {
    let (mut w, obs) = arena();
    let t = target(&mut w, wp(5.0, 0.0, 0.0));
    for _ in 0..60 {
        w.run_schedule();
    }
    // Hide it: the record keeps the last known point, loses confidence, then goes.
    move_to(&mut w, t, wp(15.0, 0.0, 0.5));
    w.run_schedule();
    let r = *memory(&w, obs).last_known(t).unwrap();
    assert!(!r.visible);
    assert_eq!(
        r.last_pos,
        wp(5.0, 0.0, 0.0),
        "where it was last seen, not where it is"
    );
    for _ in 0..60 * 9 {
        w.run_schedule();
    }
    assert!(
        memory(&w, obs).last_known(t).is_none(),
        "forgotten after memory_s with no meter"
    );
}

#[test]
fn noises_and_damage_are_heard() {
    let (mut w, obs) = arena();
    w.insert(obs, Brain::new(BrainAssetId(0))).unwrap();
    // A gunshot behind the observer, inside its radius: a hearing record at the noise.
    let shooter = target(&mut w, wp(-20.0, 0.0, 3.0));
    w.send_event(GameplayLoudness {
        pos: wp(-20.0, 1.0, 3.0),
        radius_m: 50.0,
        kind: LoudnessKind::Gunshot,
        source: Some(shooter),
        tick: 0,
    });
    // Events are read the run after they are sent.
    w.run_schedule();
    w.run_schedule();
    let r = *memory(&w, obs).last_known(shooter).unwrap();
    assert_eq!(
        (r.sense, r.awareness),
        (SenseKind::Hearing, Awareness::Alerted)
    );
    assert_eq!(r.last_pos, wp(-20.0, 1.0, 3.0));
    // Too far to hear.
    let quiet = target(&mut w, wp(-90.0, 0.0, 0.0));
    w.send_event(GameplayLoudness {
        pos: wp(-90.0, 0.0, 0.0),
        radius_m: 50.0,
        kind: LoudnessKind::Footstep,
        source: Some(quiet),
        tick: 1,
    });
    w.run_schedule();
    w.run_schedule();
    assert!(memory(&w, obs).last_known(quiet).is_none());
    // Damage puts it straight into combat and wakes the brain.
    let sniper = target(&mut w, wp(-200.0, 0.0, 0.0));
    w.send_event(Stimulus {
        kind: StimulusKind::Damage,
        pos: wp(-200.0, 1.5, 0.0),
        radius_m: 0.0,
        instigator: Some(sniper),
        target: Some(obs),
    });
    w.run_schedule();
    euc_behavior::perceive(&mut w);
    assert_eq!(memory(&w, obs).awareness(sniper), Awareness::Combat);
    assert!(w.resource::<BrainScheduler>().unwrap().is_woken(obs));
    assert!(w
        .get::<Brain>(obs)
        .unwrap()
        .flags
        .contains(BrainFlags::COMBAT));
}

#[test]
fn the_ray_budget_spreads_checks_by_staleness() {
    let (mut w, obs) = arena();
    w.resource_mut::<PerceptionConfig>().unwrap().rays_per_tick = 6;
    let ts: Vec<Entity> = (0..5)
        .map(|i| target(&mut w, wp(4.0 + i as f64, 0.0, 6.0 - 3.0 * i as f64 / 2.0)))
        .collect();
    let mut seen = vec![false; 5];
    for _ in 0..4 {
        w.run_schedule();
        let s = *w.resource::<PerceptionStats>().unwrap();
        assert_eq!((s.candidates, s.checked, s.rays, s.deferred), (5, 2, 6, 3));
        for (i, t) in ts.iter().enumerate() {
            seen[i] |= memory(&w, obs).last_known(*t).is_some();
        }
    }
    assert!(
        seen.iter().all(|s| *s),
        "every candidate gets a turn: {seen:?}"
    );
}

#[test]
fn information_hiding() {
    // The observer's memory is a function of what it perceived only. Two worlds differ only in
    // where a hidden target wanders behind the wall: the memories must be identical every tick,
    // and no record ever holds a position the observer did not see or hear.
    for seed in 0..16u64 {
        let run = |path_seed: u64| {
            let (mut w, obs) = arena();
            let seen = target(&mut w, wp(6.0, 0.0, -1.0));
            let hidden = target(&mut w, wp(14.0, 0.0, 0.0));
            let mut rng = Rng::stream(path_seed, StreamId(seed));
            let mut log = Vec::new();
            for t in 0..120 {
                // Wander behind the wall, in its shadow.
                let x = 12.0 + f64::from(rng.f32()) * 8.0;
                let z = (f64::from(rng.f32()) - 0.5) * 1.5;
                move_to(&mut w, hidden, wp(x, 0.0, z));
                // The seen target sidesteps the same way in both runs.
                move_to(&mut w, seen, wp(6.0, 0.0, -1.0 + f64::from(t % 20) * 0.05));
                w.run_schedule();
                let m = memory(&w, obs);
                assert!(
                    m.last_known(hidden).is_none(),
                    "seed {seed} tick {t}: saw through the wall"
                );
                log.push(format!("{m:?}"));
            }
            log
        };
        assert_eq!(run(1), run(2), "seed {seed}");
    }
}

#[test]
fn settings_configure_the_ray_budget() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/game-ai/behavior.settings.ron"
    );
    let catalogue = Catalogue::new(vec![ModuleSettings::from_ron(
        &std::fs::read_to_string(path).unwrap(),
    )
    .unwrap()]);
    assert_eq!(
        PerceptionConfig::from_settings(&catalogue.resolve(&Values::new(), None)).rays_per_tick,
        4096
    );
    let mut saved = Values::new();
    saved.set("ai.perception_rays_per_tick", SettingValue::Int(512));
    assert_eq!(
        PerceptionConfig::from_settings(&catalogue.resolve(&saved, None)).rays_per_tick,
        512
    );
}

/// The sight rays go out on the simulation's jobs (BEH-23): what every observer remembers and the
/// tick's counters are the same with no pool, with a pool of no workers and with three.
#[test]
fn sight_is_the_same_at_any_worker_count() {
    let run = |jobs: Option<usize>| {
        let mut w = World::new(WorldDesc::default());
        if let Some(workers) = jobs {
            w.insert_resource(euc_physics::SimJobs::new(workers));
        }
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut w)
        .unwrap();
        if jobs.is_none() {
            w.remove_resource::<euc_physics::SimJobs>();
        }
        BehaviorPlugin.install(&mut w);
        let wall = w.spawn();
        w.insert(wall, WorldTransform::at(wp(0.0, 2.0, 8.0)))
            .unwrap();
        w.insert(wall, RigidBody::fixed()).unwrap();
        w.insert(
            wall,
            Collider::new(ShapeRef::cuboid(Vec3::new(0.25, 2.0, 8.0))),
        )
        .unwrap();
        let mut observers = Vec::new();
        for i in 0..24 {
            let o = w.spawn();
            w.insert(o, WorldTransform::at(wp(-30.0, 0.0, f64::from(i) - 12.0)))
                .unwrap();
            w.insert(
                o,
                Perception {
                    look_dir: Vec3::new(1.0, 0.0, 0.0),
                    sight_m: 80.0,
                    ..Perception::default()
                },
            )
            .unwrap();
            observers.push(o);
            target(
                &mut w,
                wp(20.0 + f64::from(i % 6), 0.0, f64::from(i / 6) * 3.0 - 6.0),
            );
        }
        w.run_schedule();
        let mut perceiver = euc_behavior::Perceiver::default();
        let mut seen = Vec::new();
        for _ in 0..8 {
            perceiver.run(&mut w);
            seen.push(*w.resource::<PerceptionStats>().unwrap());
        }
        let memories: Vec<_> = observers.iter().map(|&o| memory(&w, o)).collect();
        (seen, memories)
    };
    let alone = run(None);
    assert!(alone.0.iter().all(|s| s.rays > 0), "{:?}", alone.0);
    assert!(
        alone.1.iter().any(|m| !m.records.is_empty()),
        "something was seen"
    );
    assert_eq!(run(Some(0)), alone, "a pool of no workers");
    assert_eq!(run(Some(3)), alone, "three workers");
}

#[test]
#[ignore = "bench: cargo test -p euc_behavior --release --test perception -- --ignored bench_perceive"]
fn bench_perceive() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // 64 observers and 64 hostile targets all in view: 4,096 candidates, of which the default
    // budget of 4,096 rays checks 1,365 a tick.
    let (mut w, _) = arena();
    for i in 0..64 {
        let o = w.spawn();
        w.insert(o, WorldTransform::at(wp(-30.0, 0.0, f64::from(i) - 32.0)))
            .unwrap();
        w.insert(
            o,
            Perception {
                look_dir: Vec3::new(1.0, 0.0, 0.0),
                sight_m: 80.0,
                ..Perception::default()
            },
        )
        .unwrap();
        target(
            &mut w,
            wp(20.0 + f64::from(i % 8), 0.0, f64::from(i / 8) * 3.0 - 12.0),
        );
    }
    // One tick of the schedule syncs physics, so the wall is a collider the rays can hit.
    w.run_schedule();
    // The runtime keeps one `Perceiver` across ticks (BEH-20), so the bench does too.
    let mut perceiver = euc_behavior::Perceiver::default();
    euc_verify_harness::bench::measure("euc_behavior::bench_perceive", || {
        perceiver.run(&mut w);
        w.resource::<PerceptionStats>().unwrap().rays
    });
}

/// The budget takes the same checks in the same order as the comparator sort it replaced
/// (BEH-23): a digest of every observer's memory after each of 12 ticks, with 256 candidates,
/// equal priorities among them (targets mirrored about each observer row) and a budget of 50
/// checks, equals the digest recorded on main before the change (f244ce31).
#[test]
fn the_budget_picks_what_main_picked() {
    let mut w = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    BehaviorPlugin.install(&mut w);
    w.resource_mut::<PerceptionConfig>().unwrap().rays_per_tick = 150;
    let mut observers = Vec::new();
    for i in 0..16 {
        let o = w.spawn();
        w.insert(
            o,
            WorldTransform::at(wp(-20.0, 0.0, f64::from(i % 4) * 2.0)),
        )
        .unwrap();
        w.insert(
            o,
            Perception {
                look_dir: Vec3::new(1.0, 0.0, 0.0),
                sight_m: 80.0,
                ..Perception::default()
            },
        )
        .unwrap();
        observers.push(o);
    }
    let mut targets = Vec::new();
    for i in 0..16 {
        let z = f64::from(i / 2) * if i % 2 == 0 { 1.0 } else { -1.0 };
        targets.push(target(&mut w, wp(10.0, 0.0, z)));
    }
    let mut digest = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |v: u64| {
        for b in v.to_le_bytes() {
            digest = (digest ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for _ in 0..12 {
        w.run_schedule();
        let s = *w.resource::<PerceptionStats>().unwrap();
        mix(u64::from(s.candidates) << 32 | u64::from(s.checked));
        mix(u64::from(s.deferred));
        for (oi, &o) in observers.iter().enumerate() {
            for r in &memory(&w, o).records {
                let ti = targets.iter().position(|&t| t == r.target).unwrap() as u64;
                mix(oi as u64 * 64 + ti);
                mix(r.last_checked_tick);
                mix(r.last_seen_tick);
                mix(u64::from(r.visible));
            }
        }
    }
    println!("budget digest {digest:#018x}");
    assert_eq!(digest, GOLDEN);
}

/// Recorded on main at f244ce31 (`ci-logs/p4m/beh23-budget-golden-main-f244ce3.log`).
const GOLDEN: u64 = 0xe1e8_92b4_f62f_5877;
