//! `PhysicsWorld::step_subset` (PHYS-18): one tick in which only listed dynamic bodies move,
//! against statics, kinematic bodies at their targets and the other dynamic bodies held as
//! kinematic proxies. Each test is named for the condition it checks (S1 to S8).

use euc_ecs::{Entity, World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::measure;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn dist(a: WorldPos, b: WorldPos) -> f64 {
    let (a, b) = (a.0, b.0);
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

const DT: f64 = 1.0 / 60.0;

struct Scene {
    world: PhysicsWorld,
    floor_e: Entity,
    /// The predicted body: a ball dropping onto the floor away from everything else.
    ball: BodyHandle,
    ball_e: Entity,
    /// A kinematic pawn, and a static sensor in its way along +x.
    pawn: BodyHandle,
    pawn_e: Entity,
    gate_e: Entity,
    /// Three boxes stacked on the floor, kept awake.
    pile: Vec<BodyHandle>,
    pile_e: Vec<Entity>,
    /// Boxes far away that settle and sleep.
    sleepers: Vec<BodyHandle>,
}

fn add(world: &mut PhysicsWorld, body: BodyDesc, collider: ColliderDesc) -> BodyHandle {
    let b = world.create_body(&body).unwrap();
    world.attach_collider(b, &collider).unwrap();
    b
}

fn cube(half: f32) -> ColliderDesc {
    ColliderDesc::new(ShapeRef::cuboid(Vec3::new(half, half, half)))
}

/// The scene, with `pile_sleeps` choosing whether the pile may sleep.
fn scene_with(pile_sleeps: bool) -> Scene {
    let mut ecs = World::new(WorldDesc::default());
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let floor_e = ecs.spawn();
    add(
        &mut world,
        BodyDesc {
            entity: Some(floor_e),
            ..BodyDesc::fixed(wp(0.0, -0.5, 0.0))
        },
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0))),
    );
    // A sensor around the bottom box of the pile.
    let sensor_e = ecs.spawn();
    add(
        &mut world,
        BodyDesc {
            entity: Some(sensor_e),
            ..BodyDesc::fixed(wp(0.0, 0.5, 0.0))
        },
        ColliderDesc {
            sensor: true,
            ..ColliderDesc::new(ShapeRef::sphere(1.0))
        },
    );
    let mut pile = Vec::new();
    let mut pile_e = Vec::new();
    for i in 0..3 {
        let e = ecs.spawn();
        pile.push(add(
            &mut world,
            BodyDesc {
                entity: Some(e),
                can_sleep: pile_sleeps,
                ..BodyDesc::dynamic(wp(0.0, 0.5 + f64::from(i), 0.0))
            },
            cube(0.5),
        ));
        pile_e.push(e);
    }
    let sleepers = (0..4)
        .map(|i| {
            let e = ecs.spawn();
            add(
                &mut world,
                BodyDesc {
                    entity: Some(e),
                    ..BodyDesc::dynamic(wp(30.0 + 3.0 * f64::from(i), 0.5, 20.0))
                },
                cube(0.5),
            )
        })
        .collect();
    let gate_e = ecs.spawn();
    add(
        &mut world,
        BodyDesc {
            entity: Some(gate_e),
            ..BodyDesc::fixed(wp(-4.5, 0.5, 0.0))
        },
        ColliderDesc {
            sensor: true,
            ..ColliderDesc::new(ShapeRef::sphere(0.3))
        },
    );
    let pawn_e = ecs.spawn();
    let pawn = add(
        &mut world,
        BodyDesc {
            entity: Some(pawn_e),
            ..BodyDesc::kinematic(wp(-6.0, 0.5, 0.0))
        },
        cube(0.4),
    );
    let ball_e = ecs.spawn();
    let ball = add(
        &mut world,
        BodyDesc {
            entity: Some(ball_e),
            ..BodyDesc::dynamic(wp(8.0, 3.0, 0.0))
        },
        ColliderDesc::new(ShapeRef::sphere(0.3)),
    );
    Scene {
        world,
        floor_e,
        ball,
        ball_e,
        pawn,
        pawn_e,
        gate_e,
        pile,
        pile_e,
        sleepers,
    }
}

/// Settled: the pile resting in contact, the sleepers asleep, the ball still high.
fn settled(pile_sleeps: bool) -> Scene {
    let jobs = JobSystem::new(0);
    let mut s = scene_with(pile_sleeps);
    let ball = s.world.body_pose(s.ball).unwrap();
    for _ in 0..240 {
        s.world.step(&jobs, DT);
        // Hold the ball up until the scene has settled.
        s.world.teleport_body(s.ball, ball.0, ball.1).unwrap();
    }
    for b in &s.sleepers {
        assert!(states(&s.world, &[*b])[0].sleeping, "sleepers sleep");
    }
    s
}

