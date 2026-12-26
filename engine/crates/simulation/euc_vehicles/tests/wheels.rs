//! VEH-03: wheel contacts, suspension and the standstill hold, on a stepped world.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{
    BodyHandle, Collider, MaterialTable, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin,
    PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray, RigidBody, SceneQuery, ShapeRef, SimJobs,
    SurfaceType, Velocity, WorldTransform,
};
use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
use euc_vehicles::{
    chassis_body, examples, spawn_vehicle, step_vehicle, AeroDesc, AssistDesc, AssistMask,
    ChassisKinematics, DamageEffects, Fidelity, SurfaceGrip, SurfaceGripTable, TyreModelKind,
    Vehicle, VehicleDesc, VehicleError, VehicleInput, VehicleModel, VehicleModels, VehicleSettings,
    VehicleSpawn, VehicleStepContext, VehiclesPlugin, WheelState, Wheels, SETTING_KEYS,
};

const CAR: AssetId = AssetId(1);
const CART: AssetId = AssetId(2);
const TEST: AssetId = AssetId(3);
const DT: f32 = 1.0 / 60.0;
const G: f32 = 9.81;

/// The example car without assists or air, so that what is measured is its wheels' work alone.
/// `tests/assists.rs` and `tests/handling.rs` have the whole of it.
fn bare_car() -> VehicleDesc {
    let mut desc = examples::car().unwrap();
    desc.assists = AssistDesc {
        abs: false,
        tcs: false,
        esc: false,
        steering: false,
        countersteer: false,
        ..desc.assists
    };
    desc.aero = AeroDesc {
        drag_coefficient: 0.0,
        lift_by_speed: Vec::new(),
        ..desc.aero
    };
    desc
}

fn world_with(desc: PhysicsWorldDesc) -> World {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(desc).install(&mut world).unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    add_model(&mut world, CAR, bare_car());
    add_model(&mut world, CART, examples::gravity_cart().unwrap());
    world
}

fn world() -> World {
    world_with(PhysicsWorldDesc::default())
}

fn add_model(world: &mut World, id: AssetId, desc: VehicleDesc) {
    let model = VehicleModel::new(desc).unwrap();
    world
        .resource_mut::<VehicleModels>()
        .unwrap()
        .insert(id, model);
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn solid(world: &mut World, position: WorldPos, rotation: Quat, half: Vec3) -> Entity {
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform { position, rotation })
        .unwrap();
    world
        .insert(entity, Collider::new(ShapeRef::Box { half_extents: half }))
        .unwrap();
    entity
}

/// Level ground with its top at 0: slabs of 100 m, a street wide enough to slide on.
fn floor(world: &mut World) -> Vec<Entity> {
    let mut slabs = Vec::new();
    for x in -1..=1 {
        for z in -8..=2 {
            slabs.push(solid(
                world,
                at(f64::from(x) * 100.0, -1.0, f64::from(z) * 100.0),
                Quat::IDENTITY,
                Vec3::new(50.0, 1.0, 50.0),
            ));
        }
    }
    slabs
}

/// The height of the chassis' origin above level ground with the wheels just touching.
fn ride_height(desc: &VehicleDesc) -> f64 {
    let axle = &desc.axles[0];
    f64::from(axle.wheel.suspension.rest_length_m + axle.wheel.radius_m - axle.position[1])
}

fn spawn(world: &mut World, model: AssetId, position: WorldPos, rotation: Quat, v: Vec3) -> Entity {
    spawn_vehicle(
        world,
        &VehicleSpawn {
            rotation,
            velocity: Velocity {
                linear: v,
                angular: Vec3::ZERO,
            },
            ..VehicleSpawn::at(model, position)
        },
    )
    .unwrap()
}

/// The example car on the floor, at `speed` along −Z.
fn car_at(world: &mut World, speed: f32) -> Entity {
    let y = ride_height(&bare_car()) - 0.08;
    let ahead = Vec3::new(0.0, 0.0, -speed);
    spawn(world, CAR, at(0.0, y, 0.0), Quat::IDENTITY, ahead)
}

fn run(world: &mut World, ticks: usize) {
    for _ in 0..ticks {
        world.run_schedule();
    }
}

fn pose(world: &World, entity: Entity) -> WorldTransform {
    *world.get::<WorldTransform>(entity).unwrap()
}

fn speed(world: &World, entity: Entity) -> Vec3 {
    world.get::<Velocity>(entity).unwrap().linear
}

/// The speed along level ground. At rest, velocity still holds the tick's share of gravity.
fn over_ground(world: &World, entity: Entity) -> f32 {
    let v = speed(world, entity);
    v.x.hypot(v.z)
}

fn wheels(world: &World, entity: Entity) -> Vec<WheelState> {
    world.get::<Wheels>(entity).unwrap().states().to_vec()
}

fn input(world: &mut World, entity: Entity, set: impl FnOnce(&mut VehicleInput)) {
    set(world.get_mut::<VehicleInput>(entity).unwrap());
}

/// What a Reduced vehicle has to do as well as a Full one, stepping on every second tick.
const BOTH: [Fidelity; 2] = [Fidelity::Full, Fidelity::Reduced];

fn set_fidelity(world: &mut World, entity: Entity, fidelity: Fidelity) {
    world.get_mut::<Vehicle>(entity).unwrap().fidelity = fidelity;
}

fn up(world: &World, entity: Entity) -> f32 {
    pose(world, entity).rotation.rotate(Vec3::Y).y
}

fn moved(from: WorldTransform, to: WorldTransform) -> f32 {
    to.position.relative_to(from.position).length()
}

/// Its centre of mass.
fn centre(desc: &VehicleDesc) -> Vec3 {
    let [x, y, z] = desc.chassis.com_offset;
    Vec3::new(x, y, z)
}

#[test]
fn a_parked_car_stands_on_its_springs() {
    let mut world = world();
    floor(&mut world);
    let car = car_at(&mut world, 0.0);
    run(&mut world, 300);
    let desc = bare_car();
    let states = wheels(&world, car);
    assert_eq!(states.len(), 4);
    let load: f32 = states.iter().map(|w| w.load_n).sum();
    let weight = desc.chassis.mass_kg * G;
    println!("load {load} of {weight}; {states:?}");
    assert!((load / weight - 1.0).abs() < 0.02, "{load} of {weight}");
    for state in &states {
        assert!(state.grounded);
        // By hand: each spring holds its load (the example's rate is linear).
        let expected = state.load_n / desc.axles[0].wheel.suspension.spring_n_per_m;
        assert!((state.compression_m - expected).abs() < 0.01, "{state:?}");
        assert!((state.normal[1] - 1.0).abs() < 1e-3);
    }
    // The centre of mass is 0.125 m ahead of the middle of the axles, so the front carries more.
    let front = (states[0].load_n + states[1].load_n) / load;
    let (f, r) = (desc.axles[0].position[2], desc.axles[1].position[2]);
    let by_hand = (r - desc.chassis.com_offset[2]) / (r - f);
    println!("front share {front} by hand {by_hand}");
    assert!((front - by_hand).abs() < 0.01);
    // Steady: not a millimetre of bob over ten seconds.
    let before = pose(&world, car);
    let mut most = 0.0f32;
    for _ in 0..600 {
        run(&mut world, 1);
        most = most.max(moved(before, pose(&world, car)));
    }
    println!("bob {most}");
    assert!(most < 1e-3, "{most}");
}

