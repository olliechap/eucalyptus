//! The rewind buffer (PHYS-08): recorded hit-relevant poses, rewound views, removed cover, the
//! window, restores, budgets, memory, and that rewinding never touches the live world.

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::{measure, record, sample_count};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn tt(tick: u64, fraction: f32) -> TickTime {
    TickTime::new(tick, fraction)
}

fn world_with(rewind_ticks: u16) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn world() -> PhysicsWorld {
    world_with(32)
}

fn hitbox(
    world: &mut PhysicsWorld,
    kind: BodyKind,
    at: WorldPos,
    half: f32,
) -> (BodyHandle, ColliderHandle) {
    let body = world.create_body(&BodyDesc::new(kind, at)).unwrap();
    let collider = world
        .attach_collider(
            body,
            &ColliderDesc {
                hit_relevant: true,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(half, half, half)))
            },
        )
        .unwrap();
    (body, collider)
}

fn step(world: &mut PhysicsWorld, jobs: &JobSystem) {
    world.step(jobs, 1.0 / 60.0);
}

/// A downward ray at `x` (z = 0) from 10 m up.
fn down_at(x: f64) -> Ray {
    Ray::new(wp(x, 10.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 20.0)
}

/// A ray along +x from far left, at height 0.
fn from_left() -> Ray {
    Ray::new(wp(-50.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 200.0)
}

/// A kinematic box driven so that after step `t` its centre is at x = 0.5 t.
fn mover(jobs: &JobSystem, ticks: u64) -> (PhysicsWorld, BodyHandle, ColliderHandle) {
    let mut w = world();
    let (body, collider) = hitbox(&mut w, BodyKind::Kinematic, wp(0.0, 0.0, 0.0), 0.25);
    for t in 1..=ticks {
        w.set_kinematic_target(body, wp(0.5 * t as f64, 0.0, 0.0), Quat::IDENTITY)
            .unwrap();
        step(&mut w, jobs);
    }
    (w, body, collider)
}

#[test]
fn rewind_query_hits_past_position() {
    let jobs = JobSystem::new(0);
    let (w, _, collider) = mover(&jobs, 20);
    let live = w.query();
    // Ten ticks ago the box was at x = 5.
    assert!(live
        .raycast(&down_at(5.0), &QueryFilter::default())
        .is_none());
    let rewind = w.rewind().unwrap();
    let view = rewind.view_at(&live, tt(10, 0.0)).unwrap();
    let hit = view
        .raycast(&down_at(5.0), &QueryFilter::default())
        .unwrap();
    assert_eq!(hit.collider, collider);
    assert!((hit.position.0.y - 0.25).abs() < 1e-5);
    // And not where it is now.
    assert!(view
        .raycast(&down_at(10.0), &QueryFilter::default())
        .is_none());
    assert!(live
        .raycast(&down_at(10.0), &QueryFilter::default())
        .is_some());
    assert_eq!(view.view_time(), tt(10, 0.0));
    assert_eq!(view.tick(), 10);
}

#[test]
fn hits_agree_with_the_analytic_positions() {
    let jobs = JobSystem::new(0);
    let (w, body, collider) = mover(&jobs, 40);
    let live = w.query();
    let rewind = w.rewind().unwrap();
    for tick in rewind.oldest_tick()..rewind.newest_tick() {
        for fraction in [0.0f32, 0.125, 0.25, 0.5, 0.75, 0.999] {
            let x = 0.5 * (tick as f64 + f64::from(fraction));
            let view = rewind.view_at(&live, tt(tick, fraction)).unwrap();
            let hit = view.raycast(&from_left(), &QueryFilter::default()).unwrap();
            assert_eq!(hit.collider, collider);
            assert_eq!(hit.body, body);
            let error = (hit.position.0.x - (x - 0.25)).abs();
            let limit = if fraction == 0.0 { 1e-6 } else { 1e-3 };
            assert!(error <= limit, "tick {tick} + {fraction}: off by {error}");
            let (p, _) = rewind.pose_at(collider, tt(tick, fraction)).unwrap();
            assert!((p.0.x - x).abs() <= limit);
        }
    }
}

#[test]
fn rotations_interpolate_on_the_shortest_arc() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (body, collider) = hitbox(&mut w, BodyKind::Kinematic, wp(0.0, 0.0, 0.0), 0.25);
    // 0.1 rad a tick about y.
    for t in 1..=20u32 {
        let q = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.1 * t as f32);
        w.set_kinematic_target(body, wp(0.0, 0.0, 0.0), q).unwrap();
        step(&mut w, &jobs);
    }
    let rewind = w.rewind().unwrap();
    for (tick, fraction) in [(5u64, 0.0f32), (5, 0.5), (12, 0.25), (19, 0.9)] {
        let (_, q) = rewind.pose_at(collider, tt(tick, fraction)).unwrap();
        let want = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.1 * (tick as f32 + fraction));
        let dot = (q.x * want.x + q.y * want.y + q.z * want.z + q.w * want.w).abs();
        assert!(dot > 1.0 - 1e-6, "tick {tick} + {fraction}: dot {dot}");
    }
}

#[test]
fn view_times_outside_the_window_are_refused() {
    let jobs = JobSystem::new(0);
    let (w, _, collider) = mover(&jobs, 50);
    let live = w.query();
    let rewind = w.rewind().unwrap();
    assert_eq!(rewind.newest_tick(), 50);
    assert_eq!(rewind.oldest_tick(), 50 - 32);
    assert_eq!(rewind.stats().slots, 33);
    let out = |t: TickTime| {
        matches!(
            rewind.view_at(&live, t),
            Err(PhysicsError::RewindOutOfRange {
                oldest: 18,
                newest: 50,
                ..
            })
        )
    };
    assert!(out(tt(17, 0.0)));
    assert!(out(tt(17, 0.99)));
    assert!(out(tt(51, 0.0)));
    assert!(out(tt(50, 0.5)), "the newest tick only at fraction 0");
    assert!(out(tt(30, f32::NAN)));
    assert!(out(tt(30, 1.0)));
    assert!(out(tt(30, -0.1)));
    assert!(out(tt(30, f32::INFINITY)));
    assert!(rewind.view_at(&live, tt(18, 0.0)).is_ok());
    assert!(rewind.view_at(&live, tt(49, 0.999)).is_ok());
    assert!(rewind.view_at(&live, tt(50, 0.0)).is_ok());
    assert!(rewind.pose_at(collider, tt(17, 0.0)).is_none());
    assert!(rewind.pose_at(collider, tt(30, f32::NAN)).is_none());
    let mut out = vec![None; 1];
    assert!(rewind
        .rewound_batch_raycast(
            &jobs,
            &live,
            tt(10, 0.0),
            &[from_left()],
            &QueryFilter::default(),
            &mut out
        )
        .is_err());
}

#[test]
fn the_buffer_is_empty_before_the_first_step_and_off_at_zero_ticks() {
    let w = world();
    let rewind = w.rewind().unwrap();
    assert_eq!(rewind.oldest_tick(), rewind.newest_tick() + 1);
    assert_eq!(rewind.stats().slots, 0);
    assert!(rewind.view_at(&w.query(), tt(0, 0.0)).is_err());
    assert!(world_with(0).rewind().is_none());
}

