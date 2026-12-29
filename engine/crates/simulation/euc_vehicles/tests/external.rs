//! VEH-17: vehicles that something else moves.

mod support;

use euc_asset_db::AssetId;
use euc_ecs::World;
use euc_math::{Quat, Vec3};
use euc_physics::{
    PhysicsWorld, PhysicsWorldDesc, Ray, RigidBody, SurfaceType, Velocity, WorldTransform,
};
use euc_vehicles::{
    agreement_hash, examples, rolling_wheels, show_vehicle, AssistMask, CarriedGround,
    ExternalVehicle, GearRequest, SurfaceGripTable, TyreModelKind, Vehicle, VehicleDesc,
    VehicleInput, VehicleModel, VehicleRules, VehicleSettings, VehicleShown, VehicleStepper,
    VehicleTelemetry, VehicleWater, Wheels,
};
use support::{Drive, Ground};

fn car() -> VehicleDesc {
    examples::car().unwrap()
}

fn input(tick: usize) -> VehicleInput {
    VehicleInput {
        throttle: 0.8,
        steer: if tick % 60 < 30 { 0.3 } else { -0.2 },
        brake: if tick % 90 > 70 { 0.7 } else { 0.0 },
        gear_request: GearRequest::None,
        ..VehicleInput::default()
    }
}

fn mark(drive: &mut Drive, how: ExternalVehicle) {
    drive.world.insert(drive.vehicle, how).unwrap();
}

/// A tick of a vehicle that the test steps.
fn tick(drive: &mut Drive, stepper: &mut VehicleStepper, input: VehicleInput) {
    *drive.world.get_mut::<VehicleInput>(drive.vehicle).unwrap() = input;
    stepper.step(&mut drive.world, &[drive.vehicle], &[]);
    drive.world.run_schedule();
}

#[test]
fn a_stepper_steps_a_vehicle_as_the_plugin_does() {
    for ground in [Ground::Slabs, Ground::Rolling, Ground::Patches] {
        let mut own = Drive::new(&car(), ground, 20.0);
        let mut told = Drive::new(&car(), ground, 20.0);
        for n in 0..10 {
            own.step(input(n));
            told.step(input(n));
        }
        mark(&mut told, ExternalVehicle::Stepped);
        let mut stepper = VehicleStepper::default();
        for n in 10..300 {
            own.step(input(n));
            tick(&mut told, &mut stepper, input(n));
            assert_eq!(own.state(), told.state(), "{ground:?}, tick {n}");
        }
    }
}

#[test]
fn a_vehicle_that_nobody_steps_coasts_and_its_wheels_stay_as_they_are() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 20.0);
    drive.step(VehicleInput::default());
    mark(&mut drive, ExternalVehicle::Stepped);
    let wheels = drive.wheels();
    let before = drive.chassis();
    drive.step(input(0));
    assert_eq!(drive.wheels(), wheels);
    let fell = before.linear.y - drive.chassis().linear.y;
    assert!((fell - 9.81 / 60.0).abs() < 0.01, "fell by {fell} m/s");
}

#[test]
fn a_vehicle_that_follows_has_a_kinematic_body_and_no_wheels() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 10.0);
    drive.step(VehicleInput::default());
    mark(&mut drive, ExternalVehicle::Followed);
    for n in 0..60 {
        let at = drive
            .world
            .get_mut::<WorldTransform>(drive.vehicle)
            .unwrap();
        at.position = at.position.offset(Vec3::new(0.0, 0.0, -0.1));
        let want = *at;
        drive.step(input(n));
        let now = drive.world.get::<WorldTransform>(drive.vehicle).unwrap();
        let off = now.position.relative_to(want.position).length();
        assert!(off < 1e-6 && now.rotation == want.rotation, "{off} m off");
        assert!(drive.world.get::<Wheels>(drive.vehicle).is_none());
    }
    let rigid = drive.world.get::<RigidBody>(drive.vehicle);
    // With the vehicle's centre of mass, which is the point its velocity is that of.
    let followed = RigidBody {
        mass: drive.model.rigid_body().mass,
        ..RigidBody::kinematic()
    };
    assert_eq!(rigid, Some(&followed));

    // Stepped again, it is a dynamic body with wheels.
    mark(&mut drive, ExternalVehicle::Stepped);
    drive.step(VehicleInput::default());
    let rigid = drive.world.get::<RigidBody>(drive.vehicle);
    assert_eq!(rigid, Some(drive.model.rigid_body()));
    assert!(drive.world.get::<Wheels>(drive.vehicle).is_some());
}