/// The mass that speeding a car up moves, its wheels' spin included, over the chassis' own.
fn with_wheels(desc: &VehicleDesc) -> f32 {
    let turning: f32 = desc
        .axles
        .iter()
        .map(|a| a.wheel_count() as f32 * a.wheel.inertia / a.wheel.radius_m.powi(2))
        .sum();
    1.0 + turning / desc.chassis.mass_kg
}

/// Half the width and length of the slopes: a ramp, and a hillside 200 m across, on which parry's
/// sweeps are off by up to 5 mm (PHYS-55).
const SLOPES: [f32; 2] = [10.0, 100.0];

/// How far a vehicle creeps in a minute on a square slope of `degrees` that climbs towards −Z,
/// turned about its normal by `heading`.
fn park_on_slope(
    half: f32,
    degrees: f32,
    heading: f32,
    (model, fidelity): (AssetId, Fidelity),
    set: fn(&mut VehicleInput),
) -> f32 {
    let mut world = world();
    let tilt = Quat::from_axis_angle(Vec3::X, degrees.to_radians());
    let normal = tilt.rotate(Vec3::Y);
    solid(
        &mut world,
        WorldPos::ORIGIN.offset(-normal),
        tilt,
        Vec3::new(half, 1.0, half),
    );
    let desc = if model == CAR {
        bare_car()
    } else {
        examples::gravity_cart().unwrap()
    };
    let height = ride_height(&desc) as f32 - 0.02;
    let turn = tilt * Quat::from_axis_angle(Vec3::Y, heading);
    let car = spawn(
        &mut world,
        model,
        WorldPos::ORIGIN.offset(normal * height),
        turn,
        Vec3::ZERO,
    );
    set_fidelity(&mut world, car, fidelity);
    input(&mut world, car, set);
    run(&mut world, 180);
    let before = pose(&world, car);
    let mut most = 0.0f32;
    for _ in 0..3600 {
        run(&mut world, 1);
        most = most.max(moved(before, pose(&world, car)));
    }
    assert!(up(&world, car) > 0.9, "still upright");
    most
}

/// The gate: under a centimetre of creep in a minute on 20 degrees, whichever way it faces.
#[test]
fn a_parked_car_does_not_creep_on_a_slope() {
    for (half, fidelity) in SLOPES.map(|half| BOTH.map(|f| (half, f))).concat() {
        for heading in [0.0, 0.8, std::f32::consts::FRAC_PI_2, std::f32::consts::PI] {
            let crept = park_on_slope(half, 20.0, heading, (CAR, fidelity), |input| {
                input.brake = 1.0
            });
            println!("{fidelity:?}, {half} m, heading {heading}: {crept} m");
            assert!(crept < 0.01, "heading {heading}: {crept} m in a minute");
        }
        // The handbrake holds the rear axle alone.
        let crept = park_on_slope(half, 10.0, 0.0, (CAR, fidelity), |input| {
            input.handbrake = true
        });
        println!("{fidelity:?}, {half} m, handbrake: {crept} m");
        assert!(crept < 0.01, "{crept}");
        let crept = park_on_slope(half, 15.0, 0.0, (CART, fidelity), |input| {
            input.handbrake = true
        });
        println!("{fidelity:?}, {half} m, cart: {crept} m");
        assert!(crept < 0.01, "{crept}");
    }
}

#[test]
fn a_released_car_rolls_down_a_slope() {
    let mut world = world();
    let angle = 10.0f32.to_radians();
    let tilt = Quat::from_axis_angle(Vec3::X, -angle);
    let normal = tilt.rotate(Vec3::Y);
    solid(
        &mut world,
        WorldPos::ORIGIN.offset(-normal),
        tilt,
        Vec3::new(50.0, 1.0, 200.0),
    );
    let height = ride_height(&bare_car()) as f32 - 0.08;
    let start = WorldPos::ORIGIN.offset(normal * height);
    let car = spawn(&mut world, CAR, start, tilt, Vec3::ZERO);
    run(&mut world, 60);
    let from = speed(&world, car).length();
    run(&mut world, 300);
    let gained = (speed(&world, car).length() - from) / 5.0;
    // By hand: gravity along the slope less rolling resistance, which also turns the wheels.
    let expected = G * (angle.sin() - 0.012 * angle.cos()) / with_wheels(&bare_car());
    println!("{gained} m/s2, by hand {expected}");
    assert!((gained / expected - 1.0).abs() < 0.01);
    assert!(speed(&world, car).z < 0.0, "nose first, downhill");
}

#[test]
fn brakes_stop_a_car_within_what_its_tyres_hold() {
    for (tyres, table) in [
        (TyreModelKind::Brush, Fidelity::Full),
        (TyreModelKind::MagicFormula, Fidelity::Full),
        (TyreModelKind::Brush, Fidelity::Reduced),
        (TyreModelKind::MagicFormula, Fidelity::Reduced),
    ] {
        let mut world = world();
        floor(&mut world);
        world.resource_mut::<VehicleSettings>().unwrap().tyre_model = tyres;
        let car = car_at(&mut world, 100.0 / 3.6);
        world.get_mut::<Vehicle>(car).unwrap().fidelity = table;
        run(&mut world, 30);
        let from = pose(&world, car);
        let v = over_ground(&world, car);
        input(&mut world, car, |input| input.brake = 1.0);
        let mut ticks = 0;
        while over_ground(&world, car) > 0.05 && ticks < 600 {
            run(&mut world, 1);
            ticks += 1;
        }
        let distance = moved(from, pose(&world, car));
        let mean = v * v / (2.0 * distance);
        println!(
            "{tyres:?} {table:?}: {distance} m from {v} m/s, {} g",
            mean / G
        );
        // Tyres of peak 1.0 stop at up to 1 g. These brakes lock the wheels, and there the brush
        // holds its peak while the Magic Formula has fallen past it.
        let least = match tyres {
            TyreModelKind::Brush => 0.9,
            TyreModelKind::MagicFormula => 0.6,
        };
        assert!((least..=1.05).contains(&(mean / G)));
        let stopped = pose(&world, car);
        // The nose comes back up and rocks the car on its tyres, then it is still.
        run(&mut world, 120);
        let rocked = moved(stopped, pose(&world, car));
        println!("rocked {rocked} m");
        assert!(rocked < 0.1, "{rocked}");
        let still = pose(&world, car);
        run(&mut world, 120);
        assert!(moved(still, pose(&world, car)) < 2e-3);
        assert!(stopped.position.0.x.abs() < 0.05);
        assert!(over_ground(&world, car) < 0.05);
    }
}

