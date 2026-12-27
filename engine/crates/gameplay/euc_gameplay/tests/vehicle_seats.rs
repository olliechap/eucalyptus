//! Pawns in vehicles (GAME-15): in by use at the nearest door, driving, another seat, out, off at
//! speed, and thrown off. The example vehicles on physics; the riders have no rig.
#![cfg(feature = "vehicles")]

use std::f32::consts::PI;

use euc_animation::{AnimationPlugin, ModelFacing, RiderSeat};
use euc_asset_db::AssetId;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_gameplay::camera::{
    ActiveView, CameraMode, CameraParams, CameraRig, CameraView, FreeCameraInput, FreeCameraParams,
    FreeCameraRange, ViewArbiter, ViewCandidate, ViewKind,
};
use euc_gameplay::harness::{wp, GreyboxBuilder};
use euc_gameplay::*;
use euc_input::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef, SimJobs,
    TickAlpha, Velocity, WorldTransform,
};
use euc_platform::{DeviceId, KeyCode, RawInputEvent, RawInputKind};
use euc_reflect::LocKey;
use euc_vehicles::{
    examples, spawn_vehicle, AssistMask, ExternalVehicle, SeatRole, VehicleDesc, VehicleEvent,
    VehicleInput, VehicleModel, VehicleModels, VehicleSpawn, VehiclesPlugin, Wheels,
};

const MODEL: AssetId = AssetId(1);
const LIMIT: f32 = 2.0;

struct Scene {
    world: World,
    vehicle: Entity,
    desc: VehicleDesc,
    /// Controller and pawn.
    players: Vec<(Entity, Entity)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Order {
    VehiclesFirst,
    GameplayFirst,
}

/// The height of the origin over level ground, a little down on its springs.
fn ride_height(desc: &VehicleDesc) -> f32 {
    let Some(axle) = desc.axles.first() else {
        return desc.chassis.half_extents_m[1];
    };
    let load = desc.chassis.mass_kg * 9.81 / desc.wheel_count() as f32;
    let suspension = &axle.wheel.suspension;
    suspension.rest_length_m + axle.wheel.radius_m
        - axle.position[1]
        - load / suspension.spring_n_per_m
}

/// Tiles of 100 m whose top is at 0.
fn road() -> GreyboxBuilder {
    let tiles = (-2..=2).flat_map(|x| (-3..=3).map(move |z| (x, z)));
    tiles.fold(GreyboxBuilder::new(), |ground, (x, z)| {
        let (x, z) = (f64::from(x) * 100.0, f64::from(z) * 100.0);
        ground.block(wp(x - 50.0, -2.0, z - 50.0), wp(x + 50.0, 0.0, z + 50.0), 0)
    })
}

impl Scene {
    fn new(desc: &VehicleDesc, ground: &GreyboxBuilder) -> Self {
        Self::build(desc, ground, 0, Order::VehiclesFirst, Quat::IDENTITY, 0.0)
    }

    fn rolling(desc: &VehicleDesc, speed: f32) -> Self {
        let turned = Quat::IDENTITY;
        Self::build(desc, &road(), 0, Order::VehiclesFirst, turned, speed)
    }

    fn build(
        desc: &VehicleDesc,
        ground: &GreyboxBuilder,
        workers: usize,
        order: Order,
        turned: Quat,
        speed: f32,
    ) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        world.insert_resource(SimJobs::new(workers));
        let physics = PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        };
        PhysicsPlugin::new(physics).install(&mut world).unwrap();
        let respawn = RespawnRules {
            kill_height: -100.0,
        };
        if order == Order::VehiclesFirst {
            VehiclesPlugin.install(&mut world).unwrap();
            GameplayPlugin { respawn }.install(&mut world).unwrap();
        } else {
            GameplayPlugin { respawn }.install(&mut world).unwrap();
            VehiclesPlugin.install(&mut world).unwrap();
        }
        AnimationPlugin::default().install(&mut world);
        CombatPlugin.install(&mut world);
        ground.spawn(&mut world);
        let model = VehicleModel::new(desc.clone()).unwrap();
        world
            .resource_mut::<VehicleModels>()
            .unwrap()
            .insert(MODEL, model);
        let mut scene = Self {
            world,
            vehicle: Entity::from_bits(1 << 32).unwrap(),
            desc: desc.clone(),
            players: Vec::new(),
        };
        let up = turned.rotate(Vec3::UP) * ride_height(desc);
        scene.vehicle = scene.spawn(WorldPos::ORIGIN.offset(up), turned, speed);
        scene
    }

    fn spawn(&mut self, at: WorldPos, rotation: Quat, speed: f32) -> Entity {
        let spawn = VehicleSpawn {
            rotation,
            velocity: Velocity {
                linear: rotation.rotate(-Vec3::Z) * speed,
                angular: Vec3::ZERO,
            },
            ..VehicleSpawn::at(MODEL, at)
        };
        let vehicle = spawn_vehicle(&mut self.world, &spawn).unwrap();
        let seats = seats_of(&self.desc, &SeatFit::default());
        self.world.insert(vehicle, seats).unwrap();
        let use_ = Interactable {
            prompt: LocKey::from_id("vehicle.enter"),
            hold_secs: 0.0,
            range_m: 3.0,
            required_tags: Vec::new(),
            action: InteractAction::Use,
            enabled: true,
        };
        self.world.insert(vehicle, use_).unwrap();
        vehicle
    }

    fn seats(&mut self) -> &mut Mountable {
        self.world.get_mut::<Mountable>(self.vehicle).unwrap()
    }

    /// A player's pawn with its feet there.
    fn pawn(&mut self, feet: WorldPos) -> Entity {
        let id = PlayerId(self.players.len() as u64 + 1);
        let params = MovementParams::default();
        let kind = ControllerKind::LocalHuman;
        let (controller, pawn) =
            spawn_player(&mut self.world, id, kind, params, feet, 0.0).unwrap();
        self.world.insert(pawn, Interactor::default()).unwrap();
        self.players.push((controller, pawn));
        pawn
    }

    /// Where `seat`'s door is, on the ground.
    fn door(&self, seat: usize) -> WorldPos {
        let at = self.at(self.vehicle);
        let [x, y, z] = self.desc.seats[seat].exit_position;
        let mut door = at.position.offset(at.rotation.rotate(Vec3::new(x, y, z)));
        door.0.y = 0.0;
        door
    }

    fn at(&self, entity: Entity) -> WorldTransform {
        *self.world.get::<WorldTransform>(entity).unwrap()
    }

    fn intent(&mut self, pawn: Entity, intent: MoveIntent) {
        let player = self.players.iter().find(|(_, p)| *p == pawn).unwrap();
        self.world
            .insert(player.0, ControllerInput(intent))
            .unwrap();
    }

    fn steps(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.world.run_schedule();
        }
    }

    fn input(&mut self, input: VehicleInput) {
        *self.world.get_mut::<VehicleInput>(self.vehicle).unwrap() = input;
    }

    fn speed(&self) -> f32 {
        let physics = self.world.resource::<PhysicsWorld>().unwrap();
        let body = physics.body_of(self.vehicle).unwrap();
        physics.body_velocity(body).unwrap().0.length()
    }

    fn phase(&self, pawn: Entity) -> Option<RidePhase> {
        self.world.get::<Riding>(pawn).map(|r| r.phase)
    }

    fn seat_index(&self, pawn: Entity) -> Option<u8> {
        self.world.get::<Riding>(pawn).map(|r| r.seat)
    }

    /// How far a seated rider is from its seat.
    fn off_seat(&self, pawn: Entity) -> f32 {
        let riding = self.world.get::<Riding>(pawn).unwrap();
        let mountable = self.world.get::<Mountable>(riding.mount).unwrap();
        let seat = mountable.seats[usize::from(riding.seat)].offset.translation;
        let at = self.at(riding.mount);
        let seat = at.position.offset(at.rotation.rotate(seat));
        self.at(pawn).position.relative_to(seat).length()
    }

    /// Whether a pawn's capsule is inside anything solid, its vehicle too.
    fn inside_something(&self, pawn: Entity) -> bool {
        let capsule = self.world.get::<Collider>(pawn).expect("in the scene");
        let physics = self.world.resource::<PhysicsWorld>().unwrap();
        let mut filter = QueryFilter::default();
        if let Some(body) = physics.body_of(pawn) {
            filter = filter.exclude_body(body);
        }
        let at = self.at(pawn).position.offset(capsule.local.translation);
        // Less a hair: a pawn stands on its ground.
        let ShapeRef::Capsule {
            half_height,
            radius,
        } = capsule.shape
        else {
            panic!("a pawn is a capsule");
        };
        let shape = ShapeRef::capsule(half_height, radius - 0.02);
        let mut hits = Vec::new();
        physics
            .query()
            .overlap(&shape, at, Quat::IDENTITY, &filter, &mut hits);
        !hits.is_empty()
    }

    /// Sits `pawn` at once in the seat, and lets it ease on.
    fn seat(&mut self, pawn: Entity, seat: u8) {
        let phase = start_mount_on(&mut self.world, pawn, self.vehicle, seat);
        assert_eq!(phase, Ok(RidePhase::Seated));
        self.steps(15);
        assert_eq!(self.seat_index(pawn), Some(seat));
    }

    /// Sits `pawn` in the first seat of a vehicle that rolls already.
    fn aboard(&mut self, pawn: Entity) {
        self.seats().max_speed_mps = None;
        self.seat(pawn, 0);
        self.seats().max_speed_mps = Some(LIMIT);
    }

    /// Fails unless `pawn` is out, stands and is clear of everything.
    fn stands_clear(&mut self, pawn: Entity, what: &str) {
        self.steps(40);
        assert_eq!(self.phase(pawn), None, "{what}: out");
        assert!(self.world.get::<RiderSeat>(pawn).is_none());
        assert!(!self.inside_something(pawn), "{what}: inside something");
        let m = self.world.get::<CharacterMovement>(pawn).unwrap();
        assert!(m.grounded, "{what}: {:?}", m.mode);
    }
}

