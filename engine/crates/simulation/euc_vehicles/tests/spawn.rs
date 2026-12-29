//! VEH-02: the spawner, the plugin and the chassis body's life.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, ScheduleLabel, SpawnCommands, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyKind, Collider, CollisionLayer, PhysicsMaterialId, PhysicsPlugin, PhysicsWorld,
    PhysicsWorldDesc, RigidBody, ShapeRef, Velocity, WorldTransform, STEP, SYNC_IN,
};
use euc_vehicles::{
    chassis_body, examples, spawn_vehicle, spawn_vehicle_with, Fidelity, Vehicle, VehicleDesc,
    VehicleError, VehicleInput, VehicleModel, VehicleModels, VehicleSpawn, VehiclesPlugin, CHASSIS,
    SIMULATE,
};

const CAR: AssetId = AssetId(1);
const CART: AssetId = AssetId(2);

fn world_with(desc: PhysicsWorldDesc) -> World {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc).install(&mut world).unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    for (id, desc) in [(CAR, examples::car()), (CART, examples::gravity_cart())] {
        models.insert(id, VehicleModel::new(in_vacuum(desc)).unwrap());
    }
    world
}

/// A description without air drag: nothing here is about slowing down either.
fn in_vacuum(desc: Result<VehicleDesc, VehicleError>) -> VehicleDesc {
    let mut desc = desc.unwrap();
    desc.aero.drag_coefficient = 0.0;
    desc.aero.lift_by_speed.clear();
    desc
}

