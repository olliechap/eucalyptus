//! Stepping wheels, their drivetrain, assists and air allocates nothing (VEH-03, VEH-05, VEH-06), at
//! both fidelities and with either tyre model, on ground that stands still and on a body that moves
//! (VEH-16), and neither do a rider (VEH-10) and a hull on waves (VEH-13). Its own test binary without libtest's harness, and physics
//! without workers, so nothing else allocates while the counter runs.

use euc_ecs::{World, WorldDesc};
use euc_env_water::{
    GerstnerWave, OceanSettings, OceanWaves, WaterBody, WaterBodyId, WaterShape, WaterWorld,
};
use euc_math::{DVec3, Quat, Vec2, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, RigidBody, ShapeRef,
    SimJobs, WorldTransform,
};
use euc_vehicles::{
    capabilities, examples, predict_path, pursue, push_vehicles, step_vehicle, AssistMask, Body,
    BoxSlot, Chaser, ChassisKinematics, DamageEffects, Fidelity, GearRequest, MovingGround,
    Neighbour, Pursuit, PursuitGoal, PursuitState, PursuitTuning, Quarry, StepWater,
    SurfaceGripTable, TyreModelKind, VehicleDesc, VehicleInput, VehicleModel, VehicleStepContext,
    WayPoint, Wheels,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    let (car, bike) = (examples::car().unwrap(), examples::motorbike().unwrap());
    run_on(&car, 0.8, RigidBody::fixed(), [1000, 0]);
    run_on(&car, 0.8, RigidBody::dynamic(), [1000, 800]);
    // Two tyres, the wind and the rider's two.
    run_on(&bike, 0.6, RigidBody::fixed(), [1000, 0]);
    // Six wheels (VEH-25).
    let truck = examples::truck().unwrap();
    run_on(&truck, 1.8, RigidBody::fixed(), [1400, 0]);
    run_on(&truck, 1.8, RigidBody::dynamic(), [1400, 1200]);
    // A bicycle's, with an engine that is legs (VEH-27).
    let bicycle = examples::bicycle().unwrap();
    run_on(&bicycle, 0.95, RigidBody::fixed(), [1000, 0]);
    for desc in [examples::boat(), examples::speedboat(), examples::jet_ski()] {
        boat(desc.unwrap());
    }
    chase(&car);
}

/// A chaser's driver, with a way of 32 points and 8 neighbours (VEH-24).
fn chase(car: &VehicleDesc) {
    let model = VehicleModel::new(car.clone()).unwrap();
    let place = |x: f64, z: f64| WorldPos(DVec3::new(x, 0.6, z));
    let body = |x: f64, z: f64| Body {
        motion: ChassisKinematics {
            position: place(x, z),
            rotation: Quat::IDENTITY,
            linear: Vec3::new(0.0, 0.0, -15.0),
            angular: Vec3::ZERO,
            body: None,
        },
        half_extents_m: car.chassis.half_extents_m,
    };
    let corridor: Vec<_> = (0..32)
        .map(|k| WayPoint {
            at: place(0.02 * f64::from(k * k), 10.0 - 5.0 * f64::from(k)),
            half_width_m: 5.0,
        })
        .collect();
    let neighbours: Vec<Neighbour> = (0..8)
        .map(|k| body(2.0, -12.0 * f64::from(k)).into())
        .collect();
    let tuning = PursuitTuning::default();
    let mut state = PursuitState::default();
    let able = capabilities(&model, &DamageEffects::default(), 1.0);
    let before = GLOBAL.report().allocations;
    for tick in 0..200 {
        let pursuit = Pursuit {
            chaser: Chaser {
                desc: car,
                able,
                motion: body(0.0, 0.0).motion,
                gear: 2,
                shifting: false,
            },
            quarry: Quarry {
                body: body(1.0, -40.0),
                seen_s_ago: tick as f32 * 0.02,
            },
            goal: [
                PursuitGoal::Follow,
                PursuitGoal::GetAhead,
                PursuitGoal::Stop,
                PursuitGoal::Box(BoxSlot::Left),
            ][tick % 4],
            corridor: &corridor,
            neighbours: &neighbours,
            tuning: &tuning,
        };
        let input = pursue(&pursuit, &mut state, 1.0 / 60.0);
        assert!(input.throttle + input.brake <= 1.0);
    }
    let after = GLOBAL.report().allocations;
    println!(
        "wheels_alloc: {} allocations in 200 calls of pursue",
        after - before
    );
    assert_eq!(after - before, 0);
}