#[test]
fn a_vehicles_own_rules_stand_in_for_the_worlds() {
    let rules = VehicleRules {
        tyre_model: TyreModelKind::Brush,
        substeps: 2,
        assists: AssistMask::NONE,
        wetness: 0.4,
    };
    let mut told = Drive::new(&car(), Ground::Slabs, 20.0);
    let mut own = Drive::new(&car(), Ground::Slabs, 20.0);
    let mut plain = Drive::new(&car(), Ground::Slabs, 20.0);
    told.world.insert(told.vehicle, rules).unwrap();
    let settings = own.world.resource_mut::<VehicleSettings>().unwrap();
    settings.tyre_model = rules.tyre_model;
    settings.substeps = rules.substeps;
    settings.assists = rules.assists;
    settings.wetness = rules.wetness;
    for n in 0..120 {
        told.step(input(n));
        own.step(input(n));
        plain.step(input(n));
    }
    assert_eq!(told.state(), own.state());
    assert_ne!(told.state(), plain.state());
}

/// The slab moves as it is said to, though its body lies still.
#[test]
fn wheels_roll_on_ground_that_something_else_carries() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    for _ in 0..120 {
        drive.step(VehicleInput::default());
    }
    let slab = drive.wheels();
    assert_eq!(slab.grounded(), 4);
    let query = euc_physics::QueryFilter::default().exclude_body(drive.body());
    let physics = drive.world.resource::<PhysicsWorld>().unwrap();
    let from = drive.chassis().position;
    let hit = physics
        .query()
        .raycast(&Ray::new(from, -Vec3::Y, 5.0), &query);
    let ground = CarriedGround {
        body: hit.unwrap().body,
        linear: Vec3::new(0.0, 0.0, -2.0),
        angular: Vec3::ZERO,
        centre: from,
    };
    mark(&mut drive, ExternalVehicle::Stepped);
    let mut stepper = VehicleStepper::default();
    for _ in 0..180 {
        // Held on the brake, it goes along with the ground.
        *drive.world.get_mut::<VehicleInput>(drive.vehicle).unwrap() = VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        };
        stepper.step(&mut drive.world, &[drive.vehicle], &[ground]);
        drive.world.run_schedule();
    }
    let speed = drive.chassis().linear;
    assert!((speed.z + 2.0).abs() < 0.05, "{speed:?}");
}

#[test]
fn wheels_that_roll_along_go_on_without_a_jolt() {
    let cruise = VehicleInput {
        throttle: 0.2,
        ..VehicleInput::default()
    };
    for speed in [10.0, 25.0] {
        let mut whole = Drive::new(&car(), Ground::Slabs, speed);
        for _ in 0..120 {
            whole.step(cruise);
        }
        let mut fresh = Drive::new(&car(), Ground::Slabs, speed);
        fresh.step(cruise);
        let chassis = whole.chassis();
        fresh.put(chassis, Wheels::default());
        let wheels = rolling_wheels(&fresh.world, fresh.vehicle, &fresh.chassis());
        for (new, old) in wheels.states().iter().zip(whole.wheels().states()) {
            assert!((new.spin_rad_s / old.spin_rad_s - 1.0).abs() < 0.02);
            assert!((new.compression_m - old.compression_m).abs() < 0.005);
        }
        // Which of two gears an automatic is in follows from how it got there.
        let gears = wheels.drivetrain().gear - whole.wheels().drivetrain().gear;
        assert!((0..=1).contains(&gears), "{gears} at {speed} m/s");
        fresh.put(chassis, wheels);
        for _ in 0..30 {
            whole.step(cruise);
            fresh.step(cruise);
        }
        let (apart, _) = whole.apart(&fresh);
        assert!(apart < 0.05, "{apart} m apart at {speed} m/s");
    }
}

fn hash(model: &VehicleModel, surfaces: &str, tarmac: Option<u16>) -> u64 {
    let mut desc = PhysicsWorldDesc::default();
    if let Some(surface) = tarmac {
        let material = euc_physics::PhysicsMaterial {
            name: "tarmac".to_string(),
            surface: SurfaceType(surface),
            ..Default::default()
        };
        desc.materials.add(material).unwrap();
    }
    let physics = PhysicsWorld::new(desc).unwrap();
    agreement_hash(
        model,
        &SurfaceGripTable::from_ron(surfaces).unwrap(),
        &physics,
        &VehicleWater::default(),
    )
    .unwrap()
}

#[test]
fn whatever_changes_a_step_changes_the_hash() {
    let table = "(surfaces: [(surface: 7, grip: 0.25)])";
    let model = VehicleModel::new(car()).unwrap();
    let mut heavy = car();
    heavy.chassis.mass_kg += 1.0;
    let mut hull = car();
    hull.chassis.half_extents_m[0] += 0.01;
    let hashes = [
        hash(&model, table, None),
        hash(&VehicleModel::new(heavy).unwrap(), table, None),
        hash(&VehicleModel::new(hull).unwrap(), table, None),
        hash(&model, "(surfaces: [(surface: 7, grip: 0.26)])", None),
        hash(&model, table, Some(7)),
        hash(&model, table, Some(3)),
    ];
    assert_eq!(
        hashes[0],
        hash(&VehicleModel::new(car()).unwrap(), table, None)
    );
    for (n, a) in hashes.iter().enumerate() {
        assert!(!hashes[n + 1..].contains(a), "{n}: {hashes:?}");
    }
}

