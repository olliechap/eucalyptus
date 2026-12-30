//! POP-28: a vehicle on its path with a kinematic body, which people, shots and loose things meet.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    drawn_transform, publish_tick_alpha, BodyKind, Collider, CollisionLayer, MassProps,
    PhysicsMaterialId, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, RigidBody, ShapeRef, SimJobs,
    TickRecorder, Velocity, WorldTransform,
};
use euc_vehicles::{
    can_follow_path, damage_vehicle, examples, give_path_body, has_path_body, leave_path,
    spawn_standing_vehicle, spawn_vehicle, take_path, take_path_body, DamageComponentId,
    ExternalVehicle, Fidelity, KinematicPath, Vehicle, VehicleError, VehicleInput, VehicleModel,
    VehicleModels, VehicleSpawn, VehiclesPlugin, Wheels,
};

const HATCHBACK: AssetId = AssetId(1);
const TRUCK: AssetId = AssetId(2);

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    for (id, desc) in [
        (HATCHBACK, examples::hatchback()),
        (TRUCK, examples::truck()),
    ] {
        models.insert(id, VehicleModel::new(desc.unwrap()).unwrap());
    }
    world
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

fn fixed(world: &mut World, middle: WorldPos, rotation: Quat, half: Vec3) -> Entity {
    let entity = world.spawn();
    let place = WorldTransform {
        position: middle,
        rotation,
    };
    world.insert(entity, place).unwrap();
    world
        .insert(entity, Collider::new(ShapeRef::cuboid(half)))
        .unwrap();
    entity
}

fn ground(world: &mut World) {
    let half = Vec3::new(400.0, 1.0, 400.0);
    fixed(world, at(0.0, -1.0, 0.0), Quat::IDENTITY, half);
}

fn crate_at(world: &mut World, x: f32, z: f32, half_m: f32) -> Entity {
    let shape = ShapeRef::cuboid(Vec3::new(half_m, half_m, half_m));
    let entity = fixed(world, at(x, half_m, z), Quat::IDENTITY, Vec3::ONE);
    world.insert(entity, Collider::new(shape)).unwrap();
    let body = RigidBody {
        mass: MassProps::Explicit {
            mass: 20.0,
            center_of_mass: Vec3::ZERO,
            inertia: Vec3::ONE * (20.0 / 6.0 * 4.0 * half_m * half_m),
        },
        ..RigidBody::dynamic()
    };
    world.insert(entity, body).unwrap();
    entity
}

/// A vehicle on a path, `ahead_m` along it.
fn on(
    world: &mut World,
    model: AssetId,
    points: &[WorldPos],
    ahead_m: f32,
    speed_mps: f32,
) -> Entity {
    let path = KinematicPath::new(points, speed_mps).unwrap();
    let spawn = VehicleSpawn {
        fidelity: Fidelity::Kinematic,
        ..VehicleSpawn::at(model, points[0])
    };
    let vehicle = spawn_vehicle(world, &spawn).unwrap();
    world.insert(vehicle, path.starting_at(ahead_m)).unwrap();
    vehicle
}

/// Straight, round a bend of 8 m, straight and up a slope.
fn winding() -> Vec<WorldPos> {
    let mut points = vec![at(0.0, 0.0, 60.0)];
    for k in 0..=24 {
        let turn = std::f32::consts::FRAC_PI_2 * k as f32 / 24.0;
        points.push(at(8.0 - 8.0 * turn.cos(), 0.0, -8.0 * turn.sin()));
    }
    points.extend([at(40.0, 0.0, -8.0), at(100.0, 6.0, -8.0)]);
    points
}

fn straight() -> [WorldPos; 2] {
    [at(0.0, 0.0, 200.0), at(0.0, 0.0, -200.0)]
}

fn pose(world: &World, entity: Entity) -> WorldTransform {
    *world.get::<WorldTransform>(entity).unwrap()
}