#[test]
fn light_braking_is_the_brakes_torque() {
    let mut world = world();
    floor(&mut world);
    let car = car_at(&mut world, 25.0);
    run(&mut world, 30);
    input(&mut world, car, |input| input.brake = 0.25);
    run(&mut world, 30);
    let from = speed(&world, car).length();
    run(&mut world, 60);
    let slowed = from - speed(&world, car).length();
    let desc = bare_car();
    let torque: f32 = desc
        .axles
        .iter()
        .map(|a| 2.0 * 0.25 * a.brake_torque_nm)
        .sum();
    let expected = (torque / desc.axles[0].wheel.radius_m / desc.chassis.mass_kg + 0.012 * G)
        / with_wheels(&desc);
    println!("{slowed} m/s2, by hand {expected}");
    assert!((slowed / expected - 1.0).abs() < 0.02);
}

/// The gate: a 10 cm bump at 150 km/h. It lands, stays upright and settles.
#[test]
fn a_bump_is_ridden_over() {
    for (speed_mps, half_height) in [(5.0, 0.05), (20.0, 0.05), (150.0 / 3.6, 0.05)] {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            let mut world = world();
            floor(&mut world);
            let car = car_at(&mut world, speed_mps);
            world.get_mut::<Vehicle>(car).unwrap().fidelity = fidelity;
            run(&mut world, 120);
            let ahead = pose(&world, car).position.0.z - 10.0;
            solid(
                &mut world,
                at(0.0, half_height, ahead),
                Quat::IDENTITY,
                Vec3::new(5.0, half_height as f32, 0.2),
            );
            let level = pose(&world, car).position.0.y;
            let before = speed(&world, car).length();
            let (mut highest, mut lowest_up) = (0.0f64, 1.0f32);
            for _ in 0..(20.0 / speed_mps * 60.0) as usize + 240 {
                run(&mut world, 1);
                highest = highest.max(pose(&world, car).position.0.y - level);
                lowest_up = lowest_up.min(up(&world, car));
            }
            let after = speed(&world, car).length();
            let settled = pose(&world, car);
            println!(
                "{speed_mps} m/s {fidelity:?}: rose {highest}, up {lowest_up}, {before} to \
                 {after} m/s, ends {} off level",
                settled.position.0.y - level
            );
            // At 150 km/h a wheel passes 0.7 m a tick, and one ray may step over the bump.
            if fidelity == Fidelity::Full || speed_mps < 30.0 {
                assert!(highest > 0.01, "it felt the bump");
            }
            assert!(highest < 0.6, "it was not thrown: {highest}");
            assert!(lowest_up > 0.93, "{lowest_up}");
            assert!((settled.position.0.y - level).abs() < 0.005);
            assert!(after < before && after > before * 0.6);
            assert_eq!(world.get::<Wheels>(car).unwrap().grounded(), 4);
        }
    }
}

/// A corner of the cart swings seven times a second, so a tick is long for it. Dropped from 0.3 m its
/// dampers must still take the fall: worked out in steps of a microsecond, its wheels do not leave
/// the ground again at all.
#[test]
fn a_light_stiff_cart_lands_instead_of_bouncing() {
    let drops = [0.1, 0.2, 0.3, 0.5];
    for (drop, fidelity) in drops.map(|drop| BOTH.map(|f| (drop, f))).concat() {
        let mut highest = 0.0f64;
        // From heights a part of a tick's fall apart.
        for part in 0..8 {
            let mut world = world();
            floor(&mut world);
            let desc = examples::gravity_cart().unwrap();
            let y = ride_height(&desc) + drop + 0.005 * f64::from(part);
            let cart = spawn(
                &mut world,
                CART,
                at(0.0, y, 0.0),
                Quat::IDENTITY,
                Vec3::ZERO,
            );
            set_fidelity(&mut world, cart, fidelity);
            let mut landed = false;
            for _ in 0..120 {
                run(&mut world, 1);
                landed |= world.get::<Wheels>(cart).unwrap().grounded() == 4;
                let rising = speed(&world, cart).y > 0.0;
                if landed && rising {
                    let up = pose(&world, cart).position.0.y - ride_height(&desc);
                    highest = highest.max(up);
                }
            }
            assert_eq!(world.get::<Wheels>(cart).unwrap().grounded(), 4);
        }
        println!("{fidelity:?} dropped {drop} m, its wheels come {highest} m off the ground");
        assert!(highest < 0.15 * drop, "dropped {drop}, up {highest}");
    }
}

#[test]
fn a_kerb_does_not_trip_a_wheel() {
    // Only the right wheels climb a 12 cm kerb, at an angle no wheel meets square.
    let mut world = world();
    floor(&mut world);
    solid(
        &mut world,
        at(5.2, 0.06, -60.0),
        Quat::from_axis_angle(Vec3::Y, 0.05),
        Vec3::new(5.0, 0.06, 40.0),
    );
    let car = car_at(&mut world, 15.0);
    let mut lowest = 1.0f32;
    for _ in 0..480 {
        run(&mut world, 1);
        lowest = lowest.min(up(&world, car));
    }
    println!("up {lowest}, {:?}", speed(&world, car));
    assert!(lowest > 0.95);
}

/// The ruling's gate: 80 m/s into a 10 cm pole. No more than 2 cm of it may ever be inside the
/// chassis' own box, and at every offset the pole stops the car or throws it aside.
#[test]
fn a_car_at_80_mps_does_not_pass_through_a_pole() {
    const RADIUS: f32 = 0.05;
    let [half_x, _, half_z] = bare_car().chassis.half_extents_m;
    let mut deepest = 0.0f32;
    let offsets = [0.0, 0.3, 0.85];
    for (offset, fidelity) in offsets.map(|o| BOTH.map(|f| (o, f))).concat() {
        for gap in [0.0, 0.31, 0.62, 0.93, 1.24] {
            let mut world = world();
            floor(&mut world);
            let pole = world.spawn();
            world
                .insert(pole, WorldTransform::at(at(offset, 1.5, -20.0 - gap)))
                .unwrap();
            world
                .insert(
                    pole,
                    Collider::new(ShapeRef::Cylinder {
                        half_height: 1.5,
                        radius: RADIUS,
                    }),
                )
                .unwrap();
            let car = car_at(&mut world, 80.0);
            set_fidelity(&mut world, car, fidelity);
            let at_pole = |world: &World| {
                let p = pose(world, car);
                p.rotation
                    .inverse()
                    .rotate(at(offset, p.position.0.y, -20.0 - gap).relative_to(p.position))
            };
            let mut worst = 0.0f32;
            for _ in 0..60 {
                run(&mut world, 1);
                let local = at_pole(&world);
                // How deep the pole is in the box from above: its middle outside by less than its
                // radius, or inside.
                let (x, z) = (local.x.abs() - half_x, local.z.abs() - half_z);
                let out = x.max(0.0).hypot(z.max(0.0)) + x.max(z).min(0.0);
                worst = worst.max(RADIUS - out);
            }
            let (end, v) = (pose(&world, car).position.0, speed(&world, car));
            println!("offset {offset} gap {gap}: {worst} m deep, ends at {end:?} at {v:?}");
            assert!(worst < 0.02, "offset {offset} gap {gap}: {worst} m deep");
            deepest = deepest.max(worst);
            // The pole took its speed, a hit at the very corner included, and it stands before the
            // pole or was thrown clear of it to the side. The in-house step throws it further aside with more left.
            let physics = world.resource::<PhysicsWorld>().unwrap();
            let most = if physics.desc().in_house_step {
                15.0
            } else {
                5.0
            };
            assert!(
                v.z > -most,
                "offset {offset} gap {gap}: it went on at {v:?}"
            );
            let aside = (end.x - offset).abs() as f32 > half_x + RADIUS;
            assert!(
                end.z > -20.0 - gap || aside,
                "it is behind the pole: {end:?}"
            );
        }
    }
    println!("at most {deepest} m deep");
}

