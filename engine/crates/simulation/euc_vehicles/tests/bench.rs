//! The vehicles' own costs (vehicles spec, Performance budgets). Run with
//! `cargo test --release -p euc_vehicles --test bench -- --ignored --nocapture`.

// A bench times itself by the wall clock.
#![allow(clippy::disallowed_methods)]

mod support;
#[path = "support/traffic.rs"]
mod traffic;

use std::time::Instant;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_env_water::{
    GerstnerWave, OceanSettings, OceanWaves, WaterBody, WaterBodyId, WaterShape, WaterWorld,
};
use euc_math::{DVec3, Quat, Vec2, Vec3, WorldPos};
use euc_physics::{
    PhysicsPlugin, PhysicsSnapshotFilter, PhysicsWorld, PhysicsWorldDesc, QueryFilter, SimJobs,
    SYNC_IN,
};
use euc_vehicles::{
    box_slots, capabilities, examples, predict_vehicle, pursue, spawn_vehicle, step_vehicle,
    vehicle_capabilities, Body, BoxSlot, BuoyancyPoint, Chaser, ChassisKinematics, DamageEffects,
    Fidelity, KinematicPath, Neighbour, Pursuit, PursuitGoal, PursuitState, PursuitTuning, Quarry,
    StepWater, SurfaceGripTable, Vehicle, VehicleClass, VehicleDesc, VehicleFocus, VehicleInput,
    VehicleLod, VehicleLodStats, VehicleModel, VehicleModels, VehicleNetState, VehicleSettings,
    VehicleSpawn, VehicleStepContext, VehicleTelemetry, VehiclesPlugin, WayPoint, Wheels, CHASSIS,
    DAMAGE, FOLLOW, LOD, SIMULATE, TELEMETRY,
};
use euc_verify_harness::bench::{exclusive, record, sample_count};
use support::*;
use traffic::{Stream, Traffic, CITY, SANDBOX};

/// Ticks a client runs again after a correction.
const TICKS: usize = 16;
const ROUNDS: usize = 64;

fn driven(tick: usize) -> VehicleInput {
    VehicleInput {
        throttle: 0.6,
        steer: 0.2 * (tick as f32 * 0.05).sin(),
        ..VehicleInput::default()
    }
}

/// The example car on rolling ground, two seconds into a drive.
fn car() -> Drive {
    car_on(Ground::Rolling)
}

fn car_on(ground: Ground) -> Drive {
    let mut drive = Drive::new(&examples::car().unwrap(), ground, 15.0);
    for tick in 0..120 {
        drive.step(driven(tick));
    }
    drive
}

/// Microseconds that one of `count` runs of `body` takes, `sample_count` times.
fn time(count: usize, mut body: impl FnMut()) -> Vec<f64> {
    body();
    (0..sample_count())
        .map(|_| {
            let start = Instant::now();
            for _ in 0..count {
                body();
            }
            1e6 * start.elapsed().as_secs_f64() / count as f64
        })
        .collect()
}

/// For a bench that holds [`exclusive`].
fn step(bench: &str, fidelity: Fidelity) {
    step_on(car(), bench, fidelity);
}

fn step_on(mut drive: Drive, bench: &str, fidelity: Fidelity) {
    drive.fidelity(fidelity);
    drive.step(driven(120));
    let wheels = drive.wheels();
    let samples = time(1000, || {
        let mut wheels = wheels;
        std::hint::black_box(drive.step_alone(&driven(121), &mut wheels));
    });
    record(bench, "µs", &samples);
}

#[test]
#[ignore = "a benchmark"]
fn bench_car_full() {
    let _alone = exclusive();
    step("euc_vehicles::bench_car_full", Fidelity::Full);
}

#[test]
#[ignore = "a benchmark"]
fn bench_car_reduced() {
    let _alone = exclusive();
    step("euc_vehicles::bench_car_reduced", Fidelity::Reduced);
}

/// The motorbike with its rider, at the same speed.
fn motorbike() -> Drive {
    let mut drive = Drive::new(&examples::motorbike().unwrap(), Ground::Rolling, 15.0);
    for tick in 0..120 {
        drive.step(driven(tick));
    }
    drive
}

#[test]
#[ignore = "a benchmark"]
fn bench_motorbike_full() {
    let _alone = exclusive();
    let bench = "euc_vehicles::bench_motorbike_full";
    step_on(motorbike(), bench, Fidelity::Full);
}