/// The entities an event names.
fn entities(e: &CollisionEvent) -> Vec<Entity> {
    match *e {
        CollisionEvent::ContactBegin { a, b } | CollisionEvent::ContactEnd { a, b } => vec![a, b],
        CollisionEvent::TriggerEnter { sensor, other }
        | CollisionEvent::TriggerExit { sensor, other } => vec![sensor, other],
        CollisionEvent::Impact { a, b, .. } => vec![a, b],
        CollisionEvent::JointBroken { joint } => vec![joint],
        CollisionEvent::Sleep { body } | CollisionEvent::Wake { body } => vec![body],
    }
}

fn unlisted(s: &Scene) -> Vec<BodyHandle> {
    s.pile.iter().chain(&s.sleepers).copied().collect()
}

fn states(w: &PhysicsWorld, bodies: &[BodyHandle]) -> Vec<BodyState> {
    w.snapshot_filtered(&PhysicsSnapshotFilter::only(bodies.iter().copied()))
        .unwrap()
        .bodies()
}

#[test]
fn subset_moves_kinematic_bodies_to_their_targets() {
    // S1
    let jobs = JobSystem::new(0);
    let mut s = settled(false);
    for i in 1..=5 {
        let target = wp(-6.0 + 0.1 * f64::from(i), 0.5, 0.0);
        s.world
            .set_kinematic_target(s.pawn, target, Quat::IDENTITY)
            .unwrap();
        s.world.step_subset(&jobs, DT, &[s.ball]).unwrap();
        let (at, _) = s.world.body_pose(s.pawn).unwrap();
        assert!(dist(at, target) < 1e-5);
        let moved = s.world.query().body_move(s.pawn).unwrap();
        assert!(dist(moved.to, target) < 1e-5);
    }
}

#[test]
fn subset_raises_no_events_for_a_resting_unlisted_pile() {
    // S2
    let jobs = JobSystem::new(0);
    let mut s = settled(false);
    let quiet = |w: &PhysicsWorld, pile_e: &[Entity]| {
        w.events()
            .iter()
            .filter(|e| entities(e).iter().any(|x| pile_e.contains(x)))
            .filter(|e| !matches!(e, CollisionEvent::Impact { .. }))
            .count()
    };
    // The pile is resting: plain steps raise nothing for it.
    for _ in 0..10 {
        s.world.step(&jobs, DT);
        assert_eq!(quiet(&s.world, &s.pile_e), 0, "{:?}", s.world.events());
    }
    for _ in 0..10 {
        s.world.step_subset(&jobs, DT, &[s.ball]).unwrap();
        assert_eq!(quiet(&s.world, &s.pile_e), 0, "{:?}", s.world.events());
    }
    for _ in 0..3 {
        s.world.step(&jobs, DT);
        assert_eq!(quiet(&s.world, &s.pile_e), 0, "{:?}", s.world.events());
    }
}

#[test]
fn a_sleeping_pile_in_reach_raises_only_its_wakes() {
    // S2, second case: the pile asleep and in reach of the listed ball just above it.
    let jobs = JobSystem::new(0);
    let mut s = settled(true);
    for b in &s.pile {
        assert!(states(&s.world, &[*b])[0].sleeping);
    }
    s.world
        .teleport_body(s.ball, wp(0.0, 3.302, 0.0), Quat::IDENTITY)
        .unwrap();
    s.world
        .set_velocity(s.ball, Vec3::new(0.0, 2.0, 0.0), Vec3::ZERO)
        .unwrap();
    // Pile-only events (not naming the ball); `Wake` and `Sleep` are allowed on later steps.
    let pile_only = |w: &PhysicsWorld, s: &Scene, wakes: bool| -> Vec<CollisionEvent> {
        w.events()
            .iter()
            .filter(|e| {
                let names = entities(e);
                names.iter().any(|x| s.pile_e.contains(x)) && !names.contains(&s.ball_e)
            })
            .filter(|e| {
                !(wakes
                    && matches!(
                        e,
                        CollisionEvent::Wake { .. } | CollisionEvent::Sleep { .. }
                    ))
            })
            .cloned()
            .collect()
    };
    let before = states(&s.world, &s.pile);
    for _ in 0..3 {
        s.world.step_subset(&jobs, DT, &[s.ball]).unwrap();
        assert_eq!(pile_only(&s.world, &s, false), [], "during the run");
        assert_eq!(states(&s.world, &s.pile), before);
    }
    s.world.step(&jobs, DT);
    assert_eq!(pile_only(&s.world, &s, true), [], "on the next step");
    // The proxies that were asleep wake with their island: the allowed `Wake`s.
    assert!(s
        .world
        .events()
        .iter()
        .any(|e| matches!(e, CollisionEvent::Wake { body } if s.pile_e.contains(body))));
}

