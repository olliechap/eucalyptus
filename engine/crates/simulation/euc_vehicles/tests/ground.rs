//! VEH-16: wheels on bodies that move and give way: beds, rafts, planks, other vehicles.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::{
    Collider, CombineMode, Joint, JointKind, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin,
    PhysicsWorld, PhysicsWorldDesc, RagdollBone, RagdollDesc, RagdollLimits, RigidBody, ShapeRef,
    SimJobs, StepMode, Velocity, WorldTransform,
};
use euc_vehicles::{
    chassis_body, examples, spawn_vehicle, Fidelity, TyreModelKind, Vehicle, VehicleDesc,
    VehicleFocus, VehicleInput, VehicleLod, VehicleModel, VehicleModels, VehicleSettings,
    VehicleSpawn, VehiclesPlugin, Wheels,
};

const CAR: AssetId = AssetId(1);
const G: f32 = 9.81;
const DT: f32 = 1.0 / 60.0;
/// Slides without friction on anything.
const SLICK: PhysicsMaterialId = PhysicsMaterialId(1);
const FULL: [Fidelity; 2] = [Fidelity::Full, Fidelity::Reduced];

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// A car that the air leaves alone.
fn car() -> VehicleDesc {
    let mut desc = examples::car().unwrap();
    desc.aero.drag_coefficient = 0.0;
    desc.aero.lift_by_speed.clear();
    desc
}

/// The height of the example car's origin over the ground it stands on.
fn ride() -> f32 {
    let desc = car();
    let axle = &desc.axles[0];
    let suspension = &axle.wheel.suspension;
    let load = desc.chassis.mass_kg * G / 4.0;
    suspension.rest_length_m + axle.wheel.radius_m
        - axle.position[1]
        - load / suspension.spring_n_per_m
}

fn empty(gravity: f32, workers: usize) -> World {
    stepped_by(StepMode::Full, gravity, workers)
}

fn stepped_by(mode: StepMode, gravity: f32, workers: usize) -> World {
    built(PhysicsWorldDesc::default(), mode, gravity, workers)
}

fn built(desc: PhysicsWorldDesc, mode: StepMode, gravity: f32, workers: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(workers));
    let mut desc = PhysicsWorldDesc {
        gravity: Vec3::new(0.0, -gravity, 0.0),
        ..desc
    };
    let slick = PhysicsMaterial {
        name: "slick".to_string(),
        static_friction: 0.0,
        dynamic_friction: 0.0,
        friction_combine: CombineMode::Min,
        ..PhysicsMaterial::default()
    };
    assert_eq!(desc.materials.add(slick), Ok(SLICK));
    let plugin = PhysicsPlugin::new(desc).with_step_mode(mode);
    plugin.install(&mut world).unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(CAR, VehicleModel::new(car()).unwrap());
    world
}

/// With a floor whose top is at 0.
fn floored() -> World {
    let mut world = empty(G, 0);
    lay_floor(&mut world);
    world
}

fn lay_floor(world: &mut World) {
    let floor = world.spawn();
    let place = WorldTransform::at(at(0.0, -1.0, 0.0));
    world.insert(floor, place).unwrap();
    let shape = ShapeRef::cuboid(Vec3::new(500.0, 1.0, 500.0));
    world.insert(floor, Collider::new(shape)).unwrap();
}

/// A dynamic box of this mass, by its half extents.
fn block(
    world: &mut World,
    place: WorldTransform,
    half: Vec3,
    kg: f32,
    material: PhysicsMaterialId,
    speed: Vec3,
) -> Entity {
    let entity = world.spawn();
    let (x, y, z) = (half.x * half.x, half.y * half.y, half.z * half.z);
    let mut body = RigidBody::dynamic();
    body.angular_damping = 0.0;
    body.mass = euc_physics::MassProps::Explicit {
        mass: kg,
        center_of_mass: Vec3::ZERO,
        inertia: Vec3::new(y + z, x + z, x + y) * (kg / 3.0),
    };
    world.insert(entity, place).unwrap();
    let collider = Collider {
        material,
        ..Collider::new(ShapeRef::cuboid(half))
    };
    world.insert(entity, collider).unwrap();
    world.insert(entity, body).unwrap();
    world.insert(entity, Velocity::default()).unwrap();
    // Its body is made as a tick starts; it goes on from here with its speed.
    world.run_schedule();
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(entity).unwrap();
    physics.set_velocity(body, speed, Vec3::ZERO).unwrap();
    entity
}

fn spawn(world: &mut World, place: WorldTransform, speed: Vec3, fidelity: Fidelity) -> Entity {
    let mut spawn = VehicleSpawn::at(CAR, place.position);
    spawn.rotation = place.rotation;
    spawn.velocity.linear = speed;
    spawn.fidelity = fidelity;
    spawn_vehicle(world, &spawn).unwrap()
}

fn drive(world: &mut World, car: Entity, input: VehicleInput) {
    world.insert(car, input).unwrap();
}

fn braked() -> VehicleInput {
    VehicleInput {
        brake: 1.0,
        handbrake: true,
        ..VehicleInput::default()
    }
}

fn throttle(throttle: f32) -> VehicleInput {
    VehicleInput {
        throttle,
        ..VehicleInput::default()
    }
}

fn place(world: &World, entity: Entity) -> WorldTransform {
    *world.get::<WorldTransform>(entity).unwrap()
}

fn velocity(world: &World, entity: Entity) -> Velocity {
    *world.get::<Velocity>(entity).unwrap()
}

/// Where `entity` is, as `on` sees it.
fn seen_from(world: &World, on: Entity, entity: Entity) -> Vec3 {
    let on = place(world, on);
    let entity = place(world, entity).position;
    on.rotation
        .inverse()
        .rotate(entity.relative_to(on.position))
}

fn push(world: &mut World, entity: Entity, impulse: Vec3) {
    let place = place(world, entity).position;
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(entity).unwrap();
    physics.apply_impulse(body, impulse, place).unwrap();
}

fn set_tyres(world: &mut World, tyres: TyreModelKind) {
    world.resource_mut::<VehicleSettings>().unwrap().tyre_model = tyres;
}