fn looking(from: WorldPos, at: WorldPos) -> MoveIntent {
    let to = at.relative_to(from);
    let level = (to.x * to.x + to.z * to.z).sqrt();
    MoveIntent {
        look_yaw: (-to.x).atan2(-to.z),
        look_pitch: to.y.atan2(level),
        ..MoveIntent::default()
    }
}

fn throttle() -> VehicleInput {
    VehicleInput {
        throttle: 1.0,
        ..VehicleInput::default()
    }
}

fn land() -> Vec<(&'static str, VehicleDesc)> {
    vec![
        ("car", examples::car().unwrap()),
        ("motorbike", examples::motorbike().unwrap()),
        ("gravity cart", examples::gravity_cart().unwrap()),
        ("hatchback", examples::hatchback().unwrap()),
        ("sports car", examples::sports_car().unwrap()),
        ("suv", examples::suv().unwrap()),
        ("truck", examples::truck().unwrap()),
        ("bicycle", examples::bicycle().unwrap()),
    ]
}

#[test]
fn every_seat_is_got_into_from_its_door_and_out_again() {
    for (name, desc) in land() {
        for seat in 0..desc.seats.len() {
            let what = format!("{name}, seat {seat}");
            let mut scene = Scene::new(&desc, &road());
            scene.seats().driver_first = false;
            scene.steps(30);
            let pawn = scene.pawn(scene.door(seat));
            scene.steps(10);
            // Looks at the seat, and presses use.
            let eye = eye_of(&scene.world, pawn).unwrap();
            let at = scene.at(scene.vehicle);
            let [x, y, z] = desc.seats[seat].position;
            let point = at.position.offset(at.rotation.rotate(Vec3::new(x, y, z)));
            let look = looking(eye, point);
            scene.intent(pawn, look);
            scene.steps(2);
            let focus = scene.world.get::<Interactor>(pawn).unwrap().focus;
            assert_eq!(focus, Some(scene.vehicle), "{what}: not in reach");
            let mut press = look;
            press.actions.use_ = true;
            scene.intent(pawn, press);
            // Held on: it does not get out again.
            scene.steps(60);
            assert_eq!(scene.phase(pawn), Some(RidePhase::Seated), "{what}");
            assert_eq!(scene.seat_index(pawn), Some(seat as u8), "{what}");
            assert!(
                scene.off_seat(pawn) < 1e-3,
                "{what}: {}",
                scene.off_seat(pawn)
            );
            assert!(scene.world.get::<Collider>(pawn).is_none());
            scene.intent(pawn, look);
            scene.steps(2);
            scene.intent(pawn, press);
            scene.stands_clear(pawn, &what);
            let away = scene.at(pawn).position.relative_to(scene.door(seat));
            assert!(away.length() < 0.15, "{what}: {} m off", away.length());
        }
    }
}

#[test]
fn a_rider_faces_the_way_the_vehicle_goes_whatever_the_models_do() {
    let desc = examples::car().unwrap();
    for (rider, mount) in [(0.0, 0.0), (0.0, PI), (PI, 0.0), (PI, PI)] {
        let mut scene = Scene::new(&desc, &road());
        let pawn = scene.pawn(scene.door(0));
        scene.world.insert(pawn, ModelFacing(rider)).unwrap();
        let vehicle = scene.vehicle;
        scene.world.insert(vehicle, ModelFacing(mount)).unwrap();
        scene.steps(5);
        scene.seat(pawn, 0);
        let ahead = |e| scene.at(e).rotation.rotate(-Vec3::Z);
        let along = ahead(pawn).dot(ahead(vehicle));
        assert!(along > 0.9999, "{rider} and {mount}: {along}");
        let yaw = scene
            .world
            .get::<CharacterMovement>(pawn)
            .unwrap()
            .facing_yaw;
        assert!(yaw.abs() < 0.02, "{yaw}");
    }
}