#[test]
fn a_restore_then_subset_uses_current_poses() {
    // The NETC-03 flow: restore the predicted body, then re-simulate. The ball's restored state
    // is 3 cm above the sleeping pile, rising; its collider's cached pose is still far away.
    let jobs = JobSystem::new(0);
    let mut s = settled(true);
    let far = s.world.body_pose(s.ball).unwrap();
    s.world
        .teleport_body(s.ball, wp(0.0, 3.33, 0.0), Quat::IDENTITY)
        .unwrap();
    s.world
        .set_velocity(s.ball, Vec3::new(0.0, 0.5, 0.0), Vec3::ZERO)
        .unwrap();
    let near = s
        .world
        .snapshot_filtered(&PhysicsSnapshotFilter::only([s.ball]))
        .unwrap();
    s.world.teleport_body(s.ball, far.0, far.1).unwrap();
    s.world.step(&jobs, DT);
    let before = states(&s.world, &s.pile);
    s.world.restore(&near).unwrap();
    for _ in 0..4 {
        s.world.step_subset(&jobs, DT, &[s.ball]).unwrap();
        assert_eq!(states(&s.world, &s.pile), before);
        for e in s.world.events() {
            assert!(
                !entities(e).iter().any(|x| s.pile_e.contains(x)),
                "{e:?} names the pile"
            );
        }
    }
}

/// A floor, eight touching boxes in a row asleep, and a listed ball.
fn row(ball: BodyDesc) -> (PhysicsWorld, Vec<BodyHandle>, BodyHandle) {
    let jobs = JobSystem::new(0);
    let mut ecs = World::new(WorldDesc::default());
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    add(
        &mut world,
        BodyDesc::fixed(wp(0.0, -0.5, 0.0)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(60.0, 0.5, 60.0))),
    );
    let boxes: Vec<BodyHandle> = (0..8)
        .map(|i| {
            add(
                &mut world,
                BodyDesc {
                    entity: Some(ecs.spawn()),
                    ..BodyDesc::dynamic(wp(f64::from(i), 0.5, 0.0))
                },
                cube(0.5),
            )
        })
        .collect();
    for _ in 0..240 {
        world.step(&jobs, DT);
    }
    for b in &boxes {
        assert!(states(&world, &[*b])[0].sleeping, "the row sleeps");
    }
    let ball = add(
        &mut world,
        BodyDesc {
            entity: Some(ecs.spawn()),
            ..ball
        },
        ColliderDesc::new(ShapeRef::sphere(0.3)),
    );
    (world, boxes, ball)
}

#[test]
fn bodies_touching_a_proxy_are_proxied_too() {
    // A spinning ball resting on the floor just left of box 0: only that end is in reach.
    let jobs = JobSystem::new(0);
    let (mut world, boxes, ball) = row(BodyDesc {
        angular_velocity: Vec3::new(0.0, 20.0, 0.0),
        ..BodyDesc::dynamic(wp(-0.802, 0.3, 0.0))
    });
    let before = states(&world, &boxes);
    for _ in 0..10 {
        world.step_subset(&jobs, DT, &[ball]).unwrap();
        assert_eq!(states(&world, &boxes), before);
        assert!(
            !world
                .events()
                .iter()
                .any(|e| matches!(e, CollisionEvent::Wake { .. })),
            "{:?}",
            world.events()
        );
    }
}

#[test]
fn a_proxy_from_an_earlier_call_is_held_again() {
    // Two subset calls in one window with no step between: the first holds the sleeping row as
    // proxies, which puts it in rapier's awake set; later calls must hold it again.
    let jobs = JobSystem::new(0);
    let (mut world, boxes, ball) = row(BodyDesc::dynamic(wp(-0.802, 0.3, 0.0)));
    let before = states(&world, &boxes);
    world.step_subset(&jobs, DT, &[ball]).unwrap();
    assert_eq!(states(&world, &boxes), before);
    world
        .teleport_body(ball, wp(-20.0, 0.3, -20.0), Quat::IDENTITY)
        .unwrap();
    for i in 0..10 {
        world.step_subset(&jobs, DT, &[ball]).unwrap();
        assert_eq!(states(&world, &boxes), before, "call {i}");
    }
}