/// A car on a bed that slides, at a steady speed and gaining it, goes with the bed.
#[test]
fn a_bed_carries_a_car() {
    for tyres in TyreModelKind::ALL {
        for fidelity in FULL {
            for gains in [0.0, 3.0] {
                let mut world = floored();
                set_tyres(&mut world, tyres);
                let speed = Vec3::new(4.0, 0.0, -9.0);
                let bed = block(
                    &mut world,
                    WorldTransform::at(at(0.0, 0.5, 0.0)),
                    Vec3::new(2.0, 0.5, 5.0),
                    5000.0,
                    SLICK,
                    speed,
                );
                let start = WorldTransform::at(at(0.0, 1.0 + ride(), 0.0));
                let car = spawn(&mut world, start, speed, fidelity);
                drive(&mut world, car, braked());
                for _ in 0..60 {
                    world.run_schedule();
                }
                let was = seen_from(&world, bed, car);
                let mut most = 0.0f32;
                for _ in 0..600 {
                    push(
                        &mut world,
                        bed,
                        Vec3::new(0.0, 0.0, -gains * DT * (5000.0 + 1350.0)),
                    );
                    world.run_schedule();
                    let mut off = seen_from(&world, bed, car) - was;
                    off.y = 0.0;
                    most = most.max(off.length());
                }
                println!("{tyres:?} {fidelity:?}, {gains} m/s2: {most} m");
                assert!(world.get::<Wheels>(car).unwrap().stood_on(0).is_some());
                assert!(most < if gains == 0.0 { 0.01 } else { 0.02 }, "{most}");
            }
        }
    }
}

/// Parked for a minute on a bed that leans, held by the world.
#[test]
fn a_car_parks_on_a_leaning_bed() {
    for fidelity in FULL {
        let mut world = floored();
        let tilt = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.4), 10f32.to_radians());
        let bed_at = WorldTransform {
            position: at(0.0, 3.0, 0.0),
            rotation: tilt,
        };
        let half = Vec3::new(2.0, 0.5, 5.0);
        let bed = block(&mut world, bed_at, half, 3000.0, SLICK, Vec3::ZERO);
        let joint = world.spawn();
        let frame = Transform {
            translation: Vec3::new(0.0, 3.0, 0.0),
            rotation: tilt,
            ..Transform::IDENTITY
        };
        let fixed = Joint {
            body_a: bed,
            body_b: None,
            frame_a: Transform::IDENTITY,
            frame_b: frame,
            kind: JointKind::Fixed,
            break_force: None,
            break_torque: None,
        };
        world.insert(joint, fixed).unwrap();
        let start = WorldTransform {
            position: bed_at
                .position
                .offset(tilt.rotate(Vec3::Y) * (0.5 + ride())),
            rotation: tilt,
        };
        let car = spawn(&mut world, start, Vec3::ZERO, fidelity);
        drive(&mut world, car, braked());
        for _ in 0..180 {
            world.run_schedule();
        }
        let was = seen_from(&world, bed, car);
        for _ in 0..3600 {
            world.run_schedule();
        }
        let crept = (seen_from(&world, bed, car) - was).length();
        println!("{fidelity:?}: {crept} m in a minute");
        assert!(crept < 0.01, "{crept}");
    }
}

/// Without gravity's floor to push on, what the car gains the bed loses.
#[test]
fn the_pair_keeps_its_momentum() {
    for fidelity in FULL {
        let mut world = floored();
        let half = Vec3::new(3.0, 0.5, 40.0);
        let bed = block(
            &mut world,
            WorldTransform::at(at(0.0, 0.5, 0.0)),
            half,
            4000.0,
            SLICK,
            Vec3::ZERO,
        );
        let start = WorldTransform::at(at(0.0, 1.0 + ride(), 30.0));
        let car = spawn(&mut world, start, Vec3::ZERO, fidelity);
        let along = |world: &World| {
            let (car, bed) = (velocity(world, car).linear, velocity(world, bed).linear);
            car * 1350.0 + bed * 4000.0
        };
        for _ in 0..60 {
            world.run_schedule();
        }
        let mut fastest = 0.0f32;
        for tick in 0..300 {
            let input = if tick < 180 { throttle(1.0) } else { braked() };
            drive(&mut world, car, input);
            world.run_schedule();
            fastest = fastest.max(1350.0 * velocity(&world, car).linear.length());
        }
        let left = along(&world);
        let off = Vec3::new(left.x, 0.0, left.z).length();
        println!("{fidelity:?}: {off} N s of {fastest}");
        assert!(fastest > 5000.0 && off < 1e-3 * fastest, "{off}");
    }
}

/// A plank that lies on the road carries the car, and is hardly felt.
#[test]
fn a_car_stands_on_a_plank_and_rolls_over_one() {
    for kg in [10.0, 50.0, 200.0] {
        for fidelity in FULL {
            // Standing on it with every wheel.
            let mut world = floored();
            let half = Vec3::new(1.2, 0.02, 2.4);
            let lies = WorldTransform::at(at(0.0, 0.02, 0.0));
            let plank = block(
                &mut world,
                lies,
                half,
                kg,
                PhysicsMaterialId::DEFAULT,
                Vec3::ZERO,
            );
            for _ in 0..30 {
                world.run_schedule();
            }
            let start = WorldTransform::at(at(0.0, 0.04 + ride(), 0.0));
            let car = spawn(&mut world, start, Vec3::ZERO, fidelity);
            let mut flew = 0.0f32;
            for _ in 0..240 {
                world.run_schedule();
                flew = flew.max(velocity(&world, plank).linear.length());
            }
            let height = place(&world, car).position.0.y as f32;
            // On the floor itself, by the same drive.
            let mut bare = floored();
            let alone = spawn(
                &mut bare,
                WorldTransform::at(at(0.0, ride(), 0.0)),
                Vec3::ZERO,
                fidelity,
            );
            for _ in 0..240 {
                bare.run_schedule();
            }
            let sinks = place(&bare, alone).position.0.y as f32 + 0.04 - height;
            println!("{kg} kg, {fidelity:?}: {sinks} m low, thrown at {flew} m/s");
            assert!(sinks.abs() < 0.01, "{sinks}");

            // Across one at speed, against the same plank that nothing moves.
            let lowest = |fixed: bool| {
                let mut world = floored();
                let plank = block(
                    &mut world,
                    lies,
                    half,
                    kg,
                    PhysicsMaterialId::DEFAULT,
                    Vec3::ZERO,
                );
                if fixed {
                    world.insert(plank, RigidBody::fixed()).unwrap();
                }
                for _ in 0..30 {
                    world.run_schedule();
                }
                let start = WorldTransform::at(at(0.0, ride(), 8.0));
                let car = spawn(&mut world, start, Vec3::new(0.0, 0.0, -10.0), fidelity);
                let mut low = f32::MAX;
                let mut thrown = 0.0f32;
                for _ in 0..120 {
                    world.run_schedule();
                    low = low.min(place(&world, car).position.0.y as f32);
                    if !fixed {
                        thrown = thrown.max(velocity(&world, plank).linear.length());
                    }
                }
                (low, thrown)
            };
            let ((low, _), (gives, thrown)) = (lowest(true), lowest(false));
            println!("  over it: {} m lower, thrown at {thrown} m/s", low - gives);
            assert!(low - gives < 0.03);
        }
    }
}