fn velocity(world: &World, entity: Entity) -> Velocity {
    world.get::<Velocity>(entity).copied().unwrap_or_default()
}

/// Where physics has an entity's body, and which kind it is.
fn body(world: &World, entity: Entity) -> Option<(WorldPos, BodyKind)> {
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let body = physics.body_of(entity)?;
    let place = physics.body_pose(body)?;
    Some((place.0, physics.body_kind(body)?))
}

#[test]
fn a_body_goes_with_its_path() {
    let points = winding();
    let mut worlds = [world(), world()];
    let cars = worlds
        .each_mut()
        .map(|world| on(world, HATCHBACK, &points, 5.0, 14.0));
    give_path_body(&mut worlds[0], cars[0]).unwrap();
    let mut most = 0.0f32;
    for tick in 0..11 * 60 {
        for world in &mut worlds {
            world.run_schedule();
        }
        let [with, without] = [0, 1].map(|k| pose(&worlds[k], cars[k]));
        let off = with.position.distance(without.position);
        assert!(off < 1.0e-3, "tick {tick}: {off} m from one without a body");
        let (place, kind) = body(&worlds[0], cars[0]).unwrap();
        assert_eq!(kind, BodyKind::Kinematic);
        assert!(place.distance(with.position) < 1.0e-3, "tick {tick}");
        assert!(body(&worlds[1], cars[1]).is_none());
        let [a, b] = [0, 1].map(|k| velocity(&worlds[k], cars[k]));
        most = most.max((a.linear - b.linear).length());
    }
    println!("velocities differ by at most {most} m/s");
    assert!(most < 0.01, "{most} m/s");
    assert!(pose(&worlds[0], cars[0]).position.0.y > 5.0);
}

#[test]
fn it_comes_and_goes() {
    let mut world = world();
    ground(&mut world);
    let car = on(&mut world, HATCHBACK, &straight(), 5.0, 14.0);
    give_path_body(&mut world, car).unwrap();
    world.run_schedule();
    let collider = world.get_mut::<Collider>(car).unwrap();
    collider.material = PhysicsMaterialId(3);
    collider.layer = CollisionLayer::new(5).unwrap();
    collider.user_tag = 77;
    let had = world.get::<Collider>(car).cloned();
    let bodies = |world: &World| world.resource::<PhysicsWorld>().unwrap().bodies().len();
    let with = bodies(&world);
    for round in 0..20 {
        take_path_body(&mut world, car);
        assert!(!has_path_body(&world, car));
        for _ in 0..=round % 3 {
            world.run_schedule();
        }
        assert!(world.get::<RigidBody>(car).is_none() && world.get::<Collider>(car).is_none());
        assert_eq!(bodies(&world), with - 1, "round {round}");
        give_path_body(&mut world, car).unwrap();
        give_path_body(&mut world, car).unwrap();
        for _ in 0..=round % 2 {
            world.run_schedule();
        }
        assert!(has_path_body(&world, car) && world.get::<Wheels>(car).is_none());
        assert_eq!(bodies(&world), with, "round {round}");
        assert_eq!(world.get::<Collider>(car).cloned(), had, "round {round}");
    }
}