#[test]
fn a_kinematic_body_reaching_a_sleeper_holds_it() {
    let jobs = JobSystem::new(0);
    let (mut world, boxes, _) = row(BodyDesc::dynamic(wp(-20.0, 0.3, -20.0)));
    let pawn = add(
        &mut world,
        BodyDesc::kinematic(wp(9.0, 0.5, 0.0)),
        cube(0.4),
    );
    let before = states(&world, &boxes);
    for i in 1..=30 {
        // Driven into box 7 and on through the row.
        world
            .set_kinematic_target(
                pawn,
                wp(9.0 - 0.05 * f64::from(i), 0.5, 0.0),
                Quat::IDENTITY,
            )
            .unwrap();
        world.step_subset(&jobs, DT, &[]).unwrap();
        assert_eq!(states(&world, &boxes), before, "call {i}");
    }
}

/// The world of the test with the in-house step on or off.
fn world_on(in_house: bool) -> PhysicsWorld {
    world_in(in_house, None)
}

/// The same, on a grid of 64 m regions with a corner here, or on none.
fn world_in(in_house: bool, corner: Option<WorldPos>) -> PhysicsWorld {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: in_house,
        in_house_step: in_house,
        regions: corner.map(|at| RegionGrid::new(at, 64.0).unwrap()),
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    add(
        &mut world,
        BodyDesc::fixed(wp(0.0, -0.5, 0.0)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(50.0, 0.5, 50.0))),
    );
    world
}

/// What wakes a body that a subset step holds wakes it in the next step, though many hold it in between: the box under it is
/// gone, put elsewhere or pushed, or a joint of its is made or gone. In-house only: the backend moves one whose support is gone
/// though it is not listed.
#[test]
fn what_is_held_wakes_in_the_next_step() {
    let jobs = JobSystem::new(0);
    let corners = [None, Some(wp(-30.0, 0.0, -30.0)), Some(wp(0.0, 0.0, 0.0))];
    for (what, corner) in (0..5).flat_map(|i| corners.map(|c| (i, c))) {
        let mut w = world_in(true, corner);
        let low = add(&mut w, BodyDesc::dynamic(wp(0.0, 0.5, 0.0)), cube(0.5));
        let high = add(&mut w, BodyDesc::dynamic(wp(0.0, 1.5, 0.0)), cube(0.5));
        let far = add(&mut w, BodyDesc::dynamic(wp(20.0, 0.5, 0.0)), cube(0.5));
        let post = add(&mut w, BodyDesc::fixed(wp(0.0, 8.0, 0.0)), cube(0.1));
        let rope = JointDesc::new(post, Some(high), JointKind::Distance { max: 6.6 });
        let old = w.create_joint(&rope).unwrap();
        for _ in 0..300 {
            w.step(&jobs, DT);
        }
        assert_eq!(w.is_sleeping(high), Some(true));
        match what {
            0 => w.destroy_body(low).unwrap(),
            1 => w
                .teleport_body(low, wp(10.0, 0.5, 0.0), Quat::IDENTITY)
                .unwrap(),
            2 => w.set_velocity(low, Vec3::X * 20.0, Vec3::ZERO).unwrap(),
            3 => w.destroy_joint(old).unwrap(),
            _ => {
                let short = JointKind::Distance { max: 5.0 };
                w.create_joint(&JointDesc::new(post, Some(high), short))
                    .unwrap();
            }
        }
        let before = states(&w, &[high])[0];
        for _ in 0..5 {
            w.step_subset(&jobs, DT, &[far]).unwrap();
            let now = states(&w, &[high])[0];
            assert_eq!(
                (now.translation, now.rotation),
                (before.translation, before.rotation)
            );
        }
        w.step(&jobs, DT);
        assert_eq!(w.is_sleeping(high), Some(false), "{what} {corner:?}");
        for _ in 0..60 {
            w.step(&jobs, DT);
        }
        let y = f64::from(states(&w, &[high])[0].translation.y);
        let ends = [1.39..1.41, 1.39..1.41, 1.39..1.41, 1.49..1.51, 2.9..8.0][what].clone();
        assert!(ends.contains(&y), "{what} {corner:?}: {y}");
    }
}

/// A body that flies meets one that a subset step holds as a wall that stands still, whatever its velocity is.
#[test]
fn what_is_held_stands_still() {
    let jobs = JobSystem::new(0);
    for in_house in [false, true] {
        for speed in [Vec3::ZERO, Vec3::X * 30.0, Vec3::X * -30.0] {
            let mut w = world_on(in_house);
            let of = |x: f64, v: Vec3| BodyDesc {
                linear_velocity: v,
                gravity_scale: 0.0,
                ..BodyDesc::dynamic(wp(x, 5.0, 0.0))
            };
            let wall = add(&mut w, of(2.0, speed), cube(0.5));
            let ball = ColliderDesc::new(ShapeRef::sphere(0.3));
            let ball = add(&mut w, of(0.0, Vec3::X * 5.0), ball);
            for _ in 0..40 {
                w.step_subset(&jobs, DT, &[ball]).unwrap();
            }
            let at = states(&w, &[wall, ball]);
            assert_eq!((at[0].translation.x, at[0].linvel), (2.0, speed));
            let x = at[1].translation.x;
            assert!((x - 1.2).abs() < 0.03, "{in_house} {speed:?}: {x}");
        }
    }
}