/// A light body in the air under a wheel is not shot away.
#[test]
fn a_free_body_is_pushed_and_not_thrown() {
    for kg in [10.0, 50.0, 200.0] {
        for fidelity in FULL {
            for drift in [0.0, 3.0, -3.0] {
                let mut world = empty(0.0, 0);
                // Under all four wheels, which are pressed as if the car stood on it.
                let half = Vec3::new(1.2, 0.1, 2.4);
                let plank = block(
                    &mut world,
                    WorldTransform::at(at(0.0, -0.1, 0.0)),
                    half,
                    kg,
                    PhysicsMaterialId::DEFAULT,
                    Vec3::new(0.0, drift, 0.0),
                );
                let start = WorldTransform::at(at(0.0, ride(), 0.0));
                let car = spawn(&mut world, start, Vec3::ZERO, fidelity);
                let energy = |world: &World| {
                    let (a, b) = (velocity(world, car), velocity(world, plank));
                    0.5 * (1350.0 * a.linear.dot(a.linear) + kg * b.linear.dot(b.linear))
                };
                let had = 0.5 * kg * drift * drift;
                // What the four springs hold.
                let spring = &car_spring();
                let squeezed = 1350.0 * G / 4.0 / spring.0;
                let springs = 4.0 * 0.5 * spring.0 * squeezed * squeezed;
                let (mut most, mut fastest) = (0.0f32, 0.0f32);
                for _ in 0..120 {
                    world.run_schedule();
                    most = most.max(energy(&world));
                    fastest = fastest.max(velocity(&world, plank).linear.length());
                }
                println!(
                    "{kg} kg, {fidelity:?}, {drift} m/s: {most} J of {}, {fastest} m/s",
                    had + springs
                );
                assert!(most < had + springs + 1.0, "{most}");
                assert!(fastest < 3.5, "{fastest}");
            }
        }
    }
}

fn car_spring() -> (f32,) {
    (car().axles[0].wheel.suspension.spring_n_per_m,)
}

/// A see-saw goes down under a wheel that has passed its pivot.
#[test]
fn a_plank_tips_under_a_car() {
    let mut world = floored();
    let pivot = Vec3::new(0.0, 0.3, 0.0);
    let half = Vec3::new(1.5, 0.04, 4.0);
    let plank = block(
        &mut world,
        WorldTransform {
            position: at(0.0, 0.3, 0.0),
            rotation: Quat::from_axis_angle(Vec3::X, 0.06),
        },
        half,
        150.0,
        PhysicsMaterialId::DEFAULT,
        Vec3::ZERO,
    );
    let hinge = Joint {
        body_a: plank,
        body_b: None,
        frame_a: Transform::IDENTITY,
        frame_b: Transform {
            translation: pivot,
            ..Transform::IDENTITY
        },
        kind: JointKind::Revolute {
            axis: Vec3::X,
            limits: Some([-0.07, 0.07]),
        },
        break_force: None,
        break_torque: None,
    };
    let joint = world.spawn();
    world.insert(joint, hinge).unwrap();
    let start = WorldTransform::at(at(0.0, ride(), 9.0));
    let car = spawn(&mut world, start, Vec3::new(0.0, 0.0, -3.0), Fidelity::Full);
    let pitch = |world: &World| place(world, plank).rotation.rotate(-Vec3::Z).y;
    let (mut before, mut after) = (0.0f32, 0.0f32);
    for _ in 0..600 {
        drive(&mut world, car, throttle(0.15));
        world.run_schedule();
        let z = place(&world, car).position.0.z;
        if (1.5..2.5).contains(&z) {
            before = pitch(&world);
        }
        if (-2.5..-1.5).contains(&z) {
            after = pitch(&world);
        }
    }
    let end = place(&world, car).position;
    println!("far end at {before}, then {after}; the car at {end:?}");
    assert!(before > 0.05 && after < -0.05, "{before} {after}");
}

