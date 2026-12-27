//! A projectile swept where its shooter saw the world (NETC-07): the live world without the
//! hit-relevant movers, plus those movers rewound to the shooter's view, the nearer hit winning.

use euc_ecs::{World, WorldDesc};
use euc_gameplay::ShotPasses;
use euc_gameplay_weapons::*;
use euc_kernel::{JobSystem, TickTime};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

const DT: f32 = 1.0 / 60.0;

/// A world whose hit-relevant mover (a pawn's box) was at x = 0.5 t after step t, for 20 steps:
/// x = 10 now, x = 5 at tick 10. With `wall`, a static box (not hit-relevant) at x = 5, z = -2.
fn scene(wall: bool) -> (World, BodyHandle, Option<BodyHandle>) {
    let jobs = JobSystem::new(0);
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        gravity: Vec3::ZERO,
        rewind_ticks: 32,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    let mover = physics
        .create_body(&BodyDesc::new(BodyKind::Kinematic, wp(0.0, 0.0, 0.0)))
        .unwrap();
    physics
        .attach_collider(
            mover,
            &ColliderDesc {
                hit_relevant: true,
                ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.4, 0.9, 0.4)))
            },
        )
        .unwrap();
    let wall = wall.then(|| {
        let b = physics
            .create_body(&BodyDesc::new(BodyKind::Static, wp(5.0, 0.0, -2.0)))
            .unwrap();
        physics
            .attach_collider(
                b,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 1.0, 0.1))),
            )
            .unwrap();
        b
    });
    for t in 1..=20u64 {
        physics
            .set_kinematic_target(mover, wp(0.5 * t as f64, 0.0, 0.0), Quat::IDENTITY)
            .unwrap();
        physics.step(&jobs, f64::from(DT));
    }
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(physics);
    (world, mover, wall)
}

/// One tick of a projectile crossing z = 0 at `x`, from z = -5 at 600 m/s (10 m a tick).
fn fly(
    world: &mut World,
    x: f64,
    sight: impl FnOnce(&World) -> Option<RewoundView>,
) -> Option<BodyHandle> {
    let owner = world.spawn();
    let shot = ProjectileShot {
        weapon: owner,
        owner,
        def: WeaponId(0),
        shot_seq: 0,
        pellet: 0,
        position: wp(x, 0.0, -5.0),
        velocity: Vec3::new(0.0, 0.0, 600.0),
        radius: 0.0,
        gravity: Vec3::ZERO,
        drag: 0.0,
        ticks_left: 10,
        travelled: 0.0,
        passes: ShotPasses {
            shooter: owner,
            mount: None,
            seen: None,
        },
    };
    let view = sight(world);
    let sights: Vec<ProjectileSight<'_>> = view.as_ref().map_or(vec![ProjectileSight::Live], |v| {
        vec![ProjectileSight::Rewound(v)]
    });
    let mut fates = Vec::new();
    fly_projectiles_seen(world, DT, &[(owner, shot)], &sights, &mut fates);
    match fates[0] {
        ProjectileFate::Hit { hit, .. } => Some(hit.body),
        _ => None,
    }
}

/// The view at tick 10, where the mover was at x = 5.
fn at_tick_10(world: &World) -> Option<RewoundView> {
    let physics = world.resource::<PhysicsWorld>()?;
    physics
        .rewind()?
        .view_at(&physics.query(), TickTime::new(10, 0.0))
        .ok()
}

#[test]
fn a_projectile_hits_a_mover_where_the_shooter_saw_it() {
    let (mut world, mover, _) = scene(false);
    assert_eq!(
        fly(&mut world, 5.0, |_| None),
        None,
        "live: the mover has gone"
    );
    assert_eq!(
        fly(&mut world, 5.0, at_tick_10),
        Some(mover),
        "rewound: hit"
    );
}

#[test]
fn a_projectile_passes_where_a_mover_is_now_but_was_not_then() {
    let (mut world, mover, _) = scene(false);
    assert_eq!(fly(&mut world, 10.0, |_| None), Some(mover), "live: hit");
    assert_eq!(
        fly(&mut world, 10.0, at_tick_10),
        None,
        "rewound: it was not there"
    );
}

#[test]
fn fixed_geometry_nearer_than_a_rewound_mover_stops_the_projectile() {
    let (mut world, _, wall) = scene(true);
    assert_eq!(
        fly(&mut world, 5.0, at_tick_10),
        wall,
        "the wall in front wins"
    );
}

#[test]
fn destroyed_cover_still_stops_a_projectile_in_the_shooters_past() {
    // A hit-relevant wall in front of where the mover was at tick 10, destroyed after the last
    // step: the live world has no wall, the rewound view still has it.
    let (mut world, _, _) = scene(false);
    let wall = {
        let physics = world.resource_mut::<PhysicsWorld>().unwrap();
        let b = physics
            .create_body(&BodyDesc::new(BodyKind::Static, wp(5.0, 0.0, -2.0)))
            .unwrap();
        physics
            .attach_collider(
                b,
                &ColliderDesc {
                    hit_relevant: true,
                    ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 1.0, 0.1)))
                },
            )
            .unwrap();
        b
    };
    // Recorded as standing from tick 21 on.
    {
        let jobs = JobSystem::new(0);
        let physics = world.resource_mut::<PhysicsWorld>().unwrap();
        for _ in 0..12 {
            physics.step(&jobs, f64::from(DT));
        }
        physics.destroy_body(wall).unwrap();
    }
    let at = |world: &World| -> Option<RewoundView> {
        let physics = world.resource::<PhysicsWorld>()?;
        physics
            .rewind()?
            .view_at(&physics.query(), TickTime::new(25, 0.0))
            .ok()
    };
    assert_eq!(
        fly(&mut world, 5.0, |_| None),
        None,
        "live: the wall is gone"
    );
    assert_eq!(fly(&mut world, 5.0, at), Some(wall), "rewound: it stood");
}