#[test]
fn steering_right_turns_right() {
    let mut world = world();
    floor(&mut world);
    let car = car_at(&mut world, 10.0);
    run(&mut world, 30);
    input(&mut world, car, |input| input.steer = 0.2);
    run(&mut world, 60);
    let desc = bare_car();
    let v = speed(&world, car);
    let turning = world.get::<Velocity>(car).unwrap().angular.y;
    // Right of −Z is +X, and a right turn is against +Y.
    assert!(v.x > 0.5 && turning < 0.0, "{v:?} {turning}");
    // Slow cornering is geometry: speed over the turn's radius, which grows by how much more the
    // front tyres slip than the rear ones.
    let base = desc.axles[1].position[2] - desc.axles[0].position[2];
    let [front, rear] = [0, 1].map(|i| {
        let tyre = &desc.axles[i].wheel.tyre;
        tyre.nominal_load_n / G / tyre.cornering_stiffness
    });
    let reach = base + (front - rear) * v.length() * v.length();
    let by_hand = v.length() * (0.2 * desc.axles[0].max_steer_rad).tan() / reach;
    println!("yaw {turning} by hand -{by_hand}");
    assert!((-turning / by_hand - 1.0).abs() < 0.1);
}

#[test]
fn an_anti_roll_bar_reduces_lean() {
    let lean = |bar: f32| {
        let mut world = world();
        floor(&mut world);
        let mut desc = bare_car();
        for axle in &mut desc.axles {
            axle.anti_roll_n_per_m = bar;
        }
        let y = ride_height(&desc) - 0.08;
        add_model(&mut world, TEST, desc);
        let ahead = Vec3::new(0.0, 0.0, -15.0);
        let car = spawn(&mut world, TEST, at(0.0, y, 0.0), Quat::IDENTITY, ahead);
        input(&mut world, car, |input| input.steer = 0.15);
        run(&mut world, 90);
        // Turning right leans it to the left: its right side rises.
        pose(&world, car).rotation.rotate(Vec3::X).y
    };
    let (soft, stiff) = (lean(0.0), lean(30_000.0));
    println!("lean {soft} without, {stiff} with");
    assert!(soft > 0.01 && stiff > 0.0);
    assert!(stiff < soft * 0.8);
}

#[test]
fn surfaces_change_the_grip() {
    let ice = SurfaceType(3);
    let mut materials = MaterialTable::new();
    let icy = materials
        .add(PhysicsMaterial {
            name: "ice".to_string(),
            surface: ice,
            ..PhysicsMaterial::default()
        })
        .unwrap();
    let slowed = |material: PhysicsMaterialId, wetness: f32| {
        let mut world = world_with(PhysicsWorldDesc {
            materials: materials.clone(),
            ..PhysicsWorldDesc::default()
        });
        world.insert_resource(
            SurfaceGripTable::from_ron(
                "(other: (wet_grip_scale: 0.6), surfaces: [(surface: 3, grip: 0.1)])",
            )
            .unwrap(),
        );
        world.resource_mut::<VehicleSettings>().unwrap().wetness = wetness;
        for slab in floor(&mut world) {
            world.get_mut::<Collider>(slab).unwrap().material = material;
        }
        let car = car_at(&mut world, 25.0);
        run(&mut world, 30);
        input(&mut world, car, |input| input.brake = 1.0);
        run(&mut world, 30);
        let from = speed(&world, car).length();
        run(&mut world, 30);
        let surface = wheels(&world, car)[0].surface;
        (2.0 * (from - speed(&world, car).length()) / G, surface)
    };
    let (dry, other) = slowed(PhysicsMaterialId::DEFAULT, 0.0);
    let (wet, _) = slowed(PhysicsMaterialId::DEFAULT, 1.0);
    let (iced, on_ice) = slowed(icy, 0.0);
    println!("dry {dry} g, wet {wet} g, ice {iced} g");
    assert_eq!((other, on_ice), (SurfaceType(0), ice));
    assert!((wet / dry - 0.6).abs() < 0.12, "{wet} of {dry}");
    assert!((iced - 0.1).abs() < 0.02, "{iced}");
}

#[test]
fn grip_tables_refuse_what_cannot_be_used() {
    for bad in [
        "(surfaces: [(surface: 1), (surface: 1)])",
        "(surfaces: [(surface: 1, grip: -1.0)])",
        "(other: (grip: inf))",
        "(surfaces: [(surface: 70000)])",
        "(surfaces: 4)",
    ] {
        assert!(
            matches!(
                SurfaceGripTable::from_ron(bad),
                Err(VehicleError::InvalidSurfaces(_))
            ),
            "{bad}"
        );
    }
    let table = SurfaceGripTable::from_ron("()").unwrap();
    assert_eq!(table.get(SurfaceType(9)), &SurfaceGrip::default());
    let row = SurfaceGrip {
        grip: 0.8,
        wet_grip_scale: 0.5,
        ..SurfaceGrip::default()
    };
    assert_eq!(row.grip_at(0.0), 0.8);
    assert!((row.grip_at(0.5) - 0.6).abs() < 1e-6);
    assert!((row.grip_at(7.0) - 0.4).abs() < 1e-6);
    assert_eq!(row.grip_at(f32::NAN), 0.8);
}

