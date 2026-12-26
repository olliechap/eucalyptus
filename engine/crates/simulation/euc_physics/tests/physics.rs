//! Physics v1 behaviour: stacking, queries, filters, triggers, events, joints, the character
//! controller, ECS sync and settings.

use euc_ecs::{Entity, World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn desc() -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    }
}

fn floor(world: &mut PhysicsWorld, entity: Option<Entity>) -> (BodyHandle, ColliderHandle) {
    let body = world
        .create_body(&BodyDesc {
            entity,
            ..BodyDesc::fixed(wp(0.0, -0.5, 0.0))
        })
        .unwrap();
    let collider = world
        .attach_collider(
            body,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(50.0, 0.5, 50.0))),
        )
        .unwrap();
    (body, collider)
}

fn add_box(
    world: &mut PhysicsWorld,
    kind: BodyKind,
    at: WorldPos,
    half: Vec3,
    entity: Option<Entity>,
) -> (BodyHandle, ColliderHandle) {
    let body = world
        .create_body(&BodyDesc {
            entity,
            ..BodyDesc::new(kind, at)
        })
        .unwrap();
    let collider = world
        .attach_collider(body, &ColliderDesc::new(ShapeRef::cuboid(half)))
        .unwrap();
    (body, collider)
}

fn pos_y(world: &PhysicsWorld, body: BodyHandle) -> f64 {
    world.body_pose(body).unwrap().0 .0.y
}

#[test]
fn a_stack_of_boxes_settles_and_sleeps() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let jobs = JobSystem::new(0);
    floor(&mut world, None);
    let mut boxes = Vec::new();
    for i in 0..6 {
        let (b, _) = add_box(
            &mut world,
            BodyKind::Dynamic,
            wp(0.0, 0.5 + f64::from(i) * 1.0, 0.0),
            Vec3::new(0.5, 0.5, 0.5),
            None,
        );
        boxes.push(b);
    }
    for _ in 0..600 {
        world.step(&jobs, 1.0 / 60.0);
    }
    for (i, b) in boxes.iter().enumerate() {
        let (p, _) = world.body_pose(*b).unwrap();
        let expected = 0.5 + i as f64;
        assert!(
            (p.0.y - expected).abs() < 0.01,
            "box {i} at y {} not {expected}",
            p.0.y
        );
        assert!(
            p.0.x.abs() < 0.01 && p.0.z.abs() < 0.01,
            "box {i} drifted to {p:?}"
        );
        assert_eq!(world.is_sleeping(*b), Some(true), "box {i} is awake");
    }
    let stats = world.stats();
    assert_eq!((stats.dynamic, stats.statics, stats.sleeping), (6, 1, 6));
}

/// A body that something other than physics holds up: put to sleep it stays in the air, until it is
/// pushed or touched. One that touches what still moves is not at rest, whatever it says.
#[test]
fn a_body_put_to_sleep_stays_until_something_wakes_it() {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        sleep_linear_threshold: 0.0,
        ..desc()
    })
    .unwrap();
    let jobs = JobSystem::new(0);
    let ground = floor(&mut world, None);
    let half = Vec3::new(0.5, 0.5, 0.5);
    let mut add = |x: f64, y: f64| {
        let kind = BodyKind::Dynamic;
        add_box(&mut world, kind, wp(x, y, 0.0), half, None).0
    };
    let (held, falls, below) = (add(0.0, 5.0), add(0.0, 7.0), add(10.0, 0.5));
    let on_top = add(10.0, 1.5);
    let run = |world: &mut PhysicsWorld, ticks: usize| {
        (0..ticks).for_each(|_| world.step(&jobs, 1.0 / 60.0));
    };
    let up = Vec3::new(0.0, 9.81 / 60.0 * world.mass(held).unwrap(), 0.0);
    let at = world.body_pose(held).unwrap().0;
    for _ in 0..2 {
        world.apply_impulse(held, up, at).unwrap();
        run(&mut world, 1);
    }
    assert_eq!(world.is_sleeping(held), Some(false));
    world.apply_impulse(held, up, at).unwrap();
    world.put_to_sleep(held).unwrap();
    let still = Some((Vec3::ZERO, Vec3::ZERO));
    for _ in 0..20 {
        run(&mut world, 1);
        assert_eq!(world.is_sleeping(held), Some(true));
        assert_eq!(world.body_velocity(held), still);
        assert!((world.body_pose(held).unwrap().0 .0.y - 5.0).abs() < 1e-2);
    }
    // The other falls 1 m on it.
    run(&mut world, 30);
    assert!(world.body_pose(falls).unwrap().0 .0.y < 6.1);
    assert_eq!(world.is_sleeping(held), Some(false));
    assert!(world.body_pose(held).unwrap().0 .0.y < 4.9);

    // Under a box that is pushed on every tick.
    let at = world.body_pose(on_top).unwrap().0;
    world.apply_impulse(on_top, up, at).unwrap();
    world.put_to_sleep(below).unwrap();
    run(&mut world, 1);
    assert_ne!(world.body_velocity(below), still);
    world.wake_up(below).unwrap();
    assert_eq!(world.is_sleeping(below), Some(false));
    assert!(world.put_to_sleep(ground.0).is_err());

    // Alone in its region of a grid, which steps only for what is awake in it.
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        regions: Some(RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap()),
        ..desc()
    })
    .unwrap();
    let kind = BodyKind::Dynamic;
    let body = add_box(&mut world, kind, wp(0.0, 5.0, 0.0), half, None).0;
    run(&mut world, 1);
    world.put_to_sleep(body).unwrap();
    run(&mut world, 1);
    assert_eq!(world.is_sleeping(body), Some(true));
    assert_eq!(world.body_velocity(body), still);
    assert_eq!(world.stats().regions_active, 1);
    run(&mut world, 1);
    assert_eq!(world.stats().regions_active, 0);
}

#[test]
fn bodies_rotate_and_honour_mass_and_damping() {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        gravity: Vec3::ZERO,
        ..desc()
    })
    .unwrap();
    let jobs = JobSystem::new(0);
    let spinner = world
        .create_body(&BodyDesc {
            angular_velocity: Vec3::new(0.0, 2.0, 0.0),
            angular_damping: 0.0,
            ..BodyDesc::dynamic(wp(0.0, 0.0, 0.0))
        })
        .unwrap();
    world
        .attach_collider(spinner, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
    let heavy = world
        .create_body(&BodyDesc {
            mass: MassProps::Explicit {
                mass: 40.0,
                center_of_mass: Vec3::ZERO,
                inertia: Vec3::new(1.0, 1.0, 1.0),
            },
            linear_velocity: Vec3::new(1.0, 0.0, 0.0),
            linear_damping: 1.0,
            ..BodyDesc::dynamic(wp(10.0, 0.0, 0.0))
        })
        .unwrap();
    world
        .attach_collider(heavy, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
    assert!((world.mass(heavy).unwrap() - 40.0).abs() < 1e-3);
    let ball_mass = world.mass(spinner).unwrap();
    let expected = 1000.0 * 4.0 / 3.0 * std::f32::consts::PI * 0.125;
    assert!(
        (ball_mass - expected).abs() / expected < 1e-3,
        "{ball_mass}"
    );
    for _ in 0..30 {
        world.step(&jobs, 1.0 / 60.0);
    }
    let (_, rot) = world.body_pose(spinner).unwrap();
    // Half a second at 2 rad/s is one radian about Y.
    let angle = 2.0 * rot.y.atan2(rot.w);
    assert!((angle - 1.0).abs() < 0.01, "angle {angle}");
    let (lin, _) = world.body_velocity(heavy).unwrap();
    assert!(lin.x < 0.7 && lin.x > 0.5, "damped velocity {}", lin.x);
}

#[test]
fn raycasts_hit_the_nearest_collider_and_respect_filters() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    floor(&mut world, None);
    let (near, near_c) = add_box(
        &mut world,
        BodyKind::Static,
        wp(0.0, 1.0, -5.0),
        Vec3::new(0.5, 0.5, 0.5),
        None,
    );
    let far_body = world
        .create_body(&BodyDesc::fixed(wp(0.0, 1.0, -10.0)))
        .unwrap();
    let far_c = world
        .attach_collider(
            far_body,
            &ColliderDesc {
                layer: CollisionLayer::new(5).unwrap(),
                user_tag: 77,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5)))
            },
        )
        .unwrap();
    // Queries work before any step.
    let q = world.query();
    let ray = Ray::new(wp(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 100.0);
    let hit = q.raycast(&ray, &QueryFilter::default()).unwrap();
    assert_eq!(hit.collider, near_c);
    assert_eq!(hit.body, near);
    assert!((hit.distance - 4.5).abs() < 1e-4);
    assert!((hit.normal.z - 1.0).abs() < 1e-4);
    assert!((hit.position.0.z + 4.5).abs() < 1e-4);

    let skip_near = QueryFilter::default().exclude_body(near);
    let hit = q.raycast(&ray, &skip_near).unwrap();
    assert_eq!(hit.collider, far_c);
    assert_eq!(hit.user_tag, 77);

    let only_default = QueryFilter::default().layers(CollisionLayer::DEFAULT.mask());
    let hit = q.raycast(&ray, &only_default.exclude_body(near));
    assert!(hit.is_none(), "layer 5 must be filtered out");

    let tagged = QueryFilter::default().any_tags(64);
    assert_eq!(q.raycast(&ray, &tagged).unwrap().collider, far_c);

    let mut all = Vec::new();
    q.raycast_all(&ray, &QueryFilter::default(), &mut all);
    assert_eq!(
        all.iter().map(|h| h.collider).collect::<Vec<_>>(),
        vec![near_c, far_c]
    );

    // Too short, and a non-finite ray, hit nothing.
    assert!(q
        .raycast(
            &Ray::new(wp(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 2.0),
            &QueryFilter::default()
        )
        .is_none());
    assert!(q
        .raycast(
            &Ray::new(wp(f64::NAN, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 2.0),
            &QueryFilter::default()
        )
        .is_none());
}

/// NETC-46: a shape built once sweeps the static tree only: a kinematic box in the way is
/// passed through, the static wall behind it is hit, and a sphere resting on the floor slides
/// along it unblocked.
#[test]
fn a_statics_only_sweep_ignores_moving_bodies_and_slides_on_its_floor() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    floor(&mut world, None);
    add_box(
        &mut world,
        BodyKind::Kinematic,
        wp(2.0, 1.0, 0.0),
        Vec3::new(0.5, 1.0, 2.0),
        None,
    );
    let (_, wall_c) = add_box(
        &mut world,
        BodyKind::Static,
        wp(5.0, 1.0, 0.0),
        Vec3::new(0.5, 1.0, 2.0),
        None,
    );
    world.step(&JobSystem::new(0), 1.0 / 60.0);
    let q = world.query();
    let shape = SweepShape::new(&ShapeRef::sphere(0.5)).unwrap();
    let hit = q
        .sweep_statics(
            &shape,
            wp(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            Vec3::X,
            10.0,
            &QueryFilter::default(),
        )
        .unwrap();
    assert_eq!(hit.collider, wall_c);
    assert!((hit.distance - 4.0).abs() < 1e-3, "{}", hit.distance);
    // Resting on the floor (its top at y = 0), moving along it: no hit short of the wall.
    let along = q.sweep_statics(
        &shape,
        wp(0.0, 0.5, 0.0),
        Quat::IDENTITY,
        Vec3::X,
        3.0,
        &QueryFilter::default(),
    );
    assert!(along.is_none(), "{along:?}");
    assert!(SweepShape::new(&ShapeRef::sphere(0.0)).is_err());
}

#[test]
fn sweeps_overlaps_and_closest_points() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let (_, floor_c) = floor(&mut world, None);
    let (_, wall_c) = add_box(
        &mut world,
        BodyKind::Static,
        wp(5.0, 1.0, 0.0),
        Vec3::new(0.5, 1.0, 2.0),
        None,
    );
    let q = world.query();
    let hit = q
        .sweep(
            &ShapeRef::sphere(0.5),
            wp(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            Vec3::X,
            10.0,
            &QueryFilter::default(),
        )
        .unwrap();
    assert_eq!(hit.collider, wall_c);
    assert!((hit.distance - 4.0).abs() < 1e-3, "{}", hit.distance);
    assert!((hit.normal.x + 1.0).abs() < 1e-3, "{:?}", hit.normal);
    assert!((hit.position.0.x - 4.5).abs() < 1e-3);

    let mut out = Vec::new();
    q.overlap(
        &ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5)),
        wp(4.5, 0.2, 0.0),
        Quat::IDENTITY,
        &QueryFilter::default(),
        &mut out,
    );
    let mut ids: Vec<_> = out.iter().map(|h| h.collider).collect();
    ids.sort();
    let mut want = vec![floor_c, wall_c];
    want.sort();
    assert_eq!(ids, want);

    let p = q
        .closest_point(wp(5.0, 1.5, 3.0), 2.0, &QueryFilter::default())
        .unwrap();
    assert_eq!(p.collider, wall_c);
    assert!((p.distance - 1.0).abs() < 1e-4);
    assert!(q
        .closest_point(wp(20.0, 10.0, 0.0), 1.0, &QueryFilter::default())
        .is_none());
}

#[test]
fn batch_raycast_matches_single_rays_for_any_worker_count() {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        batch_ray_bucket: 7,
        ..desc()
    })
    .unwrap();
    floor(&mut world, None);
    for i in 0..10 {
        add_box(
            &mut world,
            BodyKind::Static,
            wp(f64::from(i) * 2.0 - 10.0, 1.0, -6.0),
            Vec3::new(0.5, 1.0, 0.5),
            None,
        );
    }
    let q = world.query();
    let rays: Vec<Ray> = (0..100)
        .map(|i| {
            let x = f64::from(i) * 0.2 - 10.0;
            Ray::new(wp(x, 1.0, 0.0), Vec3::new(0.0, -0.1, -1.0), 50.0)
        })
        .collect();
    let single: Vec<Option<RayHit>> = rays
        .iter()
        .map(|r| q.raycast(r, &QueryFilter::default()))
        .collect();
    for workers in [0, 1, 3] {
        let jobs = JobSystem::new(workers);
        let mut out = vec![None; rays.len() + 2];
        q.batch_raycast(&jobs, &rays, &QueryFilter::default(), &mut out);
        assert_eq!(&out[..rays.len()], &single[..], "workers {workers}");
        assert!(out[rays.len()..].iter().all(Option::is_none));
    }
}

#[test]
fn collision_matrix_and_layers_filter_contacts() {
    let ghost = CollisionLayer::new(3).unwrap();
    let mut matrix = CollisionMatrix::all();
    matrix.set(CollisionLayer::DEFAULT, ghost, false);
    let mut world = PhysicsWorld::new(PhysicsWorldDesc { matrix, ..desc() }).unwrap();
    let jobs = JobSystem::new(0);
    floor(&mut world, None);
    let solid = add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(-2.0, 2.0, 0.0),
        Vec3::new(0.5, 0.5, 0.5),
        None,
    )
    .0;
    let ghost_body = world
        .create_body(&BodyDesc::dynamic(wp(2.0, 2.0, 0.0)))
        .unwrap();
    world
        .attach_collider(
            ghost_body,
            &ColliderDesc {
                layer: ghost,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5)))
            },
        )
        .unwrap();
    for _ in 0..120 {
        world.step(&jobs, 1.0 / 60.0);
    }
    assert!((pos_y(&world, solid) - 0.5).abs() < 0.02);
    assert!(
        pos_y(&world, ghost_body) < -3.0,
        "ghost fell through the floor"
    );
    let text = euc_reflect::to_ron(&world.desc().matrix).unwrap();
    let m2: CollisionMatrix = euc_reflect::from_ron(&text).unwrap();
    assert!(!m2.collides(CollisionLayer::DEFAULT, ghost));
    assert!(euc_reflect::from_ron::<CollisionMatrix>("[1, 2]").is_err());
}