#[test]
#[ignore = "a benchmark"]
fn bench_motorbike_reduced() {
    let _alone = exclusive();
    let bench = "euc_vehicles::bench_motorbike_reduced";
    step_on(motorbike(), bench, Fidelity::Reduced);
}

/// The launch list's five on wheels (VEH-25, VEH-27), the truck with six.
#[test]
#[ignore = "a benchmark"]
fn bench_launch_list() {
    let _alone = exclusive();
    for desc in [
        examples::hatchback(),
        examples::sports_car(),
        examples::suv(),
        examples::truck(),
        examples::bicycle(),
    ] {
        let desc = desc.unwrap();
        for (fidelity, at) in [(Fidelity::Full, "full"), (Fidelity::Reduced, "reduced")] {
            let speed = if desc.class == VehicleClass::Bicycle {
                8.0
            } else {
                15.0
            };
            let mut drive = Drive::new(&desc, Ground::Rolling, speed);
            for tick in 0..120 {
                drive.step(driven(tick));
            }
            let name = desc.name.trim_start_matches("example_");
            step_on(drive, &format!("euc_vehicles::bench_{name}_{at}"), fidelity);
        }
    }
}

/// Two seconds of a car's path in 60 steps of two ticks, and in 120 of one; and what it can do.
#[test]
#[ignore = "a benchmark"]
fn bench_predict_path() {
    let _alone = exclusive();
    let drive = car();
    let mut path = Vec::with_capacity(120);
    for (bench, inputs, ticks) in [
        ("euc_vehicles::bench_predict_path", 60, 2),
        ("euc_vehicles::bench_predict_path_every_tick", 120, 1),
    ] {
        let inputs = vec![driven(121); inputs];
        let samples = time(100, || {
            let found = predict_vehicle(&drive.world, drive.vehicle, &inputs, ticks, &mut path);
            assert!(std::hint::black_box(found));
        });
        record(bench, "µs", &samples);
    }
    let samples = time(100, || {
        std::hint::black_box(vehicle_capabilities(&drive.world, drive.vehicle));
    });
    record("euc_vehicles::bench_capabilities", "µs", &samples);
}

/// A call of a chaser's driver on a way of 32 points with 8 neighbours (VEH-24), and on longer ones with
/// more (VEH-30). They all go the same way. The last of the goals is Follow for one that turns round, on
/// the way in the other order (VEH-31).
#[test]
#[ignore = "a benchmark"]
fn bench_pursue() {
    let _alone = exclusive();
    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    let half_extents_m = model.desc().chassis.half_extents_m;
    let place = |x: f64, z: f64| WorldPos(DVec3::new(x, 0.6, z));
    let body = |x: f64, z: f64| Body {
        motion: ChassisKinematics {
            position: place(x, z),
            rotation: Quat::IDENTITY,
            linear: Vec3::new(0.0, 0.0, -15.0),
            angular: Vec3::ZERO,
            body: None,
        },
        half_extents_m,
    };
    let tuning = PursuitTuning::default();
    let able = capabilities(&model, &DamageEffects::default(), 1.0);
    let goals = [
        ("follow", PursuitGoal::Follow),
        ("get_ahead", PursuitGoal::GetAhead),
        ("box", PursuitGoal::Box(BoxSlot::Left)),
        ("stop", PursuitGoal::Stop),
        ("turn", PursuitGoal::Follow),
    ];
    for (points, bends, others) in [(32, 0.02, 8), (49, 0.01, 20), (400, 0.0, 40)] {
        let mut corridor: Vec<_> = (0..points)
            .map(|k| WayPoint {
                at: place(bends * f64::from(k * k), 10.0 - 5.0 * f64::from(k)),
                half_width_m: 5.0,
            })
            .collect();
        let neighbours: Vec<Neighbour> = (0..others)
            .map(|k| match others {
                8 => body(2.0, -12.0 * f64::from(k)).into(),
                _ => body(
                    2.0 * f64::from(k % 3) - 2.0,
                    -12.0 * f64::from(k / 2) - 10.0,
                )
                .into(),
            })
            .collect();
        for (name, goal) in goals {
            let mut state = PursuitState::default();
            let mut motion = body(0.0, 0.0).motion;
            if name == "turn" {
                corridor.reverse();
                motion.linear = Vec3::new(0.0, 0.0, -3.0);
            }
            let samples = time(10_000, || {
                let pursuit = Pursuit {
                    chaser: Chaser {
                        desc: model.desc(),
                        able,
                        motion,
                        gear: 2,
                        shifting: false,
                    },
                    quarry: Quarry {
                        body: body(1.0, -40.0),
                        seen_s_ago: 0.1,
                    },
                    goal,
                    corridor: &corridor,
                    neighbours: &neighbours,
                    tuning: &tuning,
                };
                let pursuit = std::hint::black_box(&pursuit);
                std::hint::black_box(pursue(pursuit, &mut state, 1.0 / 60.0));
            });
            let bench = match points {
                32 => format!("euc_vehicles::bench_pursue_{name}"),
                _ => format!("euc_vehicles::bench_pursue_{name}_{points}_points_{others}_others"),
            };
            record(&bench, "µs", &samples);
        }
    }
    let chasers: Vec<Body> = (0..8)
        .map(|k| body(f64::from((k * 7) % 11) - 5.0, 8.0 + 3.0 * f64::from(k)))
        .collect();
    let (quarry, mut slots) = (body(0.0, 0.0), [None; 8]);
    let samples = time(10_000, || {
        let (quarry, chasers) = std::hint::black_box((&quarry, &chasers));
        box_slots(quarry, chasers, std::hint::black_box(&mut slots));
    });
    record("euc_vehicles::bench_box_slots", "µs", &samples);
}