#[test]
fn not_into_somebody() {
    let mut world = world();
    ground(&mut world);
    // A kerb under its bumper, and a ramp that its nose is in.
    let kerb = Vec3::new(0.3, 0.3, 40.0);
    fixed(&mut world, at(0.7, 0.05, 0.0), Quat::IDENTITY, kerb);
    let stands = |world: &mut World, x: f32| {
        let points = [at(x, 0.0, 50.0), at(x, 0.0, -50.0)];
        on(world, HATCHBACK, &points, 50.0, 0.0)
    };
    let [free, person, loose] = [0.0, 10.0, 20.0].map(|x| stands(&mut world, x));
    let ramp = Quat::from_axis_angle(Vec3::X, 0.2);
    let block = Vec3::new(1.0, 1.0, 3.0);
    fixed(&mut world, at(30.0, -0.3, -1.0), ramp, block);
    let on_ramp = stands(&mut world, 30.0);
    let somebody = fixed(&mut world, at(10.0, 0.9, 1.0), Quat::IDENTITY, Vec3::ONE);
    let capsule = Collider::new(ShapeRef::capsule(0.55, 0.35));
    world.insert(somebody, capsule).unwrap();
    world.insert(somebody, RigidBody::kinematic()).unwrap();
    let thing = crate_at(&mut world, 20.0, 1.0, 0.25);
    let body = RigidBody {
        gravity_scale: 0.0,
        ..RigidBody::dynamic()
    };
    world.insert(thing, body).unwrap();
    world.get_mut::<WorldTransform>(thing).unwrap().position = at(20.0, 0.6, 1.0);
    world.run_schedule();
    give_path_body(&mut world, free).unwrap();
    give_path_body(&mut world, on_ramp).unwrap();
    for (car, other) in [(person, somebody), (loose, thing)] {
        let why = give_path_body(&mut world, car);
        assert!(matches!(why, Err(VehicleError::CannotPlace(e, _)) if e == car));
        assert!(!has_path_body(&world, car));
        world.get_mut::<WorldTransform>(other).unwrap().position = at(60.0, 1.0, 0.0);
        world.run_schedule();
        give_path_body(&mut world, car).unwrap();
    }
    // Nor one that has its own, that a network moves, or that is no vehicle.
    let own = spawn_standing_vehicle(
        &mut world,
        HATCHBACK,
        at(-20.0, 0.0, 0.0),
        0.0,
        Fidelity::Full,
    );
    assert!(give_path_body(&mut world, own.unwrap()).is_err());
    let far = stands(&mut world, -40.0);
    world.insert(far, ExternalVehicle::Followed).unwrap();
    assert!(give_path_body(&mut world, far).is_err());
    assert!(give_path_body(&mut world, thing).is_err());
    let unknown = stands(&mut world, -50.0);
    world.get_mut::<Vehicle>(unknown).unwrap().model = AssetId(99);
    let why = give_path_body(&mut world, unknown);
    assert_eq!(why, Err(VehicleError::UnknownModel(AssetId(99))));
}

#[test]
fn a_crate_in_the_road() {
    // A crate of 0.5 m, smaller ones that a car passes over, and of 0.7 and 0.8 m before a
    // lorry, which passes over the first and takes the other low at its front.
    // On the backend's step what sleeps wakes a tick late, and a fast car is over it by then (PHYS-87).
    let in_house = PhysicsWorldDesc::default().in_house_step;
    let car = [0.25f32, 0.15, 0.1, 0.05].map(|half_m| (HATCHBACK, half_m, false));
    let others = [
        (HATCHBACK, 0.25, true),
        (TRUCK, 0.35, false),
        (TRUCK, 0.4, false),
    ];
    for (model, half_m, kept_awake) in car.into_iter().chain(others) {
        let mut worlds = [world(), world()];
        let mut things = Vec::new();
        let cars = worlds.each_mut().map(|world| {
            ground(world);
            let car = on(world, model, &straight(), 5.0, 14.0);
            give_path_body(world, car).unwrap();
            car
        });
        for z in [170.0, 140.0] {
            things.push(crate_at(&mut worlds[0], 0.3, z, half_m));
        }
        let mut fastest = 0.0f32;
        for tick in 0..10 * 60 {
            if kept_awake {
                let physics = worlds[0].resource_mut::<PhysicsWorld>().unwrap();
                for thing in &things {
                    // None before the first tick.
                    if let Some(body) = physics.body_of(*thing) {
                        physics.wake_up(body).unwrap();
                    }
                }
            }
            for world in &mut worlds {
                world.run_schedule();
            }
            let [with, without] = [0, 1].map(|k| pose(&worlds[k], cars[k]));
            assert_eq!(with, without, "tick {tick}");
            for thing in &things {
                let mps = velocity_of(&worlds[0], *thing);
                assert!(mps.is_finite(), "{half_m} m, tick {tick}");
                fastest = fastest.max(mps);
            }
        }
        println!(
            "{model:?}, a crate of {} m, kept awake: {kept_awake}: at most {fastest} m/s",
            2.0 * half_m
        );
        assert!(fastest < 28.0, "{half_m} m: {fastest} m/s");
        if half_m == 0.25 && (kept_awake || in_house) {
            assert!(
                fastest > 10.0,
                "it was not thrown, kept awake: {kept_awake}"
            );
        }
    }
}

