//! The rewind buffer (PHYS-08): recorded hit-relevant poses, rewound views, removed cover, the
//! window, restores, budgets, memory, and that rewinding never touches the live world.

use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::measure;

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
        (32, 6000)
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
    assert_eq!((d.rewind_ticks, d.rewind_max_colliders), (32, 6000));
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
    // The new pose is a current static, so it is in every view.
    assert_eq!(
        before.raycast(&ray_at_z(8.0), &f).map(|h| h.collider),
        Some(gate)
    );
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
    assert_ne!(old, new);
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
fn a_full_restore_drops_cover_that_exists_again() {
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
        w.set_kinematic_target(
            *body,
            wp(20.0 * a.cos(), 0.0, 20.0 * a.sin()),
            Quat::IDENTITY,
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
fn memory_at_sixteen_clients_stays_under_one_megabyte_and_does_not_grow() {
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

// ------------------------------------------------------------------ benches

/// Recording one slot for 16 clients of 20 hitboxes: the step with rewind against without.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_record_16() {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 20);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    measure("euc_physics::bench_rewind_record_16", || {
        drive(&mut w, &bodies, &jobs);
        w.tick()
    });
}

/// One server tick of lag compensation at 16 clients: 40 rays at the view times of 16 clients
/// whose lags span the window, warm, with the one interval that is new each tick.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_rays_16() {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(16, 20);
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
    // Each sample is one server tick: the step (bench_rewind_record_16 alone), then the
    // rewinds, which build the one interval tree that is new this tick.
    measure("euc_physics::bench_rewind_rays_16", || {
        drive(&mut w, &bodies, &jobs);
        let rewind = w.rewind().unwrap();
        let live = w.query();
        let newest = rewind.newest_tick();
        views.clear();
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
        hits
    });
}

/// The spec row: 500 rays against 150 players of 20 hitboxes at one view time.
#[test]
#[ignore = "a benchmark"]
fn bench_rewind_rays() {
    let jobs = JobSystem::new(0);
    let (mut w, bodies) = crowd(150, 20);
    for _ in 0..40 {
        drive(&mut w, &bodies, &jobs);
    }
    let rewind = w.rewind().unwrap();
    let live = w.query();
    let rays: Vec<Ray> = (0..500)
        .map(|i| {
            let a = i as f32 * 0.0126;
            Ray::new(wp(0.0, 0.5, 0.0), Vec3::new(a.cos(), 0.0, a.sin()), 50.0)
        })
        .collect();
    let t = tt(rewind.newest_tick() - 8, 0.5);
    rewind.view_at(&live, t).unwrap();
    let mut out = vec![None; rays.len()];
    measure("euc_physics::bench_rewind_rays", || {
        let view = rewind.view_at(&live, t).unwrap();
        for (slot, r) in out.iter_mut().zip(&rays) {
            *slot = view.raycast(r, &QueryFilter::default());
        }
        out.iter().filter(|h| h.is_some()).count()
    });
}