#[test]
fn triggers_report_enter_and_exit_for_dynamic_and_kinematic_bodies() {
    let mut ecs = World::new(WorldDesc::default());
    let sensor_e = ecs.spawn();
    let ball_e = ecs.spawn();
    let mover_e = ecs.spawn();
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let jobs = JobSystem::new(0);
    let sensor = world
        .create_body(&BodyDesc {
            entity: Some(sensor_e),
            ..BodyDesc::fixed(wp(0.0, 3.0, 0.0))
        })
        .unwrap();
    world
        .attach_collider(
            sensor,
            &ColliderDesc {
                sensor: true,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 2.0)))
            },
        )
        .unwrap();
    let ball = world
        .create_body(&BodyDesc {
            entity: Some(ball_e),
            ..BodyDesc::dynamic(wp(0.0, 6.0, 0.0))
        })
        .unwrap();
    world
        .attach_collider(ball, &ColliderDesc::new(ShapeRef::sphere(0.25)))
        .unwrap();
    let mover = world
        .create_body(&BodyDesc {
            entity: Some(mover_e),
            ..BodyDesc::kinematic(wp(-6.0, 3.0, 0.0))
        })
        .unwrap();
    world
        .attach_collider(mover, &ColliderDesc::new(ShapeRef::capsule(0.5, 0.3)))
        .unwrap();
    let mut log = Vec::new();
    for tick in 0..120 {
        let x = -6.0 + f64::from(tick) * 0.1;
        world
            .set_kinematic_target(mover, wp(x, 3.0, 0.0), Quat::IDENTITY)
            .unwrap();
        world.step(&jobs, 1.0 / 60.0);
        for e in world.events() {
            match e {
                CollisionEvent::TriggerEnter { sensor, other } => {
                    log.push(("enter", *sensor, *other, tick))
                }
                CollisionEvent::TriggerExit { sensor, other } => {
                    log.push(("exit", *sensor, *other, tick))
                }
                _ => {}
            }
        }
    }
    let count = |kind: &str, who: Entity| {
        log.iter()
            .filter(|(k, s, o, _)| *k == kind && *s == sensor_e && *o == who)
            .count()
    };
    assert_eq!(count("enter", ball_e), 1, "{log:?}");
    assert_eq!(count("exit", ball_e), 1, "{log:?}");
    assert_eq!(count("enter", mover_e), 1, "{log:?}");
    assert_eq!(count("exit", mover_e), 1, "{log:?}");
}

#[test]
fn contact_impact_sleep_and_wake_events() {
    let mut ecs = World::new(WorldDesc::default());
    let floor_e = ecs.spawn();
    let box_e = ecs.spawn();
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let jobs = JobSystem::new(0);
    floor(&mut world, Some(floor_e));
    let (b, _) = add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(0.0, 3.0, 0.0),
        Vec3::new(0.5, 0.5, 0.5),
        Some(box_e),
    );
    let mut seen = Vec::new();
    for _ in 0..240 {
        world.step(&jobs, 1.0 / 60.0);
        seen.extend(world.events().iter().cloned());
    }
    let begins = seen
        .iter()
        .filter(|e| matches!(e, CollisionEvent::ContactBegin { .. }))
        .count();
    assert!(begins >= 1);
    let impact = seen.iter().find_map(|e| match e {
        CollisionEvent::Impact {
            impulse,
            normal,
            point,
            ..
        } => Some((*impulse, *normal, *point)),
        _ => None,
    });
    let (impulse, normal, point) = impact.expect("an impact when the box lands");
    // Flat on its bottom: near the middle, not at a corner 0.7 m from it. The solver does not share
    // a landing quite evenly between the corners.
    let off = point.relative_to(wp(0.0, 0.0, 0.0));
    assert!(off.length() < 0.15, "{point:?}");
    // About 1000 kg landing at 6.3 m/s.
    assert!(impulse > 1000.0, "impulse {impulse}");
    assert!(normal.y.abs() > 0.9);
    assert!(seen.contains(&CollisionEvent::Sleep { body: box_e }));
    world
        .apply_impulse(b, Vec3::new(0.0, 5000.0, 0.0), wp(0.0, 0.5, 0.0))
        .unwrap();
    world.step(&jobs, 1.0 / 60.0);
    assert!(world
        .events()
        .contains(&CollisionEvent::Wake { body: box_e }));
}

#[test]
fn joints_hold_bodies_and_break_above_their_force() {
    let mut ecs = World::new(WorldDesc::default());
    let joint_e = ecs.spawn();
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let jobs = JobSystem::new(0);
    let (bob, _) = add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(1.0, 5.0, 0.0),
        Vec3::new(0.1, 0.1, 0.1),
        None,
    );
    let rope = world
        .create_joint(&JointDesc {
            frame_b: Transform {
                translation: Vec3::new(0.0, 5.0, 0.0),
                ..Transform::IDENTITY
            },
            ..JointDesc::new(bob, None, JointKind::Distance { max: 1.0 })
        })
        .unwrap();
    for _ in 0..240 {
        world.step(&jobs, 1.0 / 60.0);
    }
    let (p, _) = world.body_pose(bob).unwrap();
    let r = p.distance(wp(0.0, 5.0, 0.0));
    assert!(r <= 1.02, "rope stretched to {r}");
    assert!(world.contains_joint(rope));

    // A weld that cannot hold a heavy body breaks and reports it.
    let (anchor, _) = add_box(
        &mut world,
        BodyKind::Static,
        wp(10.0, 5.0, 0.0),
        Vec3::new(0.1, 0.1, 0.1),
        None,
    );
    let (heavy, _) = add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(10.0, 4.0, 0.0),
        Vec3::new(0.5, 0.5, 0.5),
        None,
    );
    let weld = world
        .create_joint(&JointDesc {
            frame_a: Transform {
                translation: Vec3::new(0.0, -1.0, 0.0),
                ..Transform::IDENTITY
            },
            break_force: Some(500.0),
            entity: Some(joint_e),
            ..JointDesc::new(anchor, Some(heavy), JointKind::Fixed)
        })
        .unwrap();
    let mut broken = false;
    for _ in 0..30 {
        world.step(&jobs, 1.0 / 60.0);
        broken |= world
            .events()
            .contains(&CollisionEvent::JointBroken { joint: joint_e });
    }
    assert!(broken);
    assert!(!world.contains_joint(weld));
    assert!(pos_y(&world, heavy) < 3.5);

    assert!(matches!(
        world.create_joint(&JointDesc::new(
            heavy,
            None,
            JointKind::Revolute {
                axis: Vec3::ZERO,
                limits: None
            }
        )),
        Err(PhysicsError::InvalidJoint(_))
    ));
}

#[test]
fn bad_input_is_rejected_with_errors() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let body = world
        .create_body(&BodyDesc::dynamic(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let bad_shapes = [
        ShapeRef::sphere(f32::NAN),
        ShapeRef::sphere(-1.0),
        ShapeRef::cuboid(Vec3::new(1.0, 0.0, 1.0)),
        ShapeRef::ConvexHull {
            points: vec![Vec3::ZERO; 3],
        },
        ShapeRef::TriMesh {
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
            indices: vec![[0, 1, 9]],
        },
        ShapeRef::HeightField {
            rows: 1,
            cols: 4,
            heights: vec![0.0; 4],
            scale: Vec3::ONE,
        },
        ShapeRef::HeightField {
            rows: 2,
            cols: 2,
            heights: vec![0.0; 3],
            scale: Vec3::ONE,
        },
    ];
    for shape in bad_shapes {
        let err = world
            .attach_collider(body, &ColliderDesc::new(shape.clone()))
            .unwrap_err();
        assert!(
            matches!(err, PhysicsError::InvalidShape(_)),
            "{shape:?}: {err}"
        );
    }
    assert!(matches!(
        world.create_body(&BodyDesc::dynamic(wp(f64::INFINITY, 0.0, 0.0))),
        Err(PhysicsError::InvalidValue(_))
    ));
    assert!(matches!(
        world.create_body(&BodyDesc::dynamic(wp(10_000.0, 0.0, 0.0))),
        Err(PhysicsError::OutOfRegion { .. })
    ));
    assert!(matches!(
        world.create_body(&BodyDesc {
            rotation: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0
            },
            ..BodyDesc::dynamic(wp(0.0, 0.0, 0.0))
        }),
        Err(PhysicsError::InvalidValue(_))
    ));
    world.destroy_body(body).unwrap();
    assert!(matches!(
        world.destroy_body(body),
        Err(PhysicsError::StaleHandle(_))
    ));
    assert!(PhysicsWorld::new(PhysicsWorldDesc {
        tick_hz: 5,
        ..desc()
    })
    .is_err());
}

#[test]
fn convex_hull_trimesh_and_heightfield_collide_and_answer_rays() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let jobs = JobSystem::new(0);
    // A 10 x 10 m height field, flat at y = 0, left of the origin.
    let ground = world
        .create_body(&BodyDesc::fixed(wp(-10.0, 0.0, 0.0)))
        .unwrap();
    let hf = world
        .attach_collider(
            ground,
            &ColliderDesc::new(ShapeRef::HeightField {
                rows: 3,
                cols: 3,
                heights: vec![0.0; 9],
                scale: Vec3::new(10.0, 1.0, 10.0),
            }),
        )
        .unwrap();
    // Two triangles making a 10 x 10 m floor at y = 0, right of the origin.
    let mesh_body = world
        .create_body(&BodyDesc::fixed(wp(10.0, 0.0, 0.0)))
        .unwrap();
    let mesh = world
        .attach_collider(
            mesh_body,
            &ColliderDesc::new(ShapeRef::TriMesh {
                vertices: vec![
                    Vec3::new(-5.0, 0.0, -5.0),
                    Vec3::new(5.0, 0.0, -5.0),
                    Vec3::new(5.0, 0.0, 5.0),
                    Vec3::new(-5.0, 0.0, 5.0),
                ],
                indices: vec![[0, 2, 1], [0, 3, 2]],
            }),
        )
        .unwrap();
    let q = world.query();
    let down = |x: f64| Ray::new(wp(x, 5.0, 1.0), Vec3::new(0.0, -1.0, 0.0), 10.0);
    assert_eq!(
        q.raycast(&down(-10.0), &QueryFilter::default())
            .unwrap()
            .collider,
        hf
    );
    let hit = q.raycast(&down(10.0), &QueryFilter::default()).unwrap();
    assert_eq!(hit.collider, mesh);
    assert!((hit.distance - 5.0).abs() < 1e-4);

    let hull_points = vec![
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(0.0, -0.5, 0.5),
        Vec3::new(0.0, 0.5, 0.0),
    ];
    let mut rocks = Vec::new();
    for x in [-10.0, 10.0] {
        let b = world
            .create_body(&BodyDesc::dynamic(wp(x, 3.0, 0.0)))
            .unwrap();
        world
            .attach_collider(
                b,
                &ColliderDesc::new(ShapeRef::ConvexHull {
                    points: hull_points.clone(),
                }),
            )
            .unwrap();
        rocks.push(b);
    }
    for _ in 0..180 {
        world.step(&jobs, 1.0 / 60.0);
    }
    for b in rocks {
        let y = pos_y(&world, b);
        assert!(y > 0.3 && y < 0.8, "hull rests on the ground, y = {y}");
    }
}

#[test]
fn static_changes_raise_geometry_changed() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let (b, _) = add_box(
        &mut world,
        BodyKind::Static,
        wp(3.0, 1.0, 0.0),
        Vec3::new(1.0, 1.0, 1.0),
        None,
    );
    let changes = world.take_geometry_changes();
    assert_eq!(changes.len(), 1);
    assert!((changes[0].min.0.x - 2.0).abs() < 1e-4 && (changes[0].max.0.y - 2.0).abs() < 1e-4);
    world.destroy_body(b).unwrap();
    assert_eq!(world.take_geometry_changes().len(), 1);
    assert!(world.take_geometry_changes().is_empty());
}

#[test]
fn origin_offsets_keep_far_positions_precise() {
    let origin = wp(150_000.0, 20.0, -80_000.0);
    let mut world = PhysicsWorld::new(PhysicsWorldDesc { origin, ..desc() }).unwrap();
    let jobs = JobSystem::new(0);
    let ground = world.create_body(&BodyDesc::fixed(origin)).unwrap();
    world
        .attach_collider(
            ground,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0))),
        )
        .unwrap();
    let ball = world
        .create_body(&BodyDesc::dynamic(origin.offset(Vec3::new(1.0, 3.0, 0.0))))
        .unwrap();
    world
        .attach_collider(ball, &ColliderDesc::new(ShapeRef::sphere(0.5)))
        .unwrap();
    for _ in 0..180 {
        world.step(&jobs, 1.0 / 60.0);
    }
    let (p, _) = world.body_pose(ball).unwrap();
    assert!((p.0.x - 150_001.0).abs() < 1e-3, "{p:?}");
    assert!((p.0.y - 21.0).abs() < 0.01, "{p:?}");
    let hit = world
        .query()
        .raycast(
            &Ray::new(
                origin.offset(Vec3::new(1.0, 10.0, 0.0)),
                Vec3::new(0.0, -1.0, 0.0),
                20.0,
            ),
            &QueryFilter::default(),
        )
        .unwrap();
    assert_eq!(hit.body, ball);
    assert!((hit.position.0.y - 21.5).abs() < 0.01);
}

// ------------------------------------------------------------------ character controller

fn character_world() -> PhysicsWorld {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    floor(&mut world, None);
    world
}

fn walk(
    world: &PhysicsWorld,
    from: WorldPos,
    step: Vec3,
    ticks: usize,
    settings: &MoveSettings,
) -> (WorldPos, MoveResult) {
    let shape = CharacterShape::default();
    let q = world.query();
    let mut at = from;
    let mut last = None;
    for _ in 0..ticks {
        let r = move_and_slide(&q, &shape, at, step, settings, &QueryFilter::default());
        at = r.position;
        last = Some(r);
    }
    (at, last.unwrap())
}

/// A capsule standing at the origin with `body` overlapping it by 0.1 m on +X: a static
/// wall, a dynamic prop, another character's capsule, or a kinematic door. The controller's push out of it is
/// credited to its source (ACHT-11).
fn pushed_out_of(body: BodyDesc, character: bool) -> MoveResult {
    let mut world = character_world();
    let shape = CharacterShape::default();
    let b = world.create_body(&body).unwrap();
    let collider = if character {
        ColliderDesc {
            character: true,
            ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
        }
    } else {
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 1.0, 1.0)))
    };
    world.attach_collider(b, &collider).unwrap();
    let q = world.query();
    move_and_slide(
        &q,
        &shape,
        wp(0.0, 0.0, 0.0),
        Vec3::ZERO,
        &MoveSettings::default(),
        &QueryFilter::default(),
    )
}

#[test]
fn a_push_out_of_a_character_is_reported_and_one_out_of_level_geometry_is_not() {
    let shape = CharacterShape::default();
    // The wall's face and the other capsule's side both 0.1 m inside this one.
    let wall_x = f64::from(shape.radius) - 0.1 + 0.5;
    let capsule_x = 2.0 * f64::from(shape.radius) - 0.1;
    let centre = f64::from(shape.center_height());

    let wall = pushed_out_of(BodyDesc::fixed(wp(wall_x, 1.0, 0.0)), false);
    assert!(wall.displacement.x < -0.05, "{wall:?}");
    assert_eq!(
        wall.character_push,
        Vec3::ZERO,
        "a wall's push is the move's own"
    );
    assert_eq!(wall.mover_push, Vec3::ZERO);

    // A prop is not a mover: players shove props, so its push stays the move's own.
    let prop = pushed_out_of(BodyDesc::dynamic(wp(wall_x, 1.0, 0.0)), false);
    assert!(prop.displacement.x < -0.05, "{prop:?}");
    assert_eq!(prop.character_push, Vec3::ZERO);
    assert_eq!(
        prop.mover_push,
        Vec3::ZERO,
        "a prop's push is the move's own"
    );

    let other = pushed_out_of(BodyDesc::kinematic(wp(capsule_x, centre, 0.0)), true);
    assert!(other.character_push.x < -0.05, "{other:?}");
    assert!(
        (other.character_push.x - other.displacement.x).abs() < 0.02,
        "{other:?}"
    );
    assert_eq!(other.mover_push, Vec3::ZERO);

    let door = pushed_out_of(BodyDesc::kinematic(wp(wall_x, 1.0, 0.0)), false);
    assert!(door.mover_push.x < -0.05, "{door:?}");
    assert_eq!(door.character_push, Vec3::ZERO);
}

// ----------------------------------------------------------------- ACHT-12: pinched pushes