#[test]
fn settings_drive_the_window_and_budget() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/simulation/physics.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    for key in ["physics.rewind_ticks", "physics.rewind_max_colliders"] {
        assert!(catalogue.setting(key).unwrap().live, "{key} is live");
    }
    let defaults = PhysicsWorldDesc::from_settings(&catalogue.resolve(&Values::new(), None));
    assert_eq!(
        (defaults.rewind_ticks, defaults.rewind_max_colliders),
        (48, 6000)
    );
    let mut saved = Values::new();
    saved.set("physics.rewind_ticks", SettingValue::Int(16));
    saved.set("physics.rewind_max_colliders", SettingValue::Int(300));
    let desc = PhysicsWorldDesc::from_settings(&catalogue.resolve(&saved, None));
    assert_eq!((desc.rewind_ticks, desc.rewind_max_colliders), (16, 300));
    assert_eq!(MAX_REWIND_TICKS, 64);
    assert!(SETTING_KEYS.contains(&"physics.rewind_ticks"));
    assert!(SETTING_KEYS.contains(&"physics.rewind_max_colliders"));
    let d = PhysicsWorldDesc::default();
    assert_eq!((d.rewind_ticks, d.rewind_max_colliders), (48, 6000));
    // Validation refuses only impossible values; tests may use a small budget.
    assert!(PhysicsWorld::new(PhysicsWorldDesc {
        rewind_ticks: 65,
        ..PhysicsWorldDesc::default()
    })
    .is_err());
    assert!(PhysicsWorld::new(PhysicsWorldDesc {
        rewind_max_colliders: 0,
        ..PhysicsWorldDesc::default()
    })
    .is_err());
    assert!(PhysicsWorld::new(PhysicsWorldDesc {
        rewind_ticks: 0,
        rewind_max_colliders: 0,
        ..PhysicsWorldDesc::default()
    })
    .is_ok());
    assert!(PhysicsWorld::new(PhysicsWorldDesc {
        rewind_max_colliders: 4,
        ..PhysicsWorldDesc::default()
    })
    .is_ok());
}

#[test]
fn only_hit_relevant_colliders_on_moving_bodies_are_recorded() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (_, hit) = hitbox(&mut w, BodyKind::Dynamic, wp(0.0, 0.0, 0.0), 0.25);
    // A prop that is not hit-relevant, and a hit-relevant static.
    let prop = w
        .create_body(&BodyDesc::dynamic(wp(3.0, 0.0, 0.0)))
        .unwrap();
    w.attach_collider(prop, &ColliderDesc::new(ShapeRef::sphere(0.25)))
        .unwrap();
    let (_, wall) = hitbox(&mut w, BodyKind::Static, wp(6.0, 0.0, 0.0), 0.25);
    step(&mut w, &jobs);
    step(&mut w, &jobs);
    let live = w.query();
    let rewind = w.rewind().unwrap();
    assert_eq!(rewind.stats().colliders, 1);
    let view = rewind.view_at(&live, tt(1, 0.5)).unwrap();
    let mut hits = Vec::new();
    view.raycast_all(&from_left(), &QueryFilter::default(), &mut hits);
    let colliders: Vec<ColliderHandle> = hits.iter().map(|h| h.collider).collect();
    assert_eq!(colliders, [hit, wall], "the prop is only in the live query");
    assert!(view.collider_info(hit).is_some());
    assert!(view.body_move(BodyHandle::from_bits(0)).is_none());
}

#[test]
fn filters_work_on_a_view() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (a_body, a) = hitbox(&mut w, BodyKind::Kinematic, wp(0.0, 0.0, 0.0), 0.25);
    let body = w
        .create_body(&BodyDesc::kinematic(wp(3.0, 0.0, 0.0)))
        .unwrap();
    let layer = CollisionLayer::new(5).unwrap();
    let b = w
        .attach_collider(
            body,
            &ColliderDesc {
                hit_relevant: true,
                layer,
                user_tag: 0b100,
                ..ColliderDesc::new(ShapeRef::sphere(0.25))
            },
        )
        .unwrap();
    step(&mut w, &jobs);
    step(&mut w, &jobs);
    let view = w.rewind().unwrap().view_at(&w.query(), tt(1, 0.5)).unwrap();
    let first = |f: QueryFilter| view.raycast(&from_left(), &f).map(|h| h.collider);
    assert_eq!(first(QueryFilter::default()), Some(a));
    assert_eq!(first(QueryFilter::default().exclude_body(a_body)), Some(b));
    assert_eq!(first(QueryFilter::default().layers(layer.mask())), Some(b));
    assert_eq!(first(QueryFilter::default().any_tags(0b100)), Some(b));
    let info = view.collider_info(b).unwrap();
    assert_eq!((info.layer, info.user_tag, info.body), (layer, 0b100, body));
}

#[test]
fn removed_cover_blocks_before_its_removal_tick_only() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (wall_body, wall) = hitbox(&mut w, BodyKind::Static, wp(0.0, 0.0, 0.0), 0.5);
    for _ in 0..10 {
        step(&mut w, &jobs);
    }
    // Removed at world tick 10: R = 11, the first tick whose state lacks it.
    w.destroy_body(wall_body).unwrap();
    for _ in 0..5 {
        step(&mut w, &jobs);
    }
    let live = w.query();
    assert!(live
        .raycast(&from_left(), &QueryFilter::default())
        .is_none());
    let rewind = w.rewind().unwrap();
    assert_eq!(rewind.stats().removed_cover, 1);
    let hit_at = |t: TickTime| {
        rewind
            .view_at(&live, t)
            .unwrap()
            .raycast(&from_left(), &QueryFilter::default())
            .map(|h| h.collider)
    };
    assert_eq!(hit_at(tt(5, 0.0)), Some(wall));
    assert_eq!(hit_at(tt(10, 0.5)), Some(wall), "V = R - 1 + 0.5 is in");
    assert_eq!(hit_at(tt(11, 0.0)), None, "V = R is out");
    assert_eq!(hit_at(tt(14, 0.3)), None);
    // It leaves with the window: dropped once R <= oldest.
    for _ in 0..40 {
        step(&mut w, &jobs);
    }
    assert_eq!(w.rewind().unwrap().stats().removed_cover, 0);
}

#[test]
fn a_detached_collider_is_cover_and_a_teleported_static_moves_its_cover() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (wall_body, wall) = hitbox(&mut w, BodyKind::Static, wp(0.0, 0.0, 0.0), 0.5);
    let (gate_body, gate) = hitbox(&mut w, BodyKind::Static, wp(0.0, 0.0, 4.0), 0.5);
    for _ in 0..4 {
        step(&mut w, &jobs);
    }
    w.detach_collider(wall).unwrap();
    // The gate moves from z = 4 to z = 8: removal at the old pose, addition at the new.
    w.teleport_body(gate_body, wp(0.0, 0.0, 8.0), Quat::IDENTITY)
        .unwrap();
    for _ in 0..4 {
        step(&mut w, &jobs);
    }
    let _ = wall_body;
    let live = w.query();
    let rewind = w.rewind().unwrap();
    let ray_at_z = |z: f64| Ray::new(wp(-50.0, 0.0, z), Vec3::new(1.0, 0.0, 0.0), 200.0);
    let before = rewind.view_at(&live, tt(4, 0.5)).unwrap();
    let after = rewind.view_at(&live, tt(5, 0.0)).unwrap();
    let f = QueryFilter::default();
    assert_eq!(
        before.raycast(&ray_at_z(0.0), &f).map(|h| h.collider),
        Some(wall)
    );
    assert_eq!(after.raycast(&ray_at_z(0.0), &f).map(|h| h.collider), None);
    assert_eq!(
        before.raycast(&ray_at_z(4.0), &f).map(|h| h.collider),
        Some(gate)
    );
    assert_eq!(after.raycast(&ray_at_z(4.0), &f).map(|h| h.collider), None);
    // The new pose is there only from the move on (PHYS-20): a view before it leaves it out.
    assert_eq!(before.raycast(&ray_at_z(8.0), &f).map(|h| h.collider), None);
    assert_eq!(
        after.raycast(&ray_at_z(8.0), &f).map(|h| h.collider),
        Some(gate)
    );
}