#[test]
fn subset_events_name_only_listed_bodies_and_never_break_joints() {
    // S3
    let jobs = JobSystem::new(0);
    let mut s = settled(true);
    let mut ecs = World::new(WorldDesc::default());
    let joint_e = ecs.spawn();
    // A listed body held out from an unlisted one on the floor by a joint that breaks under
    // any load.
    let weight = add(
        &mut s.world,
        BodyDesc::dynamic(wp(-20.0, 0.3, 0.0)),
        cube(0.3),
    );
    let hanger = add(
        &mut s.world,
        BodyDesc::dynamic(wp(-19.0, 1.3, 0.0)),
        cube(0.3),
    );
    let joint = s
        .world
        .create_joint(&JointDesc {
            frame_a: Transform {
                translation: Vec3::new(1.0, 1.0, 0.0),
                ..Transform::IDENTITY
            },
            break_force: Some(1e-3),
            entity: Some(joint_e),
            ..JointDesc::new(weight, Some(hanger), JointKind::Fixed)
        })
        .unwrap();
    s.world.take_geometry_changes();
    let mut seen = Vec::new();
    for _ in 0..90 {
        s.world.step_subset(&jobs, DT, &[s.ball, hanger]).unwrap();
        for e in s.world.events() {
            seen.push(e.clone());
            match e {
                CollisionEvent::Sleep { body } | CollisionEvent::Wake { body } => {
                    assert_eq!(*body, s.ball_e)
                }
                CollisionEvent::JointBroken { .. } => panic!("a subset step broke a joint"),
                e => assert!(entities(e).contains(&s.ball_e), "{e:?}"),
            }
        }
    }
    assert!(s.world.contains_joint(joint));
    assert!(s.world.take_geometry_changes().is_empty());
    // The ball landed on the floor during the run.
    let (a, b) = if s.floor_e.to_bits() <= s.ball_e.to_bits() {
        (s.floor_e, s.ball_e)
    } else {
        (s.ball_e, s.floor_e)
    };
    assert!(seen.contains(&CollisionEvent::ContactBegin { a, b }));
    // A real step breaks the joint: the subset run held off a break that was due.
    s.world.step(&jobs, DT);
    assert!(s
        .world
        .events()
        .contains(&CollisionEvent::JointBroken { joint: joint_e }));
}

#[test]
fn unlisted_bodies_come_back_byte_identical() {
    // S4
    let jobs = JobSystem::new(0);
    let mut s = settled(false);
    // An unlisted box in flight with swept CCD, so it is awake and fast.
    let flyer = add(
        &mut s.world,
        BodyDesc {
            linear_velocity: Vec3::new(40.0, 5.0, 0.0),
            angular_velocity: Vec3::new(0.0, 3.0, 0.0),
            ccd: Ccd::Swept,
            ..BodyDesc::dynamic(wp(-40.0, 8.0, -20.0))
        },
        cube(0.2),
    );
    s.world.step(&jobs, DT);
    let mut others = unlisted(&s);
    others.push(flyer);
    others.sort();
    let filter = PhysicsSnapshotFilter::only(others.iter().copied());
    // The MPSN bytes without the header's tick, which a step advances.
    let bytes = |w: &PhysicsWorld| {
        let b = w.snapshot_filtered(&filter).unwrap().to_bytes();
        let tick = w.tick().to_le_bytes();
        let i = b.windows(8).position(|x| x == tick).unwrap();
        [&b[..i], &b[i + 8..]].concat()
    };
    let before = bytes(&s.world);
    for _ in 0..8 {
        s.world.step_subset(&jobs, DT, &[s.ball]).unwrap();
        assert_eq!(bytes(&s.world), before);
    }
    // The flyer was awake and is still where it was: nothing moved it.
    assert!(!states(&s.world, &[flyer])[0].sleeping);
}

/// Two worlds that must agree: one runs `subset` for its first tick, the other `step`.
fn first_tick_then_steps(pile_sleeps: bool, ticks: usize) -> (Vec<u64>, Vec<u64>, Scene, Scene) {
    let jobs = JobSystem::new(0);
    let (mut a, mut b) = (settled(pile_sleeps), settled(pile_sleeps));
    assert_eq!(a.world.state_hash(), b.world.state_hash());
    a.world.step_subset(&jobs, DT, &[a.ball]).unwrap();
    b.world.step(&jobs, DT);
    let (mut ha, mut hb) = (vec![a.world.state_hash()], vec![b.world.state_hash()]);
    for _ in 0..ticks {
        a.world.step(&jobs, DT);
        b.world.step(&jobs, DT);
        ha.push(a.world.state_hash());
        hb.push(b.world.state_hash());
    }
    (ha, hb, a, b)
}