/// Cars on rafts, each a body that a spring to its waterline carries.
#[test]
fn cars_settle_on_a_raft() {
    for (kg, cars) in [
        (200.0, 1),
        (1000.0, 1),
        (200.0, 4),
        (1000.0, 4),
        (5000.0, 4),
    ] {
        let mut world = floored();
        let half = Vec3::new(4.0, 0.25, 6.0);
        let raft = block(
            &mut world,
            WorldTransform::at(at(0.0, 5.0, 0.0)),
            half,
            kg,
            SLICK,
            Vec3::ZERO,
        );
        let places = [(-2.0, -3.0), (2.0, 3.0), (2.0, -3.0), (-2.0, 3.0)];
        let shift = if cars == 1 { 2.0 } else { 0.0 };
        let cars: Vec<Entity> = places[..cars]
            .iter()
            .map(|(x, z)| {
                let (x, z) = if shift > 0.0 { (0.0, 0.0) } else { (*x, *z) };
                let start = WorldTransform::at(at(x, 5.25 + ride(), z));
                let car = spawn(&mut world, start, Vec3::ZERO, Fidelity::Full);
                drive(&mut world, car, braked());
                car
            })
            .collect();
        // Water at its corners: as much lift as it is deep.
        let rate = 30_000.0f32;
        let damping = 6.0 * kg;
        let here = |world: &World| -> Vec<WorldTransform> {
            cars.iter()
                .chain([&raft])
                .map(|e| place(world, *e))
                .collect()
        };
        let (mut moved, mut tilted) = (0.0f32, 0.0f32);
        let mut stood = Vec::new();
        let mut before = place(&world, raft);
        for tick in 0..1200 {
            let is = place(&world, raft);
            let was = std::mem::replace(&mut before, is);
            let physics = world.resource_mut::<PhysicsWorld>().unwrap();
            let body = physics.body_of(raft);
            for (x, z) in [(-4.0, -6.0), (4.0, -6.0), (-4.0, 6.0), (4.0, 6.0)] {
                let Some(body) = body else { continue };
                let arm = is.rotation.rotate(Vec3::new(x, 0.0, z));
                let corner = is.position.offset(arm);
                // By where it went: at rest under gravity physics leaves a body a speed of 0.06 m/s.
                let from = was
                    .position
                    .offset(was.rotation.rotate(Vec3::new(x, 0.0, z)));
                let speed = corner.relative_to(from) * (1.0 / DT);
                let deep = (5.0 - corner.0.y as f32).max(0.0);
                let lift = (rate * deep - damping * speed.y).max(0.0);
                physics
                    .apply_impulse(body, Vec3::new(0.0, lift * DT, 0.0), corner)
                    .unwrap();
            }
            world.run_schedule();
            if tick == 900 {
                stood = here(&world);
            }
            if tick > 900 {
                for (is, was) in here(&world).iter().zip(&stood) {
                    moved = moved.max(is.position.relative_to(was.position).length());
                    let turned = euc_math::quant::quat_angle_degrees(is.rotation, was.rotation);
                    tilted = tilted.max(turned);
                }
            }
        }
        let weight = (kg + 1350.0 * cars.len() as f32) * G;
        let deep = 5.0 - place(&world, raft).position.0.y as f32;
        let by_hand = weight / (4.0 * rate);
        println!(
            "{kg} kg, {} cars: {deep} m deep, by hand {by_hand}; moves {moved} m and {tilted} degrees in 5 s",
            cars.len()
        );
        assert!((deep - by_hand).abs() < 0.01 && moved < 0.002 && tilted < 0.05);
    }
}

/// A car on the bed of another vehicle, which carries it over the ground.
#[test]
fn a_car_rides_on_a_car() {
    for fidelity in FULL {
        let mut world = floored();
        let mut truck = car();
        truck.chassis.mass_kg = 9000.0;
        truck.chassis.inertia = [30_000.0, 32_000.0, 8_000.0];
        for axle in &mut truck.axles {
            axle.position[2] *= 2.5;
            axle.half_track_m = 1.4;
            axle.brake_torque_nm *= 7.0;
            axle.anti_roll_n_per_m *= 7.0;
            let wheel = &mut axle.wheel;
            wheel.suspension.spring_n_per_m *= 7.0;
            wheel.suspension.bump_damping *= 7.0;
            wheel.suspension.rebound_damping *= 7.0;
            wheel.suspension.bump_stop_n_per_m *= 7.0;
            wheel.tyre.nominal_load_n *= 7.0;
            wheel.tyre.longitudinal_stiffness *= 7.0;
            wheel.tyre.cornering_stiffness *= 7.0;
        }
        let model = VehicleModel::new(truck.clone()).unwrap();
        world
            .resource_mut::<VehicleModels>()
            .unwrap()
            .insert(AssetId(2), model);
        let mut spawned = VehicleSpawn::at(AssetId(2), at(0.0, ride(), 0.0));
        spawned.velocity.linear.z = -10.0;
        spawned.fidelity = fidelity;
        let truck = spawn_vehicle(&mut world, &spawned).unwrap();
        // Its bed is a wide slab on top of it.
        let shape = ShapeRef::cuboid(Vec3::new(1.6, 0.6, 4.5));
        let collider = Collider::new(shape);
        world.insert(truck, collider).unwrap();
        for _ in 0..30 {
            world.run_schedule();
        }
        let top = place(&world, truck).position;
        let start = WorldTransform::at(top.offset(Vec3::new(0.0, 0.6 + ride(), 0.0)));
        let speed = velocity(&world, truck).linear;
        let car = spawn(&mut world, start, speed, fidelity);
        drive(&mut world, car, braked());
        for _ in 0..90 {
            world.run_schedule();
        }
        let was = seen_from(&world, truck, car);
        let mut most = 0.0f32;
        for tick in 0..480 {
            let input = VehicleInput {
                steer: if (120..300).contains(&tick) {
                    0.15
                } else {
                    0.0
                },
                brake: if tick > 360 { 0.2 } else { 0.0 },
                ..VehicleInput::default()
            };
            drive(&mut world, truck, input);
            world.run_schedule();
            let off = seen_from(&world, truck, car) - was;
            most = most.max(Vec3::new(off.x, 0.0, off.z).length());
        }
        println!(
            "{fidelity:?}: {most} m on the bed; it goes {:?}",
            velocity(&world, truck)
        );
        assert!(most < 0.05, "{most}");
    }
}

/// How far off its height a car that stands on a plank gets, up or down, where a lift or a truck
/// carries both: at rest and from `after` seconds after that has gathered `climb` in a second.
fn carried_off(
    desc: PhysicsWorldDesc,
    kg: f32,
    (by_truck, climb): (bool, f32),
    fidelity: Fidelity,
    (after, seconds): (f32, usize),
) -> f32 {
    let mut world = built(desc, StepMode::Full, G, 0);
    lay_floor(&mut world);
    let half = Vec3::new(3.0, 0.2, 4.0);
    let lies = WorldTransform::at(at(0.0, 0.2, 0.0));
    let rough = PhysicsMaterialId::DEFAULT;
    let carrier = if by_truck {
        block(&mut world, lies, half, 5000.0, rough, Vec3::ZERO)
    } else {
        let lift = world.spawn();
        world.insert(lift, lies).unwrap();
        world
            .insert(lift, Collider::new(ShapeRef::cuboid(half)))
            .unwrap();
        world.insert(lift, RigidBody::kinematic()).unwrap();
        lift
    };
    let plank = WorldTransform::at(at(0.0, 0.42, 0.0));
    let half = Vec3::new(1.2, 0.02, 2.4);
    block(&mut world, plank, half, kg, rough, Vec3::ZERO);
    let start = WorldTransform::at(at(0.0, 0.44 + ride(), 0.0));
    let car = spawn(&mut world, start, Vec3::ZERO, fidelity);
    drive(&mut world, car, braked());
    let mut most = 0.0f32;
    for tick in 0..60 * seconds {
        let t = (tick as f32 - 180.0).max(0.0) * DT;
        if by_truck && climb > 0.0 && t > 0.0 {
            // Its own engine, which holds it up as well.
            let up = Vec3::new(0.0, climb * t.min(1.0) + G * DT, 0.0);
            let physics = world.resource_mut::<PhysicsWorld>().unwrap();
            let body = physics.body_of(carrier).unwrap();
            physics.set_velocity(body, up, Vec3::ZERO).unwrap();
        } else if !by_truck {
            let up = climb * if t < 1.0 { 0.5 * t * t } else { t - 0.5 };
            let place = WorldTransform::at(at(0.0, 0.2 + up, 0.0));
            world.insert(carrier, place).unwrap();
        }
        world.run_schedule();
        if (120..180).contains(&tick) || t > 1.0 + after {
            let above = seen_from(&world, carrier, car).y - 0.24 - ride();
            most = most.max(above.abs());
        }
        if tick >= 120 {
            let above = seen_from(&world, carrier, car).y - 0.24 - ride();
            // While the ground gathers speed it squats.
            assert!(above.abs() < 0.15, "{above}");
        }
    }
    println!("{kg} kg, truck {by_truck}, {climb} m/s, {fidelity:?}: {most} m off");
    most
}