#[test]
fn cover_detached_into_a_dynamic_chunk_has_no_gap_and_no_duplicate() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (wall_body, wall) = hitbox(&mut w, BodyKind::Static, wp(0.0, 0.0, 0.0), 0.5);
    for _ in 0..6 {
        step(&mut w, &jobs);
    }
    // At world tick N = 6 the static goes and a dynamic chunk takes its place.
    w.destroy_body(wall_body).unwrap();
    let (_, chunk) = hitbox(&mut w, BodyKind::Dynamic, wp(0.0, 0.0, 0.0), 0.5);
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    let live = w.query();
    let rewind = w.rewind().unwrap();
    let all = |t: TickTime| {
        let mut hits = Vec::new();
        rewind.view_at(&live, t).unwrap().raycast_all(
            &from_left(),
            &QueryFilter::default(),
            &mut hits,
        );
        hits.iter().map(|h| h.collider).collect::<Vec<_>>()
    };
    assert_eq!(all(tt(6, 0.0)), [wall]);
    assert_eq!(all(tt(6, 0.99)), [wall]);
    assert_eq!(all(tt(7, 0.0)), [chunk]);
}

#[test]
fn spawns_despawns_and_reused_handles_follow_the_slot_rules() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (old_body, old) = hitbox(&mut w, BodyKind::Kinematic, wp(0.0, 0.0, 0.0), 0.25);
    for _ in 0..5 {
        step(&mut w, &jobs);
    }
    // After tick 5: the old box goes, a new one appears far away (it may reuse the index).
    w.destroy_body(old_body).unwrap();
    let (_, new) = hitbox(&mut w, BodyKind::Kinematic, wp(10.0, 0.0, 0.0), 0.25);
    // The index is reused with a new generation: a despawn plus a spawn, never one collider.
    assert_eq!(new.index(), old.index());
    assert_ne!(new.generation(), old.generation());
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    let live = w.query();
    let rewind = w.rewind().unwrap();
    let all = |t: TickTime| {
        let mut hits = Vec::new();
        rewind.view_at(&live, t).unwrap().raycast_all(
            &from_left(),
            &QueryFilter::default(),
            &mut hits,
        );
        hits.iter().map(|h| h.collider).collect::<Vec<_>>()
    };
    // In slot 5 but not 6: present at every fraction of tick 5, at its slot-5 pose.
    assert_eq!(all(tt(5, 0.0)), [old]);
    assert_eq!(all(tt(5, 0.9)), [old]);
    assert!((rewind.pose_at(old, tt(5, 0.9)).unwrap().0 .0.x).abs() < 1e-6);
    // Only in slot 6: absent before, present at tick 6.
    assert_eq!(all(tt(6, 0.0)), [new]);
    assert!(rewind.pose_at(new, tt(5, 0.5)).is_none());
}

#[test]
fn a_teleport_does_not_sweep_a_hitbox_between_two_places() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (body, collider) = hitbox(&mut w, BodyKind::Kinematic, wp(0.0, 0.0, 0.0), 0.25);
    for _ in 0..5 {
        step(&mut w, &jobs);
    }
    w.teleport_body(body, wp(20.0, 0.0, 0.0), Quat::IDENTITY)
        .unwrap();
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    let rewind = w.rewind().unwrap();
    for f in [0.0f32, 0.5, 0.99] {
        let (p, _) = rewind.pose_at(collider, tt(5, f)).unwrap();
        assert!(p.0.x.abs() < 1e-6, "kept at the earlier pose at {f}");
    }
    let (p, _) = rewind.pose_at(collider, tt(6, 0.0)).unwrap();
    assert!((p.0.x - 20.0).abs() < 1e-5);
    let put = [5, 6, 7, 99].map(|tick| rewind.put_at(collider, tick));
    assert_eq!(put, [Some(false), Some(true), Some(false), None]);
    let view = rewind.view_at(&w.query(), tt(5, 0.5)).unwrap();
    assert!(view
        .raycast(&down_at(10.0), &QueryFilter::default())
        .is_none());
}

#[test]
fn a_slot_over_budget_keeps_the_lowest_handles_and_counts_the_rest() {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_max_colliders: 4,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let mut colliders: Vec<ColliderHandle> = (0..6)
        .map(|i| {
            hitbox(
                &mut w,
                BodyKind::Kinematic,
                wp(f64::from(i) * 2.0, 0.0, 0.0),
                0.25,
            )
            .1
        })
        .collect();
    colliders.sort();
    step(&mut w, &jobs);
    step(&mut w, &jobs);
    let rewind = w.rewind().unwrap();
    let stats = rewind.stats();
    assert_eq!(stats.colliders, 4);
    assert_eq!(stats.dropped, 4, "two a tick");
    for (i, c) in colliders.iter().enumerate() {
        assert_eq!(rewind.pose_at(*c, tt(2, 0.0)).is_some(), i < 4);
    }
}

#[test]
fn restore_drops_newer_slots_and_records_its_tick_again() {
    let jobs = JobSystem::new(0);
    let (mut w, body, collider) = mover(&jobs, 10);
    let full = w.snapshot();
    let bodies = w.snapshot_filtered(&PhysicsSnapshotFilter::all()).unwrap();
    for t in 11..=20 {
        w.set_kinematic_target(body, wp(0.5 * t as f64, 0.0, 0.0), Quat::IDENTITY)
            .unwrap();
        step(&mut w, &jobs);
    }
    for snapshot in [&full, &bodies] {
        w.restore(snapshot).unwrap();
        let rewind = w.rewind().unwrap();
        assert_eq!(rewind.newest_tick(), 10);
        assert_eq!(
            rewind.oldest_tick(),
            1,
            "slot 9 is still there, so the window stays"
        );
        let (p, _) = rewind.pose_at(collider, tt(10, 0.0)).unwrap();
        assert!((p.0.x - 5.0).abs() < 1e-6);
        // The restored slot is discontinuous: tick 9 does not interpolate into it.
        let (p, _) = rewind.pose_at(collider, tt(9, 0.5)).unwrap();
        assert!((p.0.x - 4.5).abs() < 1e-6);
        // Stepping records the ticks again.
        w.set_kinematic_target(body, wp(5.5, 0.0, 0.0), Quat::IDENTITY)
            .unwrap();
        step(&mut w, &jobs);
        let rewind = w.rewind().unwrap();
        assert_eq!(rewind.newest_tick(), 11);
        let (p, _) = rewind.pose_at(collider, tt(10, 0.5)).unwrap();
        assert!((p.0.x - 5.25).abs() < 1e-5);
    }
}

#[test]
fn a_restore_outside_the_window_starts_it_again() {
    let jobs = JobSystem::new(0);
    let (mut w, _, collider) = mover(&jobs, 2);
    let early = w.snapshot();
    for _ in 0..60 {
        step(&mut w, &jobs);
    }
    w.restore(&early).unwrap();
    let rewind = w.rewind().unwrap();
    assert_eq!((rewind.oldest_tick(), rewind.newest_tick()), (2, 2));
    assert!(rewind.pose_at(collider, tt(2, 0.0)).is_some());
}