/// Another character's capsule in a pinch: on the horizontal direction `from` of the capsule at
/// the origin, overlapping it by `overlap` m.
///
/// ACHT-12's pinch tests put pushers on an axis: until PHYS-22 capsule-capsule push normals at
/// an oblique offset were rotated. PHYS-22's tests below turn the pusher through every angle.
struct Pusher {
    from: Vec3,
    overlap: f64,
}

/// A static wall in a pinch: its face's normal `normal` points at the capsule, `gap` m past the
/// capsule's surface (negative: inside it).
struct Wall {
    normal: Vec3,
    gap: f64,
}

fn unit(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z).normalize_or_zero()
}

/// The rotation that turns -X onto `n`.
fn face_to(n: Vec3) -> Quat {
    let from = Vec3::new(-1.0, 0.0, 0.0);
    let axis = from.cross(n);
    if axis.length() < 1e-6 {
        return if from.dot(n) > 0.0 {
            Quat::IDENTITY
        } else {
            Quat::from_axis_angle(Vec3::UP, std::f32::consts::PI)
        };
    }
    Quat::from_axis_angle(
        axis.normalize_or_zero(),
        from.dot(n).clamp(-1.0, 1.0).acos(),
    )
}

/// The capsule standing at the origin with `pushers` and `walls` around it, added in the order
/// given or, with `reverse`, the other way round; the result of a move of zero.
fn pinch(pushers: &[Pusher], walls: &[Wall], reverse: bool) -> MoveResult {
    let mut world = character_world();
    let shape = CharacterShape::default();
    let (r, hh) = (f64::from(shape.radius), f64::from(shape.half_height));
    let centre = f64::from(shape.center_height());
    let mut adds: Vec<(BodyDesc, ColliderDesc)> = Vec::new();
    for p in pushers {
        let d = p.from.normalize_or_zero();
        let at = 2.0 * r - p.overlap;
        adds.push((
            BodyDesc::kinematic(wp(f64::from(d.x) * at, centre, f64::from(d.z) * at)),
            ColliderDesc {
                character: true,
                ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
            },
        ));
    }
    for w in walls {
        let n = w.normal.normalize_or_zero();
        // The capsule's extent along -n from its centre, the face that far plus the gap, and the
        // box's centre half its 1 m depth behind the face.
        let reach = r + hh * f64::from(n.y.abs()) + w.gap + 0.5;
        adds.push((
            BodyDesc {
                rotation: face_to(n),
                ..BodyDesc::fixed(wp(
                    -f64::from(n.x) * reach,
                    centre - f64::from(n.y) * reach,
                    -f64::from(n.z) * reach,
                ))
            },
            ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 2.0, 2.0))),
        ));
    }
    if reverse {
        adds.reverse();
    }
    for (body, collider) in &adds {
        let b = world.create_body(body).unwrap();
        world.attach_collider(b, collider).unwrap();
    }
    let q = world.query();
    move_and_slide(
        &q,
        &shape,
        wp(0.0, 0.0, 0.0),
        Vec3::ZERO,
        &MoveSettings::default(),
        &QueryFilter::default(),
    )
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Runs `f` as main had it before PHYS-21 (`static_last`) and before PHYS-22 (`pair`), with
/// ACHT-12's credit rule as merged (the per-wall rule changes only the push reported): the pin
/// proof's switches, for the values the changes moved.
fn as_before<T>(static_last: bool, pair: bool, f: impl FnOnce() -> T) -> T {
    let was_static_last = euc_physics::faults::set_static_last_off(static_last);
    let was_pair = euc_physics::faults::set_capsule_pair_off(pair);
    let was_credit = euc_physics::faults::set_wall_credit_off(true);
    let out = f();
    euc_physics::faults::set_static_last_off(was_static_last);
    euc_physics::faults::set_capsule_pair_off(was_pair);
    euc_physics::faults::set_wall_credit_off(was_credit);
    out
}

/// The push reported is a part of what the capsule moved across (ACHT-12's rule): along it no
/// further than it went, `got·moved >= |got|²`, and never against it.
fn part_of(got: Vec3, moved: Vec3) -> bool {
    let (got, moved) = (flat(got), flat(moved));
    got.dot(moved) >= got.dot(got) - 1e-7
}

/// A pusher due west.
fn west(overlap: f64) -> Pusher {
    Pusher {
        from: Vec3::new(-1.0, 0.0, 0.0),
        overlap,
    }
}

fn east_wall(gap: f64) -> Wall {
    Wall {
        normal: Vec3::new(-1.0, 0.0, 0.0),
        gap,
    }
}

#[test]
fn a_character_push_a_wall_takes_back_is_not_reported() {
    // ACHT-12: pressed into a wall by another character, the capsule's centre keeps less than
    // the character's push (the depenetration goes back and forth, 0.25 m out of the character
    // against 0.14 m back out of the wall, for 0.11 m kept). The push reported is what it kept;
    // reporting the whole push left the wall's push back in the pawn's own motion, an honest
    // walk read at 4.38 m/s.
    //
    // Since PHYS-21 the wall is resolved last, so the capsule also ends outside it: what it
    // moved is the push kept plus, against the push, the wall's pop out to the skin, which is
    // not reported. Before PHYS-21 (and PHYS-22) the push reported was all it moved.
    let free = pinch(&[west(0.1)], &[], false);
    assert!(free.character_push.x > 0.05, "{free:?}");
    assert!(
        (free.character_push.x - free.displacement.x).abs() < 1e-4,
        "{free:?}"
    );
    for gap in [0.02, 0.0, -0.05] {
        let r = pinch(&[west(0.1)], &[east_wall(gap)], false);
        assert!(
            part_of(r.character_push, r.displacement),
            "the push reported is a part of what it moved, wall {gap} m off: {r:?}"
        );
        assert!(r.character_push.x >= 0.0, "{r:?}");
        assert!(r.character_push.x <= free.character_push.x + 1e-5, "{r:?}");
        assert!(r.character_push.z.abs() < 5e-3, "{r:?}");
        assert!(inside(r.displacement, &east_wall(gap)) <= 1e-3, "{r:?}");
        let old = as_before(true, true, || pinch(&[west(0.1)], &[east_wall(gap)], false));
        assert!(
            (old.character_push.x - old.displacement.x).abs() < 1e-4,
            "before, wall {gap} m off: {old:?}"
        );
    }
}

#[test]
fn a_wall_that_pushes_back_past_the_push_leaves_none_of_it_reported() {
    // The wall overlaps the capsule by 0.12 m and the character by 0.02 m: the capsule ends
    // nearer the pusher than it started. That pop towards the pusher is the pawn's own; the
    // push reported is zero, never the pop.
    let r = pinch(&[west(0.02)], &[east_wall(-0.12)], false);
    assert!(r.displacement.x < -0.01, "{r:?}");
    assert!(r.character_push.x.abs() < 1e-5, "{r:?}");
    assert!(r.character_push.length() < 1e-3, "{r:?}");
}

#[test]
fn a_wall_behind_the_pusher_takes_none_of_its_push_back() {
    // Static pushes along the character's push (a wall on the pusher's side): reported as today.
    let free = pinch(&[west(0.1)], &[], false);
    let r = pinch(
        &[west(0.1)],
        &[Wall {
            normal: Vec3::new(1.0, 0.0, 0.0),
            gap: -0.05,
        }],
        false,
    );
    assert!(
        (r.character_push.x - free.character_push.x).abs() < 1e-4,
        "{r:?}"
    );
}

#[test]
fn a_push_at_a_slant_into_a_wall_reports_the_slide_along_it() {
    // The 16-client soak's tick 12349 turned so the push is along +X: the character pushes at
    // 13 degrees into a wall (and at 45 and 37). The wall takes back the push's part along its
    // normal; the slide along it is the push's doing and is reported, within 0.1 mm, never
    // back towards the pusher.
    for normal in [
        unit(-0.976, 0.0, 0.22),
        unit(-1.0, 0.0, 1.0),
        unit(-0.8, 0.0, 0.6),
    ] {
        let r = pinch(&[west(0.1)], &[Wall { normal, gap: 0.0 }], false);
        let (got, moved) = (flat(r.character_push), flat(r.displacement));
        // Since PHYS-21 the wall's pop out to the skin is in what moved, not in the push.
        assert!(part_of(got, moved), "{normal:?}: {r:?}");
        assert!(got.z > 0.01, "the slide is reported: {r:?}");
        assert!(got.x >= -2.5e-3, "{r:?}");
        let old = as_before(true, true, || {
            pinch(&[west(0.1)], &[Wall { normal, gap: 0.0 }], false)
        });
        let (got, moved) = (flat(old.character_push), flat(old.displacement));
        assert!((got - moved).length() < 1e-4, "before: {normal:?}: {old:?}");
        assert!(got.x >= 0.0, "before: {old:?}");
    }
}

#[test]
fn a_push_into_a_slope_reports_no_climb() {
    // A character pushes the capsule level into a steep face that leans away from it: the face
    // pushes it up and back. None of the upward motion is reported: the push had none.
    for lean in [0.3f32, 0.6] {
        let r = pinch(
            &[west(0.1)],
            &[Wall {
                normal: unit(-1.0, lean, 0.0),
                gap: -0.02,
            }],
            false,
        );
        assert!(r.character_push.y.abs() < 1e-6, "lean {lean}: {r:?}");
        assert!(r.character_push.x >= -1e-6, "{r:?}");
    }
}

#[test]
fn two_pushers_and_a_wall_report_a_bounded_push() {
    // Two characters from opposite sides: their pushes nearly cancel; no NaN, nothing larger.
    let r = pinch(
        &[
            west(0.1),
            Pusher {
                from: Vec3::new(1.0, 0.0, 0.0),
                overlap: 0.1,
            },
        ],
        &[],
        false,
    );
    assert!(
        r.character_push.x.is_finite() && r.character_push.z.is_finite(),
        "{r:?}"
    );
    // At most the depenetration's budget, the radius and two skins.
    assert!(flat(r.character_push).length() <= 0.39 + 1e-4, "{r:?}");
    let r = pinch(
        &[
            west(0.1),
            Pusher {
                from: Vec3::new(1.0, 0.0, 0.0),
                overlap: 0.1,
            },
        ],
        &[Wall {
            normal: Vec3::new(0.0, 0.0, -1.0),
            gap: -0.03,
        }],
        false,
    );
    assert!(r.character_push.x.is_finite(), "{r:?}");
    // Two at right angles into one wall.
    let both = [
        west(0.08),
        Pusher {
            from: Vec3::new(0.0, 0.0, -1.0),
            overlap: 0.08,
        },
    ];
    let r = pinch(&both, &[east_wall(0.0)], false);
    assert!(
        flat(r.character_push).length() <= flat(r.displacement).length() + 1e-4,
        "{r:?}"
    );
    assert!(
        r.character_push.x <= r.displacement.x.max(0.0) + 1e-4,
        "{r:?}"
    );
}

#[test]
fn the_push_reported_does_not_depend_on_the_order_contacts_are_met() {
    for (pushers, walls) in [
        (vec![west(0.1)], vec![east_wall(0.0)]),
        (
            vec![west(0.1)],
            vec![Wall {
                normal: unit(-0.976, 0.0, 0.22),
                gap: 0.0,
            }],
        ),
    ] {
        let a = pinch(&pushers, &walls, false);
        let b = pinch(&pushers, &walls, true);
        // Where the depenetration's totals agree, so does the push reported.
        if (a.displacement - b.displacement).length() < 1e-5 {
            assert!(
                (a.character_push - b.character_push).length() < 1e-4,
                "{a:?} {b:?}"
            );
        }
    }
}

#[test]
fn pinches_over_a_seeded_sweep_keep_the_push_reported_inside_what_moved() {
    // Angles, depths, one or two pushers and a wall: the push reported is finite, has no
    // upward part when the pushes are level, and is never longer across than the centre's
    // move across (`kept_character_push`'s unit tests hold the rest on the totals).
    let mut seed = 0x5eed_u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as f64) / f64::from(1u32 << 31)
    };
    for _ in 0..40 {
        let angle = (next() * std::f64::consts::TAU) as f32;
        let wall_angle = angle + std::f32::consts::PI + ((next() - 0.5) * 2.0) as f32;
        let two = next() < 0.3;
        let mut pushers = vec![Pusher {
            from: Vec3::new(angle.cos(), 0.0, angle.sin()),
            overlap: 0.01 + next() * 0.1,
        }];
        if two {
            let b = angle + ((next() - 0.5) * 2.0) as f32;
            pushers.push(Pusher {
                from: Vec3::new(b.cos(), 0.0, b.sin()),
                overlap: 0.01 + next() * 0.1,
            });
        }
        let walls = [Wall {
            normal: Vec3::new(-wall_angle.cos(), 0.0, -wall_angle.sin()),
            gap: (next() - 0.6) * 0.1,
        }];
        let r = pinch(&pushers, &walls, false);
        let got = flat(r.character_push);
        assert!(got.x.is_finite() && got.z.is_finite(), "{r:?}");
        assert!(r.character_push.y.abs() < 1e-5, "{r:?}");
        assert!(
            got.length() <= flat(r.displacement).length() + 1e-4,
            "{r:?}"
        );
    }
}

#[test]
fn character_walks_on_flat_ground_and_reports_it() {
    let world = character_world();
    let settings = MoveSettings::default();
    let (at, r) = walk(
        &world,
        wp(0.0, 0.0, 0.0),
        Vec3::new(0.1, -0.01, 0.0),
        30,
        &settings,
    );
    assert!((at.0.x - 3.0).abs() < 1e-3, "{at:?}");
    assert!(at.0.y >= 0.0 && at.0.y < 0.03, "{at:?}");
    let ground = r.grounded.expect("grounded");
    assert!(ground.normal.y > 0.99);
}

#[test]
fn character_slides_along_walls() {
    let mut world = character_world();
    add_box(
        &mut world,
        BodyKind::Static,
        wp(0.0, 1.5, -2.0),
        Vec3::new(10.0, 1.5, 0.5),
        None,
    );
    let settings = MoveSettings::default();
    // Diagonal into the wall at z = -1.5: keeps the x part, stops at the wall.
    let (at, r) = walk(
        &world,
        wp(0.0, 0.0, 0.0),
        Vec3::new(0.1, 0.0, -0.1),
        40,
        &settings,
    );
    let radius = f64::from(CharacterShape::default().radius);
    assert!(at.0.z > -1.5 + radius - 1e-3, "inside the wall: {at:?}");
    assert!(
        at.0.z < -1.5 + radius + 0.05,
        "did not reach the wall: {at:?}"
    );
    assert!(at.0.x > 3.9, "did not slide along: {at:?}");
    assert!(r.hit_steep);
}

#[test]
fn character_stops_at_the_slope_limit_and_walks_gentle_ramps() {
    let mut world = character_world();
    let ramp = |world: &mut PhysicsWorld, z: f64, degrees: f32| {
        let angle = degrees.to_radians();
        let body = world
            .create_body(&BodyDesc {
                rotation: Quat::from_axis_angle(Vec3::Z, angle),
                ..BodyDesc::fixed(wp(5.0, 0.0, z))
            })
            .unwrap();
        world
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(4.0, 0.05, 1.5))),
            )
            .unwrap();
    };
    ramp(&mut world, 0.0, 30.0);
    ramp(&mut world, 10.0, 65.0);
    let settings = MoveSettings::default();
    let gravity = Vec3::new(0.0, -0.05, 0.0);
    let (gentle, _) = walk(
        &world,
        wp(0.0, 0.0, 0.0),
        Vec3::new(0.1, 0.0, 0.0) + gravity,
        90,
        &settings,
    );
    assert!(gentle.0.y > 1.0, "climbed the 30 degree ramp: {gentle:?}");
    let (steep, _) = walk(
        &world,
        wp(0.0, 0.0, 10.0),
        Vec3::new(0.1, 0.0, 0.0) + gravity,
        90,
        &settings,
    );
    assert!(steep.0.y < 0.3, "must not climb 65 degrees: {steep:?}");
    assert!(steep.0.x < 5.0, "stopped at the slope: {steep:?}");
}