/// The same with every wheel on a body that moves, against [`bench_car_level`].
#[test]
#[ignore = "a benchmark"]
fn bench_car_moving_ground() {
    let _alone = exclusive();
    let drive = car_on(Ground::Loose);
    assert!((0..4).all(|w| drive.wheels().stood_on(w).is_some()));
    let bench = "euc_vehicles::bench_car_moving_ground";
    step_on(drive, bench, Fidelity::Full);
}

#[test]
#[ignore = "a benchmark"]
fn bench_car_level() {
    let _alone = exclusive();
    let bench = "euc_vehicles::bench_car_level";
    step_on(car_on(Ground::Slabs), bench, Fidelity::Full);
}

/// A step with a bent steering, a worn engine and a burst tyre, against [`bench_car_full`].
#[test]
#[ignore = "a benchmark"]
fn bench_car_damaged() {
    let _alone = exclusive();
    let mut drive = car();
    drive.step(driven(120));
    for (part, share) in [("steering", 0.5), ("engine", 0.5), ("tyre_rear_left", 1.0)] {
        drive.hurt(part, share);
    }
    for _ in 0..60 {
        drive.step(driven(121));
    }
    let wheels = drive.wheels();
    let samples = time(1000, || {
        let mut wheels = wheels;
        std::hint::black_box(drive.step_alone(&driven(121), &mut wheels));
    });
    record("euc_vehicles::bench_car_damaged", "µs", &samples);
}

/// A correction: the body put back, the wheels unpacked and 16 ticks run again. The step's own
/// part is printed apart from physics' (`step_subset`, whose cost is physics' to bring down).
#[test]
#[ignore = "a benchmark"]
fn bench_vehicle_resim() {
    let _alone = exclusive();
    let mut drive = car();
    let body = drive.body();
    let filter = PhysicsSnapshotFilter::only([body]);
    let physics = drive.world.resource::<PhysicsWorld>().unwrap();
    let saved = physics.snapshot_filtered(&filter).unwrap();
    let (chassis, net) = (drive.chassis(), drive.net_state());

    let model = drive.model.clone();
    let unpacked = || net.unpack(&model, &chassis, DT).unwrap();
    let whole = time(ROUNDS, || {
        drive.restore(&saved, unpacked());
        for tick in 0..TICKS {
            drive.resimulate(&driven(120 + tick));
        }
    });
    record("euc_vehicles::bench_vehicle_resim", "µs", &whole);

    // The same steps over the same places, without physics between them.
    drive.restore(&saved, unpacked());
    let mut places: Vec<Wheels> = Vec::new();
    let mut poses = Vec::new();
    for tick in 0..TICKS {
        places.push(drive.wheels());
        poses.push(drive.chassis());
        drive.resimulate(&driven(120 + tick));
    }
    let own = time(ROUNDS, || {
        for (tick, (wheels, chassis)) in places.iter().zip(&poses).enumerate() {
            let mut wheels = *wheels;
            let forces = drive.step_from(&driven(120 + tick), chassis, &mut wheels);
            std::hint::black_box(forces);
        }
    });
    let wheels = drive.wheels();
    let packing = time(1000, || {
        let net = VehicleNetState::pack(&model, &chassis, DT, std::hint::black_box(&wheels));
        std::hint::black_box(net.unpack(&model, &chassis, DT)).unwrap();
    });
    let median = |samples: &[f64]| {
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted[sorted.len() / 2]
    };
    let (whole, own) = (median(&whole), median(&own));
    println!(
        "{TICKS} ticks: {whole:.1} us, of which vehicle steps {own:.1} us and physics {:.1} us; \
         a state packed and unpacked: {:.2} us",
        whole - own,
        median(&packing)
    );
}