/// No gravity: nothing here is about falling.
fn world() -> World {
    world_with(PhysicsWorldDesc {
        gravity: Vec3::ZERO,
        ..PhysicsWorldDesc::default()
    })
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn physics(world: &World) -> &PhysicsWorld {
    world.resource::<PhysicsWorld>().unwrap()
}

fn velocity(world: &World, vehicle: Entity) -> Vec3 {
    let body = chassis_body(world, vehicle).unwrap();
    physics(world).body_velocity(body).unwrap().0
}

#[test]
fn a_spawned_vehicle_gets_one_chassis_body_from_its_model() {
    let mut world = world();
    let turned = Quat::from_axis_angle(Vec3::Y, 0.7);
    let spawn = VehicleSpawn {
        rotation: turned,
        velocity: Velocity {
            linear: Vec3::new(3.0, 0.0, -20.0),
            angular: Vec3::new(0.0, 0.5, 0.0),
        },
        ..VehicleSpawn::at(CAR, at(10.0, 2.0, -5.0))
    };
    let car = spawn_vehicle(&mut world, &spawn).unwrap();
    assert_eq!(
        chassis_body(&world, car),
        Err(VehicleError::NoChassis(car)),
        "the body comes with the tick"
    );
    world.run_schedule();

    let body = chassis_body(&world, car).unwrap();
    let stats = physics(&world).stats();
    assert_eq!((stats.dynamic, stats.colliders), (1, 1));
    assert_eq!(physics(&world).body_kind(body), Some(BodyKind::Dynamic));
    let mass = physics(&world).mass(body).unwrap();
    assert!(
        (mass - 1350.0).abs() < 1e-2,
        "the description's mass: {mass}"
    );
    let (position, _) = physics(&world).body_pose(body).unwrap();
    // One tick of travel at the speed it was given; the turn is about the centre of mass, 0.1 m
    // from the origin.
    let moved = position.relative_to(at(10.0, 2.0, -5.0));
    let expected = Vec3::new(3.0, 0.0, -20.0) * (1.0 / 60.0);
    assert!((moved - expected).length() < 2e-3, "{moved:?}");
    assert!((velocity(&world, car) - Vec3::new(3.0, 0.0, -20.0)).length() < 0.06);
    assert_eq!(
        world.get::<VehicleInput>(car),
        Some(&VehicleInput::default())
    );
    assert_eq!(
        world.get::<Vehicle>(car),
        Some(&Vehicle {
            model: CAR,
            fidelity: Fidelity::Full
        })
    );
}

#[test]
fn despawning_a_vehicle_destroys_its_body() {
    let mut world = world();
    let cars: Vec<Entity> = (0..8)
        .map(|i| {
            let spot = at(f64::from(i) * 10.0, 0.0, 0.0);
            spawn_vehicle(&mut world, &VehicleSpawn::at(CAR, spot)).unwrap()
        })
        .collect();
    world.run_schedule();
    assert_eq!(physics(&world).stats().dynamic, 8);
    for car in cars.iter().step_by(2) {
        world.despawn(*car).unwrap();
    }
    world.run_schedule();
    let stats = physics(&world).stats();
    assert_eq!((stats.dynamic, stats.colliders), (4, 4));
    assert!(chassis_body(&world, cars[0]).is_err());
    assert!(chassis_body(&world, cars[1]).is_ok());

    // Many spawns and despawns leave nothing behind.
    for round in 0..50 {
        let spot = at(0.0, 20.0, f64::from(round));
        let car = spawn_vehicle(&mut world, &VehicleSpawn::at(CART, spot)).unwrap();
        world.run_schedule();
        world.despawn(car).unwrap();
    }
    world.run_schedule();
    let stats = physics(&world).stats();
    assert_eq!((stats.dynamic, stats.colliders), (4, 4));
}

#[test]
fn a_bad_spawn_is_refused_and_leaves_nothing() {
    let mut world = world();
    let alive = world.alive_count();
    let unknown = AssetId(99);
    assert_eq!(
        spawn_vehicle(&mut world, &VehicleSpawn::at(unknown, WorldPos::ORIGIN)),
        Err(VehicleError::UnknownModel(unknown))
    );
    let good = VehicleSpawn::at(CAR, WorldPos::ORIGIN);
    for bad in [
        VehicleSpawn::at(CAR, at(f64::NAN, 0.0, 0.0)),
        VehicleSpawn {
            rotation: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            ..good
        },
        VehicleSpawn {
            velocity: Velocity {
                linear: Vec3::new(0.0, f32::INFINITY, 0.0),
                angular: Vec3::ZERO,
            },
            ..good
        },
    ] {
        assert!(
            matches!(
                spawn_vehicle(&mut world, &bad),
                Err(VehicleError::InvalidSpawn(_))
            ),
            "{bad:?}"
        );
    }
    assert_eq!(world.alive_count(), alive);
}

#[test]
fn models_refuse_what_cannot_be_simulated() {
    let unnamed = VehicleDesc::default();
    assert!(matches!(
        VehicleModel::new(unnamed),
        Err(VehicleError::InvalidDesc(_))
    ));

    let mut desc = examples::car().unwrap();
    desc.chassis.collider = Some(AssetId(7));
    let Err(VehicleError::InvalidDesc(text)) = VehicleModel::new(desc.clone()) else {
        panic!("a named collider that was not loaded must be refused");
    };
    assert!(text.contains("with_collider"), "{text}");
    let hull = Collider {
        layer: CollisionLayer::DEFAULT,
        ..Collider::new(ShapeRef::Sphere { radius: 1.0 })
    };
    let model = VehicleModel::with_collider(desc.clone(), hull.clone()).unwrap();
    assert_eq!(model.collider(), &hull);
    assert!(VehicleModel::with_collider(
        desc.clone(),
        Collider::new(ShapeRef::Sphere { radius: -1.0 })
    )
    .is_err());
    assert!(
        VehicleModel::with_collider(desc, Collider::sensor(ShapeRef::Sphere { radius: 1.0 }))
            .is_err()
    );
}

#[test]
fn a_bare_vehicle_component_is_completed() {
    // What a snapshot, a streamed cell or an editor brings: no body components.
    let mut world = world();
    let car = world.spawn();
    let vehicle = Vehicle {
        model: CAR,
        fidelity: Fidelity::Reduced,
    };
    world.insert(car, vehicle).unwrap();
    world
        .insert(car, WorldTransform::at(at(0.0, 5.0, 0.0)))
        .unwrap();
    world.run_schedule();
    assert!(chassis_body(&world, car).is_ok());
    assert!(world.get::<Velocity>(car).is_some());

    // A model that is not loaded yet: nothing happens until it is.
    let late = AssetId(50);
    let waiting = world.spawn();
    world
        .insert(
            waiting,
            Vehicle {
                model: late,
                ..vehicle
            },
        )
        .unwrap();
    world
        .insert(waiting, WorldTransform::at(at(20.0, 5.0, 0.0)))
        .unwrap();
    world.run_schedule();
    assert!(chassis_body(&world, waiting).is_err());
    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    world
        .resource_mut::<VehicleModels>()
        .unwrap()
        .insert(late, model);
    world.run_schedule();
    assert!(chassis_body(&world, waiting).is_ok());
}

#[test]
fn fidelity_decides_whether_there_is_a_body() {
    let mut world = world();
    let moving = Velocity {
        linear: Vec3::new(0.0, 0.0, -15.0),
        angular: Vec3::ZERO,
    };
    let car = spawn_vehicle(
        &mut world,
        &VehicleSpawn {
            fidelity: Fidelity::Kinematic,
            velocity: moving,
            ..VehicleSpawn::at(CAR, WorldPos::ORIGIN)
        },
    )
    .unwrap();
    world.run_schedule();
    assert!(chassis_body(&world, car).is_err());
    assert_eq!(physics(&world).stats().colliders, 0);

    // Promoted: a body that starts at the speed the vehicle had.
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Full;
    world.run_schedule();
    assert_eq!(velocity(&world, car), moving.linear);

    // Demoted: no body, and no static one either.
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Kinematic;
    world.run_schedule();
    assert!(chassis_body(&world, car).is_err());
    let stats = physics(&world).stats();
    assert_eq!((stats.dynamic, stats.statics, stats.colliders), (0, 0, 0));
    assert_eq!(world.get::<Velocity>(car).unwrap().linear, moving.linear);
}

#[test]
fn reloading_a_model_keeps_its_vehicles_moving() {
    let mut world = world();
    let rolling = Vec3::new(0.0, 0.0, -30.0);
    let spawn = VehicleSpawn {
        velocity: Velocity {
            linear: rolling,
            angular: Vec3::ZERO,
        },
        ..VehicleSpawn::at(CAR, WorldPos::ORIGIN)
    };
    let car = spawn_vehicle(&mut world, &spawn).unwrap();
    for _ in 0..5 {
        world.run_schedule();
    }
    let before = world.get::<WorldTransform>(car).unwrap().position;
    let mut desc = in_vacuum(examples::car());
    desc.chassis.mass_kg = 2000.0;
    desc.chassis.half_extents_m = [1.0, 0.7, 2.5];
    let model = VehicleModel::new(desc).unwrap();
    world
        .resource_mut::<VehicleModels>()
        .unwrap()
        .insert(CAR, model);
    world.run_schedule();
    let body = chassis_body(&world, car).unwrap();
    assert!((physics(&world).mass(body).unwrap() - 2000.0).abs() < 1e-2);
    assert_eq!(velocity(&world, car), rolling);
    assert_eq!(
        world.get::<Collider>(car).unwrap().shape,
        ShapeRef::Box {
            half_extents: Vec3::new(1.0, 0.7, 2.5)
        }
    );
    let step = world
        .get::<WorldTransform>(car)
        .unwrap()
        .position
        .relative_to(before);
    assert!((step - rolling * (1.0 / 60.0)).length() < 1e-4, "{step:?}");

    // Taking the model out leaves the vehicles with the body they have.
    world.resource_mut::<VehicleModels>().unwrap().remove(CAR);
    world.run_schedule();
    assert_eq!(chassis_body(&world, car), Ok(body));
}

#[test]
fn a_games_collider_settings_are_kept() {
    let mut world = world();
    let car = spawn_vehicle(&mut world, &VehicleSpawn::at(CAR, WorldPos::ORIGIN)).unwrap();
    world.run_schedule();
    let body = chassis_body(&world, car).unwrap();
    world.get_mut::<Collider>(car).unwrap().user_tag = 5;
    world.run_schedule();
    assert_eq!(world.get::<Collider>(car).unwrap().user_tag, 5);
    assert_eq!(chassis_body(&world, car), Ok(body), "the same body");
}

/// The review's finding 3: neither a reloaded shape nor a time without a body loses them.
#[test]
fn a_games_collider_settings_outlive_the_shape_and_the_body() {
    let mut world = world();
    let car = spawn_vehicle(&mut world, &VehicleSpawn::at(CAR, WorldPos::ORIGIN)).unwrap();
    world.run_schedule();
    let set = |collider: &mut Collider| {
        collider.user_tag = 5;
        collider.layer = CollisionLayer::new(3).unwrap();
        collider.material = PhysicsMaterialId(2);
        collider.hit_relevant = true;
    };
    set(world.get_mut::<Collider>(car).unwrap());
    let expect = |world: &World, half: [f32; 3]| {
        let half_extents = Vec3::new(half[0], half[1], half[2]);
        let mut expected = Collider::new(ShapeRef::Box { half_extents });
        set(&mut expected);
        assert_eq!(world.get::<Collider>(car), Some(&expected));
        assert!(chassis_body(world, car).is_ok());
    };
    let reload = |world: &mut World, half: [f32; 3]| {
        let mut desc = examples::car().unwrap();
        desc.chassis.half_extents_m = half;
        let model = VehicleModel::new(desc).unwrap();
        world
            .resource_mut::<VehicleModels>()
            .unwrap()
            .insert(CAR, model);
    };
    let fidelity = |world: &mut World, to: Fidelity| {
        world.get_mut::<Vehicle>(car).unwrap().fidelity = to;
        world.run_schedule();
    };

    reload(&mut world, [1.0, 0.7, 2.5]);
    world.run_schedule();
    expect(&world, [1.0, 0.7, 2.5]);

    // Without a body, and through a snapshot taken then.
    fidelity(&mut world, Fidelity::Kinematic);
    assert!(world.get::<Collider>(car).is_none());
    let kept = world.snapshot_ron().unwrap();
    world.restore_ron(&kept).unwrap();
    fidelity(&mut world, Fidelity::Full);
    expect(&world, [1.0, 0.7, 2.5]);

    // Reloaded while it had none.
    fidelity(&mut world, Fidelity::Kinematic);
    reload(&mut world, [0.8, 0.6, 2.0]);
    fidelity(&mut world, Fidelity::Reduced);
    expect(&world, [0.8, 0.6, 2.0]);
}

#[test]
fn a_system_can_spawn_with_commands() {
    let mut world = world();
    fn spawner(
        mut commands: SpawnCommands,
        models: euc_ecs::Res<VehicleModels>,
        mut done: euc_ecs::Local<bool>,
    ) {
        if !*done {
            *done = true;
            spawn_vehicle_with(
                &mut commands,
                &models,
                &VehicleSpawn::at(CAR, WorldPos::ORIGIN),
            )
            .unwrap();
            let missing = VehicleSpawn::at(AssetId(99), WorldPos::ORIGIN);
            assert!(spawn_vehicle_with(&mut commands, &models, &missing).is_err());
        }
    }
    world.add_fn_system(spawner).unwrap();
    world.run_schedule();
    world.run_schedule();
    let vehicles: Vec<Entity> = world
        .query::<(Entity, &Vehicle)>()
        .iter(&world)
        .map(|v| v.0)
        .collect();
    assert_eq!(vehicles.len(), 1);
    assert!(chassis_body(&world, vehicles[0]).is_ok());
}

#[test]
fn the_plugin_needs_physics_and_runs_around_its_sync() {
    let mut bare = World::new(WorldDesc::default());
    assert_eq!(
        VehiclesPlugin.install(&mut bare),
        Err(VehicleError::NoPhysics)
    );
    let world = world();
    let order = world.planned_order(ScheduleLabel::Tick);
    let place = |name: &str| order.iter().position(|n| *n == name).unwrap();
    assert!(place(CHASSIS) < place(SYNC_IN));
    assert!(place(SYNC_IN) < place(SIMULATE));
    assert!(place(SIMULATE) < place(STEP));
    assert_eq!(
        world.schedule_report(ScheduleLabel::Tick).ambiguities.len(),
        0
    );
}

#[test]
fn a_vehicle_survives_a_world_snapshot() {
    let mut world = world();
    let car = spawn_vehicle(&mut world, &VehicleSpawn::at(CAR, at(1.0, 2.0, 3.0))).unwrap();
    world.get_mut::<VehicleInput>(car).unwrap().throttle = 0.5;
    world.run_schedule();
    let kept = world.snapshot_ron().unwrap();
    world.despawn(car).unwrap();
    world.run_schedule();
    assert_eq!(physics(&world).stats().dynamic, 0);
    world.restore_ron(&kept).unwrap();
    world.run_schedule();
    assert_eq!(world.get::<VehicleInput>(car).unwrap().throttle, 0.5);
    assert!(chassis_body(&world, car).is_ok());
    assert!(world.get::<RigidBody>(car).is_some());
}

#[test]
fn make_vehicle_is_spawn_vehicle() {
    let there = |world: &World, e: Entity| {
        (
            world.get::<Vehicle>(e).copied(),
            world.get::<VehicleInput>(e).copied(),
            world.get::<WorldTransform>(e).copied(),
            world.get::<Velocity>(e).copied(),
            world.get::<RigidBody>(e).copied(),
            world.get::<Collider>(e).cloned(),
        )
    };
    for fidelity in [Fidelity::Full, Fidelity::Reduced, Fidelity::Kinematic] {
        let mut world = world();
        let spawn = VehicleSpawn {
            fidelity,
            velocity: Velocity {
                linear: Vec3::new(0.0, 0.0, -4.0),
                ..Velocity::default()
            },
            ..VehicleSpawn::at(CAR, at(1.0, 2.0, 3.0))
        };
        let spawned = spawn_vehicle(&mut world, &spawn).unwrap();
        let made = world.spawn();
        euc_vehicles::make_vehicle(&mut world, made, &spawn).unwrap();
        assert!(there(&world, made).0.is_some());
        assert_eq!(there(&world, made), there(&world, spawned));
        world.run_schedule();
        assert_eq!(
            chassis_body(&world, made).is_ok(),
            chassis_body(&world, spawned).is_ok()
        );

        // Refused, and nothing has changed.
        let bare = world.spawn();
        let unknown = VehicleSpawn {
            model: AssetId(99),
            ..spawn
        };
        let refused = euc_vehicles::make_vehicle(&mut world, bare, &unknown);
        assert_eq!(refused, Err(VehicleError::UnknownModel(AssetId(99))));
        assert!(world.get::<WorldTransform>(bare).is_none());
        world.despawn(bare).unwrap();
        let vehicles = world.query::<&Vehicle>().iter(&world).count();
        assert!(euc_vehicles::make_vehicle(&mut world, bare, &spawn).is_err());
        assert_eq!(world.query::<&Vehicle>().iter(&world).count(), vehicles);
    }
}