#[test]
fn a_seated_rider_stays_on_its_seat_and_changes_nothing() {
    let desc = examples::car().unwrap();
    let drive = |ridden: bool| {
        let mut scene = Scene::new(&desc, &road());
        let pawn = scene.pawn(scene.door(0));
        scene.steps(10);
        // Beside the car either way, so that the scene is the same but for who sits in it.
        if ridden {
            scene.seat(pawn, 0);
        } else {
            scene.world.despawn(pawn).unwrap();
            scene.players.clear();
            scene.steps(15);
        }
        let mut worst = 0.0f32;
        for tick in 0..1200 {
            let phase = tick as f32 / 90.0;
            scene.input(VehicleInput {
                throttle: 0.5,
                steer: phase.sin() * 0.6,
                ..VehicleInput::default()
            });
            scene.steps(1);
            if ridden {
                worst = worst.max(scene.off_seat(pawn));
            }
        }
        assert!(scene.speed() > 5.0);
        (scene.at(scene.vehicle), worst)
    };
    let (ridden, worst) = drive(true);
    assert!(worst < 1e-3, "{worst} m off its seat");
    let (alone, _) = drive(false);
    assert_eq!(ridden, alone);
}

#[test]
fn the_door_one_stands_at_decides_and_the_wheel_comes_first() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    let doors = [scene.door(0), scene.door(1)];
    let (left, right) = (scene.pawn(doors[0]), scene.pawn(doors[1]));
    let third = scene.pawn(doors[1].offset(Vec3::new(1.2, 0.0, 0.0)));
    scene.steps(5);
    let vehicle = scene.vehicle;
    scene.seats().driver_first = false;
    // Both ask in one tick.
    request_use(&mut scene.world, right, vehicle);
    request_use(&mut scene.world, left, vehicle);
    scene.steps(20);
    assert_eq!(scene.seat_index(left), Some(0));
    assert_eq!(scene.seat_index(right), Some(1));
    assert_eq!(riders_of(&scene.world, vehicle), [(left, 0), (right, 1)]);
    let refused = start_mount(&mut scene.world, third, vehicle);
    assert_eq!(refused, Err(MountRefusal::SeatTaken));
    let full = change_seat(&mut scene.world, left, 1);
    assert_eq!(full, Err(MountRefusal::SeatTaken));
    let none = change_seat(&mut scene.world, left, 7);
    assert_eq!(none, Err(MountRefusal::NoSeat));

    // With the wheel first, from the passenger's door: the wheel while it is free.
    let mut scene = Scene::new(&desc, &road());
    let door = scene.door(1);
    let first = scene.pawn(door);
    let second = scene.pawn(door.offset(Vec3::new(1.0, 0.0, 0.0)));
    scene.steps(5);
    let vehicle = scene.vehicle;
    for pawn in [first, second] {
        start_mount(&mut scene.world, pawn, vehicle).unwrap();
    }
    assert_eq!(scene.seat_index(first), Some(0));
    assert_eq!(scene.seat_index(second), Some(1));
    scene.steps(20);
    assert_eq!(
        seat_of(&scene.world, first),
        Some((vehicle, SeatRole::Driver))
    );
    assert_eq!(control_mode(&scene.world, first), ControlMode::Driving);
    assert_eq!(control_mode(&scene.world, second), ControlMode::Passenger);

    // Two ask for one seat in the same tick: one gets it.
    let one = examples::motorbike().unwrap();
    let mut scene = Scene::new(&one, &road());
    let door = scene.door(0);
    let pair = [scene.pawn(door), scene.pawn(door.offset(-Vec3::X))];
    scene.steps(5);
    for pawn in pair {
        let vehicle = scene.vehicle;
        request_use(&mut scene.world, pawn, vehicle);
    }
    scene.steps(1);
    let in_ = pair.iter().filter(|pawn| scene.phase(**pawn).is_some());
    assert_eq!(in_.count(), 1);
}

#[test]
fn a_rider_changes_seat_at_speed_and_the_car_goes_on() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    let pawn = scene.pawn(scene.door(0));
    scene.steps(5);
    scene.seat(pawn, 0);
    for _ in 0..240 {
        scene.input(throttle());
        scene.steps(1);
    }
    assert!(scene.speed() > 10.0);
    change_seat(&mut scene.world, pawn, 1).unwrap();
    let mounted = |scene: &Scene| scene.world.read_events::<Mounted>();
    let mut said = Vec::new();
    for _ in 0..15 {
        scene.steps(1);
        said.extend(mounted(&scene));
        assert!(scene.world.read_events::<Dismounted>().is_empty());
        // It eases across the car, and does not fall behind it.
        assert!(scene.off_seat(pawn) < 0.8, "{}", scene.off_seat(pawn));
    }
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].seat, 1);
    assert!(scene.off_seat(pawn) < 1e-3);
    // Nobody drives: its pedals are at rest, and it rolls.
    let input = *scene.world.get::<VehicleInput>(scene.vehicle).unwrap();
    assert_eq!(input, VehicleInput::default());
}

#[test]
fn at_speed_nobody_gets_on_or_off_but_by_bailing_out() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::rolling(&desc, 10.0);
    let pawn = scene.pawn(scene.door(0));
    let vehicle = scene.vehicle;
    scene.aboard(pawn);
    let late = scene.pawn(wp(-3.0, 0.0, 0.0));
    let on = start_mount(&mut scene.world, late, vehicle);
    assert_eq!(on, Err(MountRefusal::TooFast));
    let off = request_dismount(&mut scene.world, pawn, None);
    assert_eq!(off, Err(DismountRefusal::TooFast));
    let speed = scene.speed();
    assert!(speed > LIMIT * 3.0, "{speed}");
    bail_out(&mut scene.world, pawn).unwrap();
    let m = scene.world.get::<CharacterMovement>(pawn).unwrap();
    assert_eq!(m.mode, MovementMode::Falling);
    assert!(
        (m.velocity.length() - speed).abs() < 0.2,
        "{:?}",
        m.velocity
    );
    scene.steps(1);
    let off = scene.world.read_events::<Dismounted>();
    assert!(off.is_empty() || !off[0].thrown);
    // It rolls on with nothing pressed, not even the handbrake.
    let input = *scene.world.get::<VehicleInput>(vehicle).unwrap();
    assert_eq!(input, VehicleInput::default());
    scene.stands_clear(pawn, "bailed out");
}