/// An example hull (VEH-13, VEH-27) on waves.
fn boat(hull: VehicleDesc) {
    let name = hull.name.clone();
    let wave = GerstnerWave {
        direction: Vec2::new(0.0, 1.0),
        wavelength_m: 40.0,
        amplitude_m: 0.4,
        chop_m: 0.2,
        phase_rad: 0.0,
    };
    let ocean = OceanSettings {
        waves: OceanWaves::Waves(vec![wave]),
        ..OceanSettings::calm(0.0)
    };
    let mut water = WaterWorld::new(60).unwrap();
    let body = WaterBody::new(WaterShape::Ocean);
    water.insert(WaterBodyId(1), body).unwrap();
    water.set_ocean(ocean, 0, 0).unwrap();
    let desc = PhysicsWorldDesc::default();
    let model = VehicleModel::new(hull).unwrap();
    let physics = PhysicsWorld::new(desc.clone()).unwrap();
    let surfaces = SurfaceGripTable::default();
    let input = VehicleInput {
        throttle: 0.8,
        steer: 0.3,
        ..VehicleInput::default()
    };
    let mut wheels = Wheels::default();
    let mut run = |ticks: u64| {
        let mut ahead = 0.0f32;
        for tick in 0..ticks {
            let chassis = ChassisKinematics {
                position: WorldPos(DVec3::new(0.0, -0.1, 0.0)),
                rotation: Quat::IDENTITY,
                linear: Vec3::new(0.2, -0.1, -(tick as f32) * 0.05),
                angular: Vec3::new(0.0, 0.2, 0.0),
                body: None,
            };
            let ctx = VehicleStepContext {
                query: &physics.query(),
                filter: QueryFilter::default(),
                materials: &desc.materials,
                surfaces: &surfaces,
                tyres: TyreModelKind::Brush,
                wetness: 0.0,
                substeps: 4,
                assists: AssistMask::ALL,
                damage: DamageEffects::default(),
                ground: None,
                water: Some(StepWater::new(&water, tick, &desc)),
                dt: 1.0 / 60.0,
                tick_dt: 1.0 / 60.0,
            };
            let fidelity = [Fidelity::Full, Fidelity::Reduced][(tick / 2 % 2) as usize];
            let forces = step_vehicle(&ctx, &model, fidelity, &input, &chassis, &mut wheels);
            assert!(!forces.impulses().is_empty());
            for (impulse, _) in forces.impulses() {
                ahead = ahead.max(-impulse.z);
            }
        }
        ahead
    };
    run(8);
    let before = GLOBAL.report().allocations;
    let ahead = run(200);
    let after = GLOBAL.report().allocations;
    println!(
        "wheels_alloc: {} allocations in 200 steps of {name}",
        after - before
    );
    assert!(ahead > 10.0, "the propeller pushed: {ahead}");
    assert_eq!(after - before, 0);
}