#[test]
fn a_restore_before_a_removal_drops_its_cover() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (wall_body, _) = hitbox(&mut w, BodyKind::Static, wp(0.0, 0.0, 0.0), 0.5);
    for _ in 0..5 {
        step(&mut w, &jobs);
    }
    let before = w.snapshot();
    w.destroy_body(wall_body).unwrap();
    step(&mut w, &jobs);
    assert_eq!(w.rewind().unwrap().stats().removed_cover, 1);
    w.restore(&before).unwrap();
    assert_eq!(w.rewind().unwrap().stats().removed_cover, 0);
    // The wall is a live static again, so views still see it.
    let view = w.rewind().unwrap().view_at(&w.query(), tt(5, 0.0)).unwrap();
    assert!(view
        .raycast(&from_left(), &QueryFilter::default())
        .is_some());
}

#[test]
fn a_static_teleported_twice_has_one_pose_per_view_time() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (gate_body, gate) = hitbox(&mut w, BodyKind::Static, wp(0.0, 0.0, 0.0), 0.5);
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    // z = 0 until tick 3, z = 4 at tick 4, z = 8 from tick 5.
    w.teleport_body(gate_body, wp(0.0, 0.0, 4.0), Quat::IDENTITY)
        .unwrap();
    step(&mut w, &jobs);
    w.teleport_body(gate_body, wp(0.0, 0.0, 8.0), Quat::IDENTITY)
        .unwrap();
    // A second move in the same tick adds no record: the pose before the tick is kept.
    w.teleport_body(gate_body, wp(0.0, 0.0, 8.0), Quat::IDENTITY)
        .unwrap();
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    assert_eq!(w.rewind().unwrap().stats().removed_cover, 2);
    let live = w.query();
    let rewind = w.rewind().unwrap();
    let at = |t: TickTime| {
        let view = rewind.view_at(&live, t).unwrap();
        [0.0, 4.0]
            .map(|z| {
                let ray = Ray::new(wp(-50.0, 0.0, z), Vec3::new(1.0, 0.0, 0.0), 200.0);
                view.raycast(&ray, &QueryFilter::default())
                    .map(|h| h.collider)
            })
            .to_vec()
    };
    assert_eq!(at(tt(2, 0.5)), [Some(gate), None]);
    assert_eq!(at(tt(3, 0.5)), [Some(gate), None]);
    assert_eq!(at(tt(4, 0.5)), [None, Some(gate)]);
    assert_eq!(at(tt(5, 0.0)), [None, None]);
}

#[test]
fn a_restore_after_a_teleport_keeps_the_old_pose() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (gate_body, gate) = hitbox(&mut w, BodyKind::Static, wp(0.0, 0.0, 0.0), 0.5);
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    w.teleport_body(gate_body, wp(0.0, 0.0, 8.0), Quat::IDENTITY)
        .unwrap();
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    let at_six = w.snapshot();
    let body_states = w
        .snapshot_filtered(&PhysicsSnapshotFilter {
            bodies: BodySelection::Only(vec![gate_body]),
        })
        .unwrap();
    step(&mut w, &jobs);
    let old_pose = |w: &PhysicsWorld| {
        w.rewind()
            .unwrap()
            .view_at(&w.query(), tt(2, 0.5))
            .unwrap()
            .raycast(&from_left(), &QueryFilter::default())
            .map(|h| h.collider)
    };
    assert_eq!(old_pose(&w), Some(gate));
    // The teleport at tick 3 was not undone by a restore to 6, full or of the gate's body.
    w.restore(&at_six).unwrap();
    assert_eq!(old_pose(&w), Some(gate));
    step(&mut w, &jobs);
    w.restore(&body_states).unwrap();
    assert_eq!(old_pose(&w), Some(gate));
}

#[test]
fn a_handle_reused_after_a_restore_gets_its_own_record() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let anchor = w
        .create_body(&BodyDesc::kinematic(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let tagged = |shape: ShapeRef, tag: u32| ColliderDesc {
        hit_relevant: true,
        user_tag: tag,
        ..ColliderDesc::new(shape)
    };
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    let before = w.snapshot();
    let sphere = w
        .attach_collider(anchor, &tagged(ShapeRef::sphere(0.2), 1))
        .unwrap();
    step(&mut w, &jobs);
    step(&mut w, &jobs);
    w.restore(&before).unwrap();
    let cuboid = w
        .attach_collider(
            anchor,
            &tagged(ShapeRef::cuboid(Vec3::new(1.0, 1.0, 1.0)), 2),
        )
        .unwrap();
    // The restore gave the old handle back.
    assert_eq!(cuboid, sphere);
    step(&mut w, &jobs);
    let live = w.query();
    let rewind = w.rewind().unwrap();
    let view = rewind
        .view_at(&live, tt(rewind.newest_tick(), 0.0))
        .unwrap();
    assert_eq!(view.collider_info(cuboid).map(|i| i.user_tag), Some(2));
    let hit = view.raycast(&from_left(), &QueryFilter::default()).unwrap();
    assert_eq!(hit.collider, cuboid);
    // The cuboid's face at x = -1, 49 m from the ray's start, not the sphere's at 49.8 m.
    assert!((hit.distance - 49.0).abs() < 1e-4, "{}", hit.distance);
}

#[test]
fn views_at_slot_times_match_the_query_published_then() {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 20);
    let mut published = Vec::new();
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
        published.push((w.tick(), w.query()));
    }
    let rewind = w.rewind().unwrap();
    let live = w.query();
    let f = QueryFilter::default();
    let mut hits = 0;
    for (tick, then) in published.iter().filter(|(t, _)| *t >= rewind.oldest_tick()) {
        let view = rewind.view_at(&live, tt(*tick, 0.0)).unwrap();
        for i in 0..200 {
            let a = i as f32 * 0.0314;
            let ray = Ray::new(
                wp(0.0, 0.05 * (i % 40) as f64, 0.0),
                Vec3::new(a.cos(), 0.0, a.sin()),
                50.0,
            );
            let (got, want) = (view.raycast(&ray, &f), then.raycast(&ray, &f));
            assert_eq!(got.map(|h| h.collider), want.map(|h| h.collider));
            if let (Some(g), Some(w)) = (got, want) {
                assert!((g.distance - w.distance).abs() < 1e-3);
                hits += 1;
            }
        }
    }
    assert!(hits > 50, "{hits} hits");
}

/// Hitboxes for `players` kinematic bodies, `boxes` colliders each, on a ring.
fn crowd(players: u32, boxes: u32) -> (PhysicsWorld, Vec<BodyHandle>) {
    crowd_with(players, boxes, 32)
}

fn crowd_with(players: u32, boxes: u32, rewind_ticks: u16) -> (PhysicsWorld, Vec<BodyHandle>) {
    let mut w = world_with(rewind_ticks);
    let mut bodies = Vec::new();
    for p in 0..players {
        let a = f64::from(p) * std::f64::consts::TAU / f64::from(players);
        let body = w
            .create_body(&BodyDesc::kinematic(wp(
                20.0 * a.cos(),
                0.0,
                20.0 * a.sin(),
            )))
            .unwrap();
        for b in 0..boxes {
            w.attach_collider(
                body,
                &ColliderDesc {
                    hit_relevant: true,
                    local: euc_math::Transform {
                        translation: Vec3::new(0.0, 0.1 * b as f32, 0.0),
                        ..euc_math::Transform::IDENTITY
                    },
                    ..ColliderDesc::new(ShapeRef::sphere(0.12))
                },
            )
            .unwrap();
        }
        bodies.push(body);
    }
    (w, bodies)
}