#[test]
fn character_steps_up_low_ledges_only() {
    let mut world = character_world();
    add_box(
        &mut world,
        BodyKind::Static,
        wp(3.0, 0.15, 0.0),
        Vec3::new(1.0, 0.15, 1.0),
        None,
    );
    add_box(
        &mut world,
        BodyKind::Static,
        wp(3.0, 0.4, 10.0),
        Vec3::new(1.0, 0.4, 1.0),
        None,
    );
    let settings = MoveSettings::default();
    let step = Vec3::new(0.1, -0.02, 0.0);
    let (low, _) = walk(&world, wp(0.0, 0.0, 0.0), step, 30, &settings);
    assert!((low.0.y - 0.3).abs() < 0.05, "stepped onto 0.3 m: {low:?}");
    assert!(low.0.x > 2.7, "kept going after the step: {low:?}");
    let (high, _) = walk(&world, wp(0.0, 0.0, 10.0), step, 30, &settings);
    assert!(high.0.y < 0.05, "0.8 m is too high to step: {high:?}");
    assert!(high.0.x < 2.0 - 0.3);
}

/// PHYS-60: a walker climbs every step up to `step_height`, at any speed and slant, keeps its pace and its ground
/// on the way up, and climbs none that is higher.
#[test]
fn a_walker_climbs_every_step_up_to_its_step_height() {
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    for height in [
        0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.47, 0.5, 0.6,
    ] {
        let mut world = character_world();
        add_box(
            &mut world,
            BodyKind::Static,
            wp(6.0, height / 2.0, 0.0),
            Vec3::new(5.0, height as f32 / 2.0, 8.0),
            None,
        );
        let q = world.query();
        for speed in [0.3, 1.0, 2.0, 4.0, 6.5, 9.0, 15.0] {
            for slant in [0.0f32, 0.5, 1.0] {
                let step = Vec3::new(slant.cos(), 0.0, slant.sin()) * (speed / 60.0);
                let ticks = (1.6 / step.x).ceil() as usize;
                let (mut at, mut slow) = (wp(0.0, 0.02, -2.5), 0);
                for tick in 0..ticks {
                    let r =
                        move_and_slide(&q, &shape, at, step, &settings, &QueryFilter::default());
                    if height <= 0.45 {
                        assert!(
                            r.grounded.is_some(),
                            "{height} m at {speed} m/s: {tick}, {r:?}"
                        );
                        slow += u32::from(r.displacement.x < step.x * 0.35);
                        assert!(r.displacement.y >= -1e-3);
                    }
                    at = r.position;
                }
                let climbed = (at.0.y - height).abs() < 0.03;
                if height <= 0.45 {
                    assert!(climbed, "{height} m at {speed} m/s, {slant}: {at:?}");
                    // The tick that meets the step may have too little left of its way to climb with.
                    assert!(
                        slow <= 1,
                        "{height} m at {speed} m/s, {slant}: {slow} ticks"
                    );
                } else {
                    assert!(at.0.y < 0.05, "{height} m at {speed} m/s, {slant}: {at:?}");
                }
            }
        }
    }
}

/// PHYS-60: stairs are climbed to the top, a low rail is walked over, and a slope steeper than the limit is as closed
/// as it was, at every speed.
#[test]
fn a_walker_climbs_stairs_and_rails_but_no_steep_slope() {
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let go = |world: &PhysicsWorld, speed: f64, metres: f64| {
        let (q, step) = (world.query(), Vec3::new((speed / 60.0) as f32, 0.0, 0.0));
        let (mut at, mut highest) = (wp(0.0, 0.02, 0.0), 0.0f64);
        for _ in 0..(metres * 60.0 / speed) as usize {
            at = move_and_slide(&q, &shape, at, step, &settings, &QueryFilter::default()).position;
            highest = highest.max(at.0.y);
        }
        (at.0, highest)
    };
    let speeds = [0.5, 2.0, 4.0, 6.5, 9.0];
    for (rise, tread) in [
        (0.17, 0.28),
        (0.25, 0.3),
        (0.35, 0.25),
        (0.4, 0.4),
        (0.45, 0.3),
        (0.45, 0.6),
    ] {
        let mut world = character_world();
        for i in 0..6 {
            let (top, from) = (rise * f64::from(i + 1), 1.0 + tread * f64::from(i));
            let half = Vec3::new((20.0 - from) as f32 / 2.0, top as f32 / 2.0, 2.0);
            let at = wp((20.0 + from) / 2.0, top / 2.0, 0.0);
            add_box(&mut world, BodyKind::Static, at, half, None);
        }
        for speed in speeds {
            let (end, _) = go(&world, speed, 6.0);
            assert!(
                (end.y - rise * 6.0).abs() < 0.03,
                "{rise} by {tread} at {speed} m/s: {end:?}"
            );
        }
    }
    for height in [0.1, 0.25, 0.4] {
        let mut world = character_world();
        let half = Vec3::new(0.03, height as f32 / 2.0, 2.0);
        add_box(
            &mut world,
            BodyKind::Static,
            wp(1.0, height / 2.0, 0.0),
            half,
            None,
        );
        for speed in speeds {
            let (end, highest) = go(&world, speed, 3.0);
            assert!(end.x > 1.5, "{height} m rail at {speed} m/s: {end:?}");
            assert!(
                highest > height,
                "{height} m rail at {speed} m/s: {highest}"
            );
        }
    }
    for degrees in [52.0f32, 60.0, 75.0] {
        let mut world = character_world();
        // The long face of a thick slab, met at x = 1 on the floor.
        let (sin, cos) = degrees.to_radians().sin_cos();
        let slope = world
            .create_body(&BodyDesc {
                rotation: Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), degrees.to_radians()),
                ..BodyDesc::fixed(wp(1.0 + f64::from(sin), -f64::from(cos), 0.0))
            })
            .unwrap();
        world
            .attach_collider(
                slope,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(5.0, 1.0, 5.0))),
            )
            .unwrap();
        for speed in speeds {
            let (end, highest) = go(&world, speed, 3.0);
            assert!(
                end.x < 1.1 && highest < 0.1,
                "{degrees} degrees at {speed} m/s: {end:?}, {highest}"
            );
        }
    }
}

#[test]
fn character_snaps_to_ground_going_downhill_and_ignores_sensors() {
    let mut world = character_world();
    // A 20 degree ramp falling towards +x; its surface is y = 1.047 - 0.364 (x - 3.017).
    let ramp = world
        .create_body(&BodyDesc {
            rotation: Quat::from_axis_angle(Vec3::Z, (-20f32).to_radians()),
            ..BodyDesc::fixed(wp(3.0, 1.0, 0.0))
        })
        .unwrap();
    world
        .attach_collider(
            ramp,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(3.0, 0.05, 1.5))),
        )
        .unwrap();
    let trigger = world
        .create_body(&BodyDesc::fixed(wp(3.0, 1.5, 0.0)))
        .unwrap();
    world
        .attach_collider(
            trigger,
            &ColliderDesc {
                sensor: true,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 1.0, 1.0)))
            },
        )
        .unwrap();
    let shape = CharacterShape::default();
    let q = world.query();
    let mut at = wp(1.5, 1.65, 0.0);
    for tick in 0..25 {
        let r = move_and_slide(
            &q,
            &shape,
            at,
            Vec3::new(0.1, 0.0, 0.0),
            &MoveSettings::default(),
            &QueryFilter::default(),
        );
        assert!(
            r.grounded.is_some(),
            "lost the ground at tick {tick}: {r:?}"
        );
        at = r.position;
    }
    assert!((at.0.x - 4.0).abs() < 0.02, "{at:?}");
    assert!((at.0.y - 0.73).abs() < 0.05, "{at:?}");

    // Without snapping the same walk leaves the ground.
    let no_snap = MoveSettings {
        snap_down: 0.0,
        ..MoveSettings::default()
    };
    let mut at = wp(1.5, 1.65, 0.0);
    let mut airborne = false;
    for _ in 0..25 {
        let r = move_and_slide(
            &q,
            &shape,
            at,
            Vec3::new(0.1, 0.0, 0.0),
            &no_snap,
            &QueryFilter::default(),
        );
        airborne |= r.grounded.is_none();
        at = r.position;
    }
    assert!(airborne);
}

#[test]
fn character_pushes_out_of_overlaps() {
    let mut world = character_world();
    add_box(
        &mut world,
        BodyKind::Static,
        wp(0.5, 1.0, 0.0),
        Vec3::new(0.5, 1.0, 1.0),
        None,
    );
    let shape = CharacterShape::default();
    let q = world.query();
    let r = move_and_slide(
        &q,
        &shape,
        wp(0.0, 0.0, 0.0),
        Vec3::ZERO,
        &MoveSettings::default(),
        &QueryFilter::default(),
    );
    assert!(
        r.position.0.x < -f64::from(shape.radius) + 0.01,
        "{:?}",
        r.position
    );
}

// --------------------------------------------------------------------------- ECS sync

#[test]
fn ecs_bodies_fall_send_events_and_follow_teleports() {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc()).install(&mut ecs).unwrap();
    let ground = ecs.spawn();
    ecs.insert(ground, WorldTransform::at(wp(0.0, -0.5, 0.0)))
        .unwrap();
    ecs.insert(
        ground,
        Collider::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0))),
    )
    .unwrap();
    let crate_e = ecs.spawn();
    ecs.insert(crate_e, WorldTransform::at(wp(0.0, 4.0, 0.0)))
        .unwrap();
    ecs.insert(crate_e, RigidBody::dynamic()).unwrap();
    ecs.insert(crate_e, Velocity::default()).unwrap();
    ecs.insert(
        crate_e,
        Collider::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5))),
    )
    .unwrap();
    let bad = ecs.spawn();
    ecs.insert(bad, WorldTransform::default()).unwrap();
    ecs.insert(bad, Collider::new(ShapeRef::sphere(-1.0)))
        .unwrap();

    let mut begin = false;
    for _ in 0..120 {
        ecs.run_schedule();
        begin |= ecs
            .read_events::<CollisionEvent>()
            .iter()
            .any(|e| matches!(e, CollisionEvent::ContactBegin { .. }));
    }
    assert!(begin);
    let t = ecs.get::<WorldTransform>(crate_e).unwrap();
    assert!((t.position.0.y - 0.5).abs() < 0.02, "{t:?}");
    let physics = ecs.resource::<PhysicsWorld>().unwrap();
    let errors = physics.sync_errors();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, bad);
    let body = physics.body_of(crate_e).unwrap();
    assert_eq!(physics.body_kind(body), Some(BodyKind::Dynamic));

    // Writing the transform teleports the body.
    ecs.get_mut::<WorldTransform>(crate_e).unwrap().position = wp(5.0, 0.5, 0.0);
    ecs.run_schedule();
    let t = ecs.get::<WorldTransform>(crate_e).unwrap();
    assert!((t.position.0.x - 5.0).abs() < 0.01, "{t:?}");

    // Despawning removes the body.
    ecs.despawn(crate_e).unwrap();
    ecs.run_schedule();
    let physics = ecs.resource::<PhysicsWorld>().unwrap();
    assert!(!physics.contains_body(body));
    assert!(ecs
        .snapshot_ron()
        .unwrap()
        .contains("euc_physics::Collider"));
}

#[test]
fn ecs_joints_connect_entities() {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc()).install(&mut ecs).unwrap();
    let bob = ecs.spawn();
    ecs.insert(bob, WorldTransform::at(wp(1.0, 5.0, 0.0)))
        .unwrap();
    ecs.insert(bob, RigidBody::dynamic()).unwrap();
    ecs.insert(bob, Collider::new(ShapeRef::sphere(0.1)))
        .unwrap();
    let rope = ecs.spawn();
    ecs.insert(
        rope,
        Joint {
            body_a: bob,
            body_b: None,
            frame_a: Transform::IDENTITY,
            frame_b: Transform {
                translation: Vec3::new(0.0, 5.0, 0.0),
                ..Transform::IDENTITY
            },
            kind: JointKind::Distance { max: 1.0 },
            break_force: None,
            break_torque: None,
        },
    )
    .unwrap();
    for _ in 0..180 {
        ecs.run_schedule();
    }
    let p = ecs.get::<WorldTransform>(bob).unwrap().position;
    assert!(p.distance(wp(0.0, 5.0, 0.0)) <= 1.02, "{p:?}");
}

// --------------------------------------------------------------------------- settings

#[test]
fn settings_file_and_cvars_configure_the_world() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/simulation/physics.settings.ron"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let module = ModuleSettings::from_ron(&text).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let defaults = PhysicsWorldDesc::from_settings(&catalogue.resolve(&Values::new(), None));
    // A test may ask for the in-house step with an environment variable.
    let usual = PhysicsWorldDesc::default();
    assert_eq!(defaults.in_house_step, usual.in_house_step);
    assert_eq!(defaults.substeps, 4);
    assert_eq!(defaults.batch_ray_bucket, 64);
    assert!((defaults.gravity.y + 9.81).abs() < 1e-6);
    assert!(!defaults.deterministic);
    assert_eq!(defaults.max_active_bodies, 20_000);
    // Until PHYS-74.
    assert_eq!(
        catalogue.setting("physics.backend").unwrap().default,
        SettingValue::Text("rapier".into())
    );
    let mut saved = Values::new();
    for (name, is_on) in [("engine", true), ("rapier", usual.in_house_step)] {
        saved.set("physics.backend", SettingValue::Text(name.into()));
        let mut desc = PhysicsWorldDesc::from_settings(&catalogue.resolve(&saved, None));
        assert_eq!([desc.in_house_detection, desc.in_house_step], [is_on; 2]);
        // And back, from the other.
        let other = if name == "engine" { "rapier" } else { "engine" };
        saved.set("physics.backend", SettingValue::Text(other.into()));
        desc.apply_settings(&catalogue.resolve(&saved, None));
        let is_other = other == "engine" || usual.in_house_step;
        assert_eq!([desc.in_house_detection, desc.in_house_step], [is_other; 2]);
    }

    let mut saved = Values::new();
    saved.set("physics.max_active_bodies", SettingValue::Int(8000));
    saved.set("physics.gravity", SettingValue::Float(3.0));
    saved.set("physics.substeps", SettingValue::Int(2));
    saved.set("physics.deterministic", SettingValue::Bool(true));
    let tuned = PhysicsWorldDesc::from_settings(&catalogue.resolve(&saved, None));
    assert!((tuned.gravity.y + 3.0).abs() < 1e-6);
    assert_eq!(tuned.substeps, 2);
    assert!(tuned.deterministic);
    assert_eq!(tuned.max_active_bodies, 8000);

    let mut cvars = euc_reflect::CVarRegistry::new();
    cvars.set("physics.sleep_time_s", "f64", &1.5f64).unwrap();
    cvars
        .set("physics.batch_ray_bucket", "i64", &16i64)
        .unwrap();
    let mut d = PhysicsWorldDesc::default();
    d.apply_cvars(&cvars);
    assert!((d.sleep_time_s - 1.5).abs() < 1e-6);
    assert_eq!(d.batch_ray_bucket, 16);
    for key in SETTING_KEYS {
        assert!(catalogue.setting(key).is_some(), "{key} is not declared");
    }
}