/// A plank on a lift or a truck, at rest and climbing at 3 m/s, carries a car as one on a road does.
#[test]
fn a_plank_on_what_moves_carries_a_car() {
    for kg in [50.0, 200.0] {
        for way in [(false, 0.0), (false, 3.0), (true, 0.0), (true, 3.0)] {
            for fidelity in FULL {
                let desc = PhysicsWorldDesc::default();
                let most = carried_off(desc, kg, way, fidelity, (2.0, 12));
                assert!(most < 0.01, "{most}");
            }
        }
    }
}

/// And one of 10 kg, on the in-house step. The backend's soft contacts give way under it: 17 cm. While the ground gathers speed the
/// dampers feel it late on so light a plank, and the car takes four seconds to come up again.
#[test]
fn a_light_plank_on_what_moves_carries_a_car() {
    for way in [(false, 0.0), (false, 3.0), (true, 0.0), (true, 3.0)] {
        for fidelity in FULL {
            let desc = PhysicsWorldDesc {
                in_house_detection: true,
                in_house_step: true,
                ..PhysicsWorldDesc::default()
            };
            let most = carried_off(desc, 10.0, way, fidelity, (4.5, 30));
            assert!(most < 0.01, "{most}");
        }
    }
}

/// A sheet that lies on the road jumps about under a car's wheels, and does not carry it: the
/// assists go by the road.
#[test]
fn a_loose_sheet_does_not_turn_the_wheel() {
    let mut world = floored();
    let half = Vec3::new(3.0, 0.01, 12.0);
    let lies = WorldTransform::at(at(0.0, 0.01, 0.0));
    block(
        &mut world,
        lies,
        half,
        5.0,
        PhysicsMaterialId::DEFAULT,
        Vec3::ZERO,
    );
    for _ in 0..30 {
        world.run_schedule();
    }
    let start = WorldTransform::at(at(0.0, ride(), 18.0));
    let speed = Vec3::new(0.0, 0.0, -14.0);
    let car = spawn(&mut world, start, speed, Fidelity::Full);
    drive(&mut world, car, throttle(0.5));
    let mut on = 0;
    for _ in 0..150 {
        world.run_schedule();
        let wheels = world.get::<Wheels>(car).unwrap();
        on += usize::from((0..4).all(|w| wheels.stood_on(w).is_some()));
        for wheel in wheels.states() {
            assert_eq!(wheel.steer_rad, 0.0);
        }
    }
    assert!(on > 30, "{on} ticks on it");
}

/// What a car that stands braked on a bridge does in the last 5 of 20 seconds.
struct Stood {
    end: WorldPos,
    /// How far the car creeps, and how far the middle of the deck goes up and down, in metres.
    creeps: f32,
    sways: f32,
}

/// A car drives onto twelve planks that are joined end to end between two banks, `slack` nearer than the planks are long, and
/// brakes past `stop`.
fn on_a_bridge(desc: PhysicsWorldDesc, slack: f32, stop: f64) -> Stood {
    let mut world = built(desc, StepMode::Full, G, 0);
    for z in [-15.0, 15.0] {
        let bank = world.spawn();
        world
            .insert(bank, WorldTransform::at(at(0.0, 4.0, z)))
            .unwrap();
        let shape = ShapeRef::cuboid(Vec3::new(4.0, 1.0, 9.0));
        world.insert(bank, Collider::new(shape)).unwrap();
    }
    // Twelve planks of a metre each over the gap of 12 m, held at both ends by the world.
    let half = Vec3::new(1.5, 0.05, 0.49);
    let planks: Vec<Entity> = (0..12)
        .map(|i| {
            let z = 5.5 - i as f32;
            let place = WorldTransform::at(at(0.0, 4.95, z));
            block(&mut world, place, half, 60.0, SLICK, Vec3::ZERO)
        })
        .collect();
    let edge = |x: f32, z: f32| Transform {
        translation: Vec3::new(x, 0.0, z),
        ..Transform::IDENTITY
    };
    let join = |world: &mut World, a: Entity, b: Option<Entity>, frames: [Transform; 2]| {
        let joint = Joint {
            body_a: a,
            body_b: b,
            frame_a: frames[0],
            frame_b: frames[1],
            kind: JointKind::Spherical,
            break_force: None,
            break_torque: None,
        };
        let entity = world.spawn();
        world.insert(entity, joint).unwrap();
    };
    for x in [-1.4, 1.4] {
        for pair in planks.windows(2) {
            let frames = [edge(x, -0.5), edge(x, 0.5)];
            join(&mut world, pair[0], Some(pair[1]), frames);
        }
        for (plank, side) in [(planks[0], 0.5), (planks[11], -0.5)] {
            let mut bank = edge(x, side * (12.0 - slack));
            bank.translation.y = 4.95;
            join(&mut world, plank, None, [edge(x, side), bank]);
        }
    }
    let start = WorldTransform::at(at(0.0, 5.0 + ride(), 9.0));
    // Not all at the same pace, or two that stop near each other would stop in the same tick.
    let speed = Vec3::new(0.0, 0.0, -3.0 - 0.1 * (stop as f32 * 7.0).fract());
    let car = spawn(&mut world, start, speed, Fidelity::Full);
    let mut stood = None;
    let mut creeps = 0.0f32;
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    for tick in 0..1200 {
        let z = place(&world, car).position.0.z;
        let input = if z > stop { throttle(0.1) } else { braked() };
        drive(&mut world, car, input);
        world.run_schedule();
        if tick >= 900 {
            let deck = place(&world, planks[5]).position.0.y;
            (low, high) = (low.min(deck), high.max(deck));
            let is = place(&world, car).position;
            creeps = creeps.max(is.relative_to(*stood.get_or_insert(is)).length());
        }
    }
    Stood {
        end: place(&world, car).position,
        creeps,
        sways: (high - low) as f32,
    }
}