/// A chassis held `height` over the ground. `expected` is how many impulses 200 steps give, and how many times a wheel stands on a body that
/// moves in them.
fn run_on(desc: &VehicleDesc, height: f64, body: RigidBody, expected: [usize; 2]) {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    let floor = world.spawn();
    let at = WorldTransform::at(WorldPos(DVec3::new(0.0, -1.0, 0.0)));
    world.insert(floor, at).unwrap();
    let half_extents = Vec3::new(20.0, 1.0, 20.0);
    world
        .insert(floor, Collider::new(ShapeRef::Box { half_extents }))
        .unwrap();
    world.insert(floor, body).unwrap();
    world.run_schedule();

    let model = VehicleModel::new(desc.clone()).unwrap();
    let surfaces = SurfaceGripTable::default();
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(floor).unwrap();
    let shared = [(body, desc.wheel_count().max(4) as u32)];
    let input = |tick: usize| VehicleInput {
        throttle: 0.7,
        brake: if tick % 20 > 14 { 0.5 } else { 0.0 },
        steer: 0.3,
        // The motorbike shifts by hand.
        gear_request: GearRequest::Set(1),
        ..VehicleInput::default()
    };
    let mut wheels = Wheels::default();
    let mut run = |ticks: usize| {
        let mut impulses = (0, 0);
        for tick in 0..ticks {
            let chassis = ChassisKinematics {
                position: WorldPos(DVec3::new(0.0, height, 0.0)),
                rotation: Quat::IDENTITY,
                linear: Vec3::new(1.0, -0.1, -(tick as f32) * 0.1),
                angular: Vec3::new(0.0, 0.2, 0.0),
                body: None,
            };
            let query = physics.query();
            let ctx = VehicleStepContext {
                query: &query,
                filter: QueryFilter::default(),
                materials: &physics.desc().materials,
                surfaces: &surfaces,
                tyres: TyreModelKind::ALL[tick % 2],
                wetness: 0.5,
                substeps: 4,
                assists: AssistMask::ALL,
                damage: DamageEffects::default(),
                ground: Some(MovingGround::new(physics, &shared)),
                water: None,
                dt: 1.0 / 60.0,
                tick_dt: 1.0 / 60.0,
            };
            let fidelity = [Fidelity::Full, Fidelity::Reduced][tick / 2 % 2];
            let forces = step_vehicle(&ctx, &model, fidelity, &input(tick), &chassis, &mut wheels);
            impulses.0 += forces.impulses().len();
            impulses.1 += forces.grounds().iter().flatten().count();
            push_vehicles(physics, [(body, &forces)].into_iter()).keep(physics, &mut wheels);
        }
        impulses
    };
    run(8);
    let before = GLOBAL.report().allocations;
    let impulses = run(200);
    let after = GLOBAL.report().allocations;
    assert_eq!(
        [impulses.0, impulses.1],
        expected,
        "every wheel stood on the ground, in the wind"
    );
    assert!(wheels.drivetrain().gear > 0, "the drivetrain ran");
    println!(
        "wheels_alloc: {} allocations in 200 warm steps",
        after - before
    );
    assert_eq!(after - before, 0);

    // Nor does a path that is predicted, into a list with room for it (VEH-11).
    let chassis = ChassisKinematics {
        position: WorldPos(DVec3::new(0.0, height, 0.0)),
        rotation: Quat::IDENTITY,
        linear: Vec3::new(0.0, 0.0, -5.0),
        angular: Vec3::ZERO,
        body: None,
    };
    let query = physics.query();
    let inputs = [input(0); 60];
    let mut path = Vec::with_capacity(inputs.len());
    let before = GLOBAL.report().allocations;
    for ticks in [1.0, 2.0] {
        let ctx = VehicleStepContext {
            query: &query,
            filter: QueryFilter::default(),
            materials: &physics.desc().materials,
            surfaces: &surfaces,
            tyres: TyreModelKind::Brush,
            wetness: 0.5,
            substeps: 4,
            assists: AssistMask::ALL,
            damage: DamageEffects::default(),
            ground: Some(MovingGround::new(physics, &shared)),
            water: None,
            dt: ticks / 60.0,
            tick_dt: 1.0 / 60.0,
        };
        let desc = physics.desc();
        predict_path(&ctx, &model, desc, &chassis, &wheels, &inputs, &mut path);
        assert_eq!(path.len(), inputs.len());
    }
    let after = GLOBAL.report().allocations;
    println!("wheels_alloc: {} allocations in 2 paths", after - before);
    assert_eq!(after - before, 0);
}