fn velocity_of(world: &World, entity: Entity) -> f32 {
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let body = physics.body_of(entity).unwrap();
    physics.body_velocity(body).unwrap().0.length()
}

#[test]
fn a_car_between_a_lorry_and_a_wall() {
    let mut world = world();
    ground(&mut world);
    let wall = Vec3::new(5.0, 3.0, 0.5);
    fixed(&mut world, at(0.0, 3.0, 100.0), Quat::IDENTITY, wall);
    let lorry = on(&mut world, TRUCK, &straight(), 5.0, 0.0);
    // It comes from the other side, so that the wall is behind the player's car.
    let points = [at(0.0, 0.0, 40.0), at(0.0, 0.0, 130.0)];
    world
        .insert(lorry, KinematicPath::new(&points, 3.0).unwrap())
        .unwrap();
    give_path_body(&mut world, lorry).unwrap();
    world.run_schedule();
    let place = at(0.4, 0.0, 90.0);
    let car = spawn_standing_vehicle(&mut world, HATCHBACK, place, 0.3, Fidelity::Full).unwrap();
    let mut fastest = 0.0f32;
    for tick in 0..30 * 60 {
        world.run_schedule();
        let mps = velocity_of(&world, car);
        assert!(mps.is_finite(), "tick {tick}");
        fastest = fastest.max(mps);
    }
    println!(
        "at most {fastest} m/s, ends at {:?}",
        pose(&world, car).position
    );
    assert!(fastest < 10.0, "{fastest} m/s");
}

#[test]
fn it_can_become_a_real_one() {
    let mut world = world();
    ground(&mut world);
    let car = on(&mut world, HATCHBACK, &straight(), 5.0, 14.0);
    give_path_body(&mut world, car).unwrap();
    for _ in 0..60 {
        world.run_schedule();
    }
    let was = pose(&world, car).position;
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Reduced;
    world.remove::<KinematicPath>(car).unwrap();
    world.run_schedule();
    let (place, kind) = body(&world, car).unwrap();
    assert_eq!(kind, BodyKind::Dynamic);
    let mps = velocity(&world, car).linear.length();
    assert!((mps - 14.0).abs() < 0.2, "{mps} m/s");
    let off = place.distance(was.offset(-Vec3::Z * (14.0 / 60.0)));
    assert!(off < 0.05, "{off} m");
}

#[test]
fn drawn_as_before() {
    let mut world = world();
    ground(&mut world);
    let mut recorder = TickRecorder::new();
    publish_tick_alpha(&mut world, 1.0, 1, 1);
    let car = on(&mut world, HATCHBACK, &straight(), 5.0, 14.0);
    let mut last: Option<f64> = None;
    let mut frames = 0;
    for tick in 0..10 * 60 {
        match tick % 50 {
            20 => give_path_body(&mut world, car).unwrap(),
            45 => take_path_body(&mut world, car),
            _ => {}
        }
        recorder.record(&mut world);
        world.run_schedule();
        for third in 0..3 {
            publish_tick_alpha(&mut world, third as f32 / 3.0, u32::from(third == 0), 0);
            let z = drawn_transform(&world, car).unwrap().position.0.z;
            // In its first tick it is put on its path, and drawn there until the next begins.
            if let Some(last) = last.filter(|_| tick > 1) {
                let step = last - z;
                assert!(
                    (step - 0.0778).abs() < 0.01,
                    "tick {tick}.{third}: {step} m"
                );
                frames += 1;
            }
            last = Some(z);
        }
    }
    assert!(frames > 1_700);
}