#[test]
fn sleeping_unlisted_bodies_out_of_reach_leave_no_trace() {
    // S5: every unlisted body asleep and out of the ball's reach.
    let a = settled(true);
    for b in unlisted(&a) {
        assert!(states(&a.world, &[b])[0].sleeping);
    }
    let (ha, hb, _, _) = first_tick_then_steps(true, 60);
    assert_eq!(ha, hb);
}

#[test]
fn an_awake_unlisted_pile_drifts_within_a_bound() {
    // S5: awake unlisted bodies in contact may differ afterwards, within a bound.
    let (_, _, a, b) = first_tick_then_steps(false, 16);
    let mut worst = 0.0f64;
    for body in &a.pile {
        let (pa, _) = a.world.body_pose(*body).unwrap();
        let (pb, _) = b.world.body_pose(*body).unwrap();
        worst = worst.max(dist(pa, pb));
    }
    // The pile is resting, so holding it for one tick moves little. The bound is 5 mm.
    assert!(worst < 0.005, "{worst} m");
}

#[test]
fn a_listed_body_jointed_to_a_proxy_drifts_within_a_bound() {
    // C3: the joint solves against the proxy as an anchor and keeps those warm-start impulses.
    // The listed hanger stands on the weight it is welded to.
    let jobs = JobSystem::new(0);
    let build = || {
        let mut s = settled(false);
        let weight = add(
            &mut s.world,
            BodyDesc::dynamic(wp(-20.0, 0.3, 0.0)),
            cube(0.3),
        );
        let hanger = add(
            &mut s.world,
            BodyDesc::dynamic(wp(-20.0, 0.9, 0.0)),
            cube(0.3),
        );
        s.world
            .create_joint(&JointDesc {
                frame_a: Transform {
                    translation: Vec3::new(0.0, 0.6, 0.0),
                    ..Transform::IDENTITY
                },
                ..JointDesc::new(weight, Some(hanger), JointKind::Fixed)
            })
            .unwrap();
        for _ in 0..30 {
            s.world.step(&jobs, DT);
        }
        (s, hanger)
    };
    let ((mut a, hanger), (mut b, _)) = (build(), build());
    a.world.step_subset(&jobs, DT, &[a.ball, hanger]).unwrap();
    b.world.step(&jobs, DT);
    for _ in 0..16 {
        a.world.step(&jobs, DT);
        b.world.step(&jobs, DT);
    }
    let drift = dist(
        a.world.body_pose(hanger).unwrap().0,
        b.world.body_pose(hanger).unwrap().0,
    );
    assert!(drift < 0.005, "{drift} m");
}

#[test]
fn full_snapshot_rollback_after_a_subset_run_stays_bit_exact() {
    // S6
    let jobs = JobSystem::new(0);
    let (mut a, mut b) = (settled(false), settled(false));
    let snap = a.world.snapshot();
    for _ in 0..8 {
        a.world
            .step_subset(&jobs, DT, &[a.ball, a.pile[2]])
            .unwrap();
    }
    a.world.restore(&snap).unwrap();
    // The other world never ran or restored anything.
    for _ in 0..60 {
        a.world.step(&jobs, DT);
        b.world.step(&jobs, DT);
        assert_eq!(a.world.state_hash(), b.world.state_hash());
        assert_eq!(a.world.events(), b.world.events());
    }
}

#[test]
fn subset_refusals_change_nothing() {
    // S8
    let jobs = JobSystem::new(0);
    let mut s = settled(false);
    let gone = add(
        &mut s.world,
        BodyDesc::dynamic(wp(9.0, 9.0, 9.0)),
        cube(0.1),
    );
    s.world.destroy_body(gone).unwrap();
    let floor = s.world.bodies()[0];
    let (hash, tick) = (s.world.state_hash(), s.world.tick());
    assert!(matches!(
        s.world.step_subset(&jobs, DT, &[s.ball, gone]),
        Err(PhysicsError::StaleHandle(_))
    ));
    assert!(matches!(
        s.world.step_subset(&jobs, DT, &[s.ball, s.pawn]),
        Err(PhysicsError::InvalidValue(_))
    ));
    assert!(matches!(
        s.world.step_subset(&jobs, DT, &[floor]),
        Err(PhysicsError::InvalidValue(_))
    ));
    assert_eq!((s.world.state_hash(), s.world.tick()), (hash, tick));
}