#[test]
fn a_car_left_on_a_slope_stands_by_its_handbrake() {
    // 15 % down the way each vehicle faces.
    let tilt = Quat::from_axis_angle(-Vec3::X, 0.15f32.atan());
    for (name, desc) in land() {
        let mut scene = Scene::build(
            &desc,
            &GreyboxBuilder::new(),
            0,
            Order::VehiclesFirst,
            tilt,
            0.0,
        );
        let slope = scene.world.spawn();
        let place = WorldTransform {
            position: WorldPos::ORIGIN.offset(tilt.rotate(-Vec3::UP)),
            rotation: tilt,
        };
        scene.world.insert(slope, place).unwrap();
        let shape = ShapeRef::cuboid(Vec3::new(30.0, 1.0, 50.0));
        scene.world.insert(slope, Collider::new(shape)).unwrap();
        let pawn = scene.pawn(scene.door(0).offset(Vec3::UP * 0.3));
        scene.input(VehicleInput {
            handbrake: true,
            ..VehicleInput::default()
        });
        scene.steps(20);
        scene.seat(pawn, 0);
        request_dismount(&mut scene.world, pawn, None).unwrap();
        scene.steps(60);
        let input = scene.world.get::<VehicleInput>(scene.vehicle).unwrap();
        assert!(input.handbrake, "{name}");
        // A two-wheeler has none, and stands by its brake.
        let has = desc.axles.iter().any(|axle| axle.handbrake);
        assert_eq!(input.brake, if has { 0.0 } else { 1.0 }, "{name}");
        let stood = scene.at(scene.vehicle).position;
        scene.steps(600);
        let crept = scene.at(scene.vehicle).position.relative_to(stood).length();
        assert!(crept < 0.05, "{name}: crept {crept} m");
    }
}

#[test]
fn a_driver_who_leaves_a_passenger_behind_leaves_the_car_standing() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    let (left, right) = (scene.door(0), scene.door(1));
    let (driver, passenger) = (scene.pawn(left), scene.pawn(right));
    scene.steps(5);
    scene.seat(driver, 0);
    scene.seat(passenger, 1);
    for _ in 0..30 {
        scene.input(throttle());
        scene.steps(1);
    }
    while scene.speed() > LIMIT * 0.9 {
        scene.input(VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        });
        scene.steps(1);
    }
    request_dismount(&mut scene.world, driver, None).unwrap();
    scene.steps(120);
    assert_eq!(scene.phase(driver), None);
    assert_eq!(scene.phase(passenger), Some(RidePhase::Seated));
    let stood = scene.at(scene.vehicle).position;
    scene.steps(60);
    let crept = scene.at(scene.vehicle).position.relative_to(stood);
    assert!(crept.length() < 0.01, "{crept:?}");
}

/// A motorbike that rides into a wall, and its rider.
fn crash() -> (Scene, Entity, Vec3) {
    let desc = examples::motorbike().unwrap();
    let wall = road().block(wp(-20.0, 0.0, -32.0), wp(20.0, 6.0, -31.0), 0);
    let turned = Quat::IDENTITY;
    let mut scene = Scene::build(&desc, &wall, 0, Order::VehiclesFirst, turned, 20.0);
    let pawn = scene.pawn(scene.door(0));
    scene.aboard(pawn);
    for _ in 0..240 {
        scene.steps(1);
        for event in scene.world.read_events::<VehicleEvent>() {
            if let VehicleEvent::RiderEjected { velocity, .. } = event {
                return (scene, pawn, velocity);
            }
        }
    }
    panic!("no fall");
}

#[test]
fn a_crash_throws_the_rider_off_and_not_through_the_wall() {
    let (mut scene, pawn, velocity) = crash();
    assert!(velocity.length() > 10.0);
    scene.steps(1);
    if scene.phase(pawn).is_some() {
        scene.steps(1);
    }
    assert_eq!(scene.phase(pawn), None, "off within two ticks");
    for _ in 0..180 {
        scene.steps(1);
        let z = scene.at(pawn).position.0.z;
        assert!(z > -31.0, "through the wall, at {z}");
    }
    scene.stands_clear(pawn, "crashed");
    let wheels = scene.world.get::<Wheels>(scene.vehicle).unwrap();
    assert!(wheels.has_fallen(), "and the bike stays down");
    let vehicle = scene.vehicle;
    let on = start_mount(&mut scene.world, pawn, vehicle);
    assert_eq!(on, Err(MountRefusal::NotMountable));
}

#[test]
fn a_bike_falls_without_its_rider_and_stands_when_they_get_off() {
    let desc = examples::motorbike().unwrap();
    let lean = |scene: &Scene| {
        let up = scene.at(scene.vehicle).rotation.rotate(Vec3::UP);
        up.y.clamp(-1.0, 1.0).acos()
    };
    // Parked.
    let mut scene = Scene::new(&desc, &road());
    let pawn = scene.pawn(scene.door(0));
    scene.steps(5);
    scene.seat(pawn, 0);
    request_dismount(&mut scene.world, pawn, None).unwrap();
    scene.steps(300);
    assert!(lean(&scene) < 0.1, "{}", lean(&scene));
    // Left at 10 m/s, with what the game had asked of its assists.
    let asked = AssistMask {
        tcs: false,
        ..AssistMask::ALL
    };
    let mut scene = Scene::rolling(&desc, 10.0);
    let vehicle = scene.vehicle;
    let pawn = scene.pawn(scene.door(0));
    scene.input(VehicleInput {
        assists_override: Some(asked),
        ..VehicleInput::default()
    });
    scene.aboard(pawn);
    // In a bend, so that it leans.
    for _ in 0..60 {
        scene.input(VehicleInput {
            steer: 0.5,
            assists_override: Some(asked),
            ..throttle()
        });
        scene.steps(1);
    }
    bail_out(&mut scene.world, pawn).unwrap();
    scene.steps(1);
    let mask = |scene: &Scene| {
        let input = scene.world.get::<VehicleInput>(scene.vehicle).unwrap();
        input.assists_override
    };
    let unheld = AssistMask {
        balance: false,
        ..asked
    };
    assert_eq!(mask(&scene), Some(unheld));
    scene.steps(600);
    assert!(lean(&scene) > 0.8, "{}", lean(&scene));
    // Whatever lies there, the next driver has the game's assists again.
    if scene.world.get::<Wheels>(vehicle).unwrap().has_fallen() {
        assert_eq!(mask(&scene), Some(unheld));
    }
    let _ = euc_vehicles::stand_up_vehicle(&mut scene.world, vehicle);
    scene.steps(30);
    assert_eq!(mask(&scene), Some(asked));
}