fn brakes() -> VehicleInput {
    VehicleInput {
        brake: 1.0,
        ..VehicleInput::default()
    }
}

/// How far a car goes until it stands.
fn until_it_stands(world: &mut World, car: Entity) -> f64 {
    let from = pose(world, car).position;
    let mut ticks = 0;
    while velocity(world, car).linear.length() > 0.05 {
        world.run_schedule();
        ticks += 1;
        assert!(ticks < 600, "it does not stand");
    }
    pose(world, car).position.distance(from)
}

#[test]
fn a_vehicle_leaves_a_path_that_is_not_on_the_ground() {
    let half = Vec3::new(400.0, 1.0, 400.0);
    let height = |world: &World, car| pose(world, car).position.0.y;
    let on_ground = |up_m: f32| {
        let mut world = world();
        fixed(&mut world, at(0.0, up_m - 1.0, 0.0), Quat::IDENTITY, half);
        let car = on(&mut world, HATCHBACK, &straight(), 20.0, 14.0);
        give_path_body(&mut world, car).unwrap();
        for _ in 0..30 {
            world.run_schedule();
        }
        leave_path(&mut world, car, VehicleInput::default()).unwrap();
        (world, car)
    };
    let (mut level, car) = on_ground(0.0);
    for _ in 0..240 {
        level.run_schedule();
    }
    let stands = height(&level, car);
    for up_m in [0.0, 0.1, 0.25, -0.1, -0.25] {
        let (mut world, car) = on_ground(up_m);
        let settled = stands + f64::from(up_m);
        let (mut fastest, mut highest, mut lowest) = (0.0f32, f64::MIN, f64::MAX);
        let mut unsettled = 0;
        for tick in 1..=240 {
            world.run_schedule();
            fastest = fastest.max(velocity(&world, car).linear.y);
            let over = height(&world, car) - settled;
            highest = highest.max(over);
            lowest = lowest.min(over);
            if over.abs() > 0.02 {
                unsettled = tick;
            }
        }
        println!(
            "ground {up_m} m over the path: up at {fastest} m/s, {lowest} to {highest} m over \
             where it settles, settled after {unsettled} ticks"
        );
        assert!(fastest < 1.5 && highest < 0.3, "{up_m}");
        assert!(unsettled < 120, "{up_m}");
    }
}