fn drive(w: &mut PhysicsWorld, bodies: &[BodyHandle], jobs: &JobSystem) {
    let t = w.tick() as f64 + 1.0;
    for (i, body) in bodies.iter().enumerate() {
        let a = i as f64 * std::f64::consts::TAU / bodies.len() as f64 + 0.01 * t;
        // Turning players: 0.1 rad a tick, so views take the slerp path.
        w.set_kinematic_target(
            *body,
            wp(20.0 * a.cos(), 0.0, 20.0 * a.sin()),
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), (0.1 * t) as f32),
        )
        .unwrap();
    }
    step(w, jobs);
}

#[test]
fn rewinding_never_mutates_the_live_world() {
    let jobs = JobSystem::new(2);
    let (mut w, bodies) = crowd_with(8, 4, 32);
    let (mut off, off_bodies) = crowd_with(8, 4, 0);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
        drive(&mut off, &off_bodies, &jobs);
    }
    // Rewind on or off, the same steps give the same state.
    assert!(off.rewind().is_none());
    assert_eq!(w.state_hash(), off.state_hash());
    let hash = w.state_hash();
    let bytes = w
        .snapshot_filtered(&PhysicsSnapshotFilter::all())
        .unwrap()
        .to_bytes();
    let rays: Vec<Ray> = (0..32)
        .map(|i| {
            let a = i as f32 * 0.2;
            Ray::new(wp(0.0, 0.2, 0.0), Vec3::new(a.cos(), 0.0, a.sin()), 50.0)
        })
        .collect();
    let mut live_before = vec![None; rays.len()];
    w.query()
        .batch_raycast(&jobs, &rays, &QueryFilter::default(), &mut live_before);
    let rewind = w.rewind().unwrap();
    let live = w.query();
    let mut out = vec![None; rays.len()];
    for tick in rewind.oldest_tick()..rewind.newest_tick() {
        for f in [0.0, 0.3, 0.7] {
            rewind
                .rewound_batch_raycast(
                    &jobs,
                    &live,
                    tt(tick, f),
                    &rays,
                    &QueryFilter::default(),
                    &mut out,
                )
                .unwrap();
            let _ = rewind.pose_at(ColliderHandle::from_bits(0), tt(tick, f));
        }
    }
    assert_eq!(w.state_hash(), hash);
    assert_eq!(
        w.snapshot_filtered(&PhysicsSnapshotFilter::all())
            .unwrap()
            .to_bytes(),
        bytes
    );
    let mut live_after = vec![None; rays.len()];
    w.query()
        .batch_raycast(&jobs, &rays, &QueryFilter::default(), &mut live_after);
    assert_eq!(live_before, live_after);
    // And the next steps match the world that never rewound.
    for _ in 0..10 {
        drive(&mut w, &bodies, &jobs);
        drive(&mut off, &off_bodies, &jobs);
    }
    assert_eq!(w.state_hash(), off.state_hash());
}

#[test]
fn views_are_owned_and_agree_across_threads_and_workers() {
    fn assert_send_sync<T: Send + Sync + Clone + 'static>() {}
    assert_send_sync::<RewoundView>();

    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 5);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    let rewind = w.rewind().unwrap();
    let live = w.query();
    let rays: Vec<Ray> = (0..64)
        .map(|i| {
            let a = i as f32 * 0.1;
            Ray::new(wp(0.0, 0.2, 0.0), Vec3::new(a.cos(), 0.0, a.sin()), 50.0)
        })
        .collect();
    let times: Vec<TickTime> = (rewind.oldest_tick()..rewind.newest_tick())
        .flat_map(|t| [tt(t, 0.0), tt(t, 0.4), tt(t, 0.8)])
        .collect();
    let cast = |view: &RewoundView| -> Vec<Option<ColliderHandle>> {
        rays.iter()
            .map(|r| view.raycast(r, &QueryFilter::default()).map(|h| h.collider))
            .collect()
    };
    // Serially, in order.
    let serial: Vec<_> = times
        .iter()
        .map(|t| cast(&rewind.view_at(&live, *t).unwrap()))
        .collect();
    assert!(serial.iter().flatten().any(Option::is_some));
    // A fresh buffer's trees built concurrently, in reverse order, on threads.
    let (mut w2, bodies2) = crowd(16, 5);
    for _ in 0..40 {
        drive(&mut w2, &bodies2, &jobs);
    }
    let rewind2 = w2.rewind().unwrap();
    let live2 = w2.query();
    let concurrent: Vec<Vec<Option<ColliderHandle>>> = std::thread::scope(|s| {
        let handles: Vec<_> = times
            .iter()
            .rev()
            .map(|t| {
                let (rewind2, live2, cast) = (&rewind2, &live2, &cast);
                s.spawn(move || cast(&rewind2.view_at(live2, *t).unwrap()))
            })
            .collect();
        let mut out: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        out.reverse();
        out
    });
    assert_eq!(serial, concurrent);
    // A view sent to another thread and kept past further steps answers the same.
    let view = rewind.view_at(&live, times[3]).unwrap();
    let kept = std::thread::spawn(move || view).join().unwrap();
    assert_eq!(cast(&kept), serial[3]);
    // Batch rays agree across worker counts.
    let mut first: Option<Vec<Option<RayHit>>> = None;
    for workers in [0, 1, 2, 4] {
        let jobs = JobSystem::new(workers);
        let mut out = vec![None; rays.len()];
        rewind
            .rewound_batch_raycast(
                &jobs,
                &live,
                times[7],
                &rays,
                &QueryFilter::default(),
                &mut out,
            )
            .unwrap();
        match &first {
            None => first = Some(out),
            Some(f) => assert_eq!(f, &out, "{workers} workers"),
        }
    }
}

#[test]
fn memory_at_sixteen_clients_stays_under_one_mebibyte_and_does_not_grow() {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 20);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    let steady = w.rewind().unwrap().stats().memory_bytes;
    for _ in 0..100 {
        drive(&mut w, &bodies, &jobs);
        assert_eq!(w.rewind().unwrap().stats().memory_bytes, steady);
    }
    let rewind = w.rewind().unwrap();
    let live = w.query();
    // Every interval tree built.
    for tick in rewind.oldest_tick()..=rewind.newest_tick() {
        rewind.view_at(&live, tt(tick, 0.0)).unwrap();
    }
    let stats = rewind.stats();
    assert_eq!(stats.slots, 33);
    assert_eq!(stats.colliders, 320);
    assert_eq!(stats.dropped, 0);
    assert!(
        stats.memory_bytes < 1 << 20,
        "{} bytes at 16 x 20 x 33",
        stats.memory_bytes
    );
    eprintln!(
        "rewind memory at 16 x 20 x 33, trees built: {} bytes",
        stats.memory_bytes
    );
}