#[test]
fn a_bike_that_a_bot_rides_without_a_pawn_is_left_alone() {
    let desc = examples::motorbike().unwrap();
    let ride = |seats: bool| {
        let mut scene = Scene::rolling(&desc, 8.0);
        if !seats {
            let vehicle = scene.vehicle;
            let _ = scene.world.remove::<Mountable>(vehicle);
        }
        for _ in 0..1200 {
            scene.input(VehicleInput {
                throttle: 0.3,
                steer: 0.2,
                ..VehicleInput::default()
            });
            scene.steps(1);
        }
        assert!(!scene
            .world
            .get::<Wheels>(scene.vehicle)
            .unwrap()
            .has_fallen());
        scene.at(scene.vehicle)
    };
    assert_eq!(ride(true), ride(false));
}

#[test]
fn on_its_roof_or_between_walls_one_gets_out_where_there_is_room() {
    let desc = examples::car().unwrap();
    // On its roof.
    let roof = Quat::from_axis_angle(Vec3::Z, PI);
    let mut scene = Scene::build(&desc, &road(), 0, Order::VehiclesFirst, Quat::IDENTITY, 0.0);
    let vehicle = scene.vehicle;
    let over = WorldTransform {
        position: wp(0.0, 0.9, 0.0),
        rotation: roof,
    };
    let _ = scene.world.insert(vehicle, over);
    let pawn = scene.pawn(wp(-3.0, 0.0, 0.0));
    scene.steps(60);
    let up = scene.at(vehicle).rotation.rotate(Vec3::UP).y;
    assert!(up < -0.9, "on its roof: {up}");
    scene.seat(pawn, 0);
    request_dismount(&mut scene.world, pawn, None).unwrap();
    scene.stands_clear(pawn, "from its roof");

    // Both doors against thin walls: out on top, and not behind a wall.
    let walls = road()
        .block(wp(-1.15, 0.0, -10.0), wp(-1.05, 4.0, 10.0), 0)
        .block(wp(1.05, 0.0, -10.0), wp(1.15, 4.0, 10.0), 0);
    let mut scene = Scene::new(&desc, &walls);
    let pawn = scene.pawn(wp(0.0, 0.0, 5.0));
    scene.steps(20);
    scene.seat(pawn, 0);
    request_dismount(&mut scene.world, pawn, None).unwrap();
    scene.stands_clear(pawn, "between walls");
    let x = scene.at(pawn).position.0.x;
    assert!(x.abs() < 1.05, "behind a wall: {x}");

    // And under a low roof as well there is no way out.
    let shut = walls.block(wp(-2.0, 1.5, -10.0), wp(2.0, 2.0, 10.0), 0);
    let mut scene = Scene::new(&desc, &shut);
    let pawn = scene.pawn(wp(0.0, 0.0, 15.0));
    scene.steps(20);
    scene.seat(pawn, 0);
    let out = request_dismount(&mut scene.world, pawn, None);
    assert_eq!(out, Err(DismountRefusal::NoSpace));
    let out = bail_out(&mut scene.world, pawn);
    assert_eq!(out, Err(DismountRefusal::NoSpace));
    // Thrown off there, it stays, drives no more, and is out as soon as there is room.
    let vehicle = scene.vehicle;
    let destroyed = VehicleEvent::Destroyed { vehicle };
    scene.world.send_event(destroyed);
    scene.steps(3);
    assert_eq!(scene.phase(pawn), Some(RidePhase::Seated));
    assert!(scene.world.get::<Riding>(pawn).unwrap().thrown());
    let sits = seat_of(&scene.world, pawn);
    assert_eq!(sits, Some((vehicle, SeatRole::Passenger)));
    let free = WorldTransform::at(wp(30.0, ride_height(&desc).into(), 0.0));
    let _ = scene.world.insert(vehicle, free);
    scene.steps(3);
    scene.stands_clear(pawn, "freed");
}

#[test]
fn a_wreck_throws_everybody_out_once() {
    let desc = examples::car().unwrap();
    for despawned in [false, true] {
        let mut scene = Scene::new(&desc, &road());
        let doors = [scene.door(0), scene.door(1)];
        let pawns = doors.map(|door| scene.pawn(door));
        scene.steps(5);
        scene.seat(pawns[0], 0);
        scene.seat(pawns[1], 1);
        let vehicle = scene.vehicle;
        if despawned {
            scene.world.despawn(vehicle).unwrap();
        } else {
            let destroyed = VehicleEvent::Destroyed { vehicle };
            scene.world.send_event(destroyed);
        }
        let mut off = Vec::new();
        for _ in 0..30 {
            scene.steps(1);
            off.extend(scene.world.read_events::<Dismounted>());
        }
        assert_eq!(off.len(), 2, "despawned: {despawned}");
        assert!(off.iter().all(|off| off.thrown));
        for pawn in pawns {
            scene.stands_clear(pawn, "thrown out");
        }
    }
}

#[test]
fn off_a_boat_one_swims_or_stands_on_the_dock() {
    let sea = GreyboxBuilder::new().block(wp(-60.0, -21.0, -60.0), wp(60.0, -20.0, 60.0), 0);
    for (name, desc) in [
        ("boat", examples::boat().unwrap()),
        ("speedboat", examples::speedboat().unwrap()),
        ("jet ski", examples::jet_ski().unwrap()),
    ] {
        for docked in [false, true] {
            let [x, _, z] = desc.seats[0].exit_position;
            let (x, z) = (f64::from(x), f64::from(z));
            // Beside the hull, under the exit.
            let near = x - 0.45 * x.signum();
            let far = x + 3.0 * x.signum();
            let dock = (near.min(far), near.max(far));
            let ground = if docked {
                let from = wp(dock.0, -4.0, z - 3.0);
                sea.clone().block(from, wp(dock.1, 0.4, z + 3.0), 0)
            } else {
                sea.clone()
            };
            let mut scene = Scene::new(&desc, &ground);
            let pawn = scene.pawn(wp(x, if docked { 0.4 } else { 1.0 }, z));
            let water = MovementPush {
                water: Some(0.0),
                ..MovementPush::default()
            };
            scene.world.insert(pawn, water).unwrap();
            scene.seat(pawn, 0);
            scene.steps(60);
            assert!(scene.off_seat(pawn) < 1e-3, "{name}");
            request_dismount(&mut scene.world, pawn, None).unwrap();
            scene.steps(1);
            assert!(!scene.inside_something(pawn), "{name}, docked: {docked}");
            let mode = |scene: &Scene| scene.world.get::<CharacterMovement>(pawn).unwrap().mode;
            for _ in 0..120 {
                scene.steps(1);
            }
            let wanted = if docked {
                MovementMode::Walking
            } else {
                MovementMode::Swimming
            };
            assert_eq!(mode(&scene), wanted, "{name}, docked: {docked}");
        }
    }
}