#[test]
fn a_vehicle_leaves_its_path() {
    // Flat and straight, a bend of 30 m, and up and down a slope of 8 %.
    let bend = |k: i32| {
        let turn = std::f32::consts::PI * k as f32 / 60.0;
        at(30.0 - 30.0 * turn.cos(), 0.0, -30.0 * turn.sin())
    };
    let slope = |z: f32| at(0.0, -0.08 * z, z);
    let ways: [(&str, Vec<WorldPos>); 4] = [
        ("straight", straight().to_vec()),
        ("bend", (0..=60).map(bend).collect()),
        ("up", vec![slope(200.0), slope(-200.0)]),
        ("down", vec![slope(-200.0), slope(200.0)]),
    ];
    for (name, points) in ways {
        let new = || {
            let mut world = world();
            if points[0].0.y == 0.0 {
                ground(&mut world);
            } else {
                let tilt = Quat::from_axis_angle(Vec3::X, 0.08f32.atan());
                let middle = WorldPos::ORIGIN.offset(tilt.rotate(-Vec3::Y));
                let half = Vec3::new(50.0, 1.0, 400.0);
                fixed(&mut world, middle, tilt, half);
            }
            world
        };
        let mut worlds = [new(), new()];
        let cars = worlds.each_mut().map(|world| {
            let car = on(world, HATCHBACK, &points, 20.0, 14.0);
            give_path_body(world, car).unwrap();
            for _ in 0..30 {
                world.run_schedule();
            }
            car
        });
        // One leaves with nothing pressed, so that what the change itself does is seen.
        leave_path(&mut worlds[0], cars[0], VehicleInput::default()).unwrap();
        for world in &mut worlds {
            world.run_schedule();
        }
        let [left, on_path] = [0, 1].map(|k| pose(&worlds[k], cars[k]).position);
        let [mps, path_mps] = [0, 1].map(|k| velocity(&worlds[k], cars[k]).linear);
        let (off_m, off_mps) = (left.distance(on_path), (mps - path_mps).length());
        println!("{name}: {off_m} m and {off_mps} m/s off its path");
        assert!(off_m < 0.05 && off_mps < 0.3, "{name}");
        let world = &worlds[0];
        assert_eq!(body(world, cars[0]).unwrap().1, BodyKind::Dynamic);
        assert!(!has_path_body(world, cars[0]));
        assert!(world.get::<KinematicPath>(cars[0]).is_none());
        assert!(world.get::<Wheels>(cars[0]).is_some());

        // The other brakes from its path at once, beside one that was real all along.
        leave_path(&mut worlds[1], cars[1], brakes()).unwrap();
        let place = pose(&worlds[1], cars[1]);
        let start = velocity(&worlds[1], cars[1]);
        let mut world = new();
        let spawn = VehicleSpawn {
            rotation: place.rotation,
            velocity: Velocity {
                linear: start.linear,
                ..Velocity::default()
            },
            fidelity: Fidelity::Reduced,
            ..VehicleSpawn::at(HATCHBACK, place.position)
        };
        let real = spawn_vehicle(&mut world, &spawn).unwrap();
        for _ in 0..30 {
            world.run_schedule();
        }
        let real_mps = velocity(&world, real).linear.length();
        world.insert(real, brakes()).unwrap();
        let wanted =
            until_it_stands(&mut world, real) * f64::from(start.linear.length() / real_mps).powi(2);
        let took = until_it_stands(&mut worlds[1], cars[1]);
        println!("{name}: stands after {took} m, a real one after {wanted} m");
        assert!((took / wanted - 1.0).abs() < 0.15, "{name}");
    }

    // Who does not leave, and nothing has changed.
    let mut world = world();
    ground(&mut world);
    let car = on(&mut world, HATCHBACK, &straight(), 5.0, 14.0);
    let in_air = [at(0.0, 30.0, 200.0), at(0.0, 30.0, -200.0)];
    let flies = on(&mut world, HATCHBACK, &in_air, 5.0, 14.0);
    give_path_body(&mut world, flies).unwrap();
    world.run_schedule();
    world.insert(car, ExternalVehicle::Followed).unwrap();
    for no in [car, flies] {
        let why = leave_path(&mut world, no, brakes());
        assert!(matches!(why, Err(VehicleError::CannotPlace(e, _)) if e == no));
        assert!(world.get::<KinematicPath>(no).is_some() && world.get::<Wheels>(no).is_none());
    }
    assert!(has_path_body(&world, flies));
    world.remove::<ExternalVehicle>(car).unwrap();
    leave_path(&mut world, car, brakes()).unwrap();
    assert!(
        leave_path(&mut world, car, brakes()).is_err(),
        "it has left"
    );
    let nothing = world.spawn();
    assert!(leave_path(&mut world, nothing, brakes()).is_err());

    // Whole enough: with a dent, not with a burst tyre.
    assert!(can_follow_path(&world, flies) && !can_follow_path(&world, nothing));
    let desc = examples::hatchback().unwrap();
    let part = |name: &str| {
        let at = desc.damage.components.iter().position(|c| c.name == name);
        DamageComponentId(at.unwrap() as u8)
    };
    damage_vehicle(&mut world, flies, part("engine"), 40.0, None).unwrap();
    assert!(can_follow_path(&world, flies));
    damage_vehicle(&mut world, flies, part("tyre_front_left"), 1.0e4, None).unwrap();
    assert!(!can_follow_path(&world, flies));
}