#[test]
fn removed_cover_counts_in_memory() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let walls: Vec<BodyHandle> = (0..256)
        .map(|i| {
            hitbox(
                &mut w,
                BodyKind::Static,
                wp(f64::from(i) * 2.0, 0.0, 0.0),
                0.5,
            )
            .0
        })
        .collect();
    step(&mut w, &jobs);
    let before = w.rewind().unwrap().stats().memory_bytes;
    for wall in walls {
        w.destroy_body(wall).unwrap();
    }
    step(&mut w, &jobs);
    let stats = w.rewind().unwrap().stats();
    assert_eq!(stats.removed_cover, 256);
    // Each record keeps a whole query entry (well over 100 bytes) behind its `Arc`.
    let grown = stats.memory_bytes - before;
    eprintln!("256 removed cover: {grown} bytes");
    assert!(grown >= 256 * 128, "{grown} bytes");
}

// ------------------------------------------------------------------ benches

/// The step with recording at 16 clients; `bench_rewind_record_16_off` is the same step with
/// rewind off, so the difference is recording.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_record_16() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    record_bench("euc_physics::bench_rewind_record_16", 32);
}

#[test]
#[ignore = "a benchmark"]
fn bench_rewind_record_16_off() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    record_bench("euc_physics::bench_rewind_record_16_off", 0);
}

fn record_bench(name: &str, rewind_ticks: u16) {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd_with(16, 20, rewind_ticks);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    measure(name, || {
        drive(&mut w, &bodies, &jobs);
        w.tick()
    });
}

/// Lag compensation alone for one server tick at 16 turning clients: the interval tree that is
/// new this tick, 16 views at view times spanning the window, and 40 rays. The step and the
/// live query's publish, which the server does anyway, are outside the timing.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_rays_16() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    rays_16_bench("euc_physics::bench_rewind_rays_16", 0);
}

/// [`bench_rewind_rays_16`] with eight static walls teleported inside the window (PHYS-20): one
/// every four ticks, across the rays' plane, so views mask the live statics.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_rays_16_changed_statics() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    rays_16_bench("euc_physics::bench_rewind_rays_16_changed_statics", 8);
}

fn rays_16_bench(name: &str, walls: usize) {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 20);
    let walls: Vec<BodyHandle> = (0..walls)
        .map(|k| static_wall(&mut w, wp(20.0 + k as f64, 0.5, 0.0), false).0)
        .collect();
    let mut moves = 0usize;
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    let rays: Vec<Ray> = (0..40)
        .map(|i| {
            let a = i as f32 * 0.157;
            Ray::new(wp(0.0, 0.5, 0.0), Vec3::new(a.cos(), 0.0, a.sin()), 50.0)
        })
        .collect();
    let mut views: Vec<RewoundView> = Vec::with_capacity(16);
    let mut samples = Vec::new();
    for sample in 0..=sample_count() {
        if !walls.is_empty() && sample % 4 == 0 {
            let k = moves % walls.len();
            let a = moves as f64 * 0.7;
            w.teleport_body(
                walls[k],
                wp(20.0 * a.cos(), 0.5, 20.0 * a.sin()),
                Quat::IDENTITY,
            )
            .unwrap();
            moves += 1;
        }
        drive(&mut w, &bodies, &jobs);
        let live = w.query();
        let rewind = w.rewind().unwrap();
        let newest = rewind.newest_tick();
        views.clear();
        // Wall time measures the rewind work; it never steers the simulation.
        #[allow(clippy::disallowed_methods)]
        let started = std::time::Instant::now();
        let mut hits = 0u32;
        for client in 0..16u64 {
            let lag = 1 + client; // 1 to 16 ticks back
            let view = rewind
                .view_at(&live, tt(newest - lag, (client as f32 * 0.37) % 1.0))
                .unwrap();
            for r in rays.iter().skip(client as usize % 3).step_by(16) {
                hits += u32::from(view.raycast(r, &QueryFilter::default()).is_some());
            }
            views.push(view);
        }
        std::hint::black_box(hits);
        // The first run warms up.
        if sample > 0 {
            // A wall-time measurement of the rewind work, outside the simulation.
            #[allow(clippy::disallowed_methods)]
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    record(name, "ms", &samples);
}

/// One view at 16 clients (320 hitboxes) whose interval tree is built: what a view costs
/// beyond its queries (PHYS-19).
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_view_320() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 20);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    let rewind = w.rewind().unwrap();
    let live = w.query();
    let t = tt(rewind.newest_tick() - 8, 0.5);
    rewind.view_at(&live, t).unwrap();
    measure("euc_physics::bench_rewind_view_320", || {
        rewind.view_at(&live, t).unwrap().collider_count()
    });
}

/// Building one interval tree at 16 clients: the first view in the interval the last step
/// opened.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_interval_320() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 20);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    let mut samples = Vec::new();
    for sample in 0..=sample_count() {
        drive(&mut w, &bodies, &jobs);
        let live = w.query();
        let rewind = w.rewind().unwrap();
        let t = tt(rewind.newest_tick() - 1, 0.5);
        // Wall time measures the rewind work; it never steers the simulation.
        #[allow(clippy::disallowed_methods)]
        let started = std::time::Instant::now();
        let view = rewind.view_at(&live, t).unwrap();
        // The same measurement.
        #[allow(clippy::disallowed_methods)]
        let elapsed = started.elapsed().as_secs_f64() * 1e6;
        std::hint::black_box(view.collider_count());
        if sample > 0 {
            samples.push(elapsed);
        }
    }
    record("euc_physics::bench_rewind_interval_320", "us", &samples);
}

/// The spec row: `rewound_batch_raycast`, 500 rays against 150 turning players of 20 hitboxes
/// at one view time, on 4 workers. The view is built in each sample; its tree is warm.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_rays() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    rays_bench("euc_physics::bench_rewind_rays", 4);
}

/// `bench_rewind_rays` on the calling thread alone.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_rays_serial() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    rays_bench("euc_physics::bench_rewind_rays_serial", 0);
}

fn rays_bench(name: &str, workers: usize) {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(150, 20);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    let workers = JobSystem::new(workers);
    let rewind = w.rewind().unwrap();
    let live = w.query();
    let rays: Vec<Ray> = (0..500)
        .map(|i| {
            let a = i as f32 * 0.0126;
            Ray::new(wp(0.0, 0.5, 0.0), Vec3::new(a.cos(), 0.0, a.sin()), 50.0)
        })
        .collect();
    let t = tt(rewind.newest_tick() - 8, 0.5);
    let f = QueryFilter::default();
    let mut out = vec![None; rays.len()];
    measure(name, || {
        rewind
            .rewound_batch_raycast(&workers, &live, t, &rays, &f, &mut out)
            .unwrap();
        out.iter().filter(|h| h.is_some()).count()
    });
}

#[test]
fn query_filters_leave_out_rewound_movers_or_keep_one_body() {
    // NETC-07: a projectile swept in a shooter's past sweeps the live world without the movers a
    // rewound view replaces; a drawn body is cast alone.
    let jobs = JobSystem::new(0);
    let (mut w, body, _) = mover(&jobs, 20);
    let (wall, _) = hitbox(&mut w, BodyKind::Static, wp(-5.0, 0.0, 0.0), 0.5);
    let prop = w
        .create_body(&BodyDesc::new(BodyKind::Kinematic, wp(-10.0, 0.0, 0.0)))
        .unwrap();
    w.attach_collider(
        prop,
        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5))),
    )
    .unwrap();
    step(&mut w, &jobs);
    let live = w.query();
    let all = QueryFilter::default();
    assert_eq!(live.raycast(&from_left(), &all).map(|h| h.body), Some(prop));
    // Hit-relevant statics (cover) and props that are not hit-relevant stay.
    let skip = QueryFilter::default().skip_rewound();
    assert_eq!(
        live.raycast(&from_left(), &skip).map(|h| h.body),
        Some(prop)
    );
    let past_prop = QueryFilter::default().skip_rewound().exclude_body(prop);
    assert_eq!(
        live.raycast(&from_left(), &past_prop).map(|h| h.body),
        Some(wall)
    );
    let past_wall = past_prop.exclude_body(wall);
    assert_eq!(
        live.raycast(&from_left(), &past_wall),
        None,
        "the mover is left out"
    );
    // Only what never moves, whether it is hit-relevant or not (GAME-77).
    let still = QueryFilter::default().static_only();
    assert_eq!(
        live.raycast(&from_left(), &still).map(|h| h.body),
        Some(wall)
    );
    let past_still = still.exclude_body(wall);
    assert_eq!(live.raycast(&from_left(), &past_still), None);
    // One body alone, past everything in front of it.
    let alone = QueryFilter::default().only_body(body);
    let hit = live.raycast(&from_left(), &alone).unwrap();
    assert_eq!(hit.body, body);
    assert!((hit.position.0.x - 9.75).abs() < 0.01, "{:?}", hit.position);
}