/// GAME-73: a server's networked vehicle takes riders, but not at a wheel that the game gave away;
/// a client's takes nobody by itself.
#[test]
fn a_server_s_vehicle_takes_riders_and_a_client_s_does_not() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    let pawn = scene.pawn(scene.door(0));
    scene.steps(5);
    let vehicle = scene.vehicle;
    let given = NetworkedSeats {
        wheel_is_given: true,
    };
    scene.world.insert(vehicle, given).unwrap();
    let wheel = start_mount_on(&mut scene.world, pawn, vehicle, 0);
    assert_eq!(wheel, Err(MountRefusal::SeatTaken));
    let on = start_mount(&mut scene.world, pawn, vehicle);
    assert_eq!(on, Ok(RidePhase::Seated));
    let (_, seat) = seat_of(&scene.world, pawn).unwrap();
    assert_eq!(seat, SeatRole::Passenger);
    bail_out(&mut scene.world, pawn).unwrap();

    let free = NetworkedSeats::default();
    scene.world.insert(vehicle, free).unwrap();
    scene.steps(2);
    scene.seat(pawn, 0);
    scene.steps(2);
    request_dismount(&mut scene.world, pawn, None).unwrap();
    scene.steps(5);
    assert_eq!(scene.phase(pawn), None);
    let input = scene.world.get::<VehicleInput>(vehicle).unwrap();
    assert!(input.handbrake, "{input:?}");

    let theirs = ExternalVehicle::Followed;
    scene.world.insert(vehicle, theirs).unwrap();
    let on = start_mount(&mut scene.world, pawn, vehicle);
    assert_eq!(on, Err(MountRefusal::Predicted));
    // Its server answers the same press: here it is no refusal.
    request_use(&mut scene.world, pawn, vehicle);
    scene.steps(1);
    assert!(scene.world.read_events::<Interacted>().is_empty());
}

/// The driver's keys drive the car, but not one that the network steps: that has them already.
#[test]
fn drive_seated_leaves_a_network_s_vehicle_alone() {
    let mut map = ActionMap::new(&driving_actions());
    let player = PlayerSlot(0);
    ControlModes::default().set(&mut map, player, ControlMode::Driving);
    let mut frames = InputFrameAssembler::from_map(&map, 8).unwrap();
    let intent = VehicleIntent::new(frames.clone());
    let key = RawInputKind::Key {
        key: KeyCode::W,
        pressed: true,
        repeat: false,
    };
    let press = RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: 1000,
        kind: key,
    };
    map.process(player, &[press], 16_000_000);
    frames.observe(&map, player, 16_000_000);
    let frame = frames.assemble(player, 0, 0, 16_000_000);

    let mut scene = Scene::new(&examples::car().unwrap(), &road());
    let pawn = scene.pawn(scene.door(0));
    scene.steps(5);
    scene.seat(pawn, 0);
    let vehicle = scene.vehicle;
    for networked in [true, false] {
        if networked {
            let seats = NetworkedSeats::default();
            scene.world.insert(vehicle, seats).unwrap();
        } else {
            scene.world.remove::<NetworkedSeats>(vehicle).unwrap();
        }
        drive_seated(&mut scene.world, &intent, &[(pawn, &frame)]);
        let input = scene.world.get::<VehicleInput>(vehicle).unwrap();
        assert_eq!(input.throttle > 0.5, !networked, "{input:?}");
    }
}

#[test]
fn a_world_without_animation_seats_nobody() {
    let mut world = World::new(WorldDesc::default());
    let physics = PhysicsPlugin::new(PhysicsWorldDesc::default());
    physics.install(&mut world).unwrap();
    GameplayPlugin::default().install(&mut world).unwrap();
    let kind = ControllerKind::LocalHuman;
    let (_, pawn) = spawn_player(
        &mut world,
        PlayerId(1),
        kind,
        MovementParams::default(),
        wp(0.0, 0.0, 0.0),
        0.0,
    )
    .unwrap();
    let mount = world.spawn();
    let at = WorldTransform::at(wp(2.0, 0.0, 0.0));
    world.insert(mount, at).unwrap();
    let desc = examples::car().unwrap();
    let seats = seats_of(&desc, &SeatFit::default());
    world.insert(mount, seats).unwrap();
    let on = start_mount(&mut world, pawn, mount);
    assert_eq!(on, Err(MountRefusal::NoSeat));
}

fn header() -> SaveHeader {
    SaveHeader {
        game_version: "test".into(),
        timestamp_unix_secs: 0,
        playtime_secs: 0.0,
        kind: SaveKind::Manual,
    }
}

#[test]
fn a_saved_game_loads_with_everybody_in_their_seats() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    let pawn = scene.pawn(scene.door(1));
    let vehicle = scene.vehicle;
    persist(&mut scene.world, vehicle).unwrap();
    persist(&mut scene.world, pawn).unwrap();
    scene.steps(5);
    scene.seat(pawn, 1);
    let game = capture_save(&scene.world, &[], header()).unwrap();
    request_dismount(&mut scene.world, pawn, None).unwrap();
    scene.steps(20);
    assert_eq!(scene.phase(pawn), None);
    restore_save(&mut scene.world, &game, &[]).unwrap();
    scene.steps(5);
    assert_eq!(scene.seat_index(pawn), Some(1));
    assert!(scene.off_seat(pawn) < 1e-3);
    request_dismount(&mut scene.world, pawn, None).unwrap();
    scene.stands_clear(pawn, "after a load");
    // The vehicle has lost that seat since: out at a free door.
    scene.seats().seats.truncate(1);
    restore_save(&mut scene.world, &game, &[]).unwrap();
    scene.stands_clear(pawn, "a seat that is gone");
}

#[test]
fn what_was_written_before_vehicles_had_seats_still_reads() {
    let mountable = r#"(seats: [(socket: "saddle", drives: true)], exits: [(-1.1, 0.0, 0.0)])"#;
    let had: Mountable = euc_reflect::from_ron(mountable).unwrap();
    assert_eq!(had.max_speed_mps, None);
    assert!(!had.driver_first && !had.seats[0].on_entity);
    let text = euc_reflect::to_ron(&had).unwrap();
    for new in ["on_entity", "exit:", "camera", "driver_first", "max_speed"] {
        assert!(!text.contains(new), "{new} in {text}");
    }
    // And a vehicle's comes back as it went.
    let seats = seats_of(&examples::truck().unwrap(), &SeatFit::default());
    let text = euc_reflect::to_ron(&seats).unwrap();
    assert_eq!(euc_reflect::from_ron::<Mountable>(&text).unwrap(), seats);
}