/// The way over the ground between two places, and what is left of it up and down.
fn step_m(from: &WorldTransform, to: &WorldTransform) -> f32 {
    to.position.relative_to(from.position).length()
}

#[test]
fn a_standing_vehicle_takes_a_path() {
    for (model, fidelity, waits) in [
        (HATCHBACK, Fidelity::Reduced, 300),
        (HATCHBACK, Fidelity::Reduced, 30),
        (HATCHBACK, Fidelity::Reduced, 31),
        (TRUCK, Fidelity::Reduced, 300),
        (HATCHBACK, Fidelity::Full, 300),
    ] {
        let mut world = world();
        ground(&mut world);
        let mut recorder = TickRecorder::new();
        publish_tick_alpha(&mut world, 1.0, 1, 1);
        let yaw = 0.8f32.to_radians();
        let place = at(0.04, 0.0, 100.0);
        world.run_schedule();
        let car = spawn_standing_vehicle(&mut world, model, place, yaw, fidelity).unwrap();
        world.insert(car, brakes()).unwrap();
        for _ in 0..waits {
            recorder.record(&mut world);
            world.run_schedule();
        }
        let mut before = pose(&world, car);
        let mut drawn = before;
        let path = KinematicPath::new(&straight(), 0.0).unwrap();
        take_path(&mut world, car, path).unwrap();
        assert!(has_path_body(&world, car));
        let mut most = 0.0f32;
        for tick in 0..600 {
            recorder.record(&mut world);
            world.run_schedule();
            for half in 0..2 {
                publish_tick_alpha(&mut world, half as f32 / 2.0, u32::from(half == 0), 0);
                let now = drawn_transform(&world, car).unwrap();
                most = most.max(step_m(&drawn, &now));
                drawn = now;
            }
            let now = pose(&world, car);
            let (_, kind) = body(&world, car).unwrap();
            assert_eq!(kind, BodyKind::Kinematic, "tick {tick}");
            assert!(world.get::<Wheels>(car).is_none());
            most = most.max(step_m(&before, &now));
            before = now;
        }
        println!("{model:?} {fidelity:?} after {waits} ticks: {most} m in a tick at most");
        assert!(most < 0.001, "{most} m");
        // Where one that was always on the path stands.
        let along = world.get::<KinematicPath>(car).unwrap().travelled_m();
        take_path_body(&mut world, car);
        let always = on(&mut world, model, &straight(), along, 0.0);
        world.run_schedule();
        let (now, there) = (pose(&world, car), pose(&world, always));
        let off_m = step_m(&now, &there);
        assert!(off_m < 0.001, "{off_m} m off its path");
        assert!(now.rotation.dot(there.rotation).abs() > 1.0 - 1.0e-6);
        // And it drives.
        world.get_mut::<KinematicPath>(car).unwrap().speed_mps = 5.0;
        for _ in 0..180 {
            world.run_schedule();
        }
        let went = before.position.0.z - pose(&world, car).position.0.z;
        assert!((10.0..15.1).contains(&went), "{went} m in 3 s");
    }
}