/// The vehicles' systems.
const SYSTEMS: [&str; 6] = [LOD, CHASSIS, FOLLOW, SIMULATE, TELEMETRY, DAMAGE];

/// Runs a tick and says how many microseconds each of `systems` took.
fn tick<const N: usize>(traffic: &mut Traffic, z: f32, systems: [&str; N]) -> [f64; N] {
    let taken = |traffic: &Traffic| {
        let timings = traffic.world.system_timings();
        systems.map(|own| timings.iter().find(|(name, _)| *name == own).unwrap().1)
    };
    let before = taken(traffic);
    traffic.tick(z);
    let after = taken(traffic);
    std::array::from_fn(|i| (after[i] - before[i]) as f64 / 1000.0)
}

/// Cars in lanes round a player. Three quarters of
/// the time the player drives along with them; then they jump up and down the road, and vehicles
/// get and lose bodies as fast as `vehicles.max_lod_changes_per_tick` lets them.
fn traffic(bench: &str, stream: Stream, mesh: bool, workers: usize) {
    let mut traffic = Traffic::of(stream, mesh, workers);
    let most = traffic.settings().max_lod_changes_per_tick;
    let middle = |tick| Traffic::middle(stream, tick);
    let stats = |t: &Traffic| *t.world.resource::<VehicleLodStats>().unwrap();
    for tick in 0..240 {
        traffic.tick(middle(tick));
    }
    assert!(traffic.is_split(stream), "{:?}", stats(&traffic));
    let (mut along, mut parts) = (Vec::new(), [0.0; SYSTEMS.len()]);
    for at in 240..600 {
        let took = tick(&mut traffic, middle(at), SYSTEMS);
        along.push(took.iter().sum());
        for (part, took) in parts.iter_mut().zip(took) {
            *part += took / 360.0;
        }
    }
    let calm = traffic.steps_every_other_tick();
    let (mut jumping, mut changing) = (Vec::new(), Vec::new());
    for at in 600..840 {
        let jump = if at / 40 % 2 == 0 { 120.0 } else { -120.0 };
        let took = tick(&mut traffic, middle(at) + jump, SYSTEMS).iter().sum();
        jumping.push(took);
        if stats(&traffic).changes == most {
            changing.push(took);
        }
    }
    assert!(changing.len() > 20, "{} ticks of changes", changing.len());
    let ground = if mesh { "mesh" } else { "height field" };
    println!(
        "{} cars on a {ground}, {workers} workers; {calm} of {} Reduced step every other tick:",
        stream.cars, stream.reduced
    );
    for (what, samples) in [
        ("driving along", &along),
        ("jumping", &jumping),
        ("ticks of the most changes", &changing),
    ] {
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        let at = |share: f64| sorted[((sorted.len() - 1) as f64 * share) as usize];
        println!(
            "  {what} ({}): mean {:.0} us, median {:.0}, 99 in 100 within {:.0}, worst {:.0} (the {}th)",
            sorted.len(),
            sorted.iter().sum::<f64>() / sorted.len() as f64,
            at(0.5),
            at(0.99),
            at(1.0),
            samples.iter().position(|&took| took == at(1.0)).unwrap(),
        );
    }
    println!("  mean of {SYSTEMS:?} driving along: {parts:.1?} us");
    if !mesh && workers == 4 {
        record(bench, "µs", &along);
    }
}