// ------------------------------------------------------------------------------- PHYS-20

/// A static wall across the `from_left` ray at `at`, hit-relevant or not.
fn static_wall(
    w: &mut PhysicsWorld,
    at: WorldPos,
    hit_relevant: bool,
) -> (BodyHandle, ColliderHandle) {
    let body = w.create_body(&BodyDesc::new(BodyKind::Static, at)).unwrap();
    let collider = w
        .attach_collider(
            body,
            &ColliderDesc {
                hit_relevant,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.2, 1.0, 1.0)))
            },
        )
        .unwrap();
    (body, collider)
}

fn hit_at(w: &PhysicsWorld, t: TickTime, ray: &Ray) -> Option<ColliderHandle> {
    w.rewind()
        .unwrap()
        .view_at(&w.query(), t)
        .unwrap()
        .raycast(ray, &QueryFilter::default())
        .map(|h| h.collider)
}

#[test]
fn a_wall_built_inside_the_window_is_cover_only_from_then() {
    let jobs = JobSystem::new(0);
    for hit_relevant in [false, true] {
        let mut w = world();
        for _ in 0..20 {
            step(&mut w, &jobs);
        }
        // Built at tick 20: its first state is 21. Three ticks later the newest is 23.
        let (_, wall) = static_wall(&mut w, wp(0.0, 0.0, 0.0), hit_relevant);
        for _ in 0..3 {
            step(&mut w, &jobs);
        }
        assert_eq!(w.rewind().unwrap().stats().changed_statics, 1);
        assert_eq!(hit_at(&w, tt(13, 0.5), &from_left()), None, "10 ticks back");
        assert_eq!(
            hit_at(&w, tt(20, 0.9), &from_left()),
            None,
            "the tick it was built"
        );
        assert_eq!(hit_at(&w, tt(21, 0.0), &from_left()), Some(wall));
        assert_eq!(
            hit_at(&w, tt(22, 0.0), &from_left()),
            Some(wall),
            "1 tick back"
        );
        // The live world always has it, and the change leaves with the window.
        assert!(w
            .query()
            .raycast(&from_left(), &QueryFilter::default())
            .is_some());
        for _ in 0..40 {
            step(&mut w, &jobs);
        }
        assert_eq!(w.rewind().unwrap().stats().changed_statics, 0);
        let newest = w.rewind().unwrap().newest_tick();
        assert_eq!(hit_at(&w, tt(newest - 30, 0.0), &from_left()), Some(wall));
    }
}

#[test]
fn a_wall_destroyed_inside_the_window_is_cover_before_then_hit_relevant_or_not() {
    let jobs = JobSystem::new(0);
    for hit_relevant in [false, true] {
        let mut w = world();
        let (body, wall) = static_wall(&mut w, wp(0.0, 0.0, 0.0), hit_relevant);
        for _ in 0..20 {
            step(&mut w, &jobs);
        }
        w.destroy_body(body).unwrap();
        for _ in 0..3 {
            step(&mut w, &jobs);
        }
        assert_eq!(w.rewind().unwrap().stats().removed_cover, 1);
        assert_eq!(
            hit_at(&w, tt(13, 0.0), &from_left()),
            Some(wall),
            "10 ticks back"
        );
        assert_eq!(hit_at(&w, tt(20, 0.5), &from_left()), Some(wall));
        assert_eq!(
            hit_at(&w, tt(21, 0.0), &from_left()),
            None,
            "gone from its removal tick"
        );
        assert_eq!(hit_at(&w, tt(22, 0.0), &from_left()), None);
    }
}

#[test]
fn a_wall_teleported_inside_the_window_blocks_at_its_old_place_then_its_new_one() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    let (body, wall) = static_wall(&mut w, wp(0.0, 0.0, 0.0), false);
    for _ in 0..20 {
        step(&mut w, &jobs);
    }
    // Moved from z = 0 to z = 6 at tick 20; the newest is 25, five ticks on.
    w.teleport_body(body, wp(0.0, 0.0, 6.0), Quat::IDENTITY)
        .unwrap();
    for _ in 0..5 {
        step(&mut w, &jobs);
    }
    let at = |t: TickTime| {
        [0.0, 6.0].map(|z| {
            hit_at(
                &w,
                t,
                &Ray::new(wp(-50.0, 0.0, z), Vec3::new(1.0, 0.0, 0.0), 200.0),
            )
        })
    };
    assert_eq!(at(tt(15, 0.0)), [Some(wall), None]);
    assert_eq!(at(tt(20, 0.5)), [Some(wall), None]);
    assert_eq!(at(tt(21, 0.0)), [None, Some(wall)]);
    assert_eq!(at(tt(24, 0.5)), [None, Some(wall)]);
    // A wall built in the window and then destroyed is cover only between the two.
    let (body2, wall2) = static_wall(&mut w, wp(0.0, 0.0, -6.0), false);
    for _ in 0..2 {
        step(&mut w, &jobs);
    }
    w.destroy_body(body2).unwrap();
    for _ in 0..2 {
        step(&mut w, &jobs);
    }
    let ray = Ray::new(wp(-50.0, 0.0, -6.0), Vec3::new(1.0, 0.0, 0.0), 200.0);
    assert_eq!(hit_at(&w, tt(25, 0.5), &ray), None, "before it was built");
    assert_eq!(hit_at(&w, tt(26, 0.0), &ray), Some(wall2));
    assert_eq!(hit_at(&w, tt(27, 0.5), &ray), Some(wall2));
    assert_eq!(
        hit_at(&w, tt(28, 0.0), &ray),
        None,
        "after it was destroyed"
    );
    assert_eq!(
        w.rewind().unwrap().stats().changed_statics,
        1,
        "only the moved wall"
    );
}