#[test]
fn a_rolling_vehicle_takes_a_path() {
    let mut world = world();
    ground(&mut world);
    let car = on(&mut world, HATCHBACK, &straight(), 5.0, 10.0);
    world.run_schedule();
    leave_path(&mut world, car, VehicleInput::default()).unwrap();
    for _ in 0..90 {
        world.run_schedule();
    }
    let path = KinematicPath::new(&straight(), 9.0).unwrap();
    let refused = (0..3)
        .take_while(|_| {
            let took = take_path(&mut world, car, path.clone());
            if took.is_err() {
                world.run_schedule();
            }
            took.is_err()
        })
        .count();
    assert!(refused <= 1, "{refused}");
    let (mut last, mut mps) = (pose(&world, car), velocity(&world, car).linear);
    for tick in 0..120 {
        world.run_schedule();
        let (now, new) = (pose(&world, car), velocity(&world, car).linear);
        // The velocity that physics tells of a body is 0 in the tick in which it becomes another kind.
        if tick > 1 {
            assert!((new - mps).length() < 0.1, "tick {tick}: {mps:?} {new:?}");
        }
        assert!(step_m(&last, &now) < 0.18, "tick {tick}");
        (last, mps) = (now, new);
    }
    assert!((mps.length() - 9.0).abs() < 0.05, "{mps:?}");
}

#[test]
fn who_takes_no_path() {
    let mut world = world();
    ground(&mut world);
    let path = |x: f32| {
        let points = [at(x, 0.0, 50.0), at(x, 0.0, -50.0)];
        KinematicPath::new(&points, 0.0).unwrap()
    };
    world.run_schedule();
    let stands = |world: &mut World, x: f32| {
        let place = at(x, 0.0, 0.0);
        spawn_standing_vehicle(world, HATCHBACK, place, 0.0, Fidelity::Reduced).unwrap()
    };
    let xs = [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
    let cars = xs.map(|x| stands(&mut world, x));
    let [networked, broken, flying, on_a_raft, beside, crowded, free] = cars;
    let raft = Vec3::new(3.0, 0.1, 5.0);
    let raft = fixed(&mut world, at(30.0, 0.1, 0.0), Quat::IDENTITY, raft);
    world.insert(raft, RigidBody::dynamic()).unwrap();
    world
        .get_mut::<WorldTransform>(on_a_raft)
        .unwrap()
        .position
        .0
        .y += 0.2;
    for _ in 0..120 {
        world.run_schedule();
    }
    world.insert(networked, ExternalVehicle::Followed).unwrap();
    let desc = examples::hatchback().unwrap();
    let tyre = |c: &euc_vehicles::DamageComponentDesc| c.name == "tyre_front_left";
    let tyre = desc.damage.components.iter().position(tyre).unwrap();
    damage_vehicle(
        &mut world,
        broken,
        DamageComponentId(tyre as u8),
        1.0e4,
        None,
    )
    .unwrap();
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let up = physics.body_of(flying).unwrap();
    physics
        .set_velocity(up, Vec3::new(0.0, 5.0, 0.0), Vec3::ZERO)
        .unwrap();
    for _ in 0..12 {
        world.run_schedule();
    }
    let somebody = fixed(&mut world, at(50.0, 0.9, 1.0), Quat::IDENTITY, Vec3::ONE);
    let capsule = Collider::new(ShapeRef::capsule(0.55, 0.35));
    world.insert(somebody, capsule).unwrap();
    world.insert(somebody, RigidBody::kinematic()).unwrap();
    world.run_schedule();
    for (car, x) in [
        (networked, 0.0),
        (broken, 10.0),
        (flying, 20.0),
        (on_a_raft, 30.0),
        (beside, 43.1),
        (crowded, 50.0),
    ] {
        let had = (pose(&world, car), world.get::<Wheels>(car).copied());
        let why = take_path(&mut world, car, path(x));
        println!("{x}: {why:?}");
        assert!(matches!(why, Err(VehicleError::CannotPlace(e, _)) if e == car));
        assert_eq!(
            world.get::<Vehicle>(car).unwrap().fidelity,
            Fidelity::Reduced
        );
        assert!(world.get::<KinematicPath>(car).is_none() && !has_path_body(&world, car));
        assert_eq!(had, (pose(&world, car), world.get::<Wheels>(car).copied()));
    }
    take_path(&mut world, free, path(60.0)).unwrap();
    assert!(take_path(&mut world, free, path(60.0)).is_err());
    let nothing = world.spawn();
    assert!(take_path(&mut world, nothing, path(0.0)).is_err());
}