#[test]
fn the_same_world_whatever_the_plugins_order_and_the_workers() {
    let desc = examples::car().unwrap();
    let run = |workers, order| {
        let turned = Quat::IDENTITY;
        let mut scene = Scene::build(&desc, &road(), workers, order, turned, 0.0);
        let doors = [scene.door(0), scene.door(1)];
        let pawns = doors.map(|door| scene.pawn(door));
        scene.steps(5);
        let vehicle = scene.vehicle;
        for pawn in pawns {
            request_use(&mut scene.world, pawn, vehicle);
        }
        for tick in 0..240 {
            if scene.phase(pawns[0]) == Some(RidePhase::Seated) && tick < 200 {
                scene.input(VehicleInput {
                    steer: 0.4,
                    ..throttle()
                });
            }
            if tick == 200 {
                bail_out(&mut scene.world, pawns[0]).unwrap();
            }
            scene.steps(1);
        }
        // Its columns stand in the order the plugins registered them, which says nothing.
        let state = scene.world.state_view_ron().unwrap();
        let mut columns: Vec<String> = state.split("(type_name:").map(String::from).collect();
        for column in &mut columns {
            let end = column.trim_end_matches([',', ')', ']']).len();
            column.truncate(end);
        }
        columns.sort_unstable();
        columns
    };
    let one = run(1, Order::VehiclesFirst);
    assert!(one.len() > 40, "{} columns", one.len());
    for (workers, order) in [
        (4, Order::VehiclesFirst),
        (14, Order::VehiclesFirst),
        (1, Order::GameplayFirst),
    ] {
        let other = run(workers, order);
        let moved = one.iter().zip(&other).find(|(a, b)| a != b);
        assert!(moved.is_none() && one.len() == other.len(), "{moved:?}");
    }
}

fn rig(scene: &mut Scene, pawn: Entity) -> Entity {
    let player = scene.players.iter().find(|(_, p)| *p == pawn).unwrap().0;
    if scene.world.get::<CameraRig>(player).is_none() {
        scene.world.insert(player, CameraRig::default()).unwrap();
    }
    player
}

#[test]
fn the_camera_goes_by_the_car_and_the_car_is_not_in_its_way() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::rolling(&desc, 28.0);
    let pawn = scene.pawn(scene.door(0));
    let rig = rig(&mut scene, pawn);
    let vehicle = scene.vehicle;
    scene.aboard(pawn);
    // It looks up a little, so that the camera is low behind the car.
    scene.intent(
        pawn,
        MoveIntent {
            look_pitch: 0.1,
            ..MoveIntent::default()
        },
    );
    scene.steps(60);
    let [_, up, back] = desc.seats[0].camera_offset;
    let mut wrong = 0.0f32;
    for _ in 0..60 {
        scene.input(throttle());
        scene.steps(1);
        let at = scene.at(vehicle);
        let [x, y, z] = desc.seats[0].position;
        let seat = at.position.offset(at.rotation.rotate(Vec3::new(x, y, z)));
        let view = *scene.world.get::<CameraView>(rig).unwrap();
        let behind = view.rotation.rotate(Vec3::Z) * back;
        let wanted = seat.offset(Vec3::UP * up + behind);
        wrong = wrong.max(view.position.relative_to(wanted).length());
    }
    assert!(scene.speed() > 25.0);
    assert!(wrong < 0.01, "{wrong} m");

    // Between ticks it goes by the car as that is drawn.
    scene.world.insert_resource(CameraPresentation::Frame);
    euc_physics::TickRecorder::new().record(&mut scene.world);
    record_presentation(&mut scene.world);
    scene.steps(1);
    scene.world.insert_resource(TickAlpha(0.5));
    present_cameras(&mut scene.world, 1.0 / 120.0, None);
    let drawn = euc_physics::drawn_transform(&scene.world, vehicle).unwrap();
    assert!(
        drawn
            .position
            .relative_to(scene.at(vehicle).position)
            .length()
            > 0.1
    );
    let [x, y, z] = desc.seats[0].position;
    let seat = drawn
        .position
        .offset(drawn.rotation.rotate(Vec3::new(x, y, z)));
    let view = *scene.world.get::<CameraView>(rig).unwrap();
    let wanted = seat.offset(Vec3::UP * up + view.rotation.rotate(Vec3::Z) * back);
    let wrong = view.position.relative_to(wanted).length();
    assert!(wrong < 0.01, "{wrong} m between ticks");
}

#[test]
fn getting_in_changing_seat_and_out_are_no_cuts() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    let pawn = scene.pawn(scene.door(0));
    let rig = rig(&mut scene, pawn);
    scene.steps(10);
    let vehicle = scene.vehicle;
    let cuts = |scene: &Scene| scene.world.get::<CameraRig>(rig).unwrap().cuts;
    let before = cuts(&scene);
    let mut last = scene.world.get::<CameraView>(rig).unwrap().position;
    let mut most = 0.0f32;
    let mut watch = |scene: &mut Scene| {
        for _ in 0..30 {
            scene.steps(1);
            let now = scene.world.get::<CameraView>(rig).unwrap().position;
            most = most.max(now.relative_to(last).length());
            last = now;
        }
    };
    start_mount(&mut scene.world, pawn, vehicle).unwrap();
    watch(&mut scene);
    change_seat(&mut scene.world, pawn, 1).unwrap();
    watch(&mut scene);
    request_dismount(&mut scene.world, pawn, None).unwrap();
    watch(&mut scene);
    assert_eq!(cuts(&scene), before);
    assert!(most < 0.35, "a jump of {most} m");
    let distance = scene.world.get::<CameraRig>(rig).unwrap().params;
    assert_eq!(distance, CameraParams::default());
}

/// The world drawn twice a tick, and how far the camera went in each frame but for `carried`,
/// what the pawn is on or beside.
struct Drawn {
    recorder: euc_physics::TickRecorder,
    rig: Entity,
    last: Option<(WorldPos, WorldPos)>,
    most: f32,
}

impl Drawn {
    fn new(scene: &mut Scene, rig: Entity) -> Self {
        scene.world.insert_resource(CameraPresentation::Frame);
        Self {
            recorder: euc_physics::TickRecorder::new(),
            rig,
            last: None,
            most: 0.0,
        }
    }

    fn steps(&mut self, scene: &mut Scene, carried: Entity, ticks: usize) {
        for _ in 0..ticks {
            self.recorder.record(&mut scene.world);
            record_presentation(&mut scene.world);
            scene.steps(1);
            for alpha in [0.5, 1.0] {
                scene.world.insert_resource(TickAlpha(alpha));
                present_cameras(&mut scene.world, 1.0 / 120.0, None);
                let view = scene.world.get::<CameraView>(self.rig).unwrap().position;
                let on = euc_physics::drawn_transform(&scene.world, carried).unwrap();
                if let Some((last, was)) = self.last {
                    let own = view.relative_to(last) - on.position.relative_to(was);
                    self.most = self.most.max(own.length());
                }
                self.last = Some((view, on.position));
            }
        }
    }

    fn cuts(&self, scene: &Scene) -> u32 {
        scene.world.get::<CameraRig>(self.rig).unwrap().cuts
    }
}