/// A wall built at tick 21 (after 20 steps), a snapshot at 23, then `change` (a move or a
/// destroy), two steps, and a restore to 23: the wall is still left out of views before it was
/// built, and is at its first place after (the PHYS-20 review's required change 1).
fn built_changed_then_restored(full: bool, change: impl Fn(&mut PhysicsWorld, BodyHandle)) {
    let jobs = JobSystem::new(0);
    let mut w = world();
    for _ in 0..20 {
        step(&mut w, &jobs);
    }
    let (body, wall) = static_wall(&mut w, wp(0.0, 0.0, 0.0), false);
    for _ in 0..3 {
        step(&mut w, &jobs);
    }
    let snapshot = if full {
        w.snapshot()
    } else {
        w.snapshot_filtered(&PhysicsSnapshotFilter::all()).unwrap()
    };
    change(&mut w, body);
    for _ in 0..2 {
        step(&mut w, &jobs);
    }
    w.restore(&snapshot).unwrap();
    for _ in 0..2 {
        step(&mut w, &jobs);
    }
    let ray = |z: f64| Ray::new(wp(-50.0, 0.0, z), Vec3::new(1.0, 0.0, 0.0), 200.0);
    assert_eq!(
        hit_at(&w, tt(19, 0.5), &ray(0.0)),
        None,
        "before it was built"
    );
    assert_eq!(
        hit_at(&w, tt(20, 0.5), &ray(0.0)),
        None,
        "before it was built"
    );
    assert_eq!(hit_at(&w, tt(21, 0.0), &ray(0.0)), Some(wall));
    assert_eq!(hit_at(&w, tt(24, 0.5), &ray(0.0)), Some(wall));
    assert_eq!(
        hit_at(&w, tt(24, 0.5), &ray(6.0)),
        None,
        "the move was undone"
    );
    assert_eq!(w.rewind().unwrap().stats().changed_statics, 1);
}

#[test]
fn a_wall_built_then_moved_keeps_its_build_tick_through_a_restore_to_between() {
    for full in [true, false] {
        built_changed_then_restored(full, |w, body| {
            w.teleport_body(body, wp(0.0, 0.0, 6.0), Quat::IDENTITY)
                .unwrap();
        });
    }
}

#[test]
fn a_wall_built_then_destroyed_keeps_its_build_tick_through_a_restore_to_between() {
    built_changed_then_restored(true, |w, body| {
        w.destroy_body(body).unwrap();
    });
}

#[test]
fn statics_that_never_change_give_the_same_hits_and_a_full_restore_undoes_a_change() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    // Statics made before the first step are never changes: no view can come before them.
    let walls: Vec<_> = (0..6)
        .map(|k| static_wall(&mut w, wp(f64::from(k) * 3.0, 0.0, 0.0), k % 2 == 0).1)
        .collect();
    for _ in 0..10 {
        step(&mut w, &jobs);
    }
    assert_eq!(w.rewind().unwrap().stats().changed_statics, 0);
    for t in 1..10 {
        assert_eq!(hit_at(&w, tt(t, 0.0), &from_left()), Some(walls[0]));
        let live = w.query().raycast(&from_left(), &QueryFilter::default());
        let view = w
            .rewind()
            .unwrap()
            .view_at(&w.query(), tt(t, 0.25))
            .unwrap();
        assert_eq!(view.raycast(&from_left(), &QueryFilter::default()), live);
    }
    let before = w.snapshot();
    let (_, gate) = static_wall(&mut w, wp(-5.0, 0.0, 0.0), false);
    step(&mut w, &jobs);
    assert_eq!(hit_at(&w, tt(10, 0.0), &from_left()), Some(walls[0]));
    assert_eq!(hit_at(&w, tt(11, 0.0), &from_left()), Some(gate));
    // A full restore to 10 takes the gate away again, and its change with it.
    w.restore(&before).unwrap();
    assert_eq!(w.rewind().unwrap().stats().changed_statics, 0);
}

#[test]
fn changed_statics_past_the_budget_are_counted_and_seen_live() {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks: 32,
        rewind_max_colliders: 2,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for _ in 0..5 {
        step(&mut w, &jobs);
    }
    let walls: Vec<_> = (0..3)
        .map(|k| static_wall(&mut w, wp(f64::from(k) * 3.0, 0.0, 0.0), false).1)
        .collect();
    step(&mut w, &jobs);
    let stats = w.rewind().unwrap().stats();
    assert_eq!(stats.changed_statics, 2);
    assert_eq!(stats.dropped, 1);
    // The two kept are left out before they came; the dropped one is seen at its live pose.
    assert_eq!(hit_at(&w, tt(3, 0.0), &from_left()), Some(walls[2]));
    // A view before the dropped change is marked; one at or after it is not (NETC-52).
    let rewind = w.rewind().unwrap();
    let newest = rewind.newest_tick();
    assert!(rewind.misses_dropped_static(tt(3, 0.0)));
    assert!(rewind.misses_dropped_static(tt(newest - 1, 0.5)));
    assert!(!rewind.misses_dropped_static(tt(newest, 0.0)));
}

#[test]
fn no_dropped_static_marks_no_view() {
    let jobs = JobSystem::new(0);
    let mut w = world();
    for _ in 0..5 {
        step(&mut w, &jobs);
    }
    static_wall(&mut w, wp(0.0, 0.0, 0.0), false);
    step(&mut w, &jobs);
    let rewind = w.rewind().unwrap();
    assert_eq!(rewind.stats().dropped_statics, 0);
    assert!(!rewind.misses_dropped_static(tt(0, 0.0)));
}

/// Somebody in a car is posed before the step, where the car was. The record is to have them on the
/// car as the step left it, and the live body stays.
#[test]
fn a_record_is_carried_along_with_what_moved_it() {
    let jobs = JobSystem::new(0);
    let (mut w, body, collider) = mover(&jobs, 10);
    let newest = w.rewind().unwrap().newest_tick();
    let at = |w: &PhysicsWorld, tick, f| w.rewind().unwrap().pose_at(collider, tt(tick, f));
    // The views are built before, so a stale one would show.
    for t in [tt(newest - 1, 0.5), tt(newest, 0.0)] {
        assert!(w.rewind().unwrap().view_at(&w.query(), t).is_ok());
    }
    // The carrier went from x = 4 to x = 6 and turned a quarter to the left.
    let turned = Quat::from_axis_angle(Vec3::UP, std::f32::consts::FRAC_PI_2);
    let (from, to) = (
        (wp(4.0, 0.0, 0.0), Quat::IDENTITY),
        (wp(6.0, 0.0, 0.0), turned),
    );
    assert!(w.carry_recorded(body, from, to));
    // One metre ahead of it on x, it is one metre to the right on z.
    let (is, rotation) = at(&w, newest, 0.0).unwrap();
    assert!(is.relative_to(wp(6.0, 0.0, -1.0)).length() < 1e-5, "{is:?}");
    assert!(euc_math::quant::quat_angle_degrees(rotation, turned) < 0.01);
    // The tick before stays, and between the two it is on the way.
    let (was, _) = at(&w, newest - 1, 0.0).unwrap();
    assert!(was.relative_to(wp(4.5, 0.0, 0.0)).length() < 1e-5);
    let half = w.rewind().unwrap();
    let half = half.view_at(&w.query(), tt(newest - 1, 0.5)).unwrap();
    let hit = |x: f64, z: f64| {
        let ray = Ray::new(wp(x, 10.0, z), Vec3::new(0.0, -1.0, 0.0), 20.0);
        half.raycast(&ray, &QueryFilter::default()).is_some()
    };
    assert!(hit(5.25, -0.5) && !hit(4.75, 0.0));
    // The live body is where it was.
    assert!(w
        .query()
        .raycast(&down_at(5.0), &QueryFilter::default())
        .is_some());
    // What is not recorded is not carried.
    let (bare, _) = w.body_pose(body).unwrap();
    let loose = w
        .create_body(&BodyDesc::new(BodyKind::Kinematic, bare))
        .unwrap();
    assert!(!w.carry_recorded(loose, from, to));
    assert!(!world_with(0).carry_recorded(body, from, to));
}
