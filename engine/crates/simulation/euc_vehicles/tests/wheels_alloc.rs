//! Stepping wheels, their drivetrain, assists and air allocates nothing (VEH-03, VEH-05, VEH-06), at both fidelities and
//! with either tyre model. Its own test binary without libtest's harness, and physics without
//! workers, so nothing else allocates while the counter runs.

use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef, SimJobs,
    WorldTransform,
};
use euc_vehicles::{
    examples, step_vehicle, AssistMask, ChassisKinematics, DamageEffects, Fidelity,
    SurfaceGripTable, TyreModelKind, VehicleInput, VehicleModel, VehicleStepContext, Wheels,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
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
    world.run_schedule();

    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    let surfaces = SurfaceGripTable::default();
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let query = physics.query();
    let input = |tick: usize| VehicleInput {
        throttle: 0.7,
        brake: if tick % 20 > 14 { 0.5 } else { 0.0 },
        steer: 0.3,
        ..VehicleInput::default()
    };
    let mut wheels = Wheels::default();
    let mut run = |ticks: usize| {
        let mut impulses = 0;
        for tick in 0..ticks {
            let chassis = ChassisKinematics {
                position: WorldPos(DVec3::new(0.0, 0.8, 0.0)),
                rotation: Quat::IDENTITY,
                linear: Vec3::new(1.0, -0.1, -(tick as f32) * 0.1),
                angular: Vec3::new(0.0, 0.2, 0.0),
                body: None,
            };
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
                dt: 1.0 / 60.0,
                tick_dt: 1.0 / 60.0,
            };
            let fidelity = [Fidelity::Full, Fidelity::Reduced][tick / 2 % 2];
            let forces = step_vehicle(&ctx, &model, fidelity, &input(tick), &chassis, &mut wheels);
            impulses += forces.impulses().len();
        }
        impulses
    };
    run(8);
    let before = GLOBAL.report().allocations;
    let impulses = run(200);
    let after = GLOBAL.report().allocations;
    assert_eq!(
        impulses, 1000,
        "every wheel stood on the ground, in the wind"
    );
    assert!(wheels.drivetrain().gear > 0, "the drivetrain ran");
    println!(
        "wheels_alloc: {} allocations in 200 warm steps",
        after - before
    );
    assert_eq!(after - before, 0);
}