#[test]
fn queries_report_how_kinematic_bodies_moved_in_the_last_step() {
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let jobs = JobSystem::new(0);
    let (ground, _) = floor(&mut world, None);
    let (lift, _) = add_box(
        &mut world,
        BodyKind::Kinematic,
        wp(2.0, 1.0, 0.0),
        Vec3::new(1.0, 0.1, 1.0),
        None,
    );
    let (crate_, _) = add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(-3.0, 0.5, 0.0),
        Vec3::new(0.5, 0.5, 0.5),
        None,
    );
    world.step(&jobs, 1.0 / 60.0);
    let query = world.query();
    assert_eq!(query.body_move(lift), None, "it has not moved yet");
    assert_eq!(query.body_move(ground), None);
    assert_eq!(
        query.body_move(crate_),
        None,
        "dynamic bodies are not reported"
    );

    // Up 0.1 m, along +X 0.05 m and a quarter turn about +Y in one step.
    let quarter = Quat::from_axis_angle(Vec3::UP, std::f32::consts::FRAC_PI_2);
    world
        .set_kinematic_target(lift, wp(2.05, 1.1, 0.0), quarter)
        .unwrap();
    world.step(&jobs, 1.0 / 60.0);
    let moved = world.query().body_move(lift).expect("the lift moved");
    assert!(moved.from.distance(wp(2.0, 1.0, 0.0)) < 1e-6, "{moved:?}");
    assert!(moved.to.distance(wp(2.05, 1.1, 0.0)) < 1e-6, "{moved:?}");
    assert!((moved.yaw() - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    // A point 1 m along +X from the lift's centre turns to -Z and rides up with it.
    let carried = moved.carry(wp(3.0, 1.1, 0.0));
    assert!(carried.distance(wp(2.05, 1.2, -1.0)) < 1e-5, "{carried:?}");

    // A snapshot keeps the move; a step without a new target clears it.
    let snapshot = world.snapshot();
    world.step(&jobs, 1.0 / 60.0);
    assert_eq!(world.query().body_move(lift), None, "it kept still");
    world.restore(&snapshot).unwrap();
    assert_eq!(world.query().body_move(lift), Some(moved));

    // Turning the other way reports a negative yaw.
    world
        .set_kinematic_target(lift, wp(2.05, 1.1, 0.0), Quat::IDENTITY)
        .unwrap();
    world.step(&jobs, 1.0 / 60.0);
    let back = world.query().body_move(lift).unwrap();
    assert!(
        (back.yaw() + std::f32::consts::FRAC_PI_2).abs() < 1e-5,
        "{back:?}"
    );
}

// ------------------------------------------------------------------- limits and debug draw

#[test]
fn max_active_bodies_refuses_extra_with_error() {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        max_active_bodies: 3,
        ..desc()
    })
    .unwrap();
    for i in 0..3 {
        world
            .create_body(&BodyDesc::dynamic(wp(f64::from(i) * 2.0, 1.0, 0.0)))
            .unwrap();
    }
    assert_eq!(world.active_bodies(), 3);
    let err = world
        .create_body(&BodyDesc::dynamic(wp(10.0, 1.0, 0.0)))
        .unwrap_err();
    assert_eq!(err, PhysicsError::TooManyBodies { limit: 3 });
    assert!(err.to_string().contains("physics.max_active_bodies"));
    // Static and kinematic bodies are not limited.
    floor(&mut world, None);
    world
        .create_body(&BodyDesc::kinematic(wp(-4.0, 1.0, 0.0)))
        .unwrap();
    assert_eq!(world.stats().dynamic, 3);
    assert!(PhysicsWorld::new(PhysicsWorldDesc {
        max_active_bodies: 0,
        ..desc()
    })
    .is_err());

    // Sleeping bodies leave room for new ones.
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        max_active_bodies: 1,
        ..desc()
    })
    .unwrap();
    let jobs = JobSystem::new(0);
    floor(&mut world, None);
    let (resting, _) = add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(0.0, 0.5, 0.0),
        Vec3::new(0.5, 0.5, 0.5),
        None,
    );
    for _ in 0..300 {
        world.step(&jobs, 1.0 / 60.0);
    }
    assert_eq!(world.is_sleeping(resting), Some(true));
    assert_eq!(world.active_bodies(), 0);
    world
        .create_body(&BodyDesc::dynamic(wp(5.0, 1.0, 0.0)))
        .unwrap();
}

#[test]
fn debug_draw_line_counts_on_a_fixture_scene() {
    use euc_diagnostics::DebugDraw;
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let jobs = JobSystem::new(0);
    floor(&mut world, None);
    add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(0.0, 0.5, 0.0),
        Vec3::new(0.5, 0.5, 0.5),
        None,
    );
    add_box(
        &mut world,
        BodyKind::Dynamic,
        wp(5.0, 3.0, 0.0),
        Vec3::new(0.5, 0.5, 0.5),
        None,
    );
    for _ in 0..10 {
        world.step(&jobs, 1.0 / 60.0);
    }

    let mut draw = DebugDraw::new();
    assert_eq!(world.debug_draw(&mut draw, DebugView::OFF).total(), 0);
    assert!(draw.lines().is_empty());

    let shapes = world.debug_draw(&mut draw, DebugView::from_setting("shapes").unwrap());
    assert_eq!(
        shapes,
        DebugCounts {
            shapes: 3 * 12,
            contacts: 0,
            batches: 0,
        }
    );
    assert_eq!(draw.lines().len(), 36);
    // The floor's box spans 100 m in x and z, and its top is at y = 0.
    let xs: Vec<f32> = draw.lines()[..12].iter().map(|l| l.a.x).collect();
    assert!(xs.iter().any(|x| (*x + 50.0).abs() < 1e-4));
    assert!(xs.iter().any(|x| (*x - 50.0).abs() < 1e-4));

    draw.clear();
    let contacts = world.debug_draw(&mut draw, DebugView::from_setting("contacts").unwrap());
    // Only the resting box touches the floor; the falling one is in the air.
    assert!(contacts.contacts >= 1, "{contacts:?}");
    assert_eq!(contacts.shapes, 0);
    assert_eq!(draw.lines().len(), contacts.contacts);
    for line in draw.lines() {
        assert!(line.a.x.abs() <= 0.6 && line.a.y.abs() < 0.05, "{line:?}");
        let length = (line.b - line.a).length();
        assert!((length - CONTACT_NORMAL_LENGTH).abs() < 1e-4);
        assert!(
            (line.b.y - line.a.y).abs() > 0.2,
            "contact normals point up or down"
        );
    }

    draw.clear();
    let all = world.debug_draw(&mut draw, DebugView::ALL);
    assert_eq!(all.shapes, 36);
    assert_eq!(all.contacts, contacts.contacts);
    assert_eq!(draw.lines().len(), all.total());

    // Query rays: a hit draws the ray and the normal, a miss its full length.
    draw.clear();
    let q = world.query();
    let down = Ray::new(wp(0.0, 10.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 50.0);
    let hit = q.raycast(&down, &QueryFilter::default());
    assert!(hit.is_some());
    assert_eq!(world.debug_ray(&mut draw, &down, hit.as_ref()), 2);
    assert!(
        (draw.lines()[0].b.y - 1.0).abs() < 1e-3,
        "{:?}",
        draw.lines()[0]
    );
    let up = Ray::new(wp(20.0, 10.0, 0.0), Vec3::new(0.0, 1.0, 0.0), 5.0);
    assert!(q.raycast(&up, &QueryFilter::default()).is_none());
    assert_eq!(world.debug_ray(&mut draw, &up, None), 1);
    assert!((draw.lines()[2].b.y - 15.0).abs() < 1e-4);
    assert_eq!(DebugView::from_setting("islands"), Some(DebugView::OFF));
    assert_eq!(DebugView::from_setting("wireframe"), None);
}

/// `StepMode::External` keeps the three systems in order, but `physics.step` steps nothing:
/// the syncs still create bodies and publish what an external `step_subset` moved (NETC-13).
#[test]
fn external_step_mode_keeps_the_syncs_and_steps_nothing() {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc())
        .with_step_mode(StepMode::External)
        .install(&mut ecs)
        .unwrap();
    assert_eq!(
        ecs.resource::<PhysicsWorld>().unwrap().step_mode(),
        StepMode::External
    );
    let names: Vec<&str> = ecs.system_names().collect();
    let at = |n: &str| names.iter().position(|s| *s == n).unwrap();
    assert!(
        at(SYNC_IN) < at(STEP) && at(STEP) < at(SYNC_OUT),
        "{names:?}"
    );
    let ball = ecs.spawn();
    ecs.insert(ball, WorldTransform::at(wp(0.0, 4.0, 0.0)))
        .unwrap();
    ecs.insert(ball, RigidBody::dynamic()).unwrap();
    ecs.insert(ball, Collider::new(ShapeRef::sphere(0.5)))
        .unwrap();
    for _ in 0..10 {
        ecs.run_schedule();
    }
    let physics = ecs.resource::<PhysicsWorld>().unwrap();
    let body = physics.body_of(ball).expect("sync_in made the body");
    assert_eq!(physics.tick(), 0, "nothing stepped");
    assert_eq!(
        ecs.get::<WorldTransform>(ball).unwrap().position,
        wp(0.0, 4.0, 0.0)
    );
    // Stepped from outside, the next schedule run publishes the move.
    let jobs = JobSystem::new(0);
    ecs.resource_mut::<PhysicsWorld>()
        .unwrap()
        .step_subset(&jobs, 1.0 / 60.0, &[body])
        .unwrap();
    ecs.run_schedule();
    assert!(ecs.get::<WorldTransform>(ball).unwrap().position.0.y < 4.0);
    // `new` keeps `Full`.
    assert_eq!(PhysicsPlugin::new(desc()).step_mode, StepMode::Full);
}

/// The drawn pose adds the render-only offset; simulation never sees it.
#[test]
fn the_drawn_transform_adds_the_visual_offset() {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc()).install(&mut ecs).unwrap();
    let e = ecs.spawn();
    ecs.insert(e, WorldTransform::at(wp(1.0, 2.0, 3.0)))
        .unwrap();
    assert_eq!(
        drawn_transform(&ecs, e),
        Some(WorldTransform::at(wp(1.0, 2.0, 3.0)))
    );
    let turn = Quat::from_axis_angle(Vec3::Y, 0.5);
    ecs.insert(
        e,
        VisualOffset {
            translation: Vec3::new(0.5, 0.0, -1.0),
            rotation: turn,
        },
    )
    .unwrap();
    let drawn = drawn_transform(&ecs, e).unwrap();
    assert_eq!(drawn.position, wp(1.5, 2.0, 2.0));
    assert!((drawn.rotation.y - turn.y).abs() < 1e-6 && (drawn.rotation.w - turn.w).abs() < 1e-6);
    assert_eq!(
        ecs.get::<WorldTransform>(e).unwrap().position,
        wp(1.0, 2.0, 3.0)
    );
    let none = ecs.spawn();
    assert_eq!(drawn_transform(&ecs, none), None);
}

/// NETC-15: a child is drawn rigidly with its nearest ancestor's offset, the offset's turn
/// pivoting about that ancestor; its own offset wins over an ancestor's.
#[test]
fn a_child_is_drawn_with_its_ancestors_offset() {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc()).install(&mut ecs).unwrap();
    let pawn = ecs.spawn();
    ecs.insert(pawn, WorldTransform::at(wp(10.0, 0.0, 0.0)))
        .unwrap();
    let arm = ecs.spawn();
    ecs.insert(arm, WorldTransform::at(wp(11.0, 1.0, 0.0)))
        .unwrap();
    ecs.insert(arm, euc_ecs::ChildOf(pawn)).unwrap();
    let hand = ecs.spawn();
    ecs.insert(hand, WorldTransform::at(wp(12.0, 1.0, 0.0)))
        .unwrap();
    ecs.insert(hand, euc_ecs::ChildOf(arm)).unwrap();
    // Without an offset anywhere, the drawn pose is the simulated one.
    assert_eq!(
        drawn_transform(&ecs, hand),
        Some(WorldTransform::at(wp(12.0, 1.0, 0.0)))
    );
    // A quarter turn about +Y and half a metre along +Z on the pawn.
    let turn = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
    ecs.insert(
        pawn,
        VisualOffset {
            translation: Vec3::new(0.0, 0.0, 0.5),
            rotation: turn,
        },
    )
    .unwrap();
    let drawn = drawn_transform(&ecs, hand).unwrap();
    // The hand is 2 m along +X from the pawn: turned, 2 m along -Z, then shifted 0.5 m.
    let d = drawn.position.relative_to(wp(10.0, 1.0, -1.5));
    assert!(d.length() < 1e-5, "{:?}", drawn.position);
    assert!((drawn.rotation.y - turn.y).abs() < 1e-6 && (drawn.rotation.w - turn.w).abs() < 1e-6);
    // The arm's own offset is nearer, so it wins for the arm and the hand.
    ecs.insert(
        arm,
        VisualOffset {
            translation: Vec3::new(0.0, -1.0, 0.0),
            rotation: Quat::IDENTITY,
        },
    )
    .unwrap();
    assert_eq!(
        drawn_transform(&ecs, hand).unwrap().position,
        wp(12.0, 0.0, 0.0)
    );
    assert_eq!(
        drawn_transform(&ecs, arm).unwrap().position,
        wp(11.0, 0.0, 0.0)
    );
    assert_eq!(
        ecs.get::<WorldTransform>(hand).unwrap().position,
        wp(12.0, 1.0, 0.0)
    );
}

/// NETC-20: a dynamic body the ECS sync creates for an entity that asked for a hold is left out
/// of the step that follows and moves from the next; the hold is used once; a kinematic body is
/// never held; and a request for an entity with no body is dropped by the next step, so it
/// holds nothing later.
#[test]
fn a_held_body_is_left_out_of_its_first_step_only() {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc()).install(&mut ecs).unwrap();
    let spawn = |ecs: &mut World, at: f64, rigid: RigidBody| {
        let e = ecs.spawn();
        ecs.insert(e, WorldTransform::at(wp(at, 10.0, 0.0)))
            .unwrap();
        ecs.insert(e, rigid).unwrap();
        ecs.insert(e, Collider::new(ShapeRef::sphere(0.2))).unwrap();
        e
    };
    let y = |ecs: &World, e: Entity| ecs.get::<WorldTransform>(e).unwrap().position.0.y;
    // A request for an entity that gets no body before the next step is dropped.
    let late = ecs.spawn();
    ecs.resource_mut::<PhysicsWorld>()
        .unwrap()
        .hold_first_step(late);
    ecs.run_schedule();
    let held = spawn(&mut ecs, 0.0, RigidBody::dynamic());
    let free = spawn(&mut ecs, 2.0, RigidBody::dynamic());
    let door = spawn(&mut ecs, 4.0, RigidBody::kinematic());
    let physics = ecs.resource_mut::<PhysicsWorld>().unwrap();
    physics.hold_first_step(held);
    physics.hold_first_step(door);
    ecs.run_schedule();
    assert_eq!(y(&ecs, held), 10.0, "held out of its first step");
    assert!(y(&ecs, free) < 10.0, "a body nobody held falls at once");
    assert_eq!(y(&ecs, door), 10.0);
    ecs.run_schedule();
    assert!(y(&ecs, held) < 10.0, "it falls from the next step");
    let free_after_two = y(&ecs, free);
    // The late entity gets its body now: the dropped request holds nothing.
    ecs.insert(late, WorldTransform::at(wp(6.0, 10.0, 0.0)))
        .unwrap();
    ecs.insert(late, RigidBody::dynamic()).unwrap();
    ecs.insert(late, Collider::new(ShapeRef::sphere(0.2)))
        .unwrap();
    ecs.run_schedule();
    assert!(y(&ecs, late) < 10.0, "a stale request held a later body");
    // The held body is one step behind the free one.
    assert_eq!(y(&ecs, held), free_after_two);
}