#[test]
fn subset_ignores_order_and_duplicates() {
    // S8
    let jobs = JobSystem::new(0);
    let (mut a, mut b) = (settled(false), settled(false));
    for _ in 0..20 {
        a.world
            .step_subset(&jobs, DT, &[a.ball, a.pile[2], a.ball])
            .unwrap();
        b.world
            .step_subset(&jobs, DT, &[b.pile[2], b.ball])
            .unwrap();
        assert_eq!(a.world.state_hash(), b.world.state_hash());
        assert_eq!(a.world.events(), b.world.events());
    }
}

#[test]
fn an_empty_subset_moves_kinematics_and_the_tick() {
    // S8 and S1
    let jobs = JobSystem::new(0);
    let mut s = settled(false);
    let ball = s.world.body_pose(s.ball).unwrap();
    let tick = s.world.tick();
    s.world
        .set_kinematic_target(s.pawn, wp(-5.5, 0.5, 0.0), Quat::IDENTITY)
        .unwrap();
    s.world.step_subset(&jobs, DT, &[]).unwrap();
    assert_eq!(s.world.tick(), tick + 1);
    assert!((s.world.body_pose(s.pawn).unwrap().0 .0.x + 5.5).abs() < 1e-5);
    // The ball is unlisted, so it is held.
    assert_eq!(s.world.body_pose(s.ball).unwrap(), ball);
}

#[test]
fn subset_of_every_dynamic_body_matches_step() {
    // S8 and C1: no proxies, so the same tick as `step`. Events match except trigger events of
    // the kinematic pawn crossing the static gate, and broken joints.
    let jobs = JobSystem::new(0);
    let with_joint = |mut s: Scene| {
        // A joint well below its limit.
        let a = add(
            &mut s.world,
            BodyDesc::dynamic(wp(-20.0, 0.3, 5.0)),
            cube(0.3),
        );
        let b = add(
            &mut s.world,
            BodyDesc::dynamic(wp(-19.0, 1.3, 5.0)),
            cube(0.3),
        );
        s.world
            .create_joint(&JointDesc {
                frame_a: Transform {
                    translation: Vec3::new(1.0, 1.0, 0.0),
                    ..Transform::IDENTITY
                },
                break_force: Some(1e6),
                ..JointDesc::new(a, Some(b), JointKind::Fixed)
            })
            .unwrap();
        (s, [a, b])
    };
    let ((mut a, extra), (mut b, _)) = (with_joint(settled(false)), with_joint(settled(false)));
    let all: Vec<BodyHandle> = std::iter::once(a.ball)
        .chain(unlisted(&a))
        .chain(extra)
        .collect();
    let gate = |e: &CollisionEvent| {
        matches!(e, CollisionEvent::TriggerEnter { sensor, other } | CollisionEvent::TriggerExit { sensor, other }
            if *sensor == a.gate_e && *other == a.pawn_e)
    };
    let mut crossed = 0;
    for i in 0..60 {
        a.world
            .set_kinematic_target(
                a.pawn,
                wp(-6.0 + 0.05 * f64::from(i), 0.5, 0.0),
                Quat::IDENTITY,
            )
            .unwrap();
        b.world
            .set_kinematic_target(
                b.pawn,
                wp(-6.0 + 0.05 * f64::from(i), 0.5, 0.0),
                Quat::IDENTITY,
            )
            .unwrap();
        a.world.step_subset(&jobs, DT, &all).unwrap();
        b.world.step(&jobs, DT);
        assert_eq!(a.world.state_hash(), b.world.state_hash(), "tick {i}");
        let expected: Vec<CollisionEvent> = b
            .world
            .events()
            .iter()
            .filter(|e| !gate(e))
            .cloned()
            .collect();
        crossed += b.world.events().len() - expected.len();
        assert_eq!(a.world.events(), expected, "tick {i}");
    }
    assert_eq!(crossed, 2, "the pawn entered and left the gate");
}

#[test]
fn a_joint_over_its_limit_survives_a_subset_step_and_breaks_on_the_next_step() {
    let jobs = JobSystem::new(0);
    let mut s = settled(false);
    let mut ecs = World::new(WorldDesc::default());
    let joint_e = ecs.spawn();
    let weight = add(
        &mut s.world,
        BodyDesc::dynamic(wp(-20.0, 0.3, 0.0)),
        cube(0.3),
    );
    let hanger = add(
        &mut s.world,
        BodyDesc::dynamic(wp(-19.0, 1.3, 0.0)),
        cube(0.3),
    );
    let joint = s
        .world
        .create_joint(&JointDesc {
            frame_a: Transform {
                translation: Vec3::new(1.0, 1.0, 0.0),
                ..Transform::IDENTITY
            },
            break_force: Some(1e-3),
            entity: Some(joint_e),
            ..JointDesc::new(weight, Some(hanger), JointKind::Fixed)
        })
        .unwrap();
    let all: Vec<BodyHandle> = std::iter::once(s.ball)
        .chain(unlisted(&s))
        .chain([weight, hanger])
        .collect();
    for _ in 0..5 {
        s.world.step_subset(&jobs, DT, &all).unwrap();
        assert!(s.world.contains_joint(joint));
    }
    s.world.step(&jobs, DT);
    assert!(!s.world.contains_joint(joint));
    assert!(s
        .world
        .events()
        .contains(&CollisionEvent::JointBroken { joint: joint_e }));
}