/// Planks joined end to end between two banks.
#[test]
fn a_car_crosses_a_plank_bridge_and_stands_on_it() {
    let Stood { end, creeps, sways } = on_a_bridge(PhysicsWorldDesc::default(), 0.0, 1.0);
    println!("on the bridge at {end:?}, creeps {creeps} m and sways {sways} m in 5 s");
    assert!(end.0.z.abs() < 4.0 && end.0.y > 3.0);
    assert!(creeps < 0.01, "{creeps}");
}

/// However little slack the deck has, neither it nor the car trembles. One start in each of these places in a debug build; the
/// backend's deck goes up and down by up to 13 mm.
#[test]
fn a_loaded_bridge_lies_still() {
    let starts = if cfg!(debug_assertions) { 1 } else { 24 };
    for slack in [0.0, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.3] {
        let desc = PhysicsWorldDesc {
            in_house_detection: true,
            in_house_step: true,
            ..PhysicsWorldDesc::default()
        };
        let stop = |i: i32| 0.4 + 0.053 * f64::from(i);
        let runs: Vec<Stood> = (0..starts)
            .map(|i| on_a_bridge(desc.clone(), slack, stop(i)))
            .collect();
        let sorted = |of: fn(&Stood) -> f32| {
            let mut each: Vec<f32> = runs.iter().map(of).collect();
            each.sort_by(f32::total_cmp);
            (each[each.len() / 2], each[each.len() - 1])
        };
        let (sways, creeps) = (sorted(|r| r.sways), sorted(|r| r.creeps));
        println!("{slack} m of slack: sways {sways:?}, creeps {creeps:?}");
        assert!(sways.0 < 0.004 && sways.1 < 0.01, "{sways:?}");
        assert!(creeps.1 < 0.01, "{creeps:?}");
    }
}

/// A car on a loose plank in the air, both turning: only they push each other.
#[test]
fn the_pair_keeps_its_turning() {
    for fidelity in FULL {
        let mut world = empty(0.0, 0);
        let half = Vec3::new(1.2, 0.1, 2.4);
        let rough = PhysicsMaterialId::DEFAULT;
        let lies = WorldTransform::at(at(0.0, -0.1, 0.0));
        let plank = block(&mut world, lies, half, 900.0, rough, Vec3::ZERO);
        let start = WorldTransform::at(at(0.3, ride(), 0.2));
        let car = spawn(&mut world, start, Vec3::new(0.5, 0.0, -1.0), fidelity);
        drive(&mut world, car, braked());
        let turning = |world: &World| {
            let physics = world.resource::<PhysicsWorld>().unwrap();
            let [x, y, z] = self::car().chassis.inertia;
            let slab = Vec3::new(0.01 + 5.76, 1.44 + 5.76, 1.44 + 0.01) * 300.0;
            let each = [(car, 1350.0, Vec3::new(x, y, z)), (plank, 900.0, slab)];
            each.map(|(entity, kg, inertia)| {
                let body = physics.body_of(entity).unwrap();
                let moves = physics.body_motion(body).unwrap();
                let spins = moves.rotation.inverse().rotate(moves.angular);
                let own = Vec3::new(
                    spins.x * inertia.x,
                    spins.y * inertia.y,
                    spins.z * inertia.z,
                );
                let arm = moves.centre_of_mass.relative_to(WorldPos::ORIGIN);
                (
                    moves.rotation.rotate(own) + arm.cross(moves.linear * kg),
                    moves.linear * kg,
                )
            })
        };
        world.run_schedule();
        let sum = |[a, b]: [(Vec3, Vec3); 2]| (a.0 + b.0, a.1 + b.1);
        let had = sum(turning(&world));
        let (mut off, mut most) = ((0.0f32, 0.0f32), 0.0f32);
        for _ in 0..90 {
            world.run_schedule();
            let each = turning(&world);
            let now = sum(each);
            off.0 = off.0.max((now.0 - had.0).length());
            off.1 = off.1.max((now.1 - had.1).length());
            most = most.max(each[1].0.length());
        }
        println!("{fidelity:?}: {off:?} of {most} N m s");
        assert!(most > 100.0);
        assert!(off.0 < 1e-3 * most && off.1 < 1e-3 * most, "{off:?}");
    }
}

/// A Reduced vehicle that rolls steadily steps every other tick. Whichever of the two it comes onto
/// a plank in, it steps every tick there.
#[test]
fn a_reduced_car_comes_onto_a_plank_on_either_tick() {
    let mut lows = Vec::new();
    for phase in 0..4 {
        let mut world = floored();
        let half = Vec3::new(1.2, 0.02, 2.4);
        let rough = PhysicsMaterialId::DEFAULT;
        let lies = WorldTransform::at(at(0.0, 0.02, 0.0));
        let plank = block(&mut world, lies, half, 50.0, rough, Vec3::ZERO);
        // Half a tick's way further on each time.
        let z = 20.0 - 0.5 * phase as f32 * 10.0 * DT;
        let start = WorldTransform::at(at(0.0, ride(), z));
        let speed = Vec3::new(0.0, 0.0, -10.0);
        let car = spawn(&mut world, start, speed, Fidelity::Reduced);
        let on = {
            let physics = world.resource::<PhysicsWorld>().unwrap();
            physics.body_of(plank).unwrap()
        };
        world.run_schedule();
        let (mut steps, mut before, mut stood) = (0, 0, 0);
        let (mut low, mut flew) = (f32::INFINITY, 0.0f32);
        for _ in 0..240 {
            let was = *world.get::<Wheels>(car).unwrap();
            world.run_schedule();
            let wheels = *world.get::<Wheels>(car).unwrap();
            let is_on = (0..4).any(|w| wheels.stood_on(w) == Some(on));
            before += u32::from(stood == 0 && !is_on);
            steps += u32::from(stood == 0 && !is_on && wheels != was);
            if is_on {
                assert!(wheels != was, "every tick");
                stood += 1;
                low = low.min(place(&world, car).position.0.y as f32);
                flew = flew.max(velocity(&world, plank).linear.length());
            }
        }
        println!(
            "{phase}: {steps} steps in {before} ticks, then {stood} on it; {low} m, {flew} m/s"
        );
        assert!(steps < before * 3 / 4 && stood > 30, "{steps} of {before}");
        assert!(flew < 1.0, "{flew}");
        lows.push(low);
    }
    let spread = lows
        .iter()
        .fold(0.0f32, |s, low| s.max((low - lows[0]).abs()));
    assert!(spread < 0.005, "{lows:?}");
}