/// NETC-22: `sync_in_entity` makes an entity's body at once, as the next `physics.sync_in`
/// would, and that sync then keeps it; `hold_body` leaves an existing dynamic body out of one
/// step. Until the step after that one starts, no scene query hits the body and no rewind slot
/// records it.
#[test]
fn an_entitys_body_can_be_made_before_the_sync_and_held() {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc()).install(&mut ecs).unwrap();
    let bare = ecs.spawn();
    assert_eq!(sync_in_entity(&mut ecs, bare), None);
    ecs.insert(bare, WorldTransform::at(wp(9.0, 10.0, 0.0)))
        .unwrap();
    assert_eq!(sync_in_entity(&mut ecs, bare), None, "no body or collider");
    let e = ecs.spawn();
    ecs.insert(e, WorldTransform::at(wp(0.0, 10.0, 0.0)))
        .unwrap();
    ecs.insert(e, RigidBody::dynamic()).unwrap();
    let shape = Collider {
        hit_relevant: true,
        ..Collider::new(ShapeRef::sphere(0.2))
    };
    ecs.insert(e, shape).unwrap();
    let body = sync_in_entity(&mut ecs, e).expect("made now");
    assert_eq!(
        ecs.resource::<PhysicsWorld>().unwrap().body_of(e),
        Some(body)
    );
    assert_eq!(
        sync_in_entity(&mut ecs, e),
        Some(body),
        "the same body again"
    );
    let down = Ray::new(wp(0.0, 20.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 30.0);
    let hit = |ecs: &World| {
        let physics = ecs.resource::<PhysicsWorld>().unwrap();
        let hit = physics.query().raycast(&down, &QueryFilter::default());
        hit.is_some_and(|h| h.entity == Some(e))
    };
    // Whether the rewind slot of `tick` holds the body.
    let recorded = |ecs: &World, tick: u64| {
        let physics = ecs.resource::<PhysicsWorld>().unwrap();
        let view = physics
            .rewind()
            .unwrap()
            .view_at(&physics.query(), euc_kernel::TickTime::new(tick, 0.0))
            .unwrap();
        view.raycast(&down, &QueryFilter::default())
            .is_some_and(|h| h.entity == Some(e))
    };
    assert!(hit(&ecs), "a body that is not held is hit");
    let physics = ecs.resource_mut::<PhysicsWorld>().unwrap();
    assert!(!physics.is_held(body));
    physics.hold_body(body);
    assert!(physics.is_held(body));
    assert!(physics.is_held_from_next_step(body));
    assert!(!hit(&ecs), "held: in no query");
    let y = |ecs: &World| ecs.get::<WorldTransform>(e).unwrap().position.0.y;
    ecs.run_schedule();
    let physics = ecs.resource::<PhysicsWorld>().unwrap();
    let first = physics.tick();
    assert_eq!(physics.body_of(e), Some(body), "the sync kept it");
    assert_eq!(physics.bodies().len(), 1);
    assert_eq!(y(&ecs), 10.0, "held out of that step");
    assert!(physics.is_held(body), "and until the next step starts");
    assert!(
        !physics.is_held_from_next_step(body),
        "the next step moves it"
    );
    assert!(!hit(&ecs));
    assert!(!recorded(&ecs, first), "nor in that tick's rewind slot");
    ecs.run_schedule();
    assert!(y(&ecs) < 10.0, "and stepped from the next");
    assert!(!ecs.resource::<PhysicsWorld>().unwrap().is_held(body));
    assert!(hit(&ecs));
    assert!(recorded(&ecs, first + 1));
    assert!(!recorded(&ecs, first));
}

/// What `rebind_scene` leaves: the world, the entity that gave its body, the one that took it,
/// a third with a body of its own, the body, and its pose and velocity at the rebind.
struct Rebound {
    ecs: World,
    copy: Entity,
    proxy: Entity,
    other: Entity,
    body: BodyHandle,
    pose: (WorldPos, Quat),
    velocity: (Vec3, Vec3),
    before: PhysicsSnapshot,
}

fn ball() -> Collider {
    Collider {
        hit_relevant: true,
        ..Collider::new(ShapeRef::sphere(0.2))
    }
}

/// A ground, a ball two ticks into its fall on `copy`, another on `other`, and a bare `proxy`
/// that takes `copy`'s body as netcode's adoption does.
fn rebind_scene() -> Rebound {
    let mut ecs = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc()).install(&mut ecs).unwrap();
    ecs.resource_mut::<PhysicsWorld>()
        .unwrap()
        .set_allow_rebind(true);
    let ground = ecs.spawn();
    ecs.insert(ground, WorldTransform::at(wp(0.0, -0.5, 0.0)))
        .unwrap();
    ecs.insert(
        ground,
        Collider::new(ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0))),
    )
    .unwrap();
    let parts = |ecs: &mut World, e: Entity, x: f64| {
        ecs.insert(e, WorldTransform::at(wp(x, 1.0, 0.0))).unwrap();
        ecs.insert(e, RigidBody::dynamic()).unwrap();
        ecs.insert(e, ball()).unwrap();
    };
    let copy = ecs.spawn();
    parts(&mut ecs, copy, 0.0);
    ecs.run_schedule();
    ecs.run_schedule();
    let other = ecs.spawn();
    parts(&mut ecs, other, 5.0);
    ecs.run_schedule();
    let proxy = ecs.spawn();
    let physics = ecs.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(copy).unwrap();
    let before = physics
        .snapshot_filtered(&PhysicsSnapshotFilter::only([body]))
        .unwrap();
    let pose = physics.body_pose(body).unwrap();
    let velocity = physics.body_velocity(body).unwrap();
    Rebound {
        ecs,
        copy,
        proxy,
        other,
        body,
        pose,
        velocity,
        before,
    }
}

/// Gives `copy`'s body to `proxy` the way netcode does: the components first, then the body,
/// then the copy goes.
fn rebind(r: &mut Rebound) {
    let transform = *r.ecs.get::<WorldTransform>(r.copy).unwrap();
    r.ecs.insert(r.proxy, transform).unwrap();
    r.ecs.insert(r.proxy, RigidBody::dynamic()).unwrap();
    r.ecs.insert(r.proxy, ball()).unwrap();
    let physics = r.ecs.resource_mut::<PhysicsWorld>().unwrap();
    let got = physics
        .rebind_entity(r.copy, r.proxy, Some(&RigidBody::dynamic()), Some(&ball()))
        .unwrap();
    assert_eq!(got, r.body);
    r.ecs.despawn(r.copy).unwrap();
}

/// NETC-22: `rebind_entity` refuses, and changes nothing, when the world does not allow it (the
/// default), the two entities are one, the
/// giver has no synced body, the taker already has one, or the taker's `RigidBody` or
/// `Collider` is not what the body was made from.
#[test]
fn a_rebind_that_would_break_the_sync_is_refused_with_nothing_changed() {
    let mut r = rebind_scene();
    let (copy, proxy, other, body) = (r.copy, r.proxy, r.other, r.body);
    let physics = r.ecs.resource_mut::<PhysicsWorld>().unwrap();
    let hash = physics.state_hash();
    let (rigid, shape) = (RigidBody::dynamic(), ball());
    let (rigid, shape) = (Some(&rigid), Some(&shape));
    // A world is made not allowing it, and says so with an error of its own.
    physics.set_allow_rebind(false);
    assert!(!PhysicsWorld::new(desc()).unwrap().allow_rebind());
    assert!(matches!(
        physics.rebind_entity(copy, proxy, rigid, shape),
        Err(PhysicsError::RebindNotAllowed)
    ));
    assert_eq!(physics.body_of(copy), Some(body));
    physics.set_allow_rebind(true);
    let heavy = RigidBody {
        gravity_scale: 0.5,
        ..RigidBody::dynamic()
    };
    let wide = Collider::new(ShapeRef::sphere(0.3));
    let refused = [
        (
            "the same entity",
            physics.rebind_entity(copy, copy, rigid, shape),
        ),
        (
            "no body to give",
            physics.rebind_entity(proxy, copy, rigid, shape),
        ),
        (
            "the taker has a body",
            physics.rebind_entity(copy, other, rigid, shape),
        ),
        (
            "another RigidBody",
            physics.rebind_entity(copy, proxy, Some(&heavy), shape),
        ),
        (
            "no RigidBody",
            physics.rebind_entity(copy, proxy, None, shape),
        ),
        (
            "another Collider",
            physics.rebind_entity(copy, proxy, rigid, Some(&wide)),
        ),
        (
            "no Collider",
            physics.rebind_entity(copy, proxy, rigid, None),
        ),
    ];
    for (why, result) in refused {
        assert!(result.is_err(), "{why}");
    }
    assert_eq!(physics.body_of(copy), Some(body));
    assert_eq!(physics.body_entity(body), Some(copy));
    assert_eq!(physics.body_of(proxy), None);
    assert_eq!(physics.state_hash(), hash);
    // The sync still finds the body under its first entity and keeps it.
    r.ecs.run_schedule();
    let physics = r.ecs.resource::<PhysicsWorld>().unwrap();
    assert_eq!(physics.body_of(copy), Some(body));
    assert_eq!(physics.bodies().len(), 3);
}

/// NETC-22: `rebind_entity` gives one entity's synced body to another in place. The handles,
/// the pose and the velocity stay; `body_of`, a query hit, a rewound query hit and a contact
/// event name the new entity; a snapshot taken before still restores the body; and after the
/// giver is despawned the next sync keeps exactly the one body.
#[test]
fn a_synced_body_moves_to_another_entity_in_place() {
    let mut r = rebind_scene();
    assert!(r.velocity.0.y < 0.0);
    rebind(&mut r);
    let (copy, proxy, body) = (r.copy, r.proxy, r.body);
    let down = Ray::new(wp(0.0, 20.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 30.0);
    let physics = r.ecs.resource_mut::<PhysicsWorld>().unwrap();
    assert_eq!(physics.body_of(copy), None);
    assert_eq!(physics.body_of(proxy), Some(body));
    assert_eq!(physics.body_entity(body), Some(proxy));
    assert_eq!(physics.body_pose(body).unwrap(), r.pose);
    assert_eq!(physics.body_velocity(body).unwrap(), r.velocity);
    let live = physics.query();
    let hit = live
        .raycast(&down, &QueryFilter::default())
        .expect("the ball");
    assert_eq!(hit.entity, Some(proxy));
    // A query rewound to a tick recorded before the rebind names the taker too.
    let tick = physics.tick();
    let view = physics
        .rewind()
        .expect("on by default")
        .view_at(&live, euc_kernel::TickTime::new(tick - 1, 0.0))
        .unwrap();
    let hit = view
        .raycast(&down, &QueryFilter::default())
        .expect("the ball, a tick ago");
    assert_eq!(hit.entity, Some(proxy));

    r.ecs.run_schedule();
    let physics = r.ecs.resource_mut::<PhysicsWorld>().unwrap();
    assert_eq!(physics.body_of(proxy), Some(body), "the sync kept the body");
    assert_eq!(physics.bodies().len(), 3, "and made no other");
    let stepped = physics.body_pose(body).unwrap();
    assert!(
        stepped.0 .0.y < r.pose.0 .0.y,
        "it went on falling from where it was"
    );
    physics.restore(&r.before).unwrap();
    assert_eq!(physics.body_pose(body).unwrap(), r.pose);
    assert_eq!(physics.body_velocity(body).unwrap(), r.velocity);

    // It lands: the contact names the taker, never the entity that is gone.
    let mut landed = false;
    for _ in 0..60 {
        r.ecs.run_schedule();
        for event in r.ecs.read_events::<CollisionEvent>().iter() {
            if let CollisionEvent::ContactBegin { a, b } = *event {
                assert!(a != copy && b != copy, "{event:?}");
                landed |= a == proxy || b == proxy;
            }
        }
    }
    assert!(landed);
    let physics = r.ecs.resource::<PhysicsWorld>().unwrap();
    assert_eq!(physics.bodies().len(), 3);
}

/// NETC-22: a run with a rebind is a pure function of its inputs: two of them agree on the
/// state hash every tick.
#[test]
fn two_runs_with_a_rebind_have_the_same_state() {
    let run = || {
        let mut r = rebind_scene();
        rebind(&mut r);
        let mut hashes = Vec::new();
        for _ in 0..60 {
            r.ecs.run_schedule();
            hashes.push(r.ecs.resource::<PhysicsWorld>().unwrap().state_hash());
        }
        hashes
    };
    assert_eq!(run(), run());
}

// ------------------------------------------------- PHYS-22: pushes out of level characters

#[test]
fn a_push_out_of_a_level_character_points_away_from_it_at_every_angle() {
    // PHYS-22: two pawns level with each other on flat ground. parry's general contact gave a
    // push up to 90° off and about 4 cm long whatever the overlap; the push is now along the
    // centre offset and clears the overlap (within the budget).
    for overlap in [0.01, 0.1] {
        for deg in (0..360).step_by(5) {
            let a = (deg as f32).to_radians();
            let from = Vec3::new(a.cos(), 0.0, a.sin());
            let r = pinch(&[Pusher { from, overlap }], &[], false);
            let away = -from;
            let p = r.character_push;
            assert!(
                p.normalize_or_zero().dot(away) > 0.9999,
                "{deg}°, overlap {overlap}: push {p:?}"
            );
            assert!(
                p.length() > overlap as f32,
                "{deg}°, overlap {overlap}: push {p:?}"
            );
            assert!(p.y.abs() < 1e-5, "{deg}°: {p:?}");
        }
    }
}

#[test]
fn with_the_capsule_pair_switch_off_pushes_are_parrys_rotated_ones() {
    // The pin proof's switch restores parry's general path, as main had it before PHYS-22: at
    // 0.1 m overlap most angles push off the centre offset or short of the overlap.
    let was = euc_physics::faults::set_capsule_pair_off(true);
    let mut off = 0;
    for deg in (0..360).step_by(5) {
        let a = (deg as f32).to_radians();
        let from = Vec3::new(a.cos(), 0.0, a.sin());
        let p = pinch(&[Pusher { from, overlap: 0.1 }], &[], false).character_push;
        if p.normalize_or_zero().dot(-from) < 0.9999 || p.length() < 0.1 {
            off += 1;
        }
    }
    euc_physics::faults::set_capsule_pair_off(was);
    assert!(off >= 20, "only {off} of 72 off with the switch");
}

#[test]
fn a_wall_takes_back_a_push_at_any_angle() {
    // ACHT-12's pinch with the pusher and the wall turned through 5° steps, now that pushes out
    // of a level character point away from it (PHYS-22): the push reported is what the capsule
    // kept, never more than the free push, and has no part across the push.
    for deg in (0..360).step_by(5) {
        let a = (deg as f32).to_radians();
        let from = Vec3::new(a.cos(), 0.0, a.sin());
        let free = pinch(&[Pusher { from, overlap: 0.1 }], &[], false);
        for gap in [0.02, 0.0, -0.05] {
            let r = pinch(
                &[Pusher { from, overlap: 0.1 }],
                &[Wall { normal: from, gap }],
                false,
            );
            let (got, moved) = (flat(r.character_push), flat(r.displacement));
            assert!(part_of(got, moved), "{deg}°, wall {gap}: {r:?}");
            assert!(
                got.length() <= free.character_push.length() + 1e-5,
                "{deg}°: {r:?}"
            );
            let across = got - (-from) * got.dot(-from);
            assert!(across.length() < 5e-3, "{deg}°, wall {gap}: {r:?}");
            assert!(got.dot(-from) >= -1e-5, "{deg}°: {r:?}");
            // Before PHYS-21 the wall was not resolved last and the push was all it moved.
            let old = as_before(true, false, || {
                pinch(
                    &[Pusher { from, overlap: 0.1 }],
                    &[Wall { normal: from, gap }],
                    false,
                )
            });
            let (got, moved) = (flat(old.character_push), flat(old.displacement));
            assert!(
                (got - moved).length() < 1e-4,
                "before, {deg}°, wall {gap}: {old:?}"
            );
        }
    }
}

#[test]
fn a_push_at_a_slant_into_a_wall_reports_the_slide_along_it_from_any_side() {
    // The slanted-wall case with the pusher turned off the axis: the slide along the wall is
    // reported, never back towards the pusher.
    for deg in [13.0f32, 77.0, 151.0, 229.0, 304.0] {
        let a = deg.to_radians();
        let from = Vec3::new(a.cos(), 0.0, a.sin());
        let side = Vec3::new(-from.z, 0.0, from.x);
        for slant in [0.22f32, 1.0, 0.75] {
            let normal = (from + side * slant).normalize_or_zero();
            let r = pinch(
                &[Pusher { from, overlap: 0.1 }],
                &[Wall { normal, gap: 0.0 }],
                false,
            );
            let (got, moved) = (flat(r.character_push), flat(r.displacement));
            assert!(part_of(got, moved), "{deg}°, {slant}: {r:?}");
            assert!(got.dot(side) > 0.01, "the slide is reported, {deg}°: {r:?}");
            assert!(got.dot(-from) >= -2.5e-3, "{deg}°: {r:?}");
            let old = as_before(true, false, || {
                pinch(
                    &[Pusher { from, overlap: 0.1 }],
                    &[Wall { normal, gap: 0.0 }],
                    false,
                )
            });
            let (got, moved) = (flat(old.character_push), flat(old.displacement));
            assert!(
                (got - moved).length() < 1e-4,
                "before, {deg}°, {slant}: {old:?}"
            );
            assert!(got.dot(-from) >= -1e-5, "before, {deg}°: {old:?}");
        }
    }
}

#[test]
fn stacked_characters_are_pushed_apart_sideways() {
    // PHYS-22, C4: two characters in the same spot are pushed apart along +X and -X by body
    // order, never up through each other.
    let mut world = character_world();
    let shape = CharacterShape::default();
    let centre = f64::from(shape.center_height());
    let other = world
        .create_body(&BodyDesc::kinematic(wp(0.0, centre, 0.0)))
        .unwrap();
    world
        .attach_collider(
            other,
            &ColliderDesc {
                character: true,
                ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
            },
        )
        .unwrap();
    let q = world.query();
    let push = |own: Option<BodyHandle>| {
        let mut filter = QueryFilter::default();
        if let Some(own) = own {
            filter = filter.exclude_body(own);
        }
        move_and_slide(
            &q,
            &shape,
            wp(0.0, 0.0, 0.0),
            Vec3::ZERO,
            &MoveSettings::default(),
            &filter,
        )
        .character_push
    };
    let lower = BodyHandle::from_bits(0);
    let higher = BodyHandle::from_bits(u64::MAX);
    for (own, sign) in [(None, 1.0f32), (Some(lower), 1.0), (Some(higher), -1.0)] {
        let p = push(own);
        assert!(p.x * sign > 0.1, "{own:?}: {p:?}");
        assert!(p.y.abs() < 1e-6 && p.z.abs() < 1e-6, "{own:?}: {p:?}");
    }
}

#[test]
fn a_capsule_swept_into_a_level_character_stops_at_the_right_place() {
    // PHYS-22, C3: parry's general sweep of two level capsules missed or stopped up to 3 mm off.
    // Swept along 5° steps past a character at sideways offsets, the sweep stops where the two
    // centres are two radii apart, with the normal between them.
    // No floor: the sweep meets only the character.
    let mut world = PhysicsWorld::new(desc()).unwrap();
    let shape = CharacterShape::default();
    let centre = f64::from(shape.center_height());
    let body = world
        .create_body(&BodyDesc::kinematic(wp(0.0, centre, 0.0)))
        .unwrap();
    world
        .attach_collider(
            body,
            &ColliderDesc {
                character: true,
                ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
            },
        )
        .unwrap();
    let q = world.query();
    let filter = QueryFilter::default();
    let reach = 2.0 * shape.radius;
    for deg in (0..360).step_by(5) {
        for side in [0.0f32, 0.2, -0.45, 0.6] {
            let a = (deg as f32).to_radians();
            let u = Vec3::new(a.cos(), 0.0, a.sin());
            let perp = Vec3::new(-u.z, 0.0, u.x);
            let start = -u * 1.5 + perp * side;
            let from = wp(f64::from(start.x), centre, f64::from(start.z));
            let hit = q
                .sweep(
                    &ShapeRef::capsule(shape.half_height, shape.radius),
                    from,
                    Quat::IDENTITY,
                    u,
                    3.0,
                    &filter,
                )
                .unwrap_or_else(|| panic!("{deg}°, {side}: missed"));
            let along = start.dot(u);
            let toi = -along - (reach * reach - side * side).sqrt();
            assert!(
                (hit.distance - toi).abs() < 1e-4,
                "{deg}°, {side}: {} vs {toi}",
                hit.distance
            );
            let end = start + u * hit.distance;
            assert!(
                hit.normal.dot(flat(end).normalize_or_zero()) > 0.9999,
                "{deg}°: {hit:?}"
            );
        }
    }
}

#[test]
fn a_yawed_character_pushes_the_same_as_an_unturned_one() {
    // A pawn's capsule turned to face its walk is still upright, so its push is measured the
    // same way (PHYS-22, C1): no test of the rotation sends it back to parry's general path.
    let shape = CharacterShape::default();
    let (r, centre) = (f64::from(shape.radius), f64::from(shape.center_height()));
    for yaw in [
        0.0f32,
        0.52,
        std::f32::consts::FRAC_PI_2,
        std::f32::consts::PI,
        -2.2,
    ] {
        for deg in (0..360).step_by(15) {
            let mut world = character_world();
            let a = (deg as f32).to_radians();
            let from = Vec3::new(a.cos(), 0.0, a.sin());
            let at = 2.0 * r - 0.1;
            let body = world
                .create_body(&BodyDesc {
                    rotation: Quat::from_axis_angle(Vec3::UP, yaw),
                    ..BodyDesc::kinematic(wp(
                        f64::from(from.x) * at,
                        centre,
                        f64::from(from.z) * at,
                    ))
                })
                .unwrap();
            world
                .attach_collider(
                    body,
                    &ColliderDesc {
                        character: true,
                        ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
                    },
                )
                .unwrap();
            let q = world.query();
            let p = move_and_slide(
                &q,
                &shape,
                wp(0.0, 0.0, 0.0),
                Vec3::ZERO,
                &MoveSettings::default(),
                &QueryFilter::default(),
            )
            .character_push;
            assert!(
                p.normalize_or_zero().dot(-from) > 0.9999 && p.length() > 0.1,
                "yaw {yaw}, {deg}°: {p:?}"
            );
        }
    }
}

// ------------------------------------------------- PHYS-21: static contacts resolve last

/// How far a capsule that moved by `displacement` from the pinch's origin is inside `wall`.
fn inside(displacement: Vec3, wall: &Wall) -> f32 {
    flat(displacement).dot(-wall.normal.normalize_or_zero()) - wall.gap as f32
}

/// Pinches with one pusher and one wall: every 15°, four overlaps, three slants of the wall off
/// the pusher's line, touching and 2 cm into the capsule.
fn pinches() -> Vec<(Pusher, Wall)> {
    let mut out = Vec::new();
    for deg in (0..360).step_by(15) {
        for overlap in [0.05, 0.1, 0.2, 0.3] {
            for slant in [0.0f32, 0.3, 0.6] {
                for gap in [0.0, -0.02] {
                    let a = (deg as f32).to_radians();
                    let from = Vec3::new(a.cos(), 0.0, a.sin());
                    let side = Vec3::new(-from.z, 0.0, from.x);
                    let normal = (from + side * slant).normalize_or_zero();
                    out.push((Pusher { from, overlap }, Wall { normal, gap }));
                }
            }
        }
    }
    out
}

#[test]
fn a_capsule_pressed_into_a_wall_by_a_character_ends_outside_it() {
    // PHYS-21: the depenetration went back and forth between the character and the wall and
    // could end on the push out of the character, inside the wall (ACHT-12's second variant).
    // Statics now resolve last: it ends outside the wall within 1 mm, still overlapping the
    // character. Before (the switch), 432 of these 576 pinches ended more than 1 mm inside, up
    // to 27 cm.
    let mut before = 0;
    for (pusher, wall) in pinches() {
        let r = pinch(&[Pusher { ..pusher }], &[Wall { ..wall }], false);
        assert!(inside(r.displacement, &wall) <= 1e-3, "{r:?}");
        let was = euc_physics::faults::set_static_last_off(true);
        let old = pinch(&[pusher], &[Wall { ..wall }], false);
        euc_physics::faults::set_static_last_off(was);
        if inside(old.displacement, &wall) > 1e-3 {
            before += 1;
        }
    }
    assert!(before > 400, "only {before} ended inside before");
}

/// A capsule at `from` with only `walls` around it, moved by nothing.
fn after(from: WorldPos, walls: &[Wall]) -> MoveResult {
    let mut world = character_world();
    let shape = CharacterShape::default();
    let (r, hh) = (f64::from(shape.radius), f64::from(shape.half_height));
    let centre = f64::from(shape.center_height());
    for w in walls {
        let n = w.normal.normalize_or_zero();
        let reach = r + hh * f64::from(n.y.abs()) + w.gap + 0.5;
        let b = world
            .create_body(&BodyDesc {
                rotation: face_to(n),
                ..BodyDesc::fixed(wp(
                    -f64::from(n.x) * reach,
                    centre - f64::from(n.y) * reach,
                    -f64::from(n.z) * reach,
                ))
            })
            .unwrap();
        world
            .attach_collider(
                b,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 2.0, 2.0))),
            )
            .unwrap();
    }
    let q = world.query();
    move_and_slide(
        &q,
        &shape,
        from,
        Vec3::ZERO,
        &MoveSettings::default(),
        &QueryFilter::default(),
    )
}

