//! GAME-15: a driver in a vehicle that no network steps, beside the network's own systems.

use euc_animation::AnimationPlugin;
use euc_asset_db::AssetId;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_gameplay::{
    bail_out, seats_of, spawn_player, start_mount, ControllerKind, GameplayPlugin, Mountable,
    MovementParams, PlayerId, RidePhase, Riding, SeatFit, VEHICLE_SEATS,
};
use euc_gameplay_net::harness::{self, vehicle_intent};
use euc_gameplay_net::{
    make_networked, make_networked_vehicle, NetSide, NetVehiclePlugin, HAND_OVER_VEHICLES,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorldDesc, ShapeRef, SimJobs, Velocity, WorldTransform,
};
use euc_replication::{NetEntity, NetId};
use euc_vehicles::{
    examples, spawn_vehicle, VehicleInput, VehicleModel, VehicleModels, VehicleSpawn,
    VehiclesPlugin,
};

const CAR: AssetId = AssetId(1);

/// A car, and a pawn at its door, in a deterministic world.
fn car_and_pawn(networked: bool) -> (World, Entity, Entity) {
    world_with(networked, true)
}

fn world_with(networked: bool, animation: bool) -> (World, Entity, Entity) {
    let at = |x, y| WorldPos(DVec3::new(x, y, 0.0));
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(0));
    let physics = PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    };
    PhysicsPlugin::new(physics).install(&mut world).unwrap();
    GameplayPlugin::default().install(&mut world).unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    if networked {
        let plugin = NetVehiclePlugin::new(NetSide::Server, vehicle_intent(true));
        plugin.install(&mut world);
        assert!(world.system_names().any(|n| n == HAND_OVER_VEHICLES));
    }
    assert!(world.system_names().any(|n| n == VEHICLE_SEATS));
    if animation {
        AnimationPlugin::default().install(&mut world);
    }
    let floor = world.spawn();
    world
        .insert(floor, WorldTransform::at(at(0.0, -1.0)))
        .unwrap();
    let slab = ShapeRef::cuboid(Vec3::new(50.0, 1.0, 50.0));
    world.insert(floor, Collider::new(slab)).unwrap();
    let desc = examples::car().unwrap();
    let seats = seats_of(&desc, &SeatFit::default());
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(CAR, VehicleModel::new(desc).unwrap());
    let car = spawn_vehicle(&mut world, &VehicleSpawn::at(CAR, at(0.0, 0.85))).unwrap();
    world.insert(car, seats).unwrap();
    let kind = ControllerKind::LocalHuman;
    let params = MovementParams::default();
    let (_, pawn) =
        spawn_player(&mut world, PlayerId(1), kind, params, at(-1.5, 0.0), 0.0).unwrap();
    world.run_schedule();
    (world, pawn, car)
}

/// Where the car and its driver are, tick by tick.
fn drive(networked: bool) -> Vec<(WorldTransform, WorldTransform)> {
    let (mut world, pawn, car) = car_and_pawn(networked);
    assert_eq!(start_mount(&mut world, pawn, car), Ok(RidePhase::Seated));
    let mut seen = Vec::new();
    for tick in 0..240 {
        if tick < 180 {
            *world.get_mut::<VehicleInput>(car).unwrap() = VehicleInput {
                throttle: 0.8,
                steer: 0.3,
                ..VehicleInput::default()
            };
        } else if tick == 180 {
            bail_out(&mut world, pawn).unwrap();
        }
        world.run_schedule();
        let place = |e| *world.get::<WorldTransform>(e).unwrap();
        seen.push((place(car), place(pawn)));
    }
    seen
}

#[test]
fn a_network_s_systems_beside_it_change_no_drive() {
    let alone = drive(false);
    let last = alone.last().unwrap().0.position;
    assert!(last.relative_to(WorldPos::ORIGIN).length() > 10.0);
    assert_eq!(alone, drive(true));
}

/// GAME-73: a networked vehicle takes a pawn by gameplay's own seats, and is driven by it.
#[test]
fn a_networked_vehicle_takes_a_driver() {
    let (mut world, pawn, car) = car_and_pawn(true);
    let registry = harness::registry(&mut World::new(WorldDesc::default()));
    make_networked_vehicle(&mut world, car, registry.class("prop").unwrap()).unwrap();
    assert_eq!(start_mount(&mut world, pawn, car), Ok(RidePhase::Seated));
}

/// A server without `AnimationPlugin` puts riders on their seats itself.
#[test]
fn a_server_without_animation_seats_them_too() {
    let (mut world, pawn, car) = world_with(true, false);
    let registry = harness::registry(&mut World::new(WorldDesc::default()));
    make_networked_vehicle(&mut world, car, registry.class("prop").unwrap()).unwrap();
    world
        .insert(car, NetId(NetEntity::new(7, 0).unwrap()))
        .unwrap();
    make_networked(&mut world, pawn, registry.class("pawn").unwrap()).unwrap();
    assert_eq!(start_mount(&mut world, pawn, car), Ok(RidePhase::Seated));
    world.get_mut::<Velocity>(car).unwrap().linear = Vec3::new(0.0, 0.0, -8.0);
    for _ in 0..30 {
        world.run_schedule();
    }
    let seat = world.get::<Mountable>(car).unwrap().seats[0].offset;
    let place = |e| *world.get::<WorldTransform>(e).unwrap();
    let (on, is) = (place(car), place(pawn));
    let want = on.position.offset(on.rotation.rotate(seat.translation));
    assert!(on.position.relative_to(WorldPos::ORIGIN).length() > 0.5);
    assert!(is.position.relative_to(want).length() < 1e-4);
    bail_out(&mut world, pawn).unwrap();
    world.run_schedule();
    assert!(world.get::<Riding>(pawn).is_none());
}