/// A parked car far away keeps its body for as long as another stands on it, and so does that one.
#[test]
fn a_vehicle_that_carries_another_keeps_its_body() {
    let mut world = floored();
    let mut stand = |y: f32| {
        let place = WorldTransform::at(at(0.0, y, 0.0));
        let car = spawn(&mut world, place, Vec3::ZERO, Fidelity::Reduced);
        world.insert(car, VehicleLod::default()).unwrap();
        drive(&mut world, car, braked());
        car
    };
    let under = stand(ride());
    let over = stand(2.0 * ride() + 0.6);
    // The lower one's roof.
    let roof = Collider::new(ShapeRef::cuboid(Vec3::new(1.6, 0.6, 3.0)));
    world.insert(under, roof).unwrap();
    let focus = world.resource_mut::<VehicleFocus>().unwrap();
    focus.0.push(at(0.0, 600.0, 0.0));
    for _ in 0..300 {
        world.run_schedule();
    }
    let body = chassis_body(&world, under).unwrap();
    assert_eq!(world.get::<Wheels>(over).unwrap().stood_on(0), Some(body));
    for car in [under, over] {
        assert_eq!(
            world.get::<Vehicle>(car).unwrap().fidelity,
            Fidelity::Reduced
        );
    }
    world.despawn(over).unwrap();
    for _ in 0..240 {
        world.run_schedule();
    }
    let left = world.get::<Vehicle>(under).unwrap().fidelity;
    assert_eq!(left, Fidelity::Kinematic);
}

/// What a car stands on is taken away: it drops onto the floor, and its wheels forget the body.
#[test]
fn a_car_drops_when_its_ground_is_taken_away() {
    for fidelity in FULL {
        let mut world = floored();
        let half = Vec3::new(2.0, 0.25, 3.0);
        let lies = WorldTransform::at(at(0.0, 0.25, 0.0));
        let slab = block(&mut world, lies, half, 500.0, SLICK, Vec3::ZERO);
        let start = WorldTransform::at(at(0.0, 0.5 + ride(), 0.0));
        let car = spawn(&mut world, start, Vec3::ZERO, fidelity);
        for _ in 0..120 {
            world.run_schedule();
        }
        assert!(world.get::<Wheels>(car).unwrap().stood_on(0).is_some());
        world.despawn(slab).unwrap();
        for tick in 0..240 {
            world.run_schedule();
            let wheels = world.get::<Wheels>(car).unwrap();
            assert!((0..4).all(|w| wheels.stood_on(w).is_none()), "{tick}");
        }
        let height = place(&world, car).position.0.y as f32;
        assert!((height - ride()).abs() < 0.02, "{height}");
    }
}

/// A game that steps some of the bodies itself leaves the others where they are: they are ground
/// that stands still, and no pushes pile up in them.
#[test]
fn a_body_that_is_not_stepped_is_not_pushed() {
    let mut world = stepped_by(StepMode::External, G, 0);
    lay_floor(&mut world);
    let half = Vec3::new(2.0, 0.25, 3.0);
    let lies = WorldTransform::at(at(0.0, 0.25, 0.0));
    let slab = block(&mut world, lies, half, 500.0, SLICK, Vec3::X);
    let start = WorldTransform::at(at(0.0, 0.5 + ride(), 0.0));
    let car = spawn(&mut world, start, Vec3::ZERO, Fidelity::Full);
    let jobs = SimJobs::new(0);
    for tick in 0..120 {
        world.run_schedule();
        assert_eq!(world.get::<Wheels>(car).unwrap().stood_on(0), None);
        assert_eq!(world.get::<Wheels>(car).unwrap().grounded(), 4, "{tick}");
        let physics = world.resource_mut::<PhysicsWorld>().unwrap();
        let [slab, body] = [slab, car].map(|entity| physics.body_of(entity).unwrap());
        assert_eq!(physics.body_velocity(slab), Some((Vec3::X, Vec3::ZERO)));
        physics
            .step_subset(&jobs.0, f64::from(DT), &[body])
            .unwrap();
        let (went, _) = physics.body_velocity(body).unwrap();
        assert!(went.length() < 0.3, "{went:?}");
    }
}