#[test]
fn the_step_after_a_pinch_has_no_push_out_of_the_wall() {
    // The pusher gone, the next step finds the capsule outside the wall: nothing moves it, so
    // nothing reads as the pawn's own motion.
    for (pusher, wall) in pinches().into_iter().step_by(7) {
        let r = pinch(&[pusher], &[Wall { ..wall }], false);
        let next = after(r.position, &[wall]);
        assert!(flat(next.displacement).length() < 1e-3, "{next:?}");
    }
}

#[test]
fn a_wall_thinner_than_the_radius_is_never_tunnelled() {
    // A 10 cm wall and a character overlapping by up to 30 cm: the capsule never ends past the
    // wall's middle.
    let shape = CharacterShape::default();
    let (r, centre) = (f64::from(shape.radius), f64::from(shape.center_height()));
    for overlap in [0.1, 0.2, 0.3] {
        for gap in [0.0, -0.04] {
            let mut world = character_world();
            let at = 2.0 * r - overlap;
            let pusher = world
                .create_body(&BodyDesc::kinematic(wp(-at, centre, 0.0)))
                .unwrap();
            world
                .attach_collider(
                    pusher,
                    &ColliderDesc {
                        character: true,
                        ..ColliderDesc::new(ShapeRef::capsule(shape.half_height, shape.radius))
                    },
                )
                .unwrap();
            let face = r + gap;
            let wall = world
                .create_body(&BodyDesc::fixed(wp(face + 0.05, centre, 0.0)))
                .unwrap();
            world
                .attach_collider(
                    wall,
                    &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.05, 2.0, 2.0))),
                )
                .unwrap();
            let q = world.query();
            let m = move_and_slide(
                &q,
                &shape,
                wp(0.0, 0.0, 0.0),
                Vec3::ZERO,
                &MoveSettings::default(),
                &QueryFilter::default(),
            );
            assert!(
                m.position.0.x < face + 0.05 - r * 0.5,
                "{overlap}, {gap}: {m:?}"
            );
        }
    }
}

#[test]
fn a_narrow_static_pinch_is_bounded_and_the_same_every_time() {
    // Two walls closer than the capsule is wide, and a character: the capsule ends at a finite
    // place within the depenetration's budget, bit for bit the same whichever order the
    // colliders were added in.
    let shape = CharacterShape::default();
    let budget = shape.radius + 2.0 * shape.skin;
    // Unequal overlaps, so the deepest wall is the same whichever was added first; with two
    // equally deep walls the tie goes by collider handle, which is the order they were added.
    for (gap, other) in [(-0.02, -0.05), (-0.08, -0.03)] {
        let walls = || {
            [
                Wall {
                    normal: Vec3::new(-1.0, 0.0, 0.0),
                    gap,
                },
                Wall {
                    normal: Vec3::new(1.0, 0.0, 0.0),
                    gap: other,
                },
            ]
        };
        let a = pinch(
            &[Pusher {
                from: Vec3::new(0.0, 0.0, 1.0),
                overlap: 0.2,
            }],
            &walls(),
            false,
        );
        let b = pinch(
            &[Pusher {
                from: Vec3::new(0.0, 0.0, 1.0),
                overlap: 0.2,
            }],
            &walls(),
            true,
        );
        assert!(
            a.displacement.x.is_finite()
                && a.displacement.y.is_finite()
                && a.displacement.z.is_finite(),
            "{a:?}"
        );
        assert!(
            flat(a.displacement).length() <= 2.0 * budget + 1e-4,
            "{a:?}"
        );
        assert_eq!(a.position, b.position);
        assert_eq!(a.character_push, b.character_push);
    }
}

#[test]
fn pinches_end_in_the_same_place_whichever_order_colliders_were_added() {
    for (pusher, wall) in pinches().into_iter().step_by(5) {
        let a = pinch(&[Pusher { ..pusher }], &[Wall { ..wall }], false);
        let b = pinch(&[pusher], &[wall], true);
        assert_eq!(a.position, b.position, "{a:?} {b:?}");
    }
}

#[test]
fn an_open_field_makes_no_extra_contact_query() {
    // The second pass runs only after a push out of a character or mover, or a first pass that
    // used all its iterations: walking on open ground queries as before. A pinch makes at most
    // four more.
    let world = character_world();
    let q = world.query();
    let shape = CharacterShape::default();
    let count = |off: bool, q: &SceneQuery, step: Vec3| {
        let was = euc_physics::faults::set_static_last_off(off);
        let before = euc_physics::faults::contact_queries();
        move_and_slide(
            q,
            &shape,
            wp(0.0, 0.0, 0.0),
            step,
            &MoveSettings::default(),
            &QueryFilter::default(),
        );
        euc_physics::faults::set_static_last_off(was);
        euc_physics::faults::contact_queries() - before
    };
    for step in [
        Vec3::ZERO,
        Vec3::new(0.07, 0.0, 0.0),
        Vec3::new(0.05, -0.01, 0.03),
    ] {
        assert_eq!(count(false, &q, step), count(true, &q, step), "{step:?}");
    }
    let mut pinched = character_world();
    let s = CharacterShape::default();
    let centre = f64::from(s.center_height());
    let p = pinched
        .create_body(&BodyDesc::kinematic(wp(-0.6, centre, 0.0)))
        .unwrap();
    pinched
        .attach_collider(
            p,
            &ColliderDesc {
                character: true,
                ..ColliderDesc::new(ShapeRef::capsule(s.half_height, s.radius))
            },
        )
        .unwrap();
    let w = pinched
        .create_body(&BodyDesc::fixed(wp(0.35 + 0.5, centre, 0.0)))
        .unwrap();
    pinched
        .attach_collider(
            w,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 2.0, 2.0))),
        )
        .unwrap();
    let pq = pinched.query();
    let (new, old) = (count(false, &pq, Vec3::ZERO), count(true, &pq, Vec3::ZERO));
    assert!(new > old && new <= old + 4, "{old} before, {new} now");
}

#[test]
fn the_second_pass_takes_back_no_more_than_the_first_pushed() {
    // A character overlapping by 0.6 m and a wall 0.3 m into the capsule from the other side:
    // the first pass spends its whole budget on the push out of the character, deeper into the
    // wall. The second pass's budget is what that push moved (and nothing was left), so it can
    // take the capsule back to where it started but no further towards the character: a deep
    // overlap clears over ticks, not in one jump.
    let r = pinch(&[west(0.6)], &[east_wall(-0.3)], false);
    assert!(r.displacement.x >= -1e-3, "{r:?}");
    assert!(r.displacement.x <= 1e-3, "{r:?}");
}

#[test]
fn a_wedge_pinch_is_resolved_deepest_wall_first() {
    // Two walls 50° apart, one 4 cm and one 1 cm into the capsule, and a character pushing into
    // the wedge. Pushing out of the deeper wall first ends where it is pinned; the shallower
    // first ends elsewhere (the second pass's order, PHYS-21).
    let a = 25f32.to_radians();
    let walls = || {
        [
            Wall {
                normal: Vec3::new(-a.cos(), 0.0, a.sin()),
                gap: -0.04,
            },
            Wall {
                normal: Vec3::new(-a.cos(), 0.0, -a.sin()),
                gap: -0.01,
            },
        ]
    };
    let r = pinch(&[west(0.15)], &walls(), false);
    for w in walls() {
        assert!(inside(r.displacement, &w) <= 1e-3, "{r:?}");
    }
    // The pin moved twice with PHYS-24, each move kept under its own switch: the capsule's
    // contact with each wall now comes from its core segment (5.4e-7 m in x, 3.0e-6 m in z),
    // then each wall is clipped to a box round the segment (`clip`, 2.2e-8 m in x and 7.5e-8 m
    // in z).
    let p = r.position.0;
    assert_eq!(
        (p.x, p.z),
        (-0.06547234952449799, 0.06941983103752136),
        "{r:?}"
    );
    let was = euc_physics::faults::set_cuboid_clip_off(true);
    let unclipped = pinch(&[west(0.15)], &walls(), false);
    euc_physics::faults::set_cuboid_clip_off(was);
    let p = unclipped.position.0;
    assert_eq!(
        (p.x, p.z),
        (-0.06547237187623978, 0.06941990554332733),
        "{unclipped:?}"
    );
    let was = euc_physics::faults::set_core_query_off(true);
    let old = pinch(&[west(0.15)], &walls(), false);
    euc_physics::faults::set_core_query_off(was);
    let p = old.position.0;
    assert_eq!(
        (p.x, p.z),
        (-0.0654718354344368, 0.06941688060760498),
        "{old:?}"
    );
}