#[test]
fn scraping_a_wall_does_not_lift_the_car() {
    // Wheels that stand proud of the chassis, drifting into a wall beside them.
    let mut world = world();
    floor(&mut world);
    let mut desc = bare_car();
    desc.chassis.half_extents_m[0] = 0.8;
    let y = ride_height(&desc) - 0.08;
    add_model(&mut world, TEST, desc);
    solid(
        &mut world,
        at(1.8, 2.0, -100.0),
        Quat::IDENTITY,
        Vec3::new(1.0, 2.0, 200.0),
    );
    let car = spawn(
        &mut world,
        TEST,
        at(-0.2, y, 0.0),
        Quat::from_axis_angle(Vec3::Y, -0.05),
        Vec3::new(0.75, 0.0, -15.0),
    );
    let level = y;
    let (mut highest, mut touched) = (0.0f64, false);
    for _ in 0..240 {
        run(&mut world, 1);
        let p = pose(&world, car).position.0;
        highest = highest.max(p.y - level);
        // The wheel's outer face is at 0.88 from the middle, the chassis' side at 0.8; so is the
        // wall.
        touched |= p.x + 0.88 > 0.8;
    }
    println!("rose {highest}");
    assert!(touched, "the wheel reached the wall");
    assert!(highest < 0.08, "{highest}");
    assert!(up(&world, car) > 0.98);
}

#[test]
fn a_parked_car_rides_a_moving_platform() {
    for fidelity in BOTH {
        let mut world = world();
        let platform = solid(
            &mut world,
            at(0.0, -1.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(8.0, 1.0, 8.0),
        );
        world.insert(platform, RigidBody::kinematic()).unwrap();
        let car = car_at(&mut world, 0.0);
        set_fidelity(&mut world, car, fidelity);
        input(&mut world, car, |input| input.brake = 1.0);
        run(&mut world, 60);
        let start = pose(&world, car).position;
        // Up to 4 m/s over a second, then steady.
        let (mut x, mut v) = (0.0f64, 0.0f64);
        for _ in 0..240 {
            v = (v + 4.0 / 60.0).min(4.0);
            x += v / 60.0;
            world.get_mut::<WorldTransform>(platform).unwrap().position = at(x, -1.0, 0.0);
            run(&mut world, 1);
        }
        let carried = pose(&world, car).position.relative_to(start).x;
        println!("{fidelity:?}: platform {x}, car {carried}");
        assert!((f64::from(carried) - x).abs() < 0.15);
    }
}

/// The state a step needs is the body's and the wheels': put both back and the ticks repeat.
#[test]
fn a_restored_vehicle_repeats_its_ticks() {
    let mut world = world();
    floor(&mut world);
    solid(
        &mut world,
        at(1.0, 0.03, -25.0),
        Quat::IDENTITY,
        Vec3::new(1.0, 0.03, 1.0),
    );
    let car = car_at(&mut world, 20.0);
    run(&mut world, 60);
    let physics = world.resource::<PhysicsWorld>().unwrap().snapshot();
    let (kept_wheels, kept_pose) = (*world.get::<Wheels>(car).unwrap(), pose(&world, car));
    let drive = |world: &mut World| {
        let mut out = Vec::new();
        for tick in 0..120 {
            input(world, car, |input| {
                input.steer = if tick < 40 { 0.4 } else { -0.3 };
                input.brake = if tick % 50 > 30 { 0.7 } else { 0.0 };
                input.throttle = if tick % 50 < 25 { 1.0 } else { 0.0 };
            });
            run(world, 1);
            out.push((pose(world, car), *world.get::<Wheels>(car).unwrap()));
        }
        out
    };
    let first = drive(&mut world);
    world
        .resource_mut::<PhysicsWorld>()
        .unwrap()
        .restore(&physics)
        .unwrap();
    *world.get_mut::<Wheels>(car).unwrap() = kept_wheels;
    *world.get_mut::<WorldTransform>(car).unwrap() = kept_pose;
    let shifted = |run: &[(WorldTransform, Wheels)]| {
        let mut gears: Vec<i8> = run.iter().map(|(_, w)| w.drivetrain().gear).collect();
        gears.dedup();
        gears.len()
    };
    assert!(shifted(&first) > 2, "it shifts while it is watched");
    let second = drive(&mut world);
    for (tick, (a, b)) in first.iter().zip(&second).enumerate() {
        assert!(a == b, "tick {tick} differs");
    }
}

/// Sixty vehicles, of these in turn, driven by chance.
fn crowd(descs: &[VehicleDesc], workers: usize, ticks: usize) -> u64 {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(workers));
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let id = |i: usize| AssetId(100 + i as u128);
    for (i, desc) in descs.iter().enumerate() {
        add_model(&mut world, id(i), desc.clone());
    }
    floor(&mut world);
    let mut rng = Rng::stream(0x7665_6833, StreamId(2));
    let mut cars = Vec::new();
    for i in 0..60 {
        let desc = &descs[i % descs.len()];
        let (x, z) = ((i % 10) as f64 * 4.0, (i / 10) as f64 * 10.0);
        let spot = at(x, ride_height(desc) + 0.05, z);
        let v = Vec3::new(0.0, 0.0, -((rng.next_u32() % 20) as f32));
        cars.push(spawn(
            &mut world,
            id(i % descs.len()),
            spot,
            Quat::IDENTITY,
            v,
        ));
    }
    for tick in 0..ticks {
        for (i, car) in cars.iter().enumerate() {
            let bits = rng.next_u32();
            if (tick + i) % 30 == 0 {
                input(&mut world, *car, |input| {
                    input.steer = (bits % 200) as f32 / 100.0 - 1.0;
                    // Most drive, some brake.
                    let pedal = (bits >> 16) as f32 / 65536.0;
                    input.throttle = (1.4 * pedal - 0.4).max(0.0);
                    input.brake = (0.4 - 1.4 * pedal).max(0.0);
                });
            }
        }
        run(&mut world, 1);
    }
    let physics = world.resource::<PhysicsWorld>().unwrap().state_hash();
    physics ^ world.state_hash().unwrap()
}

#[test]
fn the_worker_count_does_not_change_the_ticks() {
    let ticks = 240;
    let bike = examples::motorbike().unwrap();
    let launch_list = [
        examples::hatchback().unwrap(),
        examples::sports_car().unwrap(),
        examples::suv().unwrap(),
        examples::truck().unwrap(),
        examples::bicycle().unwrap(),
    ];
    for descs in [&[bike, bare_car(), bare_car()][..], &launch_list] {
        let one = crowd(descs, 0, ticks);
        assert_eq!(one, crowd(descs, 0, ticks), "a rerun");
        assert_eq!(one, crowd(descs, 1, ticks));
        assert_eq!(one, crowd(descs, 4, ticks));
    }
}

/// What a step reads, for calling it directly.
fn step_once(
    world: &World,
    model: &VehicleModel,
    fidelity: Fidelity,
    input: &VehicleInput,
    chassis: &ChassisKinematics,
    wheels: &mut Wheels,
) -> Vec<(Vec3, WorldPos)> {
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let query = physics.query();
    let ctx = VehicleStepContext {
        query: &query,
        filter: QueryFilter::default(),
        materials: &physics.desc().materials,
        surfaces: world.resource::<SurfaceGripTable>().unwrap(),
        tyres: TyreModelKind::Brush,
        wetness: 0.0,
        substeps: 4,
        assists: AssistMask::NONE,
        damage: DamageEffects::default(),
        ground: None,
        water: None,
        dt: DT,
        tick_dt: DT,
    };
    step_vehicle(&ctx, model, fidelity, input, chassis, wheels)
        .impulses()
        .to_vec()
}