#[test]
#[ignore = "a benchmark"]
fn bench_traffic_150() {
    let _alone = exclusive();
    for (mesh, workers) in [(false, 1), (true, 1), (false, 4), (true, 4)] {
        let bench = "euc_vehicles::bench_traffic_150";
        traffic(bench, SANDBOX, mesh, workers);
    }
}

/// A client of P5's dense city (VEH-23).
#[test]
#[ignore = "a benchmark"]
fn bench_city_traffic_400() {
    let _alone = exclusive();
    for (mesh, workers) in [(false, 1), (true, 1), (false, 4), (true, 4)] {
        let bench = "euc_vehicles::bench_city_traffic_400";
        traffic(bench, CITY, mesh, workers);
    }
}

/// What following its path costs a vehicle a tick.
#[test]
#[ignore = "a benchmark"]
fn bench_car_kinematic() {
    let _alone = exclusive();
    let mut traffic = Traffic::of(SANDBOX, false, 0);
    traffic.settings().max_full = 0;
    traffic.settings().max_reduced = 0;
    let samples: Vec<f64> = (0..600)
        .map(|_| {
            let [follow] = tick(&mut traffic, 0.0, [FOLLOW]);
            follow / 150.0
        })
        .collect();
    record("euc_vehicles::bench_car_kinematic", "µs", &samples);
}

fn boat() -> VehicleDesc {
    examples::boat().unwrap()
}

/// A hull with every point in `by`, on an ocean of eight waves.
fn harbour(mut desc: VehicleDesc, by: usize, boats: usize) -> (World, Vec<Entity>, VehicleModel) {
    let hull = desc.hull.as_mut().unwrap();
    for point in std::mem::take(&mut hull.buoyancy_points) {
        for part in 0..by {
            let mut position = point.position;
            position[2] += 1.2 * ((part as f32 + 0.5) / by as f32 - 0.5);
            hull.buoyancy_points.push(BuoyancyPoint {
                position,
                volume_m3: point.volume_m3 / by as f32,
                ..point
            });
        }
    }
    let waves = (0..8).map(|n| GerstnerWave {
        direction: Vec2::new((0.2 * n as f32).sin(), (0.2 * n as f32).cos()),
        wavelength_m: 60.0 / (n + 1) as f32,
        amplitude_m: 0.4 / (n + 1) as f32,
        chop_m: 0.3 / (n + 1) as f32,
        phase_rad: n as f32,
    });
    let settings = OceanSettings {
        waves: OceanWaves::Waves(waves.collect()),
        ..OceanSettings::calm(0.0)
    };
    let mut water = WaterWorld::new(60).unwrap();
    let ocean = WaterBody::new(WaterShape::Ocean);
    water.insert(WaterBodyId(1), ocean).unwrap();
    water.set_ocean(settings, 0, 0).unwrap();

    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    world.insert_resource(water);
    let model = VehicleModel::new(desc).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(AssetId(1), model.clone());
    let boats = (0..boats)
        .map(|n| {
            let at = WorldPos(DVec3::new(12.0 * n as f64, 0.0, 0.0));
            let boat = spawn_vehicle(&mut world, &VehicleSpawn::at(AssetId(1), at)).unwrap();
            *world.get_mut::<VehicleInput>(boat).unwrap() = driven(0);
            boat
        })
        .collect();
    (world, boats, model)
}

fn boat_step(bench: &str, desc: VehicleDesc, by: usize, fidelity: Fidelity) {
    let (mut world, boats, model) = harbour(desc, by, 1);
    for _ in 0..120 {
        world.run_schedule();
    }
    let boat = boats[0];
    let wheels = *world.get::<Wheels>(boat).unwrap();
    let telemetry = world.get::<VehicleTelemetry>(boat).unwrap();
    assert!(telemetry.immersed > 0.1, "it is afloat");
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let body = physics.body_of(boat).unwrap();
    let (position, rotation) = physics.body_pose(body).unwrap();
    let (linear, angular) = physics.body_velocity(body).unwrap();
    let chassis = ChassisKinematics {
        position,
        rotation,
        linear,
        angular,
        body: Some(body),
    };
    let settings = world.resource::<VehicleSettings>().unwrap();
    let water = world.resource::<WaterWorld>().unwrap();
    let desc = physics.desc();
    let ctx = VehicleStepContext {
        query: &physics.query(),
        filter: QueryFilter::default(),
        materials: &desc.materials,
        surfaces: world.resource::<SurfaceGripTable>().unwrap(),
        tyres: settings.tyre_model,
        wetness: settings.wetness,
        substeps: settings.substeps,
        assists: settings.assists,
        damage: DamageEffects::default(),
        ground: None,
        water: Some(StepWater::new(water, physics.tick(), desc)),
        dt: desc.tick_dt(),
        tick_dt: desc.tick_dt(),
    };
    let samples = time(300, || {
        let mut wheels = wheels;
        let input = driven(121);
        let forces = step_vehicle(&ctx, &model, fidelity, &input, &chassis, &mut wheels);
        std::hint::black_box(forces);
    });
    record(bench, "µs", &samples);
}