#[test]
fn drawn_between_ticks_only_a_respawn_from_the_seat_is_a_cut() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    let pawn = scene.pawn(scene.door(0));
    let rig = rig(&mut scene, pawn);
    let vehicle = scene.vehicle;
    let mut drawn = Drawn::new(&mut scene, rig);
    drawn.steps(&mut scene, vehicle, 10);
    assert!(scene
        .world
        .get::<euc_physics::PreviousTransform>(pawn)
        .is_some());
    let before = drawn.cuts(&scene);
    start_mount(&mut scene.world, pawn, vehicle).unwrap();
    drawn.steps(&mut scene, vehicle, 30);
    request_dismount(&mut scene.world, pawn, None).unwrap();
    drawn.steps(&mut scene, vehicle, 30);
    start_mount(&mut scene.world, pawn, vehicle).unwrap();
    drawn.steps(&mut scene, vehicle, 30);
    bail_out(&mut scene.world, pawn).unwrap();
    drawn.steps(&mut scene, vehicle, 30);
    assert_eq!(drawn.cuts(&scene), before);
    assert!(drawn.most < 0.25, "a jump of {} m", drawn.most);

    start_mount(&mut scene.world, pawn, vehicle).unwrap();
    drawn.steps(&mut scene, vehicle, 30);
    let point = RespawnPoint {
        position: wp(30.0, 0.0, 30.0),
        yaw: 0.0,
        checkpoint: None,
    };
    scene.world.insert(pawn, point).unwrap();
    scene.world.insert(pawn, RespawnRequest).unwrap();
    drawn.steps(&mut scene, vehicle, 1);
    let view = |scene: &Scene| scene.world.get::<CameraView>(rig).unwrap().position;
    let from_there = view(&scene).relative_to(point.position).length();
    assert!(from_there < 6.0, "{from_there} m from the pawn at once");
    drawn.steps(&mut scene, vehicle, 5);
    assert_eq!(scene.phase(pawn), None);
    assert!(drawn.cuts(&scene) > before);
    assert!(scene.at(pawn).position.relative_to(point.position).length() < 0.1);
    let from_there = view(&scene).relative_to(point.position).length();
    assert!(from_there < 6.0, "{from_there} m from the pawn");
}

#[test]
fn the_camera_leaves_every_vehicle_without_a_jump() {
    for (name, desc) in land() {
        for seat in 0..desc.seats.len().min(2) {
            // Along the vehicle, and across it.
            for look_yaw in [0.0, 0.4, 1.6, 3.1] {
                let mut scene = Scene::new(&desc, &road());
                let pawn = scene.pawn(scene.door(seat));
                let rig = rig(&mut scene, pawn);
                let look = MoveIntent {
                    look_yaw,
                    ..MoveIntent::default()
                };
                scene.intent(pawn, look);
                scene.seat(pawn, seat as u8);
                scene.steps(30);
                let view = |scene: &Scene| scene.world.get::<CameraView>(rig).unwrap().position;
                let start = view(&scene);
                let mut last = start;
                request_dismount(&mut scene.world, pawn, None).unwrap();
                let mut most = 0.0f32;
                // While it eases; after that the vehicle is in its way as anything is.
                for _ in 0..17 {
                    scene.steps(1);
                    most = most.max(view(&scene).relative_to(last).length());
                    last = view(&scene);
                }
                assert_eq!(scene.world.get::<Riding>(pawn), None);
                // The most a smooth step of 18 ticks goes in one, and a little for the pawn.
                let way = last.relative_to(start).length();
                let smooth = way * 1.5 / 18.0 + 0.1;
                assert!(
                    most < smooth,
                    "{name}, seat {seat}, looking {look_yaw}: a jump of {most} m on {way} m"
                );
            }
        }
    }
}

#[test]
fn at_speed_the_camera_goes_along_as_one_changes_seat_or_bails_out() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::rolling(&desc, 28.0);
    let pawn = scene.pawn(scene.door(0));
    let rig = rig(&mut scene, pawn);
    let vehicle = scene.vehicle;
    scene.aboard(pawn);
    let mut drawn = Drawn::new(&mut scene, rig);
    drawn.steps(&mut scene, vehicle, 30);
    drawn.most = 0.0;
    change_seat(&mut scene.world, pawn, 1).unwrap();
    drawn.steps(&mut scene, vehicle, 30);
    assert!(scene.speed() > 20.0);
    assert!(drawn.most < 0.15, "{} m as the seat changes", drawn.most);
    // Then with the pawn, which falls beside it.
    bail_out(&mut scene.world, pawn).unwrap();
    drawn.most = 0.0;
    drawn.steps(&mut scene, vehicle, 6);
    assert!(drawn.most < 0.2, "{} m in bailing out", drawn.most);
}

#[test]
fn a_seat_that_is_taken_away_at_speed_puts_its_rider_out_beside_the_car() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::rolling(&desc, 10.0);
    let pawn = scene.pawn(scene.door(1));
    scene.seats().max_speed_mps = None;
    scene.seat(pawn, 1);
    scene.seats().max_speed_mps = Some(LIMIT);
    scene.seats().seats.truncate(1);
    scene.steps(1);
    assert!(scene.speed() > 5.0);
    assert_eq!(scene.phase(pawn), None);
    assert!(!scene.inside_something(pawn));
    let velocity = scene.world.get::<CharacterMovement>(pawn).unwrap().velocity;
    assert!(velocity.length() > 5.0, "{velocity:?}");
    scene.stands_clear(pawn, "off at speed");
}

/// Photo mode from a driver's own eyes flies out through the car (GAME-75).
#[test]
fn photo_mode_opened_at_the_wheel_flies_out_of_the_car() {
    let desc = examples::car().unwrap();
    let mut scene = Scene::new(&desc, &road());
    add_photo_camera(&mut scene.world);
    scene.world.insert_resource(ViewArbiter::default());
    let pawn = scene.pawn(scene.door(0));
    let rig = rig(&mut scene, pawn);
    let gameplay = ViewCandidate::new(ViewKind::Gameplay);
    scene.world.insert(rig, gameplay).unwrap();
    scene.world.get_mut::<CameraRig>(rig).unwrap().mode = CameraMode::FirstPerson;
    scene.seat(pawn, 0);
    let eye = scene.world.get::<CameraView>(rig).unwrap().position;
    let range = FreeCameraRange::Sphere {
        centre: eye,
        radius_m: 8.0,
    };
    open_photo_mode(&mut scene.world, range, FreeCameraParams::default()).unwrap();
    let ahead = FreeCameraInput {
        forward: 1.0,
        up: 0.2,
        ..FreeCameraInput::default()
    };
    for _ in 0..60 {
        update_photo_mode(&mut scene.world, &ahead, 1.0 / 60.0);
    }
    let view = scene.world.resource::<ActiveView>().unwrap().view;
    let flown = view.position.relative_to(eye).length();
    assert!((flown - 4.0).abs() < 0.05, "{flown}");
}