/// Random motions, attitudes and inputs over level ground, each carried over several ticks with
/// the wheels it left: every impulse is a number, the ground only pushes, no tyre holds more than
/// its friction, and a tyre never gives back more than it took, the wheel's spin counted.
#[test]
fn a_step_gives_numbers_and_takes_energy() {
    let mut world = world();
    floor(&mut world);
    run(&mut world, 1);
    let mut rng = Rng::stream(0x7665_6833, StreamId(1));
    // An open differential: a locking one carries power from one wheel to the other.
    let mut desc = bare_car();
    desc.differentials.clear();
    let model = VehicleModel::new(desc).unwrap();
    let wheel = &bare_car().axles[0].wheel;
    let limit = |load: f32| wheel.tyre.peak_mu * 1.2 * load;
    // How many wheels were seen rolling freely, sliding on all of their patch, and dragged past
    // that, after their first tick.
    let (mut on_ground, mut rolled, mut slid, mut dragged) = (0, 0, 0, 0);
    let mut worst = 0.0f32;
    for round in 0..10_000 {
        let mut pick =
            |low: f32, high: f32| low + (high - low) * (rng.next_u32() as f32 / u32::MAX as f32);
        let fast = [0.1, 5.0, 90.0][round % 3];
        // Half of them stay on the ground, for as long as a tyre takes to settle.
        let level = round % 4 < 2;
        let (tumble, ticks) = if level { (0.0, 12) } else { (1.0, 4) };
        let turn = Quat::from_axis_angle(Vec3::Y, pick(-3.1, 3.1))
            * Quat::from_axis_angle(Vec3::X, tumble * pick(-0.5, 0.5))
            * Quat::from_axis_angle(Vec3::Z, tumble * pick(-0.5, 0.5));
        let mut chassis = ChassisKinematics {
            position: at(0.0, f64::from(pick(0.3, 1.2 - 0.4 * (1.0 - tumble))), 0.0),
            rotation: turn.normalize_or_identity(),
            linear: Vec3::new(
                pick(-fast, fast),
                tumble * pick(-10.0, 10.0),
                pick(-fast, fast),
            ),
            angular: Vec3::new(
                tumble * pick(-4.0, 4.0),
                pick(-4.0, 4.0),
                tumble * pick(-4.0, 4.0),
            ),
            body: None,
        };
        let input = VehicleInput {
            brake: pick(-0.5, 1.5),
            steer: pick(-1.5, 1.5),
            handbrake: round % 5 == 0,
            ..VehicleInput::default()
        };
        let fidelity = [Fidelity::Full, Fidelity::Reduced][round % 2];
        let mut wheels = Wheels::default();
        // For each wheel since the first tick: what its tyre gave the chassis and its spin, less
        // the spin it started with, and all that passed through it.
        let mut ledger = [Some([0.0f32; 2]); 4];
        let mut last = chassis;
        for tick in 0..ticks {
            let mut again = wheels;
            let before = wheels;
            let impulses = step_once(&world, &model, fidelity, &input, &chassis, &mut wheels);
            assert_eq!(
                impulses,
                step_once(&world, &model, fidelity, &input, &chassis, &mut again),
                "pure"
            );
            assert_eq!(wheels, again);
            for (impulse, _) in &impulses {
                assert!(impulse.length().is_finite());
                assert!(impulse.y >= 0.0, "level ground only pushes up: {impulse:?}");
            }
            let com = chassis.rotation.rotate(centre(model.desc()));
            for (index, state) in wheels.states().iter().enumerate() {
                assert!(state.spin_rad_s.is_finite());
                if !state.grounded {
                    ledger[index] = None;
                    continue;
                }
                on_ground += 1;
                let [x, y, z] = state.point;
                let v = chassis.linear + chassis.angular.cross(Vec3::new(x, y, z) - com);
                assert!(state.load_n >= 0.0 && state.load_n.is_finite());
                let force = state.force_n[0].hypot(state.force_n[1]);
                assert!(force <= limit(state.load_n) + 1.0, "{state:?}");
                let (mut power, along) = tangential_power(state, v, chassis.rotation, &input);
                if tick == 0 {
                    assert!(power <= state.load_n * 1e-3 + 1.0, "{power} W {state:?}");
                } else {
                    rolled += usize::from(state.slip[0].abs() < 0.01 && along.abs() > 1.0);
                    slid += usize::from(state.skid >= 1.0);
                    dragged +=
                        usize::from(state.skid >= 1.0 && state.slip[0].hypot(state.slip[1]) > 0.5);
                }
                let Some([given, passed]) = &mut ledger[index] else {
                    continue;
                };
                // What the force acts over is the way the patch went since the last step.
                if tick > 0 {
                    let local = chassis.rotation.inverse().rotate(Vec3::new(x, y, z));
                    let from = last.position.offset(last.rotation.rotate(local));
                    let went = chassis
                        .position
                        .offset(Vec3::new(x, y, z))
                        .relative_to(from);
                    (power, _) =
                        tangential_power(state, went * (1.0 / DT), chassis.rotation, &input);
                }
                // A new wheel starts rolling with the ground.
                let was = if tick == 0 {
                    along / wheel.radius_m
                } else {
                    before.states()[index].spin_rad_s
                };
                let spun = 0.5 * wheel.inertia * (state.spin_rad_s.powi(2) - was.powi(2));
                *given += power * DT + spun;
                *passed += (power * DT).abs() + spun.abs();
                // Up to rounding in the spin.
                let slack = 1.0 + 1e-4 * wheel.inertia * was.powi(2);
                worst = worst.max(*given / slack);
                assert!(
                    *given <= slack,
                    "round {round} tick {tick} {fidelity:?}: {given} J of {passed}, {state:?}"
                );
            }
            last = chassis;
            // The centre of mass goes by the speed it was given, and the car turns about it.
            let middle = chassis.position.offset(com + chassis.linear * DT);
            let step = chassis.angular * DT;
            if step.length() > 0.0 {
                chassis.rotation = (Quat::from_axis_angle(step.normalize_or_zero(), step.length())
                    * chassis.rotation)
                    .normalize_or_identity();
            }
            chassis.position = middle.offset(chassis.rotation.rotate(centre(model.desc())) * -1.0);
        }
    }
    println!(
        "{on_ground} wheels on the ground, {rolled} rolling, {slid} sliding, {dragged} dragged"
    );
    println!("a tyre gave back at most {worst} of the rounding allowed");
    assert!(on_ground > 100_000 && rolled > 10_000 && slid > 10_000 && dragged > 10_000);
}