/// A step with 64 points on an ocean, and the example's with its 8.
#[test]
#[ignore = "a benchmark"]
fn bench_boat() {
    let _alone = exclusive();
    boat_step("euc_vehicles::bench_boat", boat(), 8, Fidelity::Full);
    boat_step(
        "euc_vehicles::bench_boat_reduced",
        boat(),
        8,
        Fidelity::Reduced,
    );
    boat_step(
        "euc_vehicles::bench_boat_8_points",
        boat(),
        1,
        Fidelity::Full,
    );
    for (bench, desc) in [
        ("euc_vehicles::bench_speedboat", examples::speedboat()),
        ("euc_vehicles::bench_jet_ski", examples::jet_ski()),
    ] {
        boat_step(bench, desc.unwrap(), 1, Fidelity::Full);
    }
}

/// What following its path on the waves costs a boat of 8 points a tick.
#[test]
#[ignore = "a benchmark"]
fn bench_boat_kinematic() {
    const BOATS: usize = 100;
    let _alone = exclusive();
    let (mut world, boats, _) = harbour(boat(), 1, BOATS);
    for (n, boat) in boats.into_iter().enumerate() {
        let points = [0.0, -400.0].map(|z| WorldPos(DVec3::new(12.0 * n as f64, 0.0, z)));
        world
            .insert(boat, KinematicPath::new(&points, 5.0).unwrap())
            .unwrap();
        world.insert(boat, VehicleLod::default()).unwrap();
        world.get_mut::<Vehicle>(boat).unwrap().fidelity = Fidelity::Kinematic;
    }
    let settings = world.resource_mut::<VehicleSettings>().unwrap();
    (settings.max_full, settings.max_reduced) = (0, 0);
    let focus = world.resource_mut::<VehicleFocus>().unwrap();
    focus.0.push(WorldPos(DVec3::new(0.0, 0.0, 0.0)));
    let taken = |world: &World| {
        let timings = world.system_timings();
        timings.iter().find(|(name, _)| *name == FOLLOW).unwrap().1
    };
    for _ in 0..120 {
        world.run_schedule();
    }
    let stats = *world.resource::<VehicleLodStats>().unwrap();
    assert_eq!(stats.kinematic as usize, BOATS);
    let samples: Vec<f64> = (0..300)
        .map(|_| {
            let before = taken(&world);
            world.run_schedule();
            (taken(&world) - before) as f64 / 1000.0 / BOATS as f64
        })
        .collect();
    record("euc_vehicles::bench_boat_kinematic", "µs", &samples);
}

/// What a tick that gives one car its body costs over the tick before it, physics' making of the
/// body included.
#[test]
#[ignore = "a benchmark"]
fn bench_promote() {
    let _alone = exclusive();
    let one = Stream { cars: 1, ..SANDBOX };
    let mut traffic = Traffic::of(one, false, 0);
    let mut samples = Vec::new();
    let mut before = 0.0;
    for at in 0..1200 {
        // Near for a while, then far for a while.
        let z = if at / 40 % 2 == 0 { 0.0 } else { 5000.0 };
        let took = tick(&mut traffic, z, [LOD, CHASSIS, SYNC_IN]);
        let now: f64 = took.iter().sum();
        let stats = traffic.world.resource::<VehicleLodStats>().unwrap();
        if stats.changes == 1 && stats.kinematic == 0 {
            samples.push((now - before).max(0.0));
        }
        before = now;
    }
    record("euc_vehicles::bench_promote", "µs", &samples);
}