/// Over a body that lies on the road, slowly, then with a hard stop on it.
#[test]
fn a_car_drives_over_a_ragdoll() {
    let bone = |name: &str, parent: Option<usize>, z: f32, long: f32, radius: f32, mass: f32| {
        RagdollBone {
            name: name.to_string(),
            parent,
            rest: Transform {
                translation: Vec3::new(0.0, 0.0, z),
                ..Transform::IDENTITY
            },
            from: Vec3::ZERO,
            to: Vec3::new(0.0, 0.0, long),
            radius,
            mass,
            limits: RagdollLimits::cone(Vec3::Z, 0.6, 0.3),
        }
    };
    let desc = RagdollDesc::new(vec![
        bone("chest", None, 0.0, 0.4, 0.14, 40.0),
        bone("head", Some(0), 0.55, 0.05, 0.1, 5.0),
        bone("thigh", Some(0), -0.45, 0.4, 0.08, 9.0),
        bone("shin", Some(2), -0.9, 0.4, 0.06, 5.0),
    ]);
    for fidelity in FULL {
        for (speed, stops) in [(3.0, false), (12.0, false), (8.0, true)] {
            let mut world = floored();
            world.run_schedule();
            // Across the way, under the left wheels.
            let physics = world.resource_mut::<PhysicsWorld>().unwrap();
            let across = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
            let poses: Vec<_> = desc
                .bones
                .iter()
                .map(|bone| {
                    let off = across.rotate(bone.rest.translation);
                    (at(-0.7, 0.16, 0.0).offset(off), across)
                })
                .collect();
            let doll = physics.spawn_ragdoll(&desc, &poses, &[]).unwrap();
            let start = WorldTransform::at(at(0.0, ride(), 0.2 * speed + 4.0));
            let car = spawn(&mut world, start, Vec3::new(0.0, 0.0, -speed), fidelity);
            let kinetic = |world: &World| {
                let physics = world.resource::<PhysicsWorld>().unwrap();
                let mut joules = 0.5 * 1350.0 * velocity(world, car).linear.length().powi(2);
                for (body, bone) in doll.bodies.iter().zip(&desc.bones) {
                    let (linear, angular) = physics.body_velocity(*body).unwrap();
                    assert!(linear.length().is_finite() && angular.length().is_finite());
                    joules += 0.5 * bone.mass * linear.length().powi(2);
                }
                joules
            };
            let centres = |world: &World| -> Vec<WorldPos> {
                let physics = world.resource::<PhysicsWorld>().unwrap();
                let motions = doll.bodies.iter().map(|body| physics.body_motion(*body));
                motions
                    .map(|motion| motion.unwrap().centre_of_mass)
                    .collect()
            };
            let mut were = centres(&world);
            let (mut met, mut most, mut flew) = (false, 0.0f32, 0.0f32);
            let had = 0.5 * 1350.0 * speed * speed;
            for _ in 0..300 {
                let z = place(&world, car).position.0.z;
                if stops && z < 1.5 {
                    drive(&mut world, car, braked());
                }
                world.run_schedule();
                let wheels = world.get::<Wheels>(car).unwrap();
                met |= (0..4).any(|w| {
                    let on = wheels.stood_on(w);
                    on.is_some_and(|on| doll.bodies.contains(&on))
                });
                most = most.max(kinetic(&world));
                // By where they go: physics reports any speed for a light body that is pinned.
                let now = centres(&world);
                for (now, was) in now.iter().zip(std::mem::replace(&mut were, now.clone())) {
                    flew = flew.max(now.relative_to(was).length() / DT);
                }
            }
            println!("{fidelity:?}, {speed} m/s: {most} J of {had}, a bone at {flew} m/s");
            assert!(met, "a wheel stood on it");
            assert!(most < had * 1.02 + 100.0, "{most} of {had}");
            // The one ray of a Reduced wheel meets a limb as a step as high as it is thick, and
            // a light body is pushed out by as much within a tick, never by more.
            assert!(flew < speed + 0.28 / DT, "{flew}");
        }
    }
}

/// Pairs of cars, Full and Reduced, on slabs of 50 to 1,150 kg that lie or slide on the floor.
fn mixed(workers: usize) -> (World, Vec<Entity>) {
    let mut world = empty(G, workers);
    lay_floor(&mut world);
    let rough = PhysicsMaterialId::DEFAULT;
    let mut cars = Vec::new();
    for row in 0..12 {
        let x = 12.0 * row as f32;
        let half = Vec3::new(3.0, 0.1 + 0.02 * row as f32, 5.0);
        let lies = WorldTransform::at(at(x, half.y, 0.0));
        let material = if row % 2 == 0 { SLICK } else { rough };
        block(
            &mut world,
            lies,
            half,
            50.0 + 100.0 * row as f32,
            material,
            Vec3::ZERO,
        );
        // Two on it, that drive off it and about.
        for (z, fidelity) in [(2.5, FULL[row % 2]), (-2.5, FULL[row / 2 % 2])] {
            let start = WorldTransform::at(at(x, 2.0 * half.y + ride(), z));
            let speed = Vec3::new(0.0, 0.0, -1.0);
            cars.push(spawn(&mut world, start, speed, fidelity));
        }
    }
    (world, cars)
}

fn mix(world: &mut World, cars: &[Entity], tick: usize) {
    for (index, car) in cars.iter().enumerate() {
        let input = match (tick + 5 * index) / 40 % 3 {
            0 => throttle(0.5),
            1 => braked(),
            _ => VehicleInput {
                steer: 0.3,
                throttle: 0.3,
                ..VehicleInput::default()
            },
        };
        drive(world, *car, input);
    }
    world.run_schedule();
}

fn hashes(world: &World) -> (u64, u64) {
    let physics = world.resource::<PhysicsWorld>().unwrap().state_hash();
    (world.state_hash().unwrap(), physics)
}

#[test]
fn moving_ground_is_the_same_on_any_number_of_workers() {
    let run = |workers: usize| {
        let (mut world, cars) = mixed(workers);
        let mut met = 0;
        for tick in 0..200 {
            mix(&mut world, &cars, tick);
            let on = |car: &&Entity| {
                let wheels = world.get::<Wheels>(**car).unwrap();
                (0..4).any(|w| wheels.stood_on(w).is_some())
            };
            met = met.max(cars.iter().filter(on).count());
        }
        println!("{met} at once");
        assert!(met > 12, "{met} cars on moving ground at once");
        hashes(&world)
    };
    let alone = run(1);
    for workers in [0, 4, 14] {
        assert_eq!(run(workers), alone, "{workers} workers");
    }
}

/// What a wheel stood on comes back with a snapshot, on any tick.
#[test]
fn a_restore_on_moving_ground_repeats() {
    let (mut world, cars) = mixed(0);
    let mut saved = Vec::new();
    for tick in 0..200 {
        if tick > 60 && tick % 17 > 14 {
            let ecs = world.snapshot_ron().unwrap();
            let physics = world.resource::<PhysicsWorld>().unwrap().snapshot();
            saved.push((tick, ecs, physics));
        }
        mix(&mut world, &cars, tick);
    }
    let hash = hashes(&world);
    for (from, ecs, physics) in saved {
        world.restore_ron(&ecs).unwrap();
        let live = world.resource_mut::<PhysicsWorld>().unwrap();
        live.restore(&physics).unwrap();
        for tick in from..200 {
            mix(&mut world, &cars, tick);
        }
        assert_eq!(hashes(&world), hash, "from {from}");
    }
}