/// The power of a wheel's tyre force on the chassis, whose place at the patch moves at `v`, and
/// that speed along the wheel.
fn tangential_power(
    state: &WheelState,
    v: Vec3,
    rotation: Quat,
    input: &VehicleInput,
) -> (f32, f32) {
    let front = {
        let z = rotation
            .inverse()
            .rotate(Vec3::new(state.point[0], 0.0, state.point[2]))
            .z;
        z < 0.0
    };
    let steer = if front {
        -input.steer.clamp(-1.0, 1.0) * 0.6
    } else {
        0.0
    };
    let across = (rotation * Quat::from_axis_angle(Vec3::Y, steer)).rotate(Vec3::X);
    let n = Vec3::Y;
    let ahead = n.cross(across).normalize_or_zero();
    let right = ahead.cross(n);
    let power = state.force_n[0] * v.dot(ahead) + state.force_n[1] * v.dot(right);
    (power, v.dot(ahead))
}

/// Whole vehicles thrown about on level ground with nothing driving them never gain energy.
#[test]
fn no_vehicle_gains_energy_on_level_ground() {
    let mut rng = Rng::stream(0x7665_6833, StreamId(3));
    let desc = bare_car();
    let wheel = &desc.axles[0].wheel;
    let k = wheel.suspension.spring_n_per_m;
    for (round, fidelity) in BOTH.map(|f| [f; 24]).concat().into_iter().enumerate() {
        let mut pick =
            |low: f32, high: f32| low + (high - low) * (rng.next_u32() as f32 / u32::MAX as f32);
        let mut world = world();
        floor(&mut world);
        let v = Vec3::new(pick(-15.0, 15.0), 0.0, pick(-30.0, 30.0));
        let y = ride_height(&desc) + f64::from(pick(-0.08, 0.4));
        let turn = Quat::from_axis_angle(Vec3::Y, pick(-3.0, 3.0));
        let car = spawn(&mut world, CAR, at(0.0, y, 0.0), turn, v);
        set_fidelity(&mut world, car, fidelity);
        world.get_mut::<Velocity>(car).unwrap().angular = Vec3::new(0.0, pick(-2.0, 2.0), 0.0);
        let moving = |world: &World| {
            let p = pose(world, car);
            let v = world.get::<Velocity>(car).unwrap();
            let w = p.rotation.inverse().rotate(v.angular);
            let [ix, iy, iz] = desc.chassis.inertia;
            let com = p.position.0.y as f32 + p.rotation.rotate(centre(&bare_car())).y;
            0.5 * desc.chassis.mass_kg * v.linear.dot(v.linear)
                + 0.5 * (ix * w.x * w.x + iy * w.y * w.y + iz * w.z * w.z)
                + desc.chassis.mass_kg * G * com
        };
        // What the springs, the bump stops, the anti-roll bars and the spin hold. The last step
        // left the springs as it found them, before it moved the car, but the spin as it made it:
        // `before` has the spin it found.
        let stored = |world: &World, before: &Wheels| {
            let states = wheels(world, car);
            let mut stored = 0.0;
            for s in &states {
                let past = (s.compression_m - wheel.suspension.travel_m).max(0.0);
                stored += 0.5
                    * (k * s.compression_m * s.compression_m
                        + wheel.suspension.bump_stop_n_per_m * past * past);
            }
            for (axle, pair) in desc.axles.iter().zip(states.chunks(2)) {
                let lean = pair[0].compression_m - pair[1].compression_m;
                stored += 0.5 * axle.anti_roll_n_per_m * lean * lean;
            }
            for (axle, pair) in desc.axles.iter().zip(before.states().chunks(2)) {
                for s in pair {
                    stored += 0.5 * axle.wheel.inertia * s.spin_rad_s * s.spin_rad_s;
                }
            }
            stored
        };
        // The energy at the start of a tick, which it then runs. Nothing in a tick without a step:
        // what the springs hold is known where a step found it.
        let tick = |world: &mut World| {
            let (moving, before) = (moving(world), *world.get::<Wheels>(car).unwrap());
            run(world, 1);
            (*world.get::<Wheels>(car).unwrap() != before).then(|| moving + stored(world, &before))
        };
        let (steer, brake) = (pick(-1.0, 1.0), pick(-0.5, 1.0));
        input(&mut world, car, |input| {
            input.steer = steer;
            input.brake = brake;
        });
        run(&mut world, 2);
        let start = (0..2).find_map(|_| tick(&mut world)).unwrap();
        let mut least = start;
        let mut gained = 0.0f32;
        for _ in 0..240 {
            let Some(now) = tick(&mut world) else {
                continue;
            };
            gained = gained.max(now - least);
            least = least.min(now);
        }
        println!(
            "round {round}, {fidelity:?}: from {start} J to {least} J, most regained {gained} J"
        );
        // Half a per cent (module spec, Testing), and 150 J a bent tyre may give back: a landing
        // or a stop bends all four.
        assert!(gained <= start * 0.005 + 150.0, "round {round}: {gained} J");
    }
}

#[test]
fn a_step_refuses_motion_that_is_not_a_number() {
    let mut world = world();
    floor(&mut world);
    run(&mut world, 1);
    let model = VehicleModel::new(bare_car()).unwrap();
    let good = ChassisKinematics {
        position: at(0.0, 0.8, 0.0),
        rotation: Quat::IDENTITY,
        linear: Vec3::ZERO,
        angular: Vec3::ZERO,
        body: None,
    };
    let still = VehicleInput::default();
    let step = |chassis: ChassisKinematics, fidelity: Fidelity| {
        let mut wheels = Wheels::default();
        step_once(&world, &model, fidelity, &still, &chassis, &mut wheels).len()
    };
    assert_eq!(step(good, Fidelity::Full), 4);
    assert_eq!(step(good, Fidelity::Reduced), 4);
    assert_eq!(step(good, Fidelity::Kinematic), 0);
    let nan = Vec3::new(f32::NAN, 0.0, 0.0);
    for bad in [
        ChassisKinematics {
            linear: nan,
            ..good
        },
        ChassisKinematics {
            angular: nan,
            ..good
        },
        ChassisKinematics {
            position: at(0.0, f64::INFINITY, 0.0),
            ..good
        },
        ChassisKinematics {
            rotation: Quat {
                w: 0.0,
                ..Quat::IDENTITY
            },
            ..good
        },
    ] {
        assert_eq!(step(bad, Fidelity::Full), 0, "{bad:?}");
    }
}

#[test]
fn the_wheels_come_and_go_with_the_body() {
    let mut world = world();
    floor(&mut world);
    let car = car_at(&mut world, 0.0);
    run(&mut world, 2);
    assert_eq!(world.get::<Wheels>(car).unwrap().grounded(), 4);
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Kinematic;
    run(&mut world, 1);
    assert!(world.get::<Wheels>(car).is_none());
    // In the air no wheel touches.
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Full;
    world.get_mut::<WorldTransform>(car).unwrap().position = at(0.0, 50.0, 0.0);
    run(&mut world, 1);
    let in_air = world.get::<Wheels>(car).unwrap();
    assert_eq!((in_air.states().len(), in_air.grounded()), (4, 0));
    let _: BodyHandle = chassis_body(&world, car).unwrap();
}