#[test]
fn a_pinch_through_move_and_slide_never_credits_the_walls_pop_out_of_its_skin() {
    // ACHT-12's per-wall rule through the path the server runs (`depenetrate`'s `credit`), not
    // `kept_character_push` alone (review of PR #437, F2). Every pinch with the wall slanted off
    // the pusher's line: the push reported never points out of the wall it was pressed into.
    // The merged rule (`EUC_PHYSICS_BEFORE=credit`, `set_wall_credit_off`) credits the wall's
    // pop out to its skin there, up to 4 cm out of the wall.
    let mut slanted = 0;
    for (pusher, wall) in pinches() {
        let n = wall.normal.normalize_or_zero();
        if n.dot(pusher.from.normalize_or_zero()) > 0.9999 {
            continue;
        }
        slanted += 1;
        let r = pinch(&[Pusher { ..pusher }], &[Wall { ..wall }], false);
        let out = r.character_push.dot(n);
        assert!(
            out <= 1e-4,
            "{out} m out of the wall: from {:?}, overlap {}, wall {n:?}, gap {}: {r:?}",
            pusher.from,
            pusher.overlap,
            wall.gap
        );
    }
    assert_eq!(slanted, 384);
}

#[test]
fn the_merged_credit_rule_changes_the_push_reported_and_never_the_position() {
    // R102 of `reviews/phys25-prb-measurement-plan-review.md`: the credit rule only reports,
    // so ACHT-12's mutation "the capsule moved by the difference" (K9) is caught by equality.
    // Over the 384 slanted pinches through `move_and_slide` with the mover on, the merged rule
    // (`set_wall_credit_off`) ends every pinch bit for bit where the per-wall rule does, and
    // credits a different push in each of them, so the switch has something to change; in
    // every pinch the rule's pass found the wall opposing the push (R107).
    let was_mover = euc_physics::faults::set_mover_off(false);
    let (mut slanted, mut differ) = (0, 0);
    for (pusher, wall) in pinches() {
        let n = wall.normal.normalize_or_zero();
        if n.dot(pusher.from.normalize_or_zero()) > 0.9999 {
            continue;
        }
        slanted += 1;
        let _ = euc_physics::faults::take_credit_opposed();
        let now = pinch(&[Pusher { ..pusher }], &[Wall { ..wall }], false);
        let (opposed, _) = euc_physics::faults::take_credit_opposed();
        assert!(opposed > 0, "no wall opposed the push: {now:?}");
        let was = euc_physics::faults::set_wall_credit_off(true);
        let merged = pinch(&[pusher], &[wall], false);
        euc_physics::faults::set_wall_credit_off(was);
        assert_eq!(now.position, merged.position, "{now:?} {merged:?}");
        if now.character_push != merged.character_push {
            differ += 1;
        }
    }
    euc_physics::faults::set_mover_off(was_mover);
    assert_eq!(slanted, 384);
    assert_eq!(differ, 384);
}

#[test]
fn the_pushes_a_move_reports_are_its_depenetrations_own_bit_for_bit() {
    // R140 of `reviews/phys25-prb-measurement-plan-review.md`: `MoveResult` reports the
    // depenetration's pushes out of static bodies (walkable and steep apart) and its raw push out
    // of characters. Over ACHT-12's pinches through `move_and_slide` with the mover on (the 576
    // of the sweep, a wall taking back a push, two pushers), each report equals the sum of the
    // depenetration's own pushes in its own order, bit for bit, and its raw push.
    let was = euc_physics::faults::set_mover_off(false);
    let mut cases: Vec<(Vec<Pusher>, Vec<Wall>)> = pinches()
        .into_iter()
        .map(|(p, w)| (vec![p], vec![w]))
        .collect();
    cases.push((vec![west(0.6)], vec![east_wall(-0.3)]));
    cases.push((
        vec![
            west(0.1),
            Pusher {
                from: Vec3::new(1.0, 0.0, 0.0),
                overlap: 0.1,
            },
        ],
        vec![east_wall(-0.02)],
    ));
    let (mut steep_seen, mut raw_seen) = (0, 0);
    let n = cases.len();
    for (pushers, walls) in cases {
        let _ = euc_physics::faults::take_depenetration();
        let r = pinch(&pushers, &walls, false);
        let (statics, raw) =
            euc_physics::faults::take_depenetration().expect("the move depenetrated");
        let (mut walkable, mut steep) = (Vec3::ZERO, Vec3::ZERO);
        for (normal, amount, is_steep) in &statics {
            if *is_steep {
                steep += *normal * *amount;
            } else {
                walkable += *normal * *amount;
            }
        }
        let bits = |v: Vec3| [v.x, v.y, v.z].map(f32::to_bits);
        assert_eq!(bits(r.static_push), bits(walkable), "{statics:?} {r:?}");
        assert_eq!(bits(r.steep_static_push), bits(steep), "{statics:?} {r:?}");
        assert_eq!(bits(r.raw_character_push), bits(raw), "{r:?}");
        steep_seen += usize::from(steep != Vec3::ZERO);
        raw_seen += usize::from(raw != Vec3::ZERO);
    }
    euc_physics::faults::set_mover_off(was);
    assert_eq!(n, 578);
    // The equality has something to compare: walls pop the capsule and characters push it.
    assert!(
        steep_seen > 500 && raw_seen > 500,
        "{steep_seen} {raw_seen}"
    );
}

/// The pruned walk `raycast` takes (BEH-23) gives the hit the full walk gives: the first of
/// every hit along the ray, nearest first with ties to the lower collider, as `raycast_all`
/// returns them. Scenes sit from the physics origin out to 3.9 km, near the region's 4,096 m
/// limit (a body farther out is refused), at offsets that are not round, so a box's faces round
/// in space by thousands of times what they do near the origin. Each has a grid of boxes sharing
/// faces; walls with odd half extents, each with a dynamic copy and a second static one; and
/// rotated boxes, spheres and capsules, every fifth shape coincident with a copy in the other
/// (static or dynamic) tree and a third static one, so hits tie exactly. Rays run along the
/// grid's shared faces, at its edges and corners, short from inside shapes (distance 0), into a
/// wall at a shallow angle from a few mm beside it (which magnifies a face's rounding in the
/// entry distance by 1 / the face's axis of the direction), and at random. With the margin on
/// the distance alone instead of on the box, or the margin's 4e-6 cut to 4e-8, it fails.
/// `EUC_RAY_SOAK=<n>` casts n times the rays.
#[test]
fn the_pruned_ray_walk_is_the_full_walk() {
    let soak: usize = std::env::var("EUC_RAY_SOAK")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let mut rng = euc_math::Rng::stream(0xbe23, euc_math::StreamId(2));
    let mut range = move |a: f32, b: f32| a + (b - a) * rng.f32();
    let (mut rays, mut hits, mut ties, mut at_zero, mut shallow_ties) = (0, 0, 0, 0, 0);
    for offset in [0.0, 37.31, 300.77, 990.13, 2_500.29, 3_000.53, 4_000.61_f64] {
        let mut world = PhysicsWorld::new(desc()).unwrap();
        let at = |x: f32, y: f32, z: f32| {
            wp(
                0.8 * offset + f64::from(x),
                0.1 * offset + f64::from(y),
                -0.55 * offset + f64::from(z),
            )
        };
        // A 4 x 2 x 2 grid of unit boxes sharing faces, from (0, 0, 0) to (4, 2, 2).
        for i in 0..16 {
            let (x, y, z) = ((i % 4) as f32, ((i / 4) % 2) as f32, (i / 8) as f32);
            add_box(
                &mut world,
                BodyKind::Static,
                at(x + 0.5, y + 0.5, z + 0.5),
                Vec3::new(0.5, 0.5, 0.5),
                None,
            );
            if i % 2 == 0 {
                // Its copy in the dynamic tree: a hit on its face, where the box's entry
                // distance is the hit's, ties the original's exactly.
                add_box(
                    &mut world,
                    BodyKind::Dynamic,
                    at(x + 0.5, y + 0.5, z + 0.5),
                    Vec3::new(0.5, 0.5, 0.5),
                    None,
                );
            }
        }
        // Walls with odd half extents, each with a copy in the dynamic tree: their faces are
        // rounded in space (the centre plus or minus a half extent), which a ray entering at a
        // shallow angle magnifies in its entry distance.
        let walls: Vec<(Vec3, Vec3)> = (0..6)
            .map(|i| {
                let c = Vec3::new(-6.0 + 3.1 * i as f32, range(-2.0, 4.0), range(-6.0, 8.0));
                (
                    c,
                    Vec3::new(range(0.05, 1.3), range(0.3, 2.1), range(0.05, 1.7)),
                )
            })
            .collect();
        for &(c, h) in &walls {
            for k in [BodyKind::Static, BodyKind::Dynamic, BodyKind::Static] {
                add_box(&mut world, k, at(c.x, c.y, c.z), h, None);
            }
        }
        for i in 0..60 {
            let shape = match i % 3 {
                0 => ShapeRef::sphere(range(0.2, 1.2)),
                1 => ShapeRef::capsule(range(0.2, 1.0), range(0.1, 0.6)),
                _ => ShapeRef::cuboid(Vec3::new(range(0.1, 1.2), range(0.1, 1.2), range(0.1, 1.2))),
            };
            let axis = Vec3::new(range(-1.0, 1.0), range(-1.0, 1.0), range(-1.0, 1.0));
            let rotation = if i % 2 == 0 && axis.length() > 0.1 {
                Quat::from_axis_angle(axis.normalize_or_zero(), range(0.0, 3.0))
            } else {
                Quat::IDENTITY
            };
            let pos = at(range(-8.0, 12.0), range(-4.0, 6.0), range(-8.0, 10.0));
            let kind = if i % 4 == 0 {
                BodyKind::Dynamic
            } else {
                BodyKind::Static
            };
            let copies: &[BodyKind] = if i % 5 == 0 {
                let other = if kind == BodyKind::Static {
                    BodyKind::Dynamic
                } else {
                    BodyKind::Static
                };
                &[kind, other, BodyKind::Static]
            } else {
                &[kind]
            };
            for &k in copies {
                let body = world
                    .create_body(&BodyDesc {
                        rotation,
                        gravity_scale: 0.0,
                        ..BodyDesc::new(k, pos)
                    })
                    .unwrap();
                world
                    .attach_collider(body, &ColliderDesc::new(shape.clone()))
                    .unwrap();
            }
        }
        let q = world.query();
        let mut all = Vec::new();
        for n in 0..20_000 * soak {
            let ray = match n % 5 {
                // Along a shared face plane of the grid.
                0 => {
                    let y = [0.0, 1.0, 2.0][n % 3];
                    let from = at(range(-3.0, 7.0), y, range(-3.0, 5.0));
                    let dir = Vec3::new(range(-1.0, 1.0), 0.0, range(-1.0, 1.0));
                    Ray::new(from, dir, range(1.0, 20.0))
                }
                // At one of the grid's edges or corners.
                1 => {
                    let target =
                        Vec3::new((n % 5) as f32, ((n / 5) % 3) as f32, ((n / 15) % 3) as f32);
                    let from = Vec3::new(range(-6.0, 10.0), range(-4.0, 6.0), range(-6.0, 8.0));
                    Ray::new(at(from.x, from.y, from.z), target - from, 30.0)
                }
                // Short, often starting inside a shape.
                2 => {
                    let from = at(range(-8.0, 12.0), range(-4.0, 6.0), range(-8.0, 10.0));
                    let dir = Vec3::new(range(-1.0, 1.0), range(-1.0, 1.0), range(-1.0, 1.0));
                    Ray::new(from, dir, range(0.0, 1.0))
                }
                // Starting a few mm outside a wall's face and entering it at a shallow angle (the
                // face's axis 1e-3 to 0.3 of the direction), as an eye ray running along a wall
                // does.
                3 => {
                    let (c, h) = walls[(n / 5) % walls.len()];
                    let axis = (n / 30) % 3;
                    let side = if (n / 90) % 2 == 0 { 1.0 } else { -1.0 };
                    let (c, h) = ([c.x, c.y, c.z], [h.x, h.y, h.z]);
                    let mut from = [0.0; 3];
                    let mut dir = [0.0; 3];
                    for k in 0..3 {
                        from[k] = c[k] + h[k] * range(-1.2, 1.2);
                        dir[k] = range(-1.0, 1.0);
                    }
                    from[axis] = c[axis] - side * (h[axis] + range(0.0005, 0.005));
                    dir[axis] = 0.0;
                    let across = Vec3::new(dir[0], dir[1], dir[2]).length().max(1e-3);
                    dir[axis] = side * across * 10f32.powf(range(-3.0, -0.5));
                    Ray::new(
                        at(from[0], from[1], from[2]),
                        Vec3::new(dir[0], dir[1], dir[2]),
                        range(1.0, 20.0),
                    )
                }
                _ => {
                    let from = at(range(-12.0, 16.0), range(-6.0, 8.0), range(-12.0, 14.0));
                    let dir = Vec3::new(range(-1.0, 1.0), range(-1.0, 1.0), range(-1.0, 1.0));
                    Ray::new(from, dir, range(1.0, 40.0))
                }
            };
            q.raycast_all(&ray, &QueryFilter::default(), &mut all);
            let best = q.raycast(&ray, &QueryFilter::default());
            assert_eq!(best, all.first().copied(), "{offset} m out: {ray:?}");
            rays += 1;
            if let Some(b) = best {
                hits += 1;
                at_zero += usize::from(b.distance == 0.0);
                let tie = all.get(1).is_some_and(|h| h.distance == b.distance);
                ties += usize::from(tie);
                shallow_ties += usize::from(tie && n % 5 == 3);
            }
        }
    }
    // The cases the test is for happen often enough to mean something.
    println!(
        "{rays} rays, {hits} hits, {ties} exact ties ({shallow_ties} entering a wall at a shallow angle), {at_zero} at distance 0"
    );
    assert!(hits * 3 > rays, "{hits} of {rays} rays hit something");
    assert!(ties * 10 > hits, "{ties} of {hits} hits tie exactly");
    assert!(
        shallow_ties * 50 > rays / 5,
        "{shallow_ties} shallow rays tie on a wall"
    );
    assert!(
        at_zero * 20 > hits,
        "{at_zero} of {hits} hits are at distance 0"
    );
}

/// What `body_motion` says a push does is what the push does, at any point and along any axis.
#[test]
fn body_motion_foretells_a_push() {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        gravity: Vec3::ZERO,
        ..desc()
    })
    .unwrap();
    let jobs = JobSystem::new(0);
    let half = Vec3::new(1.2, 0.3, 2.4);
    let place = wp(40.0, 5.0, -7.0);
    let (body, _) = add_box(&mut world, BodyKind::Dynamic, place, half, None);
    let (fixed, _) = add_box(&mut world, BodyKind::Static, wp(0.0, 0.0, 0.0), half, None);
    assert_eq!(world.body_motion(fixed), None);
    world
        .set_velocity(body, Vec3::new(1.0, -2.0, 0.5), Vec3::new(0.7, 0.2, -1.1))
        .unwrap();
    for (at, along) in [
        (Vec3::new(1.0, 0.3, -2.0), Vec3::Y),
        (Vec3::new(-0.5, -0.2, 1.5), Vec3::X),
        (Vec3::new(0.3, 0.1, 0.4), Vec3::new(0.6, 0.0, -0.8)),
    ] {
        // Turned a little further each time.
        for _ in 0..7 {
            world.step(&jobs, 1.0 / 60.0);
        }
        let before = world.body_motion(body).unwrap();
        assert_eq!(
            Some((before.linear, before.angular)),
            world.body_velocity(body)
        );
        let point = before.centre_of_mass.offset(at);
        let yields = before.yields_at(point, along);
        assert!(yields > 1.0 / world.mass(body).unwrap(), "{yields}");
        world.apply_impulse(body, along * 900.0, point).unwrap();
        let after = world.body_motion(body).unwrap();
        let gained = (after.velocity_at(point) - before.velocity_at(point)).dot(along);
        let off = (gained - 900.0 * yields).abs();
        assert!(off < 1e-3 * gained.abs() + 1e-5, "{gained}, {off} off");
    }
}
