//! Stepping wheels, their drivetrain, assists and air allocates nothing (VEH-03, VEH-05, VEH-06), at both fidelities and
//! with either tyre model, on ground that stands still and on a body that moves (VEH-16). Its own
//! test binary without libtest's harness, and physics without workers, so nothing else allocates while the counter runs.

use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, RigidBody, ShapeRef,
    SimJobs, WorldTransform,
};
use euc_vehicles::{
    examples, predict_path, push_vehicles, step_vehicle, AssistMask, ChassisKinematics,
    DamageEffects, Fidelity, MovingGround, SurfaceGripTable, TyreModelKind, VehicleInput,
    VehicleModel, VehicleStepContext, Wheels,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    run_on(RigidBody::fixed(), 0);
    run_on(RigidBody::dynamic(), 800);
}

/// `stood` is how many times a wheel stands on a body that moves in 200 steps.
fn run_on(body: RigidBody, stood: usize) {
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

    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    let surfaces = SurfaceGripTable::default();
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let body = physics.body_of(floor).unwrap();
    let shared = [(body, 4)];
    let input = |tick: usize| VehicleInput {
        throttle: 0.7,
        brake: if tick % 20 > 14 { 0.5 } else { 0.0 },
        steer: 0.3,
        ..VehicleInput::default()
    };
    let mut wheels = Wheels::default();
    let mut run = |ticks: usize| {
        let mut impulses = (0, 0);
        for tick in 0..ticks {
            let chassis = ChassisKinematics {
                position: WorldPos(DVec3::new(0.0, 0.8, 0.0)),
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
        impulses,
        (1000, stood),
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
        position: WorldPos(DVec3::new(0.0, 0.8, 0.0)),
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