#[test]
fn the_live_settings_are_the_ones_read() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../docs/game-engine/modules/simulation/vehicles.settings.ron");
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(file).unwrap()).unwrap();
    let live: Vec<&str> = module
        .settings
        .iter()
        .filter(|setting| setting.live)
        .map(|setting| setting.key.as_str())
        .collect();
    assert_eq!(live, SETTING_KEYS);

    let catalogue = Catalogue::new(vec![module]);
    for kind in TyreModelKind::ALL {
        let mut saved = Values::default();
        saved.set(
            "vehicles.tyre_model".to_string(),
            SettingValue::Text(kind.key().into()),
        );
        let mut settings = VehicleSettings::default();
        settings.apply_settings(&catalogue.resolve(&saved, None));
        assert_eq!(settings.tyre_model, kind);
        assert_eq!(
            settings,
            VehicleSettings {
                tyre_model: kind,
                ..VehicleSettings::default()
            }
        );
        saved.set("vehicles.substeps".to_string(), SettingValue::Int(2));
        settings.apply_settings(&catalogue.resolve(&saved, None));
        assert_eq!(settings.substeps, 2);
    }
}

/// Prints what the wheels cost, for the build spec; no threshold, so it proves nothing alone.
/// `cargo test --release -p euc_vehicles --test wheels -- --ignored --nocapture cost`
#[test]
#[ignore = "a measurement, run in release"]
fn cost_of_a_step() {
    let _alone = euc_verify_harness::bench::exclusive();
    for ground in ["slabs", "height field", "mesh"] {
        cost_on(ground);
    }
}

/// On slabs, or on 200 m of flat terrain in cells of half a metre.
fn cost_on(ground: &str) {
    let mut world = world();
    let cells = 400u32;
    let scale = Vec3::new(200.0, 1.0, 200.0);
    let shape = match ground {
        "slabs" => None,
        "mesh" => {
            let row = cells + 1;
            let corner = |i: u32| 0.5 * i as f32 - 100.0;
            let at = |z: u32, x: u32| z * row + x;
            Some(ShapeRef::TriMesh {
                vertices: (0..row * row)
                    .map(|i| Vec3::new(corner(i % row), 0.0, corner(i / row)))
                    .collect(),
                indices: (0..cells * cells)
                    .flat_map(|i| {
                        let (z, x) = (i / cells, i % cells);
                        [
                            [at(z, x), at(z + 1, x), at(z + 1, x + 1)],
                            [at(z, x), at(z + 1, x + 1), at(z, x + 1)],
                        ]
                    })
                    .collect(),
            })
        }
        _ => Some(ShapeRef::HeightField {
            rows: cells + 1,
            cols: cells + 1,
            heights: vec![0.0; ((cells + 1) * (cells + 1)) as usize],
            scale,
        }),
    };
    match shape {
        None => {
            floor(&mut world);
        }
        Some(shape) => {
            let entity = world.spawn();
            // Off the cells' corners.
            world
                .insert(entity, WorldTransform::at(at(0.13, 0.0, 0.21)))
                .unwrap();
            world.insert(entity, Collider::new(shape)).unwrap();
        }
    }
    run(&mut world, 1);
    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let query = physics.query();
    rays_alone(ground, &query, model.desc());
    let chassis = ChassisKinematics {
        position: at(0.0, ride_height(&examples::car().unwrap()) - 0.08, 0.0),
        rotation: Quat::IDENTITY,
        linear: Vec3::new(0.5, 0.0, -20.0),
        angular: Vec3::ZERO,
        body: None,
    };
    for tyres in TyreModelKind::ALL {
        for (fidelity, assists) in [
            (Fidelity::Full, AssistMask::ALL),
            (Fidelity::Reduced, AssistMask::ALL),
            (Fidelity::Reduced, AssistMask::NONE),
        ] {
            let ctx = VehicleStepContext {
                query: &query,
                filter: QueryFilter::default(),
                materials: &physics.desc().materials,
                surfaces: world.resource::<SurfaceGripTable>().unwrap(),
                tyres,
                wetness: 0.0,
                substeps: 4,
                assists,
                damage: DamageEffects::default(),
                ground: None,
                water: None,
                dt: DT,
                tick_dt: DT,
            };
            // Pulling in gear with a slipping differential, on the brakes with ABS at work, and
            // sliding in a turn with every assist at it.
            for (drive, input, across) in [
                ("pulling", [0.8, 0.0, 0.0], 0.5),
                ("braking", [0.0, 1.0, 0.0], 0.5),
                ("sliding", [1.0, 0.3, 0.5], 5.0),
            ] {
                let mut wheels = Wheels::default();
                let input = VehicleInput {
                    throttle: input[0],
                    brake: input[1],
                    steer: input[2],
                    ..VehicleInput::default()
                };
                let mut chassis = chassis;
                chassis.linear.x = across;
                let bare = if assists.abs { "" } else { " without assists" };
                let name = format!("{ground}: {tyres:?} {fidelity:?} {drive}{bare}, 1000 steps");
                euc_verify_harness::bench::measure(&name, || {
                    for _ in 0..1000 {
                        std::hint::black_box(step_vehicle(
                            &ctx,
                            &model,
                            fidelity,
                            &input,
                            &chassis,
                            &mut wheels,
                        ));
                    }
                });
                assert_eq!(wheels.grounded(), 4, "{name}");
            }
        }
    }
}

/// What the four rays of a Reduced step cost by themselves.
fn rays_alone(ground: &str, query: &SceneQuery, desc: &VehicleDesc) {
    let (y, reach) = (ride_height(desc) - 0.08, {
        let wheel = &desc.axles[0].wheel;
        wheel.suspension.rest_length_m + 2.0 * wheel.radius_m
    });
    let rays: Vec<Ray> = desc
        .axles
        .iter()
        .flat_map(|axle| [-1.0, 1.0].map(|side| (side * axle.half_track_m, axle)))
        .map(|(x, axle)| {
            let up = y + f64::from(axle.position[1] + axle.wheel.radius_m);
            let from = at(f64::from(x), up, f64::from(axle.position[2]));
            Ray::new(from, -Vec3::Y, reach)
        })
        .collect();
    let name = format!("{ground}: the four rays alone, 1000 times");
    euc_verify_harness::bench::measure(&name, || {
        for _ in 0..1000 {
            for ray in &rays {
                let hit = query.raycast_exact(std::hint::black_box(ray), &QueryFilter::default());
                assert!(std::hint::black_box(hit).is_some());
            }
        }
    });
}