#[test]
fn subset_runs_are_deterministic_across_runs_and_workers() {
    let run = |workers: usize| {
        let jobs = JobSystem::new(workers);
        let mut s = settled(false);
        let mut hashes = Vec::new();
        for i in 0..40 {
            s.world
                .set_kinematic_target(
                    s.pawn,
                    wp(-6.0 + 0.1 * f64::from(i), 0.5, 0.0),
                    Quat::IDENTITY,
                )
                .unwrap();
            if i % 4 == 3 {
                s.world.step(&jobs, DT);
            } else {
                s.world
                    .step_subset(&jobs, DT, &[s.ball, s.pile[2]])
                    .unwrap();
            }
            hashes.push((s.world.state_hash(), s.world.events().to_vec()));
        }
        hashes
    };
    let first = run(0);
    assert_eq!(run(0), first);
    for workers in [1, 2, 4] {
        assert_eq!(run(workers), first, "{workers} workers");
    }
}

/// S7: one listed dynamic body and one kinematic pawn among 300 unlisted dynamic bodies, half
/// asleep; one sample is 32 subset steps, a re-simulation window.
#[test]
#[ignore = "a benchmark"]
fn bench_step_subset() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(0);
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    add(
        &mut world,
        BodyDesc::fixed(wp(0.0, -0.5, 0.0)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(200.0, 0.5, 200.0))),
    );
    for i in 0..300 {
        let (x, z) = (
            f64::from(i % 20) * 3.0 - 30.0,
            f64::from(i / 20) * 3.0 - 20.0,
        );
        add(
            &mut world,
            BodyDesc {
                // Every other body stays awake.
                can_sleep: i % 2 == 0,
                ..BodyDesc::dynamic(wp(x, 0.5, z))
            },
            cube(0.5),
        );
    }
    let pawn = add(
        &mut world,
        BodyDesc::kinematic(wp(0.0, 0.5, -40.0)),
        cube(0.4),
    );
    let ball = add(
        &mut world,
        BodyDesc::dynamic(wp(1.5, 2.0, -40.0)),
        ColliderDesc::new(ShapeRef::sphere(0.3)),
    );
    for _ in 0..240 {
        world.step(&jobs, DT);
    }
    measure("euc_physics::bench_step_subset", || {
        for _ in 0..32 {
            let x = 0.002 * (world.tick() % 1000) as f64;
            world
                .set_kinematic_target(pawn, wp(x, 0.5, -40.0), Quat::IDENTITY)
                .unwrap();
            world.step_subset(&jobs, DT, &[ball]).unwrap();
        }
        world.tick()
    });
}

/// The physics share of a client re-simulation: one listed body and one kinematic pawn among
/// 300 unlisted bodies all asleep and out of reach; one sample is 32 subset steps.
#[test]
#[ignore = "a benchmark"]
fn bench_step_subset_quiet() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(0);
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    add(
        &mut world,
        BodyDesc::fixed(wp(0.0, -0.5, 0.0)),
        ColliderDesc::new(ShapeRef::cuboid(Vec3::new(200.0, 0.5, 200.0))),
    );
    for i in 0..300 {
        let (x, z) = (
            f64::from(i % 20) * 3.0 - 30.0,
            f64::from(i / 20) * 3.0 - 20.0,
        );
        add(&mut world, BodyDesc::dynamic(wp(x, 0.5, z)), cube(0.5));
    }
    let pawn = add(
        &mut world,
        BodyDesc::kinematic(wp(0.0, 0.5, -40.0)),
        cube(0.4),
    );
    let ball = add(
        &mut world,
        BodyDesc::dynamic(wp(1.5, 2.0, -40.0)),
        ColliderDesc::new(ShapeRef::sphere(0.3)),
    );
    for _ in 0..240 {
        world.step(&jobs, DT);
    }
    measure("euc_physics::bench_step_subset_quiet", || {
        for _ in 0..32 {
            let x = 0.002 * (world.tick() % 1000) as f64;
            world
                .set_kinematic_target(pawn, wp(x, 0.5, -40.0), Quat::IDENTITY)
                .unwrap();
            world.step_subset(&jobs, DT, &[ball]).unwrap();
        }
        world.tick()
    });
}