/// Two sides that keep their sea at different heights must not step one boat (VEH-13).
#[test]
fn the_sea_level_changes_the_hash() {
    let model = VehicleModel::new(examples::boat().unwrap()).unwrap();
    let physics = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
    let at = |sea_level_m, tick| {
        let water = VehicleWater { sea_level_m, tick };
        agreement_hash(&model, &SurfaceGripTable::default(), &physics, &water).unwrap()
    };
    let hashes = [at(Some(0.0), None), at(Some(0.5), None), at(None, None)];
    assert!(hashes[0] != hashes[1] && hashes[1] != hashes[2] && hashes[0] != hashes[2]);
    // The tick is no rule: the two sides are never at the same one.
    assert_eq!(hashes[0], at(Some(0.0), Some(7)));
}

#[test]
fn a_state_is_near_one_that_differs_by_rounding_and_far_from_another_gear() {
    let mut a = Drive::new(&car(), Ground::Slabs, 20.0);
    let mut b = Drive::new(&car(), Ground::Slabs, 20.05);
    let mut far = Drive::new(&car(), Ground::Slabs, 21.0);
    for n in 0..30 {
        a.step(input(n));
        b.step(input(n));
        far.step(input(n));
    }
    assert!(a.net_state().is_near(&a.net_state()));
    assert!(a.net_state().is_near(&b.net_state()));
    assert!(!a.net_state().is_near(&far.net_state()));
    let gear = a.wheels().drivetrain().gear;
    for _ in 0..40 {
        a.step(VehicleInput {
            gear_request: GearRequest::Set(i32::from(gear) + 1),
            ..input(0)
        });
        b.step(input(0));
    }
    assert!(!a.net_state().is_near(&b.net_state()));
}

fn shown(world: &World, drive: &Drive, far: bool) -> VehicleTelemetry {
    let input = world.get::<VehicleInput>(drive.vehicle).unwrap();
    let look = VehicleShown::of(&drive.model, &drive.wheels(), input.throttle, input.brake);
    let at = world.get::<WorldTransform>(drive.vehicle).unwrap();
    let velocity = world.get::<Velocity>(drive.vehicle).unwrap();
    show_vehicle(world, drive.vehicle, at, velocity, &look, far).unwrap()
}

/// What another player's game works out is what the simulation has.
#[test]
fn a_vehicle_that_is_shown_looks_as_the_one_that_is_simulated() {
    let mut drive = Drive::new(&car(), Ground::Rolling, 20.0);
    for n in 0..200 {
        drive.step(input(n));
        if n < 60 {
            continue;
        }
        let real = drive.world.get::<VehicleTelemetry>(drive.vehicle).unwrap();
        let seen = shown(&drive.world, &drive, false);
        assert_eq!(seen.gear, real.gear);
        assert!((seen.speed_mps - real.speed_mps).abs() < 1e-3);
        assert!((seen.engine_rpm - real.engine_rpm).abs() < 1.0);
        for (seen, real) in seen.wheels().iter().zip(real.wheels()) {
            // The step looked before physics moved the chassis on by a tick, and a wheel in the
            // simulation turns with its load a little behind its slip.
            if seen.grounded && real.grounded {
                assert!((seen.compression_m - real.compression_m).abs() < 0.03);
                let (a, b) = (seen.spin_rad_s, real.spin_rad_s);
                assert!((a - b).abs() < 0.1 * b.abs().max(5.0), "tick {n}: {a} {b}");
                assert!((seen.slide_mps - real.slide_mps).abs() < 1.5);
            }
            assert!((seen.steer_rad - real.steer_rad).abs() < 0.05, "tick {n}");
            assert_eq!(seen.skid, real.skid);
            assert_eq!(seen.surface, real.surface);
        }
    }
}

#[test]
fn one_that_is_far_stands_on_its_wheels_without_a_ray() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    for _ in 0..180 {
        drive.step(VehicleInput::default());
    }
    let near = shown(&drive.world, &drive, false);
    let far = shown(&drive.world, &drive, true);
    assert!(!far.airborne && !near.airborne);
    for (near, far) in near.wheels().iter().zip(far.wheels()) {
        assert!((near.compression_m - far.compression_m).abs() < 0.005);
        for (near, far) in near.point.iter().zip(far.point) {
            assert!((near - far).abs() < 0.01, "{near} {far}");
        }
    }
    // In a world without its model there is nothing to show.
    drive.world.get_mut::<Vehicle>(drive.vehicle).unwrap().model = AssetId(99);
    let at = WorldTransform {
        position: Default::default(),
        rotation: Quat::IDENTITY,
    };
    let nothing = VehicleShown::default();
    let v = Velocity::default();
    assert!(show_vehicle(&drive.world, drive.vehicle, &at, &v, &nothing, false).is_none());
}
